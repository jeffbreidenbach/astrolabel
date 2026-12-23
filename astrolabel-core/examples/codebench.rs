//! Compares code lengths on simulated camera frames: success, wrong fixes,
//! confidence margins, decode time, and false fixes on charts made with a
//! different code.
//!
//! cargo run --release -p astrolabel-core --example codebench -- 2048 4096
//!
//! N frames per condition (default 40); COND=<prefix> runs only matching
//! conditions; FOREIGN=1 runs only the false-fix test.
use astrolabel_core::chart::{decode_chart, decode_chart_tracked, shoot_chart};
use astrolabel_core::codes::{search_interleaved, CodeSet, Rng};
use astrolabel_core::decode::{DecodeParams, Image};
use astrolabel_core::sim::{CameraModel, PrintModel};
use std::time::{Duration, Instant};

/// A code of `len` symbols: at the chart's own size and the first seeds, the
/// chart's code, whose windows are also spread apart (`spreadcodes`); a
/// searched one otherwise.
fn code(len: usize, seeds: (u64, u64)) -> CodeSet {
    let base = CodeSet::chart();
    if len == base.len_of(&base.hx) && seeds == (101, 202) {
        return base;
    }
    let hx = search_interleaved(len, base.il, base.k, base.d, seeds.0, 50_000_000).expect("hx");
    let hy = search_interleaved(len, base.il, base.k, base.d, seeds.1, 50_000_000).expect("hy");
    CodeSet { hx, hy, ..base }
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p) as usize]
}

fn main() {
    let lens: Vec<usize> = std::env::args().skip(1).map(|a| a.parse().unwrap()).collect();
    let n: u64 = std::env::var("N").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
    // name, tone, px per cell, blur, tilt, noise, frame side
    let conds: Vec<(&str, f32, f64, f64, f64, f64, usize)> = vec![
        ("mid 9px", 0.45, 9.0, 0.6, 0.0, 4.0, 256),
        ("light 9px", 0.10, 9.0, 0.6, 0.0, 4.0, 256),
        ("dark 9px", 0.80, 9.0, 0.6, 0.0, 4.0, 256),
        ("mid 7px", 0.45, 7.0, 0.6, 0.0, 4.0, 256),
        ("mid 12px", 0.45, 12.0, 0.6, 0.0, 4.0, 256),
        ("blur 1", 0.45, 9.0, 1.0, 0.0, 4.0, 256),
        ("tilt 30", 0.45, 9.0, 0.6, 30.0, 4.0, 256),
        ("tilt 45", 0.45, 9.0, 0.6, 45.0, 4.0, 256),
        ("light noisy", 0.12, 9.0, 0.8, 20.0, 8.0, 256),
        ("18 cells", 0.45, 9.0, 0.6, 0.0, 4.0, 162),
        ("15 cells", 0.45, 9.0, 0.6, 0.0, 4.0, 135),
        ("13 cells", 0.45, 9.0, 0.6, 0.0, 4.0, 117),
    ];
    // FOREIGN=1: only the false-fix test, with each false fix's confidence.
    let foreign_only = std::env::var("FOREIGN").is_ok();
    let p = DecodeParams::default();
    for &len in &lens {
        let codes = code(len, (101, 202));
        let foreign = code(len, (303, 404));
        let period = len as f64;
        let err = |a: f64, b: f64| {
            let d = (a - b).rem_euclid(period);
            d.min(period - d)
        };
        println!("== code length {len}");
        let (mut all_conf, mut t_full, mut t_trk, mut n_full, mut n_trk) = (Vec::new(), Duration::ZERO, Duration::ZERO, 0u32, 0u32);
        let (mut false_fix, mut foreign_n) = (0, 0);
        for &(name, tone, ppc, blur, tilt, noise, side) in &conds {
            if std::env::var("COND").is_ok_and(|c| !name.starts_with(c.as_str())) {
                continue;
            }
            let (mut ok, mut wrong, mut trk_ok, mut conf) = (0, 0, 0, Vec::new());
            for seed in 0..n {
                let mut rng = Rng::new(seed * 7 + 3);
                let cam = CameraModel {
                    width: side,
                    height: side,
                    px_per_cell: ppc,
                    angle: rng.f64() * std::f64::consts::TAU,
                    blur_px: blur,
                    noise,
                    tilt_deg: tilt,
                    tilt_dir_deg: rng.f64() * 360.0,
                    fov_deg: 12.0,
                    ..Default::default()
                };
                let c = (rng.f64() * period, rng.f64() * period);
                let tt = move |i: i64, j: i64| (tone + 0.15 * ((i as f32 * 0.11).sin() * (j as f32 * 0.07).cos())).clamp(0.0, 1.0);
                if foreign_only {
                    let sf = shoot_chart(&foreign, &tt, c, &PrintModel::default(), &cam, &mut rng);
                    foreign_n += 1;
                    if let Ok(f) = decode_chart(&Image::darkness_from_rgb8(sf.width, sf.height, &sf.rgb), &codes, &p) {
                        false_fix += 1;
                        println!("false fix {name}: confidence {:.2} strength {:.2}", f.confidence, f.strength);
                    }
                    continue;
                }
                let s = shoot_chart(&codes, &tt, c, &PrintModel::default(), &cam, &mut rng);
                let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
                let t0 = Instant::now();
                let r = decode_chart(&img, &codes, &p);
                t_full += t0.elapsed();
                n_full += 1;
                match r {
                    Ok(f) if err(f.x, s.x) < 1.0 && err(f.y, s.y) < 1.0 => {
                        ok += 1;
                        conf.push(f.confidence);
                        // Tracked: the next frame, the camera moved 2 cells.
                        let c2 = (c.0 + 1.5, c.1 - 1.2);
                        let s2 = shoot_chart(&codes, &tt, c2, &PrintModel::default(), &cam, &mut rng);
                        let img2 = Image::darkness_from_rgb8(s2.width, s2.height, &s2.rgb);
                        let t1 = Instant::now();
                        let r2 = decode_chart_tracked(&img2, &codes, &p, &f.h, 12);
                        t_trk += t1.elapsed();
                        n_trk += 1;
                        if matches!(r2, Ok(g) if err(g.x, s2.x) < 1.0 && err(g.y, s2.y) < 1.0) {
                            trk_ok += 1;
                        }
                    }
                    Ok(_) => wrong += 1,
                    Err(_) => {}
                }
                // The same view of a chart made with another code: any fix is false.
                let sf = shoot_chart(&foreign, &tt, c, &PrintModel::default(), &cam, &mut rng);
                foreign_n += 1;
                if decode_chart(&Image::darkness_from_rgb8(sf.width, sf.height, &sf.rgb), &codes, &p).is_ok() {
                    false_fix += 1;
                }
            }
            all_conf.extend(conf.iter().copied());
            println!("{name:12} ok {ok:3}/{n} wrong {wrong} tracked {trk_ok}/{ok}  confidence p5 {:.1} p50 {:.1}", pct(&mut conf, 0.05), pct(&mut conf, 0.5));
        }
        println!(
            "all: confidence p1 {:.1} p5 {:.1} p50 {:.1}; full decode {:.1} ms, tracked {:.1} ms; false fixes on another code {false_fix}/{foreign_n}",
            pct(&mut all_conf, 0.01),
            pct(&mut all_conf, 0.05),
            pct(&mut all_conf, 0.5),
            t_full.as_secs_f64() * 1e3 / n_full as f64,
            t_trk.as_secs_f64() * 1e3 / n_trk.max(1) as f64
        );
    }
}
