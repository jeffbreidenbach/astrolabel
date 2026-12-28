//! Measure: one image's cells and their deviations from the lattice.
//!
//! It takes a plain luma buffer, not a camera frame, so any image (an
//! analysis frame, a full-resolution still) can be measured.

use astrolabel_core::region::{lattice_residuals, lattice_residuals_px, locate_cells, Pixels};

/// One image measured: the fix's cell pitch (image px), the RMS deviation
/// (image px), the chart's +x axis in the image (radians, image y down) and,
/// per cell, its position x, y (image px) and its deviation
/// dx, dy from the projective lattice that best fits all of them: as long
/// as its offset in chart cells ([`lattice_residuals`]), pointing the
/// way it lies in the image. None without an accepted fix or with fewer
/// than 8 cells.
///
/// A close-up, whose cells are too large for the chart search, is found on a
/// smaller copy but measured as given (see [`locate_cells`]).
pub fn measure_luma(width: usize, height: usize, row_stride: usize, luma: &[u8]) -> Option<(f64, f64, f64, Vec<[f64; 4]>)> {
    if width < 32 || height < 32 || row_stride < width || luma.len() < (height - 1) * row_stride + width {
        return None;
    }
    let packed: std::borrow::Cow<[u8]> = if row_stride == width {
        luma[..width * height].into()
    } else {
        luma.chunks(row_stride).take(height).flat_map(|r| &r[..width]).copied().collect::<Vec<u8>>().into()
    };
    // Either kind of chart (the fix says which). The position code alone,
    // whatever payload was read last: this may be another chart.
    let (fix, cells) = locate_cells(width, height, Pixels::Gray(&packed), super::codes()).ok()?;
    if cells.len() < 8 {
        return None;
    }
    let (px, cl) = (lattice_residuals_px(&cells), lattice_residuals(&cells));
    let rms_px = (px.iter().map(|d| d.0 * d.0 + d.1 * d.1).sum::<f64>() / px.len() as f64).sqrt();
    let dev = px.iter().zip(&cl).map(|(p, c)| {
        let (lp, lc) = (p.0.hypot(p.1), c.0.hypot(c.1));
        let k = if lp > 0.0 && lc.is_finite() { lc / lp } else { 0.0 };
        (p.0 * k, p.1 * k)
    });
    Some((fix.cell_px, rms_px, fix.angle, cells.iter().zip(dev).map(|(c, d)| [c.x, c.y, d.0, d.1]).collect()))
}

/// [`measure_luma`] as one flat list for the bridges: cell pitch px, RMS px,
/// angle, then x, y, dx, dy per cell.
pub fn measure_values(width: usize, height: usize, row_stride: usize, luma: &[u8]) -> Option<Vec<f64>> {
    let (pitch, rms_px, angle, cells) = measure_luma(width, height, row_stride, luma)?;
    Some([pitch, rms_px, angle].into_iter().chain(cells.into_iter().flatten()).collect())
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

    /// A chart measures whatever payload was read before it, off another chart.
    #[test]
    fn measures_after_another_payload() {
        use astrolabel_core::payload::{Message, Payload};
        let _turn = super::super::tests::STATE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        super::super::set_printed(Some(&Message::new(&Payload::Url("https://example.com/a".into())).unwrap()));
        let cam = CameraModel { width: 400, height: 300, px_per_cell: 9.0, ..Default::default() };
        let s = shoot_chart(super::super::codes(), &|_, _| 0.5, (900.4, 600.7), &PrintModel::default(), &cam, &mut Rng::new(7));
        let gray: Vec<u8> = s.rgb.chunks(3).map(|p| p[1]).collect();
        let measured = measure_luma(s.width, s.height, s.width, &gray);
        super::super::set_printed(None);
        assert!(measured.expect("measured").3.len() > 400);
    }

    /// A close-up whose cells are too large for the chart search measures all
    /// the same, in the photo's own pixels.
    #[test]
    fn measures_a_close_up() {
        let (w, h, px) = (1441, 1080, 80.0);
        let cam = CameraModel { width: w, height: h, px_per_cell: px, angle: 0.3, blur_px: 2.5, noise: 3.0, ..Default::default() };
        let s = shoot_chart(super::super::codes(), &|_, _| 0.5, (500.0, 700.0), &PrintModel::default(), &cam, &mut Rng::new(3));
        let gray: Vec<u8> = s.rgb.chunks(3).map(|p| ((299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32 + 500) / 1000) as u8).collect();
        let (pitch, rms_px, _, cells) = measure_luma(w, h, w, &gray).expect("measured");
        assert!((pitch - px).abs() < 0.05 * px, "pitch {pitch}");
        assert!(rms_px < 0.1 * px, "RMS {rms_px} px");
        // Most of the image's cells, reaching across it.
        assert!(cells.len() as f64 > 0.6 * (w * h) as f64 / (px * px), "{} cells", cells.len());
        for (k, side) in [(0, w as f64), (1, h as f64)] {
            let (lo, hi) = cells.iter().fold((f64::MAX, f64::MIN), |(a, b), c| (a.min(c[k]), b.max(c[k])));
            assert!(lo > 0.0 && lo < 0.2 * side && hi > 0.8 * side && hi < side, "{lo}–{hi} of {side}");
        }
    }
}
