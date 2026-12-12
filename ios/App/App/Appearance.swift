import SwiftUI
import UniformTypeIdentifiers

struct Palette: Codable, Identifiable, Equatable {
    var id: String
    var name: String
    var light: String
    var dark: String
    var accent: String
    var custom: Bool
}

struct ThemeChoices: Codable {
    let choices: [Palette]
    let selected: String
    let realPages: Bool
    var current: Palette? { choices.first { $0.id == selected } }
}

struct AppearanceSettings: View {
    @ObservedObject var model: Workspace
    @State private var importing = false
    @State private var github = ""
    @State private var reading = false
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        Form {
            Section {
                Picker("Appearance", selection: Binding(get: { model.theme }, set: { model.send("mode", $0) })) {
                    Text("System").tag("system")
                    Text("Light").tag("light")
                    Text("Dark").tag("dark")
                }.pickerStyle(.segmented)
                Toggle("Dark pages in dark mode", isOn: Binding(get: { model.colors?.realPages == false },
                                                                 set: { model.send("realPages", !$0) }))
            }
            if let colors = model.colors {
                Section("Themes") {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 90), spacing: 12)], spacing: 14) {
                        ForEach(colors.choices) { choice in
                            Button { model.send("chooseTheme", choice.id) } label: {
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
            } else { ProgressView() }
            Section {
                Button { importing = true } label: { Label("Choose a theme file", systemImage: "folder") }
                TextField("https://github.com/…", text: $github).keyboardType(.URL)
                    .textInputAutocapitalization(.never).autocorrectionDisabled().accessibilityLabel("GitHub theme URL")
                Button {
                    let url = github.trimmingCharacters(in: .whitespacesAndNewlines)
                    let name = URL(string: url)?.deletingPathExtension().lastPathComponent ?? "Theme"
                    load(["",name,url])
                } label: {
                    if reading { ProgressView() }
                    else { Label("Import from GitHub", systemImage: "arrow.down.circle") }
                }.disabled(github.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || reading)
                if !model.themeError.isEmpty { Text(model.themeError).foregroundStyle(.red) }
            } header: { Text("Import") } footer: {
                Text("Choose a Writan, VS Code or T3 Code theme. Only colours are imported.")
            }
        }
        .navigationTitle("Appearance").navigationBarTitleDisplayMode(.inline)
        .sheet(item: $model.draft) { theme in
            ThemeEditor(model: model, theme: theme)
        }
        .onChange(of: model.draft) { if $0 != nil { reading = false; github = "" } }
        .onChange(of: model.themeError) { if !$0.isEmpty { reading = false } }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.json, UTType(filenameExtension: "jsonc") ?? .plainText]) { result in
            do {
                let url = try result.get()
                let access = url.startAccessingSecurityScopedResource()
                defer { if access { url.stopAccessingSecurityScopedResource() } }
                let file = try FileHandle(forReadingFrom: url)
                defer { try? file.close() }
                let data = try file.read(upToCount: 1048577) ?? Data()
                guard data.count <= 1048576 else { model.themeError = "Choose a theme under 1 MB."; return }
                load([String(decoding: data, as: UTF8.self), url.deletingPathExtension().lastPathComponent, ""])
            } catch { if (error as NSError).code != NSUserCancelledError { model.themeError = error.localizedDescription } }
        }
    }

    private func load(_ input: [String]) {
        reading = true
        model.themeError = ""
        model.send("readTheme", input)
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

private struct ThemeEditor: View {
    @ObservedObject var model: Workspace
    @State var theme: Palette
    @State private var deleting = false
    @Environment(\.dismiss) private var dismiss

    private func binding(_ path: WritableKeyPath<Palette,String>) -> Binding<Color> {
        Binding(get: { Color(hex: theme[keyPath: path]) }, set: { color in
            var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
            if UIColor(color).getRed(&r, green: &g, blue: &b, alpha: &a) {
                let values = [r,g,b].map { Int((min(1,max(0,$0))*255).rounded()) }
                theme[keyPath: path] = String(format: "#%02x%02x%02x", values[0], values[1], values[2])
            }
        })
    }

    var body: some View {
        let exists = model.colors?.choices.contains { $0.id == theme.id } == true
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
                        model.send("saveTheme", [theme.id, theme.name, theme.accent, theme.light, theme.dark])
                        dismiss()
                    }.disabled(theme.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .confirmationDialog("Delete this theme?", isPresented: $deleting) {
                Button("Delete", role: .destructive) { model.send("deleteTheme",theme.id); dismiss() }
            }
        }.presentationDetents([.medium,.large])
    }
}
