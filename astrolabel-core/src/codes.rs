//! Position sequences and mask.
//!
//! The chart uses two cyclic binary sequences, `hx` and `hy`, and a mask,
//! which drive each cell's one bit, the h-bit (which way its hatch lines
//! run): `h(i,j) = hx[i] ^ hy[j] ^ mask`. All three are shift register
//! strings, read by formula: [`CodeSet::chart`] makes them from a few
//! numbers.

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

/// One period (2^`degree` − 1 bits) of the shift register string with these
/// taps: the register starts at 1, puts out its lowest bit, shifts down, and
/// takes the parity of its tapped bits in at the top.
fn shift_register(taps: u32, degree: u32) -> Vec<u8> {
    let mut st = 1u32;
    (0..(1 << degree) - 1)
        .map(|_| {
            let out = (st & 1) as u8;
            st = (st >> 1) | ((st & taps).count_ones() & 1) << (degree - 1);
            out
        })
        .collect()
}

/// Cells per side of a block: the sequences and the mask move one step along
/// their strings per block, and each place within a block has its own start.
/// The address cells' pattern ([`crate::payload::is_address`]) repeats every
/// block too, so a view's address cells read runs of the strings.
const BLOCK: usize = 4;

/// A mask made of one shift register string of period N = pw·ph, pw × ph
/// blocks of cells: bit (i, j) = string[ph·⌊i/4⌋ + pw·⌊j/4⌋ + start(i mod 4,
/// j mod 4)]. pw blocks along x, or ph along y, move N along the string: the
/// mask wraps with no break in the pattern. The product of two of its cells
/// a fixed distance apart is then the string again, shifted, and the decoder
/// finds the mask's phase by it ([`crate::decode`]'s pair screen).
#[derive(Clone, Debug, PartialEq)]
pub struct MaskString {
    /// The string, as ±1 (a 1 bit is −1), twice over.
    pub(crate) signs: Vec<f32>,
    /// Period of the string.
    pub(crate) n: usize,
    /// Steps along the string per block along x and y.
    pub(crate) steps: [usize; 2],
    /// Start of the place (i mod 4, j mod 4), at i mod 4 + 4·(j mod 4).
    pub(crate) starts: [usize; BLOCK * BLOCK],
    /// How far the string is shifted in the product of two cells 1, 2 and 3
    /// blocks apart along x and y.
    pub(crate) pair_shift: [[usize; 3]; 2],
}

impl MaskString {
    /// The mask of `blocks` (pw, ph) blocks, whose string has period pw·ph.
    /// The place r = i mod 4 + 4·(j mod 4) of a block starts at r². Squares
    /// grow unevenly, so no shift of the mask lines up more than 2 of a
    /// block's 16 places with themselves; starts a·(i mod 4) + b·(j mod 4)
    /// would let some shift line up 12, whatever a and b.
    fn new(string: &[u8], blocks: (usize, usize)) -> Self {
        let n = string.len();
        assert_eq!(n, blocks.0 * blocks.1);
        let steps = [blocks.1, blocks.0];
        let shift_of = |t: usize| (0..n).find(|&e| (0..n).all(|x| string[x] ^ string[(x + t) % n] == string[(x + e) % n])).expect("a shift register string");
        MaskString {
            signs: (0..2 * n).map(|x| 1.0 - 2.0 * string[x % n] as f32).collect(),
            n,
            steps,
            starts: std::array::from_fn(|r| r * r % n),
            pair_shift: steps.map(|s| [1, 2, 3].map(|b| shift_of(b * s))),
        }
    }

    /// The mask's bits, row-major.
    fn bits(&self) -> Vec<u8> {
        let (w, h) = (BLOCK * self.steps[1], BLOCK * self.steps[0]);
        let at = |i: usize, j: usize| (self.steps[0] * (i / BLOCK) + self.steps[1] * (j / BLOCK) + self.starts[i % BLOCK + BLOCK * (j % BLOCK)]) % self.n;
        (0..w * h).map(|x| (self.signs[at(x % w, x / w)] < 0.0) as u8).collect()
    }
}

/// The sequences' strings, of period 127: taps, and the start of each bit of
/// each symbol of a block (2·(t mod 4) + bit). The starts are those that
/// keep places with the same mask furthest apart (`rivals_keep_apart`).
const SEQUENCE_DEGREE: u32 = 7;
const SEQUENCE_X: (u32, [usize; 8]) = (39, [0, 86, 5, 122, 107, 84, 89, 118]);
const SEQUENCE_Y: (u32, [usize; 8]) = (63, [0, 28, 79, 74, 18, 12, 77, 49]);

/// The mask: 7 × 9 blocks (28 × 36 cells) of a string of period 63.
const MASK_DEGREE: u32 = 6;
const MASK_TAPS: u32 = 3;
const MASK_BLOCKS: (usize, usize) = (7, 9);
/// The private mask's string ([`CodeSet::private`]).
const PRIVATE_MASK_TAPS: u32 = 51;

/// A sequence of `len` symbols of 2 bits: bit r of symbol t is
/// string[⌊t/4⌋ + start(2·(t mod 4) + r)].
fn sequence((taps, starts): (u32, [usize; 8]), len: usize) -> Vec<u8> {
    let s = shift_register(taps, SEQUENCE_DEGREE);
    (0..2 * len).map(|x| s[(x / (2 * BLOCK) + starts[x % (2 * BLOCK)]) % s.len()]).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodeSet {
    /// Minimum decodable window, in cells, along each axis.
    pub k: usize,
    /// Interleave: each sequence position is a symbol of `il` bits. Column i
    /// uses bit (j mod il) of its symbol in row j, and row j uses bit
    /// (i mod il) of its symbol in column i, so an il-bit symbol is read by
    /// every il-th row (column). il = 1 is the plain column × row code.
    /// Stored symbol-major: bit r of symbol t is `hx[t·il + r]`.
    pub il: usize,
    pub hx: Vec<u8>,
    pub hy: Vec<u8>,
    /// The mask's width and height, cells.
    pub mask_w: usize,
    pub mask_h: usize,
    /// The mask, row-major, indexed by absolute (i mod mask_w, j mod
    /// mask_h). It breaks the row/column coherence of the separable code
    /// (which would otherwise print as a visible plaid) and gives the decoder
    /// a consistency check: the decoded address modulo the mask's sides must
    /// equal the mask phase it found.
    pub mask: Vec<u8>,
    /// The mask's formula, for the decoder's fast search of its phase; none
    /// for a mask read from a file.
    pub mask_string: Option<std::sync::Arc<MaskString>>,
    /// A data payload printed into the chart's data cells (see
    /// [`crate::payload`]), or none. Decoders leave it empty until they have
    /// read it: they read the position code, and the payload from the data
    /// cells against it.
    pub payload: Option<std::sync::Arc<crate::payload::Message>>,
    /// The chart's data cells carry a payload: without it known, only the
    /// address cells ([`crate::payload::is_address`]) can be read against
    /// the code.
    pub split: bool,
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
    /// The code set for charts: one bit per cell (h), 3556 × 4572 cells, the
    /// size at which the mask (28 × 36) and the sequences (which repeat every
    /// 4·127 = 508) all start over together: 28·127 and 36·127. The chart
    /// has no seam: its right edge continues at its left, its bottom at its
    /// top.
    ///
    /// Built with `--cfg astrolabel_private`, it is [`CodeSet::private`].
    pub fn chart() -> Self {
        if cfg!(astrolabel_private) {
            Self::private()
        } else {
            Self::with_mask_taps(MASK_TAPS)
        }
    }

    /// The code set for private symbology experiments: charts printed with
    /// its mask in place of the chart's never fix under an official decoder.
    pub fn private() -> Self {
        Self::with_mask_taps(PRIVATE_MASK_TAPS)
    }

    fn with_mask_taps(taps: u32) -> Self {
        let mask = MaskString::new(&shift_register(taps, MASK_DEGREE), MASK_BLOCKS);
        let (mask_w, mask_h) = (BLOCK * MASK_BLOCKS.0, BLOCK * MASK_BLOCKS.1);
        let period = (1 << SEQUENCE_DEGREE) - 1;
        CodeSet {
            k: 10,
            il: 2,
            hx: sequence(SEQUENCE_X, mask_w * period),
            hy: sequence(SEQUENCE_Y, mask_h * period),
            mask_w,
            mask_h,
            mask: mask.bits(),
            mask_string: Some(std::sync::Arc::new(mask)),
            payload: None,
            split: false,
        }
    }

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
    pub fn with_payload(mut self, payload: crate::payload::Message) -> Self {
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

    /// This code set for a chart found with data cells, if `has_payload`
    /// ([`crate::decode::Fix::has_payload`]): its address cells alone, until
    /// its payload is known.
    pub fn found(&self, has_payload: bool) -> CodeSet {
        if has_payload && !self.split {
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
        self.bit(&self.hx, i, rj) ^ self.bit(&self.hy, j, ri) ^ self.mask[mk]
    }

    /// Mask index of cell (i, j): absolute address modulo the mask's sides.
    #[inline]
    pub fn mask_index(&self, i: i64, j: i64) -> usize {
        let a = (i.rem_euclid(self.period_x() as i64) % self.mask_w as i64) as usize;
        let b = (j.rem_euclid(self.period_y() as i64) % self.mask_h as i64) as usize;
        b * self.mask_w + a
    }

    /// A code set from a file with its sequences (`hx`, `hy`) and an m × m
    /// mask (`mh`): charts of symbology 0.4, for the tests' photos.
    pub fn from_text(t: &str) -> Result<Self, String> {
        let mut k = None;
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
                // The least distance between windows, and v1 files' unused v-bit.
                "d" | "vx" | "vy" | "mv" => {}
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
            il,
            hx: hx.ok_or("missing hx")?,
            hy: hy.ok_or("missing hy")?,
            mask_w: side,
            mask_h: side,
            mask: mask(mh, "mh")?,
            mask_string: None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::is_address;

    /// The chart starts over exactly where the sequences and the mask do:
    /// cells past any edge continue at the opposite one, mask and all.
    #[test]
    fn chart_has_no_seam() {
        let c = CodeSet::chart();
        let (px, py) = (c.period_x(), c.period_y());
        assert_eq!((px, py), (3556, 4572));
        let period = BLOCK * ((1 << SEQUENCE_DEGREE) - 1);
        assert!(px.is_multiple_of(period) && py.is_multiple_of(period) && px.is_multiple_of(c.mask_w) && py.is_multiple_of(c.mask_h));
        // The mask's own formula, run past its sides, still gives the mask.
        let m = c.mask_string.as_ref().unwrap();
        for j in 0..3 * c.mask_h {
            for i in 0..3 * c.mask_w {
                let at = m.steps[0] * (i / BLOCK) + m.steps[1] * (j / BLOCK) + m.starts[i % BLOCK + BLOCK * (j % BLOCK)];
                assert_eq!((m.signs[at % m.n] < 0.0) as u8, c.mask[c.mask_index(i as i64, j as i64)], "({i}, {j})");
            }
        }
    }

    /// Each string takes every nonzero register state once: 2^(n − 1) ones
    /// per period, and its agreement with itself shifted is always −1.
    #[test]
    fn strings_are_shift_register_strings() {
        for (taps, degree) in [(SEQUENCE_X.0, SEQUENCE_DEGREE), (SEQUENCE_Y.0, SEQUENCE_DEGREE), (MASK_TAPS, MASK_DEGREE), (PRIVATE_MASK_TAPS, MASK_DEGREE)] {
            let s = shift_register(taps, degree);
            let n = s.len();
            assert_eq!(s.iter().filter(|&&b| b == 1).count(), n.div_ceil(2));
            for t in 1..n {
                let same = (0..n).filter(|&x| s[x] == s[(x + t) % n]).count();
                assert_eq!(2 * same + 1, n, "taps {taps}, shift {t}");
            }
        }
    }

    /// Least number of cells that differ between a view of `cells` × `cells`
    /// and any other place with the same mask (which only the sequences tell
    /// apart), over every view and every such place, counting the address
    /// cells alone if `address`.
    fn rival_distance(c: &CodeSet, cells: usize, address: bool) -> i32 {
        // Per axis, how many of the view's symbols differ from the rival's:
        // by the cell's parity along the axis and the bit read. A cell
        // differs where exactly one of its column's and row's bits does.
        let axis = |s: &[u8], side: usize| -> Vec<[i32; 5]> {
            let len = c.len_of(s) as i64;
            let mut all = std::collections::BTreeSet::new();
            for t in 0..508 {
                for shift in (0..len).step_by(side) {
                    // [differing, by 2·parity + bit; whether it moved]
                    let mut u = [0, 0, 0, 0, (shift > 0) as i32];
                    for x in (t..t + cells as i64).filter(|&x| !address || is_address(x, 0)) {
                        for r in 0..2 {
                            u[2 * x.rem_euclid(2) as usize + r] += (c.bit(s, x, r) != c.bit(s, x + shift, r)) as i32;
                        }
                    }
                    all.insert(u);
                }
            }
            all.into_iter().collect()
        };
        let (ax, ay) = (axis(&c.hx, c.mask_w), axis(&c.hy, c.mask_h));
        let n = if address { cells as i32 / 4 } else { cells as i32 / 2 };
        let mut least = i32::MAX;
        for u in &ax {
            for v in ay.iter().filter(|v| u[4] + v[4] > 0) {
                least = least.min((0..4).map(|q| (u[q], v[2 * (q % 2) + q / 2])).map(|(a, b)| a * (n - b) + b * (n - a)).sum());
            }
        }
        least
    }

    /// Places with the same mask stay this far apart: of the 64 address
    /// cells of a 16-cell view, and of the 100 cells of a 10-cell one.
    #[test]
    fn rivals_keep_apart() {
        let c = CodeSet::chart();
        assert_eq!((rival_distance(&c, 16, true), rival_distance(&c, 10, false)), (18, 30));
    }

    /// Largest rank-1 energy fraction of `a XOR b(shifted)` over the cyclic
    /// shifts, zero only for `with_zero`: how close mask `b` comes to passing
    /// for `a` (1.0: indistinguishable). Rank-1 patterns don't count as a
    /// difference, since the sequences absorb them.
    fn worst_rank1(a: &[u8], b: &[u8], w: usize, h: usize, with_zero: bool) -> f64 {
        let mut worst: f64 = 0.0;
        for s in !with_zero as usize..w * h {
            let d: Vec<f64> = (0..w * h).map(|x| 1.0 - 2.0 * (a[x] ^ b[(x / w + s / w) % h * w + (x % w + s % w) % w]) as f64).collect();
            worst = worst.max(rank1_fraction(&d, w, h, 12));
        }
        worst
    }

    /// However the mask is shifted, at most 2 of a block's 16 places read the
    /// string where they did (other than by whole blocks, which moves all 16
    /// along it together).
    #[test]
    fn mask_never_lines_up_with_itself() {
        let c = CodeSet::chart();
        let m = c.mask_string.as_ref().unwrap();
        let place = |i: usize, j: usize| (m.steps[0] * (i / BLOCK) + m.steps[1] * (j / BLOCK) + m.starts[i % BLOCK + BLOCK * (j % BLOCK)]) % m.n;
        for (a, b) in (0..c.mask.len()).map(|x| (x % c.mask_w, x / c.mask_w)).filter(|&(a, b)| a % BLOCK + b % BLOCK > 0) {
            let same = (0..BLOCK * BLOCK).filter(|r| place(r % BLOCK + a, r / BLOCK + b) == place(r % BLOCK, r / BLOCK)).count();
            assert!(same <= 2, "shifted by ({a}, {b}), {same} places line up");
        }
    }

    #[test]
    fn masks_tell_phases_apart() {
        let (c, p) = (CodeSet::with_mask_taps(MASK_TAPS), CodeSet::private());
        let (w, h) = (c.mask_w, c.mask_h);
        assert!(worst_rank1(&c.mask, &c.mask, w, h, false) < 0.5, "the chart's mask");
        assert!(worst_rank1(&p.mask, &p.mask, w, h, false) < 0.5, "the private mask");
        assert!(worst_rank1(&c.mask, &p.mask, w, h, true) < 0.5, "no phase of the private mask may pass for the chart's");
    }

    /// The bits printed for some cells: a change here makes printed charts
    /// unreadable, and needs a new [`crate::chart::SYMBOLOGY_VERSION`].
    #[cfg(not(astrolabel_private))]
    #[test]
    fn printed_bits_are_fixed() {
        let c = CodeSet::chart();
        let row = |j: i64| (0..8).map(|n| format!("{:x}", (0..4).fold(0, |v, q| v << 1 | c.cell_bit(3540 + 4 * n + q, j)))).collect::<String>();
        assert_eq!([4570, 4571, 4572, 4573].map(row), ["ffcb5b57", "4a966906", "113aab49", "7fd14f15"]);
    }
}
