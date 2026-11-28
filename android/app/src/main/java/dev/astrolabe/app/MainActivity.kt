package dev.astrolabe.app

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
import androidx.camera.camera2.interop.Camera2CameraControl
import androidx.camera.camera2.interop.Camera2CameraInfo
import androidx.camera.camera2.interop.CaptureRequestOptions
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
import java.util.Locale
import java.util.concurrent.Executors
import kotlin.math.abs
import kotlin.math.roundToInt

class MainActivity : ComponentActivity() {

    /* Positions are decoded and shown in chart cells. */

    /** Shown in the diagnostics row so it's obvious which build is on the phone. */
    private val versionLine: String by lazy {
        "v" + packageManager.getPackageInfo(packageName, 0).versionName
    }

    /*
     * Adaptive decode region. The decoder reads a centre square sized to hold
     * ~targetCells cells (from the last measured cell size), shrunk to
     * outSide px so it always sees ~5 px per cell and costs the same at any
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
    private val outSide = 176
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
    private val stats = ModeStats()


    // Tracking (analysis thread): the last accepted fix and the chart
    // velocity (cells/frame) of the point under the frame centre.
    private var track: Fix? = null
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
    private lateinit var modeSwitch: Segmented
    private lateinit var clearButton: android.widget.TextView
    private val paintExecutor = Executors.newSingleThreadExecutor()
    private val paintBusy = java.util.concurrent.atomic.AtomicBoolean(false)
    /** Frame copy the paint thread has finished with, reused for the next. */
    private val spare = java.util.concurrent.atomic.AtomicReference<ChartPainter.Planes?>(null)
    @Volatile private var lastPaintMs = 0.0
    @Volatile private var lastPaintPx = 0
    @Volatile private var lastRings = "-"
    /** Centre (chart cells) of the piece last painted, to keep the crop on it. */
    @Volatile private var pieceCentre: Pair<Double, Double>? = null
    /** Search spots for the crop (fractions of frame width/height from the centre). */
    private val searchSpots = arrayOf(0.0 to 0.0, -0.3 to 0.0, 0.3 to 0.0, 0.0 to 0.0, -0.28 to -0.25, 0.28 to -0.25, -0.28 to 0.25, 0.28 to 0.25)
    private var spotIdx = 0
    /** Frame pixel the last accepted fix's crop was centred on. */
    private var lastFixCentre: Pair<Double, Double>? = null
    /** Farthest the map is painted from a fix (cells): beyond, the homography drifts. */
    private val fullPaintCells = 160.0
    /** Map view (the chart rebuilt from what the camera saw) or the full camera view. */
    @Volatile private var mapMode = true
    /** Region last painted (frame-pixel quads) and when, for the Sight view. */
    @Volatile private var highlight: FloatArray? = null
    @Volatile private var highlightAt = 0L
    private var camera: Camera? = null
    private val analysisExecutor = Executors.newSingleThreadExecutor()

    private val permission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) startCamera() else hud.message("No camera", "Camera permission is required.")
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        previewView = PreviewView(this).apply { scaleType = PreviewView.ScaleType.FILL_CENTER }
        reticle = Reticle(this)
        hud = Hud(this).apply {
            searching("Point at a chart", versionLine)
            // For tuning: a long press saves the next 20 camera frames.
            setOnLongClickListener {
                captureLeft = 20; captureNext = 0L
                android.widget.Toast.makeText(this@MainActivity, "Saving 20 frames…", android.widget.Toast.LENGTH_SHORT).show()
                true
            }
        }
        chartView = ChartView(this)
        cameraBox = FrameLayout(this).apply {
            addView(previewView)
            addView(reticle)
        }
        val dp = resources.displayMetrics.density
        modeSwitch = Segmented(this, "Sight", "Chart") { right -> setMapMode(right) }
        // Clear is the one destructive control: it sits apart from Sight, in
        // the opposite corner, looks different (outlined, red, no fill), and
        // turns into Undo for a few seconds afterwards.
        clearButton = pill("Clear chart") { onClearTapped() }.apply {
            setTextColor(CLEAR_RED)
            background = android.graphics.drawable.GradientDrawable().apply {
                cornerRadius = 18 * dp
                setColor(Color.argb(150, 0, 0, 0))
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
                addView(modeSwitch)
            }
            addView(buttons)
            addView(clearButton)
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
        setMapMode(savedInstanceState?.getBoolean("mapMode") ?: false)
        hud.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> hudBottomWatch?.invoke() }
        installGestures()

        if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            startCamera()
        } else {
            permission.launch(Manifest.permission.CAMERA)
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean("mapMode", mapMode)
    }

    /**
     * Places the HUD pill, buttons and the map's free area for the system
     * insets (px), which move to the sides in landscape. The pill sits at the
     * bottom centre in both orientations; the map stays clear of it.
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
        clearButton.layoutParams = FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.TOP or Gravity.END).apply {
            setMargins(m, m + top, m + right, m)
        }
        chartView.topInset = top + (54 * dp).toInt()
        chartView.leftInset = left
        chartView.rightInset = right
        hudBottomWatch = {
            chartView.bottomInset = if (hud.visibility == View.VISIBLE) (hud.parent as View).height - hud.top else bottom
        }
        hudBottomWatch?.invoke()
        chartView.invalidate()
    }

    private var hudBottomWatch: (() -> Unit)? = null
    private var undoUntil = 0L
    private val endUndo = Runnable { clearButton.text = "Clear chart"; undoUntil = 0L }

    /** Clears the chart, offering Undo for 5 s; a tap during that restores it. */
    private fun onClearTapped() {
        val now = SystemClock.elapsedRealtime()
        clearButton.removeCallbacks(endUndo)
        if (now < undoUntil) {
            paintExecutor.execute { ChartPainter.undoClear() }
            endUndo.run()
        } else {
            paintExecutor.execute { ChartPainter.clear() }
            clearButton.text = "Undo clear"
            undoUntil = now + 5000
            clearButton.postDelayed(endUndo, 5000)
        }
    }
    private lateinit var buttons: android.widget.LinearLayout

    private val CLEAR_RED = Color.rgb(255, 110, 100)
    /** Telemetry code for a frame held by region tracking (decoder codes are 0–4). */
    private val REGION_TRACKED = 5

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
     * Map mode: the rebuilt chart covers the screen (the camera keeps running
     * underneath). Camera mode: the camera view, as before.
     */
    private fun setMapMode(map: Boolean) {
        mapMode = map
        chartView.visibility = if (map) View.VISIBLE else View.GONE
        clearButton.visibility = if (map) View.VISIBLE else View.GONE
        // The readout is about what the camera sees: Sight only.
        hud.visibility = if (map) View.GONE else View.VISIBLE
        modeSwitch.select(map)
        if (map) {
            lastLock = null
            chartView.update(null, false, 0, 0, 0, Long.MAX_VALUE / 2)
        }
        hudBottomWatch?.invoke()
        bindCamera()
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
        // On the map, gestures move the map (ChartView); a tap refocuses the camera centre.
        chartView.onTap = { focusAt(previewView.width / 2f, previewView.height / 2f) }
    }

    private fun focusAt(x: Float, y: Float) {
        val cam = camera ?: return
        val point = previewView.meteringPointFactory.createPoint(x, y)
        cam.cameraControl.startFocusAndMetering(FocusMeteringAction.Builder(point).build())
    }

    @androidx.annotation.OptIn(markerClass = [ExperimentalCamera2Interop::class])
    private fun readCameraFacts(cam: Camera) {
        val info = Camera2CameraInfo.from(cam.cameraInfo)
        val f = info.getCameraCharacteristic(CameraCharacteristics.LENS_INFO_AVAILABLE_FOCAL_LENGTHS)?.firstOrNull()
        val sensor = info.getCameraCharacteristic(CameraCharacteristics.SENSOR_INFO_PHYSICAL_SIZE)
        if (f != null && sensor != null && sensor.width > 0f) focalPerSensorWidth = f.toDouble() / sensor.width
        info.getCameraCharacteristic(CameraCharacteristics.SENSOR_INFO_SENSITIVITY_RANGE)?.let { isoRange = it.lower..it.upper }
        info.getCameraCharacteristic(CameraCharacteristics.SENSOR_INFO_EXPOSURE_TIME_RANGE)?.let { r ->
            shutterNs = shutterNs.coerceIn(r.lower, r.upper)
        }
    }

    /**
     * Short shutter, so the dots stay sharp while the phone moves: the camera's
     * own auto exposure picks 33 ms or more under a screen's light, which
     * smears a dot across several of its own widths. The app runs exposure
     * itself instead: a fixed [shutterNs], and ISO steered so the bright part
     * of the frame's middle (its 90th-percentile luma) sits near [TARGET_P90].
     * Metering the bright part, not the mean, ignores a dark table around the
     * pieces, which would otherwise push ISO to its limit and wash them out.
     */
    private var shutterNs = 8_000_000L
    private var isoRange = 100..3200
    @Volatile private var manualIso: Int? = null
    private var aeFrames = 0
    private var lastAeAt = 0L

    private val TARGET_P90 = 185.0
    /** ISO ceiling: beyond this the noise costs more than the light gains. */
    private val MAX_ISO = 3200

    /** Called per frame with the 90th-percentile luma (0–255) of the frame's middle. */
    private fun autoExposure(meanLuma: Double) {
        val now = SystemClock.elapsedRealtime()
        val iso = manualIso
        if (iso == null) {
            // Start from what the camera's own exposure found, at the short shutter.
            if (++aeFrames < 15 || frameExposureNs <= 0 || frameIso <= 0) return
            val start = (frameIso.toDouble() * frameExposureNs / shutterNs).roundToInt().coerceIn(isoRange.first, minOf(isoRange.last, MAX_ISO))
            manualIso = start
            lastAeAt = now
            runOnUiThread { applyCaptureOptions() }
            return
        }
        if (now - lastAeAt < 150 || meanLuma <= 1.0) return
        val ratio = (TARGET_P90 / meanLuma).coerceIn(0.7, 1.4)
        if (kotlin.math.abs(ratio - 1.0) < 0.08) return
        val next = (iso * ratio).roundToInt().coerceIn(isoRange.first, minOf(isoRange.last, MAX_ISO))
        if (next == iso) return
        manualIso = next
        lastAeAt = now
        runOnUiThread { applyCaptureOptions() }
    }

    /**
     * Raw-ish frames for the decoder: no sharpening (its halos bias the dot
     * centroids) and no noise reduction (it smears small dots; the decoder
     * averages noise away itself).
     */
    @androidx.annotation.OptIn(markerClass = [ExperimentalCamera2Interop::class])
    private fun applyCaptureOptions() {
        val cam = camera ?: return
        val b = CaptureRequestOptions.Builder()
            .setCaptureRequestOption(CaptureRequest.EDGE_MODE, CaptureRequest.EDGE_MODE_OFF)
            .setCaptureRequestOption(CaptureRequest.NOISE_REDUCTION_MODE, CaptureRequest.NOISE_REDUCTION_MODE_OFF)
        manualIso?.let { iso ->
            b.setCaptureRequestOption(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_OFF)
                .setCaptureRequestOption(CaptureRequest.SENSOR_EXPOSURE_TIME, shutterNs)
                .setCaptureRequestOption(CaptureRequest.SENSOR_SENSITIVITY, iso)
                .setCaptureRequestOption(CaptureRequest.SENSOR_FRAME_DURATION, 33_333_333L)
        }
        Camera2CameraControl.from(cam.cameraControl).setCaptureRequestOptions(b.build())
    }

    /** Records the exposure of every frame the camera produces. */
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
            val provider = future.get()
            val preview = Preview.Builder().build().also { it.surfaceProvider = previewView.surfaceProvider }
            // Full-HD analysis frames; the decoder reads an adaptive centre square.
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
            analysis.setAnalyzer(analysisExecutor) { image ->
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
                val prior = predictPrior()
                val hadPrior = prior != null
                // Luma histogram of the frame's middle half, for the app's exposure.
                run {
                    val yp = image.planes[0]
                    val buf = yp.buffer
                    val hist = IntArray(256); var n = 0
                    for (gy in 0 until 24) for (gx in 0 until 32) {
                        val x = sw / 4 + gx * sw / 64
                        val y = sh / 4 + gy * sh / 48
                        val i = y * yp.rowStride + x * yp.pixelStride
                        if (i < buf.limit()) { hist[buf.get(i).toInt() and 0xff]++; n++ }
                    }
                    if (n > 0) {
                        var acc = 0; var v = 0
                        while (v < 255 && acc + hist[v] < 0.9 * n) { acc += hist[v]; v++ }
                        autoExposure(v.toDouble())
                    }
                }
                // Where to decode: on the tracked piece (its painted centre, as
                // the prior now sees it); while searching, cycle over spots so a
                // piece off the middle of the view is found too.
                val c0 = (sw - 1) / 2.0 to (sh - 1) / 2.0
                val centre = when {
                    // Sight: what's under the crosshair is what gets charted.
                    !mapMode -> c0
                    prior != null -> {
                        val t = track!!
                        val pc = pieceCentre?.takeIf { abs(it.first - t.x) + abs(it.second - t.y) < 150.0 } ?: (t.x to t.y)
                        project(prior, pc.first, pc.second) ?: c0
                    }
                    fromCycle -> searchSpots[spotIdx++ % searchSpots.size].let { (dx, dy) -> c0.first + dx * sw to c0.second + dy * sh }
                    else -> lastFixCentre ?: c0
                }
                var paintMs = 0.0
                val (code, fix) = try {
                    // pitchMm = 1: the pose's distances come out in cells (only tilt is shown).
                    var result = AstrolabeDecoder.decode(image, crop = crop, cx = centre.first, cy = centre.second, outSide = outSide, fPx = fPx, pitchMm = 1.0, prior = prior)
                    val f = result.second
                    // Only accepted fixes paint: rejected ones are nearly all
                    // garbage and would hold the paint thread from good frames.
                    if (f != null && f.accepted && f.cellPx > 0) {
                        // Paint the decoded square onto the map (it's where the homography is best).
                        val p0 = SystemClock.elapsedRealtimeNanos()
                        // Paint the whole camera view on the paint thread, from a
                        // copy of the frame; skip this fix if it is still busy.
                        if (paintBusy.compareAndSet(false, true)) {
                            val planes = ChartPainter.snapshot(image, spare.getAndSet(null))
                            paintExecutor.execute {
                                val q0 = SystemClock.elapsedRealtimeNanos()
                                lastPaintPx = ChartPainter.paint(planes, f, fullPaintCells, strict = false)
                                ChartPainter.rings()?.let { r ->
                                    lastRings = r.take(15).joinToString(",")
                                    if (r[17] == 1) pieceCentre = r[15] / 10.0 to r[16] / 10.0
                                }
                                ChartPainter.highlight()?.let { h -> highlight = h; highlightAt = SystemClock.elapsedRealtime() }
                                lastPaintMs = (SystemClock.elapsedRealtimeNanos() - q0) / 1e6
                                spare.set(planes)
                                paintBusy.set(false)
                            }
                        }
                        paintMs = (SystemClock.elapsedRealtimeNanos() - p0) / 1e6
                    } else if (prior != null) {
                        // The decoder lost it, but the piece may still be in view:
                        // check the dots where motion says it is.
                        val p0 = SystemClock.elapsedRealtimeNanos()
                        regionTrack(image, prior, sw, sh)?.let { result = REGION_TRACKED to it }
                        paintMs = (SystemClock.elapsedRealtimeNanos() - p0) / 1e6
                    }
                    result
                } finally {
                    maybeCapture(image, null)
                    image.close()
                }
                updateTrack(fix)
                stats.add("auto", code, fix, frameExposureNs, frameIso)
                if (fix != null && fix.accepted) lastFixCentre = centre
                if (fix != null && fix.accepted && fix.cellPx in 2.0..200.0) {
                    val recent = good != null && sinceGood < holdSizeNs
                    goodCellPx = if (recent) 0.5 * good!! + 0.5 * fix.cellPx else fix.cellPx
                    lastGoodNs = t0
                    guessCellPx = null; guessLeft = 0
                } else if (fromCycle && fix != null && fix.cellPx in 2.0..200.0) {
                    // An unconfirmed lattice from a search crop: worth a couple of frames.
                    guessCellPx = fix.cellPx; guessLeft = guessFrames
                }
                val ms = (SystemClock.elapsedRealtimeNanos() - t0) / 1e6
                // One line per frame for offline analysis (adb logcat -s AstrolabeFrame).
                Telemetry.line(filesDir, String.format(Locale.US,
                    "code %d crop %d prior %d cellpx %.2f conf %.2f acc %d trk %d tilt %.0f x %.1f y %.1f ms %.1f paint %.1f bgpaint %.1f px %d rings %s at %.0f,%.0f exp %d iso %d zoom %.2f",
                    code, crop, if (hadPrior) 1 else 0, fix?.cellPx ?: 0.0, fix?.confidence ?: 0.0,
                    if (fix?.accepted == true) 1 else 0, if (fix?.tracked == true) 1 else 0,
                    fix?.pose?.tiltDeg ?: -1.0, fix?.x ?: 0.0, fix?.y ?: 0.0, ms, paintMs, lastPaintMs, lastPaintPx, lastRings, centre.first, centre.second, frameExposureNs, frameIso, zoom))
                runOnUiThread { onFrame(code, fix, ms, crop, Frame(sw, sh, rotation), zoom) }
            }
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
        provider.unbindAll()
        if (mapMode) {
            camera = null
            track = null
            return
        }
        val cam = provider.bindToLifecycle(this, CameraSelector.DEFAULT_BACK_CAMERA, *cases)
        camera = cam
        readCameraFacts(cam)
        applyCaptureOptions()
        // Keep focus on the centre of the frame, where the decoder looks.
        previewView.post { focusAt(previewView.width / 2f, previewView.height / 2f) }
    }

    private fun invert3(m: DoubleArray): DoubleArray? {
        val (a, b, c) = Triple(m[0], m[1], m[2])
        val (d, e, f) = Triple(m[3], m[4], m[5])
        val (g, h, i) = Triple(m[6], m[7], m[8])
        val ca = e * i - f * h; val cb = -(d * i - f * g); val cc = d * h - e * g
        val det = a * ca + b * cb + c * cc
        if (abs(det) < 1e-12) return null
        return doubleArrayOf(
            ca / det, -(b * i - c * h) / det, (b * f - c * e) / det,
            cb / det, (a * i - c * g) / det, -(a * f - c * d) / det,
            cc / det, -(a * h - b * g) / det, (a * e - b * d) / det,
        )
    }

    /** Frame pixel of chart point (x, y) under homography [h], if in front. */
    private fun project(h: DoubleArray, x: Double, y: Double): Pair<Double, Double>? {
        val w = h[6] * x + h[7] * y + h[8]
        if (w <= 0.0) return null
        return (h[0] * x + h[1] * y + h[2]) / w to (h[3] * x + h[4] * y + h[5]) / w
    }

    /** Homography the next frame should show: the last fix moved by the velocity. */
    private fun predictPrior(): DoubleArray? {
        val t = track ?: return null
        // After missed frames the piece has kept moving: extrapolate.
        val k = trackMisses + 1
        val (vx, vy) = trackVel.first * k to trackVel.second * k
        // The chart point under the centre moves by v: H' = H · T(−v).
        val h = t.h
        return doubleArrayOf(
            h[0], h[1], h[2] - h[0] * vx - h[1] * vy,
            h[3], h[4], h[5] - h[3] * vx - h[4] * vy,
            h[6], h[7], h[8] - h[6] * vx - h[7] * vy,
        )
    }

    private val trackOut = DoubleArray(3)

    @Volatile private var captureLeft = 0
    private var captureNext = 0L

    /**
     * Saves the frame as files/frames/frame-<time>.jpg while a capture is
     * running (one every 200 ms). Read them back with
     * `adb shell run-as dev.astrolabe.app tar c files/frames`.
     */
    @Suppress("UNUSED_PARAMETER")
    private fun maybeCapture(image: androidx.camera.core.ImageProxy, result0: Any?) {
        if (captureLeft <= 0) return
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

    /**
     * Tracking by the dots themselves: the predicted homography [prior] is
     * checked against the code from the middle of the piece last painted (or
     * the point nearest it well inside the frame), wherever the crosshair is.
     * If a sizeable region agrees, that region is painted and a fix through
     * the corrected homography is returned.
     */
    private fun regionTrack(image: androidx.camera.core.ImageProxy, prior: DoubleArray, sw: Int, sh: Int): Fix? {
        val t = track ?: return null
        val pc = pieceCentre?.takeIf { abs(it.first - t.x) + abs(it.second - t.y) < 150.0 } ?: (t.x to t.y)
        val (px, py) = project(prior, pc.first, pc.second) ?: return null
        val inv = invert3(prior) ?: return null
        val (sx, sy) = project(inv, px.coerceIn(0.2 * sw, 0.8 * sw), py.coerceIn(0.2 * sh, 0.8 * sh)) ?: return null
        // Wait for a background paint of an earlier frame to finish (≤ ~40 ms).
        var waited = 0
        while (!paintBusy.compareAndSet(false, true)) {
            if (waited >= 50) return null
            Thread.sleep(2); waited += 2
        }
        try {
            lastPaintPx = ChartPainter.paint(ChartPainter.planesOf(image), prior, sx, sy, fullPaintCells, true, trackOut)
            ChartPainter.rings()?.let { r -> if (r[17] == 1) pieceCentre = r[15] / 10.0 to r[16] / 10.0 }
            ChartPainter.highlight()?.let { h -> highlight = h; highlightAt = SystemClock.elapsedRealtime() }
        } finally {
            paintBusy.set(false)
        }
        if (trackOut[0] < 12) return null
        // Corrected homography: h(x, y) = prior(x + du, y + dv).
        val (du, dv) = trackOut[1] to trackOut[2]
        val h = prior.copyOf()
        for (r in 0..2) h[3 * r + 2] = prior[3 * r] * du + prior[3 * r + 1] * dv + prior[3 * r + 2]
        val (x, y) = invert3(h)?.let { project(it, (sw - 1) / 2.0, (sh - 1) / 2.0) } ?: return null
        val (ax, ay) = project(h, x, y) ?: return null
        val (bx, by) = project(h, x + 1, y) ?: return null
        return Fix(x, y, kotlin.math.atan2(by - ay, bx - ax), kotlin.math.hypot(bx - ax, by - ay),
            t.confidence, (trackOut[0] * 16).toInt(), true, h, null, true)
    }

    private fun updateTrack(fix: Fix?) {
        if (fix != null && fix.accepted) {
            track?.let { trackVel = (fix.x - it.x) to (fix.y - it.y) }
            track = fix
            trackMisses = 0
        } else if (++trackMisses >= 10) {
            // A third of a second without the decoder or the dots: let go.
            track = null
            trackVel = 0.0 to 0.0
        }
    }

    private fun onFrame(code: Int, fix: Fix?, ms: Double, crop: Int, frame: Frame, zoom: Float) {
        val now = SystemClock.elapsedRealtime()
        msAvg = if (msAvg == 0.0) ms else 0.9 * msAvg + 0.1 * ms
        if (fix != null && fix.accepted) {
            lastLock = fix
            lastLockAt = now
            lastLockCrop = crop
        }
        val held = lastLock?.takeIf { now - lastLockAt <= holdMs }
        reticle.update(frame, held, lastLockCrop, highlight.takeIf { now - highlightAt < 400 })
        if (mapMode) chartView.update(held ?: lastLock, held != null, lastLockCrop, frame.w, frame.h, now - lastLockAt - holdMs)
        // Camera settings, tracking mode, px/cell and tilt go to the telemetry log only.
        val diagnostics = String.format(Locale.US, "%.0f ms · %s", msAvg, versionLine)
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

    // Guesses about why nothing locked ("move back", "move closer") fired on
    // scenes with no chart at all, so the app claims only what it knows.
    @Suppress("UNUSED_PARAMETER")
    private fun searchHint(code: Int, fix: Fix?, crop: Int): String = "Cannot see dots"

    override fun onDestroy() {
        super.onDestroy()
        analysisExecutor.shutdown()
        paintExecutor.shutdown()
    }

    /** Analysis-frame geometry: sensor-oriented size and the rotation that makes it upright. */
    /** Logs (tag AstrolabeStats) every 60 frames: lock rate and median confidence of full and tracked decodes. */
    class ModeStats {
        private var mode = ""
        private var frames = 0
        private var locks = 0
        private val full = ArrayList<Double>()
        private val tracked = ArrayList<Double>()
        private val iso = ArrayList<Int>()
        private val exp = ArrayList<Long>()

        fun add(m: String, code: Int, fix: Fix?, expNs: Long, isoNow: Int) {
            if (m != mode) { flush(); mode = m }
            frames++
            iso.add(isoNow); exp.add(expNs)
            if (fix != null && fix.accepted) {
                locks++
                (if (fix.tracked) tracked else full).add(fix.confidence)
            } else if (fix != null && !fix.tracked) {
                full.add(fix.confidence)
            }
            if (frames >= 60) flush()
        }

        private fun <T : Comparable<T>> med(v: List<T>): String = if (v.isEmpty()) "-" else v.sorted()[v.size / 2].toString()

        private fun flush() {
            if (frames > 0) {
                android.util.Log.d("AstrolabeStats", String.format(Locale.US,
                    "%s  frames %d  locked %.0f%%  conf full %s (n=%d)  tracked %s (n=%d)  exp %s ns  iso %s",
                    mode, frames, 100.0 * locks / frames,
                    med(full.map { Math.round(it * 10) / 10.0 }), full.size,
                    med(tracked.map { Math.round(it * 10) / 10.0 }), tracked.size, med(exp), med(iso)))
            }
            frames = 0; locks = 0; full.clear(); tracked.clear(); iso.clear(); exp.clear()
        }
    }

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
    }

    /**
     * A small crosshair; while locked, a small cross along the chart's axes
     * (it turns and skews with the chart), and the region being charted
     * tinted green.
     */
    private class Reticle(ctx: android.content.Context) : View(ctx) {
        private val cross = Paint().apply { color = Color.WHITE; strokeWidth = 3f; alpha = 150 }
        private val crossLine = Paint().apply {
            color = Color.WHITE; strokeWidth = 3.5f; isAntiAlias = true; style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND
        }
        private val crossShadow = Paint().apply {
            color = Color.argb(160, 0, 0, 0); strokeWidth = 8f; isAntiAlias = true; style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND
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
                canvas.drawLine(cx - a, cy, cx + a, cy, cross)
                canvas.drawLine(cx, cy - a, cx, cy + a, cross)
            }
            val fr = frame ?: return
            // FILL_CENTER: the upright frame is scaled to cover the view and centred.
            val s = maxOf(width.toDouble() / fr.displayW, height.toDouble() / fr.displayH)
            // What is being charted: the region the dots confirmed, tinted green.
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
            canvas.drawPath(path, crossShadow)
            canvas.drawPath(path, crossLine)
        }
    }
}

/**
 * One line per frame to logcat (tag AstrolabeFrame) and to files/telemetry.log,
 * which starts afresh each time the app process starts (logcat's buffer is
 * too small to hold a session). Read it with
 * `adb shell run-as dev.astrolabe.app cat files/telemetry.log`.
 */
object Telemetry {
    private var out: java.io.Writer? = null

    fun line(dir: java.io.File, text: String) {
        android.util.Log.d("AstrolabeFrame", text)
        val w = out ?: java.io.File(dir, "telemetry.log").bufferedWriter().also { out = it }
        w.write(java.time.LocalTime.now().toString())
        w.write(" ")
        w.write(text)
        w.write("\n")
        w.flush()
    }
}

/**
 * Two-way segmented control: both choices always shown, the current one
 * highlighted. A tap on either side picks it; a finger can also slide across,
 * and the side under it when lifted wins.
 */
@SuppressLint("ClickableViewAccessibility", "ViewConstructor")
class Segmented(ctx: android.content.Context, left: String, right: String, private val onPick: (Boolean) -> Unit) :
    android.widget.LinearLayout(ctx) {
    private val dp = ctx.resources.displayMetrics.density
    private fun seg(label: String) = android.widget.TextView(context).apply {
        text = label
        textSize = 14f
        gravity = Gravity.CENTER
        setPadding((16 * dp).toInt(), (7 * dp).toInt(), (16 * dp).toInt(), (7 * dp).toInt())
    }
    private val a = seg(left)
    private val b = seg(right)
    private var rightOn = false

    init {
        orientation = HORIZONTAL
        val pad = (3 * dp).toInt()
        setPadding(pad, pad, pad, pad)
        background = android.graphics.drawable.GradientDrawable().apply {
            cornerRadius = 20 * dp
            setColor(Color.argb(170, 20, 28, 60))
            setStroke((1 * dp).toInt(), Color.argb(120, 255, 255, 255))
        }
        addView(a); addView(b)
        show(false)
        setOnTouchListener { _, e ->
            val r = e.x > width / 2f
            when (e.actionMasked) {
                android.view.MotionEvent.ACTION_DOWN, android.view.MotionEvent.ACTION_MOVE -> show(r)
                android.view.MotionEvent.ACTION_UP -> { show(r); if (r != rightOn) { rightOn = r; onPick(r) } }
                android.view.MotionEvent.ACTION_CANCEL -> show(rightOn)
            }
            true
        }
    }

    /** Shows [right] (or the left side) as the current choice, without calling back. */
    fun select(right: Boolean) {
        rightOn = right
        show(right)
    }

    private fun show(right: Boolean) {
        for ((v, on) in listOf(a to !right, b to right)) {
            v.setTextColor(if (on) Color.rgb(16, 20, 40) else Color.argb(220, 255, 255, 255))
            v.typeface = android.graphics.Typeface.create("sans-serif", if (on) android.graphics.Typeface.BOLD else android.graphics.Typeface.NORMAL)
            v.background = if (on) android.graphics.drawable.GradientDrawable().apply {
                cornerRadius = 17 * dp
                setColor(Color.argb(235, 235, 240, 255))
            } else null
        }
    }
}
