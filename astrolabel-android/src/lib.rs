//! JNI bridge: Android camera frames (YUV_420_888) → chart position, the
//! painted chart, its payload, and measuring. It converts arguments and
//! catches panics; the work is `astrolabel-live`'s, shared with iOS.
//!
//! Kotlin side: `org.jab.astrolabe.AstrolabelDecoder` and `ChartPainter`.

use astrolabel_live::{map, DecodeAsk, DecodeFrame, BAD_INPUT, OUT_LEN};
use jni::objects::{JByteArray, JByteBuffer, JClass, JDoubleArray, JIntArray};
use jni::sys::{jboolean, jbyteArray, jdouble, jdoubleArray, jint, jintArray};
use jni::JNIEnv;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// A direct buffer's bytes, or none.
///
/// # Safety
/// The buffer must stay valid while the slice is used. Kotlin keeps camera
/// planes (the ImageProxy) and frame copies alive until the call returns.
unsafe fn bytes<'a>(env: &JNIEnv, b: &'a JByteBuffer) -> Option<&'a [u8]> {
    let ptr = env.get_direct_buffer_address(b).ok()?;
    let len = env.get_direct_buffer_capacity(b).ok()?;
    Some(std::slice::from_raw_parts(ptr, len))
}

fn doubles(env: &JNIEnv, vals: &[f64]) -> jdoubleArray {
    match env.new_double_array(vals.len() as i32) {
        Ok(arr) if env.set_double_array_region(&arr, 0, vals).is_ok() => arr.into_raw(),
        _ => std::ptr::null_mut(),
    }
}

fn ints(env: &JNIEnv, vals: &[i32]) -> jintArray {
    match env.new_int_array(vals.len() as i32) {
        Ok(arr) => {
            let _ = env.set_int_array_region(&arr, 0, vals);
            arr.into_raw()
        }
        Err(_) => std::ptr::null_mut(),
    }
}

/// Decodes a frame: see [`astrolabel_live::decode`] for the arguments, what
/// `out` (length ≥ OUT_LEN) is filled with, and the status returned. `prior`
/// has length 9, or 0 for none.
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
    let res = catch_unwind(AssertUnwindSafe(|| -> Result<(jint, [f64; OUT_LEN]), jint> {
        let mut m = [0.0f64; 9];
        let prior_len = env.get_array_length(&prior).map_err(|_| BAD_INPUT)?;
        let have_prior = prior_len == 9 && env.get_double_array_region(&prior, 0, &mut m).is_ok();
        if y_row_stride <= 0 || u_row_stride <= 0 || u_pixel_stride <= 0 {
            return Err(BAD_INPUT);
        }
        // SAFETY: CameraX image planes are direct buffers that stay valid
        // until the ImageProxy is closed, which Kotlin does after we return.
        let (y, u) = unsafe { (bytes(&env, &y_buf).ok_or(BAD_INPUT)?, bytes(&env, &u_buf).ok_or(BAD_INPUT)?) };
        let frame = DecodeFrame {
            w: width as usize,
            h: height as usize,
            y,
            y_row: y_row_stride as usize,
            u,
            u_row: u_row_stride as usize,
            u_pix: u_pixel_stride as usize,
        };
        let prior = have_prior.then_some(m);
        let ask = DecodeAsk { crop: crop as usize, cx, cy, out_side: out_side.max(32) as usize, blue_weight, f_px, pitch_mm, prior, radius: radius as i64 };
        astrolabel_live::decode(&frame, &ask)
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

/// Starts recording every accepted fix's cells to `path` (appending), or
/// stops if `path` is null.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_AstrolabelDecoder_nativeRecordCells<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    path: jni::objects::JString<'l>,
) {
    let path: Option<String> = if path.is_null() { None } else { env.get_string(&path).ok().map(|s| s.into()) };
    let _ = catch_unwind(|| astrolabel_live::record_cells_to(path.map(Into::into)));
}

/// The payload of the chart being read, or null: see [`astrolabel_live::payload`].
/// Takes up to about a second for large payloads: call it off the camera thread.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_AstrolabelDecoder_nativePayload<'l>(env: JNIEnv<'l>, _class: JClass<'l>) -> jbyteArray {
    let found = catch_unwind(astrolabel_live::payload).ok().flatten();
    match found.and_then(|s| env.byte_array_from_slice(&s).ok()) {
        Some(s) => s.into_raw(),
        None => std::ptr::null_mut(),
    }
}

/// Measures a `width × height` luma image (`row_stride` bytes a row; 0 is
/// black). Returns [cell pitch px, RMS px, angle, then x, y, dx, dy per cell] (see
/// [`astrolabel_live::measure::measure_luma`]), or null when nothing is measured.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_AstrolabelDecoder_nativeMeasure<'l>(
    env: JNIEnv<'l>,
    _class: JClass<'l>,
    width: jint,
    height: jint,
    row_stride: jint,
    luma: JByteArray<'l>,
) -> jdoubleArray {
    let res = catch_unwind(AssertUnwindSafe(|| {
        if width <= 0 || height <= 0 || row_stride <= 0 {
            return None;
        }
        let luma = env.convert_byte_array(&luma).ok()?;
        astrolabel_live::measure::measure_values(width as usize, height as usize, row_stride as usize, &luma)
    }));
    match res.ok().flatten() {
        Some(vals) => doubles(&env, &vals),
        None => std::ptr::null_mut(),
    }
}

/// Paints what the frame shows within `r_max` cells of the fix (fx, fy) onto
/// the map; `hom` maps chart cells to frame pixels. Returns map pixels
/// written, or −1 on bad input; `out` as [`astrolabel_live::paint`] says.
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
    let res = catch_unwind(AssertUnwindSafe(|| -> Option<jint> {
        let mut m = [0.0f64; 9];
        env.get_double_array_region(&hom, 0, &mut m).ok()?;
        // SAFETY: as in nativeDecode, the planes outlive this call.
        let (y, u, v) = unsafe { (bytes(&env, &y_buf)?, bytes(&env, &u_buf)?, bytes(&env, &v_buf)?) };
        let frame = map::Frame {
            w: width as usize,
            h: height as usize,
            y,
            y_row: y_row as usize,
            y_pix: y_pix as usize,
            u,
            u_row: u_row as usize,
            u_pix: u_pix as usize,
            v,
            v_row: v_row as usize,
            v_pix: v_pix as usize,
        };
        let (n, vals) = astrolabel_live::paint(&frame, &m, fx, fy, r_max);
        let _ = env.set_double_array_region(&out, 0, &vals);
        Some(n as jint)
    }));
    res.ok().flatten().unwrap_or(-1)
}

#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeClear<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) {
    let _ = catch_unwind(astrolabel_live::clear);
}

/// Restores the map from before the last clear; false if there is none.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeUndoClear<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) -> jboolean {
    catch_unwind(astrolabel_live::undo_clear).unwrap_or(false) as jboolean
}

/// Fills `out` (length ≥ 5) with generation, minX, minY, maxX, maxY (NaN when
/// empty) and returns the tiles as [tx, ty, version, …]; null while a paint
/// holds the map.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeState<'l>(env: JNIEnv<'l>, _class: JClass<'l>, out: JDoubleArray<'l>) -> jintArray {
    let Some((info, list)) = catch_unwind(astrolabel_live::state).ok().flatten() else { return std::ptr::null_mut() };
    let _ = env.set_double_array_region(&out, 0, &info);
    ints(&env, &list)
}

/// Copies tile (tx, ty)'s ARGB pixels into `out` (TILE²); returns its
/// version, or −1 if there is no such tile or a paint holds the map.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeTile<'l>(env: JNIEnv<'l>, _class: JClass<'l>, tx: jint, ty: jint, out: JIntArray<'l>) -> jint {
    let Some((version, px)) = catch_unwind(|| astrolabel_live::tile(tx, ty)).ok().flatten() else { return -1 };
    // Java ints are signed: the same ARGB bits.
    let px: Vec<i32> = px.into_iter().map(|v| v as i32).collect();
    if env.set_int_array_region(&out, 0, &px).is_err() {
        return -1;
    }
    version
}

/// Ring telemetry of the last paint (see [`map::Map::rings`]); null while busy.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_ChartPainter_nativeRings<'l>(env: JNIEnv<'l>, _class: JClass<'l>) -> jintArray {
    match catch_unwind(astrolabel_live::rings).ok().flatten() {
        Some(r) => ints(&env, &r),
        None => std::ptr::null_mut(),
    }
}
