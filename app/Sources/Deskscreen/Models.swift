import Foundation

// Mirrors bridge/src/config.rs and the bridge's socket API. JSON keys are
// snake_case; the coders in BridgeClient convert them.

struct Config: Codable, Equatable {
    var actions: [QuickAction]
    var focus: Focus
}

struct Focus: Codable, Equatable {
    var focusMinutes: Int
    var choices: [Int]
    var shortBreakMinutes: Int
    var longBreakMinutes: Int
    var roundsBeforeLongBreak: Int
    /// Shortcut names; "" = none.
    var onStartShortcut: String
    var onEndShortcut: String
}

enum Builtin: String, Codable, CaseIterable, Identifiable {
    case micMute = "mic_mute"
    case displaySleep = "display_sleep"
    case lockScreen = "lock_screen"
    case playPause = "play_pause"
    case nextTrack = "next_track"
    case previousTrack = "previous_track"
    case volumeUp = "volume_up"
    case volumeDown = "volume_down"
    case focusToggle = "focus_toggle"

    var id: String { rawValue }

    var title: String {
        switch self {
        case .micMute: "Mic mute (shows state)"
        case .displaySleep: "Display sleep"
        case .lockScreen: "Lock screen"
        case .playPause: "Play / pause"
        case .nextTrack: "Next track"
        case .previousTrack: "Previous track"
        case .volumeUp: "Volume up"
        case .volumeDown: "Volume down"
        case .focusToggle: "Start / pause focus timer"
        }
    }
}

/// Matches `Color::rgb` in bridge/src/config.rs.
enum ActionColor: String, Codable, CaseIterable, Identifiable {
    case gray, blue, teal, green, yellow, orange, red, purple, pink

    var id: String { rawValue }

    var rgb: UInt32 {
        switch self {
        case .gray: 0x2C2F34
        case .blue: 0x1F4E8C
        case .teal: 0x13615F
        case .green: 0x2A6B34
        case .yellow: 0x7A6212
        case .orange: 0x8A4A14
        case .red: 0x8C2A2A
        case .purple: 0x553A8C
        case .pink: 0x84305E
        }
    }
}

enum ActionKind: Equatable {
    case builtin(Builtin)
    case shortcut(name: String)
    case open(target: String)
    case shell(command: String)

    enum Tag: String, CaseIterable, Identifiable {
        case builtin, shortcut, open, shell
        var id: String { rawValue }
        var title: String {
            switch self {
            case .builtin: "Built-in"
            case .shortcut: "Shortcut"
            case .open: "Open app / URL"
            case .shell: "Shell command"
            }
        }
    }

    var tag: Tag {
        switch self {
        case .builtin: .builtin
        case .shortcut: .shortcut
        case .open: .open
        case .shell: .shell
        }
    }

    static func empty(_ tag: Tag) -> ActionKind {
        switch tag {
        case .builtin: .builtin(.playPause)
        case .shortcut: .shortcut(name: "")
        case .open: .open(target: "")
        case .shell: .shell(command: "")
        }
    }
}

struct QuickAction: Codable, Equatable, Identifiable {
    /// Local identity for SwiftUI lists; not stored.
    var id = UUID()
    var label: String
    var icon: String
    var color: ActionColor
    var kind: ActionKind

    static let maxLabel = 16
    /// `icon` value meaning "the real icon of the app this button opens".
    static let appIcon = "app"

    /// The app whose icon this button shows, if it uses the app icon.
    var iconApp: URL? {
        guard icon == Self.appIcon, case .open(let target) = kind else { return nil }
        return AppPicker.app(at: target)
    }

    enum CodingKeys: String, CodingKey {
        case label, icon, color, type, builtin, name, target, command
    }

    init(label: String, icon: String, color: ActionColor, kind: ActionKind) {
        self.label = label
        self.icon = icon
        self.color = color
        self.kind = kind
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        label = try c.decode(String.self, forKey: .label)
        icon = try c.decode(String.self, forKey: .icon)
        color = try c.decodeIfPresent(ActionColor.self, forKey: .color) ?? .gray
        switch try c.decode(String.self, forKey: .type) {
        case "builtin": kind = .builtin(try c.decode(Builtin.self, forKey: .builtin))
        case "shortcut": kind = .shortcut(name: try c.decode(String.self, forKey: .name))
        case "open": kind = .open(target: try c.decode(String.self, forKey: .target))
        case "shell": kind = .shell(command: try c.decode(String.self, forKey: .command))
        case let other:
            throw DecodingError.dataCorruptedError(
                forKey: .type, in: c, debugDescription: "unknown action type \(other)")
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(label, forKey: .label)
        try c.encode(icon, forKey: .icon)
        try c.encode(color, forKey: .color)
        switch kind {
        case .builtin(let builtin):
            try c.encode("builtin", forKey: .type)
            try c.encode(builtin, forKey: .builtin)
        case .shortcut(let name):
            try c.encode("shortcut", forKey: .type)
            try c.encode(name, forKey: .name)
        case .open(let target):
            try c.encode("open", forKey: .type)
            try c.encode(target, forKey: .target)
        case .shell(let command):
            try c.encode("shell", forKey: .type)
            try c.encode(command, forKey: .command)
        }
    }

    static func == (a: QuickAction, b: QuickAction) -> Bool {
        a.label == b.label && a.icon == b.icon && a.color == b.color && a.kind == b.kind
    }
}

struct DeviceSettings: Codable, Equatable {
    var flip: Bool
    var navTabs: Bool
    var navDots: Bool
    var navHold: Bool
    var offIdle: Bool
    var offSleep: Bool
    var offOffline: Bool
}

struct BridgeStatus: Codable, Equatable {
    var connected: Bool
    var port: String?
    var firmware: String?
    var bridgeVersion: String
    var configPath: String
    var configError: String?
    var logPath: String
    var focusSessionsToday: Int
}
