import AVFoundation
import SwiftUI
import UIKit

/// The live camera: the whole 4:3 frame, as a photo takes it, with the chart
/// overlay, the crosshair and the focus ring. Pinch zooms, a tap focuses.
struct CameraView: UIViewRepresentable {
    @ObservedObject var model: Model

    func makeUIView(context: Context) -> CameraBox { CameraBox(model) }
    func updateUIView(_ v: CameraBox, context: Context) { v.overlayWanted = model.overlay }
}

final class CameraBox: UIView {
    private let model: Model
    private let preview: AVCaptureVideoPreviewLayer
    private let tiles = CALayer()
    private let shadow = CAShapeLayer()
    private let line = CAShapeLayer()
    private let ring = CAShapeLayer()
    private let ringEdge = CAShapeLayer()
    private var live = LiveView()
    private var pinchFrom = 1.0
    var overlayWanted = false { didSet { if overlayWanted != oldValue { drawTiles() } } }

    /// The overlay's opacity while the phone is steady, and as faded now.
    private let opacity = 0.7
    private var shown = 0.0
    /// How far the preview runs ahead of the fix drawn, seconds: a guess, to tune on the phone.
    private static let lead = 1.0 / 30
    private var tileLayers: [TileStore.Key: CALayer] = [:]

    init(_ model: Model) {
        self.model = model
        preview = AVCaptureVideoPreviewLayer(session: model.camera.session)
        super.init(frame: .zero)
        backgroundColor = .black
        clipsToBounds = true
        preview.videoGravity = .resizeAspect
        tiles.allowsGroupOpacity = false
        for l in [preview, tiles, shadow, line, ringEdge, ring] as [CALayer] { layer.addSublayer(l) }
        for (l, w, c) in [(shadow, 6.0, UIColor.black), (line, 3.0, Palette.amber), (ringEdge, 4.5, UIColor.black.withAlphaComponent(0.5)), (ring, 2.5, UIColor.white)] {
            l.fillColor = nil
            l.strokeColor = c.cgColor
            l.lineWidth = w
            l.lineCap = .round
            l.lineJoin = .round
        }
        ring.opacity = 0
        ringEdge.opacity = 0
        addGestureRecognizer(UIPinchGestureRecognizer(target: self, action: #selector(pinch)))
        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tap)))
        model.onLive = { [weak self] in self?.update($0) }
        model.camera.onFocused = { [weak self] in self?.endRing(after: 1) }
        isAccessibilityElement = true
        accessibilityLabel = "Camera"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        noAnimation {
            for l in [preview, tiles, shadow, line, ringEdge, ring] as [CALayer] { l.frame = bounds }
            if let c = preview.connection, c.isVideoRotationAngleSupported(90) { c.videoRotationAngle = 90 }
        }
        update(live)
    }

    private func update(_ v: LiveView) {
        live = v
        noAnimation {
            drawCross()
            // Full opacity below 30 cells a second of motion, gone by 120 (it would trail).
            let speed = hypot(v.velocity.x, v.velocity.y)
            let target = v.lock == nil || !overlayWanted ? 0 : opacity * (1 - min(max((speed - 30) / 90, 0), 1))
            shown += 0.3 * (target - shown)
            drawTiles()
        }
    }

    /// Searching: an amber plus. Locked: a green cross along the chart's
    /// axes, which turns and skews with the chart, with an arrowhead toward its
    /// up; amber on frames that miss.
    private func drawCross() {
        let path = CGMutablePath()
        if let f = live.lock, let s = live.shape {
            let fit = s.fit(in: bounds.size)
            func view(_ x: Double, _ y: Double) -> CGPoint {
                let p = s.toDisplay(f.toFrame(x, y))
                return CGPoint(x: p.x * fit.scale + fit.dx, y: p.y * fit.scale + fit.dy)
            }
            let (o, ex, ey) = (view(f.x, f.y), view(f.x + 1, f.y), view(f.x, f.y + 1))
            let arm = 22 / max(hypot(ex.x - o.x, ex.y - o.y), hypot(ey.x - o.x, ey.y - o.y), 1e-3)
            for e in [ex, ey] {
                let (vx, vy) = ((e.x - o.x) * arm, (e.y - o.y) * arm)
                path.move(to: CGPoint(x: o.x - vx, y: o.y - vy))
                path.addLine(to: CGPoint(x: o.x + vx, y: o.y + vy))
            }
            let (vx, vy) = ((ey.x - o.x) * arm, (ey.y - o.y) * arm)
            let tip = CGPoint(x: o.x - vx, y: o.y - vy)
            let len = max(hypot(vx, vy), 1e-3)
            let (ux, uy) = (vx / len, vy / len)
            for side in [-1.0, 1.0] {
                path.move(to: tip)
                path.addLine(to: CGPoint(x: tip.x + 6 * (ux * 0.8 - side * uy * 0.6), y: tip.y + 6 * (uy * 0.8 + side * ux * 0.6)))
            }
            line.strokeColor = (live.live ? Palette.green : Palette.amber).cgColor
        } else {
            let c = CGPoint(x: bounds.midX, y: bounds.midY)
            path.move(to: CGPoint(x: c.x - 14, y: c.y)); path.addLine(to: CGPoint(x: c.x + 14, y: c.y))
            path.move(to: CGPoint(x: c.x, y: c.y - 14)); path.addLine(to: CGPoint(x: c.x, y: c.y + 14))
            line.strokeColor = Palette.amber.cgColor
        }
        shadow.path = path
        line.path = path
    }

    /// The chart over the camera image: each tile through the fix's
    /// homography, so painted pieces sit on the real ones they came from.
    private func drawTiles() {
        guard shown >= 0.02, overlayWanted, let f = live.lock, let s = live.shape else {
            tiles.isHidden = true
            return
        }
        tiles.isHidden = false
        let fit = s.fit(in: bounds.size)
        // The preview runs a little ahead of decoding.
        let ahead = f.moved(live.velocity, for: Self.lead)
        let toView = mul(mul([fit.scale, 0, fit.dx, 0, fit.scale, fit.dy, 0, 0, 1], s.displayMatrix), ahead)
        let side = Double(TileStore.side)
        syncTiles(TileStore.shared.snapshot, into: tiles, layers: &tileLayers)
        for (k, l) in tileLayers {
            // Tile pixel → chart cell → view.
            let m = mul(toView, [1 / TileStore.ppc, 0, Double(k.x) * TileStore.cells - 0.5, 0, 1 / TileStore.ppc, Double(k.y) * TileStore.cells - 0.5, 0, 0, 1])
            // Skip tiles that reach behind the camera or far off screen.
            let ok = [(0.0, 0.0), (side, 0), (0, side), (side, side)].allSatisfy { u, v in
                let z = m[6] * u + m[7] * v + m[8]
                return z > 0 && abs((m[0] * u + m[1] * v + m[2]) / z) < 4 * bounds.width + 1000
                    && abs((m[3] * u + m[4] * v + m[5]) / z) < 4 * bounds.height + 1000
            }
            l.isHidden = !ok
            guard ok else { continue }
            l.opacity = Float(shown)
            l.transform = homography(m)
        }
    }

    /// A plane homography as a layer transform (for a layer anchored at its top left corner).
    private func homography(_ m: Mat3) -> CATransform3D {
        let w = m[8]
        var t = CATransform3DIdentity
        t.m11 = m[0] / w; t.m21 = m[1] / w; t.m41 = m[2] / w
        t.m12 = m[3] / w; t.m22 = m[4] / w; t.m42 = m[5] / w
        t.m14 = m[6] / w; t.m24 = m[7] / w; t.m44 = 1
        return t
    }

    @objc private func pinch(_ g: UIPinchGestureRecognizer) {
        if g.state == .began { pinchFrom = model.camera.zoom }
        model.camera.setZoom(pinchFrom * g.scale)
    }

    @objc private func tap(_ g: UITapGestureRecognizer) {
        let p = g.location(in: self)
        model.camera.focus(at: preview.captureDevicePointConverted(fromLayerPoint: p))
        // Shrinks from 44 to 32 points while focusing. No success color: the
        // camera reports it is done even when the chart is too close for the lens.
        let (from, to) = (circle(p, 44), circle(p, 32))
        for (l, a) in [(ring, Float(1)), (ringEdge, 1)] {
            l.removeAllAnimations()
            noAnimation { l.path = to; l.opacity = a }
            let shrink = CABasicAnimation(keyPath: "path")
            shrink.fromValue = from
            shrink.toValue = to
            shrink.duration = 0.3
            l.add(shrink, forKey: "shrink")
        }
        endRing(after: 6) // no answer: let it fade
    }

    private func circle(_ c: CGPoint, _ r: Double) -> CGPath {
        CGPath(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r), transform: nil)
    }

    private var ringEnd: DispatchWorkItem?
    private func endRing(after s: Double) {
        ringEnd?.cancel()
        let w = DispatchWorkItem { [weak self] in
            CATransaction.begin()
            CATransaction.setAnimationDuration(0.4)
            self?.ring.opacity = 0
            self?.ringEdge.opacity = 0
            CATransaction.commit()
        }
        ringEnd = w
        DispatchQueue.main.asyncAfter(deadline: .now() + s, execute: w)
    }
}

/// Changes layers at once, without the default animations.
func noAnimation(_ f: () -> Void) {
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    f()
    CATransaction.commit()
}

/// Makes `layers` (in `parent`) match the chart's tiles: one layer each,
/// anchored at its top left corner, `TileStore.side` points a side.
func syncTiles(_ snap: TileStore.Snapshot, into parent: CALayer, layers: inout [TileStore.Key: CALayer]) {
    var gone = Set(layers.keys)
    for t in snap.tiles {
        gone.remove(t.key)
        let l = layers[t.key] ?? {
            let l = CALayer()
            l.anchorPoint = .zero
            l.bounds = CGRect(x: 0, y: 0, width: TileStore.side, height: TileStore.side)
            l.minificationFilter = .trilinear
            l.actions = ["contents": NSNull(), "transform": NSNull(), "opacity": NSNull(), "hidden": NSNull(), "position": NSNull()]
            parent.addSublayer(l)
            layers[t.key] = l
            return l
        }()
        if (l.contents as AnyObject?) !== t.image { l.contents = t.image }
    }
    for k in gone { layers.removeValue(forKey: k)?.removeFromSuperlayer() }
}
