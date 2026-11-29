//! The app's map: the chart rebuilt in chart coordinates from camera frames.
//!
//! Each accepted fix gives a homography from chart cells to frame pixels, so
//! every map pixel the camera can see looks up the frame pixel that shows it;
//! that undoes the perspective. Views are blended: each map pixel keeps a
//! running weight, and every view adds its color in proportion to how sure
//! it is there — how strongly the dots in that block agree with the code,
//! less with distance from the fix (where the homography drifts), and less
//! again for a fix the decoder did not accept. Where views disagree, the
//! more confident one dominates the blend; but a painted pixel is drawn
//! opaque however little weight it has, since with nothing competing a
//! translucent pixel only shows good picture darker.
//!
//! Pixels live in tiles of TILE × TILE map pixels (TILE_CELLS cells at PPC
//! pixels per cell), created when first painted.

use astrolabe_core::codes::CodeSet;
use astrolabe_core::region::{verified_region, RegionParams};
use std::collections::HashMap;

pub const PPC: f64 = 6.0;
pub const TILE: usize = 240;

/// A fix this far (cells) outside everything painted starts a new map.
const NEW_MAP_CELLS: f64 = 400.0;

/// Distance from the fix (cells) at which a view's weight halves.
const HALF_CELLS: f64 = 60.0;
/// Weight below which a pixel is drawn translucent: only pixels near a cut
/// that barely differ from the table get so little.
const OPAQUE: f32 = 0.05;
/// Weight cap: past it, new views still blend in at w / CAP.
const CAP: f32 = 4.0;
/// Cells within this distance of a region's edge are judged one by one, so
/// some are table; they count EDGE_WEIGHT of a view, and where a
/// neighboring piece's own (confident) view covers the same spot, it wins.
const EDGE_CELLS: i64 = 2;
const EDGE_WEIGHT: f64 = 0.3;
/// The region grows by this many cells for painting (edge pixels only).
const GROW_CELLS: i64 = 1;
/// Near an edge, a pixel counts fully once its color is this fraction of
/// the way from the table's (beyond the table's own variation) to the
/// piece's typical distance from it, and not at all within the table's own.
const TABLE_MARGIN: f64 = 0.3;

/// How much a pixel of color `c` near a region's edge looks like chart
/// rather than the table beside it (0–1), for this frame. The table is
/// whatever lies 2–4 cells outside the region: black, white or wood, it is
/// told apart by color distance, not by being darker or lighter.
fn table_test(region: &astrolabe_core::region::Region, frame: &Frame, m: &[f64; 9]) -> impl Fn([f64; 3]) -> f64 {
    let near = region.dilated_cells(2);
    let far = region.dilated_cells(4);
    let cw = region.cols as i64 * region.block;
    let (ci0, cj0) = (region.bx0 * region.block, region.by0 * region.block);
    let (mut t, mut p): (Vec<[f64; 3]>, Vec<[f64; 3]>) = (Vec::new(), Vec::new());
    for (k, (&f, &n)) in far.iter().zip(&near).enumerate() {
        let (i, j) = (ci0 + k as i64 % cw, cj0 + k as i64 / cw);
        let into = if region.cells[k] {
            &mut p
        } else if f && !n {
            &mut t
        } else {
            continue;
        };
        if let Some((x, y)) = region.to_image(m, i as f64, j as f64) {
            if x >= 0.0 && y >= 0.0 && x < frame.w as f64 - 1.0 && y < frame.h as f64 - 1.0 {
                into.push(frame.rgb_f(x, y));
            }
        }
    }
    let pct = |v: &mut Vec<f64>, q: f64| -> f64 {
        let k = ((v.len() - 1) as f64 * q) as usize;
        *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1
    };
    // Too little table in view (the frame is all chart): nothing is table.
    let seen = t.len() >= 20 && !p.is_empty();
    let (tc, floor, scale) = if seen {
        let tc: [f64; 3] = std::array::from_fn(|ch| pct(&mut t.iter().map(|c| c[ch]).collect(), 0.5));
        let dist = |c: &[f64; 3]| (0..3).map(|ch| (c[ch] - tc[ch]).abs()).sum::<f64>();
        let floor = pct(&mut t.iter().map(dist).collect(), 0.75);
        let typical = pct(&mut p.iter().map(dist).collect(), 0.5);
        (tc, floor, TABLE_MARGIN * (typical - floor).max(12.0))
    } else {
        ([0.0; 3], f64::NEG_INFINITY, 1.0)
    };
    move |c: [f64; 3]| {
        if !seen {
            return 1.0;
        }
        let d = (0..3).map(|ch| (c[ch] - tc[ch]).abs()).sum::<f64>();
        ((d - floor) / scale).clamp(0.0, 1.0)
    }
}

/// Weight of one view of a block from its dot correlation `s`.
fn score_weight(s: f32) -> f64 {
    // Filled-in gaps (unmeasured) count a little; 0.3 → 0.25, ≥ 0.8 → 1.
    if !s.is_finite() {
        0.15
    } else {
        ((s as f64 - 0.3) / 0.5 * 0.75 + 0.25).clamp(0.1, 1.0)
    }
}

/// Per block of the region: the weight one view gives it (None outside).
/// A block inside a verified region is registered by its neighbors, so weak
/// dots there (dark or saturated picture, a filled gap) mean little was
/// readable, not that the geometry is wrong: it takes at least 0.8 × its
/// region neighbors' mean, instead of staying faint as a dark square.
fn block_weights(region: &astrolabe_core::region::Region) -> Vec<Option<f64>> {
    let (cols, rows) = (region.cols as i64, region.rows as i64);
    let own: Vec<Option<f64>> = (0..region.inside.len()).map(|k| region.inside[k].then(|| score_weight(region.score[k]))).collect();
    (0..rows * cols)
        .map(|k| {
            let w = own[k as usize]?;
            let (c, r) = (k % cols, k / cols);
            let (mut sum, mut n) = (0.0, 0);
            for dr in -1..=1 {
                for dc in -1..=1 {
                    let (cc, rr) = (c + dc, r + dr);
                    if (dc, dr) != (0, 0) && cc >= 0 && rr >= 0 && cc < cols && rr < rows {
                        if let Some(v) = own[(rr * cols + cc) as usize] {
                            sum += v;
                            n += 1;
                        }
                    }
                }
            }
            Some(if n > 0 { w.max(0.8 * sum / n as f64) } else { w })
        })
        .collect()
}

/// Cells of the region within `r` cells (square) of a cell outside it.
fn edge_cells(region: &astrolabe_core::region::Region, r: i64) -> Vec<bool> {
    let cw = region.cols as i64 * region.block;
    let ch = region.rows as i64 * region.block;
    let at = |x: i64, y: i64| x < 0 || y < 0 || x >= cw || y >= ch || !region.cells[(y * cw + x) as usize];
    // Separable dilation of the outside, then intersect with the region.
    let mut tmp = vec![false; region.cells.len()];
    for y in 0..ch {
        for x in 0..cw {
            tmp[(y * cw + x) as usize] = (x - r..=x + r).any(|xx| at(xx, y));
        }
    }
    let mut out = vec![false; region.cells.len()];
    for y in 0..ch {
        for x in 0..cw {
            let k = (y * cw + x) as usize;
            out[k] = region.cells[k] && (y - r..=y + r).any(|yy| yy >= 0 && yy < ch && tmp[(yy * cw + x) as usize] || yy < 0 || yy >= ch);
        }
    }
    out
}

pub struct Tile {
    /// 0xAARRGGBB as shown (opaque once painted with any real weight).
    pub px: Vec<u32>,
    /// Blended color (0–255) and accumulated weight (0 = never painted).
    rgb: Vec<[f32; 3]>,
    w: Vec<f32>,
    /// The view that contributed most to each pixel (0 = none) and its weight,
    /// so pieces can be outlined where neighboring pixels came from different
    /// pieces.
    own: Vec<u32>,
    own_w: Vec<f32>,
    pub version: u32,
}

#[derive(Default)]
pub struct Map {
    pub tiles: HashMap<(i32, i32), Tile>,
    /// Chart extent (cells: minX, minY, maxX, maxY) the last paint wrote.
    pub last_bounds: [f64; 4],
    /// minX, minY, maxX, maxY of painted pixels, in cells.
    pub bounds: Option<[f64; 4]>,
    pub generation: u32,
    /// Pieces: every paint is a view with its own id (index; 0 = none), and
    /// views are merged (union-find parent links) when one repaints enough of
    /// another's interior: then they show the same piece. Views of two pieces
    /// meet only along the cut, at their edges, so they stay apart.
    pub parent: Vec<u32>,
    /// Telemetry from the last paint: for rings 0–20, 20–40, 40–60, 60–80,
    /// 80+ cells from the fix, blocks measured, passing, and in the region.
    /// Then the centroid of the last painted region, cells × 10, and 1 if any.
    pub rings: [i32; 18],
    /// Last paint: region blocks, and the correction (cells) at the fix.
    pub last_blocks: usize,
    pub last_seed: (f64, f64),
}

/// A view joins the piece of an earlier view when at least this fraction of
/// its interior pixels repaints that view's.
const SAME_PIECE: f64 = 0.2;

/// One YUV_420_888 frame.
pub struct Frame<'a> {
    pub w: usize,
    pub h: usize,
    pub y: &'a [u8],
    pub y_row: usize,
    pub y_pix: usize,
    pub u: &'a [u8],
    pub u_row: usize,
    pub u_pix: usize,
    pub v: &'a [u8],
    pub v_row: usize,
    pub v_pix: usize,
}

impl Frame<'_> {
    /// Bilinear luma at (x, y).
    fn luma(&self, x: f64, y: f64) -> f64 {
        let (ix, iy) = (x.max(0.0) as usize, y.max(0.0) as usize);
        let (ax, ay) = (x - ix as f64, y - iy as f64);
        (1.0 - ay) * ((1.0 - ax) * self.lum(ix, iy) + ax * self.lum(ix + 1, iy)) + ay * ((1.0 - ax) * self.lum(ix, iy + 1) + ax * self.lum(ix + 1, iy + 1))
    }

    fn lum(&self, x: usize, y: usize) -> f64 {
        self.y.get(y * self.y_row + x * self.y_pix).copied().unwrap_or(0) as f64
    }

    /// Bilinear luma and chroma at (x, y), as red, green, blue (0–255).
    fn rgb_f(&self, x: f64, y: f64) -> [f64; 3] {
        let yy = self.luma(x, y);
        // Chroma is half resolution: sample centers at (2c + 0.5, 2r + 0.5).
        let (hx, hy) = (((x - 0.5) / 2.0).max(0.0), ((y - 0.5) / 2.0).max(0.0));
        let (cx, cy) = (hx as usize, hy as usize);
        let (ax, ay) = (hx - cx as f64, hy - cy as f64);
        let ch = |p: &[u8], row: usize, pix: usize, c: usize, r: usize| p.get(r * row + c * pix).copied().unwrap_or(128) as f64 - 128.0;
        let bil = |p: &[u8], row: usize, pix: usize| {
            (1.0 - ay) * ((1.0 - ax) * ch(p, row, pix, cx, cy) + ax * ch(p, row, pix, cx + 1, cy))
                + ay * ((1.0 - ax) * ch(p, row, pix, cx, cy + 1) + ax * ch(p, row, pix, cx + 1, cy + 1))
        };
        let (u, v) = (bil(self.u, self.u_row, self.u_pix), bil(self.v, self.v_row, self.v_pix));
        [yy + 1.402 * v, yy - 0.344136 * u - 0.714136 * v, yy + 1.772 * u].map(|c| c.clamp(0.0, 255.0))
    }

    /// Bilinear luma and nearest chroma at (sx, sy), as 0xffRRGGBB.
    fn rgb(&self, sx: f64, sy: f64) -> u32 {
        let (ix, iy) = (sx as usize, sy as usize);
        let (ax, ay) = (sx - ix as f64, sy - iy as f64);
        let yy =
            (1.0 - ay) * ((1.0 - ax) * self.lum(ix, iy) + ax * self.lum(ix + 1, iy)) + ay * ((1.0 - ax) * self.lum(ix, iy + 1) + ax * self.lum(ix + 1, iy + 1));
        let (cx, cy) = (ix / 2, iy / 2);
        let u = self.u.get(cy * self.u_row + cx * self.u_pix).copied().unwrap_or(128) as f64 - 128.0;
        let v = self.v.get(cy * self.v_row + cx * self.v_pix).copied().unwrap_or(128) as f64 - 128.0;
        // Full-range BT.601, as camera YUV is.
        let c = |x: f64| x.round().clamp(0.0, 255.0) as u32;
        0xff00_0000 | c(yy + 1.402 * v) << 16 | c(yy - 0.344136 * u - 0.714136 * v) << 8 | c(yy + 1.772 * u)
    }
}

impl Map {
    pub fn clear(&mut self) {
        self.tiles.clear();
        self.bounds = None;
        self.parent.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    /// Paints what `frame` shows within `r_max` cells (square) of the fix at
    /// (fx, fy), given the homography `m` (chart cells → frame pixels), but
    /// only the cells where the fix is confirmed by the dots themselves (see
    /// astrolabe_core::region): the piece of chart the fix was read from, not
    /// the table, other pieces, or areas where the homography has drifted.
    /// Returns the number of map pixels written.
    pub fn paint(&mut self, frame: &Frame, m: &[f64; 9], fx: f64, fy: f64, r_max: f64, codes: &CodeSet) -> usize {
        let far = self.bounds.is_some_and(|b| (b[0] - fx).max(fx - b[2]).max(b[1] - fy).max(fy - b[3]) > NEW_MAP_CELLS);
        let sample = |x: f64, y: f64| frame.rgb_f(x, y);
        let params = RegionParams { max_cells: r_max, seed_search: 0.25, ..Default::default() };
        let region = verified_region(frame.w, frame.h, sample, m, codes, fx, fy, &params);
        self.last_blocks = region.count();
        self.last_seed = region.offset_at(fx, fy);
        self.rings = [0; 18];
        for r in 0..region.rows {
            for c in 0..region.cols {
                let k = r * region.cols + c;
                let s = region.score[k];
                if !s.is_finite() {
                    continue;
                }
                let b = region.block as f64;
                let (cx, cy) = (((region.bx0 + c as i64) as f64 + 0.5) * b, ((region.by0 + r as i64) as f64 + 0.5) * b);
                let ring = ((((cx - fx).powi(2) + (cy - fy).powi(2)).sqrt() / 20.0) as usize).min(4);
                self.rings[ring * 3] += 1;
                self.rings[ring * 3 + 1] += (s >= 0.3) as i32;
                self.rings[ring * 3 + 2] += region.inside[k] as i32;
            }
        }
        {
            let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
            for r in 0..region.rows {
                for c in 0..region.cols {
                    if region.inside[r * region.cols + c] {
                        let b = region.block as f64;
                        sx += ((region.bx0 + c as i64) as f64 + 0.5) * b;
                        sy += ((region.by0 + r as i64) as f64 + 0.5) * b;
                        n += 1.0;
                    }
                }
            }
            if n > 0.0 {
                self.rings[15] = (sx / n * 10.0).round() as i32;
                self.rings[16] = (sy / n * 10.0).round() as i32;
                self.rings[17] = 1;
            }
        }
        let Some((rx0, ry0, rx1, ry1)) = region.cell_bounds() else { return 0 };
        // Start a new map only once the dots confirm the far fix.
        if far {
            if region.count() < 12 {
                return 0;
            }
            self.clear();
        }
        let edge = edge_cells(&region, EDGE_CELLS);
        // This view's id; id 0 means "no view".
        if self.parent.is_empty() {
            self.parent.push(0);
        }
        let id = self.parent.len() as u32;
        self.parent.push(id);
        let mut overlap: HashMap<u32, usize> = HashMap::new();
        let mut interior = 0usize;
        // Painted: the region grown by GROW cells, so a cut edge's last
        // partial cells are not lost; but near the edge only pixels clearly
        // unlike the table (in color) count, so the gap and table along a cut are
        // not painted into the neighboring piece's place.
        let grown = region.dilated_cells(GROW_CELLS);
        let (rx0, ry0, rx1, ry1) = (rx0 - GROW_CELLS, ry0 - GROW_CELLS, rx1 + GROW_CELLS, ry1 + GROW_CELLS);
        let chart_like = table_test(&region, frame, m);
        // Chart region the frame covers: its corners traced back, clipped to r_max.
        let (mut x0, mut y0, mut x1, mut y1) = (rx0 as f64 - 0.5, ry0 as f64 - 0.5, rx1 as f64 + 0.5, ry1 as f64 + 0.5);
        if let Some(inv) = astrolabe_core::region::invert(m) {
            let (w, h) = (frame.w as f64, frame.h as f64);
            let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
            let mut ok = true;
            for (px, py) in [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)] {
                let ww = inv[6] * px + inv[7] * py + inv[8];
                if ww <= 0.0 {
                    ok = false;
                    break;
                }
                let (x, y) = ((inv[0] * px + inv[1] * py + inv[2]) / ww, (inv[3] * px + inv[4] * py + inv[5]) / ww);
                bb = [bb[0].min(x), bb[1].min(y), bb[2].max(x), bb[3].max(y)];
            }
            if ok {
                x0 = x0.max(bb[0]);
                y0 = y0.max(bb[1]);
                x1 = x1.min(bb[2]);
                y1 = y1.min(bb[3]);
            }
        }
        // Map pixel g covers chart x = (g + 0.5) / PPC − 0.5 (cell centers are integers).
        let g0x = ((x0 + 0.5) * PPC - 0.5).ceil() as i64;
        let g1x = ((x1 + 0.5) * PPC - 0.5).floor() as i64;
        let g0y = ((y0 + 0.5) * PPC - 0.5).ceil() as i64;
        let g1y = ((y1 + 0.5) * PPC - 0.5).floor() as i64;
        if g1x < g0x || g1y < g0y {
            return 0;
        }
        let block_w = block_weights(&region);
        let b = region.block;
        // Bilinear between block centers, so weight has no block-shaped steps.
        let weight_at = |cx: f64, cy: f64| -> f64 {
            let gx = (cx - (b as f64 - 1.0) / 2.0) / b as f64 - region.bx0 as f64;
            let gy = (cy - (b as f64 - 1.0) / 2.0) / b as f64 - region.by0 as f64;
            let (x0, y0) = (gx.floor(), gy.floor());
            let (fx_, fy_) = (gx - x0, gy - y0);
            let own = (cx.round() as i64).div_euclid(b) - region.bx0;
            let own_r = (cy.round() as i64).div_euclid(b) - region.by0;
            let get = |c: i64, r: i64| -> Option<f64> {
                (c >= 0 && r >= 0 && (c as usize) < region.cols && (r as usize) < region.rows).then(|| block_w[r as usize * region.cols + c as usize]).flatten()
            };
            let fallback = get(own, own_r).unwrap_or(score_weight(f32::NAN));
            let (c0, r0) = (x0 as i64, y0 as i64);
            let w00 = get(c0, r0).unwrap_or(fallback);
            let w10 = get(c0 + 1, r0).unwrap_or(fallback);
            let w01 = get(c0, r0 + 1).unwrap_or(fallback);
            let w11 = get(c0 + 1, r0 + 1).unwrap_or(fallback);
            (w00 * (1.0 - fx_) + w10 * fx_) * (1.0 - fy_) + (w01 * (1.0 - fx_) + w11 * fx_) * fy_
        };
        let t = TILE as i64;
        let (wmax, hmax) = (frame.w as f64 - 1.0, frame.h as f64 - 1.0);
        let mut written = 0;
        let mut pb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for ty in g0y.div_euclid(t)..=g1y.div_euclid(t) {
            for tx in g0x.div_euclid(t)..=g1x.div_euclid(t) {
                let key = (tx as i32, ty as i32);
                let mut tile = self.tiles.remove(&key);
                let mut changed = false;
                for gy in g0y.max(ty * t)..=g1y.min(ty * t + t - 1) {
                    let cy = (gy as f64 + 0.5) / PPC - 0.5;
                    let row = ((gy - ty * t) * t) as usize;
                    for gx in g0x.max(tx * t)..=g1x.min(tx * t + t - 1) {
                        let cx = (gx as f64 + 0.5) / PPC - 0.5;
                        let (ci, cj) = (cx.round() as i64, cy.round() as i64);
                        let inside = region.contains(ci, cj);
                        if !inside && !region.mask_contains(&grown, ci, cj) {
                            continue;
                        }
                        let near_edge = !inside || region.mask_contains(&edge, ci, cj);
                        let d2 = (cx - fx).powi(2) + (cy - fy).powi(2);
                        let idx = row + (gx - tx * t) as usize;
                        let edge_k = if near_edge { EDGE_WEIGHT } else { 1.0 };
                        let wv = (weight_at(cx, cy) * edge_k / (1.0 + d2 / (HALF_CELLS * HALF_CELLS))) as f32;
                        // Through the region's drift correction, not the bare homography.
                        let Some((sx, sy)) = region.to_image(m, cx, cy) else { continue };
                        if !(sx >= 0.0 && sy >= 0.0 && sx < wmax && sy < hmax) {
                            continue;
                        }
                        let tl = tile.get_or_insert_with(|| Tile {
                            px: vec![0; TILE * TILE],
                            rgb: vec![[0.0; 3]; TILE * TILE],
                            w: vec![0.0; TILE * TILE],
                            own: vec![0; TILE * TILE],
                            own_w: vec![0.0; TILE * TILE],
                            version: 0,
                        });
                        let wv = if near_edge { wv * chart_like(frame.rgb_f(sx, sy)) as f32 } else { wv };
                        if wv <= 0.0 {
                            continue;
                        }
                        if !near_edge {
                            interior += 1;
                            if tl.own[idx] != 0 {
                                *overlap.entry(root(&self.parent, tl.own[idx])).or_default() += 1;
                            }
                        }
                        if wv >= tl.own_w[idx] {
                            tl.own[idx] = id;
                            tl.own_w[idx] = wv;
                        }
                        let c = frame.rgb(sx, sy);
                        let s = [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32];
                        let wt = tl.w[idx] + wv;
                        let k = wv / wt;
                        let o = &mut tl.rgb[idx];
                        for ch in 0..3 {
                            o[ch] += (s[ch] - o[ch]) * k;
                        }
                        tl.w[idx] = wt.min(CAP);
                        let a = (255.0 * (tl.w[idx] / OPAQUE).min(1.0)) as u32;
                        tl.px[idx] = a << 24 | (o[0] as u32) << 16 | (o[1] as u32) << 8 | o[2] as u32;
                        changed = true;
                        written += 1;
                        pb = [pb[0].min(cx), pb[1].min(cy), pb[2].max(cx), pb[3].max(cy)];
                    }
                }
                if let Some(mut tl) = tile {
                    if changed {
                        tl.version = tl.version.wrapping_add(1);
                    }
                    self.tiles.insert(key, tl);
                }
            }
        }
        // Join the pieces this view mostly repainted; outlines change, so
        // every tile is redrawn.
        let mut merged = false;
        for (r, n) in overlap {
            if n as f64 >= SAME_PIECE * interior as f64 {
                let a = root(&self.parent, id);
                if a != r {
                    self.parent[a as usize] = r;
                    merged = true;
                }
            }
        }
        if merged {
            for t in self.tiles.values_mut() {
                t.version = t.version.wrapping_add(1);
            }
        } else if written > 0 {
            // A new view's outline can reach into neighboring tiles' edges.
            let keys: Vec<(i32, i32)> = self.tiles.keys().copied().collect();
            let (t0x, t0y, t1x, t1y) =
                (g0x.div_euclid(TILE as i64) - 1, g0y.div_euclid(TILE as i64) - 1, g1x.div_euclid(TILE as i64) + 1, g1y.div_euclid(TILE as i64) + 1);
            for k in keys {
                if (t0x..=t1x).contains(&(k.0 as i64)) && (t0y..=t1y).contains(&(k.1 as i64)) {
                    if let Some(t) = self.tiles.get_mut(&k) {
                        t.version = t.version.wrapping_add(1);
                    }
                }
            }
        }
        self.last_bounds = pb;
        if written > 0 {
            self.bounds = Some(match self.bounds {
                None => pb,
                Some(b) => [b[0].min(pb[0]), b[1].min(pb[1]), b[2].max(pb[2]), b[3].max(pb[3])],
            });
        }
        written
    }

    /// A tile's pixels as shown: the blended colors, with a light line where
    /// neighboring pixels belong to different pieces. Cheap enough for the UI
    /// thread: one root lookup per run of equal owners, and the four
    /// neighboring tiles are read only along the shared edge.
    pub fn render(&self, tx: i32, ty: i32) -> Option<Vec<u32>> {
        let t = self.tiles.get(&(tx, ty))?;
        let n = TILE;
        let mut last = (0u32, 0u32);
        let mut piece = |o: u32| -> u32 {
            if o == 0 {
                return 0;
            }
            if o != last.0 {
                last = (o, root(&self.parent, o));
            }
            last.1
        };
        let me: Vec<u32> = t.own.iter().map(|&o| piece(o)).collect();
        // The neighbors' pixels along each edge: left, right, top, bottom.
        let edge = |dx: i32, dy: i32, piece: &mut dyn FnMut(u32) -> u32| -> Vec<u32> {
            let Some(nb) = self.tiles.get(&(tx + dx, ty + dy)) else { return vec![0; n] };
            (0..n)
                .map(|k| {
                    let (x, y) = match (dx, dy) {
                        (-1, _) => (n - 1, k),
                        (1, _) => (0, k),
                        (_, -1) => (k, n - 1),
                        _ => (k, 0),
                    };
                    piece(nb.own[y * n + x])
                })
                .collect()
        };
        let (l, r, u, d) = (edge(-1, 0, &mut piece), edge(1, 0, &mut piece), edge(0, -1, &mut piece), edge(0, 1, &mut piece));
        let mut out = t.px.clone();
        for y in 0..n {
            for x in 0..n {
                let k = y * n + x;
                let p = me[k];
                if p == 0 {
                    continue;
                }
                let nbs = [
                    if x > 0 { me[k - 1] } else { l[y] },
                    if x + 1 < n { me[k + 1] } else { r[y] },
                    if y > 0 { me[k - n] } else { u[x] },
                    if y + 1 < n { me[k + n] } else { d[x] },
                ];
                if nbs.iter().any(|&o| o != 0 && o != p) {
                    let c = out[k];
                    let mix = |v: u32| (v + 3 * 235) / 4;
                    out[k] = (c & 0xff00_0000) | mix(c >> 16 & 255) << 16 | mix(c >> 8 & 255) << 8 | mix(c & 255);
                }
            }
        }
        Some(out)
    }
}

/// Root of view `id` in the union-find `parent`.
fn root(parent: &[u32], mut id: u32) -> u32 {
    while parent[id as usize] != id {
        id = parent[id as usize];
    }
    id
}
