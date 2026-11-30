//! Line-screen charts ("turn 8/16"): black 45° lines 8 device px apart along
//! a row, in 16 × 16 px cells whose lines run along x + y (h-bit 1) or x − y
//! (h-bit 0). The line width carries the tone; the line direction carries one
//! bit per cell, from a code set with long h sequences ([`CodeSet::lines`]).
//!
//! Lines of the same direction share one global lattice (line centers at
//! (x + y)/8 or (x − y)/8 integer, in device px with pixel centers at +0.5),
//! so a camera sees two carriers, perpendicular, of equal frequency, each
//! present in about half the cells. The decoder
//! 1. finds both carriers in the spectrum;
//! 2. fits a projective map from image pixels to the two carrier phases,
//!    growing outward from the center so phase wraps stay unambiguous;
//! 3. sums each carrier over 4 × 4 px blocks of the chart, and picks the
//!    cell grid (8 offsets are consistent with the phases) where cells are
//!    most nearly one direction or the other;
//! 4. reads each cell's soft bit from the two carriers' energies, and aligns
//!    the cells against the code as the dot decoder does, on h only.

use crate::codes::{rank1_fraction_il, CodeSet};
use crate::decode::{chart_homography, inv3, mul3, pair_agreement, rotate, solve, unmask_into, DecodeError, DecodeParams, Fix, Image, Lattice};
use crate::fft::{fft2, C32};

/// Device px between lines, along a row.
pub const PERIOD: usize = 8;
/// Cell side, device px.
pub const CELL: usize = 16;
/// Least and most line coverage: thinner lines break into dots with no
/// visible direction, and at 90 % the gaps between lines barely read.
pub const FLOOR: f32 = 0.10;
pub const CEILING: f32 = 0.80;
/// Where along a line each pixel's edge falls, in 1/16 px: bit-reversed, so
/// line edges are dithered evenly at any width.
const START: [u8; 16] = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15];

impl CodeSet {
    /// The code set for line charts: one bit per cell (h), sequences of 1024
    /// symbols, so addresses repeat every 1024 cells (16384 device px, about
    /// 69 cm at 600 dpi) each way. The v sequences are unused placeholders.
    pub fn lines() -> Self {
        Self::from_text(include_str!("line_codes.txt")).expect("built-in line code set is valid")
    }
}

/// Line coverage for a darkness (0 = white, 1 = black): the darkness itself,
/// kept between [`FLOOR`] and [`CEILING`].
pub fn coverage_for(dark: f32) -> f32 {
    dark.clamp(FLOOR, CEILING)
}

/// Renders a line chart of `width` × `height` device px whose top-left pixel
/// is the top-left corner of global cell `origin`. `cov(x, y)` is the line
/// coverage at local pixel (x, y). Returns 1 for toner, row-major.
pub fn encode_lines(width: usize, height: usize, origin: (i64, i64), codes: &CodeSet, cov: &dyn Fn(usize, usize) -> f32) -> Vec<u8> {
    let (gx0, gy0) = (origin.0 * CELL as i64, origin.1 * CELL as i64);
    let cells_x = width.div_ceil(CELL);
    let mut out = vec![0u8; width * height];
    let mut bits = vec![0u8; cells_x];
    for y in 0..height {
        if y % CELL == 0 {
            for (i, b) in bits.iter_mut().enumerate() {
                *b = codes.cell_bits(origin.0 + i as i64, origin.1 + (y / CELL) as i64).0;
            }
        }
        let gy = gy0 + y as i64;
        for x in 0..width {
            let gx = gx0 + x as i64;
            let c = cov(x, y);
            if c <= 0.0 {
                continue;
            }
            // u across the line (continuous, pixel centers at +0.5), v along it.
            let (u, v) = if bits[x / CELL] == 1 { (gx + gy + 1, gx - gy) } else { (gx - gy, gx + gy + 1) };
            let w = c * PERIOD as f32;
            // Centered so line centers average u ≡ 0.
            let start = START[v.div_euclid(2).rem_euclid(16) as usize] as f32 / 16.0 - 15.0 / 32.0;
            if (u as f32 + w / 2.0 + start).rem_euclid(PERIOD as f32) < w {
                out[y * width + x] = 1;
            }
        }
    }
    out
}

/// Photographs a simulated line chart; `tone(i, j)` is cell (i, j)'s
/// darkness, and `cam.px_per_cell` is camera px per 16 px cell.
pub fn shoot_lines(
    codes: &CodeSet,
    tone: &dyn Fn(i64, i64) -> f32,
    center: (f64, f64),
    print: &crate::sim::PrintModel,
    cam: &crate::sim::CameraModel,
    rng: &mut crate::codes::Rng,
) -> crate::sim::Shot {
    let r = crate::sim::render_radius(cam);
    let (ci, cj) = (center.0.floor() as i64, center.1.floor() as i64);
    let origin = (ci - r, cj - r);
    let side = (2 * r + 1) as usize * CELL;
    let cov = |x: usize, y: usize| coverage_for(tone(origin.0 + (x / CELL) as i64, origin.1 + (y / CELL) as i64));
    let k = encode_lines(side, side, origin, codes, &cov);
    let sep = crate::encode::Separations { width: side, height: side, planes: [vec![0; side * side], vec![0; side * side], vec![0; side * side], k] };
    crate::sim::photograph(&sep, CELL, origin, center, print, cam, rng)
}

/// Line-chart carrier frequency range, cycles per camera px: cells of 64 px
/// down to near the sampling limit.
const MIN_FREQ: f64 = 2.0 * std::f64::consts::SQRT_2 / 64.0;
const MAX_FREQ: f64 = 0.47;
/// The weaker carrier's spectral peak must exceed the median power in the
/// search ring by this factor.
const MIN_PEAK_POWER: f64 = 40.0;

/// The two carriers (cycles per image px), labeled so that the image → chart
/// map they define keeps handedness: g1 × g2 < 0, as (1, 1)/8 × (1, −1)/8.
fn find_carriers(img: &Image, p: &DecodeParams, dbg: bool) -> Option<([f64; 2], [f64; 2])> {
    let mut n = p.fft_size.max(64);
    while n > img.width.min(img.height) {
        n /= 2;
    }
    if n < 32 {
        return None;
    }
    let (x0, y0) = ((img.width - n) / 2, (img.height - n) / 2);
    let mut mean = 0.0f64;
    for y in 0..n {
        for x in 0..n {
            mean += img.data[(y0 + y) * img.width + x0 + x] as f64;
        }
    }
    let mean = (mean / (n * n) as f64) as f32;
    let hann: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()).collect();
    let mut buf = vec![C32::default(); n * n];
    for y in 0..n {
        for x in 0..n {
            buf[y * n + x].re = (img.data[(y0 + y) * img.width + x0 + x] - mean) * hann[x] * hann[y];
        }
    }
    fft2(&mut buf, n);
    let pw: Vec<f64> = buf.iter().map(|c| c.norm_sqr() as f64).collect();
    let freq = |k: usize| if k < n / 2 { k as f64 / n as f64 } else { k as f64 / n as f64 - 1.0 };
    // Half plane (fy > 0, or fy = 0 and fx > 0) within the ring.
    let mut ring = Vec::new();
    for ky in 0..=n / 2 {
        for kx in 0..n {
            let (fx, fy) = (freq(kx), freq(ky));
            if ky == n / 2 || (ky == 0 && fx <= 0.0) {
                continue;
            }
            let r = fx.hypot(fy);
            if (MIN_FREQ..=MAX_FREQ).contains(&r) {
                ring.push((ky * n + kx, fx, fy));
            }
        }
    }
    if ring.is_empty() {
        return None;
    }
    let mut ps: Vec<f64> = ring.iter().map(|r| pw[r.0]).collect();
    ps.sort_by(|a, b| a.total_cmp(b));
    let median = ps[ps.len() / 2].max(1e-12);
    let &(k1, f1x, f1y) = ring.iter().max_by(|a, b| pw[a.0].total_cmp(&pw[b.0]))?;
    let r1 = f1x.hypot(f1y);
    let &(k2, f2x, f2y) = ring
        .iter()
        .filter(|&&(_, fx, fy)| {
            let r = fx.hypot(fy);
            (0.6..1.67).contains(&(r / r1)) && ((fx * f1x + fy * f1y) / (r * r1)).abs() < 0.6
        })
        .max_by(|a, b| pw[a.0].total_cmp(&pw[b.0]))?;
    if dbg {
        eprintln!("lines: carriers {:.4},{:.4} and {:.4},{:.4}; peak power {:.0} and {:.0} x median", f1x, f1y, f2x, f2y, pw[k1] / median, pw[k2] / median);
    }
    if pw[k2] < MIN_PEAK_POWER * median {
        return None;
    }
    // Sub-bin peak: a parabola through the log power on each axis.
    let refine = |k: usize| -> [f64; 2] {
        let (kx, ky) = (k % n, k / n);
        let at = |dx: isize, dy: isize| pw[((ky as isize + dy).rem_euclid(n as isize) as usize) * n + (kx as isize + dx).rem_euclid(n as isize) as usize].max(1e-12).ln();
        let off = |m: f64, c: f64, p: f64| {
            let den = m - 2.0 * c + p;
            if den < 0.0 {
                (0.5 * (m - p) / den).clamp(-0.5, 0.5)
            } else {
                0.0
            }
        };
        let c = at(0, 0);
        [freq(kx) + off(at(-1, 0), c, at(1, 0)) / n as f64, freq(ky) + off(at(0, -1), c, at(0, 1)) / n as f64]
    };
    let g1 = refine(k1);
    let mut g2 = refine(k2);
    if g1[0] * g2[1] - g1[1] * g2[0] > 0.0 {
        g2 = [-g2[0], -g2[1]];
    }
    Some((g1, g2))
}

/// Carrier phases (cycles) as a projective function of normalized image
/// coordinates q = (p − center)/scale: [u1, u2, w] = M [qx, qy, 1].
#[derive(Clone, Copy, Debug)]
struct PhaseMap {
    m: [f64; 9],
    center: [f64; 2],
    scale: f64,
}

impl PhaseMap {
    #[inline]
    fn u(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.m;
        let (qx, qy) = ((x - self.center[0]) / self.scale, (y - self.center[1]) / self.scale);
        let w = m[6] * qx + m[7] * qy + m[8];
        ((m[0] * qx + m[1] * qy + m[2]) / w, (m[3] * qx + m[4] * qy + m[5]) / w)
    }
    /// Image px → (u1, u2) as one matrix.
    fn matrix(&self) -> [f64; 9] {
        let s = self.scale;
        let nrm = [1.0 / s, 0.0, -self.center[0] / s, 0.0, 1.0 / s, -self.center[1] / s, 0.0, 0.0, 1.0];
        mul3(&self.m, &nrm)
    }
}

/// Each carrier summed over 4 × 4 px blocks of the (provisional) chart, with
/// the phase map's own phase taken out: a block's sum points along the
/// residual phase, and its size is the carrier's strength there.
struct Blocks {
    bx0: i64,
    by0: i64,
    nx: usize,
    ny: usize,
    z1: Vec<[f64; 2]>,
    z2: Vec<[f64; 2]>,
    n: Vec<u32>,
    sx: Vec<f64>,
    sy: Vec<f64>,
}

/// Chart px of a phase pair: lines along x + y have u1 = (x + y)/8.
#[inline]
fn chart_px(u1: f64, u2: f64) -> (f64, f64) {
    (4.0 * (u1 + u2), 4.0 * (u1 - u2))
}

const BLOCK: f64 = 4.0;

/// cos and sin of 2π·k/TABLE.
const TABLE: usize = 1024;
fn phasors() -> &'static [[f32; 2]; TABLE] {
    static T: std::sync::OnceLock<[[f32; 2]; TABLE]> = std::sync::OnceLock::new();
    T.get_or_init(|| std::array::from_fn(|k| {
        let a = std::f32::consts::TAU * k as f32 / TABLE as f32;
        [a.cos(), a.sin()]
    }))
}

/// Sums the carriers over chart blocks, from every `stride`-th pixel each
/// way within `radius` of the image center.
fn accumulate(img: &Image, pm: &PhaseMap, radius: f64, stride: usize) -> Option<Blocks> {
    let tab = phasors();
    let (w, h) = (img.width, img.height);
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    let xr = (cx - radius).max(0.0) as usize..((cx + radius).ceil() as usize).min(w);
    let yr = (cy - radius).max(0.0) as usize..((cy + radius).ceil() as usize).min(h);
    // Block range from the region's corners (the map is projective, so the
    // region's image in the chart is a quadrilateral).
    let (mut xmin, mut xmax, mut ymin, mut ymax) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for (x, y) in [(xr.start, yr.start), (xr.end, yr.start), (xr.start, yr.end), (xr.end, yr.end)] {
        let (u1, u2) = pm.u(x as f64, y as f64);
        let (cx, cy) = chart_px(u1, u2);
        if !cx.is_finite() || !cy.is_finite() {
            return None;
        }
        xmin = xmin.min(cx);
        xmax = xmax.max(cx);
        ymin = ymin.min(cy);
        ymax = ymax.max(cy);
    }
    let bx0 = (xmin / BLOCK).floor() as i64 - 1;
    let by0 = (ymin / BLOCK).floor() as i64 - 1;
    let nx = ((xmax / BLOCK).ceil() as i64 - bx0 + 2) as usize;
    let ny = ((ymax / BLOCK).ceil() as i64 - by0 + 2) as usize;
    if nx * ny > 4_000_000 {
        return None;
    }
    let mut b = Blocks { bx0, by0, nx, ny, z1: vec![[0.0; 2]; nx * ny], z2: vec![[0.0; 2]; nx * ny], n: vec![0; nx * ny], sx: vec![0.0; nx * ny], sy: vec![0.0; nx * ny] };
    // Mean of the region, so flat tone adds nothing.
    let mut mean = 0.0f64;
    let mut cnt = 0usize;
    let r2 = radius * radius;
    for y in yr.clone() {
        for x in xr.clone() {
            let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
            if dx * dx + dy * dy <= r2 {
                mean += img.data[y * w + x] as f64;
                cnt += 1;
            }
        }
    }
    let mean = (mean / cnt.max(1) as f64) as f32;
    for y in yr.step_by(stride) {
        for x in xr.clone().step_by(stride) {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let (dx, dy) = (px - cx, py - cy);
            if dx * dx + dy * dy > r2 {
                continue;
            }
            let (u1, u2) = pm.u(px, py);
            let (gx, gy) = chart_px(u1, u2);
            let bx = (gx / BLOCK).floor() as i64 - bx0;
            let by = (gy / BLOCK).floor() as i64 - by0;
            if bx < 0 || by < 0 || bx as usize >= nx || by as usize >= ny {
                continue;
            }
            let k = by as usize * nx + bx as usize;
            let v = img.data[y * w + x] - mean;
            let [c1, s1] = tab[((u1 - u1.floor()) * TABLE as f64) as usize % TABLE];
            let [c2, s2] = tab[((u2 - u2.floor()) * TABLE as f64) as usize % TABLE];
            b.z1[k][0] += (v * c1) as f64;
            b.z1[k][1] -= (v * s1) as f64;
            b.z2[k][0] += (v * c2) as f64;
            b.z2[k][1] -= (v * s2) as f64;
            b.n[k] += 1;
            b.sx[k] += px;
            b.sy[k] += py;
        }
    }
    Some(b)
}

/// A cell of 4 × 4 blocks: carrier sums, pixel count and pixel centroid.
#[derive(Clone, Copy, Default)]
struct CellSum {
    z1: [f64; 2],
    z2: [f64; 2],
    n: u32,
    sx: f64,
    sy: f64,
}

/// Cells of 4 × 4 blocks whose corner block sits at absolute block index
/// ≡ (ox, oy) mod 4. Returns (first cell index m0, n0, cols, rows, sums).
fn cells_of(b: &Blocks, ox: i64, oy: i64) -> (i64, i64, usize, usize, Vec<CellSum>) {
    let m0 = (b.bx0 - ox).div_euclid(4);
    let n0 = (b.by0 - oy).div_euclid(4);
    let m1 = (b.bx0 + b.nx as i64 - 1 - ox).div_euclid(4);
    let n1 = (b.by0 + b.ny as i64 - 1 - oy).div_euclid(4);
    let (cols, rows) = ((m1 - m0 + 1) as usize, (n1 - n0 + 1) as usize);
    let mut out = vec![CellSum::default(); cols * rows];
    for by in 0..b.ny {
        let n = (b.by0 + by as i64 - oy).div_euclid(4) - n0;
        for bx in 0..b.nx {
            let k = by * b.nx + bx;
            if b.n[k] == 0 {
                continue;
            }
            let m = (b.bx0 + bx as i64 - ox).div_euclid(4) - m0;
            let c = &mut out[n as usize * cols + m as usize];
            c.z1[0] += b.z1[k][0];
            c.z1[1] += b.z1[k][1];
            c.z2[0] += b.z2[k][0];
            c.z2[1] += b.z2[k][1];
            c.n += b.n[k];
            c.sx += b.sx[k];
            c.sy += b.sy[k];
        }
    }
    (m0, n0, cols, rows, out)
}

/// Pixels in a whole cell: the most any cell got, robustly.
fn full_count(cells: &[CellSum]) -> f64 {
    let mut ns: Vec<u32> = cells.iter().map(|c| c.n).filter(|&n| n > 0).collect();
    if ns.is_empty() {
        return 0.0;
    }
    ns.sort_unstable();
    ns[(ns.len() * 9) / 10] as f64
}

/// Refits the phase map to the residual phases of whole cells (any grid
/// offset will do here): each cell's stronger-carrier phase is a sample of
/// that carrier's phase at the cell's pixel centroid, weighted by its power.
fn refit(b: &Blocks, pm: &PhaseMap, projective: bool) -> Option<PhaseMap> {
    let (_, _, _, _, cells) = cells_of(b, 0, 0);
    let full = full_count(&cells);
    let nu = if projective { 8 } else { 6 };
    let mut ata = vec![vec![0.0; nu]; nu];
    let mut atb = vec![0.0; nu];
    let mut rows = 0;
    let (mut res2, mut wsum) = (0.0, 0.0);
    let pmax = cells.iter().map(|c| (c.z1[0].hypot(c.z1[1])).max(c.z2[0].hypot(c.z2[1]))).fold(0.0, f64::max).max(1e-12);
    for c in &cells {
        if (c.n as f64) < 0.6 * full {
            continue;
        }
        let (px, py) = (c.sx / c.n as f64, c.sy / c.n as f64);
        let (qx, qy) = ((px - pm.center[0]) / pm.scale, (py - pm.center[1]) / pm.scale);
        let (u1, u2) = pm.u(px, py);
        for (k, z, u) in [(0usize, c.z1, u1), (1, c.z2, u2)] {
            let amp = z[0].hypot(z[1]) / pmax;
            let wgt = amp * amp;
            if wgt < 1e-4 {
                continue;
            }
            let t = u + z[1].atan2(z[0]) / std::f64::consts::TAU;
            res2 += wgt * (t - u) * (t - u);
            wsum += wgt;
            let mut a = vec![0.0; nu];
            a[3 * k] = qx;
            a[3 * k + 1] = qy;
            a[3 * k + 2] = 1.0;
            if projective {
                a[6] = -t * qx;
                a[7] = -t * qy;
            }
            for i in 0..nu {
                atb[i] += wgt * a[i] * t;
                for j in 0..nu {
                    ata[i][j] += wgt * a[i] * a[j];
                }
            }
            rows += 1;
        }
    }
    if rows < nu * 2 {
        return None;
    }
    if std::env::var("ASTROLABE_DEBUG").is_ok() {
        eprintln!("lines: refit {} samples, rms residual {:.3} cycles", rows, (res2 / wsum.max(1e-12)).sqrt());
    }
    let s = solve(ata, atb)?;
    let (c6, c7) = if projective { (s[6], s[7]) } else { (0.0, 0.0) };
    Some(PhaseMap { m: [s[0], s[1], s[2], s[3], s[4], s[5], c6, c7, 1.0], ..*pm })
}

/// The 8 cell-grid offsets (in blocks) consistent with the carrier phases:
/// whole line periods shift the chart by (4, 4) or (4, −4) px.
const OFFSETS: [(i64, i64); 8] = [(0, 0), (0, 2), (2, 0), (2, 2), (1, 1), (1, 3), (3, 1), (3, 3)];

/// Per-cell soft bits on the chosen grid, and the lattice (cell centers at
/// integers) mapping cells to image px.
struct LineCells {
    lat: Lattice,
    m0: i64,
    n0: i64,
    cols: usize,
    rows: usize,
    /// (E1 − E2)/(E1 + E2): +1 for lines along x + y, −1 along x − y, 0 unknown.
    s: Vec<f64>,
    cells: usize,
}

/// Side of the window of cells read around the image center: plenty for
/// the alignment (k = 10), whose cost grows with the rows read.
const WINDOW: i64 = 28;

fn read_cells(b: &Blocks, pm: &PhaseMap, center: [f64; 2], dbg: bool) -> Option<LineCells> {
    // With the phase map fitted, a carrier present in a cell adds up in
    // phase: its real part is the signal, the imaginary part only noise.
    let diff = |c: &CellSum| c.z1[0] - c.z2[0];
    let mut best: Option<(f64, (i64, i64))> = None;
    for &(ox, oy) in &OFFSETS {
        let (_, _, _, _, cells) = cells_of(b, ox, oy);
        let full = full_count(&cells);
        let (mut num, mut cnt) = (0.0, 0usize);
        for c in cells.iter().filter(|c| c.n as f64 >= 0.8 * full) {
            num += (diff(c) / c.n as f64).powi(2);
            cnt += 1;
        }
        let score = num / cnt.max(1) as f64;
        if dbg {
            eprintln!("lines: grid offset ({ox},{oy}) score {score:.3}");
        }
        if best.is_none_or(|b| score > b.0) {
            best = Some((score, (ox, oy)));
        }
    }
    let (_, (ox, oy)) = best?;
    // Image px → cells: (u1, u2) → chart px (X, Y) → cell (m, n), cell m
    // spanning X ∈ [16m + 4ox, 16m + 4ox + 16).
    let c = [4.0, 4.0, 0.0, 4.0, -4.0, 0.0, 0.0, 0.0, 1.0];
    let kc = [1.0 / 16.0, 0.0, -(4.0 * ox as f64 + 8.0) / 16.0, 0.0, 1.0 / 16.0, -(4.0 * oy as f64 + 8.0) / 16.0, 0.0, 0.0, 1.0];
    let to_cell = mul3(&kc, &mul3(&c, &pm.matrix()));
    let lat = Lattice::from_h(inv3(&to_cell)?)?;
    let (am0, an0, acols, arows, cells) = cells_of(b, ox, oy);
    let full = full_count(&cells);
    // The window around the cell at the image center.
    let qc = lat.to_lattice(center);
    let (mc, nc) = (qc[0].round() as i64, qc[1].round() as i64);
    let m0 = (mc - WINDOW / 2).max(am0);
    let n0 = (nc - WINDOW / 2).max(an0);
    let m1 = (mc + WINDOW / 2).min(am0 + acols as i64);
    let n1 = (nc + WINDOW / 2).min(an0 + arows as i64);
    if m1 <= m0 || n1 <= n0 {
        return None;
    }
    let (cols, rows) = ((m1 - m0) as usize, (n1 - n0) as usize);
    let mut s = vec![0.0; cols * rows];
    let mut n_used = 0;
    for r in 0..rows {
        for col in 0..cols {
            let cell = &cells[(n0 - an0) as usize * acols + r * acols + (m0 - am0) as usize + col];
            if (cell.n as f64) >= 0.8 * full {
                s[r * cols + col] = diff(cell) / cell.n as f64;
                n_used += 1;
            }
        }
    }
    // Robustness: clip outliers (glare, scratches) at 3× the median size.
    let mut mags: Vec<f64> = s.iter().filter(|&&v| v != 0.0).map(|v| v.abs()).collect();
    if mags.is_empty() {
        return None;
    }
    mags.sort_by(|a, b| a.total_cmp(b));
    let lim = 3.0 * mags[mags.len() / 2];
    s.iter_mut().for_each(|v| *v = v.clamp(-lim, lim));
    Some(LineCells { lat, m0, n0, cols, rows, s, cells: n_used })
}

/// Radii (in cells) of the phase-map fit, and whether it is projective yet.
const FIT_SCHEDULE: [(f64, bool, usize); 6] = [(4.0, false, 1), (7.0, false, 1), (12.0, false, 1), (20.0, true, 2), (f64::INFINITY, true, 2), (f64::INFINITY, true, 2)];

/// Decodes a photo of a line chart (see the module notes).
pub fn decode_lines(img: &Image, codes: &CodeSet, p: &DecodeParams) -> Result<Fix, DecodeError> {
    if img.width < 32 || img.height < 32 {
        return Err(DecodeError::TooSmall);
    }
    let dbg = std::env::var("ASTROLABE_DEBUG").is_ok();
    let t0 = std::time::Instant::now();
    let (g1, g2) = find_carriers(img, p, dbg).ok_or(DecodeError::NoLattice)?;
    // Cell size in image px: a 16 px cell spans 2·√2 periods of a carrier.
    let gm = 0.5 * (g1[0].hypot(g1[1]) + g2[0].hypot(g2[1]));
    let cell_px = 2.0 * std::f64::consts::SQRT_2 / gm;
    let center = [img.width as f64 / 2.0, img.height as f64 / 2.0];
    let s = cell_px;
    let mut pm = PhaseMap {
        m: [s * g1[0], s * g1[1], g1[0] * center[0] + g1[1] * center[1], s * g2[0], s * g2[1], g2[0] * center[0] + g2[1] * center[1], 0.0, 0.0, 1.0],
        center,
        scale: s,
    };
    for &(r, projective, stride) in &FIT_SCHEDULE {
        let ta = std::time::Instant::now();
        let b = accumulate(img, &pm, r * cell_px, stride).ok_or(DecodeError::NoLattice)?;
        let tb = ta.elapsed();
        pm = refit(&b, &pm, projective).ok_or(DecodeError::NoLattice)?;
        if dbg {
            eprintln!("timing: fit r {r}: accumulate {:?} refit {:?}", tb, ta.elapsed() - tb);
        }
    }
    let b = accumulate(img, &pm, f64::INFINITY, 1).ok_or(DecodeError::NoLattice)?;
    let t1 = t0.elapsed();
    let lc = read_cells(&b, &pm, center, dbg).ok_or(DecodeError::NoLattice)?;
    if dbg {
        eprintln!("timing: lines front end {:?}, cell {:.2} px, {} cells", t1, cell_px, lc.cells);
    }
    let t2 = t0.elapsed();
    let fix = align_cells(&lc, img, codes, dbg)?;
    if dbg {
        eprintln!("timing: read cells {:?} align {:?}", t2 - t1, t0.elapsed() - t2);
    }
    if dbg {
        eprintln!("timing: lines total {:?}", t0.elapsed());
    }
    if fix.confidence < p.min_confidence || fix.strength < p.min_strength {
        return Err(DecodeError::LowConfidence(fix));
    }
    Ok(fix)
}

/// Alignment scores of the window corners (i0, j0) = (a + m·t, b + m·u),
/// as [`crate::decode`]'s `align` defines them:
/// −Σ s[row][col]·α(i0 + col, (ry + row) mod il)·β(j0 + row, (rx + col) mod il),
/// with α, β the ±1 forms of hx, hy. Calls `put(score, i0, j0)` for each.
#[allow(clippy::too_many_arguments)]
fn scores(s: &[f64], cols: usize, rows: usize, codes: &CodeSet, a: usize, b: usize, mut put: impl FnMut(f64, usize, usize)) {
    let (il, m, lh) = (codes.il, codes.m, codes.len_of(&codes.hx));
    let (rx, ry) = (a % il, b % il);
    let unroll = |v: &[u8], bit: usize, need: usize| -> Vec<f64> { (0..need).map(|t| 1.0 - 2.0 * v[(t % lh) * il + bit] as f64).collect() };
    let alpha: Vec<Vec<f64>> = (0..il).map(|bit| unroll(&codes.hx, bit, lh + cols)).collect();
    let beta: Vec<Vec<f64>> = (0..il).map(|bit| unroll(&codes.hy, bit, lh + rows)).collect();
    let mut z = vec![0.0f64; il * rows];
    for i0 in (a..lh).step_by(m) {
        // z[ρ][row] = Σ_{col ≡ ρ − rx} s[row][col]·α(i0 + col, (ry + row) mod il)
        z.iter_mut().for_each(|v| *v = 0.0);
        for r in 0..rows {
            let al = &alpha[(ry + r) % il][i0..i0 + cols];
            for (c, (&v, &av)) in s[r * cols..(r + 1) * cols].iter().zip(al).enumerate() {
                z[((rx + c) % il) * rows + r] += v * av;
            }
        }
        for j0 in (b..lh).step_by(m) {
            let mut sc = 0.0;
            for (rho, be) in beta.iter().enumerate() {
                for (zv, &bv) in z[rho * rows..(rho + 1) * rows].iter().zip(&be[j0..j0 + rows]) {
                    sc -= zv * bv;
                }
            }
            put(sc, i0, j0);
        }
    }
}

/// The dot decoder's back end on one channel: for each rotation, the mask
/// phase, then the alignment of h against the code. The code's length is a
/// multiple of the mask side, so a mask phase fixes the address modulo the
/// mask side, and only those addresses are scored.
fn align_cells(lc: &LineCells, img: &Image, codes: &CodeSet, dbg: bool) -> Result<Fix, DecodeError> {
    let lh = codes.len_of(&codes.hx);
    assert!(lh.is_multiple_of(codes.m) && codes.len_of(&codes.hy) == lh);
    let mut extent_err = None;
    let qc = lc.lat.to_lattice([img.width as f64 / 2.0, img.height as f64 / 2.0]);
    // Best and runner-up over everything scored: (score, rot, i0, j0, imin, jmin).
    let mut best: Option<(f64, usize, usize, usize, i64, i64)> = None;
    let mut second = f64::NEG_INFINITY;
    let mut noise = 1e-12f64;
    for rot in 0..4 {
        // A quarter turn swaps the two line directions: the bit flips.
        let sign = if rot % 2 == 0 { 1.0 } else { -1.0 };
        let (mut imin, mut jmin, mut imax, mut jmax) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        let mut used = Vec::new();
        for row in 0..lc.rows {
            for col in 0..lc.cols {
                let v = lc.s[row * lc.cols + col];
                if v == 0.0 {
                    continue;
                }
                let (i, j) = rotate(rot, (lc.m0 + col as i64) as f64, (lc.n0 + row as i64) as f64);
                let (i, j) = (i as i64, j as i64);
                imin = imin.min(i);
                imax = imax.max(i);
                jmin = jmin.min(j);
                jmax = jmax.max(j);
                used.push((i, j, sign * v));
            }
        }
        if used.is_empty() {
            return Err(DecodeError::NoLattice);
        }
        let cols = (imax - imin + 1) as usize;
        let rows = (jmax - jmin + 1) as usize;
        if cols < codes.k || rows < codes.k {
            extent_err = Some(DecodeError::TooFewCells { cols, rows, need: codes.k });
            continue;
        }
        let mut hm = vec![0.0; cols * rows];
        for &(i, j, v) in &used {
            hm[(j - jmin) as usize * cols + (i - imin) as usize] = v;
        }
        noise = hm.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
        let m = codes.m;
        let mut screen = vec![0.0f64; m * m];
        pair_agreement(&hm, cols, rows, &codes.mh, m, codes.il, &mut screen);
        let mut order: Vec<(f64, usize, usize)> = (0..m * m).map(|k| (screen[k], k % m, k / m)).collect();
        order.sort_by(|x, y| y.0.total_cmp(&x.0));
        // Rank the screened phases by how separable they leave the cells.
        let mut bh = Vec::with_capacity(hm.len());
        let mut phases: Vec<(f64, usize, usize)> = order
            .iter()
            .take(16)
            .map(|&(_, a, b)| {
                unmask_into(&mut bh, &hm, cols, rows, &codes.mh, m, a, b);
                (rank1_fraction_il(&bh, cols, rows, codes.il, 6), a, b)
            })
            .collect();
        phases.sort_by(|x, y| y.0.total_cmp(&x.0));
        for &(_, a, b) in phases.iter().take(4) {
            unmask_into(&mut bh, &hm, cols, rows, &codes.mh, m, a, b);
            scores(&bh, cols, rows, codes, a, b, |sc, i0, j0| {
                    if best.is_none_or(|bb| sc > bb.0) {
                        if let Some(bb) = best {
                            // A different address, not the same one under another phase.
                            if (bb.1, bb.2, bb.3) != (rot, i0, j0) {
                                second = second.max(bb.0);
                            }
                        }
                        best = Some((sc, rot, i0, j0, imin, jmin));
                    } else if sc > second {
                        second = sc;
                    }
            });
        }
    }
    let Some((hb, rot, hi, hj, imin, jmin)) = best else {
        return Err(extent_err.unwrap_or(DecodeError::NoLattice));
    };
    let strength = hb / noise;
    let conf = (hb - second) / noise;
    if dbg {
        eprintln!("lines rot {rot} at ({hi}, {hj}) strength {strength:.2} confidence {conf:.2}");
    }
    let (gi, gj) = (hi as f64, hj as f64);
    let (ci, cj) = rotate(rot, qc[0], qc[1]);
    let (a1, a2) = lc.lat.axes_at(qc[0], qc[1]);
    let ei = match rot {
        0 => a1,
        1 => a2,
        2 => [-a1[0], -a1[1]],
        _ => [-a2[0], -a2[1]],
    };
    Ok(Fix {
        h: chart_homography(&lc.lat, rot, gi - imin as f64, gj - jmin as f64),
        x: gi + (ci - imin as f64),
        y: gj + (cj - jmin as f64),
        angle: ei[1].atan2(ei[0]),
        cell_px: ei[0].hypot(ei[1]),
        confidence: conf,
        strength,
        cells: lc.cells,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::Rng;
    use crate::sim::{CameraModel, PrintModel};

    /// Prints a new line code set (run with --ignored --nocapture).
    #[test]
    #[ignore]
    fn search_line_codes() {
        let masks = CodeSet::builtin();
        let (k, d, il, len) = (10, 2, 2, 1024);
        let hx = crate::codes::search_interleaved(len, il, k, d, 101, 2_000_000).expect("hx");
        let hy = crate::codes::search_interleaved(len, il, k, d, 202, 2_000_000).expect("hy");
        let cs = CodeSet { k, d, il, hx, hy, vx: vec![0; il], vy: vec![0; il], m: masks.m, mh: masks.mh.clone(), mv: masks.mv.clone() };
        print!("{}", cs.to_text());
    }

    #[test]
    fn line_codes_valid() {
        let c = CodeSet::lines();
        assert_eq!(c.period_x(), 1024);
        assert_eq!(CodeSet::from_text(&c.to_text()).unwrap(), c);
    }

    #[test]
    fn coverage_and_direction() {
        let codes = CodeSet::lines();
        for &cov in &[0.1f32, 0.3, 0.5, 0.8] {
            let (w, h) = (16 * 32, 16 * 32);
            let k = encode_lines(w, h, (40, 70), &codes, &|_, _| cov);
            let got = k.iter().map(|&v| v as f64).sum::<f64>() / (w * h) as f64;
            assert!((got - cov as f64).abs() < 0.01, "coverage {got} for {cov}");
            // Within a cell, toner along x + y (bit 1) repeats down the anti-diagonal.
            for j in 0..32 {
                for i in 0..32 {
                    let bit = codes.cell_bits(40 + i as i64, 70 + j as i64).0;
                    let (mut same1, mut same0) = (0, 0);
                    for y in 0..15 {
                        for x in 1..16 {
                            let at = |x: usize, y: usize| k[(j * 16 + y) * w + i * 16 + x];
                            same1 += (at(x, y) == at(x - 1, y + 1)) as i32;
                            same0 += (at(x - 1, y) == at(x, y + 1)) as i32;
                        }
                    }
                    assert_eq!(same1 > same0, bit == 1, "cell ({i},{j}) at {cov}");
                }
            }
        }
    }

    fn shot(seed: u64, cam: &CameraModel, tone: f32) -> crate::sim::Shot {
        let codes = CodeSet::lines();
        let mut rng = Rng::new(seed);
        let c = (rng.f64() * 1024.0, rng.f64() * 1024.0);
        let t = move |i: i64, j: i64| tone + 0.25 * ((i as f32 * 0.11).sin() * (j as f32 * 0.07).cos());
        shoot_lines(&codes, &t, c, &PrintModel::default(), cam, &mut rng)
    }

    /// Distance between a decoded and a true position, cells, modulo the code period.
    fn err(fx: f64, x: f64) -> f64 {
        let d = (fx - x).rem_euclid(1024.0);
        d.min(1024.0 - d)
    }

    #[test]
    fn decodes_simulated_frames() {
        let codes = CodeSet::lines();
        let mut ok = 0;
        let n = 12;
        for seed in 0..n {
            let mut rng = Rng::new(seed + 1000);
            let cam = CameraModel { width: 320, height: 240, px_per_cell: 7.0 + 4.0 * rng.f64(), angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
            let s = shot(seed, &cam, 0.45);
            let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
            match decode_lines(&img, &codes, &DecodeParams::default()) {
                Ok(f) if err(f.x, s.x) < 0.3 && err(f.y, s.y) < 0.3 => ok += 1,
                r => eprintln!("seed {seed}: {:?} want ({:.2}, {:.2})", r.map(|f| (f.x, f.y, f.strength, f.confidence)), s.x, s.y),
            }
        }
        assert!(ok >= n - 1, "{ok} of {n}");
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use crate::codes::Rng;
    use crate::sim::{CameraModel, PrintModel};

    /// Success rates over conditions (run with --ignored --nocapture).
    #[test]
    #[ignore]
    fn line_bench() {
        let codes = CodeSet::lines();
        let conds: Vec<(&str, f32, f64, f64, f64, f64)> = vec![
            // name, tone, px/cell, blur, tilt deg, noise
            ("mid 9px", 0.45, 9.0, 0.6, 0.0, 4.0),
            ("light 9px", 0.10, 9.0, 0.6, 0.0, 4.0),
            ("dark 9px", 0.80, 9.0, 0.6, 0.0, 4.0),
            ("mid 7px", 0.45, 7.0, 0.6, 0.0, 4.0),
            ("mid 12px", 0.45, 12.0, 0.6, 0.0, 4.0),
            ("mid 9 blur1", 0.45, 9.0, 1.0, 0.0, 4.0),
            ("mid 9 tilt30", 0.45, 9.0, 0.6, 30.0, 4.0),
            ("mid 9 tilt45", 0.45, 9.0, 0.6, 45.0, 4.0),
            ("light noisy", 0.12, 9.0, 0.8, 20.0, 8.0),
        ];
        for (name, tone, ppc, blur, tilt, noise) in conds {
            let (mut ok, mut wrong, mut off, mut t) = (0, 0, 0, std::time::Duration::ZERO);
            let n = 20;
            for seed in 0..n {
                let mut rng = Rng::new(seed * 7 + 3);
                let cam = CameraModel {
                    width: 256,
                    height: 256,
                    px_per_cell: ppc,
                    angle: rng.f64() * std::f64::consts::TAU,
                    blur_px: blur,
                    noise,
                    tilt_deg: tilt,
                    tilt_dir_deg: rng.f64() * 360.0,
                    fov_deg: 12.0,
                    ..Default::default()
                };
                let c = (rng.f64() * 1024.0, rng.f64() * 1024.0);
                let tt = move |i: i64, j: i64| (tone + 0.15 * ((i as f32 * 0.11).sin() * (j as f32 * 0.07).cos())).clamp(0.0, 1.0);
                let s = shoot_lines(&codes, &tt, c, &PrintModel::default(), &cam, &mut rng);
                let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
                let t0 = std::time::Instant::now();
                let r = decode_lines(&img, &codes, &DecodeParams::default());
                t += t0.elapsed();
                let e = |a: f64, b: f64| {
                    let d = (a - b).rem_euclid(1024.0);
                    d.min(1024.0 - d)
                };
                match r {
                    Ok(f) if e(f.x, s.x) < 0.15 && e(f.y, s.y) < 0.15 => ok += 1,
                    Ok(f) if e(f.x, s.x) < 1.0 && e(f.y, s.y) < 1.0 => off += 1,
                    Ok(_) => wrong += 1,
                    Err(_) => {}
                }
            }
            eprintln!("{name:14} ok {ok:2}/{n} grid off {off} wrong {wrong} mean {:?}", t / n as u32);
        }
    }
}

#[cfg(test)]
mod one {
    use super::*;
    use crate::codes::Rng;
    use crate::sim::{CameraModel, PrintModel};

    /// One frame, conditions from LINE_ONE="seed tone px_per_cell blur tilt noise".
    #[test]
    #[ignore]
    fn line_one() {
        let v: Vec<f64> = std::env::var("LINE_ONE").unwrap().split_whitespace().map(|s| s.parse().unwrap()).collect();
        let codes = CodeSet::lines();
        let mut rng = Rng::new(v[0] as u64 * 7 + 3);
        let cam = CameraModel {
            width: 480,
            height: 360,
            px_per_cell: v[2],
            angle: rng.f64() * std::f64::consts::TAU,
            blur_px: v[3],
            noise: v[5],
            tilt_deg: v[4],
            tilt_dir_deg: rng.f64() * 360.0,
            fov_deg: 12.0,
            ..Default::default()
        };
        let c = (rng.f64() * 1024.0, rng.f64() * 1024.0);
        let tone = v[1] as f32;
        let tt = move |i: i64, j: i64| (tone + 0.15 * ((i as f32 * 0.11).sin() * (j as f32 * 0.07).cos())).clamp(0.0, 1.0);
        let s = shoot_lines(&codes, &tt, c, &PrintModel::default(), &cam, &mut rng);
        let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
        let r = decode_lines(&img, &codes, &DecodeParams::default());
        eprintln!("want ({:.2}, {:.2}) angle {:.3}: {:?}", s.x, s.y, cam.angle, r.map(|f| (f.x, f.y, f.angle, f.cell_px, f.strength, f.confidence)));
        if let Ok(p) = std::env::var("LINE_PNG") {
            let _ = std::fs::write(p, &s.rgb);
        }
    }
}
