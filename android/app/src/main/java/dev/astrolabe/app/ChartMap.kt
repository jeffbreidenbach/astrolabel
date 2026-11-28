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
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min

/**
 * The chart as the camera has seen it, rebuilt in chart coordinates.
 *
 * Every accepted fix carries the homography from chart cells to camera
 * pixels, so each map pixel inside the decoded square can look up the camera
 * pixel that shows it: the perspective comes out for free. Pixels are kept
 * in tiles of TILE_CELLS × TILE_CELLS cells at PPC pixels per cell, created
 * as they are first painted, so memory follows what has been seen.
 *
 * paint() runs on the analysis thread (the per-pixel work is in Rust);
 * ChartView reads tiles on the UI thread. A tile being repainted while it is drawn can tear for one frame,
 * which is harmless here.
 */
class ChartPainter {
    companion object {
        const val PPC = 4
        const val TILE_CELLS = 64
        const val TILE = PPC * TILE_CELLS

        /** A fix this far (cells) outside everything painted starts a new map. */
        const val NEW_MAP_CELLS = 400.0

        /** Outer fraction of the painted square that is blended, not replaced. */
        const val FEATHER = 0.25

        /** Largest half-width painted (cells), so a square spans at most 2 × 2 tiles. */
        const val MAX_R = 30.0

        fun key(tx: Int, ty: Int) = (tx.toLong() shl 32) or (ty.toLong() and 0xffffffffL)

        init { System.loadLibrary("astrolabe_android") }

        /** Samples, converts and blends in Rust (astrolabe-android); see lib.rs. */
        @JvmStatic
        private external fun nativePaint(
            width: Int, height: Int,
            y: java.nio.ByteBuffer, yRow: Int, yPix: Int,
            u: java.nio.ByteBuffer, uRow: Int, uPix: Int,
            v: java.nio.ByteBuffer, vRow: Int, vPix: Int,
            h: DoubleArray, fx: Double, fy: Double, r: Double, feather: Double,
            ppc: Int, tile: Int, tx0: Int, ty0: Int, tiles: Array<IntArray?>,
        ): Int
    }

    class Tile(val tx: Int, val ty: Int) {
        val px = IntArray(TILE * TILE)
        @Volatile var version = 0
    }

    val tiles = ConcurrentHashMap<Long, Tile>()

    /** Painted extent in cells: minX, minY, maxX, maxY; null when empty. */
    @Volatile var bounds: DoubleArray? = null
        private set

    /** Changes whenever the map is cleared, so views drop their cached bitmaps. */
    @Volatile var generation = 0
        private set

    @Volatile private var clearRequested = false

    /** Asks the analysis thread to start a new map (safe from any thread). */
    fun requestClear() { clearRequested = true }

    private fun clear() {
        tiles.clear()
        bounds = null
        generation++
    }

    /** Paints the chart square |x − fix.x|, |y − fix.y| ≤ r (cells) from [image]. Returns r used. */
    fun paint(image: ImageProxy, fix: Fix, rIn: Double): Double {
        if (clearRequested) { clearRequested = false; clear() }
        bounds?.let { b ->
            val out = max(max(b[0] - fix.x, fix.x - b[2]), max(b[1] - fix.y, fix.y - b[3]))
            if (out > NEW_MAP_CELLS) clear()
        }
        // At most 2 × 2 tiles: the square must be under one tile wide.
        val r = min(rIn, MAX_R)
        val g0x = ceil((fix.x - r + 0.5) * PPC - 0.5).toInt()
        val g1x = floor((fix.x + r + 0.5) * PPC - 0.5).toInt()
        val g0y = ceil((fix.y - r + 0.5) * PPC - 0.5).toInt()
        val g1y = floor((fix.y + r + 0.5) * PPC - 0.5).toInt()
        val tx0 = Math.floorDiv(g0x, TILE); val ty0 = Math.floorDiv(g0y, TILE)
        val needX = Math.floorDiv(g1x, TILE) > tx0
        val needY = Math.floorDiv(g1y, TILE) > ty0
        val ts = arrayOfNulls<Tile>(4)
        for (j in 0..1) for (i in 0..1) {
            if ((i == 1 && !needX) || (j == 1 && !needY)) continue
            ts[j * 2 + i] = tiles.getOrPut(key(tx0 + i, ty0 + j)) { Tile(tx0 + i, ty0 + j) }
        }
        val yp = image.planes[0]; val up = image.planes[1]; val vp = image.planes[2]
        val mask = nativePaint(
            image.width, image.height,
            yp.buffer, yp.rowStride, yp.pixelStride,
            up.buffer, up.rowStride, up.pixelStride,
            vp.buffer, vp.rowStride, vp.pixelStride,
            fix.h, fix.x, fix.y, r, FEATHER, PPC, TILE, tx0, ty0,
            Array(4) { ts[it]?.px },
        )
        if (mask > 0) {
            for (k in 0..3) if (mask and (1 shl k) != 0) ts[k]?.let { it.version++ }
            val b = bounds
            bounds = if (b == null) doubleArrayOf(fix.x - r, fix.y - r, fix.x + r, fix.y + r)
            else doubleArrayOf(min(b[0], fix.x - r), min(b[1], fix.y - r), max(b[2], fix.x + r), max(b[3], fix.y + r))
        }
        return r
    }
}

/**
 * Shows the painted map, fitted to the free part of the screen (above the
 * HUD), with a chart-coordinate grid, the square being painted and the
 * decoded position.
 */
class ChartView(ctx: Context, private val painter: ChartPainter) : View(ctx) {
    /** Screen pixels at the bottom covered by the HUD, kept clear of the map. */
    var bottomInset = 0
    /** Screen pixels at the top covered by buttons and the camera inset. */
    var topInset = 0

    private val cache = HashMap<Long, Pair<Bitmap, Int>>()
    private var cacheGeneration = -1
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
    private val footShadow = stroke(Color.argb(170, 0, 0, 0), 5f)
    private val foot = stroke(Color.WHITE, 2f)
    private val footDim = stroke(Color.argb(110, 255, 255, 255), 2f)
    private val dot = Paint().apply { color = Color.rgb(255, 196, 64); isAntiAlias = true }
    private val dotRing = stroke(Color.argb(200, 0, 0, 0), 2f)
    private val emptyText = Paint().apply {
        color = Color.argb(150, 200, 210, 235); textSize = 16f * density; isAntiAlias = true
        textAlign = Paint.Align.CENTER
    }

    private var fix: Fix? = null
    private var locked = false
    private var paintR = 0.0

    // Smoothed view: chart point at the centre of the free area, and screen px per cell.
    private var cx = Double.NaN
    private var cy = 0.0
    private var scale = 0.0

    fun update(lastFix: Fix?, isLocked: Boolean, r: Double) {
        fix = lastFix; locked = isLocked; paintR = r
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        canvas.drawColor(Color.rgb(6, 9, 22))
        if (painter.generation != cacheGeneration) {
            for ((bmp, _) in cache.values) bmp.recycle()
            cache.clear()
            cacheGeneration = painter.generation
            cx = Double.NaN
        }
        val top = topInset.toFloat()
        val bottom = (height - bottomInset).toFloat()
        val midX = width / 2f
        val midY = (top + bottom) / 2f
        val b = painter.bounds
        if (b == null) {
            canvas.drawText("Sweep the camera over a chart to map it", midX, midY, emptyText)
            return
        }

        // Fit the painted extent (at least 60 cells, plus a margin) into the free area.
        val margin = 6.0
        val spanX = max(b[2] - b[0] + 2 * margin, 60.0)
        val spanY = max(b[3] - b[1] + 2 * margin, 60.0)
        val tScale = min(width / spanX, (bottom - top) / spanY)
        val tx = (b[0] + b[2]) / 2
        val ty = (b[1] + b[3]) / 2
        if (cx.isNaN()) { cx = tx; cy = ty; scale = tScale } else {
            val k = 0.2
            cx += k * (tx - cx); cy += k * (ty - cy); scale += k * (tScale - scale)
        }
        fun sx(x: Double) = (midX + (x - cx) * scale).toFloat()
        fun sy(y: Double) = (midY + (y - cy) * scale).toFloat()

        // Tiles: map pixel g sits at chart (g + 0.5) / PPC − 0.5, so a tile's
        // left edge is chart x = tx·TILE_CELLS − 0.5.
        val ppc = ChartPainter.PPC
        for ((k, t) in painter.tiles) {
            var entry = cache[k]
            if (entry == null || entry.second != t.version) {
                val bmp = entry?.first ?: Bitmap.createBitmap(ChartPainter.TILE, ChartPainter.TILE, Bitmap.Config.ARGB_8888)
                val v = t.version
                bmp.setPixels(t.px, 0, ChartPainter.TILE, 0, 0, ChartPainter.TILE, ChartPainter.TILE)
                entry = bmp to v
                cache[k] = entry
            }
            val x0 = t.tx * ChartPainter.TILE_CELLS - 0.5
            val y0 = t.ty * ChartPainter.TILE_CELLS - 0.5
            canvas.save()
            canvas.translate(sx(x0), sy(y0))
            canvas.scale((scale / ppc).toFloat(), (scale / ppc).toFloat())
            canvas.drawBitmap(entry.first, 0f, 0f, bitmapPaint)
            canvas.restore()
        }

        drawGrid(canvas, top, bottom, ::sx, ::sy)

        val f = fix ?: return
        // The square being painted, in chart coordinates (so always upright).
        if (paintR > 0) {
            val sq = android.graphics.RectF(sx(f.x - paintR), sy(f.y - paintR), sx(f.x + paintR), sy(f.y + paintR))
            canvas.drawRect(sq, footShadow)
            canvas.drawRect(sq, if (locked) foot else footDim)
        }
        val rad = 6f * density
        canvas.drawCircle(sx(f.x), sy(f.y), rad, dot.apply { alpha = if (locked) 255 else 110 })
        canvas.drawCircle(sx(f.x), sy(f.y), rad, dotRing)
    }

    /** Grid lines every 10, 50, 100, 500… cells, whichever is at least ~90 dp apart. */
    private fun drawGrid(canvas: Canvas, top: Float, bottom: Float, sx: (Double) -> Float, sy: (Double) -> Float) {
        val steps = intArrayOf(10, 50, 100, 500, 1000, 5000, 10000, 50000)
        val step = steps.firstOrNull { it * scale >= 90 * density } ?: steps.last()
        val x0 = cx - (width / 2.0) / scale
        val x1 = cx + (width / 2.0) / scale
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
