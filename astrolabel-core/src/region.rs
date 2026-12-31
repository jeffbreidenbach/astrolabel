//! Which part of an image a fix actually describes.
//!
//! A fix's homography is measured from a small window. Elsewhere in the image
//! it may not hold: the chart may end (a cut edge, a gap between pieces, the
//! table), a neighboring piece may sit at another place and angle, or the
//! homography may simply drift far from where it was measured. Every cell's
//! code is known, though, so the homography can be checked cell by cell: it
//! predicts where each cell is and which way its hatch lines should run.
//!
//! Cells are checked in blocks of `block × block`. A block passes when the
//! measured hatch line directions correlate with the code's (after removing the
//! block's mean, which blur and tone gradients bias). The region grows from the block
//! under the fix through passing neighbors. Away from the fix the homography
//! drifts (it was measured over a small window; lenses distort), so each block
//! carries its own small correction: a shift in chart cells, found by trying
//! shifts close to its region neighbors'. The corrections vary smoothly, so
//! the region can follow the chart far past where the bare homography holds,
//! and `Region::to_image` gives the corrected image position for painting.

use crate::chart::decode_photo;
use crate::codes::CodeSet;
use crate::decode::{DecodeError, DecodeParams, Fix, Image};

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
}

impl Default for RegionParams {
    fn default() -> Self {
        RegionParams { block: 4, threshold: 0.3, weak_threshold: 0.12, max_cells: 200.0, min_cells: 10, edge_threshold: 0.5, cell_threshold: 0.3 }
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
    /// Per cell, laid out as `cells`: its hatch line direction measured
    /// through the corrected homography, +1 along x + y (h-bit 1), −1 along
    /// x − y; NaN where not measured (only cells in or near the region are).
    pub reads: Vec<f32>,
    /// Per cell, laid out as `cells`: its two carriers, coherent (see
    /// [`CellRead::carriers`]); NaN where not measured.
    pub carriers: Vec<[f32; 4]>,
}

/// One cell's read at the frame's full resolution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellRead {
    /// Chart address.
    pub i: i64,
    pub j: i64,
    /// Hatch line direction, as [`Region::reads`]: (e1 − e2)/(e1 + e2) of
    /// the two carriers' energies.
    pub dir: f32,
    /// The two carriers, x + y (h-bit 1) then x − y (h-bit 0), each as its
    /// in-phase and quadrature amplitude relative to the cell's mean level:
    /// [x1, q1, x2, q2]. Hatch lines of one direction share one global
    /// lattice, so a carrier present in a cell is in phase with the same
    /// carrier in the cells around it; the phase is taken from them (the
    /// cell's 5 × 5 neighborhood, itself left out). A present carrier reads
    /// x > 0 by its strength, an absent one x ≈ 0; q is noise (and phase
    /// drift) either way.
    pub carriers: [f32; 4],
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

    /// Every cell of the region that was measured, with both carriers.
    pub fn cell_carriers(&self) -> Vec<CellRead> {
        let cw = self.cols * self.block as usize;
        let (ci0, cj0) = (self.bx0 * self.block, self.by0 * self.block);
        self.reads
            .iter()
            .enumerate()
            .filter(|&(k, v)| self.cells[k] && v.is_finite())
            .map(|(k, &v)| CellRead {
                i: ci0 + (k % cw) as i64,
                j: cj0 + (k / cw) as i64,
                dir: v,
                carriers: self.carriers.get(k).copied().unwrap_or([f32::NAN; 4]),
            })
            .collect()
    }

    pub fn count(&self) -> usize {
        self.inside.iter().filter(|&&v| v).count()
    }
}

/// Each cell's carriers (complex, `cw` cells a row, NaN where unmeasured)
/// turned to the phase of its neighbors' (see [`CellRead::carriers`]).
fn coherent(zs: &[[f64; 4]], cw: usize, ch: usize) -> Vec<[f32; 4]> {
    const R: usize = 2;
    let mut out = vec![[f32::NAN; 4]; zs.len()];
    for y in 0..ch {
        for x in 0..cw {
            let z = zs[y * cw + x];
            if z[0].is_nan() {
                continue;
            }
            let mut s = [0.0f64; 4];
            for yy in y.saturating_sub(R)..(y + R + 1).min(ch) {
                for xx in x.saturating_sub(R)..(x + R + 1).min(cw) {
                    let o = zs[yy * cw + xx];
                    if (yy, xx) != (y, x) && !o[0].is_nan() {
                        (0..4).for_each(|t| s[t] += o[t]);
                    }
                }
            }
            // In phase with the neighbors' sum: z · conj(s)/|s|.
            let turn = |re: f64, im: f64, sr: f64, si: f64| {
                let m = sr.hypot(si);
                if m > 0.0 {
                    ((re * sr + im * si) / m, (im * sr - re * si) / m)
                } else {
                    (f64::NAN, f64::NAN)
                }
            };
            let (x1, q1) = turn(z[0], z[1], s[0], s[1]);
            let (x2, q2) = turn(z[2], z[3], s[2], s[3]);
            out[y * cw + x] = [x1 as f32, q1 as f32, x2 as f32, q2 as f32];
        }
    }
    out
}

pub(crate) fn apply(h: &[f64; 9], x: f64, y: f64) -> Option<(f64, f64)> {
    let w = h[6] * x + h[7] * y + h[8];
    (w > 0.0).then(|| ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w))
}

/// Inverse of a 3 × 3 matrix (row-major), or None if singular.
pub fn invert(m: &[f64; 9]) -> Option<[f64; 9]> {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let (ca, cb, cc) = (e * i - f * h, -(d * i - f * g), d * h - e * g);
    let det = a * ca + b * cb + c * cc;
    if det.abs() < 1e-18 {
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
/// `rgb(x, y)` samples the image's `C` channels (0–255) at pixel (x, y): red,
/// green and blue, or one for a gray image (the same result as three equal
/// channels, a third of the work).
#[allow(clippy::too_many_arguments)] // the image, the fix and the parameters
pub fn verified_region<const C: usize>(
    width: usize,
    height: usize,
    rgb: impl Fn(f64, f64) -> [f64; C],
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
    // A chart with data cells whose payload is unknown shows the code in one
    // cell in 4 (see crate::payload::is_address): blocks twice as wide hold
    // as many address cells as a plain block holds cells, and its cells are
    // judged over 5 × 5 neighborhoods instead of 3 × 3.
    let split = codes.has_unknown();
    let bs = if split { 2 * p.block } else { p.block };
    let min_cells = if split { (p.min_cells / 2).max(4) } else { p.min_cells };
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

    // Each cell (None where not fully inside the image): 8 × 8 samples 2 px
    // apart across its 16 px, and each hatch line direction's energy over them (sums of a whole number of
    // periods, so flat tone adds nothing). The measure is their normalized
    // difference, +1 for hatch lines along x + y (h-bit 1), along the first axis.
    const SL: usize = 8;
    // Hatch line energy (amplitude of the hatch line frequency relative to the mean
    // level) below which a cell is not chart. Simulated at the app's scale
    // (9.4 px per cell, blurred, noisy): blank paper 0.002-0.003, the
    // lightest chart (floor hatch lines) at least 0.028.
    const MIN_HATCH_ENERGY: f64 = 0.008;
    let loffs: [f64; SL] = std::array::from_fn(|k| (k as f64 + 0.5) / SL as f64 - 0.5);
    // Per cell: the direction measure, the contrast, and both carriers
    // (complex, relative to the mean level: re1, im1, re2, im2).
    let measure = |i: i64, j: i64, du: f64, dv: f64| -> Option<(f64, f64, [f64; 4])> {
        let (fi, fj) = (i as f64 + du, j as f64 + dv);
        let (cc, ex, ey) = (apply(h, fi, fj)?, apply(h, fi + 0.5, fj)?, apply(h, fi, fj + 0.5)?);
        let (ax, ay) = (2.0 * (ex.0 - cc.0), 2.0 * (ex.1 - cc.1));
        let (bx, by) = (2.0 * (ey.0 - cc.0), 2.0 * (ey.1 - cc.1));
        let reach = (ax.abs() + bx.abs()).max(ay.abs() + by.abs()) * 0.5 + 1.0;
        if cc.0 < reach || cc.1 < reach || cc.0 > w - 1.0 - reach || cc.1 > ht - 1.0 - reach {
            return None;
        }
        // Samples 2 px apart are a quarter period of u = (x ± y)/8 per step:
        // the sums over each quarter, per direction, are all it takes.
        let (mut q, mut sq) = ([[[0.0f64; C]; 4]; 2], [0.0; C]);
        for (vi, &v) in loffs.iter().enumerate() {
            for (ui, &u) in loffs.iter().enumerate() {
                let c = rgb(cc.0 + u * ax + v * bx, cc.1 + u * ay + v * by);
                let (q1, q2) = ((ui + vi) % 4, (ui + SL - vi) % 4);
                for k in 0..C {
                    q[0][q1][k] += c[k];
                    q[1][q2][k] += c[k];
                    sq[k] += c[k] * c[k];
                }
            }
        }
        // z[k][dir] = Σ darkness · e^{−2πi u}, u = (x ± y)/8 over sample px (2u, 2v).
        let z: [[[f64; 2]; 2]; C] = std::array::from_fn(|k| q.map(|q| [q[2][k] - q[0][k], q[1][k] - q[3][k]]));
        let mean: [f64; C] = std::array::from_fn(|k| q[0].iter().map(|q| q[k]).sum());
        let n = (SL * SL) as f64;
        let vk: [f64; C] = std::array::from_fn(|k| (sq[k] / n - (mean[k] / n).powi(2)).max(0.0));
        let wk = vk.map(|v| v + 1.0);
        let wsum = wk.iter().sum::<f64>().max(1e-9);
        let comb = |s: [f64; C]| (0..C).map(|k| s[k] * wk[k]).sum::<f64>() / wsum;
        let e = |dir: usize| comb(std::array::from_fn(|k| z[k][dir][0].powi(2) + z[k][dir][1].powi(2)));
        let (e1, e2) = (e(0), e(1));
        let var = comb(vk);
        let lvl = comb(mean.map(|m| m / n)).max(1.0);
        // Too little hatch line energy to be chart: blank paper or table, where the
        // direction measure is pure noise (and would agree with the code half
        // the time, enough to grow a region by chance).
        if (e1 + e2).sqrt() / lvl / n < MIN_HATCH_ENERGY {
            return None;
        }
        // Coherent: each channel's complex sum, weighted as the energies are
        // (darkness has the same sign in every channel).
        let zc = |dir: usize, part: usize| comb(std::array::from_fn(|k| z[k][dir][part])) / (lvl * n);
        Some(((e1 - e2) / (e1 + e2 + 1e-9), var.sqrt() / lvl, [zc(0, 0), zc(0, 1), zc(1, 0), zc(1, 1)]))
    };
    // The code's sign per cell (+1 where its h-bit is 1), computed on first use.
    let signs: Vec<std::cell::Cell<f32>> = vec![std::cell::Cell::new(f32::NAN); ncell];
    let sign = |i: i64, j: i64| -> f64 {
        let k = (j - cj0) as usize * cw + (i - ci0) as usize;
        let v = signs[k].get();
        if !v.is_nan() {
            return v as f64;
        }
        let d = if !codes.known(i, j) {
            0.0
        } else if codes.cell_bit(i, j) == 1 {
            1.0
        } else {
            -1.0
        };
        signs[k].set(d as f32);
        d
    };
    // A block's correlation at shift (du, dv), after removing its mean nudge
    // (normalized: 1 when every cell agrees), and the shift its strokes ask
    // for. Every stroke of one direction lies at whole phases of one carrier,
    // (x + y)/8 or (x - y)/8 in chart px, so the phases of the two carriers,
    // each summed over the cells the code hatches that way, place the block.
    // They repeat every half cell along x + y and x - y: the nearest place is
    // the right one while the shift given is within a sixth of a cell or so.
    // (Contrast can't place it: small or blurred cells have nearly as much
    // half a stroke away.)
    let block_at = |c: usize, r: usize, du: f64, dv: f64| -> Option<(f64, (f64, f64))> {
        let mut v = [(0.0, 0.0); 64];
        let mut len = 0;
        // Per direction: the sum of its carrier (re, im) and of its size.
        let mut z = [[0.0f64; 3]; 2];
        for dj in 0..bs {
            for di in 0..bs {
                let (i, j) = ((bx0 + c as i64) * bs + di, (by0 + r as i64) * bs + dj);
                if let Some((a, _, q)) = measure(i, j, du, dv) {
                    let sg = sign(i, j);
                    if len < v.len() && sg != 0.0 {
                        v[len] = (a, sg);
                        len += 1;
                        let dir = (sg < 0.0) as usize;
                        let (re, im) = (q[2 * dir], q[2 * dir + 1]);
                        z[dir][0] += re;
                        z[dir][1] += im;
                        z[dir][2] += re.hypot(im);
                    }
                }
            }
        }
        if len < min_cells {
            return None;
        }
        let v = &v[..len];
        let ma = v.iter().map(|t| t.0).sum::<f64>() / len as f64;
        let (mut num, mut den) = (0.0, 0.0);
        for &(a, s) in v {
            let a = a - ma;
            num += a * s;
            den += a.abs();
        }
        // Cells that disagree on the phase (table, glare) place nothing.
        const COHERENT: f64 = 0.6;
        let placed = z.iter().all(|z| z[0].hypot(z[1]) > COHERENT * z[2]);
        let shift = if placed {
            // In periods; x + y is sampled a quarter period on (see lphase).
            let phase = |z: [f64; 3]| z[1].atan2(z[0]) / std::f64::consts::TAU;
            let (p, m) = (0.25 - phase(z[0]), -phase(z[1]));
            let (p, m) = (p - p.round(), m - m.round());
            // Half a cell a period: dx + dy = p/2, dx - dy = m/2.
            (du + 0.25 * (p + m), dv + 0.25 * (p - m))
        } else {
            (du, dv)
        };
        Some((if den > 0.0 { num / den } else { 0.0 }, shift))
    };
    // A block near shift (du, dv): its correlation and its own shift. Where
    // it fails, it is judged again at its own shift.
    let place = |c: usize, r: usize, du: f64, dv: f64| -> Option<(f64, (f64, f64))> {
        let (s, o) = block_at(c, r, du, dv)?;
        if s >= p.threshold || o == (du, dv) {
            return Some((s, o));
        }
        Some(block_at(c, r, o.0, o.1).filter(|n| n.0 > s).unwrap_or((s, (du, dv))))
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
        reads: vec![],
        carriers: vec![],
    };
    let start = (fx.round() as i64).div_euclid(bs);
    let start_y = (fy.round() as i64).div_euclid(bs);
    let mut done = vec![false; cols * rows];
    // The region grows from the fix's own block, where the fix puts it, or if
    // that one can't be read (glare, faint hatch lines), from the nearest that
    // can: the fix was read from a window of about this reach.
    // (Each has to match better than the fix's own: with many tried, table
    // may well reach the threshold somewhere by chance.)
    const SEED_CELLS: i64 = 12;
    const SEED_THRESHOLD: f64 = 0.7;
    let reach = SEED_CELLS / bs;
    let mut seeds: Vec<(i64, i64)> = (-reach..=reach).flat_map(|dr| (-reach..=reach).map(move |dc| (dr, dc))).collect();
    seeds.sort_by_key(|&(dr, dc)| dr * dr + dc * dc);
    for (dr, dc) in seeds {
        let Some(k0) = region.index(start + dc, start_y + dr) else { continue };
        let Some((s0, o0)) = place(k0 % cols, k0 / cols, 0.0, 0.0) else { continue };
        score[k0] = s0 as f32;
        if s0 >= if (dr, dc) == (0, 0) { p.threshold } else { p.threshold.max(SEED_THRESHOLD) } {
            done[k0] = true;
            region.offset[k0] = (o0.0 as f32, o0.1 as f32);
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
                    // Predicted shift: the mean of what its region neighbors
                    // say, each going on as from the block behind it to it
                    // (bent paper, or a homography drifting far from the fix).
                    let known = |r: i64, c: i64| -> Option<(f64, f64)> {
                        let k = (r >= 0 && c >= 0 && r < rows as i64 && c < cols as i64).then(|| r as usize * cols + c as usize)?;
                        region.inside[k].then(|| (region.offset[k].0 as f64, region.offset[k].1 as f64))
                    };
                    let (mut su, mut sv, mut n) = (0.0, 0.0, 0.0);
                    for (er, ec) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                        if let Some(o) = known(rr + er, cc + ec) {
                            let behind = known(rr + 2 * er, cc + 2 * ec).unwrap_or(o);
                            su += 2.0 * o.0 - behind.0;
                            sv += 2.0 * o.1 - behind.1;
                            n += 1.0;
                        }
                    }
                    let Some((s, o)) = place(cc as usize, rr as usize, su / n, sv / n) else { continue };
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
            break;
        }
    }
    region.score = score;
    // Blocks whose own hatch lines agreed (before gaps and notches are filled):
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
    let mut sg = vec![0.0; ncell];
    let mut ct = vec![0.0; ncell];
    let mut zs = vec![[f64::NAN; 4]; ncell];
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
                        if let Some((a, con, zz)) = measure(i, j, du, dv) {
                            let k = (r * b + dr) * cw + c * b + dc;
                            mx[k] = a;
                            ct[k] = con;
                            zs[k] = zz;
                            sg[k] = sign(i, j);
                        }
                    }
                }
            }
        }
    }
    let corr = |ks: &mut dyn Iterator<Item = usize>, ma: f64| -> (f64, usize) {
        let (mut num, mut den, mut n) = (0.0, 0.0, 0);
        for k in ks {
            // (Unknown cells, sign 0, say nothing.)
            if mx[k].is_nan() || sg[k] == 0.0 {
                continue;
            }
            let a = mx[k] - ma;
            num += a * sg[k];
            den += a.abs();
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
    let (mut sa, mut n) = (0.0, 0usize);
    for r in 0..crow {
        for c in 0..ccol {
            let k = r * ccol + c;
            if region.inside[block_of(r, c)] && !mx[k].is_nan() {
                sa += mx[k];
                n += 1;
            }
        }
    }
    region.reads = mx.iter().map(|&v| v as f32).collect();
    region.carriers = coherent(&zs, cw, rows * bs as usize);
    if n == 0 {
        return region;
    }
    let ma = sa / n as f64;
    // Typical hatch line contrast on the piece: the median measure in the region.
    let amp = |k: usize| (mx[k] - ma).abs();
    let mut amps: Vec<f64> = (0..crow * ccol).filter(|&k| region.inside[block_of(k / ccol, k % ccol)] && !mx[k].is_nan()).map(amp).collect();
    let mid = amps.len() / 2;
    let typical = *amps.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1;
    // Flatness is judged on contrast, not on the nudge: flat table has no
    // nudge at all, but less the region's mean nudge (blur and picture
    // gradient) it can look nearly as strong as the hatch lines.
    let contrast = |k: usize| ct[k];
    // Below this share of the typical contrast a cell is flat. On the test
    // scene, table cells reach 0.32 of it (noise) and chart cells never fall
    // below 0.74.
    const FLAT: f64 = 0.45;
    // An enclosed gap of low contrast still joins the region if its hatch lines
    // agree with the code: over at least GAP_MIN_CELLS cells, by GAP_AGREE
    // and by GAP_SIGMAS times what chance gives.
    const GAP_MIN_CELLS: usize = 9;
    const GAP_AGREE: f64 = 0.4;
    const GAP_SIGMAS: f64 = 4.0;
    let mut cts: Vec<f64> = (0..crow * ccol).filter(|&k| region.inside[block_of(k / ccol, k % ccol)] && !mx[k].is_nan()).map(contrast).collect();
    let typical_contrast = *cts.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1;
    // The same, locally: over region cells within LOCAL_BLOCKS blocks. A light
    // part of a picture (sky of floor hatch lines beside a dark moon) has much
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
    // A block painted whole must also have the hatch lines' contrast: in a socket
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
            let reach = if split { 2 } else { 1 };
            let mut ks = (r.saturating_sub(reach)..(r + reach + 1).min(crow))
                .flat_map(|rr| (c.saturating_sub(reach)..(c + reach + 1).min(ccol)).map(move |cc| rr * ccol + cc));
            let ks: Vec<usize> = ks.by_ref().filter(|&k| !mx[k].is_nan()).collect();
            let (s, m) = corr(&mut ks.iter().copied(), ma);
            // Felt or table next to the piece has little contrast: it would
            // borrow agreement from the chart cells beside it.
            let a = ks.iter().map(|&k| amp(k)).sum::<f64>() / ks.len().max(1) as f64;
            // The cell's own hatch lines must have contrast and lean the code's way:
            // table beside a cut agrees only by chance, half the time, so
            // borrowed agreement cannot carry it (the smoothing below fills
            // the odd chart cell this drops).
            let kc = r * ccol + c;
            // (A data cell of a split chart cannot lean either way: its
            // contrast must do.)
            let own = !mx[kc].is_nan() && amp(kc) >= 0.3 * typ(kc) && contrast(kc) >= FLAT * typc(kc) && (sg[kc] == 0.0 || (mx[kc] - ma) * sg[kc] > 0.0);
            on[r * ccol + c] = m >= if split { 2 } else { 5 } && s >= p.cell_threshold && a >= 0.5 * typ(kc) && own;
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
    // (a star, glare) still has hatch line contrast, while a socket whose neck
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
        // A light patch of picture (floor hatch lines amid darker ones) has
        // little contrast too, but its hatch lines still follow the code; table
        // agrees only by chance, within about 1/√n over n cells.
        // A gap of a few cells is chart however it looks (a bright speck of
        // picture): table enclosed by a closed socket is far larger.
        let flat = flat && comp.len() >= GAP_MIN_CELLS && {
            let (s, m) = corr(&mut comp.iter().copied(), ma);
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

/// A chart cell found in an image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// Its place on the chart, across.
    pub i: i64,
    /// Its place on the chart, down.
    pub j: i64,
    /// Image position of its center, px across. Pixel k is centered at k.
    pub x: f64,
    /// Image position of its center, px down.
    pub y: f64,
}

/// An image's pixels, `width × height`, row-major.
#[derive(Clone, Copy, Debug)]
pub enum Pixels<'a> {
    /// 3 bytes per pixel: red, green, blue.
    Rgb(&'a [u8]),
    /// 1 byte per pixel, 0 (black) to 255 (white).
    Gray(&'a [u8]),
}

/// Decodes an image and returns the fix ([`decode_photo`]'s) and every chart
/// cell the image shows ([`locate_cells_at`]).
///
/// Panics if `pixels` is shorter than the image.
pub fn locate_cells(width: usize, height: usize, pixels: Pixels, codes: &CodeSet) -> Result<(Fix, Vec<Cell>), DecodeError> {
    let img = match pixels {
        Pixels::Rgb(rgb) => Image::darkness_from_rgb8(width, height, &rgb[..3 * width * height]),
        Pixels::Gray(gray) => Image::darkness_from_luma8(width, height, width, gray),
    };
    let fix = decode_photo(&img, codes, &DecodeParams::default())?;
    let cells = locate_cells_at(width, height, pixels, &fix, codes);
    Ok((fix, cells))
}

/// Every chart cell an image shows, each with the image position of its
/// center.
///
/// The cells are those of the surface that `fix`, a fix of this image, is on,
/// checked against the code block by block ([`verified_region`]) across the
/// whole image; another piece or chart in the same image needs its own call,
/// with the image cropped around it.
///
/// Each cell is then measured on its own. Its hatch strokes lie at whole
/// phases of one carrier, (x ± y)/8 in chart px, so that carrier's phase over
/// the cell (tapered toward its edges) gives the cell's shift across its
/// strokes. Its hatching shows nothing of a shift along them; that comes
/// from its neighbors hatched the other way (3 × 3, or 5 × 5 if none is), so
/// it is smoothed over about three cells. Cells too near the image's edge
/// for a whole window are left out. Gray is faster than RGB and as accurate
/// for black charts; color charts read better in RGB.
///
/// Panics if `pixels` is shorter than the image.
pub fn locate_cells_at(width: usize, height: usize, pixels: Pixels, fix: &Fix, codes: &CodeSet) -> Vec<Cell> {
    // Reach the whole image: no cell in it is farther from the fix than this.
    let reach = (width + height) as f64 / fix.cell_px.max(1.0) + 2.0;
    let region = image_region(width, height, pixels, fix, codes, &RegionParams { max_cells: reach, ..Default::default() });
    // Which way each cell's strokes run (true: along x + y). On a payload
    // chart the position code says so for its address cells alone; the other
    // cells' own reads say it for them.
    let codes = &codes.found(fix.has_payload);
    let (ci0, cj0, cw) = (region.bx0 * region.block, region.by0 * region.block, region.cols as i64 * region.block);
    let along = |i: i64, j: i64| if codes.known(i, j) { codes.cell_bit(i, j) == 1 } else { region.reads[((j - cj0) * cw + i - ci0) as usize] > 0.0 };
    let (mut cells, mut plus) = (Vec::new(), Vec::new());
    if let Some((i0, j0, i1, j1)) = region.cell_bounds() {
        for j in j0..=j1 {
            for i in i0..=i1 {
                if !region.contains(i, j) {
                    continue;
                }
                if let Some((x, y)) = region.to_image(&fix.homography, i as f64, j as f64) {
                    if (0.0..width as f64).contains(&x) && (0.0..height as f64).contains(&y) {
                        cells.push(Cell { i, j, x, y });
                        plus.push(along(i, j));
                    }
                }
            }
        }
    }
    measure(width, height, pixels, &plus, cells)
}

/// Where `fix` holds in an image: the chart surface it is on, checked against
/// the code block by block ([`verified_region`]).
pub(crate) fn image_region(width: usize, height: usize, pixels: Pixels, fix: &Fix, codes: &CodeSet, p: &RegionParams) -> Region {
    match pixels {
        Pixels::Rgb(rgb) => {
            assert!(rgb.len() >= 3 * width * height, "RGB image too short");
            region_in::<3>(width, height, |x, y, k| rgb[3 * (y * width + x) + k], fix, codes, p)
        }
        Pixels::Gray(gray) => {
            assert!(gray.len() >= width * height, "gray image too short");
            region_in::<1>(width, height, |x, y, _| gray[y * width + x], fix, codes, p)
        }
    }
}

/// [`image_region`] for `C` channels; `px(x, y, k)` is channel k at pixel (x, y).
fn region_in<const C: usize>(width: usize, height: usize, px: impl Fn(usize, usize, usize) -> u8, fix: &Fix, codes: &CodeSet, p: &RegionParams) -> Region {
    // A chart found with data cells: its address cells alone follow the code.
    let codes = &codes.found(fix.has_payload);
    let sample = |x: f64, y: f64| -> [f64; C] {
        let (x, y) = (x.clamp(0.0, width as f64 - 1.0), y.clamp(0.0, height as f64 - 1.0));
        // Not negative, so truncating is flooring (and much cheaper than
        // floor(), a library call without SSE4.1).
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(height - 1));
        let (tx, ty) = (x - x0 as f64, y - y0 as f64);
        let at = |xx: usize, yy: usize, k: usize| px(xx, yy, k) as f64;
        std::array::from_fn(|k| (at(x0, y0, k) * (1.0 - tx) + at(x1, y0, k) * tx) * (1.0 - ty) + (at(x0, y1, k) * (1.0 - tx) + at(x1, y1, k) * tx) * ty)
    };
    verified_region(width, height, sample, &fix.homography, codes, fix.x, fix.y, p)
}

/// Each cell's offset (image px) from the projective lattice, chart cells to
/// image pixels, that best fits all of `cells` (least squares). On a flat
/// chart, scanned or photographed, what is left is the jitter of the print,
/// the scan and the measurement.
pub fn lattice_residuals_px(cells: &[Cell]) -> Vec<(f64, f64)> {
    if cells.len() < 8 {
        return vec![(f64::NAN, f64::NAN); cells.len()];
    }
    let lat = LatticeFit::new(cells);
    cells
        .iter()
        .map(|c| {
            let (px, py) = lat.at(c.i as f64, c.j as f64);
            (c.x - px, c.y - py)
        })
        .collect()
}

/// Each cell's offset, in chart cells, from the projective lattice that best
/// fits all of `cells` (least squares): where the lattice maps the cell's
/// image position, less its address. Unlike image px, it does not depend on
/// the camera's resolution or distance, or on where perspective puts the
/// cell. On a flat chart, what is left is the jitter of the print, the camera
/// and the measurement. All NaN for fewer than 8 cells.
pub fn lattice_residuals(cells: &[Cell]) -> Vec<(f64, f64)> {
    if cells.len() < 8 {
        return vec![(f64::NAN, f64::NAN); cells.len()];
    }
    let lat = LatticeFit::new(cells);
    cells
        .iter()
        .map(|c| {
            let (i, j) = lat.cell_at(c.x, c.y);
            (i - c.i as f64, j - c.j as f64)
        })
        .collect()
}

/// Each located cell measured on its own (see [`locate_cells`]); `plus`:
/// whether its strokes run along x + y.
fn measure(width: usize, height: usize, pixels: Pixels, plus: &[bool], cells: Vec<Cell>) -> Vec<Cell> {
    use std::f64::consts::TAU;
    if cells.len() < 8 {
        return vec![];
    }
    let darkness = |k: usize| -> f64 {
        255.0
            - match pixels {
                Pixels::Rgb(d) => 0.299 * d[3 * k] as f64 + 0.587 * d[3 * k + 1] as f64 + 0.114 * d[3 * k + 2] as f64,
                Pixels::Gray(d) => d[k] as f64,
            }
    };
    let lat = LatticeFit::new(&cells);
    let index: std::collections::HashMap<(i64, i64), usize> = cells.iter().enumerate().map(|(k, c)| ((c.i, c.j), k)).collect();
    let cf = crate::chart::CELL as f64;
    let period = crate::chart::PERIOD as f64;
    // Per cell, once: the lattice's position and its local map, chart cell
    // offset (a, b) → image px: columns (ax, ay) and (bx, by).
    let ideal: Vec<(f64, f64)> = cells.iter().map(|c| lat.at(c.i as f64, c.j as f64)).collect();
    let jac: Vec<[f64; 4]> = cells
        .iter()
        .map(|c| {
            let (i, j) = (c.i as f64, c.j as f64);
            let (p, m) = (lat.at(i + 0.5, j), lat.at(i - 0.5, j));
            let (q, n) = (lat.at(i, j + 0.5), lat.at(i, j - 0.5));
            [p.0 - m.0, p.1 - m.1, q.0 - n.0, q.1 - n.1]
        })
        .collect();
    let mut pos: Vec<(f64, f64)> = cells.iter().map(|c| (c.x, c.y)).collect();
    // Per cell: its shift across its strokes (chart px, Dx ± Dy: + for
    // strokes whose phase is (x + y)/8) and that measurement's weight.
    let mut meas: Vec<Option<(f64, f64)>> = vec![None; cells.len()];
    let threads = if cfg!(target_os = "android") { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()) };
    for pass in 0..2 {
        let one = |k: usize, pos: &[(f64, f64)]| -> Option<(f64, f64)> {
            let c = &cells[k];
            let [ax, ay, bx, by] = jac[k];
            let det = ax * by - ay * bx;
            if det.abs() < 1e-9 {
                return None;
            }
            let (x0, y0) = pos[k];
            let half = 0.5 * (ax.abs() + bx.abs()).max(ay.abs() + by.abs()) + 1.0;
            let (xa, xb) = ((x0 - half).floor(), (x0 + half).ceil());
            let (ya, yb) = ((y0 - half).floor(), (y0 + half).ceil());
            if xa < 0.0 || ya < 0.0 || xb >= width as f64 || yb >= height as f64 {
                return None;
            }
            let (xa, xb, ya, yb) = (xa as usize, xb as usize, ya as usize, yb as usize);
            // Pixel (x, y) is centered at (x, y), as everywhere here.
            // Image offset (dx, dy) → cell offset (a, b), linear; so are the
            // carrier phase u and the taper's phases 2πa, 2πb: step them
            // along each row as rotations.
            let (a_x, a_y, b_x, b_y) = (by / det, -bx / det, -ay / det, ax / det);
            let s = if plus[k] { 1.0 } else { -1.0 };
            // u = (gx ± gy)/period, g = (i + 0.5 + a, j + 0.5 + b)·cf.
            let (u_a, u_b) = (cf / period, s * cf / period);
            let u0 = ((c.i as f64 + 0.5) + s * (c.j as f64 + 0.5)) * cf / period;
            let rot = |t: f64| (t.cos(), t.sin());
            let step_u = rot(-TAU * (u_a * a_x + u_b * b_x));
            let (step_a, step_b) = (rot(TAU * a_x), rot(TAU * b_x));
            let (mut sw, mut sd, mut zr, mut zi, mut sc, mut ss) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
            for y in ya..=yb {
                let dy = y as f64 - y0;
                let dx = xa as f64 - x0;
                let (mut a, mut b) = (dx * a_x + dy * a_y, dx * b_x + dy * b_y);
                let mut e = rot(-TAU * (u0 + u_a * a + u_b * b));
                let mut ta = rot(TAU * a);
                let mut tb = rot(TAU * b);
                let row = y * width;
                for x in xa..=xb {
                    if a.abs() < 0.5 && b.abs() < 0.5 {
                        // cos²(πa) cos²(πb) = (1 + cos 2πa)(1 + cos 2πb)/4.
                        let w = (1.0 + ta.0) * (1.0 + tb.0);
                        let d = darkness(row + x);
                        sw += w;
                        sd += w * d;
                        zr += w * d * e.0;
                        zi += w * d * e.1;
                        sc += w * e.0;
                        ss += w * e.1;
                    }
                    a += a_x;
                    b += b_x;
                    e = (e.0 * step_u.0 - e.1 * step_u.1, e.0 * step_u.1 + e.1 * step_u.0);
                    ta = (ta.0 * step_a.0 - ta.1 * step_a.1, ta.0 * step_a.1 + ta.1 * step_a.0);
                    tb = (tb.0 * step_b.0 - tb.1 * step_b.1, tb.0 * step_b.1 + tb.1 * step_b.0);
                }
            }
            if sw <= 0.0 {
                return None;
            }
            // Take out the mean tone's share of the carrier sum.
            let m = sd / sw;
            let (zr, zi) = (zr - m * sc, zi - m * ss);
            // Strokes at whole phases; a shift D (chart px) moves the phase by
            // −(Dx ± Dy)/period.
            Some((-zi.atan2(zr) / TAU * period, zr * zr + zi * zi))
        };
        // Cells are measured independently: in chunks, on all cores.
        let chunk = cells.len().div_ceil(threads).max(1);
        std::thread::scope(|sc| {
            for (n, out) in meas.chunks_mut(chunk).enumerate() {
                let (one, pos) = (&one, &pos);
                sc.spawn(move || {
                    for (d, m) in out.iter_mut().enumerate() {
                        *m = one(n * chunk + d, pos);
                    }
                });
            }
        });
        // A cell whose own hatching is weak (table or another piece past a
        // cut edge, which the region check may keep) has nothing to measure.
        let mut amps: Vec<f64> = meas.iter().flatten().map(|m| m.1).collect();
        if !amps.is_empty() {
            amps.sort_by(f64::total_cmp);
            // Power: a quarter of the median amplitude.
            let floor = amps[amps.len() / 2] / 16.0;
            for m in meas.iter_mut() {
                if m.is_some_and(|m| m.1 < floor) {
                    *m = None;
                }
            }
        }
        // Each cell's 2-D shift: across its strokes its own measurement; along
        // them its neighbors' hatched the other way, carried into its frame.
        let dev: Vec<(f64, f64)> = pos.iter().zip(&ideal).map(|(p, l)| (p.0 - l.0, p.1 - l.1)).collect();
        let mut next = pos.clone();
        for (k, c) in cells.iter().enumerate() {
            let [ax, ay, bx, by] = jac[k];
            let det = ax * by - ay * bx;
            let own = if plus[k] { 1.0 } else { -1.0 };
            let mut solved = None;
            if meas[k].is_none() {
                next[k] = (f64::NAN, f64::NAN);
                continue;
            }
            for reach in 1..=2i64 {
                let (mut a11, mut a12, mut a22, mut b1, mut b2) = (0.0, 0.0, 0.0, 0.0, 0.0);
                for dj in -reach..=reach {
                    for di in -reach..=reach {
                        let Some(&n) = index.get(&(c.i + di, c.j + dj)) else { continue };
                        let Some((v, amp)) = meas[n] else { continue };
                        let s = if plus[n] { 1.0 } else { -1.0 };
                        let w = amp
                            * match (di.abs().max(dj.abs()), di == 0 || dj == 0) {
                                (0, _) => 4.0,
                                _ if s == own => continue,
                                (2, _) => 0.5,
                                (_, true) => 2.0,
                                _ => 1.0,
                            };
                        // v was measured about pos[n]; this cell's frame differs
                        // by (dev[n] − dev[k]), in chart px.
                        let (ex, ey) = (dev[n].0 - dev[k].0, dev[n].1 - dev[k].1);
                        let (ox, oy) = ((ex * by - ey * bx) / det * cf, (ax * ey - ay * ex) / det * cf);
                        let v = v + ox + s * oy;
                        a11 += w;
                        a12 += w * s;
                        a22 += w;
                        b1 += w * v;
                        b2 += w * s * v;
                    }
                }
                let d = a11 * a22 - a12 * a12;
                if d > 1e-6 * a11 * a22 {
                    // Rows [1, s] · (Dx, Dy) = v.
                    solved = Some(((a22 * b1 - a12 * b2) / d, (a11 * b2 - a12 * b1) / d));
                    break;
                }
            }
            next[k] = match solved {
                Some((dx, dy)) => (pos[k].0 + (ax * dx + bx * dy) / cf, pos[k].1 + (ay * dx + by * dy) / cf),
                None => (f64::NAN, f64::NAN),
            };
        }
        // Where no shift could be measured, the first pass keeps the old
        // position (to measure again around it); the last drops the cell.
        let last = pass == 1;
        pos = next.iter().zip(&pos).map(|(n, o)| if n.0.is_nan() && !last { *o } else { *n }).collect();
    }
    cells.iter().zip(&pos).filter(|(_, p)| p.0.is_finite() && p.1.is_finite()).map(|(c, p)| Cell { i: c.i, j: c.j, x: p.0, y: p.1 }).collect()
}

/// The projective map from chart cells (i, j) to image pixels that best fits
/// located cells, by least squares (linearized and reweighted), in
/// normalized coordinates.
struct LatticeFit {
    /// a, b, c, d, e, f, g, h of x = (a i + b j + c) / (g i + h j + 1), y = (d i + e j + f) / (...).
    p: [f64; 8],
    /// Mean and scale of i, j and of x, y.
    nij: (f64, f64, f64),
    nxy: (f64, f64, f64),
}

impl LatticeFit {
    fn new(cells: &[Cell]) -> Self {
        let n = cells.len() as f64;
        let norm = |v: &mut dyn Iterator<Item = (f64, f64)>| {
            let pts: Vec<(f64, f64)> = v.collect();
            let (mx, my) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
            let r = (pts.iter().map(|p| (p.0 - mx).powi(2) + (p.1 - my).powi(2)).sum::<f64>() / n).sqrt().max(1e-9);
            (mx, my, r)
        };
        let nij = norm(&mut cells.iter().map(|c| (c.i as f64, c.j as f64)));
        let nxy = norm(&mut cells.iter().map(|c| (c.x, c.y)));
        let mut fit = LatticeFit { p: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0], nij, nxy };
        // Each pass weights the linearized equations by 1 / denominator² of
        // the last fit, which turns them into geometric residuals.
        for _ in 0..4 {
            let mut a = [[0.0f64; 8]; 8];
            let mut b = [0.0f64; 8];
            for c in cells {
                let (u, v) = ((c.i as f64 - nij.0) / nij.2, (c.j as f64 - nij.1) / nij.2);
                let (x, y) = ((c.x - nxy.0) / nxy.2, (c.y - nxy.1) / nxy.2);
                let den = fit.p[6] * u + fit.p[7] * v + 1.0;
                let wgt = 1.0 / (den * den).max(1e-6);
                for (row, rhs) in [([u, v, 1.0, 0.0, 0.0, 0.0, -x * u, -x * v], x), ([0.0, 0.0, 0.0, u, v, 1.0, -y * u, -y * v], y)] {
                    for r in 0..8 {
                        b[r] += wgt * row[r] * rhs;
                        for k in 0..8 {
                            a[r][k] += wgt * row[r] * row[k];
                        }
                    }
                }
            }
            match solve8(a, b) {
                Some(p) => fit.p = p,
                None => break,
            }
        }
        fit
    }

    fn at(&self, i: f64, j: f64) -> (f64, f64) {
        let (u, v) = ((i - self.nij.0) / self.nij.2, (j - self.nij.1) / self.nij.2);
        let p = &self.p;
        let den = p[6] * u + p[7] * v + 1.0;
        let (x, y) = ((p[0] * u + p[1] * v + p[2]) / den, (p[3] * u + p[4] * v + p[5]) / den);
        (x * self.nxy.2 + self.nxy.0, y * self.nxy.2 + self.nxy.1)
    }

    /// The inverse of [`LatticeFit::at`]: the chart cell (i, j) at image
    /// point (x, y); NaN where the lattice has none (its horizon).
    fn cell_at(&self, x: f64, y: f64) -> (f64, f64) {
        let (x, y) = ((x - self.nxy.0) / self.nxy.2, (y - self.nxy.1) / self.nxy.2);
        let p = &self.p;
        // x (g u + h v + 1) = a u + b v + c, and likewise y: linear in u, v.
        let (a11, a12, b1) = (p[0] - x * p[6], p[1] - x * p[7], x - p[2]);
        let (a21, a22, b2) = (p[3] - y * p[6], p[4] - y * p[7], y - p[5]);
        let det = a11 * a22 - a12 * a21;
        if det.abs() < 1e-12 {
            return (f64::NAN, f64::NAN);
        }
        let (u, v) = ((b1 * a22 - a12 * b2) / det, (a11 * b2 - a21 * b1) / det);
        (u * self.nij.2 + self.nij.0, v * self.nij.2 + self.nij.1)
    }
}

/// Solves an 8 × 8 linear system by Gaussian elimination with partial pivoting.
fn solve8(mut a: [[f64; 8]; 8], mut b: [f64; 8]) -> Option<[f64; 8]> {
    for col in 0..8 {
        let piv = (col..8).max_by(|&r, &s| a[r][col].abs().total_cmp(&a[s][col].abs()))?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..8 {
            let f = a[r][col] / a[col][col];
            for k in col..8 {
                a[r][k] -= f * a[col][k];
            }
            b[r] -= f * b[col];
        }
    }
    let mut x = [0.0; 8];
    for r in (0..8).rev() {
        x[r] = (b[r] - (r + 1..8).map(|k| a[r][k] * x[k]).sum::<f64>()) / a[r][r];
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{hatch_at, CELL, PERIOD};

    /// Small cells land where they are, not half a stroke away: with cells
    /// of 7 or 8 px, contrast hardly tells the two apart.
    #[test]
    fn small_cells_located() {
        use crate::chart::shoot_chart;
        use crate::sim::{CameraModel, PrintModel};
        let codes = CodeSet::chart();
        for (seed, px) in [(1, 7.0), (2, 8.0), (3, 8.0)] {
            let mut rng = crate::codes::Rng::new(seed);
            let at = (700.25, 1200.5);
            let cam = CameraModel { width: 400, height: 400, px_per_cell: px, angle: 0.39, blur_px: 0.6, noise: 3.0, ..Default::default() };
            let s = shoot_chart(&codes, &|_, _| 0.35, at, &PrintModel::default(), &cam, &mut rng);
            let (_, cells) = locate_cells(s.width, s.height, Pixels::Rgb(&s.rgb), &codes).expect("a fix");
            assert!(cells.len() > 1000, "{px} px: {} cells", cells.len());
            // Chart position of each cell's image position, less its own.
            let (sn, cs) = cam.angle.sin_cos();
            let off = |c: &Cell| {
                let (x, y) = (c.x + 0.5 - 200.0, c.y + 0.5 - 200.0);
                (at.0 + (cs * x - sn * y) / px - c.i as f64).hypot(at.1 + (sn * x + cs * y) / px - c.j as f64)
            };
            let far = cells.iter().filter(|c| off(c) > 0.15).count();
            assert!(far * 100 < cells.len(), "{px} px: {far} of {} cells out of place", cells.len());
        }
    }

    /// A payload chart's cells are measured as well as a plain chart's, though
    /// its data cells don't follow the position code.
    #[test]
    fn payload_charts_measure_as_well() {
        use crate::chart::shoot_chart;
        use crate::payload::{Message, Payload};
        use crate::sim::{CameraModel, PrintModel};
        let plain = CodeSet::chart();
        let link = plain.clone().with_payload(Message::new(&Payload::Url("https://example.com/a".into())).unwrap());
        let cam = CameraModel { width: 480, height: 360, px_per_cell: 9.0, noise: 8.0, ..Default::default() };
        let measured = |printed: &CodeSet| {
            let s = shoot_chart(printed, &|_, _| 0.5, (700.3, 1200.6), &PrintModel::default(), &cam, &mut crate::codes::Rng::new(1));
            let (_, cells) = locate_cells(s.width, s.height, Pixels::Rgb(&s.rgb), &plain).expect("a fix");
            let off = lattice_residuals(&cells);
            (cells.len() as f64, (off.iter().map(|d| d.0 * d.0 + d.1 * d.1).sum::<f64>() / off.len() as f64).sqrt())
        };
        let ((n0, rms0), (n, rms)) = (measured(&plain), measured(&link));
        assert!(n > 0.95 * n0 && rms < 1.2 * rms0, "{n} cells, RMS {rms}; plain {n0}, {rms0}");
    }

    /// Under strong perspective, the lattice maps image points back to the
    /// cells they came from, and a cell moved by a known amount in chart
    /// cells shows that amount, wherever perspective puts it.
    #[test]
    fn residuals_in_cells() {
        // Chart cell (i, j) → image px: near cells 3× the size of far ones.
        let h = |i: f64, j: f64| {
            let w = 1.0 + 0.02 * j;
            ((40.0 * i + 5.0 * j + 100.0) / w, (8.0 * i + 30.0 * j + 50.0) / w)
        };
        let moved = [((10, 3), (0.3, -0.2)), ((2, 90), (-0.25, 0.4))];
        let mut cells = Vec::new();
        for j in 0..100 {
            for i in 0..20 {
                let d = moved.iter().find(|m| m.0 == (i, j)).map_or((0.0, 0.0), |m| m.1);
                let (x, y) = h(i as f64 + d.0, j as f64 + d.1);
                cells.push(Cell { i, j, x, y });
            }
        }
        let lat = LatticeFit::new(&cells);
        let (i, j) = lat.cell_at(lat.at(7.25, 61.5).0, lat.at(7.25, 61.5).1);
        assert!((i - 7.25).abs() < 1e-9 && (j - 61.5).abs() < 1e-9, "{i} {j}");
        let r = lattice_residuals(&cells);
        for (c, d) in cells.iter().zip(&r) {
            let want = moved.iter().find(|m| m.0 == (c.i, c.j)).map_or((0.0, 0.0), |m| m.1);
            assert!((d.0 - want.0).abs() < 0.01 && (d.1 - want.1).abs() < 0.01, "cell {} {}: {d:?}, want {want:?}", c.i, c.j);
        }
    }

    /// A screen chart as the phone sees one jigsaw piece: chart cells 0..60
    /// square, with a round socket (radius 6 cells, center (54, 30)) cut out of
    /// its right side, so the table shows through. To the left lies a
    /// neighboring piece whose hatch lines belong elsewhere on the chart; everything
    /// else is table. 10 px per cell, rotated 12°, blurred and noisy.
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
        let (w, h) = (1100usize, 820usize);
        let (s, a) = (10.0f64, 12f64.to_radians());
        let (c, sn) = (s * a.cos(), s * a.sin());
        let hom = [c, -sn, 480.0, sn, c, 50.0, 0.0, 0.0, 1.0];
        let inv = invert(&hom).unwrap();
        let table = [0.42f32, 0.30, 0.18];
        // Color of the picture under chart point (u, v): smooth, saturated.
        let picture = |u: f64, v: f64| [0.55 + 0.35 * (u * 0.11).sin(), 0.45 + 0.3 * (v * 0.09).cos(), 0.6 + 0.3 * ((u + v) * 0.07).sin()];
        // One screen-chart pixel: the picture darkened where a hatch line runs
        // (as `astrolabel encode --screen` draws it; cell centers at integers).
        let chart = |u: f64, v: f64, du: i64, dv: i64| {
            let cf = CELL as f64;
            let (cx, cy) = ((u + 0.5 + du as f64) * cf, (v + 0.5 + dv as f64) * cf);
            let bit = codes.cell_bit((cx / cf).floor() as i64, (cy / cf).floor() as i64);
            let dark = if hatch_at(cx, cy, bit, 0.5 * PERIOD as f32) { 0.35 } else { 0.0 };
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
        // A neighboring piece's hatch lines near the shared cut can pass now
        // and then in small clumps (as on the phone: harmless strays). How
        // many depends on the bits that meet there, from none to near a
        // hundred, so judge the middle one of five places on the chart.
        let mut strays: Vec<usize> = (0..5usize)
            .map(|n| {
                let mut codes = CodeSet::chart();
                // The same scene n masks on: the mask stays in step.
                let (x, y) = (n * codes.mask_w * codes.il, n * codes.mask_h * codes.il);
                codes.hx.rotate_left(x);
                codes.hy.rotate_left(y);
                strays_beside_the_piece(codes)
            })
            .collect();
        strays.sort();
        assert!(strays[2] <= 30, "neighbor cells claimed: {strays:?}");
    }

    /// Glare on the very spot the fix is at doesn't lose the piece.
    #[test]
    fn region_starts_beside_glare() {
        let codes = CodeSet::chart();
        let sc = scene(&codes);
        let (gx, gy) = apply(&sc.hom, 30.0, 30.0).unwrap();
        let found = |glare: f64| {
            let rgb = |x: f64, y: f64| {
                let p = sc.px[y.round() as usize * sc.w + x.round() as usize];
                if (x - gx).hypot(y - gy) < glare {
                    [255.0; 3]
                } else {
                    p.map(|v| v as f64 * 255.0)
                }
            };
            verified_region(sc.w, sc.h, rgb, &sc.hom, &codes, 30.0, 30.0, &RegionParams::default()).count()
        };
        let (clean, glare) = (found(0.0), found(50.0));
        assert!(clean > 100 && glare > clean * 9 / 10, "{clean} blocks, {glare} with glare");
    }

    /// Checks the region found in [`scene`], and returns how many cells of
    /// the neighboring piece it claims.
    fn strays_beside_the_piece(codes: CodeSet) -> usize {
        let sc = scene(&codes);
        // Bilinear, as the app samples camera frames.
        let rgb = |x: f64, y: f64| -> [f64; 3] {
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
        stray
    }

    #[test]
    fn locate_cells_finds_the_piece() {
        let codes = CodeSet::chart();
        let sc = scene(&codes);
        let rgb: Vec<u8> = sc.px.iter().flat_map(|p| p.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)).collect();
        let gray: Vec<u8> = rgb.chunks(3).map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8).collect();
        for pixels in [Pixels::Rgb(&rgb), Pixels::Gray(&gray)] {
            check_located(&sc, &codes, pixels);
        }
    }

    fn check_located(sc: &Scene, codes: &CodeSet, pixels: Pixels) {
        let (_fix, cells) = locate_cells(sc.w, sc.h, pixels, codes).expect("fix");
        assert!(cells.len() > 3000, "{} cells", cells.len());
        // The scene's chart is at its own origin. Cells on the piece (or a
        // couple of cells from its edge) are where the scene's homography
        // puts them; a few strays on the neighboring piece are allowed, as
        // in `region_follows_the_piece`, but none on the table.
        let (mut worst, mut stray): (f64, usize) = (0.0, 0);
        for c in &cells {
            let (u, v) = (c.i as f64, c.j as f64);
            if (-2.5..61.5).contains(&u) && (-2.5..61.5).contains(&v) {
                let (x, y) = apply(&sc.hom, u, v).unwrap();
                worst = worst.max((x - c.x).hypot(y - c.y));
            } else {
                assert!(on_neighbor(u, v), "table cell ({}, {}) claimed", c.i, c.j);
                stray += 1;
            }
        }
        // No bias and little jitter (cells are 10 px here; the picture's
        // tones and the blur and noise leave a few hundredths of a px).
        let e: Vec<(f64, f64)> = cells
            .iter()
            .filter(|c| (-2..62).contains(&c.i) && (-2..62).contains(&c.j))
            .map(|c| {
                let (x, y) = apply(&sc.hom, c.i as f64, c.j as f64).unwrap();
                (c.x - x, c.y - y)
            })
            .collect();
        let n = e.len() as f64;
        let (mx, my) = (e.iter().map(|v| v.0).sum::<f64>() / n, e.iter().map(|v| v.1).sum::<f64>() / n);
        let sd = (e.iter().map(|v| (v.0 - mx).powi(2) + (v.1 - my).powi(2)).sum::<f64>() / n).sqrt();
        assert!(mx.hypot(my) < 0.05, "bias ({mx:.3}, {my:.3}) px");
        assert!(sd < 0.1, "jitter {sd:.3} px");
        assert!(worst < 0.6, "position off by {worst:.2} px");
        assert!(stray <= 30, "{stray} neighbor cells claimed");
    }

    /// The fix's homography and the located cells share one pixel convention
    /// (pixel (x, y) centered at (x, y)): no half-pixel offset between them,
    /// and the fix's position is at the image center, ((w − 1)/2, (h − 1)/2).
    #[test]
    fn fix_homography_has_integer_pixel_centers() {
        use crate::codes::Rng;
        use crate::sim::{CameraModel, PrintModel};
        let codes = CodeSet::chart();
        for seed in 0..3u64 {
            let mut rng = Rng::new(seed + 7);
            let cam = CameraModel {
                width: 600,
                height: 500,
                px_per_cell: 10.0,
                angle: 0.4 + seed as f64,
                noise: 1.0,
                blur_px: 0.6,
                shading: 0.0,
                ..Default::default()
            };
            let s = crate::chart::shoot_chart(&codes, &|_, _| 0.45, (500.3 + seed as f64 * 13.1, 700.7), &PrintModel::default(), &cam, &mut rng);
            let (fix, cells) = locate_cells(s.width, s.height, Pixels::Rgb(&s.rgb), &codes).expect("fix");
            assert!(cells.len() > 1000, "{} cells", cells.len());
            let (cx, cy) = apply(&fix.homography, fix.x, fix.y).unwrap();
            assert!((cx - (s.width as f64 - 1.0) / 2.0).hypot(cy - (s.height as f64 - 1.0) / 2.0) < 1e-6, "center ({cx:.3}, {cy:.3})");
            let n = cells.len() as f64;
            let (mut dx, mut dy) = (0.0, 0.0);
            for c in &cells {
                let (x, y) = apply(&fix.homography, c.i as f64, c.j as f64).unwrap();
                dx += (c.x - x) / n;
                dy += (c.y - y) / n;
            }
            assert!(dx.hypot(dy) < 0.15, "seed {seed}: cells − fix.h = ({dx:.3}, {dy:.3}) px");
        }
    }
}
