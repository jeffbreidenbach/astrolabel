//! What the chart decoder (`chart`) shares: the camera image, decode
//! parameters, the fix and its pose, the lattice (cell grid ↔ image) and
//! the code alignment helpers.

use crate::codes::CodeSet;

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
        assert_eq!(rgb.len(), width * height * 3, "darkness_from_rgb8: {width}×{height} RGB needs {} bytes", width * height * 3);
        let data = rgb.as_chunks::<3>().0.iter().map(|p| 765.0 - (p[0] as f32 + p[1] as f32 + p[2] as f32)).collect();
        Image { width, height, data }
    }

    /// Darkness from an 8-bit luminance plane (e.g. Android's Y plane).
    pub fn darkness_from_luma8(width: usize, height: usize, stride: usize, y: &[u8]) -> Self {
        assert!(stride >= width, "darkness_from_luma8: stride {stride} < width {width}");
        assert!(height == 0 || y.len() >= (height - 1) * stride + width, "darkness_from_luma8: plane too short for {width}×{height}, stride {stride}");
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
        let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
        assert!(y_stride >= width, "darkness_from_yuv420: Y stride {y_stride} < width {width}");
        assert!(height == 0 || y.len() >= (height - 1) * y_stride + width, "darkness_from_yuv420: Y plane too short");
        assert!(width == 0 || height == 0 || u.len() > (ch - 1) * u_stride + (cw - 1) * u_pixel_stride, "darkness_from_yuv420: U plane too short");
        let mut data = Vec::with_capacity(width * height);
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
        area_resample(self.width, self.height, |x, y| self.data[y * self.width + x], w, h)
    }

    /// Darkness as [`Image::darkness_from_yuv420`] gives it, area-averaged to
    /// `w × h` as [`Image::downsample`] would, but computed at the smaller size:
    /// darkness is linear in Y and Cb, so each plane is averaged down on its
    /// own and the two are combined there. Cb is averaged from its own half
    /// resolution rather than interpolated up first, which smooths it a
    /// little more. Not smaller than the input: the exact path.
    #[allow(clippy::too_many_arguments)]
    pub fn darkness_from_yuv420_scaled(
        width: usize,
        height: usize,
        y: &[u8],
        y_stride: usize,
        u: &[u8],
        u_stride: usize,
        u_pixel_stride: usize,
        blue_weight: f32,
        w: usize,
        h: usize,
    ) -> Self {
        if w >= width && h >= height {
            return Image::darkness_from_yuv420(width, height, y, y_stride, u, u_stride, u_pixel_stride, blue_weight);
        }
        assert!(y_stride >= width, "darkness_from_yuv420_scaled: Y stride {y_stride} < width {width}");
        assert!(height == 0 || y.len() >= (height - 1) * y_stride + width, "darkness_from_yuv420_scaled: Y plane too short");
        let luma = area_resample(width, height, |c, r| 255.0 - y[r * y_stride + c] as f32, w, h);
        if blue_weight <= 0.0 {
            return luma;
        }
        let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
        assert!(u.len() > (ch - 1) * u_stride + (cw - 1) * u_pixel_stride, "darkness_from_yuv420_scaled: U plane too short");
        let cb = area_resample(cw, ch, |c, r| u[r * u_stride + c * u_pixel_stride] as f32 - 128.0, w, h);
        // (255 - Y) + b·(255 - B), B = Y + 1.772·Cb.
        let data = luma.data.iter().zip(&cb.data).map(|(&l, &c)| (1.0 + blue_weight) * l - blue_weight * 1.772 * c).collect();
        Image { width: w, height: h, data }
    }
}

/// Area-average resample of a `sw × sh` source, read through `get(x, y)`,
/// to `w × h` (any ratio ≥ 1): a horizontal pass, then a vertical one.
fn area_resample(sw: usize, sh: usize, get: impl Fn(usize, usize) -> f32, w: usize, h: usize) -> Image {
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
    let (tx, ty) = (taps(sw, w), taps(sh, h));
    let mut tmp = vec![0.0f32; w * sh];
    for y in 0..sh {
        for (o, (i0, ws)) in tx.iter().enumerate() {
            tmp[y * w + o] = ws.iter().enumerate().map(|(k, wt)| wt * get(i0 + k, y)).sum();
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

#[derive(Clone, Debug)]
pub struct DecodeParams {
    /// Largest FFT used for lattice detection (rounded down to a power of
    /// two, at least 64).
    pub fft_size: usize,
    /// Minimum confidence (z-score of the decision margin) to report a fix.
    pub min_confidence: f64,
    /// Minimum strength: each channel's best score in noise units. A wrong
    /// alignment is the best of ~10⁵ noise scores and rarely exceeds ~5.5.
    pub min_strength: f64,
}

impl Default for DecodeParams {
    fn default() -> Self {
        DecodeParams { fft_size: 256, min_confidence: 1.5, min_strength: 6.0 }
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
    /// Homography from global chart coordinates (cells, centers at integers)
    /// to image pixels, row-major: [x y w]ᵀ = H [X Y 1]ᵀ. Pixel (x, y) is
    /// centered at (x, y), as in [`crate::region`]; so the image center is
    /// ((width − 1)/2, (height − 1)/2). Carries rotation, scale and
    /// perspective; see [`pose_from_homography`] for the 3-D camera pose.
    /// A prior for [`crate::chart::decode_chart_tracked`] uses the same
    /// convention.
    pub h: [f64; 9],
    /// Every cell the alignment read: global address (in the same period as
    /// `x`, `y`) and soft h value, positive for hatch lines along x + y
    /// (h-bit 1). Cells that disagree with the position code carry a
    /// payload, if the chart has one (see [`crate::payload`]).
    pub soft: Vec<(i64, i64, f32)>,
    /// The chart has data cells (see [`crate::payload`]): only its address
    /// cells follow the position code, until its payload is known.
    pub data_cells: bool,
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
            let (di, dj) = (dx as i64, dy as i64);
            self.soft.iter_mut().for_each(|c| {
                c.0 -= di;
                c.1 -= dj;
            });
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
    let mut s = vec![0.0f32; m];
    // For one pair of lines (folded mod m into g), one residue class ρ of its
    // folded index (m is a multiple of il, so the class of t is t mod il) and
    // one kernel row k, the agreement at every phase a is the circular
    // correlation s[a] = Σ_{t ≡ ρ} g[t]·k[a+t], computed as m contiguous
    // multiply-adds over a so that the compiler vectorises it.
    let corr = |g: &[f32], k: &[f32], s: &mut [f32], rho: usize| match m {
        32 => corr_fixed::<32>(g, k, s, rho, il),
        16 => corr_fixed::<16>(g, k, s, rho, il),
        8 => corr_fixed::<8>(g, k, s, rho, il),
        _ => {
            s.iter_mut().for_each(|x| *x = 0.0);
            for t in (rho..m).step_by(il) {
                for (sv, &kv) in s.iter_mut().zip(&k[t..t + m]) {
                    *sv += g[t] * kv;
                }
            }
        }
    };
    for rr in 0..rows.saturating_sub(il) {
        g.iter_mut().for_each(|x| *x = 0.0);
        for cc in 0..cols {
            g[cc % m] += (d[rr * cols + cc] * d[(rr + il) * cols + cc]) as f32;
        }
        for rho in 0..il {
            for b in 0..m {
                corr(&g, &krow[((b + rr) % m) * 2 * m..], &mut s, rho);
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
            for a in 0..m {
                corr(&g, &kcol[((a + cc) % m) * 2 * m..], &mut s, rho);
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

/// s[a] = Σ_{t ≡ rho (mod step)} g[t]·k[a+t] for a fixed mask size, so the
/// loops unroll.
#[inline(always)]
fn corr_fixed<const M: usize>(g: &[f32], k: &[f32], s: &mut [f32], rho: usize, step: usize) {
    let g: &[f32; M] = g[..M].try_into().unwrap();
    let mut acc = [0.0f32; M];
    for t in (rho..M).step_by(step) {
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

#[cfg(test)]
mod tests {
    use super::*;

    // A YUV420 crop (strided, interleaved chroma as Android gives it) with a
    // fine pattern in Y and Cb made by `f`.
    fn yuv(side: usize, f: impl Fn(usize, usize) -> (u8, u8)) -> (Vec<u8>, Vec<u8>, usize, usize, usize) {
        let (ys, us, ups) = (side + 8, side + 4, 2);
        let mut y = vec![0u8; side * ys];
        let mut u = vec![0u8; (side / 2) * us];
        for r in 0..side {
            for c in 0..side {
                y[r * ys + c] = f(c, r).0;
            }
        }
        for r in 0..side / 2 {
            for c in 0..side / 2 {
                u[r * us + c * ups] = f(2 * c, 2 * r).1;
            }
        }
        (y, u, ys, us, ups)
    }

    #[test]
    fn scaled_darkness_matches_full_size_then_downsample() {
        let side = 440;
        let hatch = |c: usize, r: usize| ((c * 7 + r * 3) % 11) as u8 * 20;
        // Flat chroma: the fused path is the old path, to rounding.
        let (y, u, ys, us, ups) = yuv(side, |c, r| (hatch(c, r), 100));
        let old = Image::darkness_from_yuv420(side, side, &y, ys, &u, us, ups, 1.0).downsample(280, 280);
        let new = Image::darkness_from_yuv420_scaled(side, side, &y, ys, &u, us, ups, 1.0, 280, 280);
        let max = old.data.iter().zip(&new.data).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(max < 0.01, "flat chroma: max difference {max}");
        // Chroma varying cell by cell (yellow hatch): close, Cb a little smoother.
        let (y, u, ys, us, ups) = yuv(side, |c, r| (hatch(c, r), 128 + (hatch(c / 2 * 2, r / 2 * 2) / 4)));
        let old = Image::darkness_from_yuv420(side, side, &y, ys, &u, us, ups, 1.0).downsample(280, 280);
        let new = Image::darkness_from_yuv420_scaled(side, side, &y, ys, &u, us, ups, 1.0, 280, 280);
        let spread = old.data.iter().map(|v| v * v).sum::<f32>().sqrt();
        let diff = old.data.iter().zip(&new.data).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt();
        assert!(diff < 0.05 * spread, "varying chroma: difference {diff} of {spread}");
        // No shrinking: exactly the full-size path.
        let small = Image::darkness_from_yuv420_scaled(side, side, &y, ys, &u, us, ups, 1.0, side, side);
        assert_eq!(small.data, Image::darkness_from_yuv420(side, side, &y, ys, &u, us, ups, 1.0).data);
    }

    #[test]
    fn fast_pair_agreement_matches_reference() {
        let codes = CodeSet::chart();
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
