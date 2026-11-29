//! Position sequences.
//!
//! The chart uses four cyclic binary sequences:
//!
//! * `hx`, `hy` drive the h-bit (horizontal dot shift): `h(i,j) = hx[i] ^ hy[j]`
//! * `vx`, `vy` drive the v-bit (vertical dot shift):   `v(i,j) = vx[i] ^ vy[j]`
//!
//! `len(hx)` and `len(vx)` are coprime, so the column index `i` is known modulo
//! their product (Chinese remainder theorem); likewise for rows with `hy`/`vy`.
//!
//! Every sequence satisfies, for its cyclic windows of `k` bits:
//! all windows *and their complements* are pairwise at Hamming distance >= `d`.
//! The complement rule is needed because the decoder recovers each factor only
//! up to a shared sign flip.

use std::fmt::Write as _;

/// Small deterministic PRNG (xorshift64*), so code search is reproducible
/// without pulling in a dependency.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn bit(&mut self) -> u8 {
        (self.next_u64() >> 63) as u8
    }
    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Standard normal (Box–Muller).
    pub fn gauss(&mut self) -> f64 {
        let u = self.f64().max(1e-300);
        let v = self.f64();
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }
}

/// Randomised depth-first search for a cyclic sequence of length `len`.
/// Returns `None` if `max_steps` is exhausted.
pub fn search_sequence(len: usize, k: usize, d: usize, seed: u64, max_steps: u64) -> Option<Vec<u8>> {
    assert!((2..=k).contains(&d) && k <= 24 && len > k);
    let mut rng = Rng::new(seed);
    let mask: u32 = (1u32 << k) - 1;

    // All error patterns of weight <= d-1.
    let mut flips: Vec<u32> = vec![0];
    for _ in 0..d - 1 {
        let mut next = flips.clone();
        for &f in &flips {
            for b in 0..k {
                next.push(f ^ (1 << b));
            }
        }
        next.sort_unstable();
        next.dedup();
        flips = next;
    }
    let mut blocked = vec![0u16; 1 << k];
    let place = |blocked: &mut Vec<u16>, w: u32, add: bool| {
        for &f in &flips {
            for t in [w ^ f, (w ^ mask) ^ f] {
                let c = &mut blocked[t as usize];
                if add {
                    *c += 1
                } else {
                    *c -= 1
                }
            }
        }
    };

    let mut seq: Vec<u8> = (0..k).map(|_| rng.bit()).collect();
    let mut w = seq.iter().fold(0u32, |a, &b| (a << 1) | b as u32);
    let mut words = vec![w];
    place(&mut blocked, w, true);
    let mut stack: Vec<Vec<u8>> = Vec::new(); // untried alternatives per appended bit

    // Backtracking is only allowed a little way below the longest prefix seen;
    // deep backtracking is exponential, and a fresh seed is much cheaper.
    let backtrack_limit = k + 6;
    let mut max_len = seq.len();
    let mut steps = 0u64;
    while steps < max_steps {
        steps += 1;
        max_len = max_len.max(seq.len());
        if seq.len() + backtrack_limit < max_len {
            return None;
        }
        let mut advanced = false;
        if seq.len() == len {
            // Close the cycle: the k-1 wrap-around windows must also be valid.
            let mut wraps = Vec::new();
            let mut good = true;
            for s in len - k + 1..len {
                let v = (0..k).fold(0u32, |a, t| (a << 1) | seq[(s + t) % len] as u32);
                if blocked[v as usize] != 0 {
                    good = false;
                    break;
                }
                place(&mut blocked, v, true);
                wraps.push(v);
            }
            if good {
                return Some(seq);
            }
            for v in wraps {
                place(&mut blocked, v, false);
            }
        } else {
            let first = rng.bit();
            let mut cand: Vec<u8> =
                [first, 1 - first].into_iter().filter(|&b| blocked[(((words[words.len() - 1] << 1) | b as u32) & mask) as usize] == 0).collect();
            if cand.len() == 2 {
                // Lookahead: prefer the bit that leaves more open paths.
                let last = words[words.len() - 1];
                let mut score = [0u32; 2];
                for (slot, &b) in cand.iter().enumerate() {
                    let v = ((last << 1) | b as u32) & mask;
                    place(&mut blocked, v, true);
                    score[slot] = count_paths(&blocked, v, mask, 5);
                    place(&mut blocked, v, false);
                }
                if score[1] > score[0] {
                    cand.swap(0, 1);
                }
            }
            if !cand.is_empty() {
                let b = cand.remove(0);
                stack.push(cand);
                w = ((words[words.len() - 1] << 1) | b as u32) & mask;
                seq.push(b);
                words.push(w);
                place(&mut blocked, w, true);
                advanced = true;
            }
        }
        if advanced {
            continue;
        }
        // Backtrack.
        loop {
            let alts = stack.last_mut()?;
            let old = words.pop().unwrap();
            seq.pop();
            place(&mut blocked, old, false);
            if let Some(b) = alts.pop() {
                let v = ((words[words.len() - 1] << 1) | b as u32) & mask;
                if blocked[v as usize] == 0 {
                    seq.push(b);
                    words.push(v);
                    place(&mut blocked, v, true);
                    break;
                }
            }
            stack.pop();
        }
    }
    None
}

/// Checks the window rules for a cyclic sequence; returns the minimum distance
/// found among windows and window complements.
pub fn min_window_distance(seq: &[u8], k: usize) -> usize {
    let n = seq.len();
    let mask: u32 = (1u32 << k) - 1;
    let mut words = Vec::with_capacity(2 * n);
    for s in 0..n {
        let w = (0..k).fold(0u32, |a, t| (a << 1) | seq[(s + t) % n] as u32);
        words.push(w);
    }
    let comps: Vec<u32> = words.iter().map(|w| w ^ mask).collect();
    let mut best = k;
    for i in 0..n {
        for j in 0..n {
            if i != j {
                best = best.min((words[i] ^ words[j]).count_ones() as usize);
            }
            best = best.min((words[i] ^ comps[j]).count_ones() as usize);
        }
    }
    best
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodeSet {
    /// Minimum decodable window, in cells, along each axis.
    pub k: usize,
    /// Guaranteed minimum Hamming distance between k-bit windows.
    pub d: usize,
    pub hx: Vec<u8>,
    pub hy: Vec<u8>,
    pub vx: Vec<u8>,
    pub vy: Vec<u8>,
    /// Side of the whitening masks (cells).
    pub m: usize,
    /// m×m whitening masks for the h and v bits, row-major, indexed by
    /// absolute (i mod m, j mod m). They break the row/column coherence of
    /// the separable code (which would otherwise print as a visible plaid)
    /// and give the decoder a consistency check: the decoded address mod m
    /// must equal the mask phase it found.
    pub mh: Vec<u8>,
    pub mv: Vec<u8>,
}

/// Mask side for new code sets. 32 hides the mask's own repeat better than 8
/// (judged on screen renders of the colour test card).
pub const DEFAULT_MASK: usize = 32;

/// Looks for an n×n mask such that no cyclic shift of it differs from it by
/// a separable (rank-1) pattern — otherwise the decoder couldn't tell mask
/// phases apart. Returns the mask with the best worst-case shift.
pub fn search_mask(seed: u64, n: usize) -> Vec<u8> {
    let mut rng = Rng::new(seed);
    let mut best = (vec![0u8; n * n], f64::INFINITY);
    let tries = if n <= 8 { 400 } else { 12 };
    for _ in 0..tries {
        let mut m = vec![0u8; n * n];
        // Balanced: half ones.
        let mut idx: Vec<usize> = (0..n * n).collect();
        for k in (1..n * n).rev() {
            let r = (rng.next_u64() % (k as u64 + 1)) as usize;
            idx.swap(k, r);
        }
        for &k in &idx[..n * n / 2] {
            m[k] = 1;
        }
        let worst = mask_worst_rank1(&m, n);
        if worst < best.1 {
            best = (m, worst);
        }
    }
    best.0
}

/// Largest rank-1 energy fraction of `M(shifted) XOR M` over all non-zero
/// cyclic shifts (1.0 means some shift is indistinguishable from phase 0).
pub fn mask_worst_rank1(m: &[u8], n: usize) -> f64 {
    assert_eq!(m.len(), n * n);
    let mut worst: f64 = 0.0;
    for a in 0..n {
        for b in 0..n {
            if a == 0 && b == 0 {
                continue;
            }
            let d: Vec<f64> = (0..n * n)
                .map(|k| {
                    let (i, j) = (k % n, k / n);
                    let x = m[j * n + i] ^ m[((j + b) % n) * n + (i + a) % n];
                    1.0 - 2.0 * x as f64
                })
                .collect();
            worst = worst.max(rank1_fraction(&d, n, n, if n <= 8 { 30 } else { 12 }));
        }
    }
    worst
}

/// σ₁² / ‖A‖²_F of a rows×cols matrix (power iteration).
pub fn rank1_fraction(a: &[f64], cols: usize, rows: usize, iters: usize) -> f64 {
    let fro: f64 = a.iter().map(|v| v * v).sum();
    if fro <= 0.0 {
        return 0.0;
    }
    let mut v = vec![1.0f64; cols];
    // Deterministic, non-degenerate start.
    for (k, x) in v.iter_mut().enumerate() {
        *x += 0.1 * ((k * 7919) % 13) as f64;
    }
    let mut u = vec![0.0f64; rows];
    let mut sigma2 = 0.0;
    for _ in 0..iters {
        for (r, ur) in u.iter_mut().enumerate() {
            *ur = a[r * cols..(r + 1) * cols].iter().zip(&v).map(|(x, y)| x * y).sum();
        }
        let nu = u.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-300);
        u.iter_mut().for_each(|x| *x /= nu);
        v.iter_mut().for_each(|x| *x = 0.0);
        for (r, &ur) in u.iter().enumerate() {
            for (vc, x) in v.iter_mut().zip(&a[r * cols..(r + 1) * cols]) {
                *vc += x * ur;
            }
        }
        sigma2 = v.iter().map(|x| x * x).sum::<f64>();
        let nv = sigma2.sqrt().max(1e-300);
        v.iter_mut().for_each(|x| *x /= nv);
    }
    sigma2 / fro
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

impl CodeSet {
    /// Number of distinct columns before the x address repeats.
    pub fn period_x(&self) -> usize {
        self.hx.len() * self.vx.len()
    }
    pub fn period_y(&self) -> usize {
        self.hy.len() * self.vy.len()
    }

    /// The 2-bit symbol of cell (i, j): (h, v), each 0 or 1.
    #[inline]
    pub fn cell_bits(&self, i: i64, j: i64) -> (u8, u8) {
        let ix = |s: &Vec<u8>, t: i64| s[t.rem_euclid(s.len() as i64) as usize];
        let mk = self.mask_index(i, j);
        (ix(&self.hx, i) ^ ix(&self.hy, j) ^ self.mh[mk], ix(&self.vx, i) ^ ix(&self.vy, j) ^ self.mv[mk])
    }

    /// Mask index of cell (i, j): absolute address modulo 8 on each axis.
    #[inline]
    pub fn mask_index(&self, i: i64, j: i64) -> usize {
        let a = (i.rem_euclid(self.period_x() as i64) % self.m as i64) as usize;
        let b = (j.rem_euclid(self.period_y() as i64) % self.m as i64) as usize;
        b * self.m + a
    }

    /// Search for a full code set. `lx`/`ly` are (h-length, v-length) pairs
    /// that must be coprime.
    pub fn search(k: usize, d: usize, lx: (usize, usize), ly: (usize, usize), seed: u64) -> Option<Self> {
        assert_eq!(gcd(lx.0, lx.1), 1, "x lengths must be coprime");
        assert_eq!(gcd(ly.0, ly.1), 1, "y lengths must be coprime");
        let mut s = seed;
        let mut found: Vec<Vec<u8>> = Vec::new();
        for len in [lx.0, ly.0, lx.1, ly.1] {
            let mut got = None;
            for _ in 0..20_000 {
                s += 1;
                if let Some(q) = search_sequence(len, k, d, s, 200_000) {
                    if !found.contains(&q) {
                        got = Some(q);
                        break;
                    }
                }
            }
            found.push(got?);
        }
        let mut it = found.into_iter();
        Some(CodeSet {
            k,
            d,
            hx: it.next()?,
            hy: it.next()?,
            vx: it.next()?,
            vy: it.next()?,
            m: DEFAULT_MASK,
            mh: search_mask(seed ^ 0x6d68, DEFAULT_MASK),
            mv: search_mask(seed ^ 0x6d76, DEFAULT_MASK),
        })
    }

    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let bits = |v: &Vec<u8>| v.iter().map(|b| char::from(b'0' + b)).collect::<String>();
        writeln!(s, "# astrolabe code set v1").unwrap();
        writeln!(s, "k {}", self.k).unwrap();
        writeln!(s, "d {}", self.d).unwrap();
        for (n, v) in [("hx", &self.hx), ("hy", &self.hy), ("vx", &self.vx), ("vy", &self.vy)] {
            writeln!(s, "{} {}", n, bits(v)).unwrap();
        }
        writeln!(s, "m {}", self.m).unwrap();
        writeln!(s, "mh {}", bits(&self.mh.to_vec())).unwrap();
        writeln!(s, "mv {}", bits(&self.mv.to_vec())).unwrap();
        s
    }

    pub fn from_text(t: &str) -> Result<Self, String> {
        let mut k = None;
        let mut d = None;
        let mut m: Option<usize> = None;
        let mut seqs: [Option<Vec<u8>>; 6] = Default::default();
        for line in t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let (key, val) = line.split_once(' ').ok_or("bad line")?;
            let parse_bits = || -> Result<Vec<u8>, String> {
                val.trim()
                    .bytes()
                    .map(|c| match c {
                        b'0' => Ok(0),
                        b'1' => Ok(1),
                        _ => Err(format!("bad bit in {key}")),
                    })
                    .collect()
            };
            match key {
                "k" => k = Some(val.trim().parse::<usize>().map_err(|e| e.to_string())?),
                "d" => d = Some(val.trim().parse::<usize>().map_err(|e| e.to_string())?),
                "m" => m = Some(val.trim().parse::<usize>().map_err(|e| e.to_string())?),
                "hx" => seqs[0] = Some(parse_bits()?),
                "hy" => seqs[1] = Some(parse_bits()?),
                "vx" => seqs[2] = Some(parse_bits()?),
                "vy" => seqs[3] = Some(parse_bits()?),
                "mh" => seqs[4] = Some(parse_bits()?),
                "mv" => seqs[5] = Some(parse_bits()?),
                _ => return Err(format!("unknown key {key}")),
            }
        }
        let [hx, hy, vx, vy, mh, mv] = seqs;
        // Files from before the mask size was configurable have 8×8 masks.
        let side = m.unwrap_or(8);
        let mask = |v: Option<Vec<u8>>, n: &str| -> Result<Vec<u8>, String> {
            let v = v.ok_or(format!("missing {n}"))?;
            if v.len() != side * side {
                return Err(format!("{n} must have {} bits", side * side));
            }
            Ok(v)
        };
        let cs = CodeSet {
            k: k.ok_or("missing k")?,
            d: d.ok_or("missing d")?,
            hx: hx.ok_or("missing hx")?,
            hy: hy.ok_or("missing hy")?,
            vx: vx.ok_or("missing vx")?,
            vy: vy.ok_or("missing vy")?,
            m: side,
            mh: mask(mh, "mh")?,
            mv: mask(mv, "mv")?,
        };
        if gcd(cs.hx.len(), cs.vx.len()) != 1 || gcd(cs.hy.len(), cs.vy.len()) != 1 {
            return Err("sequence lengths are not coprime".into());
        }
        Ok(cs)
    }

    /// The code set compiled into the library.
    pub fn builtin() -> Self {
        Self::from_text(include_str!("default_codes.txt")).expect("built-in code set is valid")
    }
}

/// Number of unblocked continuation paths of length `depth` from word `w`.
fn count_paths(blocked: &[u16], w: u32, mask: u32, depth: u32) -> u32 {
    if depth == 0 {
        return 1;
    }
    let mut n = 0;
    for b in 0..2u32 {
        let v = ((w << 1) | b) & mask;
        if blocked[v as usize] == 0 {
            n += count_paths(blocked, v, mask, depth - 1);
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_search_meets_rules() {
        let s = (0..500).find_map(|seed| search_sequence(60, 10, 2, seed, 100_000)).expect("found");
        assert_eq!(s.len(), 60);
        assert!(min_window_distance(&s, 10) >= 2);
    }

    #[test]
    fn builtin_codes_valid() {
        let c = CodeSet::builtin();
        for s in [&c.hx, &c.hy, &c.vx, &c.vy] {
            assert!(min_window_distance(s, c.k) >= c.d);
        }
        for m in [&c.mh, &c.mv] {
            assert!(mask_worst_rank1(m, c.m) < 0.5, "mask phases must be distinguishable");
        }
        assert_eq!(CodeSet::from_text(&c.to_text()).unwrap(), c);
    }
}
