import AstrolabelC
import CoreGraphics
import Foundation

/// The painted chart's tiles as images, shared by Chart View, the overlay
/// and the thumbnail. The chart itself lives in Rust (astrolabel-live's
/// map.rs). Any thread.
final class TileStore {
    static let shared = TileStore()

    struct Key: Hashable { let x, y: Int32 }
    struct Tile { let key: Key; let image: CGImage; let version: Int32 }
    /// The chart as last seen: its tiles, and the painted extent in cells (nil when empty).
    struct Snapshot {
        var generation = -1.0
        var bounds: (minX: Double, minY: Double, maxX: Double, maxY: Double)?
        var tiles: [Tile] = []
    }

    static let ppc = Double(ASTROLABEL_PPC)
    static let side = Int(ASTROLABEL_TILE)
    static let cells = Double(ASTROLABEL_TILE) / Double(ASTROLABEL_PPC)
    /// How far the chart is shown turned, clockwise, degrees: charts are
    /// printed turned 22.5° with the picture square to the sheet, so turning
    /// it back by as much shows the picture upright.
    static let turn = 22.5

    private let lock = NSLock()
    private var snap = Snapshot()
    /// One refresh at a time: an older one must not replace a newer.
    private let refreshing = NSLock()

    var snapshot: Snapshot { lock.withLock { snap } }

    /// Rebuilds the images of tiles that changed. Called after each paint and
    /// clear, on the paint queue, so the main thread only shows ready images.
    func refresh() {
        refreshing.lock()
        defer { refreshing.unlock() }
        var info = [Double](repeating: .nan, count: Int(ASTROLABEL_STATE_LEN))
        var n = 0
        guard let p = astrolabel_state(&info, &n) else { return }
        let list = Array(UnsafeBufferPointer(start: p, count: n))
        astrolabel_free_ints(p, n)
        let old = snapshot
        let have = old.generation == info[0] ? Dictionary(uniqueKeysWithValues: old.tiles.map { ($0.key, $0) }) : [:]
        var tiles: [Tile] = []
        for i in stride(from: 0, to: list.count, by: 3) {
            let k = Key(x: list[i], y: list[i + 1])
            if let t = have[k], t.version == list[i + 2] {
                tiles.append(t)
            } else if let t = Self.render(k) ?? have[k] {
                tiles.append(t)
            }
        }
        let bounds = info[1].isNaN ? nil : (minX: info[1], minY: info[2], maxX: info[3], maxY: info[4])
        lock.withLock { snap = Snapshot(generation: info[0], bounds: bounds, tiles: tiles) }
    }

    private static func render(_ k: Key) -> Tile? {
        var px = [UInt32](repeating: 0, count: side * side)
        let version = astrolabel_tile(k.x, k.y, &px)
        guard version >= 0 else { return nil }
        // Core Animation wants color multiplied by alpha.
        for i in px.indices where px[i] >> 24 != 255 {
            let a = px[i] >> 24
            let f = { (s: UInt32) in ((px[i] >> s & 255) * a + 127) / 255 << s }
            px[i] = a << 24 | f(16) | f(8) | f(0)
        }
        guard let img = image(argb: px, width: side, height: side) else { return nil }
        return Tile(key: k, image: img, version: version)
    }

    /// An image of premultiplied 0xAARRGGBB pixels.
    static func image(argb: [UInt32], width: Int, height: Int) -> CGImage? {
        let data = argb.withUnsafeBytes { Data($0) }
        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        let info = CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
        return CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                       space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: info, provider: provider,
                       decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }

    /// Width and height of a w × h box turned `deg`: what fitting it needs.
    static func turnedSpan(_ w: Double, _ h: Double, _ deg: Double) -> (Double, Double) {
        let (c, s) = (abs(cos(deg * .pi / 180)), abs(sin(deg * .pi / 180)))
        return (c * w + s * h, s * w + c * h)
    }
}
