import AVFoundation
import UIKit

/// One camera frame's facts besides its pixels.
struct FrameFacts {
    /// When it was taken, seconds.
    let time: Double
    let zoom: Double
    /// Focal length, frame pixels.
    let focalPx: Double
    let exposureS: Double
    let iso: Double
    let lens: Double
}

/// The back camera: preview, frames to decode, and photos to measure.
/// Frames and photos are in sensor orientation; `rotation` makes them upright
/// (the app is portrait only).
final class Camera: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, AVCapturePhotoCaptureDelegate {
    static let rotation = 90
    /// Decoding takes a few ms, so it keeps up; shorter steps between frames
    /// make the chart easier to follow.
    private static let fps = 60.0
    /// Past this, digital zoom only magnifies.
    private static let maxZoom = 10.0

    let session = AVCaptureSession()
    /// On the frame queue, one at a time; late frames are dropped.
    var onFrame: (CVPixelBuffer, FrameFacts) -> Void = { _, _ in }
    /// Main thread: tap focus finished.
    var onFocused: () -> Void = {}

    private let queue = DispatchQueue(label: "camera.session")
    private let frameQueue = DispatchQueue(label: "camera.frames", qos: .userInitiated)
    private let video = AVCaptureVideoDataOutput()
    private let photo = AVCapturePhotoOutput()
    private var device: AVCaptureDevice?
    private var configured = false
    private var photoDone: ((CGImage?) -> Void)?
    private var focusWatch: NSKeyValueObservation?
    private var described = false

    /// Starts the camera, asking for permission first; `denied` runs on the
    /// main thread if there is no camera to use.
    func start(denied: @escaping (String) -> Void) {
        AVCaptureDevice.requestAccess(for: .video) { ok in
            guard ok else { return DispatchQueue.main.async { denied("Allow the camera in Settings.") } }
            self.queue.async {
                if !self.configured { self.configured = self.configure() }
                guard self.configured else { return DispatchQueue.main.async { denied("This device has no camera to use.") } }
                if !self.session.isRunning { self.session.startRunning() }
                self.focus(at: CGPoint(x: 0.5, y: 0.5), watch: false)
            }
        }
    }

    func stop() {
        queue.async { if self.session.isRunning { self.session.stopRunning() } }
    }

    private func configure() -> Bool {
        guard let dev = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back),
              let input = try? AVCaptureDeviceInput(device: dev) else { return false }
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        // The format is chosen below, not by a preset; plain sRGB, as the
        // decoder's color math expects.
        session.sessionPreset = .inputPriority
        session.automaticallyConfiguresCaptureDeviceForWideColor = false
        guard session.canAddInput(input) else { return false }
        session.addInput(input)
        video.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange]
        video.alwaysDiscardsLateVideoFrames = true
        video.setSampleBufferDelegate(self, queue: frameQueue)
        guard session.canAddOutput(video), session.canAddOutput(photo) else { return false }
        session.addOutput(video)
        session.addOutput(photo)
        // Sensor orientation: rotating frames would cost time and gain nothing.
        if let c = video.connection(with: .video) {
            if c.isVideoRotationAngleSupported(0) { c.videoRotationAngle = 0 }
            if c.isVideoStabilizationSupported { c.preferredVideoStabilizationMode = .off }
        }
        guard let format = Self.pickFormat(dev), (try? dev.lockForConfiguration()) != nil else { return false }
        dev.activeFormat = format
        if format.supportedColorSpaces.contains(.sRGB) { dev.activeColorSpace = .sRGB }
        dev.isSubjectAreaChangeMonitoringEnabled = false
        let fps = min(Self.fps, format.videoSupportedFrameRateRanges.map(\.maxFrameRate).max() ?? 30)
        dev.activeVideoMinFrameDuration = CMTime(value: 1, timescale: CMTimeScale(fps))
        dev.activeVideoMaxFrameDuration = CMTime(value: 1, timescale: CMTimeScale(fps))
        dev.unlockForConfiguration()
        // About 12 MP: as many pixels as the measuring needs, in reasonable time.
        if let d = format.supportedMaxPhotoDimensions.filter({ Int($0.width) * Int($0.height) <= 13_000_000 })
            .max(by: { Int($0.width) * Int($0.height) < Int($1.width) * Int($1.height) }) ?? format.supportedMaxPhotoDimensions.first {
            photo.maxPhotoDimensions = d
        }
        photo.maxPhotoQualityPrioritization = .quality
        device = dev
        Telemetry.line("""
            camera \(dev.localizedName) format \(format.formatDescription.dimensions.width)x\(format.formatDescription.dimensions.height) \
            fps \(fps) fov \(format.videoFieldOfView) minfocus \(dev.minimumFocusDistance) mm crop zooms \(format.secondaryNativeResolutionZoomFactors) \
            photo \(photo.maxPhotoDimensions.width)x\(photo.maxPhotoDimensions.height) \
            of \(format.supportedMaxPhotoDimensions.map { "\($0.width)x\($0.height)" })
            """)
        return true
    }

    /// The whole sensor's 4:3 at 1920 px wide or the least above, 8-bit full
    /// range, at `fps` if any can; of those, the one with the largest photos.
    private static func pickFormat(_ dev: AVCaptureDevice) -> AVCaptureDevice.Format? {
        let all = dev.formats.filter { f in
            let d = f.formatDescription.dimensions
            return f.formatDescription.mediaSubType.rawValue == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
                && abs(Double(d.width) / Double(d.height) - 4.0 / 3) < 0.01 && d.width >= 1920
        }
        let fast = all.filter { $0.videoSupportedFrameRateRanges.contains { $0.maxFrameRate >= fps } }
        let ok = fast.isEmpty ? all : fast
        guard let w = ok.map({ $0.formatDescription.dimensions.width }).min() else { return nil }
        func photoPx(_ f: AVCaptureDevice.Format) -> Int { f.supportedMaxPhotoDimensions.map { Int($0.width) * Int($0.height) }.max() ?? 0 }
        return ok.filter { $0.formatDescription.dimensions.width == w }
            .max { (photoPx($0), Double($0.videoFieldOfView)) < (photoPx($1), Double($1.videoFieldOfView)) }
    }

    /// Main thread: the zoom now, for a pinch to start from.
    var zoom: Double { device.map { Double($0.videoZoomFactor) } ?? 1 }

    func setZoom(_ z: Double) {
        queue.async {
            guard let d = self.device, (try? d.lockForConfiguration()) != nil else { return }
            d.videoZoomFactor = min(max(z, Double(d.minAvailableVideoZoomFactor)), min(Self.maxZoom, Double(d.maxAvailableVideoZoomFactor)))
            d.unlockForConfiguration()
        }
    }

    /// Focuses and exposes at `p` (0…1 of the sensor frame), and keeps doing so there.
    func focus(at p: CGPoint) { queue.async { self.focus(at: p, watch: true) } }

    private func focus(at p: CGPoint, watch: Bool) {
        guard let d = device, (try? d.lockForConfiguration()) != nil else { return }
        if d.isFocusPointOfInterestSupported { d.focusPointOfInterest = p }
        if d.isFocusModeSupported(.continuousAutoFocus) { d.focusMode = .continuousAutoFocus }
        if d.isExposurePointOfInterestSupported { d.exposurePointOfInterest = p }
        if d.isExposureModeSupported(.continuousAutoExposure) { d.exposureMode = .continuousAutoExposure }
        d.unlockForConfiguration()
        guard watch else { return }
        // Done when the lens stops moving.
        focusWatch = d.observe(\.isAdjustingFocus, options: [.new]) { [weak self] _, c in
            guard c.newValue == false else { return }
            DispatchQueue.main.async { self?.onFocused() }
        }
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sample: CMSampleBuffer, from connection: AVCaptureConnection) {
        guard let pb = CMSampleBufferGetImageBuffer(sample), let d = device else { return }
        let zoom = Double(d.videoZoomFactor)
        let w = Double(CVPixelBufferGetWidth(pb))
        // Zoom crops the sensor, which lengthens the effective focal length.
        let f = w / 2 / tan(Double(d.activeFormat.videoFieldOfView) * .pi / 360) * zoom
        if !described {
            described = true
            // Which YCbCr matrix the frames use: the decoder assumes BT.601's.
            let m = CVBufferCopyAttachment(pb, kCVImageBufferYCbCrMatrixKey, nil) as? String ?? "?"
            Telemetry.line("frame \(CVPixelBufferGetWidth(pb))x\(CVPixelBufferGetHeight(pb)) matrix \(m) angle \(connection.videoRotationAngle)")
        }
        onFrame(pb, FrameFacts(time: CMSampleBufferGetPresentationTimeStamp(sample).seconds, zoom: zoom, focalPx: f, exposureS: d.exposureDuration.seconds, iso: Double(d.iso), lens: Double(d.lensPosition)))
    }

    /// Takes a photo; `done` gets it in sensor orientation, or nil, on some queue.
    func takePhoto(_ done: @escaping (CGImage?) -> Void) {
        queue.async {
            guard self.session.isRunning, self.photoDone == nil else { return done(nil) }
            self.photoDone = done
            let s = AVCapturePhotoSettings(format: [AVVideoCodecKey: AVVideoCodecType.jpeg])
            s.maxPhotoDimensions = self.photo.maxPhotoDimensions
            s.photoQualityPrioritization = .quality
            s.flashMode = .off
            self.photo.capturePhoto(with: s, delegate: self)
        }
    }

    func photoOutput(_ output: AVCapturePhotoOutput, didFinishProcessingPhoto photo: AVCapturePhoto, error: Error?) {
        let image = error == nil ? photo.cgImageRepresentation() : nil
        if let error { Telemetry.line("photo failed: \(error)") }
        queue.async {
            let done = self.photoDone
            self.photoDone = nil
            DispatchQueue.global(qos: .userInitiated).async { done?(image) }
        }
    }
}
