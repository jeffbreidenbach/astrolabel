//! Tone calibration: measures a photo of `astrolabe calibrate`'s third sheet and
//! finds, per toner, the chart coverage that looks like each plain tone the
//! printer screens itself.
//!
//! Each patch is read in the camera channel its toner absorbs (red for cyan,
//! green for magenta, blue for yellow, green for black), linearized from
//! sRGB, and divided column by column by the bare paper just above and below
//! it, which cancels uneven light and banding. A chart patch of coverage c
//! then matches the plain patch of the same reflectance: plain coverage
//! p(c), interpolated along the plain ramp. Comparing within one photo
//! cancels the camera's own tone curve.

use astrolabe_core::chart::Tones;
use std::collections::BTreeMap;

/// A patch on the sheet (sheet px): toner 0-3 (C, M, Y, K); kind "plain",
/// "chart" or "chart in yellow"; its nominal percent and, for hatch lines,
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

struct Photo {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

impl Photo {
    fn gray(&self, x: usize, y: usize) -> f64 {
        let k = 3 * (y * self.w + x);
        (self.rgb[k] as f64 + self.rgb[k + 1] as f64 + self.rgb[k + 2] as f64) / 3.0
    }
}

/// The projective map taking `src` to `dst` (four points each).
fn homography(src: &[(f64, f64); 4], dst: &[(f64, f64); 4]) -> [f64; 9] {
    let mut a = [[0.0f64; 9]; 8];
    for (k, (&(x, y), &(u, v))) in src.iter().zip(dst).enumerate() {
        a[2 * k] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[2 * k + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for c in 0..8 {
        let p = (c..8).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs())).unwrap();
        a.swap(c, p);
        for r in 0..8 {
            if r != c {
                let f = a[r][c] / a[c][c];
                for k in c..9 {
                    a[r][k] -= f * a[c][k];
                }
            }
        }
    }
    let mut h = [1.0; 9];
    for c in 0..8 {
        h[c] = a[c][8] / a[c][c];
    }
    h
}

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
    if n % 2 == 1 { v[n / 2] } else { 0.5 * (v[n / 2 - 1] + v[n / 2]) }
}

/// Guesses the four corner marks: the solid dark squares on paper nearest
/// the photo's corners. Text is never solid over a square's width, and a
/// dark background is not mostly paper around, so neither is taken.
fn corner_guesses(p: &Photo) -> Result<[(f64, f64); 4], String> {
    let step = 4;
    let (sw, sh) = (p.w.div_ceil(step), p.h.div_ceil(step));
    let small: Vec<f64> = (0..sh).flat_map(|y| (0..sw).map(move |x| (x, y))).map(|(x, y)| p.gray(x * step, y * step)).collect();
    let thresh = 0.5 * median(&mut small.clone());
    // Summed-area table of the dark pixels.
    let mut s = vec![0.0f64; (sw + 1) * (sh + 1)];
    for y in 0..sh {
        for x in 0..sw {
            let d = (small[y * sw + x] < thresh) as u8 as f64;
            s[(y + 1) * (sw + 1) + x + 1] = d + s[y * (sw + 1) + x + 1] + s[(y + 1) * (sw + 1) + x] - s[y * (sw + 1) + x];
        }
    }
    // Dark share of the n × n box around (x, y); 1 where it leaves the image.
    let boxed = |x: usize, y: usize, n: usize| -> f64 {
        let r = n / 2;
        if x < r || y < r || x - r + n > sw || y - r + n > sh {
            return 1.0;
        }
        let (x0, y0, x1, y1) = (x - r, y - r, x - r + n, y - r + n);
        let at = |x: usize, y: usize| s[y * (sw + 1) + x];
        (at(x1, y1) - at(x1, y0) - at(x0, y1) + at(x0, y0)) / (n * n) as f64
    };
    let k = 3.max((0.010 * sw.max(sh) as f64) as usize);
    let mut pts = Vec::new();
    for y in 0..sh {
        for x in 0..sw {
            if boxed(x, y, k) > 0.9 && boxed(x, y, 4 * k) < 0.4 {
                pts.push(((x * step) as f64, (y * step) as f64));
            }
        }
    }
    if pts.is_empty() {
        return Err("no solid corner marks found in the photo".into());
    }
    let (w, h) = (p.w as f64, p.h as f64);
    Ok([(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(|(cx, cy)| {
        *pts.iter().min_by(|a, b| (a.0 - cx).hypot(a.1 - cy).total_cmp(&(b.0 - cx).hypot(b.1 - cy))).unwrap()
    }))
}

/// Centroids (photo px) of the dark corner squares near each guess.
fn find_marks(p: &Photo, guesses: &[(f64, f64); 4]) -> Result<[(f64, f64); 4], String> {
    let mut out = [(0.0, 0.0); 4];
    for (o, &(gx, gy)) in out.iter_mut().zip(guesses) {
        let r = (0.035 * p.w.max(p.h) as f64) as i64;
        let (x0, y0) = ((gx as i64 - r).max(0) as usize, (gy as i64 - r).max(0) as usize);
        let (x1, y1) = (((gx as i64 + r).max(0) as usize).min(p.w), ((gy as i64 + r).max(0) as usize).min(p.h));
        let mut win: Vec<f64> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| p.gray(x, y)).collect();
        if win.is_empty() {
            return Err(format!("no corner mark near {gx:.0},{gy:.0}"));
        }
        let mut sorted = win.clone();
        sorted.sort_by(f64::total_cmp);
        let t = 0.9 * (sorted.len() - 1) as f64;
        let p90 = sorted[t as usize] + (t - t.floor()) * (sorted[(t as usize + 1).min(sorted.len() - 1)] - sorted[t as usize]);
        let ww = x1 - x0;
        let dark: Vec<(f64, f64)> = win
            .drain(..)
            .enumerate()
            .filter(|&(_, v)| v < 0.45 * p90)
            .map(|(k, _)| ((k % ww) as f64, (k / ww) as f64))
            .collect();
        if dark.len() < 50 {
            return Err(format!("no corner mark near {gx:.0},{gy:.0}"));
        }
        let mean = |v: &mut dyn Iterator<Item = &(f64, f64)>| {
            let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
            for &(x, y) in v {
                sx += x;
                sy += y;
                n += 1.0;
            }
            (sx / n, sy / n)
        };
        // The centroid, then only the dark pixels near it (the square).
        let (mut mx, mut my) = mean(&mut dark.iter());
        let half = r as f64 / 2.0;
        for _ in 0..3 {
            (mx, my) = mean(&mut dark.iter().filter(|&&(x, y)| (x - mx).abs() < half && (y - my).abs() < half));
        }
        *o = (x0 as f64 + mx, y0 as f64 + my);
    }
    Ok(out)
}

/// Measures `photo` of the calibration sheet whose corner marks' centers
/// are `marks` and patches `patches` (sheet px); returns the report and the
/// printer's tones.
pub fn measure(photo: &str, marks: &[(f64, f64); 4], patches: &[Patch]) -> Result<(String, Tones), String> {
    let err = |e: image::ImageError| format!("{photo}: {e}");
    let mut dec = image::ImageReader::open(photo).map_err(|e| format!("{photo}: {e}"))?.with_guessed_format().map_err(|e| format!("{photo}: {e}"))?.into_decoder().map_err(err)?;
    use image::ImageDecoder;
    let orient = dec.orientation().map_err(err)?;
    let mut img = image::DynamicImage::from_decoder(dec).map_err(err)?;
    img.apply_orientation(orient);
    let img = img.to_rgb8();
    let p = Photo { w: img.width() as usize, h: img.height() as usize, rgb: img.into_raw() };
    let mut report = String::new();
    let found = find_marks(&p, &corner_guesses(&p)?)?;
    report += &format!("corner marks at {}\n", found.iter().map(|(x, y)| format!("{x:.0},{y:.0}")).collect::<Vec<_>>().join(" "));
    let lin: [f64; 256] = std::array::from_fn(|v| {
        let v = v as f64 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let px = |u: f64, v: f64, ch: usize| -> f64 {
        let (x, y) = (u.round_ties_even().clamp(0.0, (p.w - 1) as f64) as usize, v.round_ties_even().clamp(0.0, (p.h - 1) as f64) as usize);
        lin[p.rgb[3 * (y * p.w + x) + ch] as usize]
    };

    // The page may be turned in the photo: of the four quarter turns, take
    // the one under which the darkest plain patch reads darkest against the
    // lightest (only the right one puts them on those patches).
    let plains: Vec<&Patch> = patches.iter().filter(|q| q.kind == "plain").collect();
    let darkest = plains.iter().max_by_key(|q| (q.toner == 3, q.pct)).ok_or("no plain patches")?;
    let lightest = plains.iter().min_by_key(|q| q.pct).unwrap();
    let center = |h: &[f64; 9], q: &Patch| -> Option<f64> {
        let (u, v) = apply(h, q.x + q.w / 2.0, q.y + q.h / 2.0);
        let (u, v) = (u.round_ties_even(), v.round_ties_even());
        if !(0.0..p.w as f64).contains(&u) || !(0.0..p.h as f64).contains(&v) {
            return None;
        }
        let (u, v) = (u as usize, v as usize);
        let (mut s, mut n) = (0.0, 0.0);
        for y in v.saturating_sub(5)..(v + 6).min(p.h) {
            for x in u.saturating_sub(5)..(u + 6).min(p.w) {
                s += p.gray(x, y);
                n += 1.0;
            }
        }
        Some(s / n)
    };
    // Corners in order around the page.
    let ring = [0usize, 1, 3, 2];
    let mut best: Option<(f64, [f64; 9], usize)> = None;
    for r in 0..4 {
        let order: [(f64, f64); 4] = std::array::from_fn(|i| found[ring[(ring.iter().position(|&c| c == i).unwrap() + r) % 4]]);
        let h = homography(marks, &order);
        let (Some(d), Some(l)) = (center(&h, darkest), center(&h, lightest)) else { continue };
        if best.as_ref().is_none_or(|b| d / l < b.0) {
            best = Some((d / l, h, r));
        }
    }
    let (_, h, turned) = best.ok_or("could not place the sheet on the photo")?;
    if turned > 0 {
        report += &format!("page turned {} deg in the photo\n", 90 * turned);
    }

    // A patch's reflectance relative to the paper above and below it.
    let read = |q: &Patch| -> f64 {
        let ch = CHANNEL[q.toner];
        let xs: Vec<f64> = linspace(q.x + 0.15 * q.w, q.x + 0.85 * q.w, 40).collect();
        let ys: Vec<f64> = linspace(q.y + 0.15 * q.h, q.y + 0.85 * q.h, 40).collect();
        // Paper strips 12-22 sheet px above and below, same columns.
        let strips: Vec<f64> = linspace(q.y - 22.0, q.y - 12.0, 4).chain(linspace(q.y + q.h + 12.0, q.y + q.h + 22.0, 4)).collect();
        let mut sum = 0.0;
        for &x in &xs {
            let col = ys.iter().map(|&y| {
                let (u, v) = apply(&h, x, y);
                px(u, v, ch)
            });
            let col = col.sum::<f64>() / ys.len() as f64;
            let mut paper: Vec<f64> = strips
                .iter()
                .map(|&y| {
                    let (u, v) = apply(&h, x, y);
                    px(u, v, ch)
                })
                .collect();
            sum += col / median(&mut paper);
        }
        sum / xs.len() as f64
    };

    // Reflectance per toner, kind and coverage (tenths of a percent: the
    // patch's drawn coverage where it has one); patches repeated on the
    // sheet are averaged. Kinds keep the sheet's order.
    let mut acc: [Vec<(&str, BTreeMap<i64, Vec<f64>>)>; 4] = Default::default();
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
        kinds[k].1.entry(c).or_default().push(read(q));
    }
    let mean = |v: &Vec<f64>| v.iter().sum::<f64>() / v.len() as f64;
    let mut tones = Tones::default();
    for (t, kinds) in acc.iter().enumerate() {
        let Some((_, plain)) = kinds.iter().find(|(k, _)| *k == "plain") else { return Err(format!("no plain {} patches", TONERS[t])) };
        let (pp, pr): (Vec<f64>, Vec<f64>) = plain.iter().map(|(&c, v)| (c as f64 / 10.0, mean(v))).unzip();
        report += &format!(
            "{} plain reflectance: {}\n",
            TONERS[t],
            pp.iter().zip(&pr).map(|(c, r)| format!("{c}:{r:.3}")).collect::<Vec<_>>().join(" ")
        );
        // Plain coverage of reflectance r (the plain ramp falls with coverage).
        let looks_like = |r: f64| -> f64 {
            let n = pr.len();
            if r >= pr[0] {
                return pp[0];
            }
            if r <= pr[n - 1] {
                return pp[n - 1];
            }
            let i = (0..n - 1).find(|&i| r >= pr[i + 1]).unwrap();
            pp[i] + (pp[i + 1] - pp[i]) * (pr[i] - r) / (pr[i] - pr[i + 1])
        };
        for (kind, chart) in kinds.iter().filter(|(k, _)| *k != "plain") {
            let pts: Vec<(f64, f64)> = chart.iter().map(|(&c, v)| (c as f64 / 10.0, looks_like(mean(v)))).collect();
            let row: Vec<String> = pts.iter().map(|(c, l)| format!("{c:.1}->{l:.0}")).collect();
            report += &format!("  {kind}: chart % -> looks like plain %: {}\n", row.join("  "));
            let curve = rising(&pts);
            match *kind {
                "chart" => tones.curves[t] = curve,
                _ => tones.nested = curve,
            }
        }
    }
    Ok((report, tones))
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

/// A tone profile as JSON: per toner and for magenta in yellow, points
/// [coverage %, looks like %].
pub fn tones_json(t: &Tones, caption: Option<&str>) -> String {
    let curve = |c: &[[f32; 2]]| c.iter().map(|[a, b]| format!("[{a:.1}, {b:.1}]")).collect::<Vec<_>>().join(", ");
    let mut out = String::from("{\n");
    if let Some(c) = caption {
        out += &format!("  \"caption\": \"{}\",\n", c.replace('\\', "\\\\").replace('"', "\\\""));
    }
    for (k, name) in TONERS.iter().enumerate() {
        out += &format!("  \"{name}\": [{}],\n", curve(&t.curves[k]));
    }
    out += &format!("  \"m in y\": [{}]\n}}\n", curve(&t.nested));
    out
}

/// Reads a tone profile written by [`tones_json`].
pub fn read_tones(path: &str) -> Result<Tones, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let bad = |what: &str| format!("{path}: {what}");
    let mut j = Json { s: text.as_bytes(), i: 0 };
    let Value::Obj(fields) = j.value().ok_or_else(|| bad("not JSON"))? else { return Err(bad("not a JSON object")) };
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
    Ok(Tones { curves: [curve("c")?, curve("m")?, curve("y")?, curve("k")?], nested: curve("m in y")? })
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

    fn value(&mut self) -> Option<Value> {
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
