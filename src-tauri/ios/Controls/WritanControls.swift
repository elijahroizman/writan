// Writan's controls for Control Centre, the Lock Screen and the Action button (iOS 18):
// Scan opens Writan on its camera. scripts/ios-project.py builds this folder as a widget
// extension inside the app. Its action, OpenScan (ios/Shared), opens writan://scan, which the
// app turns into the camera (src-tauri/src/lib.rs passes it to the page; App.tsx opens it).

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
