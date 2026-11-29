// Failure reasons of the real decoder as frames shrink (5 px per cell).
// Usage: smallframes [CODE_FILE]   (default: the builtin code)
use astrolabe_core::codes::{CodeSet, Rng};
use astrolabe_core::decode::{decode, DecodeError, DecodeParams, Image};
use astrolabe_core::encode::{Screen, ScreenParams};
use astrolabe_core::sim::{shoot, synthetic_tone, CameraModel, PrintModel};
fn main() {
    let codes = match std::env::args().nth(1) {
        Some(f) => CodeSet::from_text(&std::fs::read_to_string(f).unwrap()).unwrap(),
        None => CodeSet::builtin(),
    };
    let screen = Screen::new(ScreenParams::default());
    let mut rng = Rng::new(11);
    let tone = synthetic_tone(3);
    let dp = DecodeParams::default();
    println!("cells across | ok | wrong | no lattice | too few cells | low confidence");
    for cells in [8usize, 9, 10, 11, 12, 13, 14, 15, 16, 18, 20] {
        let (mut ok, mut wrong, mut nolat, mut few, mut low) = (0, 0, 0, 0, 0);
        for _ in 0..100 {
            let cam = CameraModel {
                width: cells * 5,
                height: cells * 5,
                px_per_cell: 5.0,
                angle: rng.f64() * std::f64::consts::TAU,
                blur_px: 0.8,
                noise: 4.0,
                shading: 0.2,
                ..Default::default()
            };
            let c = (rng.f64() * 100000.0, rng.f64() * 100000.0);
            let shot = shoot(&codes, &screen, &tone, c, &PrintModel::default(), &cam, &mut rng);
            let img = Image::darkness_from_rgb8(shot.width, shot.height, &shot.rgb);
            match decode(&img, &codes, &dp) {
                Ok(f) if (f.x - shot.x).hypot(f.y - shot.y) < 0.5 => ok += 1,
                Ok(_) => wrong += 1,
                Err(DecodeError::NoLattice) => nolat += 1,
                Err(DecodeError::TooFewCells { .. }) => few += 1,
                Err(_) => low += 1,
            }
        }
        println!("{cells:12} | {ok:3} | {wrong:3} | {nolat:3} | {few:3} | {low:3}");
    }
}
