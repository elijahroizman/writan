import SwiftUI
import UniformTypeIdentifiers
import ImageIO

struct WorkspaceView: View {
    @ObservedObject var model: Workspace
    @Environment(\.colorScheme) private var scheme
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack {
            model.background.ignoresSafeArea()
            if model.started {
                VStack(spacing: 0) {
                    if let doc = model.editor.current, !model.editor.covered, !model.editor.focus {
                        DocumentHeader(model: model, doc: doc)
                    }
                    EditorCanvas(model: model).id(model.canvasID)
                    if !model.home && !model.editor.covered && !model.editor.focus && !model.tools.isEmpty {
                        EditorTools(model: model)
                            .padding(.bottom, model.keyboard ? 0 : 6)
                    }
                }
                // Keep WebKit visible to the compositor while it boots behind the library.
                .allowsHitTesting(!model.home)
                .accessibilityHidden(model.home)
            }
            if model.home {
                Library(model: model).background(model.background.ignoresSafeArea())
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
        .sheet(item: $model.panel, onDismiss: {
            if model.findOnDismiss {
                model.findOnDismiss = false
                model.web?.becomeFirstResponder()
                model.send("find")
            }
            if model.resumeWord {
                model.resumeWord = false
                model.send("word", ["resume"])
            }
        }) { panel in
            switch panel {
            case .format, .insert:
                WordInspector(model: model, insert: panel == .insert)
            case .join, .pair:
                ConnectSheet(model: model, joining: panel == .join)
            case .location:
                if let location = model.location { FolderContents(model: model, folder: location) }
            case .folders:
                if let machine = model.remote { RemoteFolders(model: model, machine: machine) }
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
    var body: some View {
        HStack(spacing: 8) {
            Canvas { context, size in
                context.scaleBy(x: size.width/110, y: size.height/92)
                func part(_ color: Color, _ points: [(CGFloat, CGFloat)]) {
                    var path = Path()
                    path.addLines(points.map { CGPoint(x: $0.0, y: $0.1) })
                    path.closeSubpath()
                    context.fill(path, with: .color(color))
                }
                part(.blue.opacity(0.55), [(0,0),(22,0),(48,92),(26,92)])
                part(.indigo, [(88,0),(110,0),(84,92),(62,92)])
                part(.blue, [(26,92),(44,32),(55,32),(55,69),(48,92)])
                part(.blue.opacity(0.85), [(55,32),(66,32),(84,92),(62,92),(55,69)])
            }.frame(width: 25, height: 21)
            Text("Writan").font(.title.bold())
        }
    }
}

struct Library: View {
    @ObservedObject var model: Workspace
    @GestureState private var dragX: CGFloat?
    @AppStorage("libraryGrid") private var grid = false
    @FocusState private var searchActive: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                if model.page == "Home" { Brand() }
                else { Text(model.page).font(.title2.bold()) }
                Spacer()
                Button { model.panel = .settings } label: {
                    Image(systemName: "gearshape").roundSymbol()
                }.accessibilityLabel("Settings")
            }
            .padding(.horizontal, 16).padding(.vertical, 6)
            if model.page == "Home" {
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
                }.padding(.horizontal, 18).padding(.bottom, 8)
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if model.page == "Home" {
                        homeContent
                    } else {
                        if model.page == "Sharing" {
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
                            ForEach(model.locations) { location in
                                action(location.name, "folder.fill") {
                                    model.location = location
                                    model.panel = .location
                                }.contextMenu {
                                    Button("Remove from Locations", role: .destructive) { model.removeLocation(location) }
                                }
                            }
                            action("Add folder", "folder.badge.plus") { model.pickingFolder = true; model.picker = true }
                            if !model.machines.isEmpty {
                                section("Computers")
                                ForEach(model.machines) { machine in
                                    action(machine.name, "laptopcomputer") { model.remote = machine; model.panel = .folders }
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, 18).padding(.bottom, 98)
            }
            .scrollDismissesKeyboard(.interactively)
            .overlay(alignment: .bottom) {
                if !model.searching {
                    dock.padding(.horizontal, 16).padding(.bottom, 7).padding(.top, 22)
                        .background(LinearGradient(colors: [model.background.opacity(0), model.background.opacity(0.92), model.background],
                                                   startPoint: .top, endPoint: .bottom).ignoresSafeArea(edges: .bottom))
                }
            }
        }.buttonStyle(.plain)
    }

    @ViewBuilder private var homeContent: some View {
        if model.searching {
            section("Actions")
            if matches("Open in Files") { action("Open in Files", "folder") { model.pickingFolder = false; model.picker = true } }
            if matches("New document") { action("New document", "plus") { model.panel = .create } }
            if matches("Join with a code") { action("Join with a code", "person.2") { model.panel = .join } }
        } else if !model.editor.tabs.isEmpty {
            section("Open tabs")
            ForEach(model.editor.tabs) { doc in
                HStack(spacing: 8) {
                    Button { model.send("activate", doc.id) } label: {
                        HStack(spacing: 12) {
                            doc.icon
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
                Text(model.searching ? "Files" : "Recent").font(.headline)
                Spacer()
                Button { grid.toggle() } label: {
                    Image(systemName: grid ? "list.bullet" : "square.grid.2x2")
                        .foregroundStyle(.secondary).frame(width: 44, height: 44)
                }.accessibilityLabel(grid ? "Show list" : "Show grid")
            }.padding(.top, 6)
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 14), count: grid ? 2 : 1), spacing: grid ? 18 : 4) {
                ForEach(visible) { doc in
                    Button { model.send("open", [doc.id]) } label: { RecentRow(doc: doc, grid: grid) }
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

    private let pages = ["Home", "Browse", "Sharing"]
    @Environment(\.layoutDirection) private var direction

    private func select(_ index: Int) {
        guard pages.indices.contains(index), model.page != pages[index] else { return }
        model.page = pages[index]
    }

    private var tabs: some View {
        GeometryReader { bounds in
            let width = bounds.size.width / 3
            let selected = CGFloat(pages.firstIndex(of: model.page) ?? 0)
            let at = dragX.map { direction == .rightToLeft ? bounds.size.width - $0 : $0 }
            let x = min(width * 2, max(0, (at ?? (selected + 0.5) * width) - width / 2))
            ZStack(alignment: .leading) {
                Group {
                    Capsule().fill(Color.primary.opacity(dragX == nil ? 0.09 : 0.14))
                        .overlay(Capsule().stroke(Color.white.opacity(dragX == nil ? 0 : 0.5), lineWidth: 1))
                }
                .frame(width: width, height: 46)
                .scaleEffect(dragX != nil && !reduceMotion ? 1.08 : 1)
                .animation(reduceMotion ? nil : .spring(response: 0.18, dampingFraction: 0.8), value: dragX != nil)
                .offset(x: direction == .rightToLeft ? -x : x)
                .animation(reduceMotion || dragX != nil ? nil : .spring(response: 0.25, dampingFraction: 0.84), value: x)
                HStack(spacing: 0) {
                    ForEach(pages.indices, id: \.self) { i in
                        let active = pages[i] == model.page
                        Image(systemName: ["house","folder","person.2"][i])
                            .symbolVariant(active ? .fill : .none)
                            .font(.system(size: 20, weight: .medium))
                            .frame(width: width, height: 46).contentShape(Rectangle())
                            .accessibilityLabel(pages[i]).accessibilityAddTraits(active ? [.isSelected, .isButton] : .isButton)
                            .accessibilityAction { select(i) }
                    }
                }
            }
            .contentShape(Capsule())
            .gesture(DragGesture(minimumDistance: 0, coordinateSpace: .local)
                .updating($dragX) { value, position, _ in
                    if abs(value.location.y - 23) > 60 { position = nil }
                    else if position != nil || abs(value.translation.width) > 3 { position = value.location.x }
                }
                .onEnded { value in
                    guard width > 0, abs(value.location.y - 23) <= 60 else { return }
                    let slot = min(2, max(0, Int(value.location.x / width)))
                    select(direction == .rightToLeft ? 2 - slot : slot)
                })
        }.frame(height: 46).padding(4).capsuleSurface(interactive: true)
    }

    @ViewBuilder private var dock: some View {
        if #available(iOS 26, *) {
            GlassEffectContainer(spacing: 8) { dockItems }
        } else { dockItems }
    }

    private var dockItems: some View {
        HStack(spacing: 10) {
            tabs
            Button { model.camera = true } label: {
                Image(systemName: "camera").font(.system(size: 21, weight: .medium)).frame(width: 54, height: 54).capsuleSurface(interactive: true)
            }.accessibilityLabel("Camera")
            Button { model.panel = .create } label: {
                Image(systemName: "plus").font(.system(size: 22, weight: .medium)).foregroundStyle(.white)
                    .frame(width: 54, height: 54).capsuleSurface(model.accent, interactive: true)
            }.accessibilityLabel("New document")
        }.frame(maxWidth: 420)
    }
}

struct RecentRow: View {
    let doc: Document
    let grid: Bool
    @State private var photo: UIImage?

    var body: some View {
        let layout = grid ? AnyLayout(VStackLayout(alignment: .leading, spacing: 7)) : AnyLayout(HStackLayout(spacing: 14))
        layout {
            ZStack {
                if let photo {
                    GeometryReader { proxy in
                        Image(uiImage: photo).resizable().scaledToFill().frame(width: proxy.size.width, height: proxy.size.height)
                    }
                } else {
                    DocumentIcon(kind: doc.kind, size: grid ? 38 : 26)
                }
            }
            .frame(width: grid ? nil : 46, height: grid ? 112 : 46)
            .frame(maxWidth: grid ? .infinity : nil)
            .background(Color.secondary.opacity(0.1))
            .clipShape(RoundedRectangle(cornerRadius: grid ? 15 : 12))
            VStack(alignment: .leading, spacing: 3) {
                Text(doc.title).font(.body.weight(.medium)).lineLimit(1).truncationMode(.middle)
                if let time = doc.date {
                    Text(Date(timeIntervalSince1970: time).formatted(.relative(presentation: .numeric))).font(.subheadline).foregroundStyle(.secondary)
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, grid ? 0 : 8).contentShape(Rectangle())
        .task(id: doc.id + (grid ? "-grid" : "-list") + String(doc.date ?? 0)) {
            guard doc.kind == "image", let path = doc.path, path.hasPrefix("local:/") else { return }
            let url = LibraryFiles.directory.appendingPathComponent(String(path.dropFirst(7)))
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
                    Brand().padding(.top, 32)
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
