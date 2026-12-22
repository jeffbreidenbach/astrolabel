//! C bridge: iPhone camera frames (NV12) → chart position, the painted
//! chart, its payload, and measuring. It converts arguments and catches
//! panics; the work is `astrolabel-live`'s, shared with Android.
//!
//! The C side, with what each function takes and gives: `include/astrolabel.h`.

use astrolabel_live::{map, DecodeAsk, DecodeFrame, BAD_INPUT, OUT_LEN};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// `AstrolabelFrame` in the header.
#[repr(C)]
pub struct AstrolabelFrame {
    pub y: *const u8,
    pub y_len: usize,
    pub y_row: usize,
    pub cbcr: *const u8,
    pub cbcr_len: usize,
    pub cbcr_row: usize,
    pub width: usize,
    pub height: usize,
}

impl AstrolabelFrame {
    /// The luma and chroma planes; none if the frame's layout does not add up.
    ///
    /// # Safety
    /// The plane pointers must be null or valid for their lengths.
    unsafe fn planes(&self) -> Option<(&[u8], &[u8])> {
        let (w, h) = (self.width, self.height);
        if self.y.is_null() || self.cbcr.is_null() || w < 2 || h < 2 || w % 2 != 0 || h % 2 != 0 || self.y_row < w || self.cbcr_row < w {
            return None;
        }
        // A plane's last row may stop at its last pixel.
        let need = |row: usize, rows: usize| row.checked_mul(rows - 1)?.checked_add(w);
        if self.y_len < need(self.y_row, h)? || self.cbcr_len < need(self.cbcr_row, h / 2)? {
            return None;
        }
        Some((std::slice::from_raw_parts(self.y, self.y_len), std::slice::from_raw_parts(self.cbcr, self.cbcr_len)))
    }
}

/// Nine doubles, or none for null.
unsafe fn mat3(p: *const f64) -> Option<[f64; 9]> {
    (!p.is_null()).then(|| *(p as *const [f64; 9]))
}

/// A list handed to C: its pointer (never null), its length in `*count`.
unsafe fn give<T>(v: Vec<T>, count: *mut usize) -> *mut T {
    let b = v.into_boxed_slice();
    *count = b.len();
    Box::into_raw(b) as *mut T
}

unsafe fn take_back<T>(p: *mut T, count: usize) {
    if !p.is_null() {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, count)));
    }
}

/// # Safety
/// `frame` and its planes must be valid, `prior` null or 9 doubles, `out` null or OUT_LEN doubles.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn astrolabel_decode(
    frame: *const AstrolabelFrame,
    crop: usize,
    cx: f64,
    cy: f64,
    out_side: usize,
    blue_weight: f64,
    f_px: f64,
    pitch_mm: f64,
    prior: *const f64,
    radius: i64,
    out: *mut f64,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let f = frame.as_ref().ok_or(BAD_INPUT)?;
        let (y, u) = f.planes().ok_or(BAD_INPUT)?;
        if out.is_null() {
            return Err(BAD_INPUT);
        }
        let frame = DecodeFrame { w: f.width, h: f.height, y, y_row: f.y_row, u, u_row: f.cbcr_row, u_pix: 2 };
        let ask = DecodeAsk { crop, cx, cy, out_side, blue_weight, f_px, pitch_mm, prior: mat3(prior), radius };
        astrolabel_live::decode(&frame, &ask)
    }));
    match res {
        Ok(Ok((status, vals))) => {
            *(out as *mut [f64; OUT_LEN]) = vals;
            status
        }
        Ok(Err(code)) => code,
        Err(_) => BAD_INPUT,
    }
}

/// # Safety
/// `frame` and its planes must be valid, `hom` null or 9 doubles, `out` null or 7 doubles.
#[no_mangle]
pub unsafe extern "C" fn astrolabel_paint(frame: *const AstrolabelFrame, hom: *const f64, fx: f64, fy: f64, r_max: f64, out: *mut f64) -> i64 {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let f = frame.as_ref()?;
        let ((y, u), m) = (f.planes()?, mat3(hom)?);
        // Interleaved: Cb at even bytes, Cr at odd.
        let frame =
            map::Frame { w: f.width, h: f.height, y, y_row: f.y_row, y_pix: 1, u, u_row: f.cbcr_row, u_pix: 2, v: &u[1..], v_row: f.cbcr_row, v_pix: 2 };
        let (n, vals) = astrolabel_live::paint(&frame, &m, fx, fy, r_max);
        if !out.is_null() {
            *(out as *mut [f64; 7]) = vals;
        }
        Some(n as i64)
    }));
    res.ok().flatten().unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn astrolabel_clear() {
    let _ = catch_unwind(astrolabel_live::clear);
}

#[no_mangle]
pub extern "C" fn astrolabel_undo_clear() -> bool {
    catch_unwind(astrolabel_live::undo_clear).unwrap_or(false)
}

/// # Safety
/// `info` must hold 5 doubles and `count` one size.
#[no_mangle]
pub unsafe extern "C" fn astrolabel_state(info: *mut f64, count: *mut usize) -> *mut i32 {
    if info.is_null() || count.is_null() {
        return std::ptr::null_mut();
    }
    match catch_unwind(astrolabel_live::state).ok().flatten() {
        Some((vals, list)) => {
            *(info as *mut [f64; 5]) = vals;
            give(list, count)
        }
        None => std::ptr::null_mut(),
    }
}

/// # Safety
/// `p` and `count` must come from [`astrolabel_state`], once.
#[no_mangle]
pub unsafe extern "C" fn astrolabel_free_ints(p: *mut i32, count: usize) {
    take_back(p, count);
}

/// # Safety
/// `out` must hold TILE² pixels.
#[no_mangle]
pub unsafe extern "C" fn astrolabel_tile(tx: i32, ty: i32, out: *mut u32) -> i32 {
    if out.is_null() {
        return -1;
    }
    match catch_unwind(|| astrolabel_live::tile(tx, ty)).ok().flatten() {
        Some((version, px)) => {
            std::ptr::copy_nonoverlapping(px.as_ptr(), out, map::TILE * map::TILE);
            version
        }
        None => -1,
    }
}

/// # Safety
/// `len` must hold one size.
#[no_mangle]
pub unsafe extern "C" fn astrolabel_payload(len: *mut usize) -> *mut u8 {
    if len.is_null() {
        return std::ptr::null_mut();
    }
    match catch_unwind(astrolabel_live::payload).ok().flatten() {
        Some(b) => give(b, len),
        None => std::ptr::null_mut(),
    }
}

/// # Safety
/// `p` and `len` must come from [`astrolabel_payload`], once.
#[no_mangle]
pub unsafe extern "C" fn astrolabel_free_bytes(p: *mut u8, len: usize) {
    take_back(p, len);
}

/// # Safety
/// `luma` must be null or `len` bytes, and `count` hold one size.
#[no_mangle]
pub unsafe extern "C" fn astrolabel_measure(luma: *const u8, len: usize, width: usize, height: usize, row: usize, count: *mut usize) -> *mut f64 {
    if luma.is_null() || count.is_null() {
        return std::ptr::null_mut();
    }
    let luma = std::slice::from_raw_parts(luma, len);
    match catch_unwind(|| astrolabel_live::measure::measure_values(width, height, row, luma)).ok().flatten() {
        Some(v) => give(v, count),
        None => std::ptr::null_mut(),
    }
}

/// # Safety
/// `p` and `count` must come from [`astrolabel_measure`], once.
#[no_mangle]
pub unsafe extern "C" fn astrolabel_free_doubles(p: *mut f64, count: usize) {
    take_back(p, count);
}

/// # Safety
/// `path` must be null or a C string.
#[no_mangle]
pub unsafe extern "C" fn astrolabel_record_cells(path: *const std::ffi::c_char) {
    let path = (!path.is_null()).then(|| std::ffi::CStr::from_ptr(path)).and_then(|s| s.to_str().ok()).map(Into::into);
    let _ = catch_unwind(|| astrolabel_live::record_cells_to(path));
}
