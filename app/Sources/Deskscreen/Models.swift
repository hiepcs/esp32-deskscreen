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

/// One step of a multi-action.
enum Step: Equatable, Codable, Identifiable {
    case builtin(Builtin)
    case shortcut(name: String)
    case open(target: String)
    case shell(command: String)
    case hotkey(keys: String, app: String)
    case wait(ms: Int)

    var id: String { "\(self)" }

    enum Tag: String, CaseIterable, Identifiable {
        case builtin, shortcut, open, shell, hotkey, wait
        var id: String { rawValue }
        var title: String {
            switch self {
            case .builtin: "Built-in"
            case .shortcut: "Shortcut"
            case .open: "Open app / URL"
            case .shell: "Shell command"
            case .hotkey: "Hotkey"
            case .wait: "Wait"
            }
        }
    }

    var tag: Tag {
        switch self {
        case .builtin: .builtin
        case .shortcut: .shortcut
        case .open: .open
        case .shell: .shell
        case .hotkey: .hotkey
        case .wait: .wait
        }
    }

    static func empty(_ tag: Tag) -> Step {
        switch tag {
        case .builtin: .builtin(.playPause)
        case .shortcut: .shortcut(name: "")
        case .open: .open(target: "")
        case .shell: .shell(command: "")
        case .hotkey: .hotkey(keys: "", app: "")
        case .wait: .wait(ms: 500)
        }
    }

    enum CodingKeys: String, CodingKey { case type, builtin, name, target, command, keys, app, ms }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decode(String.self, forKey: .type) {
        case "builtin": self = .builtin(try c.decode(Builtin.self, forKey: .builtin))
        case "shortcut": self = .shortcut(name: try c.decode(String.self, forKey: .name))
        case "open": self = .open(target: try c.decode(String.self, forKey: .target))
        case "shell": self = .shell(command: try c.decode(String.self, forKey: .command))
        case "hotkey": self = .hotkey(keys: try c.decode(String.self, forKey: .keys),
                                      app: try c.decodeIfPresent(String.self, forKey: .app) ?? "")
        case "wait": self = .wait(ms: try c.decode(Int.self, forKey: .ms))
        case let other:
            throw DecodingError.dataCorruptedError(forKey: .type, in: c, debugDescription: "unknown step \(other)")
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .builtin(let b): try c.encode("builtin", forKey: .type); try c.encode(b, forKey: .builtin)
        case .shortcut(let n): try c.encode("shortcut", forKey: .type); try c.encode(n, forKey: .name)
        case .open(let t): try c.encode("open", forKey: .type); try c.encode(t, forKey: .target)
        case .shell(let cmd): try c.encode("shell", forKey: .type); try c.encode(cmd, forKey: .command)
        case .hotkey(let k, let a):
            try c.encode("hotkey", forKey: .type); try c.encode(k, forKey: .keys)
            if !a.isEmpty { try c.encode(a, forKey: .app) }
        case .wait(let ms): try c.encode("wait", forKey: .type); try c.encode(ms, forKey: .ms)
        }
    }
}

enum ActionKind: Equatable {
    case builtin(Builtin)
    case shortcut(name: String)
    case open(target: String)
    case shell(command: String)
    case hotkey(keys: String, app: String)
    case multi(steps: [Step])
    case folder(actions: [QuickAction])
    case none

    enum Tag: String, CaseIterable, Identifiable {
        case builtin, shortcut, open, shell, hotkey, multi, folder, none
        var id: String { rawValue }
        var title: String {
            switch self {
            case .builtin: "Built-in"
            case .shortcut: "Shortcut"
            case .open: "Open app / URL"
            case .shell: "Shell command"
            case .hotkey: "Hotkey"
            case .multi: "Multi-action"
            case .folder: "Folder"
            case .none: "Nothing (display only)"
            }
        }
    }

    var tag: Tag {
        switch self {
        case .builtin: .builtin
        case .shortcut: .shortcut
        case .open: .open
        case .shell: .shell
        case .hotkey: .hotkey
        case .multi: .multi
        case .folder: .folder
        case .none: .none
        }
    }

    static func empty(_ tag: Tag) -> ActionKind {
        switch tag {
        case .builtin: .builtin(.playPause)
        case .shortcut: .shortcut(name: "")
        case .open: .open(target: "")
        case .shell: .shell(command: "")
        case .hotkey: .hotkey(keys: "", app: "")
        case .multi: .multi(steps: [.open(target: "")])
        case .folder: .folder(actions: [])
        case .none: .none
        }
    }
}

/// What the Mic button mutes (bridge: config::Mute).
enum MuteTarget: Equatable, Codable, Hashable {
    case system, slack, zoom, teams, chime
    case custom(keys: String, app: String)

    enum Choice: String, CaseIterable, Identifiable {
        case system, slack, zoom, teams, chime, custom
        var id: String { rawValue }
        var title: String {
            switch self {
            case .system: "The Mac's whole microphone"
            case .slack: "Slack huddle (⌘⇧Space)"
            case .zoom: "Zoom (⌘⇧A)"
            case .teams: "Microsoft Teams (⌘⇧M)"
            case .chime: "Amazon Chime (⌘Y)"
            case .custom: "Another app (custom shortcut)"
            }
        }
    }

    var choice: Choice {
        switch self {
        case .system: .system
        case .slack: .slack
        case .zoom: .zoom
        case .teams: .teams
        case .chime: .chime
        case .custom: .custom
        }
    }

    static func from(_ choice: Choice) -> MuteTarget {
        switch choice {
        case .system: .system
        case .slack: .slack
        case .zoom: .zoom
        case .teams: .teams
        case .chime: .chime
        case .custom: .custom(keys: "", app: "")
        }
    }

    enum CodingKeys: String, CodingKey { case target, keys, app }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decode(String.self, forKey: .target) {
        case "slack": self = .slack
        case "zoom": self = .zoom
        case "teams": self = .teams
        case "chime": self = .chime
        case "custom": self = .custom(keys: try c.decode(String.self, forKey: .keys),
                                      app: try c.decode(String.self, forKey: .app))
        default: self = .system
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .system: try c.encode("system", forKey: .target)
        case .slack: try c.encode("slack", forKey: .target)
        case .zoom: try c.encode("zoom", forKey: .target)
        case .teams: try c.encode("teams", forKey: .target)
        case .chime: try c.encode("chime", forKey: .target)
        case .custom(let keys, let app):
            try c.encode("custom", forKey: .target)
            try c.encode(keys, forKey: .keys)
            try c.encode(app, forKey: .app)
        }
    }
}

struct Live: Codable, Equatable {
    var command: String
    var everySecs: Int = 10
}

struct QuickAction: Codable, Equatable, Identifiable {
    /// Local identity for SwiftUI lists; not stored.
    var id = UUID()
    var label: String
    var icon: String
    var color: ActionColor
    var live: Live?
    /// Mic button only; nil = the Mac's whole microphone.
    var mute: MuteTarget?
    var kind: ActionKind

    static let maxLabel = 16
    static let maxTop = 9
    static let maxInFolder = 8
    /// `icon` prefix for a picture in the images folder (made by ImageStore).
    static let imagePrefix = "image:"

    /// The images-folder file name, if this button shows a custom image.
    var imageFile: String? {
        icon.hasPrefix(Self.imagePrefix) ? String(icon.dropFirst(Self.imagePrefix.count)) : nil
    }
    /// `icon` value meaning "the real icon of the app this button opens".
    static let appIcon = "app"

    /// The app whose icon this button shows, if it uses the app icon.
    var iconApp: URL? {
        guard icon == Self.appIcon, case .open(let target) = kind else { return nil }
        return AppPicker.app(at: target)
    }

    enum CodingKeys: String, CodingKey {
        case label, icon, color, live, mute, type, builtin, name, target, command, keys, app, steps, actions
    }

    init(label: String, icon: String, color: ActionColor, kind: ActionKind, live: Live? = nil) {
        self.label = label
        self.icon = icon
        self.color = color
        self.kind = kind
        self.live = live
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        label = try c.decode(String.self, forKey: .label)
        icon = try c.decode(String.self, forKey: .icon)
        color = try c.decodeIfPresent(ActionColor.self, forKey: .color) ?? .gray
        live = try c.decodeIfPresent(Live.self, forKey: .live)
        mute = try c.decodeIfPresent(MuteTarget.self, forKey: .mute)
        switch try c.decode(String.self, forKey: .type) {
        case "builtin": kind = .builtin(try c.decode(Builtin.self, forKey: .builtin))
        case "shortcut": kind = .shortcut(name: try c.decode(String.self, forKey: .name))
        case "open": kind = .open(target: try c.decode(String.self, forKey: .target))
        case "shell": kind = .shell(command: try c.decode(String.self, forKey: .command))
        case "hotkey": kind = .hotkey(keys: try c.decode(String.self, forKey: .keys),
                                      app: try c.decodeIfPresent(String.self, forKey: .app) ?? "")
        case "multi": kind = .multi(steps: try c.decode([Step].self, forKey: .steps))
        case "folder": kind = .folder(actions: try c.decodeIfPresent([QuickAction].self, forKey: .actions) ?? [])
        case "none": kind = .none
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
        try c.encodeIfPresent(live, forKey: .live)
        if let mute, mute != .system { try c.encode(mute, forKey: .mute) }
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
        case .hotkey(let keys, let app):
            try c.encode("hotkey", forKey: .type)
            try c.encode(keys, forKey: .keys)
            if !app.isEmpty { try c.encode(app, forKey: .app) }
        case .multi(let steps):
            try c.encode("multi", forKey: .type)
            try c.encode(steps, forKey: .steps)
        case .folder(let actions):
            try c.encode("folder", forKey: .type)
            try c.encode(actions, forKey: .actions)
        case .none:
            try c.encode("none", forKey: .type)
        }
    }

    static func == (a: QuickAction, b: QuickAction) -> Bool {
        a.label == b.label && a.icon == b.icon && a.color == b.color && a.live == b.live
            && (a.mute ?? .system) == (b.mute ?? .system) && a.kind == b.kind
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
    var accessibility: Bool?
}

extension Config {
    /// The buttons of the folder at `path` (indices from the top grid).
    func actions(at path: [Int]) -> [QuickAction] {
        var list = actions
        for index in path {
            guard list.indices.contains(index), case .folder(let inner) = list[index].kind else { return [] }
            list = inner
        }
        return list
    }

    mutating func setActions(_ new: [QuickAction], at path: [Int]) {
        actions = Self.replacing(actions, path[...], with: new)
    }

    private static func replacing(_ list: [QuickAction], _ path: ArraySlice<Int>, with new: [QuickAction]) -> [QuickAction] {
        guard let first = path.first else { return new }
        var list = list
        guard list.indices.contains(first), case .folder(let inner) = list[first].kind else { return list }
        list[first].kind = .folder(actions: replacing(inner, path.dropFirst(), with: new))
        return list
    }

    /// The folder labels along `path`, for a breadcrumb.
    func folderNames(_ path: [Int]) -> [String] {
        var names: [String] = []
        for depth in path.indices {
            let level = actions(at: Array(path[..<depth]))
            guard level.indices.contains(path[depth]) else { break }
            names.append(level[path[depth]].label)
        }
        return names
    }
}
