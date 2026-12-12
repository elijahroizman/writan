import SwiftUI
import WebKit

struct DocumentHeader: View {
    @ObservedObject var model: Workspace
    let doc: Document

    var body: some View {
        HStack(spacing: 4) {
            Button { model.send("home") } label: {
                Image(systemName: "chevron.left").roundSymbol()
            }.accessibilityLabel("Home")
            Button { model.panel = .more } label: {
                HStack(spacing: 5) {
                    Text(doc.title).font(.headline).lineLimit(1).truncationMode(.middle)
                    if model.editor.status == "saving" { ProgressView().controlSize(.small) }
                    else if model.editor.status == "error" { Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.red) }
                    else if doc.dirty { Circle().fill(model.accent).frame(width: 6, height: 6).accessibilityLabel("Unsaved") }
                    Image(systemName: "chevron.down").font(.caption2.weight(.medium)).foregroundStyle(.secondary)
                }.frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
            }
            if model.editor.typing && model.keyboard {
                Button { model.send("blur"); model.web?.endEditing(true) } label: {
                    Image(systemName: "checkmark").font(.headline).foregroundStyle(.white)
                        .frame(width: 36, height: 36).capsuleSurface(model.accent).frame(width: 44, height: 44)
                }.accessibilityLabel("Done")
            } else {
                ZStack {
                    Color.clear.frame(width: 88, height: 36).capsuleSurface()
                    HStack(spacing: 0) {
                        Button { if doc.shared { model.send("people") } else { model.panel = .share } } label: {
                            Image(systemName: doc.shared ? "person.2" : "square.and.arrow.up").frame(width: 44, height: 44)
                        }.accessibilityLabel(doc.shared ? "People" : "Share")
                        Button { model.panel = .more } label: {
                            Image(systemName: "ellipsis").font(.headline).frame(width: 44, height: 44)
                        }.accessibilityLabel("More")
                    }
                }
            }
        }
        .buttonStyle(.plain).padding(.horizontal, 10).padding(.vertical, 3)
    }
}

struct EditorTools: View {
    @ObservedObject var model: Workspace
    private let symbols = [
        "Undo":"arrow.uturn.backward", "Outline":"list.bullet.indent", "Insert":"plus", "Comments":"bubble.left",
        "Edit":"square.and.pencil", "Hide keyboard":"keyboard.chevron.compact.down", "Bold":"bold",
        "Italic":"italic", "Underline":"underline", "Formula":"sum", "Rows and columns":"arrow.up.arrow.down",
        "Chart":"chart.bar", "Add slide":"plus", "New row":"plus", "Add text":"textformat", "Add photo":"photo",
        "Design":"paintpalette", "Present":"play.fill", "Speaker notes":"note.text", "Read":"book",
        "Source":"chevron.left.forwardslash.chevron.right", "Preview":"eye", "Done":"checkmark",
        "Pan":"hand.raised", "Select crop":"crop", "Crop":"checkmark", "Cancel":"xmark",
        "Box":"rectangle", "Line":"line.diagonal", "Arrow":"arrow.up.right", "Redo":"arrow.uturn.forward",
        "Turn left":"rotate.left", "Turn right":"rotate.right", "Copy":"doc.on.doc", "More":"ellipsis",
        "Highlight":"highlighter", "Draw":"pencil.tip", "Text":"textformat", "Sign":"signature"
    ]
    private var image: Bool { model.tools.contains { $0.label == "Pan" } }
    private var primary: [Tool] {
        if !image { return model.tools }
        let labels = model.tools.contains { $0.label == "Crop" } ? ["Cancel","Crop"] : ["Pan","Highlight","Draw","Select crop","Undo"]
        return labels.compactMap { label in model.tools.first { $0.label == label } }
    }
    private var palette: [Tool] { model.tools.filter { $0.color != nil } }
    private var overflow: [Tool] {
        guard image else { return [] }
        return model.tools.filter { $0.color == nil && !primary.contains($0) }
    }

    private var sheetTitle: String { model.sheets.first(where: \.selected)?.label ?? "Sheets" }

    var body: some View {
        let width = CGFloat(primary.count + (overflow.isEmpty ? 0 : 1) + (palette.isEmpty ? 0 : 1)) * 44 + (model.sheets.isEmpty ? 0 : 90)
        ViewThatFits(in: .horizontal) {
            buttons.frame(minWidth: width)
            ScrollView(.horizontal, showsIndicators: false) { buttons.frame(width: width) }.frame(height: 44)
        }
        .padding(.leading, model.sheets.isEmpty ? 6 : 15).padding(.trailing, 6).padding(.vertical, 3)
        .frame(maxWidth: min(width + 60, 438))
        .capsuleSurface().padding(.horizontal, 10)
    }
    private var buttons: some View {
        HStack(spacing: 0) {
            if !model.sheets.isEmpty {
                Menu {
                    ForEach(model.sheets) { sheet in
                        Button { model.send("tool", sheet.id) } label: {
                            if sheet.selected { Label(sheet.label, systemImage: "checkmark") }
                            else { Text(sheet.label) }
                        }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Text(sheetTitle).font(.subheadline.weight(.medium)).lineLimit(1).truncationMode(.middle)
                        Image(systemName: "chevron.down").font(.caption2)
                    }.frame(width: 86, height: 44)
                }.accessibilityLabel("Worksheets").accessibilityValue(sheetTitle)
            }
            ForEach(primary) { tool in
                Button {
                    if model.editor.current?.kind == "docx", ["Format","Insert"].contains(tool.label) {
                        model.resumeWord = model.editor.typing
                        model.word = nil
                        model.send("word", ["open"])
                        model.panel = tool.label == "Insert" ? .insert : .format
                    } else {
                        if tool.label == "Edit" { model.web?.becomeFirstResponder() }
                        model.send("tool", tool.id)
                    }
                } label: {
                    Group {
                        if let symbol = symbols[tool.label] { Image(systemName: symbol) }
                        else { Text(["Format","Number format"].contains(tool.label) ? "Aa" : tool.label).lineLimit(1).minimumScaleFactor(0.75) }
                    }
                    .font(.system(size: 18, weight: .medium))
                    .foregroundStyle(tool.selected || ["Edit","Present"].contains(tool.label) ? model.accent : Color.primary)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(tool.selected ? model.accent.opacity(0.12) : .clear, in: Capsule())
                    .contentShape(Rectangle())
                }.disabled(tool.disabled).opacity(tool.disabled ? 0.35 : 1)
                    .accessibilityLabel(tool.label).accessibilityAddTraits(tool.selected ? .isSelected : [])
            }
            if !palette.isEmpty {
                Menu {
                    ForEach(palette) { tool in
                        Button { model.send("tool", tool.id) } label: {
                            Label(tool.label, systemImage: tool.selected ? "checkmark" : "circle.fill")
                        }
                    }
                } label: {
                    Circle().fill(Color(hex: palette.first(where: \.selected)?.color ?? "#aaaaaa"))
                        .frame(width: 22, height: 22).overlay(Circle().stroke(.secondary, lineWidth: 0.5))
                        .frame(maxWidth: .infinity, minHeight: 44)
                }.accessibilityLabel("Ink colour")
            }
            if !overflow.isEmpty {
                Menu {
                    ForEach(overflow) { tool in
                        Button { model.send("tool", tool.id) } label: {
                            Label(tool.label, systemImage: tool.selected ? "checkmark" : symbols[tool.label] ?? "ellipsis")
                        }.disabled(tool.disabled)
                    }
                } label: {
                    Image(systemName: "ellipsis").frame(maxWidth: .infinity, minHeight: 44)
                }.accessibilityLabel("More image tools")
            }
        }.buttonStyle(.plain)
    }
}

struct LibraryPanel: View {
    @ObservedObject var model: Workspace
    let panel: Panel
    @State private var filename = ""
    @Environment(\.dismiss) private var dismiss
    private func perform(_ action: String, _ value: Any = "") {
        model.panel = nil
        if action == "find" {
            model.findOnDismiss = true
        } else {
            model.send(action, value)
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                switch panel {
                case .join, .pair, .folders, .format, .insert: EmptyView()
                case .create:
                    ForEach(Document.kinds) { doc in
                        Button { perform("new", doc.id) } label: {
                            Label { Text(doc.title).foregroundStyle(Color.primary) } icon: { Image(systemName: doc.symbol).foregroundStyle(doc.color) }
                        }
                    }
                case .settings:
                    Section {
                        NavigationLink {
                            AppearanceSettings(model: model)
                        } label: {
                            HStack {
                                Label("Appearance", systemImage: "paintpalette")
                                Spacer()
                                Text(model.theme.capitalized).foregroundStyle(.secondary)
                            }
                        }
                        Toggle(isOn: Binding(get: { model.autosave }, set: { model.autosave = $0; model.send("autosave", $0) })) {
                            Label("Autosave", systemImage: "clock")
                        }
                    }
                    Section("Sharing") {
                        Label {
                            TextField("Display name", text: $model.name).onChange(of: model.name) { model.send("name", $0) }
                        } icon: { Image(systemName: "person") }
                    }
                    Section("Camera") {
                        Toggle(isOn: Binding(get: { model.detect }, set: { model.detect = $0; model.send("detect", $0) })) {
                            Label("Detect handoff codes", systemImage: "viewfinder")
                        }
                    }
                    Button { model.panel = .welcome } label: { Label("Welcome to Writan", systemImage: "hand.wave") }
                case .welcome:
                    Brand()
                    Button("Create a document") { model.panel = .create }
                    Button("Open a file") { model.panel = nil; model.picker = true }
                    Button("Join with a code") { model.panel = .join }
                case .more:
                    if let doc = model.editor.current {
                        Section {
                            if !doc.shared {
                                Button { if doc.path == nil { model.panel = .save } else { perform("save") } } label: {
                                    Label("Save", systemImage: "square.and.arrow.down")
                                }
                                if doc.path != nil {
                                    Button { model.panel = .save } label: { Label("Duplicate", systemImage: "doc.on.doc") }
                                }
                            }
                            if model.editor.canFind { Button { perform("find") } label: { Label("Find", systemImage: "magnifyingglass") } }
                            if doc.kind == "docx" {
                                Button { perform("focus") } label: { Label("Focus mode", systemImage: "viewfinder") }
                                Button { perform("review") } label: { Label("Review changes", systemImage: "text.badge.checkmark") }
                            }
                        } footer: {
                            Text(doc.shared ? "Shared document" : model.editor.status == "error" ? "Couldn’t save. Try again." :
                                    doc.path == nil ? "Not saved yet" : doc.dirty ? "Unsaved changes" : "Saved on this device")
                        }
                        Section {
                            exportButtons
                            Button { model.panel = .settings } label: { Label("Settings", systemImage: "gearshape") }
                        }
                        Button(role: .destructive) { perform("close", doc.id) } label: {
                            Label(doc.shared ? "Leave document" : "Close document", systemImage: "xmark")
                        }
                    }
                case .save:
                    TextField("File name", text: $filename).onAppear { filename = model.editor.current?.title ?? "" }
                    Button("Save") { perform("saveAs", filename) }.disabled(filename.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                case .share:
                    exportButtons
                }
            }
            .onChange(of: model.name) { UserDefaults.standard.set($0, forKey: "mobileName") }
            .onChange(of: model.detect) { UserDefaults.standard.set($0, forKey: "mobileDetect") }
            .onChange(of: model.autosave) { UserDefaults.standard.set($0, forKey: "mobileAutosave") }
            .environment(\.defaultMinListRowHeight, 48)
            .tint(panel == .more || panel == .share ? Color.primary : model.accent)
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button { dismiss() } label: { Image(systemName: "xmark") }.accessibilityLabel("Close")
                }
            }
        }
        .presentationDetents(panel == .settings ? [.large] : [.height(height), .large])
        .modifier(SheetBackground())
    }

    private var height: CGFloat {
        switch panel {
        case .share, .save: return 242
        case .create: return 374
        case .more: return model.editor.current?.kind == "docx" ? 652 : 550
        default: return 580
        }
    }

    private var title: String {
        switch panel {
        case .more: return model.editor.current?.title ?? "Document"
        case .create: return "New"
        case .share: return "Send a copy"
        case .welcome: return "Welcome"
        default: return panel.rawValue.capitalized
        }
    }

    @ViewBuilder private var exportButtons: some View {
        Button { perform("export", false) } label: { Label("Send a copy", systemImage: "square.and.arrow.up") }
        if model.editor.current?.kind != "pdf" {
            Button { perform("export", true) } label: { Label("Share as PDF", systemImage: "doc.richtext") }
        }
    }
}


struct SheetBackground: ViewModifier {
    @ViewBuilder func body(content: Content) -> some View {
        if #available(iOS 16.4, *) {
            content.presentationBackground(Color(uiColor: .systemGroupedBackground))
        } else { content }
    }
}
