import AppKit
import UniformTypeIdentifiers

/// Choosing a Mac app for an "open" button.
enum AppPicker {
    /// Shows the standard Open panel in /Applications.
    @MainActor
    static func choose() -> URL? {
        let panel = NSOpenPanel()
        panel.directoryURL = URL(fileURLWithPath: "/Applications")
        panel.allowedContentTypes = [.application]
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.prompt = "Choose"
        panel.message = "Choose the app this button opens"
        return panel.runModal() == .OK ? panel.url : nil
    }

    /// "Visual Studio Code.app" → "Visual Studio Code".
    static func name(of url: URL) -> String {
        url.deletingPathExtension().lastPathComponent
    }

    /// The app's name, cut to fit a screen button.
    static func label(for url: URL) -> String {
        String(name(of: url).prefix(QuickAction.maxLabel))
    }

    /// The app an "open" target refers to: an .app path, or an app name that
    /// `open -a` would find in the usual Applications folders.
    static func app(at target: String) -> URL? {
        let trimmed = target.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, !trimmed.contains("://") else { return nil }
        let path = (trimmed as NSString).expandingTildeInPath
        if path.hasSuffix(".app") {
            return FileManager.default.fileExists(atPath: path) ? URL(fileURLWithPath: path) : nil
        }
        guard !path.hasPrefix("/") else { return nil }
        let folders = ["/Applications", "/System/Applications", "/System/Applications/Utilities",
                       (("~/Applications") as NSString).expandingTildeInPath]
        return folders.lazy
            .map { URL(fileURLWithPath: $0).appendingPathComponent("\(trimmed).app") }
            .first { FileManager.default.fileExists(atPath: $0.path) }
    }

    static func icon(for url: URL) -> NSImage {
        NSWorkspace.shared.icon(forFile: url.path)
    }
}

extension QuickAction {
    /// A new button that opens `app`.
    static func opening(_ app: URL) -> QuickAction {
        QuickAction(label: AppPicker.label(for: app), icon: QuickAction.appIcon, color: .gray,
                    kind: .open(target: app.path))
    }

    /// Point this button at `app`, renaming it unless it was already given its own label.
    mutating func open(_ app: URL) {
        let previous: String? = if case .open(let target) = kind, let old = AppPicker.app(at: target) {
            AppPicker.label(for: old)
        } else { nil }
        if label.isEmpty || label == "New" || label == previous {
            label = AppPicker.label(for: app)
        }
        kind = .open(target: app.path)
        if icon == "apps" { icon = Self.appIcon }
    }
}
