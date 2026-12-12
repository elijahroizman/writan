import SwiftUI
import PhotosUI

struct WordState: Decodable {
    struct Style: Decodable { let styleId: String; let name: String }
    let style: String
    let styles: [Style]
    let font: String
    let fonts: [String]
    let size: Int
    let spacing: Double
    let color: String
    let highlight: Bool
    let active: [String]
    let disabled: [String]
    let selection: Bool
    let shared: Bool
    let paper: Bool
    let page: String
    let orientation: String
    let margins: [String:Int]
}

struct WordInspector: View {
    @ObservedObject var model: Workspace
    let insert: Bool
    @State private var part = "Text"
    @State private var inserting = ""
    @State private var rows = 3
    @State private var columns = 3
    @State private var note = ""
    @State private var photo: PhotosPickerItem?
    @State private var takingPhoto = false
    @FocusState private var editingNote: Bool

    private func command(_ key: String, _ value: String = "", _ extra: String = "") {
        model.send("word", [key, value, extra])
    }

    private func finish(_ key: String, _ value: String = "", _ extra: String = "") {
        if ["chart","comment","link"].contains(key) { model.resumeWord = false }
        model.panel = nil
        command(key, value, extra)
    }

    var body: some View {
        NavigationStack {
            Group {
                if let state = model.word {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 14) {
                            if insert { insertion(state) }
                            else {
                                Picker("Format", selection: $part) {
                                    ForEach(["Text", "Paragraph", "Page"], id: \.self) { Text($0) }
                                }.pickerStyle(.segmented)
                                if part == "Text" { textSettings(state) }
                                if part == "Paragraph" { paragraph(state) }
                                if part == "Page" { pageSettings(state) }
                            }
                        }.padding(.horizontal, 18).padding(.vertical, 10)
                    }
                } else { ProgressView() }
            }
            .background(Color(uiColor: .systemGroupedBackground).ignoresSafeArea())
            .navigationTitle(insert ? "Insert" : "Format")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button { model.panel = nil } label: { Image(systemName: "checkmark") }.accessibilityLabel("Done")
                }
            }
        }
        .presentationDetents([.height(insert ? (inserting.isEmpty ? 428 : 600) : 456), .large])
        .presentationDragIndicator(.visible)
    }

    @ViewBuilder private func textSettings(_ state: WordState) -> some View {
        VStack(spacing: 0) {
            Menu {
                ForEach(state.styles, id: \.styleId) { style in
                    Button(style.name == "Normal" ? "Body" : style.name) { command("style", style.styleId) }
                }
            } label: {
                let name = state.styles.first { $0.styleId == state.style }?.name ?? "Body"
                row("Style", name == "Normal" ? "Body" : name)
            }
            Divider()
            HStack {
                Menu {
                    ForEach(state.fonts, id: \.self) { font in Button(font) { command("font", font) } }
                } label: {
                    HStack {
                        Text(state.font.isEmpty ? "Font" : state.font).lineLimit(1)
                        Image(systemName: "chevron.down").font(.caption).foregroundStyle(.secondary)
                    }.frame(minHeight: 44)
                }
                Spacer()
                Text("\(Double(state.size)/2, format: .number) pt").monospacedDigit()
                Stepper("Font size", onIncrement: { command("size",String(min(800,state.size+2))) },
                        onDecrement: { command("size",String(max(2,state.size-2))) }).labelsHidden()
            }.frame(minHeight: 50)
            Divider()
            HStack(spacing: 0) {
                item("text.bold","bold","Bold",state)
                item("text.italic","italic","Italic",state)
                item("text.underline","underline","Underline",state)
                item("text.strike","strikethrough","Strikethrough",state)
                item("highlight","highlighter","Highlight",state)
            }.padding(.vertical, 3)
        }.box()
        Text("Text colour").font(.subheadline.weight(.medium)).foregroundStyle(.secondary)
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                ForEach(["000000","3478F6","A378DC","E94B60","FF994A","FFC733","32AF7B"], id: \.self) { hex in
                    Button { command("color", hex) } label: {
                        Circle().fill(Color(hex: hex)).frame(width: 32, height: 32)
                            .overlay { if state.color.uppercased() == hex { Image(systemName: "checkmark").font(.footnote.bold()).foregroundStyle(.white) } }
                            .frame(width: 44, height: 44)
                    }.accessibilityLabel(["000000":"Black","3478F6":"Blue","A378DC":"Purple","E94B60":"Red","FF994A":"Orange","FFC733":"Yellow","32AF7B":"Green"][hex] ?? hex)
                }
            }
        }
        alignment(state)
    }

    private func item(_ key: String, _ symbol: String, _ label: String, _ state: WordState) -> some View {
        let selected = state.active.contains(key) || (key == "highlight" && state.highlight)
        return Button { command(key) } label: {
            Image(systemName: symbol).frame(maxWidth: .infinity, minHeight: 44)
                .background(selected ? model.accent.opacity(0.12) : Color.clear, in: RoundedRectangle(cornerRadius: 12))
                .foregroundStyle(selected ? model.accent : Color.primary)
        }.accessibilityLabel(label).accessibilityAddTraits(selected ? .isSelected : []).disabled(state.disabled.contains(key))
    }

    private func alignment(_ state: WordState) -> some View {
        HStack(spacing: 0) {
            item("alignment.left","text.alignleft","Align left",state)
            item("alignment.center","text.aligncenter","Center",state)
            item("alignment.right","text.alignright","Align right",state)
            item("alignment.justify","text.justify","Justify",state)
            item("list.bullet","list.bullet","Bulleted list",state)
            item("list.numbered","list.number","Numbered list",state)
        }.padding(.vertical, 4).box()
    }

    @ViewBuilder private func paragraph(_ state: WordState) -> some View {
        alignment(state)
        VStack {
            Menu {
                ForEach([1.0,1.15,1.5,2.0], id: \.self) { n in Button(String(n)) { command("spacing",String(n)) } }
            } label: { row("Line spacing",String(state.spacing)) }
            Divider()
            HStack {
                item("list.outdent","decrease.indent","Decrease indent",state)
                item("list.indent","increase.indent","Increase indent",state)
            }
        }.box()
    }

    @ViewBuilder private func pageSettings(_ state: WordState) -> some View {
        VStack(spacing: 0) {
            Button { command("paper") } label: { row("View", state.paper ? "Print layout" : "Mobile") }
            Divider()
            Menu {
                ForEach(["Letter", "A4", "Legal", "A5"], id: \.self) { paper in Button(paper) { command("layout", paper, state.orientation) } }
            } label: { row("Paper size", state.page) }
            Divider()
            Menu {
                Button("Portrait") { command("orientation","portrait") }
                Button("Landscape") { command("orientation","landscape") }
            } label: { row("Orientation", state.orientation.capitalized) }
        }.box()
        Text("Margins in inches").font(.subheadline).foregroundStyle(.secondary)
        VStack(spacing: 0) {
            ForEach(["Top","Bottom","Left","Right"], id: \.self) { key in
                let value = Double(state.margins[key.lowercased()] ?? 0) / 1440
                Stepper(value: Binding(get: { value }, set: { command("margin",key,String($0)) }), in: 0...12, step: 0.25) {
                    HStack { Text(key); Spacer(); Text(value, format: .number.precision(.fractionLength(0...2))) }
                }.frame(minHeight: 44)
            }
        }.box()
    }

    private func row(_ title: String, _ detail: String = "") -> some View {
        HStack {
            Text(title).foregroundStyle(Color.primary)
            Spacer()
            Text(detail).foregroundStyle(.secondary)
            if !detail.isEmpty { Image(systemName: "chevron.up.chevron.down").font(.caption).foregroundStyle(.secondary) }
        }.frame(minHeight: 48).contentShape(Rectangle())
    }

    @ViewBuilder private func insertion(_ state: WordState) -> some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 9), count: 3), spacing: 9) {
            Button { takingPhoto = true } label: { tile("Camera","camera") }
            PhotosPicker(selection: $photo, matching: .images) { tile("Photo","photo") }
            Button { inserting = inserting == "table" ? "" : "table" } label: { tile("Table","tablecells") }
            Button { finish("chart") } label: { tile("Chart","chart.bar") }
            Button { finish("link") } label: { tile("Link","link") }.disabled(!state.selection).opacity(state.selection ? 1 : 0.45)
            Button { finish("comment") } label: { tile("Comment","bubble.left") }
        }
        .fullScreenCover(isPresented: $takingPhoto) { CameraScreen(model: model) { data in if let path = model.assets?.publish(data) { finish("photo", path) } } }
        .onChange(of: photo) { item in
            guard let item else { return }
            Task {
                do {
                    guard let raw = try await item.loadTransferable(type: Data.self) else { throw CocoaError(.fileReadCorruptFile) }
                    let jpeg = await Task.detached { photoPreview(raw)?.jpegData(compressionQuality: 0.92) }.value
                    guard let data = jpeg, let path = model.assets?.publish(data) else {
                        throw CocoaError(.fileReadCorruptFile)
                    }
                    finish("photo", path)
                } catch { model.panel = nil; model.error = error.localizedDescription }
            }
        }
        if inserting == "table" {
            VStack {
                Stepper("Rows  \(rows)", value: $rows, in: 1...100)
                Stepper("Columns  \(columns)", value: $columns, in: 1...20)
                Button("Insert table") { finish("table",String(rows),String(columns)) }.frame(minHeight: 44)
            }.padding(.vertical, 8).box()
        }
        VStack(spacing: 0) {
            Button { finish("insert.pageBreak") } label: { row("Page break") }.disabled(state.disabled.contains("insert.pageBreak"))
            Divider()
            Button { inserting = "note"; editingNote = true } label: { row("Footnote") }.disabled(state.shared)
            if inserting == "note" {
                HStack {
                    TextField("Footnote text", text: $note).focused($editingNote)
                    Button("Add") { finish("note",note) }.disabled(note.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }.frame(minHeight: 48)
            }
            Divider()
            Button { finish("pageNumber") } label: { row("Page number") }
        }.box()
    }
    private func tile(_ title: String, _ symbol: String) -> some View {
        VStack(spacing: 7) {
            Image(systemName: symbol).font(.title3)
            Text(title).foregroundStyle(Color.primary).font(.subheadline)
        }.frame(maxWidth: .infinity, minHeight: 70)
            .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 17))
    }
}

extension Color {
    init(hex: String) {
        let rgb = Int(hex.trimmingCharacters(in: CharacterSet(charactersIn: "#")), radix: 16) ?? 0
        self.init(red: Double(rgb >> 16)/255, green: Double((rgb >> 8)&255)/255, blue: Double(rgb&255)/255)
    }
}
private extension View {
    func box() -> some View {
        padding(.horizontal, 14).foregroundStyle(.primary)
            .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 18))
    }
}
