import AVFoundation
import SwiftUI
import UIKit

enum CameraScanStatus: Equatable {
    case starting
    case scanning
    case denied
    case unavailable(String)
}

struct CameraScannerView: UIViewRepresentable {
    let onCode: (String) -> Void
    let onStatus: (CameraScanStatus) -> Void

    func makeUIView(context: Context) -> ScannerPreviewView {
        let view = ScannerPreviewView()
        view.onCode = onCode
        view.onStatus = onStatus
        view.start()
        return view
    }

    func updateUIView(_ view: ScannerPreviewView, context: Context) {
        view.onCode = onCode
        view.onStatus = onStatus
    }

    static func dismantleUIView(_ view: ScannerPreviewView, coordinator: ()) {
        view.stop()
    }
}

final class ScannerPreviewView: UIView, AVCaptureMetadataOutputObjectsDelegate {
    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }

    var onCode: ((String) -> Void)?
    var onStatus: ((CameraScanStatus) -> Void)?

    private var previewLayer: AVCaptureVideoPreviewLayer {
        layer as! AVCaptureVideoPreviewLayer
    }

    private let session = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "writan.camera.session")
    private var configured = false
    private var lastReportedText: String?
    private var lastReportedAt = Date.distantPast

    override init(frame: CGRect) {
        super.init(frame: frame)
        previewLayer.session = session
        previewLayer.videoGravity = .resizeAspectFill
        backgroundColor = .black
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        previewLayer.session = session
        previewLayer.videoGravity = .resizeAspectFill
        backgroundColor = .black
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if let connection = previewLayer.connection, connection.isVideoRotationAngleSupported(90) {
            connection.videoRotationAngle = 90
        }
    }

    func start() {
        report(.starting)
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized:
            configureAndRun()
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                guard let self else { return }
                if granted {
                    self.configureAndRun()
                } else {
                    self.report(.denied)
                }
            }
        case .denied, .restricted:
            report(.denied)
        @unknown default:
            report(.unavailable("This version of iOS doesn’t report camera access in a way Writan understands."))
        }
    }

    func stop() {
        sessionQueue.async { [session] in
            if session.isRunning { session.stopRunning() }
        }
    }

    private func configureAndRun() {
        sessionQueue.async { [weak self] in
            guard let self else { return }
            if !self.configured {
                guard let camera = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back) else {
                    self.report(.unavailable("The simulator doesn’t have a camera. Paste a shared link below, or try it on a real iPhone."))
                    return
                }
                do {
                    let input = try AVCaptureDeviceInput(device: camera)
                    let output = AVCaptureMetadataOutput()
                    self.session.beginConfiguration()
                    self.session.sessionPreset = .high
                    guard self.session.canAddInput(input), self.session.canAddOutput(output) else {
                        self.session.commitConfiguration()
                        self.report(.unavailable("Writan couldn’t use this camera."))
                        return
                    }
                    self.session.addInput(input)
                    self.session.addOutput(output)
                    output.setMetadataObjectsDelegate(self, queue: self.sessionQueue)
                    output.metadataObjectTypes = [.qr]
                    self.session.commitConfiguration()
                    self.configured = true
                } catch {
                    self.report(.unavailable("Writan couldn’t use this camera."))
                    return
                }
            }
            if !self.session.isRunning {
                self.session.startRunning()
            }
            self.report(.scanning)
        }
    }

    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput metadataObjects: [AVMetadataObject], from connection: AVCaptureConnection) {
        guard let object = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
              object.type == .qr,
              let text = object.stringValue,
              !text.isEmpty else { return }
        // Keep scanning after a code that isn't Writan's. A valid code replaces this view; an
        // invalid one only shows its error, and stopping the camera here would strand that scan.
        let now = Date()
        if text == lastReportedText && now.timeIntervalSince(lastReportedAt) < 2 { return }
        lastReportedText = text
        lastReportedAt = now
        DispatchQueue.main.async { [weak self] in
            self?.onCode?(text)
        }
    }

    private func report(_ status: CameraScanStatus) {
        DispatchQueue.main.async { [weak self] in
            self?.onStatus?(status)
        }
    }
}
