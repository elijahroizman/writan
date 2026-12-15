import SwiftUI
import UniformTypeIdentifiers
import WebKit
import CryptoKit

struct Document: Identifiable, Codable, Equatable {
    let id: String
    let kind: String
    let title: String
    var path: String?
    var dirty = false
    var shared = false
    var date: Double?
    var thumbnail: URL?
    var icon: some View { DocumentIcon(kind: kind) }
    static let kinds = [
        Document(id: "docx", kind: "docx", title: "Word document"),
        Document(id: "xlsx", kind: "xlsx", title: "Spreadsheet"),
        Document(id: "pptx", kind: "pptx", title: "Presentation"),
        Document(id: "md", kind: "md", title: "Markdown"),
        Document(id: "txt", kind: "txt", title: "Plain text")
    ]
}

struct Tool: Identifiable, Decodable, Equatable {
    let id: String
    let label: String
    let selected: Bool
    let disabled: Bool
    let color: String?
    var state: String { "\(id) \(selected) \(disabled)" }
}

struct EditorState: Decodable, Equatable {
    var tabs: [Document] = []
    var active: String = "home"
    var covered = false
    var typing = false
    var focus = false
    var status = ""
    var canFind = false
    var current: Document? { tabs.first { $0.id == active } }
}

enum Panel: String, Identifiable {
    case create, settings, more, save, share, location, pair, join, format, insert
    var id: String { rawValue }
}

@MainActor
final class Workspace: ObservableObject {
    /// "main" for the window Writan always had. Every other window has its own storage.
    let window: String
    private static var windows = Set<String>()
    private static let preferencesChanged = Notification.Name("WritanPreferencesChanged")
    private var preferenceObserver: NSObjectProtocol?

    static func claim(_ stored: String) -> String {
        let id = !stored.isEmpty && !windows.contains(stored) ? stored : windows.contains("main") ? UUID().uuidString : "main"
        windows.insert(id)
        return id
    }

    static func release(_ window: String) { windows.remove(window) }

    static func forget(_ window: String) {
        guard window != "main" else { return }
        UserDefaults.standard.removeObject(forKey: "hasOpenDocuments." + window)
        if #available(iOS 17, *), let id = UUID(uuidString: window) {
            WKWebsiteDataStore.remove(forIdentifier: id) { _ in }
        }
    }

    private var openKey: String { window == "main" ? "hasOpenDocuments" : "hasOpenDocuments." + window }

    /// The page storage for this window: open tabs, drafts and undo history.
    var dataStore: WKWebsiteDataStore {
        guard window != "main" else { return .default() }
        if #available(iOS 17, *), let id = UUID(uuidString: window) { return WKWebsiteDataStore(forIdentifier: id) }
        return .nonPersistent()
    }

    @Published var editor = EditorState()
    @Published var tools: [Tool] = []
    @Published var sheets: [Tool] = []
    @Published var files = [Document]()
    @Published var appIcon = UIApplication.shared.alternateIconName
    @Published private(set) var opened = UserDefaults.standard.dictionary(forKey: "opened") as? [String: Double] ?? [:]
    @Published var recentDays = UserDefaults.standard.object(forKey: "recentDays") as? Int ?? 3 {
        didSet {
            UserDefaults.standard.set(recentDays, forKey: "recentDays")
            updateHistory(opened)
        }
    }
    private var revision = 0
    @Published var panel: Panel?
    @Published var shareFile: ShareFile?
    /// Where the Share button is on screen, so a popover can point at it.
    var shareAnchor: CGRect?
    @Published var machines = Computers.load()
    @Published var joining = false
    @Published var joinError = ""
    @Published var word: WordState?
    @Published var camera = false
    var capture: ((Data?) -> Void)?
    @Published var scannedCode = ""
    var resumeWord = false
    var findOnDismiss = false
    @Published var readingLibrary = true
    @Published var locations = SavedFolder.load()
    @Published var location: SavedFolder?
    @Published var pickingFolder = false
    @Published var welcome = !UserDefaults.standard.bool(forKey: "completedSetup")
    @Published var picker = false
    @Published var imports = 0
    private var retryCommand: [String: Any]?
    private var backgroundSave: UIBackgroundTaskIdentifier = .invalid
    var needsReload = false
    @Published var loading = false {
        didSet { if loading != oldValue { monitorOpening() } }
    }
    @Published var canvasID = UUID()
    private var watchdog: Task<Void, Never>?
    private var opening: [String: Any]?
    // Pass only the requested format to a cold canvas. File names and contents
    // stay in the normal open command, which waits for draft recovery.
    var requestedKind: String? {
        switch opening?["action"] as? String {
        case "new": return opening?["value"] as? String
        case "open":
            guard let path = (opening?["value"] as? [String])?.last else { return nil }
            return LibraryFiles.kind(URL(fileURLWithPath: path))
        default: return nil
        }
    }
    var canRetry: Bool { retryCommand != nil && !loading && !started }
    private func monitorOpening() {
        watchdog?.cancel()
        guard loading || (started && !ready) else { return }
        watchdog = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 15_000_000_000)
            guard !Task.isCancelled, let self else { return }
            if !ready { startupFailed("The editor didn’t start. Try again.") }
            else {
                opening = nil
                loading = false
                error = "Opening is taking longer than expected. You can keep browsing while it finishes."
            }
        }
    }

    func startupFailed(_ message: String) {
        guard !ready else { return }
        watchdog?.cancel()
        retryCommand = opening
        opening = nil
        pending.removeAll()
        started = false
        web = nil
        canvasID = UUID()
        loading = false
        joining = false
        joinError = panel == .join ? message : ""
        if panel != .join { error = message }
    }

    func retryOpen() {
        guard let command = retryCommand, let action = command["action"] as? String else { return }
        send(action, command["value"] ?? "")
    }

    @Published var error: String?
    @Published var started = false
    @Published var search = ""
    @Published var page = "Home"
    @Published var searching = false
    @Published var keyboard = false
    @Published var name = ""
    @Published var ready = false
    @Published var autosave = true
    @Published var detect = true
    @Published var colors = ThemeChoices.builtIn
    @Published var draft: Palette?
    @Published var themeError = ""
    @Published var theme = "system"
    @Published var accent = Color.blue
    @Published var background = Color(uiColor: .systemBackground)
    private var pending = [[String: Any]]()
    weak var assets: Assets?
    weak var web: WKWebView?
    var home: Bool { editor.current == nil && !editor.covered }
    var visible: [Document] {
        if searching { return files.filter { search.isEmpty || $0.title.localizedCaseInsensitiveContains(search) } }
        let active = Set(editor.tabs.compactMap(\.path))
        return files.compactMap { file -> Document? in
            guard let time = opened[file.id], !active.contains(file.id) else { return nil }
            var recent = file
            recent.date = time
            return recent
        }.sorted { ($0.date ?? 0) > ($1.date ?? 0) }
    }

    init(window: String = "main") {
        self.window = window
        loadPreferences()
        // Load the canvas on launch only when a previous session needs recovery.
        started = UserDefaults.standard.bool(forKey: openKey)
        if started { monitorOpening() }
        refresh()
        // Settings changed in another window apply here too.
        preferenceObserver = NotificationCenter.default.addObserver(forName: Self.preferencesChanged, object: nil, queue: .main) { [weak self] note in
            let sender = ObjectIdentifier(note.object as AnyObject)
            Task { @MainActor in
                guard let self, sender != ObjectIdentifier(self) else { return }
                self.loadPreferences()
                if self.ready { self.syncPreferences() }
            }
        }
    }

    private func loadPreferences() {
        theme = UserDefaults.standard.string(forKey: "appearance") ?? "system"
        if let data = UserDefaults.standard.data(forKey: "mobileColors"),
           var preferences = try? JSONDecoder().decode(ThemeChoices.self, from: data) {
            preferences.choices = preferences.choices.filter(\.custom) + ThemeChoices.builtIn.choices
            apply(preferences)
        }
        name = UserDefaults.standard.string(forKey: "mobileName") ?? ""
        detect = UserDefaults.standard.object(forKey: "mobileDetect") as? Bool ?? true
        autosave = UserDefaults.standard.object(forKey: "mobileAutosave") as? Bool ?? true
    }

    func persistPreferences() {
        let defaults = UserDefaults.standard
        defaults.set(theme, forKey: "appearance")
        defaults.set(name, forKey: "mobileName")
        defaults.set(detect, forKey: "mobileDetect")
        defaults.set(autosave, forKey: "mobileAutosave")
        var saved = colors
        saved.choices.removeAll { !$0.custom }
        defaults.set(try? JSONEncoder().encode(saved), forKey: "mobileColors")
        apply(colors)
        if ready { syncPreferences() }
        NotificationCenter.default.post(name: Self.preferencesChanged, object: self)
    }

    private func syncPreferences() {
        guard let json = try? JSONSerialization.jsonObject(with: JSONEncoder().encode(colors)) else { return }
        send("preferences", ["colors":json, "theme":theme, "autosave":autosave, "name":name, "detect":detect] as [String:Any])
    }

    var systemDark = false
    func updateScheme(_ scheme: ColorScheme) {
        systemDark = scheme == .dark
        apply(colors)
    }

    private func apply(_ preferences: ThemeChoices) {
        colors = preferences
        guard let palette = preferences.current(dark: theme == "dark" || (theme == "system" && systemDark)), palette.id != "workspace" else {
            accent = .blue
            background = Color(uiColor: .systemBackground)
            return
        }
        accent = Color(hex: palette.accent)
        background = Color(uiColor: UIColor { traits in
            let dark = traits.userInterfaceStyle == .dark
            let rgb = Int((dark ? palette.dark : palette.light).dropFirst(), radix: 16) ?? 0
            func channel(_ n: Int) -> CGFloat {
                let c = CGFloat((rgb >> n) & 255)/255
                return dark ? c * 0.6 : 0.74 + c * 0.26
            }
            return UIColor(red: channel(16), green: channel(8), blue: channel(0), alpha: 1)
        })
    }

    func removeRecent(_ path: String? = nil) {
        updateHistory(path == nil ? [:] : opened.filter { $0.key != path })
    }

    private func updateHistory(_ history: [String: Double]) {
        let cutoff = Date().timeIntervalSince1970 - Double(recentDays) * 86_400
        let latest = history.filter { $0.value >= cutoff && $0.key.hasPrefix("local:/") }
            .sorted { $0.value > $1.value }.prefix(30)
        let kept = Dictionary(uniqueKeysWithValues: latest.map { ($0.key, $0.value) })
        guard kept != opened else { return }
        let removed = opened.keys.contains { kept[$0] == nil }
        opened = kept
        UserDefaults.standard.set(kept, forKey: "opened")
        if removed {
            Task { await Pictures.shared.prune() }
        }
    }

    func refresh() {
        revision += 1
        let current = revision
        Task {
            let files = await Task.detached(priority: .userInitiated) { LibraryFiles.list() }.value
            guard current == revision else { return }
            var history = opened
            // Seed legacy libraries just once. A removed file must never reappear from its mtime.
            if !UserDefaults.standard.bool(forKey: "historyMigrated") {
                for file in files where history[file.id] == nil { history[file.id] = file.date }
                UserDefaults.standard.set(true, forKey: "historyMigrated")
            }
            updateHistory(history)
            if self.files != files { self.files = files }
            if readingLibrary {
                readingLibrary = false
                await Pictures.shared.prune()
            }
        }
    }

    func importFiles(_ urls: [URL], temporary: Bool = false) {
        guard !urls.isEmpty else { return }
        imports += 1
        Task {
            defer { imports -= 1 }
            let result = await Task.detached(priority: .userInitiated) {
                LibraryFiles.receive(urls, move: temporary)
            }.value
            if temporary {
                for file in urls where file.deletingLastPathComponent().deletingLastPathComponent().standardizedFileURL == FileManager.default.temporaryDirectory.standardizedFileURL {
                    try? FileManager.default.removeItem(at: file.deletingLastPathComponent())
                }
            }
            if !result.1.isEmpty { error = result.1.joined(separator: "\n") }
            guard !result.0.isEmpty else { return }
            refresh()
            send("open", result.0)
        }
    }

    func send(_ action: String, _ value: Any = "") {
        let command: [String: Any] = ["action": action, "value": value, "id": editor.active]
        if ["open", "new", "activate"].contains(action) {
            if let previous = opening, action == "open", previous["value"] as? [String] == value as? [String] { return }
            retryCommand = nil
            opening = command
            loading = true
            if searching { searching = false }
            if !search.isEmpty { search = "" }
        }
        if !started {
            started = true
            monitorOpening()
        }
        if ready { dispatch(command) }
        else { pending.append(command) }
    }

    func saveForBackground() {
        guard ready, backgroundSave == .invalid, editor.tabs.contains(where: { $0.dirty }) else { return }
        backgroundSave = UIApplication.shared.beginBackgroundTask { [weak self] in self?.endBackgroundSave() }
        send("flush", "background")
    }

    func endBackgroundSave() {
        if backgroundSave != .invalid { UIApplication.shared.endBackgroundTask(backgroundSave) }
        backgroundSave = .invalid
    }

    func resumeCanvas() {
        if needsReload {
            needsReload = false
            monitorOpening()
            web?.reload()
        }
    }

    func restartCanvas() {
        endBackgroundSave()
        ready = false
        editor = EditorState()
        loading = false
        if let opening { pending = [opening]; loading = true }
        needsReload = true
        if UIApplication.shared.applicationState == .active { resumeCanvas() }
        else { watchdog?.cancel() }
    }

    func releaseIdleCanvas() {
        guard editor.tabs.isEmpty, home, ready, !joining, !loading, panel == nil else { return }
        web?.stopLoading()
        web = nil
        ready = false
        started = false
        tools = []
        sheets = []
        word = nil
    }

    private func dispatch(_ command: [String: Any]) {
        // evaluateJavaScript preserves the user gesture needed by WebKit to show the keyboard.
        guard let data = try? JSONSerialization.data(withJSONObject: command) else { return }
        let json = String(decoding: data, as: UTF8.self)
        web?.evaluateJavaScript("void window.writan(\(json))") { [weak self] _, error in
            if let error {
                self?.opening = nil
                self?.loading = false
                self?.error = error.localizedDescription
            }
        }
    }

    func receive(_ event: String, data: [String: Any]) throws {
        func decode<T: Decodable>(_ type: T.Type, _ json: Any) throws -> T {
            try JSONDecoder().decode(type, from: JSONSerialization.data(withJSONObject: json))
        }
        switch event {
        case "ready":
            ready = true
            if !loading { watchdog?.cancel() }
            syncPreferences()
            pending.forEach(dispatch)
            pending.removeAll()
        case "state":
            let next = try decode(EditorState.self, data)
            if next.active != editor.active {
                if !tools.isEmpty { tools = [] }
                if !sheets.isEmpty { sheets = [] }
            }
            // The initial state arrives before ready. Restoring inactive tabs isn't a new open.
            if ready && (next.tabs != editor.tabs || next.active != editor.active) {
                var history = opened
                let previous = Set(editor.tabs.compactMap(\.path))
                for tab in next.tabs where !tab.shared {
                    guard let path = tab.path, path.hasPrefix("local:/") else { continue }
                    if !previous.contains(path) || (next.active != editor.active && tab.id == next.active) {
                        history[path] = Date().timeIntervalSince1970
                    }
                }
                if history != opened { updateHistory(history) }
            }
            if next.current == nil && !next.covered && !home { refresh() }
            if next.tabs.isEmpty != editor.tabs.isEmpty || !ready {
                UserDefaults.standard.set(!next.tabs.isEmpty, forKey: openKey)
            }
            let closedLast = !editor.tabs.isEmpty && next.tabs.isEmpty && !next.covered
            if editor != next { editor = next }
            if closedLast { send("flush", "close") }
            if !home || (ready && opening == nil) {
                opening = nil
                if loading { loading = false }
            }
        case "openFailed":
            opening = nil
            loading = false
            if !editor.covered { error = "This document is unavailable. Try opening it from Browse." }
        case "flushed":
            if data["background"] as? Bool == true { endBackgroundSave() }
            if data["closing"] as? Bool == true { releaseIdleCanvas() }
        case "tools":
            guard data["id"] as? String == editor.active else { return }
            let buttons = try decode([Tool].self, data["tools"] ?? [])
            let worksheets = try decode([Tool].self, data["sheets"] ?? [])
            if tools != buttons {
                tools = buttons
                (web as? DocumentWebView)?.showShortcuts(buttons) { [weak self] in self?.use($0) }
            }
            if sheets != worksheets { sheets = worksheets }
        case "wordState":
            if data["id"] as? String == editor.active { word = try decode(WordState.self, data) }
        case "joined":
            joining = false
            panel = nil
        case "joinError":
            joining = false
            joinError = data["message"] as? String ?? "Couldn’t join this document."
        case "startupError":
            startupFailed("Couldn’t load the editor. " + (data["message"] as? String ?? "Please try again."))
        case "settings":
            if !UserDefaults.standard.bool(forKey: "computersMigrated"), let old = data["machines"] as? [[String: Any]] {
                let records = try old.map { try Machine(String(decoding: JSONSerialization.data(withJSONObject: $0), as: UTF8.self)) }
                let combined = machines + records.filter { record in !machines.contains { $0.id == record.id } }
                try Computers.save(combined)
                machines = combined
                UserDefaults.standard.set(true, forKey: "computersMigrated")
            }
            // Only adopt settings from a previous WebKit installation once.
            let defaults = UserDefaults.standard
            if defaults.data(forKey: "mobileColors") == nil, let json = data["colors"] {
                apply(try decode(ThemeChoices.self, json))
            }
            if defaults.string(forKey: "mobileName") == nil { name = data["name"] as? String ?? "" }
            if defaults.object(forKey: "mobileAutosave") == nil { autosave = data["autosave"] as? Bool ?? true }
            if defaults.object(forKey: "mobileDetect") == nil { detect = data["detect"] as? Bool ?? true }
            if defaults.string(forKey: "appearance") == nil { theme = data["theme"] as? String ?? "system" }
            if !ready { persistPreferences() }
        case "error":
            opening = nil
            loading = false
            error = data["message"] as? String
        default: break
        }
    }
}

// Actions shared by the tool bars, the keyboard's shortcut bar and the keyboard commands.
extension Workspace {
    func use(_ tool: Tool) {
        if editor.current?.kind == "docx", ["Format","Insert"].contains(tool.label) {
            resumeWord = editor.typing
            word = nil
            send("word", ["open"])
            panel = tool.label == "Insert" ? .insert : .format
        } else {
            if tool.label == "Edit" { web?.becomeFirstResponder() }
            send("tool", tool.id)
        }
    }

    var canSave: Bool { editor.current.map { !$0.shared } ?? false }

    func save() {
        guard let doc = editor.current, !doc.shared else { return }
        if doc.path == nil { panel = .save } else { panel = nil; send("save") }
    }

    func find() {
        guard editor.current != nil, editor.canFind else { return }
        if panel != nil {
            findOnDismiss = true
            panel = nil
        } else {
            web?.becomeFirstResponder()
            send("find")
        }
    }

    func closeDocument() {
        guard let doc = editor.current else { return }
        panel = nil
        send("close", doc.id)
    }

    /// What a closed panel asked for: Find, or the Word editor's selection back.
    func panelClosed() {
        if findOnDismiss {
            findOnDismiss = false
            web?.becomeFirstResponder()
            send("find")
        }
        if resumeWord {
            resumeWord = false
            send("word", ["resume"])
        }
    }

    func showCreate() { panel = .create }

    func showPicker() {
        pickingFolder = false
        picker = true
    }
}

enum LibraryFiles {
    static let directory = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    static let extensions = ["docx":"docx", "pptx":"pptx", "ppt":"pptx", "xlsx":"xlsx", "xlsm":"xlsx",
                             "pdf":"pdf", "txt":"txt", "md":"md", "markdown":"md", "csv":"csv", "tsv":"csv"]
    static func kind(_ url: URL) -> String? {
        let ext = url.pathExtension.lowercased()
        return extensions[ext] ?? (UTType(filenameExtension: ext)?.conforms(to: .image) == true ? "image" : nil)
    }

    static func local(_ name: String) throws -> URL {
        guard !name.isEmpty, !name.hasPrefix("."), !name.contains("/"), !name.contains("\\"),
              !name.contains("\0") else { throw CocoaError(.fileReadInvalidFileName) }
        let file = directory.appendingPathComponent(name)
        guard file.resolvingSymlinksInPath().deletingLastPathComponent().path == directory.resolvingSymlinksInPath().path,
              (try? file.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink) != true else {
            throw CocoaError(.fileReadNoPermission)
        }
        return file
    }

    static func list() -> [Document] {
        let recent = UserDefaults.standard.dictionary(forKey: "opened") ?? [:]
        let pictures = Set((try? FileManager.default.contentsOfDirectory(atPath: Pictures.directory.path)) ?? [])
        let keys: Set<URLResourceKey> = [.isRegularFileKey, .contentModificationDateKey, .isSymbolicLinkKey, .fileSizeKey]
        let urls = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: Array(keys), options: .skipsHiddenFiles)) ?? []
        return urls.compactMap { url -> Document? in
            guard let info = try? url.resourceValues(forKeys: keys), info.isRegularFile == true,
                  info.isSymbolicLink != true, let kind = kind(url) else { return nil }
            let path = "local:/" + url.lastPathComponent
            var doc = Document(id: path, kind: kind, title: url.deletingPathExtension().lastPathComponent,
                               path: path, date: info.contentModificationDate?.timeIntervalSince1970)
            if kind == "image" { doc.thumbnail = url }
            else if recent[path] != nil, !pictures.isEmpty, let key = Pictures.key(url, info), pictures.contains(key) {
                doc.thumbnail = Pictures.directory.appendingPathComponent(key)
            }
            return doc
        }.sorted { ($0.date ?? 0) > ($1.date ?? 0) }
    }

    static func receive(_ urls: [URL], move: Bool = false) -> ([String], [String]) {
        var paths = [String](), errors = [String]()
        for url in urls {
            guard url.isFileURL, kind(url) != nil, !url.lastPathComponent.hasPrefix(".") else {
                errors.append("Unsupported file “\(url.lastPathComponent)”.")
                continue
            }
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            var target = directory.appendingPathComponent(url.lastPathComponent)
            if url.resolvingSymlinksInPath() != target.resolvingSymlinksInPath() {
                var failure: NSError?
                var copyError: Error?
                NSFileCoordinator().coordinate(readingItemAt: url, options: [], error: &failure) { source in
                    do {
                        let info = try source.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
                        guard info.isRegularFile == true, info.isSymbolicLink != true else { throw CocoaError(.fileReadUnsupportedScheme) }
                        var index = 2
                        while FileManager.default.fileExists(atPath: target.path) {
                            target = directory.appendingPathComponent("\(url.deletingPathExtension().lastPathComponent) \(index).\(url.pathExtension)")
                            index += 1
                        }
                        if move { try FileManager.default.moveItem(at: source, to: target) }
                        else { try FileManager.default.copyItem(at: source, to: target) }
                    } catch { copyError = error }
                }
                if let error = copyError ?? failure {
                    errors.append(error.localizedDescription)
                    continue
                }
            }
            paths.append("local:/" + target.lastPathComponent)
        }
        return (paths, errors)
    }
}

// One small JPEG per recent document. The 30-entry history bounds storage to 3.75 MiB.
// Only visible rows decode pixels. Closing a tab drops the editor's drawing resources.
actor Pictures {
    static let shared = Pictures()
    static let directory = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("RecentPictures")

    static func key(_ url: URL, _ info: URLResourceValues) -> String? {
        guard let date = info.contentModificationDate, let size = info.fileSize else { return nil }
        let version = "\(url.lastPathComponent)/\(date.timeIntervalSince1970.bitPattern)/\(size)"
        return SHA256.hash(data: Data(version.utf8)).map { String(format: "%02x", $0) }.joined()
    }

    private func version(_ name: String) -> String? {
        guard let url = try? LibraryFiles.local(name),
              let info = try? url.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey]) else { return nil }
        return Self.key(url, info)
    }

    private var history: [String] {
        Array((UserDefaults.standard.dictionary(forKey: "opened") ?? [:]).keys)
    }

    func missing(_ name: String) -> String {
        guard history.contains("local:/" + name), let key = version(name),
              !FileManager.default.fileExists(atPath: Self.directory.appendingPathComponent(key).path) else { return "" }
        return key
    }

    func save(_ name: String, stamp: String, data: String) throws -> URL? {
        guard !stamp.isEmpty, stamp == missing(name), data.utf8.count <= 174_764,
              let bytes = Data(base64Encoded: data), bytes.count <= 131_072, bytes.starts(with: [0xff, 0xd8, 0xff]) else { return nil }
        try FileManager.default.createDirectory(at: Self.directory, withIntermediateDirectories: true)
        prune()
        let url = Self.directory.appendingPathComponent(stamp)
        try bytes.write(to: url, options: [.atomic, .completeFileProtection])
        return url
    }

    func prune() {
        guard let files = try? FileManager.default.contentsOfDirectory(at: Self.directory, includingPropertiesForKeys: nil) else { return }
        let keep = Set(history.compactMap { version(String($0.dropFirst(7))) })
        for file in files where !keep.contains(file.lastPathComponent) { try? FileManager.default.removeItem(at: file) }
    }
}
