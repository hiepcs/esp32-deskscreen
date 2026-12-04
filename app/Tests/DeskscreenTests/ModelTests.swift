import Foundation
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
