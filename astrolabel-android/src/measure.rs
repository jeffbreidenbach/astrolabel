//! Measure: one image's cells and their deviations from the lattice.
//!
//! Kotlin side: `org.jab.astrolabe.AstrolabelDecoder.nativeMeasure(...)`.
//! It takes a plain luma buffer, not a camera frame, so any image (an
//! analysis frame, a full-resolution still) can be measured.

use astrolabel_core::codes::CodeSet;
use astrolabel_core::region::{lattice_residuals, lattice_residuals_cells, locate_cells, Pixels};
use jni::objects::{JByteArray, JClass};
use jni::sys::{jdoubleArray, jint};
use jni::JNIEnv;
use std::sync::Arc;

/// One image measured: the fix's cell pitch (image px), the RMS deviation
/// (image px), the chart's +x axis in the image (radians, image y down) and,
/// per cell, its position x, y (image px) and its deviation
/// dx, dy from the projective lattice that best fits all of them: as long
/// as its offset in chart cells ([`lattice_residuals_cells`]), pointing the
/// way it lies in the image. None without an accepted fix or with fewer
/// than 8 cells.
pub fn measure_luma(width: usize, height: usize, row_stride: usize, luma: &[u8]) -> Option<(f64, f64, f64, Vec<[f64; 4]>)> {
    if width < 32 || height < 32 || row_stride < width || luma.len() < (height - 1) * row_stride + width {
        return None;
    }
    let packed: std::borrow::Cow<[u8]> = if row_stride == width {
        luma[..width * height].into()
    } else {
        luma.chunks(row_stride).take(height).flat_map(|r| &r[..width]).copied().collect::<Vec<u8>>().into()
    };
    // The code decoding uses now; if that finds no fix, the other kind of
    // chart (with data cells, or without). Measuring changes neither.
    let first = super::active_codes();
    let other: &Arc<CodeSet> = if first.split { super::plain_codes() } else { super::split_codes() };
    let (fix, cells) = [&first, other].into_iter().find_map(|cs| locate_cells(width, height, Pixels::Gray(&packed), cs).ok())?;
    if cells.len() < 8 {
        return None;
    }
    let (px, cl) = (lattice_residuals(&cells), lattice_residuals_cells(&cells));
    let rms_px = (px.iter().map(|d| d.0 * d.0 + d.1 * d.1).sum::<f64>() / px.len() as f64).sqrt();
    let dev = px.iter().zip(&cl).map(|(p, c)| {
        let (lp, lc) = (p.0.hypot(p.1), c.0.hypot(c.1));
        let k = if lp > 0.0 && lc.is_finite() { lc / lp } else { 0.0 };
        (p.0 * k, p.1 * k)
    });
    Some((fix.cell_px, rms_px, fix.angle, cells.iter().zip(dev).map(|(c, d)| [c.x, c.y, d.0, d.1]).collect()))
}

/// Measures a `width × height` luma image (`row_stride` bytes a row; 0 is
/// black). Returns [cell pitch px, RMS px, angle, then x, y, dx, dy per cell] (see
/// [`measure_luma`]), or null when nothing is measured.
#[no_mangle]
pub extern "system" fn Java_org_jab_astrolabe_AstrolabelDecoder_nativeMeasure<'l>(
    env: JNIEnv<'l>,
    _class: JClass<'l>,
    width: jint,
    height: jint,
    row_stride: jint,
    luma: JByteArray<'l>,
) -> jdoubleArray {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if width <= 0 || height <= 0 || row_stride <= 0 {
            return None;
        }
        let bytes = env.convert_byte_array(&luma).ok()?;
        let (pitch, rms_px, angle, cells) = measure_luma(width as usize, height as usize, row_stride as usize, &bytes)?;
        Some([pitch, rms_px, angle].into_iter().chain(cells.into_iter().flatten()).collect::<Vec<f64>>())
    }));
    let Some(vals) = res.ok().flatten() else { return std::ptr::null_mut() };
    match env.new_double_array(vals.len() as i32) {
        Ok(arr) => {
            if env.set_double_array_region(&arr, 0, &vals).is_err() {
                return std::ptr::null_mut();
            }
            arr.into_raw()
        }
        Err(_) => std::ptr::null_mut(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astrolabel_core::chart::shoot_chart;
    use astrolabel_core::codes::Rng;
    use astrolabel_core::sim::{CameraModel, PrintModel};

    /// A simulated photo measures: many cells, all inside the image, with
    /// deviations well under a cell; padded rows read the same.
    #[test]
    fn measures_a_photo() {
        let mut rng = Rng::new(7);
        let cam = CameraModel { width: 400, height: 300, px_per_cell: 9.0, ..Default::default() };
        let s = shoot_chart(super::super::codes(), &|_, _| 0.5, (900.4, 600.7), &PrintModel::default(), &cam, &mut rng);
        let gray: Vec<u8> = s.rgb.chunks(3).map(|p| ((299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32 + 500) / 1000) as u8).collect();
        let (pitch, rms_px, _, cells) = measure_luma(s.width, s.height, s.width, &gray).expect("measured");
        assert!(rms_px < 0.5 * pitch, "RMS {rms_px} px");
        assert!((pitch - 9.0).abs() < 1.0, "pitch {pitch}");
        assert!(cells.len() > 400, "{} cells", cells.len());
        for c in &cells {
            assert!((0.0..s.width as f64).contains(&c[0]) && (0.0..s.height as f64).contains(&c[1]));
            assert!(c[2].hypot(c[3]) < 0.5, "deviation {:?} cells", c);
        }
        // The same image with 16 bytes of padding a row.
        let stride = s.width + 16;
        let mut padded = vec![0u8; stride * s.height];
        for (r, row) in gray.chunks(s.width).enumerate() {
            padded[r * stride..r * stride + s.width].copy_from_slice(row);
        }
        assert_eq!(measure_luma(s.width, s.height, stride, &padded).expect("padded").3, cells);
        // No chart: nothing.
        assert!(measure_luma(s.width, s.height, s.width, &vec![200u8; s.width * s.height]).is_none());
    }
}
