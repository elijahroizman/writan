import SwiftUI

@main
struct Writan: App {
    @StateObject private var workspace = Workspace()

    var body: some Scene {
        WindowGroup {
            WorkspaceView(model: workspace)
                .onOpenURL { workspace.importFiles([$0]) }
        }
    }
}
