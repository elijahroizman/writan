import SwiftUI
import UniformTypeIdentifiers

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

struct LocationPicker: View {
    @ObservedObject var model: Workspace
    let folder: SavedFolder
    let onFailure: () -> Void
    @State private var directory: PickerDirectory?

    var body: some View {
        if let directory {
            FilePicker(directory: directory.url) { files in
                // Files can call the delegate after SwiftUI's onDismiss has already run.
                model.panel = nil
                model.importFiles(files)
            }
            .ignoresSafeArea()
        } else {
            ProgressView().task {
                do {
                    let (selected, updated) = try await Task.detached {
                        try folder.openDirectory(documents: LibraryFiles.directory)
                    }.value
                    guard !Task.isCancelled else { return }
                    if let updated {
                        model.storeLocations(model.locations.map { $0.id == updated.id ? updated : $0 })
                    }
                    directory = selected
                } catch {
                    guard !Task.isCancelled else { return }
                    onFailure()
                }
            }
        }
    }
}

private struct FilePicker: UIViewControllerRepresentable {
    let directory: URL
    let finish: ([URL]) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(finish) }

    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.data], asCopy: false)
        picker.directoryURL = directory
        picker.allowsMultipleSelection = true
        picker.delegate = context.coordinator
        return picker
    }

    func updateUIViewController(_ picker: UIDocumentPickerViewController, context: Context) {}

    final class Coordinator: NSObject, UIDocumentPickerDelegate {
        let finish: ([URL]) -> Void
        init(_ finish: @escaping ([URL]) -> Void) { self.finish = finish }
        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) { finish(urls) }
        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { finish([]) }
    }
}
