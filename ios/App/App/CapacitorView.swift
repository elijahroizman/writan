import WebKit
import SwiftUI
import Capacitor
import Security

public struct CapacitorView: UIViewControllerRepresentable {
    public func makeUIViewController(context: Context) -> CAPBridgeViewController {
        WritanController()
    }

    public func updateUIViewController(_ vc: CAPBridgeViewController, context: Context) {}
}

final class WritanController: CAPBridgeViewController {
    override func capacitorDidLoad() {
        bridge?.registerPluginInstance(WritanDevice())
    }
}

// Word draws its own pages. Pass the words to the same checker the keyboard uses.
@objc(WritanDevice)
final class WritanDevice: CAPPlugin, CAPBridgedPlugin {
    let identifier = "WritanDevice"
    let jsName = "WritanDevice"
    let pluginMethods = ["check", "suggest", "learn", "pairingKey"].compactMap {
        CAPPluginMethod(name: $0, returnType: CAPPluginReturnPromise)
    }

    private lazy var checker = UITextChecker()
    private var language: String {
        let languages = UITextChecker.availableLanguages
        let preferred = webView?.textInputMode?.primaryLanguage ?? Locale.preferredLanguages.first ?? "en-US"
        let code = preferred.replacingOccurrences(of: "-", with: "_")
        if languages.contains(code) { return code }
        return languages.first(where: { $0.hasPrefix(String(code.prefix(2)) + "_") }) ?? "en_US"
    }

    @objc func check(_ call: CAPPluginCall) {
        let words = call.getArray("words", String.self) ?? []
        DispatchQueue.main.async {
            let lang = self.language
            let text = words.joined(separator: "\n") as NSString
            var index = 0
            var errors: [String] = []
            while index < text.length {
                let range = self.checker.rangeOfMisspelledWord(in: text as String,
                    range: NSRange(location: index, length: text.length - index),
                    startingAt: index, wrap: false, language: lang)
                if range.location == NSNotFound || range.length == 0 { break }
                errors.append(text.substring(with: range))
                index = NSMaxRange(range)
            }
            call.resolve(["words": errors])
        }
    }

    @objc func suggest(_ call: CAPPluginCall) {
        let word = call.getString("word") ?? ""
        DispatchQueue.main.async {
            let guesses = self.checker.guesses(forWordRange: NSRange(location: 0, length: word.utf16.count),
                                               in: word, language: self.language)
            call.resolve(["words": Array((guesses ?? []).prefix(6))])
        }
    }

    @objc func learn(_ call: CAPPluginCall) {
        guard let word = call.getString("word") else { return call.reject("Missing word") }
        DispatchQueue.main.async {
            UITextChecker.learnWord(word)
            call.resolve()
        }
    }

    // Only the public computer addresses go in the library. Keep this installation's
    // identity in the device keychain so it can reconnect after relaunch or an update.
    @objc func pairingKey(_ call: CAPPluginCall) {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "com.eliroizman.writan.pairing",
            kSecAttrAccount as String: "client",
            kSecReturnData as String: true
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecSuccess, let key = item as? Data {
            return call.resolve(["key": key.base64EncodedString()])
        }
        guard status == errSecItemNotFound else { return call.reject("Unlock your phone to connect.") }
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, 32, &bytes) == errSecSuccess else { return call.reject("Couldn't create a pairing key.") }
        let key = Data(bytes)
        query.removeValue(forKey: kSecReturnData as String)
        query[kSecValueData as String] = key
        query[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        guard SecItemAdd(query as CFDictionary, nil) == errSecSuccess else { return call.reject("Couldn't save the pairing key.") }
        call.resolve(["key": key.base64EncodedString()])
    }
}
