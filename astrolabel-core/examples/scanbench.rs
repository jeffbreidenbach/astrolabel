//! Times `locate_cells` on a scan (binary PPM or PGM) and measures the jitter of
//! the cell positions: their residuals from the projective lattice that best
//! fits them all (a flatbed scan maps the chart projectively, so what's left
//! is jitter).
//!
//! cargo run --release -p astrolabel-core --example scanbench -- scan.pgm
use astrolabel_core::{
    codes::CodeSet,
    region::{lattice_residuals_px, locate_cells, Pixels},
};

/// A binary PPM (P6, RGB) or PGM (P5, gray).
fn read_pnm(path: &str) -> (usize, usize, String, Vec<u8>) {
    let d = std::fs::read(path).expect("read");
    let mut fields = Vec::new();
    let mut i = 0;
    while fields.len() < 4 {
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

fn main() {
    let path = std::env::args().nth(1).expect("scan.ppm or .pgm");
    let (w, h, kind, data) = read_pnm(&path);
    let pixels = match kind.as_str() {
        "P6" => Pixels::Rgb(&data),
        "P5" => Pixels::Gray(&data),
        k => panic!("{k}: binary PPM or PGM only"),
    };
    let codes = CodeSet::chart();
    let t = std::time::Instant::now();
    let (fix, cells) = locate_cells(w, h, pixels, &codes).expect("fix");
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let mut r: Vec<f64> = lattice_residuals_px(&cells).iter().map(|d| d.0.hypot(d.1)).collect();
    r.sort_by(f64::total_cmp);
    let n = r.len();
    let rms = (r.iter().map(|v| v * v).sum::<f64>() / n as f64).sqrt();
    if n == 0 {
        println!("{kind} {w}x{h}: fix at ({:.1}, {:.1}) but no cells, {ms:.0} ms", fix.x, fix.y);
        return;
    }
    println!("{kind} {w}x{h}: {n} cells, cell {:.2} px, {ms:.0} ms; residual rms {rms:.2} px, p99 {:.2}, max {:.2}", fix.cell_px, r[n * 99 / 100], r[n - 1]);
}
