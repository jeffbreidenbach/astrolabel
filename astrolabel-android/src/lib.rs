//! JNI bridge: Android camera frames (YUV_420_888) → chart position.
//!
//! Kotlin side: `org.jab.astrolabe.AstrolabelDecoder.nativeDecode(...)`.

use astrolabel_core::chart::{decode_chart, decode_chart_tracked};
use astrolabel_core::codes::CodeSet;
use astrolabel_core::decode::{mat3_mul, pose_from_homography, DecodeError, DecodeParams, Image};
use jni::objects::{JByteBuffer, JClass, JDoubleArray, JIntArray};
use jni::sys::{jdouble, jint};
use jni::JNIEnv;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};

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
    CODES.get_or_init(CodeSet::chart)
}

/// EXPERIMENT (split). The position code read on address cells alone, for
/// a chart whose data cells carry a payload not yet read.
fn split_codes() -> &'static Arc<CodeSet> {
    static S: OnceLock<Arc<CodeSet>> = OnceLock::new();
    S.get_or_init(|| Arc::new(codes().clone().splitting()))
}

fn plain_codes() -> &'static Arc<CodeSet> {
    static S: OnceLock<Arc<CodeSet>> = OnceLock::new();
    S.get_or_init(|| Arc::new(codes().clone()))
}

/// Whether the latest full search found a chart with data cells (until
/// Clear): tracking, painting and the payload reader then use its address
/// cells alone, until its payload is read.
static SPLIT_SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The code to track, paint and read against: as printed once a payload
/// is known; else the address cells of a chart with data cells, if the last
/// full search found one; else the position code.
fn active_codes() -> Arc<CodeSet> {
    if let Some(p) = printed_codes() {
        return p;
    }
    if SPLIT_SEEN.load(std::sync::atomic::Ordering::Relaxed) {
        split_codes().clone()
    } else {
        plain_codes().clone()
    }
}

/// Status codes returned to Kotlin.
pub const OK: jint = 0;
pub const LOW_CONFIDENCE: jint = 1;
pub const NO_LATTICE: jint = 2;
pub const TOO_FEW_CELLS: jint = 3;
pub const BAD_INPUT: jint = 4;
pub const OUT_LEN: usize = 21;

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
/// * 20: 1 if the frame was decoded by tracking, 0 if by the full search.
///
/// `prior` (length 9, frame pixels, or length 0 for none) is a predicted
/// homography chart → frame pixels, normally the last fix moved by the
/// estimated velocity. With a prior the frame is first decoded by tracking
/// within `radius` cells; if that fails the full decoder runs.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_org_jab_astrolabe_AstrolabelDecoder_nativeDecode<'l>(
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
        // The printed code once a payload is known; the position code before
        // (on address cells alone for a chart with data cells).
        let printed = printed_codes().is_some();
        let active = active_codes();
        let cs = &*active;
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
        let params = DecodeParams::default();
        let target = (out_side.max(32) as usize).min(side);
        // Darkness straight at the decoder's size: a 1080 crop is cut to
        // 280 px, and building darkness at full size first cost more than the
        // rest of a search.
        let img = if blue_weight > 0.0 {
            Image::darkness_from_yuv420_scaled(side, side, &y[y_off..], ys, &u[u_off..], us, ups, blue_weight as f32, target, target)
        } else {
            Image::darkness_from_luma8(side, side, ys, &y[y_off..]).downsample(target, target)
        };
        let scale = side as f64 / target as f64;
        // Decoder pixel p (center) sits at frame coordinate x0 + (p + 0.5)·scale − 0.5.
        let off = 0.5 * scale - 0.5;
        // Tracking first, in decoder-image coordinates (inverse of to_frame);
        // the full search if that fails.
        let mut tracked = None;
        if have_prior {
            let from_frame = [1.0 / scale, 0.0, -(x0 as f64 + off) / scale, 0.0, 1.0 / scale, -(y0 as f64 + off) / scale, 0.0, 0.0, 1.0];
            let prior_img = mat3_mul(&from_frame, &prior_frame);
            tracked = decode_chart_tracked(&img, cs, &params, &prior_img, radius.max(1) as i64).ok();
        }
        let is_tracked = tracked.is_some();
        let result = match tracked {
            Some(f) => Ok(f),
            None => {
                // One search finds either kind of chart, and says which.
                let r = decode_chart(&img, plain_codes(), &params);
                if let Ok(f) = &r {
                    SPLIT_SEEN.store(f.data_cells, std::sync::atomic::Ordering::Relaxed);
                    // A chart that does not print the payload read: another
                    // chart is in view (or one set aside is back).
                    if printed && (!f.data_cells || astrolabel_core::payload::prints_payload(f, cs) == Some(false)) {
                        new_payload_chart(f);
                    } else if !printed && f.data_cells {
                        let mut p = lock(payload_state());
                        if let Some(k) = p.aside.iter().position(|a| astrolabel_core::payload::prints_payload(f, &a.codes) == Some(true)) {
                            restore(&mut p, k);
                        }
                    }
                }
                r
            }
        };
        let to_frame = [scale, 0.0, x0 as f64 + off, 0.0, scale, y0 as f64 + off, 0.0, 0.0, 1.0];
        let pack = |f: &astrolabel_core::decode::Fix| {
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
            o[20] = if is_tracked { 1.0 } else { 0.0 };
            o
        };
        match result {
            Ok(f) => {
                let o = pack(&f);
                let vals: Vec<f64> = o.iter().copied().chain([f.strength]).collect();
                record_cells(1, &vals, (f.x.round() as i64, f.y.round() as i64), &soft_cells(&f.soft));
                Ok((OK, o))
            }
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

/// Diagnostics: every accepted fix's cell reads and every paint's, appended
/// to a file (see [`record_cells`]).
struct CellLog {
    path: std::path::PathBuf,
    w: std::io::BufWriter<std::fs::File>,
    bytes: u64,
}

/// Past this size the log moves to `<name>.old` and starts over.
const CELL_LOG_MAX: u64 = 150 << 20;

fn cell_log() -> &'static Mutex<Option<CellLog>> {
    static L: OnceLock<Mutex<Option<CellLog>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

fn open_cell_log(path: std::path::PathBuf) -> Option<CellLog> {
    let old = path.with_extension("old.bin");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > CELL_LOG_MAX) {
        let _ = std::fs::rename(&path, &old);
    }
    let f = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok()?;
    let bytes = f.metadata().map_or(0, |m| m.len());
    Some(CellLog { path, w: std::io::BufWriter::new(f), bytes })
}

/// Cells with one soft value each, for [`record_cells`].
fn soft_cells(cells: &[(i64, i64, f32)]) -> Vec<(i64, i64, [f32; 1])> {
    cells.iter().map(|&(i, j, v)| (i, j, [v])).collect()
}

/// Appends one record, little-endian: "ACEL", the version (u16), the count
/// of values (u16), the values (f64), the time (u64, Unix ms), the base cell
/// (i64 x2: the cell nearest the fix), the count of cells (u32), and per
/// cell its offset from the base (i16 x2) and its soft values (f32 each).
/// Version 1 is a decode: the values are nativeDecode's output, then the
/// fix's strength, and the cells the decode window's, one soft h value each
/// (positive for h-bit 1). Version 2 is a paint: the values are the fix
/// (x, y) and the region's blocks, and the cells every one where the fix
/// holds, one soft h value each. Version 3 is a paint as version 2, with
/// five values per cell: the soft h value, then both carriers in phase and
/// in quadrature, x1, q1, x2, q2 (`CellRead`).
fn record_cells<const N: usize>(version: u16, vals: &[f64], (bi, bj): (i64, i64), cells: &[(i64, i64, [f32; N])]) {
    let Some(mut g) = try_lock(cell_log()) else { return };
    let Some(log) = g.as_mut() else { return };
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let mut b: Vec<u8> = Vec::with_capacity(8 * vals.len() + 40 + (4 + 4 * N) * cells.len());
    b.extend_from_slice(b"ACEL");
    b.extend_from_slice(&version.to_le_bytes());
    b.extend_from_slice(&(vals.len() as u16).to_le_bytes());
    vals.iter().for_each(|v| b.extend_from_slice(&v.to_le_bytes()));
    b.extend_from_slice(&ms.to_le_bytes());
    b.extend_from_slice(&bi.to_le_bytes());
    b.extend_from_slice(&bj.to_le_bytes());
    b.extend_from_slice(&(cells.len() as u32).to_le_bytes());
    for (i, j, v) in cells {
        b.extend_from_slice(&((i - bi) as i16).to_le_bytes());
        b.extend_from_slice(&((j - bj) as i16).to_le_bytes());
        v.iter().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
    }
    use std::io::Write;
    if log.w.write_all(&b).and_then(|_| log.w.flush()).is_err() {
        *g = None;
        return;
    }
    log.bytes += b.len() as u64;
    if log.bytes > CELL_LOG_MAX {
        let path = log.path.clone();
        *g = None;
        *g = open_cell_log(path);
    }
}

/// Starts recording every accepted fix's cells to `path` (appending), or
/// stops if `path` is null.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_AstrolabelDecoder_nativeRecordCells<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    path: jni::objects::JString<'l>,
) {
    let path: Option<String> = if path.is_null() { None } else { env.get_string(&path).ok().map(|s| s.into()) };
    *lock(cell_log()) = path.and_then(|p| open_cell_log(p.into()));
}

/// Experimental data payload: cell evidence from accepted frames. It is kept
/// as long as the chart map keeps paint, and clears and undoes with it.
#[derive(Default)]
struct PayloadState {
    reader: astrolabel_core::payload::Reader,
    /// Reader frames at the last decode attempt.
    tried: usize,
    /// Payloads read earlier, most recent first, with their evidence: when
    /// another chart came into view, the payload read so far was set aside,
    /// not dropped. Seen again, it comes back at once. So a switch on one
    /// misjudged frame costs nothing, and charts can be revisited.
    aside: Vec<Aside>,
    /// The reader and payloads set aside from before the last clear.
    undo: Option<(astrolabel_core::payload::Reader, Vec<Aside>)>,
}

/// A payload set aside: the code as printed, and the reader that read it.
struct Aside {
    codes: Arc<CodeSet>,
    reader: astrolabel_core::payload::Reader,
}

/// Payloads kept aside at most.
const ASIDE_MAX: usize = 4;

fn payload_state() -> &'static Mutex<PayloadState> {
    static P: OnceLock<Mutex<PayloadState>> = OnceLock::new();
    P.get_or_init(Default::default)
}

/// The code as printed on the chart whose payload was found last, data
/// cells and all, until Clear. Decoding and painting against it give the
/// fix every cell back: once the payload is known, its data cells are
/// expected rather than unknown.
type Printed = Option<(astrolabel_core::payload::Payload, Arc<CodeSet>)>;

fn printed_slot() -> &'static Mutex<Printed> {
    static S: OnceLock<Mutex<Printed>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn printed_codes() -> Option<Arc<CodeSet>> {
    lock(printed_slot()).as_ref().map(|(_, c)| c.clone())
}

fn set_printed(p: Option<&astrolabel_core::payload::Payload>) {
    let mut s = lock(printed_slot());
    if s.as_ref().map(|(q, _)| q) == p {
        return;
    }
    *s = p.map(|p| (p.clone(), Arc::new(codes().clone().with_payload(p.clone()))));
}

/// Another chart is in view (the fix `f` does not print the payload read):
/// the payload read so far goes aside, and the payload starts over, as
/// Clear does, but keeps the paint. Unless `f` prints a payload set aside
/// earlier: that one comes back.
fn new_payload_chart(f: &astrolabel_core::decode::Fix) {
    let mut p = lock(payload_state());
    let reader = std::mem::take(&mut p.reader);
    p.tried = 0;
    if let (Some(_), Some((_, codes))) = (reader.found(), lock(printed_slot()).take()) {
        p.aside.insert(0, Aside { codes, reader });
        p.aside.truncate(ASIDE_MAX);
    }
    let back = if f.data_cells { p.aside.iter().position(|a| astrolabel_core::payload::prints_payload(f, &a.codes) == Some(true)) } else { None };
    match back {
        Some(k) => restore(&mut p, k),
        None => set_printed(None),
    }
}

/// A payload just read: a copy of it set aside earlier goes, since the
/// reader in use now holds the freshest evidence for its chart. One entry
/// per payload, so repeats don't push others out.
fn forget_aside(p: &mut PayloadState, printed: &astrolabel_core::payload::Payload) {
    p.aside.retain(|a| a.reader.found().is_none_or(|d| d.printed != *printed));
}

/// Brings back the payload set aside at `k`: its reader replaces the one
/// in use, whose evidence (another chart's, or this one's misjudged) goes.
fn restore(p: &mut PayloadState, k: usize) {
    let a = p.aside.remove(k);
    p.reader = a.reader;
    p.tried = 0;
    if let Some(d) = p.reader.found() {
        *lock(printed_slot()) = Some((d.printed.clone(), a.codes));
    }
}

/// A payload for Kotlin: its kind (b'U' link, b'T' text, b'B' bytes),
/// then the link or text in UTF-8, or the bytes as they are.
fn payload_bytes(c: astrolabel_core::payload::Content) -> Vec<u8> {
    use astrolabel_core::payload::Content;
    let (kind, body) = match c {
        Content::Url(u) => (b'U', u.into_bytes()),
        Content::Text(t) => (b'T', t.into_bytes()),
        Content::Binary(data) => (b'B', data),
    };
    std::iter::once(kind).chain(body).collect()
}

/// The payload (as `payload_bytes` encodes it) of the chart being read, or
/// null: one found since the last clear, or else, if frames arrived since
/// the last try, a decode of everything seen since then. The decode runs on a copy of the
/// reader, so frames keep adding meanwhile. Takes up to about a second for
/// large payloads: call it off the camera thread.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_AstrolabelDecoder_nativePayload<'l>(env: JNIEnv<'l>, _class: JClass<'l>) -> jni::sys::jbyteArray {
    let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let copy = {
            let mut p = lock(payload_state());
            if let Some(d) = p.reader.found() {
                set_printed(Some(&d.printed));
                return Some(payload_bytes(d.content.clone()));
            }
            if p.reader.frames <= p.tried {
                return None;
            }
            p.tried = p.reader.frames;
            p.reader.clone()
        };
        let d = copy.decode()?;
        let s = payload_bytes(d.content.clone());
        set_printed(Some(&d.printed));
        let mut p = lock(payload_state());
        forget_aside(&mut p, &d.printed);
        p.reader.keep(d);
        Some(s)
    }))
    .ok()
    .flatten();
    match found.and_then(|s| env.byte_array_from_slice(&s).ok()) {
        Some(s) => s.into_raw(),
        None => std::ptr::null_mut(),
    }
}

pub mod map;
pub mod measure;

fn the_map() -> &'static Mutex<map::Map> {
    static MAP: OnceLock<Mutex<map::Map>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// Paints what the frame shows within `r_max` cells of the fix (fx, fy) onto
/// the map; `hom` maps chart cells to frame pixels. Returns map pixels
/// written, or −1 on bad input.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativePaint<'l>(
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
        let active = active_codes();
        let n = map.paint(&frame, &m, fx, fy, r_max, &active) as jint;
        // out: region blocks, the correction (cells) at (fx, fy), and the
        // extent this paint wrote (minX, minY, maxX, maxY; ±inf if none).
        let b = map.last_bounds;
        let _ = env.set_double_array_region(&out, 0, &[map.last_blocks as f64, map.last_seed.0, map.last_seed.1, b[0], b[1], b[2], b[3]]);
        // Payload evidence: every cell this paint found the fix holding on,
        // as Chart View shows it.
        let reads = std::mem::take(&mut map.last_reads);
        let blocks = map.last_blocks as f64;
        drop(map);
        if !reads.is_empty() {
            let mut p = lock(payload_state());
            // No payload in use: a paint that prints one set aside brings it
            // back (cheap: each cell's printed bit, no decoding).
            if !p.aside.is_empty() && printed_codes().is_none() {
                let cells = || reads.iter().map(|c| (c.i, c.j, c.dir));
                if let Some(k) = p.aside.iter().position(|a| astrolabel_core::payload::prints_payload_cells(cells(), &a.codes) == Some(true)) {
                    restore(&mut p, k);
                }
            }
            p.reader.add_carriers((fx, fy), &reads, &active);
            drop(p);
            let cells: Vec<(i64, i64, [f32; 5])> =
                reads.iter().map(|c| (c.i, c.j, [c.dir, c.carriers[0], c.carriers[1], c.carriers[2], c.carriers[3]])).collect();
            record_cells(3, &[fx, fy, blocks], (fx.round() as i64, fy.round() as i64), &cells);
        }
        Some(n)
    }));
    res.ok().flatten().unwrap_or(-1)
}

#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeClear<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) {
    let mut m = lock(the_map());
    // Keep the old map so the clear can be undone.
    let generation = m.generation.wrapping_add(1);
    let old = std::mem::take(&mut *m);
    m.generation = generation;
    *lock(undo_slot()) = Some(old);
    drop(m);
    // The payload evidence goes (and comes back) with the paint.
    let mut p = lock(payload_state());
    p.undo = Some((std::mem::take(&mut p.reader), std::mem::take(&mut p.aside)));
    p.tried = 0;
    // Back to the position code alone; Undo's reader finds its payload again.
    set_printed(None);
    SPLIT_SEEN.store(false, std::sync::atomic::Ordering::Relaxed);
}

fn undo_slot() -> &'static Mutex<Option<map::Map>> {
    static UNDO: OnceLock<Mutex<Option<map::Map>>> = OnceLock::new();
    UNDO.get_or_init(Default::default)
}

/// Restores the map from before the last clear (anything painted since is
/// dropped). Returns false if there is nothing to restore.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeUndoClear<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) -> jni::sys::jboolean {
    let Some(mut old) = lock(undo_slot()).take() else { return 0 };
    let mut m = lock(the_map());
    old.generation = m.generation.wrapping_add(1);
    *m = old;
    drop(m);
    let mut p = lock(payload_state());
    if let Some((r, aside)) = p.undo.take() {
        p.reader = r;
        p.aside = aside;
        p.tried = 0;
    }
    1
}

/// Fills `out` (length ≥ 5) with generation, minX, minY, maxX, maxY (NaN when
/// empty) and returns the tiles as [tx, ty, version, …]; null while a paint
/// holds the map.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeState<'l>(env: JNIEnv<'l>, _class: JClass<'l>, out: JDoubleArray<'l>) -> jni::sys::jintArray {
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
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeTile<'l>(env: JNIEnv<'l>, _class: JClass<'l>, tx: jint, ty: jint, out: JIntArray<'l>) -> jint {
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
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeRings<'l>(env: JNIEnv<'l>, _class: JClass<'l>) -> jni::sys::jintArray {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payload_read_again_is_set_aside_once() {
        use astrolabel_core::payload::{Content, Decoded, Payload, Reader};
        let link = |u: &str| Payload::new(&Content::Url(u.into())).unwrap();
        let aside = |u: &str| {
            let mut reader = Reader::default();
            reader.keep(Decoded { content: Content::Url(u.into()), p_wrong: 0.0, bits: 0, at: (0, 0), printed: link(u) });
            Aside { codes: Arc::new(CodeSet::chart().with_payload(link(u))), reader }
        };
        let mut p = PayloadState { aside: vec![aside("https://example.com/a"), aside("https://example.com/b")], ..Default::default() };
        forget_aside(&mut p, &link("https://example.com/a"));
        let left: Vec<_> = p.aside.iter().map(|a| a.reader.found().unwrap().content.clone()).collect();
        assert_eq!(left, vec![Content::Url("https://example.com/b".into())]);
    }
    use astrolabel_core::chart::shoot_chart;
    use astrolabel_core::codes::Rng;
    use astrolabel_core::sim::{CameraModel, PrintModel};

    /// The cell log is one per process: its tests take turns.
    static LOG_TEST: Mutex<()> = Mutex::new(());

    /// A recorded fix reads back as written (the layout `record_cells` documents).
    #[test]
    fn cell_log_round_trip() {
        let _turn = LOG_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut rng = Rng::new(5);
        let cam = CameraModel { width: 288, height: 288, px_per_cell: 10.0, ..Default::default() };
        let s = shoot_chart(codes(), &|_, _| 0.5, (700.3, 1200.6), &PrintModel::default(), &cam, &mut rng);
        let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
        let f = decode_chart(&img, codes(), &DecodeParams::default()).unwrap();
        let path =
            std::env::var("ASTROLABEL_CELL_LOG").map_or_else(|_| std::env::temp_dir().join(format!("cells-test-{}.bin", std::process::id())), Into::into);
        let _ = std::fs::remove_file(&path);
        *lock(cell_log()) = open_cell_log(path.clone());
        let vals = [1.5; OUT_LEN + 1];
        record_cells(1, &vals, (f.x.round() as i64, f.y.round() as i64), &soft_cells(&f.soft));
        record_cells(1, &vals, (f.x.round() as i64, f.y.round() as i64), &soft_cells(&f.soft));
        *lock(cell_log()) = None;
        let b = std::fs::read(&path).unwrap();
        let rec = 8 + 8 * (OUT_LEN + 1) + 8 + 16 + 4 + 8 * f.soft.len();
        assert_eq!(b.len(), 2 * rec);
        assert_eq!(&b[..4], b"ACEL");
        let p = 8 + 8 * (OUT_LEN + 1) + 8;
        let bi = i64::from_le_bytes(b[p..p + 8].try_into().unwrap());
        let bj = i64::from_le_bytes(b[p + 8..p + 16].try_into().unwrap());
        let n = u32::from_le_bytes(b[p + 16..p + 20].try_into().unwrap()) as usize;
        assert_eq!((bi, bj, n), (f.x.round() as i64, f.y.round() as i64, f.soft.len()));
        let q = p + 20 + 8 * (n - 1);
        let last = (
            bi + i16::from_le_bytes([b[q], b[q + 1]]) as i64,
            bj + i16::from_le_bytes([b[q + 2], b[q + 3]]) as i64,
            f32::from_le_bytes(b[q + 4..q + 8].try_into().unwrap()),
        );
        assert_eq!(last, *f.soft.last().unwrap());
        if std::env::var("ASTROLABEL_CELL_LOG").is_err() {
            let _ = std::fs::remove_file(&path);
        }
    }

    /// A version-3 record carries five values per cell.
    #[test]
    fn cell_log_v3_layout() {
        let _turn = LOG_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let path = std::env::temp_dir().join(format!("cells-v3-test-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&path);
        *lock(cell_log()) = open_cell_log(path.clone());
        let cells = [(10, 20, [0.5f32, 0.1, -0.01, 0.02, 0.03]), (12, 19, [-0.25, 0.0, 0.01, 0.2, -0.04])];
        record_cells(3, &[10.2, 19.8, 7.0], (10, 20), &cells);
        *lock(cell_log()) = None;
        let b = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(b.len(), 8 + 8 * 3 + 8 + 16 + 4 + 2 * 24);
        assert_eq!(u16::from_le_bytes([b[4], b[5]]), 3);
        let q = b.len() - 24;
        assert_eq!((i16::from_le_bytes([b[q], b[q + 1]]), i16::from_le_bytes([b[q + 2], b[q + 3]])), (2, -1));
        let v: Vec<f32> = (0..5).map(|t| f32::from_le_bytes(b[q + 4 + 4 * t..q + 8 + 4 * t].try_into().unwrap())).collect();
        assert_eq!(v, cells[1].2);
    }
}
