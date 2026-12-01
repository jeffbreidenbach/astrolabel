//! How finely `locate_cells` measures cell positions: a flat gray chart is
//! printed (toner spread 0.7 device px) and scanned in simulation, and the
//! cells' residuals from the best-fit lattice are measured. The simulated
//! print has no jitter, so every residual is measurement error.
//!
//! cargo run --release -p astrolabe-core --example jitterbench
//!
//! Optional: GRAYS=0.25,0.45 DPIS=300,600 NOISES=0,3 and PGM=<file> (writes
//! the last scan).
use astrolabe_core::chart::{encode_chart_cmyk_tilted, TILT_DEG};
use astrolabe_core::codes::{CodeSet, Rng};
use astrolabe_core::region::{lattice_residuals, locate_cells, measure_cells, LocatedCell, Pixels};
use astrolabe_core::sim::gaussian_blur;

fn list(name: &str, default: &str) -> Vec<f64> {
    std::env::var(name).unwrap_or(default.into()).split(',').map(|v| v.parse().unwrap()).collect()
}

/// A `side` × `side` device px flat chart at black coverage `gray`, printed:
/// reflectance 0..1.
fn print(side: usize, gray: f32, codes: &CodeSet) -> Vec<f32> {
    let [_, _, _, k] = encode_chart_cmyk_tilted(side, side, (600, 600), TILT_DEG, codes, &|_, _| [0.0, 0.0, 0.0, gray]);
    let mut ink: Vec<f32> = k.iter().map(|&v| v as f32).collect();
    gaussian_blur(&mut ink, side, side, 0.7);
    ink.iter().map(|&i| 1.0 - 0.92 * i.clamp(0.0, 1.0)).collect()
}

/// Scans a printed `side` × `side` device px (600 dpi) sheet at `dpi`:
/// optics blur of 0.5 scanner px, 8-bit gray with Gaussian noise.
fn scan(refl: &[f32], side: usize, dpi: f64, noise: f64, rng: &mut Rng) -> (usize, Vec<u8>) {
    let f = dpi / 600.0; // scanner px per device px
    let mut r = refl.to_vec();
    let sigma = (0.5f64 / f).hypot(if f < 1.0 { 0.5 / f } else { 0.0 });
    gaussian_blur(&mut r, side, side, sigma);
    let n = ((side as f64 - 2.0) * f) as usize;
    let (ox, oy) = (rng.f64(), rng.f64());
    let mut out = vec![0u8; n * n];
    for v in 0..n {
        for u in 0..n {
            let (x, y) = ((u as f64 + 0.5) / f - 0.5 + ox, (v as f64 + 0.5) / f - 0.5 + oy);
            let (x0, y0) = (x as usize, y as usize);
            let (tx, ty) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
            let p = |xx: usize, yy: usize| r[yy * side + xx];
            let s = (p(x0, y0) * (1.0 - tx) + p(x0 + 1, y0) * tx) * (1.0 - ty) + (p(x0, y0 + 1) * (1.0 - tx) + p(x0 + 1, y0 + 1) * tx) * ty;
            out[v * n + u] = (12.0 + 228.0 * s as f64 + noise * rng.gauss()).round().clamp(0.0, 255.0) as u8;
        }
    }
    (n, out)
}

fn main() {
    let codes = CodeSet::chart();
    let side = 2400; // 4 inches, about 150 cells each way
    let mut rng = Rng::new(7);
    println!("                          locate_cells               measure_cells");
    println!("gray  dpi  cell px  noise   cells  rms px  p95 px  rms cell   cells  rms px  p95 px  rms cell  time");
    for gray in list("GRAYS", "0.25,0.45,0.6,0.75") {
        let refl = print(side, gray as f32, &codes);
        for dpi in list("DPIS", "300,600,1200") {
            for noise in list("NOISES", "0,3") {
                let (n, img) = scan(&refl, side, dpi, noise, &mut rng);
                if let Ok(p) = std::env::var("PGM") {
                    let mut f = format!("P5\n{n} {n}\n255\n").into_bytes();
                    f.extend_from_slice(&img);
                    std::fs::write(p, f).unwrap();
                }
                let cell = 16.0 * dpi / 600.0;
                let stats = |cells: &[LocatedCell]| {
                    let mut r: Vec<f64> = lattice_residuals(cells).iter().map(|d| d.0.hypot(d.1)).collect();
                    r.sort_by(f64::total_cmp);
                    let rms = (r.iter().map(|v| v * v).sum::<f64>() / r.len() as f64).sqrt();
                    format!("{:6}  {rms:6.3}  {:6.3}  {:7.4}", r.len(), r[(r.len() - 1) * 95 / 100], rms / cell)
                };
                let a = match locate_cells(n, n, Pixels::Gray(&img), &codes) {
                    Ok((_, cells)) => stats(&cells),
                    Err(e) => format!("no fix: {e:?}").chars().take(36).collect(),
                };
                let t = std::time::Instant::now();
                let b = match measure_cells(n, n, Pixels::Gray(&img), &codes) {
                    Ok((_, cells)) => stats(&cells),
                    Err(e) => format!("no fix: {e:?}").chars().take(36).collect(),
                };
                println!("{gray:.2}  {dpi:4}  {cell:5.1}  {noise:5}  {a}   {b}  {:.1} s", t.elapsed().as_secs_f64());
            }
        }
    }
}
