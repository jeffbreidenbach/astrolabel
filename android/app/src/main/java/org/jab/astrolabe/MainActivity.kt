package org.jab.astrolabe

import android.Manifest
import android.annotation.SuppressLint
import android.content.pm.PackageManager
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.CaptureResult
import android.hardware.camera2.TotalCaptureResult
import android.os.Bundle
import android.os.SystemClock
import android.util.Size
import android.view.GestureDetector
import android.view.Gravity
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.View
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.camera2.interop.cameraCharacteristics
import androidx.camera.camera2.interop.Camera2Interop
import androidx.camera.camera2.interop.ExperimentalCamera2Interop
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.FocusMeteringAction
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import java.util.Locale
import java.util.concurrent.Executors
import kotlin.math.roundToInt

class MainActivity : ComponentActivity() {

    /* Addresses are decoded and shown in chart cells. */

    /** Shown in the diagnostics row so it's obvious which build is on the phone. */
    private val versionLine: String by lazy {
        "v" + packageManager.getPackageInfo(packageName, 0).versionName
    }

    /*
     * Adaptive decode region. The decoder reads a center square sized to hold
     * ~targetCells cells (from the last measured cell size), shrunk to
     * outSide px so it always sees ~8 px per cell and costs the same at any
     * zoom. Until something locks on, it cycles through searchCrops, which
     * between them cover ~3.5–57 frame px per cell.
     *
     * Only accepted fixes set the cell size. A rejected frame's lattice can be
     * moiré (a screen's pixel grid aliases into false 6–20 px "cells"), so its
     * size is only a guess, tried for guessFrames frames. After a lock is lost
     * the last good size is kept for holdSizeMs, then tried on every other
     * search frame for a while, since the camera is usually still near it.
     */
    private val targetCells = 35.0
    private val holdSizeNs = 700_000_000L
    private val rememberSizeNs = 5_000_000_000L
    private val guessFrames = 2
    private val outSide = 280
    private val searchCrops = intArrayOf(176, 440, 1080)

    /** The code needs 13 cells along each chart axis; at an arbitrary angle
     *  that means ~19 cells across the square. */
    private val minCells = 19.0

    /** A lock is shown for this long after the last accepted frame, so a single
     *  missed frame doesn't make the overlay and text flicker. */
    private val holdMs = 600L

    /** While unlocked, the status text changes at most this often. */
    private val searchTextPeriodMs = 1000L

    // Analysis-thread state.
    private var goodCellPx: Double? = null
    private var lastGoodNs = 0L
    private var guessCellPx: Double? = null
    private var guessLeft = 0
    private var searchIdx = 0
    private var altFrame = false

    // Camera facts, written from camera callbacks, read on the analysis thread.
    /** Lens focal length divided by the sensor's physical width (both mm). */
    @Volatile private var focalPerSensorWidth = 0.0

    // Exposure the camera reports for each frame (shown in the diagnostics row).
    @Volatile private var frameExposureNs = 0L
    @Volatile private var frameIso = 0


    // Tracking (analysis thread): the last accepted fix and the chart
    // velocity (cells/frame) of the point under the frame center. The UI
    // thread resets track when the camera is unbound; read it once per frame.
    @Volatile private var track: Fix? = null
    private var trackVel = 0.0 to 0.0
    private var trackMisses = 0

    // UI-thread state.
    private var lastLock: Fix? = null
    private var lastLockAt = 0L
    private var lastLockCrop = 0
    private var lastSearchTextAt = 0L
    private val hintVotes = HashMap<String, Int>()
    private var msAvg = 0.0

    private lateinit var previewView: PreviewView
    private lateinit var reticle: Reticle
    private lateinit var hud: Hud
    private lateinit var cameraBox: FrameLayout
    private lateinit var chartView: ChartView
    private lateinit var chartThumb: ChartThumb
    private lateinit var sightButton: SightTile
    private lateinit var chartOverlay: ChartOverlay
    private lateinit var clearButton: android.widget.TextView
    private lateinit var menuButton: android.widget.TextView
    private lateinit var measureView: MeasureView
    private lateinit var shutter: Shutter
    private lateinit var colorKey: ColorKey
    private val paintExecutor = Executors.newSingleThreadExecutor()
    private val paintBusy = java.util.concurrent.atomic.AtomicBoolean(false)
    /** Frame copy the paint thread has finished with, reused for the next. */
    private val spare = java.util.concurrent.atomic.AtomicReference<ChartPainter.Planes?>(null)
    @Volatile private var lastPaintMs = 0.0
    @Volatile private var lastPaintPx = 0
    @Volatile private var lastRings = "-"
    /**
     * Farthest the map is painted from a fix (cells): beyond, the homography
     * drifts, and a paint's weight there is a quarter of the center's. It
     * also bounds a paint's size (a 6 px chart seen whole is 300+ cells
     * across, millions of map pixels).
     */
    private val fullPaintCells = 100.0
    /**
     * Fix View (the camera; fixes paint the chart), Chart View (the chart
     * rebuilt from what the camera saw; camera off) or Measure (the camera;
     * each frame's cells and their deviations from the lattice, no paint).
     */
    private enum class Screen { FIX, CHART, MEASURE }
    @Volatile private var screen = Screen.FIX
    private val mapMode get() = screen == Screen.CHART
    /** The chart cell last under the crosshair while locked (for the chart view's marker). */
    private var lastMark: Pair<Double, Double>? = null
    /** Region last painted (frame-pixel quads) and when, for the Sight view. */
    private var camera: Camera? = null
    private val analysisExecutor = Executors.newSingleThreadExecutor()
    private var analysis: ImageAnalysis? = null

    private val permission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) startCamera() else hud.message("No camera", "Camera permission is required.")
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Telemetry.version = versionLine
        // Diagnostics (telemetry log, frame and chart captures) only in debug builds.
        Telemetry.enabled = (applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE) != 0
        // Every accepted fix's cell reads, for measuring the payload channel:
        // `adb exec-out run-as org.jab.astrolabe.debug cat files/cells.bin`.
        if (Telemetry.enabled) AstrolabeDecoder.recordCells(java.io.File(filesDir, "cells.bin").path)
        previewView = PreviewView(this).apply { scaleType = PreviewView.ScaleType.FILL_CENTER }
        reticle = Reticle(this)
        hud = Hud(this).apply {
            searching("Point at a chart", versionLine)
            // For tuning (debug builds): a long press saves the next 20 camera frames.
            if (Telemetry.enabled) setOnLongClickListener {
                captureLeft = 20; captureNext = 0L
                android.widget.Toast.makeText(this@MainActivity, "Saving 20 frames…", android.widget.Toast.LENGTH_SHORT).show()
                true
            }
        }
        chartView = ChartView(this)
        chartOverlay = ChartOverlay(this)
        measureView = MeasureView(this)
        shutter = Shutter(this).apply { setOnClickListener { takeMeasurePhoto() } }
        cameraBox = FrameLayout(this).apply {
            addView(previewView)
            addView(measureView)
            addView(chartOverlay)
            addView(reticle)
        }
        val dp = resources.displayMetrics.density
        // Most of the time is spent in Sight, putting pieces together; the
        // chart is what you look at afterwards. So Sight carries a small live
        // picture of the chart (progress at a glance), and a tap on it opens
        // the chart; the chart has a plain way back (button or Back).
        chartThumb = ChartThumb(this).apply {
            setOnClickListener { show(Screen.CHART) }
            onEmptyChanged = { showClear() }
        }
        sightButton = SightTile(this).apply { setOnClickListener { show(Screen.FIX) } }
        chartView.onTurn = { sightButton.turn = it }
        // The rest is rarely needed: a small menu in Fix View's free corner.
        menuButton = pill("⋮") { openMenu() }.apply {
            textSize = 20f
            typeface = android.graphics.Typeface.DEFAULT_BOLD
            contentDescription = "Menu"
            setPadding((12 * dp).toInt(), (2 * dp).toInt(), (12 * dp).toInt(), (4 * dp).toInt())
        }
        colorKey = ColorKey(this) { measureFull = it; measureView.full = it }
        linkChip = pill("") { openPayload() }.apply {
            // As the camera app shows a QR code's link: one line, tap to open.
            textSize = 15f
            isSingleLine = true
            ellipsize = android.text.TextUtils.TruncateAt.MIDDLE
            maxWidth = (300 * dp).toInt()
            background = android.graphics.drawable.GradientDrawable().apply {
                cornerRadius = 22 * dp
                setColor(Color.argb(235, 250, 250, 252))
            }
            setTextColor(Color.rgb(26, 80, 200))
            setPadding((16 * dp).toInt(), (10 * dp).toInt(), (16 * dp).toInt(), (10 * dp).toInt())
            visibility = View.GONE
        }
        // Clear is the one destructive control: beside the chart thumbnail,
        // which shows what it erases, and red and bold. It is in Fix View, as
        // moving to another chart needs it there, and turns into Undo until
        // the next paint lands in the chart.
        clearButton = pill("Clear") { onClearTapped() }.apply {
            // Near-white text on a deep red fill: red text on dark is hard to
            // read, but a red button still reads as the destructive one.
            setTextColor(Color.rgb(255, 228, 225))
            typeface = android.graphics.Typeface.DEFAULT_BOLD
            background = android.graphics.drawable.GradientDrawable().apply {
                cornerRadius = 18 * dp
                setColor(Color.argb(235, 150, 24, 24))
                setStroke((1.5f * dp).toInt(), CLEAR_RED)
            }
        }
        val root = FrameLayout(this).apply {
            // The camera stays live underneath (hiding it could stall CameraX);
            // in map mode the opaque map covers it.
            addView(cameraBox)
            addView(chartView)
            val m = (10 * dp).toInt()
            addView(hud)
            buttons = android.widget.LinearLayout(this@MainActivity).apply {
                orientation = android.widget.LinearLayout.HORIZONTAL
                addView(chartThumb, android.widget.LinearLayout.LayoutParams((104 * dp).toInt(), (104 * dp).toInt()))
                addView(sightButton, android.widget.LinearLayout.LayoutParams((104 * dp).toInt(), (104 * dp).toInt()))
                addView(clearButton, android.widget.LinearLayout.LayoutParams(
                    android.widget.LinearLayout.LayoutParams.WRAP_CONTENT, android.widget.LinearLayout.LayoutParams.WRAP_CONTENT).apply {
                    leftMargin = m; gravity = Gravity.TOP
                })
            }
            addView(buttons)
            addView(menuButton)
            addView(colorKey)
            addView(shutter, FrameLayout.LayoutParams((68 * dp).toInt(), (68 * dp).toInt(), Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL))
            addView(linkChip, FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL))
        }
        setContentView(root)
        // The app draws edge to edge: keep controls clear of the system bars
        // and cutouts, which move to the sides in landscape.
        root.setOnApplyWindowInsetsListener { _, insets ->
            val b = insets.getInsets(android.view.WindowInsets.Type.systemBars() or android.view.WindowInsets.Type.displayCutout())
            arrange(b.left, b.top, b.right, b.bottom)
            insets
        }
        arrange(0, (30 * dp).toInt(), 0, 0)
        onBackPressedDispatcher.addCallback(this, backToSight)
        // Every launch starts with the overlay off; it is not remembered.
        setOverlay(false)
        show(savedInstanceState?.getString("screen")?.let { n -> Screen.values().find { it.name == n } } ?: Screen.FIX)
        hud.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> hudBottomWatch?.invoke() }
        installGestures()

        if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            startCamera()
        } else {
            permission.launch(Manifest.permission.CAMERA)
        }
    }

    /** Back: from a measured photo to Measure's camera, else to Fix View. */
    private val backToSight = object : androidx.activity.OnBackPressedCallback(false) {
        override fun handleOnBackPressed() = if (measured != null) showMeasured(null) else show(Screen.FIX)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString("screen", screen.name)
    }

    /**
     * Places the HUD pill, buttons and the map's free area for the system
     * insets (px), which move to the sides in landscape. The pill sits at the
     * bottom center in both orientations; the map stays clear of it.
     */
    private fun arrange(left: Int, top: Int, right: Int, bottom: Int) {
        val dp = resources.displayMetrics.density
        val m = (10 * dp).toInt()
        hud.layoutParams = FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL).apply {
            setMargins(m + left, m, m + right, m + bottom)
        }
        buttons.layoutParams = FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.TOP or Gravity.START).apply {
            setMargins(m + left, m + top, m, m)
        }
        menuButton.layoutParams = FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.TOP or Gravity.END).apply {
            setMargins(m, m + top, m + right, m)
        }
        colorKey.layoutParams = FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM or Gravity.START).apply {
            setMargins(m + left, m, m, m + bottom)
        }
        chartView.topInset = top + (54 * dp).toInt()
        chartView.leftInset = left
        chartView.rightInset = right
        hudBottomWatch = {
            chartView.bottomInset = if (hud.visibility == View.VISIBLE) (hud.parent as View).height - hud.top else bottom
            // The link chip and Measure's color key sit just above the HUD pill.
            val above = (hud.parent as View).height - hud.top + (8 * dp).toInt()
            for (v in arrayOf<View>(linkChip, colorKey, shutter)) (v.layoutParams as? FrameLayout.LayoutParams)?.let { lp ->
                if (lp.bottomMargin != above) {
                    lp.bottomMargin = above
                    v.layoutParams = lp
                }
            }
        }
        hudBottomWatch?.invoke()
        chartView.invalidate()
    }

    private var hudBottomWatch: (() -> Unit)? = null
    /** UI thread: the button offers Undo. */
    private var undoPending = false
    /**
     * Paint thread: a clear can still be undone, until the next paint lands
     * (undoing then would discard that paint too).
     */
    private val undoArmed = java.util.concurrent.atomic.AtomicBoolean(false)
    /** Counts clears and undos, so a payload asked for before one is dropped. */
    @Volatile private var clears = 0

    private fun endUndo() {
        undoPending = false
        clearButton.text = "Clear"
        showClear()
    }

    /** Clear shows in Fix View once there is a chart to clear (or an Undo to offer). */
    private fun showClear() {
        val on = screen == Screen.FIX && (undoPending || !chartThumb.empty)
        clearButton.visibility = if (on) View.VISIBLE else View.GONE
    }

    /** Clears the chart and the payload; the button then offers Undo until the next paint. */
    private fun onClearTapped() {
        clears++
        if (undoPending) {
            // Paints run on the paint thread, so this undo is exactly the
            // clear's, unless a paint landed first (then Undo is already gone).
            paintExecutor.execute {
                if (undoArmed.getAndSet(false)) ChartPainter.undoClear()
                TileCache.refresh()
                runOnUiThread(::redrawChart)
            }
            endUndo()
        } else {
            paintExecutor.execute {
                ChartPainter.clear()
                undoArmed.set(true)
                runOnUiThread(::redrawChart)
            }
            payload = null
            linkChip.visibility = View.GONE
            clearButton.text = "Undo"
            undoPending = true
            showClear()
        }
    }
    private fun redrawChart() {
        chartView.invalidate()
        chartThumb.invalidate()
    }

    /**
     * The chart drawn over the camera (pieces in place, gaps where they are)
     * helps put a puzzle together but distracts on an intact chart: off
     * until turned on in the menu.
     */
    private fun setOverlay(on: Boolean) {
        chartOverlay.wanted = on
    }

    /** The version, and a link to the sample charts' release page (which says how to print them). */
    private fun showAbout() {
        val dp = resources.displayMetrics.density
        val text = android.text.SpannableStringBuilder(versionLine + "\n\n")
        val start = text.length
        text.append("Sample charts to print")
        text.setSpan(android.text.style.URLSpan(SAMPLE_CHARTS_URL), start, text.length, android.text.Spannable.SPAN_EXCLUSIVE_EXCLUSIVE)
        val body = android.widget.TextView(this).apply {
            this.text = text
            textSize = 16f
            movementMethod = android.text.method.LinkMovementMethod.getInstance()
            setPadding((24 * dp).toInt(), (16 * dp).toInt(), (24 * dp).toInt(), 0)
        }
        android.app.AlertDialog.Builder(this)
            .setTitle("Astrolabe")
            .setView(body)
            .setPositiveButton("OK", null)
            .show()
    }

    private fun openMenu() {
        val menu = android.widget.PopupMenu(this, menuButton)
        menu.menu.add(0, 1, 0, "Overlay").apply { isCheckable = true; isChecked = chartOverlay.wanted }
        menu.menu.add(0, 2, 1, "Measure")
        menu.menu.add(0, 3, 2, "About")
        menu.setOnMenuItemClickListener { item ->
            when (item.itemId) {
                1 -> setOverlay(!chartOverlay.wanted)
                2 -> show(Screen.MEASURE)
                3 -> showAbout()
            }
            true
        }
        menu.show()
    }

    private lateinit var buttons: android.widget.LinearLayout

    private val CLEAR_RED = Color.rgb(255, 110, 100)

    private fun pill(label: String, onTap: () -> Unit) = android.widget.TextView(this).apply {
        text = label
        setTextColor(Color.WHITE)
        textSize = 14f
        val dp = resources.displayMetrics.density
        setPadding((14 * dp).toInt(), (8 * dp).toInt(), (14 * dp).toInt(), (8 * dp).toInt())
        background = android.graphics.drawable.GradientDrawable().apply {
            cornerRadius = 18 * dp
            setColor(Color.argb(170, 20, 28, 60))
            setStroke((1 * dp).toInt(), Color.argb(120, 255, 255, 255))
        }
        setOnClickListener { onTap() }
    }

    /**
     * Chart View: the rebuilt chart covers the screen, and the camera is off
     * (see [bindCamera]). Fix View and Measure: the camera view. Chart View
     * and Measure go back to Fix View by the astrolabe tile or Back.
     */
    private fun show(to: Screen) {
        val from = screen
        screen = to
        val map = to == Screen.CHART
        val fix = to == Screen.FIX
        val measure = to == Screen.MEASURE
        chartView.visibility = if (map) View.VISIBLE else View.GONE
        chartThumb.visibility = if (fix) View.VISIBLE else View.GONE
        sightButton.visibility = if (fix) View.GONE else View.VISIBLE
        menuButton.visibility = if (fix) View.VISIBLE else View.GONE
        showClear()
        if (!fix) linkChip.visibility = View.GONE
        // Measure: the camera, crosshair and status line to aim, and the
        // shutter; then the photo's plot. No overlay, no paint.
        chartOverlay.visibility = if (measure) View.GONE else View.VISIBLE
        // Measure frames the preview as the photo, which shows whole.
        previewView.scaleType = if (measure) PreviewView.ScaleType.FIT_CENTER else PreviewView.ScaleType.FILL_CENTER
        if (measure != (from == Screen.MEASURE)) {
            measureSeq++
            measuring = false
            measureFull = Double.NaN
            lastLock = null
            hud.searching("Point at a chart", versionLine)
            showMeasured(null)
        } else showMeasured(measured)
        backToSight.isEnabled = !fix
        // The readout is about what the camera sees: Sight only.
        hud.visibility = if (map) View.GONE else View.VISIBLE
        if (map) {
            chartView.last = lastMark
            lastLock = null
            chartView.update(null, false, 0, 0, 0, Long.MAX_VALUE / 2)
        }
        hudBottomWatch?.invoke()
        // The camera is off in Chart View; Measure adds the still camera.
        if (map || from == Screen.CHART || measure != (from == Screen.MEASURE)) bindCamera()
        else track = null
    }

    /*
     * Measure. The shutter takes a full-resolution photo, which is measured
     * by itself: its cells, and each one's deviation from the projective
     * lattice that best fits them all. The result shows the photo itself
     * under the plot, to pan, zoom and turn; Back returns to the camera.
     */
    /** UI thread: the photo measured and on screen, or null (the camera). */
    @Volatile private var measured: MeasuredFrame? = null
    /** UI thread: a photo is being taken or measured. */
    @Volatile private var measuring = false
    /** Counts entries to and exits from Measure, so a late photo is dropped. */
    private var measureSeq = 0
    /** Deviation (px) at full color: 2 × RMS of the first photo measured, then the slider's. */
    private var measureFull = Double.NaN
    private val measureExecutor = Executors.newSingleThreadExecutor()
    private var imageCapture: androidx.camera.core.ImageCapture? = null

    /** Shows the measured photo [m], or (null) Measure's camera; also Measure's controls. */
    private fun showMeasured(m: MeasuredFrame?) {
        val measure = screen == Screen.MEASURE
        measured = if (measure) m else null
        val result = measure && m != null
        measureView.show(if (result) m else null)
        measureView.visibility = if (result) View.VISIBLE else View.GONE
        colorKey.visibility = if (result && m.result != null) View.VISIBLE else View.GONE
        shutter.visibility = if (measure && !result && !measuring) View.VISIBLE else View.GONE
        reticle.visibility = if (result) View.GONE else View.VISIBLE
        if (measure && !result && !measuring) {
            lastLock = null
            hud.searching("Point at a chart", versionLine)
        }
    }

    private fun takeMeasurePhoto() {
        val capture = imageCapture ?: return
        if (measuring || screen != Screen.MEASURE) return
        measuring = true
        shutter.visibility = View.GONE
        hud.plain("Measuring…", versionLine)
        val seq = measureSeq
        val t0 = SystemClock.elapsedRealtimeNanos()
        capture.takePicture(measureExecutor, object : androidx.camera.core.ImageCapture.OnImageCapturedCallback() {
            override fun onCaptureSuccess(image: androidx.camera.core.ImageProxy) {
                val rotation = image.imageInfo.rotationDegrees
                val jpeg = try {
                    val b = image.planes[0].buffer.duplicate().apply { rewind() }
                    ByteArray(b.remaining()).also { b.get(it) }
                } finally {
                    image.close()
                }
                val shot = (SystemClock.elapsedRealtimeNanos() - t0) / 1e6
                val bmp = android.graphics.BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size)
                if (bmp == null) {
                    runOnUiThread { photoFailed(seq, "Cannot read the photo") }
                    return
                }
                val (w, h) = bmp.width to bmp.height
                val luma = ByteArray(w * h)
                val row = IntArray(w)
                for (y in 0 until h) {
                    bmp.getPixels(row, 0, w, 0, y, w, 1)
                    for (x in 0 until w) {
                        val c = row[x]
                        luma[y * w + x] = ((299 * ((c shr 16) and 0xFF) + 587 * ((c shr 8) and 0xFF) + 114 * (c and 0xFF) + 500) / 1000).toByte()
                    }
                }
                val m0 = SystemClock.elapsedRealtimeNanos()
                val result = AstrolabeDecoder.measure(luma, w, h)
                val ms = (SystemClock.elapsedRealtimeNanos() - m0) / 1e6
                if (Telemetry.enabled) Telemetry.line(filesDir, String.format(Locale.US,
                    "measure photo %dx%d jpeg %d shot %.0f ms cells %d cellpx %.2f rms %.4f ms %.1f",
                    w, h, jpeg.size, shot, result?.count ?: 0, result?.cellPx ?: 0.0, result?.rms ?: 0.0, ms))
                val m = MeasuredFrame(Frame(w, h, rotation), bmp, result, ms)
                runOnUiThread { onMeasured(seq, m) }
            }

            override fun onError(e: androidx.camera.core.ImageCaptureException) {
                runOnUiThread { photoFailed(seq, "Photo failed") }
            }
        })
    }

    private fun photoFailed(seq: Int, why: String) {
        if (seq != measureSeq) return
        measuring = false
        showMeasured(null)
        hud.message(why, "")
    }

    private fun onMeasured(seq: Int, m: MeasuredFrame) {
        if (seq != measureSeq || screen != Screen.MEASURE) return
        measuring = false
        val r = m.result
        if (r != null && measureFull.isNaN()) measureFull = colorKey.set(2 * r.rms)
        if (!measureFull.isNaN()) measureView.full = measureFull
        showMeasured(m)
        val diagnostics = String.format(Locale.US, "%d×%d · %.1f s · %s", m.frame.w, m.frame.h, m.ms / 1000, versionLine)
        if (r == null) hud.plain("No fix in this photo", diagnostics)
        else hud.plain(String.format(Locale.US, "%,d cells · RMS %.3f px · %.3f cell", r.count, r.rms, r.rms / r.cellPx), diagnostics)
    }

    /** Pinch zooms the camera (so the decoder sees the zoomed frames too); a tap refocuses there. */
    @SuppressLint("ClickableViewAccessibility")
    private fun installGestures() {
        val scale = ScaleGestureDetector(this, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
            override fun onScale(detector: ScaleGestureDetector): Boolean {
                val cam = camera ?: return false
                val zs = cam.cameraInfo.zoomState.value ?: return false
                val ratio = (zs.zoomRatio * detector.scaleFactor).coerceIn(zs.minZoomRatio, zs.maxZoomRatio)
                cam.cameraControl.setZoomRatio(ratio)
                return true
            }
        })
        val tap = GestureDetector(this, object : GestureDetector.SimpleOnGestureListener() {
            override fun onSingleTapUp(e: MotionEvent): Boolean {
                focusAt(e.x, e.y)
                return true
            }
        })
        previewView.setOnTouchListener { _, event ->
            scale.onTouchEvent(event)
            if (!scale.isInProgress) tap.onTouchEvent(event)
            true
        }
        // On the map, gestures move the map (ChartView); a tap refocuses the camera center.
        chartView.onTap = { focusAt(previewView.width / 2f, previewView.height / 2f) }
    }

    private fun focusAt(x: Float, y: Float) {
        val cam = camera ?: return
        val point = previewView.meteringPointFactory.createPoint(x, y)
        cam.cameraControl.startFocusAndMetering(FocusMeteringAction.Builder(point).build())
    }

    private fun readCameraFacts(cam: Camera) {
        val info = cam.cameraInfo.cameraCharacteristics
        val f = info.get(CameraCharacteristics.LENS_INFO_AVAILABLE_FOCAL_LENGTHS)?.firstOrNull()
        val sensor = info.get(CameraCharacteristics.SENSOR_INFO_PHYSICAL_SIZE)
        if (f != null && sensor != null && sensor.width > 0f) focalPerSensorWidth = f.toDouble() / sensor.width
    }

    /**
     * Records the exposure of every frame the camera produces (telemetry).
     * CameraX 1.7 deprecates the Extender for its SessionConfig API; moving
     * the whole camera binding to that is not worth it for a log line.
     */
    @Suppress("DEPRECATION")
    @androidx.annotation.OptIn(markerClass = [ExperimentalCamera2Interop::class])
    private fun watchExposure(builder: ImageAnalysis.Builder) {
        Camera2Interop.Extender(builder).setSessionCaptureCallback(object : CameraCaptureSession.CaptureCallback() {
            override fun onCaptureCompleted(session: CameraCaptureSession, request: CaptureRequest, result: TotalCaptureResult) {
                frameExposureNs = result.get(CaptureResult.SENSOR_EXPOSURE_TIME) ?: 0L
                frameIso = result.get(CaptureResult.SENSOR_SENSITIVITY) ?: 0
            }
        })
    }

    private fun startCamera() {
        val future = ProcessCameraProvider.getInstance(this)
        future.addListener({
            // The activity may be gone (rotated, finished) before the provider is ready.
            if (lifecycle.currentState == Lifecycle.State.DESTROYED) return@addListener
            val provider = future.get()
            // 4:3, the whole sensor, as Measure's photos: in Measure the
            // preview shows the whole of it, framed as the photo will be.
            val preview = Preview.Builder()
                .setResolutionSelector(ResolutionSelector.Builder()
                    .setAspectRatioStrategy(androidx.camera.core.resolutionselector.AspectRatioStrategy.RATIO_4_3_FALLBACK_AUTO_STRATEGY)
                    .build())
                .build().also { it.surfaceProvider = previewView.surfaceProvider }
            // Full-HD analysis frames; the decoder reads an adaptive center square.
            val analysisBuilder = ImageAnalysis.Builder()
                .setResolutionSelector(
                    ResolutionSelector.Builder()
                        .setResolutionStrategy(ResolutionStrategy(Size(1920, 1080),
                            ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER))
                        .build())
                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                .setOutputImageFormat(ImageAnalysis.OUTPUT_IMAGE_FORMAT_YUV_420_888)
            watchExposure(analysisBuilder)
            val analysis = analysisBuilder.build()
            this.analysis = analysis
            analysis.setAnalyzer(analysisExecutor) { image ->
                // Measure, once the shutter is pressed: nothing to aim.
                if (screen == Screen.MEASURE && (measuring || measured != null)) {
                    image.close()
                    return@setAnalyzer
                }
                val t0 = SystemClock.elapsedRealtimeNanos()
                val rotation = image.imageInfo.rotationDegrees
                val (sw, sh) = image.width to image.height // sensor orientation
                val maxSide = minOf(sw, sh)
                // ~targetCells cells, in 16 px steps so the region doesn't breathe.
                fun cropFor(px: Double) = ((targetCells * px) / 16.0).roundToInt() * 16
                val sinceGood = t0 - lastGoodNs
                val good = goodCellPx
                altFrame = !altFrame
                var fromCycle = false
                val crop = when {
                    good != null && sinceGood < holdSizeNs -> cropFor(good)
                    guessCellPx != null && guessLeft > 0 -> { guessLeft--; cropFor(guessCellPx!!) }
                    good != null && sinceGood < rememberSizeNs && altFrame -> cropFor(good)
                    else -> { fromCycle = true; searchCrops[searchIdx++ % searchCrops.size] }
                }.coerceIn(64, maxSide)
                val zoom = camera?.cameraInfo?.zoomState?.value?.zoomRatio ?: 1f
                // Digital zoom crops the sensor, which lengthens the effective focal length.
                val fPx = focalPerSensorWidth * sw * zoom
                val prior = track?.let { predictPrior(it) }
                val hadPrior = prior != null
                // Decode at the frame center: what's under the crosshair is
                // what gets charted (the camera runs only in Sight).
                val center = (sw - 1) / 2.0 to (sh - 1) / 2.0
                var paintMs = 0.0
                val (code, fix) = try {
                    // pitchMm = 1: the pose's distances come out in cells (only tilt is shown).
                    val result = AstrolabeDecoder.decode(image, crop = crop, cx = center.first, cy = center.second, outSide = outSide, fPx = fPx, pitchMm = 1.0, prior = prior)
                    val f = result.second
                    // Only accepted fixes paint: rejected ones are nearly all
                    // garbage and would hold the paint thread from good frames.
                    if (f != null && f.accepted && f.cellPx > 0) {
                        // Paint the decoded square onto the map (it's where the homography is best).
                        val p0 = SystemClock.elapsedRealtimeNanos()
                        // Paint the whole camera view on the paint thread, from a
                        // copy of the frame; skip this fix if it is still busy.
                        // Measure aims only: it paints nothing.
                        if (screen == Screen.FIX && paintBusy.compareAndSet(false, true)) {
                            val planes = ChartPainter.snapshot(image, spare.getAndSet(null))
                            try {
                                paintExecutor.execute {
                                    val q0 = SystemClock.elapsedRealtimeNanos()
                                    val po = DoubleArray(7)
                                    lastPaintPx = ChartPainter.paint(planes, f.h, f.x, f.y, fullPaintCells, po)
                                    // A paint landed: a clear can no longer be undone.
                                    if (lastPaintPx > 0 && undoArmed.getAndSet(false)) runOnUiThread { if (undoPending) endUndo() }
                                    if (Telemetry.enabled) {
                                        Telemetry.line(filesDir, String.format(Locale.US,
                                            "paint fix %.1f,%.1f cellpx %.2f conf %.2f blocks %.0f seed %.2f,%.2f wrote %.1f,%.1f..%.1f,%.1f px %d",
                                            f.x, f.y, f.cellPx, f.confidence, po[0], po[1], po[2], po[3], po[4], po[5], po[6], lastPaintPx))
                                        ChartPainter.rings()?.let { r -> lastRings = r.take(15).joinToString(",") }
                                    }
                                    lastPaintMs = (SystemClock.elapsedRealtimeNanos() - q0) / 1e6
                                    // Rebuild changed tiles here, not on the UI thread.
                                    TileCache.refresh()
                                    spare.set(planes)
                                    paintBusy.set(false)
                                }
                            } catch (e: java.util.concurrent.RejectedExecutionException) {
                                // The activity is being destroyed: drop this paint.
                                spare.set(planes)
                                paintBusy.set(false)
                            }
                        }
                        paintMs = (SystemClock.elapsedRealtimeNanos() - p0) / 1e6
                    }
                    result
                } finally {
                    maybeCapture(image, null)
                    image.close()
                }
                updateTrack(fix)
                if (fix != null && fix.accepted && fix.cellPx in 2.0..200.0) {
                    val recent = good != null && sinceGood < holdSizeNs
                    goodCellPx = if (recent) 0.5 * good + 0.5 * fix.cellPx else fix.cellPx
                    lastGoodNs = t0
                    guessCellPx = null; guessLeft = 0
                } else if (fromCycle && fix != null && fix.cellPx in 2.0..200.0) {
                    // An unconfirmed lattice from a search crop: worth a couple of frames.
                    guessCellPx = fix.cellPx; guessLeft = guessFrames
                }
                val ms = (SystemClock.elapsedRealtimeNanos() - t0) / 1e6
                // One line per frame for offline analysis (adb logcat -s AstrolabeFrame).
                if (Telemetry.enabled) Telemetry.line(filesDir, String.format(Locale.US,
                    "code %d crop %d prior %d cellpx %.2f conf %.2f acc %d trk %d tilt %.0f x %.1f y %.1f ms %.1f paint %.1f bgpaint %.1f px %d rings %s at %.0f,%.0f exp %d iso %d zoom %.2f",
                    code, crop, if (hadPrior) 1 else 0, fix?.cellPx ?: 0.0, fix?.confidence ?: 0.0,
                    if (fix?.accepted == true) 1 else 0, if (fix?.tracked == true) 1 else 0,
                    fix?.pose?.tiltDeg ?: -1.0, fix?.x ?: 0.0, fix?.y ?: 0.0, ms, paintMs, lastPaintMs, lastPaintPx, lastRings, center.first, center.second, frameExposureNs, frameIso, zoom))
                runOnUiThread { onFrame(code, fix, ms, crop, Frame(sw, sh, rotation), zoom) }
            }
            // Measure's photos: the largest 4:3 frame, at the best JPEG quality.
            imageCapture = androidx.camera.core.ImageCapture.Builder()
                .setCaptureMode(androidx.camera.core.ImageCapture.CAPTURE_MODE_MAXIMIZE_QUALITY)
                .setJpegQuality(100)
                .setResolutionSelector(
                    ResolutionSelector.Builder()
                        .setAspectRatioStrategy(androidx.camera.core.resolutionselector.AspectRatioStrategy.RATIO_4_3_FALLBACK_AUTO_STRATEGY)
                        .setResolutionStrategy(ResolutionStrategy.HIGHEST_AVAILABLE_STRATEGY)
                        .build())
                .build()
            cameraProvider = provider
            useCases = arrayOf(preview, analysis)
            bindCamera()
        }, ContextCompat.getMainExecutor(this))
    }

    private var cameraProvider: ProcessCameraProvider? = null
    private var useCases: Array<androidx.camera.core.UseCase>? = null

    /** The camera runs only in Sight; Chart is a viewer of what was charted. */
    private fun bindCamera() {
        val provider = cameraProvider ?: return
        val cases = useCases ?: return
        if (lifecycle.currentState == Lifecycle.State.DESTROYED) return
        provider.unbindAll()
        if (mapMode) {
            camera = null
            track = null
            return
        }
        val all = if (screen == Screen.MEASURE) cases + listOfNotNull(imageCapture) else cases
        val cam = provider.bindToLifecycle(this, CameraSelector.DEFAULT_BACK_CAMERA, *all)
        camera = cam
        readCameraFacts(cam)
        // Keep focus on the center of the frame, where the decoder looks.
        previewView.post { focusAt(previewView.width / 2f, previewView.height / 2f) }
    }

    /** Homography the next frame should show: the last fix [t] moved by the velocity. */
    private fun predictPrior(t: Fix): DoubleArray {
        // After missed frames the piece has kept moving: extrapolate.
        val k = trackMisses + 1
        val (vx, vy) = trackVel.first * k to trackVel.second * k
        // The chart point under the center moves by v: H' = H · T(−v).
        val h = t.h
        return doubleArrayOf(
            h[0], h[1], h[2] - h[0] * vx - h[1] * vy,
            h[3], h[4], h[5] - h[3] * vx - h[4] * vy,
            h[6], h[7], h[8] - h[6] * vx - h[7] * vy,
        )
    }


    @Volatile private var captureLeft = 0
    private var captureNext = 0L

    /**
     * Saves the frame as files/frames/frame-<time>.jpg while a capture is
     * running (one every 200 ms). Read them back with
     * `adb shell run-as org.jab.astrolabe.debug tar c files/frames`.
     */
    @Suppress("UNUSED_PARAMETER")
    private fun maybeCapture(image: androidx.camera.core.ImageProxy, result0: Any?) {
        if (captureLeft <= 0 || !Telemetry.enabled) return
        val now = SystemClock.elapsedRealtime()
        if (now < captureNext) return
        captureNext = now + 200
        val (w, h) = image.width to image.height
        val nv21 = ByteArray(w * h * 3 / 2)
        val yp = image.planes[0]; val up = image.planes[1]; val vp = image.planes[2]
        val yb = yp.buffer; val ub = up.buffer; val vb = vp.buffer
        var o = 0
        for (r in 0 until h) for (c in 0 until w) nv21[o++] = yb.get(r * yp.rowStride + c * yp.pixelStride)
        for (r in 0 until h / 2) for (c in 0 until w / 2) {
            nv21[o++] = vb.get(r * vp.rowStride + c * vp.pixelStride)
            nv21[o++] = ub.get(r * up.rowStride + c * up.pixelStride)
        }
        val dir = java.io.File(filesDir, "frames").apply { mkdirs() }
        java.io.FileOutputStream(java.io.File(dir, "frame-$now.jpg")).use { out ->
            android.graphics.YuvImage(nv21, android.graphics.ImageFormat.NV21, w, h, null)
                .compressToJpeg(android.graphics.Rect(0, 0, w, h), 97, out)
        }
        if (--captureLeft == 0) runOnUiThread {
            android.widget.Toast.makeText(this, "Saved 20 frames", android.widget.Toast.LENGTH_SHORT).show()
        }
    }

    private fun updateTrack(fix: Fix?) {
        if (fix != null && fix.accepted) {
            track?.let { trackVel = (fix.x - it.x) to (fix.y - it.y) }
            track = fix
            trackMisses = 0
        } else if (++trackMisses >= 3) {
            track = null
            trackVel = 0.0 to 0.0
        }
    }

    private fun onFrame(code: Int, fix: Fix?, ms: Double, crop: Int, frame: Frame, zoom: Float) {
        if (screen == Screen.MEASURE && (measuring || measured != null)) return
        val now = SystemClock.elapsedRealtime()
        msAvg = if (msAvg == 0.0) ms else 0.9 * msAvg + 0.1 * ms
        if (fix != null && fix.accepted) {
            lastLock = fix
            lastLockAt = now
            lastLockCrop = crop
        }
        val held = lastLock?.takeIf { now - lastLockAt <= holdMs }
        reticle.update(frame, held, lastLockCrop, null)
        // The overlay shows the last fix moved on by the phone's motion (the
        // preview runs a frame or so ahead of decoding); fast moves fade it.
        chartOverlay.update(held, frame, trackVel.takeIf { track != null } ?: (0.0 to 0.0))
        chartThumb.mark(held?.x, held?.y)
        if (held != null) lastMark = held.x to held.y
        if (mapMode) chartView.update(held ?: lastLock, held != null, lastLockCrop, frame.w, frame.h, now - lastLockAt - holdMs)
        // Camera settings, tracking mode, px/cell and tilt go to the telemetry log only.
        val diagnostics = String.format(Locale.US, "%.0f ms · %s", msAvg, versionLine)
        if (screen == Screen.FIX) askPayload(now, held != null)
        if (held != null) {
            hud.locked(String.format(Locale.US, "(%.1f, %.1f)", held.x, held.y), held.confidence, diagnostics)
            hintVotes.clear()
            lastSearchTextAt = 0L
            return
        }
        // Not locked: collect what the frames suggest and report the most
        // common suggestion once a second, instead of flashing every frame.
        val hint = searchHint(code, fix, crop)
        hintVotes[hint] = (hintVotes[hint] ?: 0) + 1
        if (now - lastSearchTextAt >= searchTextPeriodMs) {
            val best = hintVotes.maxByOrNull { it.value }?.key ?: hint
            hintVotes.clear()
            lastSearchTextAt = now
            hud.searching(best, diagnostics)
        }
    }

    /*
     * Experimental data payload. While locked, the payload thread asks the
     * decoder for the chart's payload every payloadPeriodMs (the decoder
     * gathers evidence from every accepted frame). A found payload shows as
     * a chip above the HUD, like a QR code's link in the camera app, for as
     * long as the chart stays in view (plus linkHoldMs): a link opens on a
     * tap, text and other bytes copy.
     */
    private val payloadPeriodMs = 700L
    private val linkHoldMs = 2500L
    private val payloadExecutor = Executors.newSingleThreadExecutor()
    private val payloadBusy = java.util.concurrent.atomic.AtomicBoolean(false)
    private var lastPayloadAskAt = 0L
    private var payload: Payload? = null
    private lateinit var linkChip: android.widget.TextView

    private fun askPayload(now: Long, locked: Boolean) {
        if (locked && now - lastPayloadAskAt >= payloadPeriodMs && payloadBusy.compareAndSet(false, true)) {
            lastPayloadAskAt = now
            val asked = clears
            try {
                payloadExecutor.execute {
                    val t0 = SystemClock.elapsedRealtimeNanos()
                    val found = AstrolabeDecoder.payload()
                    val ms = (SystemClock.elapsedRealtimeNanos() - t0) / 1e6
                    if (Telemetry.enabled) Telemetry.line(filesDir, String.format(Locale.US, "payload %s ms %.1f", found ?: "-", ms))
                    runOnUiThread {
                        payloadBusy.set(false)
                        // A clear or undo since: this answer is about the chart before it.
                        if (asked == clears) payload = found
                        showLink(SystemClock.elapsedRealtime())
                    }
                }
            } catch (e: java.util.concurrent.RejectedExecutionException) {
                payloadBusy.set(false)
            }
        }
        showLink(now)
    }

    private fun showLink(now: Long) {
        val p = payload
        val show = p != null && screen == Screen.FIX && now - lastLockAt <= linkHoldMs
        if (show) {
            val label = when (val q = p!!) {
                // As the camera app does: the address without its scheme.
                is Payload.Url -> "🔗  " + q.url.replaceFirst(Regex("^https?://", RegexOption.IGNORE_CASE), "")
                is Payload.Text -> "📋  " + q.text.replace(Regex("\\s+"), " ")
                is Payload.Bytes -> "📋  " + q.summary
            }
            if (linkChip.text != label) linkChip.text = label
        }
        linkChip.visibility = if (show) View.VISIBLE else View.GONE
    }

    /** Opens the chip's link in the browser (web links only), or copies its text. */
    private fun openPayload() {
        val url = when (val p = payload) {
            is Payload.Url -> p.url
            is Payload.Text -> return copyPayload(p.text)
            is Payload.Bytes -> return copyPayload(p.summary)
            null -> return
        }
        val uri = android.net.Uri.parse(url)
        if (uri.scheme?.lowercase(Locale.US) !in setOf("http", "https")) {
            android.widget.Toast.makeText(this, url, android.widget.Toast.LENGTH_LONG).show()
            return
        }
        try {
            startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, uri))
        } catch (e: android.content.ActivityNotFoundException) {
            android.widget.Toast.makeText(this, "No app opens $url", android.widget.Toast.LENGTH_LONG).show()
        }
    }

    private fun copyPayload(text: String) {
        val clip = getSystemService(android.content.ClipboardManager::class.java)
        clip.setPrimaryClip(android.content.ClipData.newPlainText("Astrolabe payload", text))
        // Android 13 and later confirm a copy themselves.
        if (android.os.Build.VERSION.SDK_INT < 33) {
            android.widget.Toast.makeText(this, "Copied", android.widget.Toast.LENGTH_SHORT).show()
        }
    }

    // Guesses about why nothing locked ("move back", "move closer") fired on
    // scenes with no chart at all, so the app claims only what it knows.
    @Suppress("UNUSED_PARAMETER")
    private fun searchHint(code: Int, fix: Fix?, crop: Int): String = "Cannot see chart"

    override fun onDestroy() {
        super.onDestroy()
        // No new frames; one already in analyze() finds the paint executor
        // shut down and drops its paint.
        analysis?.clearAnalyzer()
        analysisExecutor.shutdown()
        paintExecutor.shutdown()
        payloadExecutor.shutdown()
        measureExecutor.shutdown()
    }

    /** Analysis-frame geometry: sensor-oriented size and the rotation that makes it upright. */
    data class Frame(val w: Int, val h: Int, val rotation: Int) {
        val displayW get() = if (rotation % 180 == 0) w else h
        val displayH get() = if (rotation % 180 == 0) h else w

        /** Sensor-frame pixel → upright (display-oriented) frame pixel. */
        fun toDisplay(p: Pair<Double, Double>): Pair<Double, Double> {
            val (x, y) = p
            return when (rotation) {
                90 -> (h - 1 - y) to x
                180 -> (w - 1 - x) to (h - 1 - y)
                270 -> y to (w - 1 - x)
                else -> x to y
            }
        }
    }

    companion object {
        const val SAMPLE_CHARTS_URL = "https://github.com/jeffbreidenbach/astrolabe/releases/tag/sample-charts"
    }

    /**
     * A small crosshair; while locked, a small cross along the chart's axes
     * (it turns and skews with the chart), and the region being charted
     * tinted green.
     */
    private class Reticle(ctx: android.content.Context) : View(ctx) {
        // Searching: the HUD's amber, outlined in black so it shows on any picture.
        private val cross = Paint().apply {
            color = Hud.AMBER; strokeWidth = 3f * resources.displayMetrics.density; isAntiAlias = true; strokeCap = Paint.Cap.ROUND
        }
        private val crossEdge = Paint().apply {
            color = Color.BLACK; strokeWidth = 6f * resources.displayMetrics.density; isAntiAlias = true; strokeCap = Paint.Cap.ROUND
        }
        // Locked: the HUD's green, outlined in black like the searching cross.
        private val crossLine = Paint().apply {
            color = Hud.GREEN; strokeWidth = 3f * resources.displayMetrics.density; isAntiAlias = true; style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND
        }
        private val crossShadow = Paint().apply {
            color = Color.BLACK; strokeWidth = 6f * resources.displayMetrics.density; isAntiAlias = true; style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND
        }
        private fun stroke(c: Int, w: Float) = Paint().apply {
            color = c; strokeWidth = w; isAntiAlias = true
            style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND
        }
        private val red = Color.rgb(255, 40, 40)
        private val blue = Color.rgb(60, 140, 255)
        private val shadow = Color.argb(200, 0, 0, 0)
        private val xAxis = stroke(red, 10f)
        private val yAxis = stroke(blue, 10f)
        private val xNeg = stroke(red, 5f)
        private val yNeg = stroke(blue, 5f)
        private val outline = stroke(shadow, 16f)
        private val outlineNeg = stroke(shadow, 10f)
        private val square = stroke(Color.argb(220, 255, 255, 255), 3f)
        private val squareShadow = stroke(shadow, 7f)
        private var frame: Frame? = null
        private var fix: Fix? = null
        private var crop = 0
        private var quads: FloatArray? = null
        private val fill = Paint().apply { color = Color.argb(95, 80, 220, 120); style = Paint.Style.FILL; isAntiAlias = false }

        fun update(f: Frame, lock: Fix?, cropPx: Int, region: FloatArray?) {
            if (lock !== fix || f != frame || cropPx != crop || region !== quads) {
                frame = f; fix = lock; crop = cropPx; quads = region
                invalidate()
            }
        }

        override fun onDraw(canvas: Canvas) {
            val (cx, cy) = width / 2f to height / 2f
            if (fix == null) {
                val a = 14f * resources.displayMetrics.density
                for (p in arrayOf(crossEdge, cross)) {
                    canvas.drawLine(cx - a, cy, cx + a, cy, p)
                    canvas.drawLine(cx, cy - a, cx, cy + a, p)
                }
            }
            val fr = frame ?: return
            // FILL_CENTER: the upright frame is scaled to cover the view and centered.
            val s = maxOf(width.toDouble() / fr.displayW, height.toDouble() / fr.displayH)
            // What is being charted: the region the hatching confirmed, tinted green.
            quads?.let { q ->
                val path = android.graphics.Path()
                for (k in 0 until q.size / 8) {
                    for (c in 0 until 4) {
                        val (dx, dy) = fr.toDisplay(q[8 * k + 2 * c].toDouble() to q[8 * k + 2 * c + 1].toDouble())
                        val vx = ((dx - fr.displayW / 2.0) * s + width / 2.0).toFloat()
                        val vy = ((dy - fr.displayH / 2.0) * s + height / 2.0).toFloat()
                        if (c == 0) path.moveTo(vx, vy) else path.lineTo(vx, vy)
                    }
                    path.close()
                }
                canvas.drawPath(path, fill)
            }
            val fx = fix ?: return
            // A small cross along the chart's axes at the decoded point, so it
            // turns with the chart and its arms skew with perspective.
            val (ox, oy) = fx.x to fx.y
            fun view(x: Double, y: Double): Pair<Float, Float> {
                val (dx, dy) = fr.toDisplay(fx.toFrame(x, y))
                return ((dx - fr.displayW / 2.0) * s + width / 2.0).toFloat() to ((dy - fr.displayH / 2.0) * s + height / 2.0).toFloat()
            }
            val o = view(ox, oy)
            val ex = view(ox + 1, oy); val ey = view(ox, oy + 1)
            val lx = kotlin.math.hypot(ex.first - o.first, ex.second - o.second)
            val ly = kotlin.math.hypot(ey.first - o.first, ey.second - o.second)
            val arm = 22f * resources.displayMetrics.density / maxOf(lx, ly, 1e-3f)
            val path = android.graphics.Path()
            for (e in listOf(ex, ey)) {
                val (vx, vy) = (e.first - o.first) * arm to (e.second - o.second) * arm
                path.moveTo(o.first - vx, o.second - vy); path.lineTo(o.first + vx, o.second + vy)
            }
            // A faint arrowhead on the arm toward decreasing chart y (the
            // chart's up): two short barbs back from its tip.
            run {
                val (vx, vy) = (ey.first - o.first) * arm to (ey.second - o.second) * arm
                val tip = o.first - vx to o.second - vy
                val len = kotlin.math.hypot(vx, vy).coerceAtLeast(1e-3f)
                val (ux, uy) = vx / len to vy / len // from the tip back toward the center
                val b = 6f * resources.displayMetrics.density
                for (side in listOf(-1f, 1f)) {
                    path.moveTo(tip.first, tip.second)
                    path.lineTo(tip.first + b * (ux * 0.8f - side * uy * 0.6f), tip.second + b * (uy * 0.8f + side * ux * 0.6f))
                }
            }
            canvas.drawPath(path, crossShadow)
            canvas.drawPath(path, crossLine)
        }
    }
}

/**
 * One line per frame to logcat (tag AstrolabeFrame) and to files/telemetry.log
 * (logcat's buffer is too small to hold a session), in debug builds only;
 * release builds write nothing. Read it with
 * `adb shell run-as org.jab.astrolabe.debug cat files/telemetry.log`.
 */
object Telemetry {
    private var out: java.io.Writer? = null

    var version = ""
    @Volatile var enabled = false

    /** Kept across launches; rotated to telemetry.old.log past this size. */
    private const val MAX_BYTES = 40L shl 20

    @Synchronized fun line(dir: java.io.File, text: String) {
        if (!enabled) return
        android.util.Log.d("AstrolabeFrame", text)
        val w = out ?: run {
            val f = java.io.File(dir, "telemetry.log")
            if (f.length() > MAX_BYTES) f.renameTo(java.io.File(dir, "telemetry.old.log"))
            java.io.FileWriter(f, true).buffered().also {
                it.write("${java.time.LocalDateTime.now()} launch $version\n")
                out = it
            }
        }
        w.write(java.time.LocalTime.now().toString())
        w.write(" ")
        w.write(text)
        w.write("\n")
        w.flush()
    }
}

