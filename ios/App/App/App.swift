import SwiftUI

@main
struct Writan: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate

    var body: some Scene {
        // Each window has its own editor. A window opened for a file gets the file's library ID.
        WindowGroup(for: String.self) { $file in
            WindowRoot(file: file)
        }
        .commands { DocumentCommands() }
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate {
    // A window the person closed in the app switcher takes its open tabs and drafts with it.
    func application(_ application: UIApplication, didDiscardSceneSessions sessions: Set<UISceneSession>) {
        for session in sessions {
            if let window = session.userInfo?["window"] as? String { Workspace.forget(window) }
        }
    }
}

/// Gives the window an editor of its own. The first window keeps the storage that Writan always used.
struct WindowRoot: View {
    let file: String?
    @SceneStorage("window") private var stored = ""
    @State private var window: String?

    var body: some View {
        if let window {
            WindowContent(window: window, file: file)
                .onDisappear { Workspace.release(window) }
        } else {
            // A view with no content never appears, so claim the window from a placeholder.
            Color.clear.onAppear {
                let claimed = Workspace.claim(stored)
                stored = claimed
                window = claimed
            }
        }
    }
}

private struct WindowContent: View {
    let file: String?
    @StateObject private var model: Workspace
    @SceneStorage("openedFile") private var opened = false

    init(window: String, file: String?) {
        self.file = file
        _model = StateObject(wrappedValue: Workspace(window: window))
    }

    var body: some View {
        WorkspaceView(model: model)
            .onOpenURL { model.importFiles([$0]) }
            .focusedSceneObject(model)
            .background(SceneReader { scene in
                scene.session.userInfo = (scene.session.userInfo ?? [:]).merging(["window": model.window]) { $1 }
            })
            .onAppear {
                // Open the file this window was made for once. A restored window has its tabs already.
                if let file, !opened {
                    opened = true
                    model.send("open", [file])
                }
            }
    }
}

/// Finds the UIKit scene that hosts a SwiftUI view.
private struct SceneReader: UIViewRepresentable {
    let found: (UIWindowScene) -> Void
    func makeUIView(context: Context) -> Probe { Probe(found: found) }
    func updateUIView(_ view: Probe, context: Context) {}
    final class Probe: UIView {
        let found: (UIWindowScene) -> Void
        init(found: @escaping (UIWindowScene) -> Void) {
            self.found = found
            super.init(frame: .zero)
            isUserInteractionEnabled = false
        }
        required init?(coder: NSCoder) { nil }
        override func didMoveToWindow() {
            super.didMoveToWindow()
            if let scene = window?.windowScene { found(scene) }
        }
    }
}

/// File commands for a hardware keyboard and the iPad menu bar. They act on the focused window.
struct DocumentCommands: Commands {
    @FocusedObject private var model: Workspace?

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("New Document") { model?.showCreate() }
                .keyboardShortcut("n").disabled(model == nil)
            Button("Open…") { model?.showPicker() }
                .keyboardShortcut("o").disabled(model == nil)
        }
        CommandGroup(replacing: .saveItem) {
            Button("Save") { model?.save() }
                .keyboardShortcut("s").disabled(model?.canSave != true)
            Button("Close") { model?.closeDocument() }
                .keyboardShortcut("w").disabled(model?.editor.current == nil)
        }
        CommandGroup(after: .pasteboard) {
            Button("Find") { model?.find() }
                .keyboardShortcut("f").disabled(model?.editor.canFind != true || model?.editor.current == nil)
        }
    }
}
