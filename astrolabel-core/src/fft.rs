//! Minimal power-of-two FFT (keeps the core free of dependencies so it
//! cross-compiles to Android without fuss): radix-4 passes with a radix-2
//! pass first when the length is an odd power of two, twiddles and the
//! bit-reversal permutation from tables, and a 2-D transform of real images
//! that does half the work of a complex one.

#[derive(Clone, Copy, Debug, Default)]
pub struct C32 {
    pub re: f32,
    pub im: f32,
}

impl C32 {
    pub fn norm_sqr(self) -> f32 {
        self.re * self.re + self.im * self.im
    }
    #[inline(always)]
    fn add(self, o: C32) -> C32 {
        C32 { re: self.re + o.re, im: self.im + o.im }
    }
    #[inline(always)]
    fn sub(self, o: C32) -> C32 {
        C32 { re: self.re - o.re, im: self.im - o.im }
    }
    #[inline(always)]
    fn mul(self, o: C32) -> C32 {
        C32 { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
    /// Multiplied by −i.
    #[inline(always)]
    fn mul_neg_i(self) -> C32 {
        C32 { re: self.im, im: -self.re }
    }
    #[inline(always)]
    fn conj(self) -> C32 {
        C32 { re: self.re, im: -self.im }
    }
}

/// Tables for one transform length, computed once per transform.
struct Plan {
    n: usize,
    /// e^{−2πik/n}, k < n, computed in f64 for accuracy.
    tw: Vec<C32>,
    /// Bit-reversal pairs (i, j), i < j.
    swaps: Vec<(u32, u32)>,
}

impl Plan {
    fn new(n: usize) -> Plan {
        assert!(n.is_power_of_two());
        let tw = (0..n)
            .map(|k| {
                let a = -std::f64::consts::TAU * k as f64 / n as f64;
                C32 { re: a.cos() as f32, im: a.sin() as f32 }
            })
            .collect();
        let bits = n.trailing_zeros();
        let swaps = (0..n)
            .filter_map(|i| {
                let j = if bits == 0 { 0 } else { i.reverse_bits() >> (usize::BITS - bits) };
                (j > i).then_some((i as u32, j as u32))
            })
            .collect();
        Plan { n, tw, swaps }
    }

    fn run(&self, buf: &mut [C32]) {
        let n = self.n;
        assert_eq!(buf.len(), n);
        for &(i, j) in &self.swaps {
            buf.swap(i as usize, j as usize);
        }
        // h: size of the sub-transforms already done.
        let mut h = 1;
        if n.trailing_zeros() % 2 == 1 {
            for [a, b] in buf.as_chunks_mut::<2>().0 {
                (*a, *b) = (a.add(*b), a.sub(*b));
            }
            h = 2;
        }
        // Radix-4 passes. After bit reversal the four quarters of a block of
        // 4h hold the sub-transforms of the samples ≡ 0, 2, 1, 3 (mod 4).
        while h < n {
            let step = n / (4 * h);
            for block in buf.chunks_exact_mut(4 * h) {
                let (q0, rest) = block.split_at_mut(h);
                let (q1, rest) = rest.split_at_mut(h);
                let (q2, q3) = rest.split_at_mut(h);
                for k in 0..h {
                    let w1 = self.tw[k * step];
                    let w2 = self.tw[2 * k * step];
                    let w3 = self.tw[3 * k * step];
                    let p0 = q0[k];
                    let p2 = q1[k].mul(w2);
                    let p1 = q2[k].mul(w1);
                    let p3 = q3[k].mul(w3);
                    let (s02, d02) = (p0.add(p2), p0.sub(p2));
                    let (s13, d13) = (p1.add(p3), p1.sub(p3).mul_neg_i());
                    q0[k] = s02.add(s13);
                    q1[k] = d02.add(d13);
                    q2[k] = s02.sub(s13);
                    q3[k] = d02.sub(d13);
                }
            }
            h *= 4;
        }
    }
}

/// In-place forward FFT of a power-of-two length buffer.
pub fn fft(buf: &mut [C32]) {
    Plan::new(buf.len()).run(buf);
}

/// 2-D FFT of an `n × n` row-major buffer.
pub fn fft2(buf: &mut [C32], n: usize) {
    let plan = Plan::new(n);
    for row in buf.chunks_mut(n) {
        plan.run(row);
    }
    let mut col = vec![C32::default(); n];
    for x in 0..n {
        for y in 0..n {
            col[y] = buf[y * n + x];
        }
        plan.run(&mut col);
        for y in 0..n {
            buf[y * n + x] = col[y];
        }
    }
}

/// 2-D FFT of a real `n × n` row-major image, n a power of two ≥ 2: the
/// full spectrum, as [`fft2`] would give for the image as complex numbers.
///
/// Rows go two at a time, as the real and imaginary parts of one complex
/// row, and are separated by symmetry afterwards. A real image's spectrum is
/// conjugate-symmetric, `X[−ky][−kx] = conj X[ky][kx]`, so only the columns
/// kx ≤ n/2 are transformed; the rest are filled in by that symmetry.
pub fn fft2_real(img: &[f32], n: usize) -> Vec<C32> {
    assert!(n >= 2 && n.is_power_of_two());
    assert_eq!(img.len(), n * n);
    let plan = Plan::new(n);
    let half = n / 2 + 1;
    // Row transforms, kx ≤ n/2 only, stored column-major for the next pass.
    let mut cols = vec![C32::default(); half * n];
    let mut z = vec![C32::default(); n];
    for y in (0..n).step_by(2) {
        let (a, b) = (&img[y * n..(y + 1) * n], &img[(y + 1) * n..(y + 2) * n]);
        for x in 0..n {
            z[x] = C32 { re: a[x], im: b[x] };
        }
        plan.run(&mut z);
        for k in 0..half {
            let (zk, zm) = (z[k], z[(n - k) % n].conj());
            // A = (Z[k] + conj Z[−k]) / 2, B = (Z[k] − conj Z[−k]) / 2i.
            let s = zk.add(zm);
            let d = zk.sub(zm);
            cols[k * n + y] = C32 { re: 0.5 * s.re, im: 0.5 * s.im };
            cols[k * n + y + 1] = C32 { re: 0.5 * d.im, im: -0.5 * d.re };
        }
    }
    let mut out = vec![C32::default(); n * n];
    for k in 0..half {
        let col = &mut cols[k * n..(k + 1) * n];
        plan.run(col);
        for ky in 0..n {
            out[ky * n + k] = col[ky];
            if k != 0 && k != n / 2 {
                out[((n - ky) % n) * n + (n - k)] = col[ky].conj();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dft(x: &[C32]) -> Vec<C32> {
        let n = x.len();
        (0..n)
            .map(|k| {
                let (mut re, mut im) = (0f64, 0f64);
                for (j, v) in x.iter().enumerate() {
                    let a = -std::f64::consts::TAU * ((k * j) % n) as f64 / n as f64;
                    re += v.re as f64 * a.cos() - v.im as f64 * a.sin();
                    im += v.re as f64 * a.sin() + v.im as f64 * a.cos();
                }
                C32 { re: re as f32, im: im as f32 }
            })
            .collect()
    }

    fn noise(len: usize, seed: u64) -> Vec<f32> {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..len)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                (s >> 40) as f32 / (1u64 << 24) as f32 - 0.5
            })
            .collect()
    }

    #[test]
    fn single_tone() {
        let n = 64;
        let mut b: Vec<C32> = (0..n).map(|i| C32 { re: (std::f32::consts::TAU * 5.0 * i as f32 / n as f32).cos(), im: 0.0 }).collect();
        fft(&mut b);
        assert!((b[5].re - 32.0).abs() < 1e-3);
        assert!((b[59].re - 32.0).abs() < 1e-3);
        assert!(b[6].norm_sqr() < 1e-6);
    }

    #[test]
    fn matches_direct_dft_at_every_length() {
        for bits in 0..=9 {
            let n = 1 << bits;
            let r = noise(2 * n, bits as u64 + 1);
            let x: Vec<C32> = (0..n).map(|i| C32 { re: r[2 * i], im: r[2 * i + 1] }).collect();
            let mut y = x.clone();
            fft(&mut y);
            let want = dft(&x);
            for (a, b) in y.iter().zip(&want) {
                assert!(a.sub(*b).norm_sqr().sqrt() < 1e-4 * (n as f32).sqrt().max(1.0), "n = {n}");
            }
        }
    }

    #[test]
    fn real_2d_matches_complex_2d() {
        for n in [2, 4, 8, 32, 64] {
            let img = noise(n * n, n as u64);
            let mut c: Vec<C32> = img.iter().map(|&re| C32 { re, im: 0.0 }).collect();
            fft2(&mut c, n);
            let r = fft2_real(&img, n);
            let tol = 1e-4 * n as f32;
            for (i, (a, b)) in r.iter().zip(&c).enumerate() {
                assert!(a.sub(*b).norm_sqr().sqrt() < tol, "n = {n}, bin {i}: {a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn two_d_matches_separable_direct_dft() {
        let n = 16;
        let img = noise(n * n, 7);
        let rows: Vec<Vec<C32>> = img.chunks(n).map(|r| dft(&r.iter().map(|&re| C32 { re, im: 0.0 }).collect::<Vec<_>>())).collect();
        let r = fft2_real(&img, n);
        for kx in 0..n {
            let col = dft(&(0..n).map(|y| rows[y][kx]).collect::<Vec<_>>());
            for ky in 0..n {
                assert!(r[ky * n + kx].sub(col[ky]).norm_sqr().sqrt() < 1e-3);
            }
        }
    }
}
