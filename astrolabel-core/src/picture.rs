//! Pictures for charts: resizing.

/// A `sw × sh` image of `C` bytes a pixel, resized to `w × h`: as the `image`
/// crate's `FilterType::Triangle` does, the same to the bit, its rows spread
/// over all cores: a vertical pass to f32, then a horizontal pass rounded to
/// bytes.
pub fn resize<const C: usize>(src: &[u8], sw: usize, sh: usize, w: usize, h: usize) -> Vec<u8> {
    resize_part::<C>(src, sw, (0, 0, sw, sh), w, h)
}

/// [`resize`], the picture trimmed evenly to the new shape rather than
/// stretched.
pub fn cover<const C: usize>(src: &[u8], sw: usize, sh: usize, w: usize, h: usize) -> Vec<u8> {
    let aspect = w as f64 / h as f64;
    let pw = ((sh as f64 * aspect).round() as usize).clamp(1, sw);
    let ph = ((sw as f64 / aspect).round() as usize).clamp(1, sh);
    resize_part::<C>(src, sw, ((sw - pw) / 2, (sh - ph) / 2, pw, ph), w, h)
}

/// The part (left, top, width, height) of an image with rows of `row` pixels,
/// resized to `w × h`.
fn resize_part<const C: usize>(src: &[u8], row: usize, (x0, y0, sw, sh): (usize, usize, usize, usize), w: usize, h: usize) -> Vec<u8> {
    let line = |y: usize| &src[((y0 + y) * row + x0) * C..][..sw * C];
    if (w, h) == (sw, sh) {
        return (0..h).flat_map(|y| line(y).iter().copied()).collect();
    }
    let tmp_rows = resize_taps(sh, h);
    let mut tmp = vec![0f32; sw * h * C];
    par_rows(&mut tmp, sw * C, |y, out| {
        let (top, ws) = &tmp_rows[y];
        for (i, &wt) in ws.iter().enumerate() {
            for (t, &v) in out.iter_mut().zip(line(top + i)) {
                *t += v as f32 * wt;
            }
        }
    });
    let cols = resize_taps(sw, w);
    let mut out = vec![0u8; w * h * C];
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

/// Runs `f(y, row)` over every `row_len`-long row of `out`, in bands of
/// rows on all cores.
pub(crate) fn par_rows<T: Send>(out: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let rows = out.len() / row_len;
    let band = rows.div_ceil(threads * 4).max(1);
    let next = std::sync::Mutex::new(out.chunks_mut(band * row_len).enumerate());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let Some((b, chunk)) = next.lock().unwrap().next() else { break };
                for (dy, row) in chunk.chunks_mut(row_len).enumerate() {
                    f(b * band + dy, row);
                }
            });
        }
    });
}
