//! EXPERIMENT. The whole-chart search: a window of cell reads scored at
//! every address and turn against the chart as printed, by FFT
//! correlation over the code's whole period. Exact (every cell counts,
//! every address is tried), so a chart's payload bits, once known, help
//! the fix as much as its address bits.
//!
//! Cost per search: one 2-D FFT whose rows are mostly zero (both window
//! turns packed as real and imaginary parts) and two full ones (each
//! scoring a turn and its half turn, a convolution where the other is a
//! correlation).

use crate::codes::CodeSet;
use rustfft::num_complex::Complex32 as C;
use rustfft::{Fft, FftPlanner};
use std::sync::{Arc, Mutex};

/// The chart as printed, as the spectrum of its ±1 bits over one period
/// (n × n), in the transposed layout [`fft2`] leaves: rows 0 to n/2 (the
/// rest is their mirror, conjugated).
pub struct WholeChart {
    pub n: usize,
    spec: Vec<C>,
    fft: Arc<dyn Fft<f32>>,
}

/// Search scratch, shared by every chart: three n × n buffers.
static SCRATCH: Mutex<Option<(usize, [Vec<C>; 3])>> = Mutex::new(None);

/// The scratch, locked, allocated for n.
fn scratch(n: usize) -> std::sync::MutexGuard<'static, Option<(usize, [Vec<C>; 3])>> {
    let mut g = SCRATCH.lock().unwrap();
    if g.as_ref().is_none_or(|g| g.0 != n) {
        *g = Some((n, std::array::from_fn(|_| vec![C::default(); n * n])));
    }
    g
}

/// The best address found and the best score of every other address.
#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub score: f64,
    pub rot: usize,
    pub i0: usize,
    pub j0: usize,
    pub second: f64,
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(8)
}

/// Runs `f(first row, rows)` over bands of rows `0..rows`, in parallel.
fn par_rows(p: &mut [C], n: usize, rows: usize, f: impl Fn(usize, &mut [C]) + Sync) {
    let per = rows.div_ceil(threads()).max(1);
    let f = &f;
    std::thread::scope(|s| {
        for (k, r) in p[..rows * n].chunks_mut(per * n).enumerate() {
            s.spawn(move || f(k * per, r));
        }
    });
}

/// FFT of rows `0..live`.
fn fft_rows(p: &mut [C], n: usize, live: usize, fft: &Arc<dyn Fft<f32>>) {
    par_rows(p, n, live, |_, r| {
        let mut scratch = vec![C::default(); fft.get_inplace_scratch_len()];
        fft.process_with_scratch(r, &mut scratch);
    });
}

/// dst = srcᵀ.
fn transpose(src: &[C], dst: &mut [C], n: usize) {
    const B: usize = 16;
    par_rows(dst, n, n, |y0, r| {
        let ys = r.len() / n;
        for by in (0..ys).step_by(B) {
            for bx in (0..n).step_by(B) {
                for y in by..(by + B).min(ys) {
                    for x in bx..bx + B {
                        r[y * n + x] = src[x * n + y0 + y];
                    }
                }
            }
        }
    });
}

/// 2-D FFT of `a` (rows from `live` on zero), into `b` transposed; `a` is
/// left as scratch.
fn fft2(a: &mut [C], b: &mut [C], n: usize, live: usize, fft: &Arc<dyn Fft<f32>>) {
    fft_rows(a, n, live, fft);
    transpose(a, b, n);
    fft_rows(b, n, n, fft);
}

/// Best and runner-up of re·s and of −im·s over `v`, with the bests' indices.
fn top2(v: &[C], s: f32) -> [(f32, usize, f32); 2] {
    let per = v.len().div_ceil(threads());
    let parts: Vec<[(f32, usize, f32); 2]> = std::thread::scope(|sc| {
        let hs: Vec<_> = v
            .chunks(per)
            .enumerate()
            .map(|(k, c)| {
                sc.spawn(move || {
                    let mut t = [(f32::NEG_INFINITY, 0, f32::NEG_INFINITY); 2];
                    for (i, z) in c.iter().enumerate() {
                        for (q, x) in [z.re * s, -z.im * s].into_iter().enumerate() {
                            let e = &mut t[q];
                            if x > e.0 {
                                e.2 = e.0;
                                e.0 = x;
                                e.1 = k * per + i;
                            } else if x > e.2 {
                                e.2 = x;
                            }
                        }
                    }
                    t
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    std::array::from_fn(|q| {
        let (mut b, mut bi, mut sec) = (f32::NEG_INFINITY, 0, f32::NEG_INFINITY);
        for p in &parts {
            let (pb, pi, ps) = p[q];
            if pb > b {
                sec = sec.max(b).max(ps);
                b = pb;
                bi = pi;
            } else {
                sec = sec.max(pb);
            }
        }
        (b, bi, sec)
    })
}

impl WholeChart {
    /// The chart `codes` prints (payload included), over one period; cells
    /// whose bit is unknown (data cells, payload unknown) count as 0.
    pub fn new(codes: &CodeSet) -> Self {
        let n = codes.period_x();
        assert!(codes.period_y() == n);
        let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
        // In buffers of its own, so a search on another thread never waits
        // for a build; half the spectrum is kept (the bits are real, so
        // P(−k) = conj P(k)).
        let (mut a, mut b) = (vec![C::default(); n * n], vec![C::default(); n * n]);
        par_rows(&mut a, n, n, |j0, r| {
            for (k, row) in r.chunks_exact_mut(n).enumerate() {
                for (i, v) in row.iter_mut().enumerate() {
                    let (i, j) = (i as i64, (j0 + k) as i64);
                    let bit = if !codes.known(i, j) {
                        0.0
                    } else if codes.cell_bit(i, j) == 1 {
                        1.0
                    } else {
                        -1.0
                    };
                    *v = C::new(bit, 0.0);
                }
            }
        });
        fft2(&mut a, &mut b, n, n, &fft);
        drop(a);
        b.truncate((n / 2 + 1) * n);
        b.shrink_to_fit();
        let spec = b;
        WholeChart { n, spec, fft }
    }

    /// Scores every address of the window at turn 0 (`g0`) and turn 1
    /// (`g1`), each (cells row-major, cols, rows) with its corner at (i0, j0):
    /// Σ s[r][c]·(±1 of the bit at (i0 + c, j0 + r)); turns 2 and 3 are
    /// their half turns. Returns the best and the best of every other
    /// (turn, address).
    pub fn search(&self, g0: Option<(&[f64], usize, usize)>, g1: Option<(&[f64], usize, usize)>) -> Option<Found> {
        let n = self.n;
        let fft = &self.fft;
        let live = g0.map_or(0, |g| g.2).max(g1.map_or(0, |g| g.2));
        if live == 0 {
            return None;
        }
        let mut guard = scratch(n);
        let [a, b, c] = &mut guard.as_mut().unwrap().1;
        // a = w0 + i·w1 (every row cleared: the last search left its scratch here).
        par_rows(a, n, n, |_, r| r.fill(C::default()));
        for (g, q) in [(g0, 0), (g1, 1)] {
            let Some((s, cols, rows)) = g else { continue };
            assert!(cols <= n && rows <= n);
            for r in 0..rows {
                for col in 0..cols {
                    let v = s[r * cols + col] as f32;
                    if q == 0 {
                        a[r * n + col].re = v;
                    } else {
                        a[r * n + col].im = v;
                    }
                }
            }
        }
        fft2(a, b, n, live, fft);
        // From Z = b: W0(k) = (Z(k) + conj Z(−k))/2, W1(k) = (Z(k) − conj Z(−k))/2i.
        // With P the chart's spectrum, a ← conj(P·conj(W0) + i·P·W0) and
        // c ← conj(P·conj(W1) + i·P·W1): the forward FFT of either is n² ×
        // (correlation − i·convolution).
        {
            let (z, spec) = (&*b, &self.spec);
            let per = n.div_ceil(threads());
            std::thread::scope(|sc| {
                for (k, (ra, rc)) in a.chunks_mut(per * n).zip(c.chunks_mut(per * n)).enumerate() {
                    sc.spawn(move || {
                        for (q, (rowa, rowc)) in ra.chunks_exact_mut(n).zip(rc.chunks_exact_mut(n)).enumerate() {
                            let x = k * per + q;
                            let xn = (n - x) % n;
                            let (zr, zrn) = (&z[x * n..x * n + n], &z[xn * n..xn * n + n]);
                            let low = x <= n / 2;
                            let sr = if low { &spec[x * n..x * n + n] } else { &spec[xn * n..xn * n + n] };
                            for y in 0..n {
                                let zk = zr[y];
                                let zn = zrn[if y == 0 { 0 } else { n - y }].conj();
                                let p = if low { sr[y] } else { sr[if y == 0 { 0 } else { n - y }].conj() };
                                let w0 = (zk + zn) * 0.5;
                                let w1 = (zk - zn) * C::new(0.0, -0.5);
                                // conj(P·conj(W) + i·P·W) = conj(P)·W − i·conj(P)·conj(W).
                                let pc = p.conj();
                                rowa[y] = pc * w0 - C::new(0.0, 1.0) * pc * w0.conj();
                                rowc[y] = pc * w1 - C::new(0.0, 1.0) * pc * w1.conj();
                            }
                        }
                    });
                }
            });
        }
        let scale = 1.0 / (n * n) as f32;
        let mut best: Option<Found> = None;
        let mut put = |sc: f32, sec: f32, rot: usize, i0: usize, j0: usize| {
            let (sc, sec) = (sc as f64, sec as f64);
            match &mut best {
                None => best = Some(Found { score: sc, rot, i0, j0, second: sec }),
                Some(f) if sc > f.score => {
                    let old = f.score;
                    *f = Found { score: sc, rot, i0, j0, second: sec.max(old).max(f.second) };
                }
                Some(f) => f.second = f.second.max(sc),
            }
        };
        for (odd, g, rot) in [(false, g0, 0usize), (true, g1, 1)] {
            let Some((_, cols, rows)) = g else { continue };
            // Inverse: forward FFT of the conjugate, into b.
            if odd {
                fft2(c, b, n, n, fft);
            } else {
                fft2(a, b, n, n, fft);
            }
            // Correlation (this turn) in re; convolution (the half turn,
            // its corner cols − 1, rows − 1 back) in −im.
            let [(s, k, sec), half] = top2(b, scale);
            put(s, sec, rot, k % n, k / n);
            let (s, k, sec) = half;
            let (x, y) = (k % n, k / n);
            put(s, sec, rot + 2, (x + n + 1 - cols) % n, (y + n + 1 - rows) % n);
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::Rng;

    #[test]
    #[ignore]
    fn timing() {
        let codes = CodeSet::chart();
        let t = std::time::Instant::now();
        let w = WholeChart::new(&codes);
        eprintln!("chart {:?}, threads {}", t.elapsed(), threads());
        let s: Vec<f64> = (0..28 * 28).map(|k| (k % 7) as f64 - 3.0).collect();
        for _ in 0..4 {
            let t = std::time::Instant::now();
            w.search(Some((&s, 28, 28)), Some((&s, 28, 28)));
            eprintln!("search {:?}", t.elapsed());
        }
    }

    /// Every turn's best address and score against direct scoring, on a
    /// window cut from the chart (with noise).
    #[test]
    fn finds_every_turn() {
        let codes = CodeSet::chart();
        let w = WholeChart::new(&codes);
        let mut rng = Rng::new(9);
        let (cols, rows) = (14usize, 11usize);
        let (ti, tj) = (1500usize, 37usize);
        // Turn-0 window: cell (c, r) at address (ti + c, tj + r), ±1 of its bit.
        let bit = |c: usize, r: usize| if codes.cell_bit((ti + c) as i64, (tj + r) as i64) == 1 { 1.0 } else { -1.0 };
        let base: Vec<f64> = (0..rows * cols).map(|k| bit(k % cols, k / cols) * if rng.next_u64().is_multiple_of(10) { -1.0 } else { 1.0 }).collect();
        let direct: f64 = base.iter().enumerate().map(|(k, v)| v * bit(k % cols, k / cols)).sum();
        // Reversed in both axes: the window as seen a half turn away.
        let rev: Vec<f64> = base.iter().rev().copied().collect();
        for (g0, g1, rot) in [(Some(&base), None, 0), (Some(&rev), None, 2), (None, Some(&base), 1), (None, Some(&rev), 3)] {
            let f = w.search(g0.map(|g| (g.as_slice(), cols, rows)), g1.map(|g| (g.as_slice(), cols, rows))).unwrap();
            assert_eq!((f.rot, f.i0, f.j0), (rot, ti, tj), "{f:?}");
            assert!((f.score - direct).abs() < 1e-2, "{} {direct}", f.score);
            // A second search reuses the scratch.
            let f2 = w.search(g0.map(|g| (g.as_slice(), cols, rows)), g1.map(|g| (g.as_slice(), cols, rows))).unwrap();
            assert_eq!((f2.rot, f2.i0, f2.j0), (rot, ti, tj));
        }
    }
}
