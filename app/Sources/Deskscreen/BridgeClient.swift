import Darwin
import Foundation

enum BridgeError: Error, LocalizedError {
    /// Nothing is listening on the socket.
    case notRunning
    case io(String)
    /// The bridge answered with `ok: false`.
    case refused(String)

    var errorDescription: String? {
        switch self {
        case .notRunning: "deskscreen-bridge isn't running"
        case .io(let message): message
        case .refused(let message): message
        }
    }
}

/// One JSON request line → one JSON response line over
/// `~/Library/Application Support/deskscreen/bridge.sock`.
struct BridgeClient {
    static let supportDirectory = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent("Library/Application Support/deskscreen")

    var socketPath = BridgeClient.supportDirectory.appendingPathComponent("bridge.sock").path

    static let encoder: JSONEncoder = {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        return encoder
    }()

    static let decoder: JSONDecoder = {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return decoder
    }()

    func status() throws -> BridgeStatus {
        try decode(BridgeStatus.self, from: call(["op": "status"]))
    }

    func config() throws -> Config {
        struct Wrapped: Decodable { var config: Config }
        return try decode(Wrapped.self, from: call(["op": "get_config"])).config
    }

    func setConfig(_ config: Config) throws {
        let object = try JSONSerialization.jsonObject(with: Self.encoder.encode(config))
        _ = try call(["op": "set_config", "config": object])
    }

    func settings() throws -> DeviceSettings? {
        struct Wrapped: Decodable { var settings: DeviceSettings? }
        return try decode(Wrapped.self, from: call(["op": "get_settings"])).settings
    }

    /// Only the keys given change, e.g. `["flip": true]`.
    func setSettings(_ patch: [String: Bool]) throws {
        _ = try call(["op": "set_settings", "settings": patch])
    }

    /// The user's Shortcuts, by name.
    func shortcuts() throws -> [String] {
        struct Wrapped: Decodable { var shortcuts: [String] }
        return try decode(Wrapped.self, from: call(["op": "list_shortcuts"])).shortcuts
    }

    /// Asks macOS to show its Accessibility prompt for the bridge.
    func requestAccessibility() throws {
        _ = try call(["op": "request_accessibility"])
    }

    func restart() throws {
        _ = try call(["op": "restart"])
    }

    private func decode<T: Decodable>(_ type: T.Type, from data: Any) throws -> T {
        let json = try JSONSerialization.data(withJSONObject: data)
        return try Self.decoder.decode(T.self, from: json)
    }

    /// Returns the response's `data`.
    func call(_ request: [String: Any]) throws -> Any {
        var line = try JSONSerialization.data(withJSONObject: request)
        line.append(UInt8(ascii: "\n"))
        let response = try exchange(line)
        guard let object = try JSONSerialization.jsonObject(with: response) as? [String: Any] else {
            throw BridgeError.io("unreadable response")
        }
        if object["ok"] as? Bool == true {
            return object["data"] ?? [String: Any]()
        }
        throw BridgeError.refused(object["error"] as? String ?? "request failed")
    }

    private func exchange(_ request: Data) throws -> Data {
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw BridgeError.io("socket() failed") }
        defer { close(fd) }

        var timeout = timeval(tv_sec: 6, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))

        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = Array(socketPath.utf8)
        guard pathBytes.count < MemoryLayout.size(ofValue: address.sun_path) else {
            throw BridgeError.io("socket path too long")
        }
        withUnsafeMutableBytes(of: &address.sun_path) { buffer in
            buffer.copyBytes(from: pathBytes)
            buffer[pathBytes.count] = 0
        }
        let connected = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard connected == 0 else { throw BridgeError.notRunning }

        try request.withUnsafeBytes { buffer in
            var offset = 0
            while offset < buffer.count {
                let written = write(fd, buffer.baseAddress! + offset, buffer.count - offset)
                guard written > 0 else { throw BridgeError.io("write failed") }
                offset += written
            }
        }

        var response = Data()
        var chunk = [UInt8](repeating: 0, count: 16 * 1024)
        while !response.contains(UInt8(ascii: "\n")) {
            let count = read(fd, &chunk, chunk.count)
            if count <= 0 { break }
            response.append(contentsOf: chunk[0..<count])
        }
        guard !response.isEmpty else { throw BridgeError.io("no response from the bridge") }
        return response
    }
}
