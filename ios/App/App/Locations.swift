import SwiftUI

struct SavedFolder: Codable, Identifiable {
    let id: UUID
    let name: String
    let bookmark: Data

    // Resolve the app container afresh on each launch. Only external roots need bookmarks.
    static let documents = SavedFolder(id: UUID(), name: "Documents", bookmark: Data())
    var isDocuments: Bool { id == Self.documents.id }
    private func resolve(stale: inout Bool) throws -> URL {
        if isDocuments { return LibraryFiles.directory }
        return try URL(resolvingBookmarkData: bookmark, bookmarkDataIsStale: &stale)
    }

    func named(_ name: String) -> SavedFolder { SavedFolder(id: id, name: name, bookmark: bookmark) }

    static func load() -> [SavedFolder] {
        guard let data = UserDefaults.standard.data(forKey: "locations") else { return [] }
        return (try? JSONDecoder().decode([SavedFolder].self, from: data)) ?? []
    }

    private static func bookmark(_ url: URL, id: UUID) throws -> SavedFolder {
        try SavedFolder(id: id, name: url.lastPathComponent,
                        bookmark: url.bookmarkData(options: .minimalBookmark, includingResourceValuesForKeys: nil, relativeTo: nil))
    }

    static func adding(_ url: URL, to current: [SavedFolder]) throws -> [SavedFolder] {
        let access = url.startAccessingSecurityScopedResource()
        defer { if access { url.stopAccessingSecurityScopedResource() } }
        guard try url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true else { throw CocoaError(.fileReadUnsupportedScheme) }
        for folder in current {
            var stale = false
            if let old = try? URL(resolvingBookmarkData: folder.bookmark, bookmarkDataIsStale: &stale),
               old.standardizedFileURL.path == url.standardizedFileURL.path {
                let updated = try bookmark(url, id: folder.id).named(folder.name)
                return current.map { $0.id == updated.id ? updated : $0 }
            }
        }
        return current + [try bookmark(url, id: UUID())]
    }

    struct Entry: Identifiable {
        let url: URL
        let kind: String?
        var id: URL { url }
    }

    // Keep the grant for the selected directory alive throughout coordinated reads,
    // even when a provider returns child URLs without their own security scope.
    func receive(_ urls: [URL]) -> ([String], [String]) {
        do {
            var stale = false
            let root = try resolve(stale: &stale)
            let access = root.startAccessingSecurityScopedResource()
            defer { if access { root.stopAccessingSecurityScopedResource() } }
            let base = root.resolvingSymlinksInPath().path + "/"
            guard urls.allSatisfy({ $0.resolvingSymlinksInPath().path.hasPrefix(base) }) else { throw CocoaError(.fileReadNoPermission) }
            return LibraryFiles.receive(urls)
        } catch { return ([], [error.localizedDescription]) }
    }

    func rename(_ entry: Entry, to name: String) throws {
        guard entry.kind == nil, !name.isEmpty, !name.hasPrefix("."), !name.contains("/"),
              !name.contains(":"), !name.contains("\0") else { throw CocoaError(.fileWriteInvalidFileName) }
        var stale = false
        let root = try resolve(stale: &stale)
        let access = root.startAccessingSecurityScopedResource()
        defer { if access { root.stopAccessingSecurityScopedResource() } }
        let from = entry.url
        let to = from.deletingLastPathComponent().appendingPathComponent(name, isDirectory: true)
        let base = root.resolvingSymlinksInPath().path + "/"
        guard from.resolvingSymlinksInPath().path.hasPrefix(base),
              to.resolvingSymlinksInPath().path.hasPrefix(base) else { throw CocoaError(.fileWriteNoPermission) }
        var failure: NSError?
        var moveError: Error?
        let coordinator = NSFileCoordinator()
        coordinator.coordinate(writingItemAt: from, options: .forMoving, writingItemAt: to, options: [], error: &failure) { source, target in
            do {
                let info = try source.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
                guard info.isDirectory == true, info.isSymbolicLink != true else { throw CocoaError(.fileWriteNoPermission) }
                try FileManager.default.moveItem(at: source, to: target)
                coordinator.item(at: source, didMoveTo: target)
            } catch { moveError = error }
        }
        if let error = moveError ?? failure { throw error }
    }

    func list(_ components: [String]) throws -> (SavedFolder, [Entry]) {
        var stale = false
        let root = try resolve(stale: &stale)
        let access = root.startAccessingSecurityScopedResource()
        defer { if access { root.stopAccessingSecurityScopedResource() } }
        let updated = stale ? try Self.bookmark(root, id: id).named(name) : self
        let url = components.reduce(root) { $0.appendingPathComponent($1, isDirectory: true) }
        let base = root.resolvingSymlinksInPath().path
        guard components.isEmpty || url.resolvingSymlinksInPath().path.hasPrefix(base + "/") else { throw CocoaError(.fileReadNoPermission) }
        let keys: Set<URLResourceKey> = [.isDirectoryKey,.isSymbolicLinkKey,.isRegularFileKey]
        let urls = try FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: Array(keys), options: .skipsHiddenFiles)
        let entries = urls.compactMap { file -> Entry? in
            guard let info = try? file.resourceValues(forKeys: keys), info.isSymbolicLink != true else { return nil }
            if info.isDirectory == true { return Entry(url: file, kind: nil) }
            guard info.isRegularFile == true, let kind = LibraryFiles.kind(file) else { return nil }
            return Entry(url: file, kind: kind)
        }.sorted { a, b in
            if (a.kind == nil) != (b.kind == nil) { return a.kind == nil }
            return a.url.lastPathComponent.localizedStandardCompare(b.url.lastPathComponent) == .orderedAscending
        }
        return (updated, entries)
    }
}

extension Workspace {
    func storeLocations(_ items: [SavedFolder]) {
        do {
            UserDefaults.standard.set(try JSONEncoder().encode(items), forKey: "locations")
            locations = items
        } catch { self.error = error.localizedDescription }
    }

    func addLocation(_ url: URL) {
        let current = locations
        Task {
            do {
                let items = try await Task.detached { try SavedFolder.adding(url, to: current) }.value
                storeLocations(items)
            } catch { self.error = error.localizedDescription }
        }
    }

    func removeLocation(_ folder: SavedFolder) {
        storeLocations(locations.filter { $0.id != folder.id })
    }
}

struct FolderContents: View {
    @ObservedObject var model: Workspace
    let folder: SavedFolder
    @State private var components: [String] = []
    @State private var entries: [SavedFolder.Entry]?
    @State private var failure = false
    @State private var retry = 0
    @State private var renaming: SavedFolder.Entry?
    @State private var folderName = ""
    @State private var renameError: String?
    private var trimmed: String { folderName.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        NavigationStack {
            List {
                if failure {
                    Text("Can’t access this folder. Check its location in Files or remove it here and add it again.")
                    Button("Try again") { retry += 1 }
                } else if let entries {
                    Section {
                        ForEach(entries) { entry in
                            Button {
                                if entry.kind == nil { components.append(entry.url.lastPathComponent) }
                                else {
                                    model.panel = nil
                                    if folder.isDocuments && components.isEmpty {
                                        model.send("open", ["local:/" + entry.url.lastPathComponent])
                                    } else { model.importFiles([entry.url], from: folder) }
                                }
                            } label: {
                                Label {
                                    Text(entry.url.lastPathComponent).foregroundStyle(Color.primary)
                                } icon: {
                                    if let kind = entry.kind { DocumentIcon(kind: kind) }
                                    else { Image(systemName: "folder").foregroundStyle(model.accent) }
                                }
                            }.contextMenu {
                                if entry.kind == nil {
                                    Button {
                                        folderName = entry.url.lastPathComponent
                                        renaming = entry
                                    } label: { Label("Rename", systemImage: "pencil") }
                                }
                            }
                        }
                        if entries.isEmpty { Text("No supported files or folders").foregroundStyle(.secondary) }
                    } footer: {
                        if !folder.isDocuments || !components.isEmpty {
                            Text("Writan opens a local copy. The original stays in this folder.")
                        }
                    }
                } else { ProgressView() }
                if components.isEmpty && !folder.isDocuments {
                    Button("Remove from Locations", role: .destructive) { model.removeLocation(folder); model.panel = nil }
                }
            }
            .alert("Rename folder", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } }), presenting: renaming) { entry in
                TextField("Name", text: $folderName)
                Button("Rename") {
                    let name = trimmed
                    let source = model.locations.first { $0.id == folder.id } ?? folder
                    Task {
                        do {
                            try await Task.detached { try source.rename(entry, to: name) }.value
                            retry += 1
                        } catch { renameError = error.localizedDescription }
                    }
                }.disabled(trimmed.isEmpty || trimmed == entry.url.lastPathComponent)
                Button("Cancel", role: .cancel) {}
            } message: { _ in Text("This also changes the folder name in Files.") }
            .alert("Couldn’t rename folder", isPresented: Binding(get: { renameError != nil }, set: { if !$0 { renameError = nil } })) {
                Button("OK", role: .cancel) {}
            } message: { Text(renameError ?? "") }
            .navigationTitle(components.last ?? folder.name).navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(components.isEmpty ? "Close" : "Back") {
                        if components.isEmpty { model.panel = nil } else { components.removeLast() }
                    }
                }
            }
            .task(id: [String(retry)] + components) {
                failure = false
                entries = nil
                do {
                    let path = components
                    let source = model.locations.first { $0.id == folder.id } ?? folder
                    let (updated, files) = try await Task.detached { try source.list(path) }.value
                    guard !Task.isCancelled else { return }
                    if updated.bookmark != source.bookmark {
                        model.storeLocations(model.locations.map { $0.id == updated.id ? updated : $0 })
                    }
                    entries = files
                } catch { if !Task.isCancelled { failure = true } }
            }
        }
    }
}
