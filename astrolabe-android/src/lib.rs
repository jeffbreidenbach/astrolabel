//! JNI bridge: Android camera frames (YUV_420_888) → chart position.
//!
//! Kotlin side: `dev.astrolabe.app.AstrolabeDecoder.nativeDecode(...)`.

use astrolabe_core::codes::CodeSet;
use astrolabe_core::decode::{decode, decode_tracked, mat3_mul, pose_from_homography, DecodeError, DecodeParams, Image};
use jni::objects::{JByteBuffer, JClass, JDoubleArray, JIntArray, JObjectArray, ReleaseMode};
use jni::sys::{jdouble, jint};
use jni::JNIEnv;
use std::sync::OnceLock;

fn codes() -> &'static CodeSet {
    static CODES: OnceLock<CodeSet> = OnceLock::new();
    CODES.get_or_init(CodeSet::builtin)
}

/// Status codes returned to Kotlin.
pub const OK: jint = 0;
pub const LOW_CONFIDENCE: jint = 1;
pub const NO_LATTICE: jint = 2;
pub const TOO_FEW_CELLS: jint = 3;
pub const BAD_INPUT: jint = 4;
pub const OUT_LEN: usize = 21;

/// Decodes the centre `crop × crop` region of a YUV_420_888 frame, first
/// shrinking it (area average) to at most `out_side × out_side` pixels.
///
/// `f_px` is the lens focal length in frame pixels and `pitch_mm` the printed
/// cell pitch; both are only used for the pose (0 skips it).
///
/// `out` (length ≥ OUT_LEN) is filled for OK and LOW_CONFIDENCE with:
/// * 0..6: x, y (global cells at the crop centre), angle (radians), cell pitch
///   in frame pixels, confidence, number of cells used;
/// * 6..15: homography from chart cells to *frame* pixels (row-major, frame
///   in sensor orientation, pixel centres at integers);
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
        let x0 = ((w - side) / 2) & !1;
        let y0 = ((h - side) / 2) & !1;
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
        let target = (out_side.max(32) as usize).min(side);
        let img = img.downsample(target, target);
        let scale = side as f64 / target as f64;
        let params = DecodeParams::default();
        // Decoder pixel p (centre) sits at frame coordinate x0 + (p + 0.5)·scale − 0.5.
        let off = 0.5 * scale - 0.5;
        let to_frame = [scale, 0.0, x0 as f64 + off, 0.0, scale, y0 as f64 + off, 0.0, 0.0, 1.0];
        let pack = |f: &astrolabe_core::decode::Fix| {
            let hf = mat3_mul(&to_frame, &f.h);
            let mut o = [f64::NAN; OUT_LEN];
            o[..6].copy_from_slice(&[f.x, f.y, f.angle, f.cell_px * scale, f.confidence, f.cells as f64]);
            o[6..15].copy_from_slice(&hf);
            if f_px > 0.0 && pitch_mm > 0.0 {
                // Page millimetres around the decoded point → frame pixels.
                let mm = [1.0 / pitch_mm, 0.0, f.x, 0.0, 1.0 / pitch_mm, f.y, 0.0, 0.0, 1.0];
                let hl = mat3_mul(&hf, &mm);
                if let Some(p) = pose_from_homography(&hl, f_px, (w as f64 - 1.0) / 2.0, (h as f64 - 1.0) / 2.0) {
                    o[15..20].copy_from_slice(&[p.distance_mm, p.height_mm, p.tilt_deg, p.tilt_dir_deg, p.roll_deg]);
                }
            }
            o
        };
        // Tracking first, in decoder-image coordinates (inverse of to_frame).
        let mut tracked = false;
        let mut result = Err(DecodeError::NoLattice);
        if have_prior {
            let from_frame = [1.0 / scale, 0.0, -(x0 as f64 + off) / scale, 0.0, 1.0 / scale, -(y0 as f64 + off) / scale, 0.0, 0.0, 1.0];
            let prior_img = mat3_mul(&from_frame, &prior_frame);
            result = decode_tracked(&img, codes(), &params, &prior_img, radius.max(1) as i64);
            tracked = result.is_ok();
        }
        if !tracked {
            result = decode(&img, codes(), &params);
        }
        let pack = |f: &astrolabe_core::decode::Fix| {
            let mut o = pack(f);
            o[20] = if tracked { 1.0 } else { 0.0 };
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

/// Paints the chart square |x − fx|, |y − fy| ≤ r (cells) of one camera frame
/// into up to four map tiles (2 × 2, the first at tile (tx0, ty0)), for the
/// app's map view. `h` maps chart cells to frame pixels. A map pixel g
/// covers chart x = (g + 0.5) / ppc − 0.5. Pixels in the outer `feather`
/// fraction of the square are blended with what is there; the rest replace
/// it. `tiles` holds four int[tile·tile] ARGB arrays or nulls (row-major
/// 2 × 2). Returns a bitmask of the tiles written, or −1 on bad input.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_dev_astrolabe_app_ChartPainter_nativePaint<'l>(
    mut env: JNIEnv<'l>,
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
    r: jdouble,
    feather: jdouble,
    ppc: jint,
    tile: jint,
    tx0: jint,
    ty0: jint,
    tiles: JObjectArray<'l>,
) -> jint {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Option<jint> {
        let plane = |env: &JNIEnv, b: &JByteBuffer| -> Option<&[u8]> {
            let ptr = env.get_direct_buffer_address(b).ok()?;
            let len = env.get_direct_buffer_capacity(b).ok()?;
            // SAFETY: as in nativeDecode, the planes outlive this call.
            Some(unsafe { std::slice::from_raw_parts(ptr, len) })
        };
        let (ys, us, vs) = (plane(&env, &y_buf)?, plane(&env, &u_buf)?, plane(&env, &v_buf)?);
        let mut m = [0.0f64; 9];
        env.get_double_array_region(&hom, 0, &mut m).ok()?;
        let arrays: Vec<Option<JIntArray>> = (0..4)
            .map(|i| {
                let o = env.get_object_array_element(&tiles, i).ok()?;
                if o.is_null() { None } else { Some(JIntArray::from(o)) }
            })
            .collect();
        let mut elems = Vec::with_capacity(4);
        for a in &arrays {
            elems.push(match a {
                // SAFETY: each tile array is only touched here while we hold it.
                Some(a) => Some(unsafe { env.get_array_elements(a, ReleaseMode::CopyBack) }.ok()?),
                None => None,
            });
        }
        let (w, h) = (width as usize, height as usize);
        let (yr, yp, ur, up, vr, vp) = (y_row as usize, y_pix as usize, u_row as usize, u_pix as usize, v_row as usize, v_pix as usize);
        let ppcf = ppc as f64;
        let t = tile as i64;
        let g0x = ((fx - r + 0.5) * ppcf - 0.5).ceil() as i64;
        let g1x = ((fx + r + 0.5) * ppcf - 0.5).floor() as i64;
        let g0y = ((fy - r + 0.5) * ppcf - 0.5).ceil() as i64;
        let g1y = ((fy + r + 0.5) * ppcf - 0.5).floor() as i64;
        let lum = |x: usize, y: usize| ys.get(y * yr + x * yp).copied().unwrap_or(0) as f64;
        let mut touched = 0;
        for gy in g0y..=g1y {
            let cy = (gy as f64 + 0.5) / ppcf - 0.5;
            let tyi = gy.div_euclid(t) - ty0 as i64;
            if !(0..2).contains(&tyi) { continue; }
            for gx in g0x..=g1x {
                let txi = gx.div_euclid(t) - tx0 as i64;
                if !(0..2).contains(&txi) { continue; }
                let k = (tyi * 2 + txi) as usize;
                let Some(Some(px)) = elems.get_mut(k) else { continue };
                let cx = (gx as f64 + 0.5) / ppcf - 0.5;
                let d = (cx - fx).abs().max((cy - fy).abs()) / r;
                let a = ((1.0 - d) / feather).clamp(0.0, 1.0);
                if a <= 0.0 { continue; }
                let ww = m[6] * cx + m[7] * cy + m[8];
                if ww <= 0.0 { continue; }
                let sx = (m[0] * cx + m[1] * cy + m[2]) / ww;
                let sy = (m[3] * cx + m[4] * cy + m[5]) / ww;
                if !(sx >= 0.0 && sy >= 0.0 && sx < w as f64 - 1.0 && sy < h as f64 - 1.0) { continue; }
                let (ix, iy) = (sx as usize, sy as usize);
                let (ax, ay) = (sx - ix as f64, sy - iy as f64);
                let yy = (1.0 - ay) * ((1.0 - ax) * lum(ix, iy) + ax * lum(ix + 1, iy))
                    + ay * ((1.0 - ax) * lum(ix, iy + 1) + ax * lum(ix + 1, iy + 1));
                let (cxi, cyi) = (ix / 2, iy / 2);
                let u = us.get(cyi * ur + cxi * up).copied().unwrap_or(128) as f64 - 128.0;
                let v = vs.get(cyi * vr + cxi * vp).copied().unwrap_or(128) as f64 - 128.0;
                // Full-range BT.601, as camera YUV is.
                let mut rgb = [yy + 1.402 * v, yy - 0.344136 * u - 0.714136 * v, yy + 1.772 * u];
                let idx = ((gy - (ty0 as i64 + tyi) * t) * t + (gx - (tx0 as i64 + txi) * t)) as usize;
                let old = px[idx] as u32;
                if old >> 24 != 0 && a < 1.0 {
                    for (c, sh) in rgb.iter_mut().zip([16, 8, 0]) {
                        *c = a * *c + (1.0 - a) * ((old >> sh) & 0xff) as f64;
                    }
                }
                let [rr, gg, bb] = rgb.map(|c| c.round().clamp(0.0, 255.0) as u32);
                px[idx] = (0xff00_0000 | (rr << 16) | (gg << 8) | bb) as i32;
                touched |= 1 << k;
            }
        }
        drop(elems);
        Some(touched)
    }));
    match res {
        Ok(Some(t)) => t,
        _ => -1,
    }
}
