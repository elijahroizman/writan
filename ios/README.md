# Writan for iPhone

The first iPhone shell is built for camera handoff: a document shared from desktop Writan can open on the phone as the same live document.

## How it works

1. Share a document in desktop Writan over the internet.
2. The Share panel shows an iPhone QR code. That code is a `writan://` deep link carrying the same versioned `writan.pages.dev` link Writan gives browser guests.
3. iOS's camera can open the deep link in this app, and the app's own scanner recognizes it too.
4. The app opens the versioned web build in a `WKWebView`. The web build joins the host through Writan's existing encrypted iroh sharing path, so the phone receives and edits the real shared document. The camera image is never used to reconstruct text.

The web view is intentional: the shared-document web shell already contains Writan's editors and document engine, and using the versioned link keeps the phone's engine compatible with the desktop host.

## Build and test

Open `Writan.xcodeproj` in Xcode and run the **Writan** scheme on an iPhone simulator or device. The generated project is committed; edit `project.yml` and regenerate it with [XcodeGen](https://github.com/yonsm/XcodeGen) when adding files or changing target settings:

```sh
brew install xcodegen
cd ios
xcodegen generate --spec project.yml
```

Command-line tests:

```sh
scripts/ios-test.sh
```

Debug builds also accept `http://localhost` shared links, which lets the simulator join the local web build used by `tests/stress/ui/web-p2p.mjs`. Release builds only accept `writan.pages.dev` links.

## Signing and system-camera handoff

The committed project uses `com.eliroizman.writan` and automatic signing with no team set. Simulator builds need no team; running on a device requires choosing a development team in Xcode.

The QR code uses the custom `writan://` scheme, so scanning it with the iOS Camera app can offer "Open in Writan" once the app is installed. Universal Links (`applinks:writan.pages.dev`) would avoid the custom-scheme prompt, but they require a real Apple team ID in both the app's entitlements and the `apple-app-site-association` file served by `writan.pages.dev`; that release setup is not part of this prototype.
