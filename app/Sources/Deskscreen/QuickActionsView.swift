import SwiftUI
import UniformTypeIdentifiers

/// Edits the Quick actions grid, one folder level at a time.
struct QuickActionsView: View {
    @EnvironmentObject private var store: Store
    /// Folder indices from the top grid to the level being edited.
    @StateObject private var path = Local<[Int]>([])
    /// Index into the current level's actions.
    @StateObject private var selection: Local<Int?>
    private var selected: Int? { selection.value }

    init(initialSelection: Int? = 0) {
        _selection = StateObject(wrappedValue: Local(initialSelection))
    }

    private var actions: [QuickAction] { store.config?.actions(at: path.value) ?? [] }

    var body: some View {
        if store.config == nil {
            BridgeNeeded()
        } else {
            HStack(spacing: 0) {
                VStack(alignment: .leading, spacing: 12) {
                    Breadcrumb(path: $path.value) { selection.value = nil }
                    ActionGrid(path: $path.value, selected: $selection.value)
                    Text(path.value.isEmpty
                         ? "Click a button to edit it. Drag to reorder. Changes go to the screen right away."
                         : "Inside a folder the first slot on the screen is Back (hold it for the top grid).")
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
        if let index = selected, actions.indices.contains(index) {
            ActionEditor(action: binding(index), openFolder: {
                path.value.append(index)
                selection.value = nil
            }, delete: {
                var list = actions
                list.remove(at: index)
                store.config?.setActions(list, at: path.value)
                selection.value = nil
            })
            .id(actions[index].id)
        } else {
            ContentUnavailableView("No button selected", systemImage: "hand.tap",
                                   description: Text("Pick a button, or click an empty slot to add one."))
        }
    }

    private func binding(_ index: Int) -> Binding<QuickAction> {
        Binding {
            let list = actions
            return list.indices.contains(index) ? list[index]
                : QuickAction(label: "", icon: "apps", color: .gray, kind: .none)
        } set: { value in
            var list = actions
            guard list.indices.contains(index) else { return }
            list[index] = value
            store.config?.setActions(list, at: path.value)
        }
    }
}

struct Breadcrumb: View {
    @EnvironmentObject private var store: Store
    @Binding var path: [Int]
    let changed: () -> Void

    var body: some View {
        let names = store.config?.folderNames(path) ?? []
        HStack(spacing: 4) {
            Button("Top") { path = []; changed() }
                .buttonStyle(.link)
                .disabled(path.isEmpty)
            ForEach(Array(names.enumerated()), id: \.offset) { depth, name in
                Image(systemName: "chevron.right").font(.caption).foregroundStyle(.secondary)
                Button(name) { path = Array(path.prefix(depth + 1)); changed() }
                    .buttonStyle(.link)
                    .disabled(depth == names.count - 1)
            }
            Spacer()
        }
        .font(.callout)
    }
}

/// The 3×3 grid, laid out like the screen (with Back first inside a folder).
struct ActionGrid: View {
    @EnvironmentObject private var store: Store
    @Binding var path: [Int]
    @Binding var selected: Int?

    private let columns = Array(repeating: GridItem(.fixed(ActionTile.size.width), spacing: 10), count: 3)
    private var inFolder: Bool { !path.isEmpty }
    private var capacity: Int { inFolder ? QuickAction.maxInFolder : QuickAction.maxTop }

    var body: some View {
        let actions = store.config?.actions(at: path) ?? []
        let offset = inFolder ? 1 : 0
        LazyVGrid(columns: columns, spacing: 10) {
            ForEach(0..<9, id: \.self) { slot in
                if inFolder && slot == 0 {
                    BackTile().onTapGesture { path.removeLast(); selected = nil }
                } else if slot - offset < actions.count {
                    let index = slot - offset
                    ActionTile(action: actions[index], selected: selected == index)
                        .onTapGesture { selected = index }
                        .onTapGesture(count: 2) {
                            if case .folder = actions[index].kind { path.append(index); selected = nil }
                        }
                        .draggable("\(index)")
                        .dropDestination(for: String.self) { items, _ in
                            guard let from = items.first.flatMap(Int.init) else { return false }
                            move(from: from, to: index)
                            return true
                        }
                } else if slot - offset == actions.count && actions.count < capacity {
                    Menu {
                        Button("App…") { addApp() }
                        Button("Folder") { add(QuickAction(label: "Folder", icon: "folder", color: .blue,
                                                           kind: .folder(actions: []))) }
                        Button("Other action") { add(QuickAction(label: "New", icon: "apps", color: .gray,
                                                                 kind: .open(target: "Safari"))) }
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

    private func update(_ change: (inout [QuickAction]) -> Void) {
        var list = store.config?.actions(at: path) ?? []
        change(&list)
        store.config?.setActions(list, at: path)
    }

    private func move(from: Int, to: Int) {
        update { list in
            guard from != to, list.indices.contains(from), list.indices.contains(to) else { return }
            list.insert(list.remove(at: from), at: to)
        }
        selected = to
    }

    private func addApp() {
        guard let app = AppPicker.choose() else { return }
        add(.opening(app))
    }

    private func add(_ action: QuickAction) {
        let count = store.config?.actions(at: path).count ?? 0
        guard count < capacity else { return }
        update { $0.append(action) }
        selected = count
    }
}

struct ActionTile: View {
    static let size = CGSize(width: 104, height: 98)
    let action: QuickAction
    let selected: Bool

    var body: some View {
        VStack(spacing: 8) {
            picture.frame(height: 44)
            Text(action.label).font(.system(size: 11, weight: .medium)).lineLimit(1)
                .padding(.horizontal, 4)
        }
        .foregroundStyle(.white)
        .frame(width: Self.size.width, height: Self.size.height)
        .background(RoundedRectangle(cornerRadius: 16).fill(Color(rgb: action.color.rgb)))
        .overlay(alignment: .topTrailing) { badge.padding(6) }
        .overlay(
            RoundedRectangle(cornerRadius: 16)
                .strokeBorder(Color.accentColor, lineWidth: selected ? 3 : 0))
        .contentShape(Rectangle())
    }

    @ViewBuilder private var picture: some View {
        if action.live != nil {
            Text("123").font(.system(size: 24, weight: .semibold, design: .rounded)).foregroundStyle(.white.opacity(0.8))
        } else if let app = action.iconApp {
            Image(nsImage: AppPicker.icon(for: app)).resizable().frame(width: 44, height: 44)
        } else if let file = action.imageFile, let image = ImageStore.image(for: file) {
            Image(nsImage: image).resizable().frame(width: 44, height: 44)
        } else {
            Text(Icons.glyph(action.icon == QuickAction.appIcon ? "apps" : action.icon))
                .font(Icons.font(size: 32))
        }
    }

    /// Marks folders, multi-actions and hotkeys in the editor.
    @ViewBuilder private var badge: some View {
        switch action.kind {
        case .folder(let actions):
            Text("\(actions.count)").font(.caption2.bold()).padding(.horizontal, 5)
                .background(Capsule().fill(.white.opacity(0.25)))
        case .multi(let steps):
            Image(systemName: "list.number").font(.caption2).help("\(steps.count) steps")
        case .hotkey: Image(systemName: "command").font(.caption2)
        default: EmptyView()
        }
    }
}

struct BackTile: View {
    var body: some View {
        VStack(spacing: 8) {
            Text(Icons.glyph("arrow_back")).font(Icons.font(size: 32))
            Text("Back").font(.system(size: 11, weight: .medium))
        }
        .foregroundStyle(.white.opacity(0.7))
        .frame(width: ActionTile.size.width, height: ActionTile.size.height)
        .background(RoundedRectangle(cornerRadius: 16).fill(Color(rgb: ActionColor.gray.rgb).opacity(0.6)))
        .contentShape(Rectangle())
        .help("Back (not editable)")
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
    let openFolder: () -> Void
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
                            } else if let file = action.imageFile {
                                if let image = ImageStore.image(for: file) {
                                    Image(nsImage: image).resizable().frame(width: 22, height: 22)
                                }
                                Text("Image").foregroundStyle(.secondary)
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
            LiveSection(live: $action.live)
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
            if action.icon == QuickAction.appIcon { action.icon = tag == .folder ? "folder" : "apps" }
        }
    }

    @ViewBuilder private var kindFields: some View {
        switch action.kind {
        case .builtin(let builtin):
            Picker("Action", selection: Binding { builtin } set: {
                action.kind = .builtin($0)
                if $0 != .micMute { action.mute = nil }
            }) {
                ForEach(Builtin.allCases) { Text($0.title).tag($0) }
            }
            if builtin == .micMute { MuteFields(mute: $action.mute) }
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
        case .hotkey(let keys, let app):
            HotkeyFields(keys: Binding { keys } set: { action.kind = .hotkey(keys: $0, app: app) },
                         app: Binding { app } set: { action.kind = .hotkey(keys: keys, app: $0) })
        case .multi(let steps):
            StepsEditor(steps: Binding { steps } set: { action.kind = .multi(steps: $0) })
        case .folder(let actions):
            LabeledContent("Contains", value: "\(actions.count) of \(QuickAction.maxInFolder) buttons")
            Button("Open folder", action: openFolder)
            Text("Double-click the folder in the grid to open it too.")
                .font(.caption).foregroundStyle(.secondary)
        case .none:
            Text("Nothing happens when pressed. Useful for a live value.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }
}

/// The Mic button's "what to mute" choice.
struct MuteFields: View {
    @Binding var mute: MuteTarget?
    @EnvironmentObject private var store: Store

    var body: some View {
        let current = mute ?? .system
        Picker("What to mute", selection: Binding { current.choice } set: {
            mute = $0 == .system ? nil : MuteTarget.from($0)
        }) {
            ForEach(MuteTarget.Choice.allCases) { Text($0.title).tag($0) }
        }
        if case .custom(let keys, let app) = current {
            LabeledContent("Mute shortcut") {
                HotkeyRecorder(keys: Binding { keys } set: { mute = .custom(keys: $0, app: app) })
            }
            LabeledContent("In app") {
                HStack {
                    if let url = AppPicker.app(at: app) {
                        Image(nsImage: AppPicker.icon(for: url)).resizable().frame(width: 20, height: 20)
                        Text(AppPicker.name(of: url))
                    } else {
                        Text("None chosen").foregroundStyle(.secondary)
                    }
                    Button("Choose App…") {
                        if let url = AppPicker.choose() { mute = .custom(keys: keys, app: url.path) }
                    }
                }
            }
        }
        if current != .system {
            Text("Sends the app's mute shortcut, bringing it to the front for a moment and then returning to what you were using. The button turns red when the app's own mute control says you're muted; when that can't be read (e.g. not in a call) it just flashes ✓.")
                .font(.caption).foregroundStyle(.secondary)
            if store.status?.accessibility == false {
                Label("Needs Accessibility permission for the bridge (Status → Grant).",
                      systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange).font(.caption)
            }
        }
    }
}

/// Shortcut recorder plus "bring this app to the front first".
struct HotkeyFields: View {
    @Binding var keys: String
    @Binding var app: String
    @EnvironmentObject private var store: Store

    var body: some View {
        LabeledContent("Shortcut") { HotkeyRecorder(keys: $keys) }
        LabeledContent("Send to") {
            HStack {
                if let url = AppPicker.app(at: app) {
                    Image(nsImage: AppPicker.icon(for: url)).resizable().frame(width: 20, height: 20)
                    Text(AppPicker.name(of: url))
                } else {
                    Text("The frontmost app").foregroundStyle(.secondary)
                }
                Button("Choose App…") { if let url = AppPicker.choose() { app = url.path } }
                if !app.isEmpty { Button("Clear") { app = "" } }
            }
        }
        if store.status?.accessibility == false {
            Label("Hotkeys need Accessibility permission for the bridge (Status → Grant).",
                  systemImage: "exclamationmark.triangle")
                .foregroundStyle(.orange).font(.caption)
        }
    }
}

struct StepsEditor: View {
    @Binding var steps: [Step]

    var body: some View {
        ForEach(Array(steps.enumerated()), id: \.offset) { index, step in
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("\(index + 1).").monospacedDigit().foregroundStyle(.secondary)
                    Picker("", selection: Binding { step.tag } set: { steps[index] = .empty($0) }) {
                        ForEach(Step.Tag.allCases) { Text($0.title).tag($0) }
                    }
                    .labelsHidden()
                    .frame(maxWidth: 170)
                    Spacer()
                    Button { move(index, by: -1) } label: { Image(systemName: "arrow.up") }
                        .disabled(index == 0).buttonStyle(.borderless)
                    Button { move(index, by: 1) } label: { Image(systemName: "arrow.down") }
                        .disabled(index == steps.count - 1).buttonStyle(.borderless)
                    Button { steps.remove(at: index) } label: { Image(systemName: "minus.circle") }
                        .disabled(steps.count == 1).buttonStyle(.borderless)
                }
                fields(index, step)
            }
        }
        Menu("Add step") {
            ForEach(Step.Tag.allCases) { tag in Button(tag.title) { steps.append(.empty(tag)) } }
        }
        .disabled(steps.count >= 20)
        Text("Steps run in order. If one fails, the rest are skipped and the button shows ✗.")
            .font(.caption).foregroundStyle(.secondary)
    }

    private func move(_ index: Int, by delta: Int) {
        let target = index + delta
        guard steps.indices.contains(target) else { return }
        steps.swapAt(index, target)
    }

    @ViewBuilder private func fields(_ index: Int, _ step: Step) -> some View {
        switch step {
        case .builtin(let builtin):
            Picker("Action", selection: Binding { builtin } set: { steps[index] = .builtin($0) }) {
                ForEach(Builtin.allCases.filter { $0 != .focusToggle }) { Text($0.title).tag($0) }
            }
        case .shortcut(let name):
            TextField("Shortcut name", text: Binding { name } set: { steps[index] = .shortcut(name: $0) })
        case .open(let target):
            HStack {
                TextField("App, path or URL", text: Binding { target } set: { steps[index] = .open(target: $0) })
                Button("Choose App…") { if let app = AppPicker.choose() { steps[index] = .open(target: app.path) } }
            }
        case .shell(let command):
            TextField("Command", text: Binding { command } set: { steps[index] = .shell(command: $0) })
                .font(.system(.body, design: .monospaced))
        case .hotkey(let keys, let app):
            HotkeyRecorder(keys: Binding { keys } set: { steps[index] = .hotkey(keys: $0, app: app) })
            HStack {
                Text(AppPicker.app(at: app).map { "in \(AppPicker.name(of: $0))" } ?? "in the frontmost app")
                    .foregroundStyle(.secondary)
                Spacer()
                Button("Choose App…") {
                    if let url = AppPicker.choose() { steps[index] = .hotkey(keys: keys, app: url.path) }
                }
            }
        case .wait(let ms):
            Stepper(value: Binding { ms } set: { steps[index] = .wait(ms: $0) }, in: 100...60_000, step: 100) {
                LabeledContent("Wait", value: String(format: "%.1f s", Double(ms) / 1000))
            }
        }
    }
}

/// "Show a live value": a command whose output replaces the icon.
struct LiveSection: View {
    @Binding var live: Live?

    static let presets: [(String, String)] = [
        ("Battery", "pmset -g batt | grep -Eo '[0-9]+%' | head -1"),
        ("CPU load", "ps -A -o %cpu | awk '{s+=$1} END {printf \"%d%%\", s/'$(sysctl -n hw.ncpu)'}'"),
        ("Free disk", "df -h / | awk 'NR==2 {print $4}'"),
        ("Time", "date +%H:%M"),
        ("IP address", "ipconfig getifaddr en0 || ipconfig getifaddr en1"),
    ]

    var body: some View {
        Section {
            Toggle("Show a live value", isOn: Binding { live != nil } set: {
                live = $0 ? (live ?? Live(command: Self.presets[3].1, everySecs: 10)) : nil
            })
            if let current = live {
                TextField("Command", text: Binding { current.command } set: { live?.command = $0 }, axis: .vertical)
                    .font(.system(.body, design: .monospaced))
                    .lineLimit(1...4)
                Stepper(value: Binding { current.everySecs } set: { live?.everySecs = $0 }, in: 2...3600) {
                    LabeledContent("Refresh every", value: "\(current.everySecs) s")
                }
                Menu("Presets") {
                    ForEach(Self.presets, id: \.0) { preset in
                        Button(preset.0) { live?.command = preset.1 }
                    }
                }
            }
        } header: {
            Text("Live value")
        } footer: {
            Text("The first line the command prints is shown large instead of the icon (up to 12 characters). It runs with /bin/zsh -lc while the button is on screen.")
                .foregroundStyle(.secondary)
        }
    }
}

struct IconPicker: View {
    @Binding var selection: String
    /// Offered as the first choice when the button opens an app.
    var app: URL? = nil
    let done: () -> Void
    @StateObject private var search = Local("")
    @StateObject private var emoji = Local("")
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
            HStack {
                Button("Choose Image…") {
                    let panel = NSOpenPanel()
                    panel.allowedContentTypes = [.image]
                    panel.message = "Choose a picture for this button"
                    if panel.runModal() == .OK, let url = panel.url, let icon = ImageStore.save(contentsOf: url) {
                        selection = icon
                        done()
                    }
                }
                Spacer()
                TextField("Emoji", text: $emoji.value).frame(width: 70)
                Button("Use") {
                    if let icon = ImageStore.save(emoji: emoji.value) {
                        selection = icon
                        done()
                    }
                }
                .disabled(emoji.value.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            Divider()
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
        .frame(width: 380, height: 420)
    }
}
