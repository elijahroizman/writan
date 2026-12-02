// The Scan action, built into both the app and the Controls extension (scripts/ios-project.py).
// A control that opens its app has its action run in the app's own process, so the app has to
// contain it too; there it opens writan://scan, which the app turns into the camera.

import AppIntents
import Foundation

@available(iOS 18.0, *)
struct OpenScan: AppIntent {
  static let title: LocalizedStringResource = "Scan with Writan"
  static let description = IntentDescription("Opens Writan's camera.")
  static let openAppWhenRun = true

  func perform() async throws -> some IntentResult & OpensIntent {
    .result(opensIntent: OpenURLIntent(URL(string: "writan://scan")!))
  }
}
