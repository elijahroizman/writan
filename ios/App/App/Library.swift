import SwiftUI
import UniformTypeIdentifiers
import ImageIO

struct WorkspaceView: View {
    @ObservedObject var model: Workspace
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
                    EditorCanvas(model: model)
                    if !model.home && !model.editor.covered && !model.editor.focus && !model.tools.isEmpty {
                        EditorTools(model: model)
                            .padding(.bottom, model.keyboard ? 0 : 6)
                    }
                }
                .opacity(model.home ? 0 : 1)
                .allowsHitTesting(!model.home)
                .accessibilityHidden(model.home)
            }
            if model.home {
                Library(model: model)
                    .transition(.opacity)
            }
            if model.loading {
                ProgressView().padding(18).background(.regularMaterial, in: Circle())
            }
        }
        .animation(reduceMotion ? nil : .easeOut(duration: 0.16), value: model.home)
        .preferredColorScheme(model.theme == "system" ? nil : model.theme == "dark" ? .dark : .light)
        .tint(model.accent)
        .fullScreenCover(isPresented: $model.camera, onDismiss: {
            if !model.scannedCode.isEmpty { model.panel = .join }
        }) { CameraScreen(model: model) }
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
            case .folders:
                if let machine = model.remote { RemoteFolders(model: model, machine: machine) }
            default:
                LibraryPanel(model: model, panel: panel).presentationDragIndicator(.visible)
            }
        }
        .fileImporter(isPresented: $model.picker, allowedContentTypes: [.data], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let files): model.importFiles(files)
            case .failure(let error):
                if (error as NSError).code != NSUserCancelledError { model.error = error.localizedDescription }
            }
        }
        .alert("Writan", isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
            Button("OK") { model.error = nil }
        } message: { Text(model.error ?? "") }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
            if model.home && model.panel == nil && model.ready && model.editor.tabs.isEmpty && !model.loading {
                model.releaseIdleCanvas()
            }
        }
        .onChange(of: phase) { newPhase in
            if newPhase == .active { model.refresh() }
            else if model.ready { model.send("flush") }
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
    @ViewBuilder func capsuleSurface(_ accent: Color? = nil) -> some View {
        if #available(iOS 26, *) {
            self.glassEffect(.regular.tint(accent), in: Capsule())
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
    @Namespace private var dockSelection
    @AppStorage("libraryGrid") private var grid = false
    @FocusState private var searchActive: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                if model.page == "Home" { Brand() }
                else { Text(model.page).font(.title2.bold()) }
                Spacer()
                Button { model.send("preferences"); model.panel = .settings } label: {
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
                        if model.page == "Shared" {
                            action("Join with a code", "person.2") { model.panel = .join }
                            section("Editing together")
                            let joined = model.editor.tabs.filter(\.shared)
                            if joined.isEmpty {
                                Text("No shared documents open").foregroundStyle(.secondary).padding(.vertical, 8)
                            }
                            ForEach(joined) { doc in
                                action(doc.title, doc.symbol) { model.send("activate", doc.id) }
                            }
                        } else {
                            section("Locations")
                            action("Open in Files", "folder") { model.picker = true }
                        }
                        section("Computers")
                        ForEach(model.machines) { machine in
                            action(machine.name, "laptopcomputer") { model.remote = machine; model.panel = .folders }
                        }
                        action("Pair a computer", "plus") { model.panel = .pair }
                    }
                }
                .padding(.horizontal, 18).padding(.bottom, 98)
            }
            .scrollDismissesKeyboard(.interactively)
            .id(model.page)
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
            if matches("Open in Files") { action("Open in Files", "folder") { model.picker = true } }
            if matches("New document") { action("New document", "plus") { model.panel = .create } }
            if matches("Join with a code") { action("Join with a code", "person.2") { model.panel = .join } }
        } else if !model.editor.tabs.isEmpty {
            section("Open tabs")
            ForEach(model.editor.tabs) { doc in
                HStack(spacing: 8) {
                    Button { model.send("activate", doc.id) } label: {
                        HStack(spacing: 12) {
                            Image(systemName: doc.symbol).foregroundStyle(doc.color).frame(width: 24)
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
            action("Open a file", "folder") { model.picker = true }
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

    private var dock: some View {
        HStack(spacing: 10) {
            HStack(spacing: 0) {
                ForEach(["Home", "Browse", "Shared"], id: \.self) { page in
                    let active = page == model.page
                    Button {
                        if page != "Home" && !UserDefaults.standard.bool(forKey: "computersMigrated") { model.send("preferences") }
                        withAnimation(reduceMotion ? nil : .spring(response: 0.32, dampingFraction: 0.86)) { model.page = page }
                    } label: {
                        Image(systemName: page == "Home" ? "house" : page == "Browse" ? "folder" : "person.2")
                            .symbolVariant(active ? .fill : .none)
                            .font(.system(size: 20, weight: .medium))
                            .frame(maxWidth: .infinity, minHeight: 46)
                            .background {
                                if active {
                                    Capsule().fill(Color.primary.opacity(0.085))
                                        .matchedGeometryEffect(id: "tab", in: dockSelection)
                                }
                            }
                            .contentShape(Rectangle())
                    }.accessibilityLabel(page).accessibilityAddTraits(active ? .isSelected : [])
                }
            }.padding(4).capsuleSurface()
            Button { model.camera = true } label: {
                Image(systemName: "camera").font(.system(size: 21, weight: .medium)).frame(width: 54, height: 54).capsuleSurface()
            }.accessibilityLabel("Camera")
            Button { model.panel = .create } label: {
                Image(systemName: "plus").font(.system(size: 22, weight: .medium)).foregroundStyle(.white)
                    .frame(width: 54, height: 54).capsuleSurface(model.accent)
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
                    Image(systemName: doc.symbol).font(.system(size: grid ? 30 : 21)).foregroundStyle(doc.color)
                }
            }
            .frame(width: grid ? nil : 46, height: grid ? 112 : 46)
            .frame(maxWidth: grid ? .infinity : nil)
            .background(doc.color.opacity(0.09))
            .clipShape(RoundedRectangle(cornerRadius: grid ? 15 : 12))
            VStack(alignment: .leading, spacing: 3) {
                Text(doc.title).font(.body.weight(.medium)).lineLimit(1).truncationMode(.middle)
                if let time = doc.date {
                    Text(Date(timeIntervalSince1970: time).formatted(.relative(presentation: .numeric))).font(.subheadline).foregroundStyle(.secondary)
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, grid ? 0 : 8).contentShape(Rectangle())
        .task(id: doc) {
            guard doc.kind == "image", let path = doc.path, path.hasPrefix("local:/") else { return }
            let url = LibraryFiles.directory.appendingPathComponent(String(path.dropFirst(7)))
            let cg = await Task.detached(priority: .utility) { () -> CGImage? in
                guard let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
                return CGImageSourceCreateThumbnailAtIndex(source, 0, [
                    kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                    kCGImageSourceThumbnailMaxPixelSize: 480
                ] as CFDictionary)
            }.value
            if !Task.isCancelled, let cg { photo = UIImage(cgImage: cg) }
        }
    }
}
