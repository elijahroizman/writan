import SwiftUI

struct SavedFolder: Codable, Identifiable {
    let id: UUID
    let name: String
    let bookmark: Data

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
                let updated = try bookmark(url, id: folder.id)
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
            let root = try URL(resolvingBookmarkData: bookmark, bookmarkDataIsStale: &stale)
            let access = root.startAccessingSecurityScopedResource()
            defer { if access { root.stopAccessingSecurityScopedResource() } }
            let base = root.resolvingSymlinksInPath().path + "/"
            guard urls.allSatisfy({ $0.resolvingSymlinksInPath().path.hasPrefix(base) }) else { throw CocoaError(.fileReadNoPermission) }
            return LibraryFiles.receive(urls)
        } catch { return ([], [error.localizedDescription]) }
    }

    func list(_ components: [String]) throws -> (SavedFolder, [Entry]) {
        var stale = false
        let root = try URL(resolvingBookmarkData: bookmark, bookmarkDataIsStale: &stale)
        let access = root.startAccessingSecurityScopedResource()
        defer { if access { root.stopAccessingSecurityScopedResource() } }
        let updated = stale ? try Self.bookmark(root, id: id) : self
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
                                    model.importFiles([entry.url], from: folder)
                                }
                            } label: {
                                Label {
                                    Text(entry.url.lastPathComponent).foregroundStyle(.primary)
                                } icon: {
                                    if let kind = entry.kind { DocumentIcon(kind: kind) }
                                    else { Image(systemName: "folder") }
                                }
                            }
                        }
                        if entries.isEmpty { Text("No supported files or folders").foregroundStyle(.secondary) }
                    } footer: { Text("Writan opens a local copy. The original stays in this folder.") }
                } else { ProgressView() }
                if components.isEmpty {
                    Button("Remove from Locations", role: .destructive) { model.removeLocation(folder); model.panel = nil }
                }
            }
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
