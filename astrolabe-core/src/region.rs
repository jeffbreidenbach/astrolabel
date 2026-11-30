//! Which part of an image a fix actually describes.
//!
//! A fix's homography is measured from a small window. Elsewhere in the image
//! it may not hold: the chart may end (a cut edge, a gap between pieces, the
//! table), a neighboring piece may sit at another place and angle, or the
//! homography may simply drift far from where it was measured. Every cell's
//! code is known, though, so the homography can be checked cell by cell: it
//! predicts where each dot is and which way it should be nudged.
//!
//! Cells are checked in blocks of `block × block`. A block passes when the
//! measured nudges correlate with the code's (after removing the block's mean
//! nudge, which blur and tone gradients bias). The region grows from the block
//! under the fix through passing neighbors. Away from the fix the homography
//! drifts (it was measured over a small window; lenses distort), so each block
//! carries its own small correction: a shift in chart cells, found by trying
//! shifts close to its region neighbors'. The corrections vary smoothly, so
//! the region can follow the chart far past where the bare homography holds,
//! and `Region::to_image` gives the corrected image position for painting.

use crate::codes::CodeSet;
use crate::encode::{dir_index, dir_sign};

#[derive(Clone, Debug)]
pub struct RegionParams {
    /// Block side, cells.
    pub block: i64,
    /// Minimum normalized correlation for a block to pass.
    pub threshold: f64,
    /// Hysteresis: a block reaching only this joins once at least two of its
    /// four neighbors are in the region (glare, moiré or blur weaken whole
    /// patches of a piece; a stray block of table rarely has two such neighbors).
    pub weak_threshold: f64,
    /// Ignore cells farther than this from the fix (cells, square).
    pub max_cells: f64,
    /// Fewest measurable cells for a block to be judged.
    pub min_cells: usize,
    /// On the region's edge, 2 × 2-cell parts of a block are kept only if
    /// their own correlation reaches this (so cut edges are followed closely).
    pub edge_threshold: f64,
    /// Near the region's edge, a cell is kept if the correlation over its
    /// 3 × 3 neighborhood reaches this.
    pub cell_threshold: f64,
    /// How far (cells) to look for the fix's own block around its predicted
    /// position: small for a decoded fix, larger for one predicted from motion.
    pub seed_search: f64,
    /// A line chart (see [`crate::lines`]): each cell is measured by the
    /// energies of its two line directions, checked against the h bit.
    pub lines: bool,
}

impl Default for RegionParams {
    fn default() -> Self {
        RegionParams {
            block: 4,
            threshold: 0.3,
            weak_threshold: 0.12,
            max_cells: 200.0,
            min_cells: 10,
            edge_threshold: 0.5,
            cell_threshold: 0.3,
            seed_search: 0.25,
            lines: false,
        }
    }
}

/// Blocks of cells, the first at block (bx0, by0); `inside` marks the region.
#[derive(Clone, Debug)]
pub struct Region {
    pub block: i64,
    pub bx0: i64,
    pub by0: i64,
    pub cols: usize,
    pub rows: usize,
    pub inside: Vec<bool>,
    /// Block correlation (NaN where too few cells were measurable).
    pub score: Vec<f32>,
    /// Cell-level mask, (cols·block) × (rows·block), row-major from cell
    /// (bx0·block, by0·block): inner blocks whole, edge blocks refined.
    pub cells: Vec<bool>,
    /// Per block: correction (chart cells) applied before the homography.
    /// Blocks outside the region take their nearest region block's.
    pub offset: Vec<(f32, f32)>,
}

impl Region {
    fn index(&self, bx: i64, by: i64) -> Option<usize> {
        let (c, r) = (bx - self.bx0, by - self.by0);
        (c >= 0 && r >= 0 && (c as usize) < self.cols && (r as usize) < self.rows).then(|| r as usize * self.cols + c as usize)
    }

    /// Correlation of the block holding chart cell (i, j) (NaN if unmeasured
    /// or outside the grid).
    pub fn block_score(&self, i: i64, j: i64) -> f32 {
        self.index(i.div_euclid(self.block), j.div_euclid(self.block)).map_or(f32::NAN, |k| self.score[k])
    }

    /// The cell mask grown by `r` cells (a square neighborhood).
    pub fn dilated_cells(&self, r: i64) -> Vec<bool> {
        let cw = self.cols as i64 * self.block;
        let ch = self.rows as i64 * self.block;
        // Separable: rows, then columns.
        let mut tmp = vec![false; self.cells.len()];
        for y in 0..ch {
            for x in 0..cw {
                if self.cells[(y * cw + x) as usize] {
                    for dx in (x - r).max(0)..=(x + r).min(cw - 1) {
                        tmp[(y * cw + dx) as usize] = true;
                    }
                }
            }
        }
        let mut out = vec![false; self.cells.len()];
        for y in 0..ch {
            for x in 0..cw {
                if tmp[(y * cw + x) as usize] {
                    for dy in (y - r).max(0)..=(y + r).min(ch - 1) {
                        out[(dy * cw + x) as usize] = true;
                    }
                }
            }
        }
        out
    }

    /// Whether chart cell (i, j) is set in `mask` (laid out like `cells`).
    pub fn mask_contains(&self, mask: &[bool], i: i64, j: i64) -> bool {
        let (c, r) = (i - self.bx0 * self.block, j - self.by0 * self.block);
        let cw = self.cols as i64 * self.block;
        c >= 0 && r >= 0 && c < cw && r < self.rows as i64 * self.block && mask[(r * cw + c) as usize]
    }

    /// Whether chart cell (i, j) is in the region.
    pub fn contains(&self, i: i64, j: i64) -> bool {
        let (c, r) = (i - self.bx0 * self.block, j - self.by0 * self.block);
        let cw = self.cols as i64 * self.block;
        c >= 0 && r >= 0 && c < cw && r < self.rows as i64 * self.block && self.cells[(r * cw + c) as usize]
    }

    /// Bounding box of the region in cells (x0, y0, x1, y1, inclusive), if any.
    pub fn cell_bounds(&self) -> Option<(i64, i64, i64, i64)> {
        let mut b: Option<(i64, i64, i64, i64)> = None;
        for r in 0..self.rows {
            for c in 0..self.cols {
                if self.inside[r * self.cols + c] {
                    let (x0, y0) = ((self.bx0 + c as i64) * self.block, (self.by0 + r as i64) * self.block);
                    let (x1, y1) = (x0 + self.block - 1, y0 + self.block - 1);
                    b = Some(match b {
                        None => (x0, y0, x1, y1),
                        Some(o) => (o.0.min(x0), o.1.min(y0), o.2.max(x1), o.3.max(y1)),
                    });
                }
            }
        }
        b
    }

    /// Correction at chart point (x, y): bilinear between block centers.
    pub fn offset_at(&self, x: f64, y: f64) -> (f64, f64) {
        let b = self.block as f64;
        let gx = (x + 0.5) / b - 0.5 - self.bx0 as f64;
        let gy = (y + 0.5) / b - 0.5 - self.by0 as f64;
        let (c0, r0) = (gx.floor(), gy.floor());
        let (ax, ay) = (gx - c0, gy - r0);
        let at = |c: f64, r: f64| {
            let c = (c as i64).clamp(0, self.cols as i64 - 1) as usize;
            let r = (r as i64).clamp(0, self.rows as i64 - 1) as usize;
            let o = self.offset[r * self.cols + c];
            (o.0 as f64, o.1 as f64)
        };
        let (a, bb, c, d) = (at(c0, r0), at(c0 + 1.0, r0), at(c0, r0 + 1.0), at(c0 + 1.0, r0 + 1.0));
        (
            (1.0 - ay) * ((1.0 - ax) * a.0 + ax * bb.0) + ay * ((1.0 - ax) * c.0 + ax * d.0),
            (1.0 - ay) * ((1.0 - ax) * a.1 + ax * bb.1) + ay * ((1.0 - ax) * c.1 + ax * d.1),
        )
    }

    /// Image position of chart point (x, y): the homography `h` after the
    /// region's correction.
    pub fn to_image(&self, h: &[f64; 9], x: f64, y: f64) -> Option<(f64, f64)> {
        let (du, dv) = self.offset_at(x, y);
        apply(h, x + du, y + dv)
    }

    pub fn count(&self) -> usize {
        self.inside.iter().filter(|&&v| v).count()
    }
}

fn apply(h: &[f64; 9], x: f64, y: f64) -> Option<(f64, f64)> {
    let w = h[6] * x + h[7] * y + h[8];
    (w > 0.0).then(|| ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w))
}

pub fn invert(m: &[f64; 9]) -> Option<[f64; 9]> {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let (ca, cb, cc) = (e * i - f * h, -(d * i - f * g), d * h - e * g);
    let det = a * ca + b * cb + c * cc;
    if det.abs() < 1e-12 {
        return None;
    }
    Some([
        ca / det,
        -(b * i - c * h) / det,
        (b * f - c * e) / det,
        cb / det,
        (a * i - c * g) / det,
        -(a * f - c * d) / det,
        cc / det,
        -(a * h - b * g) / det,
        (a * e - b * d) / det,
    ])
}

/// Finds the region of a `width × height` image where the homography `h`
/// (chart cells → image pixels) of a fix at chart (fx, fy) holds.
/// `rgb(x, y)` samples the image's red, green and blue (0–255) at pixel (x, y).
#[allow(clippy::too_many_arguments)] // the image, the fix and the parameters
pub fn verified_region(
    width: usize,
    height: usize,
    rgb: impl Fn(f64, f64) -> [f64; 3],
    h: &[f64; 9],
    codes: &CodeSet,
    fx: f64,
    fy: f64,
    p: &RegionParams,
) -> Region {
    let (w, ht) = (width as f64, height as f64);
    // Chart extent of the image: its corners traced back, clipped to max_cells.
    let (mut x0, mut y0, mut x1, mut y1) = (fx - p.max_cells, fy - p.max_cells, fx + p.max_cells, fy + p.max_cells);
    if let Some(inv) = invert(h) {
        let c: Vec<_> = [(0.0, 0.0), (w, 0.0), (w, ht), (0.0, ht)].iter().map(|&(a, b)| apply(&inv, a, b)).collect();
        if c.iter().all(|v| v.is_some()) {
            let c: Vec<(f64, f64)> = c.into_iter().flatten().collect();
            x0 = x0.max(c.iter().map(|v| v.0).fold(f64::INFINITY, f64::min));
            y0 = y0.max(c.iter().map(|v| v.1).fold(f64::INFINITY, f64::min));
            x1 = x1.min(c.iter().map(|v| v.0).fold(f64::NEG_INFINITY, f64::max));
            y1 = y1.min(c.iter().map(|v| v.1).fold(f64::NEG_INFINITY, f64::max));
        }
    }
    let bs = p.block;
    let bx0 = (x0.floor() as i64).div_euclid(bs);
    let by0 = (y0.floor() as i64).div_euclid(bs);
    let bx1 = (x1.ceil() as i64).div_euclid(bs);
    let by1 = (y1.ceil() as i64).div_euclid(bs);
    let cols = (bx1 - bx0 + 1).max(1) as usize;
    let rows = (by1 - by0 + 1).max(1) as usize;
    let mut score = vec![f32::NAN; cols * rows];
    let cw = cols * bs as usize;
    let ncell = cw * rows * bs as usize;
    let (ci0, cj0) = (bx0 * bs, by0 * bs);

    // A cell's dot nudge along its axes, from 4 × 4 samples, for cell (i, j)
    // seen through the homography after shift (du, dv) cells; None where the
    // cell is not fully inside the image. The filter matches the dot (a
    // derivative of a Gaussian about the cell center), measured per color
    // channel, each weighted by how much the cell varies in it: the dots
    // show in the channels their toners absorb (on bright yellow, only
    // blue), and a dark channel is mostly noise (red on a blue picture).
    const S: usize = 4;
    const SIGMA: f64 = 0.15;
    let offs: [f64; S] = std::array::from_fn(|k| (k as f64 + 0.5) / S as f64 - 0.5);
    let wts: [[f64; S]; S] = std::array::from_fn(|v| std::array::from_fn(|u| (-(offs[u] * offs[u] + offs[v] * offs[v]) / (2.0 * SIGMA * SIGMA)).exp()));
    // Also returns the cell's contrast: the spread of its samples relative to
    // their mean, channels weighted alike. Every chart cell has its dark
    // spot; flat table has only noise.
    let measure = |i: i64, j: i64, du: f64, dv: f64| -> Option<(f64, f64, f64)> {
        let (fi, fj) = (i as f64 + du, j as f64 + dv);
        let (cc, ex, ey) = (apply(h, fi, fj)?, apply(h, fi + 0.5, fj)?, apply(h, fi, fj + 0.5)?);
        let (ax, ay) = (2.0 * (ex.0 - cc.0), 2.0 * (ex.1 - cc.1));
        let (bx, by) = (2.0 * (ey.0 - cc.0), 2.0 * (ey.1 - cc.1));
        let reach = (ax.abs() + bx.abs()).max(ay.abs() + by.abs()) * 0.5 + 1.0;
        if cc.0 < reach || cc.1 < reach || cc.0 > w - 1.0 - reach || cc.1 > ht - 1.0 - reach {
            return None;
        }
        let (mut sx, mut sy, mut mean, mut sq) = ([0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3]);
        for (vi, &v) in offs.iter().enumerate() {
            for (ui, &u) in offs.iter().enumerate() {
                let c = rgb(cc.0 + u * ax + v * bx, cc.1 + u * ay + v * by);
                let g = wts[vi][ui];
                for k in 0..3 {
                    // Darkness = −brightness.
                    sx[k] -= c[k] * u * g;
                    sy[k] -= c[k] * v * g;
                    mean[k] += c[k];
                    sq[k] += c[k] * c[k];
                }
            }
        }
        let n = (S * S) as f64;
        let vk: [f64; 3] = std::array::from_fn(|k| (sq[k] / n - (mean[k] / n).powi(2)).max(0.0));
        let wk = vk.map(|v| v + 1.0);
        let wsum = wk.iter().sum::<f64>().max(1e-9);
        let comb = |s: [f64; 3]| (0..3).map(|k| s[k] * wk[k]).sum::<f64>() / wsum;
        let var = comb(vk);
        let lvl = comb(mean.map(|m| m / n)).max(1.0);
        Some((comb(sx), comb(sy), var.sqrt() / lvl))
    };
    // Line charts: 8 × 8 samples 2 px apart across the cell's 16 px, and
    // each line direction's energy over them (sums of a whole number of
    // periods, so flat tone adds nothing). The measure is their normalized
    // difference, +1 for lines along x + y (h-bit 1), along the first axis.
    const SL: usize = 8;
    // Line energy (amplitude of the line frequency relative to the mean
    // level) below which a cell is not chart. Simulated at the app's scale
    // (9.4 px per cell, blurred, noisy): blank paper 0.002-0.003, the
    // lightest chart (floor lines) at least 0.028.
    const MIN_LINE_ENERGY: f64 = 0.008;
    let loffs: [f64; SL] = std::array::from_fn(|k| (k as f64 + 0.5) / SL as f64 - 0.5);
    let lphase: [[f64; 2]; SL] = std::array::from_fn(|k| {
        let a = std::f64::consts::TAU * 2.0 * k as f64 / 8.0;
        [a.cos(), a.sin()]
    });
    let measure_lines = |i: i64, j: i64, du: f64, dv: f64| -> Option<(f64, f64, f64)> {
        let (fi, fj) = (i as f64 + du, j as f64 + dv);
        let (cc, ex, ey) = (apply(h, fi, fj)?, apply(h, fi + 0.5, fj)?, apply(h, fi, fj + 0.5)?);
        let (ax, ay) = (2.0 * (ex.0 - cc.0), 2.0 * (ex.1 - cc.1));
        let (bx, by) = (2.0 * (ey.0 - cc.0), 2.0 * (ey.1 - cc.1));
        let reach = (ax.abs() + bx.abs()).max(ay.abs() + by.abs()) * 0.5 + 1.0;
        if cc.0 < reach || cc.1 < reach || cc.0 > w - 1.0 - reach || cc.1 > ht - 1.0 - reach {
            return None;
        }
        // z[k][dir] = Σ darkness · e^{−2πi u}, u = (x ± y)/8 over sample px (2u, 2v).
        let (mut z, mut mean, mut sq) = ([[[0.0f64; 2]; 2]; 3], [0.0; 3], [0.0; 3]);
        for (vi, &v) in loffs.iter().enumerate() {
            for (ui, &u) in loffs.iter().enumerate() {
                let c = rgb(cc.0 + u * ax + v * bx, cc.1 + u * ay + v * by);
                // Samples 2 px apart: a quarter period of u per step.
                let p1 = lphase[(ui + vi) % SL];
                let p2 = lphase[(ui + SL - vi) % SL];
                for k in 0..3 {
                    let d = -c[k];
                    z[k][0][0] += d * p1[0];
                    z[k][0][1] -= d * p1[1];
                    z[k][1][0] += d * p2[0];
                    z[k][1][1] -= d * p2[1];
                    mean[k] += c[k];
                    sq[k] += c[k] * c[k];
                }
            }
        }
        let n = (SL * SL) as f64;
        let vk: [f64; 3] = std::array::from_fn(|k| (sq[k] / n - (mean[k] / n).powi(2)).max(0.0));
        let wk = vk.map(|v| v + 1.0);
        let wsum = wk.iter().sum::<f64>().max(1e-9);
        let comb = |s: [f64; 3]| (0..3).map(|k| s[k] * wk[k]).sum::<f64>() / wsum;
        let e = |dir: usize| comb(std::array::from_fn(|k| z[k][dir][0].powi(2) + z[k][dir][1].powi(2)));
        let (e1, e2) = (e(0), e(1));
        let var = comb(vk);
        let lvl = comb(mean.map(|m| m / n)).max(1.0);
        // Too little line energy to be chart: blank paper or table, where the
        // direction measure is pure noise (and would agree with the code half
        // the time, enough to grow a region by chance).
        if (e1 + e2).sqrt() / lvl / n < MIN_LINE_ENERGY {
            return None;
        }
        Some(((e1 - e2) / (e1 + e2 + 1e-9), 0.0, var.sqrt() / lvl))
    };
    let measure = |i: i64, j: i64, du: f64, dv: f64| if p.lines { measure_lines(i, j, du, dv) } else { measure(i, j, du, dv) };
    // The code's nudge direction per cell, computed on first use.
    let signs: Vec<std::cell::Cell<(f32, f32)>> = vec![std::cell::Cell::new((f32::NAN, 0.0)); ncell];
    let sign = |i: i64, j: i64| -> (f64, f64) {
        let k = (j - cj0) as usize * cw + (i - ci0) as usize;
        let v = signs[k].get();
        if !v.0.is_nan() {
            return (v.0 as f64, v.1 as f64);
        }
        let (hb, vb) = codes.cell_bits(i, j);
        let d = if p.lines { (if hb == 1 { 1.0 } else { -1.0 }, 0.0) } else { dir_sign(dir_index(hb, vb)) };
        signs[k].set((d.0 as f32, d.1 as f32));
        d
    };
    // A block's correlation at shift (du, dv), after removing its mean nudge.
    let block_score = |c: usize, r: usize, du: f64, dv: f64| -> Option<f64> {
        let mut v = [(0.0, 0.0, (0.0, 0.0)); 64];
        let mut len = 0;
        for dj in 0..bs {
            for di in 0..bs {
                let (i, j) = ((bx0 + c as i64) * bs + di, (by0 + r as i64) * bs + dj);
                if let Some((a, b, _)) = measure(i, j, du, dv) {
                    if len < v.len() {
                        v[len] = (a, b, sign(i, j));
                        len += 1;
                    }
                }
            }
        }
        if len < p.min_cells {
            return None;
        }
        let v = &v[..len];
        let n = len as f64;
        let (ma, mb) = (v.iter().map(|t| t.0).sum::<f64>() / n, v.iter().map(|t| t.1).sum::<f64>() / n);
        let (mut num, mut den) = (0.0, 0.0);
        for &(a, b, s) in v {
            let (a, b) = (a - ma, b - mb);
            num += a * s.0 + b * s.1;
            den += a.abs() + b.abs();
        }
        Some(if den > 0.0 { num / den } else { 0.0 })
    };
    // Best shift around (du, dv): on a 3 × 3 grid of `step`, or (`cross`)
    // just the center and its four neighbors.
    let search = |c: usize, r: usize, du: f64, dv: f64, step: f64, cross: bool| -> (f64, (f64, f64)) {
        let mut best = (f64::NEG_INFINITY, (du, dv));
        for a in -1i32..=1 {
            for b in -1i32..=1 {
                if cross && a != 0 && b != 0 {
                    continue;
                }
                let (u, v) = (du + a as f64 * step, dv + b as f64 * step);
                if let Some(s) = block_score(c, r, u, v) {
                    if s > best.0 {
                        best = (s, (u, v));
                    }
                }
            }
        }
        best
    };

    let mut region = Region {
        block: bs,
        bx0,
        by0,
        cols,
        rows,
        inside: vec![false; cols * rows],
        score: vec![],
        cells: vec![false; ncell],
        offset: vec![(0.0, 0.0); cols * rows],
    };
    let start = (fx.round() as i64).div_euclid(bs);
    let start_y = (fy.round() as i64).div_euclid(bs);
    let mut done = vec![false; cols * rows];
    if let Some(k0) = region.index(start, start_y) {
        let (c0, r0) = (k0 % cols, k0 / cols);
        // The fix's own block: a coarse look around zero shift, then finer.
        let mut s1 = f64::NEG_INFINITY;
        let mut o1 = (0.0, 0.0);
        let n = (p.seed_search / 0.25).round().max(1.0) as i32;
        for a in -n..=n {
            for b in -n..=n {
                let (u, v) = (a as f64 * 0.25, b as f64 * 0.25);
                if let Some(s) = block_score(c0, r0, u, v) {
                    if s > s1 {
                        s1 = s;
                        o1 = (u, v);
                    }
                }
            }
        }
        let (s2, o2) = search(c0, r0, o1.0, o1.1, 0.08, false);
        let (s0, o0) = if s2 >= s1 { (s2, o2) } else { (s1, o1) };
        done[k0] = true;
        if s0.is_finite() {
            score[k0] = s0 as f32;
            region.offset[k0] = (o0.0 as f32, o0.1 as f32);
        }
        if s0 >= p.threshold {
            region.inside[k0] = true;
            // Best-first growth: the most certain blocks extend the region first,
            // so each new block's shift is predicted from good neighbors.
            let mut heap = std::collections::BinaryHeap::new();
            heap.push(((s0 * 1e6) as i64, k0));
            while let Some((_, k)) = heap.pop() {
                let (r, c) = ((k / cols) as i64, (k % cols) as i64);
                for (dr, dc) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let (rr, cc) = (r + dr, c + dc);
                    if rr < 0 || cc < 0 || rr >= rows as i64 || cc >= cols as i64 {
                        continue;
                    }
                    let kk = rr as usize * cols + cc as usize;
                    if done[kk] {
                        continue;
                    }
                    done[kk] = true;
                    // Predicted shift: the mean of its region neighbors'.
                    let (mut su, mut sv, mut n) = (0.0, 0.0, 0.0);
                    for (er, ec) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                        let (r2, c2) = (rr + er, cc + ec);
                        if r2 >= 0 && c2 >= 0 && r2 < rows as i64 && c2 < cols as i64 && region.inside[r2 as usize * cols + c2 as usize] {
                            let o = region.offset[r2 as usize * cols + c2 as usize];
                            su += o.0 as f64;
                            sv += o.1 as f64;
                            n += 1.0;
                        }
                    }
                    let (s, o) = search(cc as usize, rr as usize, su / n, sv / n, 0.06, true);
                    if !s.is_finite() {
                        continue;
                    }
                    score[kk] = s as f32;
                    region.offset[kk] = (o.0 as f32, o.1 as f32);
                    if s >= p.threshold {
                        region.inside[kk] = true;
                        heap.push(((s * 1e6) as i64, kk));
                    }
                }
                // Weak blocks around this one that now have two region neighbors join.
                for (dr, dc) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let (rr, cc) = (r + dr, c + dc);
                    if rr < 0 || cc < 0 || rr >= rows as i64 || cc >= cols as i64 {
                        continue;
                    }
                    let kk = rr as usize * cols + cc as usize;
                    if region.inside[kk] || !done[kk] || (score[kk] as f64) < p.weak_threshold || score[kk].is_nan() {
                        continue;
                    }
                    let n = [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)]
                        .iter()
                        .filter(|&&(er, ec)| {
                            let (r2, c2) = (rr + er, cc + ec);
                            r2 >= 0 && c2 >= 0 && r2 < rows as i64 && c2 < cols as i64 && region.inside[r2 as usize * cols + c2 as usize]
                        })
                        .count();
                    if n >= 2 {
                        region.inside[kk] = true;
                        heap.push(((score[kk] as f64 * 1e6) as i64, kk));
                    }
                }
            }
        }
    }
    region.score = score;
    // Blocks whose own dots agreed (before gaps and notches are filled):
    // only these may be painted whole; filled blocks are judged cell by cell,
    // so a filled-in corner of table is not painted over a neighbor's chart.
    let earned = region.inside.clone();
    if region.count() > 0 {
        // A piece of chart has no holes: blocks the outside cannot reach
        // (through blocks not in the region) are enclosed gaps, so they join.
        let mut outside = vec![false; cols * rows];
        let mut stack: Vec<usize> = (0..cols * rows)
            .filter(|&k| {
                let (r, c) = (k / cols, k % cols);
                (r == 0 || c == 0 || r == rows - 1 || c == cols - 1) && !region.inside[k]
            })
            .collect();
        for &k in &stack {
            outside[k] = true;
        }
        while let Some(k) = stack.pop() {
            let (r, c) = ((k / cols) as i64, (k % cols) as i64);
            for (dr, dc) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let (rr, cc) = (r + dr, c + dc);
                if rr < 0 || cc < 0 || rr >= rows as i64 || cc >= cols as i64 {
                    continue;
                }
                let kk = rr as usize * cols + cc as usize;
                if !region.inside[kk] && !outside[kk] {
                    outside[kk] = true;
                    stack.push(kk);
                }
            }
        }
        for k in 0..cols * rows {
            if !outside[k] {
                region.inside[k] = true;
            }
        }
        // Close small notches: a block with at least 3 of 4 neighbors inside joins.
        for _ in 0..2 {
            let mut add = Vec::new();
            for r in 0..rows as i64 {
                for c in 0..cols as i64 {
                    let k = r as usize * cols + c as usize;
                    if region.inside[k] {
                        continue;
                    }
                    let n = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                        .iter()
                        .filter(|&&(dr, dc)| {
                            let (rr, cc) = (r + dr, c + dc);
                            rr >= 0 && cc >= 0 && rr < rows as i64 && cc < cols as i64 && region.inside[rr as usize * cols + cc as usize]
                        })
                        .count();
                    if n >= 3 {
                        add.push(k);
                    }
                }
            }
            for k in add {
                region.inside[k] = true;
            }
        }
    }
    // Blocks outside the region take the shift of the nearest region block.
    {
        let mut set: Vec<bool> = region.inside.clone();
        let mut frontier: Vec<usize> = (0..cols * rows).filter(|&k| set[k]).collect();
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for &k in &frontier {
                let (r, c) = ((k / cols) as i64, (k % cols) as i64);
                for (dr, dc) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let (rr, cc) = (r + dr, c + dc);
                    if rr < 0 || cc < 0 || rr >= rows as i64 || cc >= cols as i64 {
                        continue;
                    }
                    let kk = rr as usize * cols + cc as usize;
                    if !set[kk] {
                        set[kk] = true;
                        region.offset[kk] = region.offset[k];
                        next.push(kk);
                    }
                }
            }
            frontier = next;
        }
    }
    // Per-cell moments through the corrected homography, for the region and
    // the blocks around it (the cell mask below needs no others).
    let mut mx = vec![f64::NAN; ncell];
    let mut my = vec![0.0; ncell];
    let mut sg = vec![(0.0, 0.0); ncell];
    let mut ct = vec![0.0; ncell];
    {
        let b = bs as usize;
        for r in 0..rows {
            for c in 0..cols {
                let near = (-1i64..=1).any(|dr| {
                    (-1i64..=1).any(|dc| {
                        let (rr, cc) = (r as i64 + dr, c as i64 + dc);
                        rr >= 0 && cc >= 0 && rr < rows as i64 && cc < cols as i64 && region.inside[rr as usize * cols + cc as usize]
                    })
                });
                if !near {
                    continue;
                }
                for dr in 0..b {
                    for dc in 0..b {
                        let (i, j) = (ci0 + (c * b + dc) as i64, cj0 + (r * b + dr) as i64);
                        let (du, dv) = region.offset_at(i as f64, j as f64);
                        if let Some((a, bb, con)) = measure(i, j, du, dv) {
                            let k = (r * b + dr) * cw + c * b + dc;
                            mx[k] = a;
                            my[k] = bb;
                            ct[k] = con;
                            sg[k] = sign(i, j);
                        }
                    }
                }
            }
        }
    }
    let corr = |ks: &mut dyn Iterator<Item = usize>, ma: f64, mb: f64| -> (f64, usize) {
        let (mut num, mut den, mut n) = (0.0, 0.0, 0);
        for k in ks {
            if mx[k].is_nan() {
                continue;
            }
            let (a, b) = (mx[k] - ma, my[k] - mb);
            num += a * sg[k].0 + b * sg[k].1;
            den += a.abs() + b.abs();
            n += 1;
        }
        (if den > 0.0 { num / den } else { 0.0 }, n)
    };
    // Cell mask. Blocks wholly surrounded by region blocks count whole; near
    // the region's edge (within one block, either side) each cell is judged by
    // its own 3 × 3 neighborhood, so a cut edge is followed to the cell rather
    // than losing every block the cut passes through.
    let (crow, ccol) = (rows * bs as usize, cw);
    let b = bs as usize;
    let block_of = |r: usize, c: usize| (r / b) * cols + c / b;
    let mut near = vec![false; cols * rows];
    let mut interior = vec![false; cols * rows];
    for br in 0..rows as i64 {
        for bc in 0..cols as i64 {
            let at = |r: i64, c: i64| r >= 0 && c >= 0 && r < rows as i64 && c < cols as i64 && region.inside[r as usize * cols + c as usize];
            let k = br as usize * cols + bc as usize;
            let nb = (-1..=1).flat_map(|dr| (-1..=1).map(move |dc| (dr, dc)));
            near[k] = nb.clone().any(|(dr, dc)| at(br + dr, bc + dc));
            interior[k] = earned[k] && nb.clone().all(|(dr, dc)| at(br + dr, bc + dc));
        }
    }
    // Mean nudge over the region (blur and perspective bias), for the cells.
    let (mut sa, mut sb, mut n) = (0.0, 0.0, 0usize);
    for r in 0..crow {
        for c in 0..ccol {
            let k = r * ccol + c;
            if region.inside[block_of(r, c)] && !mx[k].is_nan() {
                sa += mx[k];
                sb += my[k];
                n += 1;
            }
        }
    }
    if n == 0 {
        return region;
    }
    let (ma, mb) = (sa / n as f64, sb / n as f64);
    // Typical dot contrast on the piece: the median nudge size in the region.
    let amp = |k: usize| (mx[k] - ma).abs() + (my[k] - mb).abs();
    let mut amps: Vec<f64> = (0..crow * ccol).filter(|&k| region.inside[block_of(k / ccol, k % ccol)] && !mx[k].is_nan()).map(amp).collect();
    let mid = amps.len() / 2;
    let typical = *amps.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1;
    // Flatness is judged on contrast, not on the nudge: flat table has no
    // nudge at all, but less the region's mean nudge (blur and picture
    // gradient) it can look nearly as strong as the dots.
    let contrast = |k: usize| ct[k];
    // Below this share of the typical contrast a cell is flat. On the test
    // scene, table cells reach 0.32 of it (noise) and chart cells never fall
    // below 0.74.
    const FLAT: f64 = 0.45;
    // An enclosed gap of low contrast still joins the region if its dots
    // agree with the code: over at least GAP_MIN_CELLS cells, by GAP_AGREE
    // and by GAP_SIGMAS times what chance gives.
    const GAP_MIN_CELLS: usize = 9;
    const GAP_AGREE: f64 = 0.4;
    const GAP_SIGMAS: f64 = 4.0;
    let mut cts: Vec<f64> = (0..crow * ccol).filter(|&k| region.inside[block_of(k / ccol, k % ccol)] && !mx[k].is_nan()).map(contrast).collect();
    let typical_contrast = *cts.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1;
    // The same, locally: over region cells within LOCAL_BLOCKS blocks. A light
    // part of a picture (sky of small floor dots beside a dark moon) has much
    // less contrast than the frame's typical, yet it is chart, not table;
    // table beside a cut is judged against the chart beside it.
    const LOCAL_BLOCKS: i64 = 2;
    // Per region block the median of its cells, then per block the median of
    // those within reach.
    let mut bmed = vec![None; cols * rows];
    {
        let (mut av, mut cv) = (Vec::with_capacity(b * b), Vec::with_capacity(b * b));
        for (bk, m) in bmed.iter_mut().enumerate() {
            if !region.inside[bk] {
                continue;
            }
            av.clear();
            cv.clear();
            for t in 0..b * b {
                let k = ((bk / cols) * b + t / b) * ccol + (bk % cols) * b + t % b;
                if !mx[k].is_nan() {
                    av.push(amp(k));
                    cv.push(contrast(k));
                }
            }
            if av.len() >= b * b / 2 {
                let h = av.len() / 2;
                *m = Some((*av.select_nth_unstable_by(h, |x, y| x.total_cmp(y)).1, *cv.select_nth_unstable_by(h, |x, y| x.total_cmp(y)).1));
            }
        }
    }
    let (mut local_amp, mut local_ct) = (vec![typical; cols * rows], vec![typical_contrast; cols * rows]);
    {
        let (mut av, mut cv) = (Vec::new(), Vec::new());
        for br in 0..rows as i64 {
            for bc in 0..cols as i64 {
                av.clear();
                cv.clear();
                for r2 in (br - LOCAL_BLOCKS).max(0)..=(br + LOCAL_BLOCKS).min(rows as i64 - 1) {
                    for c2 in (bc - LOCAL_BLOCKS).max(0)..=(bc + LOCAL_BLOCKS).min(cols as i64 - 1) {
                        if let Some((x, y)) = bmed[r2 as usize * cols + c2 as usize] {
                            av.push(x);
                            cv.push(y);
                        }
                    }
                }
                if av.len() >= 2 {
                    let h = av.len() / 2;
                    let k = br as usize * cols + bc as usize;
                    local_amp[k] = *av.select_nth_unstable_by(h, |x, y| x.total_cmp(y)).1;
                    local_ct[k] = *cv.select_nth_unstable_by(h, |x, y| x.total_cmp(y)).1;
                }
            }
        }
    }
    let typ = |k: usize| local_amp[block_of(k / ccol, k % ccol)];
    let typc = |k: usize| local_ct[block_of(k / ccol, k % ccol)];
    // A block painted whole must also have the dots' contrast: in a socket
    // (piece on three sides) a block of table can reach the weak threshold
    // by chance, but it stays as flat as the table beyond the cut.
    for (bk, whole) in interior.iter_mut().enumerate() {
        if !*whole {
            continue;
        }
        let (br, bc) = (bk / cols * b, bk % cols * b);
        let mut a: Vec<f64> = (0..b * b).map(|t| (br + t / b) * ccol + bc + t % b).filter(|&k| !mx[k].is_nan()).map(contrast).collect();
        if a.len() >= b * b / 2 {
            let mid = a.len() / 2;
            *whole = *a.select_nth_unstable_by(mid, |x, y| x.total_cmp(y)).1 >= 0.7 * local_ct[bk];
        }
    }
    let mut on = vec![false; crow * ccol];
    for r in 0..crow {
        for c in 0..ccol {
            let bk = block_of(r, c);
            if interior[bk] {
                // Whole, but for flat cells: a cut can pass through a block
                // whose neighbors are all in the region (a socket's rim).
                let k = r * ccol + c;
                on[k] = mx[k].is_nan() || contrast(k) >= FLAT * typc(k);
                continue;
            }
            if !near[bk] {
                continue;
            }
            let mut ks = (r.saturating_sub(1)..(r + 2).min(crow)).flat_map(|rr| (c.saturating_sub(1)..(c + 2).min(ccol)).map(move |cc| rr * ccol + cc));
            let ks: Vec<usize> = ks.by_ref().filter(|&k| !mx[k].is_nan()).collect();
            let (s, m) = corr(&mut ks.iter().copied(), ma, mb);
            // Felt or table next to the piece has little contrast: it would
            // borrow agreement from the chart cells beside it.
            let a = ks.iter().map(|&k| amp(k)).sum::<f64>() / ks.len().max(1) as f64;
            // The cell's own dot must have contrast and lean the code's way:
            // table beside a cut agrees only by chance, half the time, so
            // borrowed agreement cannot carry it (the smoothing below fills
            // the odd chart cell this drops).
            let kc = r * ccol + c;
            let own = !mx[kc].is_nan()
                && amp(kc) >= 0.3 * typ(kc)
                && contrast(kc) >= FLAT * typc(kc)
                && (mx[kc] - ma) * sg[kc].0 + (my[kc] - mb) * sg[kc].1 > 0.0;
            on[r * ccol + c] = m >= 5 && s >= p.cell_threshold && a >= 0.5 * typ(kc) && own;
        }
    }
    // Smooth: majority of the 3 × 3 neighborhood, twice.
    for _ in 0..2 {
        let prev = on.clone();
        for r in 0..crow {
            for c in 0..ccol {
                let bk = block_of(r, c);
                if interior[bk] || !near[bk] {
                    continue;
                }
                let mut cnt = 0;
                for rr in r as i64 - 1..=r as i64 + 1 {
                    for cc in c as i64 - 1..=c as i64 + 1 {
                        if rr >= 0 && cc >= 0 && (rr as usize) < crow && (cc as usize) < ccol && prev[rr as usize * ccol + cc as usize] {
                            cnt += 1;
                        }
                    }
                }
                // Only cells with contrast: a concave cut (a socket's rim)
                // would otherwise be rounded off into the table.
                let k = r * ccol + c;
                on[k] = cnt >= 5 && !mx[k].is_nan() && contrast(k) >= FLAT * typc(k);
            }
        }
    }
    // Keep the part connected to the region's interior, with enclosed gaps filled.
    let mut keep = vec![false; crow * ccol];
    let mut stack: Vec<usize> = (0..crow * ccol).filter(|&k| on[k] && region.inside[block_of(k / ccol, k % ccol)]).collect();
    for &k in &stack {
        keep[k] = true;
    }
    let step = |k: usize| {
        let (r, c) = ((k / ccol) as i64, (k % ccol) as i64);
        [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)].into_iter().filter_map(move |(dr, dc)| {
            let (rr, cc) = (r + dr, c + dc);
            (rr >= 0 && cc >= 0 && rr < crow as i64 && cc < ccol as i64).then(|| rr as usize * ccol + cc as usize)
        })
    };
    while let Some(k) = stack.pop() {
        for kk in step(k) {
            if on[kk] && !keep[kk] {
                keep[kk] = true;
                stack.push(kk);
            }
        }
    }
    let mut out = vec![false; crow * ccol];
    let mut stack: Vec<usize> = (0..crow * ccol)
        .filter(|&k| {
            let (r, c) = (k / ccol, k % ccol);
            (r == 0 || c == 0 || r == crow - 1 || c == ccol - 1) && !keep[k]
        })
        .collect();
    for &k in &stack {
        out[k] = true;
    }
    while let Some(k) = stack.pop() {
        for kk in step(k) {
            if !keep[kk] && !out[kk] {
                out[kk] = true;
                stack.push(kk);
            }
        }
    }
    // Enclosed gaps join only if they look like chart: a gap inside a piece
    // (a star, glare) still has dot contrast, while a socket whose neck
    // closed holds table, as flat as the table beyond the cut.
    let mut seen = vec![false; crow * ccol];
    for k0 in 0..crow * ccol {
        if out[k0] || keep[k0] || seen[k0] {
            continue;
        }
        let mut comp = vec![k0];
        seen[k0] = true;
        let mut i = 0;
        while i < comp.len() {
            for kk in step(comp[i]) {
                if !out[kk] && !keep[kk] && !seen[kk] {
                    seen[kk] = true;
                    comp.push(kk);
                }
            }
            i += 1;
        }
        let mut a: Vec<f64> = comp.iter().filter(|&&k| !mx[k].is_nan()).map(|&k| contrast(k)).collect();
        let flat = if a.is_empty() {
            true
        } else {
            let mid = a.len() / 2;
            *a.select_nth_unstable_by(mid, |x, y| x.total_cmp(y)).1 < 0.7 * typical_contrast
        };
        // A light patch of picture (small floor dots amid darker ones) has
        // little contrast too, but its dots still follow the code; table
        // agrees only by chance, within about 1/√n over n cells.
        // A gap of a few cells is chart however it looks (a bright speck of
        // picture): table enclosed by a closed socket is far larger.
        let flat = flat && comp.len() >= GAP_MIN_CELLS && {
            let (s, m) = corr(&mut comp.iter().copied(), ma, mb);
            !(m >= GAP_MIN_CELLS && s >= GAP_AGREE.max(GAP_SIGMAS / (m as f64).sqrt()))
        };
        if flat {
            for k in comp {
                out[k] = true;
            }
        }
    }
    for k in 0..crow * ccol {
        region.cells[k] = !out[k];
    }
    region
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::{dir_index, dir_sign};

    /// A screen chart as the phone sees one jigsaw piece: chart cells 0..60
    /// square, with a round socket (radius 6 cells, center (54, 30)) cut out of
    /// its right side, so the table shows through. To the left lies a
    /// neighboring piece whose dots belong elsewhere on the chart; everything
    /// else is table. 6 px per cell, rotated 12°, blurred and noisy.
    struct Scene {
        w: usize,
        h: usize,
        px: Vec<[f32; 3]>,
        hom: [f64; 9],
    }

    const SOCKET: (f64, f64, f64) = (54.0, 30.0, 6.0);

    fn on_piece(u: f64, v: f64) -> bool {
        let (sx, sy, r) = SOCKET;
        (-0.5..59.5).contains(&u) && (-0.5..59.5).contains(&v) && (u - sx).hypot(v - sy) > r
    }

    fn on_neighbor(u: f64, v: f64) -> bool {
        (-40.0..-2.5).contains(&u) && (-0.5..59.5).contains(&v)
    }

    fn scene(codes: &CodeSet) -> Scene {
        let (w, h) = (640usize, 560usize);
        let (s, a) = (6.0f64, 12f64.to_radians());
        let (c, sn) = (s * a.cos(), s * a.sin());
        let hom = [c, -sn, 260.0, sn, c, 30.0, 0.0, 0.0, 1.0];
        let inv = invert(&hom).unwrap();
        let table = [0.42f32, 0.30, 0.18];
        // Color of the picture under chart point (u, v): smooth, saturated.
        let picture = |u: f64, v: f64| [0.55 + 0.35 * (u * 0.11).sin(), 0.45 + 0.3 * (v * 0.09).cos(), 0.6 + 0.3 * ((u + v) * 0.07).sin()];
        // One screen-chart pixel: the picture darkened by the cell's spot.
        let chart = |u: f64, v: f64, du: i64, dv: i64| {
            let (i, j) = (u.round(), v.round());
            let (hb, vb) = codes.cell_bits(i as i64 + du, j as i64 + dv);
            let (sx, sy) = dir_sign(dir_index(hb, vb));
            let (x, y) = (u - i - 0.15 * sx, v - j - 0.15 * sy);
            let dark = 0.4 * (-(x * x + y * y) / (2.0 * 0.25 * 0.25)).exp();
            picture(u, v).map(|p| (p * (1.0 - dark)) as f32)
        };
        let mut px = vec![[0f32; 3]; w * h];
        for y in 0..h {
            for x in 0..w {
                // 3 × 3 supersampling: pieces have antialiased cut edges.
                let mut acc = [0f32; 3];
                for sy in 0..3 {
                    for sx in 0..3 {
                        let (u, v) = apply(&inv, x as f64 + (sx as f64 - 1.0) / 3.0, y as f64 + (sy as f64 - 1.0) / 3.0).unwrap();
                        let p = if on_piece(u, v) {
                            chart(u, v, 0, 0)
                        } else if on_neighbor(u, v) {
                            chart(u, v, 517, 311)
                        } else {
                            table
                        };
                        (0..3).for_each(|k| acc[k] += p[k] / 9.0);
                    }
                }
                px[y * w + x] = acc;
            }
        }
        // Camera blur and sensor noise.
        let mut planes: Vec<Vec<f32>> = (0..3).map(|k| px.iter().map(|p| p[k]).collect()).collect();
        let mut seed = 12345u64;
        for plane in planes.iter_mut() {
            crate::sim::gaussian_blur(plane, w, h, 0.8);
            for v in plane.iter_mut() {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *v += ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.04;
            }
        }
        let px = (0..w * h).map(|i| [planes[0][i], planes[1][i], planes[2][i]]).collect();
        Scene { w, h, px, hom }
    }

    #[test]
    fn region_follows_the_piece() {
        let codes = CodeSet::builtin();
        let sc = scene(&codes);
        // Bilinear, as the app samples camera frames.
        let rgb = |x: f64, y: f64| {
            let (x, y) = (x.clamp(0.0, sc.w as f64 - 1.001), y.clamp(0.0, sc.h as f64 - 1.001));
            let (x0, y0) = (x.floor() as usize, y.floor() as usize);
            let (fx, fy) = (x - x0 as f64, y - y0 as f64);
            let p = |xx: usize, yy: usize| sc.px[yy * sc.w + xx];
            let (a, b, c, d) = (p(x0, y0), p(x0 + 1, y0), p(x0, y0 + 1), p(x0 + 1, y0 + 1));
            std::array::from_fn(|k| {
                let top = a[k] as f64 * (1.0 - fx) + b[k] as f64 * fx;
                let bot = c[k] as f64 * (1.0 - fx) + d[k] as f64 * fx;
                255.0 * (top * (1.0 - fy) + bot * fy)
            })
        };
        let region = verified_region(sc.w, sc.h, rgb, &sc.hom, &codes, 30.0, 30.0, &RegionParams::default());

        let (sx, sy, r) = SOCKET;
        let (mut interior, mut got, mut socket, mut table, mut stray) = (0, 0, 0, 0, 0);
        for j in -50i64..110 {
            for i in -50i64..110 {
                let (u, v) = (i as f64, j as f64);
                let inside = region.contains(i, j);
                let d = (u - sx).hypot(v - sy);
                // Well inside the piece (2 cells from any edge): should be found.
                if (2.0..58.0).contains(&u) && (2.0..58.0).contains(&v) && d > r + 2.0 {
                    interior += 1;
                    got += inside as usize;
                }
                // Socket, a cell or more from its rim: table, never claimed.
                if d < r - 1.0 && inside {
                    socket += 1;
                }
                // More than two cells off this piece: table, or the neighbor.
                let off = !(-2.5..61.5).contains(&u) || !(-2.5..61.5).contains(&v);
                if off && inside {
                    if on_neighbor(u, v) {
                        stray += 1
                    } else {
                        table += 1
                    }
                }
            }
        }
        let coverage = got as f64 / interior as f64;
        assert!(coverage > 0.98, "piece interior coverage {coverage:.3}");
        assert_eq!(socket, 0, "socket cells claimed");
        assert_eq!(table, 0, "table cells claimed");
        // A neighboring piece's dots near the shared cut can pass now and
        // then in small clumps (as on the phone: harmless strays). Keep it rare.
        assert!(stray <= 30, "{stray} neighbor cells claimed");
    }
}
