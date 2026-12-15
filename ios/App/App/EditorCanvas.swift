import SwiftUI
import WebKit
import UniformTypeIdentifiers
import Security
import CryptoKit

// Retain the old origin so upgrades can read the existing theme, name and pairing records.
private let origin = URL(string: "capacitor://localhost/")!

// The toolbar is already hosted by SwiftUI. Suppress WebKit's additional form navigation row.
final class DocumentWebView: WKWebView {
    override var inputAccessoryView: UIView? { nil }
    private var systemShortcuts: [UIBarButtonItemGroup]?

    // The iPad keyboard's shortcut bar shows Bold, Italic and Underline in place of its own
    // Undo, Redo and Paste, since Undo is already in Writan's tool bar.
    func showShortcuts(_ tools: [Tool], use: @escaping (Tool) -> Void) {
        // WebKit's content view, not the web view, is the first responder while typing.
        guard let content = scrollView.subviews.first(where: { NSStringFromClass(type(of: $0)).hasPrefix("WKContent") }) else { return }
        let item = content.inputAssistantItem
        if systemShortcuts == nil { systemShortcuts = item.leadingBarButtonGroups }
        let symbols = ["Bold": "bold", "Italic": "italic", "Underline": "underline"]
        let buttons = tools.compactMap { tool -> UIBarButtonItem? in
            guard let symbol = symbols[tool.label] else { return nil }
            let button = UIBarButtonItem(image: UIImage(systemName: symbol), primaryAction: UIAction { _ in use(tool) })
            button.accessibilityLabel = tool.label
            button.isSelected = tool.selected
            button.isEnabled = !tool.disabled
            return button
        }
        item.leadingBarButtonGroups = buttons.count == 3
            ? [UIBarButtonItemGroup(barButtonItems: buttons, representativeItem: nil)]
            : systemShortcuts ?? []
    }

    static var showsShortcutBar: Bool { UIDevice.current.userInterfaceIdiom == .pad }
}

struct EditorCanvas: UIViewRepresentable {
    let model: Workspace
    func makeCoordinator() -> CanvasBridge { CanvasBridge(model: model) }
    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = model.dataStore
        config.setURLSchemeHandler(context.coordinator.assets, forURLScheme: "capacitor")
        let failureHandler = WKUserScript(source: """
            window.addEventListener("unhandledrejection", () => {
                if (typeof window.writan !== "function") {
                    window.webkit.messageHandlers.writan.postMessage({event:"startupError",message:"The editor could not initialize."});
                }
            });
            window.addEventListener("error", e => {
                if (typeof window.writan === "function") return;
                if (e.target instanceof HTMLScriptElement || e.message) {
                    window.webkit.messageHandlers.writan.postMessage({event:"startupError",message:
                        e.target instanceof HTMLScriptElement ? "A bundled script could not be read." : "The editor could not initialize."});
                }
            }, true);
            """, injectionTime: .atDocumentStart, forMainFrameOnly: true)
        config.userContentController.addUserScript(failureHandler)
        config.userContentController.addScriptMessageHandler(context.coordinator, contentWorld: .page, name: "writan")
        config.allowsInlineMediaPlayback = true
        let web = DocumentWebView(frame: .zero, configuration: config)
        web.navigationDelegate = context.coordinator
        web.scrollView.delaysContentTouches = false
        web.scrollView.contentInsetAdjustmentBehavior = .never
        web.scrollView.isScrollEnabled = false
        web.isOpaque = false
        web.backgroundColor = .clear
        model.assets = context.coordinator.assets
        model.web = web
        var url = origin
        if let kind = model.requestedKind {
            url.append(queryItems: [URLQueryItem(name: "kind", value: kind)])
        }
        web.load(URLRequest(url: url))
        return web
    }
    func updateUIView(_ view: WKWebView, context: Context) {}
    static func dismantleUIView(_ web: WKWebView, coordinator: CanvasBridge) {
        coordinator.shutdown()
        web.configuration.userContentController.removeScriptMessageHandler(forName: "writan", contentWorld: .page)
        web.navigationDelegate = nil
    }
}

@MainActor
final class Assets: NSObject, WKURLSchemeHandler {
    // Foundation can collapse /private/var to /var on a phone. Normalize both sides.
    private let base = Bundle.main.resourceURL!.appendingPathComponent("public").standardizedFileURL
    private var transfers = [String:Data]()
    private var pending = [ObjectIdentifier: Task<Void,Never>]()

    func publish(_ data: Data) -> String {
        let route = "/transfer/" + UUID().uuidString
        transfers[route] = data
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 30_000_000_000)
            self?.transfers.removeValue(forKey: route)
        }
        return route
    }

    func reset() {
        for job in pending.values { job.cancel() }
        pending.removeAll()
        transfers.removeAll()
    }

    func webView(_ webView: WKWebView, start task: WKURLSchemeTask) {
        guard let url = task.request.url, url.host == origin.host else {
            task.didFailWithError(URLError(.badURL))
            return
        }
        let id = ObjectIdentifier(task)
        let path = url.path == "/" ? "index.html" : url.path
        let transfer = transfers.removeValue(forKey: path)
        let root = base
        pending[id] = Task { [weak self] in
            defer { self?.pending[id] = nil }
            do {
                let (data, mime) = try await Task.detached(priority: .userInitiated) { () -> (Data,String) in
                    if let transfer { return (transfer, "application/octet-stream") }
                    if path.hasPrefix("/document/") {
                        let name = String(path.dropFirst("/document/".count))
                        let file = try LibraryFiles.local(name)
                        return (try Data(contentsOf: file, options: .mappedIfSafe), "application/octet-stream")
                    }
                    let file = root.appendingPathComponent(path).standardizedFileURL
                    guard file.path.hasPrefix(root.path + "/") else { throw URLError(.noPermissionsToReadFile) }
                    let ext = file.pathExtension.lowercased()
                    let mime = ["js":"text/javascript", "mjs":"text/javascript", "css":"text/css",
                                "html":"text/html", "wasm":"application/wasm", "woff2":"font/woff2"][ext]
                        ?? UTType(filenameExtension: ext)?.preferredMIMEType ?? "application/octet-stream"
                    return (try Data(contentsOf: file, options: .mappedIfSafe), mime)
                }.value
                guard !Task.isCancelled else { return }
                let headers = ["Content-Type":mime, "Content-Length":String(data.count), "Cache-Control":"no-store"]
                task.didReceive(HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: headers)!)
                if !data.isEmpty { task.didReceive(data) }
                task.didFinish()
            } catch { if !Task.isCancelled { task.didFailWithError(error) } }
        }
    }

    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {
        pending.removeValue(forKey: ObjectIdentifier(task))?.cancel()
    }
}

// Each transaction owns one staging directory. An interrupted transfer never replaces the original.
private actor OutputFiles {
    struct Output {
        let file: URL
        let handle: FileHandle
        let sharing: Bool
        var digest = SHA256()
    }
    private var active = [String:Output]()

    func abort(_ id: String) {
        if let output = active.removeValue(forKey: id) {
            try? output.handle.close()
            try? FileManager.default.removeItem(at: output.file.deletingLastPathComponent())
        }
    }

    func reset() { for id in Array(active.keys) { abort(id) } }

    private static func hex(_ digest: SHA256.Digest) -> String {
        digest.map { String(format: "%02x", $0) }.joined()
    }

    // Check the current file here so autosave never has to send it back through WebKit.
    private static func matches(_ url: URL, _ expected: String) throws -> Bool {
        guard FileManager.default.fileExists(atPath: url.path) else { return false }
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        var hash = SHA256()
        while let chunk = try handle.read(upToCount: 256 * 1024), !chunk.isEmpty {
            hash.update(data: chunk)
        }
        return hex(hash.finalize()) == expected
    }

    func append(_ id: String, name: String, encoded: String, sharing: Bool, last: Bool, expected: String?) throws -> (URL?, String?) {
        let manager = FileManager.default
        guard encoded.utf8.count <= 1_048_576, let bytes = Data(base64Encoded: encoded) else { throw CocoaError(.fileReadCorruptFile) }
        if active[id] == nil {
            _ = try LibraryFiles.local(name)
            let directory = manager.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try manager.createDirectory(at: directory, withIntermediateDirectories: false)
            let file = directory.appendingPathComponent(name)
            do {
                guard manager.createFile(atPath: file.path, contents: nil) else { throw CocoaError(.fileWriteUnknown) }
                active[id] = Output(file: file, handle: try FileHandle(forWritingTo: file), sharing: sharing)
            } catch { try? manager.removeItem(at: directory); throw error }
        }
        guard let output = active[id], output.file.lastPathComponent == name, output.sharing == sharing else {
            throw CocoaError(.fileWriteInvalidFileName)
        }
        try output.handle.write(contentsOf: bytes)
        if !sharing { active[id]?.digest.update(data: bytes) }
        guard last else { return (nil, nil) }
        try output.handle.close()
        var saved: String?
        if !sharing {
            let target = try LibraryFiles.local(name)
            var failure: NSError?
            var writeError: Error?
            NSFileCoordinator().coordinate(writingItemAt: target, options: .forReplacing, error: &failure) { url in
                do {
                    if let expected, try !Self.matches(url, expected) {
                        throw NSError(domain: "Writan", code: 1, userInfo: [NSLocalizedDescriptionKey: "__WRITAN_CONFLICT__"])
                    }
                    if manager.fileExists(atPath: url.path) { _ = try manager.replaceItemAt(url, withItemAt: output.file) }
                    else { try manager.moveItem(at: output.file, to: url) }
                } catch { writeError = error }
            }
            if let error = writeError ?? failure { throw error }
            if let digest = active[id]?.digest { saved = Self.hex(digest.finalize()) }
            try? manager.removeItem(at: output.file.deletingLastPathComponent())
        }
        active.removeValue(forKey: id)
        return (sharing ? output.file : nil, saved)
    }
}

@MainActor
final class CanvasBridge: NSObject, WKNavigationDelegate, WKScriptMessageHandlerWithReply {
    private let model: Workspace
    let assets = Assets()
    private let outputs = OutputFiles()
    private var guests = [String: Guest]()
    private var connecting = [String: Task<Void, Never>]()
    private lazy var checker = UITextChecker()
    private weak var asking: UIAlertController?
    // Which page a question belongs to. A restarted canvas never sees an older page's question.
    private var page = 0
    init(model: Workspace) { self.model = model }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard let url = action.request.url else { decisionHandler(.cancel); return }
        if url.scheme == origin.scheme && url.host == origin.host { decisionHandler(.allow); return }
        decisionHandler(.cancel)
        if action.navigationType == .linkActivated && ["https","http","mailto"].contains(url.scheme) {
            UIApplication.shared.open(url)
        }
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        if webView === model.web { model.startupFailed(error.localizedDescription) }
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        if webView === model.web { model.startupFailed(error.localizedDescription) }
    }

    func shutdown() {
        for pending in connecting.values { pending.cancel() }
        connecting.removeAll()
        for guest in guests.values { Task { await guest.close() } }
        guests.removeAll()
        // The page that asked is gone.
        page += 1
        asking?.dismiss(animated: false)
        assets.reset()
        Task { [outputs] in await outputs.reset() }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard webView === model.web else { return }
        shutdown()
        if model.editor.tabs.isEmpty && model.home && model.ready && !model.loading && model.panel == nil && !model.joining {
            model.releaseIdleCanvas()
            return
        }
        model.restartCanvas()
        model.error = "The editor restarted. Check your open tabs for recovered edits."
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage,
                               replyHandler reply: @escaping (Any?, String?) -> Void) {
        guard message.webView === model.web, message.frameInfo.isMainFrame, message.frameInfo.request.url?.host == origin.host,
              message.frameInfo.request.url?.scheme == origin.scheme,
              let body = message.body as? [String: Any], let event = body["event"] as? String else {
            reply(nil, "Invalid editor request.")
            return
        }
        let word = body["word"] as? String ?? ""
        do {
            switch event {
            case "learn": UITextChecker.learnWord(word)
            case "check":
                let text = (body["words"] as? [String] ?? []).joined(separator: "\n") as NSString
                let lang = language
                var index = 0
                var errors = [String]()
                while index < text.length {
                    let range = checker.rangeOfMisspelledWord(in: text as String,
                        range: NSRange(location: index, length: text.length - index),
                        startingAt: index, wrap: false, language: lang)
                    if range.location == NSNotFound || range.length == 0 { break }
                    errors.append(text.substring(with: range))
                    index = NSMaxRange(range)
                }
                return reply(["words": errors], nil)
            case "suggest":
                let guesses = checker.guesses(forWordRange: NSRange(location: 0, length: word.utf16.count), in: word, language: language)
                return reply(["words": Array((guesses ?? []).prefix(6))], nil)
            case "joinRoom":
                guard let id = body["id"] as? String, let entry = body["entry"] as? String,
                      let name = body["name"] as? String else { return reply(nil, "Missing invitation.") }
                connecting[id] = Task {
                    defer { connecting[id] = nil }
                    do {
                        let guest = try await joinRoom(entry: entry, name: name, seat: body["seat"] as? String, resume: body["resume"] as? Bool ?? false)
                        try Task.checkCancellation()
                        guests[id] = guest
                        reply(["token":guest.token(), "seat":guest.seat()], nil)
                    } catch { reply(nil, userMessage(error)) }
                }
                return
            case "guestNext", "guestWrite", "guestClose":
                guard let id = body["id"] as? String else { return reply(nil, "Missing session.") }
                if event == "guestClose" {
                    connecting[id]?.cancel()
                    if let guest = guests.removeValue(forKey: id) { Task { await guest.close() } }
                    return reply(nil, nil)
                }
                guard let guest = guests[id] else { return reply(nil, "Connection closed.") }
                Task {
                    do {
                        if event == "guestWrite" {
                            try await guest.write(text: body["text"] as? String ?? "")
                            reply(nil, nil)
                        } else {
                            let data = try await guest.next(first: body["first"] as? Bool == true)
                            if data.first == 1 { reply(["binary":assets.publish(data)], nil) }
                            else { reply(["text":String(decoding: data, as: UTF8.self)], nil) }
                        }
                    } catch { guests[id] = nil; reply(nil, userMessage(error)) }
                }
                return
            case "lookup":
                guard let code = body["code"] as? String, code.range(of: "^[0-9]{6}$", options: .regularExpression) != nil,
                      let url = URL(string: "https://writan-join.floral-bird-5f7a.workers.dev/rooms/" + code) else {
                    return reply(nil, "Invalid code.")
                }
                Task {
                    do {
                        let (data, response) = try await URLSession.shared.data(for: URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 8))
                        reply(["status": (response as? HTTPURLResponse)?.statusCode ?? 500,
                               "body": String(decoding: data, as: UTF8.self)], nil)
                    } catch { reply(nil, error.localizedDescription) }
                }
                return
            case "previewVersion", "preview":
                guard let name = body["name"] as? String,
                      model.editor.tabs.contains(where: { $0.path == "local:/" + name && !$0.dirty && !$0.shared })
                else { return reply("", nil) }
                Task {
                    if event == "previewVersion" { reply(await Pictures.shared.missing(name), nil) }
                    else {
                        if let stamp = body["stamp"] as? String, let data = body["data"] as? String,
                           let url = try? await Pictures.shared.save(name, stamp: stamp, data: data),
                           let index = model.files.firstIndex(where: { $0.id == "local:/" + name }) {
                            model.files[index].thumbnail = url
                        }
                        reply(nil, nil)
                    }
                }
                return
            case "list":
                Task {
                    let files = await Task.detached { LibraryFiles.list() }.value
                    reply(files.map { $0.id }, nil)
                }
                return
            case "ask":
                guard let title = body["title"] as? String, let buttons = body["buttons"] as? [[String: Any]],
                      let cancel = body["cancel"] as? String else { return reply(nil, "Invalid question.") }
                ask(title: title, message: body["message"] as? String, kind: body["kind"] as? String ?? "info",
                    buttons: buttons, cancel: cancel) { reply($0, nil) }
                return
            case "capture":
                guard !model.camera else { return reply("", nil) }
                model.capture = { [weak self] data in
                    if let self, let data { reply(self.assets.publish(data), nil) }
                    else { reply("", nil) }
                }
                model.camera = true
                return
            case "exists":
                guard let name = body["name"] as? String else { return reply(nil, "Missing name.") }
                Task {
                    do {
                        let exists = try await Task.detached { try FileManager.default.fileExists(atPath: LibraryFiles.local(name).path) }.value
                        reply(exists ? "yes" : "no", nil)
                    } catch { reply(nil, error.localizedDescription) }
                }
                return
            case "write", "share":
                guard let name = body["name"] as? String, let encoded = body["data"] as? String,
                      let id = body["transfer"] as? String, let last = body["last"] as? Bool else {
                    return reply(nil, "Invalid file transfer.")
                }
                Task {
                    do {
                        let (file, digest) = try await outputs.append(id, name: name, encoded: encoded,
                            sharing: event == "share", last: last, expected: body["expectedSha256"] as? String)
                        if let file { share(file) }
                        reply(digest, nil)
                    } catch {
                        await outputs.abort(id)
                        reply(nil, error.localizedDescription)
                    }
                }
                return
            default: try model.receive(event, data: body)
            }
            reply(nil, nil)
        } catch { reply(nil, error.localizedDescription) }
    }

    private func share(_ file: URL) {
        if UIDevice.current.userInterfaceIdiom == .phone {
            model.shareFile = ShareFile(url: file)
            return
        }
        guard var controller = model.web?.window?.rootViewController else { return }
        while let presented = controller.presentedViewController, !presented.isBeingDismissed { controller = presented }
        let activity = ShareFile(url: file).activity()
        let view: UIView = controller.view
        // Point at the Share button, or where the title bar's trailing buttons are.
        let anchor = model.shareAnchor.map { view.convert($0, from: nil) }.flatMap { view.bounds.intersects($0) ? $0 : nil }
            ?? CGRect(x: view.bounds.maxX - 70, y: view.safeAreaInsets.top + 4, width: 44, height: 44)
        activity.popoverPresentationController?.sourceView = view
        activity.popoverPresentationController?.sourceRect = anchor
        activity.popoverPresentationController?.permittedArrowDirections = [.up, .down]
        controller.present(activity, animated: true)
    }

    // The canvas's questions as system alerts. One that offers to throw something away
    // (Don’t Save, Delete) is an action sheet from the bottom of an iPhone.
    private func ask(title: String, message: String?, kind: String, buttons: [[String: Any]], cancel: String,
                     answer: @escaping (String) -> Void) {
        // The page waits for exactly one answer.
        var answered = false
        let once = { (value: String) in
            if !answered { answered = true; answer(value) }
        }
        let destructive = buttons.contains { $0["danger"] as? Bool == true }
        let sheet = destructive && kind != "error" && UIDevice.current.userInterfaceIdiom == .phone
        let alert = UIAlertController(title: title, message: message, preferredStyle: sheet ? .actionSheet : .alert)
        var cancelled = false
        for button in buttons {
            let value = button["value"] as? String ?? ""
            let role: UIAlertAction.Style = value == cancel && !cancelled ? .cancel : button["danger"] as? Bool == true ? .destructive : .default
            if role == .cancel { cancelled = true }
            let action = UIAlertAction(title: button["label"] as? String, style: role) { _ in once(value) }
            alert.addAction(action)
            if button["primary"] as? Bool == true && role == .default { alert.preferredAction = action }
        }
        alert.view.tintColor = UIColor(model.accent)
        asking = alert
        show(alert, page: page, waits: 20) { once(cancel) }
    }

    // Closing from the More sheet dismisses that sheet as the question arrives. Wait for it to go,
    // since anything presented on a sheet that's leaving leaves with it. A question that can't
    // be shown is answered Cancel, so the page never waits forever.
    private func show(_ alert: UIAlertController, page: Int, waits: Int, failed: @escaping () -> Void) {
        guard page == self.page else { return }
        guard let root = model.web?.window?.rootViewController else { return failed() }
        var top = root
        var leaving = false
        while let next = top.presentedViewController {
            if next.isBeingDismissed { leaving = true; break }
            top = next
        }
        let expected = model.panel != nil || model.shareFile != nil || model.camera || model.welcome || model.picker
        if leaving || (!expected && top !== root) {
            guard waits > 0 else { return failed() }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
                self?.show(alert, page: page, waits: waits - 1, failed: failed)
            }
            return
        }
        top.present(alert, animated: true)
        // UIKit quietly skips a presentation it can't make.
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak alert] in
            if let alert, alert.presentingViewController == nil { failed() }
        }
    }

    private var language: String {
        let languages = UITextChecker.availableLanguages
        let preferred = model.web?.textInputMode?.primaryLanguage ?? Locale.preferredLanguages.first ?? "en-US"
        let code = preferred.replacingOccurrences(of: "-", with: "_")
        if languages.contains(code) { return code }
        return languages.first(where: { $0.hasPrefix(String(code.prefix(2)) + "_") }) ?? "en_US"
    }

}
