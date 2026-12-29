//! Pictures for charts: resizing.

use std::ops::Range;

/// A `sw × sh` image of `C` bytes a pixel, resized to `w × h`: as the `image`
/// crate's `FilterType::Triangle` does, the same to the bit, its rows spread
/// over all cores: a vertical pass to f32, then a horizontal pass rounded to
/// bytes.
pub fn resize<const C: usize>(src: &[u8], sw: usize, sh: usize, w: usize, h: usize) -> Vec<u8> {
    resize_part::<C>(src, sw, (0, 0, sw, sh), w, h, 0..h)
}

/// [`resize`], the picture trimmed evenly to the new shape rather than
/// stretched.
pub fn cover<const C: usize>(src: &[u8], sw: usize, sh: usize, w: usize, h: usize) -> Vec<u8> {
    cover_rows::<C>(src, sw, sh, w, h, 0..h)
}

/// The given `rows` alone of what [`cover`] gives.
pub(crate) fn cover_rows<const C: usize>(src: &[u8], sw: usize, sh: usize, w: usize, h: usize, rows: Range<usize>) -> Vec<u8> {
    let aspect = w as f64 / h as f64;
    let pw = ((sh as f64 * aspect).round() as usize).clamp(1, sw);
    let ph = ((sw as f64 / aspect).round() as usize).clamp(1, sh);
    resize_part::<C>(src, sw, ((sw - pw) / 2, (sh - ph) / 2, pw, ph), w, h, rows)
}

/// The part (left, top, width, height) of an image with rows of `row` pixels,
/// resized to `w × h`: the given `rows` of that.
fn resize_part<const C: usize>(src: &[u8], row: usize, (x0, y0, sw, sh): (usize, usize, usize, usize), w: usize, h: usize, rows: Range<usize>) -> Vec<u8> {
    let line = |y: usize| &src[((y0 + y) * row + x0) * C..][..sw * C];
    if (w, h) == (sw, sh) {
        return rows.flat_map(|y| line(y).iter().copied()).collect();
    }
    let tmp_rows = resize_taps(sh, h);
    let mut tmp = vec![0f32; sw * rows.len() * C];
    par_rows(&mut tmp, sw * C, |y, out| {
        let (top, ws) = &tmp_rows[rows.start + y];
        for (i, &wt) in ws.iter().enumerate() {
            for (t, &v) in out.iter_mut().zip(line(top + i)) {
                *t += v as f32 * wt;
            }
        }
    });
    let cols = resize_taps(sw, w);
    let mut out = vec![0u8; w * rows.len() * C];
    par_rows(&mut out, w * C, |y, out| {
        let line = &tmp[y * sw * C..(y + 1) * sw * C];
        for (x, (left, ws)) in cols.iter().enumerate() {
            let mut t = [0f32; C];
            for (i, &wt) in ws.iter().enumerate() {
                let k = (left + i) * C;
                for c in 0..C {
                    t[c] += line[k + c] * wt;
                }
            }
            for c in 0..C {
                out[x * C + c] = t[c].clamp(0.0, 255.0).round() as u8;
            }
        }
    });
    out
}

/// For each of `n` output samples from `len` input ones: the first input
/// sample used and the normalized triangle weights, as `image` computes them.
fn resize_taps(len: usize, n: usize) -> Vec<(usize, Vec<f32>)> {
    let ratio = len as f32 / n as f32;
    let sratio = if ratio < 1.0 { 1.0 } else { ratio };
    let support = sratio;
    (0..n)
        .map(|o| {
            let at = (o as f32 + 0.5) * ratio;
            let left = ((at - support).floor() as i64).clamp(0, len as i64 - 1);
            let right = ((at + support).ceil() as i64).clamp(left + 1, len as i64);
            let at = at - 0.5;
            let mut ws: Vec<f32> = (left..right)
                .map(|i| {
                    let x = ((i as f32 - at) / sratio).abs();
                    if x < 1.0 {
                        1.0 - x
                    } else {
                        0.0
                    }
                })
                .collect();
            let sum: f32 = ws.iter().sum();
            for v in &mut ws {
                *v /= sum;
            }
            (left as usize, ws)
        })
        .collect()
}

/// What `f` gives for each color of a picture, worked out once per distinct
/// color: a scaled photo repeats most of its colors.
pub(crate) struct ByColor<T> {
    /// A bit per color, set for those in the picture.
    seen: Vec<u64>,
    /// How many are set before each word of `seen`.
    before: Vec<u32>,
    values: Vec<T>,
}

impl<T: Copy + Default + Send> ByColor<T> {
    pub(crate) fn new(rgb: &[u8], f: impl Fn([u8; 3]) -> T + Sync) -> Self {
        let mut seen = vec![0u64; (1 << 24) / 64];
        for p in rgb.as_chunks::<3>().0 {
            let c = color(p);
            seen[c / 64] |= 1 << (c % 64);
        }
        let mut colors = vec![];
        let mut before = Vec::with_capacity(seen.len());
        for (k, &word) in seen.iter().enumerate() {
            before.push(colors.len() as u32);
            let mut left = word;
            while left != 0 {
                colors.push((k * 64) as u32 + left.trailing_zeros());
                left &= left - 1;
            }
        }
        let mut values = vec![T::default(); colors.len()];
        par_rows(&mut values, 1, |k, v| {
            let [_, r, g, b] = colors[k].to_be_bytes();
            v[0] = f([r, g, b]);
        });
        ByColor { seen, before, values }
    }

    /// The value for a pixel of the picture.
    pub(crate) fn get(&self, p: &[u8]) -> T {
        let c = color(p);
        let below = self.seen[c / 64] & ((1 << (c % 64)) - 1);
        self.values[(self.before[c / 64] + below.count_ones()) as usize]
    }
}

/// A pixel's color as one number.
fn color(p: &[u8]) -> usize {
    (p[0] as usize) << 16 | (p[1] as usize) << 8 | p[2] as usize
}

/// Runs `f(y, row)` over every `row_len`-long row of `out`, in bands of
/// rows on all cores.
pub(crate) fn par_rows<T: Send>(out: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let rows = out.len() / row_len;
    let band = rows.div_ceil(threads * 4).max(1);
    let next = std::sync::Mutex::new(out.chunks_mut(band * row_len).enumerate());
    on_threads(threads, || loop {
        let Some((b, chunk)) = next.lock().unwrap().next() else { break };
        for (dy, row) in chunk.chunks_mut(row_len).enumerate() {
            f(b * band + dy, row);
        }
    });
}

/// Runs `work` on `threads` threads at once. One is the caller's own: a
/// browser has no others.
pub(crate) fn on_threads(threads: usize, work: impl Fn() + Sync) {
    std::thread::scope(|s| {
        for _ in 1..threads {
            s.spawn(&work);
        }
        work();
    });
}
