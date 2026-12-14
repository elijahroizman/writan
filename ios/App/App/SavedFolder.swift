import Foundation

struct SavedFolder: Codable, Identifiable {
    let id: UUID
    let name: String
    var bookmark: Data
    var customName: String?

    func named(_ label: String) -> SavedFolder {
        var copy = self
        copy.customName = label
        return copy
    }

    // Existing bookmarks contain the provider's directory name. Match only
    // the selected folder, so a folder inside iCloud keeps its own name.
    var displayName: String {
        if let customName { return customName }
        var identifier = name.lowercased().replacingOccurrences(of: "~", with: ".")
        for suffix in [".fileprovider", ".fileproviderextension", ".iclouddrivefileprovider"] where identifier.hasSuffix(suffix) {
            identifier.removeLast(suffix.count)
        }
        switch identifier {
        case "com.apple.clouddocs", "com.apple.iclouddrive":
            return "iCloud"
        case "com.microsoft.skydrive", "com.microsoft.onedrive":
            return "OneDrive"
        case "com.getdropbox.dropbox", "com.dropbox.dropbox":
            return "Dropbox"
        case "com.google.drive":
            return "Google Drive"
        default:
            return name
        }
    }
}

extension SavedFolder {
    // Resolve the app container afresh on each launch. Only external roots need bookmarks.
    static let documents = SavedFolder(id: UUID(), name: "Documents", bookmark: Data())

    static func load() -> [SavedFolder] {
        guard let data = UserDefaults.standard.data(forKey: "locations") else { return [] }
        return (try? JSONDecoder().decode([SavedFolder].self, from: data)) ?? []
    }

    private func refreshed(_ url: URL) throws -> SavedFolder {
        var copy = self
        copy.bookmark = try url.bookmarkData(options: .minimalBookmark, includingResourceValuesForKeys: nil, relativeTo: nil)
        return copy
    }

    static func adding(_ url: URL, to current: [SavedFolder]) throws -> [SavedFolder] {
        let access = url.startAccessingSecurityScopedResource()
        defer { if access { url.stopAccessingSecurityScopedResource() } }
        guard try url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true else { throw CocoaError(.fileReadUnsupportedScheme) }
        for folder in current {
            var stale = false
            if let old = try? URL(resolvingBookmarkData: folder.bookmark, bookmarkDataIsStale: &stale),
               old.standardizedFileURL.path == url.standardizedFileURL.path {
                let updated = try folder.refreshed(url)
                return current.map { $0.id == updated.id ? updated : $0 }
            }
        }
        let folder = SavedFolder(id: UUID(), name: url.lastPathComponent, bookmark: Data())
        return current + [try folder.refreshed(url)]
    }

    func openDirectory(documents: URL) throws -> (PickerDirectory, SavedFolder?) {
        if id == Self.documents.id { return (PickerDirectory(url: documents), nil) }
        var stale = false
        let url = try URL(resolvingBookmarkData: bookmark, bookmarkDataIsStale: &stale)
        let directory = PickerDirectory(url: url)
        guard try url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true else { throw CocoaError(.fileNoSuchFile) }
        return (directory, stale ? try refreshed(url) : nil)
    }
}

// Keep the bookmark's grant alive while Files browses the directory.
// The picker gives each selected file its own grant for importFiles.
final class PickerDirectory: Sendable {
    let url: URL
    private let scoped: Bool

    init(url: URL) {
        self.url = url
        scoped = url.startAccessingSecurityScopedResource()
    }

    deinit {
        if scoped { url.stopAccessingSecurityScopedResource() }
    }
}
