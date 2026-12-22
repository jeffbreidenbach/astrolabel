import AstrolabelC
import CoreGraphics
import CoreVideo
import Foundation

/// A 3 × 3 matrix, row-major.
typealias Mat3 = [Double]

func mul(_ a: Mat3, _ b: Mat3) -> Mat3 {
    (0..<9).map { k in
        let (r, c) = (k / 3, k % 3)
        return a[3 * r] * b[c] + a[3 * r + 1] * b[3 + c] + a[3 * r + 2] * b[6 + c]
    }
}

/// Result of decoding one camera frame.
struct Fix {
    /// Chart cells at the frame's center (cell centers are integers).
    let x, y: Double
    /// Cell pitch in frame pixels.
    let cellPx: Double
    /// Decision margin (z-score); the decoder accepts 1.5 and up.
    let confidence: Double
    let accepted: Bool
    /// Homography chart cells → frame pixels (sensor orientation).
    let h: Mat3
    let tiltDeg: Double?
    /// Decoded by tracking from the prior (true) or by the full search.
    let tracked: Bool

    /// The homography after the chart point under the center moves at `v` (cells a second) for `s` seconds.
    func moved(_ v: (x: Double, y: Double), for s: Double) -> Mat3 {
        mul(h, [1, 0, -v.x * s, 0, 1, -v.y * s, 0, 0, 1])
    }

    /// Chart coordinates (cells) → frame pixels.
    func toFrame(_ x: Double, _ y: Double) -> CGPoint {
        let w = h[6] * x + h[7] * y + h[8]
        return CGPoint(x: (h[0] * x + h[1] * y + h[2]) / w, y: (h[3] * x + h[4] * y + h[5]) / w)
    }
}

/// A frame's size in sensor orientation, and the clockwise turn that makes it upright.
struct FrameShape: Equatable {
    let w, h: Int
    let rotation: Int

    var displayW: Int { rotation % 180 == 0 ? w : h }
    var displayH: Int { rotation % 180 == 0 ? h : w }

    /// Sensor-frame pixel → upright frame pixel.
    func toDisplay(_ p: CGPoint) -> CGPoint {
        let (w1, h1) = (Double(w - 1), Double(h - 1))
        switch rotation {
        case 90: return CGPoint(x: h1 - p.y, y: p.x)
        case 180: return CGPoint(x: w1 - p.x, y: h1 - p.y)
        case 270: return CGPoint(x: p.y, y: w1 - p.x)
        default: return p
        }
    }

    /// A direction in the sensor frame, turned as the frame is.
    func turn(_ dx: Double, _ dy: Double) -> (Double, Double) {
        switch rotation {
        case 90: return (-dy, dx)
        case 180: return (-dx, -dy)
        case 270: return (dy, -dx)
        default: return (dx, dy)
        }
    }

    /// `toDisplay` as a matrix.
    var displayMatrix: Mat3 {
        let (w1, h1) = (Double(w - 1), Double(h - 1))
        switch rotation {
        case 90: return [0, -1, h1, 1, 0, 0, 0, 0, 1]
        case 180: return [-1, 0, w1, 0, -1, h1, 0, 0, 1]
        case 270: return [0, 1, 0, -1, 0, w1, 0, 0, 1]
        default: return [1, 0, 0, 0, 1, 0, 0, 0, 1]
        }
    }

    /// Upright frame → a view that shows all of it, centered (as the preview does).
    func fit(in size: CGSize) -> (scale: Double, dx: Double, dy: Double) {
        let s = min(size.width / Double(displayW), size.height / Double(displayH))
        return (s, (size.width - s * Double(displayW)) / 2, (size.height - s * Double(displayH)) / 2)
    }
}

/// A chart's data payload.
enum Payload: Equatable {
    case url(String)
    case text(String)
    /// Bytes with no stated meaning: never opened, only saved to a file.
    case bytes(Data)

    /// The host of an https link, or nil: only such links open. The decoder
    /// only makes https links; this guards whatever else might reach the chip.
    static func webHost(_ s: String) -> String? {
        guard let u = URLComponents(string: s), u.scheme?.lowercased() == "https", let h = u.host, !h.isEmpty else { return nil }
        return h
    }
}

/// One image measured: per cell x, y (image px) and dx, dy: the deviation as
/// long as it is in chart cells, pointing the way it lies in the image.
struct Measured {
    let cellPx: Double
    let rmsPx: Double
    /// The chart's +x axis in the image, radians (image y down).
    let angle: Double
    let cells: [Double]

    var count: Int { cells.count / 4 }
    /// RMS deviation from the lattice, chart cells.
    var rms: Double {
        var s = 0.0
        for k in 0..<count { s += cells[4 * k + 2] * cells[4 * k + 2] + cells[4 * k + 3] * cells[4 * k + 3] }
        return (s / Double(max(count, 1))).squareRoot()
    }
}

/// The Rust decoder (astrolabel-ios), as Swift.
enum Decoder {
    /// Calls `body` with the frame's planes; nil if it is not an NV12 frame.
    private static func withFrame<T>(_ pb: CVPixelBuffer, _ body: (UnsafePointer<AstrolabelFrame>) -> T) -> T? {
        guard CVPixelBufferGetPlaneCount(pb) == 2, CVPixelBufferLockBaseAddress(pb, .readOnly) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(pb, .readOnly) }
        guard let y = CVPixelBufferGetBaseAddressOfPlane(pb, 0), let c = CVPixelBufferGetBaseAddressOfPlane(pb, 1) else { return nil }
        let (yr, cr) = (CVPixelBufferGetBytesPerRowOfPlane(pb, 0), CVPixelBufferGetBytesPerRowOfPlane(pb, 1))
        var f = AstrolabelFrame(
            y: y.assumingMemoryBound(to: UInt8.self), y_len: yr * CVPixelBufferGetHeightOfPlane(pb, 0), y_row: yr,
            cbcr: c.assumingMemoryBound(to: UInt8.self), cbcr_len: cr * CVPixelBufferGetHeightOfPlane(pb, 1), cbcr_row: cr,
            width: CVPixelBufferGetWidth(pb), height: CVPixelBufferGetHeight(pb))
        return body(&f)
    }

    /// Decodes the `crop` × `crop` pixels at the frame's center, shrunk to at
    /// most `outSide`. Returns the status and the fix (accepted or not).
    static func decode(_ pb: CVPixelBuffer, crop: Int, outSide: Int, focalPx: Double, prior: Mat3?) -> (Int32, Fix?) {
        var o = [Double](repeating: .nan, count: Int(ASTROLABEL_OUT_LEN))
        // The blue channel too (weight 1), which sees yellow toner; pitch 1:
        // the pose's distances come out in cells (only tilt is used).
        let status = withFrame(pb) { f in
            if let prior {
                return astrolabel_decode(f, crop, -1, -1, outSide, 1, focalPx, 1, prior, 12, &o)
            }
            return astrolabel_decode(f, crop, -1, -1, outSide, 1, focalPx, 1, nil, 12, &o)
        } ?? ASTROLABEL_BAD_INPUT
        guard status == ASTROLABEL_OK || status == ASTROLABEL_LOW_CONFIDENCE else { return (status, nil) }
        return (status, Fix(x: o[0], y: o[1], cellPx: o[3], confidence: o[4], accepted: status == ASTROLABEL_OK,
                            h: Array(o[6..<15]), tiltDeg: o[17].isNaN ? nil : o[17], tracked: o[20] == 1))
    }

    /// Paints the frame onto the chart; returns map pixels written and the
    /// paint's facts (region blocks, correction, extent).
    static func paint(_ pb: CVPixelBuffer, fix: Fix, rMax: Double) -> (Int, [Double]) {
        var o = [Double](repeating: 0, count: Int(ASTROLABEL_PAINT_LEN))
        let n = withFrame(pb) { astrolabel_paint($0, fix.h, fix.x, fix.y, rMax, &o) } ?? -1
        return (Int(n), o)
    }

    static func clear() { astrolabel_clear() }
    static func undoClear() -> Bool { astrolabel_undo_clear() }

    /// The payload of the chart being read, or nil. Takes milliseconds to
    /// about a second: call it off the camera and main threads.
    static func payload() -> Payload? {
        var n = 0
        guard let p = astrolabel_payload(&n) else { return nil }
        defer { astrolabel_free_bytes(p, n) }
        guard n > 0 else { return nil }
        let body = Data(bytes: p + 1, count: n - 1)
        switch p[0] {
        case UInt8(ascii: "U"): return .url(String(decoding: body, as: UTF8.self))
        case UInt8(ascii: "T"): return .text(String(decoding: body, as: UTF8.self))
        default: return .bytes(body)
        }
    }

    /// Measures a luma image. Takes as long as a full search or longer: call it off the main thread.
    static func measure(luma: [UInt8], width: Int, height: Int) -> Measured? {
        var n = 0
        guard let p = astrolabel_measure(luma, luma.count, width, height, width, &n) else { return nil }
        defer { astrolabel_free_doubles(p, n) }
        guard n > 3 else { return nil }
        return Measured(cellPx: p[0], rmsPx: p[1], angle: p[2], cells: Array(UnsafeBufferPointer(start: p + 3, count: n - 3)))
    }

    /// Diagnostics: appends every accepted fix's cell reads to a file.
    static func recordCells(to url: URL) { astrolabel_record_cells(url.path) }
}
