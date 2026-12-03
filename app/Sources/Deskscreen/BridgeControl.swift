import Foundation

/// Starts deskscreen-bridge's LaunchAgent, installing it from the copy bundled
/// in Deskscreen.app if it isn't installed yet.
enum BridgeControl {
    static let label = "dev.buihie.deskscreen.bridge"

    static var launchAgent: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/LaunchAgents/\(label).plist")
    }

    static var bundledBridge: URL? {
        Bundle.main.url(forResource: "deskscreen-bridge", withExtension: nil)
    }

    static func start() throws {
        let domain = "gui/\(getuid())"
        if FileManager.default.fileExists(atPath: launchAgent.path) {
            // Loaded but stopped → kickstart; not loaded → bootstrap.
            if try run("/bin/launchctl", ["kickstart", "\(domain)/\(label)"]) == 0 { return }
            let status = try run("/bin/launchctl", ["bootstrap", domain, launchAgent.path])
            if status != 0 { throw BridgeError.io("launchctl bootstrap failed (\(status))") }
            return
        }
        guard let bridge = bundledBridge else {
            throw BridgeError.io("deskscreen-bridge isn't installed and this app has no bundled copy")
        }
        let status = try run(bridge.path, ["install"])
        if status != 0 { throw BridgeError.io("deskscreen-bridge install failed (\(status))") }
    }

    @discardableResult
    private static func run(_ path: String, _ arguments: [String]) throws -> Int32 {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = arguments
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.run()
        process.waitUntilExit()
        return process.terminationStatus
    }
}
