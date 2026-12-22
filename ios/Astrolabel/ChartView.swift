import SwiftUI
import UIKit

/// The painted chart: drag to pan, pinch to zoom, twist to turn; a
/// double-tap fits it all again.
struct ChartView: UIViewRepresentable {
    @ObservedObject var model: Model
    let insets: EdgeInsets

    func makeUIView(context: Context) -> ChartCanvas { ChartCanvas(model) }
    func updateUIView(_ v: ChartCanvas, context: Context) {
        v.free = UIEdgeInsets(top: insets.top, left: insets.leading, bottom: insets.bottom, right: insets.trailing)
    }
}

final class ChartCanvas: UIView, UIGestureRecognizerDelegate {
    private let model: Model
    /// Tiles in map pixels, placed on screen by one transform.
    private let map = CALayer()
    private let grid = GridView()
    private var layers: [TileStore.Key: CALayer] = [:]
    /// The screen's edges covered by controls: the chart fits between them.
    var free = UIEdgeInsets.zero { didSet { if free != oldValue { setNeedsLayout() } } }

    /// The view: chart cell at the free area's center, points per cell, and
    /// the user's turn in degrees. Nil center: fit when next laid out.
    private var center2: CGPoint?
    private var scale = 1.0
    private var userTurn = 0.0 { didSet { model.viewTurn = userTurn } }
    private var turn: Double { TileStore.turn + userTurn }

    init(_ model: Model) {
        self.model = model
        super.init(frame: .zero)
        backgroundColor = UIColor(red: 6 / 255, green: 9 / 255, blue: 22 / 255, alpha: 1)
        clipsToBounds = true
        map.anchorPoint = .zero
        layer.addSublayer(map)
        grid.isUserInteractionEnabled = false
        grid.backgroundColor = .clear
        addSubview(grid)
        let twist = Twist(self)
        let double = UITapGestureRecognizer(target: self, action: #selector(fit))
        double.numberOfTapsRequired = 2
        for g in [UIPanGestureRecognizer(target: self, action: #selector(pan)), UIPinchGestureRecognizer(target: self, action: #selector(pinch)), twist.recognizer, double] {
            g.delegate = self
            addGestureRecognizer(g)
        }
        self.twist = twist
        twist.onTurn = { [weak self] d, at in self?.rotate(d, at) }
        isAccessibilityElement = true
        accessibilityLabel = "Chart"
        accessibilityHint = "Double-tap to show all of it"
    }

    private var twist: Twist?
    required init?(coder: NSCoder) { fatalError() }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith o: UIGestureRecognizer) -> Bool { true }

    private var mid: CGPoint {
        CGPoint(x: (free.left + bounds.width - free.right) / 2, y: (free.top + bounds.height - free.bottom) / 2)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        grid.frame = bounds
        refresh()
    }

    /// The scale that fits the painted extent (at least 60 cells, plus a margin), as turned, into the free area.
    private func fitScale(_ b: (minX: Double, minY: Double, maxX: Double, maxY: Double)) -> Double {
        let (w, h) = TileStore.turnedSpan(max(b.maxX - b.minX + 12, 60), max(b.maxY - b.minY + 12, 60), turn)
        return max(min((bounds.width - free.left - free.right) / w, (bounds.height - free.top - free.bottom) / h), 0.01)
    }

    private func refresh() {
        let snap = TileStore.shared.snapshot
        guard let b = snap.bounds, bounds.width > 0 else {
            map.isHidden = true
            grid.isHidden = true
            return
        }
        map.isHidden = false
        grid.isHidden = false
        let fitted = fitScale(b)
        var c = center2 ?? CGPoint(x: (b.minX + b.maxX) / 2, y: (b.minY + b.maxY) / 2)
        if center2 == nil { scale = fitted }
        // Stay on the chart, and stop zooming out a little past the whole of it.
        c.x = min(max(c.x, b.minX), b.maxX)
        c.y = min(max(c.y, b.minY), b.maxY)
        scale = min(max(scale, 0.7 * fitted), 80)
        if center2 != nil { center2 = c }
        noAnimation {
            syncTiles(snap, into: map, layers: &layers)
            for (k, l) in layers {
                l.position = CGPoint(x: Double(Int(k.x) * TileStore.side), y: Double(Int(k.y) * TileStore.side))
                l.magnificationFilter = .linear
            }
            // Map pixel g sits at chart (g + 0.5) / PPC − 0.5, so a tile's left edge is at x·cells − 0.5.
            map.setAffineTransform(toScreen(c).scaledBy(x: 1 / TileStore.ppc, y: 1 / TileStore.ppc)
                .translatedBy(x: -0.5 * TileStore.ppc, y: -0.5 * TileStore.ppc))
        }
        grid.show(center: c, scale: scale, turn: turn, mid: mid, free: free, mark: model.mark.map { CGPoint(x: $0.x, y: $0.y) })
    }

    /// Chart cells → screen points.
    private func toScreen(_ c: CGPoint) -> CGAffineTransform {
        CGAffineTransform(translationX: mid.x, y: mid.y).rotated(by: turn * .pi / 180).scaledBy(x: scale, y: scale).translatedBy(x: -c.x, y: -c.y)
    }

    /// Changes the view with `f`, keeping the chart point under `p` in place.
    private func about(_ p: CGPoint, _ f: () -> Void) {
        guard let b = TileStore.shared.snapshot.bounds else { return }
        var c = center2 ?? CGPoint(x: (b.minX + b.maxX) / 2, y: (b.minY + b.maxY) / 2)
        let was = p.applying(toScreen(c).inverted())
        f()
        scale = min(max(scale, 0.7 * fitScale(b)), 80)
        let now = p.applying(toScreen(c).inverted())
        c.x += was.x - now.x
        c.y += was.y - now.y
        center2 = c
        refresh()
    }

    @objc private func pan(_ g: UIPanGestureRecognizer) {
        let d = g.translation(in: self)
        g.setTranslation(.zero, in: self)
        guard let b = TileStore.shared.snapshot.bounds else { return }
        let c = center2 ?? CGPoint(x: (b.minX + b.maxX) / 2, y: (b.minY + b.maxY) / 2)
        center2 = CGPoint(x: mid.x - d.x, y: mid.y - d.y).applying(toScreen(c).inverted())
        refresh()
    }

    @objc private func pinch(_ g: UIPinchGestureRecognizer) {
        let k = g.scale
        g.scale = 1
        about(g.location(in: self)) { scale *= k }
    }

    private func rotate(_ d: Double, _ at: CGPoint) {
        about(at) { userTurn = remainder(userTurn + d, 360) }
    }

    @objc private func fit() {
        center2 = nil
        userTurn = 0
        refresh()
    }
}

/// A two-finger twist. It starts only past 12 degrees, so a pinch doesn't
/// turn the view by accident; then the view follows the fingers.
final class Twist: NSObject {
    let recognizer = UIRotationGestureRecognizer()
    /// Degrees clockwise since the last call, and the point between the fingers.
    var onTurn: (Double, CGPoint) -> Void = { _, _ in }
    private weak var view: UIView?
    private var going = false

    init(_ view: UIView) {
        self.view = view
        super.init()
        recognizer.addTarget(self, action: #selector(turn))
    }

    @objc private func turn(_ g: UIRotationGestureRecognizer) {
        guard g.state == .changed, let view else {
            going = false
            return
        }
        let d = g.rotation * 180 / .pi
        if !going {
            if abs(d) < 12 { return }
            going = true
            g.rotation = 0
            return
        }
        g.rotation = 0
        onTurn(d, g.location(in: view))
    }
}

/// The chart's coordinate grid, with upright labels at the edges, and a ring
/// where the crosshair last was.
private final class GridView: UIView {
    private var c = CGPoint.zero
    private var scale = 1.0
    private var turn = 0.0
    private var mid = CGPoint.zero
    private var free = UIEdgeInsets.zero
    private var mark: CGPoint?

    func show(center: CGPoint, scale: Double, turn: Double, mid: CGPoint, free: UIEdgeInsets, mark: CGPoint?) {
        (c, self.scale, self.turn, self.mid, self.free, self.mark) = (center, scale, turn, mid, free, mark)
        setNeedsDisplay()
    }

    /// Every 10, 50, 100, 500… cells, whichever is at least 90 points apart.
    private var step: Double {
        let steps = [10.0, 50, 100, 500, 1000, 5000, 10000, 50000]
        return steps.first { $0 * scale >= 90 } ?? steps.last!
    }

    override func draw(_ rect: CGRect) {
        guard let ctx = UIGraphicsGetCurrentContext() else { return }
        let r = turn * .pi / 180
        let (co, si) = (cos(r), sin(r))
        func screen(_ x: Double, _ y: Double) -> CGPoint {
            let (dx, dy) = (scale * (x - c.x), scale * (y - c.y))
            return CGPoint(x: mid.x + co * dx - si * dy, y: mid.y + si * dx + co * dy)
        }
        let step = step
        let reach = hypot(max(mid.x, bounds.width - mid.x), max(mid.y, bounds.height - mid.y)) / scale
        func lines(_ center: Double) -> StrideThrough<Double> { stride(from: ((center - reach) / step).rounded(.up) * step, through: center + reach, by: step) }
        for x in lines(c.x) {
            ctx.move(to: screen(x, c.y - reach))
            ctx.addLine(to: screen(x, c.y + reach))
        }
        for y in lines(c.y) {
            ctx.move(to: screen(c.x - reach, y))
            ctx.addLine(to: screen(c.x + reach, y))
        }
        ctx.setStrokeColor(UIColor(red: 160 / 255, green: 190 / 255, blue: 1, alpha: 0.24).cgColor)
        ctx.setLineWidth(1)
        ctx.strokePath()
        if let m = mark {
            let p = screen(m.x, m.y)
            let ring = CGRect(x: p.x - 5, y: p.y - 5, width: 10, height: 10)
            for (w, col) in [(4.5, UIColor.black), (2.0, UIColor.white)] {
                ctx.setLineWidth(w)
                ctx.setStrokeColor(col.cgColor)
                ctx.strokeEllipse(in: ring)
            }
        }
        labels(lines, co, si)
    }

    /// Each family of lines is labeled on the edge it crosses more steeply:
    /// x lines on the top while the chart is nearer upright than sideways.
    private func labels(_ lines: (Double) -> StrideThrough<Double>, _ co: Double, _ si: Double) {
        let font: [NSAttributedString.Key: Any] = [
            .font: UIFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular),
            .foregroundColor: UIColor(red: 170 / 255, green: 195 / 255, blue: 1, alpha: 0.6),
        ]
        let (ty, lx) = (free.top + 2, free.left + 3)
        let upright = abs(co) >= abs(si)
        func label(_ v: Double, _ p: CGPoint) {
            guard p.x > free.left, p.x < bounds.width - free.right - 30, p.y >= ty, p.y < bounds.height - free.bottom - 12 else { return }
            ("\(Int(v))" as NSString).draw(at: p, withAttributes: font)
        }
        for (center, xLine) in [(c.x, true), (c.y, false)] {
            for g in lines(center) {
                let k = g - center
                if xLine == upright {
                    // Where it crosses the top edge: scale (s·ax + c·ay) = ty − mid.y.
                    let t = (ty - mid.y) / scale
                    let (ax, ay) = xLine ? (k, (t - si * k) / co) : ((t - co * k) / si, k)
                    label(g, CGPoint(x: mid.x + scale * (co * ax - si * ay) + 3, y: ty))
                } else {
                    // Where it crosses the left edge: scale (c·ax − s·ay) = lx − mid.x.
                    let t = (lx - mid.x) / scale
                    let (ax, ay) = xLine ? (k, (co * k - t) / si) : ((t + si * k) / co, k)
                    let y = mid.y + scale * (si * ax + co * ay) - 16
                    if y > ty + 16 { label(g, CGPoint(x: lx, y: y)) }
                }
            }
        }
    }
}

/// A small live picture of the chart over the camera: it fills in as pieces
/// are charted, and a tap opens the chart.
struct ChartThumb: UIViewRepresentable {
    let model: Model
    func makeUIView(context: Context) -> ThumbCanvas { ThumbCanvas(model) }
    func updateUIView(_ v: ThumbCanvas, context: Context) {}
}

final class ThumbCanvas: UIView {
    private let model: Model
    private let map = CALayer()
    private let dot = CAShapeLayer()
    private var layers: [TileStore.Key: CALayer] = [:]
    private var ticker: Timer?

    init(_ model: Model) {
        self.model = model
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        clipsToBounds = true
        map.anchorPoint = .zero
        layer.addSublayer(map)
        layer.addSublayer(dot)
        model.onTiles[ObjectIdentifier(self)] = { [weak self] in self?.refresh() }
    }

    required init?(coder: NSCoder) { fatalError() }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        ticker?.invalidate()
        ticker = nil
        if window == nil {
            model.onTiles[ObjectIdentifier(self)] = nil
        } else {
            model.onTiles[ObjectIdentifier(self)] = { [weak self] in self?.refresh() }
            // The crosshair's mark moves between paints.
            ticker = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in self?.refresh() }
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        refresh()
    }

    private func refresh() {
        let snap = TileStore.shared.snapshot
        guard let b = snap.bounds, bounds.width > 0 else { return }
        let (w, h) = TileStore.turnedSpan(max(b.maxX - b.minX + 8, 40), max(b.maxY - b.minY + 8, 40), TileStore.turn)
        let s = min(bounds.width / w, bounds.height / h)
        let t = CGAffineTransform(translationX: bounds.midX, y: bounds.midY).rotated(by: TileStore.turn * .pi / 180).scaledBy(x: s, y: s)
            .translatedBy(x: -(b.minX + b.maxX) / 2, y: -(b.minY + b.maxY) / 2)
        noAnimation {
            syncTiles(snap, into: map, layers: &layers)
            for (k, l) in layers { l.position = CGPoint(x: Double(Int(k.x) * TileStore.side), y: Double(Int(k.y) * TileStore.side)) }
            map.setAffineTransform(t.scaledBy(x: 1 / TileStore.ppc, y: 1 / TileStore.ppc).translatedBy(x: -0.5 * TileStore.ppc, y: -0.5 * TileStore.ppc))
            // Green while locked; a hollow ring where the crosshair last was after that.
            dot.isHidden = model.mark == nil
            if let m = model.mark {
                let p = CGPoint(x: m.x, y: m.y).applying(t)
                dot.path = CGPath(ellipseIn: CGRect(x: p.x - 3.5, y: p.y - 3.5, width: 7, height: 7), transform: nil)
                dot.fillColor = m.live ? Palette.green.cgColor : nil
                dot.strokeColor = (m.live ? UIColor.black : UIColor.white).cgColor
                dot.lineWidth = 1.5
            }
        }
    }
}
