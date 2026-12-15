package org.jab.astrolabe

import androidx.camera.core.ImageProxy

/** Result of decoding one camera frame. */
data class Fix(
    /** Global cell coordinates of the frame center (cell centers are integers). */
    val x: Double,
    val y: Double,
    /** Direction of the chart's +x axis in the analyzed frame, radians. */
    val angle: Double,
    /** Cell pitch in analyzed-frame pixels. */
    val cellPx: Double,
    /** Decision margin (z-score); the native side accepts >= 1.5. */
    val confidence: Double,
    val cells: Int,
    val accepted: Boolean,
    /** Homography chart cells → frame pixels (row-major; sensor orientation). */
    val h: DoubleArray,
    /** Camera pose, or null without a focal length. Angles are in the sensor frame. */
    val pose: Pose?,
    /** Decoded by tracking from the prior (true) or by the full search. */
    val tracked: Boolean,
    /** The full search scored every address (the whole chart). */
    val whole: Boolean = false,
) {
    /** Maps chart coordinates (cells) to frame pixels. */
    fun toFrame(x: Double, y: Double): Pair<Double, Double> {
        val w = h[6] * x + h[7] * y + h[8]
        return (h[0] * x + h[1] * y + h[2]) / w to (h[3] * x + h[4] * y + h[5]) / w
    }
}

data class Pose(
    val distanceMm: Double,
    val heightMm: Double,
    val tiltDeg: Double,
    /** Image direction (sensor frame, degrees, y down) in which the page recedes. */
    val tiltDirDeg: Double,
    val rollDeg: Double,
)

/** A chart's data payload. */
sealed class Payload {
    data class Url(val url: String) : Payload()
    data class Text(val text: String) : Payload()
    /** Bytes with no stated meaning: never opened, only saved to a file. */
    class Bytes(val bytes: ByteArray) : Payload() {
        override fun equals(other: Any?) = other is Bytes && bytes.contentEquals(other.bytes)
        override fun hashCode() = bytes.contentHashCode()
        override fun toString() = "Bytes(${bytes.size})"
    }
}

/**
 * One image measured: cell pitch (px), RMS deviation (px), and per cell x, y
 * (px) and dx, dy: the deviation as long as it is in chart cells, pointing
 * the way it lies in the image.
 */
/** [angle]: the chart's +x axis in the image, radians (image y down). */
class Measured(val cellPx: Double, val rmsPx: Double, val angle: Double, val cells: DoubleArray) {
    val count get() = cells.size / 4
    /** RMS deviation from the lattice, chart cells. */
    val rms: Double get() {
        var s = 0.0
        for (k in 0 until count) s += cells[4 * k + 2] * cells[4 * k + 2] + cells[4 * k + 3] * cells[4 * k + 3]
        return kotlin.math.sqrt(s / count)
    }
}

object AstrolabelDecoder {
    const val OK = 0
    const val LOW_CONFIDENCE = 1
    const val NO_LATTICE = 2
    const val TOO_FEW_CELLS = 3
    const val BAD_INPUT = 4

    init {
        System.loadLibrary("astrolabel_android")
    }

    /**
     * Decodes the center [crop]×[crop] pixels of a YUV_420_888 frame.
     * [blueWeight] > 0 also uses the blue channel (recovered from Cb), which
     * sees yellow toner; 0 uses luma only.
     */
    @JvmStatic
    private external fun nativeDecode(
        width: Int, height: Int,
        y: java.nio.ByteBuffer, yRowStride: Int,
        u: java.nio.ByteBuffer, uRowStride: Int, uPixelStride: Int,
        crop: Int, cx: Double, cy: Double, outSide: Int, blueWeight: Double,
        fPx: Double, pitchMm: Double, prior: DoubleArray, radius: Int, out: DoubleArray,
    ): Int

    @JvmStatic
    private external fun nativePayload(): ByteArray?

    @JvmStatic
    private external fun nativeMeasure(width: Int, height: Int, rowStride: Int, luma: ByteArray): DoubleArray?

    /**
     * Measures one luma image ([width]×[height], [rowStride] bytes a row, 0
     * black), any image, not only a camera frame: see [Measured]; the
     * deviations are from the lattice that best fits all the cells. Null
     * without an accepted fix.
     * Takes as long as a full search or longer: call it off the UI thread.
     */
    fun measure(luma: ByteArray, width: Int, height: Int, rowStride: Int = width): Measured? =
        nativeMeasure(width, height, rowStride, luma)?.let { Measured(it[0], it[1], it[2], it.copyOfRange(3, it.size)) }

    @JvmStatic
    private external fun nativeRecordCells(path: String?)

    /**
     * Diagnostics: appends every accepted fix's cell reads to [path] (rotated
     * to <name>.old.bin past 150 MB), or stops if null. Read them with the
     * payload experiments' harness.
     */
    fun recordCells(path: String?) = nativeRecordCells(path)

    /**
     * Experimental: the chart's data payload from the accepted frames seen
     * so far, or null. Takes milliseconds to seconds (with the payload's
     * size) when there is new evidence: call it off the camera and UI threads.
     */
    fun payload(): Payload? = nativePayload()?.takeIf { it.isNotEmpty() }?.let { b ->
        val body = b.copyOfRange(1, b.size)
        when (b[0].toInt().toChar()) {
            'U' -> Payload.Url(String(body, Charsets.UTF_8))
            'T' -> Payload.Text(String(body, Charsets.UTF_8))
            else -> Payload.Bytes(body)
        }
    }

    /**
     * Decodes [crop]×[crop] frame pixels centered on ([cx], [cy]) (frame
     * center if negative), shrunk to at most
     * [outSide]×[outSide] first. Returns the status code and the fix (accepted
     * or not); [Fix.cellPx] is in frame pixels.
     */
    fun decode(
        image: ImageProxy, crop: Int, cx: Double = -1.0, cy: Double = -1.0, outSide: Int = 280, blueWeight: Double = 1.0,
        fPx: Double = 0.0, pitchMm: Double = 0.0,
        prior: DoubleArray? = null, radius: Int = 12,
    ): Pair<Int, Fix?> {
        val y = image.planes[0]
        val u = image.planes[1]
        val out = DoubleArray(21)
        val status = nativeDecode(
            image.width, image.height,
            y.buffer, y.rowStride,
            u.buffer, u.rowStride, u.pixelStride,
            crop, cx, cy, outSide, blueWeight, fPx, pitchMm, prior ?: DoubleArray(0), radius, out,
        )
        val fix = if (status == OK || status == LOW_CONFIDENCE) {
            val pose = if (out[15].isNaN()) null else Pose(out[15], out[16], out[17], out[18], out[19])
            Fix(out[0], out[1], out[2], out[3], out[4], out[5].toInt(), status == OK, out.copyOfRange(6, 15), pose, out[20] == 1.0, out[20] == 2.0)
        } else null
        return status to fix
    }
}
