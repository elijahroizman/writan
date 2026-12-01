import Foundation

/// A shared-document link the iPhone app may open.
///
/// The desktop Share panel's QR code uses the `writan://` form so iOS offers to open it in this
/// app. The embedded value is always the versioned HTTPS link Writan uses for browser guests;
/// the document itself then arrives through the web build's encrypted iroh connection, not OCR.
struct SharedDocumentLink: Equatable {
    let webURL: URL
    let code: String

    static let webDomain = "writan.pages.dev"

    static func parse(_ text: String) -> SharedDocumentLink? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        if let components = URLComponents(string: trimmed), components.scheme?.lowercased() == "writan" {
            let action = components.host?.lowercased() ?? ""
            guard ["open", "join", "open-shared-document"].contains(action) else { return nil }
            guard let embedded = components.queryItems?.first(where: { $0.name == "link" || $0.name == "url" })?.value,
                  let url = URL(string: embedded),
                  let code = supportedCode(in: url) else { return nil }
            return SharedDocumentLink(webURL: url, code: code)
        }

        if let url = URL(string: trimmed), let code = supportedCode(in: url) {
            return SharedDocumentLink(webURL: url, code: code)
        }

        // A typed six-digit code is useful while testing and as a fallback. Without the sharer's
        // versioned subdomain the stable build is the only safe guess, so typed codes use it.
        if isSixDigits(trimmed), let url = URL(string: "https://\(webDomain)/#\(trimmed)") {
            return SharedDocumentLink(webURL: url, code: trimmed)
        }

        return nil
    }

    private static func supportedCode(in url: URL) -> String? {
        let scheme = url.scheme?.lowercased()
        let host = url.host?.lowercased()
        let writanWeb = scheme == "https" && host != nil && (host == webDomain || host!.hasSuffix(".\(webDomain)"))
        #if DEBUG
        let localTestWeb = scheme == "http" && host != nil && ["localhost", "127.0.0.1"].contains(host!)
        #else
        let localTestWeb = false
        #endif
        guard writanWeb || localTestWeb else { return nil }
        guard let fragment = URLComponents(url: url, resolvingAgainstBaseURL: false)?.fragment, isSixDigits(fragment) else { return nil }
        return fragment
    }

    private static func isSixDigits(_ text: String) -> Bool {
        text.count == 6 && text.allSatisfy(\.isNumber)
    }
}
