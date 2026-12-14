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
