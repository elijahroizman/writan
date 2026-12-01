import XCTest
@testable import Writan

final class SharedDocumentLinkTests: XCTestCase {
    func testParsesDesktopQRCodeLink() {
        let payload = "writan://open-shared-document?link=https%3A%2F%2Fv1-0-1-n202611300930.writan.pages.dev%2F%23482913"
        let link = SharedDocumentLink.parse(payload)
        XCTAssertEqual(link?.webURL.absoluteString, "https://v1-0-1-n202611300930.writan.pages.dev/#482913")
        XCTAssertEqual(link?.code, "482913")
    }

    func testParsesBrowserLinkDirectly() {
        let link = SharedDocumentLink.parse(" https://writan.pages.dev/#123456 \n")
        XCTAssertEqual(link?.webURL.absoluteString, "https://writan.pages.dev/#123456")
        XCTAssertEqual(link?.code, "123456")
    }

    func testTypedCodeUsesStableWebBuild() {
        let link = SharedDocumentLink.parse("482 913".replacingOccurrences(of: " ", with: ""))
        XCTAssertEqual(link?.webURL.absoluteString, "https://writan.pages.dev/#482913")
    }

    func testRejectsAnotherSite() {
        XCTAssertNil(SharedDocumentLink.parse("https://example.com/#482913"))
    }

    func testRejectsWritanLinkWithoutACode() {
        XCTAssertNil(SharedDocumentLink.parse("https://writan.pages.dev/"))
        XCTAssertNil(SharedDocumentLink.parse("https://writan.pages.dev/#abcdef"))
    }

    func testRejectsCustomSchemeToAnotherSite() {
        let payload = "writan://open-shared-document?link=https%3A%2F%2Fexample.com%2F%23482913"
        XCTAssertNil(SharedDocumentLink.parse(payload))
    }

    func testDebugBuildsAcceptLocalhost() {
        let link = SharedDocumentLink.parse("http://localhost:4311/?load=1#482913")
        XCTAssertEqual(link?.code, "482913")
    }
}
