//! Tone response of chart dots on a laser printer.
//!
//! Chart dots are larger and more irregular than the fine screen a printer
//! uses for its own tones, and they lose toner at their edges, so a given
//! coverage of chart dots looks lighter than the same tone printed plainly:
//! 50 % black in 12 px cells looks like a plain 33 % gray. [`chart_coverage`]
//! gives the dot coverage that looks like a wanted plain tone.
//!
//! Measured on a Brother HL-3170CDW at 600 dpi with tools/calib_sheet.py and
//! tools/calib_measure.py, at 12 and 8 px cells. Black was measured in black
//! toner. Cyan was measured cleanly; magenta and yellow use the cyan curve,
//! since the camera could not separate their darker plain patches. Above
//! 80 % the curves run straight to solid toner (100 % looks like 100 %),
//! since the camera could not separate the darkest plain patches either.

/// Plain tone (in percent) that chart coverage 0, 10, ..., 80, 100 % looks like.
const COVERAGE: [f32; 10] = [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 100.0];
const BLACK_12: [f32; 10] = [0.0, 9.0, 15.0, 20.0, 27.0, 33.0, 42.0, 51.0, 62.0, 100.0];
const BLACK_8: [f32; 10] = [0.0, 10.0, 16.0, 22.0, 30.0, 37.0, 46.0, 56.0, 65.0, 100.0];
const CYAN_12: [f32; 10] = [0.0, 5.3, 10.8, 17.5, 22.8, 27.3, 35.3, 45.7, 57.1, 100.0];
const CYAN_8: [f32; 10] = [0.0, 6.2, 12.8, 20.2, 25.0, 30.0, 39.4, 47.3, 62.3, 100.0];

/// Inverse of a rising piecewise-linear curve `looks` over `COVERAGE`.
fn invert(looks: &[f32; 10], plain: f32) -> f32 {
    let p = plain.clamp(0.0, 100.0);
    for k in 1..looks.len() {
        if p <= looks[k] {
            let t = (p - looks[k - 1]) / (looks[k] - looks[k - 1]);
            return COVERAGE[k - 1] + t * (COVERAGE[k] - COVERAGE[k - 1]);
        }
    }
    100.0
}

/// Chart dot coverage (0..=1) of toner `toner` (0 c, 1 m, 2 y, 3 k) in cells
/// of `cell_px` device pixels that looks like plain tone `plain` (0..=1).
/// Between 8 and 12 px the two measured curves are blended; outside, the
/// nearer one is used.
pub fn chart_coverage(toner: usize, cell_px: usize, plain: f32) -> f32 {
    let (c12, c8) = if toner == 3 { (&BLACK_12, &BLACK_8) } else { (&CYAN_12, &CYAN_8) };
    let p = plain * 100.0;
    let w = ((cell_px as f32 - 8.0) / 4.0).clamp(0.0, 1.0);
    ((1.0 - w) * invert(c8, p) + w * invert(c12, p)) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_points_and_ends() {
        assert!((chart_coverage(3, 12, 0.33) - 0.50).abs() < 1e-4);
        assert!((chart_coverage(3, 8, 0.37) - 0.50).abs() < 1e-4);
        assert_eq!(chart_coverage(0, 12, 0.0), 0.0);
        assert_eq!(chart_coverage(1, 12, 1.0), 1.0);
        let mut last = 0.0;
        for i in 0..=100 {
            let c = chart_coverage(2, 10, i as f32 / 100.0);
            assert!(c >= last);
            last = c;
        }
    }
}
