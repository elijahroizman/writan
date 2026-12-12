import SwiftUI
import UniformTypeIdentifiers
import WebKit

struct Document: Identifiable, Codable, Equatable {
    let id: String
    let kind: String
    let title: String
    var path: String?
    var dirty = false
    var shared = false
    var date: Double?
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
}

struct EditorState: Decodable {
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
    case create, settings, more, save, share, location, pair, folders, join, format, insert
    var id: String { rawValue }
}

@MainActor
final class Workspace: ObservableObject {
    @Published var editor = EditorState()
    @Published var tools: [Tool] = []
    @Published var sheets: [Tool] = []
    @Published var files = [Document]()
    @Published var panel: Panel?
    @Published var machines = Computers.load()
    @Published var remote: Machine?
    @Published var joining = false
    @Published var joinError = ""
    @Published var word: WordState?
    @Published var camera = false
    @Published var scannedCode = ""
    var resumeWord = false
    var findOnDismiss = false
    @Published var readingLibrary = true
    @Published var locations = SavedFolder.load()
    @Published var location: SavedFolder?
    @Published var pickingFolder = false
    @Published var welcome = !UserDefaults.standard.bool(forKey: "completedSetup")
    @Published var picker = false
    @Published var loading = false {
        didSet { if loading != oldValue { monitorOpening() } }
    }
    @Published var canvasID = UUID()
    private var watchdog: Task<Void, Never>?
    private var opening: [String: Any]?
    var canRetry: Bool { opening != nil && !loading && !started }
    private func monitorOpening() {
        watchdog?.cancel()
        guard loading || (started && !ready) else { return }
        watchdog = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 15_000_000_000)
            guard !Task.isCancelled, let self else { return }
            if !ready { startupFailed("The editor didn’t start. Try again.") }
            else {
                loading = false
                error = "Opening is taking longer than expected. You can keep browsing while it finishes."
            }
        }
    }

    func startupFailed(_ message: String) {
        guard !ready else { return }
        watchdog?.cancel()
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
        guard let command = opening, let action = command["action"] as? String else { return }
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
    weak var web: WKWebView?
    var home: Bool { editor.current == nil && !editor.covered }
    var visible: [Document] {
        let active = Set(editor.tabs.compactMap(\.path))
        return files.filter { searching ? $0.title.localizedCaseInsensitiveContains(search) : !active.contains($0.id) }
    }

    init() {
        theme = UserDefaults.standard.string(forKey: "appearance") ?? "system"
        if let data = UserDefaults.standard.data(forKey: "mobileColors"),
           let preferences = try? JSONDecoder().decode(ThemeChoices.self, from: data) { apply(preferences) }
        name = UserDefaults.standard.string(forKey: "mobileName") ?? ""
        detect = UserDefaults.standard.object(forKey: "mobileDetect") as? Bool ?? true
        autosave = UserDefaults.standard.object(forKey: "mobileAutosave") as? Bool ?? true
        // Load the canvas on launch only when a previous session needs recovery.
        started = UserDefaults.standard.bool(forKey: "hasOpenDocuments")
        if started { monitorOpening() }
        refresh()
    }

    func persistPreferences() {
        let defaults = UserDefaults.standard
        defaults.set(theme, forKey: "appearance")
        defaults.set(name, forKey: "mobileName")
        defaults.set(detect, forKey: "mobileDetect")
        defaults.set(autosave, forKey: "mobileAutosave")
        defaults.set(try? JSONEncoder().encode(colors), forKey: "mobileColors")
        apply(colors)
        if ready { syncPreferences() }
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

    func refresh() {
        Task {
            let files = await Task.detached(priority: .userInitiated) { LibraryFiles.list() }.value
            self.files = files
            readingLibrary = false
        }
    }

    func importFiles(_ urls: [URL], temporary: Bool = false) {
        guard !urls.isEmpty else { return }
        loading = true
        Task {
            let result = await Task.detached(priority: .userInitiated) { LibraryFiles.receive(urls) }.value
            if temporary {
                for file in urls where file.deletingLastPathComponent().deletingLastPathComponent().standardizedFileURL == FileManager.default.temporaryDirectory.standardizedFileURL {
                    try? FileManager.default.removeItem(at: file.deletingLastPathComponent())
                }
            }
            if !result.1.isEmpty { error = result.1.joined(separator: "\n") }
            guard !result.0.isEmpty else { loading = false; return }
            refresh()
            send("open", result.0)
        }
    }

    func send(_ action: String, _ value: Any = "") {
        let command: [String: Any] = ["action": action, "value": value, "id": editor.active]
        if ["open", "new", "activate"].contains(action) {
            guard opening == nil || !loading else { return }
            opening = command
            loading = true
            searching = false
            search = ""
        }
        if !started {
            started = true
            monitorOpening()
        }
        if ready { dispatch(command) }
        else { pending.append(command) }
    }

    func restartCanvas() {
        ready = false
        editor = EditorState()
        loading = false
        if let opening { pending = [opening]; loading = true }
        monitorOpening()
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
                tools = []
                sheets = []
                if let path = next.current?.path { LibraryFiles.touch(path) }
            }
            if next.current == nil && !next.covered && !home { refresh() }
            if next.tabs.isEmpty != editor.tabs.isEmpty || !ready {
                UserDefaults.standard.set(!next.tabs.isEmpty, forKey: "hasOpenDocuments")
            }
            let closedLast = !editor.tabs.isEmpty && next.tabs.isEmpty && !next.covered
            editor = next
            if closedLast { send("flush", "close") }
            if !home || (ready && opening == nil) {
                opening = nil
                loading = false
            }
        case "flushed":
            if data["closing"] as? Bool == true { releaseIdleCanvas() }
        case "tools":
            guard data["id"] as? String == editor.active else { return }
            tools = try decode([Tool].self, data["tools"] ?? [])
            sheets = try decode([Tool].self, data["sheets"] ?? [])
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

enum LibraryFiles {
    static let directory = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    static let extensions = ["docx":"docx", "pptx":"pptx", "ppt":"pptx", "xlsx":"xlsx", "xlsm":"xlsx",
                             "pdf":"pdf", "txt":"txt", "md":"md", "markdown":"md", "csv":"csv", "tsv":"csv"]
    static func kind(_ url: URL) -> String? {
        let ext = url.pathExtension.lowercased()
        return extensions[ext] ?? (UTType(filenameExtension: ext)?.conforms(to: .image) == true ? "image" : nil)
    }

    static func touch(_ path: String) {
        var times = UserDefaults.standard.dictionary(forKey: "opened") as? [String: Double] ?? [:]
        times[path] = Date().timeIntervalSince1970
        UserDefaults.standard.set(Dictionary(uniqueKeysWithValues: times.sorted { $0.value > $1.value }.prefix(100).map { ($0.key, $0.value) }), forKey: "opened")
    }

    static func list() -> [Document] {
        let times = UserDefaults.standard.dictionary(forKey: "opened") as? [String: Double] ?? [:]
        let keys: Set<URLResourceKey> = [.isRegularFileKey, .contentModificationDateKey, .isSymbolicLinkKey]
        let urls = (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: Array(keys), options: .skipsHiddenFiles)) ?? []
        return urls.compactMap { url -> Document? in
            guard let info = try? url.resourceValues(forKeys: keys), info.isRegularFile == true,
                  info.isSymbolicLink != true, let kind = kind(url) else { return nil }
            let path = "local:/" + url.lastPathComponent
            return Document(id: path, kind: kind, title: url.deletingPathExtension().lastPathComponent,
                            path: path, date: times[path] ?? info.contentModificationDate?.timeIntervalSince1970)
        }.sorted { ($0.date ?? 0) > ($1.date ?? 0) }
    }

    static func receive(_ urls: [URL]) -> ([String], [String]) {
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
                        try FileManager.default.copyItem(at: source, to: target)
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
