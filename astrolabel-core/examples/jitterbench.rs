//! How finely `locate_cells` measures cell positions: a flat gray chart is
//! printed (toner spread 0.7 device px) and scanned in simulation, and the
//! cells' residuals from the best-fit lattice are measured. The simulated
//! print has no jitter, so every residual is measurement error.
//!
//! cargo run --release -p astrolabel-core --example jitterbench
//!
//! Optional: GRAYS=0.25,0.45 DPIS=300,600 NOISES=0,3 and PGM=<file> (writes
//! the last scan).
//!
//! JITTERS=band:0.1:80,cell:0.1 instead prints with known jitter (device px):
//! `band:<amplitude>:<period>` moves toner along the sheet's y by a sine of y,
//! `cell:<sigma>` moves each cell by a random offset; then compares
//! `locate_cells` with the truth: the gain (measured / true) and the error
//! left, across and along each cell's strokes.
use astrolabel_core::chart::{encode_chart_cmyk_scaled, tilted_map, CELL, PRINT_CELL, TILT_DEG};
use astrolabel_core::codes::{CodeSet, Rng};
use astrolabel_core::region::{lattice_residuals, locate_cells, LocatedCell, Pixels};
use astrolabel_core::sim::gaussian_blur;

/// Chart px per device px: cells of the default printed size, 1.355 mm.
const SCALE: f64 = CELL as f64 / PRINT_CELL as f64;

fn list(name: &str, default: &str) -> Vec<f64> {
    std::env::var(name).unwrap_or(default.into()).split(',').map(|v| v.parse().unwrap()).collect()
}

/// A `side` × `side` device px flat chart at black coverage `gray`, printed:
/// reflectance 0..1.
fn print(side: usize, gray: f32, codes: &CodeSet) -> Vec<f32> {
    let [_, _, _, k] = encode_chart_cmyk_scaled(side, side, (600, 600), TILT_DEG, SCALE, codes, &|_, _| [0.0, 0.0, 0.0, gray]);
    let mut ink: Vec<f32> = k.iter().map(|&v| v as f32).collect();
    gaussian_blur(&mut ink, side, side, 0.7);
    ink.iter().map(|&i| 1.0 - 0.92 * i.clamp(0.0, 1.0)).collect()
}

/// Scans a printed `side` × `side` device px (600 dpi) sheet at `dpi`:
/// optics blur of 0.5 scanner px, 8-bit gray with Gaussian noise.
fn scan(refl: &[f32], side: usize, dpi: f64, noise: f64, rng: &mut Rng) -> (usize, Vec<u8>) {
    let (n, img, _) = scan_at(refl, side, dpi, noise, rng);
    (n, img)
}

/// [`scan`], also returning where scanner px (0, 0)'s corner lies: device
/// x = (image x)/f − 0.5 + ox.
fn scan_at(refl: &[f32], side: usize, dpi: f64, noise: f64, rng: &mut Rng) -> (usize, Vec<u8>, (f64, f64)) {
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
    (n, out, (ox, oy))
}

/// Like [`print`], with toner placed at an offset `jit(x, y)` (device px)
/// from where it belongs: each device pixel's spot, a Gaussian of 0.7 px,
/// lands displaced.
fn print_jittered(side: usize, gray: f32, codes: &CodeSet, jit: &dyn Fn(f64, f64) -> (f64, f64)) -> Vec<f32> {
    let [_, _, _, k] = encode_chart_cmyk_scaled(side, side, (600, 600), TILT_DEG, SCALE, codes, &|_, _| [0.0, 0.0, 0.0, gray]);
    let sigma = 0.7f64;
    let r = 3i64;
    let mut out = vec![0f32; side * side];
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = jit(x as f64, y as f64);
            let (px, py) = (x as f64 - dx, y as f64 - dy);
            let (cx, cy) = (px.round() as i64, py.round() as i64);
            let (mut acc, mut wsum) = (0.0, 0.0);
            for v in cy - r..=cy + r {
                for u in cx - r..=cx + r {
                    let g = (-((u as f64 - px).powi(2) + (v as f64 - py).powi(2)) / (2.0 * sigma * sigma)).exp();
                    wsum += g;
                    if u >= 0 && v >= 0 && (u as usize) < side && (v as usize) < side {
                        acc += g * k[v as usize * side + u as usize] as f64;
                    }
                }
            }
            out[y * side + x] = 1.0 - 0.92 * (acc / wsum).clamp(0.0, 1.0) as f32;
        }
    }
    out
}

/// A deterministic pseudo-random normal value for (i, j, salt).
fn hash_gauss(i: i64, j: i64, salt: u64) -> f64 {
    let mut rng = Rng::new((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (j as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ salt);
    rng.gauss()
}

fn jitter_main(specs: &str) {
    let codes = CodeSet::chart();
    let side = 2400;
    let gray = list("GRAYS", "0.45")[0] as f32;
    let mut rng = Rng::new(11);
    let map = std::rc::Rc::new(tilted_map((side as f64 * SCALE) as usize, (side as f64 * SCALE) as usize, TILT_DEG));
    let (sn, cs) = TILT_DEG.to_radians().sin_cos();
    // The chart cell under device point (x, y), as the encoder finds it.
    let cell_at = move |map: &dyn Fn(f64, f64) -> (f64, f64), x: f64, y: f64| {
        let (mx, my) = map((x + 0.5) * SCALE, (y + 0.5) * SCALE);
        (((600 * CELL) as f64 + mx).div_euclid(CELL as f64) as i64, ((600 * CELL) as f64 + my).div_euclid(CELL as f64) as i64)
    };
    println!("gray {gray}; jitter in device px (1 = 42 um), shifts in image px");
    println!("jitter            dpi  noise  cells  true rms  error rms  gain  | across: gain error  | along: gain error");
    for spec in specs.split(',') {
        let parts: Vec<&str> = spec.split(':').collect();
        let num = |k: usize| parts.get(k).map(|v| v.parse::<f64>().unwrap()).unwrap_or(0.0);
        let jit: Box<dyn Fn(f64, f64) -> (f64, f64)> = match parts[0] {
            "band" => {
                let (a, l) = (num(1), num(2));
                Box::new(move |_x, y| (0.0, a * (std::f64::consts::TAU * y / l).sin()))
            }
            "cell" => {
                let sg = num(1);
                let map = map.clone();
                Box::new(move |x, y| {
                    let (i, j) = cell_at(&*map, x, y);
                    (sg * hash_gauss(i, j, 1), sg * hash_gauss(i, j, 2))
                })
            }
            "none" => Box::new(|_, _| (0.0, 0.0)),
            j => panic!("{j}: band, cell or none"),
        };
        let refl = print_jittered(side, gray, &codes, &*jit);
        for dpi in list("DPIS", "300,600") {
            for noise in list("NOISES", "3") {
                let f = dpi / 600.0;
                let (n, img, (ox, oy)) = scan_at(&refl, side, dpi, noise, &mut rng);
                if let Ok(p) = std::env::var("PGM") {
                    let mut f = format!("P5\n{n} {n}\n255\n").into_bytes();
                    f.extend_from_slice(&img);
                    std::fs::write(p, f).unwrap();
                }
                let Ok((_, cells)) = locate_cells(n, n, Pixels::Gray(&img), &codes) else {
                    println!("{spec:16}  {dpi:4}  {noise:5}  no fix");
                    continue;
                };
                // True shift of each cell, image px, at its device position.
                let truth: Vec<(f64, f64)> = cells
                    .iter()
                    .map(|c| {
                        let (x, y) = (c.x / f - 0.5 + ox, c.y / f - 0.5 + oy);
                        let d = jit(x, y);
                        (d.0 * f, d.1 * f)
                    })
                    .collect();
                // Fit the lattice to the cells less their true shifts: what is
                // left of each is its measurement error; the measured shift is
                // the cell's offset from that lattice.
                let corrected: Vec<LocatedCell> = cells.iter().zip(&truth).map(|(c, t)| LocatedCell { i: c.i, j: c.j, x: c.x - t.0, y: c.y - t.1 }).collect();
                let err = lattice_residuals(&corrected);
                let meas: Vec<(f64, f64)> = err.iter().zip(&truth).map(|(e, t)| (e.0 + t.0, e.1 + t.1)).collect();
                let rms = |v: &mut dyn Iterator<Item = f64>| {
                    let (s, n) = v.fold((0.0, 0.0), |a, x| (a.0 + x * x, a.1 + 1.0));
                    (s / n).sqrt()
                };
                let gain = |m: &dyn Fn(usize) -> f64, t: &dyn Fn(usize) -> f64| {
                    let (num, den) = (0..cells.len()).fold((0.0, 0.0), |a, k| (a.0 + m(k) * t(k), a.1 + t(k) * t(k)));
                    if den > 0.0 {
                        num / den
                    } else {
                        f64::NAN
                    }
                };
                // Unit vectors across each cell's strokes, in the image (the
                // scan is square to the sheet; chart → sheet turns by −turn).
                let across: Vec<(f64, f64)> = cells
                    .iter()
                    .map(|c| {
                        let s = if codes.cell_bit(c.i, c.j) == 1 { 1.0 } else { -1.0 };
                        let (mx, my) = (std::f64::consts::FRAC_1_SQRT_2, s * std::f64::consts::FRAC_1_SQRT_2);
                        (cs * mx - sn * my, sn * mx + cs * my)
                    })
                    .collect();
                let comp = |v: &[(f64, f64)], k: usize, along: bool| {
                    let a = across[k];
                    if along {
                        -v[k].0 * a.1 + v[k].1 * a.0
                    } else {
                        v[k].0 * a.0 + v[k].1 * a.1
                    }
                };
                let g_all = {
                    let (num, den) = (0..cells.len()).fold((0.0, 0.0), |a, k| {
                        (a.0 + meas[k].0 * truth[k].0 + meas[k].1 * truth[k].1, a.1 + truth[k].0 * truth[k].0 + truth[k].1 * truth[k].1)
                    });
                    if den > 0.0 {
                        num / den
                    } else {
                        f64::NAN
                    }
                };
                let mut line = format!(
                    "{spec:16}  {dpi:4}  {noise:5}  {:5}  {:8.4}  {:9.4}  {g_all:4.2}",
                    cells.len(),
                    rms(&mut truth.iter().map(|t| t.0.hypot(t.1))),
                    rms(&mut err.iter().map(|e| e.0.hypot(e.1)))
                );
                for along in [false, true] {
                    let ga = gain(&|k| comp(&meas, k, along), &|k| comp(&truth, k, along));
                    let ea = rms(&mut (0..cells.len()).map(|k| comp(&err, k, along)));
                    line += &format!("  |  {ga:4.2} {ea:7.4}");
                }
                println!("{line}");
            }
        }
    }
}

fn main() {
    if let Ok(specs) = std::env::var("JITTERS") {
        jitter_main(&specs);
        return;
    }
    let codes = CodeSet::chart();
    let side: usize = std::env::var("SIDE").ok().and_then(|v| v.parse().ok()).unwrap_or(2400); // device px: 4 inches, 75 cells each way
    let mut rng = Rng::new(7);
    println!("gray  dpi  cell px  noise   cells  rms px  p95 px  rms cell  time");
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
                let cell = PRINT_CELL as f64 * dpi / 600.0;
                let stats = |cells: &[LocatedCell]| {
                    let mut r: Vec<f64> = lattice_residuals(cells).iter().map(|d| d.0.hypot(d.1)).collect();
                    r.sort_by(f64::total_cmp);
                    let rms = (r.iter().map(|v| v * v).sum::<f64>() / r.len() as f64).sqrt();
                    format!("{:6}  {rms:6.3}  {:6.3}  {:7.4}", r.len(), r[(r.len() - 1) * 95 / 100], rms / cell)
                };
                let t = std::time::Instant::now();
                let b = match locate_cells(n, n, Pixels::Gray(&img), &codes) {
                    Ok((_, cells)) => stats(&cells),
                    Err(e) => format!("no fix: {e:?}").chars().take(36).collect(),
                };
                println!("{gray:.2}  {dpi:4}  {cell:5.1}  {noise:5}  {b}  {:.1} s", t.elapsed().as_secs_f64());
            }
        }
    }
}
