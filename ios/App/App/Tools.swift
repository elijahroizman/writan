import SwiftUI
import WebKit

/// The document's title bar, as system toolbar items. On the Duo's outer screen the system can
/// move them into the side column.
struct DocumentBar: ToolbarContent {
    let model: Workspace
    let doc: Document
    /// The Duo's side column. The title opens the same menu, so the column leaves out More
    /// and never shows it beside the system's own overflow button.
    let vertical: Bool

    var body: some ToolbarContent {
        ToolbarItem(placement: .navigationBarLeading) {
            Button { model.send("home") } label: { Image(systemName: "chevron.left") }
                .accessibilityLabel("Home")
        }
        ToolbarItem(placement: .principal) {
            Button { model.panel = .more } label: {
                HStack(spacing: 5) {
                    Text(doc.title).font(.headline).lineLimit(1).truncationMode(.middle)
                    if model.editor.status == "saving" { ProgressView().controlSize(.small) }
                    else if model.editor.status == "error" { Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.red) }
                    else if doc.dirty { Circle().fill(model.accent).frame(width: 6, height: 6).accessibilityLabel("Unsaved") }
                    Image(systemName: "chevron.down").font(.caption2.weight(.medium)).foregroundStyle(.secondary)
                }.frame(minHeight: 44).contentShape(Rectangle())
            }.buttonStyle(.plain)
        }
        // One item per button, each with its own identity. The Duo's side column keeps stale
        // buttons when a group's contents change.
        if model.editor.typing && model.keyboard {
            ToolbarItem(id: "done", placement: .navigationBarTrailing) {
                Button { model.send("blur"); model.web?.endEditing(true) } label: {
                    Image(systemName: "checkmark").font(.headline)
                }.accessibilityLabel("Done")
            }
        } else {
            ToolbarItem(id: "share", placement: .navigationBarTrailing) {
                Button { if doc.shared { model.send("people") } else { model.panel = .share } } label: {
                    Image(systemName: doc.shared ? "person.2" : "square.and.arrow.up")
                        .background(GeometryReader { proxy in
                            Color.clear
                                .onAppear { model.shareAnchor = proxy.frame(in: .global) }
                                .onChange(of: proxy.frame(in: .global)) { model.shareAnchor = $0 }
                        })
                }.accessibilityLabel(doc.shared ? "People" : "Share")
            }
            if !vertical {
                ToolbarItem(id: "more", placement: .navigationBarTrailing) {
                    Button { model.panel = .more } label: { Image(systemName: "ellipsis") }
                        .accessibilityLabel("More")
                }
            }
        }
    }
}

/// Reports whether the system puts the bars in a side column, as on the Duo's outer screen.
@available(iOS 27.1, *)
struct VerticalBars: View {
    @Environment(\.toolbarVerticalEdge) private var edge
    @Binding var vertical: Bool

    var body: some View {
        Color.clear
            .onAppear { vertical = edge != nil }
            .onChange(of: edge != nil) { vertical = $0 }
    }
}

/// The editor's tools, from the page's own tool bar.
@MainActor
struct ToolSet {
    let model: Workspace
    static let symbols = [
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
    var image: Bool { model.tools.contains { $0.label == "Pan" } }
    var primary: [Tool] {
        if !image {
            // The iPad keyboard's shortcut bar has Bold, Italic and Underline while typing.
            guard model.keyboard && DocumentWebView.showsShortcutBar else { return model.tools }
            let shortcuts = ["Bold", "Italic", "Underline"]
            guard shortcuts.allSatisfy({ label in model.tools.contains { $0.label == label } }) else { return model.tools }
            return model.tools.filter { !shortcuts.contains($0.label) }
        }
        let labels = model.tools.contains { $0.label == "Crop" } ? ["Cancel","Crop"] : ["Pan","Highlight","Draw","Select crop","Undo"]
        return labels.compactMap { label in model.tools.first { $0.label == label } }
    }
    var palette: [Tool] { model.tools.filter { $0.color != nil } }
    var overflow: [Tool] {
        guard image else { return [] }
        return model.tools.filter { $0.color == nil && !primary.contains($0) }
    }
    var sheetTitle: String { model.sheets.first(where: \.selected)?.label ?? "Sheets" }

    func button(_ tool: Tool) -> some View {
        Button { model.use(tool) } label: {
            Group {
                // A symbol rather than text, so the Duo's side column can hold it.
                if let symbol = Self.symbols[tool.label] ?? (["Format","Number format"].contains(tool.label) ? "textformat" : nil) {
                    Image(systemName: symbol)
                } else { Text(tool.label).lineLimit(1).minimumScaleFactor(0.75) }
            }
            .foregroundStyle(tool.selected || ["Edit","Present"].contains(tool.label) ? model.accent : Color.primary)
        }.disabled(tool.disabled).opacity(tool.disabled ? 0.35 : 1)
            .accessibilityLabel(tool.label).accessibilityAddTraits(tool.selected ? .isSelected : [])
    }

    var sheetMenu: some View {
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
            }.frame(maxWidth: 86, minHeight: 44)
        }.accessibilityLabel("Worksheets").accessibilityValue(sheetTitle)
    }

    var paletteMenu: some View {
        Menu {
            ForEach(palette) { tool in
                Button { model.send("tool", tool.id) } label: {
                    Label(tool.label, systemImage: tool.selected ? "checkmark" : "circle.fill")
                }
            }
        } label: {
            Circle().fill(Color(hex: palette.first(where: \.selected)?.color ?? "#aaaaaa"))
                .frame(width: 22, height: 22).overlay(Circle().stroke(.secondary, lineWidth: 0.5))
        }.accessibilityLabel("Ink colour")
    }

    var overflowMenu: some View {
        Menu {
            ForEach(overflow) { tool in
                Button { model.send("tool", tool.id) } label: {
                    Label(tool.label, systemImage: tool.selected ? "checkmark" : Self.symbols[tool.label] ?? "ellipsis")
                }.disabled(tool.disabled)
            }
        } label: { Image(systemName: "ellipsis") }.accessibilityLabel("More image tools")
    }
}

/// The tools as a system bottom bar while the keyboard is down.
struct ToolsBar: ToolbarContent {
    let model: Workspace

    var body: some ToolbarContent {
        let tools = ToolSet(model: model)
        if !model.sheets.isEmpty { ToolbarItem(id: "sheets", placement: .bottomBar) { tools.sheetMenu } }
        ForEach(tools.primary) { tool in
            ToolbarItem(id: tool.id, placement: .bottomBar) { tools.button(tool) }
        }
        if !tools.palette.isEmpty { ToolbarItem(id: "palette", placement: .bottomBar) { tools.paletteMenu } }
        if !tools.overflow.isEmpty { ToolbarItem(id: "overflow", placement: .bottomBar) { tools.overflowMenu } }
    }
}

/// The same tools above the keyboard while typing, where the system bottom bar can't go.
struct EditorTools: View {
    @ObservedObject var model: Workspace

    var body: some View {
        let tools = ToolSet(model: model)
        let width = CGFloat(tools.primary.count + (tools.overflow.isEmpty ? 0 : 1) + (tools.palette.isEmpty ? 0 : 1)) * 44 + (model.sheets.isEmpty ? 0 : 90)
        let buttons = HStack(spacing: 0) {
            if !model.sheets.isEmpty { tools.sheetMenu.frame(width: 86) }
            ForEach(tools.primary) { tool in
                tools.button(tool).font(.system(size: 18, weight: .medium))
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(tool.selected ? model.accent.opacity(0.12) : .clear, in: Capsule())
                    .contentShape(Rectangle())
            }
            if !tools.palette.isEmpty { tools.paletteMenu.frame(maxWidth: .infinity, minHeight: 44) }
            if !tools.overflow.isEmpty { tools.overflowMenu.frame(maxWidth: .infinity, minHeight: 44) }
        }.buttonStyle(.plain)
        ViewThatFits(in: .horizontal) {
            buttons.frame(minWidth: width)
            ScrollView(.horizontal, showsIndicators: false) { buttons.frame(width: width) }.frame(height: 44)
        }
        .padding(.leading, model.sheets.isEmpty ? 6 : 15).padding(.trailing, 6).padding(.vertical, 3)
        .frame(maxWidth: min(width + 60, 438))
        .capsuleSurface().padding(.horizontal, 10)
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
                case .join, .pair, .location, .format, .insert: EmptyView()
                case .create:
                    ForEach(Document.kinds) { doc in
                        Button { perform("new", doc.id) } label: {
                            Label { Text(doc.title).foregroundStyle(Color.primary) } icon: { doc.icon }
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
                        Toggle(isOn: Binding(get: { model.autosave }, set: { model.autosave = $0; model.persistPreferences() })) {
                            Label("Autosave", systemImage: "clock")
                        }
                    }
                    Section("Recent files") { RecentExpiry(model: model) }
                    Section("Sharing") {
                        Label {
                            TextField("Display name", text: $model.name).onDisappear { model.persistPreferences() }
                        } icon: { Image(systemName: "person") }
                    }
                    Section("Camera") {
                        Toggle(isOn: Binding(get: { model.detect }, set: { model.detect = $0; model.persistPreferences() })) {
                            Label("Detect handoff codes", systemImage: "viewfinder")
                        }
                    }
                    Section("Privacy") { UsageChoice() }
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
        .preferredColorScheme(model.theme == "system" ? nil : model.theme == "dark" ? .dark : .light)
        .tint(model.accent)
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
