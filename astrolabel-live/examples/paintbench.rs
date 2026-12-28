//! Times Map::paint on a simulated phone frame (1920 × 1440 YUV, about 9
//! camera px per cell), as the app calls it: a fresh view, then the same
//! view again (an area already painted: the first repeats paint until the
//! view is solid, then repaints come at most every two seconds).
use astrolabel_core::chart::{decode_chart, shoot_chart};
use astrolabel_core::codes::{CodeSet, Rng};
use astrolabel_core::decode::{DecodeParams, Image};
use astrolabel_core::sim::{CameraModel, PrintModel};
use astrolabel_live::map::{Frame, Map};

fn main() {
    let codes = CodeSet::chart();
    let mut rng = Rng::new(3);
    // A smooth picture: darkness between 0.2 and 0.7.
    let tone = |i: i64, j: i64| 0.45 + 0.25 * ((i as f32) * 0.05).sin() * ((j as f32) * 0.04).cos();
    let (w, h) = (1920usize, 1440usize);
    let cam = CameraModel { width: w, height: h, px_per_cell: 9.0, angle: 0.3, blur_px: 0.8, noise: 4.0, ..Default::default() };
    let shot = shoot_chart(&codes, &tone, (500.0, 700.0), &PrintModel::default(), &cam, &mut rng);
    // The fix's homography, from a decode of the middle 320 px (as the app's crop).
    let (cx, cy, s) = (w / 2 - 160, h / 2 - 160, 320usize);
    let mut crop = vec![0u8; s * s * 3];
    for y in 0..s {
        crop[y * s * 3..(y + 1) * s * 3].copy_from_slice(&shot.rgb[((cy + y) * w + cx) * 3..((cy + y) * w + cx + s) * 3]);
    }
    let fix = decode_chart(&Image::darkness_from_rgb8(s, s, &crop), &codes, &DecodeParams::default()).expect("decodes");
    // Crop pixels → frame pixels.
    let t = [1.0, 0.0, cx as f64, 0.0, 1.0, cy as f64, 0.0, 0.0, 1.0];
    let m = astrolabel_core::decode::mat3_mul(&t, &fix.homography);
    // RGB → YUV 4:2:0, full-range BT.601, planar.
    let (mut yp, mut up, mut vp) = (vec![0u8; w * h], vec![128u8; w * h / 4], vec![128u8; w * h / 4]);
    for y in 0..h {
        for x in 0..w {
            let p = &shot.rgb[(y * w + x) * 3..];
            let (r, g, b) = (p[0] as f64, p[1] as f64, p[2] as f64);
            yp[y * w + x] = (0.299 * r + 0.587 * g + 0.114 * b).round() as u8;
            if x % 2 == 0 && y % 2 == 0 {
                let k = (y / 2) * (w / 2) + x / 2;
                up[k] = (128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b).round().clamp(0.0, 255.0) as u8;
                vp[k] = (128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let frame = Frame { w, h, y: &yp, y_row: w, y_pix: 1, u: &up, u_row: w / 2, u_pix: 1, v: &vp, v_row: w / 2, v_pix: 1 };
    let mut map = Map::default();
    for pass in 0..8 {
        let t0 = std::time::Instant::now();
        let n = map.paint(&frame, &m, fix.x, fix.y, 160.0, &codes);
        println!("paint {pass}: {:.0} ms, {n} px, {} tiles", t0.elapsed().as_secs_f64() * 1e3, map.tiles.len());
    }
}
