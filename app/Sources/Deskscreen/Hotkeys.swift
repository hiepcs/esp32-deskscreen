import AppKit
import SwiftUI

/// Key names and codes shared with the bridge (assets/keys.tsv).
enum KeyTable {
    struct Key {
        let name: String
        let code: UInt16
        let symbol: String
    }

    static let keys: [Key] = {
        guard let url = Bundle.main.url(forResource: "keys", withExtension: "tsv"),
              let text = try? String(contentsOf: url, encoding: .utf8)
        else { return [] }
        return parse(text)
    }()

    static func parse(_ tsv: String) -> [Key] {
        tsv.split(separator: "\n").compactMap { line in
            let parts = line.split(separator: "\t", omittingEmptySubsequences: false)
            guard parts.count >= 3, let code = UInt16(parts[1].dropFirst(2), radix: 16) else { return nil }
            return Key(name: String(parts[0]), code: code, symbol: String(parts[2]))
        }
    }

    /// The bridge's form ("cmd+shift+a") for a key event, or nil for an unknown key.
    static func shortcut(code: UInt16, modifiers: NSEvent.ModifierFlags, keys: [Key] = keys) -> String? {
        guard let key = keys.first(where: { $0.code == code }) else { return nil }
        var parts: [String] = []
        if modifiers.contains(.command) { parts.append("cmd") }
        if modifiers.contains(.control) { parts.append("ctrl") }
        if modifiers.contains(.option) { parts.append("option") }
        if modifiers.contains(.shift) { parts.append("shift") }
        parts.append(key.name)
        return parts.joined(separator: "+")
    }

    /// "cmd+shift+a" → "⌘⇧A".
    static func display(_ shortcut: String, keys: [Key] = keys) -> String {
        let symbols = ["cmd": "⌘", "ctrl": "⌃", "option": "⌥", "shift": "⇧", "fn": "fn "]
        return shortcut.split(separator: "+").map { token in
            let name = token.lowercased()
            return symbols[name] ?? keys.first { $0.name == name }?.symbol ?? String(token)
        }.joined()
    }
}

/// Press "Record", then the shortcut; Esc cancels.
struct HotkeyRecorder: View {
    @Binding var keys: String
    @StateObject private var recording = Local(false)
    @StateObject private var monitor = Local<Any?>(nil)

    var body: some View {
        HStack {
            Text(keys.isEmpty ? "None" : KeyTable.display(keys))
                .font(.system(.body, design: .rounded).weight(.medium))
                .foregroundStyle(keys.isEmpty ? .secondary : .primary)
            Spacer()
            Button(recording.value ? "Press keys… (Esc cancels)" : "Record") {
                recording.value ? stop() : start()
            }
        }
        .onDisappear(perform: stop)
    }

    private func start() {
        recording.value = true
        monitor.value = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            if event.keyCode == 0x35 && event.modifierFlags.intersection([.command, .control, .option, .shift]).isEmpty {
                stop()  // plain Esc: cancel
                return nil
            }
            if let shortcut = KeyTable.shortcut(code: event.keyCode, modifiers: event.modifierFlags) {
                keys = shortcut
                stop()
            }
            return nil
        }
    }

    private func stop() {
        if let token = monitor.value { NSEvent.removeMonitor(token) }
        monitor.value = nil
        recording.value = false
    }
}
