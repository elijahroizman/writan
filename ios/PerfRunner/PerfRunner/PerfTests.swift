import Foundation
import XCTest

private final class ResponseBox: @unchecked Sendable {
    var data: Data?
    var status: Int = 0
    var error: Error?
}

// Drives unmodified production Writan iOS app builds inside a single persistent XCUITest session.
// The host Node controller (`scripts/perf-compare-ios.mjs`) serves alternating `main` and `this`
// jobs over loopback HTTP so `xcodebuild` only starts once per comparison instead of once per run.
final class PerfTests: XCTestCase {
    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    private func waitUntil(
        timeout: TimeInterval,
        pollSeconds: TimeInterval = 0.05,
        _ condition: () -> Bool
    ) -> Bool {
        let deadline = CFAbsoluteTimeGetCurrent() + timeout
        while CFAbsoluteTimeGetCurrent() < deadline {
            if condition() { return true }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: pollSeconds))
        }
        return condition()
    }

    private func isVisibleIn(_ element: XCUIElement, viewport: CGRect) -> Bool {
        guard element.exists else { return false }
        let frame = element.frame
        return !frame.isEmpty && viewport.intersects(frame)
    }

    private func round1(_ ms: Double) -> Double {
        (ms * 10).rounded() / 10
    }

    private func trace(_ msg: String) {
        print("[perf] \(msg)")
        fflush(stdout)
    }

    private func dumpElements(_ app: XCUIApplication, _ context: String) -> String {
        let buttons = app.buttons.allElementsBoundByIndex.prefix(20).map {
            "\($0.label)[\($0.isEnabled ? "on" : "off")]"
        }
        let texts = app.webViews.staticTexts.allElementsBoundByIndex.prefix(10).map { $0.label }
        let msg = "DEBUG \(context): buttons=\(buttons) webTexts=\(texts)"
        trace(msg)
        return msg
    }

    private func requestJSON(
        session: URLSession,
        baseURL: URL,
        token: String,
        method: String,
        path: String,
        body: [String: Any]? = nil
    ) throws -> [String: Any] {
        var req = URLRequest(url: baseURL.appendingPathComponent(path))
        req.httpMethod = method
        req.setValue(token, forHTTPHeaderField: "X-Perf-Token")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body, options: [])
        }
        let sem = DispatchSemaphore(value: 0)
        let box = ResponseBox()
        let task = session.dataTask(with: req) { data, response, error in
            box.data = data
            box.status = (response as? HTTPURLResponse)?.statusCode ?? 0
            box.error = error
            sem.signal()
        }
        task.resume()
        sem.wait()
        if let err = box.error { throw err }
        guard box.status >= 200 && box.status < 300 else {
            let text = box.data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
            throw NSError(
                domain: "PerfTests",
                code: box.status,
                userInfo: [NSLocalizedDescriptionKey: "\(method) /\(path) returned HTTP \(box.status): \(text)"]
            )
        }
        guard let data = box.data,
              let parsed = try JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            throw NSError(
                domain: "PerfTests",
                code: -1,
                userInfo: [NSLocalizedDescriptionKey: "\(method) /\(path) did not return a JSON object"]
            )
        }
        return parsed
    }

    private func runNormalWordDocumentFlow(
        bundleId: String,
        docTitle: String,
        firstToken: String,
        marker: String,
        label: String
    ) -> [String: Any] {
        let app = XCUIApplication(bundleIdentifier: bundleId)
        defer { app.terminate() }

        func failRun(_ context: String, _ reason: String) -> [String: Any] {
            let detail = dumpElements(app, context)
            return ["ok": false, "error": "\(reason) (\(detail))"]
        }

        // 1. Cold launch until Home shows the seeded normal-sized Word document.
        let docRow = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", docTitle)).firstMatch
        let tLaunch = CFAbsoluteTimeGetCurrent()
        app.launch()
        if !docRow.waitForExistence(timeout: 30) {
            return failRun("launch", "Home screen did not show \(docTitle)")
        }
        let launchMs = (CFAbsoluteTimeGetCurrent() - tLaunch) * 1000

        // 2. Open the document and wait until the Word engine enables Edit and paints page 1.
        let editButton = app.buttons["Edit"].firstMatch
        let firstPageText = app.webViews.staticTexts
            .matching(NSPredicate(format: "label CONTAINS %@", firstToken))
            .firstMatch
        let tOpen = CFAbsoluteTimeGetCurrent()
        docRow.tap()
        let editReady = waitUntil(timeout: 30, pollSeconds: 0.05) { editButton.exists && editButton.isEnabled }
        if !editReady {
            return failRun("open-edit", "Edit button did not become enabled after opening \(docTitle)")
        }
        if !firstPageText.waitForExistence(timeout: 20) {
            return failRun("open-text", "First page text (\(firstToken)) did not render in WebView")
        }
        let openMs = (CFAbsoluteTimeGetCurrent() - tOpen) * 1000

        // 3. Tap Edit, type a short edit containing the unique marker, and wait until it renders
        // and marks the tab unsaved.
        editButton.tap()
        let hideKeyboard = app.buttons["Hide keyboard"].firstMatch
        if !hideKeyboard.waitForExistence(timeout: 15) {
            return failRun("enter-edit", "Editor did not enter typing mode")
        }

        let dirtyHeader = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Unsaved")).firstMatch
        let typedSpan = app.webViews.staticTexts
            .matching(NSPredicate(format: "label CONTAINS %@", marker))
            .firstMatch
        let sampleText = "Edit \(marker) "
        let tType = CFAbsoluteTimeGetCurrent()
        app.typeText(sampleText)
        if !dirtyHeader.waitForExistence(timeout: 15) {
            return failRun("typing-dirty", "Document did not mark unsaved after typing")
        }
        if !typedSpan.waitForExistence(timeout: 10) {
            return failRun("typing-text", "Typed marker (\(marker)) did not appear in WebView")
        }
        let typingMs = (CFAbsoluteTimeGetCurrent() - tType) * 1000

        // 4. Hide the keyboard and scroll down through the 6-page document until a later page is
        // actually visible in the WebView viewport and page 1 has scrolled out of view.
        hideKeyboard.tap()
        let moreButton = app.buttons["More"].firstMatch
        if !moreButton.waitForExistence(timeout: 15) {
            return failRun("hide-keyboard", "More button did not appear after hiding keyboard")
        }

        let webView = app.webViews.firstMatch
        guard webView.exists else {
            return failRun("scroll-webview", "WebView missing before scroll")
        }
        let viewport = webView.frame
        let offscreenTarget = app.webViews.staticTexts
            .matching(NSPredicate(format: "label CONTAINS %@", "token003"))
            .firstMatch
        if isVisibleIn(offscreenTarget, viewport: viewport) {
            return failRun("scroll-pre", "Page 4 (token003) should be offscreen before scrolling")
        }
        let laterPages = app.webViews.staticTexts
            .matching(
                NSPredicate(
                    format: "label CONTAINS %@ OR label CONTAINS %@ OR label CONTAINS %@ OR label CONTAINS %@",
                    "token002", "token003", "token004", "token005"
                )
            )
        let start = webView.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.84))
        let end = webView.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.14))
        let flickVelocity = XCUIGestureVelocity(rawValue: 4000)

        func isScrolled() -> Bool {
            !isVisibleIn(firstPageText, viewport: viewport)
                && laterPages.allElementsBoundByIndex.contains { isVisibleIn($0, viewport: viewport) }
        }

        let tScroll = CFAbsoluteTimeGetCurrent()
        var scrolled = false
        for i in 0..<5 {
            start.press(forDuration: 0.01, thenDragTo: end, withVelocity: flickVelocity, thenHoldForDuration: 0.0)
            if i >= 1 && isScrolled() {
                scrolled = true
                break
            }
        }
        if !scrolled {
            scrolled = waitUntil(timeout: 10, pollSeconds: 0.15) { isScrolled() }
        }
        if !scrolled {
            trace("DEBUG scroll: viewport=\(viewport) firstPage=\(firstPageText.exists ? "\(firstPageText.frame)" : "missing")")
            return failRun("scroll", "Document did not scroll page 1 offscreen and bring a later page into view")
        }
        let scrollMs = (CFAbsoluteTimeGetCurrent() - tScroll) * 1000

        // 5. Save through the More sheet and wait until the sheet closes and Unsaved clears.
        if !dirtyHeader.exists {
            return failRun("save-pre", "Document was not marked unsaved before saving")
        }
        moreButton.tap()
        let saveButton = app.buttons["Save"].firstMatch
        if !saveButton.waitForExistence(timeout: 15) {
            return failRun("more-sheet", "Save button did not appear in More sheet")
        }
        let tSave = CFAbsoluteTimeGetCurrent()
        saveButton.tap()
        let saved = waitUntil(timeout: 20, pollSeconds: 0.05) {
            moreButton.exists && !dirtyHeader.exists && app.activityIndicators.count == 0
        }
        if !saved {
            return failRun("save", "Save did not finish and clear the unsaved indicator")
        }
        let saveMs = (CFAbsoluteTimeGetCurrent() - tSave) * 1000

        let timings: [String: Any] = [
            "launchMs": round1(launchMs),
            "openMs": round1(openMs),
            "typingMs": round1(typingMs),
            "scrollMs": round1(scrollMs),
            "saveMs": round1(saveMs),
        ]
        trace(
            "[\(label)] launch=\(round1(launchMs))ms open=\(round1(openMs))ms typing=\(round1(typingMs))ms scroll=\(round1(scrollMs))ms save=\(round1(saveMs))ms"
        )
        return ["ok": true, "timings": timings]
    }

    func testPerfSession() throws {
        let env = ProcessInfo.processInfo.environment
        guard let urlText = env["WRITAN_PERF_URL"],
              let baseURL = URL(string: urlText),
              let token = env["WRITAN_PERF_TOKEN"],
              !token.isEmpty
        else {
            XCTFail("Missing WRITAN_PERF_URL or WRITAN_PERF_TOKEN")
            return
        }

        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 300
        config.timeoutIntervalForResource = 300
        config.waitsForConnectivity = false
        let session = URLSession(configuration: config)
        defer { session.invalidateAndCancel() }

        while true {
            let job = try requestJSON(session: session, baseURL: baseURL, token: token, method: "GET", path: "next")
            if job["done"] as? Bool == true {
                break
            }
            guard let bundleId = job["bundleId"] as? String,
                  let docTitle = job["docTitle"] as? String,
                  let firstToken = job["firstToken"] as? String,
                  let marker = job["marker"] as? String
            else {
                XCTFail("Invalid perf job payload from controller")
                return
            }
            let label = (job["label"] as? String) ?? bundleId
            let outcome = runNormalWordDocumentFlow(
                bundleId: bundleId,
                docTitle: docTitle,
                firstToken: firstToken,
                marker: marker,
                label: label
            )
            _ = try requestJSON(
                session: session,
                baseURL: baseURL,
                token: token,
                method: "POST",
                path: "result",
                body: outcome
            )
        }
    }
}
