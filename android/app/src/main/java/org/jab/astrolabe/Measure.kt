package org.jab.astrolabe

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import java.util.Locale
import kotlin.math.atan2
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min

/**
 * Deviation → color, as `astrolabel decode --measure`'s HTML plot: hue by direction
 * (screen up is up), from gray at zero to full color at [full] cells; the
 * color comes in as the square of the size, so small deviations stay near
 * gray and large ones stand out.
 */
object DeviationColor {
    private const val GRAY = 110.0

    fun argb(dx: Double, dy: Double, full: Double): Int {
        val r = min(hypot(dx, dy) / full, 1.0)
        val m = r * r
        val h = (atan2(-dy, dx) / (2 * Math.PI) + 1) % 1
        fun f(n: Int): Double {
            val k = (n + h * 6) % 6
            return 255 * (1 - max(0.0, minOf(k, 4 - k, 1.0)))
        }
        fun c(v: Double) = Math.round(GRAY + (v - GRAY) * m).toInt()
        return Color.rgb(c(f(5)), c(f(3)), c(f(1)))
    }
}

/**
 * One measured photo: its geometry (sensor orientation and the turn that
 * makes it upright), the photo, what was measured (null: no fix) and how
 * long measuring took.
 */
class MeasuredFrame(val frame: MainActivity.Frame, val image: Bitmap, val result: Measured?, val ms: Double)

/**
 * A measured photo: the photo, darkened, and over it each cell a small
 * square at its place, colored by its deviation ([DeviationColor]). It
 * pans, zooms and turns as Chart View does (drag, pinch, two-finger twist;
 * double-tap fits). Hue stays by direction on screen, so the color wheel
 * holds when the view is turned.
 */
class MeasureView(ctx: Context) : View(ctx) {
    private companion object { const val TWIST_START = 12f }
    /** The user's pan, zoom and turn, in view px. */
    private val user = android.graphics.Matrix()
    /** The user's turn (two-finger twist), degrees clockwise; a double-tap clears it. */
    private var userTurn = 0f
        set(v) { field = v; onTurn(turn) }
    /**
     * How far the photo's picture shows turned, degrees clockwise: as taken
     * (the chart's +x axis, less the 22.5° it is printed at, [TileCache.turn])
     * plus the user's turn. 0 when nothing is measured.
     */
    var turn = 0f
        private set
        get() = field + userTurn
    /** Called when [turn] changes (the Sight tile turns its hand, as in Chart View). */
    var onTurn: (Float) -> Unit = {}
    /** Deviation (chart cells) drawn at full color. */
    var full = 1.0
        set(v) { field = v; invalidate() }
    private var shown: MeasuredFrame? = null
    /** Per cell, in the upright frame: x, y, dx, dy. */
    private var upright = DoubleArray(0)
    private var image: Bitmap? = null
    private val square = Paint()
    private val bitmapPaint = Paint().apply { isFilterBitmap = true }
    private val matrix = android.graphics.Matrix()
    private val rect = RectF()

    /** Shows [m] (null clears). */
    fun show(m: MeasuredFrame?) {
        shown = m
        val r = m?.result
        val fr = m?.frame
        upright = if (r == null || fr == null) DoubleArray(0) else DoubleArray(r.cells.size).also { u ->
            val c = r.cells
            for (k in 0 until r.count) {
                val (x, y) = fr.toDisplay(c[4 * k] to c[4 * k + 1])
                val (dx, dy) = c[4 * k + 2] to c[4 * k + 3]
                // The deviation turned as the frame is.
                val (ux, uy) = when (fr.rotation) {
                    90 -> -dy to dx
                    180 -> -dx to -dy
                    270 -> dy to -dx
                    else -> dx to dy
                }
                u[4 * k] = x; u[4 * k + 1] = y; u[4 * k + 2] = ux; u[4 * k + 3] = uy
            }
        }
        image = m?.image
        // The chart's +x axis on screen, turned as the frame is.
        turn = if (r == null || fr == null) 0f else {
            val (cx, sy) = kotlin.math.cos(r.angle) to kotlin.math.sin(r.angle)
            val (ux, uy) = when (fr.rotation) {
                90 -> -sy to cx
                180 -> -cx to -sy
                270 -> sy to -cx
                else -> cx to sy
            }
            Math.toDegrees(atan2(uy, ux)).toFloat() - TileCache.turn
        }
        user.reset(); userTurn = 0f
        invalidate()
    }

    /** Darkens the photo under the plot, so its colors stand out. */
    private val dim = Color.argb(191, 0, 0, 0)

    override fun onDraw(canvas: Canvas) {
        val m = shown ?: return
        val fr = m.frame
        canvas.drawColor(Color.BLACK)
        canvas.save()
        canvas.concat(user)
        // The whole photo, upright, fitted into the view.
        val s = min(width.toDouble() / fr.displayW, height.toDouble() / fr.displayH)
        val ox = width / 2.0 - s * fr.displayW / 2.0
        val oy = height / 2.0 - s * fr.displayH / 2.0
        image?.let { b ->
            matrix.setRotate(fr.rotation.toFloat())
            rect.set(0f, 0f, b.width.toFloat(), b.height.toFloat())
            matrix.mapRect(rect)
            matrix.postTranslate(-rect.left, -rect.top)
            matrix.postScale(s.toFloat(), s.toFloat())
            matrix.postTranslate(ox.toFloat(), oy.toFloat())
            canvas.drawBitmap(b, matrix, bitmapPaint)
        }
        canvas.restore()
        canvas.drawColor(dim)
        canvas.save()
        canvas.concat(user)
        val r = m.result ?: return canvas.restore()
        val side = max(r.cellPx * 0.55 * s, 1.5).toFloat()
        val u = upright
        // Deviations as seen on screen, turned with the view.
        val t = Math.toRadians(userTurn.toDouble())
        val (ct, st) = kotlin.math.cos(t) to kotlin.math.sin(t)
        for (k in 0 until u.size / 4) {
            val x = (ox + u[4 * k] * s).toFloat()
            val y = (oy + u[4 * k + 1] * s).toFloat()
            val (dx, dy) = u[4 * k + 2] to u[4 * k + 3]
            square.color = DeviationColor.argb(ct * dx - st * dy, st * dx + ct * dy, full)
            canvas.drawRect(x - side / 2, y - side / 2, x + side / 2, y + side / 2, square)
        }
        canvas.restore()
    }

    private val scaler = android.view.ScaleGestureDetector(ctx, object : android.view.ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScale(d: android.view.ScaleGestureDetector): Boolean {
            // Zoom about the fingers, within 1/4× to 80× of the fitted view.
            val now = user.mapRadius(1f)
            val f = (now * d.scaleFactor).coerceIn(0.25f, 80f) / now
            user.postScale(f, f, d.focusX, d.focusY)
            invalidate()
            return true
        }
    })
    private val gestures = android.view.GestureDetector(ctx, object : android.view.GestureDetector.SimpleOnGestureListener() {
        override fun onScroll(e1: android.view.MotionEvent?, e2: android.view.MotionEvent, dx: Float, dy: Float): Boolean {
            if (scaler.isInProgress) return false
            user.postTranslate(-dx, -dy)
            invalidate()
            return true
        }
        override fun onDoubleTap(e: android.view.MotionEvent): Boolean {
            user.reset(); userTurn = 0f
            invalidate()
            return true
        }
    })

    @android.annotation.SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: android.view.MotionEvent): Boolean {
        if (shown == null) return false
        scaler.onTouchEvent(event)
        twist(event)
        gestures.onTouchEvent(event)
        return true
    }

    // Two-finger twist, as Chart View's: it starts only past TWIST_START
    // degrees, so a pinch doesn't turn the view by accident; then the view
    // follows the fingers, turning about the point between them.
    private var twistFrom = Float.NaN
    private var twisting = false
    private fun fingerAngle(e: android.view.MotionEvent) =
        Math.toDegrees(atan2((e.getY(1) - e.getY(0)).toDouble(), (e.getX(1) - e.getX(0)).toDouble())).toFloat()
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
        if (d == 0f) return
        user.postRotate(d, (e.getX(0) + e.getX(1)) / 2, (e.getY(0) + e.getY(1)) / 2)
        userTurn += d
        twistFrom = a
        invalidate()
    }
}

/**
 * The measured photo's color key, as the HTML plot's: a color wheel
 * (direction and size) and, across the rest of the screen, the scale: the
 * deviation in chart cells at full color, on a discrete slider ([ScaleBar]).
 */
class ColorKey(ctx: Context, private val vertical: Boolean, private val onFull: (Double) -> Unit) : LinearLayout(ctx) {
    private val dp = ctx.resources.displayMetrics.density
    private val bar = ScaleBar(ctx, vertical) { onFull(it) }

    /** The color wheel: its colors are the same at any scale. */
    private class Wheel(ctx: Context) : View(ctx) {
        private var bmp: Bitmap? = null
        private val paint = Paint().apply { isFilterBitmap = true }
        override fun onDraw(canvas: Canvas) {
            val n = min(width, height)
            if (n <= 0) return
            val b = bmp?.takeIf { it.width == n } ?: Bitmap.createBitmap(IntArray(n * n) { k ->
                val dx = (k % n + 0.5 - n / 2.0) / (n / 2.0)
                val dy = (k / n + 0.5 - n / 2.0) / (n / 2.0)
                if (hypot(dx, dy) > 1) Color.TRANSPARENT else DeviationColor.argb(dx, dy, 1.0)
            }, n, n, Bitmap.Config.ARGB_8888).also { bmp = it }
            canvas.drawBitmap(b, (width - n) / 2f, (height - n) / 2f, paint)
        }
    }

    init {
        // Vertical (landscape, short on height): a column at the right edge,
        // the slider above the wheel, small scales at the bottom.
        orientation = if (vertical) VERTICAL else HORIZONTAL
        gravity = if (vertical) Gravity.CENTER_HORIZONTAL else Gravity.CENTER_VERTICAL
        val pad = (8 * dp).toInt()
        setPadding(if (vertical) pad else 2 * pad, pad, if (vertical) pad else 2 * pad, pad)
        background = android.graphics.drawable.GradientDrawable().apply {
            cornerRadius = 10 * dp
            setColor(Color.argb(184, 0, 0, 0))
        }
        val wheel = ((if (vertical) 48 else 56) * dp).toInt()
        if (vertical) {
            addView(bar, LayoutParams((112 * dp).toInt(), 0, 1f).apply { bottomMargin = (8 * dp).toInt() })
            addView(Wheel(ctx), LayoutParams(wheel, wheel))
        } else {
            addView(Wheel(ctx), LayoutParams(wheel, wheel))
            addView(bar, LayoutParams(0, (64 * dp).toInt(), 1f).apply { leftMargin = (8 * dp).toInt() })
        }
    }

    /** Sets the scale (cells at full color, at the nearest stop); returns it. */
    fun set(v: Double): Double = bar.set(v)

    /** As wide as a phone held upright, at most: wider looks stretched. */
    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        if (vertical) return super.onMeasure(widthMeasureSpec, heightMeasureSpec)
        val cap = (MAX_WIDTH_DP * dp).toInt()
        val w = MeasureSpec.getSize(widthMeasureSpec)
        val spec = if (w > cap) MeasureSpec.makeMeasureSpec(cap, MeasureSpec.EXACTLY) else widthMeasureSpec
        super.onMeasure(spec, heightMeasureSpec)
    }

    private companion object { const val MAX_WIDTH_DP = 400 }
}

/**
 * A discrete slider across the screen (or, [vertical], up it: small scales
 * at the bottom, the value left of the thumb): [STOPS] scales, 2× apart, from
 * 2^[LOG_MIN] (a thousandth of a cell: a flat scan) to 2^[LOG_MAX] cells (a
 * curved sheet strays far from one flat lattice). Tick marks at the stops;
 * the value above the thumb, larger while dragging. A touch anywhere on it
 * moves the thumb to the nearest stop.
 */
class ScaleBar(ctx: Context, private val vertical: Boolean, private val onChange: (Double) -> Unit) : View(ctx) {
    private val dp = ctx.resources.displayMetrics.density
    private var k = 0
    private var dragging = false
    private val track = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.argb(120, 255, 255, 255); strokeWidth = 3 * dp; strokeCap = Paint.Cap.ROUND }
    private val done = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE; strokeWidth = 3 * dp; strokeCap = Paint.Cap.ROUND }
    private val tick = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.argb(200, 255, 255, 255) }
    private val thumb = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }
    private val text = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.rgb(230, 230, 230)
        textAlign = Paint.Align.CENTER
        typeface = android.graphics.Typeface.DEFAULT_BOLD
        fontFeatureSettings = "tnum"
    }

    init {
        isClickable = true
        contentDescription = "Color scale"
    }

    private val inset get() = 14 * dp
    /** Length of the slider's axis. */
    private val span get() = (if (vertical) height else width) - 2 * inset
    /** Position of `stop` along the axis: x, or y (upward) when vertical. */
    private fun at(stop: Int) = if (vertical) height - inset - span * stop / (STOPS - 1f) else inset + span * stop / (STOPS - 1f)
    private fun value(stop: Int) = Math.pow(2.0, LOG_MIN + stop)

    /** Sets the stop nearest `v` (cells); returns its scale. */
    fun set(v: Double): Double {
        k = (Math.round(Math.log(v) / Math.log(2.0) - LOG_MIN).toInt()).coerceIn(0, STOPS - 1)
        invalidate()
        return value(k)
    }

    override fun onTouchEvent(e: android.view.MotionEvent): Boolean {
        when (e.actionMasked) {
            android.view.MotionEvent.ACTION_DOWN, android.view.MotionEvent.ACTION_MOVE -> {
                parent?.requestDisallowInterceptTouchEvent(true)
                dragging = true
                val along = if (vertical) height - inset - e.y else e.x - inset
                val stop = Math.round(along / span * (STOPS - 1)).coerceIn(0, STOPS - 1)
                if (stop != k) {
                    k = stop
                    performHapticFeedback(android.view.HapticFeedbackConstants.CLOCK_TICK)
                    onChange(value(k))
                }
                invalidate()
            }
            android.view.MotionEvent.ACTION_UP, android.view.MotionEvent.ACTION_CANCEL -> {
                dragging = false
                invalidate()
            }
        }
        return true
    }

    override fun onDraw(canvas: Canvas) {
        text.textSize = (if (dragging) 18 else 14) * dp
        val label = label(value(k))
        val r = (if (dragging) 11 else 9) * dp
        if (vertical) {
            val x = width - 16 * dp
            canvas.drawLine(x, at(0), x, at(STOPS - 1), track)
            canvas.drawLine(x, at(0), x, at(k), done)
            for (s in 0 until STOPS) canvas.drawCircle(x, at(s), 2 * dp, tick)
            val y = at(k)
            canvas.drawCircle(x, y, r, thumb)
            // Left of the thumb, kept inside the bar at either end.
            text.textAlign = Paint.Align.RIGHT
            val half = text.textSize / 2
            canvas.drawText(label, x - 18 * dp, y.coerceIn(half, height - half) + text.textSize / 3, text)
            return
        }
        val y = height - 16 * dp
        canvas.drawLine(at(0), y, at(STOPS - 1), y, track)
        canvas.drawLine(at(0), y, at(k), y, done)
        for (s in 0 until STOPS) canvas.drawCircle(at(s), y, 2 * dp, tick)
        val x = at(k)
        canvas.drawCircle(x, y, r, thumb)
        text.textAlign = Paint.Align.CENTER
        // Kept inside the bar at either end.
        val half = text.measureText(label) / 2
        canvas.drawText(label, x.coerceIn(half, width - half), y - 18 * dp, text)
    }

    companion object {
        const val LOG_MIN = -10.0
        const val LOG_MAX = 5.0
        val STOPS = (LOG_MAX - LOG_MIN).toInt() + 1

        fun label(v: Double): String {
            val unit = if (v <= 1.0) "cell" else "cells"
            return String.format(Locale.US, if (v < 1) "%.2g %s" else "%.0f %s", v, unit)
        }
    }
}

/** The camera's shutter, which takes a photo to measure: a white ring around a white disc, as camera apps draw it. */
class Shutter(ctx: Context) : View(ctx) {
    private val dp = ctx.resources.displayMetrics.density
    private val ring = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeWidth = 4 * dp; color = Color.WHITE }
    private val disc = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }
    private val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeWidth = 7 * dp; color = Color.argb(110, 0, 0, 0) }

    init {
        isClickable = true
        contentDescription = "Take a photo to measure"
    }

    override fun onDraw(canvas: Canvas) {
        val (cx, cy) = width / 2f to height / 2f
        val r = min(width, height) / 2f - 4 * dp
        canvas.drawCircle(cx, cy, r, edge)
        canvas.drawCircle(cx, cy, r, ring)
        disc.alpha = if (isPressed) 170 else 255
        canvas.drawCircle(cx, cy, r - 7 * dp, disc)
    }

    override fun drawableStateChanged() {
        super.drawableStateChanged()
        invalidate()
    }
}
