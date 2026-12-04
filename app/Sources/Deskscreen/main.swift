import AppKit
import SwiftUI

// `Deskscreen --snapshot DIR` renders each section to DIR/<section>.png and
// exits (a development aid; it needs no screen-recording permission).
if let flag = CommandLine.arguments.firstIndex(of: "--snapshot"),
   CommandLine.arguments.indices.contains(flag + 1) {
    let directory = URL(fileURLWithPath: CommandLine.arguments[flag + 1])
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    Task { @MainActor in
        await Snapshots.render(to: directory)
        exit(0)
    }
    app.run()
} else {
    DeskscreenApp.main()
}

@MainActor
enum Snapshots {
    static func render(to directory: URL) async {
        Icons.registerFont()
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let store = Store()
        await store.refresh()
        for item in SidebarItem.allCases {
            let size = NSSize(width: 900, height: 600)
            let host = NSHostingView(rootView: ContentView(initial: item)
                .environmentObject(store)
                .frame(width: size.width, height: size.height))
            let window = NSWindow(contentRect: NSRect(origin: .zero, size: size),
                                  styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = host
            window.setFrameOrigin(NSPoint(x: -4000, y: -4000))
            window.orderFrontRegardless()
            try? await Task.sleep(for: .milliseconds(800))
            host.layoutSubtreeIfNeeded()
            guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { continue }
            host.cacheDisplay(in: host.bounds, to: rep)
            let url = directory.appendingPathComponent("\(item.rawValue).png")
            try? rep.representation(using: .png, properties: [:])?.write(to: url)
            print(url.path)
            window.close()
        }
        // The editor with the first "open" button selected.
        if let index = store.config?.actions.firstIndex(where: { if case .open = $0.kind { true } else { false } }) {
            await render(QuickActionsView(initialSelection: index).environmentObject(store),
                         to: directory.appendingPathComponent("actions-open.png"))
        }
    }

    static func render(_ view: some View, to url: URL) async {
        let size = NSSize(width: 710, height: 600)
        let host = NSHostingView(rootView: view.frame(width: size.width, height: size.height))
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size),
                              styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        window.setFrameOrigin(NSPoint(x: -4000, y: -4000))
        window.orderFrontRegardless()
        try? await Task.sleep(for: .milliseconds(800))
        host.layoutSubtreeIfNeeded()
        if let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) {
            host.cacheDisplay(in: host.bounds, to: rep)
            try? rep.representation(using: .png, properties: [:])?.write(to: url)
            print(url.path)
        }
        window.close()
    }
}
