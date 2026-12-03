import AppKit
import SwiftUI

struct DeskscreenApp: App {
    @StateObject private var store = Store()

    init() {
        Icons.registerFont()
    }

    var body: some Scene {
        Window("Deskscreen", id: "main") {
            ContentView()
                .environmentObject(store)
                .frame(minWidth: 820, minHeight: 560)
                .onAppear { store.start() }
        }
        .windowResizability(.contentMinSize)
    }
}

enum SidebarItem: String, CaseIterable, Identifiable {
    case actions, focus, screen, status
    var id: String { rawValue }

    var title: String {
        switch self {
        case .actions: "Quick actions"
        case .focus: "Focus timer"
        case .screen: "Screen"
        case .status: "Status"
        }
    }

    var symbol: String {
        switch self {
        case .actions: "square.grid.3x3.fill"
        case .focus: "timer"
        case .screen: "display"
        case .status: "info.circle"
        }
    }
}

struct ContentView: View {
    @EnvironmentObject private var store: Store
    @StateObject private var section: Local<SidebarItem?>

    init(initial: SidebarItem = .actions) {
        _section = StateObject(wrappedValue: Local(initial))
    }

    var body: some View {
        NavigationSplitView {
            List(SidebarItem.allCases, selection: $section.value) { item in
                Label(item.title, systemImage: item.symbol).tag(item)
            }
            .navigationSplitViewColumnWidth(190)
            .safeAreaInset(edge: .bottom) { ConnectionBadge().padding(12) }
        } detail: {
            VStack(spacing: 0) {
                if let problem = store.problem {
                    ProblemBanner(text: problem) { store.problem = nil }
                }
                switch section.value ?? .actions {
                case .actions: QuickActionsView()
                case .focus: FocusView()
                case .screen: ScreenView()
                case .status: StatusView()
                }
            }
            .navigationTitle((section.value ?? .actions).title)
        }
    }
}

struct ConnectionBadge: View {
    @EnvironmentObject private var store: Store

    var body: some View {
        HStack(spacing: 8) {
            Circle().fill(color).frame(width: 8, height: 8)
            Text(text).font(.callout).foregroundStyle(.secondary)
            Spacer()
        }
    }

    private var color: Color {
        store.screenConnected ? .green : store.bridgeRunning ? .orange : .red
    }

    private var text: String {
        store.screenConnected ? "Screen connected"
            : store.bridgeRunning ? "Screen not connected" : "Bridge not running"
    }
}

struct ProblemBanner: View {
    let text: String
    let dismiss: () -> Void

    var body: some View {
        HStack {
            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.yellow)
            Text(text).textSelection(.enabled)
            Spacer()
            Button("Dismiss", action: dismiss).buttonStyle(.borderless)
        }
        .padding(10)
        .background(.yellow.opacity(0.12))
    }
}

/// Shown where a view needs the bridge but it isn't reachable.
struct BridgeNeeded: View {
    @EnvironmentObject private var store: Store

    var body: some View {
        ContentUnavailableView {
            Label("deskscreen-bridge isn't running", systemImage: "bolt.horizontal.circle")
        } description: {
            Text("The bridge connects this Mac to the screen and stores the configuration.")
        } actions: {
            Button("Start bridge") { store.startBridge() }
                .disabled(store.busy)
        }
    }
}
