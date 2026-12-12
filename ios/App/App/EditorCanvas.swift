import SwiftUI
import WebKit
import UniformTypeIdentifiers
import Security

// Retain the old origin so upgrades can read the existing theme, name and pairing records.
private let origin = URL(string: "capacitor://localhost/")!

// The toolbar is already hosted by SwiftUI. Suppress WebKit's additional form navigation row.
private final class DocumentWebView: WKWebView {
    override var inputAccessoryView: UIView? { nil }
}

struct EditorCanvas: UIViewRepresentable {
    let model: Workspace
    func makeCoordinator() -> CanvasBridge { CanvasBridge(model: model) }
    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.setURLSchemeHandler(context.coordinator.assets, forURLScheme: "capacitor")
        let failureHandler = WKUserScript(source: """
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
        model.web = web
        web.load(URLRequest(url: origin))
        return web
    }
    func updateUIView(_ view: WKWebView, context: Context) {}
    static func dismantleUIView(_ web: WKWebView, coordinator: CanvasBridge) {
        web.configuration.userContentController.removeScriptMessageHandler(forName: "writan", contentWorld: .page)
        web.navigationDelegate = nil
    }
}

@MainActor
fileprivate final class Assets: NSObject, WKURLSchemeHandler {
    // A single-use path keeps the file out of JS strings and the response cache.
    var reads = [String:URL]()

    func webView(_ webView: WKWebView, start task: WKURLSchemeTask) {
        guard let url = task.request.url, url.host == origin.host,
              let root = Bundle.main.resourceURL?.appendingPathComponent("public") else {
            task.didFailWithError(URLError(.badURL))
            return
        }
        let path = url.path == "/" ? "index.html" : url.path
        if let source = reads.removeValue(forKey: path) {
            do {
                let bytes = try Data(contentsOf: source, options: .mappedIfSafe)
                task.didReceive(HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1",
                    headerFields: ["Content-Type":"application/octet-stream", "Cache-Control":"no-store"])!)
                task.didReceive(bytes)
                task.didFinish()
            } catch { task.didFailWithError(error) }
            return
        }
        // Foundation may collapse /private/var into /var on physical devices. Compare
        // like with like, including the bundle root, and reject traversal components.
        let base = root.standardizedFileURL
        let file = base.appendingPathComponent(path).standardizedFileURL
        guard file.path.hasPrefix(base.path + "/") else {
            task.didFailWithError(URLError(.noPermissionsToReadFile))
            return
        }
        do {
            let data = try Data(contentsOf: file, options: .mappedIfSafe)
            let mime = ["js":"text/javascript", "mjs":"text/javascript", "css":"text/css",
                        "html":"text/html", "wasm":"application/wasm", "woff2":"font/woff2"][file.pathExtension]
                ?? UTType(filenameExtension: file.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
            task.didReceive(HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1",
                                         headerFields: ["Content-Type":mime, "Content-Length":"\(data.count)"])!)
            task.didReceive(data)
            task.didFinish()
        } catch { task.didFailWithError(error) }
    }
    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {}
}

@MainActor
final class CanvasBridge: NSObject, WKNavigationDelegate, WKScriptMessageHandlerWithReply {
    private let model: Workspace
    fileprivate let assets = Assets()
    private var guests = [String: Guest]()
    private var connecting = [String: Task<Void, Never>]()
    private lazy var checker = UITextChecker()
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

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        for pending in connecting.values { pending.cancel() }
        connecting.removeAll()
        guests.removeAll()
        assets.reads.removeAll()
        model.restartCanvas()
        model.error = "The editor restarted. Check your open tabs for recovered edits."
        webView.reload()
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
                            if data.first == 1 { reply(["binary":data.base64EncodedString()], nil) }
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
            case "list":
                Task {
                    let files = await Task.detached { LibraryFiles.list() }.value
                    reply(files.map { $0.id }, nil)
                }
                return
            case "read", "write", "exists", "share":
                guard let name = body["name"] as? String, !name.isEmpty, !name.hasPrefix("."),
                      !name.contains("/"), !name.contains("\\") else { return reply(nil, "Invalid file name.") }
                let encoded = body["data"] as? String
                Task {
                    do {
                        let value = try await Task.detached(priority: .userInitiated) { () -> String in
                            let directory = event == "share" ? FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString) : LibraryFiles.directory
                            if event == "share" { try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false) }
                            let file = directory.appendingPathComponent(name)
                            guard file.resolvingSymlinksInPath().deletingLastPathComponent().path == directory.resolvingSymlinksInPath().path else {
                                throw CocoaError(.fileReadNoPermission)
                            }
                            switch event {
                            case "exists": return FileManager.default.fileExists(atPath: file.path) ? "yes" : "no"
                            case "read": return file.path
                            default:
                                guard let encoded, let data = Data(base64Encoded: encoded) else { throw CocoaError(.fileReadCorruptFile) }
                                try data.write(to: file, options: .atomic)
                                return file.path
                            }
                        }.value
                        if event == "read" {
                            let path = "/read/" + UUID().uuidString
                            assets.reads[path] = URL(fileURLWithPath: value)
                            return reply(path, nil)
                        }
                        if event == "share" { share(URL(fileURLWithPath: value)) }
                        reply(value, nil)
                    } catch { reply(nil, error.localizedDescription) }
                }
                return
            default: try model.receive(event, data: body)
            }
            reply(nil, nil)
        } catch { reply(nil, error.localizedDescription) }
    }

    private func share(_ file: URL) {
        guard var controller = model.web?.window?.rootViewController else { return }
        while let presented = controller.presentedViewController, !presented.isBeingDismissed { controller = presented }
        let activity = UIActivityViewController(activityItems: [file], applicationActivities: nil)
        activity.popoverPresentationController?.sourceView = controller.view
        activity.popoverPresentationController?.sourceRect = CGRect(x: controller.view.bounds.midX, y: controller.view.bounds.maxY - 20, width: 1, height: 1)
        activity.completionWithItemsHandler = { _,_,_,_ in try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) }
        controller.present(activity, animated: true)
    }

    private var language: String {
        let languages = UITextChecker.availableLanguages
        let preferred = model.web?.textInputMode?.primaryLanguage ?? Locale.preferredLanguages.first ?? "en-US"
        let code = preferred.replacingOccurrences(of: "-", with: "_")
        if languages.contains(code) { return code }
        return languages.first(where: { $0.hasPrefix(String(code.prefix(2)) + "_") }) ?? "en_US"
    }

}
