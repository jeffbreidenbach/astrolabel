//! Searches an interleaved code set (il bits per symbol) with the builtin
//! masks and writes it as a code file.
//! Usage: cargo run --release --example il_codes -- IL K D OUT [SEED]
use astrolabe_core::codes::CodeSet;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (il, k, d) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let seed = a.get(5).map_or(1, |s| s.parse().unwrap());
    let masks = CodeSet::builtin();
    let t = std::time::Instant::now();
    match CodeSet::search_interleaved(il, k, d, (331, 330), (331, 330), seed, &masks) {
        Some(c) => {
            std::fs::write(&a[4], c.to_text()).unwrap();
            eprintln!("il {il} k {k} d {d}: found in {:?}, periods {} × {}", t.elapsed(), c.period_x(), c.period_y());
        }
        None => eprintln!("il {il} k {k} d {d}: no code found in {:?}", t.elapsed()),
    }
}
