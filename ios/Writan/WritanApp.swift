import SwiftUI

@main
struct WritanApp: App {
    @StateObject private var model = AppModel()

    var body: some Scene {
        WindowGroup {
            RootView(model: model)
                .onOpenURL { url in
                    model.open(url)
                }
        }
    }
}
