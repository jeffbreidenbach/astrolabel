package org.jab.astrolabe

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Typeface
import android.view.View
import androidx.camera.core.ImageProxy
import java.util.Locale
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min

/**
 * The chart as the camera has seen it, rebuilt in chart coordinates. The map
 * itself lives in Rust (astrolabel-android/src/map.rs): each accepted fix
 * paints what the camera sees through the fix's homography, and each map
 * pixel keeps how far from the decode center it was painted, so only a
 * closer view replaces it. This object is the Kotlin side of that.
 */
object ChartPainter {
    const val PPC = 6
    const val TILE = 240
    const val TILE_CELLS = TILE / PPC

    init { System.loadLibrary("astrolabel_android") }

    /** A copy of a YUV_420_888 frame's planes, so painting can outlive the ImageProxy. */
    class Planes(val w: Int, val h: Int, val buf: Array<java.nio.ByteBuffer>, val row: IntArray, val pix: IntArray)

    /** Copies [image]'s planes, reusing [reuse]'s buffers when they are big enough. */
    fun snapshot(image: ImageProxy, reuse: Planes?): Planes {
        val bufs = Array(3) { i ->
            val src = image.planes[i].buffer.duplicate().apply { rewind() }
            val old = reuse?.buf?.get(i)
            val dst = if (old != null && old.capacity() >= src.remaining()) old.apply { clear() }
            else java.nio.ByteBuffer.allocateDirect(src.remaining())
            dst.put(src)
            dst.flip()
            dst
        }
        return Planes(image.width, image.height, bufs,
            IntArray(3) { image.planes[it].rowStride }, IntArray(3) { image.planes[it].pixelStride })
    }

    /**
     * Paints from homography [h] around chart point ([x], [y]), within [rMax]
     * cells, where the frame's hatching confirms it; returns map pixels written.
     * [out] gets the region's size in blocks, the correction (cells) found at
     * that point and the extent written (minX, minY, maxX, maxY).
     */
    fun paint(p: Planes, h: DoubleArray, x: Double, y: Double, rMax: Double, out: DoubleArray): Int = nativePaint(
        p.w, p.h,
        p.buf[0], p.row[0], p.pix[0],
        p.buf[1], p.row[1], p.pix[1],
        p.buf[2], p.row[2], p.pix[2],
        h, x, y, rMax, out,
    )

    fun clear() = nativeClear()
    /** Restores the map from before the last [clear]. */
    fun undoClear(): Boolean = nativeUndoClear()

    /**
     * Map generation and painted bounds (NaN when empty) into [info], and
     * [tx, ty, version, …] for every tile; null while a paint holds the map
     * (keep the last state).
     */
    fun state(info: DoubleArray): IntArray? = nativeState(info)

    /** Last paint's blocks measured / passing / in region, per 20-cell ring. */
    fun rings(): IntArray? = nativeRings()

    /** Copies a tile's ARGB pixels into [out]; returns its version or −1. */
    fun tile(tx: Int, ty: Int, out: IntArray): Int = nativeTile(tx, ty, out)

    @JvmStatic private external fun nativePaint(
        width: Int, height: Int,
        y: java.nio.ByteBuffer, yRow: Int, yPix: Int,
        u: java.nio.ByteBuffer, uRow: Int, uPix: Int,
        v: java.nio.ByteBuffer, vRow: Int, vPix: Int,
        h: DoubleArray, fx: Double, fy: Double, rMax: Double, out: DoubleArray,
    ): Int
    @JvmStatic private external fun nativeClear()
    @JvmStatic private external fun nativeUndoClear(): Boolean
    @JvmStatic private external fun nativeState(info: DoubleArray): IntArray?
    @JvmStatic private external fun nativeTile(tx: Int, ty: Int, out: IntArray): Int
    @JvmStatic private external fun nativeRings(): IntArray?
}

/**
 * Shows the painted map, fitted to the free part of the screen (above the
 * HUD), with a chart-coordinate grid, the decode square (where the camera
 * is aimed) and the decoded position.
 */
class ChartView(ctx: Context) : View(ctx) {
    private companion object { const val TWIST_START = 12f }
    /** Called on a single tap (the activity refocuses the camera). */
    var onTap: () -> Unit = {}

    /*
     * View modes. FIT: everything painted fits the screen (the default; a
     * double-tap returns to it). FOLLOW: after a pinch, the user's zoom is
     * kept and the view follows the camera. FREE: after a drag, the view
     * stays where it was put.
     */
    private enum class Mode { FIT, FOLLOW, FREE }
    private var mode = Mode.FIT
    private var userScale = 0.0

    /** The user's turn (two-finger twist), degrees clockwise; a double-tap clears it. */
    var userTurn = 0f
        private set(v) { field = v; onTurn(v) }
    /** Called when [userTurn] changes (the Sight tile turns its hand). */
    var onTurn: (Float) -> Unit = {}
    /** The map's turn as shown: the chart's own ([TileCache.turn]) plus the user's. */
    private val turn get() = TileCache.turn + userTurn

    private val scaler = android.view.ScaleGestureDetector(ctx, object : android.view.ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScale(d: android.view.ScaleGestureDetector): Boolean {
            if (cx.isNaN()) return false
            // Zoom about the fingers: the chart point under the focus stays put.
            val (fxC, fyC) = toChart(d.focusX, d.focusY)
            scale = (scale * d.scaleFactor).coerceIn(0.05, 80.0 * density)
            userScale = scale
            val (nx, ny) = toChart(d.focusX, d.focusY)
            cx += fxC - nx; cy += fyC - ny
            if (mode == Mode.FIT) mode = Mode.FOLLOW
            invalidate()
            return true
        }
    })
    private val gestures = android.view.GestureDetector(ctx, object : android.view.GestureDetector.SimpleOnGestureListener() {
        override fun onScroll(e1: android.view.MotionEvent?, e2: android.view.MotionEvent, dx: Float, dy: Float): Boolean {
            if (cx.isNaN() || scaler.isInProgress) return false
            val (ux, uy) = unturn(dx.toDouble(), dy.toDouble())
            cx += ux / scale; cy += uy / scale
            userScale = scale
            mode = Mode.FREE
            invalidate()
            return true
        }
        override fun onDoubleTap(e: android.view.MotionEvent): Boolean {
            mode = Mode.FIT
            userTurn = 0f
            invalidate()
            return true
        }
        // For tuning (debug builds): a long press saves the whole chart as files/chart.png.
        override fun onLongPress(e: android.view.MotionEvent) {
            if (!Telemetry.enabled) return
            val f = TileCache.save(java.io.File(context.filesDir, "chart.png"))
            android.widget.Toast.makeText(context, if (f) "Saved the chart" else "Nothing to save", android.widget.Toast.LENGTH_SHORT).show()
        }
        override fun onSingleTapConfirmed(e: android.view.MotionEvent): Boolean {
            onTap()
            return true
        }
    })

    @android.annotation.SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: android.view.MotionEvent): Boolean {
        scaler.onTouchEvent(event)
        twist(event)
        gestures.onTouchEvent(event)
        return true
    }

    // Two-finger twist. It starts only past TWIST_START degrees, so a pinch
    // doesn't turn the map by accident; then the map follows the fingers,
    // the chart point between them staying put.
    private var twistFrom = Float.NaN
    private var twisting = false
    private fun fingerAngle(e: android.view.MotionEvent) =
        Math.toDegrees(kotlin.math.atan2((e.getY(1) - e.getY(0)).toDouble(), (e.getX(1) - e.getX(0)).toDouble())).toFloat()
    private fun twist(e: android.view.MotionEvent) {
        if (e.pointerCount != 2 || e.actionMasked == android.view.MotionEvent.ACTION_POINTER_UP) {
            twistFrom = Float.NaN; twisting = false
            return
        }
        val a = fingerAngle(e)
        if (twistFrom.isNaN()) { twistFrom = a; return }
        var d = a - twistFrom
        d -= 360f * kotlin.math.round(d / 360f)
        if (!twisting) {
            if (kotlin.math.abs(d) < TWIST_START) return
            twisting = true; twistFrom = a
            return
        }
        if (d == 0f || cx.isNaN()) return
        val fx = (e.getX(0) + e.getX(1)) / 2; val fy = (e.getY(0) + e.getY(1)) / 2
        val (ax, ay) = toChart(fx, fy)
        var t = userTurn + d
        t -= 360f * kotlin.math.round(t / 360f)
        userTurn = t
        val (bx, by) = toChart(fx, fy)
        cx += ax - bx; cy += ay - by
        twistFrom = a
        if (mode == Mode.FIT) { mode = Mode.FOLLOW; userScale = scale }
        invalidate()
    }

    private fun toChart(x: Float, y: Float): Pair<Double, Double> {
        val midY = (topInset + height - bottomInset) / 2.0
        val midX = (leftInset + width - rightInset) / 2.0
        val (dx, dy) = unturn(x - midX, y - midY)
        return cx + dx / scale to cy + dy / scale
    }

    /** A screen displacement as a chart displacement (same units), undoing [turn]. */
    private fun unturn(dx: Double, dy: Double): Pair<Double, Double> {
        val r = Math.toRadians(turn.toDouble())
        val (c, s) = kotlin.math.cos(r) to kotlin.math.sin(r)
        return (c * dx + s * dy) to (-s * dx + c * dy)
    }

    /** Screen pixels at the bottom covered by the HUD, kept clear of the map. */
    var bottomInset = 0
    /** Screen pixels at the top covered by buttons and the camera inset. */
    var topInset = 0
    /** Screen pixels at the sides covered by system bars or the HUD (landscape). */
    var leftInset = 0
    var rightInset = 0

    private var viewGeneration = -1.0
    private val bitmapPaint = Paint().apply { isFilterBitmap = true }
    private val density = ctx.resources.displayMetrics.density
    private fun stroke(c: Int, w: Float) = Paint().apply {
        color = c; strokeWidth = w * density; isAntiAlias = true
        style = Paint.Style.STROKE; strokeJoin = Paint.Join.ROUND; strokeCap = Paint.Cap.ROUND
    }
    private val gridPaint = stroke(Color.argb(60, 160, 190, 255), 1f)
    private val gridLabel = Paint().apply {
        color = Color.argb(150, 170, 195, 255); textSize = 11f * density; isAntiAlias = true
        typeface = Typeface.MONOSPACE
    }
    private val windowShadow = stroke(Color.argb(170, 0, 0, 0), 6f)
    private val windowLine = stroke(Hud.GREEN, 2.5f)
    private val shade = Paint().apply { color = Color.BLACK; style = Paint.Style.FILL; isAntiAlias = true }
    private val markRing = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE; style = Paint.Style.STROKE; strokeWidth = 2f * density }

    /** The chart cell last under the crosshair, or null. */
    var last: Pair<Double, Double>? = null
        set(v) { field = v; invalidate() }
    private val markEdge = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.BLACK; style = Paint.Style.STROKE; strokeWidth = 4.5f * density }

    private var fix: Fix? = null
    private var locked = false
    private var cropPx = 0
    private var fw = 0
    private var fh = 0
    private var fade = 1f
    private val fadeMs = 1000f

    // Smoothed view: chart point at the center of the free area, and screen px per cell.
    private var cx = Double.NaN
    private var cy = 0.0
    private var scale = 0.0

    /**
     * [lostMs]: how long ago the lock was lost (≤ 0 while locked); the window
     * and spotlight fade out over [fadeMs]. [frameW]×[frameH] and [crop] (sensor
     * pixels) give the window's shape and size.
     */
    fun update(lastFix: Fix?, isLocked: Boolean, crop: Int, frameW: Int, frameH: Int, lostMs: Long) {
        fix = lastFix; locked = isLocked; cropPx = crop; fw = frameW; fh = frameH
        fade = if (isLocked) 1f else (1f - lostMs.toFloat() / fadeMs).coerceIn(0f, 1f)
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        canvas.drawColor(Color.rgb(6, 9, 22))
        val list = TileCache.sync()
        val info = TileCache.info
        if (info[0] != viewGeneration) {
            viewGeneration = info[0]
            cx = Double.NaN
        }
        val top = topInset.toFloat()
        val bottom = (height - bottomInset).toFloat()
        val left = leftInset.toFloat()
        val right = (width - rightInset).toFloat()
        val midX = (left + right) / 2f
        val midY = (top + bottom) / 2f
        val b = doubleArrayOf(info[1], info[2], info[3], info[4])
        if (b[0].isNaN()) return

        // Fit the painted extent (at least 60 cells, plus a margin), as turned, into the free area.
        val margin = 6.0
        val turn = this.turn
        val (spanX, spanY) = TileCache.turnedSpan(max(b[2] - b[0] + 2 * margin, 60.0), max(b[3] - b[1] + 2 * margin, 60.0), turn)
        val tScale = min((right - left) / spanX, (bottom - top) / spanY)
        var tcx = (b[0] + b[2]) / 2
        var tcy = (b[1] + b[3]) / 2
        if (cx.isNaN()) { cx = tcx; cy = tcy; scale = tScale; mode = Mode.FIT } else if (mode != Mode.FREE) {
            var ts = tScale
            if (mode == Mode.FOLLOW) {
                ts = userScale
                fix?.let { tcx = it.x; tcy = it.y }
            }
            val k = 0.2
            cx += k * (tcx - cx); cy += k * (tcy - cy)
            if (!scaler.isInProgress) scale += k * (ts - scale)
        }
        // Stay on the chart: the view's center keeps within what is painted,
        // and zooming out stops a little past the whole of it.
        cx = cx.coerceIn(b[0], b[2]); cy = cy.coerceIn(b[1], b[3])
        if (scale < 0.7 * tScale) { scale = 0.7 * tScale; userScale = scale }
        fun sx(x: Double) = (midX + (x - cx) * scale).toFloat()
        fun sy(y: Double) = (midY + (y - cy) * scale).toFloat()

        // Everything in chart coordinates is drawn turned about the view's center.
        canvas.save()
        canvas.rotate(turn, midX, midY)
        // Tiles: map pixel g sits at chart (g + 0.5) / PPC − 0.5, so a tile's
        // left edge is chart x = tx·TILE_CELLS − 0.5.
        val ppc = ChartPainter.PPC
        for (i in 0 until list.size / 3) {
            val tx = list[3 * i]; val ty = list[3 * i + 1]
            val bmp = TileCache.bitmap(tx, ty, list[3 * i + 2]) ?: continue
            val x0 = tx * ChartPainter.TILE_CELLS - 0.5
            val y0 = ty * ChartPainter.TILE_CELLS - 0.5
            canvas.save()
            canvas.translate(sx(x0), sy(y0))
            canvas.scale((scale / ppc).toFloat(), (scale / ppc).toFloat())
            canvas.drawBitmap(bmp, 0f, 0f, bitmapPaint)
            canvas.restore()
        }

        drawGrid(canvas, midX, midY, ::sx, ::sy)
        // Where the crosshair last was (the camera is off here), hollow as on the thumbnail.
        last?.let { (x, y) ->
            val rad = 5f * density
            canvas.drawCircle(sx(x), sy(y), rad, markEdge)
            canvas.drawCircle(sx(x), sy(y), rad, markRing)
        }
        canvas.restore()
        drawGridLabels(canvas, top, left, midX, midY, turn)
    }

    /** The grid step: every 10, 50, 100, 500… cells, whichever is at least ~90 dp apart. */
    private fun gridStep(): Int {
        val steps = intArrayOf(10, 50, 100, 500, 1000, 5000, 10000, 50000)
        return steps.firstOrNull { it * scale >= 90 * density } ?: steps.last()
    }

    /**
     * Grid lines (in the turned canvas): every line within reach of any
     * corner of the view, across its whole reach.
     */
    private fun drawGrid(canvas: Canvas, midX: Float, midY: Float, sx: (Double) -> Float, sy: (Double) -> Float) {
        val step = gridStep()
        val reach = kotlin.math.hypot(max(midX, width - midX).toDouble(), max(midY, height - midY).toDouble()) / scale
        var gx = ceil((cx - reach) / step) * step
        while (gx <= cx + reach) {
            canvas.drawLine(sx(gx), sy(cy - reach), sx(gx), sy(cy + reach), gridPaint)
            gx += step
        }
        var gy = ceil((cy - reach) / step) * step
        while (gy <= cy + reach) {
            canvas.drawLine(sx(cx - reach), sy(gy), sx(cx + reach), sy(gy), gridPaint)
            gy += step
        }
    }

    /**
     * Grid labels, upright: each x line's where it crosses the top of the
     * free area, each y line's where it crosses the left edge (lines nearly
     * parallel to that edge get none).
     */
    private fun drawGridLabels(canvas: Canvas, top: Float, left: Float, midX: Float, midY: Float, turn: Float) {
        val step = gridStep()
        val r = Math.toRadians(turn.toDouble())
        val (c, s) = kotlin.math.cos(r) to kotlin.math.sin(r)
        // Chart (x, y) → screen: mid + scale · R(turn) · (x − cx, y − cy).
        val reach = kotlin.math.hypot(width.toDouble(), height.toDouble()) / scale
        val ty = top + 13 * density
        val lx = left + 3 * density
        // Each family of lines is labeled on the edge it crosses more steeply:
        // x lines on the top while the map is nearer upright than sideways.
        val upright = kotlin.math.abs(c) >= kotlin.math.abs(s)
        fun label(v: Double, px: Float, py: Float) {
            if (px > left && px < width - rightInset - 30 * density && py > top + 12 * density && py < height - bottomInset) {
                canvas.drawText(String.format(Locale.US, "%d", v.toLong()), px, py, gridLabel)
            }
        }
        fun family(center: Double, xLine: Boolean) {
            var g = ceil((center - reach) / step) * step
            while (g <= center + reach) {
                val k = g - center
                if (xLine == upright) {
                    // On the top edge: screen y = midY + scale (s·ax + c·ay) = ty.
                    val (ax, ay) = if (xLine) k to ((ty - midY) / scale - s * k) / c else ((ty - midY) / scale - c * k) / s to k
                    label(g, (midX + scale * (c * ax - s * ay)).toFloat() + 3 * density, ty)
                } else {
                    // On the left edge: screen x = midX + scale (c·ax − s·ay) = lx.
                    val (ax, ay) = if (xLine) k to (c * k - (lx - midX) / scale) / s else ((lx - midX) / scale + s * k) / c to k
                    val py = (midY + scale * (s * ax + c * ay)).toFloat() - 3 * density
                    if (py > top + 20 * density) label(g, lx, py)
                }
                g += step
            }
        }
        family(cx, true)
        family(cy, false)
    }
}

/**
 * Bitmaps of the map's tiles, shared by the flat chart and the camera overlay
 * (main thread only). [sync] refreshes the tile list and drops everything when
 * the map is cleared.
 */
object TileCache {
    /** Generation, minX, minY, maxX, maxY (NaN when empty), as of the last [sync]. */
    val info = doubleArrayOf(-1.0, Double.NaN, Double.NaN, Double.NaN, Double.NaN)

    /**
     * How far the map is shown turned, clockwise, degrees: charts are
     * printed turned 22.5° (astrolabel_core::chart::TILT_DEG) with the picture
     * square to the sheet, so turning the map back by as much shows the
     * picture upright, and the chart's grid turned, like a map's graticule.
     */
    const val turn = 22.5f

    /** Width and height of a w × h box turned [deg]: what fitting it needs. */
    fun turnedSpan(w: Double, h: Double, deg: Float): Pair<Double, Double> {
        val r = Math.toRadians(deg.toDouble())
        val (c, s) = kotlin.math.abs(kotlin.math.cos(r)) to kotlin.math.abs(kotlin.math.sin(r))
        return (c * w + s * h) to (s * w + c * h)
    }
    private var list = IntArray(0)
    private var generation = -1.0
    private val cache = HashMap<Long, Pair<Bitmap, Int>>()

    /** Tiles as [tx, ty, version, …] (the last known list while a paint holds the map). */
    @Synchronized
    fun sync(): IntArray {
        ChartPainter.state(info)?.let { list = it }
        if (info[0] != generation) {
            // Not recycled: another thread may be drawing one (the GC frees them).
            cache.clear()
            generation = info[0]
        }
        return list
    }

    /**
     * Brings every changed tile's bitmap up to date. Called on the paint
     * thread after each paint, so Sight's overlay and thumbnail only draw
     * ready bitmaps: drawing a chart with many changed tiles would otherwise
     * rebuild them on the UI thread and stall the camera view.
     */
    fun refresh() {
        val l = sync()
        for (i in 0 until l.size / 3) bitmap(l[3 * i], l[3 * i + 1], l[3 * i + 2])
    }

    /** Writes every tile into one PNG (alpha = the map's confidence). */
    fun save(file: java.io.File): Boolean {
        val list = sync()
        if (list.isEmpty()) return false
        val n = list.size / 3
        val xs = (0 until n).map { list[3 * it] }; val ys = (0 until n).map { list[3 * it + 1] }
        val t = ChartPainter.TILE
        val out = Bitmap.createBitmap((xs.max() - xs.min() + 1) * t, (ys.max() - ys.min() + 1) * t, Bitmap.Config.ARGB_8888)
        val c = Canvas(out)
        for (i in 0 until n) {
            val bmp = bitmap(list[3 * i], list[3 * i + 1], list[3 * i + 2]) ?: continue
            c.drawBitmap(bmp, ((list[3 * i] - xs.min()) * t).toFloat(), ((list[3 * i + 1] - ys.min()) * t).toFloat(), null)
        }
        file.outputStream().use { out.compress(Bitmap.CompressFormat.PNG, 100, it) }
        out.recycle()
        return true
    }

    /**
     * The tile's bitmap, rebuilt if it is out of date; with [render] false,
     * the last one built (maybe out of date, null if none yet) without
     * rebuilding, for drawing on the UI thread while the camera runs.
     */
    fun bitmap(tx: Int, ty: Int, version: Int, render: Boolean = true): Bitmap? {
        val k = (tx.toLong() shl 32) or (ty.toLong() and 0xffffffffL)
        val entry = synchronized(this) { cache[k] }
        if ((entry != null && entry.second == version) || !render) return entry?.first
        val t = ChartPainter.TILE
        val px = IntArray(t * t)
        val got = ChartPainter.tile(tx, ty, px)
        if (got < 0) return entry?.first
        // A new bitmap each time: another thread may be drawing the old one.
        val bmp = Bitmap.createBitmap(t, t, Bitmap.Config.ARGB_8888)
        bmp.setPixels(px, 0, t, 0, 0, t, t)
        synchronized(this) { cache[k] = bmp to got }
        return bmp
    }
}

/**
 * The chart drawn over the camera image in perspective: each tile goes
 * through the current fix's homography, so painted pieces sit on the real
 * pieces they came from and gaps show where they physically are.
 * [opacity] 0 hides it.
 */
class ChartOverlay(ctx: Context) : View(ctx) {
    /** Opacity while the phone is steady. */
    var opacity = 0.7f
    /** Off: nothing drawn (the user's choice; Overlay in MainActivity's menu). */
    var wanted = false
    private var fix: Fix? = null
    private var vel = 0.0 to 0.0
    private var shown = 0f
    private var frame: MainActivity.Frame? = null
    private val paint = Paint().apply { isFilterBitmap = true }
    private val matrix = android.graphics.Matrix()
    private val vals = FloatArray(9)

    /** [v]: chart motion per frame (cells) under the frame center. */
    fun update(f: Fix?, fr: MainActivity.Frame, v: Pair<Double, Double>) {
        fix = f; frame = fr; vel = v
        // Full opacity below 1 cell/frame of motion, gone by 4 (it would trail).
        val speed = kotlin.math.hypot(v.first, v.second)
        val target = if (f == null || !wanted) 0f else opacity * (1f - ((speed - 1.0) / 3.0).toFloat().coerceIn(0f, 1f))
        shown += 0.5f * (target - shown)
        invalidate()
    }

    private fun mul(a: DoubleArray, b: DoubleArray) = DoubleArray(9) { k ->
        val (r, c) = k / 3 to k % 3
        a[3 * r] * b[c] + a[3 * r + 1] * b[3 + c] + a[3 * r + 2] * b[6 + c]
    }

    override fun onDraw(canvas: Canvas) {
        val f = fix ?: return
        val fr = frame ?: return
        if (shown < 0.02f) return
        val list = TileCache.sync()
        // Upright frame → view (FIT_CENTER, as the preview), sensor frame → upright.
        val s = min(width.toDouble() / fr.displayW, height.toDouble() / fr.displayH)
        val v = doubleArrayOf(s, 0.0, width / 2.0 - s * fr.displayW / 2.0, 0.0, s, height / 2.0 - s * fr.displayH / 2.0, 0.0, 0.0, 1.0)
        val (w1, h1) = (fr.w - 1.0) to (fr.h - 1.0)
        val r = when (fr.rotation) {
            90 -> doubleArrayOf(0.0, -1.0, h1, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)
            180 -> doubleArrayOf(-1.0, 0.0, w1, 0.0, -1.0, h1, 0.0, 0.0, 1.0)
            270 -> doubleArrayOf(0.0, 1.0, 0.0, -1.0, 0.0, w1, 0.0, 0.0, 1.0)
            else -> doubleArrayOf(1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0)
        }
        // One frame ahead: H · T(−v), as the tracker predicts.
        val (vx, vy) = vel
        val hp = mul(f.h, doubleArrayOf(1.0, 0.0, -vx, 0.0, 1.0, -vy, 0.0, 0.0, 1.0))
        val vrh = mul(mul(v, r), hp)
        val ppc = ChartPainter.PPC.toDouble()
        val t = ChartPainter.TILE
        paint.alpha = (255 * shown).toInt().coerceIn(0, 255)
        for (i in 0 until list.size / 3) {
            val tx = list[3 * i]; val ty = list[3 * i + 1]
            // Tile pixel (u, v) → chart cell ((tx·T + u + 0.5) / PPC − 0.5, …).
            val a = doubleArrayOf(1 / ppc, 0.0, (tx * t + 0.5) / ppc - 0.5, 0.0, 1 / ppc, (ty * t + 0.5) / ppc - 0.5, 0.0, 0.0, 1.0)
            val m = mul(vrh, a)
            // Skip tiles reaching behind the camera or far off screen.
            var ok = true
            for ((u, w) in listOf(0.0 to 0.0, t.toDouble() to 0.0, 0.0 to t.toDouble(), t.toDouble() to t.toDouble())) {
                val z = m[6] * u + m[7] * w + m[8]
                if (z <= 0) { ok = false; break }
                val x = (m[0] * u + m[1] * w + m[2]) / z
                val y = (m[3] * u + m[4] * w + m[5]) / z
                if (kotlin.math.abs(x) > 4 * width + 1000 || kotlin.math.abs(y) > 4 * height + 1000) { ok = false; break }
            }
            if (!ok) continue
            val bmp = TileCache.bitmap(tx, ty, list[3 * i + 2], render = false) ?: continue
            for (k in 0 until 9) vals[k] = (m[k] / m[8]).toFloat()
            matrix.setValues(vals)
            canvas.drawBitmap(bmp, matrix, paint)
        }
    }
}

/**
 * A small live picture of the chart, shown over Fix View: it fills in as pieces
 * are charted, and a tap opens the full chart. Empty chart: draws nothing
 * and takes no taps (there is nothing to open yet).
 */
class ChartThumb(ctx: Context) : View(ctx) {
    private val dp = ctx.resources.displayMetrics.density
    private val box = android.graphics.RectF()
    private val bg = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.argb(200, 6, 9, 22) }
    private val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE; strokeWidth = 1 * dp; color = Color.argb(140, 255, 255, 255)
    }
    private val bitmapPaint = Paint().apply { isFilterBitmap = true }
    private val clip = Path()
    var empty = true
        private set
    /** Called when the chart becomes empty or stops being empty. */
    var onEmptyChanged: (() -> Unit)? = null

    /*
     * Where the crosshair is on the chart: a green dot while locked, and
     * after the lock is lost a hollow ring where it last was, so the piece
     * just charted can be found.
     */
    private var markX = Double.NaN
    private var markY = Double.NaN
    private var markLive = false
    private val markFill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Hud.GREEN; style = Paint.Style.FILL }
    private val markRing = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE; style = Paint.Style.STROKE; strokeWidth = 1.5f * dp }
    private val markEdge = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.BLACK; style = Paint.Style.STROKE; strokeWidth = 3.5f * dp }

    /** The chart cell under the crosshair while locked, or null (keeps the last one, hollow). */
    fun mark(x: Double?, y: Double?) {
        val live = x != null && y != null
        if (live) { markX = x!!; markY = y!! }
        if (live != markLive || live) { markLive = live; invalidate() }
    }
    private val tick = object : Runnable {
        override fun run() { invalidate(); postDelayed(this, 400) }
    }

    override fun onAttachedToWindow() { super.onAttachedToWindow(); post(tick) }
    override fun onDetachedFromWindow() { removeCallbacks(tick); super.onDetachedFromWindow() }

    override fun onDraw(canvas: Canvas) {
        val list = TileCache.sync()
        val info = TileCache.info
        val wasEmpty = empty
        empty = info[1].isNaN() || list.isEmpty()
        if (empty != wasEmpty) onEmptyChanged?.invoke()
        isClickable = !empty
        contentDescription = if (empty) null else "Open chart"
        if (empty) return
        val r = 10 * dp
        box.set(0f, 0f, width.toFloat(), height.toFloat())
        canvas.drawRoundRect(box, r, r, bg)
        canvas.save()
        clip.reset(); clip.addRoundRect(box, r, r, Path.Direction.CW)
        canvas.clipPath(clip)
        // Fit the painted extent (cells, plus a small margin), turned as the chart view, into the box.
        val m = 4.0
        val turn = TileCache.turn
        val (spanX, spanY) = TileCache.turnedSpan(max(info[3] - info[1] + 2 * m, 40.0), max(info[4] - info[2] + 2 * m, 40.0), turn)
        val scale = min(width / spanX, height / spanY)
        val cx = (info[1] + info[3]) / 2
        val cy = (info[2] + info[4]) / 2
        canvas.rotate(turn, width / 2f, height / 2f)
        val ppc = ChartPainter.PPC
        for (i in 0 until list.size / 3) {
            val tx = list[3 * i]; val ty = list[3 * i + 1]
            val bmp = TileCache.bitmap(tx, ty, list[3 * i + 2], render = false) ?: continue
            val x0 = tx * ChartPainter.TILE_CELLS - 0.5
            val y0 = ty * ChartPainter.TILE_CELLS - 0.5
            canvas.save()
            canvas.translate((width / 2.0 + (x0 - cx) * scale).toFloat(), (height / 2.0 + (y0 - cy) * scale).toFloat())
            canvas.scale((scale / ppc).toFloat(), (scale / ppc).toFloat())
            canvas.drawBitmap(bmp, 0f, 0f, bitmapPaint)
            canvas.restore()
        }
        if (!markX.isNaN()) {
            val mx = (width / 2.0 + (markX - cx) * scale).toFloat()
            val my = (height / 2.0 + (markY - cy) * scale).toFloat()
            val rad = 3.5f * dp
            canvas.drawCircle(mx, my, rad, markEdge)
            if (markLive) canvas.drawCircle(mx, my, rad, markFill) else canvas.drawCircle(mx, my, rad, markRing)
        }
        canvas.restore()
        canvas.drawRoundRect(box, r, r, edge)
    }
}

/**
 * The way back to Sight from the chart: the app's astrolabel on a tile the
 * size of the chart thumbnail (which leads the other way), so the two
 * corners read as a pair.
 */
class SightTile(ctx: Context) : View(ctx) {
    private val dp = ctx.resources.displayMetrics.density
    private val bg = androidx.core.content.ContextCompat.getDrawable(ctx, R.drawable.ic_bg)!!
    private val fg = androidx.core.content.ContextCompat.getDrawable(ctx, R.drawable.ic_plate)!!
    private val hand = androidx.core.content.ContextCompat.getDrawable(ctx, R.drawable.ic_hand)!!

    /** Extra turn of the hand, degrees clockwise: the chart view's user turn. */
    var turn = 0f
        set(v) { field = v; invalidate() }
    private val box = android.graphics.RectF()
    private val clip = Path()
    private val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE; strokeWidth = 1 * dp; color = Color.argb(140, 255, 255, 255)
    }

    init {
        isClickable = true
        contentDescription = "Back to the camera"
    }

    override fun onDraw(canvas: Canvas) {
        val r = 10 * dp
        box.set(0f, 0f, width.toFloat(), height.toFloat())
        canvas.save()
        clip.reset(); clip.addRoundRect(box, r, r, Path.Direction.CW)
        canvas.clipPath(clip)
        bg.setBounds(0, 0, width, height)
        bg.draw(canvas)
        // The icon's art fills the middle ~55% of its 108-unit canvas: enlarge
        // it so the astrolabel fills the tile.
        // Art spans y 21–83 (center 52) and x 28–80 of the 108 units: fit
        // its height into the tile, with a small margin.
        val free = height - 12 * dp
        val s = (free * 108f / 62f).toInt()
        val cx = width / 2
        val top = (6 * dp - 21f * s / 108f).toInt()
        fg.setBounds(cx - s / 2, top, cx + s / 2, top + s)
        fg.draw(canvas)
        // The hand turns about its hub at (54, 57) of the 108 units.
        hand.bounds = fg.bounds
        canvas.save()
        canvas.rotate(turn, cx - s / 2 + 54f * s / 108f, top + 57f * s / 108f)
        hand.draw(canvas)
        canvas.restore()
        canvas.restore()
        canvas.drawRoundRect(box, r, r, edge)
    }
}
