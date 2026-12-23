//! Position sequences.
//!
//! The chart uses two cyclic binary sequences, `hx` and `hy`, which drive
//! each cell's one bit, the h-bit (which way its hatch lines run):
//! `h(i,j) = hx[i] ^ hy[j] ^ mask`.
//!
//! Both sequences satisfy, for its cyclic windows of `k` bits:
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

/// Randomized depth-first search for a cyclic sequence of length `len`.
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
    /// Guaranteed minimum Hamming distance between windows (k symbols).
    pub d: usize,
    /// Interleave: each sequence position is a symbol of `il` bits. Column i
    /// uses bit (j mod il) of its symbol in row j, and row j uses bit
    /// (i mod il) of its symbol in column i, so an il-bit symbol is read by
    /// every il-th row (column). il = 1 is the plain column × row code.
    /// Stored symbol-major: bit r of symbol t is `hx[t·il + r]`.
    pub il: usize,
    pub hx: Vec<u8>,
    pub hy: Vec<u8>,
    /// Side of the whitening mask (cells).
    pub m: usize,
    /// m×m whitening mask for the h-bit, row-major, indexed by
    /// absolute (i mod m, j mod m). They break the row/column coherence of
    /// the separable code (which would otherwise print as a visible plaid)
    /// and give the decoder a consistency check: the decoded address mod m
    /// must equal the mask phase it found.
    pub mh: Vec<u8>,
    /// A data payload printed into the chart's data cells (see
    /// [`crate::payload`]), or none. Decoders leave it empty until they have
    /// read it: they read the position code, and the payload from the data
    /// cells against it.
    pub payload: Option<std::sync::Arc<crate::payload::Payload>>,
    /// The chart's data cells carry a payload: without it known, only the
    /// address cells ([`crate::payload::is_address`]) can be read against
    /// the code.
    pub split: bool,
}

/// Mask side for new code sets. 32 hides the mask's own repeat better than 8
/// (judged on screen renders of the color test card).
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

/// Largest rank-1 energy fraction of `a XOR b(shifted)` over every cyclic
/// shift, zero included: how close mask `b` comes, at any phase, to passing
/// for `a` (1.0: indistinguishable). Rank-1 patterns don't count as a
/// difference, since the sequences absorb them.
pub fn masks_worst_rank1(a: &[u8], b: &[u8], n: usize) -> f64 {
    assert!(a.len() == n * n && b.len() == n * n);
    let mut worst: f64 = 0.0;
    for sa in 0..n {
        for sb in 0..n {
            let d: Vec<f64> = (0..n * n)
                .map(|k| {
                    let (i, j) = (k % n, k / n);
                    let x = a[j * n + i] ^ b[((j + sb) % n) * n + (i + sa) % n];
                    1.0 - 2.0 * x as f64
                })
                .collect();
            worst = worst.max(rank1_fraction(&d, n, n, 12));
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

/// Energy fraction captured by the best rank-1 fit of each of the il×il
/// interleave subgrids (rows ≡ ρr, columns ≡ ρc mod il) of a rows×cols
/// matrix; il = 1 is [`rank1_fraction`].
pub fn rank1_fraction_il(a: &[f64], cols: usize, rows: usize, il: usize, iters: usize) -> f64 {
    if il == 1 {
        return rank1_fraction(a, cols, rows, iters);
    }
    let fro: f64 = a.iter().map(|v| v * v).sum();
    if fro <= 0.0 {
        return 0.0;
    }
    let mut sub = Vec::new();
    let mut captured = 0.0;
    for pr in 0..il {
        for pc in 0..il {
            let (sc, sr) = ((cols + il - 1 - pc) / il, (rows + il - 1 - pr) / il);
            sub.clear();
            for r in 0..sr {
                for c in 0..sc {
                    sub.push(a[(pr + r * il) * cols + pc + c * il]);
                }
            }
            let e: f64 = sub.iter().map(|v| v * v).sum();
            // (A block of zeros, as cells left out leave, captures nothing.)
            if e > 0.0 {
                captured += e * rank1_fraction(&sub, sc, sr, iters);
            }
        }
    }
    captured / fro
}

/// Largest supported interleave factor.
pub const MAX_IL: usize = 4;

impl CodeSet {
    /// Length of a sequence in symbols.
    #[inline]
    pub fn len_of(&self, s: &[u8]) -> usize {
        s.len() / self.il
    }

    /// Number of distinct columns before the x address repeats.
    pub fn period_x(&self) -> usize {
        self.len_of(&self.hx)
    }
    pub fn period_y(&self) -> usize {
        self.len_of(&self.hy)
    }

    /// Bit `r` of symbol `t` of sequence `s` (t taken cyclically).
    #[inline]
    pub fn bit(&self, s: &[u8], t: i64, r: usize) -> u8 {
        s[t.rem_euclid(self.len_of(s) as i64) as usize * self.il + r]
    }

    /// The h-bit of cell (i, j), 0 or 1: which way its hatch lines run, as
    /// printed: the position bit, flipped where the payload (if any) says.
    #[inline]
    pub fn cell_bit(&self, i: i64, j: i64) -> u8 {
        let b = self.position_bit(i, j);
        match &self.payload {
            Some(p) => b ^ p.flip(i.rem_euclid(self.period_x() as i64), j.rem_euclid(self.period_y() as i64)),
            None => b,
        }
    }

    /// This code set carrying `payload`. The address cells' pattern tiles
    /// the code's period, so it must be a multiple of the pattern's.
    pub fn with_payload(mut self, payload: crate::payload::Payload) -> Self {
        let p = crate::payload::SPLIT_PERIOD as usize;
        assert!(self.period_x().is_multiple_of(p) && self.period_y().is_multiple_of(p));
        self.split = true;
        self.payload = Some(std::sync::Arc::new(payload));
        self
    }

    /// This code set for a chart whose data cells carry a payload not yet
    /// known: decoders read its address cells alone.
    pub fn splitting(mut self) -> Self {
        self.split = true;
        self
    }

    /// This code set for a chart found with data cells, if `data_cells`
    /// ([`crate::decode::Fix::data_cells`]): its address cells alone, until
    /// its payload is known.
    pub fn found(&self, data_cells: bool) -> CodeSet {
        if data_cells && !self.split {
            self.clone().splitting()
        } else {
            self.clone()
        }
    }

    /// Whether cell (i, j)'s bit is known: everywhere unless the chart has
    /// data cells and its payload is not known, then on address cells.
    #[inline]
    pub fn known(&self, i: i64, j: i64) -> bool {
        !self.split || self.payload.is_some() || crate::payload::is_address(i, j)
    }

    /// Whether the code set leaves some cells unknown (see [`CodeSet::known`]).
    pub fn has_unknown(&self) -> bool {
        self.split && self.payload.is_none()
    }

    /// The h-bit of cell (i, j) from the position code alone.
    #[inline]
    pub fn position_bit(&self, i: i64, j: i64) -> u8 {
        let mk = self.mask_index(i, j);
        let ri = (i.rem_euclid(self.period_x() as i64) % self.il as i64) as usize;
        let rj = (j.rem_euclid(self.period_y() as i64) % self.il as i64) as usize;
        self.bit(&self.hx, i, rj) ^ self.bit(&self.hy, j, ri) ^ self.mh[mk]
    }

    /// Mask index of cell (i, j): absolute address modulo m on each axis.
    #[inline]
    pub fn mask_index(&self, i: i64, j: i64) -> usize {
        let a = (i.rem_euclid(self.period_x() as i64) % self.m as i64) as usize;
        let b = (j.rem_euclid(self.period_y() as i64) % self.m as i64) as usize;
        b * self.m + a
    }

    /// Search for a full code set with sequences of `lx` and `ly` bits.
    pub fn search(k: usize, d: usize, lx: usize, ly: usize, seed: u64) -> Option<Self> {
        let mut s = seed;
        let mut found: Vec<Vec<u8>> = Vec::new();
        for len in [lx, ly] {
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
            il: 1,
            hx: it.next()?,
            hy: it.next()?,
            m: DEFAULT_MASK,
            mh: search_mask(seed ^ 0x6d68, DEFAULT_MASK),
            payload: None,
            split: false,
        })
    }

    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let bits = |v: &Vec<u8>| v.iter().map(|b| char::from(b'0' + b)).collect::<String>();
        writeln!(s, "# astrolabel code set v2").unwrap();
        writeln!(s, "k {}", self.k).unwrap();
        writeln!(s, "d {}", self.d).unwrap();
        if self.il > 1 {
            writeln!(s, "il {}", self.il).unwrap();
        }
        for (n, v) in [("hx", &self.hx), ("hy", &self.hy)] {
            writeln!(s, "{} {}", n, bits(v)).unwrap();
        }
        writeln!(s, "m {}", self.m).unwrap();
        writeln!(s, "mh {}", bits(&self.mh.to_vec())).unwrap();
        s
    }

    pub fn from_text(t: &str) -> Result<Self, String> {
        let mut k = None;
        let mut d = None;
        let mut m: Option<usize> = None;
        let mut il = 1usize;
        let mut seqs: [Option<Vec<u8>>; 3] = Default::default();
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
                "il" => {
                    il = val.trim().parse::<usize>().map_err(|e| e.to_string())?;
                    if !(1..=MAX_IL).contains(&il) {
                        return Err(format!("il {il} out of range 1..={MAX_IL}"));
                    }
                }
                "hx" => seqs[0] = Some(parse_bits()?),
                "hy" => seqs[1] = Some(parse_bits()?),
                "mh" => seqs[2] = Some(parse_bits()?),
                // v1 files: the unused v-bit's sequences and mask.
                "vx" | "vy" | "mv" => {}
                _ => return Err(format!("unknown key {key}")),
            }
        }
        let [hx, hy, mh] = seqs;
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
            il,
            hx: hx.ok_or("missing hx")?,
            hy: hy.ok_or("missing hy")?,
            m: side,
            mh: mask(mh, "mh")?,
            payload: None,
            split: false,
        };
        if il == 0 || !side.is_multiple_of(il) {
            return Err("il must divide the mask side".into());
        }
        if [&cs.hx, &cs.hy].iter().any(|v| v.is_empty() || v.len() % il != 0) {
            return Err("sequence lengths must be whole symbols".into());
        }
        Ok(cs)
    }
}

/// A cyclic sequence of `len` symbols of `il` bits (symbol-major) in which
/// every window of `k` symbols, and the complement of every window, differ
/// from every other window in at least `d` bits. Starts random and repairs
/// conflicts by flipping bits; None if it doesn't settle in `max_rounds`.
pub fn search_interleaved(len: usize, il: usize, k: usize, d: usize, seed: u64, max_rounds: usize) -> Option<Vec<u8>> {
    let bits = k * il;
    assert!(bits < 64 && len > k && il >= 1 && d >= 1);
    let mut rng = Rng::new(seed);
    let n = len * il;
    let mut seq: Vec<u8> = (0..n).map(|_| rng.bit()).collect();
    let mask = (1u64 << bits) - 1;
    let window = |seq: &[u8], t: usize| (0..bits).fold(0u64, |w, b| (w << 1) | seq[(t * il + b) % n] as u64);
    let mut ws: Vec<u64> = (0..len).map(|t| window(&seq, t)).collect();
    let mut count: std::collections::HashMap<u64, u32> = std::collections::HashMap::with_capacity(2 * len);
    for &w in &ws {
        *count.entry(w).or_insert(0) += 1;
    }
    // Every bit pattern within distance d - 1 of zero: XORed onto a window,
    // the windows too close to it.
    let mut ball = vec![0u64];
    for _ in 1..d {
        let mut next = ball.clone();
        for &v in &ball {
            for b in 0..bits {
                next.push(v | (1 << b));
            }
        }
        next.sort_unstable();
        next.dedup();
        ball = next;
    }
    // Window t conflicts if another window, or any window's complement, lies
    // within d - 1 bits of it (relations are symmetric, so checking every
    // changed window finds every new conflict).
    let conflicts = |ws: &[u64], count: &std::collections::HashMap<u64, u32>, t: usize| {
        let w = ws[t];
        ball.iter().any(|&e| {
            let own = count.get(&(w ^ e)).copied().unwrap_or(0) - (e == 0) as u32;
            own > 0 || count.contains_key(&((!w ^ e) & mask))
        })
    };
    let mut todo: Vec<usize> = (0..len).collect();
    let mut queued = vec![true; len];
    for _ in 0..max_rounds {
        let Some(t) = todo.pop() else { return Some(seq) };
        queued[t] = false;
        if !conflicts(&ws, &count, t) {
            continue;
        }
        // Flip a random bit of window t; the k windows covering its symbol change.
        let at = (t * il + rng.next_u64() as usize % bits) % n;
        seq[at] ^= 1;
        let sym = at / il;
        for back in 0..k {
            let u = (sym + len - back) % len;
            let c = count.get_mut(&ws[u]).unwrap();
            *c -= 1;
            if *c == 0 {
                count.remove(&ws[u]);
            }
            ws[u] = window(&seq, u);
            *count.entry(ws[u]).or_insert(0) += 1;
            if !queued[u] {
                queued[u] = true;
                todo.push(u);
            }
        }
        if !queued[t] {
            queued[t] = true;
            todo.push(t);
        }
    }
    None
}

/// Least distance between a window of `cells` cells (symbols of `il` bits)
/// and any other, or any other's complement, that starts a multiple of `m`
/// cells away: the windows a decoder must tell apart once it knows the mask
/// phase. With `address`, over the symbols address cells read alone
/// ([`crate::payload::is_address`]).
pub fn rival_distance(seq: &[u8], il: usize, m: usize, cells: usize, address: bool) -> usize {
    let len = seq.len() / il;
    let mut best = usize::MAX;
    for t in 0..len {
        let read: Vec<usize> = (t..t + cells).filter(|&i| !address || crate::payload::is_address(i as i64, 0)).collect();
        for shift in (m..len).step_by(m) {
            let differ: usize = read.iter().map(|&i| (0..il).filter(|r| seq[i % len * il + r] != seq[(i + shift) % len * il + r]).count()).sum();
            best = best.min(differ).min(read.len() * il - differ);
        }
    }
    best
}

impl CodeSet {
    /// An interleaved code set (see [`CodeSet::il`]) with sequences of `lx`
    /// and `ly` symbols and the mask of `masks`.
    pub fn search_interleaved(il: usize, k: usize, d: usize, lx: usize, ly: usize, seed: u64, masks: &CodeSet) -> Option<Self> {
        let mut it = [lx, ly].into_iter().enumerate().map(|(n, len)| search_interleaved(len, il, k, d, seed.wrapping_add(n as u64 * 7919), 2_000_000));
        Some(CodeSet { k, d, il, hx: it.next()??, hy: it.next()??, m: masks.m, mh: masks.mh.clone(), payload: None, split: false })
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

    /// Windows sharing a mask phase, which only the sequences tell apart,
    /// stay this far apart, read whole and by their address cells alone.
    #[test]
    fn rivals_keep_apart() {
        let c = CodeSet::chart();
        for s in [&c.hx, &c.hy] {
            for (cells, address, least) in [(10, false, 5), (12, true, 1), (16, true, 3), (20, true, 4), (28, true, 7)] {
                let d = rival_distance(s, c.il, c.m, cells, address);
                assert!(d >= least, "{cells} cells, address {address}: {d}");
            }
        }
    }

    #[test]
    fn private_mask_valid() {
        let c = CodeSet::chart();
        let p = CodeSet::private_mask();
        assert!(p.len() == c.m * c.m && p.iter().all(|&b| b <= 1));
        assert!(mask_worst_rank1(&p, c.m) < 0.5, "its own phases must be distinguishable");
        let official = CodeSet::from_text(include_str!("codes.txt")).unwrap();
        assert!(masks_worst_rank1(&official.mh, &p, c.m) < 0.5, "no phase of it may pass for the chart's mask");
    }

    #[test]
    fn builtin_codes_valid() {
        for c in [CodeSet::chart()] {
            for s in [&c.hx, &c.hy] {
                if c.il == 1 {
                    assert!(min_window_distance(s, c.k) >= c.d);
                } else {
                    assert!(symbol_window_distance(s, c.il, c.k) >= c.d);
                }
            }
            assert!(mask_worst_rank1(&c.mh, c.m) < 0.5, "mask phases must be distinguishable");
            assert_eq!(CodeSet::from_text(&c.to_text()).unwrap(), c);
        }
    }

    /// Least distance between windows of k symbols (il bits each), or between
    /// a window and any window's complement.
    fn symbol_window_distance(s: &[u8], il: usize, k: usize) -> usize {
        let len = s.len() / il;
        let ws: Vec<Vec<u8>> = (0..len).map(|t| (0..k * il).map(|b| s[(t * il + b) % s.len()]).collect()).collect();
        let mut best = usize::MAX;
        for a in 0..len {
            for b in 0..len {
                let diff = ws[a].iter().zip(&ws[b]).filter(|(x, y)| x != y).count();
                if a != b {
                    best = best.min(diff);
                }
                best = best.min(k * il - diff);
            }
        }
        best
    }
}
