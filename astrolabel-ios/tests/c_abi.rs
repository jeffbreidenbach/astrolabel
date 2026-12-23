//! Compiles `c_abi.c` against the header and the static library, and runs it
//! on a simulated frame laid out as the iPhone's camera gives it (NV12, rows
//! padded). Needs a C compiler (`cc`, or `CC`).

use astrolabel_core::chart::shoot_chart;
use astrolabel_core::codes::{CodeSet, Rng};
use astrolabel_core::payload::{Content, Payload};
use astrolabel_core::sim::{CameraModel, PrintModel};
use std::process::Command;

/// RGB → full-range BT.601 NV12, `row` bytes a row.
fn nv12(rgb: &[u8], w: usize, h: usize, row: usize) -> Vec<u8> {
    let mut b = vec![0u8; row * h * 3 / 2];
    for y in 0..h {
        for x in 0..w {
            let p = &rgb[(y * w + x) * 3..];
            let (r, g, bl) = (p[0] as f64, p[1] as f64, p[2] as f64);
            b[y * row + x] = (0.299 * r + 0.587 * g + 0.114 * bl).round() as u8;
            if x % 2 == 0 && y % 2 == 0 {
                let k = row * h + (y / 2) * row + x;
                b[k] = (128.0 - 0.168736 * r - 0.331264 * g + 0.5 * bl).round().clamp(0.0, 255.0) as u8;
                b[k + 1] = (128.0 + 0.5 * r - 0.418688 * g - 0.081312 * bl).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    b
}

#[test]
fn works_from_c() {
    let codes = CodeSet::chart().with_payload(Payload::new(&Content::Url("https://example.com/a".into())).unwrap());
    let (w, h, row) = (960usize, 720usize, 1024usize);
    let cam = CameraModel { width: w, height: h, px_per_cell: 9.0, angle: 0.3, blur_px: 0.8, noise: 4.0, ..Default::default() };
    let tone = |i: i64, j: i64| 0.45 + 0.25 * ((i as f32) * 0.05).sin() * ((j as f32) * 0.04).cos();
    let shot = shoot_chart(&codes, &tone, (500.0, 700.0), &PrintModel::default(), &cam, &mut Rng::new(3));
    let dir = std::env::temp_dir().join(format!("astrolabel-c-abi-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("frame.nv12");
    std::fs::write(&raw, nv12(&shot.rgb, w, h, row)).unwrap();

    // Cargo builds the static library for this test but gives no path to it,
    // so build it where the test knows (a folder of its own, so no lock).
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("c-abi");
    let made =
        Command::new(env!("CARGO")).args(["build", "--lib", "--target-dir"]).arg(&target).current_dir(here).env_remove("CARGO_BUILD_TARGET").status().unwrap();
    assert!(made.success());
    let lib = target.join("debug/libastrolabel_ios.a");
    let bin = dir.join("c_abi");
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let built = Command::new(cc)
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-o"])
        .arg(&bin)
        .arg(here.join("tests/c_abi.c"))
        .arg(lib)
        .args(["-lm", "-lpthread"])
        .args(if cfg!(target_os = "linux") { &["-ldl"][..] } else { &[] })
        .status()
        .expect("a C compiler");
    assert!(built.success());
    let run = Command::new(&bin).arg(&raw).args([w, h, row].map(|v| v.to_string())).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
}
