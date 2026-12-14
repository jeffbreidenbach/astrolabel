//! Astrolabel charts ("turn 8/16"): black 45° hatch lines 8 device px apart along
//! a row, in 16 × 16 px cells whose hatch lines run along x + y (h-bit 1) or x − y
//! (h-bit 0). The hatch line width carries the tone; the hatch line direction carries one
//! bit per cell, from a code set with long h sequences ([`CodeSet::chart`]).
//! Printed, the whole chart is turned [`TILT_DEG`] on the paper, so its hatch lines
//! run at 22.5° and 112.5° (see [`encode_chart_cmyk_tilted`]).
//!
//! Hatch lines of the same direction share one global lattice (hatch line centers at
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
//!    the cells against the code (screening the mask phases, then a
//!    maximum-likelihood search over offsets), on h only.

use crate::codes::{rank1_fraction_il, CodeSet};
use crate::decode::{chart_homography, inv3, mul3, pair_agreement, rotate, solve, unmask_into, DecodeError, DecodeParams, Fix, Image, Lattice};
use crate::fft::{fft2, C32};

/// Version of the Astrolabel symbology: the cells, hatching and position code
/// together. Below 1.0 it is not final: a new version may not read charts
/// printed under an older one. Built with the `private` feature (the private
/// mask), "-private" follows it.
#[cfg(not(feature = "private"))]
pub const SYMBOLOGY_VERSION: &str = "0.3";
#[cfg(feature = "private")]
pub const SYMBOLOGY_VERSION: &str = "0.3-private";

/// Device px between hatch lines, along a row.
pub const PERIOD: usize = 8;
/// Cell side, device px.
pub const CELL: usize = 16;
/// Printed cells' default side, px at 600 dpi (1.355 mm): twice CELL, which
/// an ordinary phone held in an unsteady hand decodes. CELL's own size
/// (0.677 mm) looks finer but wants a good phone held steady.
pub const PRINT_CELL: usize = 2 * CELL;
/// Least and most hatch coverage. At 1/8, a hatch line is exactly one device pixel
/// per row: an unbroken 45° staircase of single pixels, the thinnest hatch line the
/// grid can draw. Thinner, rows must drop pixels and the hatch line breaks into
/// isolated pixels, which lasers print unreliably. At 3/4 the gap between
/// hatch lines is two white pixels per row: toner spreads into the gaps, and
/// narrower ones read less reliably (cells read right 99 % of the time at
/// 70 %, 83 % at 80 %, 57 % at 90 %, in a photo of printed patches).
pub const FLOOR: f32 = 0.125;
pub const CEILING: f32 = 0.75;
/// Where along a hatch line each pixel's edge falls, in 1/16 px: bit-reversed, so
/// hatch line edges are dithered evenly at any width.
const START: [u8; 16] = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15];

impl CodeSet {
    /// The code set for charts: one bit per cell (h), sequences of 2048
    /// symbols, so addresses repeat every 2048 cells (32768 device px, about
    /// 1.39 m at 600 dpi) each way.
    ///
    /// Built with the `private` feature, its mask is the private mask
    /// ([`CodeSet::private_mask`]).
    pub fn chart() -> Self {
        #[allow(unused_mut)]
        let mut c = Self::from_text(include_str!("codes.txt")).expect("built-in code set is valid");
        #[cfg(feature = "private")]
        {
            c.mh = Self::private_mask();
        }
        c
    }

    /// The mask for private symbology experiments (`private-mask.txt`):
    /// charts printed with it in place of the chart's mask never fix under
    /// an official decoder.
    pub fn private_mask() -> Vec<u8> {
        let t = include_str!("private-mask.txt");
        let bits = t.lines().find_map(|l| l.strip_prefix("mh ")).expect("private-mask.txt has mh");
        bits.trim().bytes().map(|c| c - b'0').collect()
    }
}

/// Measured tone response of chart hatch lines on a Brother HL-3170CDW at 600
/// dpi, turned 22.5 deg, cells 0.677 mm (`astrolabel calibrate`'s sheet,
/// scanned at 600 dpi and measured, 2026-12-02), the built-in [`Tones`]: per toner, hatch line
/// coverage (%) and the plain tone (%) the printer's own screening needs to
/// look the same, in the toner's camera channel. Hatch lines look lighter than
/// their coverage, colored toners more than black (50 % magenta hatch lines look
/// like 30 %, black like 43 %). Past the last measured point the curves run
/// straight to solid.
const HATCH_COVERAGE: [[f32; 10]; 4] = [
    [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 100.0],
    [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 100.0],
    [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 100.0],
    [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 100.0],
];
const HATCH_LOOKS: [[f32; 10]; 4] = [
    [0.0, 5.2, 11.1, 19.4, 25.9, 32.1, 42.2, 55.8, 70.7, 100.0],
    [0.0, 4.3, 12.4, 21.1, 26.0, 29.5, 37.2, 56.2, 75.2, 100.0],
    [0.0, 4.3, 12.5, 20.5, 31.2, 40.9, 48.3, 62.7, 80.6, 100.0],
    [0.0, 10.8, 22.2, 29.6, 36.6, 42.7, 53.9, 67.0, 82.7, 100.0],
];
/// The same with cells of 1.355 mm (2026-12-05): lighter, as toner spreading
/// a fixed distance past each line's edges darkens the wider gaps less (80 %
/// black looks like 63 %, not 83 %).
const HATCH_LOOKS_BIG: [[f32; 10]; 4] = [
    [0.0, 4.9, 8.9, 12.2, 17.4, 23.5, 28.7, 39.9, 50.2, 100.0],
    [0.0, 5.8, 9.9, 15.0, 20.2, 25.5, 29.7, 38.3, 58.6, 100.0],
    [0.0, 4.6, 9.2, 13.5, 18.9, 31.0, 39.2, 46.7, 62.8, 100.0],
    [0.0, 10.0, 15.7, 20.2, 26.4, 33.0, 39.7, 48.9, 62.7, 100.0],
];
/// The cell sizes (mm) of HATCH_LOOKS and HATCH_LOOKS_BIG.
const LOOKS_CELL_MM: (f64, f64) = (CELL as f64 * 25.4 / 600.0, PRINT_CELL as f64 * 25.4 / 600.0);
/// The same for hatch lines (inner toner) inside 75 % hatch lines of another
/// (outer), at 10-70 % coverage, read against the outer lines alone. Lines
/// printed on another toner look lighter, most where it absorbs the same
/// light: 70 % magenta inside cyan looks like 20 %. Measured 2026-12-05
/// with mixes of toners sent as the colors they make (the CLI's TONER_RGB),
/// at cells of 0.677 mm.
const NESTED_LOOKS: [(usize, usize, [f32; 7]); 6] = [
    (1, 0, [2.4, 4.9, 8.0, 10.7, 15.8, 17.1, 19.5]),
    (2, 0, [6.1, 11.9, 15.9, 22.5, 35.8, 42.0, 47.7]),
    (0, 1, [4.6, 8.3, 13.6, 19.5, 25.9, 30.0, 41.3]),
    (2, 1, [2.7, 2.9, 3.5, 7.9, 12.4, 13.9, 14.9]),
    (0, 2, [3.7, 9.5, 17.5, 24.0, 29.9, 40.1, 48.6]),
    (1, 2, [4.7, 11.0, 19.1, 25.2, 27.8, 30.5, 39.5]),
];
/// The same at cells of 1.355 mm.
const NESTED_LOOKS_BIG: [(usize, usize, [f32; 7]); 6] = [
    (1, 0, [1.8, 3.3, 4.9, 5.4, 8.2, 10.2, 12.4]),
    (2, 0, [5.7, 10.4, 13.4, 16.9, 25.0, 32.9, 38.3]),
    (0, 1, [5.4, 8.5, 11.1, 15.7, 19.8, 25.1, 29.5]),
    (2, 1, [3.3, 3.3, 3.3, 5.8, 9.0, 11.1, 11.8]),
    (0, 2, [5.5, 9.0, 12.7, 17.7, 24.2, 29.1, 38.2]),
    (1, 2, [6.7, 11.6, 15.9, 20.3, 24.1, 27.5, 31.4]),
];

/// A printer's tone response: per toner (C, M, Y, K), points (hatch line
/// coverage %, the plain tone % it looks like), rising from (0, 0) to
/// (100, 100); and the same for a toner's hatch lines inside another's
/// (`nested`: inner toner, outer toner, curve).
#[derive(Clone, Debug, PartialEq)]
pub struct Tones {
    pub curves: [Vec<[f32; 2]>; 4],
    pub nested: Vec<(usize, usize, Vec<[f32; 2]>)>,
}

impl Default for Tones {
    /// The measured Brother HL-3170CDW, at the default cell size.
    fn default() -> Self {
        Tones::brother(LOOKS_CELL_MM.1)
    }
}

impl Tones {
    /// The measured Brother HL-3170CDW with cells of `cell_mm`: between the
    /// two measured sizes, interpolated by 1 / cell size (the share of each
    /// gap toner spreads into); beyond them, the nearer.
    pub fn brother(cell_mm: f64) -> Self {
        let at = |looks: &[[f32; 10]; 4], nested: &[(usize, usize, [f32; 7])]| {
            let zip = |c: &[f32], l: &[f32]| c.iter().zip(l).map(|(&c, &l)| [c, l]).collect();
            Tones { curves: std::array::from_fn(|k| zip(&HATCH_COVERAGE[k], &looks[k])), nested: Self::nested_curves(nested) }
        };
        Tones::for_cell(&[(LOOKS_CELL_MM.0, at(&HATCH_LOOKS, &NESTED_LOOKS)), (LOOKS_CELL_MM.1, at(&HATCH_LOOKS_BIG, &NESTED_LOOKS_BIG))], cell_mm)
    }

    /// Tones for cells of `cell_mm` from tones measured at several cell
    /// sizes (`sizes`: cell mm, tones): between two, interpolated by 1 / cell
    /// size (the share of each gap toner spreads into); beyond them, the
    /// nearer. A nested pair measured at only one of the two is taken from it.
    pub fn for_cell(sizes: &[(f64, Tones)], cell_mm: f64) -> Self {
        let mut s: Vec<&(f64, Tones)> = sizes.iter().collect();
        s.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (Some(first), Some(last)) = (s.first(), s.last()) else { return Tones::default() };
        if cell_mm <= first.0 {
            return first.1.clone();
        }
        if cell_mm >= last.0 || cell_mm.is_nan() {
            return last.1.clone();
        }
        let k = s.windows(2).position(|w| cell_mm <= w[1].0).unwrap();
        let ((ca, a), (cb, b)) = (s[k], s[k + 1]);
        let t = ((1.0 / cell_mm - 1.0 / ca) / (1.0 / cb - 1.0 / ca)) as f32;
        let curves = std::array::from_fn(|i| blend(&a.curves[i], &b.curves[i], t));
        let mut nested: Vec<(usize, usize, Vec<[f32; 2]>)> = a
            .nested
            .iter()
            .map(|(i, o, c)| match b.nested.iter().find(|n| (n.0, n.1) == (*i, *o)) {
                Some((_, _, d)) => (*i, *o, blend(c, d, t)),
                None => (*i, *o, c.clone()),
            })
            .collect();
        nested.extend(b.nested.iter().filter(|n| !a.nested.iter().any(|m| (m.0, m.1) == (n.0, n.1))).cloned());
        Tones { curves, nested }
    }

    /// Nested curves from looks at 10-70 % coverage.
    fn nested_curves(looks: &[(usize, usize, [f32; 7])]) -> Vec<(usize, usize, Vec<[f32; 2]>)> {
        looks
            .iter()
            .map(|&(i, o, looks)| {
                let mut c = vec![[0.0, 0.0]];
                c.extend(looks.iter().enumerate().map(|(k, &l)| [10.0 * (k + 1) as f32, l]));
                c.push([100.0, 100.0]);
                (i, o, c)
            })
            .collect()
    }
}

/// How a rising curve's coverage `c` (%) looks (%), between its points.
fn looks_at(curve: &[[f32; 2]], c: f32) -> f32 {
    for w in curve.windows(2) {
        let ([c0, l0], [c1, l1]) = (w[0], w[1]);
        if c <= c1 {
            return if c1 > c0 { l0 + (c - c0) / (c1 - c0) * (l1 - l0) } else { l1 };
        }
    }
    curve.last().map_or(c, |p| p[1])
}

/// Curves `a` and `b` mixed `t` of the way to `b`, at both one's points.
fn blend(a: &[[f32; 2]], b: &[[f32; 2]], t: f32) -> Vec<[f32; 2]> {
    let mut cs: Vec<f32> = a.iter().chain(b).map(|p| p[0]).collect();
    cs.sort_by(f32::total_cmp);
    cs.dedup();
    cs.into_iter().map(|c| [c, looks_at(a, c) + t * (looks_at(b, c) - looks_at(a, c))]).collect()
}

/// Inverse of a rising piecewise-linear curve: the coverage (0..=1) whose
/// look is `plain` (0..=1).
fn invert_curve(curve: &[[f32; 2]], plain: f32) -> f32 {
    let p = 100.0 * plain.clamp(0.0, 1.0);
    for k in 1..curve.len() {
        let ([c0, l0], [c1, l1]) = (curve[k - 1], curve[k]);
        if p <= l1 {
            let t = if l1 > l0 { (p - l0) / (l1 - l0) } else { 0.0 };
            return (c0 + t * (c1 - c0)) / 100.0;
        }
    }
    1.0
}

impl Tones {
    /// Hatch coverage of toner `toner` (0 c, 1 m, 2 y, 3 k) that looks like
    /// plain tone `plain`.
    pub fn coverage(&self, toner: usize, plain: f32) -> f32 {
        invert_curve(&self.curves[toner], plain)
    }

    /// Hatch coverages for a color's plain toner tones (C, M, Y, K). A colored
    /// toner inside a wider hatch line of another colored toner prints lighter: it
    /// gets that pair's curve (if measured; the widest other toner's), blended in as the outer hatch line grows from as wide as it to a
    /// quarter period wider, so equal tones meet without a step.
    pub fn coverages(&self, t: [f32; 4]) -> [f32; 4] {
        let alone: [f32; 4] = std::array::from_fn(|i| self.coverage(i, t[i]));
        let mut out: [f32; 4] = std::array::from_fn(|i| {
            if i == 3 {
                return alone[3];
            }
            let Some(o) = (0..3).filter(|&j| j != i).max_by(|&a, &b| alone[a].total_cmp(&alone[b])) else { return alone[i] };
            let outer = alone[o];
            let w = ((outer - alone[i]) / 0.25).clamp(0.0, 1.0);
            let Some((_, _, curve)) = self.nested.iter().find(|n| (n.0, n.1) == (i, o)) else { return alone[i] };
            if w == 0.0 {
                return alone[i];
            }
            let nested = invert_curve(curve, t[i]);
            // Never past the outer hatch line: then it would no longer be inside it.
            let nested = nested.min(outer).max(alone[i]);
            alone[i] + w * (nested - alone[i])
        });
        // Gap fill. The printer's own screens place toners independently, so
        // the paper left bare is the product of what each leaves, Π(1 − t): in
        // dark blue space (cyan 82 %, magenta 78 %, yellow 64 %, black 30 %)
        // about 1 %. Hatch lines share centers, so here the bare paper is what the
        // widest hatch line leaves (there 14 %, the gaps mostly white). In colors dark
        // enough to fill their gaps (black from FILL_BLACK, see color_coverage;
        // partly below it), every color of the hue is widened by the same
        // factor of its tone, the widest to leave only Π(1 − t) bare, so the
        // gaps take the hue's colors in its own balance. (Widening each to the
        // same tone instead turned orange red: magenta needs more coverage
        // for its tone than yellow, so it caught up with yellow's width.)
        let bare: f32 = t.iter().map(|&v| 1.0 - v.clamp(0.0, 1.0)).product();
        let g = (out[3] / FILL_BLACK).clamp(0.0, 1.0);
        let least = t[..3].iter().copied().fold(f32::INFINITY, f32::min);
        let most = t[..3].iter().copied().fold(0.0f32, f32::max);
        if g == 0.0 || most <= 0.0 {
            return out;
        }
        for i in 0..3 {
            // By how far the color stands above the least (fully from 0.15):
            // the colors of the hue, never the gray all three share, and no
            // jumps where two are nearly equal.
            let weight = g * ((t[i] - least) / 0.15).clamp(0.0, 1.0);
            let target = self.coverage(i, t[i] * (1.0 - bare) / most);
            if target > out[i] {
                out[i] += weight * (target - out[i]);
            }
        }
        out
    }
}

/// Hatch coverage for a darkness (0 = white, 1 = black): the darkness itself,
/// kept between [`FLOOR`] and [`CEILING`].
pub fn coverage_for(dark: f32) -> f32 {
    dark.clamp(FLOOR, CEILING)
}

/// Renders a chart of `width` × `height` device px whose top-left pixel
/// is the top-left corner of global cell `origin`. `cov(x, y)` is the hatch line
/// coverage at local pixel (x, y). Returns 1 for toner, row-major.
pub fn encode_chart(width: usize, height: usize, origin: (i64, i64), codes: &CodeSet, cov: &dyn Fn(usize, usize) -> f32) -> Vec<u8> {
    let [_, _, _, k] = encode_chart_cmyk(width, height, origin, codes, &|x, y| [0.0, 0.0, 0.0, cov(x, y)]);
    k
}

/// Black hatch coverage from which cyan, magenta and yellow may fill the gaps
/// solid: two device px per row. The camera reads the hatch lines by the
/// brightness step between black and the filled gap, and a narrow black hatch line
/// carries as much of the hatch line frequency as a wide one (the fundamental of
/// a square wave of duty d goes as sin(pi d): 0.71 at 3/4, 0.71 at 1/4).
pub const FILL_BLACK: f32 = 0.25;

/// Hatch coverages for a color. Black is at most [`CEILING`]. In colors with
/// black in them (every dark color: black comes from darkness), cyan,
/// magenta and yellow may go past the ceiling and fill the gaps between the
/// black hatch lines, up to solid once black reaches [`FILL_BLACK`] (less, in
/// proportion, below it), so dark blues, browns and reds keep their color at
/// full strength. Colors with no black (bright, saturated ones) keep open
/// gaps: filled, their hatch lines would show no brightness step. At most two of
/// the three fill; the least stays at the ceiling, as three would leave the
/// gap nearly as dark as the hatch line. In a photo of printed patches (black
/// hatch lines at the ceiling, gaps filled with every one or two of cyan, magenta
/// and yellow, at 7/8 to solid) the phone read 87-100 % of frames, as for
/// plain black hatch lines. Where no toner reaches [`FLOOR`], `floor_ink` gets it,
/// so every cell keeps a hatch line that shows its direction. All toners draw
/// their hatch lines centered on the same places, so the narrower lie inside the
/// wider.
pub fn color_coverage(cmyk: [f32; 4], floor_ink: usize) -> [f32; 4] {
    let k = cmyk[3].clamp(0.0, CEILING);
    let fill = CEILING + (1.0 - CEILING) * (k / FILL_BLACK).min(1.0);
    let mut order = [0usize, 1, 2];
    order.sort_by(|&a, &b| cmyk[a].total_cmp(&cmyk[b]));
    let (least, second) = (order[0], order[1]);
    // Where all three colored hatch lines overlap the paper is as dark as under
    // black (and the printer, sent RGB black, prints black toner there): the
    // least color past black only widens the black hatch lines. It is kept in
    // proportion to how neutral the color is (its share of the second
    // color): whole for a gray, little for a saturated color, so the gaps
    // show the two colors that make its hue.
    let lv = cmyk[least].clamp(0.0, CEILING);
    let share = if cmyk[second] > 0.0 { (cmyk[least] / cmyk[second]).clamp(0.0, 1.0) } else { 1.0 };
    let lv = if lv > k { k + (lv - k) * share } else { lv };
    let mut c: [f32; 4] = std::array::from_fn(|i| match i {
        3 => k,
        i if i == least => lv,
        i => cmyk[i].clamp(0.0, fill),
    });
    if c.iter().all(|&v| v < FLOOR) {
        c[floor_ink] = FLOOR;
    }
    c
}

/// Share of a color's darkness given to black hatch lines in color charts
/// (gray component replacement): less than the usual 0.7, so black hatch lines
/// stay thin and the colored toners carry the color, as in the printer's
/// own screening (thin black hatch lines, colored toner in the gaps).
pub const HATCH_GCR: f32 = 0.4;

/// How far printed charts are turned on the paper by default
/// (counterclockwise as seen, degrees): the chart's 45° hatch lines print at 22.5°
/// and 112.5°. The turn is a parameter of the encoder; this is its default. On a
/// Brother HL-3170CDW, black hatch lines at 45° and 135° print unequally (the
/// hatch lines running down to the right are thicker, which blotches a chart by
/// its cells' directions), and the 45° staircases need [`START`] fringes for
/// fractional widths, which line up from line to line into a visible
/// texture. At 22.5° and 112.5° black hatch lines of every width printed evenly
/// in both directions, their widths coming from rasterizing alone. The
/// decoder reads charts at any turn, so it needs no change.
pub const TILT_DEG: f64 = 22.5;

/// Whether continuous chart point (cx, cy) (device px of the chart, before
/// any tilt) is on a hatch line of width `w` px in a cell of direction `bit`.
#[inline]
pub fn hatch_at(cx: f64, cy: f64, bit: u8, w: f32) -> bool {
    let u = if bit == 1 { cx + cy } else { cx - cy };
    w > 0.0 && rem_period(u + w as f64 / 2.0) < w as f64
}

/// `v.rem_euclid(PERIOD)` without the slow `fmod` call: PERIOD is a power of
/// two, so `v / PERIOD` and the truncated product are exact, as `fmod` is.
#[inline]
fn rem_period(v: f64) -> f64 {
    const P: f64 = PERIOD as f64;
    const { assert!(PERIOD.is_power_of_two()) };
    let r = v - (v / P).trunc() * P;
    if r < 0.0 {
        r + P
    } else {
        r
    }
}

/// Chart extent (cells, x and y) of a `width` × `height` px sheet turned
/// `turn` degrees: from `origin` up to `origin` plus this, every cell the
/// sheet touches.
pub fn tilted_extent(width: usize, height: usize, turn: f64) -> (f64, f64) {
    let (sn, cs) = turn.to_radians().sin_cos();
    let (sn, cs) = (sn.abs(), cs.abs());
    let (w, h) = (width as f64 / CELL as f64, height as f64 / CELL as f64);
    (cs * w + sn * h, sn * w + cs * h)
}

/// Page px → chart px (before the origin) for a `width` × `height` px sheet
/// turned `turn` degrees: the turned sheet's bounding box starts at chart
/// (0, 0).
pub fn tilted_map(width: usize, height: usize, turn: f64) -> impl Fn(f64, f64) -> (f64, f64) {
    let (sn, cs) = turn.to_radians().sin_cos();
    let to = move |px: f64, py: f64| (cs * px + sn * py, -sn * px + cs * py);
    let corners = [(0.0, 0.0), (width as f64, 0.0), (0.0, height as f64), (width as f64, height as f64)].map(|(x, y)| to(x, y));
    let x0 = corners.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
    let y0 = corners.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
    move |px, py| {
        let (cx, cy) = to(px, py);
        (cx - x0, cy - y0)
    }
}

/// [`encode_chart_cmyk`], the chart turned `turn` degrees on the page (see
/// [`TILT_DEG`]), placed
/// so the turned page's bounding box starts at the corner of global cell
/// `origin` (see [`tilted_map`]): every chart
/// coordinate on the page is at least `origin`, so a chart at origin 0
/// never reaches into the end of the code's period (see [`tilted_extent`]).
/// Each page pixel center is mapped into chart coordinates and drawn from
/// the hatch line there, so hatch line edges fall wherever rasterizing puts them. `cov`
/// is still per page pixel (the picture stays square to the page).
pub fn encode_chart_cmyk_tilted(
    width: usize,
    height: usize,
    origin: (i64, i64),
    turn: f64,
    codes: &CodeSet,
    cov: &(dyn Fn(usize, usize) -> [f32; 4] + Sync),
) -> [Vec<u8>; 4] {
    encode_chart_cmyk_scaled(width, height, origin, turn, 1.0, codes, cov)
}

/// [`encode_chart_cmyk_tilted`] at another device resolution: `scale` chart
/// px (the 600 dpi px a cell has [`CELL`] of) per device px, so the chart
/// keeps its size on paper (at 2400 dpi, 0.25). Hatch line edges fall on the
/// finer device grid.
pub fn encode_chart_cmyk_scaled(
    width: usize,
    height: usize,
    origin: (i64, i64),
    turn: f64,
    scale: f64,
    codes: &CodeSet,
    cov: &(dyn Fn(usize, usize) -> [f32; 4] + Sync),
) -> [Vec<u8>; 4] {
    let (sw, sh) = ((width as f64 * scale).round() as usize, (height as f64 * scale).round() as usize);
    let map = tilted_map(sw, sh, turn);
    let (gx0, gy0) = ((origin.0 * CELL as i64) as f64, (origin.1 * CELL as i64) as f64);
    // Every cell's bits, looked up once: the cells the turned sheet touches,
    // with a cell to spare on each side.
    let (ex, ey) = tilted_extent(sw, sh, turn);
    let (bi0, bj0) = (origin.0 - 1, origin.1 - 1);
    let (bw, bh) = (ex.ceil() as usize + 3, ey.ceil() as usize + 3);
    let mut bits = vec![0u8; bw * bh];
    for j in 0..bh {
        for i in 0..bw {
            bits[j * bw + i] = codes.cell_bit(bi0 + i as i64, bj0 + j as i64);
        }
    }
    let bit_at = |ci: i64, cj: i64| {
        let (i, j) = (ci - bi0, cj - bj0);
        if (0..bw as i64).contains(&i) && (0..bh as i64).contains(&j) {
            bits[j as usize * bw + i as usize]
        } else {
            codes.cell_bit(ci, cj)
        }
    };
    let mut out: [Vec<u8>; 4] = std::array::from_fn(|_| vec![0u8; width * height]);
    // Rows are independent: bands of them run on separate threads.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let band = height.div_ceil(threads * 4).max(1);
    let [c0, c1, c2, c3] = &mut out;
    let bands = c0.chunks_mut(band * width).zip(c1.chunks_mut(band * width)).zip(c2.chunks_mut(band * width)).zip(c3.chunks_mut(band * width));
    let next = std::sync::Mutex::new(bands.enumerate());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let Some((b, (((p0, p1), p2), p3))) = next.lock().unwrap().next() else { break };
                let mut planes = [p0, p1, p2, p3];
                for dy in 0..planes[0].len() / width {
                    let y = b * band + dy;
                    for x in 0..width {
                        let c = cov(x, y);
                        if c.iter().all(|&v| v <= 0.0) {
                            continue;
                        }
                        let (px, py) = ((x as f64 + 0.5) * scale, (y as f64 + 0.5) * scale);
                        let (mx, my) = map(px, py);
                        let (cx, cy) = (gx0 + mx, gy0 + my);
                        let bit = bit_at((cx / CELL as f64).floor() as i64, (cy / CELL as f64).floor() as i64);
                        for (plane, &ck) in planes.iter_mut().zip(&c) {
                            if hatch_at(cx, cy, bit, ck * PERIOD as f32) {
                                plane[dy * width + x] = 1;
                            }
                        }
                    }
                }
            });
        }
    });
    out
}

/// [`encode_chart`] for four toners (C, M, Y, K): every toner's hatch lines run
/// the cell's way and share their centers; `cov(x, y)` gives each one's
/// coverage. Returns the four planes. Square to the page, at 45° (see
/// [`encode_chart_cmyk_tilted`] for printing).
pub fn encode_chart_cmyk(width: usize, height: usize, origin: (i64, i64), codes: &CodeSet, cov: &dyn Fn(usize, usize) -> [f32; 4]) -> [Vec<u8>; 4] {
    let (gx0, gy0) = (origin.0 * CELL as i64, origin.1 * CELL as i64);
    let cells_x = width.div_ceil(CELL);
    let mut out: [Vec<u8>; 4] = std::array::from_fn(|_| vec![0u8; width * height]);
    let mut bits = vec![0u8; cells_x];
    for y in 0..height {
        if y % CELL == 0 {
            for (i, b) in bits.iter_mut().enumerate() {
                *b = codes.cell_bit(origin.0 + i as i64, origin.1 + (y / CELL) as i64);
            }
        }
        let gy = gy0 + y as i64;
        for x in 0..width {
            let gx = gx0 + x as i64;
            let c = cov(x, y);
            if c.iter().all(|&v| v <= 0.0) {
                continue;
            }
            // u across the hatch line (continuous, pixel centers at +0.5), v along it.
            let (u, v) = if bits[x / CELL] == 1 { (gx + gy + 1, gx - gy) } else { (gx - gy, gx + gy + 1) };
            // Centered so hatch line centers average u ≡ 0.
            let start = START[v.div_euclid(2).rem_euclid(16) as usize] as f32 / 16.0 - 15.0 / 32.0;
            let t = u as f32 + start;
            for (plane, &ck) in out.iter_mut().zip(&c) {
                let w = ck * PERIOD as f32;
                if w > 0.0 && (t + w / 2.0).rem_euclid(PERIOD as f32) < w {
                    plane[y * width + x] = 1;
                }
            }
        }
    }
    out
}

/// Photographs a simulated chart; `tone(i, j)` is cell (i, j)'s
/// darkness, and `cam.px_per_cell` is camera px per 16 px cell.
pub fn shoot_chart(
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
    let k = encode_chart(side, side, origin, codes, &cov);
    let sep = crate::encode::Separations { width: side, height: side, planes: [vec![0; side * side], vec![0; side * side], vec![0; side * side], k] };
    crate::sim::photograph(&sep, CELL, origin, center, print, cam, rng)
}

/// Hatch carrier frequency range, cycles per camera px: cells of 64 px
/// down to near the sampling limit.
const MIN_FREQ: f64 = 2.0 * std::f64::consts::SQRT_2 / 64.0;
const MAX_FREQ: f64 = 0.47;
/// The weaker carrier's spectral peak must exceed the median power in the
/// search ring by this factor.
const MIN_PEAK_POWER: f64 = 40.0;

/// The two carriers (cycles per image px), labeled so that the image → chart
/// map they define keeps handedness: g1 × g2 < 0, as (1, 1)/8 × (1, −1)/8.
fn find_carriers(img: &Image, p: &DecodeParams) -> Option<([f64; 2], [f64; 2])> {
    // The FFT takes powers of two: round the requested size down to one.
    let mut n = 1usize << p.fft_size.max(64).ilog2();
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
    let &(k2, _, _) = ring
        .iter()
        .filter(|&&(_, fx, fy)| {
            let r = fx.hypot(fy);
            (0.6..1.67).contains(&(r / r1)) && ((fx * f1x + fy * f1y) / (r * r1)).abs() < 0.6
        })
        .max_by(|a, b| pw[a.0].total_cmp(&pw[b.0]))?;
    if pw[k2] < MIN_PEAK_POWER * median {
        return None;
    }
    // Sub-bin peak: a parabola through the log power on each axis.
    let refine = |k: usize| -> [f64; 2] {
        let (kx, ky) = (k % n, k / n);
        let at = |dx: isize, dy: isize| {
            pw[((ky as isize + dy).rem_euclid(n as isize) as usize) * n + (kx as isize + dx).rem_euclid(n as isize) as usize].max(1e-12).ln()
        };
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

/// Chart px of a phase pair: hatch lines along x + y have u1 = (x + y)/8.
#[inline]
fn chart_px(u1: f64, u2: f64) -> (f64, f64) {
    (4.0 * (u1 + u2), 4.0 * (u1 - u2))
}

const BLOCK: f64 = 4.0;

/// cos and sin of 2π·k/TABLE.
const TABLE: usize = 1024;
fn phasors() -> &'static [[f32; 2]; TABLE] {
    static T: std::sync::OnceLock<[[f32; 2]; TABLE]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        std::array::from_fn(|k| {
            let a = std::f32::consts::TAU * k as f32 / TABLE as f32;
            [a.cos(), a.sin()]
        })
    })
}

/// Strips of block rows that [`accumulate`] sums in parallel.
const STRIPS: usize = 16;

/// `x.floor()` as an integer, without the library call `floor` is on x86-64
/// before SSE4.1: truncate, then step down for negatives.
#[inline]
fn ffloor(x: f64) -> i64 {
    let t = x as i64;
    t - (x < t as f64) as i64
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
    let mut b = Blocks {
        bx0,
        by0,
        nx,
        ny,
        z1: vec![[0.0; 2]; nx * ny],
        z2: vec![[0.0; 2]; nx * ny],
        n: vec![0; nx * ny],
        sx: vec![0.0; nx * ny],
        sy: vec![0.0; nx * ny],
    };
    // Mean of the region (sampled every 4th pixel each way), so flat tone
    // adds nothing.
    let r2 = radius * radius;
    let (mut mean, mut cnt) = (0.0f64, 0usize);
    for y in yr.clone().step_by(4) {
        for x in xr.clone().step_by(4) {
            let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
            if dx * dx + dy * dy <= r2 {
                mean += img.data[y * w + x] as f64;
                cnt += 1;
            }
        }
    }
    let mean = (mean / cnt.max(1) as f64) as f32;
    // Block rows are split into strips summed in parallel. Each strip owns
    // its blocks and visits their pixels in image order, so every block's
    // sum is the same whatever the number of threads.
    let m = &pm.m;
    let sc = pm.scale;
    let tabn = TABLE as f64;
    // Threads only pay for themselves on larger regions, and not on phones:
    // there a decode is a few ms, too short for the cores the work spreads
    // to to clock up (measured on a Pixel 8a: twice as slow). One thread
    // sums one strip; the sums are the same either way.
    let pixels = (xr.len() / stride + 1) * (yr.len() / stride + 1);
    let threads = if cfg!(target_os = "android") || pixels < 40_000 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(STRIPS) };
    let rows_per = ny.div_ceil(if threads == 1 { 1 } else { STRIPS });
    let strip = |s0: usize, z1: &mut [[f64; 2]], z2: &mut [[f64; 2]], n: &mut [u32], sx: &mut [f64], sy: &mut [f64]| {
        let (r0, r1) = (s0 * rows_per, ((s0 + 1) * rows_per).min(ny));
        // Chart y (px) of the strip: gy = 4(u1 − u2) = P/W, both linear in qx.
        let (glo, ghi) = ((by0 + r0 as i64) as f64 * BLOCK, (by0 + r1 as i64) as f64 * BLOCK);
        let (pq, wq) = (4.0 * (m[0] - m[3]), m[6]);
        for y in yr.clone().step_by(stride) {
            let py = y as f64 + 0.5;
            let dy = py - cy;
            // The row's x range inside the circle.
            let half = if radius.is_finite() { (r2 - dy * dy).max(-1.0) } else { f64::INFINITY };
            if half < 0.0 {
                continue;
            }
            let half = half.sqrt();
            // First pixel on the stride grid (from xr.start) inside the circle.
            let xa0 = ((cx - half - 0.5).ceil().max(xr.start as f64)) as usize;
            let xa = xr.start + (xa0 - xr.start).div_ceil(stride) * stride;
            let mut xb = ((cx + half - 0.5).floor() + 1.0).min(xr.end as f64) as usize;
            let qy = (py - pm.center[1]) / sc;
            let (p0, w0) = (4.0 * ((m[1] - m[4]) * qy + m[2] - m[5]), m[7] * qy + m[8]);
            // Narrow to the strip: gy is monotone along the row, so its
            // pixels are an interval (padded; each pixel is checked below).
            // Not when the row's horizon value pq/wq (gy at infinity, which
            // projective rows approach) lies within the strip: then the
            // strip's pixels are the two ends of the row, not an interval.
            let mut xs = xa;
            let at = |g: f64| ((g * w0 - p0) / (pq - g * wq)) * sc + pm.center[0] - 0.5;
            let (xl, xh) = (at(glo), at(ghi));
            let pole_inside = (pq - glo * wq) * (pq - ghi * wq) <= 0.0;
            if !pole_inside && xl.is_finite() && xh.is_finite() {
                let (lo, hi) = (xl.min(xh) - 2.0, xl.max(xh) + 2.0);
                if lo > xa as f64 {
                    xs = xa + ((lo - xa as f64) as usize).div_ceil(stride) * stride;
                }
                xb = xb.min(hi.max(0.0) as usize + 1);
            }
            let row = &img.data[y * w..(y + 1) * w];
            let mut x = xs;
            while x < xb {
                let qx = (x as f64 + 0.5 - pm.center[0]) / sc;
                let inv = 1.0 / (m[6] * qx + m[7] * qy + m[8]);
                let (u1, u2) = ((m[0] * qx + m[1] * qy + m[2]) * inv, (m[3] * qx + m[4] * qy + m[5]) * inv);
                let xx = x;
                x += stride;
                let (gx, gy) = (4.0 * (u1 + u2), 4.0 * (u1 - u2));
                let by = ffloor(gy * (1.0 / BLOCK)) - by0;
                if by < r0 as i64 || by >= r1 as i64 {
                    continue;
                }
                let bx = ffloor(gx * (1.0 / BLOCK)) - bx0;
                if bx < 0 || bx as usize >= nx {
                    continue;
                }
                let k = (by as usize - r0) * nx + bx as usize;
                let v = row[xx] - mean;
                let [c1, s1] = tab[((u1 - ffloor(u1) as f64) * tabn) as usize & (TABLE - 1)];
                let [c2, s2] = tab[((u2 - ffloor(u2) as f64) * tabn) as usize & (TABLE - 1)];
                z1[k][0] += (v * c1) as f64;
                z1[k][1] -= (v * s1) as f64;
                z2[k][0] += (v * c2) as f64;
                z2[k][1] -= (v * s2) as f64;
                n[k] += 1;
                sx[k] += xx as f64 + 0.5;
                sy[k] += py;
            }
        }
    };
    let chunk = rows_per * nx;
    let parts =
        b.z1.chunks_mut(chunk).zip(b.z2.chunks_mut(chunk)).zip(b.n.chunks_mut(chunk)).zip(b.sx.chunks_mut(chunk)).zip(b.sy.chunks_mut(chunk)).enumerate();
    if threads == 1 {
        for (s0, ((((z1, z2), n), sx), sy)) in parts {
            strip(s0, z1, z2, n, sx, sy);
        }
    } else {
        let next = std::sync::Mutex::new(parts);
        std::thread::scope(|sc| {
            for _ in 0..threads {
                sc.spawn(|| loop {
                    let Some((s0, ((((z1, z2), n), sx), sy))) = next.lock().unwrap().next() else { break };
                    strip(s0, z1, z2, n, sx, sy);
                });
            }
        });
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
///
/// A residual phase is only known modulo one cycle. Far from the center
/// the current map can be off by more than half a cycle (it was fitted
/// over a smaller radius, and perspective bends the phases away from it),
/// so residuals are unwrapped from the center outward, each against its
/// already unwrapped neighbors: they change little from cell to cell
/// whatever the distortion.
fn refit(b: &Blocks, pm: &PhaseMap, projective: bool) -> Option<PhaseMap> {
    let (_, _, cols, rows_n, cells) = cells_of(b, 0, 0);
    let full = full_count(&cells);
    let nu = if projective { 8 } else { 6 };
    let pmax = cells.iter().map(|c| (c.z1[0].hypot(c.z1[1])).max(c.z2[0].hypot(c.z2[1]))).fold(0.0, f64::max).max(1e-12);
    // Each carrier's mean residual phase (cycles). The map's constant phase
    // starts as a guess, so residuals may sit anywhere; measuring them from
    // their mean keeps the center's cells away from the wrap.
    let stronger = |c: &CellSum| if c.z1[0].hypot(c.z1[1]) >= c.z2[0].hypot(c.z2[1]) { 0 } else { 1 };
    let mut zsum = [[0.0f64; 2]; 2];
    for c in cells.iter().filter(|c| c.n as f64 >= 0.6 * full) {
        let k = stronger(c);
        let z = if k == 0 { c.z1 } else { c.z2 };
        zsum[k][0] += z[0];
        zsum[k][1] += z[1];
    }
    let mean_phase = zsum.map(|z| z[1].atan2(z[0]) / std::f64::consts::TAU);
    // Per usable cell: (grid index, carrier, wrapped residual, weight, q, u).
    struct Sample {
        idx: usize,
        k: usize,
        d: f64,
        wgt: f64,
        q: [f64; 2],
        u: f64,
        r2: f64,
    }
    let mut samples: Vec<Sample> = Vec::new();
    for (idx, c) in cells.iter().enumerate() {
        if (c.n as f64) < 0.6 * full {
            continue;
        }
        let (px, py) = (c.sx / c.n as f64, c.sy / c.n as f64);
        let (qx, qy) = ((px - pm.center[0]) / pm.scale, (py - pm.center[1]) / pm.scale);
        let (u1, u2) = pm.u(px, py);
        // Only the cell's own hatching: the other carrier is absent there,
        // its phase noise.
        let (k, z, u) = if stronger(c) == 0 { (0usize, c.z1, u1) } else { (1, c.z2, u2) };
        let amp = z[0].hypot(z[1]) / pmax;
        let wgt = amp * amp;
        if wgt < 1e-4 {
            continue;
        }
        let d = z[1].atan2(z[0]) / std::f64::consts::TAU - mean_phase[k];
        samples.push(Sample { idx, k, d: d - d.round(), wgt, q: [qx, qy], u, r2: qx * qx + qy * qy });
    }
    if samples.len() < nu * 2 {
        return None;
    }
    // Center outward: each residual is unwrapped to the nearest whole-cycle
    // shift of the weighted mean of its unwrapped neighbors (same carrier,
    // within two cells); the first cells, with none, keep their own.
    samples.sort_by(|a, b| a.r2.total_cmp(&b.r2));
    let mut unwrapped = vec![f64::NAN; cells.len() * 2];
    for sm in &samples {
        let (col, row) = ((sm.idx % cols) as i64, (sm.idx / cols) as i64);
        let (mut sw, mut sv) = (0.0, 0.0);
        for dr in -2..=2i64 {
            for dc in -2..=2i64 {
                let (c2, r2) = (col + dc, row + dr);
                if c2 < 0 || r2 < 0 || c2 >= cols as i64 || r2 >= rows_n as i64 {
                    continue;
                }
                let v = unwrapped[(r2 as usize * cols + c2 as usize) * 2 + sm.k];
                if v.is_finite() {
                    let w = cells[r2 as usize * cols + c2 as usize];
                    let z = if sm.k == 0 { w.z1 } else { w.z2 };
                    let wt = z[0].hypot(z[1]);
                    sw += wt;
                    sv += wt * v;
                }
            }
        }
        let d = if sw > 0.0 {
            let r = sv / sw;
            r + (sm.d - r - (sm.d - r).round())
        } else {
            sm.d
        };
        unwrapped[sm.idx * 2 + sm.k] = d;
    }
    let mut ata = vec![vec![0.0; nu]; nu];
    let mut atb = vec![0.0; nu];
    for sm in &samples {
        let (k, [qx, qy]) = (sm.k, sm.q);
        let t = sm.u + mean_phase[k] + unwrapped[sm.idx * 2 + k];
        let mut a = vec![0.0; nu];
        a[3 * k] = qx;
        a[3 * k + 1] = qy;
        a[3 * k + 2] = 1.0;
        if projective {
            a[6] = -t * qx;
            a[7] = -t * qy;
        }
        for i in 0..nu {
            atb[i] += sm.wgt * a[i] * t;
            for j in 0..nu {
                ata[i][j] += sm.wgt * a[i] * a[j];
            }
        }
    }
    let s = solve(ata, atb)?;
    let (c6, c7) = if projective { (s[6], s[7]) } else { (0.0, 0.0) };
    Some(PhaseMap { m: [s[0], s[1], s[2], s[3], s[4], s[5], c6, c7, 1.0], ..*pm })
}

/// The 8 cell-grid offsets (in blocks) consistent with the carrier phases:
/// whole hatch line periods shift the chart by (4, 4) or (4, −4) px.
const OFFSETS: [(i64, i64); 8] = [(0, 0), (0, 2), (2, 0), (2, 2), (1, 1), (1, 3), (3, 1), (3, 3)];

/// Per-cell soft bits on the chosen grid, and the lattice (cell centers at
/// integers) mapping cells to image px.
struct HatchCells {
    lat: Lattice,
    m0: i64,
    n0: i64,
    cols: usize,
    rows: usize,
    /// (E1 − E2)/(E1 + E2): +1 for hatch lines along x + y, −1 along x − y, 0 unknown.
    s: Vec<f64>,
    cells: usize,
}

/// Side of the window of cells read around the image center: plenty for
/// the alignment (k = 10), whose cost grows with the rows read.
pub const WINDOW: i64 = 28;

fn read_cells(b: &Blocks, pm: &PhaseMap, center: [f64; 2]) -> Option<HatchCells> {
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
    Some(HatchCells { lat, m0, n0, cols, rows, s, cells: n_used })
}

/// How far from the image center (cells) the last fits reach. The cells are
/// read from a window of [`WINDOW`] cells around the center, so pixels
/// farther out only cost time: a camera frame is smaller than this anyway,
/// and in a large image (a whole-sheet scan) the region check follows the
/// chart beyond it.
const FIT_REACH: f64 = 40.0;

/// Radii (in cells) of the phase-map fit, whether it is projective yet, and
/// the pixel stride. Projective from the second fit: a camera tilted 30°
/// bends the phases past an affine map's reach within about 8 cells, and an
/// affine fit out to 12 cells left most cells of the read window wrong.
const FIT_SCHEDULE: [(f64, bool, usize); 5] = [(4.0, false, 1), (7.0, true, 1), (12.0, true, 2), (20.0, true, 2), (FIT_REACH, true, 2)];

/// A homography to the decoder's image px (pixel k centered at k + 0.5)
/// as one to the convention of [`Fix::h`] (pixel k centered at k).
fn centers_at_integers(h: &[f64; 9]) -> [f64; 9] {
    mul3(&[1.0, 0.0, -0.5, 0.0, 1.0, -0.5, 0.0, 0.0, 1.0], h)
}

/// Decodes an image of a chart (see the module notes).
pub fn decode_chart(img: &Image, codes: &CodeSet, p: &DecodeParams) -> Result<Fix, DecodeError> {
    if img.width < 32 || img.height < 32 {
        return Err(DecodeError::TooSmall);
    }
    let (g1, g2) = find_carriers(img, p).ok_or(DecodeError::NoLattice)?;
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
        let b = accumulate(img, &pm, r * cell_px, stride).ok_or(DecodeError::NoLattice)?;
        pm = refit(&b, &pm, projective).ok_or(DecodeError::NoLattice)?;
    }
    let b = accumulate(img, &pm, FIT_REACH * cell_px, 1).ok_or(DecodeError::NoLattice)?;
    let lc = read_cells(&b, &pm, center).ok_or(DecodeError::NoLattice)?;
    let mut fix = align_cells(&lc, img, codes)?;
    fix.h = centers_at_integers(&fix.h);
    let fix = fix.wrapped(codes);
    if fix.confidence < p.min_confidence || fix.strength < p.min_strength {
        return Err(DecodeError::LowConfidence(fix));
    }
    Ok(fix)
}

/// Screened cells per rotation and placement: (rotation, cells, cols, rows,
/// imin, jmin, phases with their screen values).
type Screened = Vec<(usize, Vec<f64>, usize, usize, i64, i64, Vec<(f64, usize, usize)>)>;

/// EXPERIMENT (split). The full search over address cells alone: one in 4
/// cells is too few for the pair screens. For every placement, mask phase
/// and column address i0, the cells' sums along each row against the x code
/// (as [`scores`] forms them, z) add up coherently only at the true i0 and
/// phase; their energy Σz² ranks the candidates, and the SPLIT_KEEP best
/// are scored at every row address. Updates the best and runner-up as
/// [`align_cells`] keeps them, and `noise` to the best one's.
fn split_search(screened: &Screened, codes: &CodeSet, best: &mut Option<(f64, usize, usize, usize, i64, i64)>, second: &mut f64, noise: &mut f64) {
    const SPLIT_KEEP: usize = 4096;
    let (il, m, lh) = (codes.il, codes.m, codes.len_of(&codes.hx));
    let need = screened.iter().map(|e| e.2.max(e.3)).max().unwrap_or(0);
    let unroll = |v: &[u8], bit: usize| -> Vec<f64> { (0..lh + need).map(|t| 1.0 - 2.0 * v[(t % lh) * il + bit] as f64).collect() };
    let alpha: Vec<Vec<f64>> = (0..il).map(|bit| unroll(&codes.hx, bit)).collect();
    let beta: Vec<Vec<f64>> = (0..il).map(|bit| unroll(&codes.hy, bit)).collect();
    // Each entry's read cells: (row, col, value).
    let nz: Vec<Vec<(usize, usize, f64)>> = screened
        .iter()
        .map(|e| (0..e.3).flat_map(|r| (0..e.2).map(move |c| (r, c))).filter_map(|(r, c)| Some((r, c, e.1[r * e.2 + c])).filter(|t| t.2 != 0.0)).collect())
        .collect();
    // The phase's cells, unmasked.
    let unmasked = |k: usize, a: usize, b: usize| -> Vec<(usize, usize, f64)> {
        nz[k].iter().map(|&(r, c, v)| (r, c, if codes.mh[((b + r) % m) * m + (a + c) % m] == 1 { -v } else { v })).collect()
    };
    let fill = |z: &mut Vec<f64>, u: &[(usize, usize, f64)], rows: usize, a: usize, b: usize, i0: usize| {
        let (rx, ry) = (a % il, b % il);
        z.clear();
        z.resize(il * rows, 0.0);
        for &(r, c, v) in u {
            z[((rx + c) % il) * rows + r] += v * alpha[(ry + r) % il][i0 + c];
        }
    };
    let mut z = Vec::new();
    // (energy, entry, a, b, i0)
    let mut cands: Vec<(f64, usize, usize, usize, usize)> = Vec::new();
    for (k, e) in screened.iter().enumerate() {
        for &(_, a, b) in &e.6 {
            let u = unmasked(k, a, b);
            for i0 in (a..lh).step_by(m) {
                fill(&mut z, &u, e.3, a, b, i0);
                cands.push((z.iter().map(|x| x * x).sum(), k, a, b, i0));
            }
        }
    }
    let keep = SPLIT_KEEP.min(cands.len());
    if keep == 0 {
        return;
    }
    cands.select_nth_unstable_by(keep - 1, |x, y| y.0.total_cmp(&x.0));
    let mut best_noise = *noise;
    for &(_, k, a, b, i0) in &cands[..keep] {
        let e = &screened[k];
        let (rot, rows, imin, jmin) = (e.0, e.3, e.4, e.5);
        let u = unmasked(k, a, b);
        fill(&mut z, &u, rows, a, b, i0);
        for j0 in (b..lh).step_by(m) {
            let mut sc = 0.0;
            for (rho, be) in beta.iter().enumerate() {
                for (zv, &bv) in z[rho * rows..(rho + 1) * rows].iter().zip(&be[j0..j0 + rows]) {
                    sc -= zv * bv;
                }
            }
            if best.is_none_or(|bb| sc > bb.0) {
                if let Some(bb) = *best {
                    if (bb.1, bb.2, bb.3) != (rot, i0, j0) {
                        *second = second.max(bb.0);
                    }
                }
                *best = Some((sc, rot, i0, j0, imin, jmin));
                best_noise = e.1.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
            } else if sc > *second {
                *second = sc;
            }
        }
    }
    *noise = best_noise;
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

/// Decodes a chart frame starting from a prediction, much cheaper than
/// [`decode_chart`]: `prior` maps chart cells to this image's pixels
/// (typically the last fix moved by the phone's motion). The spectrum search
/// and the first fit stages are skipped, the rotation comes from the prior,
/// and only addresses within `radius` cells of the predicted one are scored.
/// The same acceptance thresholds apply; on any error, fall back to
/// [`decode_chart`].
pub fn decode_chart_tracked(img: &Image, codes: &CodeSet, p: &DecodeParams, prior: &[f64; 9], radius: i64) -> Result<Fix, DecodeError> {
    if img.width < 32 || img.height < 32 {
        return Err(DecodeError::TooSmall);
    }
    let radius = radius.max(1);
    let center = [img.width as f64 / 2.0, img.height as f64 / 2.0];
    // The prior has pixel centers at integers (as [`Fix::h`]); inside the
    // decoder they are at +0.5.
    let prior = &mul3(&[1.0, 0.0, 0.5, 0.0, 1.0, 0.5, 0.0, 0.0, 1.0], prior);
    let to_chart = inv3(prior).ok_or(DecodeError::NoLattice)?;
    // Cell size at the center: √|det| of the prior's local Jacobian.
    let pc = |x: f64, y: f64| {
        let w = prior[6] * x + prior[7] * y + prior[8];
        [(prior[0] * x + prior[1] * y + prior[2]) / w, (prior[3] * x + prior[4] * y + prior[5]) / w]
    };
    let qc0 = {
        let w = to_chart[6] * center[0] + to_chart[7] * center[1] + to_chart[8];
        [(to_chart[0] * center[0] + to_chart[1] * center[1] + to_chart[2]) / w, (to_chart[3] * center[0] + to_chart[4] * center[1] + to_chart[5]) / w]
    };
    let (a, b, c) = (pc(qc0[0], qc0[1]), pc(qc0[0] + 1.0, qc0[1]), pc(qc0[0], qc0[1] + 1.0));
    let (ax, ay, bx, by) = (b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]);
    let cell_px = (ax * by - ay * bx).abs().sqrt();
    if !(3.0..200.0).contains(&cell_px) {
        return Err(DecodeError::NoLattice);
    }
    // Chart cell (x, y) (centers at integers) → phases: chart px X = 16x + 8,
    // u1 = (X + Y)/8, u2 = (X − Y)/8.
    let u = [2.0, 2.0, 2.0, 2.0, -2.0, 0.0, 0.0, 0.0, 1.0];
    let s = cell_px;
    let d = [s, 0.0, center[0], 0.0, s, center[1], 0.0, 0.0, 1.0];
    let mut m = mul3(&u, &mul3(&to_chart, &d));
    let k = m[8];
    if k.abs() < 1e-12 {
        return Err(DecodeError::NoLattice);
    }
    m.iter_mut().for_each(|v| *v /= k);
    let mut pm = PhaseMap { m, center, scale: s };
    for _ in 0..2 {
        let b = accumulate(img, &pm, FIT_REACH * s, 2).ok_or(DecodeError::NoLattice)?;
        pm = refit(&b, &pm, true).ok_or(DecodeError::NoLattice)?;
    }
    let b = accumulate(img, &pm, FIT_REACH * s, 1).ok_or(DecodeError::NoLattice)?;
    let lc = read_cells(&b, &pm, center).ok_or(DecodeError::NoLattice)?;
    // The rotation and shift that take this frame's cells to the prior's:
    // global ≈ rotate(rot, m, n) + t.
    let qc = lc.lat.to_lattice(center);
    let glob = |m: f64, n: f64| {
        let p = lc.lat.to_px(m, n);
        let w = to_chart[6] * p[0] + to_chart[7] * p[1] + to_chart[8];
        [(to_chart[0] * p[0] + to_chart[1] * p[1] + to_chart[2]) / w, (to_chart[3] * p[0] + to_chart[4] * p[1] + to_chart[5]) / w]
    };
    let (g0, g1, g2) = (glob(qc[0], qc[1]), glob(qc[0] + 1.0, qc[1]), glob(qc[0], qc[1] + 1.0));
    let e1 = [g1[0] - g0[0], g1[1] - g0[1]];
    let e2 = [g2[0] - g0[0], g2[1] - g0[1]];
    let rot = (0..4)
        .max_by(|&r1, &r2| {
            let fit = |r: usize| {
                let (a, b) = rotate(r, 1.0, 0.0);
                let (c, d) = rotate(r, 0.0, 1.0);
                a * e1[0] + b * e1[1] + c * e2[0] + d * e2[1]
            };
            fit(r1).total_cmp(&fit(r2))
        })
        .unwrap_or(0);
    let (ri, rj) = rotate(rot, qc[0], qc[1]);
    let t0i = (g0[0] - ri).round() as i64;
    let t0j = (g0[1] - rj).round() as i64;
    let sign = if rot % 2 == 0 { 1.0 } else { -1.0 };
    // This frame's cells in rotated coordinates, with their soft bits.
    let mut cells = Vec::with_capacity(lc.cells);
    for row in 0..lc.rows {
        for col in 0..lc.cols {
            let v = lc.s[row * lc.cols + col];
            if v != 0.0 {
                let (i, j) = rotate(rot, (lc.m0 + col as i64) as f64, (lc.n0 + row as i64) as f64);
                cells.push((i as i64, j as i64, sign * v));
            }
        }
    }
    if cells.len() < codes.k * codes.k {
        return Err(DecodeError::TooFewCells { cols: lc.cols, rows: lc.rows, need: codes.k });
    }
    // (On a split chart whose payload is unknown, only the address cells score.)
    let share = if codes.has_unknown() { 1.0 - crate::payload::SPLIT_DATA } else { 1.0 };
    let noise = (share * cells.iter().map(|c| c.2 * c.2).sum::<f64>()).sqrt().max(1e-12);
    // The code's ±1 over every global cell any candidate shift reaches.
    let (imin, imax) = cells.iter().fold((i64::MAX, i64::MIN), |a, c| (a.0.min(c.0), a.1.max(c.0)));
    let (jmin, jmax) = cells.iter().fold((i64::MAX, i64::MIN), |a, c| (a.0.min(c.1), a.1.max(c.1)));
    let (gx0, gy0) = (imin + t0i - radius, jmin + t0j - radius);
    let gw = (imax - imin + 2 * radius + 1) as usize;
    let gh = (jmax - jmin + 2 * radius + 1) as usize;
    let mut tab = vec![0.0f64; gw * gh];
    for y in 0..gh {
        for x in 0..gw {
            // As printed: a payload's data cells, if the code set carries one, are expected.
            let (i, j) = (gx0 + x as i64, gy0 + y as i64);
            tab[y * gw + x] = if !codes.known(i, j) {
                0.0
            } else if codes.cell_bit(i, j) == 1 {
                1.0
            } else {
                -1.0
            };
        }
    }
    // Cells as (table index at the smallest shift, soft bit).
    let rel: Vec<(usize, f64)> = cells.iter().map(|&(i, j, v)| ((j - jmin) as usize * gw + (i - imin) as usize, v)).collect();
    let (mut best, mut second, mut arg) = (f64::NEG_INFINITY, f64::NEG_INFINITY, (0, 0));
    for dj in 0..=2 * radius {
        for di in 0..=2 * radius {
            let (ti, tj) = (t0i - radius + di, t0j - radius + dj);
            let off = dj as usize * gw + di as usize;
            let sc: f64 = rel.iter().map(|&(k, v)| v * tab[k + off]).sum();
            if sc > best {
                second = best;
                best = sc;
                arg = (ti, tj);
            } else if sc > second {
                second = sc;
            }
        }
    }
    let (ti, tj) = arg;
    let (a1, a2) = lc.lat.axes_at(qc[0], qc[1]);
    let ei = match rot {
        0 => a1,
        1 => a2,
        2 => [-a1[0], -a1[1]],
        _ => [-a2[0], -a2[1]],
    };
    let fix = Fix {
        h: centers_at_integers(&chart_homography(&lc.lat, rot, ti as f64, tj as f64)),
        x: ri + ti as f64,
        y: rj + tj as f64,
        angle: ei[1].atan2(ei[0]),
        cell_px: ei[0].hypot(ei[1]),
        confidence: (best - second) / noise,
        strength: best / noise,
        cells: lc.cells,
        soft: cells.iter().map(|&(i, j, v)| (i + ti, j + tj, v as f32)).collect(),
        whole: false,
    };
    let fix = fix.wrapped(codes);
    if fix.confidence < p.min_confidence || fix.strength < p.min_strength {
        return Err(DecodeError::LowConfidence(fix));
    }
    Ok(fix)
}

/// The code alignment on one channel: for each rotation, the mask
/// phase, then the alignment of h against the code. The code's length is a
/// multiple of the mask side, so a mask phase fixes the address modulo the
/// mask side, and only those addresses are scored.
/// Candidate addresses the full search scores again against a payload as
/// printed (see [`align_cells`]).
const RESCORE: usize = 16;

/// EXPERIMENT. When the full search scores the whole chart as printed
/// ([`crate::whole`]): WHOLE_AUTO, a chart whose payload is known, once
/// [`prepare_whole`] has built it (until then, its address cells alone);
/// WHOLE_NEVER; WHOLE_ALWAYS, any chart, built on the spot if need be.
pub static WHOLE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(WHOLE_AUTO);
pub const WHOLE_AUTO: u8 = 0;
pub const WHOLE_NEVER: u8 = 1;
pub const WHOLE_ALWAYS: u8 = 2;

type WholeSlot = std::sync::Mutex<Vec<(usize, std::sync::Arc<crate::whole::WholeChart>)>>;

/// The whole charts built, newest last: (code set's key, chart). Two are
/// kept: a payload chart's address cells, then its printed chart.
fn whole_slot() -> &'static WholeSlot {
    static S: WholeSlot = std::sync::Mutex::new(Vec::new());
    &S
}

/// Which chart a code set prints: its payload's, else its address cells
/// (a chart with data cells), else the position code.
fn whole_key(codes: &CodeSet) -> usize {
    match &codes.payload {
        Some(p) => std::sync::Arc::as_ptr(p) as usize,
        None => 1 + codes.split as usize,
    }
}

/// The whole chart of `codes`, if built.
fn whole_ready(codes: &CodeSet) -> Option<std::sync::Arc<crate::whole::WholeChart>> {
    let k = whole_key(codes);
    whole_slot().lock().unwrap().iter().find(|(key, _)| *key == k).map(|(_, w)| w.clone())
}

/// Builds the whole chart `codes` prints, for the full search to use (a
/// fraction of a second, 16 MB, plus 96 MB of scratch shared by all):
/// call it off the camera thread, at start (the address cells of charts
/// with data cells) and once a payload is known. Keeps the two built last.
pub fn prepare_whole(codes: &CodeSet) -> std::sync::Arc<crate::whole::WholeChart> {
    if let Some(w) = whole_ready(codes) {
        return w;
    }
    let w = std::sync::Arc::new(crate::whole::WholeChart::new(codes));
    let mut s = whole_slot().lock().unwrap();
    s.push((whole_key(codes), w.clone()));
    if s.len() > 2 {
        s.remove(0);
    }
    w
}

fn align_cells(lc: &HatchCells, img: &Image, codes: &CodeSet) -> Result<Fix, DecodeError> {
    let lh = codes.len_of(&codes.hx);
    assert!(lh.is_multiple_of(codes.m) && codes.len_of(&codes.hy) == lh);
    let mut extent_err = None;
    let qc = lc.lat.to_lattice([img.width as f64 / 2.0, img.height as f64 / 2.0]);
    // Best and runner-up over everything scored: (score, rot, i0, j0, imin, jmin).
    let mut best: Option<(f64, usize, usize, usize, i64, i64)> = None;
    let mut second = f64::NEG_INFINITY;
    let mut noise = 1e-12f64;
    let mut screened = Vec::new();
    // A chart with data cells is searched on its address cells alone, even
    // once its payload is known: three in four of its cells are data cells,
    // as likely to agree with the position code as not, so a screen over
    // every cell misses the true address and no rescoring can recover it
    // (on printed puzzle pieces, every one failed). Tracking
    // ([`decode_chart_tracked`]) uses the code as printed, every cell.
    let address_only = codes.split;
    // With a payload expected (on a chart without data cells), the RESCORE
    // best addresses (rotation, corner) are scored again against the code
    // as printed, and the best score left out bounds the rest.
    let printed = codes.payload.is_some() && !address_only;
    let mut cands: Vec<(f64, usize, usize, usize, i64, i64)> = Vec::new();
    let mut left_out = f64::NEG_INFINITY;
    let mut grids: Vec<(usize, Vec<f64>, usize, usize)> = Vec::new();
    // EXPERIMENT: every address scored against the chart as printed.
    let whole = match WHOLE.load(std::sync::atomic::Ordering::Relaxed) {
        WHOLE_ALWAYS => Some(prepare_whole(codes)),
        WHOLE_AUTO if codes.split => whole_ready(codes),
        _ => None,
    };
    let mut wgrids: Vec<(usize, Vec<f64>, usize, usize, i64, i64)> = Vec::new();
    for rot in 0..4 {
        // A quarter turn swaps the two hatch line directions: the bit flips.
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
        if whole.is_some() {
            wgrids.push((rot, hm, cols, rows, imin, jmin));
            continue;
        }
        if printed {
            grids.push((rot, hm.clone(), cols, rows));
        }
        let m = codes.m;
        if address_only {
            // A split chart: only its address cells surely follow the code. A mask phase fixes where they lie in the window
            // (one of SPLIT_PERIOD placements); per placement, the other cells
            // are left out ([`split_search`] goes on from there).
            use crate::payload::{is_address_at, split_placement, SPLIT_PERIOD};
            for place in 0..SPLIT_PERIOD {
                let mut hs = hm.clone();
                for r in 0..rows {
                    for c in 0..cols {
                        if !is_address_at(place, c as i64, r as i64) {
                            hs[r * cols + c] = 0.0;
                        }
                    }
                }
                // (Every phase of the placement: split_search ranks them.)
                let order: Vec<(f64, usize, usize)> =
                    (0..m * m).map(|k| (0.0, k % m, k / m)).filter(|&(_, a, b)| split_placement(a as i64, b as i64) == place).collect();
                noise = hs.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
                screened.push((rot, hs, cols, rows, imin, jmin, order));
            }
            continue;
        }
        let mut screen = vec![0.0f64; m * m];
        pair_agreement(&hm, cols, rows, &codes.mh, m, codes.il, &mut screen);
        let mut order: Vec<(f64, usize, usize)> = (0..m * m).map(|k| (screen[k], k % m, k / m)).collect();
        order.sort_by(|x, y| y.0.total_cmp(&x.0));
        screened.push((rot, hm, cols, rows, imin, jmin, order));
    }
    // A wrong rotation leaves no mask phase that lines the cell pairs up, so
    // its screen peak sits near the noise floor: skip rotations under half
    // the best peak.
    let used_whole = whole.is_some();
    if let Some(w) = &whole {
        let g = |rot: usize| wgrids.iter().find(|t| t.0 == rot).map(|t| (t.1.as_slice(), t.2, t.3));
        if let Some(f) = w.search(g(0), g(1)) {
            let t = wgrids.iter().find(|t| t.0 == f.rot).unwrap();
            best = Some((f.score, f.rot, f.i0, f.j0, t.4, t.5));
            second = f.second;
            // With bits unknown, only the known cells count: the noise is theirs.
            if codes.has_unknown() {
                let (hm, cols) = (&t.1, t.2);
                let e: f64 = (0..hm.len()).filter(|&k| codes.known((f.i0 + k % cols) as i64, (f.j0 + k / cols) as i64)).map(|k| hm[k] * hm[k]).sum();
                noise = e.sqrt().max(1e-12);
            }
        }
        screened.clear();
    } else if address_only {
        split_search(&screened, codes, &mut best, &mut second, &mut noise);
        screened.clear();
    }
    let top = screened.iter().map(|c| c.6[0].0).fold(0.0, f64::max);
    for (rot, hm, cols, rows, imin, jmin, order) in screened {
        if order[0].0 < 0.5 * top {
            continue;
        }
        let m = codes.m;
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
                if printed && (cands.len() < RESCORE || sc > cands[cands.len() - 1].0) {
                    match cands.iter().position(|t| (t.1, t.2, t.3) == (rot, i0, j0)) {
                        Some(q) => cands[q].0 = cands[q].0.max(sc),
                        None => {
                            cands.push((sc, rot, i0, j0, imin, jmin));
                            if cands.len() > RESCORE {
                                cands.sort_by(|x, y| y.0.total_cmp(&x.0));
                                left_out = left_out.max(cands.pop().unwrap().0);
                            }
                        }
                    }
                    cands.sort_by(|x, y| y.0.total_cmp(&x.0));
                } else if printed {
                    left_out = left_out.max(sc);
                }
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
    let Some((mut hb, mut rot, mut hi, mut hj, mut imin, mut jmin)) = best else {
        return Err(extent_err.unwrap_or(DecodeError::NoLattice));
    };
    if printed {
        // Each candidate's score as printed: Σ read · (±1 of the cell's bit).
        let exact = |t: &(f64, usize, usize, usize, i64, i64)| -> f64 {
            let Some((_, hm, cols, rows)) = grids.iter().find(|g| g.0 == t.1) else { return f64::NEG_INFINITY };
            let mut s = 0.0;
            for r in 0..*rows {
                for c in 0..*cols {
                    let v = hm[r * cols + c];
                    if v != 0.0 {
                        let bit = codes.cell_bit(t.2 as i64 + c as i64, t.3 as i64 + r as i64);
                        s += if bit == 1 { v } else { -v };
                    }
                }
            }
            s
        };
        let mut rescored: Vec<(f64, usize, usize, usize, i64, i64)> = cands.iter().map(|t| (exact(t), t.1, t.2, t.3, t.4, t.5)).collect();
        rescored.sort_by(|x, y| y.0.total_cmp(&x.0));
        if let Some(&(s, r, i0, j0, a, b)) = rescored.first() {
            (hb, rot, hi, hj, imin, jmin) = (s, r, i0, j0, a, b);
            second = rescored.get(1).map_or(f64::NEG_INFINITY, |t| t.0).max(left_out);
        }
    }
    let strength = hb / noise;
    let conf = (hb - second) / noise;
    let (gi, gj) = (hi as f64, hj as f64);
    let (ci, cj) = rotate(rot, qc[0], qc[1]);
    let sign = if rot % 2 == 0 { 1.0 } else { -1.0 };
    let mut soft = Vec::with_capacity(lc.cells);
    for row in 0..lc.rows {
        for col in 0..lc.cols {
            let v = lc.s[row * lc.cols + col];
            if v != 0.0 {
                let (i, j) = rotate(rot, (lc.m0 + col as i64) as f64, (lc.n0 + row as i64) as f64);
                soft.push((hi as i64 + i as i64 - imin, hj as i64 + j as i64 - jmin, (sign * v) as f32));
            }
        }
    }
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
        soft,
        whole: used_whole,
    })
}

/// The chart code's period, cells.
#[cfg(test)]
fn period() -> f64 {
    CodeSet::chart().period_x() as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::Rng;
    use crate::sim::{CameraModel, PrintModel};

    #[test]
    fn printer_curves() {
        let tones = Tones::brother(LOOKS_CELL_MM.0);
        let printer_coverage = |t, p| tones.coverage(t, p);
        let printer_coverages = |t| tones.coverages(t);
        // Measured points come back, ends stay put, curves rise.
        assert!((printer_coverage(1, 0.295) - 0.50).abs() < 1e-4);
        assert_eq!(printer_coverage(0, 0.0), 0.0);
        assert_eq!(printer_coverage(2, 1.0), 1.0);
        for t in 0..4 {
            let mut last = 0.0;
            for i in 0..=100 {
                let c = printer_coverage(t, i as f32 / 100.0);
                assert!(c >= last);
                last = c;
            }
        }
        // Magenta inside much wider yellow or cyan gets that pair's curve; alone, its own.
        let orange = printer_coverages([0.0, 0.278, 0.95, 0.0]);
        assert!((orange[1] - 0.50).abs() < 1e-3, "{orange:?}");
        let blue = printer_coverages([0.95, 0.158, 0.0, 0.0]);
        assert!((blue[1] - 0.50).abs() < 1e-3, "{blue:?}");
        assert!((printer_coverages([0.0, 0.293, 0.0, 0.0])[1] - printer_coverage(1, 0.293)).abs() < 1e-6);
    }

    #[test]
    fn colors_fill_gaps_only_under_black() {
        // No black: every toner at most the ceiling.
        assert_eq!(color_coverage([0.0, 1.0, 1.0, 0.0], 2), [0.0, CEILING, CEILING, 0.0]);
        // Black from FILL_BLACK: the two strongest colors may fill, the least may not.
        assert_eq!(color_coverage([0.9, 1.0, 1.0, 0.9], 2), [CEILING, 1.0, 1.0, CEILING]);
        // The least color past black, in proportion to how neutral the color is.
        let c = color_coverage([0.3, 0.6, 0.6, 0.2], 2);
        assert!((c[0] - 0.25).abs() < 1e-6, "{c:?}");
        assert_eq!(color_coverage([0.9, 1.0, 1.0, FILL_BLACK], 2), [0.7, 1.0, 1.0, FILL_BLACK]);
        // Half that black: fill up to halfway between ceiling and solid.
        let c = color_coverage([0.0, 1.0, 1.0, FILL_BLACK / 2.0], 2);
        assert!((c[1] - (CEILING + 1.0) / 2.0).abs() < 1e-6 && c[0] == 0.0);
        // Light colors get the floor in yellow.
        assert_eq!(color_coverage([0.0; 4], 2), [0.0, 0.0, FLOOR, 0.0]);
    }

    #[test]
    #[ignore]
    fn search_codes() {
        let masks = CodeSet::chart();
        let (k, d, il, len) = (10, 2, 2, 2048);
        let hx = crate::codes::search_interleaved(len, il, k, d, 101, 2_000_000).expect("hx");
        let hy = crate::codes::search_interleaved(len, il, k, d, 202, 2_000_000).expect("hy");
        let cs = CodeSet { k, d, il, hx, hy, m: masks.m, mh: masks.mh.clone(), payload: None, split: false };
        print!("{}", cs.to_text());
    }

    /// A projective map whose rows approach, at infinity, a chart y inside
    /// the block range: every pixel in the circle is still summed (a row's
    /// pixels in range are then not one interval; they once were taken to be,
    /// and the frame summed nothing).
    #[test]
    fn accumulate_with_horizon_inside() {
        let img = Image { width: 256, height: 256, data: (0..256 * 256).map(|k| (k % 7) as f32).collect() };
        // From a frame tilted 30°: the rows' horizon is at chart y ≈ 106 px.
        let pm = PhaseMap { m: [1.841, 2.082, 58.249, 1.894, -2.363, -6.815, -0.002, 0.004, 1.0], center: [128.0, 128.0], scale: 9.0 };
        let radius = 99.0;
        let b = accumulate(&img, &pm, radius, 1).expect("blocks");
        let summed: u64 = b.n.iter().map(|&v| v as u64).sum();
        let inside = (0..256 * 256).filter(|k| ((k % 256) as f64 + 0.5 - 128.0).hypot((k / 256) as f64 + 0.5 - 128.0) <= radius).count() as u64;
        assert_eq!(summed, inside);
    }

    #[test]
    fn codes_valid() {
        let c = CodeSet::chart();
        assert_eq!(c.period_x(), c.period_y());
        assert_eq!(c.period_x() % c.m, 0);
        assert_eq!(CodeSet::from_text(&c.to_text()).unwrap(), c);
    }

    #[test]
    fn coverage_and_direction() {
        let codes = CodeSet::chart();
        for &cov in &[0.1f32, 0.3, 0.5, 0.8] {
            let (w, h) = (16 * 32, 16 * 32);
            let k = encode_chart(w, h, (40, 70), &codes, &|_, _| cov);
            let got = k.iter().map(|&v| v as f64).sum::<f64>() / (w * h) as f64;
            assert!((got - cov as f64).abs() < 0.01, "coverage {got} for {cov}");
            // Within a cell, toner along x + y (bit 1) repeats down the anti-diagonal.
            for j in 0..32 {
                for i in 0..32 {
                    let bit = codes.cell_bit(40 + i as i64, 70 + j as i64);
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
        let codes = CodeSet::chart();
        let mut rng = Rng::new(seed);
        let c = (rng.f64() * period(), rng.f64() * period());
        let t = move |i: i64, j: i64| tone + 0.25 * ((i as f32 * 0.11).sin() * (j as f32 * 0.07).cos());
        shoot_chart(&codes, &t, c, &PrintModel::default(), cam, &mut rng)
    }

    /// Distance between a decoded and a true position, cells, modulo the code period.
    fn err(fx: f64, x: f64) -> f64 {
        let d = (fx - x).rem_euclid(period());
        d.min(period() - d)
    }

    #[test]
    fn tracks_moving_frames() {
        let codes = CodeSet::chart();
        let p = DecodeParams::default();
        let (mut ok, mut fast) = (0, std::time::Duration::ZERO);
        let n = 10;
        for seed in 0..n {
            let mut rng = Rng::new(seed + 500);
            let cam = CameraModel { width: 282, height: 282, px_per_cell: 9.0, angle: rng.f64() * std::f64::consts::TAU, blur_px: 0.6, ..Default::default() };
            let c = (rng.f64() * period(), rng.f64() * period());
            let tone = |i: i64, j: i64| 0.45 + 0.25 * ((i as f32 * 0.11).sin() * (j as f32 * 0.07).cos());
            let a = shoot_chart(&codes, &tone, c, &PrintModel::default(), &cam, &mut rng);
            let fa = decode_chart(&Image::darkness_from_rgb8(a.width, a.height, &a.rgb), &codes, &p).expect("first frame decodes");
            // The camera moves 0.5–4 cells; the prior is the last fix as is.
            let step = 0.5 + 3.5 * rng.f64();
            let dir = rng.f64() * std::f64::consts::TAU;
            let c2 = (c.0 + step * dir.cos(), c.1 + step * dir.sin());
            let b = shoot_chart(&codes, &tone, c2, &PrintModel::default(), &cam, &mut rng);
            let img = Image::darkness_from_rgb8(b.width, b.height, &b.rgb);
            let t = std::time::Instant::now();
            let r = decode_chart_tracked(&img, &codes, &p, &fa.h, 12);
            fast += t.elapsed();
            match r {
                Ok(f) if err(f.x, b.x) < 0.2 && err(f.y, b.y) < 0.2 => ok += 1,
                r => eprintln!("seed {seed} step {step:.1}: {:?} want ({:.2}, {:.2})", r.map(|f| (f.x, f.y)), b.x, b.y),
            }
        }
        eprintln!("tracked {ok}/{n}, mean {:?}", fast / n as u32);
        assert!(ok >= n - 1, "{ok} of {n}");
    }

    #[test]
    fn decodes_simulated_frames() {
        let codes = CodeSet::chart();
        let mut ok = 0;
        let n = 12;
        for seed in 0..n {
            let mut rng = Rng::new(seed + 1000);
            let cam =
                CameraModel { width: 320, height: 240, px_per_cell: 7.0 + 4.0 * rng.f64(), angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
            let s = shot(seed, &cam, 0.45);
            let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
            match decode_chart(&img, &codes, &DecodeParams::default()) {
                Ok(f) if err(f.x, s.x) < 0.3 && err(f.y, s.y) < 0.3 => ok += 1,
                r => eprintln!("seed {seed}: {:?} want ({:.2}, {:.2})", r.map(|f| (f.x, f.y, f.strength, f.confidence)), s.x, s.y),
            }
        }
        assert!(ok >= n - 1, "{ok} of {n}");
    }

    /// A camera tilted 45° from the page (seen through a 12° field, so the
    /// cell size changes across the frame): every frame decodes in place
    /// (median confidence over 8). The phase fit once lost the cells a few
    /// cells from the center here (median confidence 3; some frames failed).
    #[test]
    fn decodes_tilted_camera() {
        let codes = CodeSet::chart();
        let mut confs = Vec::new();
        for seed in 0..8 {
            let mut rng = Rng::new(seed + 2000);
            let cam = CameraModel {
                width: 256,
                height: 256,
                px_per_cell: 9.0,
                angle: rng.f64() * std::f64::consts::TAU,
                blur_px: 0.6,
                tilt_deg: 45.0,
                tilt_dir_deg: rng.f64() * 360.0,
                fov_deg: 12.0,
                ..Default::default()
            };
            let s = shot(seed, &cam, 0.45);
            let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
            match decode_chart(&img, &codes, &DecodeParams::default()) {
                Ok(f) if err(f.x, s.x) < 0.5 && err(f.y, s.y) < 0.5 => confs.push(f.confidence),
                r => panic!("seed {seed}: {:?} want ({:.2}, {:.2})", r.map(|f| (f.x, f.y, f.confidence)), s.x, s.y),
            }
        }
        confs.sort_by(f64::total_cmp);
        assert!(confs[confs.len() / 2] > 8.0, "confidences {confs:.1?}");
    }
}

#[cfg(test)]
mod tilted {
    use super::*;

    /// A turned chart decodes to the chart position under the crop's center,
    /// near the page's corners too, where the turned page reaches its least
    /// chart x or y: no position there falls below the origin (it would wrap
    /// to the end of the code's period). At the default turn and others whose
    /// hatch lines are not square to the pixels (45 deg hatch lines decode less often).
    #[test]
    fn tilted_chart_decodes_in_place() {
        let codes = CodeSet::chart();
        let (w, h) = (2400usize, 1200usize);
        let origin = (3i64, 5i64);
        for turn in [TILT_DEG, -22.5, 67.5] {
            let [_, _, _, k] = encode_chart_cmyk_tilted(w, h, origin, turn, &codes, &|_, _| [0.0, 0.0, 0.0, 0.4]);
            let map = tilted_map(w, h, turn);
            let (ex, ey) = tilted_extent(w, h, turn);
            for &(x0, y0) in &[(w - 400, 0usize), (0, 0), (0, h - 400), (w - 400, h - 400), (1000, 600)] {
                // 400 px crop, box-filtered 2:1 (8 camera px per cell).
                let n = 200;
                let mut data = vec![0f32; n * n];
                for y in 0..n {
                    for x in 0..n {
                        let mut s = 0.0;
                        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            s += k[(y0 + 2 * y + dy) * w + x0 + 2 * x + dx] as f32;
                        }
                        data[y * n + x] = 1.0 - s / 4.0;
                    }
                }
                let fix = decode_chart(&Image { width: n, height: n, data }, &codes, &DecodeParams::default())
                    .unwrap_or_else(|e| panic!("turn {turn}, crop at {x0},{y0}: {e:?}"));
                // Crop center in page px → chart px → cells (centers at integers).
                let (px, py) = ((x0 + 200) as f64, (y0 + 200) as f64);
                let (mx, my) = map(px, py);
                let cx = origin.0 as f64 * CELL as f64 + mx;
                let cy = origin.1 as f64 * CELL as f64 + my;
                let (wx, wy) = (cx / CELL as f64 - 0.5, cy / CELL as f64 - 0.5);
                assert!(
                    (fix.x - wx).abs() < 0.6 && (fix.y - wy).abs() < 0.6,
                    "turn {turn}, crop at {x0},{y0}: decoded {:.2},{:.2}, want {wx:.2},{wy:.2}",
                    fix.x,
                    fix.y
                );
                assert!(fix.y >= origin.1 as f64 - 0.5 && fix.y <= origin.1 as f64 + ey, "turn {turn}: y {:.1} outside the turned page", fix.y);
                assert!(fix.x >= origin.0 as f64 - 0.5 && fix.x <= origin.0 as f64 + ex, "turn {turn}: x {:.1} outside the turned page", fix.x);
            }
        }
    }
}

/// EXPERIMENT: the whole-chart search against the current one, on windows
/// of logged cell reads (true addresses known).
#[cfg(test)]
mod whole_eval {
    use super::*;
    use crate::codes::Rng;
    use crate::payload::{Content, Payload};
    use crate::region::CellRead;
    use std::sync::atomic::Ordering;

    fn read_log(path: &str, after: u64) -> Vec<Vec<CellRead>> {
        let b = std::fs::read(path).unwrap();
        let mut recs = Vec::new();
        let mut p = 0;
        let u16_at = |p: usize| u16::from_le_bytes([b[p], b[p + 1]]);
        let f32_at = |q: usize| f32::from_le_bytes(b[q..q + 4].try_into().unwrap());
        while p + 8 <= b.len() && &b[p..p + 4] == b"ACEL" {
            let (ver, nv) = (u16_at(p + 4), u16_at(p + 6) as usize);
            p += 8 + 8 * nv;
            let t = u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
            let bi = i64::from_le_bytes(b[p + 8..p + 16].try_into().unwrap());
            let bj = i64::from_le_bytes(b[p + 16..p + 24].try_into().unwrap());
            let n = u32::from_le_bytes(b[p + 24..p + 28].try_into().unwrap()) as usize;
            p += 28;
            let per = if ver >= 3 { 5 } else { 1 };
            let sz = 4 + 4 * per;
            if ver >= 3 && t >= after {
                recs.push(
                    (0..n)
                        .map(|k| {
                            let q = p + sz * k;
                            let (i, j) = (bi + i16::from_le_bytes([b[q], b[q + 1]]) as i64, bj + i16::from_le_bytes([b[q + 2], b[q + 3]]) as i64);
                            CellRead { i, j, dir: f32_at(q + 4), carriers: std::array::from_fn(|t| f32_at(q + 8 + 4 * t)) }
                        })
                        .collect(),
                );
            }
            p += sz * n;
        }
        recs
    }

    /// A W × W window of the record around its middle: (corner, grid).
    fn window(cells: &[CellRead], w: i64, shuffle: Option<&mut Rng>) -> ((i64, i64), HatchCells) {
        let mut is: Vec<i64> = cells.iter().map(|c| c.i).collect();
        let mut js: Vec<i64> = cells.iter().map(|c| c.j).collect();
        is.sort();
        js.sort();
        let (ia, ja) = (is[is.len() / 2] - w / 2, js[js.len() / 2] - w / 2);
        let wu = w as usize;
        let mut s = vec![0.0; wu * wu];
        for c in cells {
            let (col, row) = (c.i - ia, c.j - ja);
            if (0..w).contains(&col) && (0..w).contains(&row) {
                s[row as usize * wu + col as usize] = (c.carriers[0] - c.carriers[2]) as f64;
            }
        }
        let mut mags: Vec<f64> = s.iter().filter(|&&v| v != 0.0).map(|v| v.abs()).collect();
        mags.sort_by(|a, b| a.total_cmp(b));
        let lim = 3.0 * mags.get(mags.len() / 2).copied().unwrap_or(1.0);
        s.iter_mut().for_each(|v| *v = v.clamp(-lim, lim));
        if let Some(rng) = shuffle {
            for k in (1..s.len()).rev() {
                let q = (rng.next_u64() % (k as u64 + 1)) as usize;
                s.swap(k, q);
            }
        }
        let cells = s.iter().filter(|&&v| v != 0.0).count();
        let lat = Lattice::from_h([10.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 1.0]).unwrap();
        ((ia, ja), HatchCells { lat, m0: 0, n0: 0, cols: wu, rows: wu, s, cells })
    }

    /// LOG (cell log), AFTER, URL (payload; none: plain chart), SIZES,
    /// NULL=1 (shuffled reads: every accepted fix is false), STEP (every
    /// STEPth record).
    #[test]
    #[ignore]
    fn whole_vs_current() {
        let recs = read_log(&std::env::var("LOG").unwrap(), std::env::var("AFTER").ok().map_or(0, |v| v.parse().unwrap()));
        let mut codes = CodeSet::chart();
        if let Ok(u) = std::env::var("URL") {
            codes = codes.with_payload(Payload::new(&Content::Url(u)).unwrap());
        }
        if std::env::var("SPLIT").is_ok() {
            codes = codes.splitting();
        }
        let sizes: Vec<i64> = std::env::var("SIZES").unwrap_or("13,16,20,28".into()).split(',').map(|t| t.parse().unwrap()).collect();
        let null = std::env::var("NULL").is_ok();
        let step: usize = std::env::var("STEP").ok().map_or(1, |v| v.parse().unwrap());
        let n = codes.period_x() as i64;
        let img = Image { width: 100, height: 100, data: Vec::new() };
        let p = DecodeParams::default();
        let t = std::time::Instant::now();
        drop(prepare_whole(&codes));
        eprintln!("{} records; whole chart built in {:?}", recs.len(), t.elapsed());
        for &w in &sizes {
            // per method: (right, accepted right, accepted wrong, confidences of right, time)
            let mut st: [(usize, usize, usize, Vec<f64>, std::time::Duration); 3] = std::array::from_fn(|_| (0, 0, 0, Vec::new(), std::time::Duration::ZERO));
            let mut rng = Rng::new(7);
            let mut tried = 0;
            let total: usize = std::env::var("N").ok().map_or(recs.len().div_ceil(step), |v| v.parse().unwrap());
            let mut all: [Vec<f64>; 3] = Default::default();
            for cells in recs.iter().step_by(step).cycle().take(total) {
                let ((ia, ja), lc) = window(cells, w, if null { Some(&mut rng) } else { None });
                if lc.cells < 20 {
                    continue;
                }
                tried += 1;
                let first = lc.s.iter().position(|&v| v != 0.0).unwrap();
                let (fc, fr) = ((first % w as usize) as i64, (first / w as usize) as i64);
                for (m, mode) in [WHOLE_NEVER, WHOLE_AUTO, WHOLE_ALWAYS].into_iter().enumerate() {
                    WHOLE.store(mode, Ordering::Relaxed);
                    let t = std::time::Instant::now();
                    let r = align_cells(&lc, &img, &codes);
                    st[m].4 += t.elapsed();
                    let Ok(fix) = r else { continue };
                    if fix.strength >= p.min_strength {
                        all[m].push(fix.confidence);
                    }
                    let (si, sj, _) = fix.soft[0];
                    let right = !null && (si - ia - fc).rem_euclid(n) == 0 && (sj - ja - fr).rem_euclid(n) == 0;
                    let ok = fix.confidence >= p.min_confidence && fix.strength >= p.min_strength;
                    if right {
                        st[m].0 += 1;
                        st[m].3.push(fix.confidence);
                    }
                    if ok && right {
                        st[m].1 += 1;
                    }
                    if ok && !right {
                        st[m].2 += 1;
                    }
                }
            }
            WHOLE.store(WHOLE_AUTO, Ordering::Relaxed);
            for (m, name) in ["current", "auto", "whole"].iter().enumerate() {
                let c = &mut st[m].3;
                c.sort_by(|a, b| a.total_cmp(b));
                let med = c.get(c.len() / 2).copied().unwrap_or(0.0);
                eprintln!(
                    "W {w:2} {name:7}: {tried} windows, best right {}, accepted right {}, accepted wrong {}, median conf when right {med:.1}, {:?} each",
                    st[m].0,
                    st[m].1,
                    st[m].2,
                    st[m].4 / tried.max(1) as u32
                );
                if null {
                    let a = &mut all[m];
                    a.sort_by(|x, y| y.total_cmp(x));
                    eprintln!("           null confidences (strength passing), highest: {:?}", &a[..a.len().min(5)]);
                }
            }
        }
    }
}
