//! Encoder: turns per-cell CMYK tones into 1-bit device-resolution separations
//! whose dots are displaced to carry the address code.
//!
//! Conventions shared with the decoder:
//! * cell (i, j): i grows to the right (+x), j grows downward (+y);
//! * h-bit 1 ⇒ dot shifted toward +x, h-bit 0 ⇒ toward −x;
//! * v-bit 1 ⇒ dot shifted toward +y, v-bit 0 ⇒ toward −y.

use crate::codes::CodeSet;

/// Ink channels, in output order.
pub const CHANNELS: [&str; 4] = ["cyan", "magenta", "yellow", "black"];
pub const YELLOW: usize = 2;

#[derive(Clone, Debug)]
pub struct ScreenParams {
    /// Cell size in device pixels (e.g. 8 at 1200 dpi = 150 lpi).
    pub cell_px: usize,
    /// Dot displacement along each axis, as a fraction of the cell (0.10–0.25).
    pub shift: f64,
    /// Minimum "minority phase" coverage guaranteed in every cell (0.05–0.12).
    /// Highlights get at least this much yellow; no ink exceeds 1 − floor.
    pub floor: f64,
    /// Diffuse the per-cell tone quantisation error to neighbouring cells.
    pub error_diffusion: bool,
    /// Ink used to lift highlights to `floor` (yellow for colour, black for mono).
    pub floor_ink: usize,
}

impl Default for ScreenParams {
    fn default() -> Self {
        ScreenParams { cell_px: 8, shift: 0.18, floor: 0.08, error_diffusion: true, floor_ink: YELLOW }
    }
}

/// Precomputed pixel fill orders for the four dot displacements.
pub struct Screen {
    pub params: ScreenParams,
    /// `order[dir]` lists cell pixel indices from first-to-ink to last-to-ink.
    order: [Vec<u16>; 4],
}

/// Direction index for a cell's (h, v) bits.
#[inline]
pub fn dir_index(h: u8, v: u8) -> usize {
    (h as usize) | ((v as usize) << 1)
}

/// Shift sign vector for a direction index.
#[inline]
pub fn dir_sign(dir: usize) -> (f64, f64) {
    (if dir & 1 == 1 { 1.0 } else { -1.0 }, if dir & 2 == 2 { 1.0 } else { -1.0 })
}

impl Screen {
    pub fn new(params: ScreenParams) -> Self {
        let n = params.cell_px;
        assert!((4..=64).contains(&n), "cell_px must be 4..=64");
        let mk = |dir: usize| {
            let (sx, sy) = dir_sign(dir);
            let (cx, cy) = (params.shift * sx, params.shift * sy);
            let mut px: Vec<(f64, u16)> = (0..n * n)
                .map(|idx| {
                    let (x, y) = (idx % n, idx / n);
                    let ux = (x as f64 + 0.5) / n as f64 - 0.5;
                    let uy = (y as f64 + 0.5) / n as f64 - 0.5;
                    // Distance to the displaced dot centre; the tiny angular term
                    // breaks ties deterministically so dots grow as round spirals.
                    let (dx, dy) = (ux - cx, uy - cy);
                    let key = (dx * dx + dy * dy).sqrt() + 1e-6 * dy.atan2(dx);
                    (key, idx as u16)
                })
                .collect();
            px.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            px.into_iter().map(|p| p.1).collect::<Vec<u16>>()
        };
        Screen { order: [mk(0), mk(1), mk(2), mk(3)], params }
    }

    pub fn levels(&self) -> usize {
        self.params.cell_px * self.params.cell_px
    }
}

/// Per-cell tone image: `tones[(j * width + i)] = [c, m, y, k]` in 0..=1.
pub struct ToneImage {
    pub width: usize,
    pub height: usize,
    pub tones: Vec<[f32; 4]>,
}

/// 1-bit separations at device resolution; 1 = ink.
pub struct Separations {
    pub width: usize,
    pub height: usize,
    pub planes: [Vec<u8>; 4],
}

/// Naive RGB→CMYK with grey-component replacement. Inputs and outputs in 0..=1.
pub fn rgb_to_cmyk(r: f32, g: f32, b: f32, gcr: f32) -> [f32; 4] {
    let k = gcr * (1.0 - r.max(g).max(b));
    if k >= 1.0 - 1e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let f = |v: f32| ((1.0 - v - k) / (1.0 - k)).clamp(0.0, 1.0);
    [f(r), f(g), f(b), k]
}

/// Applies the signal floor: every ink is kept ≤ 1 − floor (so shadows keep a
/// shifted white "hole", aligned across inks because they share fill orders),
/// and cells with almost no ink get `floor` of the floor ink.
fn apply_floor(t: [f32; 4], floor: f32, floor_ink: usize) -> [f32; 4] {
    let mut t = t.map(|v| v.clamp(0.0, 1.0 - floor));
    if t.iter().all(|&v| v < floor) {
        t[floor_ink] = floor;
    }
    t
}

/// Renders the carpet. `origin` is the global address of the tone image's
/// top-left cell; pages of one carpet use different origins.
pub fn encode(tones: &ToneImage, origin: (i64, i64), codes: &CodeSet, screen: &Screen) -> Separations {
    let p = &screen.params;
    let n = p.cell_px;
    let levels = screen.levels() as f32;
    let (cw, ch) = (tones.width, tones.height);
    let floor = p.floor as f32;

    // 1. Floor/ceiling rules, then quantise each channel to whole pixels,
    //    optionally diffusing the rounding error over the cell grid.
    let mut target: Vec<[f32; 4]> = tones.tones.iter().map(|&t| apply_floor(t, floor, p.floor_ink)).collect();
    let mut counts = vec![[0u16; 4]; cw * ch];
    let floor_count = (floor * levels).ceil();
    let max_count = (levels * (1.0 - floor)).floor();
    for j in 0..ch {
        // Serpentine scan avoids directional worms in the error pattern.
        let ltr = j % 2 == 0;
        for step in 0..cw {
            let i = if ltr { step } else { cw - 1 - step };
            let idx = j * cw + i;
            // Quantise all four inks, then re-apply the floor: diffusion can
            // pull every ink of a light cell to zero, which would leave the
            // cell without a dot (and without data).
            let want = target[idx];
            let mut q = want.map(|v| (v * levels).round().clamp(0.0, max_count));
            if q.iter().all(|&v| v < floor_count) {
                q[p.floor_ink] = floor_count;
            }
            counts[idx] = q.map(|v| v as u16);
            if p.error_diffusion {
                for c in 0..4 {
                    let err = want[c] - q[c] / levels;
                    let fwd: isize = if ltr { 1 } else { -1 };
                    let mut push = |di: isize, dj: usize, w: f32| {
                        let ni = i as isize + di;
                        let nj = j + dj;
                        if ni >= 0 && (ni as usize) < cw && nj < ch {
                            let v = &mut target[nj * cw + ni as usize][c];
                            *v = (*v + err * w).clamp(0.0, 1.0 - floor);
                        }
                    };
                    push(fwd, 0, 7.0 / 16.0);
                    push(-fwd, 1, 3.0 / 16.0);
                    push(0, 1, 5.0 / 16.0);
                    push(fwd, 1, 1.0 / 16.0);
                }
            }
        }
    }

    // 2. Paint the dots.
    let (w, h) = (cw * n, ch * n);
    let mut planes: [Vec<u8>; 4] = std::array::from_fn(|_| vec![0u8; w * h]);
    for j in 0..ch {
        for i in 0..cw {
            let (hb, vb) = codes.cell_bits(origin.0 + i as i64, origin.1 + j as i64);
            let order = &screen.order[dir_index(hb, vb)];
            let cnt = counts[j * cw + i];
            for (c, plane) in planes.iter_mut().enumerate() {
                for &pix in &order[..cnt[c] as usize] {
                    let (x, y) = (pix as usize % n, pix as usize / n);
                    plane[(j * n + y) * w + i * n + x] = 1;
                }
            }
        }
    }
    Separations { width: w, height: h, planes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_is_exact_and_centroid_moves_with_bits() {
        let codes = CodeSet::builtin();
        let screen = Screen::new(ScreenParams { error_diffusion: false, ..Default::default() });
        for &tone in &[0.1f32, 0.3, 0.5, 0.7, 0.9] {
            let t = ToneImage { width: 16, height: 16, tones: vec![[0.0, 0.0, 0.0, tone]; 256] };
            let sep = encode(&t, (100, 200), &codes, &screen);
            let n = screen.params.cell_px;
            for j in 0..16 {
                for i in 0..16 {
                    let (hb, vb) = codes.cell_bits(100 + i as i64, 200 + j as i64);
                    let (mut cnt, mut mx, mut my) = (0.0, 0.0, 0.0);
                    for y in 0..n {
                        for x in 0..n {
                            if sep.planes[3][(j * n + y) * sep.width + i * n + x] == 1 {
                                cnt += 1.0;
                                mx += x as f64 + 0.5 - n as f64 / 2.0;
                                my += y as f64 + 0.5 - n as f64 / 2.0;
                            }
                        }
                    }
                    let want = (tone.min(1.0 - 0.08) * 64.0).round() as f64;
                    assert_eq!(cnt, want, "tone {tone}");
                    assert_eq!(mx > 0.0, hb == 1, "h moment at tone {tone}");
                    assert_eq!(my > 0.0, vb == 1, "v moment at tone {tone}");
                }
            }
        }
    }

    #[test]
    fn every_cell_keeps_a_dot_under_error_diffusion() {
        let codes = CodeSet::builtin();
        let screen = Screen::new(ScreenParams::default());
        let n = screen.params.cell_px;
        let need = (screen.params.floor * (n * n) as f64).ceil() as usize;
        // Light, mixed tones: diffusion would otherwise round many cells to blank.
        let mut rng = crate::codes::Rng::new(5);
        let (cw, ch) = (64, 64);
        let tones = (0..cw * ch)
            .map(|_| [0, 1, 2, 3].map(|_| (rng.next_u64() % 1000) as f32 / 1000.0 * 0.12))
            .collect();
        let sep = encode(&ToneImage { width: cw, height: ch, tones }, (0, 0), &codes, &screen);
        for j in 0..ch {
            for i in 0..cw {
                let best = (0..4)
                    .map(|c| {
                        (0..n * n)
                            .filter(|k| sep.planes[c][(j * n + k / n) * sep.width + i * n + k % n] == 1)
                            .count()
                    })
                    .max()
                    .unwrap();
                assert!(best >= need, "cell ({i},{j}) has only {best} px of its largest ink");
            }
        }
    }
}
