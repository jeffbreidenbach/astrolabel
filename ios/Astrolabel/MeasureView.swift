import SwiftUI
import UIKit

/// Deviation → color, as `astrolabel decode --measure`'s HTML plot: hue by
/// direction (screen up is up), from gray at zero to full color at `full`
/// cells; the color comes in as the square of the size, so small deviations
/// stay near gray and large ones stand out. 0xAARRGGBB, opaque.
func deviationColor(_ dx: Double, _ dy: Double, full: Double) -> UInt32 {
    let r = min(hypot(dx, dy) / full, 1)
    let m = r * r
    let h = (atan2(-dy, dx) / (2 * .pi) + 1).truncatingRemainder(dividingBy: 1)
    func f(_ n: Double) -> UInt32 {
        let k = (n + h * 6).truncatingRemainder(dividingBy: 6)
        let v = 255 * (1 - max(0, min(k, 4 - k, 1)))
        return UInt32((110 + (v - 110) * m).rounded())
    }
    return 0xFF00_0000 | f(5) << 16 | f(3) << 8 | f(1)
}

/// A measured photo: the photo, darkened, and over it each cell a small
/// square at its place, colored by its deviation. Drag, pinch and twist as in
/// the chart; a double-tap fits. Hue stays by direction on screen, so the
/// color wheel holds when the view is turned.
struct MeasureView: UIViewRepresentable {
    @ObservedObject var model: Model

    func makeUIView(context: Context) -> MeasureCanvas { MeasureCanvas(model) }
    func updateUIView(_ v: MeasureCanvas, context: Context) { v.show(model.photo, full: model.measureFull) }
}

final class MeasureCanvas: UIView, UIGestureRecognizerDelegate {
    private let model: Model
    /// The photo and the plot, moved together by `user`.
    private let content = CALayer()
    private let picture = CALayer()
    private let dim = CALayer()
    private let plot = CALayer()
    private var user = CGAffineTransform.identity
    private var userTurn = 0.0
    /// How far the picture shows turned, as taken, degrees clockwise.
    private var photoTurn = 0.0
    private var photo: CGImage?
    private var shape = FrameShape(w: 1, h: 1, rotation: 0)
    private var cellPx = 1.0
    /// Per cell, in the upright frame: x, y, dx, dy.
    private var cells: [Double] = []
    private var full = 1.0
    private var twist: Twist?
    private let queue = DispatchQueue(label: "plot", qos: .userInteractive)
    private var plotSeq = 0
    private var plotBusy = false
    /// The plot's longest side, pixels.
    private let plotSide = 3000.0

    init(_ model: Model) {
        self.model = model
        super.init(frame: .zero)
        backgroundColor = .black
        clipsToBounds = true
        layer.addSublayer(content)
        content.addSublayer(picture)
        dim.backgroundColor = UIColor(white: 0, alpha: 0.75).cgColor
        content.addSublayer(dim)
        plot.magnificationFilter = .nearest
        content.addSublayer(plot)
        let twist = Twist(self)
        twist.onTurn = { [weak self] d, at in
            guard let self else { return }
            self.move { $0.concatenating(Self.about(at, CGAffineTransform(rotationAngle: d * .pi / 180))) }
            self.userTurn += d
            self.model.viewTurn = self.photoTurn + self.userTurn
            self.draw()
        }
        let double = UITapGestureRecognizer(target: self, action: #selector(fit))
        double.numberOfTapsRequired = 2
        for g in [UIPanGestureRecognizer(target: self, action: #selector(pan)), UIPinchGestureRecognizer(target: self, action: #selector(pinch)), twist.recognizer, double] {
            g.delegate = self
            addGestureRecognizer(g)
        }
        self.twist = twist
        isAccessibilityElement = true
        accessibilityLabel = "Measured photo"
    }

    required init?(coder: NSCoder) { fatalError() }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith o: UIGestureRecognizer) -> Bool { true }

    private static func about(_ p: CGPoint, _ t: CGAffineTransform) -> CGAffineTransform {
        CGAffineTransform(translationX: -p.x, y: -p.y).concatenating(t).concatenating(CGAffineTransform(translationX: p.x, y: p.y))
    }

    func show(_ m: MeasuredPhoto?, full: Double) {
        guard let m else { return }
        if m.image === photo {
            if full != self.full { self.full = full; draw() }
            return
        }
        self.full = full
        (photo, shape, cellPx) = (m.image, m.shape, m.result.cellPx)
        let c = m.result.cells
        cells = [Double](unsafeUninitializedCapacity: c.count) { out, n in
            for k in stride(from: 0, to: c.count, by: 4) {
                let p = m.shape.toDisplay(CGPoint(x: c[k], y: c[k + 1]))
                let d = m.shape.turn(c[k + 2], c[k + 3])
                (out[k], out[k + 1], out[k + 2], out[k + 3]) = (p.x, p.y, d.0, d.1)
            }
            n = c.count
        }
        let a = m.shape.turn(cos(m.result.angle), sin(m.result.angle))
        photoTurn = atan2(a.1, a.0) * 180 / .pi - TileStore.turn
        user = .identity
        userTurn = 0
        DispatchQueue.main.async { self.model.viewTurn = self.photoTurn }
        noAnimation {
            picture.contents = m.image
            plot.contents = nil
        }
        setNeedsLayout()
        draw()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        place()
    }

    private func place() {
        guard bounds.width > 0 else { return }
        let f = shape.fit(in: bounds.size)
        let r = CGRect(x: f.dx, y: f.dy, width: f.scale * Double(shape.displayW), height: f.scale * Double(shape.displayH))
        noAnimation {
            content.setAffineTransform(.identity)
            content.anchorPoint = .zero
            content.frame = bounds
            dim.frame = r
            plot.frame = r
            // The photo is in sensor orientation: turned about its center.
            picture.setAffineTransform(.identity)
            picture.bounds = CGRect(x: 0, y: 0, width: f.scale * Double(shape.w), height: f.scale * Double(shape.h))
            picture.position = CGPoint(x: r.midX, y: r.midY)
            picture.setAffineTransform(CGAffineTransform(rotationAngle: Double(shape.rotation) * .pi / 180))
            content.setAffineTransform(user)
        }
    }

    private func move(_ f: (CGAffineTransform) -> CGAffineTransform) {
        user = f(user)
        noAnimation { content.setAffineTransform(user) }
    }

    /// Redraws the plot off the main thread; only the newest one asked for is shown.
    private func draw() {
        plotSeq += 1
        guard !plotBusy, !cells.isEmpty else { return }
        plotBusy = true
        let (seq, cells, full, turn) = (plotSeq, cells, full, userTurn * .pi / 180)
        let k = plotSide / Double(max(shape.displayW, shape.displayH))
        let (w, h) = (Int((Double(shape.displayW) * k).rounded()), Int((Double(shape.displayH) * k).rounded()))
        let side = max(cellPx * 0.55 * k, 1.5)
        queue.async {
            var px = [UInt32](repeating: 0, count: w * h)
            let (ct, st) = (cos(turn), sin(turn))
            for i in stride(from: 0, to: cells.count, by: 4) {
                let (dx, dy) = (cells[i + 2], cells[i + 3])
                let color = deviationColor(ct * dx - st * dy, st * dx + ct * dy, full: full)
                let x0 = max(Int((cells[i] * k - side / 2).rounded()), 0), x1 = min(Int((cells[i] * k + side / 2).rounded()), w)
                let y0 = max(Int((cells[i + 1] * k - side / 2).rounded()), 0), y1 = min(Int((cells[i + 1] * k + side / 2).rounded()), h)
                guard x0 < x1, y0 < y1 else { continue }
                for y in y0..<y1 { for x in x0..<x1 { px[y * w + x] = color } }
            }
            let img = TileStore.image(argb: px, width: w, height: h)
            DispatchQueue.main.async {
                self.plotBusy = false
                noAnimation { self.plot.contents = img }
                if seq != self.plotSeq { self.draw() }
            }
        }
    }

    @objc private func pan(_ g: UIPanGestureRecognizer) {
        let d = g.translation(in: self)
        g.setTranslation(.zero, in: self)
        move { $0.concatenating(CGAffineTransform(translationX: d.x, y: d.y)) }
    }

    @objc private func pinch(_ g: UIPinchGestureRecognizer) {
        // Within 1/4× to 80× of the fitted view.
        let now = hypot(user.a, user.b)
        let k = min(max(now * g.scale, 0.25), 80) / now
        g.scale = 1
        move { $0.concatenating(Self.about(g.location(in: self), CGAffineTransform(scaleX: k, y: k))) }
    }

    @objc private func fit() {
        move { _ in .identity }
        userTurn = 0
        model.viewTurn = photoTurn
        draw()
    }
}

/// The color scale's stops: 2× apart, from a thousandth of a cell (a flat
/// scan) to 32 cells (a curved sheet strays far from one flat lattice).
enum ScaleStops {
    static let range = -10.0...5.0
    static func stop(_ v: Double) -> Double { min(max(log2(v).rounded(), range.lowerBound), range.upperBound) }
    static func nearest(_ v: Double) -> Double { v > 0 ? exp2(stop(v)) : exp2(range.lowerBound) }
    static func label(_ v: Double) -> String { String(format: v < 1 ? "%.2g cell" : v == 1 ? "%.0f cell" : "%.0f cells", v) }
}

/// The measured photo's color key: a wheel (direction and size) and the
/// deviation at full color, on a slider with stops.
struct ColorKey: View {
    @ObservedObject var model: Model

    private static let wheel: CGImage? = {
        let n = 168
        let px = (0..<n * n).map { k -> UInt32 in
            let dx = (Double(k % n) + 0.5) / Double(n / 2) - 1, dy = (Double(k / n) + 0.5) / Double(n / 2) - 1
            return hypot(dx, dy) > 1 ? 0 : deviationColor(dx, dy, full: 1)
        }
        return TileStore.image(argb: px, width: n, height: n)
    }()

    var body: some View {
        HStack(spacing: 14) {
            if let w = Self.wheel {
                Image(decorative: w, scale: 3).resizable().frame(width: 56, height: 56)
            }
            VStack(spacing: 2) {
                Text(ScaleStops.label(model.measureFull)).font(.subheadline.bold().monospacedDigit())
                Slider(value: Binding(get: { log2(model.measureFull) }, set: { model.setMeasureFull(exp2($0)) }),
                       in: ScaleStops.range, step: 1) { Text("Color scale") }
                    .tint(.white)
                    .accessibilityValue(ScaleStops.label(model.measureFull))
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(.black.opacity(0.72), in: RoundedRectangle(cornerRadius: 16))
        .sensoryFeedback(.selection, trigger: model.measureFull)
    }
}
