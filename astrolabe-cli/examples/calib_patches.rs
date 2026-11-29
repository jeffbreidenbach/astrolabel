//! Coded patches for the tone-calibration sheet (tools/calib_sheet.py): for
//! each toner (C, M, Y, K), cell size (12 and 8 px) and coverage (10–90 %), a
//! 15 mm square of real chart dots in that one toner, as the encoder makes
//! them. Writes `<dir>/<toner>_<cell>_<pct>.pgm` (0 = toner, 255 = paper, at
//! 600 dpi) and prints each patch's actual coverage.
//!
//! Usage: cargo run --release --example calib_patches -- <dir>
use astrolabe_core::codes::CodeSet;
use astrolabe_core::encode::{encode, Screen, ScreenParams, ToneImage};

fn main() {
    let dir = std::env::args().nth(1).expect("usage: calib_patches <dir>");
    std::fs::create_dir_all(&dir).unwrap();
    let codes = CodeSet::builtin();
    let side_px = (15.0 / 25.4 * 600.0) as usize; // 15 mm at 600 dpi
    for (t, name) in ["c", "m", "y", "k"].iter().enumerate() {
        for cell in [12usize, 8] {
            let n = side_px / cell;
            for pct in (10..=90).step_by(10) {
                let mut tone = [0.0f32; 4];
                tone[t] = pct as f32 / 100.0;
                // Floor in the same toner, so a patch holds one toner only.
                let params = ScreenParams { cell_px: cell, shift: 0.18, floor: 0.08, error_diffusion: true, floor_ink: t };
                let origin = (100 * t as i64 + pct as i64, 1000 + cell as i64);
                let sep = encode(&ToneImage { width: n, height: n, tones: vec![tone; n * n] }, origin, &codes, &Screen::new(params));
                let plane = &sep.planes[t];
                let cov = plane.iter().map(|&v| v as f64).sum::<f64>() / plane.len() as f64;
                let mut pgm = format!("P5\n{} {}\n255\n", sep.width, sep.height).into_bytes();
                pgm.extend(plane.iter().map(|&v| if v == 1 { 0u8 } else { 255 }));
                std::fs::write(format!("{dir}/{name}_{cell}_{pct}.pgm"), pgm).unwrap();
                println!("{name} {cell} {pct} {cov:.4}");
            }
        }
    }
}
