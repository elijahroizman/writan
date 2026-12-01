import SwiftUI

struct RootView: View {
    @ObservedObject var model: AppModel

    var body: some View {
        ZStack {
            if let document = model.document {
                DocumentScreen(link: document, onScanAnother: model.scanAnother)
                    .transition(.move(edge: .trailing))
            } else {
                ScannerScreen(model: model)
                    .transition(.move(edge: .leading))
            }
        }
        .animation(.easeInOut(duration: 0.22), value: model.document)
    }
}

private struct ScannerScreen: View {
    @ObservedObject var model: AppModel
    @State private var manualLink = ""
    @State private var cameraStatus: CameraScanStatus = .starting
    @FocusState private var manualFocused: Bool

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            CameraScannerView(onCode: model.handleScannedText) { status in
                cameraStatus = status
            }
            .ignoresSafeArea()

            LinearGradient(
                colors: [Color.black.opacity(0.72), Color.black.opacity(0.08), Color.black.opacity(0.82)],
                startPoint: .top,
                endPoint: .bottom
            )
            .ignoresSafeArea()
            .allowsHitTesting(false)

            VStack(spacing: 0) {
                header
                Spacer()
                scanFrame
                Spacer()
                manualCard
                    .padding(.bottom, 10)
            }
            .padding(.horizontal, 22)
        }
    }

    private var header: some View {
        VStack(spacing: 12) {
            Image("Logo")
                .resizable()
                .scaledToFit()
                .frame(width: 54, height: 54)
                .clipShape(RoundedRectangle(cornerRadius: 13, style: .continuous))
                .shadow(radius: 8, y: 4)
                .padding(.top, 22)
            Text("Open a document here")
                .font(.title2.weight(.semibold))
                .foregroundStyle(.white)
            Text("Point the camera at the iPhone code in Writan’s Share panel on your computer.")
                .font(.subheadline)
                .foregroundStyle(.white.opacity(0.78))
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var scanFrame: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 28, style: .continuous)
                .stroke(Color.white.opacity(0.86), lineWidth: 3)
                .frame(width: 238, height: 238)
                .shadow(color: .black.opacity(0.25), radius: 8)

            if cameraStatus != .scanning {
                RoundedRectangle(cornerRadius: 28, style: .continuous)
                    .fill(Color.black.opacity(0.52))
                    .frame(width: 238, height: 238)
                VStack(spacing: 10) {
                    Image(systemName: cameraStatus == .denied ? "lock.fill" : "camera.fill")
                        .font(.system(size: 30, weight: .medium))
                        .foregroundStyle(.white.opacity(0.9))
                    Text(statusText)
                        .font(.footnote)
                        .foregroundStyle(.white.opacity(0.84))
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, 24)
                }
            }
        }
    }

    private var statusText: String {
        switch cameraStatus {
        case .starting:
            return "Starting the camera…"
        case .scanning:
            return ""
        case .denied:
            return "Camera access is off. Turn it on in Settings, or paste a link below."
        case .unavailable(let message):
            return message
        }
    }

    private var manualCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("No camera? Paste the shared link.")
                .font(.footnote.weight(.medium))
                .foregroundStyle(.white.opacity(0.72))
            HStack(spacing: 10) {
                Image(systemName: "link")
                    .foregroundStyle(.white.opacity(0.58))
                TextField("https://…writan.pages.dev/#123456", text: $manualLink)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                    .submitLabel(.continue)
                    .focused($manualFocused)
                    .onSubmit(openManual)
                    .foregroundStyle(.white)
                    .font(.callout)
                if !manualLink.isEmpty {
                    Button {
                        manualLink = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .foregroundStyle(.white.opacity(0.52))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Clear link")
                }
            }
            .padding(.horizontal, 13)
            .frame(height: 46)
            .background(Color.white.opacity(0.13), in: RoundedRectangle(cornerRadius: 13, style: .continuous))

            if let scanError = model.scanError {
                Label(scanError, systemImage: "exclamationmark.triangle.fill")
                    .font(.footnote)
                    .foregroundStyle(Color(red: 1.0, green: 0.72, blue: 0.42))
            }

            Button(action: openManual) {
                Text("Open shared document")
                    .font(.headline)
                    .frame(maxWidth: .infinity)
                    .frame(height: 46)
            }
            .buttonStyle(.borderedProminent)
            .tint(Color(red: 0.31, green: 0.55, blue: 1.0))
            .disabled(manualLink.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .padding(15)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
    }

    private func openManual() {
        manualFocused = false
        model.handleScannedText(manualLink)
    }
}

private struct DocumentScreen: View {
    let link: SharedDocumentLink
    let onScanAnother: () -> Void
    @State private var confirmScan = false

    var body: some View {
        DocumentWebView(url: link.webURL)
            .background(Color(.systemBackground))
            .ignoresSafeArea(edges: .bottom)
            .safeAreaInset(edge: .top) {
                HStack(spacing: 12) {
                    Button {
                        confirmScan = true
                    } label: {
                        Label("Scan", systemImage: "qrcode.viewfinder")
                            .font(.subheadline.weight(.semibold))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)

                    Spacer()

                    VStack(alignment: .trailing, spacing: 1) {
                        Text("Shared document")
                            .font(.subheadline.weight(.semibold))
                        Text("Code \(formattedCode)")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(.bar)
            }
            .alert("Scan another document?", isPresented: $confirmScan) {
                Button("Cancel", role: .cancel) {}
                Button("Scan", role: .destructive, action: onScanAnother)
            } message: {
                Text("Changes that have not reached the computer sharing this document can be lost.")
            }
    }

    private var formattedCode: String {
        "\(link.code.prefix(3)) \(link.code.suffix(3))"
    }
}
