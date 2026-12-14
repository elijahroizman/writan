import SwiftUI
import UniformTypeIdentifiers
import JavaScriptCore

struct Palette: Codable, Identifiable, Equatable {
    var id: String
    var name: String
    var light: String
    var dark: String
    var accent: String
    var custom: Bool
    var variants: [String:[String:String]]?

    static func read(_ data: Data, name: String) throws -> Palette {
        guard data.count <= 1_048_576, let source = String(data: data, encoding: .utf8),
              let path = Bundle.main.url(forResource: "theme-reader", withExtension: "js", subdirectory: "public"),
              let context = JSContext() else { throw CocoaError(.fileReadCorruptFile) }
        // Evaluate only the bundled desktop parser. Imported JSON is passed as an argument.
        context.evaluateScript(try String(contentsOf: path, encoding: .utf8))
        guard let reader = context.objectForKeyedSubscript("WritanThemes"),
              let parsed = reader.invokeMethod("parseThemeFile", withArguments: [String(source.drop(while: { $0 == "\u{feff}" })), name]),
              var result = parsed.toDictionary() as? [String:Any] else { throw CocoaError(.fileReadCorruptFile) }
        result["id"] = "custom-" + UUID().uuidString
        result["custom"] = true
        let allowed = result.filter { ["id","name","accent","light","dark","custom","variants"].contains($0.key) && !($0.value is NSNull) }
        return try JSONDecoder().decode(Palette.self, from: JSONSerialization.data(withJSONObject: allowed))
    }

}

struct ThemeChoices: Codable {
    var choices: [Palette]
    var selected: String
    var realPages: Bool
    // Missing in preferences saved before PDFs had their own switch.
    var pdfRealPages: Bool?
    // "selected" also decodes the single choice from build 38.
    var darkSelection: String?
    var darkID: String { darkSelection ?? selected }
    mutating func choose(_ id: String, for scheme: ColorScheme? = nil) {
        let oldDark = darkID
        if scheme != .dark { selected = id }
        darkSelection = scheme == .light ? oldDark : id
    }
    static let builtIn: ThemeChoices = {
        let url = Bundle.main.url(forResource: "palettes", withExtension: "json", subdirectory: "public")
        let palettes = url.flatMap { try? JSONDecoder().decode([Palette].self, from: Data(contentsOf: $0)) }
        let standard = Palette(id: "workspace", name: "Writan", light: "#e6e6e6", dark: "#1c1c1c", accent: "#4f8cff", custom: false)
        return ThemeChoices(choices: palettes ?? [standard], selected: "workspace", realPages: false)
    }()
    func current(dark: Bool) -> Palette? {
        choices.first { $0.id == (dark ? darkID : selected) }
    }
}

struct ModePicker: View {
    @Binding var mode: String
    var body: some View {
        Picker("Appearance", selection: $mode) {
            Text("System").tag("system")
            Text("Light").tag("light")
            Text("Dark").tag("dark")
        }.pickerStyle(.segmented)
    }
}

struct AppearanceSettings: View {
    @ObservedObject var model: Workspace
    @State private var importing = false
    @State private var reading = false
    @State private var github = false
    @State private var removing: Palette?
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        Form {
            Section {
                ModePicker(mode: Binding(get: { model.theme }, set: { model.theme = $0; model.persistPreferences() }))
                Toggle("Dark pages in dark mode", isOn: Binding(get: { !model.colors.realPages },
                    set: { model.colors.realPages = !$0; model.persistPreferences() }))
                if !model.colors.realPages {
                    Toggle("Dark PDF pages", isOn: Binding(get: { !(model.colors.pdfRealPages ?? false) },
                        set: { model.colors.pdfRealPages = !$0; model.persistPreferences() }))
                }
            }
            let colors = model.colors
            Section("App icon") {
                IconPicker(palette: colors.current(dark: scheme == .dark), current: $model.appIcon)
            }
            Section {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 135), spacing: 10)], spacing: 14) {
                    ForEach(colors.choices) { choice in
                        VStack(spacing: 2) {
                            HStack(spacing: 10) {
                                orb(choice, .light, colors.selected == choice.id)
                                orb(choice, .dark, colors.darkID == choice.id)
                            }
                            HStack(spacing: 0) {
                                Button {
                                    model.colors.choose(choice.id)
                                    model.persistPreferences()
                                } label: {
                                    Text(choice.name).font(.subheadline.weight(.medium))
                                        .lineLimit(1).frame(maxWidth: .infinity, minHeight: 36).contentShape(Rectangle())
                                }.accessibilityHint("Use for light and dark")
                                if choice.custom {
                                    Button { removing = choice } label: {
                                        Image(systemName: "trash").font(.footnote).foregroundStyle(.secondary).frame(width: 36, height: 36)
                                    }.accessibilityLabel("Remove " + choice.name)
                                }
                            }
                        }.padding(.top, 10).padding(.horizontal, 4)
                            .background(Color(uiColor: .tertiarySystemFill), in: RoundedRectangle(cornerRadius: 17))
                    }
                }.buttonStyle(.plain).padding(.vertical, 5)
            } header: { Text("Themes") } footer: {
                Text("Choose a circle for light or dark mode, or tap a name to use it for both.")
            }
            Section {
                Button { github = true } label: {
                    Label("Search GitHub themes", systemImage: "magnifyingglass")
                }
                Button { importing = true } label: { Label("Choose a theme file", systemImage: "folder") }
                if reading { ProgressView() }
                if !model.themeError.isEmpty { Text(model.themeError).foregroundStyle(.red) }
            } header: { Text("Import") } footer: {
                Text("Choose a Writan, VS Code or T3 Code theme. Only colours are imported.")
            }
        }
        .navigationTitle("Appearance").navigationBarTitleDisplayMode(.inline)
        .navigationDestination(isPresented: $github) { GitHubThemes(model: model) }
        .sheet(item: $model.draft) { theme in
            VStack(spacing: 22) {
                HStack(spacing: 12) {
                    ThemeOrb(choice: theme, scheme: .light, selected: false)
                    ThemeOrb(choice: theme, scheme: .dark, selected: false)
                }
                Text(theme.name).font(.title3.bold())
                Button {
                    model.colors.choices.insert(theme, at: 0)
                    model.colors.choose(theme.id)
                    model.persistPreferences()
                    model.draft = nil
                    github = false
                } label: {
                    Text("Import and use").frame(maxWidth: .infinity, minHeight: 42)
                }.buttonStyle(.borderedProminent).buttonBorderShape(.capsule)
                Button("Cancel") { model.draft = nil }
            }.padding(24).presentationDetents([.height(300)]).presentationDragIndicator(.visible)
        }
        .confirmationDialog("Remove this theme?", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), presenting: removing) { theme in
            Button("Remove " + theme.name, role: .destructive) {
                let dark = model.colors.darkID
                if model.colors.selected == theme.id { model.colors.selected = "workspace" }
                model.colors.darkSelection = dark == theme.id ? "workspace" : dark
                model.colors.choices.removeAll { $0.id == theme.id }
                model.persistPreferences()
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.json, UTType(filenameExtension: "jsonc") ?? .plainText]) { result in
            reading = true
            model.themeError = ""
            Task {
                defer { reading = false }
                do {
                    let url = try result.get()
                    model.draft = try await Task.detached {
                        let access = url.startAccessingSecurityScopedResource()
                        defer { if access { url.stopAccessingSecurityScopedResource() } }
                        let file = try FileHandle(forReadingFrom: url)
                        defer { try? file.close() }
                        let data = try file.read(upToCount: 1_048_577) ?? Data()
                        return try Palette.read(data, name: url.deletingPathExtension().lastPathComponent)
                    }.value
                } catch {
                    if (error as NSError).code != NSUserCancelledError { model.themeError = "Choose a Writan, T3 Code or VS Code theme under 1 MB." }
                }
            }
        }
    }

    private func orb(_ choice: Palette, _ mode: ColorScheme, _ selected: Bool) -> some View {
        Button {
            model.colors.choose(choice.id, for: mode)
            model.persistPreferences()
        } label: {
            ThemeOrb(choice: choice, scheme: mode, selected: selected)
        }
        .accessibilityLabel(choice.name + (mode == .dark ? " for dark mode" : " for light mode"))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct ThemeOrb: View {
    let choice: Palette
    let scheme: ColorScheme
    let selected: Bool

    var body: some View {
        let dark = scheme == .dark
        let tone = Color(hex: dark ? choice.dark : choice.light)
        let accent = Color(hex: choice.accent)
        let glow = Color.white.opacity(dark ? 0.24 : 0.82)
        Circle().fill(tone)
            .overlay(Circle().fill(RadialGradient(colors: [glow,.clear,accent.opacity(0.7)], center: UnitPoint(x: 0.30, y: 0.24), startRadius: 0, endRadius: 44)))
            .overlay(Circle().stroke(.secondary.opacity(0.18),lineWidth: 1))
            .shadow(color: .black.opacity(0.14), radius: 2, y: 1)
            .frame(width: 42, height: 42)
            .padding(5)
            .overlay(Circle().stroke(selected ? Color.accentColor : .clear, lineWidth: 2))
            .overlay(alignment: .bottomTrailing) {
                if selected {
                    Image(systemName: dark ? "moon.fill" : "sun.max.fill").font(.system(size: 11))
                        .frame(width: 20, height: 20).background(.background,in: Circle())
                        .shadow(color: .black.opacity(0.15), radius: 1).offset(x: 3, y: 3)
                }
            }
            .contentShape(Circle())
    }
}

extension ThemeChoices {
    static func icon(_ style: String, palette: Palette?) -> String {
        let key = palette.flatMap { $0.custom ? nil : $0.id } ?? "workspace"
        return key == "workspace" && style == "Dark" ? "AppIcon" : "Writan-" + key + "-" + style
    }
}

private struct IconPicker: View {
    let palette: Palette?
    @Binding var current: String?
    @State private var changing = false
    @State private var failure = ""

    private func select(_ icon: String) {
        let app = UIApplication.shared
        guard app.supportsAlternateIcons else { failure = "This device doesn’t support alternate app icons."; return }
        changing = true
        failure = ""
        Task { @MainActor in
            defer { changing = false }
            do {
                try await app.setAlternateIconName(icon == "AppIcon" ? nil : icon)
                current = app.alternateIconName
            } catch { failure = error.localizedDescription }
        }
    }

    var body: some View {
        HStack {
            ForEach(["Light","Colour","Dark"], id: \.self) { style in
                let name = ThemeChoices.icon(style, palette: palette)
                let selected = name == (current ?? "AppIcon")
                Button { if !selected { select(name) } } label: {
                    VStack(spacing: 8) {
                        Image(name + "-preview").resizable().frame(width: 44, height: 44)
                            .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                            .shadow(color: .black.opacity(0.14), radius: 2, y: 1)
                            .padding(4)
                            .overlay(RoundedRectangle(cornerRadius: 15, style: .continuous).stroke(selected ? Color.accentColor : .clear, lineWidth: 2))
                        Text(style).font(.footnote.weight(.medium))
                    }.frame(maxWidth: .infinity).contentShape(Rectangle())
                }.disabled(changing).accessibilityLabel(style + " app icon")
                    .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }.buttonStyle(.plain).padding(.vertical, 4)
        if !failure.isEmpty { Text(failure).font(.footnote).foregroundStyle(.red) }
    }
}
