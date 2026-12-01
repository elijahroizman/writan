import Foundation
import SwiftUI

@MainActor
final class AppModel: ObservableObject {
    @Published var document: SharedDocumentLink?
    @Published var scanError: String?

    func handleScannedText(_ text: String) {
        if let link = SharedDocumentLink.parse(text) {
            scanError = nil
            document = link
        } else {
            scanError = "That isn’t a Writan shared-document code."
        }
    }

    func open(_ url: URL) {
        handleScannedText(url.absoluteString)
    }

    func scanAnother() {
        document = nil
        scanError = nil
    }
}
