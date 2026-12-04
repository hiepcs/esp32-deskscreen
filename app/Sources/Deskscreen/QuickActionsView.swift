import SwiftUI
import UniformTypeIdentifiers

struct QuickActionsView: View {
    @EnvironmentObject private var store: Store
    @StateObject private var selection: Local<Int?>
    private var selected: Int? { selection.value }

    init(initialSelection: Int? = 0) {
        _selection = StateObject(wrappedValue: Local(initialSelection))
    }

    var body: some View {
        if store.config == nil {
            BridgeNeeded()
        } else {
            HStack(spacing: 0) {
                VStack(alignment: .leading, spacing: 12) {
                    ActionGrid(selected: $selection.value)
                    Text("Click a button to edit it. Drag to reorder. Changes go to the screen right away.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                    Spacer()
                }
                .padding(20)
                .frame(width: 380)
                .frame(maxHeight: .infinity)
                .background(Color(nsColor: .windowBackgroundColor))
                Divider()
                inspector
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    @ViewBuilder private var inspector: some View {
        if let index = selected, let actions = store.config?.actions, actions.indices.contains(index) {
            ActionEditor(action: binding(index)) {
                store.config?.actions.remove(at: index)
                selection.value = nil
            }
            .id(actions[index].id)
        } else {
            ContentUnavailableView("No button selected", systemImage: "hand.tap",
                                   description: Text("Pick a button, or click an empty slot to add one."))
        }
    }

    private func binding(_ index: Int) -> Binding<QuickAction> {
        Binding {
            store.config?.actions[index] ?? QuickAction(label: "", icon: "apps", color: .gray, kind: .open(target: ""))
        } set: { value in
            guard store.config?.actions.indices.contains(index) == true else { return }
            store.config?.actions[index] = value
        }
    }
}

/// The 3×3 grid, laid out like the screen.
struct ActionGrid: View {
    @EnvironmentObject private var store: Store
    @Binding var selected: Int?

    private let columns = Array(repeating: GridItem(.fixed(ActionTile.size.width), spacing: 10), count: 3)

    var body: some View {
        let actions = store.config?.actions ?? []
        LazyVGrid(columns: columns, spacing: 10) {
            ForEach(0..<9, id: \.self) { index in
                if index < actions.count {
                    ActionTile(action: actions[index], selected: selected == index)
                        .onTapGesture { selected = index }
                        .draggable("\(index)")
                        .dropDestination(for: String.self) { items, _ in
                            guard let from = items.first.flatMap(Int.init) else { return false }
                            move(from: from, to: index)
                            return true
                        }
                } else if index == actions.count {
                    Menu {
                        Button("App…") { addApp() }
                        Button("Other action") { add() }
                    } label: {
                        AddTile()
                    }
                    .menuStyle(.button)
                    .buttonStyle(.plain)
                    .menuIndicator(.hidden)
                    .fixedSize()
                } else {
                    Color.clear.frame(width: ActionTile.size.width, height: ActionTile.size.height)
                }
            }
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 22).fill(Color(rgb: 0x101214)))
    }

    private func move(from: Int, to: Int) {
        guard var actions = store.config?.actions, from != to,
              actions.indices.contains(from), actions.indices.contains(to) else { return }
        let action = actions.remove(at: from)
        actions.insert(action, at: to)
        store.config?.actions = actions
        selected = to
    }

    private func addApp() {
        guard let count = store.config?.actions.count, count < 9,
              let app = AppPicker.choose() else { return }
        store.config?.actions.append(.opening(app))
        selected = count
    }

    private func add() {
        guard let count = store.config?.actions.count, count < 9 else { return }
        store.config?.actions.append(
            QuickAction(label: "New", icon: "apps", color: .gray, kind: .open(target: "Safari")))
        selected = count
    }
}

struct ActionTile: View {
    static let size = CGSize(width: 104, height: 98)
    let action: QuickAction
    let selected: Bool

    var body: some View {
        VStack(spacing: 8) {
            if let app = action.iconApp {
                Image(nsImage: AppPicker.icon(for: app)).resizable().frame(width: 44, height: 44)
            } else {
                Text(Icons.glyph(action.icon == QuickAction.appIcon ? "apps" : action.icon))
                    .font(Icons.font(size: 32))
            }
            Text(action.label).font(.system(size: 11, weight: .medium)).lineLimit(1)
                .padding(.horizontal, 4)
        }
        .foregroundStyle(.white)
        .frame(width: Self.size.width, height: Self.size.height)
        .background(RoundedRectangle(cornerRadius: 16).fill(Color(rgb: action.color.rgb)))
        .overlay(
            RoundedRectangle(cornerRadius: 16)
                .strokeBorder(Color.accentColor, lineWidth: selected ? 3 : 0))
        .contentShape(Rectangle())
    }
}

struct AddTile: View {
    var body: some View {
        Image(systemName: "plus")
            .font(.title)
            .foregroundStyle(.secondary)
            .frame(width: ActionTile.size.width, height: ActionTile.size.height)
            .overlay(RoundedRectangle(cornerRadius: 16)
                .strokeBorder(style: StrokeStyle(lineWidth: 1.5, dash: [5])).foregroundStyle(.secondary))
            .contentShape(Rectangle())
            .help("Add a button")
    }
}

struct ActionEditor: View {
    @Binding var action: QuickAction
    let delete: () -> Void
    @StateObject private var choosing = Local(false)

    var body: some View {
        Form {
            Section {
                TextField("Label", text: $action.label)
                    .onChange(of: action.label) { _, value in
                        if value.count > QuickAction.maxLabel {
                            action.label = String(value.prefix(QuickAction.maxLabel))
                        }
                    }
                LabeledContent("Icon") {
                    Button {
                        choosing.value = true
                    } label: {
                        HStack {
                            if let app = action.iconApp {
                                Image(nsImage: AppPicker.icon(for: app)).resizable().frame(width: 22, height: 22)
                                Text("App icon").foregroundStyle(.secondary)
                            } else {
                                Text(Icons.glyph(action.icon)).font(Icons.font(size: 22))
                                Text(action.icon).foregroundStyle(.secondary)
                            }
                        }
                    }
                    .popover(isPresented: $choosing.value, arrowEdge: .trailing) {
                        IconPicker(selection: $action.icon, app: openedApp) { choosing.value = false }
                    }
                }
                VStack(alignment: .leading, spacing: 8) {
                    Text("Color")
                    HStack(spacing: 6) {
                        ForEach(ActionColor.allCases) { color in
                            Circle()
                                .fill(Color(rgb: color.rgb))
                                .frame(width: 24, height: 24)
                                .overlay(Circle().strokeBorder(.white, lineWidth: action.color == color ? 2.5 : 0))
                                .onTapGesture { action.color = color }
                                .help(color.rawValue)
                        }
                    }
                }
            }
            Section("When pressed") {
                Picker("Type", selection: tagBinding) {
                    ForEach(ActionKind.Tag.allCases) { Text($0.title).tag($0) }
                }
                kindFields
            }
            Section {
                Button("Remove this button", role: .destructive, action: delete)
            }
        }
        .formStyle(.grouped)
    }

    /// The app an "open" button opens, if any (it can then use the app icon).
    private var openedApp: URL? {
        if case .open(let target) = action.kind { return AppPicker.app(at: target) }
        return nil
    }

    private var tagBinding: Binding<ActionKind.Tag> {
        Binding { action.kind.tag } set: { tag in
            guard tag != action.kind.tag else { return }
            action.kind = .empty(tag)
            // Only "open" buttons can show an app icon.
            if action.icon == QuickAction.appIcon { action.icon = "apps" }
        }
    }

    @ViewBuilder private var kindFields: some View {
        switch action.kind {
        case .builtin(let builtin):
            Picker("Action", selection: Binding { builtin } set: { action.kind = .builtin($0) }) {
                ForEach(Builtin.allCases) { Text($0.title).tag($0) }
            }
        case .shortcut(let name):
            TextField("Shortcut name", text: Binding { name } set: { action.kind = .shortcut(name: $0) })
            Text("The exact name of a shortcut in the Shortcuts app.")
                .font(.caption).foregroundStyle(.secondary)
        case .open(let target):
            LabeledContent("App") {
                HStack(spacing: 8) {
                    if let app = AppPicker.app(at: target) {
                        Image(nsImage: AppPicker.icon(for: app))
                            .resizable().frame(width: 22, height: 22)
                        Text(AppPicker.name(of: app))
                    }
                    Button("Choose App…") {
                        if let app = AppPicker.choose() { action.open(app) }
                    }
                }
            }
            TextField("Or a name, path or URL", text: Binding { target } set: { action.kind = .open(target: $0) })
            Text("An app picked above, an app name (Slack), a folder (~/Downloads) or a URL (https://…).")
                .font(.caption).foregroundStyle(.secondary)
        case .shell(let command):
            TextField("Command", text: Binding { command } set: { action.kind = .shell(command: $0) },
                      axis: .vertical)
                .font(.system(.body, design: .monospaced))
                .lineLimit(2...6)
            Text("Runs with /bin/zsh -lc as you. ✓ on exit code 0, ✗ otherwise.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }
}

struct IconPicker: View {
    @Binding var selection: String
    /// Offered as the first choice when the button opens an app.
    var app: URL? = nil
    let done: () -> Void
    @StateObject private var search = Local("")
    private var query: String { search.value }

    private var icons: [Icons.Icon] {
        let q = query.lowercased().trimmingCharacters(in: .whitespaces)
        return q.isEmpty ? Icons.all : Icons.all.filter { $0.name.contains(q) }
    }

    var body: some View {
        VStack(spacing: 10) {
            if let app {
                Button {
                    selection = QuickAction.appIcon
                    done()
                } label: {
                    HStack {
                        Image(nsImage: AppPicker.icon(for: app)).resizable().frame(width: 28, height: 28)
                        Text("Use \(AppPicker.name(of: app))'s own icon")
                        Spacer()
                        if selection == QuickAction.appIcon { Image(systemName: "checkmark") }
                    }
                }
                .buttonStyle(.borderless)
                Divider()
            }
            TextField("Search icons", text: $search.value).textFieldStyle(.roundedBorder)
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.fixed(44)), count: 7), spacing: 8) {
                    ForEach(icons) { icon in
                        Text(icon.glyph)
                            .font(Icons.font(size: 26))
                            .frame(width: 44, height: 44)
                            .background(RoundedRectangle(cornerRadius: 8)
                                .fill(icon.name == selection ? Color.accentColor.opacity(0.3) : .clear))
                            .contentShape(Rectangle())
                            .onTapGesture {
                                selection = icon.name
                                done()
                            }
                            .help(icon.name)
                    }
                }
            }
        }
        .padding(12)
        .frame(width: 380, height: 360)
    }
}
