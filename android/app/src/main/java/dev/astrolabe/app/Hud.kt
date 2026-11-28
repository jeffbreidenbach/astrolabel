package dev.astrolabe.app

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
 * The readout panel at the bottom of the screen. Four rows, each one line
 * high, so the panel never changes size:
 *
 *   ● Locked                         chart cells
 *   (1234.5, 678.9)                  ← the answer, large
 *   5.0 px/cell · tilt 12° · signal ▮▮▮▮▯
 *   1.0× · 9 ms tracking · 1/120 s ISO 130 · v0.14
 *
 * While searching, the large row says so, the next row says what to do, and
 * the header's right side carries the gesture help.
 * Digits are tabular, so numbers don't shift sideways as they change.
 */
class Hud(ctx: Context) : LinearLayout(ctx) {
    private val density = ctx.resources.displayMetrics.density
    private fun dp(v: Float) = (v * density).toInt()

    private fun row(sizeSp: Float, color: Int, bold: Boolean = false) = TextView(context).apply {
        setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp)
        setTextColor(color)
        typeface = Typeface.create("sans-serif", if (bold) Typeface.BOLD else Typeface.NORMAL)
        fontFeatureSettings = "tnum"
        maxLines = 1
        setSingleLine(true)
        ellipsize = TextUtils.TruncateAt.END
    }

    private val stateDot = row(14f, GREY, bold = true)
    private val stateText = row(14f, GREY, bold = true)
    private val unit = row(12f, DIM).apply { gravity = Gravity.END }
    private val main = row(30f, Color.WHITE, bold = true)
    private val detail = row(14f, SOFT)
    private val diag = row(11f, DIM)

    init {
        orientation = VERTICAL
        setPadding(dp(18f), dp(12f), dp(18f), dp(14f))
        background = GradientDrawable().apply {
            setColor(0xC8101214.toInt())
            cornerRadius = dp(18f).toFloat()
        }
        val header = LinearLayout(ctx).apply {
            orientation = HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            addView(stateDot)
            addView(stateText, LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f).apply { leftMargin = dp(6f) })
            addView(unit)
        }
        addView(header)
        addView(main, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT).apply { topMargin = dp(2f) })
        addView(detail, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT).apply { topMargin = dp(2f) })
        addView(diag, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT).apply { topMargin = dp(2f) })
        stateDot.text = "●"
    }

    private fun state(label: String, color: Int) {
        stateDot.setTextColor(color)
        stateText.setTextColor(color)
        stateText.text = label
    }

    fun locked(position: String, details: String, diagnostics: String) {
        state("Locked", GREEN)
        unit.text = "chart cells"
        main.text = position
        detail.setTextColor(SOFT)
        detail.text = details
        diag.text = diagnostics
    }

    /** The header says "Searching"; the large row stays empty (it keeps its
     *  height, so nothing jumps) until there is a position to show. */
    fun searching(hint: String, help: String, diagnostics: String) {
        state("Searching", AMBER)
        unit.text = help
        main.text = ""
        detail.setTextColor(AMBER)
        detail.text = hint
        diag.text = diagnostics
    }

    fun message(title: String, body: String) {
        state(title, GREY)
        unit.text = ""
        main.text = ""
        detail.setTextColor(Color.WHITE)
        detail.text = body
        diag.text = ""
    }

    companion object {
        val GREEN = Color.rgb(80, 220, 120)
        val AMBER = Color.rgb(255, 196, 70)
        val GREY = Color.rgb(170, 170, 170)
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
