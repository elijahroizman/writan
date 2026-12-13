import AVFoundation
import SwiftUI
import ImageIO

func photoPreview(_ bytes: Data) -> UIImage? {
    guard let source = CGImageSourceCreateWithData(bytes as CFData, nil),
          let preview = CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: 2560
          ] as CFDictionary) else { return nil }
    return UIImage(cgImage: preview)
}

private final class CaptureSession: NSObject, ObservableObject, AVCapturePhotoCaptureDelegate, AVCaptureMetadataOutputObjectsDelegate {
    let session = AVCaptureSession()
    private let output = AVCapturePhotoOutput()
    private let queue = DispatchQueue(label: "com.eliroizman.writan.camera")
    @Published var ready = false
    @Published var error = ""
    @Published var photo: UIImage?
    var original: Data?
    @Published var code = ""
    private var visible = false
    private var lastCode = Date.distantPast

    func start(detect: Bool) {
        visible = true
        photo = nil
        original = nil
        code = ""
        error = ""
        AVCaptureDevice.requestAccess(for: .video) { granted in
            DispatchQueue.main.async {
                guard self.visible else { return }
                guard granted else { self.error = "Allow camera access in Settings to take a photo."; return }
                self.queue.async {
                    do {
                        if self.session.inputs.isEmpty { try self.configure(detect: detect) }
                        self.session.startRunning()
                        DispatchQueue.main.async { self.ready = self.session.isRunning }
                    } catch { DispatchQueue.main.async { self.error = "Camera unavailable on this device." } }
                }
            }
        }
    }

    private func configure(detect: Bool) throws {
        guard let camera = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back) else {
            throw CocoaError(.featureUnsupported)
        }
        let input = try AVCaptureDeviceInput(device: camera)
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        session.sessionPreset = .photo
        guard session.canAddInput(input), session.canAddOutput(output) else { throw CocoaError(.featureUnsupported) }
        session.addInput(input)
        session.addOutput(output)
        if detect {
            let scanner = AVCaptureMetadataOutput()
            guard session.canAddOutput(scanner) else { return }
            session.addOutput(scanner)
            scanner.setMetadataObjectsDelegate(self, queue: .main)
            if scanner.availableMetadataObjectTypes.contains(.qr) { scanner.metadataObjectTypes = [.qr] }
        }
    }

    func stop() {
        visible = false
        ready = false
        queue.async { self.session.stopRunning() }
    }
    func capture() {
        guard ready else { return }
        ready = false
        queue.async { self.output.capturePhoto(with: AVCapturePhotoSettings(format: [AVVideoCodecKey: AVVideoCodecType.jpeg]), delegate: self) }
    }
    func photoOutput(_ output: AVCapturePhotoOutput, didFinishProcessingPhoto photo: AVCapturePhoto, error: Error?) {
        let bytes = photo.fileDataRepresentation()
        let image = bytes.flatMap(photoPreview)
        DispatchQueue.main.async {
            guard self.visible else { return }
            guard let image else { self.error = "Couldn’t take the photo. Try again."; self.ready = true; return }
            self.original = bytes
            self.photo = image
            self.stop()
        }
    }
    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) {
        guard ready, let match = objects.compactMap({ ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue })
            .first(where: { $0.range(of: "^WRT1:[0-9]{6}$", options: .regularExpression) != nil }) else { return }
        lastCode = Date()
        guard code.isEmpty else { return }
        code = String(match.suffix(6))
        clearCode()
    }
    private func clearCode() {
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { [weak self] in
            guard let self, !self.code.isEmpty else { return }
            if Date().timeIntervalSince(self.lastCode) > 1.3 { self.code = "" }
            else { self.clearCode() }
        }
    }
}

private final class Viewfinder: UIView {
    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }
}

private struct Preview: UIViewRepresentable {
    let session: AVCaptureSession
    func makeUIView(context: Context) -> Viewfinder {
        let view = Viewfinder()
        let layer = view.layer as! AVCaptureVideoPreviewLayer
        layer.videoGravity = .resizeAspectFill
        layer.session = session
        return view
    }
    func updateUIView(_ uiView: Viewfinder, context: Context) {}
}

struct CameraScreen: View {
    @ObservedObject var model: Workspace
    var insert: ((Data) -> Void)?
    @Environment(\.dismiss) private var dismiss
    @StateObject private var camera = CaptureSession()
    @State private var busy = false
    @State private var share: ShareFile?

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            if let photo = camera.photo {
                Image(uiImage: photo).resizable().scaledToFit().padding(.vertical, 72)
            } else {
                Preview(session: camera.session).ignoresSafeArea()
            }
            if !camera.error.isEmpty {
                VStack(spacing: 16) {
                    Image(systemName: "camera").font(.largeTitle)
                    Text(camera.error).multilineTextAlignment(.center)
                    if AVCaptureDevice.authorizationStatus(for: .video) == .denied {
                        Button("Open Settings") { UIApplication.shared.open(URL(string: UIApplication.openSettingsURLString)!) }
                    }
                }.padding(28)
            }
            VStack {
                HStack {
                    Button { dismiss() } label: { Image(systemName: "xmark").roundSymbol() }.accessibilityLabel("Close camera")
                    Spacer()
                }
                Spacer()
                if let photo = camera.photo {
                    if busy { ProgressView() }
                    HStack(spacing: 14) {
                        Button { camera.start(detect: model.detect) } label: {
                            Image(systemName: "arrow.counterclockwise").frame(width: 46, height: 46).capsuleSurface()
                        }.accessibilityLabel("Retake")
                        if insert == nil {
                            Button { usePhoto(photo, action: "pdf") } label: {
                                Text("PDF").font(.subheadline.bold()).frame(width: 46, height: 46).capsuleSurface()
                            }.accessibilityLabel("Save as PDF")
                            Button { usePhoto(photo, action: "share") } label: {
                                Image(systemName: "square.and.arrow.up").frame(width: 46, height: 46).capsuleSurface()
                            }.accessibilityLabel("Share photo")
                        }
                        Button { usePhoto(photo, action: "open") } label: {
                            Text(insert == nil ? "Open photo" : "Insert photo").font(.headline)
                                .padding(.horizontal, 18).frame(minHeight: 46).capsuleSurface(model.accent)
                        }
                    }.disabled(busy)
                } else if !camera.code.isEmpty && insert == nil {
                    Button {
                        model.scannedCode = camera.code
                        dismiss()
                    } label: {
                        Label("Continue on iPhone", systemImage: "arrow.right").padding().capsuleSurface(model.accent)
                    }
                } else if camera.error.isEmpty {
                    Button { camera.capture() } label: {
                        Circle().fill(.white).frame(width: 60, height: 60).padding(5)
                            .overlay(Circle().stroke(.white, lineWidth: 3))
                    }.disabled(!camera.ready).accessibilityLabel("Take photo")
                }
            }.padding(16)
        }.foregroundStyle(.white).preferredColorScheme(.dark)
            .onAppear { camera.start(detect: model.detect && insert == nil) }.onDisappear { camera.stop() }
            .sheet(item: $share) { file in
                file.presentationDetents([.large]).presentationDragIndicator(.visible).interactiveDismissDisabled(false)
            }
    }

    private func usePhoto(_ image: UIImage, action: String) {
        let original = camera.original
        busy = true
        Task {
            defer { busy = false }
            do {
                let data = try await Task.detached(priority: .userInitiated) {
                    if action == "pdf" {
                        let width: CGFloat = 612
                        let rect = CGRect(x: 0, y: 0, width: width, height: width * image.size.height / image.size.width)
                        return UIGraphicsPDFRenderer(bounds: rect).pdfData { ctx in ctx.beginPage(); image.draw(in: rect) }
                    }
                    guard let jpeg = original else { throw CocoaError(.fileWriteUnknown) }
                    return jpeg
                }.value
                if let insert { dismiss(); insert(data); return }
                let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
                let file = folder.appendingPathComponent(action == "pdf" ? "Scan.pdf" : "Photo.jpg")
                try await Task.detached {
                    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                    try data.write(to: file)
                }.value
                if action == "share" { share = ShareFile(url: file); return }
                model.importFiles([file], temporary: true)
                dismiss()
            } catch { camera.error = error.localizedDescription }
        }
    }
}

struct ShareFile: UIViewControllerRepresentable, Identifiable {
    var id: URL { url }
    let url: URL
    func makeUIViewController(context: Context) -> UIActivityViewController { activity() }
    func activity() -> UIActivityViewController {
        let controller = UIActivityViewController(activityItems: [url], applicationActivities: nil)
        controller.completionWithItemsHandler = { _,_,_,_ in try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        return controller
    }
    func updateUIViewController(_ controller: UIActivityViewController, context: Context) {}
}
