package org.jab.astrolabe

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.widget.LinearLayout
import android.widget.TextView

/**
 * The readout: one slim pill, one line.
 *
 *   ● Locked  (1234.5, 678.9)  ▮▮▮▮▯   9 ms · v0.32
 *   ● Searching  Cannot see chart       18 ms · v0.32
 *
 * The state and its dot are green when locked and amber while searching; the
 * trailing gray text is for checking the build and speed. Digits are tabular,
 * so numbers don't shift sideways as they change.
 */
class Hud(ctx: Context) : LinearLayout(ctx) {
    private val density = ctx.resources.displayMetrics.density
    private fun dp(v: Float) = (v * density).toInt()

    private fun label(sizeSp: Float, color: Int, bold: Boolean = false) = TextView(context).apply {
        setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp)
        setTextColor(color)
        typeface = Typeface.create("sans-serif", if (bold) Typeface.BOLD else Typeface.NORMAL)
        fontFeatureSettings = "tnum"
        maxLines = 1
        setSingleLine(true)
        ellipsize = TextUtils.TruncateAt.END
    }

    private val stateText = label(14f, GRAY, bold = true)
    private val main = label(17f, Color.WHITE, bold = true)
    private val bars = label(13f, GREEN)
    private val diag = label(11f, DIM)

    init {
        orientation = HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(16f), dp(9f), dp(16f), dp(9f))
        background = GradientDrawable().apply {
            setColor(0xD0101214.toInt())
            cornerRadius = dp(22f).toFloat()
        }
        fun gap(v: TextView, left: Float) = addView(v, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT).apply { leftMargin = dp(left) })
        addView(stateText)
        gap(main, 10f)
        gap(bars, 10f)
        gap(diag, 12f)
    }

    /** The diagnostics row; none (and no gap) when empty. */
    private fun setDiag(t: String) {
        diag.text = t
        diag.visibility = if (t.isEmpty()) GONE else VISIBLE
    }

    private fun state(label: String, color: Int) {
        stateText.visibility = VISIBLE
        stateText.setTextColor(color)
        stateText.text = "● $label"
    }

    fun locked(position: String, confidence: Double, diagnostics: String) {
        state("Locked", GREEN)
        main.setTextColor(Color.WHITE)
        main.setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
        main.text = position
        bars.text = signalBars(confidence)
        bars.visibility = VISIBLE
        setDiag(diagnostics)
    }

    fun searching(hint: String, diagnostics: String) {
        state("Searching", AMBER)
        main.setTextColor(SOFT)
        main.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        main.text = hint
        bars.visibility = GONE
        setDiag(diagnostics)
    }

    /** A plain line, no state (a measured photo's cell count and RMS). */
    fun plain(body: String, diagnostics: String) {
        stateText.visibility = GONE
        main.setTextColor(Color.WHITE)
        main.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        main.text = body
        bars.visibility = GONE
        setDiag(diagnostics)
    }

    fun message(title: String, body: String) {
        state(title, GRAY)
        main.setTextColor(Color.WHITE)
        main.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        main.text = body
        bars.visibility = GONE
        setDiag("")
    }

    companion object {
        val GREEN = Color.rgb(80, 220, 120)
        val AMBER = Color.rgb(255, 196, 70)
        val GRAY = Color.rgb(170, 170, 170)
        val SOFT = Color.rgb(200, 200, 200)
        val DIM = Color.rgb(130, 130, 130)

        /** Five-step meter for decode confidence (acceptance needs 1.5). */
        fun signalBars(confidence: Double): String {
            val n = when {
                confidence >= 8.0 -> 5
                confidence >= 5.0 -> 4
                confidence >= 3.0 -> 3
                confidence >= 2.0 -> 2
                else -> 1
            }
            return "▮".repeat(n) + "▯".repeat(5 - n)
        }
    }
}
