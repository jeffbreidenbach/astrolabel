//! Which part of an image a fix actually describes.
//!
//! A fix's homography is measured from a small window. Elsewhere in the image
//! it may not hold: the chart may end (a cut edge, a gap between pieces, the
//! table), a neighbouring piece may sit at another place and angle, or the
//! homography may simply drift far from where it was measured. Every cell's
//! code is known, though, so the homography can be checked cell by cell: it
//! predicts where each dot is and which way it should be nudged.
//!
//! Cells are checked in blocks of `block × block`. A block passes when the
//! measured nudges correlate with the code's (after removing the block's mean
//! nudge, which blur and tone gradients bias). The region is the passing
//! blocks connected to the block under the fix, plus small holes closed.

use crate::codes::CodeSet;
use crate::encode::{dir_index, dir_sign};

#[derive(Clone, Debug)]
pub struct RegionParams {
    /// Block side, cells.
    pub block: i64,
    /// Minimum normalised correlation for a block to pass.
    pub threshold: f64,
    /// Ignore cells farther than this from the fix (cells, square).
    pub max_cells: f64,
    /// Fewest measurable cells for a block to be judged.
    pub min_cells: usize,
    /// On the region's edge, 2 × 2-cell parts of a block are kept only if
    /// their own correlation reaches this (so cut edges are followed closely).
    pub edge_threshold: f64,
    /// Near the region's edge, a cell is kept if the correlation over its
    /// 3 × 3 neighbourhood reaches this.
    pub cell_threshold: f64,
    /// For an unconfirmed fix: require most of the 3 × 3 blocks around it to
    /// pass and the region to reach `min_blocks`, or return an empty region.
    pub strict: bool,
    pub min_blocks: usize,
}

impl Default for RegionParams {
    fn default() -> Self {
        RegionParams { block: 4, threshold: 0.3, max_cells: 200.0, min_cells: 10, edge_threshold: 0.5, cell_threshold: 0.3, strict: false, min_blocks: 12 }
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
        ca / det, -(b * i - c * h) / det, (b * f - c * e) / det,
        cb / det, (a * i - c * g) / det, -(a * f - c * d) / det,
        cc / det, -(a * h - b * g) / det, (a * e - b * d) / det,
    ])
}

/// Finds the region of a `width × height` image where the homography `h`
/// (chart cells → image pixels) of a fix at chart (fx, fy) holds.
/// `darkness(x, y)` samples ink darkness (larger = darker) at image pixel (x, y).
pub fn verified_region(
    width: usize,
    height: usize,
    darkness: impl Fn(f64, f64) -> f64,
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
    // Per cell: first moments of darkness along the cell axes, and the code's
    // nudge direction; NaN where the cell is not fully inside the image.
    let mut mx = vec![f64::NAN; ncell];
    let mut my = vec![0.0; ncell];
    let mut sg = vec![(0.0, 0.0); ncell];

    // 4 × 4 samples per cell, at the centres of a 4 × 4 split of the cell.
    const S: usize = 4;
    let offs: [f64; S] = std::array::from_fn(|k| (k as f64 + 0.5) / S as f64 - 0.5);
    let (ci0, cj0) = (bx0 * bs, by0 * bs);
    for r in 0..rows * bs as usize {
        for c in 0..cw {
            let (i, j) = (ci0 + c as i64, cj0 + r as i64);
            let (fi, fj) = (i as f64, j as f64);
            // Cell centre and its two half-cell axes (affine within the cell).
            let (Some(cc), Some(ex), Some(ey)) = (apply(h, fi, fj), apply(h, fi + 0.5, fj), apply(h, fi, fj + 0.5)) else {
                continue;
            };
            let (ax, ay) = (2.0 * (ex.0 - cc.0), 2.0 * (ex.1 - cc.1));
            let (bx, by) = (2.0 * (ey.0 - cc.0), 2.0 * (ey.1 - cc.1));
            let reach = (ax.abs() + bx.abs()).max(ay.abs() + by.abs()) * 0.5 + 1.0;
            if cc.0 < reach || cc.1 < reach || cc.0 > w - 1.0 - reach || cc.1 > ht - 1.0 - reach {
                continue;
            }
            let (mut sx, mut sy) = (0.0, 0.0);
            for &v in &offs {
                for &u in &offs {
                    let d = darkness(cc.0 + u * ax + v * bx, cc.1 + u * ay + v * by);
                    sx += d * u;
                    sy += d * v;
                }
            }
            let (hb, vb) = codes.cell_bits(i, j);
            let k = r * cw + c;
            mx[k] = sx;
            my[k] = sy;
            sg[k] = dir_sign(dir_index(hb, vb));
        }
    }
    let cells_of = |bc: usize, br: usize| {
        let b = bs as usize;
        (0..b).flat_map(move |dr| (0..b).map(move |dc| (br * b + dr) * cw + bc * b + dc))
    };
    // Correlation of the measured nudges with the code's over `ks`, after
    // removing the mean nudge (ma, mb).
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
    let mut mean = vec![(0.0, 0.0); cols * rows];
    for br in 0..rows {
        for bc in 0..cols {
            let (mut sa, mut sb, mut n) = (0.0, 0.0, 0);
            for k in cells_of(bc, br) {
                if !mx[k].is_nan() {
                    sa += mx[k];
                    sb += my[k];
                    n += 1;
                }
            }
            if n < p.min_cells {
                continue;
            }
            let (ma, mb) = (sa / n as f64, sb / n as f64);
            mean[br * cols + bc] = (ma, mb);
            score[br * cols + bc] = corr(&mut cells_of(bc, br), ma, mb).0 as f32;
        }
    }

    // Grow from the block under the fix through passing blocks.
    let mut region = Region { block: bs, bx0, by0, cols, rows, inside: vec![false; cols * rows], score, cells: vec![false; ncell] };
    let pass: Vec<bool> = region.score.iter().map(|&s| s.is_finite() && s as f64 >= p.threshold).collect();
    let start = (fx.round() as i64).div_euclid(bs);
    let start_y = (fy.round() as i64).div_euclid(bs);
    let centre_ok = !p.strict || {
        let n = (-1..=1)
            .flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)))
            .filter(|&(dx, dy)| region.index(start + dx, start_y + dy).is_some_and(|k| pass[k]))
            .count();
        n >= 5
    };
    if let Some(k0) = region.index(start, start_y).filter(|_| centre_ok) {
        let mut stack = vec![k0];
        region.inside[k0] = true;
        while let Some(k) = stack.pop() {
            let (r, c) = ((k / cols) as i64, (k % cols) as i64);
            for (dr, dc) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let (rr, cc) = (r + dr, c + dc);
                if rr < 0 || cc < 0 || rr >= rows as i64 || cc >= cols as i64 {
                    continue;
                }
                let kk = rr as usize * cols + cc as usize;
                if pass[kk] && !region.inside[kk] {
                    region.inside[kk] = true;
                    stack.push(kk);
                }
            }
        }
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
        // Close small notches: a block with at least 3 of 4 neighbours inside joins.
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

    if p.strict && region.count() < p.min_blocks {
        region.inside.iter_mut().for_each(|v| *v = false);
        return region;
    }
    // Cell mask. Blocks wholly surrounded by region blocks count whole; near
    // the region's edge (within one block, either side) each cell is judged by
    // its own 3 × 3 neighbourhood, so a cut edge is followed to the cell rather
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
            interior[k] = nb.clone().all(|(dr, dc)| at(br + dr, bc + dc));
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
    let mut on = vec![false; crow * ccol];
    for r in 0..crow {
        for c in 0..ccol {
            let bk = block_of(r, c);
            if interior[bk] {
                on[r * ccol + c] = true;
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
            let own = !mx[r * ccol + c].is_nan() && amp(r * ccol + c) >= 0.3 * typical;
            on[r * ccol + c] = m >= 5 && s >= p.cell_threshold && a >= 0.5 * typical && own;
        }
    }
    // Smooth: majority of the 3 × 3 neighbourhood, twice.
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
                on[r * ccol + c] = cnt >= 5;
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
    for k in 0..crow * ccol {
        region.cells[k] = !out[k];
    }
    region
}
