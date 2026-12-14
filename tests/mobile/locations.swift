import Foundation

@main
struct LocationTests {
    static func main() throws {
        for (name, expected) in [
            ("com~apple~CloudDocs", "iCloud"),
            ("com.apple.CloudDocs.iCloudDriveFileProvider", "iCloud"),
            ("com.microsoft.skydrive.FileProvider", "OneDrive"),
            ("com.microsoft.OneDrive", "OneDrive"),
            ("com.getdropbox.Dropbox.FileProvider", "Dropbox"),
            ("com.google.Drive.FileProviderExtension", "Google Drive"),
            ("Project notes", "Project notes"),
            ("com.google.Driveway", "com.google.Driveway"),
            ("Dropbox backups", "Dropbox backups"),
        ] {
            // Older bookmarks stored the last path component as the name.
            let data = Data(#"{"id":"\#(UUID())","name":"\#(name)","bookmark":""}"#.utf8)
            let folder = try JSONDecoder().decode(SavedFolder.self, from: data)
            precondition(folder.displayName == expected, "Got \(folder.displayName) for \(name)")
        }
        let renamed = SavedFolder(id: UUID(), name: "com~apple~CloudDocs", bookmark: Data()).named("Work")
        let data = try JSONEncoder().encode(renamed)
        let restored = try JSONDecoder().decode(SavedFolder.self, from: data)
        precondition(restored.displayName == "Work")

        let documents = FileManager.default.temporaryDirectory
        let (local, _) = try SavedFolder.documents.openDirectory(documents: documents)
        precondition(local.url == documents)

        let project = documents.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: project, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: project) }
        let saved = try SavedFolder.adding(project, to: [])[0].named("Work")
        let (selected, _) = try saved.openDirectory(documents: documents)
        precondition(selected.url.resolvingSymlinksInPath().path == project.resolvingSymlinksInPath().path)
    }
}
