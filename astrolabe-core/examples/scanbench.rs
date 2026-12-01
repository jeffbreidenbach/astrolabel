//! Times `locate_cells` on a scan (binary PPM, PGM or PBM) and measures the jitter of
//! the cell positions: their residuals from a projective fit to all of them
//! (a flatbed scan maps the chart projectively, so what's left is jitter).
//!
//! cargo run --release -p astrolabe-core --example scanbench -- scan.pgm
use astrolabe_core::{
    codes::CodeSet,
    region::{locate_cells, Pixels},
};

/// A binary PPM (P6, RGB), PGM (P5, gray) or PBM (P4, 1-bit).
fn read_pnm(path: &str) -> (usize, usize, String, Vec<u8>) {
    let d = std::fs::read(path).expect("read");
    let mut fields = Vec::new();
    let mut i = 0;
    loop {
        let need = if fields.first().is_some_and(|f: &String| f == "P4") { 3 } else { 4 };
        if fields.len() == need {
            break;
        }
        while d[i].is_ascii_whitespace() {
            i += 1;
        }
        if d[i] == b'#' {
            while d[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let s = i;
        while !d[i].is_ascii_whitespace() {
            i += 1;
        }
        fields.push(String::from_utf8_lossy(&d[s..i]).to_string());
    }
    let (w, h): (usize, usize) = (fields[1].parse().unwrap(), fields[2].parse().unwrap());
    (w, h, fields[0].clone(), d[i + 1..].to_vec())
}

/// Least-squares homography (DLT, h22 = 1) from (i, j) to (x, y).
fn fit(p: &[(f64, f64, f64, f64)]) -> [f64; 9] {
    let mut a = [[0.0f64; 9]; 8];
    for &(u, v, x, y) in p {
        for r in [[u, v, 1.0, 0.0, 0.0, 0.0, -u * x, -v * x, x], [0.0, 0.0, 0.0, u, v, 1.0, -u * y, -v * y, y]] {
            for k in 0..8 {
                for l in 0..9 {
                    a[k][l] += r[k] * r[l];
                }
            }
        }
    }
    for c in 0..8 {
        let piv = (c..8).max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs())).unwrap();
        a.swap(c, piv);
        for r in 0..8 {
            if r != c {
                let f = a[r][c] / a[c][c];
                for l in c..9 {
                    a[r][l] -= f * a[c][l];
                }
            }
        }
    }
    let s: Vec<f64> = (0..8).map(|k| a[k][8] / a[k][k]).collect();
    [s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7], 1.0]
}

fn main() {
    let path = std::env::args().nth(1).expect("scan.ppm, .pgm or .pbm");
    let (w, h, kind, data) = read_pnm(&path);
    let pixels = match kind.as_str() {
        "P6" => Pixels::Rgb(&data),
        "P5" => Pixels::Gray(&data),
        "P4" => Pixels::Bits(&data),
        k => panic!("{k}: binary PPM, PGM or PBM only"),
    };
    let codes = CodeSet::chart();
    let t = std::time::Instant::now();
    let (fix, cells) = locate_cells(w, h, pixels, &codes).expect("fix");
    let ms = t.elapsed().as_secs_f64() * 1e3;
    // Fit around the fix: global cell numbers, relative to it, keep the solve well conditioned.
    let p: Vec<_> = cells.iter().map(|c| (c.i as f64 - fix.x, c.j as f64 - fix.y, c.x, c.y)).collect();
    let m = fit(&p);
    let mut r: Vec<f64> = p
        .iter()
        .map(|&(u, v, x, y)| {
            let wz = m[6] * u + m[7] * v + 1.0;
            ((m[0] * u + m[1] * v + m[2]) / wz - x).hypot((m[3] * u + m[4] * v + m[5]) / wz - y)
        })
        .collect();
    r.sort_by(f64::total_cmp);
    let n = r.len();
    let rms = (r.iter().map(|v| v * v).sum::<f64>() / n as f64).sqrt();
    if n == 0 {
        println!("{kind} {w}x{h}: fix at ({:.1}, {:.1}) but no cells, {ms:.0} ms", fix.x, fix.y);
        return;
    }
    println!("{kind} {w}x{h}: {n} cells, cell {:.2} px, {ms:.0} ms; residual rms {rms:.2} px, p99 {:.2}, max {:.2}", fix.cell_px, r[n * 99 / 100], r[n - 1]);
}
