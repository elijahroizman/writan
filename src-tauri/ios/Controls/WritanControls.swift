// Writan's controls for Control Centre, the Lock Screen and the Action button (iOS 18):
// Scan opens Writan on its camera. scripts/ios-project.py builds this folder as a widget
// extension inside the app. The control opens writan://scan, which the app turns into the
// camera (src-tauri/src/lib.rs passes it to the page; App.tsx opens the camera).

import AppIntents
import SwiftUI
import WidgetKit

@main
struct WritanControls: WidgetBundle {
  var body: some Widget {
    ScanControl()
  }
}

struct ScanControl: ControlWidget {
  var body: some ControlWidgetConfiguration {
    StaticControlConfiguration(kind: "com.eliroizman.writan.scan") {
      ControlWidgetButton(action: OpenScan()) {
        Label("Scan", systemImage: "camera.viewfinder")
      }
    }
    .displayName("Writan Scan")
    .description("Open Writan's camera.")
  }
}

struct OpenScan: AppIntent {
  static let title: LocalizedStringResource = "Scan with Writan"
  static let description = IntentDescription("Opens Writan's camera.")
  static let openAppWhenRun = true

  func perform() async throws -> some IntentResult & OpensIntent {
    .result(opensIntent: OpenURLIntent(URL(string: "writan://scan")!))
  }
}
