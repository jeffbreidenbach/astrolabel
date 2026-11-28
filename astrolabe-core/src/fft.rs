//! Minimal radix-2 complex FFT (keeps the core free of dependencies so it
//! cross-compiles to Android without fuss).

#[derive(Clone, Copy, Debug, Default)]
pub struct C32 {
    pub re: f32,
    pub im: f32,
}

impl C32 {
    pub fn norm_sqr(self) -> f32 {
        self.re * self.re + self.im * self.im
    }
}

/// In-place forward FFT of a power-of-two length buffer.
pub fn fft(buf: &mut [C32]) {
    let n = buf.len();
    assert!(n.is_power_of_two());
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            buf.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f64::consts::TAU / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f64, 0.0f64);
            for k in 0..len / 2 {
                let a = buf[start + k];
                let b = buf[start + k + len / 2];
                let (tr, ti) = (b.re * cr as f32 - b.im * ci as f32, b.re * ci as f32 + b.im * cr as f32);
                buf[start + k] = C32 { re: a.re + tr, im: a.im + ti };
                buf[start + k + len / 2] = C32 { re: a.re - tr, im: a.im - ti };
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

/// 2-D FFT of an `n × n` row-major buffer.
pub fn fft2(buf: &mut [C32], n: usize) {
    for row in buf.chunks_mut(n) {
        fft(row);
    }
    let mut col = vec![C32::default(); n];
    for x in 0..n {
        for y in 0..n {
            col[y] = buf[y * n + x];
        }
        fft(&mut col);
        for y in 0..n {
            buf[y * n + x] = col[y];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn single_tone() {
        let n = 64;
        let mut b: Vec<C32> = (0..n)
            .map(|i| C32 { re: (std::f32::consts::TAU * 5.0 * i as f32 / n as f32).cos(), im: 0.0 })
            .collect();
        fft(&mut b);
        assert!((b[5].re - 32.0).abs() < 1e-3);
        assert!((b[59].re - 32.0).abs() < 1e-3);
        assert!(b[6].norm_sqr() < 1e-6);
    }
}
