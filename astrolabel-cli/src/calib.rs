//! Tone calibration: measures a photo or scan of `astrolabel calibrate`'s
//! sheet and finds, per toner, the chart coverage that looks like each
//! plain tone the printer screens itself.
//!
//! The sheet is found by its Astrolabel patches: three reference patches at a
//! fixed turn and addresses place the sheet in the image (two will do), and
//! a patch drawn like the hatch patches, at the sheet's --turn, gives that
//! turn and then helps place the sheet.
//!
//! Each patch is read in the camera channel its toner absorbs (red for cyan,
//! green for magenta, blue for yellow, green for black), linearized from
//! sRGB, and divided column by column by the bare paper just above and below
//! it, which cancels uneven light and banding. A chart patch of coverage c
//! then matches the plain patch of the same reflectance: plain coverage
//! p(c), interpolated along the plain ramp. Comparing within one photo
//! cancels the camera's own tone curve.

use astrolabel_core::chart::Tones;
use astrolabel_core::region::invert;
use std::collections::BTreeMap;

/// A patch on the sheet (sheet px): toner 0-3 (C, M, Y, K); kind "plain",
/// "chart", or "in y", "in c", "in m" (hatch lines inside 75 % hatch lines of
/// that toner); its nominal percent and, for hatch lines,
/// the coverage actually drawn.
pub struct Patch {
    pub toner: usize,
    pub kind: &'static str,
    pub pct: u32,
    pub coverage: Option<f64>,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

const TONERS: [char; 4] = ['c', 'm', 'y', 'k'];
/// The camera channel each toner absorbs.
const CHANNEL: [usize; 4] = [0, 1, 2, 1];

fn apply(h: &[f64; 9], x: f64, y: f64) -> (f64, f64) {
    let w = h[6] * x + h[7] * y + h[8];
    ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w)
}

/// `n` evenly spaced values from `a` to `b`, both included.
fn linspace(a: f64, b: f64, n: usize) -> impl Iterator<Item = f64> {
    (0..n).map(move |k| a + (b - a) * k as f64 / (n - 1) as f64)
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

/// A photo or scan, RGB.
pub struct Photo {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

/// Loads `path`, upright by its EXIF orientation.
pub fn load(path: &str) -> Result<Photo, String> {
    let img = load_upright(path)?;
    Ok(Photo { w: img.width() as usize, h: img.height() as usize, rgb: img.into_raw() })
}

/// The picture `path` as viewers show it: turned upright by its EXIF
/// orientation, as phones store photos sideways, and on white where it is
/// transparent.
pub fn load_upright(path: &str) -> Result<image::RgbImage, String> {
    use image::ImageDecoder;
    let err = |e: image::ImageError| format!("{path}: {e}");
    let mut dec = image::ImageReader::open(path)
        .map_err(|e| format!("{path}: {e}"))?
        .with_guessed_format()
        .map_err(|e| format!("{path}: {e}"))?
        .into_decoder()
        .map_err(err)?;
    let orient = dec.orientation().map_err(err)?;
    let mut img = image::DynamicImage::from_decoder(dec).map_err(err)?;
    img.apply_orientation(orient);
    Ok(on_white(img))
}

/// `img` as RGB, on white where it is transparent.
pub fn on_white(img: image::DynamicImage) -> image::RgbImage {
    if !img.color().has_alpha() {
        return img.into_rgb8();
    }
    let img = img.into_rgba8();
    image::RgbImage::from_fn(img.width(), img.height(), |x, y| {
        let [r, g, b, a] = img.get_pixel(x, y).0.map(u32::from);
        image::Rgb([r, g, b].map(|v| ((v * a + 255 * (255 - a) + 127) / 255) as u8))
    })
}

/// A chart frame on the sheet, as `chart::tilted_map` draws it: turned
/// `turn` degrees, its turned bounding box starting at chart px `g0`.
pub struct Frame {
    cs: f64,
    sn: f64,
    x0: f64,
    y0: f64,
    g0: (f64, f64),
}

impl Frame {
    pub fn new(w: usize, h: usize, turn: f64, g0: (f64, f64)) -> Self {
        let (sn, cs) = turn.to_radians().sin_cos();
        let to = |px: f64, py: f64| (cs * px + sn * py, -sn * px + cs * py);
        let c = [(0.0, 0.0), (w as f64, 0.0), (0.0, h as f64), (w as f64, h as f64)].map(|(x, y)| to(x, y));
        let x0 = c.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
        let y0 = c.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
        Frame { cs, sn, x0, y0, g0 }
    }

    /// Sheet px → chart cells (cell centers at integers, as the decoder has them).
    fn cell(&self, sx: f64, sy: f64) -> (f64, f64) {
        let (cx, cy) = (self.cs * sx + self.sn * sy - self.x0 + self.g0.0, -self.sn * sx + self.cs * sy - self.y0 + self.g0.1);
        (cx / CELL - 0.5, cy / CELL - 0.5)
    }

    /// Chart cells → sheet px.
    fn sheet(&self, x: f64, y: f64) -> (f64, f64) {
        let (cx, cy) = ((x + 0.5) * CELL - self.g0.0 + self.x0, (y + 0.5) * CELL - self.g0.1 + self.y0);
        (self.cs * cx - self.sn * cy, self.sn * cx + self.cs * cy)
    }
}

const CELL: f64 = astrolabel_core::chart::CELL as f64;

/// Where the calibration sheet's Astrolabel patches are (sheet px, top-left corners, all
/// `size` square): three references (in three corners) in frame `refs`, at
/// fixed addresses and turn, and the turn patch, whose center cell's address says the sheet's
/// turn ([`turn_address`]).
pub struct Marks {
    pub h: usize,
    pub size: f64,
    pub refs: Vec<(f64, f64)>,
    pub ref_frame: Frame,
    pub turn_patch: (f64, f64),
}

/// The turn patch's center cell: (TURN_BASE.0 + 2n, TURN_BASE.1 + 2(c - 16))
/// for a turn of n half degrees (mod 360 deg) and hatch patches of c px cells
/// at 600 dpi. Two cells a step, so a read within a cell is enough; far from
/// the sheet's other addresses.
const TURN_BASE: (i64, i64) = (300, 100);
/// The cell sizes the sheet can say (px at 600 dpi).
pub const CELLS: std::ops::RangeInclusive<i64> = 8..=64;

pub fn turn_address(turn: f64, cell: i64) -> (i64, i64) {
    let n = ((turn * 2.0).round() as i64).rem_euclid(720);
    (TURN_BASE.0 + 2 * n, TURN_BASE.1 + 2 * (cell - 16))
}

/// The least-squares projective map taking `src` to `dst`.
fn fit_homography(src: &[(f64, f64)], dst: &[(f64, f64)]) -> Option<[f64; 9]> {
    // Normalized coordinates keep the normal equations well conditioned.
    let norm = |p: &[(f64, f64)]| {
        let n = p.len() as f64;
        let (mx, my) = (p.iter().map(|q| q.0).sum::<f64>() / n, p.iter().map(|q| q.1).sum::<f64>() / n);
        let s = p.iter().map(|q| (q.0 - mx).hypot(q.1 - my)).sum::<f64>() / n;
        (mx, my, if s > 0.0 { 1.0 / s } else { 1.0 })
    };
    let ((sx, sy, ss), (dx, dy, ds)) = (norm(src), norm(dst));
    let mut a = [[0.0f64; 9]; 8];
    for (&(x, y), &(u, v)) in src.iter().zip(dst) {
        let (x, y, u, v) = ((x - sx) * ss, (y - sy) * ss, (u - dx) * ds, (v - dy) * ds);
        for row in [[x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u], [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v]] {
            for i in 0..8 {
                for j in 0..9 {
                    a[i][j] += row[i] * row[j];
                }
            }
        }
    }
    for c in 0..8 {
        let p = (c..8).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        a.swap(c, p);
        if a[c][c].abs() < 1e-12 {
            return None;
        }
        for r in 0..8 {
            if r != c {
                let f = a[r][c] / a[c][c];
                for k in c..9 {
                    a[r][k] -= f * a[c][k];
                }
            }
        }
    }
    let n: [f64; 9] = std::array::from_fn(|i| if i < 8 { a[i][8] / a[i][i] } else { 1.0 });
    // Undo the normalizations: H = Td⁻¹ · N · Ts.
    let ts = [ss, 0.0, -ss * sx, 0.0, ss, -ss * sy, 0.0, 0.0, 1.0];
    let td_inv = [1.0 / ds, 0.0, dx, 0.0, 1.0 / ds, dy, 0.0, 0.0, 1.0];
    let h = mul(&td_inv, &mul(&n, &ts));
    Some(h.map(|v| v / h[8]))
}

fn mul(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    std::array::from_fn(|k| (0..3).map(|j| a[k / 3 * 3 + j] * b[j * 3 + k % 3]).sum())
}

/// A fit affine map (as a homography) taking `src` to `dst`.
fn fit_affine(src: &[(f64, f64)], dst: &[(f64, f64)]) -> Option<[f64; 9]> {
    // Least squares, x and y alike: [x y 1] · (a, b, c) = u.
    let mut m = [[0.0f64; 3]; 3];
    let (mut bu, mut bv) = ([0.0f64; 3], [0.0f64; 3]);
    for (&(x, y), &(u, v)) in src.iter().zip(dst) {
        let r = [x, y, 1.0];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += r[i] * r[j];
            }
            bu[i] += r[i] * u;
            bv[i] += r[i] * v;
        }
    }
    let inv = invert(&[m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2]])?;
    let solve = |b: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| (0..3).map(|j| inv[i * 3 + j] * b[j]).sum()) };
    let (a, b) = (solve(bu), solve(bv));
    Some([a[0], a[1], a[2], b[0], b[1], b[2], 0.0, 0.0, 1.0])
}

/// A decoded patch: its address (cells), quality and homography (chart
/// cells → image px).
type Found = (f64, f64, f64, [f64; 9]);

/// Finds the calibration sheet in `p` by decoding its Astrolabel patches: returns the map
/// from sheet px to image px, the sheet's turn (deg), its hatch patches' cell
/// size (px at 600 dpi) and a report.
pub fn locate(p: &Photo, marks: &Marks) -> Result<([f64; 9], f64, i64, String), String> {
    use astrolabel_core::chart::decode_chart;
    use astrolabel_core::decode::{DecodeParams, Image};
    if p.w.min(p.h) < 64 {
        return Err(format!("the photo is {}×{} px: too small to find the sheet in", p.w, p.h));
    }
    let img = Image::darkness_from_rgb8(p.w, p.h, &p.rgb);
    let codes = astrolabel_core::codes::CodeSet::chart();
    // Decodes a square of side `side` centered at (cx, cy) (moved inside
    // the image); the decoder reads from the center out.
    let decode_at = |cx: f64, cy: f64, side: f64| -> Option<Found> {
        let t = (side as usize).clamp(64, p.w.min(p.h));
        let x0 = ((cx - t as f64 / 2.0).max(0.0) as usize).min(p.w - t);
        let y0 = ((cy - t as f64 / 2.0).max(0.0) as usize).min(p.h - t);
        let mut sub = Image::new(t, t);
        for y in 0..t {
            sub.data[y * t..(y + 1) * t].copy_from_slice(&img.data[(y0 + y) * p.w + x0..(y0 + y) * p.w + x0 + t]);
        }
        let f = decode_chart(&sub, &codes, &DecodeParams::default()).ok()?;
        let (ox, oy) = (x0 as f64, y0 as f64);
        let h = f.homography;
        let h = [h[0] + ox * h[6], h[1] + ox * h[7], h[2] + ox * h[8], h[3] + oy * h[6], h[4] + oy * h[7], h[5] + oy * h[8], h[6], h[7], h[8]];
        Some((f.x, f.y, f.confidence * f.cells as f64, h))
    };
    let inside = |(sx, sy): (f64, f64), (x, y): (f64, f64)| sx >= x && sy >= y && sx < x + marks.size && sy < y + marks.size;
    let which_ref = |f: &Found| marks.refs.iter().position(|&c| inside(marks.ref_frame.sheet(f.0, f.1), c));
    let mut refs: Vec<Option<Found>> = vec![None; marks.refs.len()];

    // First, any reference: tiles about a patch across, if the sheet filled
    // the image, nearest the image's corners first (where the references
    // usually are), a few at a time on all cores.
    let est = p.w.max(p.h) as f64 * marks.size / marks.h as f64;
    let step = 0.4 * est;
    let mut centers: Vec<(f64, f64)> = Vec::new();
    let mut y = est / 2.0;
    while y < p.h as f64 {
        let mut x = est / 2.0;
        while x < p.w as f64 {
            centers.push((x, y));
            x += step;
        }
        y += step;
    }
    let corner_dist = |&(x, y): &(f64, f64)| x.min(p.w as f64 - x).hypot(y.min(p.h as f64 - y));
    centers.sort_by(|a, b| corner_dist(a).total_cmp(&corner_dist(b)));
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    for batch in centers.chunks(threads) {
        let got: Vec<Option<Found>> = std::thread::scope(|sc| {
            let hs: Vec<_> = batch.iter().map(|&(x, y)| sc.spawn(move || decode_at(x, y, 1.2 * est))).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for f in got.into_iter().flatten() {
            if let Some(k) = which_ref(&f) {
                if refs[k].is_none_or(|r| r.2 < f.2) {
                    refs[k] = Some(f);
                }
            }
        }
        // Two references place the rest well enough to find them.
        if refs.iter().flatten().count() >= 2 {
            break;
        }
    }
    // Points across each found reference: sheet px → image px.
    let points = |refs: &[Option<Found>]| {
        let (mut src, mut dst) = (Vec::new(), Vec::new());
        for (corner, f) in marks.refs.iter().zip(refs) {
            let Some(f) = f else { continue };
            for sy in linspace(corner.1 + 0.15 * marks.size, corner.1 + 0.85 * marks.size, 5) {
                for sx in linspace(corner.0 + 0.15 * marks.size, corner.0 + 0.85 * marks.size, 5) {
                    let (cx, cy) = marks.ref_frame.cell(sx, sy);
                    src.push((sx, sy));
                    dst.push(apply(&f.3, cx, cy));
                }
            }
        }
        (src, dst)
    };
    // The sheet as known so far (affine until there are enough references
    // for perspective); then decode where it puts a patch: at its predicted
    // center, else a little around it.
    let model = |refs: &[Option<Found>]| {
        let (src, dst) = points(refs);
        if refs.iter().flatten().count() >= 3 {
            fit_homography(&src, &dst)
        } else {
            fit_affine(&src, &dst)
        }
    };
    let search = |m: &[f64; 9], corner: (f64, f64), want: &dyn Fn(&Found) -> bool| -> Option<Found> {
        let (cx, cy) = apply(m, corner.0 + marks.size / 2.0, corner.1 + marks.size / 2.0);
        let a = apply(m, corner.0, corner.1);
        let b = apply(m, corner.0 + marks.size, corner.1 + marks.size);
        let side = (b.0 - a.0).hypot(b.1 - a.1) / std::f64::consts::SQRT_2;
        let mut offsets = vec![(0.0, 0.0)];
        for (r, n) in [(0.35, 8), (0.7, 12), (1.05, 16)] {
            for k in 0..n {
                let t = k as f64 * std::f64::consts::TAU / n as f64;
                offsets.push((r * side * t.cos(), r * side * t.sin()));
            }
        }
        offsets.into_iter().find_map(|(dx, dy)| decode_at(cx + dx, cy + dy, 1.3 * side).filter(|f| want(f)))
    };
    if refs.iter().all(Option::is_none) {
        return Err("found none of the sheet's reference patches (the gray squares in three corners); \
                    scan at 300 dpi or more, or photograph the sheet filling the frame"
            .into());
    }
    // Twice: a reference missed with a rough model may be found with a
    // better one.
    for _ in 0..2 {
        for k in 0..refs.len() {
            if refs[k].is_some() {
                continue;
            }
            let Some(m) = model(&refs) else { break };
            refs[k] = search(&m, marks.refs[k], &|f| which_ref(f) == Some(k));
        }
    }
    let found = refs.iter().flatten().count();
    if found < 2 {
        return Err(format!("found {found} of the sheet's {} reference patches (the gray squares in three corners); need 2", refs.len()));
    }
    let rough = model(&refs).ok_or("could not place the sheet in the image")?;

    // Every cell of a patch, measured on its own (region::locate_cells, to
    // about a hundredth of a cell): (cell, image px). A decoder fix's own
    // homography can be off by a few px at a patch's edges.
    let cells_of = |corner: (f64, f64)| -> Vec<((f64, f64), (f64, f64))> {
        let (cx, cy) = apply(&rough, corner.0 + marks.size / 2.0, corner.1 + marks.size / 2.0);
        let a = apply(&rough, corner.0, corner.1);
        let b = apply(&rough, corner.0 + marks.size, corner.1 + marks.size);
        let t = (((b.0 - a.0).hypot(b.1 - a.1) / std::f64::consts::SQRT_2 * 1.3) as usize).clamp(64, p.w.min(p.h));
        let x0 = ((cx - t as f64 / 2.0).max(0.0) as usize).min(p.w - t);
        let y0 = ((cy - t as f64 / 2.0).max(0.0) as usize).min(p.h - t);
        let gray: Vec<u8> = (y0..y0 + t)
            .flat_map(|y| (x0..x0 + t).map(move |x| (y, x)))
            .map(|(y, x)| {
                let k = 3 * (y * p.w + x);
                (0.299 * p.rgb[k] as f64 + 0.587 * p.rgb[k + 1] as f64 + 0.114 * p.rgb[k + 2] as f64).round() as u8
            })
            .collect();
        match astrolabel_core::region::locate_cells(t, t, astrolabel_core::region::Pixels::Gray(&gray), &codes) {
            Ok((_, cells)) => {
                cells.iter().filter(|c| c.x.is_finite() && c.y.is_finite()).map(|c| ((c.i as f64, c.j as f64), (x0 as f64 + c.x, y0 as f64 + c.y))).collect()
            }
            Err(_) => vec![],
        }
    };
    // The references' cells, kept where their address is inside their
    // patch, place the sheet.
    let (mut src, mut dst) = (Vec::new(), Vec::new());
    for (k, corner) in marks.refs.iter().enumerate() {
        let before = src.len();
        for ((i, j), at) in cells_of(*corner) {
            let s = marks.ref_frame.sheet(i, j);
            if inside(s, (corner.0 + 16.0, corner.1 + 16.0)) && inside(s, (corner.0 - 16.0, corner.1 - 16.0)) {
                src.push(s);
                dst.push(at);
            }
        }
        // None measured: the fix's points instead.
        if src.len() == before {
            if let Some(f) = refs[k] {
                for sy in linspace(corner.1 + 0.15 * marks.size, corner.1 + 0.85 * marks.size, 5) {
                    for sx in linspace(corner.0 + 0.15 * marks.size, corner.0 + 0.85 * marks.size, 5) {
                        let (cx, cy) = marks.ref_frame.cell(sx, sy);
                        src.push((sx, sy));
                        dst.push(apply(&f.3, cx, cy));
                    }
                }
            }
        }
    }
    // The sheet from the references alone (affine if one was missed).
    let h = if found >= 3 { fit_homography(&src, &dst) } else { fit_affine(&src, &dst) }.ok_or("could not place the sheet in the image")?;

    // The turn: the address at the turn patch's center, read through its
    // own fix. It needs no geometry but where the patch is.
    let center = apply(&h, marks.turn_patch.0 + marks.size / 2.0, marks.turn_patch.1 + marks.size / 2.0);
    let address = |f: &Found| invert(&f.3).map(|fi| apply(&fi, center.0, center.1));
    let ys = (TURN_BASE.1 + 2 * (CELLS.start() - 16)) as f64 - 1.5..(TURN_BASE.1 + 2 * (CELLS.end() - 16)) as f64 + 1.5;
    let near_base = |f: &Found| address(f).is_some_and(|(_, y)| ys.contains(&y));
    let f = search(&h, marks.turn_patch, &near_base).ok_or("could not read the turn patch (the gray square labeled turn)")?;
    let (ax, ay) = address(&f).unwrap();
    let n = ((ax - TURN_BASE.0 as f64) / 2.0).round();
    let m = ((ay - TURN_BASE.1 as f64) / 2.0).round();
    if !(0.0..720.0).contains(&n) || (ax - TURN_BASE.0 as f64 - 2.0 * n).abs() > 0.75 || (ay - TURN_BASE.1 as f64 - 2.0 * m).abs() > 0.75 {
        return Err(format!("the turn patch reads {ax:.2}, {ay:.2}: not a turn and cell size"));
    }
    let turn = if n > 360.0 { n / 2.0 - 360.0 } else { n / 2.0 } + 0.0;
    let cell = 16 + m as i64;

    // With the turn known, the turn patch's cells place the sheet too: cell
    // (i, j) is (i, j) - turn_address cells from its center, turned by `turn`.
    let ta = turn_address(turn, cell);
    let (sn, cs) = turn.to_radians().sin_cos();
    let tc = (marks.turn_patch.0 + marks.size / 2.0, marks.turn_patch.1 + marks.size / 2.0);
    for ((i, j), at) in cells_of(marks.turn_patch) {
        let (u, v) = ((i - ta.0 as f64) * CELL, (j - ta.1 as f64) * CELL);
        let s = (tc.0 + cs * u - sn * v, tc.1 + sn * u + cs * v);
        if inside(s, (marks.turn_patch.0 + 16.0, marks.turn_patch.1 + 16.0)) && inside(s, (marks.turn_patch.0 - 16.0, marks.turn_patch.1 - 16.0)) {
            src.push(s);
            dst.push(at);
        }
    }
    let h = fit_homography(&src, &dst).ok_or("could not place the sheet in the image")?;
    // How well one map fits all the patches (image px, RMS).
    let rms = (src
        .iter()
        .zip(&dst)
        .map(|(&(x, y), &(u, v))| {
            let (a, b) = apply(&h, x, y);
            (a - u).powi(2) + (b - v).powi(2)
        })
        .sum::<f64>()
        / src.len() as f64)
        .sqrt();
    let report = format!(
        "found {found} of {} reference patches and the turn patch ({} cells, fit within {rms:.2} px)\nturn {turn} deg, cells {:.3} mm (from the turn patch)\n",
        refs.len(),
        src.len(),
        cell_mm(cell)
    );
    Ok((h, turn, cell, report))
}

/// Measures `p`, the sheet placed by `h` (sheet px → image px), at
/// `patches` (sheet px); returns the report and the printer's tones.
pub fn measure(p: &Photo, h: &[f64; 9], patches: &[Patch]) -> Result<(String, Tones), String> {
    let lin: [f64; 256] = std::array::from_fn(|v| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let px = |u: f64, v: f64, ch: usize| -> f64 {
        let (x, y) = (u.round_ties_even().clamp(0.0, (p.w - 1) as f64) as usize, v.round_ties_even().clamp(0.0, (p.h - 1) as f64) as usize);
        lin[p.rgb[3 * (y * p.w + x) + ch] as usize]
    };

    // Every patch and its paper strips (below) must be in the photo: pixels
    // past its edge would be read as the nearest edge pixel.
    let name = |q: &Patch| format!("{} {} {}%", TONERS[q.toner], q.kind, q.pct);
    let (wmax, hmax) = ((p.w - 1) as f64, (p.h - 1) as f64);
    let off: Vec<String> = patches
        .iter()
        .filter(|q| {
            let (x0, x1) = (q.x + 0.15 * q.w, q.x + 0.85 * q.w);
            let (y0, y1) = (q.y - 22.0, q.y + q.h + 22.0);
            [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].iter().any(|&(x, y)| {
                let (u, v) = apply(h, x, y);
                !((0.0..=wmax).contains(&u) && (0.0..=hmax).contains(&v))
            })
        })
        .map(name)
        .collect();
    if !off.is_empty() {
        return Err(format!(
            "{} of {} patches are not wholly in the photo ({}{}): photograph the whole sheet",
            off.len(),
            patches.len(),
            off[..off.len().min(5)].join(", "),
            if off.len() > 5 { ", …" } else { "" }
        ));
    }

    // A patch's reflectance relative to the paper above and below it.
    let read = |q: &Patch| -> Result<f64, String> {
        let ch = CHANNEL[q.toner];
        let xs: Vec<f64> = linspace(q.x + 0.15 * q.w, q.x + 0.85 * q.w, 40).collect();
        let ys: Vec<f64> = linspace(q.y + 0.15 * q.h, q.y + 0.85 * q.h, 40).collect();
        // Paper strips 12-22 sheet px above and below, same columns.
        let strips: Vec<f64> = linspace(q.y - 22.0, q.y - 12.0, 4).chain(linspace(q.y + q.h + 12.0, q.y + q.h + 22.0, 4)).collect();
        let mut sum = 0.0;
        for &x in &xs {
            let col = ys.iter().map(|&y| {
                let (u, v) = apply(h, x, y);
                px(u, v, ch)
            });
            let col = col.sum::<f64>() / ys.len() as f64;
            let mut paper: Vec<f64> = strips
                .iter()
                .map(|&y| {
                    let (u, v) = apply(h, x, y);
                    px(u, v, ch)
                })
                .collect();
            let paper = median(&mut paper);
            if paper <= 0.0 || paper.is_nan() {
                return Err(format!("the paper next to patch {} reads black: is the sheet lit evenly?", name(q)));
            }
            sum += col / paper;
        }
        Ok(sum / xs.len() as f64)
    };

    // Reflectance per toner, kind and coverage (tenths of a percent: the
    // patch's drawn coverage where it has one); patches repeated on the
    // sheet are averaged. Kinds keep the sheet's order.
    type Kinds<'a> = Vec<(&'a str, BTreeMap<i64, Vec<f64>>)>;
    let mut acc: [Kinds; 4] = Default::default();
    for q in patches {
        let c = q.coverage.map_or(q.pct as i64 * 10, |c| (1000.0 * c).round() as i64);
        let kinds = &mut acc[q.toner];
        let k = match kinds.iter().position(|(k, _)| *k == q.kind) {
            Some(k) => k,
            None => {
                kinds.push((q.kind, BTreeMap::new()));
                kinds.len() - 1
            }
        };
        kinds[k].1.entry(c).or_default().push(read(q)?);
    }
    let mean = |v: &Vec<f64>| v.iter().sum::<f64>() / v.len() as f64;
    let mut tones = Tones::default();
    let mut nested: Vec<(usize, &str, Vec<[f32; 2]>)> = Vec::new();
    for (t, kinds) in acc.iter().enumerate() {
        let Some((_, plain)) = kinds.iter().find(|(k, _)| *k == "plain") else { return Err(format!("no plain {} patches", TONERS[t])) };
        let (pp, pr): (Vec<f64>, Vec<f64>) = plain.iter().map(|(&c, v)| (c as f64 / 10.0, mean(v))).unzip();
        // Plain coverage of reflectance r (the plain ramp falls with coverage).
        let looks_like = |r: f64| -> f64 {
            let n = pr.len();
            if r >= pr[0] {
                return pp[0];
            }
            if r <= pr[n - 1] {
                return pp[n - 1];
            }
            // (r is finite here, so this finds one; n − 2 only guards it.)
            let i = (0..n - 1).find(|&i| r >= pr[i + 1]).unwrap_or(n - 2);
            pp[i] + (pp[i + 1] - pp[i]) * (pr[i] - r) / (pr[i] - pr[i + 1])
        };
        for (kind, chart) in kinds.iter().filter(|(k, _)| *k != "plain") {
            // Lines inside another toner's are read against its 0 % patch (the
            // outer lines alone), so the outer toner's own darkening drops out.
            let r0 = chart.get(&0).map_or(1.0, mean);
            if r0 <= 0.0 || !r0.is_finite() {
                return Err(format!("{} {kind}: its 0 % patch reads black", TONERS[t]));
            }
            let pts: Vec<(f64, f64)> = chart.iter().map(|(&c, v)| (c as f64 / 10.0, looks_like(mean(v) / r0))).collect();
            let curve = rising(&pts);
            match *kind {
                "chart" => tones.curves[t] = curve,
                _ => nested.push((t, kind, curve)),
            }
        }
    }
    // In sheet order.
    let first = |t: usize, kind: &str| patches.iter().position(|q| q.toner == t && q.kind == kind);
    nested.sort_by_key(|&(t, kind, _)| first(t, kind));
    let outer = |kind: &str| TONERS.iter().position(|&t| kind.ends_with(t)).unwrap();
    tones.nested = nested.iter().map(|(t, kind, c)| (*t, outer(kind), c.clone())).collect();
    let mut rows: Vec<(String, &Vec<[f32; 2]>)> = TONERS.iter().map(char::to_string).zip(&tones.curves).collect();
    rows.extend(nested.iter().map(|(t, kind, c)| (format!("{} {kind}", TONERS[*t]), c)));
    Ok((table(&rows), tones))
}

/// The measured tones as a table: per row, the plain tone % each hatch
/// coverage % looks like.
fn table(rows: &[(String, &Vec<[f32; 2]>)]) -> String {
    // Columns by nominal coverage (the drawn one can be a little off it).
    let key = |c: f32| (c / 10.0).round() as i64 * 10;
    let mut cols: Vec<i64> = rows.iter().flat_map(|(_, c)| c.iter().map(|p| key(p[0]))).filter(|&c| c > 0 && c < 100).collect();
    cols.sort();
    cols.dedup();
    let mut s = String::from("\nlooks like plain %, by hatch coverage %\n      ");
    for c in &cols {
        s += &format!("{c:>6}");
    }
    for (name, curve) in rows {
        s += &format!("\n{name:<6}");
        for &c in &cols {
            match curve.iter().find(|p| key(p[0]) == c) {
                Some(p) => s += &format!("{:>6.1}", p[1]),
                None => s += "      ",
            }
        }
    }
    s.lines().map(str::trim_end).collect::<Vec<_>>().join("\n") + "\n\n"
}

/// A tone curve through measured points (coverage %, looks like %): from
/// (0, 0) to (100, 100), never falling (noise can make a point read a
/// little lighter than the one before).
fn rising(pts: &[(f64, f64)]) -> Vec<[f32; 2]> {
    let mut curve = vec![[0.0f32, 0.0]];
    for &(c, l) in pts {
        let last = curve[curve.len() - 1];
        if c > last[0] as f64 && c < 100.0 {
            curve.push([c as f32, (l as f32).clamp(last[1], 100.0)]);
        }
    }
    curve.push([100.0, 100.0]);
    curve
}

/// A cell of `px` px at 600 dpi, in mm.
pub fn cell_mm(px: i64) -> f64 {
    (px as f64 * 25.4 / 600.0 * 1000.0).round() / 1000.0
}

/// A tone profile as JSON: the turn and cell size its sheet was printed at,
/// and per toner and per toner inside another's ("m in y"), points
/// [coverage %, looks like %].
pub fn tones_json(t: &Tones, caption: Option<&str>, turn: f64, cell_mm: f64) -> String {
    let curve = |c: &[[f32; 2]]| c.iter().map(|[a, b]| format!("[{a:.1}, {b:.1}]")).collect::<Vec<_>>().join(", ");
    let mut out = String::from("{\n");
    if let Some(c) = caption {
        out += &format!("  \"caption\": {},\n", super::js_string(c));
    }
    out += &format!("  \"turn\": {turn},\n  \"cell mm\": {cell_mm},\n");
    let mut fields: Vec<String> = TONERS.iter().zip(&t.curves).map(|(name, c)| format!("  \"{name}\": [{}]", curve(c))).collect();
    fields.extend(t.nested.iter().map(|(i, o, c)| format!("  \"{} in {}\": [{}]", TONERS[*i], TONERS[*o], curve(c))));
    out + &fields.join(",\n") + "\n}\n"
}

/// A tone profile: the turn it was measured at, and its curves at one or
/// more cell sizes (mm), the first the profile's own.
pub struct Profile {
    pub turn: Option<f64>,
    pub sizes: Vec<(f64, Tones)>,
}

impl Profile {
    /// The cell size charts made with it default to.
    pub fn cell_mm(&self) -> f64 {
        self.sizes[0].0
    }

    /// Its tones for cells of `cell_mm` (see [`Tones::for_cell`]).
    pub fn tones(&self, cell_mm: f64) -> Tones {
        Tones::for_cell(&self.sizes, cell_mm)
    }
}

/// Reads a tone profile written by [`tones_json`]: its curves at the top
/// level, at its "cell mm" (default 1.355), or per cell size, a list of
/// objects each with its "cell mm" and curves under "sizes".
pub fn read_tones(path: &str) -> Result<Profile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let bad = |what: &str| format!("{path}: {what}");
    let mut j = Json { s: text.as_bytes(), i: 0, depth: 0 };
    let Value::Obj(fields) = j.value().ok_or_else(|| bad("not JSON"))? else { return Err(bad("not a JSON object")) };
    let num = |fields: &[(String, Value)], name: &str| {
        fields.iter().find_map(|(k, v)| match v {
            Value::Num(t) if k == name => Some(*t),
            _ => None,
        })
    };
    let default_cell = cell_mm(astrolabel_core::chart::PRINT_CELL as i64);
    let sizes = match fields.iter().find(|(k, _)| k == "sizes") {
        Some((_, Value::Arr(list))) if !list.is_empty() => list
            .iter()
            .map(|v| match v {
                Value::Obj(f) => Ok((num(f, "cell mm").ok_or_else(|| bad("each of \"sizes\" wants a \"cell mm\""))?, parse_tones(f, &bad)?)),
                _ => Err(bad("\"sizes\" is a list of objects")),
            })
            .collect::<Result<Vec<_>, String>>()?,
        Some(_) => return Err(bad("\"sizes\" is a list of objects")),
        None => vec![(num(&fields, "cell mm").unwrap_or(default_cell), parse_tones(&fields, &bad)?)],
    };
    Ok(Profile { turn: num(&fields, "turn"), sizes })
}

/// One cell size's curves: "c", "m", "y", "k", and any toner inside
/// another's ("m in y" and the like).
fn parse_tones(fields: &[(String, Value)], bad: &dyn Fn(&str) -> String) -> Result<Tones, String> {
    let curve = |name: &str| -> Result<Vec<[f32; 2]>, String> {
        let Some((_, Value::Arr(pts))) = fields.iter().find(|(k, _)| k == name) else { return Err(bad(&format!("no \"{name}\" curve"))) };
        let mut c = Vec::new();
        for p in pts {
            match p {
                Value::Arr(xy) => match xy[..] {
                    [Value::Num(a), Value::Num(b)] => c.push([a as f32, b as f32]),
                    _ => return Err(bad(&format!("\"{name}\": points are [coverage, looks like]"))),
                },
                _ => return Err(bad(&format!("\"{name}\": points are [coverage, looks like]"))),
            }
        }
        let ok = c.first() == Some(&[0.0, 0.0]) && c.last() == Some(&[100.0, 100.0]) && c.windows(2).all(|w| w[1][0] > w[0][0] && w[1][1] >= w[0][1]);
        if !ok {
            return Err(bad(&format!("\"{name}\" must rise from [0, 0] to [100, 100]")));
        }
        Ok(c)
    };
    let mut nested = Vec::new();
    let toner = |c: u8| TONERS[..3].iter().position(|&t| t as u8 == c);
    for (k, _) in fields {
        if let &[i, b' ', b'i', b'n', b' ', o] = k.as_bytes() {
            if let (Some(i), Some(o)) = (toner(i), toner(o)) {
                if i != o {
                    nested.push((i, o, curve(k)?));
                }
            }
        }
    }
    Ok(Tones { curves: [curve("c")?, curve("m")?, curve("y")?, curve("k")?], nested })
}

/// Just enough JSON for a tone profile.
enum Value {
    Num(f64),
    Arr(Vec<Value>),
    Obj(Vec<(String, Value)>),
    Other,
}

struct Json<'a> {
    s: &'a [u8],
    i: usize,
    /// How deep in lists and objects.
    depth: usize,
}

impl Json<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        let ok = self.s.get(self.i) == Some(&c);
        self.i += ok as usize;
        ok
    }

    fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = Vec::new();
        loop {
            match *self.s.get(self.i)? {
                b'"' => break,
                b'\\' => {
                    self.i += 1;
                    out.push(match *self.s.get(self.i)? {
                        b'n' => b'\n',
                        b't' => b'\t',
                        c => c,
                    });
                }
                c => out.push(c),
            }
            self.i += 1;
        }
        self.i += 1;
        String::from_utf8(out).ok()
    }

    /// The next value; none past 16 deep, far more than a profile nests.
    fn value(&mut self) -> Option<Value> {
        self.depth += 1;
        let v = if self.depth <= 16 { self.any() } else { None };
        self.depth -= 1;
        v
    }

    fn any(&mut self) -> Option<Value> {
        self.ws();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut f = Vec::new();
                if !self.eat(b'}') {
                    loop {
                        let k = self.string()?;
                        if !self.eat(b':') {
                            return None;
                        }
                        f.push((k, self.value()?));
                        if self.eat(b'}') {
                            break;
                        }
                        if !self.eat(b',') {
                            return None;
                        }
                    }
                }
                Some(Value::Obj(f))
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                if !self.eat(b']') {
                    loop {
                        a.push(self.value()?);
                        if self.eat(b']') {
                            break;
                        }
                        if !self.eat(b',') {
                            return None;
                        }
                    }
                }
                Some(Value::Arr(a))
            }
            b'"' => self.string().map(|_| Value::Other),
            _ => {
                let start = self.i;
                while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c)) {
                    self.i += 1;
                }
                let w = std::str::from_utf8(&self.s[start..self.i]).ok()?;
                match w {
                    "true" | "false" | "null" => Some(Value::Other),
                    _ => w.parse().ok().map(Value::Num),
                }
            }
        }
    }
}
