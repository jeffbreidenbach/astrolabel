//! Decoder: camera image → absolute chart position.
//!
//! Pipeline
//! 1. find the cell lattice from the two fundamental peaks of the spectrum;
//! 2. refine it by least-squares fitting an affine map to per-cell toner
//!    centroids (the data shifts average out to zero);
//! 3. measure each cell's first toner moment (mx, my), and remove the bias that
//!    blur leaks in from neighboring cells of different tone;
//! 4. for each of the four 90° rotations, score every candidate (x, y) with a
//!    bilinear correlation against the code (maximum likelihood), and keep the
//!    best rotation;
//! 5. combine the h- and v-channel residues with the Chinese remainder theorem.

use crate::codes::{rank1_fraction_il, CodeSet, MAX_IL};
use crate::fft::{fft2, C32};

/// Single-channel image where larger values mean *more toner*.
#[derive(Clone)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

impl Image {
    pub fn new(width: usize, height: usize) -> Self {
        Image { width, height, data: vec![0.0; width * height] }
    }

    /// Darkness from 8-bit interleaved RGB: the sum of per-channel absorption.
    /// All toners shift the same way, so every channel's evidence adds up.
    pub fn darkness_from_rgb8(width: usize, height: usize, rgb: &[u8]) -> Self {
        let data = rgb.as_chunks::<3>().0.iter().map(|p| 765.0 - (p[0] as f32 + p[1] as f32 + p[2] as f32)).collect();
        Image { width, height, data }
    }

    /// Darkness from an 8-bit luminance plane (e.g. Android's Y plane).
    pub fn darkness_from_luma8(width: usize, height: usize, stride: usize, y: &[u8]) -> Self {
        let mut data = Vec::with_capacity(width * height);
        for r in 0..height {
            data.extend(y[r * stride..r * stride + width].iter().map(|&v| 255.0 - v as f32));
        }
        Image { width, height, data }
    }

    /// Darkness from Android YUV_420_888 planes: luma absorption plus the blue
    /// absorption reconstructed from Cb (catches yellow toner, which luma barely
    /// sees). Chroma planes are half resolution and sampled bilinearly.
    #[allow(clippy::too_many_arguments)]
    pub fn darkness_from_yuv420(
        width: usize,
        height: usize,
        y: &[u8],
        y_stride: usize,
        u: &[u8],
        u_stride: usize,
        u_pixel_stride: usize,
        blue_weight: f32,
    ) -> Self {
        let mut data = Vec::with_capacity(width * height);
        let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
        let cb = |cx: usize, cy: usize| u[cy.min(ch - 1) * u_stride + cx.min(cw - 1) * u_pixel_stride] as f32 - 128.0;
        for r in 0..height {
            for c in 0..width {
                let yy = y[r * y_stride + c] as f32;
                // Bilinear chroma at the luma sample position.
                let fx = (c as f32 - 0.5) * 0.5;
                let fy = (r as f32 - 0.5) * 0.5;
                let (x0, y0) = (fx.floor().max(0.0), fy.floor().max(0.0));
                let (tx, ty) = ((fx - x0).clamp(0.0, 1.0), (fy - y0).clamp(0.0, 1.0));
                let (x0, y0) = (x0 as usize, y0 as usize);
                let v =
                    cb(x0, y0) * (1.0 - tx) * (1.0 - ty) + cb(x0 + 1, y0) * tx * (1.0 - ty) + cb(x0, y0 + 1) * (1.0 - tx) * ty + cb(x0 + 1, y0 + 1) * tx * ty;
                let blue = yy + 1.772 * v;
                data.push((255.0 - yy) + blue_weight * (255.0 - blue));
            }
        }
        Image { width, height, data }
    }

    /// Area-average resample to `w × h` (any ratio ≥ 1). Used to bring a large
    /// camera region down to ~5 px per cell so decoding cost stays constant.
    pub fn downsample(&self, w: usize, h: usize) -> Image {
        if w >= self.width && h >= self.height {
            return self.clone();
        }
        // Per output index: (first source index, weights over the source span).
        let taps = |src: usize, dst: usize| -> Vec<(usize, Vec<f32>)> {
            let f = src as f64 / dst as f64;
            (0..dst)
                .map(|o| {
                    let (a, b) = (o as f64 * f, (o + 1) as f64 * f);
                    let (i0, i1) = (a.floor() as usize, (b.ceil() as usize).min(src));
                    let ws: Vec<f32> = (i0..i1).map(|i| ((b.min(i as f64 + 1.0) - a.max(i as f64)) / f) as f32).collect();
                    (i0, ws)
                })
                .collect()
        };
        let (tx, ty) = (taps(self.width, w), taps(self.height, h));
        // Horizontal pass, then vertical.
        let mut tmp = vec![0.0f32; w * self.height];
        for y in 0..self.height {
            let row = &self.data[y * self.width..(y + 1) * self.width];
            for (o, (i0, ws)) in tx.iter().enumerate() {
                tmp[y * w + o] = ws.iter().enumerate().map(|(k, wt)| wt * row[i0 + k]).sum();
            }
        }
        let mut out = Image::new(w, h);
        for (o, (j0, ws)) in ty.iter().enumerate() {
            for x in 0..w {
                out.data[o * w + x] = ws.iter().enumerate().map(|(k, wt)| wt * tmp[(j0 + k) * w + x]).sum();
            }
        }
        out
    }

    #[inline]
    fn get(&self, x: usize, y: usize) -> f32 {
        self.data[y * self.width + x]
    }

    /// Bilinear sample; caller guarantees 0 <= x < w-1, 0 <= y < h-1.
    #[inline]
    fn sample(&self, x: f64, y: f64) -> f32 {
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (tx, ty) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
        let a = self.get(x0, y0);
        let b = self.get(x0 + 1, y0);
        let c = self.get(x0, y0 + 1);
        let d = self.get(x0 + 1, y0 + 1);
        (a * (1.0 - tx) + b * tx) * (1.0 - ty) + (c * (1.0 - tx) + d * tx) * ty
    }
}

#[derive(Clone, Debug)]
pub struct DecodeParams {
    /// Largest FFT used for lattice detection (power of two).
    pub fft_size: usize,
    /// Allowed cell size range in camera pixels.
    pub min_cell_px: f64,
    pub max_cell_px: f64,
    /// Samples per cell axis when measuring moments.
    pub samples: usize,
    /// The strongest spectral peak must exceed the median local maximum by
    /// this factor to count as a dot grid. Noise and plain images give
    /// 2.2–3.1; charts give 6 (blurred, noisy, 3 px cells) to 100.
    pub min_peak_ratio: f64,
    /// Side of the window measured when tracking, in cells.
    pub track_cells: usize,
    /// Minimum confidence (z-score of the decision margin) to report a fix.
    pub min_confidence: f64,
    /// Minimum strength: each channel's best score in noise units. A wrong
    /// alignment is the best of ~10⁵ noise scores and rarely exceeds ~5.5.
    pub min_strength: f64,
}

impl Default for DecodeParams {
    fn default() -> Self {
        DecodeParams {
            fft_size: 256,
            min_cell_px: 2.5,
            max_cell_px: 48.0,
            samples: 6,
            min_peak_ratio: 4.5,
            track_cells: 16,
            min_confidence: 1.5,
            min_strength: 6.0,
        }
    }
}

/// A decoded position.
#[derive(Clone, Debug)]
pub struct Fix {
    /// Global cell coordinates of the image center (cell centers are integers).
    pub x: f64,
    pub y: f64,
    /// Direction of the chart's +x axis in the image, radians (image y down).
    pub angle: f64,
    /// Cell pitch in camera pixels.
    pub cell_px: f64,
    /// Decision margin as a z-score (bigger is better); min of both channels.
    pub confidence: f64,
    /// Best alignment score in noise units; min of both channels.
    pub strength: f64,
    /// Number of cells that contributed.
    pub cells: usize,
    /// Homography from global chart coordinates (cells) to image pixels,
    /// row-major: [x y w]ᵀ = H [X Y 1]ᵀ. Carries rotation, scale and
    /// perspective; see [`pose_from_homography`] for the 3-D camera pose.
    pub h: [f64; 9],
}

impl Fix {
    /// The same fix with its position in the code's first period (0 ≤ x <
    /// period_x, 0 ≤ y < period_y): addresses repeat every period, and the
    /// decoders' arithmetic (a window's start plus an offset, a tracked
    /// position following its prior) can land on any repeat.
    pub fn wrapped(mut self, codes: &CodeSet) -> Self {
        let (px, py) = (codes.period_x() as f64, codes.period_y() as f64);
        let (dx, dy) = (self.x.div_euclid(px) * px, self.y.div_euclid(py) * py);
        if dx != 0.0 || dy != 0.0 {
            self.x -= dx;
            self.y -= dy;
            // Chart point X now is X + d before: H' = H · T(d).
            self.h = mat3_mul(&self.h, &[1.0, 0.0, dx, 0.0, 1.0, dy, 0.0, 0.0, 1.0]);
        }
        self
    }
}

/// Camera pose relative to the page, from a plane homography and the
/// camera's focal length.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    /// Distance from the camera to the page point at the principal point (mm).
    pub distance_mm: f64,
    /// Perpendicular height of the camera above the page (mm).
    pub height_mm: f64,
    /// Angle between the optical axis and the page normal (degrees).
    pub tilt_deg: f64,
    /// Image direction (degrees, x right, y down) in which the page recedes,
    /// i.e. towards which the cells get smaller.
    pub tilt_dir_deg: f64,
    /// Rotation of the chart's +x axis in the image at the principal point (degrees).
    pub roll_deg: f64,
}

/// 3×3 row-major matrix product (public helper for callers composing homographies).
pub fn mat3_mul(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    mul3(a, b)
}

/// Recovers the camera pose from `h`, which maps page millimeters
/// (origin at the page point seen at the principal point) to image pixels,
/// for a pinhole camera with focal length `f_px` and principal point (cx, cy).
///
/// Tilt and distance come from the local foreshortening at the principal
/// point: along the ray through it, the page's image is scaled by f/Z in the
/// direction of the tilt axis and by (f/Z)·cos(tilt) across it, so the
/// singular values of the local Jacobian give both. This is well conditioned
/// even in a narrow field of view, where the homography's projective terms
/// (which a full decomposition would rely on) are barely measurable. Those
/// terms are used only for the sign: which way the page recedes.
pub fn pose_from_homography(h: &[f64; 9], f_px: f64, cx: f64, cy: f64) -> Option<Pose> {
    let _ = (cx, cy); // the origin is assumed to be imaged at the principal point
    let jac = |x: f64, y: f64| {
        let w = h[6] * x + h[7] * y + h[8];
        let u = (h[0] * x + h[1] * y + h[2]) / w;
        let v = (h[3] * x + h[4] * y + h[5]) / w;
        [(h[0] - u * h[6]) / w, (h[1] - u * h[7]) / w, (h[3] - v * h[6]) / w, (h[4] - v * h[7]) / w]
    };
    let j = jac(0.0, 0.0);
    // 2×2 SVD: singular values from the eigenvalues of JᵀJ.
    let (a, b, c, d) = (j[0], j[1], j[2], j[3]);
    let (p, q, r) = (a * a + c * c, a * b + c * d, b * b + d * d); // JᵀJ = [p q; q r]
    let tr = p + r;
    let disc = ((p - r) * (p - r) + 4.0 * q * q).sqrt();
    let (l1, l2) = ((tr + disc) / 2.0, ((tr - disc) / 2.0).max(0.0));
    if l1.is_nan() || l1 <= 0.0 {
        return None;
    }
    let (s1, s2) = (l1.sqrt(), l2.sqrt());
    let tilt = (s2 / s1).clamp(0.0, 1.0).acos();
    // Right singular vector for s2 (page direction that is foreshortened),
    // and its image direction.
    let v2 = if q.abs() > 1e-12 {
        [q, l2 - p]
    } else if p <= r {
        [1.0, 0.0]
    } else {
        [0.0, 1.0]
    };
    let nv = (v2[0] * v2[0] + v2[1] * v2[1]).sqrt();
    let v2 = [v2[0] / nv, v2[1] / nv];
    let u2 = [a * v2[0] + b * v2[1], c * v2[0] + d * v2[1]];
    // The far side is where the image scale (Jacobian determinant) shrinks.
    let det = |x: f64, y: f64| {
        let k = jac(x, y);
        (k[0] * k[3] - k[1] * k[2]).abs()
    };
    let eps = 0.5 / s1.max(1e-12) * 10.0; // ~10 px along the page
    let sign = if det(eps * v2[0], eps * v2[1]) < det(-eps * v2[0], -eps * v2[1]) { 1.0 } else { -1.0 };
    let dist = f_px / s1;
    Some(Pose {
        distance_mm: dist,
        height_mm: dist * tilt.cos(),
        tilt_deg: tilt.to_degrees(),
        tilt_dir_deg: (sign * u2[1]).atan2(sign * u2[0]).to_degrees(),
        roll_deg: j[2].atan2(j[0]).to_degrees(),
    })
}

#[derive(Clone, Debug)]
pub enum DecodeError {
    TooSmall,
    NoLattice,
    TooFewCells { cols: usize, rows: usize, need: usize },
    LowConfidence(Fix),
}

/// A candidate pair of basis vectors, and the phase shifts to try with it.
type Candidate<'a> = ([f64; 2], [f64; 2], &'a [(f64, f64)]);

/// Projective map between lattice coordinates q = (m, n) and pixels p
/// (cell centers at integer q). Starts affine, refined to a homography so it
/// follows camera tilt.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lattice {
    pub(crate) h: [f64; 9],
    pub(crate) inv: [f64; 9],
}

pub(crate) fn mul3(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut r = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            r[i * 3 + j] = (0..3).map(|k| a[i * 3 + k] * b[k * 3 + j]).sum();
        }
    }
    r
}

pub(crate) fn inv3(m: &[f64; 9]) -> Option<[f64; 9]> {
    let c = |i: usize, j: usize| m[i * 3 + j];
    let det = c(0, 0) * (c(1, 1) * c(2, 2) - c(1, 2) * c(2, 1)) - c(0, 1) * (c(1, 0) * c(2, 2) - c(1, 2) * c(2, 0))
        + c(0, 2) * (c(1, 0) * c(2, 1) - c(1, 1) * c(2, 0));
    if det.abs() < 1e-18 {
        return None;
    }
    let r = [
        c(1, 1) * c(2, 2) - c(1, 2) * c(2, 1),
        c(0, 2) * c(2, 1) - c(0, 1) * c(2, 2),
        c(0, 1) * c(1, 2) - c(0, 2) * c(1, 1),
        c(1, 2) * c(2, 0) - c(1, 0) * c(2, 2),
        c(0, 0) * c(2, 2) - c(0, 2) * c(2, 0),
        c(0, 2) * c(1, 0) - c(0, 0) * c(1, 2),
        c(1, 0) * c(2, 1) - c(1, 1) * c(2, 0),
        c(0, 1) * c(2, 0) - c(0, 0) * c(2, 1),
        c(0, 0) * c(1, 1) - c(0, 1) * c(1, 0),
    ];
    Some(r.map(|v| v / det))
}

impl Lattice {
    pub(crate) fn from_h(h: [f64; 9]) -> Option<Self> {
        Some(Lattice { h, inv: inv3(&h)? })
    }
    fn affine(o: [f64; 2], a1: [f64; 2], a2: [f64; 2]) -> Self {
        Self::from_h([a1[0], a2[0], o[0], a1[1], a2[1], o[1], 0.0, 0.0, 1.0]).expect("non-degenerate lattice")
    }
    fn apply(h: &[f64; 9], x: f64, y: f64) -> [f64; 2] {
        let w = h[6] * x + h[7] * y + h[8];
        [(h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w]
    }
    pub(crate) fn to_px(self, m: f64, n: f64) -> [f64; 2] {
        Self::apply(&self.h, m, n)
    }
    pub(crate) fn to_lattice(self, p: [f64; 2]) -> [f64; 2] {
        Self::apply(&self.inv, p[0], p[1])
    }
    /// Local lattice axes (pixels per cell step) at lattice point (m, n).
    pub(crate) fn axes_at(&self, m: f64, n: f64) -> ([f64; 2], [f64; 2]) {
        let p0 = self.to_px(m - 0.5, n);
        let p1 = self.to_px(m + 0.5, n);
        let q0 = self.to_px(m, n - 0.5);
        let q1 = self.to_px(m, n + 0.5);
        ([p1[0] - p0[0], p1[1] - p0[1]], [q1[0] - q0[0], q1[1] - q0[1]])
    }
}

/// Solves a small dense linear system by Gaussian elimination with pivoting.
pub(crate) fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let piv = (col..n).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..n {
            let f = a[r][col] / a[col][col];
            for c in col..n {
                a[r][c] -= f * a[col][c];
            }
            b[r] -= f * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        x[r] = (b[r] - (r + 1..n).map(|c| a[r][c] * x[c]).sum::<f64>()) / a[r][r];
    }
    Some(x)
}

/// Least-squares fit of lattice → pixel correspondences, affine or projective.
fn fit_lattice(pts: &[(f64, f64, f64, f64)], projective: bool) -> Option<Lattice> {
    // Normalize both sides for conditioning.
    let k = pts.len() as f64;
    let (mm, nm) = (pts.iter().map(|p| p.0).sum::<f64>() / k, pts.iter().map(|p| p.1).sum::<f64>() / k);
    let (xm, ym) = (pts.iter().map(|p| p.2).sum::<f64>() / k, pts.iter().map(|p| p.3).sum::<f64>() / k);
    let sq = pts.iter().map(|p| ((p.0 - mm).powi(2) + (p.1 - nm).powi(2)).sqrt()).sum::<f64>() / k;
    let sp = pts.iter().map(|p| ((p.2 - xm).powi(2) + (p.3 - ym).powi(2)).sqrt()).sum::<f64>() / k;
    if sq < 1e-9 || sp < 1e-9 {
        return None;
    }
    let tq = [1.0 / sq, 0.0, -mm / sq, 0.0, 1.0 / sq, -nm / sq, 0.0, 0.0, 1.0];
    let tp_inv = [sp, 0.0, xm, 0.0, sp, ym, 0.0, 0.0, 1.0];
    let nparams = if projective { 8 } else { 6 };
    let mut ata = vec![vec![0.0; nparams]; nparams];
    let mut atb = vec![0.0; nparams];
    for &(m, n, x, y) in pts {
        let (u, v) = ((m - mm) / sq, (n - nm) / sq);
        let (x, y) = ((x - xm) / sp, (y - ym) / sp);
        let rows: [(Vec<f64>, f64); 2] = if projective {
            [(vec![u, v, 1.0, 0.0, 0.0, 0.0, -u * x, -v * x], x), (vec![0.0, 0.0, 0.0, u, v, 1.0, -u * y, -v * y], y)]
        } else {
            [(vec![u, v, 1.0, 0.0, 0.0, 0.0], x), (vec![0.0, 0.0, 0.0, u, v, 1.0], y)]
        };
        for (r, t) in rows.iter() {
            for i in 0..nparams {
                atb[i] += r[i] * t;
                for j in 0..nparams {
                    ata[i][j] += r[i] * r[j];
                }
            }
        }
    }
    let x = solve(ata, atb)?;
    let hn = if projective { [x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], 1.0] } else { [x[0], x[1], x[2], x[3], x[4], x[5], 0.0, 0.0, 1.0] };
    Lattice::from_h(mul3(&tp_inv, &mul3(&hn, &tq)))
}

/// Finds the cell lattice from the spectrum. Returns reciprocal vectors
/// (cycles/pixel) and the lattice.
fn find_lattice(img: &Image, p: &DecodeParams) -> Option<Lattice> {
    // The middle n × n of the frame, windowed and zero-padded to the FFT size
    // s (a power of two): padding keeps the frequency scale and lets a small
    // frame use all of its cells, not just the largest power of two inside it.
    // When the largest power of two inside already covers 70 % of the side,
    // use it unpadded (cheaper; the phone's 176 px search crops use 128).
    let mut n = img.width.min(img.height).min(p.fft_size);
    if n < 32 {
        return None;
    }
    let below = 1usize << (usize::BITS - 1 - n.leading_zeros());
    if below * 10 >= n * 7 {
        n = below;
    }
    let s = n.next_power_of_two().min(p.fft_size);
    let (x0, y0) = ((img.width - n) / 2, (img.height - n) / 2);
    let mean: f64 = (0..n * n).map(|k| img.get(x0 + k % n, y0 + k / n) as f64).sum::<f64>() / (n * n) as f64;
    let hann: Vec<f32> = (0..n).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * (i as f64 + 0.5) / n as f64).cos()) as f32).collect();
    let mut buf = vec![C32 { re: 0.0, im: 0.0 }; s * s];
    for y in 0..n {
        for x in 0..n {
            buf[y * s + x].re = (img.get(x0 + x, y0 + y) - mean as f32) * hann[x] * hann[y];
        }
    }
    fft2(&mut buf, s);
    // Weight by radial frequency: picture content falls off roughly as 1/f,
    // the dot lattice does not, so this whitens the image away from the peaks.
    let mag: Vec<f32> = buf
        .iter()
        .enumerate()
        .map(|(k, c)| {
            let fx = ((k % s) as isize + s as isize / 2).rem_euclid(s as isize) - s as isize / 2;
            let fy = ((k / s) as isize + s as isize / 2).rem_euclid(s as isize) - s as isize / 2;
            c.norm_sqr().sqrt() * ((fx * fx + fy * fy) as f32).sqrt()
        })
        .collect();
    let at = |kx: isize, ky: isize| mag[(ky.rem_euclid(s as isize) as usize) * s + kx.rem_euclid(s as isize) as usize];

    // Local maxima in the upper half plane within the allowed frequency band.
    let fmin = s as f64 / p.max_cell_px;
    let fmax = (s as f64 / p.min_cell_px).min(s as f64 / 2.0 - 1.0);
    let half = s as isize / 2;
    let mut peaks: Vec<(f32, isize, isize)> = Vec::new();
    for ky in 0..half {
        for kx in -half + 1..half {
            if ky == 0 && kx <= 0 {
                continue;
            }
            let r = ((kx * kx + ky * ky) as f64).sqrt();
            if r < fmin || r > fmax {
                continue;
            }
            let v = at(kx, ky);
            let mut is_max = true;
            'n: for dy in -1..=1 {
                for dx in -1..=1 {
                    if (dx != 0 || dy != 0) && at(kx + dx, ky + dy) > v {
                        is_max = false;
                        break 'n;
                    }
                }
            }
            if is_max {
                peaks.push((v, kx, ky));
            }
        }
    }
    let &(top, tx, ty) = peaks.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    // Significance: a dot lattice towers over the spectrum's typical level;
    // in noise or plain picture content the strongest peak is just the
    // largest of many similar ones.
    let typical = {
        let mut v: Vec<f32> = peaks.iter().map(|p| p.0).collect();
        let k = v.len() / 2;
        if v.is_empty() {
            0.0
        } else {
            *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1
        }
    };
    if std::env::var("ASTROLABE_DEBUG").is_ok() {
        eprintln!("lattice peak / median local max = {:.1}", top / typical.max(1e-12));
    }
    if top < p.min_peak_ratio as f32 * typical {
        return None;
    }
    if top <= 0.0 {
        return None;
    }
    // Strongest peak in the upper half-plane (flip if needed).
    // Strongest local max within `tol` bins of (fx, fy).
    let near = |fx: f64, fy: f64, tol: f64| -> Option<(f32, isize, isize)> {
        let (cx, cy) = (fx.round() as isize, fy.round() as isize);
        let t = tol.ceil() as isize;
        let mut best: Option<(f32, isize, isize)> = None;
        for dy in -t..=t {
            for dx in -t..=t {
                let (x, y) = (cx + dx, cy + dy);
                if (((x as f64 - fx).powi(2) + (y as f64 - fy).powi(2)).sqrt()) > tol {
                    continue;
                }
                let v = at(x, y);
                if best.is_none_or(|b| v > b.0) {
                    best = Some((v, x, y));
                }
            }
        }
        best
    };
    // Sub-bin refinement by a Gaussian fit along each axis.
    let refine = |kx: isize, ky: isize| -> [f64; 2] {
        let l = |dx: isize, dy: isize| (at(kx + dx, ky + dy) as f64).max(1e-9).ln();
        let off = |m: f64, c: f64, pl: f64| {
            let den = m - 2.0 * c + pl;
            if den.abs() < 1e-12 {
                0.0
            } else {
                (0.5 * (m - pl) / den).clamp(-0.5, 0.5)
            }
        };
        [(kx as f64 + off(l(-1, 0), l(0, 0), l(1, 0))) / s as f64, (ky as f64 + off(l(0, -1), l(0, 0), l(0, 1))) / s as f64]
    };
    let sf = s as f64;
    let rad = |g: [f64; 2]| (g[0] * g[0] + g[1] * g[1]).sqrt() * sf;
    // Snap a reciprocal vector (cycles/px) to the strongest nearby bin.
    let snap = |g: [f64; 2], min_rel: f32| -> Option<[f64; 2]> {
        let (v, x, y) = near(g[0] * sf, g[1] * sf, (0.06 * rad(g)).max(1.5))?;
        (v >= min_rel * top).then(|| refine(x, y))
    };

    // Start from the strongest peak and its partner: the strongest peak that
    // is not (nearly) parallel to it, at 45–135° and 0.5–2× its length. A
    // tilted page foreshortens one axis, so the partner of a square lattice
    // is generally neither at 90° nor at the same radius.
    let mut g1 = refine(tx, ty);
    let r1 = ((tx * tx + ty * ty) as f64).sqrt();
    let partner = peaks
        .iter()
        .filter(|&&(v, kx, ky)| {
            let r = ((kx * kx + ky * ky) as f64).sqrt();
            let cos = (kx * tx + ky * ty) as f64 / (r * r1);
            v >= 0.15 * top && cos.abs() < 0.71 && (0.5..2.0).contains(&(r / r1))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0));
    let mut g2 = match partner {
        Some(&(_, kx, ky)) => refine(kx, ky),
        None => snap([-g1[1], g1[0]], 0.15)?,
    };
    let crop = (x0, y0, n);

    // The strongest peak may be a harmonic of a coarser lattice — or the
    // coarser "lattice" may be a mirage made by the data-carrying shifts.
    // Fold the image onto each coarser candidate: a real lattice shows one
    // dot per cell, a mirage shows the true dot twice (self-similar under the
    // half-cell shift), so it is rejected.
    for _ in 0..3 {
        let mut adopted = false;
        let cands: [Candidate; 2] = [
            ([0.5 * (g1[0] + g2[0]), 0.5 * (g1[1] + g2[1])], [0.5 * (g1[0] - g2[0]), 0.5 * (g1[1] - g2[1])], &[(0.5, 0.5)]),
            ([0.5 * g1[0], 0.5 * g1[1]], [0.5 * g2[0], 0.5 * g2[1]], &[(0.5, 0.0), (0.0, 0.5)]),
        ];
        for (h1, h2, shifts) in cands {
            if rad(h1) < fmin || rad(h2) < fmin {
                continue;
            }
            let (Some(h1), Some(h2)) = (snap(h1, 0.5), snap(h2, 0.5)) else { continue };
            let Some((a1, a2)) = reciprocal_to_lattice(h1, h2) else { continue };
            let sim = shifts.iter().map(|&sh| fold_self_similarity(img, crop, a1, a2, sh)).fold(f64::NEG_INFINITY, f64::max);
            if sim < 0.6 {
                g1 = h1;
                g2 = h2;
                adopted = true;
                break;
            }
        }
        if !adopted {
            break;
        }
    }

    // Conversely, if the folded cell repeats itself at a half-cell shift, the
    // true lattice is finer than the one we have.
    for _ in 0..2 {
        let (a1, a2) = reciprocal_to_lattice(g1, g2)?;
        let sim = |sh| fold_self_similarity(img, crop, a1, a2, sh);
        if sim((0.5, 0.5)) > 0.6 {
            (g1, g2) = ([g1[0] + g2[0], g1[1] + g2[1]], [g1[0] - g2[0], g1[1] - g2[1]]);
        } else if sim((0.5, 0.0)) > 0.6 && sim((0.0, 0.5)) > 0.6 {
            (g1, g2) = ([2.0 * g1[0], 2.0 * g1[1]], [2.0 * g2[0], 2.0 * g2[1]]);
        } else {
            break;
        }
        if rad(g1) > fmax || rad(g2) > fmax {
            return None;
        }
    }

    let (a1, a2) = reciprocal_to_lattice(g1, g2)?;
    // Recover the right-handed reciprocal basis matching (a1, a2).
    let det = a1[0] * a2[1] - a1[1] * a2[0];
    let g1 = [a2[1] / det, -a2[0] / det];
    let g2 = [-a1[1] / det, a1[0] / det];
    // Phase at each fundamental, referenced to the crop center.
    let c = [x0 as f64 + n as f64 / 2.0, y0 as f64 + n as f64 / 2.0];
    let phase = |g: [f64; 2]| {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for y in 0..n {
            for x in 0..n {
                let w = (hann[x] * hann[y]) as f64;
                let v = (img.get(x0 + x, y0 + y) as f64 - mean) * w;
                let t = -std::f64::consts::TAU * (g[0] * (x as f64 + x0 as f64 - c[0]) + g[1] * (y as f64 + y0 as f64 - c[1]));
                re += v * t.cos();
                im += v * t.sin();
            }
        }
        im.atan2(re)
    };
    let t1 = phase(g1) / std::f64::consts::TAU;
    let t2 = phase(g2) / std::f64::consts::TAU;
    // Cell centers: g·(p − c) + t ∈ ℤ  ⇒  p = c − t1·a1 − t2·a2 + m·a1 + n·a2.
    let o = [c[0] - t1 * a1[0] - t2 * a2[0], c[1] - t1 * a1[1] - t2 * a2[1]];
    Some(Lattice::affine(o, a1, a2))
}

/// Direct lattice vectors for a reciprocal basis, made right-handed.
fn reciprocal_to_lattice(g1: [f64; 2], g2: [f64; 2]) -> Option<([f64; 2], [f64; 2])> {
    let mut g2 = g2;
    let mut det = g1[0] * g2[1] - g1[1] * g2[0];
    if det.abs() < 1e-12 {
        return None;
    }
    if det < 0.0 {
        g2 = [-g2[0], -g2[1]];
        det = -det;
    }
    Some(([g2[1] / det, -g2[0] / det], [-g1[1] / det, g1[0] / det]))
}

/// Folds the crop onto the lattice (a1, a2) into a cell template and returns
/// the correlation between the template and itself shifted by `shift` cells.
fn fold_self_similarity(img: &Image, crop: (usize, usize, usize), a1: [f64; 2], a2: [f64; 2], shift: (f64, f64)) -> f64 {
    const B: usize = 16;
    let (x0, y0, s) = crop;
    let lat = Lattice::affine([x0 as f64, y0 as f64], a1, a2);
    let mut sum = [0.0f64; B * B];
    let mut cnt = [0u32; B * B];
    for y in y0..y0 + s {
        for x in x0..x0 + s {
            let q = lat.to_lattice([x as f64 + 0.5, y as f64 + 0.5]);
            let bx = ((q[0] - q[0].floor()) * B as f64) as usize % B;
            let by = ((q[1] - q[1].floor()) * B as f64) as usize % B;
            sum[by * B + bx] += img.get(x, y) as f64;
            cnt[by * B + bx] += 1;
        }
    }
    let t: Vec<f64> = (0..B * B).map(|k| if cnt[k] > 0 { sum[k] / cnt[k] as f64 } else { 0.0 }).collect();
    let mean = t.iter().sum::<f64>() / (B * B) as f64;
    let (sx, sy) = ((shift.0 * B as f64).round() as usize, (shift.1 * B as f64).round() as usize);
    let (mut num, mut den) = (0.0, 0.0);
    for by in 0..B {
        for bx in 0..B {
            let a = t[by * B + bx] - mean;
            let b = t[((by + sy) % B) * B + (bx + sx) % B] - mean;
            num += a * b;
            den += a * a;
        }
    }
    if den <= 0.0 {
        0.0
    } else {
        num / den
    }
}

struct CellGrid {
    m0: i64,
    n0: i64,
    cols: usize,
    rows: usize,
    /// Moments along a1 and a2 and mean darkness; NaN where the cell is not
    /// fully inside the image.
    mx: Vec<f64>,
    my: Vec<f64>,
    tone: Vec<f64>,
}

/// Visits every lattice cell whose sampling window lies inside the image.
fn cell_range(img: &Image, lat: &Lattice) -> (i64, i64, i64, i64) {
    let corners = [[0.0, 0.0], [img.width as f64, 0.0], [0.0, img.height as f64], [img.width as f64, img.height as f64]];
    let q: Vec<[f64; 2]> = corners.iter().map(|&c| lat.to_lattice(c)).collect();
    let mn = |k: usize| q.iter().map(|v| v[k]).fold(f64::INFINITY, f64::min).floor() as i64;
    let mx = |k: usize| q.iter().map(|v| v[k]).fold(f64::NEG_INFINITY, f64::max).ceil() as i64;
    (mn(0), mx(0), mn(1), mx(1))
}

fn inside(img: &Image, lat: &Lattice, m: f64, n: f64) -> bool {
    // All four corners of the cell (plus a pixel of slack) must be sampleable.
    for (dm, dn) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
        let p = lat.to_px(m + dm, n + dn);
        if p[0] < 1.0 || p[1] < 1.0 || p[0] > img.width as f64 - 2.0 || p[1] > img.height as f64 - 2.0 {
            return false;
        }
    }
    true
}

/// Sample positions in cell coordinates, uniformly over (−0.5, 0.5).
fn sample_offsets(k: usize) -> Vec<f64> {
    (0..k).map(|i| (i as f64 + 0.5) / k as f64 - 0.5).collect()
}

/// Re-fits the lattice to per-cell toner centroids (affine first, then
/// projective once enough cells agree).
/// Fit schedule from an FFT lattice: grow the fitted region outward from the
/// frame center so that errors in the initial (affine) lattice never exceed
/// half a cell. (radius in cells, projective fit allowed)
const REFINE_FULL: [(f64, bool); 6] = [(5.0, false), (8.0, false), (12.0, true), (18.0, true), (27.0, true), (f64::INFINITY, true)];

fn refine_lattice(img: &Image, lat: Lattice, samples: usize, schedule: &[(f64, bool)]) -> Lattice {
    let offs = sample_offsets(samples);
    let mut lat = lat;
    let center = [img.width as f64 / 2.0, img.height as f64 / 2.0];
    for &(radius, allow_projective) in schedule {
        let (m0, m1, n0, n1) = cell_range(img, &lat);
        let qc = lat.to_lattice(center);
        let mut pts = Vec::new();
        for n in n0..=n1 {
            for m in m0..=m1 {
                let (mf, nf) = (m as f64, n as f64);
                if (mf - qc[0]).hypot(nf - qc[1]) > radius || !inside(img, &lat, mf, nf) {
                    continue;
                }
                let mut vals = Vec::with_capacity(offs.len() * offs.len());
                for &v in &offs {
                    for &u in &offs {
                        let p = lat.to_px(mf + u, nf + v);
                        vals.push((u, v, img.sample(p[0], p[1]) as f64));
                    }
                }
                let mean = vals.iter().map(|t| t.2).sum::<f64>() / vals.len() as f64;
                let (mut w, mut su, mut sv) = (0.0, 0.0, 0.0);
                for &(u, v, d) in &vals {
                    let e = (d - mean).max(0.0);
                    w += e;
                    su += e * u;
                    sv += e * v;
                }
                if w <= 1e-9 {
                    continue;
                }
                let pc = lat.to_px(mf + su / w, nf + sv / w);
                pts.push((mf, nf, pc[0], pc[1]));
            }
        }
        if pts.len() < 9 {
            return lat;
        }
        let projective = allow_projective && pts.len() >= 40;
        match fit_lattice(&pts, projective) {
            Some(l) => lat = l,
            None => return lat,
        }
    }
    lat
}

/// Correct a predicted lattice's sub-cell phase. Dots sit at integer lattice
/// coordinates, so over the pixels within `radius` cells of the image center
/// Σ darkness·e^(−2πi·u) has phase −2π·δu, where δu is how far the dots are
/// from where the lattice puts them (likewise v). The prediction then only
/// needs to be right to within a cell, not half a cell.
fn correct_phase(img: &Image, lat: &Lattice, radius: f64) -> Lattice {
    let center = [img.width as f64 / 2.0, img.height as f64 / 2.0];
    let qc = lat.to_lattice(center);
    let (a1, a2) = lat.axes_at(qc[0], qc[1]);
    let reach = radius * a1[0].hypot(a1[1]).max(a2[0].hypot(a2[1]));
    let x0 = (center[0] - reach).max(0.0) as usize;
    let x1 = ((center[0] + reach) as usize).min(img.width - 1);
    let y0 = (center[1] - reach).max(0.0) as usize;
    let y1 = ((center[1] + reach) as usize).min(img.height - 1);
    let (mut mean, mut n) = (0.0f64, 0.0f64);
    for y in y0..=y1 {
        for x in x0..=x1 {
            mean += img.data[y * img.width + x] as f64;
            n += 1.0;
        }
    }
    let mean = mean / n.max(1.0);
    let tau = std::f64::consts::TAU;
    let (mut cu, mut su, mut cv, mut sv) = (0.0, 0.0, 0.0, 0.0);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let q = lat.to_lattice([x as f64, y as f64]);
            if (q[0] - qc[0]).hypot(q[1] - qc[1]) > radius {
                continue;
            }
            let d = img.data[y * img.width + x] as f64 - mean;
            cu += d * (tau * q[0]).cos();
            su -= d * (tau * q[0]).sin();
            cv += d * (tau * q[1]).cos();
            sv -= d * (tau * q[1]).sin();
        }
    }
    let du = -su.atan2(cu) / tau;
    let dv = -sv.atan2(cv) / tau;
    Lattice::from_h(mat3_mul(&lat.h, &[1.0, 0.0, du, 0.0, 1.0, dv, 0.0, 0.0, 1.0])).unwrap_or(*lat)
}

/// Measure every cell in the image, or with `half` only those within `half`
/// cells (Chebyshev) of the cell under the image center.
fn measure(img: &Image, lat: &Lattice, samples: usize, half: Option<f64>) -> CellGrid {
    let (mut m0, mut m1, mut n0, mut n1) = cell_range(img, lat);
    if let Some(h) = half {
        let qc = lat.to_lattice([img.width as f64 / 2.0, img.height as f64 / 2.0]);
        m0 = m0.max((qc[0] - h).ceil() as i64);
        m1 = m1.min((qc[0] + h).floor() as i64);
        n0 = n0.max((qc[1] - h).ceil() as i64);
        n1 = n1.min((qc[1] + h).floor() as i64);
        if m1 < m0 || n1 < n0 {
            (m1, n1) = (m0, n0);
        }
    }
    let cols = (m1 - m0 + 1) as usize;
    let rows = (n1 - n0 + 1) as usize;
    let mut g = CellGrid { m0, n0, cols, rows, mx: vec![f64::NAN; cols * rows], my: vec![f64::NAN; cols * rows], tone: vec![f64::NAN; cols * rows] };
    // First toner moment of each cell along both lattice axes. Coverage is the
    // same for every shift, so tone cancels; only the dot position remains.
    let offs = sample_offsets(samples);
    let norm = (samples * samples) as f64;
    for r in 0..rows {
        for c in 0..cols {
            let (mf, nf) = ((m0 + c as i64) as f64, (n0 + r as i64) as f64);
            if !inside(img, lat, mf, nf) {
                continue;
            }
            let (mut t, mut sx, mut sy) = (0.0, 0.0, 0.0);
            for &v in &offs {
                for &u in &offs {
                    let p = lat.to_px(mf + u, nf + v);
                    let d = img.sample(p[0], p[1]) as f64;
                    t += d;
                    sx += d * u;
                    sy += d * v;
                }
            }
            let k = r * cols + c;
            g.tone[k] = t / norm;
            g.mx[k] = sx / norm;
            g.my[k] = sy / norm;
        }
    }
    // Blur leaks darkness from neighboring cells into the moment window, in
    // proportion to the neighbors' tone difference. The code bits are
    // uncorrelated with tone, so the leak coefficient can be estimated from
    // the window itself and subtracted.
    for axis in 0..2 {
        let (dc, dr) = if axis == 0 { (1isize, 0isize) } else { (0, 1) };
        let grad = |k: usize| -> Option<f64> {
            let (r, c) = ((k / cols) as isize, (k % cols) as isize);
            let at = |rr: isize, cc: isize| {
                if rr < 0 || cc < 0 || rr >= rows as isize || cc >= cols as isize {
                    f64::NAN
                } else {
                    g.tone[rr as usize * cols + cc as usize]
                }
            };
            let v = at(r + dr, c + dc) - at(r - dr, c - dc);
            v.is_finite().then_some(v)
        };
        let mom = if axis == 0 { &g.mx } else { &g.my };
        let (mut num, mut den) = (0.0, 0.0);
        let mut grads = vec![None; cols * rows];
        for k in 0..cols * rows {
            if let (Some(gr), true) = (grad(k), mom[k].is_finite()) {
                num += gr * mom[k];
                den += gr * gr;
                grads[k] = Some(gr);
            }
        }
        if den > 0.0 {
            let kappa = num / den;
            let mom = if axis == 0 { &mut g.mx } else { &mut g.my };
            for k in 0..cols * rows {
                if let Some(gr) = grads[k] {
                    mom[k] -= kappa * gr;
                }
            }
        }
    }
    g
}

/// Maximum-likelihood alignment of a soft matrix `s[row][col]` (0 = unknown)
/// against `s ≈ −γ · α(i0 + col, bit (ry + row) mod il) · β(j0 + row, bit (rx + col) mod il)`,
/// where α, β are the ±1 forms of the symbol-major sequences `xs`, `ys` and
/// (rx, ry) are the window corner's interleave residues, known from the mask
/// phase. Returns (i0, j0, best score, runner-up score) in symbols.
#[allow(clippy::too_many_arguments)]
pub(crate) fn align(s: &[f64], cols: usize, rows: usize, xs: &[u8], ys: &[u8], il: usize, rx: usize, ry: usize) -> (usize, usize, f64, f64) {
    let (lx, ly) = (xs.len() / il, ys.len() / il);
    // Each bit plane of the sequences unrolled (and then some) so windows
    // never wrap: the inner loops become contiguous dot products / axpys the
    // compiler vectorises.
    let unroll = |v: &[u8], len: usize, b: usize, need: usize| -> Vec<f64> { (0..need).map(|t| 1.0 - 2.0 * v[(t % len) * il + b] as f64).collect() };
    let alpha: Vec<Vec<f64>> = (0..il).map(|b| unroll(xs, lx, b, lx + cols)).collect();
    let beta: Vec<Vec<f64>> = (0..il).map(|b| unroll(ys, ly, b, ly + rows)).collect();
    // z[ρ][row][i0] = Σ_{col: (rx+col) mod il = ρ} s[row][col] α(i0 + col, (ry+row) mod il)
    let mut z = vec![0.0f64; il * rows * lx];
    for r in 0..rows {
        let al = &alpha[(ry + r) % il];
        let srow = &s[r * cols..(r + 1) * cols];
        for (c, &v) in srow.iter().enumerate() {
            if v != 0.0 {
                let rho = (rx + c) % il;
                let zrow = &mut z[(rho * rows + r) * lx..(rho * rows + r + 1) * lx];
                for (zi, a) in zrow.iter_mut().zip(&al[c..c + lx]) {
                    *zi += v * a;
                }
            }
        }
    }
    // score[j0][i0] = −Σ_ρ Σ_row z[ρ][row][i0] β(j0 + row, ρ)
    let (mut best, mut second, mut arg) = (f64::NEG_INFINITY, f64::NEG_INFINITY, (0, 0));
    let mut acc = vec![0.0f64; lx];
    for j0 in 0..ly {
        acc.iter_mut().for_each(|v| *v = 0.0);
        for (rho, be) in beta.iter().enumerate() {
            for r in 0..rows {
                let b = be[j0 + r];
                for (a, zv) in acc.iter_mut().zip(&z[(rho * rows + r) * lx..(rho * rows + r + 1) * lx]) {
                    *a -= b * zv;
                }
            }
        }
        for (i0, &score) in acc.iter().enumerate() {
            if score > best {
                second = best;
                best = score;
                arg = (i0, j0);
            } else if score > second {
                second = score;
            }
        }
    }
    (arg.0, arg.1, best, second)
}

/// (i, j) = R_rot (m, n): the four proper rotations of the lattice axes.
/// Decodes a frame using a prediction from a recent fix, which is much
/// cheaper than [`decode`]: `prior` maps chart coordinates (cells) to this
/// image's pixels — typically the previous frame's homography, re-expressed
/// in this image's coordinates. The rotation comes from the prior, and only
/// addresses within `radius` cells of the predicted one are scored (mask
/// included), so the mask-phase search, the full 331 × 331 alignment and the
/// CRT are skipped. The same acceptance thresholds apply. On any error the
/// caller should fall back to [`decode`].
pub fn decode_tracked(img: &Image, codes: &CodeSet, p: &DecodeParams, prior: &[f64; 9], radius: i64) -> Result<Fix, DecodeError> {
    if img.width < 32 || img.height < 32 {
        return Err(DecodeError::TooSmall);
    }
    let dbg = std::env::var("ASTROLABE_DEBUG").is_ok();
    let t0 = std::time::Instant::now();
    let Observation { lat, g, mx, my, qc, .. } = {
        // Seed: the prior with lattice indices re-based to the integer chart
        // cell under the image center, keeping the fit well conditioned.
        let c = Lattice::apply(&inv3(prior).ok_or(DecodeError::NoLattice)?, img.width as f64 / 2.0, img.height as f64 / 2.0);
        let (cx, cy) = (c[0].round(), c[1].round());
        let seed = Lattice::from_h(mat3_mul(prior, &[1.0, 0.0, cx, 0.0, 1.0, cy, 0.0, 0.0, 1.0])).ok_or(DecodeError::NoLattice)?;
        observe(img, p, dbg, t0, Some((seed, p.track_cells as f64 / 2.0)))?
    };
    let pinv = inv3(prior).ok_or(DecodeError::NoLattice)?;
    let chart = |m: f64, n: f64| {
        let px = lat.to_px(m, n);
        Lattice::apply(&pinv, px[0], px[1])
    };
    // Which lattice direction is chart +x / +y, according to the prior.
    let c0 = chart(qc[0], qc[1]);
    let c1 = chart(qc[0] + 1.0, qc[1]);
    let c2 = chart(qc[0], qc[1] + 1.0);
    let (d1, d2) = ([c1[0] - c0[0], c1[1] - c0[1]], [c2[0] - c0[0], c2[1] - c0[1]]);
    let (mut rot, mut err) = (0, f64::INFINITY);
    for r in 0..4 {
        let (a, b) = rotate(r, 1.0, 0.0);
        let (c, d) = rotate(r, 0.0, 1.0);
        let e = (d1[0] - a).hypot(d1[1] - b) + (d2[0] - c).hypot(d2[1] - d);
        if e < err {
            (rot, err) = (r, e);
        }
    }
    // The prior's scale or rotation doesn't match this frame's lattice.
    if err > 0.8 {
        return Err(DecodeError::NoLattice);
    }
    let (ci, cj) = rotate(rot, qc[0], qc[1]);
    let (oxp, oyp) = ((c0[0] - ci).round() as i64, (c0[1] - cj).round() as i64);

    let mut used = Vec::new();
    let (mut nh, mut nv) = (0.0f64, 0.0f64);
    for row in 0..g.rows {
        for col in 0..g.cols {
            let k = row * g.cols + col;
            if mx[k] == 0.0 && my[k] == 0.0 {
                continue;
            }
            let (i, j) = rotate(rot, (g.m0 + col as i64) as f64, (g.n0 + row as i64) as f64);
            let (h, v) = rotate(rot, mx[k], my[k]);
            nh += h * h;
            nv += v * v;
            used.push((i as i64, j as i64, h, v));
        }
    }
    if used.len() < codes.k * codes.k {
        return Err(DecodeError::TooFewCells { cols: g.cols, rows: g.rows, need: codes.k });
    }
    let (nh, nv) = (nh.sqrt().max(1e-12), nv.sqrt().max(1e-12));
    // Score every candidate offset: Σ measured shift × expected sign. The
    // expected bit is col-seq ⊕ row-seq ⊕ mask, so its sign (2·bit − 1) is the
    // product of the three signs; the column and row factors are tabulated
    // per candidate offset, leaving table lookups in the inner loop.
    let side = (2 * radius + 1) as usize;
    let (imin, jmin) = (used.iter().map(|u| u.0).min().unwrap(), used.iter().map(|u| u.1).min().unwrap());
    let ncol = (used.iter().map(|u| u.0).max().unwrap() - imin + 1) as usize;
    let nrow = (used.iter().map(|u| u.1).max().unwrap() - jmin + 1) as usize;
    let m = codes.m;
    let sg = |b: u8| if b == 1 { 1.0f64 } else { -1.0 };
    let (px, py) = (codes.period_x() as i64, codes.period_y() as i64);
    let il = codes.il;
    // Per local column for column offset index dx: (signs of the hx / vx
    // symbol's bits, mask column, interleave residue); rows likewise.
    type Tab = ([f64; MAX_IL], [f64; MAX_IL], usize, usize);
    let tab = |x: i64, sh: &[u8], sv: &[u8]| -> Tab {
        let (mut a, mut b) = ([0.0; MAX_IL], [0.0; MAX_IL]);
        for r in 0..il {
            a[r] = sg(codes.bit(sh, x, r));
            b[r] = sg(codes.bit(sv, x, r));
        }
        (a, b, (x % m as i64) as usize, (x % il as i64) as usize)
    };
    let col_tab = |dx: usize| -> Vec<Tab> {
        let ox = oxp + dx as i64 - radius;
        (0..ncol).map(|c| tab((imin + c as i64 + ox).rem_euclid(px), &codes.hx, &codes.vx)).collect()
    };
    let row_tab = |dy: usize| -> Vec<Tab> {
        let oy = oyp + dy as i64 - radius;
        (0..nrow).map(|r| tab((jmin + r as i64 + oy).rem_euclid(py), &codes.hy, &codes.vy)).collect()
    };
    let cols_t: Vec<_> = (0..side).map(col_tab).collect();
    let rows_t: Vec<_> = (0..side).map(row_tab).collect();
    let mh: Vec<f64> = codes.mh.iter().map(|&b| sg(b)).collect();
    let mv: Vec<f64> = codes.mv.iter().map(|&b| sg(b)).collect();
    let local: Vec<(usize, usize, f64, f64)> = used.iter().map(|&(i, j, h, v)| ((i - imin) as usize, (j - jmin) as usize, h, v)).collect();
    let (mut sh, mut sv) = (vec![0.0f64; side * side], vec![0.0f64; side * side]);
    for dy in 0..side {
        let rt = &rows_t[dy];
        for dx in 0..side {
            let ct = &cols_t[dx];
            let (mut a, mut b) = (0.0, 0.0);
            for &(c, r, h, v) in &local {
                let (ch, cv, cm, cr) = &ct[c];
                let (rh, rv, rm, rr) = &rt[r];
                let k = rm * m + cm;
                a += h * ch[*rr] * rh[*cr] * mh[k];
                b += v * cv[*rr] * rv[*cr] * mv[k];
            }
            sh[dy * side + dx] = a;
            sv[dy * side + dx] = b;
        }
    }
    let best = (0..side * side).max_by(|&x, &y| (sh[x] / nh + sv[x] / nv).total_cmp(&(sh[y] / nh + sv[y] / nv))).unwrap();
    let second = |s: &[f64]| s.iter().enumerate().filter(|&(k, _)| k != best).map(|(_, &v)| v).fold(f64::NEG_INFINITY, f64::max);
    let strength = (sh[best] / nh).min(sv[best] / nv);
    let (bx, by) = ((best % side) as i64, (best / side) as i64);
    // On the edge of the search box the true answer may lie outside it.
    let edge = bx == 0 || by == 0 || bx == side as i64 - 1 || by == side as i64 - 1;
    let confidence = if edge { 0.0 } else { ((sh[best] - second(&sh)) / nh).min((sv[best] - second(&sv)) / nv) };
    let (ox, oy) = ((oxp + bx - radius) as f64, (oyp + by - radius) as f64);
    let (angle, cell_px) = chart_axis(&lat, rot, qc);
    if dbg {
        eprintln!("timing: tracked total {:?}", t0.elapsed());
    }
    let fix = Fix { x: ci + ox, y: cj + oy, angle, cell_px, confidence, strength, cells: used.len(), h: chart_homography(&lat, rot, ox, oy) }.wrapped(codes);
    if fix.confidence < p.min_confidence || fix.strength < p.min_strength {
        return Err(DecodeError::LowConfidence(fix));
    }
    Ok(fix)
}

/// Adds, for every mask phase (a, b), the squared agreement of cells `il`
/// apart after unmasking: Σ over row pairs (r, r+il) and column residues ρ
/// of (Σ_{c ≡ ρ} D[r][c]·D[r+il][c]·M'[..])², plus the same over column
/// pairs, where M' is the mask's own product at that distance. With an
/// interleaved code the column symbol's bit is the same il rows apart, and
/// the row symbol's bit depends on the column's residue, hence the classes.
/// Folding the data modulo the mask side first makes this O((rows + cols)·m³)
/// for all m² phases, instead of O(rows·cols) each. `acc` is indexed b·m + a.
pub(crate) fn pair_agreement(d: &[f64], cols: usize, rows: usize, mask: &[u8], m: usize, il: usize, acc: &mut [f64]) {
    let sg = |x: u8| if x == 1 { -1.0f32 } else { 1.0 };
    // krow[R][t] = s(M[R][t])·s(M[R+il][t]); kcol[C][t] = s(M[t][C])·s(M[t][C+il]).
    // Stored twice over (length 2m) so phase offsets need no modulo.
    let mut krow = vec![0.0f32; m * 2 * m];
    let mut kcol = vec![0.0f32; m * 2 * m];
    for r in 0..m {
        for t in 0..2 * m {
            let tt = t % m;
            krow[r * 2 * m + t] = sg(mask[r * m + tt]) * sg(mask[((r + il) % m) * m + tt]);
            kcol[r * 2 * m + t] = sg(mask[tt * m + r]) * sg(mask[tt * m + (r + il) % m]);
        }
    }
    let mut g = vec![0.0f32; m];
    let mut gr = vec![0.0f32; m];
    let mut s = vec![0.0f32; m];
    // For one pair of lines (folded mod m into g) and one kernel row k, the
    // agreement at every phase a is the circular correlation
    // s[a] = Σ_t g[t]·k[a+t], computed as m contiguous multiply-adds over a so
    // that the compiler vectorises it. Accumulate s² into acc via `put`.
    let corr = |g: &[f32], k: &[f32], s: &mut [f32]| match m {
        32 => corr_fixed::<32>(g, k, s),
        16 => corr_fixed::<16>(g, k, s),
        8 => corr_fixed::<8>(g, k, s),
        _ => {
            s.iter_mut().for_each(|x| *x = 0.0);
            for (t, &gt) in g.iter().enumerate() {
                for (sv, &kv) in s.iter_mut().zip(&k[t..t + m]) {
                    *sv += gt * kv;
                }
            }
        }
    };
    // One residue class of the folded line: m is a multiple of il, so the
    // class of folded index t is t mod il.
    let class = |g: &[f32], gr: &mut [f32], rho: usize| {
        for (t, (o, &x)) in gr.iter_mut().zip(g).enumerate() {
            *o = if il == 1 || t % il == rho { x } else { 0.0 };
        }
    };
    for rr in 0..rows.saturating_sub(il) {
        g.iter_mut().for_each(|x| *x = 0.0);
        for cc in 0..cols {
            g[cc % m] += (d[rr * cols + cc] * d[(rr + il) * cols + cc]) as f32;
        }
        for rho in 0..il {
            class(&g, &mut gr, rho);
            for b in 0..m {
                corr(&gr, &krow[((b + rr) % m) * 2 * m..], &mut s);
                for (o, &x) in acc[b * m..(b + 1) * m].iter_mut().zip(&s) {
                    *o += (x * x) as f64;
                }
            }
        }
    }
    for cc in 0..cols.saturating_sub(il) {
        g.iter_mut().for_each(|x| *x = 0.0);
        for rr in 0..rows {
            g[rr % m] += (d[rr * cols + cc] * d[rr * cols + cc + il]) as f32;
        }
        for rho in 0..il {
            class(&g, &mut gr, rho);
            for a in 0..m {
                corr(&gr, &kcol[((a + cc) % m) * 2 * m..], &mut s);
                for (b, &x) in s.iter().enumerate() {
                    acc[b * m + a] += (x * x) as f64;
                }
            }
        }
    }
}

/// Copy `src` (cols × rows) with the m×m sign mask at phase (a, b) undone.
#[allow(clippy::too_many_arguments)]
pub(crate) fn unmask_into(out: &mut Vec<f64>, src: &[f64], cols: usize, rows: usize, mask: &[u8], m: usize, a: usize, b: usize) {
    out.clear();
    out.extend_from_slice(src);
    for rr in 0..rows {
        let r0 = ((b + rr) % m) * m;
        let mrow = &mask[r0..r0 + m];
        for cc in 0..cols {
            if mrow[(a + cc) % m] == 1 {
                out[rr * cols + cc] = -out[rr * cols + cc];
            }
        }
    }
}

/// s[a] = Σ_t g[t]·k[a+t] for a fixed mask size, so the loops unroll.
#[inline(always)]
fn corr_fixed<const M: usize>(g: &[f32], k: &[f32], s: &mut [f32]) {
    let g: &[f32; M] = g[..M].try_into().unwrap();
    let mut acc = [0.0f32; M];
    for t in 0..M {
        let kt: &[f32; M] = k[t..t + M].try_into().unwrap();
        let gt = g[t];
        for a in 0..M {
            acc[a] += gt * kt[a];
        }
    }
    s[..M].copy_from_slice(&acc);
}

/// The straightforward form of [`pair_agreement`], kept to test it against.
#[cfg(test)]
fn pair_agreement_ref(d: &[f64], cols: usize, rows: usize, mask: &[u8], m: usize, il: usize, acc: &mut [f64]) {
    let sg = |x: u8| if x == 1 { -1.0 } else { 1.0 };
    // krow[R][t] = s(M[R][t])·s(M[R+1][t]); kcol[C][t] = s(M[t][C])·s(M[t][C+1]).
    // Stored twice over (length 2m) so phase offsets need no modulo.
    let mut krow = vec![0.0f64; m * 2 * m];
    let mut kcol = vec![0.0f64; m * 2 * m];
    for r in 0..m {
        for t in 0..2 * m {
            let tt = t % m;
            krow[r * 2 * m + t] = sg(mask[r * m + tt]) * sg(mask[((r + il) % m) * m + tt]);
            kcol[r * 2 * m + t] = sg(mask[tt * m + r]) * sg(mask[tt * m + (r + il) % m]);
        }
    }
    for rr in 0..rows.saturating_sub(il) {
        for rho in 0..il {
            for b in 0..m {
                let k = &krow[((b + rr) % m) * 2 * m..];
                for a in 0..m {
                    let s: f64 = (rho..cols).step_by(il).map(|cc| d[rr * cols + cc] * d[(rr + il) * cols + cc] * k[a + cc % m]).sum();
                    acc[b * m + a] += s * s;
                }
            }
        }
    }
    for cc in 0..cols.saturating_sub(il) {
        for rho in 0..il {
            for a in 0..m {
                let k = &kcol[((a + cc) % m) * 2 * m..];
                for b in 0..m {
                    let s: f64 = (rho..rows).step_by(il).map(|rr| d[rr * cols + cc] * d[rr * cols + cc + il] * k[b + rr % m]).sum();
                    acc[b * m + a] += s * s;
                }
            }
        }
    }
}

pub(crate) fn rotate(rot: usize, a: f64, b: f64) -> (f64, f64) {
    match rot {
        0 => (a, b),
        1 => (b, -a),
        2 => (-a, -b),
        _ => (-b, a),
    }
}

/// Smallest non-negative x with x ≡ r1 (mod l1), x ≡ r2 (mod l2).
pub fn crt(r1: usize, l1: usize, r2: usize, l2: usize) -> usize {
    (0..l2).map(|k| r1 + k * l1).find(|x| x % l2 == r2).expect("lengths are coprime")
}

/// Homography chart (X, Y) → pixels, for a lattice whose rotated indices
/// (i, j) = rotate(rot, m, n) satisfy X = i + ox, Y = j + oy.
pub(crate) fn chart_homography(lat: &Lattice, rot: usize, ox: f64, oy: f64) -> [f64; 9] {
    // Chart (X, Y) → local (i, j) → lattice (m, n) → pixels.
    let shift = [1.0, 0.0, -ox, 0.0, 1.0, -oy, 0.0, 0.0, 1.0];
    let unrot = match (4 - rot) % 4 {
        0 => [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        1 => [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        2 => [-1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0],
        _ => [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
    };
    mul3(&lat.h, &mul3(&unrot, &shift))
}

/// Chart +x axis at lattice point qc for rotation `rot`: (angle, cell px).
fn chart_axis(lat: &Lattice, rot: usize, qc: [f64; 2]) -> (f64, f64) {
    let (a1, a2) = lat.axes_at(qc[0], qc[1]);
    let ei = match rot {
        0 => a1,
        1 => a2,
        2 => [-a1[0], -a1[1]],
        _ => [-a2[0], -a2[1]],
    };
    (ei[1].atan2(ei[0]), (ei[0] * ei[0] + ei[1] * ei[1]).sqrt())
}

/// Everything measured from one image before any decoding: the refined
/// lattice and each cell's dot shift along the two lattice axes.
struct Observation {
    lat: Lattice,
    g: CellGrid,
    mx: Vec<f64>,
    my: Vec<f64>,
    cells: usize,
    /// Image center in lattice coordinates.
    qc: [f64; 2],
}

/// Lattice → per-cell shifts. Without a seed the lattice comes from the FFT
/// and is refined over the whole image. With a seed (a lattice predicted from
/// the previous frame, and a window half-size in cells) the FFT is skipped,
/// two short refinement passes correct the prediction, and only the central
/// window is measured.
fn observe(img: &Image, p: &DecodeParams, dbg: bool, t0: std::time::Instant, seed: Option<(Lattice, f64)>) -> Result<Observation, DecodeError> {
    let (lat0, half) = match seed {
        Some((l, h)) => (correct_phase(img, &l, 6.0), Some(h)),
        None => (find_lattice(img, p).ok_or(DecodeError::NoLattice)?, None),
    };
    let t1 = t0.elapsed();
    let lat = match half {
        // Cover the window's corners in the last pass.
        Some(h) => refine_lattice(img, lat0, p.samples, &[(5.0, false), (h * std::f64::consts::SQRT_2 + 1.0, true)]),
        None => refine_lattice(img, lat0, p.samples, &REFINE_FULL),
    };
    let t2 = t0.elapsed();
    if dbg {
        eprintln!("timing: lattice {:?} refine {:?}", t1, t2 - t1);
    }
    if std::env::var("ASTROLABE_DEBUG").is_ok() {
        let len = |a: [f64; 2]| (a[0] * a[0] + a[1] * a[1]).sqrt();
        let (b1, b2) = lat0.axes_at(0.0, 0.0);
        let (c1, c2) = lat.axes_at(0.0, 0.0);
        eprintln!("fft lattice |a1|={:.3} |a2|={:.3}  refined |a1|={:.3} |a2|={:.3}", len(b1), len(b2), len(c1), len(c2));
    }
    let g = measure(img, &lat, p.samples, half);
    if dbg {
        eprintln!("timing: measure {:?}", t0.elapsed() - t2);
    }

    // Robustness: clip outliers (glare, scratches) at 3× the median magnitude.
    let clip = |v: &[f64]| -> Vec<f64> {
        let mut mags: Vec<f64> = v.iter().filter(|x| x.is_finite()).map(|x| x.abs()).collect();
        if mags.is_empty() {
            return vec![0.0; v.len()];
        }
        mags.sort_by(|a, b| a.total_cmp(b));
        let lim = 3.0 * mags[mags.len() / 2].max(1e-12);
        v.iter().map(|&x| if x.is_finite() { x.clamp(-lim, lim) } else { 0.0 }).collect()
    };
    let mx = clip(&g.mx);
    let my = clip(&g.my);
    let cells = mx.iter().filter(|&&v| v != 0.0).count();

    // Image center in lattice coordinates.
    let qc = lat.to_lattice([img.width as f64 / 2.0, img.height as f64 / 2.0]);
    Ok(Observation { lat, g, mx, my, cells, qc })
}

pub fn decode(img: &Image, codes: &CodeSet, p: &DecodeParams) -> Result<Fix, DecodeError> {
    if img.width < 32 || img.height < 32 {
        return Err(DecodeError::TooSmall);
    }
    let dbg = std::env::var("ASTROLABE_DEBUG").is_ok();
    let t0 = std::time::Instant::now();
    let Observation { lat, g, mx, my, cells, qc } = observe(img, p, dbg, t0, None)?;

    let mut extent_err = None;
    // Stage 1, per rotation: build the soft matrices and find the mask phase.
    // A wrong rotation leaves no phase that restores the separable structure,
    // so the phase score also ranks the rotations.
    struct Cand {
        rot: usize,
        score: f64,
        phase: (usize, usize),
        hm: Vec<f64>,
        vm: Vec<f64>,
        cols: usize,
        rows: usize,
        imin: i64,
        jmin: i64,
    }
    struct Screened {
        rot: usize,
        hm: Vec<f64>,
        vm: Vec<f64>,
        cols: usize,
        rows: usize,
        imin: i64,
        jmin: i64,
        screened: Vec<(f64, usize, usize)>,
    }
    let mut stage1: Vec<Screened> = Vec::new();
    let mut cands: Vec<Cand> = Vec::new();
    let (mut t_screen, mut t_rescore) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    for rot in 0..4 {
        let r = |a: f64, b: f64| rotate(rot, a, b);
        // Bounding box of the rotated grid.
        let (mut imin, mut jmin) = (i64::MAX, i64::MAX);
        let (mut imax, mut jmax) = (i64::MIN, i64::MIN);
        let mut used = Vec::new();
        for row in 0..g.rows {
            for col in 0..g.cols {
                let k = row * g.cols + col;
                if mx[k] == 0.0 && my[k] == 0.0 {
                    continue;
                }
                let (i, j) = r((g.m0 + col as i64) as f64, (g.n0 + row as i64) as f64);
                let (i, j) = (i as i64, j as i64);
                imin = imin.min(i);
                imax = imax.max(i);
                jmin = jmin.min(j);
                jmax = jmax.max(j);
                let (h, v) = r(mx[k], my[k]);
                used.push((i, j, h, v));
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
        let mut vm = vec![0.0; cols * rows];
        for &(i, j, h, v) in &used {
            let k = (j - jmin) as usize * cols + (i - imin) as usize;
            hm[k] = h;
            vm[k] = v;
        }
        // Screen every mask phase at once with neighbor-pair agreement: at
        // the right phase, the products of vertically (horizontally) adjacent
        // cells are constant along each row pair (column pair).
        let ts = std::time::Instant::now();
        let mside = codes.m;
        let mut screen = vec![0.0f64; mside * mside];
        pair_agreement(&hm, cols, rows, &codes.mh, mside, codes.il, &mut screen);
        pair_agreement(&vm, cols, rows, &codes.mv, mside, codes.il, &mut screen);
        let mut screened: Vec<(f64, usize, usize)> = (0..mside * mside).map(|k| (screen[k], k % mside, k / mside)).collect();
        screened.sort_by(|x, y| y.0.total_cmp(&x.0));
        t_screen += ts.elapsed();
        stage1.push(Screened { rot, hm, vm, cols, rows, imin, jmin, screened });
    }
    // The screen's peak also ranks the rotations: a wrong rotation leaves no
    // phase that lines the pairs up, so its peak sits at the noise floor.
    // Rescore only rotations whose peak is within 2× of the best; when the
    // screen can't tell them apart (weak frames) all of them are rescored.
    let best_top = stage1.iter().map(|c| c.screened[0].0).fold(0.0, f64::max);
    let ts = std::time::Instant::now();
    for c in stage1 {
        let Screened { rot, hm, vm, cols, rows, imin, jmin, screened } = c;
        if dbg {
            eprintln!("rotscreen rot {rot} top {:.3} of best, second {:.3}", screened[0].0 / best_top, screened[1].0 / best_top);
        }
        if screened[0].0 < 0.5 * best_top {
            continue;
        }
        // Undo the m×m whitening mask. Its phase (absolute i, j mod m of the
        // window's corner) is unknown: only the right phase restores the
        // separable column × row structure, i.e. a dominant singular value.
        let (mut bh, mut bv) = (Vec::with_capacity(hm.len()), Vec::with_capacity(vm.len()));
        let mut score_phase = |a: usize, b: usize, iters: usize| {
            unmask_into(&mut bh, &hm, cols, rows, &codes.mh, codes.m, a, b);
            unmask_into(&mut bv, &vm, cols, rows, &codes.mv, codes.m, a, b);
            rank1_fraction_il(&bh, cols, rows, codes.il, iters) + rank1_fraction_il(&bv, cols, rows, codes.il, iters)
        };
        let (mut phase, mut phase_score) = ((0, 0), f64::NEG_INFINITY);
        for &(_, a, b) in screened.iter().take(16) {
            let sc = score_phase(a, b, 6);
            if sc > phase_score {
                phase_score = sc;
                phase = (a, b);
            }
        }
        let (mut hu, mut vu) = (Vec::new(), Vec::new());
        unmask_into(&mut hu, &hm, cols, rows, &codes.mh, codes.m, phase.0, phase.1);
        unmask_into(&mut vu, &vm, cols, rows, &codes.mv, codes.m, phase.0, phase.1);
        cands.push(Cand { rot, score: phase_score, phase, hm: hu, vm: vu, cols, rows, imin, jmin });
    }
    t_rescore += ts.elapsed();
    if dbg {
        eprintln!("timing: phase screen {:?} rescore {:?}", t_screen, t_rescore);
        eprintln!("timing: through rotation/phase search {:?}", t0.elapsed());
    }
    // Stage 2: full alignment for the best rotation (and a close runner-up).
    cands.sort_by(|a, b| b.score.total_cmp(&a.score));
    let keep = match cands.as_slice() {
        [a, b, ..] if b.score >= 0.85 * a.score => 2,
        _ => 1,
    };
    let mut best: Option<(f64, Fix)> = None;
    for c in cands.iter().take(keep) {
        let Cand { rot, phase, ref hm, ref vm, cols, rows, imin, jmin, .. } = *c;
        let r = |a: f64, b: f64| rotate(rot, a, b);
        let (il, rx, ry) = (codes.il, phase.0 % codes.il, phase.1 % codes.il);
        let (hi, hj, hb, hs) = align(hm, cols, rows, &codes.hx, &codes.hy, il, rx, ry);
        let (vi, vj, vb, vs) = align(vm, cols, rows, &codes.vx, &codes.vy, il, rx, ry);
        let noise = |m: &[f64]| m.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
        let mut conf = ((hb - hs) / noise(hm)).min((vb - vs) / noise(vm));
        let strength = (hb / noise(hm)).min(vb / noise(vm));
        let total = hb / noise(hm) + vb / noise(vm);

        let gi = crt(hi, codes.len_of(&codes.hx), vi, codes.len_of(&codes.vx));
        let gj = crt(hj, codes.len_of(&codes.hy), vj, codes.len_of(&codes.vy));
        // The decoded corner address must agree with the mask phase found
        // independently; a chance alignment passes this with p = 1/m².
        if gi % codes.m != phase.0 || gj % codes.m != phase.1 {
            conf = 0.0;
        }
        let (gi, gj) = (gi as f64, gj as f64);
        let (ci, cj) = r(qc[0], qc[1]);
        let (a1, a2) = lat.axes_at(qc[0], qc[1]);
        let ei = match rot {
            0 => a1,
            1 => a2,
            2 => [-a1[0], -a1[1]],
            _ => [-a2[0], -a2[1]],
        };
        let h = chart_homography(&lat, rot, gi - imin as f64, gj - jmin as f64);
        let fix = Fix {
            h,
            x: gi + (ci - imin as f64),
            y: gj + (cj - jmin as f64),
            angle: ei[1].atan2(ei[0]),
            cell_px: (ei[0] * ei[0] + ei[1] * ei[1]).sqrt(),
            confidence: conf,
            strength,
            cells,
        };
        if best.as_ref().is_none_or(|b| total > b.0) {
            best = Some((total, fix));
        }
    }
    if dbg {
        eprintln!("timing: total {:?}", t0.elapsed());
    }
    let Some((_, fix)) = best else {
        return Err(extent_err.unwrap_or(DecodeError::NoLattice));
    };
    let fix = fix.wrapped(codes);
    if fix.confidence < p.min_confidence || fix.strength < p.min_strength {
        return Err(DecodeError::LowConfidence(fix));
    }
    Ok(fix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::Rng;
    use crate::encode::{Screen, ScreenParams};
    use crate::sim::{shoot, synthetic_tone, CameraModel, PrintModel};

    fn frame(seed: u64) -> crate::sim::Shot {
        let codes = CodeSet::builtin();
        let screen = Screen::new(ScreenParams::default());
        let mut rng = Rng::new(seed);
        let cam = CameraModel { angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
        let c = (rng.f64() * 100_000.0, rng.f64() * 100_000.0);
        shoot(&codes, &screen, &synthetic_tone(seed), c, &PrintModel::default(), &cam, &mut rng)
    }

    #[test]
    fn decodes_rgb_frames() {
        for seed in 1..6 {
            let s = frame(seed);
            let f = decode(&Image::darkness_from_rgb8(s.width, s.height, &s.rgb), &CodeSet::builtin(), &DecodeParams::default())
                .unwrap_or_else(|e| panic!("seed {seed}: {e:?}"));
            assert!((f.x - s.x).hypot(f.y - s.y) < 0.5, "seed {seed}: got {f:?}, want {} {}", s.x, s.y);
        }
    }

    #[test]
    fn decodes_downsampled_large_cells() {
        // 14 px per cell over a 512 px frame (~37 cells) → shrink to 176 px.
        let codes = CodeSet::builtin();
        let screen = Screen::new(ScreenParams::default());
        for seed in 1..4 {
            let mut rng = Rng::new(seed);
            let cam = CameraModel { width: 512, height: 512, px_per_cell: 14.0, blur_px: 2.0, angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
            let c = (rng.f64() * 100_000.0, rng.f64() * 100_000.0);
            let s = shoot(&codes, &screen, &synthetic_tone(seed), c, &PrintModel::default(), &cam, &mut rng);
            let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb).downsample(176, 176);
            let f = decode(&img, &codes, &DecodeParams::default()).unwrap_or_else(|e| panic!("seed {seed}: {e:?}"));
            assert!((f.x - s.x).hypot(f.y - s.y) < 0.5, "seed {seed}: got {f:?}, want {} {}", s.x, s.y);
            assert!((f.cell_px * 512.0 / 176.0 - 14.0).abs() < 0.3, "cell size {}", f.cell_px);
        }
    }

    #[test]
    fn homography_maps_fix_to_image_center() {
        let codes = CodeSet::builtin();
        let screen = Screen::new(ScreenParams::default());
        for seed in 1..5 {
            let mut rng = Rng::new(seed);
            let cam = CameraModel { width: 160, height: 160, px_per_cell: 5.0, angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
            let c = (rng.f64() * 100_000.0, rng.f64() * 100_000.0);
            let s = shoot(&codes, &screen, &synthetic_tone(seed), c, &PrintModel::default(), &cam, &mut rng);
            let f = decode(&Image::darkness_from_rgb8(s.width, s.height, &s.rgb), &codes, &DecodeParams::default())
                .unwrap_or_else(|e| panic!("seed {seed}: {e:?}"));
            let at = |x: f64, y: f64| {
                let h = &f.h;
                let w = h[6] * x + h[7] * y + h[8];
                [(h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w]
            };
            let p = at(f.x, f.y);
            assert!((p[0] - 80.0).hypot(p[1] - 80.0) < 0.5, "seed {seed}: center maps to {p:?}");
            let q = at(f.x + 1.0, f.y);
            let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
            assert!((dx - f.cell_px * f.angle.cos()).hypot(dy - f.cell_px * f.angle.sin()) < 0.2, "seed {seed}: +x step {dx} {dy}");
        }
    }

    #[test]
    fn tracked_decode_follows_motion_and_rejects_bad_priors() {
        let codes = CodeSet::builtin();
        let screen = Screen::new(ScreenParams::default());
        let p = DecodeParams::default();
        let mut follow = 0;
        for seed in 1..9 {
            let mut rng = Rng::new(seed);
            let angle = rng.f64() * std::f64::consts::TAU;
            let c = (rng.f64() * 100_000.0, rng.f64() * 100_000.0);
            let tone = synthetic_tone(seed);
            let cam_a = CameraModel { width: 176, height: 176, angle, ..Default::default() };
            let a = shoot(&codes, &screen, &tone, c, &PrintModel::default(), &cam_a, &mut rng);
            let fa = decode(&Image::darkness_from_rgb8(a.width, a.height, &a.rgb), &codes, &p).unwrap();
            // Next frame: moved 3–9 cells, turned a little.
            let step = (3.0 + 6.0 * rng.f64(), -3.0 - 6.0 * rng.f64());
            let cb = (c.0 + step.0, c.1 + step.1);
            let cam_b = CameraModel { angle: angle + 0.05, ..cam_a.clone() };
            let b = shoot(&codes, &screen, &tone, cb, &PrintModel::default(), &cam_b, &mut rng);
            let img_b = Image::darkness_from_rgb8(b.width, b.height, &b.rgb);
            if let Ok(fb) = decode_tracked(&img_b, &codes, &p, &fa.h, 12) {
                assert!((fb.x - b.x).hypot(fb.y - b.y) < 0.5, "seed {seed}: tracked {fb:?}, want {} {}", b.x, b.y);
                follow += 1;
            }
            // A prior 200 cells off must never produce an accepted answer.
            let off = mul3(&fa.h, &[1.0, 0.0, -200.0, 0.0, 1.0, 120.0, 0.0, 0.0, 1.0]);
            if let Ok(f) = decode_tracked(&img_b, &codes, &p, &off, 12) {
                panic!("seed {seed}: accepted {f:?} from a bad prior");
            }
        }
        assert!(follow >= 7, "tracked only {follow}/8");
    }

    #[test]
    fn pose_inverts_a_known_camera() {
        let (f, cx, cy) = (1500.0, 960.0, 540.0);
        let th = 30f64.to_radians();
        // Page +X along camera x; page +Y tilted so the bottom of the image is farther.
        let (r1, r2, t) = ([1.0, 0.0, 0.0], [0.0, th.cos(), th.sin()], [0.0, 0.0, 100.0]);
        let k = |v: [f64; 3]| [f * v[0] + cx * v[2], f * v[1] + cy * v[2], v[2]];
        let (a, b, c) = (k(r1), k(r2), k(t));
        let h = [a[0], b[0], c[0], a[1], b[1], c[1], a[2], b[2], c[2]].map(|v| v * 3.7); // arbitrary scale
        let p = pose_from_homography(&h, f, cx, cy).unwrap();
        assert!((p.tilt_deg - 30.0).abs() < 1e-6, "{p:?}");
        assert!((p.tilt_dir_deg - 90.0).abs() < 1e-6, "{p:?}");
        assert!((p.distance_mm - 100.0).abs() < 1e-6, "{p:?}");
        assert!((p.height_mm - 100.0 * th.cos()).abs() < 1e-6, "{p:?}");
    }

    #[test]
    fn decodes_yuv420_frames() {
        for seed in 1..6 {
            let s = frame(seed);
            let (w, h) = (s.width, s.height);
            // BT.601 full range, chroma averaged over 2×2 blocks, U plane
            // interleaved (pixel stride 2) as many Android devices deliver it.
            let mut yp = vec![0u8; w * h];
            let mut up = vec![0u8; (h / 2) * w];
            for r in 0..h {
                for c in 0..w {
                    let p = &s.rgb[(r * w + c) * 3..];
                    yp[r * w + c] = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).round() as u8;
                }
            }
            for r in 0..h / 2 {
                for c in 0..w / 2 {
                    let mut cb = 0.0;
                    for (dr, dc) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                        let k = (2 * r + dr) * w + 2 * c + dc;
                        cb += 128.0 + 0.564 * (s.rgb[k * 3 + 2] as f32 - yp[k] as f32);
                    }
                    up[r * w + 2 * c] = (cb / 4.0).round().clamp(0.0, 255.0) as u8;
                }
            }
            let img = Image::darkness_from_yuv420(w, h, &yp, w, &up, w, 2, 1.0);
            let f = decode(&img, &CodeSet::builtin(), &DecodeParams::default()).unwrap_or_else(|e| panic!("seed {seed}: {e:?}"));
            assert!((f.x - s.x).hypot(f.y - s.y) < 0.5, "seed {seed}: got {f:?}, want {} {}", s.x, s.y);
        }
    }

    #[test]
    fn fast_pair_agreement_matches_reference() {
        let codes = CodeSet::builtin();
        let (cols, rows) = (37, 29);
        let mut st = 12345u64;
        let d: Vec<f64> = (0..cols * rows)
            .map(|_| {
                st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                ((st >> 33) as f64 / (1u64 << 31) as f64) - 0.5
            })
            .collect();
        let m = codes.m;
        let (mut a, mut b) = (vec![0.0; m * m], vec![0.0; m * m]);
        for il in [1, 2, 4] {
            a.iter_mut().for_each(|x| *x = 0.0);
            b.iter_mut().for_each(|x| *x = 0.0);
            pair_agreement(&d, cols, rows, &codes.mh, m, il, &mut a);
            pair_agreement_ref(&d, cols, rows, &codes.mh, m, il, &mut b);
            for k in 0..m * m {
                assert!((a[k] - b[k]).abs() <= 1e-4 * (1.0 + b[k].abs()), "il {il} phase {k}: {} vs {}", a[k], b[k]);
            }
        }
    }
}
