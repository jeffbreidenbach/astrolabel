package org.jab.astrolabe

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.SeekBar
import android.widget.TextView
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
    private var userTurn = 0f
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
 * The measured photo's color key, as the HTML plot's: a color wheel (direction and
 * size), the deviation in chart cells at full color, and a slider for
 * it, log scale from 2^-10 to 2^5 cells.
 */
class ColorKey(ctx: Context, private val onFull: (Double) -> Unit) : LinearLayout(ctx) {
    private val dp = ctx.resources.displayMetrics.density
    private val label = TextView(ctx).apply {
        setTextColor(Color.rgb(220, 220, 220))
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
        fontFeatureSettings = "tnum"
        gravity = Gravity.CENTER
    }
    private val slider = SeekBar(ctx).apply { max = STEPS }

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
        orientation = VERTICAL
        gravity = Gravity.CENTER_HORIZONTAL
        val pad = (8 * dp).toInt()
        setPadding(pad, pad, pad, pad / 2)
        background = android.graphics.drawable.GradientDrawable().apply {
            cornerRadius = 10 * dp
            setColor(Color.argb(184, 0, 0, 0))
        }
        addView(Wheel(ctx), LayoutParams((72 * dp).toInt(), (72 * dp).toInt()))
        addView(label, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT).apply { topMargin = (4 * dp).toInt() })
        addView(slider, LayoutParams((120 * dp).toInt(), LayoutParams.WRAP_CONTENT))
        slider.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(bar: SeekBar, p: Int, fromUser: Boolean) {
                if (!fromUser) return
                val v = Math.pow(2.0, LOG_MIN + p / 100.0)
                show(v)
                onFull(v)
            }
            override fun onStartTrackingTouch(bar: SeekBar) {}
            override fun onStopTrackingTouch(bar: SeekBar) {}
        })
    }

    private fun show(v: Double) {
        val unit = if (v <= 1.0) "cell" else "cells"
        label.text = String.format(Locale.US, if (v < 10) "%.2g %s" else "%.0f %s", v, unit)
    }

    /** Sets the scale (cells at full color, kept within the slider's range); returns it. */
    fun set(v: Double): Double {
        val c = v.coerceIn(Math.pow(2.0, LOG_MIN), Math.pow(2.0, LOG_MAX))
        slider.progress = Math.round((Math.log(c) / Math.log(2.0) - LOG_MIN) * 100).toInt()
        show(c)
        return c
    }

    companion object {
        // From a thousandth of a cell (a flat scan) to 32 cells (a curved
        // sheet strays far from one flat lattice).
        const val LOG_MIN = -10.0
        const val LOG_MAX = 5.0
        const val STEPS = ((LOG_MAX - LOG_MIN) * 100).toInt()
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
