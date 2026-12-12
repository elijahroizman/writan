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
        webView?.scrollView.delaysContentTouches = false
        bridge?.registerPluginInstance(WritanDevice())
    }
}

// Word draws its own pages. Pass the words to the same checker the keyboard uses.
@objc(WritanDevice)
final class WritanDevice: CAPPlugin, CAPBridgedPlugin {
    let identifier = "WritanDevice"
    let jsName = "WritanDevice"
    let pluginMethods = ["check", "suggest", "learn", "pairingKey", "updateDock"].compactMap {
        CAPPluginMethod(name: $0, returnType: CAPPluginReturnPromise)
    }

    private var dock: UIView?

    @objc func updateDock(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            guard #available(iOS 26.0, *), let view = self.bridge?.viewController?.view else {
                return call.resolve(["native": false])
            }
            guard let page = call.getString("page") else {
                self.dock?.removeFromSuperview()
                self.dock = nil
                return call.resolve(["native": false])
            }
            let dock = self.dock as? LibraryDock ?? LibraryDock(parent: view)
            dock.onTap = { [weak self] name in self?.notifyListeners("dockTap", data: ["name": name]) }
            self.dock = dock
            let rgb = call.getArray("accent", Int.self) ?? []
            let accent: UIColor = rgb.count == 3 ? UIColor(red: CGFloat(rgb[0])/255, green: CGFloat(rgb[1])/255,
                                                           blue: CGFloat(rgb[2])/255, alpha: 1) : .systemBlue
            dock.update(page, dark: call.getBool("dark") == true, accent: accent)
            call.resolve(["native": true])
        }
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

// The library sits in the web view. Keep its navigation above it so the system
// glass samples the actual documents as they scroll underneath.
@available(iOS 26.0, *)
private final class LibraryDock: UIView {
    private let tabs = UIStackView()
    private let selection = UIView()
    private let names = ["Home", "Browse", "Shared"]
    private var selected = 0
    private let plus = UIGlassEffect(style: .regular)
    private let create = UIVisualEffectView()
    var onTap: ((String) -> Void)?

    init(parent: UIView) {
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        parent.addSubview(self)
        let preferred = widthAnchor.constraint(equalToConstant: 398)
        preferred.priority = .defaultHigh
        NSLayoutConstraint.activate([
            widthAnchor.constraint(lessThanOrEqualTo: parent.safeAreaLayoutGuide.widthAnchor, constant: -24),
            preferred, heightAnchor.constraint(equalToConstant: 66),
            centerXAnchor.constraint(equalTo: parent.safeAreaLayoutGuide.centerXAnchor),
            bottomAnchor.constraint(equalTo: parent.safeAreaLayoutGuide.bottomAnchor, constant: -9)
        ])
        func glass(_ effect: UIGlassEffect) -> UIVisualEffectView {
            effect.isInteractive = true
            let surface = UIVisualEffectView(effect: effect)
            surface.cornerConfiguration = .capsule()
            addSubview(surface)
            return surface
        }
        func button(_ name: String, _ symbol: String, label: Bool) -> UIButton {
            var style = UIButton.Configuration.plain()
            style.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: label ? 19 : 24, weight: .medium))
            style.contentInsets = .zero
            if label {
                style.imagePlacement = .top
                style.imagePadding = 3
                style.title = name
                style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
                    var attrs = input
                    attrs.font = .systemFont(ofSize: 11, weight: .semibold)
                    return attrs
                }
            }
            let item = UIButton(configuration: style, primaryAction: UIAction { [weak self] _ in
                self?.onTap?(name)
            })
            item.accessibilityLabel = name
            return item
        }
        let bar = glass(UIGlassEffect(style: .regular))
        selection.backgroundColor = .tertiarySystemFill
        selection.layer.cornerRadius = 28
        selection.isUserInteractionEnabled = false
        bar.contentView.addSubview(selection)
        tabs.distribution = .fillEqually
        bar.contentView.addSubview(tabs)
        for (name, symbol) in zip(names, ["square.grid.2x2", "folder", "person.2"]) {
            tabs.addArrangedSubview(button(name, symbol, label: true))
        }
        let camera = glass(UIGlassEffect(style: .regular))
        camera.contentView.addSubview(button("Camera", "camera", label: false))
        plus.isInteractive = true
        create.cornerConfiguration = .capsule()
        addSubview(create)
        let add = button("New document", "plus", label: false)
        add.configuration?.baseForegroundColor = .white
        create.contentView.addSubview(add)
    }

    required init?(coder: NSCoder) { nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        let size: CGFloat = bounds.width < 355 ? 54 : 64
        let width = bounds.width - 2 * (size + 9)
        for (index, surface) in subviews.compactMap({ $0 as? UIVisualEffectView }).enumerated() {
            if index == 0 {
                surface.frame = CGRect(x: 0, y: 0, width: width, height: 66)
                tabs.frame = surface.bounds.insetBy(dx: 5, dy: 5)
                let tabWidth = tabs.bounds.width / 3
                selection.frame = CGRect(x: 5 + CGFloat(selected) * tabWidth, y: 5, width: tabWidth, height: 56)
            } else {
                surface.frame = CGRect(x: width + 9 + CGFloat(index - 1) * (size + 9), y: (66-size)/2, width: size, height: size)
                surface.contentView.subviews.first?.frame = surface.bounds
                surface.tintColor = index == 1 ? .label : .white
            }
        }
    }

    func update(_ page: String, dark: Bool, accent: UIColor) {
        overrideUserInterfaceStyle = dark ? .dark : .light
        if plus.tintColor != accent {
            plus.tintColor = accent
            create.effect = plus
        }
        selection.backgroundColor = accent.withAlphaComponent(0.14)
        selected = names.firstIndex(of: page) ?? 0
        for (index, button) in tabs.arrangedSubviews.enumerated() {
            (button as? UIButton)?.configuration?.baseForegroundColor = selected == index ? accent : .label
            button.accessibilityTraits = selected == index ? [.button, .selected] : .button
        }
        setNeedsLayout()
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0 : 0.32, delay: 0,
                       usingSpringWithDamping: 0.83, initialSpringVelocity: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
            self.layoutIfNeeded()
        }
    }
}
