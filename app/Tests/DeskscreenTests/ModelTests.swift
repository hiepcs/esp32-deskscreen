import Foundation
import AppKit
import Testing
@testable import Deskscreen

/// The bridge's JSON for a config (serde, snake_case).
private let bridgeJSON = """
{"actions":[
  {"label":"Mic","icon":"mic","color":"gray","type":"builtin","builtin":"mic_mute"},
  {"label":"DND","icon":"do_not_disturb_on","color":"purple","type":"shortcut","name":"deskscreen dnd toggle"},
  {"label":"Octave","icon":"music_note","color":"pink","type":"open","target":"Octave"},
  {"label":"Deploy","icon":"rocket_launch","color":"orange","type":"shell","command":"make deploy"}
],
"focus":{"focus_minutes":25,"choices":[15,25,50],"short_break_minutes":5,"long_break_minutes":15,
         "rounds_before_long_break":4,"on_start_shortcut":"Work mode","on_end_shortcut":""}}
"""

@Test func decodesBridgeConfig() throws {
    let config = try BridgeClient.decoder.decode(Config.self, from: Data(bridgeJSON.utf8))
    #expect(config.actions.count == 4)
    #expect(config.actions[0].kind == .builtin(.micMute))
    #expect(config.actions[1].kind == .shortcut(name: "deskscreen dnd toggle"))
    #expect(config.actions[2].kind == .open(target: "Octave"))
    #expect(config.actions[3].kind == .shell(command: "make deploy"))
    #expect(config.actions[3].color == .orange)
    #expect(config.focus.roundsBeforeLongBreak == 4)
    #expect(config.focus.onStartShortcut == "Work mode")
    #expect(config.focus.onEndShortcut == "")
}

@Test func encodesTheBridgeShape() throws {
    let config = try BridgeClient.decoder.decode(Config.self, from: Data(bridgeJSON.utf8))
    let encoded = try BridgeClient.encoder.encode(config)
    let object = try #require(try JSONSerialization.jsonObject(with: encoded) as? [String: Any])
    let focus = try #require(object["focus"] as? [String: Any])
    #expect(focus["rounds_before_long_break"] as? Int == 4)
    #expect(focus["dnd_on_shortcut"] == nil)
    #expect(focus["on_start_shortcut"] as? String == "Work mode")
    let first = try #require((object["actions"] as? [[String: Any]])?.first)
    #expect(first["type"] as? String == "builtin")
    #expect(first["builtin"] as? String == "mic_mute")
    #expect(first["id"] == nil)
    #expect(try BridgeClient.decoder.decode(Config.self, from: encoded) == config)
}

@Test func decodesStatusAndSettings() throws {
    let status = try BridgeClient.decoder.decode(BridgeStatus.self, from: Data("""
    {"bridge_version":"0.1.0","config_error":null,"config_path":"/c","connected":true,
     "firmware":"0.2.0","focus_sessions_today":1,"log_path":"/l","port":"/dev/cu.x"}
    """.utf8))
    #expect(status.connected)
    #expect(status.focusSessionsToday == 1)
    let settings = try BridgeClient.decoder.decode(DeviceSettings.self, from: Data("""
    {"flip":true,"nav_tabs":true,"nav_dots":false,"nav_hold":true,"off_idle":false,"off_offline":true,"off_sleep":false}
    """.utf8))
    #expect(settings == DeviceSettings(flip: true, navTabs: true, navDots: false, navHold: true,
                                       offIdle: false, offSleep: false, offOffline: true))
}

@Test func parsesIconTable() {
    let icons = Icons.parse("mic\te31d\ncheck\te668\nbad line\n")
    #expect(icons.map(\.name) == ["mic", "check"])
    #expect(icons[0].glyph == "\u{e31d}")
}

@Test func identityIsNotPartOfEquality() {
    let a = QuickAction(label: "A", icon: "mic", color: .gray, kind: .builtin(.micMute))
    let b = QuickAction(label: "A", icon: "mic", color: .gray, kind: .builtin(.micMute))
    #expect(a.id != b.id)
    #expect(a == b)
}

@Test func colorsMatchTheBridgePalette() {
    // bridge/src/config.rs Color::rgb
    #expect(ActionColor.gray.rgb == 0x2C2F34)
    #expect(ActionColor.red.rgb == 0x8C2A2A)
    #expect(ActionColor.allCases.count == 9)
}

@Test func clientReportsNotRunningWithoutASocket() {
    let client = BridgeClient(socketPath: "/tmp/deskscreen-no-such-socket")
    #expect(throws: BridgeError.self) { try client.status() }
}

@Test func appNamesAndLabels() {
    let app = URL(fileURLWithPath: "/Applications/Visual Studio Code.app")
    #expect(AppPicker.name(of: app) == "Visual Studio Code")
    #expect(AppPicker.label(for: app) == "Visual Studio Co")  // 16 characters
    #expect(AppPicker.app(at: "/Applications/Safari.app")?.lastPathComponent == "Safari.app")
    #expect(AppPicker.app(at: "Safari")?.path == "/Applications/Safari.app")
    #expect(AppPicker.app(at: "Calculator")?.path == "/System/Applications/Calculator.app")
    #expect(AppPicker.app(at: "No Such App") == nil)
    #expect(AppPicker.app(at: "~/Downloads") == nil)
    #expect(AppPicker.app(at: "https://example.com") == nil)
}

@Test func choosingAnAppRenamesOnlyDefaultLabels() {
    let safari = URL(fileURLWithPath: "/Applications/Safari.app")
    var fresh = QuickAction(label: "New", icon: "apps", color: .gray, kind: .open(target: ""))
    fresh.open(safari)
    #expect(fresh.label == "Safari")
    #expect(fresh.kind == .open(target: "/Applications/Safari.app"))

    var named = QuickAction(label: "Browse", icon: "language", color: .gray, kind: .open(target: ""))
    named.open(safari)
    #expect(named.label == "Browse")

    #expect(QuickAction.opening(safari).label == "Safari")
    #expect(QuickAction.opening(safari).icon == QuickAction.appIcon)
    #expect(QuickAction.opening(safari).iconApp?.path == "/Applications/Safari.app")

    var glyph = QuickAction(label: "Web", icon: "language", color: .gray, kind: .open(target: ""))
    glyph.open(safari)
    #expect(glyph.icon == "language", "a chosen glyph is kept")
    #expect(QuickAction(label: "Mic", icon: QuickAction.appIcon, color: .gray,
                        kind: .builtin(.micMute)).iconApp == nil)
}

@Test func decodesTheNewKindsFromTheBridge() throws {
    let json = """
    {"actions":[
      {"label":"Dev","icon":"folder","color":"blue","type":"folder","actions":[
        {"label":"Build","icon":"bolt","color":"gray","type":"hotkey","keys":"cmd+b","app":"/Applications/Xcode.app"},
        {"label":"Git","icon":"folder","color":"gray","type":"folder","actions":[]}
      ]},
      {"label":"Day","icon":"rocket_launch","color":"gray","type":"multi","steps":[
        {"type":"open","target":"Slack"},{"type":"wait","ms":500},{"type":"hotkey","keys":"cmd+k"},
        {"type":"builtin","builtin":"play_pause"}
      ]},
      {"label":"Battery","icon":"bolt","color":"gray","type":"none","live":{"command":"pmset -g batt","every_secs":30}},
      {"label":"Cat","icon":"image:img-1.png","color":"gray","type":"none"}
    ],
    "focus":{"focus_minutes":25,"choices":[15,25,50],"short_break_minutes":5,"long_break_minutes":15,
             "rounds_before_long_break":4,"on_start_shortcut":"","on_end_shortcut":""}}
    """
    let config = try BridgeClient.decoder.decode(Config.self, from: Data(json.utf8))
    guard case .folder(let dev) = config.actions[0].kind else { Issue.record("folder"); return }
    #expect(dev[0].kind == .hotkey(keys: "cmd+b", app: "/Applications/Xcode.app"))
    #expect(config.actions[1].kind == .multi(steps: [.open(target: "Slack"), .wait(ms: 500),
                                                     .hotkey(keys: "cmd+k", app: ""), .builtin(.playPause)]))
    #expect(config.actions[2].live == Live(command: "pmset -g batt", everySecs: 30))
    #expect(config.actions[2].kind == .none)
    #expect(config.actions[3].imageFile == "img-1.png")

    // Encodes back to the bridge's shape.
    let encoded = try BridgeClient.encoder.encode(config)
    #expect(try BridgeClient.decoder.decode(Config.self, from: encoded) == config)
    let object = try #require(try JSONSerialization.jsonObject(with: encoded) as? [String: Any])
    let battery = try #require((object["actions"] as? [[String: Any]])?[2])
    #expect((battery["live"] as? [String: Any])?["every_secs"] as? Int == 30)
    let step = try #require(((object["actions"] as? [[String: Any]])?[1]["steps"] as? [[String: Any]])?[2])
    #expect(step["app"] == nil, "empty app is omitted")
}

@Test func editsNestedFolders() {
    let leaf = QuickAction(label: "Pull", icon: "sync", color: .gray, kind: .shell(command: "git pull"))
    let git = QuickAction(label: "Git", icon: "folder", color: .gray, kind: .folder(actions: [leaf]))
    let dev = QuickAction(label: "Dev", icon: "folder", color: .blue, kind: .folder(actions: [git]))
    var config = Config(actions: [dev], focus: Focus(focusMinutes: 25, choices: [25], shortBreakMinutes: 5,
                                                     longBreakMinutes: 15, roundsBeforeLongBreak: 4,
                                                     onStartShortcut: "", onEndShortcut: ""))
    #expect(config.actions(at: [0, 0]).map(\.label) == ["Pull"])
    #expect(config.folderNames([0, 0]) == ["Dev", "Git"])
    #expect(config.actions(at: [0, 0, 0]).isEmpty, "Pull isn't a folder")
    let push = QuickAction(label: "Push", icon: "sync", color: .gray, kind: .shell(command: "git push"))
    config.setActions([leaf, push], at: [0, 0])
    #expect(config.actions(at: [0, 0]).map(\.label) == ["Pull", "Push"])
    #expect(config.actions(at: [0]).map(\.label) == ["Git"], "siblings untouched")
}

@Test func recordsAndShowsShortcuts() {
    let keys = KeyTable.parse("a\t0x00\tA\nreturn\t0x24\t↩\nf5\t0x60\tF5\n")
    #expect(KeyTable.shortcut(code: 0x00, modifiers: [.command, .shift], keys: keys) == "cmd+shift+a")
    #expect(KeyTable.shortcut(code: 0x60, modifiers: [], keys: keys) == "f5")
    #expect(KeyTable.shortcut(code: 0x7F, modifiers: [], keys: keys) == nil)
    #expect(KeyTable.display("cmd+shift+a", keys: keys) == "⌘⇧A")
    #expect(KeyTable.display("ctrl+option+return", keys: keys) == "⌃⌥↩")
}

@Test func emojiAndImagesBecomeSquarePNGs() throws {
    let icon = try #require(ImageStore.save(emoji: "🚀"))
    #expect(icon.hasPrefix(QuickAction.imagePrefix))
    let file = String(icon.dropFirst(QuickAction.imagePrefix.count))
    let url = ImageStore.directory.appendingPathComponent(file)
    defer { try? FileManager.default.removeItem(at: url) }
    let rep = try #require(NSBitmapImageRep(data: try Data(contentsOf: url)))
    #expect(rep.pixelsWide == 128 && rep.pixelsHigh == 128)
    let centre = try #require(rep.colorAt(x: 64, y: 64))
    #expect(centre.alphaComponent > 0.5, "the emoji is drawn")

    // A wide picture is centre-cropped to a square.
    let wide = NSImage(size: NSSize(width: 300, height: 100))
    wide.lockFocus(); NSColor.red.setFill(); NSRect(x: 0, y: 0, width: 300, height: 100).fill(); wide.unlockFocus()
    let cropped = try #require(ImageStore.save(wide))
    let croppedURL = ImageStore.directory.appendingPathComponent(String(cropped.dropFirst(QuickAction.imagePrefix.count)))
    defer { try? FileManager.default.removeItem(at: croppedURL) }
    let croppedRep = try #require(NSBitmapImageRep(data: try Data(contentsOf: croppedURL)))
    #expect(croppedRep.pixelsWide == 128 && croppedRep.pixelsHigh == 128)
    #expect((croppedRep.colorAt(x: 2, y: 64)?.redComponent ?? 0) > 0.9, "fills edge to edge")
}

@Test func micMuteTargetsRoundTrip() throws {
    let json = """
    [{"label":"Mic","icon":"mic","color":"gray","type":"builtin","builtin":"mic_mute","mute":{"target":"slack"}},
     {"label":"Mic2","icon":"mic","color":"gray","type":"builtin","builtin":"mic_mute",
      "mute":{"target":"custom","keys":"cmd+d","app":"/Applications/Google Chrome.app"}},
     {"label":"Mic","icon":"mic","color":"gray","type":"builtin","builtin":"mic_mute"}]
    """
    let actions = try BridgeClient.decoder.decode([QuickAction].self, from: Data(json.utf8))
    #expect(actions[0].mute == .slack)
    #expect(actions[1].mute == .custom(keys: "cmd+d", app: "/Applications/Google Chrome.app"))
    #expect(actions[2].mute == nil)
    let back = try JSONSerialization.jsonObject(with: BridgeClient.encoder.encode(actions)) as? [[String: Any]]
    #expect((back?[0]["mute"] as? [String: Any])?["target"] as? String == "slack")
    #expect(back?[2]["mute"] == nil, "system is the default and isn't written")
    var system = actions[0]
    system.mute = .system
    #expect(system == actions[2], "system and nil are the same")
}
