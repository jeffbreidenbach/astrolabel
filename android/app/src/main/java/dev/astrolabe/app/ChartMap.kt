package dev.astrolabe.app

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
 * itself lives in Rust (astrolabe-android/src/map.rs): each accepted fix
 * paints what the camera sees through the fix's homography, and each map
 * pixel keeps how far from the decode centre it was painted, so only a
 * closer view replaces it. This object is the Kotlin side of that.
 */
object ChartPainter {
    const val PPC = 6
    const val TILE = 240
    const val TILE_CELLS = TILE / PPC

    init { System.loadLibrary("astrolabe_android") }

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
     * Paints [p] within [rMax] cells of [fix] where its dots confirm it;
     * [strict] for a fix the decoder did not accept. Returns map pixels written.
     */
    fun paint(p: Planes, fix: Fix, rMax: Double, strict: Boolean): Int = paint(p, fix.h, fix.x, fix.y, rMax, strict, DoubleArray(3))

    /**
     * Paints from homography [h] around chart point ([x], [y]). [out] gets the
     * region's size in blocks and the correction (cells) found at that point.
     */
    fun paint(p: Planes, h: DoubleArray, x: Double, y: Double, rMax: Double, strict: Boolean, out: DoubleArray): Int = nativePaint(
        p.w, p.h,
        p.buf[0], p.row[0], p.pix[0],
        p.buf[1], p.row[1], p.pix[1],
        p.buf[2], p.row[2], p.pix[2],
        h, x, y, rMax, strict, out,
    )

    fun clear() = nativeClear()
    /** Restores the map from before the last [clear]. */
    fun undoClear(): Boolean = nativeUndoClear()

    /**
     * Map generation, painted bounds (NaN when empty) and [tx, ty, version, …]
     * for every tile; null while a paint holds the map (keep the last state).
     */
    fun state(info: DoubleArray): IntArray? = nativeState(info)

    /** Side (cells) of the blocks reported by [takeFresh]. */
    const val FRESH_BLOCK = 4

    /** Blocks painted for the first time since the last call, as [bx, by, …]; null if busy. */
    fun takeFresh(): IntArray? = nativeTakeFresh()
    /** Last paint's blocks measured / passing / in region, per 20-cell ring. */
    fun rings(): IntArray? = nativeRings()
    /** Last painted region as quads in frame pixels (8 floats each). */
    fun highlight(): FloatArray? = nativeHighlight()

    /** Copies a tile's ARGB pixels into [out]; returns its version or −1. */
    fun tile(tx: Int, ty: Int, out: IntArray): Int = nativeTile(tx, ty, out)

    @JvmStatic private external fun nativePaint(
        width: Int, height: Int,
        y: java.nio.ByteBuffer, yRow: Int, yPix: Int,
        u: java.nio.ByteBuffer, uRow: Int, uPix: Int,
        v: java.nio.ByteBuffer, vRow: Int, vPix: Int,
        h: DoubleArray, fx: Double, fy: Double, rMax: Double, strict: Boolean, out: DoubleArray,
    ): Int
    @JvmStatic private external fun nativeClear()
    @JvmStatic private external fun nativeUndoClear(): Boolean
    @JvmStatic private external fun nativeState(info: DoubleArray): IntArray?
    @JvmStatic private external fun nativeTile(tx: Int, ty: Int, out: IntArray): Int
    @JvmStatic private external fun nativeTakeFresh(): IntArray?
    @JvmStatic private external fun nativeRings(): IntArray?
    @JvmStatic private external fun nativeHighlight(): FloatArray?
}

/**
 * Shows the painted map, fitted to the free part of the screen (above the
 * HUD), with a chart-coordinate grid, the decode square (where the camera
 * is aimed) and the decoded position.
 */
class ChartView(ctx: Context) : View(ctx) {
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
            cx += dx / scale; cy += dy / scale
            userScale = scale
            mode = Mode.FREE
            invalidate()
            return true
        }
        override fun onDoubleTap(e: android.view.MotionEvent): Boolean {
            mode = Mode.FIT
            invalidate()
            return true
        }
        override fun onSingleTapConfirmed(e: android.view.MotionEvent): Boolean {
            onTap()
            return true
        }
    })

    @android.annotation.SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: android.view.MotionEvent): Boolean {
        scaler.onTouchEvent(event)
        gestures.onTouchEvent(event)
        return true
    }

    private fun toChart(x: Float, y: Float): Pair<Double, Double> {
        val midY = (topInset + height - bottomInset) / 2.0
        val midX = (leftInset + width - rightInset) / 2.0
        return cx + (x - midX) / scale to cy + (y - midY) / scale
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
    private val glowPaint = Paint().apply {
        color = Color.rgb(170, 210, 255); style = Paint.Style.FILL
        xfermode = android.graphics.PorterDuffXfermode(android.graphics.PorterDuff.Mode.ADD)
    }

    /** First-painted blocks (chart block coords) and when they appeared, for the glow. */
    private class Glow(val bx: Int, val by: Int, val at: Long)
    private val glows = ArrayDeque<Glow>()
    private val glowMs = 600L
    private val emptyText = Paint().apply {
        color = Color.argb(150, 200, 210, 235); textSize = 16f * density; isAntiAlias = true
        textAlign = Paint.Align.CENTER
    }

    private var fix: Fix? = null
    private var locked = false
    private var cropPx = 0
    private var fw = 0
    private var fh = 0
    private var fade = 1f
    private val fadeMs = 1000f

    // Smoothed view: chart point at the centre of the free area, and screen px per cell.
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
        if (b[0].isNaN()) {
            canvas.drawText("Point the camera at any piece of a chart", midX, midY, emptyText)
            return
        }

        // Fit the painted extent (at least 60 cells, plus a margin) into the free area.
        val margin = 6.0
        val spanX = max(b[2] - b[0] + 2 * margin, 60.0)
        val spanY = max(b[3] - b[1] + 2 * margin, 60.0)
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
        fun sx(x: Double) = (midX + (x - cx) * scale).toFloat()
        fun sy(y: Double) = (midY + (y - cy) * scale).toFloat()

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

        drawGlows(canvas, ::sx, ::sy)
        drawGrid(canvas, top, bottom, ::sx, ::sy)

    }

    private fun drawGlows(canvas: Canvas, sx: (Double) -> Float, sy: (Double) -> Float) {
        val now = android.os.SystemClock.elapsedRealtime()
        ChartPainter.takeFresh()?.let { fresh ->
            for (i in 0 until fresh.size / 2) glows.addLast(Glow(fresh[2 * i], fresh[2 * i + 1], now))
        }
        while (glows.isNotEmpty() && now - glows.first().at > glowMs) glows.removeFirst()
        val b = ChartPainter.FRESH_BLOCK
        for (g in glows) {
            glowPaint.alpha = (90 * (1f - (now - g.at).toFloat() / glowMs)).toInt().coerceAtLeast(0)
            val x0 = g.bx * b - 0.5; val y0 = g.by * b - 0.5
            canvas.drawRect(sx(x0), sy(y0), sx(x0 + b), sy(y0 + b), glowPaint)
        }
    }

    private fun invert(m: DoubleArray): DoubleArray? {
        val a = m[0]; val b = m[1]; val c = m[2]
        val d = m[3]; val e = m[4]; val f = m[5]
        val g = m[6]; val h = m[7]; val i = m[8]
        val ca = e * i - f * h; val cb = -(d * i - f * g); val cc = d * h - e * g
        val det = a * ca + b * cb + c * cc
        if (kotlin.math.abs(det) < 1e-12) return null
        return doubleArrayOf(
            ca / det, -(b * i - c * h) / det, (b * f - c * e) / det,
            cb / det, (a * i - c * g) / det, -(a * f - c * d) / det,
            cc / det, -(a * h - b * g) / det, (a * e - b * d) / det,
        )
    }

    /** Grid lines every 10, 50, 100, 500… cells, whichever is at least ~90 dp apart. */
    private fun drawGrid(canvas: Canvas, top: Float, bottom: Float, sx: (Double) -> Float, sy: (Double) -> Float) {
        val steps = intArrayOf(10, 50, 100, 500, 1000, 5000, 10000, 50000)
        val step = steps.firstOrNull { it * scale >= 90 * density } ?: steps.last()
        val midX = (leftInset + width - rightInset) / 2.0
        val x0 = cx - midX / scale
        val x1 = cx + (width - midX) / scale
        val y0 = cy - ((bottom - top) / 2.0) / scale
        val y1 = cy + ((bottom - top) / 2.0) / scale
        var gx = ceil(x0 / step) * step
        while (gx <= x1) {
            val p = sx(gx)
            canvas.drawLine(p, top, p, bottom, gridPaint)
            canvas.drawText(String.format(Locale.US, "%d", gx.toLong()), p + 3 * density, top + 13 * density, gridLabel)
            gx += step
        }
        var gy = ceil(y0 / step) * step
        while (gy <= y1) {
            val p = sy(gy)
            canvas.drawLine(0f, p, width.toFloat(), p, gridPaint)
            canvas.drawText(String.format(Locale.US, "%d", gy.toLong()), 3 * density, p - 3 * density, gridLabel)
            gy += step
        }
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
    private var list = IntArray(0)
    private var generation = -1.0
    private val cache = HashMap<Long, Pair<Bitmap, Int>>()
    private val buf = IntArray(ChartPainter.TILE * ChartPainter.TILE)

    /** Tiles as [tx, ty, version, …] (the last known list while a paint holds the map). */
    fun sync(): IntArray {
        ChartPainter.state(info)?.let { list = it }
        if (info[0] != generation) {
            for ((bmp, _) in cache.values) bmp.recycle()
            cache.clear()
            generation = info[0]
        }
        return list
    }

    fun bitmap(tx: Int, ty: Int, version: Int): Bitmap? {
        val k = (tx.toLong() shl 32) or (ty.toLong() and 0xffffffffL)
        val entry = cache[k]
        if (entry != null && entry.second == version) return entry.first
        val got = ChartPainter.tile(tx, ty, buf)
        if (got < 0) return entry?.first
        val bmp = entry?.first ?: Bitmap.createBitmap(ChartPainter.TILE, ChartPainter.TILE, Bitmap.Config.ARGB_8888)
        bmp.setPixels(buf, 0, ChartPainter.TILE, 0, 0, ChartPainter.TILE, ChartPainter.TILE)
        cache[k] = bmp to got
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
    var opacity = 0f
        set(v) { field = v; invalidate() }
    private var fix: Fix? = null
    private var frame: MainActivity.Frame? = null
    private val paint = Paint().apply { isFilterBitmap = true }
    private val matrix = android.graphics.Matrix()
    private val vals = FloatArray(9)

    fun update(f: Fix?, fr: MainActivity.Frame) {
        fix = f; frame = fr
        if (opacity > 0f) invalidate()
    }

    private fun mul(a: DoubleArray, b: DoubleArray) = DoubleArray(9) { k ->
        val (r, c) = k / 3 to k % 3
        a[3 * r] * b[c] + a[3 * r + 1] * b[3 + c] + a[3 * r + 2] * b[6 + c]
    }

    override fun onDraw(canvas: Canvas) {
        val f = fix ?: return
        val fr = frame ?: return
        if (opacity <= 0f) return
        val list = TileCache.sync()
        // Upright frame → view (FILL_CENTER, as the preview), sensor frame → upright.
        val s = max(width.toDouble() / fr.displayW, height.toDouble() / fr.displayH)
        val v = doubleArrayOf(s, 0.0, width / 2.0 - s * fr.displayW / 2.0, 0.0, s, height / 2.0 - s * fr.displayH / 2.0, 0.0, 0.0, 1.0)
        val (w1, h1) = (fr.w - 1.0) to (fr.h - 1.0)
        val r = when (fr.rotation) {
            90 -> doubleArrayOf(0.0, -1.0, h1, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)
            180 -> doubleArrayOf(-1.0, 0.0, w1, 0.0, -1.0, h1, 0.0, 0.0, 1.0)
            270 -> doubleArrayOf(0.0, 1.0, 0.0, -1.0, 0.0, w1, 0.0, 0.0, 1.0)
            else -> doubleArrayOf(1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0)
        }
        val vrh = mul(mul(v, r), f.h)
        val ppc = ChartPainter.PPC.toDouble()
        val t = ChartPainter.TILE
        paint.alpha = (255 * opacity).toInt().coerceIn(0, 255)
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
            val bmp = TileCache.bitmap(tx, ty, list[3 * i + 2]) ?: continue
            for (k in 0 until 9) vals[k] = (m[k] / m[8]).toFloat()
            matrix.setValues(vals)
            canvas.drawBitmap(bmp, matrix, paint)
        }
    }
}

/**
 * Slider from Sight (camera) to Chart (the flat chart, camera off). In
 * between, the chart is drawn over the camera image with that opacity. It
 * snaps to the ends when released near them.
 */
@android.annotation.SuppressLint("ViewConstructor")
class BlendSlider(ctx: Context, private val onChange: (Float) -> Unit) : View(ctx) {
    var value = 0f
        private set
    private val dp = ctx.resources.displayMetrics.density
    private val track = Paint().apply { color = Color.argb(170, 20, 28, 60); isAntiAlias = true }
    private val edge = Paint().apply { color = Color.argb(120, 255, 255, 255); style = Paint.Style.STROKE; strokeWidth = 1 * dp; isAntiAlias = true }
    private val fill = Paint().apply { color = Color.argb(90, 120, 170, 255); isAntiAlias = true }
    private val knob = Paint().apply { color = Color.rgb(235, 240, 255); isAntiAlias = true; setShadowLayer(3 * dp, 0f, 1 * dp, Color.argb(160, 0, 0, 0)) }
    private fun text(bold: Boolean) = Paint().apply {
        textSize = 13f * dp; isAntiAlias = true
        typeface = Typeface.create("sans-serif", if (bold) Typeface.BOLD else Typeface.NORMAL)
    }
    private val label = text(false)
    private val labelOn = text(true)

    init { setLayerType(LAYER_TYPE_SOFTWARE, null) }

    override fun onMeasure(wSpec: Int, hSpec: Int) = setMeasuredDimension((210 * dp).toInt(), (40 * dp).toInt())

    fun set(v: Float) { value = v.coerceIn(0f, 1f); invalidate() }

    private val pad get() = height / 2f

    override fun onDraw(canvas: Canvas) {
        val h = height.toFloat(); val w = width.toFloat(); val r = h / 2f
        canvas.drawRoundRect(1f, 1f, w - 1f, h - 1f, r, r, track)
        val kx = pad + value * (w - 2 * pad)
        canvas.drawRoundRect(1f, 1f, kx + r - 3 * dp, h - 1f, r, r, fill)
        canvas.drawRoundRect(1f, 1f, w - 1f, h - 1f, r, r, edge)
        val base = h / 2f + 4.5f * dp
        val sight = if (value < 0.5f) labelOn else label
        val chart = if (value >= 0.5f) labelOn else label
        sight.color = Color.WHITE; chart.color = Color.WHITE
        sight.alpha = (255 * (1f - 0.45f * value)).toInt(); chart.alpha = (255 * (0.55f + 0.45f * value)).toInt()
        canvas.drawText("Sight", 2 * r + 4 * dp, base, sight)
        canvas.drawText("Chart", w - 2 * r - 4 * dp - chart.measureText("Chart"), base, chart)
        canvas.drawCircle(kx, h / 2f, r - 5 * dp, knob)
    }

    @android.annotation.SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(e: android.view.MotionEvent): Boolean {
        var v = ((e.x - pad) / (width - 2 * pad)).coerceIn(0f, 1f)
        when (e.actionMasked) {
            android.view.MotionEvent.ACTION_DOWN, android.view.MotionEvent.ACTION_MOVE -> {
                parent?.requestDisallowInterceptTouchEvent(true)
                if (v != value) { value = v; invalidate(); onChange(v) }
            }
            android.view.MotionEvent.ACTION_UP -> {
                if (v < 0.08f) v = 0f else if (v > 0.92f) v = 1f
                value = v; invalidate(); onChange(v)
            }
        }
        return true
    }
}