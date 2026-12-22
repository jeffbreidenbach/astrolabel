//! The app's map: the chart rebuilt in chart coordinates from camera frames.
//!
//! Each accepted fix gives a homography from chart cells to frame pixels, so
//! every map pixel the camera can see looks up the frame pixel that shows it;
//! that undoes the perspective. Views are blended: each map pixel keeps a
//! running weight, and every view adds its color in proportion to how sure
//! it is there — how strongly the hatch lines in that block agree with the code,
//! less with distance from the fix (where the homography drifts), and less
//! again for a fix the decoder did not accept. Where views disagree, the
//! more confident one dominates the blend; but a painted pixel is drawn
//! opaque however little weight it has, since with nothing competing a
//! translucent pixel only shows good picture darker.
//!
//! Pixels live in tiles of TILE × TILE map pixels (TILE_CELLS cells at PPC
//! pixels per cell), created when first painted.

use astrolabel_core::codes::CodeSet;
use astrolabel_core::region::{verified_region, RegionParams};
use std::collections::HashMap;

pub const PPC: f64 = 6.0;
pub const TILE: usize = 240;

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
fn table_test(region: &astrolabel_core::region::Region, frame: &RgbFrame, m: &[f64; 9]) -> impl Fn([f64; 3]) -> f64 {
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
                into.push(frame.at(x, y));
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

/// Weight of one view of a block from its hatch line correlation `s`.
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
/// hatch lines there (dark or saturated picture, a filled gap) mean little was
/// readable, not that the geometry is wrong: it takes at least 0.8 × its
/// region neighbors' mean, instead of staying faint as a dark square.
fn block_weights(region: &astrolabel_core::region::Region) -> Vec<Option<f64>> {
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
fn edge_cells(region: &astrolabel_core::region::Region, r: i64) -> Vec<bool> {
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
    /// Blended color, 0–255 in units of 1/256, and accumulated weight in
    /// units of 1/W_UNIT (0 = never painted): 14 bytes a pixel in all.
    rgb: Vec<[u16; 3]>,
    w: Vec<u16>,
    /// The view that contributed most to each pixel (0 = none) and its weight,
    /// so pieces can be outlined where neighboring pixels came from different
    /// pieces.
    own: Vec<u32>,
    own_w: Vec<u16>,
    pub version: u32,
}

/// Weights are stored as u16 counts of 1/W_UNIT (CAP fits).
const W_UNIT: f32 = 16000.0;

impl Tile {
    /// Pixel k as shown, 0xAARRGGBB (opaque once painted with any real weight).
    fn shown(&self, k: usize) -> u32 {
        let w = self.w[k] as f32 / W_UNIT;
        if w == 0.0 {
            return 0;
        }
        let a = (255.0 * (w / OPAQUE).min(1.0)) as u32;
        let c = self.rgb[k].map(|v| (v as u32 + 128) >> 8);
        a << 24 | c[0].min(255) << 16 | c[1].min(255) << 8 | c[2].min(255)
    }
}

/// A frame converted to RGB once (planar f32), for the many samples the
/// region check and the painting take.
pub struct RgbFrame {
    pub w: usize,
    pub h: usize,
    px: Vec<[f32; 3]>,
}

impl RgbFrame {
    pub fn from(frame: &Frame, reuse: Vec<[f32; 3]>) -> Self {
        let (w, h) = (frame.w, frame.h);
        let mut px = reuse;
        px.clear();
        px.reserve(w * h);
        if w == 0 || h == 0 {
            return RgbFrame { w, h, px };
        }
        // As rgb_f at every pixel center, but row by row: chroma (half
        // resolution, sample centers at 2c + 0.5) is interpolated along each
        // chroma row once, then between the two rows a frame row falls
        // between. The interpolation weights repeat, so they are computed once.
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let taps = |n: usize, cn: usize| -> Vec<(usize, usize, f32)> {
            (0..n)
                .map(|i| {
                    let f = ((i as f64 - 0.5) / 2.0).max(0.0);
                    let c = f as usize;
                    ((c).min(cn - 1), (c + 1).min(cn - 1), (f - c as f64) as f32)
                })
                .collect()
        };
        let (tx, ty) = (taps(w, cw), taps(h, ch));
        // One chroma row, interpolated to every frame column.
        let row = |p: &[u8], stride: usize, pix: usize, r: usize, out: &mut Vec<f32>| {
            out.clear();
            let at = |c: usize| p.get(r * stride + c * pix).copied().unwrap_or(128) as f32 - 128.0;
            out.extend(tx.iter().map(|&(c0, c1, a)| (1.0 - a) * at(c0) + a * at(c1)));
        };
        let (mut u0, mut u1, mut v0, mut v1) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut have = (usize::MAX, usize::MAX);
        for (y, &(r0, r1, ay)) in ty.iter().enumerate() {
            if have != (r0, r1) {
                if have.1 == r0 {
                    std::mem::swap(&mut u0, &mut u1);
                    std::mem::swap(&mut v0, &mut v1);
                } else {
                    row(frame.u, frame.u_row, frame.u_pix, r0, &mut u0);
                    row(frame.v, frame.v_row, frame.v_pix, r0, &mut v0);
                }
                row(frame.u, frame.u_row, frame.u_pix, r1, &mut u1);
                row(frame.v, frame.v_row, frame.v_pix, r1, &mut v1);
                have = (r0, r1);
            }
            for x in 0..w {
                let l = frame.y.get(y * frame.y_row + x * frame.y_pix).copied().unwrap_or(0) as f32;
                let u = (1.0 - ay) * u0[x] + ay * u1[x];
                let v = (1.0 - ay) * v0[x] + ay * v1[x];
                px.push([l + 1.402 * v, l - 0.344136 * u - 0.714136 * v, l + 1.772 * u].map(|c| c.clamp(0.0, 255.0)));
            }
        }
        RgbFrame { w, h, px }
    }

    /// Bilinear RGB (0–255) at (x, y); x, y within [0, w − 1] × [0, h − 1].
    pub fn at(&self, x: f64, y: f64) -> [f64; 3] {
        let (x, y) = (x.clamp(0.0, self.w as f64 - 1.001), y.clamp(0.0, self.h as f64 - 1.001));
        let (ix, iy) = (x as usize, y as usize);
        let (ax, ay) = ((x - ix as f64) as f32, (y - iy as f64) as f32);
        let k = iy * self.w + ix;
        let (a, b, c, d) = (self.px[k], self.px[k + 1], self.px[k + self.w], self.px[k + self.w + 1]);
        std::array::from_fn(|ch| ((1.0 - ay) * ((1.0 - ax) * a[ch] + ax * b[ch]) + ay * ((1.0 - ax) * c[ch] + ax * d[ch])) as f64)
    }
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
    /// The frame as RGB, kept between paints to reuse its allocation.
    rgb_buf: Vec<[f32; 3]>,
    /// When the last full paint ran, and how solid it left its view.
    last_full: Option<(std::time::Instant, f64)>,
    /// Telemetry from the last paint: for rings 0–20, 20–40, 40–60, 60–80,
    /// 80+ cells from the fix, blocks measured, passing, and in the region.
    /// Then the centroid of the last painted region, cells × 10, and 1 if any.
    pub rings: [i32; 18],
    /// Last paint: region blocks, and the correction (cells) at the fix.
    pub last_blocks: usize,
    pub last_seed: (f64, f64),
    /// Last paint: every cell where the fix holds, read at the frame's
    /// resolution with both carriers (`Region::cell_carriers`); empty when
    /// the paint was skipped.
    pub last_reads: Vec<astrolabel_core::region::CellRead>,
}

/// A view joins the piece of an earlier view when at least this fraction of
/// its interior pixels repaints that view's.
const SAME_PIECE: f64 = 0.2;

/// A view whose chart is nearly all painted solid repaints at most this
/// often: still often enough that a sharper view replaces a poor one, but
/// steady scanning over a finished chart stops costing a paint per fix.
const RESOLID_SECS: f64 = 2.0;
/// "Solid": a pixel already holds at least this many times the weight this
/// view could add there (so the view would move it by a third at most).
const SOLID_RATIO: f32 = 2.0;
/// A view counts as already painted when it is solid in at least this much
/// of the fraction the last full paint left solid (parts of a view that no
/// paint fills, such as the table around a piece, are never solid).
const SOLID_KEEP: f64 = 0.97;
/// … and that paint left at least this fraction of its view solid.
const SOLID_MIN: f64 = 0.5;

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
    #[cfg(test)]
    fn luma(&self, x: f64, y: f64) -> f64 {
        let (ix, iy) = (x.max(0.0) as usize, y.max(0.0) as usize);
        let (ax, ay) = (x - ix as f64, y - iy as f64);
        (1.0 - ay) * ((1.0 - ax) * self.lum(ix, iy) + ax * self.lum(ix + 1, iy)) + ay * ((1.0 - ax) * self.lum(ix, iy + 1) + ax * self.lum(ix + 1, iy + 1))
    }

    #[cfg(test)]
    fn lum(&self, x: usize, y: usize) -> f64 {
        self.y.get(y * self.y_row + x * self.y_pix).copied().unwrap_or(0) as f64
    }

    /// Bilinear luma and chroma at (x, y), as red, green, blue (0–255):
    /// what [`RgbFrame::from`] computes at every pixel center.
    #[cfg(test)]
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
    /// only the cells where the fix is confirmed by the hatch lines themselves (see
    /// astrolabel_core::region): the piece of chart the fix was read from, not
    /// the table, other pieces, or areas where the homography has drifted.
    /// Returns the number of map pixels written.
    /// Fraction of the view within reach of a paint (sampled on a 16 × 12
    /// grid of the frame, through the inverse homography) already painted
    /// solid: this view would change it little.
    fn solid_fraction(&self, frame: &Frame, m: &[f64; 9], fx: f64, fy: f64, r_max: f64) -> f64 {
        let Some(inv) = invert3(m) else { return 0.0 };
        let (mut n, mut solid) = (0usize, 0usize);
        for j in 0..12 {
            for i in 0..16 {
                let (x, y) = ((i as f64 + 0.5) / 16.0 * frame.w as f64, (j as f64 + 0.5) / 12.0 * frame.h as f64);
                let z = inv[6] * x + inv[7] * y + inv[8];
                if z.abs() < 1e-12 {
                    continue;
                }
                let (cx, cy) = ((inv[0] * x + inv[1] * y + inv[2]) / z, (inv[3] * x + inv[4] * y + inv[5]) / z);
                if (cx - fx).abs().max((cy - fy).abs()) > r_max {
                    continue; // beyond what a paint writes
                }
                let d2 = (cx - fx).powi(2) + (cy - fy).powi(2);
                let (gx, gy) = (((cx + 0.5) * PPC).floor() as i64, ((cy + 0.5) * PPC).floor() as i64);
                let t = TILE as i64;
                let key = (gx.div_euclid(t) as i32, gy.div_euclid(t) as i32);
                n += 1;
                if let Some(tl) = self.tiles.get(&key) {
                    let k = (gy.rem_euclid(t) * t + gx.rem_euclid(t)) as usize;
                    // The most this view adds here (as the paint's falloff).
                    let most = 1.0 / (1.0 + d2 / (HALF_CELLS * HALF_CELLS));
                    if tl.w[k] as f32 / W_UNIT >= SOLID_RATIO * most as f32 {
                        solid += 1;
                    }
                }
            }
        }
        if n == 0 {
            0.0
        } else {
            solid as f64 / n as f64
        }
    }

    /// A paint that wrote nothing: keeps the RGB buffer for the next frame
    /// and leaves no bounds or solid fraction behind from an earlier paint.
    fn painted_nothing(&mut self, rgb_buf: Vec<[f32; 3]>) {
        self.rgb_buf = rgb_buf;
        self.last_bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        self.last_full = None;
    }

    pub fn paint(&mut self, frame: &Frame, m: &[f64; 9], fx: f64, fy: f64, r_max: f64, codes: &CodeSet) -> usize {
        let now = std::time::Instant::now();
        if let Some((t, after)) = self.last_full {
            if after >= SOLID_MIN && now.duration_since(t).as_secs_f64() < RESOLID_SECS && self.solid_fraction(frame, m, fx, fy, r_max) >= SOLID_KEEP * after {
                self.last_blocks = 0;
                self.last_reads.clear();
                self.last_bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
                return 0;
            }
        }
        let rgb = RgbFrame::from(frame, std::mem::take(&mut self.rgb_buf));
        let sample = |x: f64, y: f64| rgb.at(x, y);
        let params = RegionParams { max_cells: r_max, seed_search: 0.25, ..Default::default() };
        let region = verified_region(frame.w, frame.h, sample, m, codes, fx, fy, &params);
        self.last_blocks = region.count();
        self.last_reads = region.cell_carriers();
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
        let Some((rx0, ry0, rx1, ry1)) = region.cell_bounds() else {
            self.painted_nothing(rgb.px);
            return 0;
        };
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
        let chart_like = table_test(&region, &rgb, m);
        // Chart region the frame covers: its corners traced back, clipped to r_max.
        let (mut x0, mut y0, mut x1, mut y1) = (rx0 as f64 - 0.5, ry0 as f64 - 0.5, rx1 as f64 + 0.5, ry1 as f64 + 0.5);
        if let Some(inv) = astrolabel_core::region::invert(m) {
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
            self.painted_nothing(rgb.px);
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
                            rgb: vec![[0; 3]; TILE * TILE],
                            w: vec![0; TILE * TILE],
                            own: vec![0; TILE * TILE],
                            own_w: vec![0; TILE * TILE],
                            version: 0,
                        });
                        let wv = if near_edge { wv * chart_like(rgb.at(sx, sy)) as f32 } else { wv };
                        if wv <= 0.0 {
                            continue;
                        }
                        if !near_edge {
                            interior += 1;
                            if tl.own[idx] != 0 {
                                *overlap.entry(root(&self.parent, tl.own[idx])).or_default() += 1;
                            }
                        }
                        let wq = (wv * W_UNIT).round().min(u16::MAX as f32) as u16;
                        if wq >= tl.own_w[idx] {
                            tl.own[idx] = id;
                            tl.own_w[idx] = wq;
                        }
                        let s = rgb.at(sx, sy);
                        let w0 = tl.w[idx] as f32 / W_UNIT;
                        let wt = w0 + wv;
                        let k = wv / wt;
                        let o = &mut tl.rgb[idx];
                        for ch in 0..3 {
                            let v = o[ch] as f32 + (s[ch] as f32 * 256.0 - o[ch] as f32) * k;
                            o[ch] = v.round().clamp(0.0, 65535.0) as u16;
                        }
                        tl.w[idx] = (wt.min(CAP) * W_UNIT).round() as u16;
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
        self.rgb_buf = rgb.px;
        self.last_full = Some((now, self.solid_fraction(frame, m, fx, fy, r_max)));
        self.last_bounds = pb;
        if written > 0 {
            self.bounds = Some(match self.bounds {
                None => pb,
                Some(b) => [b[0].min(pb[0]), b[1].min(pb[1]), b[2].max(pb[2]), b[3].max(pb[3])],
            });
        }
        written
    }

    /// A tile's pixels as shown: the blended colors.
    pub fn render(&self, tx: i32, ty: i32) -> Option<Vec<u32>> {
        let t = self.tiles.get(&(tx, ty))?;
        Some((0..TILE * TILE).map(|k| t.shown(k)).collect())
    }
}

/// Root of view `id` in the union-find `parent`.
fn root(parent: &[u32], mut id: u32) -> u32 {
    while parent[id as usize] != id {
        id = parent[id as usize];
    }
    id
}

/// Inverse of a 3 × 3 matrix (row-major), or None if singular.
fn invert3(m: &[f64; 9]) -> Option<[f64; 9]> {
    let c = [
        m[4] * m[8] - m[5] * m[7],
        m[2] * m[7] - m[1] * m[8],
        m[1] * m[5] - m[2] * m[4],
        m[5] * m[6] - m[3] * m[8],
        m[0] * m[8] - m[2] * m[6],
        m[2] * m[3] - m[0] * m[5],
        m[3] * m[7] - m[4] * m[6],
        m[1] * m[6] - m[0] * m[7],
        m[0] * m[4] - m[1] * m[3],
    ];
    let det = m[0] * c[0] + m[1] * c[3] + m[2] * c[6];
    (det.abs() > 1e-300).then(|| c.map(|v| v / det))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_frame_matches_per_pixel_conversion() {
        let (w, h): (usize, usize) = (37, 23);
        let (y_row, c_row) = (w + 3, 2 * w.div_ceil(2) + 6);
        let y: Vec<u8> = (0..y_row * h).map(|i| (i * 37 % 251) as u8).collect();
        // Interleaved chroma, as Android often gives it: U at even bytes, V at odd.
        let uv: Vec<u8> = (0..c_row * h.div_ceil(2) + 1).map(|i| (i * 53 % 241) as u8).collect();
        let frame = Frame { w, h, y: &y, y_row, y_pix: 1, u: &uv, u_row: c_row, u_pix: 2, v: &uv[1..], v_row: c_row, v_pix: 2 };
        let rgb = RgbFrame::from(&frame, Vec::new());
        // The last chroma sample's right and lower neighbors are clamped here,
        // read past the row in rgb_f: compare away from those edges.
        for yy in 0..h - 2 {
            for xx in 0..w - 2 {
                let a = rgb.px[yy * w + xx];
                let b = frame.rgb_f(xx as f64, yy as f64);
                for c in 0..3 {
                    assert!((a[c] as f64 - b[c]).abs() < 0.01, "({xx}, {yy}) channel {c}: {} vs {}", a[c], b[c]);
                }
            }
        }
    }
}
