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
              let parsed = reader.invokeMethod("parseThemeFile", withArguments: [source,name]),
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
    static let builtIn: ThemeChoices = {
        let url = Bundle.main.url(forResource: "palettes", withExtension: "json", subdirectory: "public")
        let palettes = url.flatMap { try? JSONDecoder().decode([Palette].self, from: Data(contentsOf: $0)) }
        let standard = Palette(id: "workspace", name: "Writan", light: "#e6e6e6", dark: "#1c1c1c", accent: "#4f8cff", custom: false)
        return ThemeChoices(choices: palettes ?? [standard], selected: "workspace", realPages: false)
    }()
    var current: Palette? { choices.first { $0.id == selected } }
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
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        Form {
            Section {
                ModePicker(mode: Binding(get: { model.theme }, set: { model.theme = $0; model.persistPreferences() }))
                Toggle("Dark pages in dark mode", isOn: Binding(get: { !model.colors.realPages },
                    set: { model.colors.realPages = !$0; model.persistPreferences() }))
            }
            let colors = model.colors
            Group {
                Section("Themes") {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 90), spacing: 12)], spacing: 14) {
                        ForEach(colors.choices) { choice in
                            Button { model.colors.selected = choice.id; model.persistPreferences() } label: {
                                preview(choice, selected: choice.id == colors.selected)
                            }.buttonStyle(.plain)
                                .accessibilityAddTraits(choice.id == colors.selected ? .isSelected : [])
                        }
                    }.padding(.vertical, 8)
                    if let current = colors.current {
                        if current.custom {
                            Button { model.draft = current } label: { Label("Edit " + current.name, systemImage: "pencil") }
                        }
                        Button {
                            var copy = current
                            copy.name = String((copy.name + " copy").prefix(48))
                            copy.custom = true
                            copy.id = "custom-" + UUID().uuidString
                            model.draft = copy
                        } label: { Label("Create theme", systemImage: "plus") }
                    }
                }
            }
            Section {
                NavigationLink { GitHubThemes(model: model) } label: {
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
        .sheet(item: $model.draft) { theme in
            ThemeEditor(model: model, theme: theme)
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

    private func preview(_ choice: Palette, selected: Bool) -> some View {
        let accent = Color(hex: choice.accent)
        return VStack(spacing: 6) {
            HStack(spacing: 5) {
                RoundedRectangle(cornerRadius: 5).fill(accent.opacity(0.3)).frame(width: 17)
                VStack(alignment: .leading, spacing: 5) {
                    Capsule().fill(accent).frame(width: 25, height: 5)
                    Capsule().fill(.primary.opacity(0.24)).frame(height: 3)
                    Capsule().fill(.primary.opacity(0.24)).frame(width: 30, height: 3)
                }.padding(6).frame(maxWidth: .infinity, alignment: .leading)
                    .background(.background.opacity(0.9), in: RoundedRectangle(cornerRadius: 5))
            }.padding(6).frame(height: 58)
                .background(Color(hex: scheme == .dark ? choice.dark : choice.light), in: RoundedRectangle(cornerRadius: 11))
                .overlay { if selected { RoundedRectangle(cornerRadius: 11).stroke(model.accent, lineWidth: 2) } }
            HStack(spacing: 3) {
                if selected { Image(systemName: "checkmark").foregroundStyle(model.accent) }
                Text(choice.name).lineLimit(1)
            }.font(.footnote.weight(.medium))
        }
    }
}

struct ThemeEditor: View {
    @ObservedObject var model: Workspace
    @State var theme: Palette
    @State private var deleting = false
    @Environment(\.dismiss) private var dismiss

    private func binding(_ path: WritableKeyPath<Palette,String>) -> Binding<Color> {
        Binding(get: { Color(hex: theme[keyPath: path]) }, set: { color in
            var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
            if UIColor(color).getRed(&r, green: &g, blue: &b, alpha: &a) {
                let values = [r,g,b].map { Int((min(1,max(0,$0))*255).rounded()) }
                theme.variants = nil
                theme[keyPath: path] = String(format: "#%02x%02x%02x", values[0], values[1], values[2])
            }
        })
    }

    var body: some View {
        let exists = model.colors.choices.contains { $0.id == theme.id }
        NavigationStack {
            Form {
                TextField("Theme name", text: $theme.name)
                ColorPicker("Accent", selection: binding(\.accent), supportsOpacity: false)
                ColorPicker("Light tone", selection: binding(\.light), supportsOpacity: false)
                ColorPicker("Dark tone", selection: binding(\.dark), supportsOpacity: false)
                if exists { Button("Delete theme", role: .destructive) { deleting = true } }
            }
            .navigationTitle(exists ? "Edit theme" : "Create theme").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        theme.name = String(theme.name.trimmingCharacters(in: .whitespacesAndNewlines).prefix(48))
                        model.colors.choices.removeAll { $0.id == theme.id }
                        model.colors.choices.insert(theme, at: 0)
                        model.colors.selected = theme.id
                        model.persistPreferences()
                        dismiss()
                    }.disabled(theme.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .confirmationDialog("Delete this theme?", isPresented: $deleting) {
                Button("Delete", role: .destructive) {
                    model.colors.choices.removeAll { $0.id == theme.id }
                    model.colors.selected = "workspace"
                    model.persistPreferences()
                    dismiss()
                }
            }
        }.presentationDetents([.medium,.large])
    }
}
