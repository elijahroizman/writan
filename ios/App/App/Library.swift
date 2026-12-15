import SwiftUI
import UniformTypeIdentifiers
import ImageIO

struct WorkspaceView: View {
    @State private var locationFailed = false
    @ObservedObject var model: Workspace
    @Environment(\.colorScheme) private var scheme
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @Environment(\.horizontalSizeClass) private var width

    // In regular width on iOS 17, Format and Insert open in a side inspector instead of a sheet.
    private var sheetPanel: Binding<Panel?> {
        Binding(get: { WordPanels.inspects(model.panel, width) ? nil : model.panel }, set: { model.panel = $0 })
    }

    var body: some View {
        ZStack {
            model.background.ignoresSafeArea()
            // The editor stays in one place whatever the window's size, so folding, unfolding and
            // resizing keep the document, the cursor and the keyboard.
            if model.started {
                EditorScreen(model: model)
                    // Keep WebKit visible to the compositor while it boots behind the library.
                    .allowsHitTesting(!model.home)
                    .accessibilityHidden(model.home)
            }
            if model.home {
                LibraryShell(model: model).background(model.background.ignoresSafeArea())
                    .transition(.opacity)
            }
            if model.loading || model.imports > 0 {
                ProgressView().padding(18).background(.regularMaterial, in: Circle())
            }
        }
        .animation(reduceMotion ? nil : .easeOut(duration: 0.16), value: model.home)
        .preferredColorScheme(model.theme == "system" ? nil : model.theme == "dark" ? .dark : .light)
        .tint(model.accent)
        .fullScreenCover(isPresented: $model.welcome) {
            Welcome(model: model).interactiveDismissDisabled()
        }
        .fullScreenCover(isPresented: $model.camera, onDismiss: {
            model.capture?(nil)
            model.capture = nil
            if !model.scannedCode.isEmpty { model.panel = .join }
        }) {
            if let capture = model.capture {
                CameraScreen(model: model) { data in
                    model.capture = nil
                    capture(data)
                }
            } else { CameraScreen(model: model) }
        }
        .sheet(item: $model.shareFile) { file in
            file.presentationDetents([.large]).presentationDragIndicator(.visible).interactiveDismissDisabled(false)
        }
        .sheet(item: sheetPanel, onDismiss: {
            if locationFailed {
                locationFailed = false
                model.error = "Can’t access this folder. Check its location in Files or remove it here and add it again."
            }
            model.panelClosed()
        }) { panel in
            switch panel {
            case .format, .insert:
                WordInspector(model: model, insert: panel == .insert)
            case .join, .pair:
                ConnectSheet(model: model, joining: panel == .join)
            case .location:
                if let location = model.location {
                    LocationPicker(model: model, folder: location) {
                        locationFailed = true
                        model.panel = nil
                    }
                }
            default:
                LibraryPanel(model: model, panel: panel).presentationDragIndicator(.visible)
            }
        }
        .fileImporter(isPresented: $model.picker, allowedContentTypes: model.pickingFolder ? [.folder] : [.data], allowsMultipleSelection: !model.pickingFolder) { result in
            switch result {
            case .success(let files):
                if model.pickingFolder, let url = files.first { model.addLocation(url) }
                else { model.importFiles(files) }
            case .failure(let error):
                if (error as NSError).code != NSUserCancelledError { model.error = error.localizedDescription }
            }
        }
        .alert("Writan", isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
            if model.canRetry { Button("Try again") { model.retryOpen() } }
            Button("OK", role: .cancel) { model.error = nil }
        } message: { Text(model.error ?? "") }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
            if model.ready && !model.loading {
                if model.editor.tabs.isEmpty { model.releaseIdleCanvas() }
                else { model.send("memoryWarning") }
            }
        }
        .onAppear { model.updateScheme(scheme) }
        .onChange(of: scheme) { model.updateScheme($0) }
        .onChange(of: phase) { newPhase in
            if newPhase == .active { model.resumeCanvas(); model.refresh() }
            else if newPhase == .background { model.saveForBackground() }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in
            model.keyboard = true
            if model.ready { model.send("keyboard", true) }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in
            model.keyboard = false
            if model.ready { model.send("keyboard", false) }
        }
    }
}

/// The open document with its title bar and tools.
struct EditorScreen: View {
    @ObservedObject var model: Workspace
    @Environment(\.horizontalSizeClass) private var width
    @State private var vertical = false

    private var chrome: Bool { !model.home && !model.editor.covered && !model.editor.focus }
    private var tools: Bool { chrome && !model.tools.isEmpty }
    private var barState: String {
        let doc = model.editor.current
        return ([doc?.id ?? "", "\(doc?.shared ?? false)", "\(model.editor.typing && model.keyboard)", "\(vertical)"]
            + (model.tools + model.sheets).map(\.state)).joined(separator: "|")
    }

    var body: some View {
        FoldAvoiding {
            NavigationStack {
                EditorCanvas(model: model).id(model.canvasID)
                    .safeAreaInset(edge: .bottom, spacing: 0) {
                        if tools && model.keyboard { EditorTools(model: model).padding(.bottom, 10) }
                    }
                    .background(model.background.ignoresSafeArea())
                    .navigationBarTitleDisplayMode(.inline)
                    // The Duo's side column draws a button once and misses later changes, so the
                    // buttons come from a view whose identity changes with them, not from the canvas.
                    .overlay {
                        Color.clear.frame(width: 0, height: 0)
                            .toolbar {
                                if chrome, let doc = model.editor.current { DocumentBar(model: model, doc: doc, vertical: vertical) }
                                if tools && !model.keyboard { ToolsBar(model: model) }
                            }
                            .id(barState)
                    }
                    .toolbar(chrome && model.editor.current != nil ? .visible : .hidden, for: .navigationBar)
                    .toolbar(tools && !model.keyboard ? .visible : .hidden, for: .bottomBar)
                    .modifier(WordPanels(model: model, width: width))
                    .background {
                        if #available(iOS 27.1, *) { VerticalBars(vertical: $vertical) }
                    }
            }
        }
    }
}

/// Format and Insert for Word documents: a side inspector in regular width on iOS 17, else a sheet.
struct WordPanels: ViewModifier {
    @ObservedObject var model: Workspace
    let width: UserInterfaceSizeClass?

    static func inspects(_ panel: Panel?, _ width: UserInterfaceSizeClass?) -> Bool {
        guard #available(iOS 17, *) else { return false }
        return width == .regular && (panel == .format || panel == .insert)
    }

    @ViewBuilder func body(content: Content) -> some View {
        if #available(iOS 17, *) {
            content.inspector(isPresented: Binding(get: { Self.inspects(model.panel, width) }, set: { shown in
                if !shown && Self.inspects(model.panel, width) { model.panel = nil }
            })) {
                // Only while it shows: a hidden inspector's Done button still joins the editor's bar.
                if Self.inspects(model.panel, width) {
                    WordInspector(model: model, insert: model.panel == .insert)
                        .id(model.panel)
                        .inspectorColumnWidth(min: 320, ideal: 360, max: 440)
                        .onDisappear { if model.panel != .format && model.panel != .insert { model.panelClosed() } }
                }
            }
        } else { content }
    }
}

/// Keeps the editor on one side of the fold while the Duo is partly open.
struct FoldAvoiding<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        if #available(iOS 27.1, *) {
            GeometryReader { proxy in
                content.padding(Self.insets(proxy.reservedRegions(kind: .division).first(where: \.isActive)?.frame, in: proxy.size))
            }
        } else { content }
    }

    /// A fold across the window keeps the editor above it, and a fold down the window keeps it on the leading side.
    static func insets(_ fold: CGRect?, in size: CGSize) -> EdgeInsets {
        guard let fold, !fold.isEmpty else { return EdgeInsets() }
        if fold.width >= fold.height {
            guard fold.minY > size.height / 4 else { return EdgeInsets() }
            return EdgeInsets(top: 0, leading: 0, bottom: max(0, size.height - fold.minY), trailing: 0)
        }
        guard fold.minX > size.width / 4 else { return EdgeInsets() }
        return EdgeInsets(top: 0, leading: 0, bottom: 0, trailing: max(0, size.width - fold.minX))
    }
}

extension View {
    @ViewBuilder func capsuleSurface(_ accent: Color? = nil, interactive: Bool = false) -> some View {
        if #available(iOS 26, *) {
            self.glassEffect(.regular.tint(accent).interactive(interactive), in: Capsule())
        } else {
            self.background(.regularMaterial, in: Capsule())
                .background(accent ?? .clear, in: Capsule())
                .shadow(color: .black.opacity(0.08), radius: 8, y: 3)
        }
    }

    func roundSymbol() -> some View {
        self.font(.system(size: 17, weight: .medium)).frame(width: 36, height: 36)
            .capsuleSurface().frame(width: 44, height: 44).contentShape(Rectangle())
    }
}

struct Brand: View {
    @ObservedObject var model: Workspace
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let palette = model.colors.current(dark: scheme == .dark)
        let style = model.appIcon?.components(separatedBy: "-").last ?? "Dark"
        let icon = ThemeChoices.icon(style, palette: palette)
        HStack(spacing: 8) {
            Image(icon + "-preview").resizable().frame(width: 30, height: 30)
                .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                .accessibilityHidden(true)
            Text("Writan").font(.title.bold())
        }
    }
}

/// Home, Browse and Sharing: system tabs in compact width, a sidebar in regular width.
struct LibraryShell: View {
    @ObservedObject var model: Workspace
    @Environment(\.horizontalSizeClass) private var width
    static let pages = ["Home", "Browse", "Sharing"]
    static let symbols = ["Home": "house", "Browse": "folder", "Sharing": "person.2"]

    var body: some View {
        if width == .regular {
            NavigationSplitView {
                List(selection: Binding(get: { Optional(model.page) }, set: { if let page = $0 { model.page = page } })) {
                    ForEach(Self.pages, id: \.self) { page in
                        Label(page, systemImage: Self.symbols[page] ?? "folder").tag(page)
                    }
                }
                .navigationTitle("Writan")
            } detail: {
                NavigationStack { Library(model: model, page: model.page).id(model.page) }
            }
            .tint(model.accent)
        } else {
            TabView(selection: $model.page) {
                ForEach(Self.pages, id: \.self) { page in
                    NavigationStack { Library(model: model, page: page) }
                        .tabItem { Label(page, systemImage: Self.symbols[page] ?? "folder") }
                        .tag(page)
                }
            }
        }
    }
}

struct Library: View {
    @ObservedObject var model: Workspace
    let page: String
    @AppStorage("libraryGrid") private var grid = false
    @FocusState private var searchActive: Bool
    @State private var confirmingClear = false
    @State private var renaming: SavedFolder?
    @State private var folderName = ""
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if page == "Home" {
                    HStack(spacing: 10) {
                        HStack(spacing: 8) {
                            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                            TextField("Search files and actions", text: $model.search)
                                .focused($searchActive).autocorrectionDisabled()
                                .onChange(of: searchActive) { if $0 { model.searching = true } }
                            if !model.search.isEmpty {
                                Button { model.search = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary) }
                                    .accessibilityLabel("Clear search")
                            }
                        }.padding(.horizontal, 12).frame(minHeight: 42)
                            .background(Color(uiColor: .secondarySystemFill).opacity(0.65), in: RoundedRectangle(cornerRadius: 14))
                        if model.searching {
                            Button("Cancel") { searchActive = false; model.search = ""; model.searching = false }
                                .foregroundStyle(model.accent)
                        }
                    }.padding(.bottom, 8)
                }
                if page == "Home" {
                    homeContent
                } else {
                    if page == "Sharing" {
                        action("Join with a code", "person.2") { model.panel = .join }
                        action("Pair a computer", "laptopcomputer") { model.panel = .pair }
                        section("Editing together")
                        let joined = model.editor.tabs.filter(\.shared)
                        if joined.isEmpty {
                            Text("No shared documents open").foregroundStyle(.secondary).padding(.vertical, 8)
                        }
                        ForEach(joined) { doc in
                            Button { model.send("activate", doc.id) } label: {
                                Label { Text(doc.title) } icon: { doc.icon }.frame(minHeight: 48)
                            }
                        }
                    } else {
                        section("Locations")
                        action("Open in Files", "folder") { model.pickingFolder = false; model.picker = true }
                        action("Documents", "folder.fill") {
                            model.location = .documents
                            model.panel = .location
                        }
                        ForEach(model.locations) { location in
                            action(location.displayName, "folder.fill") {
                                model.location = location
                                model.panel = .location
                            }.contextMenu {
                                Button { folderName = location.displayName; renaming = location } label: {
                                    Label("Rename", systemImage: "pencil")
                                }
                                Button("Remove from Locations", role: .destructive) { model.removeLocation(location) }
                            }
                        }
                        action("Add folder", "folder.badge.plus") { model.pickingFolder = true; model.picker = true }
                        ForEach(model.machines) { machine in
                            ComputerLocations(model: model, machine: machine)
                        }
                    }
                }
            }
            .padding(.horizontal, 18).padding(.bottom, 24)
        }
        .scrollDismissesKeyboard(.interactively)
        .frame(maxWidth: .infinity)
        .background(model.background.ignoresSafeArea())
        .buttonStyle(.plain)
        .navigationTitle(page == "Home" ? "Writan" : page)
        .toolbar {
            ToolbarItemGroup(placement: .navigationBarTrailing) {
                Button { model.panel = .settings } label: { Image(systemName: "gearshape") }
                    .accessibilityLabel("Settings")
                Button { model.camera = true } label: { Image(systemName: "camera") }
                    .accessibilityLabel("Camera")
                Button { model.showCreate() } label: { Image(systemName: "plus") }
                    .accessibilityLabel("New document")
            }
        }
        .alert("Rename location", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } }), presenting: renaming) { folder in
            TextField("Name", text: $folderName)
            Button("Rename") {
                let label = folderName.trimmingCharacters(in: .whitespacesAndNewlines)
                model.storeLocations(model.locations.map { $0.id == folder.id ? $0.named(label) : $0 })
            }.disabled(folderName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            Button("Cancel", role: .cancel) {}
        } message: { _ in Text("Changes the name in Writan only.") }
        .confirmationDialog("Remove all recent files?", isPresented: $confirmingClear, titleVisibility: .visible) {
            Button("Remove All", role: .destructive) { model.removeRecent() }
        } message: { Text("Your files and open tabs will stay in place.") }
    }

    @ViewBuilder private var homeContent: some View {
        if model.searching {
            if matches("Open in Files") || matches("New document") || matches("Join with a code") {
                section("Actions")
            }
            if matches("Open in Files") { action("Open in Files", "folder") { model.pickingFolder = false; model.picker = true } }
            if matches("New document") { action("New document", "plus") { model.panel = .create } }
            if matches("Join with a code") { action("Join with a code", "person.2") { model.panel = .join } }
        } else if !model.editor.tabs.isEmpty {
            section("Open tabs")
            ForEach(model.editor.tabs) { doc in
                HStack(spacing: 8) {
                    Button { model.send("activate", doc.id) } label: {
                        HStack(spacing: 12) {
                            if let file = model.files.first(where: { $0.id == doc.path }), file.thumbnail != nil {
                                DocumentPicture(doc: file, grid: false, compact: true)
                            } else { doc.icon }
                            Text(doc.title).lineLimit(1)
                            if doc.dirty { Circle().fill(model.accent).frame(width: 6, height: 6).accessibilityLabel("Unsaved") }
                            Spacer()
                        }.frame(minHeight: 44).contentShape(Rectangle())
                    }
                    Button { model.send("close", doc.id) } label: {
                        Image(systemName: "xmark").font(.footnote.weight(.medium)).foregroundStyle(.secondary)
                            .frame(width: 44, height: 44).contentShape(Rectangle())
                    }.accessibilityLabel("Close " + doc.title)
                }.padding(.leading, 12)
                    .background(Color(uiColor: .tertiarySystemFill), in: RoundedRectangle(cornerRadius: 15))
                    .padding(.bottom, 6)
            }
        }
        let visible = model.visible
        if !visible.isEmpty {
            HStack {
                if model.searching { Text("Files").font(.headline) }
                else {
                    Menu {
                        RecentExpiry(model: model)
                        Button(role: .destructive) { confirmingClear = true } label: {
                            Label("Remove All", systemImage: "clock.arrow.circlepath")
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Text("Recent").font(.headline)
                            Image(systemName: "chevron.down").font(.caption.bold()).foregroundStyle(.secondary)
                        }.frame(minHeight: 44).contentShape(Rectangle())
                    }.accessibilityLabel("Recent options")
                }
                Spacer()
                Button { grid.toggle() } label: {
                    Image(systemName: grid ? "list.bullet" : "square.grid.2x2")
                        .foregroundStyle(.secondary).frame(width: 44, height: 44)
                }.accessibilityLabel(grid ? "Show list" : "Show grid")
            }.padding(.top, 6)
            // More columns in a wide window.
            LazyVGrid(columns: grid ? [GridItem(.adaptive(minimum: 150), spacing: 14)] : [GridItem(.flexible())], spacing: grid ? 18 : 4) {
                ForEach(visible) { doc in
                    Button { model.send("open", [doc.id]) } label: { RecentRow(doc: doc, grid: grid) }
                        .contextMenu {
                            if UIApplication.shared.supportsMultipleScenes {
                                Button { openWindow(value: doc.id) } label: {
                                    Label("Open in New Window", systemImage: "macwindow.badge.plus")
                                }
                            }
                            if model.opened[doc.id] != nil {
                                Button { model.removeRecent(doc.id) } label: {
                                    Label("Remove from Recent", systemImage: "minus.circle")
                                }
                            }
                        }
                }
            }
        } else if model.searching {
            Text("No matching files").foregroundStyle(.secondary).padding(.top, 18)
        } else if model.readingLibrary {
            ProgressView().frame(maxWidth: .infinity).padding(.top, 32)
        } else if model.editor.tabs.isEmpty {
            section("Recent")
            action("Open a file", "folder") { model.pickingFolder = false; model.picker = true }
        }
    }

    private func matches(_ text: String) -> Bool { model.search.isEmpty || text.localizedCaseInsensitiveContains(model.search) }
    private func section(_ title: String) -> some View {
        Text(title).font(.headline).padding(.top, 18).padding(.bottom, 9).accessibilityAddTraits(.isHeader)
    }

    private func action(_ title: String, _ symbol: String, tap: @escaping () -> Void) -> some View {
        Button(action: tap) {
            HStack(spacing: 14) {
                Image(systemName: symbol).frame(width: 24).foregroundStyle(model.accent)
                Text(title)
                Spacer()
                Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
            }.frame(minHeight: 52).contentShape(Rectangle())
        }
    }

}

struct RecentExpiry: View {
    @ObservedObject var model: Workspace
    var body: some View {
        Picker("Remove after", selection: $model.recentDays) {
            ForEach([1, 3, 7, 30], id: \.self) { days in
                Text(days == 1 ? "1 day" : "\(days) days").tag(days)
            }
        }.pickerStyle(.menu)
    }
}

struct RecentRow: View {
    let doc: Document
    let grid: Bool

    var body: some View {
        let layout = grid ? AnyLayout(VStackLayout(alignment: .leading, spacing: 7)) : AnyLayout(HStackLayout(spacing: 14))
        layout {
            DocumentPicture(doc: doc, grid: grid)
            VStack(alignment: .leading, spacing: 3) {
                Text(doc.title).font(.body.weight(.medium)).lineLimit(1).truncationMode(.middle)
                if let time = doc.date {
                    Text(Date(timeIntervalSince1970: time).formatted(.relative(presentation: .numeric))).font(.subheadline).foregroundStyle(.secondary)
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, grid ? 0 : 8).contentShape(Rectangle())
    }
}

private struct DocumentPicture: View {
    let doc: Document
    let grid: Bool
    var compact = false
    @State private var photo: UIImage?

    var body: some View {
        let edge: CGFloat = compact ? 30 : 46
        let shape = RoundedRectangle(cornerRadius: grid ? 15 : compact ? 7 : 11, style: .continuous)
        ZStack {
            if let photo {
                GeometryReader { proxy in
                    Image(uiImage: photo).resizable().scaledToFill()
                        .frame(width: proxy.size.width, height: proxy.size.height, alignment: doc.kind == "image" ? .center : .top)
                }
            } else {
                DocumentIcon(kind: doc.kind, size: grid ? 38 : compact ? 20 : 26)
            }
        }
        .frame(width: grid ? nil : edge, height: grid ? 120 : edge)
        .frame(maxWidth: grid ? .infinity : nil)
        .background(Color.secondary.opacity(0.1))
        .clipShape(shape)
        .overlay(shape.strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.5))
        .overlay(alignment: .bottomTrailing) {
            if photo != nil && !compact {
                DocumentIcon(kind: doc.kind, size: grid ? 17 : 12)
                    .padding(grid ? 5 : 3).background(.regularMaterial, in: Circle())
                    .padding(grid ? 6 : 1)
            }
        }
        .task(id: "\(doc.thumbnail?.path ?? "")-\(grid)-\(doc.date ?? 0)") {
            photo = nil
            guard let url = doc.thumbnail else { return }
            let pixels = grid ? 420 : 144
            let cg = await Task.detached(priority: .utility) { () -> CGImage? in
                guard let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
                return CGImageSourceCreateThumbnailAtIndex(source, 0, [
                    kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                    kCGImageSourceThumbnailMaxPixelSize: pixels
                ] as CFDictionary)
            }.value
            if !Task.isCancelled, let cg { photo = UIImage(cgImage: cg) }
        }
    }
}

struct DocumentIcon: View {
    let kind: String
    var size: CGFloat = 22
    var body: some View {
        Image("kind-" + kind).renderingMode(.template).resizable().scaledToFit()
            .frame(width: size, height: size).foregroundStyle(.secondary).accessibilityHidden(true)
    }
}

struct UsageChoice: View {
    @AppStorage("allowUsage") private var allowed = false
    var body: some View {
        Toggle("Share anonymous usage data", isOn: $allowed)
        Text("This build saves your choice on this device. It doesn’t send usage data.")
            .font(.footnote).foregroundStyle(.secondary)
        Link("What Writan collects", destination: URL(string: "https://github.com/elijahroizman/writan/blob/main/PRIVACY.md")!)
            .font(.footnote)
    }
}

struct Welcome: View {
    @ObservedObject var model: Workspace
    @State private var name = ""
    @State private var mode = "system"

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    Brand(model: model).padding(.top, 32)
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Welcome to Writan").font(.largeTitle.bold())
                        Text("Open files in Browse, start a document with +, or join someone in Sharing.")
                            .foregroundStyle(.secondary)
                    }
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Name for sharing").font(.headline)
                        TextField("Your name (optional)", text: $name)
                            .textContentType(.name).padding(14)
                            .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 15))
                    }
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Appearance").font(.headline)
                        ModePicker(mode: $mode)
                    }
                    VStack(alignment: .leading, spacing: 10) { UsageChoice() }
                }.padding(24)
            }.scrollDismissesKeyboard(.interactively)
            Button {
                model.name = name.trimmingCharacters(in: .whitespacesAndNewlines)
                model.theme = mode
                model.persistPreferences()
                UserDefaults.standard.set(true, forKey: "completedSetup")
                model.welcome = false
            } label: {
                Text("Continue").font(.headline).foregroundStyle(.white)
                    .frame(maxWidth: .infinity, minHeight: 52).background(model.accent, in: Capsule())
            }.padding(24)
        }
        .frame(maxWidth: 550)
        .onAppear { name = model.name; mode = model.theme }
        .preferredColorScheme(mode == "system" ? nil : mode == "dark" ? .dark : .light)
    }
}
