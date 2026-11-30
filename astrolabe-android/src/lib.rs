//! JNI bridge: Android camera frames (YUV_420_888) → chart position.
//!
//! Kotlin side: `dev.astrolabe.app.AstrolabeDecoder.nativeDecode(...)`.

use astrolabe_core::codes::CodeSet;
use astrolabe_core::decode::{decode, decode_tracked, mat3_mul, pose_from_homography, DecodeError, DecodeParams, Image};
use jni::objects::{JByteBuffer, JClass, JDoubleArray, JIntArray};
use jni::sys::{jdouble, jint};
use jni::JNIEnv;
use std::sync::{Mutex, MutexGuard, OnceLock, TryLockError};

// A panic while painting (caught at the JNI boundary) poisons the lock; the
// map is still usable pixels, so take it anyway rather than fail forever.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// None only if another thread holds the lock.
fn try_lock<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match m.try_lock() {
        Ok(g) => Some(g),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

fn codes() -> &'static CodeSet {
    static CODES: OnceLock<CodeSet> = OnceLock::new();
    CODES.get_or_init(CodeSet::builtin)
}

fn line_codes() -> &'static CodeSet {
    static CODES: OnceLock<CodeSet> = OnceLock::new();
    CODES.get_or_init(CodeSet::lines)
}

/// The kind of chart (dots or lines) the last accepted fix came from: tried
/// first on the next frame, and what the map is painting.
static LINES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn lines_now() -> bool {
    LINES.load(std::sync::atomic::Ordering::Relaxed)
}

/// A line chart's decoder needs about 9 px per 16 px cell where dots need 5
/// per 8 px cell: it reads the same crop at 8/5 the size.
const LINES_SIDE: usize = 8;
const DOTS_SIDE: usize = 5;

/// Status codes returned to Kotlin.
pub const OK: jint = 0;
pub const LOW_CONFIDENCE: jint = 1;
pub const NO_LATTICE: jint = 2;
pub const TOO_FEW_CELLS: jint = 3;
pub const BAD_INPUT: jint = 4;
pub const OUT_LEN: usize = 22;

/// Decodes the `crop × crop` region centered on frame pixel (`cx`, `cy`) (or
/// the frame center if `cx` < 0; moved inside the frame) of a YUV_420_888 frame, first
/// shrinking it (area average) to at most `out_side × out_side` pixels.
///
/// `f_px` is the lens focal length in frame pixels and `pitch_mm` the printed
/// cell pitch; both are only used for the pose (0 skips it).
///
/// `out` (length ≥ OUT_LEN) is filled for OK and LOW_CONFIDENCE with:
/// * 0..6: x, y (global cells at the crop center), angle (radians), cell pitch
///   in frame pixels, confidence, number of cells used;
/// * 6..15: homography from chart cells to *frame* pixels (row-major, frame
///   in sensor orientation, pixel centers at integers);
/// * 15..20: pose — distance mm, height mm, tilt °, tilt direction °, roll °
///   (angles in the sensor-oriented frame; NaN when unavailable);
/// * 20: 1 if the frame was decoded by tracking, 0 if by the full search;
/// * 21: 1 if the chart is a line chart (cells of 16 device px), 0 for dots.
///
/// Both kinds of chart are tried, the kind of the last accepted fix first.
///
/// `prior` (length 9, frame pixels, or length 0 for none) is a predicted
/// homography chart → frame pixels, normally the last fix moved by the
/// estimated velocity. With a prior the frame is first decoded by tracking
/// within `radius` cells; if that fails the full decoder runs.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_dev_astrolabe_app_AstrolabeDecoder_nativeDecode<'l>(
    env: JNIEnv<'l>,
    _class: JClass<'l>,
    width: jint,
    height: jint,
    y_buf: JByteBuffer<'l>,
    y_row_stride: jint,
    u_buf: JByteBuffer<'l>,
    u_row_stride: jint,
    u_pixel_stride: jint,
    crop: jint,
    cx: jdouble,
    cy: jdouble,
    out_side: jint,
    blue_weight: jdouble,
    f_px: jdouble,
    pitch_mm: jdouble,
    prior: JDoubleArray<'l>,
    radius: jint,
    out: JDoubleArray<'l>,
) -> jint {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(jint, [f64; OUT_LEN]), jint> {
        let buf = |env: &JNIEnv, b: &JByteBuffer| -> Result<&[u8], jint> {
            let ptr = env.get_direct_buffer_address(b).map_err(|_| BAD_INPUT)?;
            let len = env.get_direct_buffer_capacity(b).map_err(|_| BAD_INPUT)?;
            // SAFETY: CameraX image planes are direct buffers that stay valid
            // until the ImageProxy is closed, which Kotlin does after we return.
            Ok(unsafe { std::slice::from_raw_parts(ptr, len) })
        };
        let prior_len = env.get_array_length(&prior).map_err(|_| BAD_INPUT)? as usize;
        let mut prior_frame = [0.0f64; 9];
        let have_prior = prior_len == 9 && env.get_double_array_region(&prior, 0, &mut prior_frame).is_ok();
        let y = buf(&env, &y_buf)?;
        let u = buf(&env, &u_buf)?;
        let (w, h) = (width as usize, height as usize);
        let side = (crop as usize).min(w).min(h) & !1;
        if side < 32 || y_row_stride <= 0 || u_row_stride <= 0 || u_pixel_stride <= 0 {
            return Err(BAD_INPUT);
        }
        let (ys, us, ups) = (y_row_stride as usize, u_row_stride as usize, u_pixel_stride as usize);
        // Even offsets keep luma and chroma aligned.
        let at = |c: f64, n: usize| if c < 0.0 { (n - side) / 2 } else { ((c - side as f64 / 2.0).round().max(0.0) as usize).min(n - side) };
        let x0 = at(cx, w) & !1;
        let y0 = at(cy, h) & !1;
        let y_off = y0 * ys + x0;
        let u_off = (y0 / 2) * us + (x0 / 2) * ups;
        let y_need = y_off + (side - 1) * ys + side;
        let u_need = u_off + (side / 2 - 1) * us + (side / 2 - 1) * ups + 1;
        if y.len() < y_need || u.len() < u_need {
            return Err(BAD_INPUT);
        }
        let img = if blue_weight > 0.0 {
            Image::darkness_from_yuv420(side, side, &y[y_off..], ys, &u[u_off..], us, ups, blue_weight as f32)
        } else {
            Image::darkness_from_luma8(side, side, ys, &y[y_off..])
        };
        let params = DecodeParams::default();
        // Decodes as one kind of chart: (result, decoder-image scale, tracked).
        let attempt = |lines: bool, use_prior: bool| {
            let target = if lines { out_side.max(32) as usize * LINES_SIDE / DOTS_SIDE } else { out_side.max(32) as usize }.min(side);
            let img = img.downsample(target, target);
            let scale = side as f64 / target as f64;
            // Decoder pixel p (center) sits at frame coordinate x0 + (p + 0.5)·scale − 0.5.
            let off = 0.5 * scale - 0.5;
            // Tracking first, in decoder-image coordinates (inverse of to_frame).
            if have_prior && use_prior {
                let from_frame = [1.0 / scale, 0.0, -(x0 as f64 + off) / scale, 0.0, 1.0 / scale, -(y0 as f64 + off) / scale, 0.0, 0.0, 1.0];
                let prior_img = mat3_mul(&from_frame, &prior_frame);
                let r = if lines {
                    astrolabe_core::lines::decode_lines_tracked(&img, line_codes(), &params, &prior_img, radius.max(1) as i64)
                } else {
                    decode_tracked(&img, codes(), &params, &prior_img, radius.max(1) as i64)
                };
                if r.is_ok() {
                    return (r, scale, true);
                }
            }
            if lines {
                return (astrolabe_core::lines::decode_lines(&img, line_codes(), &params), scale, false);
            }
            (decode(&img, codes(), &params), scale, false)
        };
        let first = lines_now();
        let (mut result, mut scale, mut tracked) = attempt(first, true);
        let mut kind = first;
        if result.is_err() {
            // The prior came from the other kind's fix: no use here.
            let (r2, s2, t2) = attempt(!first, false);
            // The other kind wins if it is accepted, or if the first found nothing at all.
            if r2.is_ok() || !matches!(result, Err(DecodeError::LowConfidence(_))) && matches!(r2, Err(DecodeError::LowConfidence(_))) {
                (result, scale, tracked, kind) = (r2, s2, t2, !first);
            }
        }
        if result.is_ok() {
            LINES.store(kind, std::sync::atomic::Ordering::Relaxed);
        }
        // Addresses repeat every period: the decoders report any one of the
        // equivalent positions (a full decode near the code's wrap, or a
        // tracked one following a prior on the other side of it). Take the
        // one nearest the prior, so motion between frames stays small (a
        // jump of a whole period would be extrapolated into the next prior,
        // and run away) and the map is not restarted as if far away.
        // The position to stay near: the prior's (it came from this kind's
        // last fix), else the middle of this kind's map, if any.
        let reference = if have_prior && kind == first {
            astrolabe_core::region::invert(&prior_frame).map(|inv| {
                let (cx, cy) = ((w as f64 - 1.0) / 2.0, (h as f64 - 1.0) / 2.0);
                let q = inv[6] * cx + inv[7] * cy + inv[8];
                ((inv[0] * cx + inv[1] * cy + inv[2]) / q, (inv[3] * cx + inv[4] * cy + inv[5]) / q)
            })
        } else {
            // Not while a paint holds the map: the decoder must not wait.
            try_lock(the_map()).and_then(|m| m.bounds.filter(|_| m.lines == kind).map(|b| ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)))
        };
        if let Some((px, py)) = reference {
            let codes = if kind { line_codes() } else { codes() };
            let near = |f: &mut astrolabe_core::decode::Fix| {
                let wrap = |d: f64, period: usize| (d / period as f64).round() * period as f64;
                let (dx, dy) = (wrap(px - f.x, codes.period_x()), wrap(py - f.y, codes.period_y()));
                if dx == 0.0 && dy == 0.0 {
                    return;
                }
                f.x += dx;
                f.y += dy;
                f.h = mat3_mul(&f.h, &[1.0, 0.0, -dx, 0.0, 1.0, -dy, 0.0, 0.0, 1.0]);
            };
            match &mut result {
                Ok(f) | Err(DecodeError::LowConfidence(f)) => near(f),
                _ => {}
            }
        }
        let off = 0.5 * scale - 0.5;
        let to_frame = [scale, 0.0, x0 as f64 + off, 0.0, scale, y0 as f64 + off, 0.0, 0.0, 1.0];
        let pack = |f: &astrolabe_core::decode::Fix| {
            let hf = mat3_mul(&to_frame, &f.h);
            let mut o = [f64::NAN; OUT_LEN];
            o[..6].copy_from_slice(&[f.x, f.y, f.angle, f.cell_px * scale, f.confidence, f.cells as f64]);
            o[6..15].copy_from_slice(&hf);
            if f_px > 0.0 && pitch_mm > 0.0 {
                // Page millimeters around the decoded point → frame pixels.
                let mm = [1.0 / pitch_mm, 0.0, f.x, 0.0, 1.0 / pitch_mm, f.y, 0.0, 0.0, 1.0];
                let hl = mat3_mul(&hf, &mm);
                if let Some(p) = pose_from_homography(&hl, f_px, (w as f64 - 1.0) / 2.0, (h as f64 - 1.0) / 2.0) {
                    o[15..20].copy_from_slice(&[p.distance_mm, p.height_mm, p.tilt_deg, p.tilt_dir_deg, p.roll_deg]);
                }
            }
            o[20] = if tracked { 1.0 } else { 0.0 };
            o[21] = if kind { 1.0 } else { 0.0 };
            o
        };
        match result {
            Ok(f) => Ok((OK, pack(&f))),
            Err(DecodeError::LowConfidence(f)) => Ok((LOW_CONFIDENCE, pack(&f))),
            Err(DecodeError::TooFewCells { .. }) => Err(TOO_FEW_CELLS),
            Err(DecodeError::TooSmall) => Err(BAD_INPUT),
            Err(DecodeError::NoLattice) => Err(NO_LATTICE),
        }
    }));
    match res {
        Ok(Ok((status, vals))) => {
            if env.set_double_array_region(&out, 0, &vals).is_err() {
                return BAD_INPUT;
            }
            status
        }
        Ok(Err(code)) => code,
        Err(_) => BAD_INPUT,
    }
}

pub mod map;

fn the_map() -> &'static Mutex<map::Map> {
    static MAP: OnceLock<Mutex<map::Map>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// Paints what the frame shows within `r_max` cells of the fix (fx, fy) onto
/// the map; `hom` maps chart cells to frame pixels. Returns map pixels
/// written, or −1 on bad input.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_dev_astrolabe_app_ChartPainter_nativePaint<'l>(
    env: JNIEnv<'l>,
    _class: JClass<'l>,
    width: jint,
    height: jint,
    y_buf: JByteBuffer<'l>,
    y_row: jint,
    y_pix: jint,
    u_buf: JByteBuffer<'l>,
    u_row: jint,
    u_pix: jint,
    v_buf: JByteBuffer<'l>,
    v_row: jint,
    v_pix: jint,
    hom: JDoubleArray<'l>,
    fx: jdouble,
    fy: jdouble,
    r_max: jdouble,
    out: JDoubleArray<'l>,
) -> jint {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Option<jint> {
        let plane = |b: &JByteBuffer| -> Option<&[u8]> {
            let ptr = env.get_direct_buffer_address(b).ok()?;
            let len = env.get_direct_buffer_capacity(b).ok()?;
            // SAFETY: as in nativeDecode, the planes outlive this call.
            Some(unsafe { std::slice::from_raw_parts(ptr, len) })
        };
        let mut m = [0.0f64; 9];
        env.get_double_array_region(&hom, 0, &mut m).ok()?;
        let frame = map::Frame {
            w: width as usize,
            h: height as usize,
            y: plane(&y_buf)?,
            y_row: y_row as usize,
            y_pix: y_pix as usize,
            u: plane(&u_buf)?,
            u_row: u_row as usize,
            u_pix: u_pix as usize,
            v: plane(&v_buf)?,
            v_row: v_row as usize,
            v_pix: v_pix as usize,
        };
        let mut map = lock(the_map());
        let lines = lines_now();
        if map.lines != lines {
            // Dot and line charts have separate address spaces: start a new
            // map (the old one can still be restored, as after Clear).
            let generation = map.generation.wrapping_add(1);
            let old = std::mem::take(&mut *map);
            map.generation = generation;
            map.lines = lines;
            *lock(undo_slot()) = Some(old);
        }
        let n = map.paint(&frame, &m, fx, fy, r_max, if lines { line_codes() } else { codes() }) as jint;
        // out: region blocks, the correction (cells) at (fx, fy), and the
        // extent this paint wrote (minX, minY, maxX, maxY; ±inf if none).
        let b = map.last_bounds;
        let _ = env.set_double_array_region(&out, 0, &[map.last_blocks as f64, map.last_seed.0, map.last_seed.1, b[0], b[1], b[2], b[3]]);
        Some(n)
    }));
    res.ok().flatten().unwrap_or(-1)
}

#[no_mangle]
pub extern "system" fn Java_dev_astrolabe_app_ChartPainter_nativeClear<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) {
    let mut m = lock(the_map());
    // Keep the old map so the clear can be undone.
    let generation = m.generation.wrapping_add(1);
    let old = std::mem::take(&mut *m);
    m.generation = generation;
    m.lines = old.lines;
    *lock(undo_slot()) = Some(old);
}

fn undo_slot() -> &'static Mutex<Option<map::Map>> {
    static UNDO: OnceLock<Mutex<Option<map::Map>>> = OnceLock::new();
    UNDO.get_or_init(Default::default)
}

/// Restores the map from before the last clear (anything painted since is
/// dropped). Returns false if there is nothing to restore.
#[no_mangle]
pub extern "system" fn Java_dev_astrolabe_app_ChartPainter_nativeUndoClear<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) -> jni::sys::jboolean {
    let Some(mut old) = lock(undo_slot()).take() else { return 0 };
    let mut m = lock(the_map());
    old.generation = m.generation.wrapping_add(1);
    *m = old;
    1
}

/// Fills `out` (length ≥ 5) with generation, minX, minY, maxX, maxY (NaN when
/// empty) and returns the tiles as [tx, ty, version, …]; null while a paint
/// holds the map.
#[no_mangle]
pub extern "system" fn Java_dev_astrolabe_app_ChartPainter_nativeState<'l>(env: JNIEnv<'l>, _class: JClass<'l>, out: JDoubleArray<'l>) -> jni::sys::jintArray {
    let (info, list) = {
        // Never wait for a paint in progress: the caller keeps its last state.
        let Some(m) = try_lock(the_map()) else { return std::ptr::null_mut() };
        let b = m.bounds.unwrap_or([f64::NAN; 4]);
        let list: Vec<jint> = m.tiles.iter().flat_map(|(&(x, y), t)| [x, y, t.version as jint]).collect();
        ([m.generation as f64, b[0], b[1], b[2], b[3]], list)
    };
    let _ = env.set_double_array_region(&out, 0, &info);
    match env.new_int_array(list.len() as i32) {
        Ok(arr) => {
            let _ = env.set_int_array_region(&arr, 0, &list);
            arr.into_raw()
        }
        Err(_) => std::ptr::null_mut(),
    }
}

/// Copies tile (tx, ty)'s ARGB pixels into `out` (TILE²); returns its
/// version, or −1 if there is no such tile or a paint holds the map.
#[no_mangle]
pub extern "system" fn Java_dev_astrolabe_app_ChartPainter_nativeTile<'l>(env: JNIEnv<'l>, _class: JClass<'l>, tx: jint, ty: jint, out: JIntArray<'l>) -> jint {
    let Some(m) = try_lock(the_map()) else { return -1 };
    let Some(px) = m.render(tx, ty) else { return -1 };
    let version = m.tiles[&(tx, ty)].version;
    drop(m);
    // Java ints are signed: the same ARGB bits.
    let px: Vec<i32> = px.into_iter().map(|v| v as i32).collect();
    if env.set_int_array_region(&out, 0, &px).is_err() {
        return -1;
    }
    version as jint
}

/// Ring telemetry of the last paint (see map::Map::rings); null while busy.
#[no_mangle]
pub extern "system" fn Java_dev_astrolabe_app_ChartPainter_nativeRings<'l>(env: JNIEnv<'l>, _class: JClass<'l>) -> jni::sys::jintArray {
    let rings = {
        let Some(m) = try_lock(the_map()) else { return std::ptr::null_mut() };
        m.rings
    };
    match env.new_int_array(rings.len() as i32) {
        Ok(arr) => {
            let _ = env.set_int_array_region(&arr, 0, &rings);
            arr.into_raw()
        }
        Err(_) => std::ptr::null_mut(),
    }
}
