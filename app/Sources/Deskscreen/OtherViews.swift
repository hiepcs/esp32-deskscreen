import AppKit
import SwiftUI

struct FocusView: View {
    @EnvironmentObject private var store: Store

    var body: some View {
        if store.config == nil {
            BridgeNeeded()
        } else {
            Form {
                Section("Lengths") {
                    minutes("Focus (default)", \.focusMinutes)
                    LabeledContent("Choices on the screen") {
                        TextField("", text: choicesText, prompt: Text("15, 25, 50"))
                            .frame(width: 140)
                            .multilineTextAlignment(.trailing)
                    }
                    minutes("Short break", \.shortBreakMinutes)
                    minutes("Long break", \.longBreakMinutes)
                    Stepper(value: focusBinding(\.roundsBeforeLongBreak), in: 1...12) {
                        LabeledContent("Rounds before a long break",
                                       value: "\(store.config?.focus.roundsBeforeLongBreak ?? 4)")
                    }
                }
                Section {
                    shortcutPicker("When focus starts or resumes", \.onStartShortcut)
                    shortcutPicker("When focus pauses, ends or stops", \.onEndShortcut)
                    HStack {
                        Button("Refresh list") { store.loadShortcuts() }
                        Button("Open Shortcuts") {
                            NSWorkspace.shared.open(URL(fileURLWithPath: "/System/Applications/Shortcuts.app"))
                        }
                    }
                } header: {
                    Text("Run a Shortcut")
                } footer: {
                    Text("""
                    Runs one of your Shortcuts from the Shortcuts app on the Mac, \
                    only for focus sessions (not breaks). For example, a shortcut with \
                    Set Focus → Do Not Disturb → On, and another that turns it off.
                    """)
                    .foregroundStyle(.secondary)
                }
                Section {
                    LabeledContent("Focus sessions today", value: "\(store.status?.focusSessionsToday ?? 0)")
                }
            }
            .formStyle(.grouped)
        }
    }

    private func shortcutPicker(_ title: String, _ key: WritableKeyPath<Focus, String>) -> some View {
        let current = store.config?.focus[keyPath: key] ?? ""
        let names = store.shortcuts ?? []
        return Picker(title, selection: focusBinding(key)) {
            Text("None").tag("")
            if !current.isEmpty && !names.contains(current) {
                Text("\(current) (not found)").tag(current)
            }
            ForEach(names, id: \.self) { Text($0).tag($0) }
        }
        .onAppear { if store.shortcuts == nil { store.loadShortcuts() } }
    }

    private func focusBinding<T>(_ key: WritableKeyPath<Focus, T>) -> Binding<T> {
        Binding {
            store.config![keyPath: (\Config.focus).appending(path: key)]
        } set: { value in
            store.config?[keyPath: (\Config.focus).appending(path: key)] = value
        }
    }

    private func minutes(_ title: String, _ key: WritableKeyPath<Focus, Int>) -> some View {
        Stepper(value: focusBinding(key), in: 1...180) {
            LabeledContent(title, value: "\(store.config?.focus[keyPath: key] ?? 0) min")
        }
    }

    private var choicesText: Binding<String> {
        Binding {
            (store.config?.focus.choices ?? []).map(String.init).joined(separator: ", ")
        } set: { text in
            let values = text.split(whereSeparator: { $0 == "," || $0 == " " })
                .compactMap { Int($0) }
                .filter { (1...180).contains($0) }
            if !values.isEmpty { store.config?.focus.choices = Array(values.prefix(4)) }
        }
    }
}

struct ScreenView: View {
    @EnvironmentObject private var store: Store

    var body: some View {
        Form {
            Section {
                toggle("Flip screen", "Turn the picture upside down, for mounting it that way.", "flip", \.flip)
            }
            Section {
                toggle("Tab bar", "Page icons along the bottom of the screen.", "nav_tabs", \.navTabs)
                toggle("Tap page dots", "Tap a dot to jump to its page (when the tab bar is off).",
                       "nav_dots", \.navDots)
                toggle("Hold for page picker", "Press anywhere for a moment to choose a page.",
                       "nav_hold", \.navHold)
            } header: {
                Text("Changing pages")
            } footer: {
                Text("A quick sideways flick anywhere always changes page.")
                    .foregroundStyle(.secondary)
            }
            Section {
                toggle("When idle", "After 10 minutes with nothing playing.", "off_idle", \.offIdle)
                toggle("With the Mac's display", "When the Mac's display goes to sleep.", "off_sleep", \.offSleep)
                toggle("When offline", "30 seconds after losing the Mac.", "off_offline", \.offOffline)
            } header: {
                Text("Turn the screen off")
            } footer: {
                Text("A running focus timer keeps the screen on, except when the Mac's display sleeps.")
                    .foregroundStyle(.secondary)
            }
            if store.settings == nil {
                Text(store.bridgeRunning
                     ? "Connect the screen to change these. They're stored on the screen itself."
                     : "Start the bridge to change these.")
                    .foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .disabled(store.settings == nil)
    }

    private func toggle(_ title: String, _ detail: String, _ key: String,
                        _ path: KeyPath<DeviceSettings, Bool>) -> some View {
        Toggle(isOn: Binding {
            store.settings?[keyPath: path] ?? false
        } set: { store.setSetting(key, $0) }) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                Text(detail).font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}

struct StatusView: View {
    @EnvironmentObject private var store: Store

    private var accessibilityText: String {
        switch store.status?.accessibility {
        case true: "Allowed"
        case false: "Not allowed"
        default: "Unknown"
        }
    }

    var body: some View {
        Form {
            Section("Bridge") {
                LabeledContent("State", value: store.bridgeRunning ? "Running" : "Not running")
                if let status = store.status {
                    LabeledContent("Version", value: status.bridgeVersion)
                }
                HStack {
                    if store.bridgeRunning {
                        Button("Restart bridge") { store.restartBridge() }
                    } else {
                        Button("Start bridge") { store.startBridge() }
                    }
                    Button("Open log") { store.openLog() }.disabled(!store.bridgeRunning)
                    if store.busy { ProgressView().controlSize(.small) }
                }
                .disabled(store.busy)
            }
            Section {
                LabeledContent("Accessibility", value: accessibilityText)
                if store.status?.accessibility == false {
                    Button("Grant Accessibility…") { store.grantAccessibility() }
                }
            } header: {
                Text("Hotkeys")
            } footer: {
                Text("Hotkey buttons press keys on this Mac, which macOS only allows after you switch on deskscreen-bridge in System Settings → Privacy & Security → Accessibility.")
                    .foregroundStyle(.secondary)
            }
            Section("Screen") {
                LabeledContent("State", value: store.screenConnected ? "Connected" : "Not connected")
                if let port = store.status?.port {
                    LabeledContent("Port", value: port)
                }
                if let firmware = store.status?.firmware {
                    LabeledContent("Firmware", value: firmware)
                }
            }
            Section("Configuration") {
                LabeledContent("File", value: store.status?.configPath ?? "—")
                if let error = store.status?.configError {
                    Label("The file has an error, so defaults are in use: \(error)",
                          systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                }
                Button("Show in Finder") { store.revealConfig() }
            }
        }
        .formStyle(.grouped)
    }
}
