import AppKit
import Foundation

/// App state, kept in sync with deskscreen-bridge. Edits to `config` are sent
/// to the bridge shortly after the last change.
@MainActor
final class Store: ObservableObject {
    @Published private(set) var status: BridgeStatus?
    @Published private(set) var settings: DeviceSettings?
    @Published var config: Config? {
        didSet { if !applyingRemote, config != oldValue { scheduleSave() } }
    }
    /// Last error from the bridge (e.g. a config it refused).
    @Published var problem: String?
    @Published private(set) var busy = false
    /// The user's Shortcuts, once loaded.
    @Published private(set) var shortcuts: [String]?

    private let client = BridgeClient()
    private var applyingRemote = false
    private var pendingSave: Task<Void, Never>?
    private var poller: Task<Void, Never>?
    /// Set by Grant: macOS applies an Accessibility grant to a process only when
    /// it starts, so the bridge is restarted once you come back from Settings.
    private var awaitingAccessibility = false
    private var activationObserver: NSObjectProtocol?

    var bridgeRunning: Bool { status != nil }
    var screenConnected: Bool { status?.connected == true }

    func start() {
        guard poller == nil else { return }
        activationObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.cameBackToApp() }
        }
        poller = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refresh()
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    func refresh() async {
        let client = self.client
        let needsConfig = pendingSave == nil
        let result = await Task.detached { () -> (BridgeStatus?, DeviceSettings?, Config?) in
            guard let status = try? client.status() else { return (nil, nil, nil) }
            let settings = (try? client.settings()) ?? nil
            let config = needsConfig ? try? client.config() : nil
            return (status, settings, config)
        }.value
        status = result.0
        settings = result.1
        // Pick up edits made elsewhere (config.toml by hand), unless ours are pending.
        if let remote = result.2, pendingSave == nil, remote != config {
            applyingRemote = true
            config = remote
            applyingRemote = false
        }
    }

    private func scheduleSave() {
        pendingSave?.cancel()
        pendingSave = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled, let self, let config = self.config else { return }
            let client = self.client
            let error = await Task.detached { () -> String? in
                do {
                    try client.setConfig(config)
                    return nil
                } catch {
                    return error.localizedDescription
                }
            }.value
            self.problem = error
            self.pendingSave = nil
        }
    }

    func setSetting(_ key: String, _ value: Bool) {
        guard var current = settings else { return }
        switch key {
        case "flip": current.flip = value
        case "nav_tabs": current.navTabs = value
        case "nav_dots": current.navDots = value
        case "nav_hold": current.navHold = value
        case "off_idle": current.offIdle = value
        case "off_sleep": current.offSleep = value
        case "off_offline": current.offOffline = value
        default: return
        }
        settings = current  // optimistic; the next poll confirms
        let client = self.client
        Task.detached {
            var message: String?
            do {
                try client.setSettings([key: value])
            } catch {
                message = error.localizedDescription
            }
            let problem = message
            await MainActor.run { [weak self] in self?.problem = problem }
        }
    }

    func loadShortcuts() {
        let client = self.client
        Task {
            let names = await Task.detached { try? client.shortcuts() }.value
            self.shortcuts = names
        }
    }

    // MARK: - Bridge process

    func startBridge() {
        run("Starting the bridge…") { try BridgeControl.start() }
    }

    func restartBridge() {
        let client = self.client
        run("Restarting the bridge…") { try client.restart() }
    }

    private func run(_ what: String, _ work: @escaping @Sendable () throws -> Void) {
        busy = true
        Task {
            let error = await Task.detached { () -> String? in
                do {
                    try work()
                    return nil
                } catch {
                    return error.localizedDescription
                }
            }.value
            problem = error
            try? await Task.sleep(for: .seconds(2))
            await refresh()
            busy = false
        }
    }

    /// Hotkeys need Accessibility for the bridge: show macOS's prompt and the
    /// System Settings pane where it's switched on.
    private func cameBackToApp() {
        guard awaitingAccessibility else { return }
        awaitingAccessibility = false
        if status?.accessibility == false { restartBridge() }
    }

    func grantAccessibility() {
        awaitingAccessibility = true
        let client = self.client
        run("Asking for Accessibility…") { try client.requestAccessibility() }
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
            NSWorkspace.shared.open(url)
        }
    }

    func openLog() {
        guard let path = status?.logPath else { return }
        NSWorkspace.shared.open(URL(fileURLWithPath: path))
    }

    func revealConfig() {
        let path = status?.configPath
            ?? BridgeClient.supportDirectory.appendingPathComponent("config.toml").path
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
    }
}
