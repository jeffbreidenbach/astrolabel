import AVFoundation
import CoreImage
import UIKit

/// The status line's content.
struct HudState: Equatable {
    enum Kind { case locked, searching, plain, message }
    var kind = Kind.searching
    var title = "Searching"
    var body = "Point at a chart"
    /// Confidence, 1 to 5 bars; 0 for none.
    var bars = 0
    var note = "v\(AppInfo.version)"
}

/// A measured photo, in sensor orientation.
struct MeasuredPhoto {
    let shape: FrameShape
    let image: CGImage
    let result: Measured
}

/// What the camera's overlays draw, given on the main thread after every frame.
struct LiveView {
    var shape: FrameShape?
    /// The lock shown: the last one, for a moment after it is lost.
    var lock: Fix?
    /// Whether `lock` is this frame's own.
    var live = false
    /// Chart motion (cells a second) under the frame's center.
    var velocity = (x: 0.0, y: 0.0)
}

/// The app: decodes frames, paints the chart, reads payloads and measures photos.
final class Model: ObservableObject {
    /// The camera, or a viewer of what it made (the camera is off in both).
    enum Screen { case fix, chart, photo }

    @Published private(set) var screen = Screen.fix
    @Published private(set) var hud = HudState()
    @Published private(set) var payload: Payload?
    /// The payload chip shows while the chart is in view, and a little after.
    @Published private(set) var showPayload = false
    @Published private(set) var chartEmpty = true
    @Published private(set) var undoPending = false
    @Published private(set) var measuring = false
    @Published private(set) var photo: MeasuredPhoto?
    /// The chart over the camera image; off at every launch.
    @Published var overlay = false
    /// Deviation (cells) at full color: 2 × RMS of each photo, until the slider sets it.
    @Published private(set) var measureFull = 1.0
    @Published var toast: String?
    /// How far the shown picture is turned, degrees: the camera tile's hand follows it.
    @Published var viewTurn = 0.0

    let camera = Camera()
    /// Main thread: the camera view's overlays and the thumbnail listen here.
    var onLive: (LiveView) -> Void = { _ in }
    /// Main thread: the chart changed.
    var onTiles: [ObjectIdentifier: () -> Void] = [:]
    /// The chart cell last under the crosshair while locked, and whether it still is.
    private(set) var mark: (x: Double, y: Double, live: Bool)?

    /*
     * Adaptive decode region. The decoder reads a center square sized to hold
     * ~targetCells cells (from the last measured cell size), shrunk to outSide
     * px so it always sees ~8 px per cell and costs the same at any zoom.
     * Until something locks on, it cycles through searchCrops, which between
     * them cover ~3.5–57 frame px per cell.
     *
     * Only accepted fixes set the cell size. A rejected frame's lattice can be
     * moiré, so its size is only a guess, tried for guessFrames frames. After
     * a lock is lost the last good size is kept for holdSize, then tried on
     * every other search frame for a while.
     */
    private let targetCells = 35.0
    private let holdSize = 0.7
    private let rememberSize = 5.0
    private let guessFrames = 2
    private let outSide = 280
    private let searchCrops = [176, 440, 1080]
    /// Farthest the chart is painted from a fix (cells): beyond, the homography drifts.
    private let paintCells = 100.0

    // Frame queue only.
    private var goodCellPx: Double?
    private var lastGood = 0.0
    private var guessCellPx: Double?
    private var guessLeft = 0
    private var searchIdx = 0
    private var altFrame = false
    /// The last accepted fix, when its frame was taken, and the chart's motion
    /// since the one before (cells a second). In time, not frames, so it
    /// holds at any frame rate and over dropped frames.
    private var track: Fix?
    private var trackAt = 0.0
    private var trackVel = (x: 0.0, y: 0.0)
    /// Tracking gives up this long after the last accepted fix.
    private let trackHold = 0.1

    // Shared between queues.
    private struct Shared {
        /// Frames are decoded: Fix View is on and no photo is being taken.
        var fixing = true
        var resetTrack = false
        var painting = false
        /// A clear can still be undone, until the next paint lands.
        var undoArmed = false
        var paintMs = 0.0
        var captureLeft = 0
        var captureNext = 0.0
    }
    private let lock = NSLock()
    private var shared = Shared()
    private func with<T>(_ f: (inout Shared) -> T) -> T { lock.withLock { f(&shared) } }

    private let paintQueue = DispatchQueue(label: "paint", qos: .userInitiated)
    private let payloadQueue = DispatchQueue(label: "payload", qos: .utility)
    private let measureQueue = DispatchQueue(label: "measure", qos: .userInitiated)

    // Main thread only.
    private let holdLock = 0.6
    private let searchTextPeriod = 1.0
    private var lastLock: Fix?
    private var lastLockAt = 0.0
    private var lastSearchTextAt = 0.0
    private var hudHoldUntil = 0.0
    private var msAvg = 0.0
    /// The status line's numbers change at most this often: 60 a second
    /// can't be read, and would lay the screen out as often.
    private let hudPeriod = 0.1
    private var lastHudAt = 0.0
    private var (mainWorst, mainFrames, mainLogged) = (0.0, 0, 0.0)
    private let payloadPeriod = 0.7
    private let payloadHold = 4.0
    private var payloadBusy = false
    private var lastPayloadAsk = 0.0
    /// Counts clears and undos, so a payload asked for before one is dropped.
    private var clears = 0
    /// Counts photos dropped, so a late one is not shown.
    private var measureSeq = 0
    /// The slider has set `measureFull`; photos keep it from then on.
    private var measureFullSet = false
    private var active = false

    init() {
        camera.onFrame = { [weak self] in self?.frame($0, $1) }
        if Telemetry.enabled { Decoder.recordCells(to: Telemetry.dir.appendingPathComponent("cells.bin")) }
    }

    private static func now() -> Double { CACurrentMediaTime() }

    // MARK: Screens

    /// The app came to the front or left it.
    func setActive(_ on: Bool) {
        active = on
        runCamera()
    }

    private func runCamera() {
        if active && screen == .fix {
            camera.start { [weak self] why in
                self?.hud = HudState(kind: .message, title: "No camera", body: why, note: "")
            }
        } else {
            camera.stop()
        }
    }

    func show(_ to: Screen) {
        let from = screen
        screen = to
        if to != .fix && measuring {
            // Left while a photo was being taken: drop it.
            measureSeq += 1
            measuring = false
        }
        if to != .photo { photo = nil }
        if to != .fix {
            showPayload = false
            lastLock = nil
            if let m = mark { mark = (m.x, m.y, false) }
        }
        with { $0.fixing = to == .fix; $0.resetTrack = true }
        viewTurn = 0
        if to == .fix && from != .fix {
            hud = HudState()
            onLive(LiveView())
        }
        if (to == .fix) != (from == .fix) { runCamera() }
    }

    // MARK: Frames

    /// The frame queue: decodes one frame, and hands an accepted fix to the painter.
    private func frame(_ pb: CVPixelBuffer, _ facts: FrameFacts) {
        let go = with { s -> Bool in
            if s.resetTrack { s.resetTrack = false; track = nil; trackVel = (0, 0) }
            return s.fixing
        }
        guard go else { return }
        let t0 = Self.now()
        let shape = FrameShape(w: CVPixelBufferGetWidth(pb), h: CVPixelBufferGetHeight(pb), rotation: Camera.rotation)
        // ~targetCells cells, in 16 px steps so the region doesn't breathe.
        func cropFor(_ px: Double) -> Int { Int((targetCells * px / 16).rounded()) * 16 }
        let sinceGood = t0 - lastGood
        altFrame.toggle()
        var fromCycle = false
        var crop: Int
        if let g = goodCellPx, sinceGood < holdSize {
            crop = cropFor(g)
        } else if let g = guessCellPx, guessLeft > 0 {
            guessLeft -= 1
            crop = cropFor(g)
        } else if let g = goodCellPx, sinceGood < rememberSize, altFrame {
            crop = cropFor(g)
        } else {
            fromCycle = true
            crop = searchCrops[searchIdx % searchCrops.count]
            searchIdx += 1
        }
        crop = min(max(crop, 64), min(shape.w, shape.h))
        let prior = track.map { predict($0, at: facts.time) }
        let (code, fix) = Decoder.decode(pb, crop: crop, outSide: outSide, focalPx: facts.focalPx, prior: prior)
        // Only accepted fixes paint: rejected ones are nearly all garbage.
        if let fix, fix.accepted, fix.cellPx > 0 { paint(pb, fix) }
        updateTrack(fix, at: facts.time)
        if let fix, (2...200).contains(fix.cellPx) {
            if fix.accepted {
                goodCellPx = sinceGood < holdSize ? goodCellPx.map { 0.5 * $0 + 0.5 * fix.cellPx } ?? fix.cellPx : fix.cellPx
                lastGood = t0
                guessCellPx = nil
                guessLeft = 0
            } else if fromCycle {
                // An unconfirmed lattice from a search crop: worth a couple of frames.
                guessCellPx = fix.cellPx
                guessLeft = guessFrames
            }
        }
        let ms = (Self.now() - t0) * 1000
        capture(pb)
        Telemetry.line(String(
            format: "code %d crop %d prior %d cellpx %.2f conf %.2f acc %d trk %d tilt %.0f x %.1f y %.1f ms %.1f bgpaint %.1f exp %.6f iso %.0f zoom %.2f lens %.3f",
            code, crop, prior == nil ? 0 : 1, fix?.cellPx ?? 0, fix?.confidence ?? 0, fix?.accepted == true ? 1 : 0, fix?.tracked == true ? 1 : 0,
            fix?.tiltDeg ?? -1, fix?.x ?? 0, fix?.y ?? 0, ms, with { $0.paintMs }, facts.exposureS, facts.iso, facts.zoom, facts.lens))
        let vel = track == nil ? (x: 0.0, y: 0.0) : trackVel
        let sent = Self.now()
        DispatchQueue.main.async {
            self.shown(fix, ms: ms, shape: shape, velocity: vel)
            self.timeMain(sent)
        }
    }

    /// Homography a frame taken at `time` should show: the last fix moved by the velocity.
    private func predict(_ t: Fix, at time: Double) -> Mat3 {
        t.moved(trackVel, for: time - trackAt)
    }

    private func updateTrack(_ fix: Fix?, at time: Double) {
        if let fix, fix.accepted {
            if let t = track, time > trackAt { trackVel = ((fix.x - t.x) / (time - trackAt), (fix.y - t.y) / (time - trackAt)) }
            track = fix
            trackAt = time
        } else if track != nil, time - trackAt >= trackHold {
            track = nil
            trackVel = (0, 0)
        }
    }

    /// Paints the frame on the paint queue; skipped if it is still busy with an earlier one.
    private func paint(_ pb: CVPixelBuffer, _ fix: Fix) {
        guard with({ s -> Bool in
            if s.painting { return false }
            s.painting = true
            return true
        }) else { return }
        paintQueue.async { [self] in
            let t0 = Self.now()
            let (n, o) = Decoder.paint(pb, fix: fix, rMax: paintCells)
            // A paint landed: a clear can no longer be undone.
            let ended = with { s -> Bool in
                defer { if n > 0 { s.undoArmed = false } }
                return n > 0 && s.undoArmed
            }
            Telemetry.line(String(format: "paint fix %.1f,%.1f cellpx %.2f conf %.2f blocks %.0f seed %.2f,%.2f wrote %.1f,%.1f..%.1f,%.1f px %d",
                                  fix.x, fix.y, fix.cellPx, fix.confidence, o[0], o[1], o[2], o[3], o[4], o[5], o[6], n))
            // Images of changed tiles are made here, not on the main thread.
            if n > 0 { TileStore.shared.refresh() }
            with { $0.painting = false; $0.paintMs = (Self.now() - t0) * 1000 }
            DispatchQueue.main.async {
                if ended { self.undoPending = false }
                if n > 0 { self.tilesChanged() }
            }
        }
    }

    private func tilesChanged() {
        let empty = TileStore.shared.snapshot.tiles.isEmpty
        if empty != chartEmpty { chartEmpty = empty }
        onTiles.values.forEach { $0() }
    }

    /// Logs, once a second, how long frames waited for the main thread and
    /// it took to show them (the worst of that second), and the phone's heat.
    private func timeMain(_ sent: Double) {
        guard Telemetry.enabled else { return }
        let now = Self.now()
        mainWorst = max(mainWorst, now - sent)
        mainFrames += 1
        guard now - mainLogged >= 1 else { return }
        Telemetry.line(String(format: "main worst %.1f ms frames %d heat %d", mainWorst * 1000, mainFrames, ProcessInfo.processInfo.thermalState.rawValue))
        (mainWorst, mainFrames, mainLogged) = (0, 0, now)
    }

    // MARK: Status (main thread)

    private func shown(_ fix: Fix?, ms: Double, shape: FrameShape, velocity: (x: Double, y: Double)) {
        guard screen == .fix, !measuring else { return }
        let now = Self.now()
        msAvg = msAvg == 0 ? ms : 0.9 * msAvg + 0.1 * ms
        let live = fix?.accepted == true
        if live {
            lastLock = fix
            lastLockAt = now
        }
        // A lock is held briefly, so one missed frame doesn't make everything
        // flicker. The crosshair and the chart's mark show every miss.
        let held = now - lastLockAt <= holdLock ? lastLock : nil
        if live, let held { mark = (held.x, held.y, true) } else if let m = mark, m.live { mark = (m.x, m.y, false) }
        onLive(LiveView(shape: shape, lock: held, live: live, velocity: velocity))
        askPayload(now, locked: held != nil)
        let note = String(format: "%.0f ms · v%@", msAvg, AppInfo.version)
        if let held {
            if now >= hudHoldUntil, hud.kind != .locked || now - lastHudAt >= hudPeriod {
                lastHudAt = now
                let bars = [2.0, 3, 5, 8].filter { held.confidence >= $0 }.count + 1
                hud = HudState(kind: .locked, title: "Locked", body: String(format: "(%.1f, %.1f)", held.x, held.y), bars: bars, note: note)
            }
            lastSearchTextAt = 0
        } else if now - lastSearchTextAt >= searchTextPeriod, now >= hudHoldUntil {
            lastSearchTextAt = now
            hud = HudState(body: "Cannot see chart", note: note)
        }
    }

    // MARK: Payload

    /// While locked, asks the decoder for the payload every so often (it
    /// gathers evidence from every accepted frame).
    private func askPayload(_ now: Double, locked: Bool) {
        if locked, !payloadBusy, now - lastPayloadAsk >= payloadPeriod {
            payloadBusy = true
            lastPayloadAsk = now
            let asked = clears
            payloadQueue.async {
                let found = Decoder.payload()
                Telemetry.line(String(format: "payload %@ ms %.1f", found == nil ? "-" : "read", (Self.now() - now) * 1000))
                DispatchQueue.main.async {
                    self.payloadBusy = false
                    // A clear or undo since: this answer is about the chart before it.
                    if asked == self.clears, self.payload != found { self.payload = found }
                }
            }
        }
        let show = payload != nil && now - lastLockAt <= payloadHold
        if show != showPayload { showPayload = show }
    }

    // MARK: Clear

    /// Clears the chart and the payload; until the next paint lands, a second tap undoes it.
    func clearOrUndo() {
        clears += 1
        if undoPending {
            undoPending = false
            // Paints run on this queue too, so this undo is exactly the
            // clear's, unless a paint landed first.
            paintQueue.async { [self] in
                let go = with { s -> Bool in defer { s.undoArmed = false }; return s.undoArmed }
                if go { _ = Decoder.undoClear() }
                TileStore.shared.refresh()
                DispatchQueue.main.async(execute: tilesChanged)
            }
        } else {
            undoPending = true
            payload = nil
            showPayload = false
            mark = nil
            paintQueue.async { [self] in
                Decoder.clear()
                with { $0.undoArmed = true }
                TileStore.shared.refresh()
                DispatchQueue.main.async(execute: tilesChanged)
            }
        }
    }

    // MARK: Measure

    /// Takes a photo and measures it: its cells, and each one's deviation
    /// from the projective lattice that best fits them all.
    func takePhoto() {
        guard !measuring, screen == .fix else { return }
        measuring = true
        with { $0.fixing = false }
        hud = HudState(kind: .plain, title: "", body: "Measuring…", note: "")
        let (seq, t0) = (measureSeq, Self.now())
        camera.takePhoto { [weak self] image in
            guard let self else { return }
            guard let image, let luma = Self.luma(image) else { return self.photoFailed(seq, "Photo failed") }
            let shot = Self.now()
            self.measureQueue.async {
                let r = Decoder.measure(luma: luma, width: image.width, height: image.height)
                Telemetry.line(String(format: "measure photo %dx%d shot %.0f ms cells %d cellpx %.2f rms %.4f cell %.4f px ms %.1f",
                                      image.width, image.height, (shot - t0) * 1000, r?.count ?? 0, r?.cellPx ?? 0, r?.rms ?? 0, r?.rmsPx ?? 0,
                                      (Self.now() - shot) * 1000))
                if r == nil { Self.keepFailed(image) }
                guard let r else { return self.photoFailed(seq, "No fix in this photo") }
                let shape = FrameShape(w: image.width, h: image.height, rotation: Camera.rotation)
                DispatchQueue.main.async {
                    guard seq == self.measureSeq, self.screen == .fix else { return }
                    self.measuring = false
                    if !self.measureFullSet { self.measureFull = ScaleStops.nearest(2 * r.rms) }
                    self.show(.photo)
                    self.photo = MeasuredPhoto(shape: shape, image: image, result: r)
                    self.hud = HudState(kind: .plain, title: "", body: "\(r.count.formatted()) cells · RMS \(short(r.rms)) cell · \(short(r.rmsPx)) px", note: "")
                }
            }
        }
    }

    private func photoFailed(_ seq: Int, _ why: String) {
        DispatchQueue.main.async {
            guard seq == self.measureSeq, self.measuring else { return }
            self.measuring = false
            self.with { $0.fixing = true; $0.resetTrack = true }
            self.hud = HudState(kind: .message, title: why, body: "", note: "")
            self.hudHoldUntil = Self.now() + 2.5
        }
    }

    func setMeasureFull(_ v: Double) {
        measureFull = v
        measureFullSet = true
    }

    /// The image's luma (BT.601), full range, one byte a pixel.
    private static func luma(_ image: CGImage) -> [UInt8]? {
        let (w, h) = (image.width, image.height)
        let space = CGColorSpace(name: CGColorSpace.sRGB)!
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 4 * w, space: space,
                                  bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
        ctx.interpolationQuality = .none
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        guard let p = ctx.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        return [UInt8](unsafeUninitializedCapacity: w * h) { out, n in
            for i in 0..<w * h {
                out[i] = UInt8((299 * Int(p[4 * i]) + 587 * Int(p[4 * i + 1]) + 114 * Int(p[4 * i + 2]) + 500) / 1000)
            }
            n = w * h
        }
    }

    // MARK: Diagnostics (debug builds)

    /// Saves a photo that did not measure as Documents/failed/*.jpg.
    private static func keepFailed(_ image: CGImage) {
        guard Telemetry.enabled else { return }
        let dir = Telemetry.dir.appendingPathComponent("failed")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let name = "photo-\(Int(Date().timeIntervalSince1970 * 1000)).jpg"
        try? UIImage(cgImage: image).jpegData(compressionQuality: 0.95)?.write(to: dir.appendingPathComponent(name))
    }

    /// Saves the next 20 camera frames, five a second, as Documents/frames/*.jpg.
    func captureFrames() {
        guard Telemetry.enabled else { return }
        with { $0.captureLeft = 20; $0.captureNext = 0 }
        toast = "Saving 20 frames…"
    }

    private static let images = CIContext()

    private func capture(_ pb: CVPixelBuffer) {
        let now = Self.now()
        let left = with { s -> Int? in
            guard s.captureLeft > 0, now >= s.captureNext else { return nil }
            s.captureLeft -= 1
            s.captureNext = now + 0.2
            return s.captureLeft
        }
        guard Telemetry.enabled, let left else { return }
        let dir = Telemetry.dir.appendingPathComponent("frames")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let opts = [kCGImageDestinationLossyCompressionQuality as CIImageRepresentationOption: 0.97]
        try? Self.images.writeJPEGRepresentation(of: CIImage(cvPixelBuffer: pb), to: dir.appendingPathComponent("frame-\(Int(now * 1000)).jpg"),
                                                 colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!, options: opts)
        if left == 0 { DispatchQueue.main.async { self.toast = "Saved 20 frames" } }
    }
}

/// Three significant digits.
func short(_ v: Double) -> String { String(format: "%.3g", v) }
