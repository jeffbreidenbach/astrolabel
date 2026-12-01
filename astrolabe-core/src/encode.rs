//! What chart encoding shares: toner separations and color conversion. The
//! chart itself is drawn in [`crate::lines`].

/// Toner channels, in output order.
pub const CHANNELS: [&str; 4] = ["cyan", "magenta", "yellow", "black"];
pub const YELLOW: usize = 2;

/// 1-bit separations at device resolution; 1 = toner.
pub struct Separations {
    pub width: usize,
    pub height: usize,
    pub planes: [Vec<u8>; 4],
}

/// Naive RGB→CMYK with gray-component replacement. Inputs and outputs in 0..=1.
pub fn rgb_to_cmyk(r: f32, g: f32, b: f32, gcr: f32) -> [f32; 4] {
    let k = gcr * (1.0 - r.max(g).max(b));
    if k >= 1.0 - 1e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let f = |v: f32| ((1.0 - v - k) / (1.0 - k)).clamp(0.0, 1.0);
    [f(r), f(g), f(b), k]
}
