//! Data payloads (experimental): a message printed into a chart as sparse
//! flips of the h-bit, read back from any part of the chart.
//!
//! Cells are grouped by address into blocks of one of the [`DENSITIES`]
//! (8 to 64 cells). In every block exactly one cell's h-bit is flipped
//! against the position code; which one is a symbol of log2(cells) bits:
//! parities of the message, each with a pseudo-random vector seeded by the
//! density and the block's address, XORed with a scrambler keyed the same
//! way. Every region of the chart carries equations about the whole
//! message, so any large enough view (one puzzle piece, say) reads it, and
//! views add up.
//!
//! Nothing travels outside the message. A decoder gets the fix, whose cells
//! say how each one agrees with the position code ([`Fix::soft`]); infers
//! the density by likelihood (or that there is no payload); turns each
//! block into soft equations; and solves for the message by
//! ordered-statistics decoding. The parity vectors are defined over an
//! unbounded bit index (the message is followed by zeros), so the message
//! length is found by search: equations are consistent for any length at
//! least the message's, and not below it.
//!
//! Message bits, in order: mode (2 bits), then by mode
//! - URL (0): scheme prefix (4 bits, see [`PREFIXES`]), length n, n
//!   symbols of 6 bits (see [`ALPHABET`]);
//! - bytes (1): length n, n bytes;
//!
//! then CRC-16 of all of the above. Lengths are Elias gamma codes of n + 1
//! (2⌊log2(n + 1)⌋ + 1 bits), so no size is out of range.

use crate::codes::CodeSet;
use crate::decode::Fix;
use std::collections::HashMap;

/// Block shapes (cells across, down), densest first: one flip per 8, 16,
/// 32 or 64 cells. Denser carries more data and costs the position code
/// more strength (a fraction 2/cells of it).
pub const DENSITIES: [(i64, i64); 4] = [(4, 2), (4, 4), (8, 4), (8, 8)];
/// Largest block side; the code's period must be a multiple of it.
pub const MAX_BLOCK_SIDE: usize = 8;
/// Equations per message bit the encoder plans for in a view.
pub const SPARE: f64 = 2.0;
/// A decoded message is accepted (besides its CRC) only if the other
/// messages the decoder weighed are, together, at most this likely.
pub const MAX_P_WRONG: f64 = 1e-6;
/// Log-likelihood (nats) by which some density must beat "no payload".
const MIN_EVIDENCE: f64 = 10.0;
/// URL scheme prefixes, by code (as NFC URI records do).
pub const PREFIXES: [&str; 5] = ["", "https://", "https://www.", "http://", "http://www."];
/// The 6-bit URL symbols; 62 shifts the next letter to upper case, 63
/// escapes a byte (two more symbols: its top 2 bits, then its low 6).
pub const ALPHABET: &str = "abcdefghijklmnopqrstuvwxyz0123456789-._~/?=&#%:@+!$,;*()'[]";
const SHIFT: u8 = 62;
const ESC: u8 = 63;
const MODE_URL: u64 = 0;
const MODE_BYTES: u64 = 1;
const CRC: usize = 16;
/// The shortest message: mode, prefix, empty length, CRC.
const MIN_BITS: usize = 2 + 4 + 1 + CRC;

fn cells_in(level: usize) -> usize {
    let (w, h) = DENSITIES[level];
    (w * h) as usize
}

fn symbol_bits(level: usize) -> usize {
    cells_in(level).trailing_zeros() as usize
}

/// A message as bits, with the density it is printed at.
#[derive(Clone, Debug, PartialEq)]
pub struct Payload {
    bits: Vec<u64>,
    k: usize,
    level: usize,
}

fn mix(a: u64, b: u64, c: u64) -> u64 {
    let mut x = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ c.wrapping_mul(0x1656_67B1_9E37_79F9) ^ 0x6173_7472_6F6C_6162;
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^ (x >> 33)
}

/// Word `w` of the parity vector for symbol bit `b` of block (bi, bj) at density `level`.
#[inline]
fn gword(level: usize, bi: i64, bj: i64, b: usize, w: usize) -> u64 {
    mix(bi as u64, bj as u64, (level as u64) << 48 | (b as u64) << 32 | (w as u64 + 1))
}

fn scramble(level: usize, bi: i64, bj: i64) -> usize {
    (mix(bi as u64, bj as u64, (level as u64) << 48 | 0xFFFF_FFFF) as usize) & (cells_in(level) - 1)
}

/// Block of cell (i, j) at density `level`, and the cell's index in it.
#[inline]
fn block_of(level: usize, i: i64, j: i64) -> (i64, i64, usize) {
    let (w, h) = DENSITIES[level];
    (i.div_euclid(w), j.div_euclid(h), (i.rem_euclid(w) + w * j.rem_euclid(h)) as usize)
}

fn get(bits: &[u64], t: usize) -> u64 {
    bits.get(t / 64).map_or(0, |w| (w >> (t % 64)) & 1)
}

fn put(bits: &mut Vec<u64>, t: &mut usize, v: u64, n: usize) {
    for b in 0..n {
        if *t / 64 >= bits.len() {
            bits.push(0);
        }
        bits[*t / 64] |= ((v >> b) & 1) << (*t % 64);
        *t += 1;
    }
}

fn read(bits: &[u64], t: &mut usize, n: usize) -> u64 {
    let v = (0..n).fold(0, |a, b| a | get(bits, *t + b) << b);
    *t += n;
    v
}

/// Writes length `n` as the Elias gamma code of n + 1: as many zeros as
/// n + 1 has bits after its leading one, then n + 1, most significant first.
fn put_len(bits: &mut Vec<u64>, t: &mut usize, n: usize) {
    let x = n as u64 + 1;
    let top = 63 - x.leading_zeros() as usize;
    put(bits, t, 0, top);
    for b in (0..=top).rev() {
        put(bits, t, (x >> b) & 1, 1);
    }
}

fn read_len(bits: &[u64], t: &mut usize) -> Option<usize> {
    let mut top = 0;
    while get(bits, *t) == 0 {
        top += 1;
        *t += 1;
        if top > 40 {
            return None;
        }
    }
    let x = (0..=top).fold(0u64, |a, _| {
        let b = get(bits, *t);
        *t += 1;
        a << 1 | b
    });
    Some(x as usize - 1)
}

/// CRC-16/CCITT of the first `n` bits.
fn crc16(bits: &[u64], n: usize) -> u64 {
    let mut c: u16 = 0xFFFF;
    for t in 0..n {
        let top = ((c >> 15) as u64 ^ get(bits, t)) & 1;
        c <<= 1;
        if top == 1 {
            c ^= 0x1021;
        }
    }
    c as u64
}

impl Payload {
    /// A URL payload, printed as sparsely as lets a `view` × `view` cell
    /// square read it ([`SPARE`] equations per bit). Fails if it does not
    /// fit the view at any density.
    pub fn url(url: &str, view: usize) -> Result<Self, String> {
        let lower = url.to_ascii_lowercase();
        let (code, rest) = PREFIXES.iter().enumerate().skip(1).filter(|(_, p)| lower.starts_with(*p)).max_by_key(|(_, p)| p.len()).map_or((0, url), |(c, p)| (c, &url[p.len()..]));
        let mut syms: Vec<u8> = Vec::new();
        for &byte in rest.as_bytes() {
            match ALPHABET.bytes().position(|a| a == byte.to_ascii_lowercase()) {
                Some(s) if byte.is_ascii_uppercase() => syms.extend([SHIFT, s as u8]),
                Some(s) => syms.push(s as u8),
                None => syms.extend([ESC, byte >> 6, byte & 63]),
            }
        }
        let mut bits = Vec::new();
        let mut t = 0;
        put(&mut bits, &mut t, MODE_URL, 2);
        put(&mut bits, &mut t, code as u64, 4);
        put_len(&mut bits, &mut t, syms.len());
        for &s in &syms {
            put(&mut bits, &mut t, s as u64, 6);
        }
        Self::finish(bits, t, view)
    }

    /// A payload of arbitrary bytes, printed as [`Payload::url`] prints.
    pub fn bytes(data: &[u8], view: usize) -> Result<Self, String> {
        let mut bits = Vec::new();
        let mut t = 0;
        put(&mut bits, &mut t, MODE_BYTES, 2);
        put_len(&mut bits, &mut t, data.len());
        for &b in data {
            put(&mut bits, &mut t, b as u64, 8);
        }
        Self::finish(bits, t, view)
    }

    /// Appends the CRC to the `t` message bits and picks the density.
    fn finish(mut bits: Vec<u64>, mut t: usize, view: usize) -> Result<Self, String> {
        let c = crc16(&bits, t);
        put(&mut bits, &mut t, c, CRC);
        let cells = (view * view) as f64;
        let level = (0..DENSITIES.len())
            .rev()
            .find(|&l| cells / cells_in(l) as f64 * symbol_bits(l) as f64 >= SPARE * t as f64)
            .ok_or(format!("{t} bits do not fit a {view} x {view} cell view: use a larger view"))?;
        Ok(Payload { bits, k: t, level })
    }

    /// Message length, bits.
    pub fn len_bits(&self) -> usize {
        self.k
    }

    /// Cells per flipped cell: 8, 16, 32 or 64.
    pub fn cells_per_flip(&self) -> usize {
        cells_in(self.level)
    }

    /// 1 if cell (i, j) (address within the code's period) is flipped.
    pub fn flip(&self, i: i64, j: i64) -> u8 {
        let (bi, bj, k) = block_of(self.level, i, j);
        (self.symbol(bi, bj) == k) as u8
    }

    fn symbol(&self, bi: i64, bj: i64) -> usize {
        let mut d = 0;
        for b in 0..symbol_bits(self.level) {
            let mut p = 0u32;
            for (w, &m) in self.bits.iter().enumerate() {
                p ^= (gword(self.level, bi, bj, b, w) & m).count_ones();
            }
            d |= ((p & 1) as usize) << b;
        }
        d ^ scramble(self.level, bi, bj)
    }
}

/// A decoded payload.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Url(String),
    Bytes(Vec<u8>),
}

#[derive(Clone, Debug)]
pub struct Decoded {
    pub content: Content,
    /// How likely the other messages the decoder weighed are, together,
    /// under its channel model.
    pub p_wrong: f64,
    /// Message length, bits.
    pub bits: usize,
    /// Density found: cells per flipped cell.
    pub cells_per_flip: usize,
}

/// Accumulates soft cell evidence over frames and decodes the payload.
#[derive(Default)]
pub struct Reader {
    /// Per cell (address within the code's period): summed log-likelihood
    /// ratio that it agrees with the position code rather than is flipped.
    acc: HashMap<(i64, i64), f64>,
    last: Option<(f64, f64)>,
    /// Frames added since the reader last started over.
    pub frames: usize,
    /// Counts the times the reader started over: evidence (and anything
    /// decoded from it) belongs to one epoch.
    pub epoch: u64,
}

impl Reader {
    /// Forgets all evidence and starts a new epoch.
    pub fn clear(&mut self) {
        let epoch = self.epoch + 1;
        *self = Reader { epoch, ..Reader::default() };
    }

    /// Cells seen so far.
    pub fn cells(&self) -> usize {
        self.acc.len()
    }

    /// Adds the cells of an accepted `fix`. A fix far from the last one
    /// (another chart, most likely) starts over. Returns the cells added.
    pub fn add(&mut self, fix: &Fix, codes: &CodeSet) -> usize {
        let (px, py) = (codes.period_x() as i64, codes.period_y() as i64);
        let (fx, fy) = (fix.x.rem_euclid(px as f64), fix.y.rem_euclid(py as f64));
        if let Some((lx, ly)) = self.last {
            let d = |a: f64, b: f64, p: f64| {
                let d = (a - b).rem_euclid(p);
                d.min(p - d)
            };
            if d(fx, lx, px as f64).hypot(d(fy, ly, py as f64)) > 150.0 {
                self.clear();
            }
        }
        self.last = Some((fx, fy));
        if fix.soft.len() < 64 {
            return 0;
        }
        // r > 0: the cell agrees with the position code.
        let rs: Vec<(i64, i64, f64)> = fix
            .soft
            .iter()
            .map(|&(i, j, v)| {
                let (i, j) = (i.rem_euclid(px), j.rem_euclid(py));
                (i, j, if codes.position_bit(i, j) == 1 { v as f64 } else { -v as f64 })
            })
            .collect();
        // Channel: r ≈ ±mu + noise, whatever share of cells is flipped.
        let n = rs.len() as f64;
        let mu = rs.iter().map(|c| c.2.abs()).sum::<f64>() / n;
        if mu <= 0.0 {
            return 0;
        }
        let var = (rs.iter().map(|c| (c.2.abs() - mu).powi(2)).sum::<f64>() / n).max(1e-4 * mu * mu);
        let lam = 2.0 * mu / var;
        for &(i, j, r) in &rs {
            *self.acc.entry((i, j)).or_insert(0.0) += lam * r;
        }
        self.frames += 1;
        rs.len()
    }

    /// Cells grouped into blocks at density `level`: per block, each
    /// cell's evidence (None if unseen).
    fn blocks(&self, level: usize) -> HashMap<(i64, i64), Vec<Option<f64>>> {
        let mut blocks: HashMap<(i64, i64), Vec<Option<f64>>> = HashMap::new();
        for (&(i, j), &a) in &self.acc {
            let (bi, bj, k) = block_of(level, i, j);
            blocks.entry((bi, bj)).or_insert_with(|| vec![None; cells_in(level)])[k] = Some(a);
        }
        blocks
    }

    /// The likeliest density, by the log-likelihood of the cells seen under
    /// "one flip per block" against "no flips"; None if no density beats
    /// no payload by [`MIN_EVIDENCE`].
    pub fn density(&self) -> Option<usize> {
        let mut best: Option<(f64, usize)> = None;
        for level in 0..DENSITIES.len() {
            let b = cells_in(level) as f64;
            let mut ll = 0.0;
            for cells in self.blocks(level).values() {
                // log (1/b) Σ_k P(cells | k flipped)/P(cells | none); an
                // unseen cell's ratio is 1.
                let unseen = cells.iter().filter(|c| c.is_none()).count() as f64;
                let terms: Vec<f64> = cells.iter().flatten().map(|a| -a).chain((unseen > 0.0).then(|| unseen.ln())).collect();
                ll += log_sum_exp(&terms) - b.ln();
            }
            if best.is_none_or(|(l, _)| ll > l) {
                best = Some((ll, level));
            }
        }
        best.filter(|&(l, _)| l > MIN_EVIDENCE).map(|(_, level)| level)
    }

    /// Soft equations at density `level`: (block, symbol bit, log-likelihood
    /// ratio of parity 0), from blocks at least half seen.
    fn equations(&self, level: usize) -> Vec<(i64, i64, usize, f64)> {
        let mut eqs = Vec::new();
        for ((bi, bj), cells) in self.blocks(level) {
            if cells.iter().filter(|c| c.is_some()).count() * 2 < cells.len() {
                continue;
            }
            // log P(flipped cell = k), up to a constant: −(agreement of k).
            let ll: Vec<f64> = cells.iter().map(|c| -c.unwrap_or(0.0)).collect();
            let mx = ll.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let p: Vec<f64> = ll.iter().map(|l| (l - mx).exp()).collect();
            let s = scramble(level, bi, bj);
            for b in 0..symbol_bits(level) {
                let (mut p0, mut p1) = (1e-300, 1e-300);
                for (k, &pk) in p.iter().enumerate() {
                    if ((k ^ s) >> b) & 1 == 0 {
                        p0 += pk
                    } else {
                        p1 += pk
                    }
                }
                eqs.push((bi, bj, b, (p0 / p1).ln()));
            }
        }
        eqs
    }

    /// Tries to decode the payload from everything seen so far.
    pub fn decode(&self) -> Option<Decoded> {
        let level = self.density()?;
        let mut eqs = self.equations(level);
        eqs.sort_by(|a, b| b.3.abs().total_cmp(&a.3.abs()));
        // Every length tried keeps a fifth of its equations spare.
        let max_k = (eqs.len() as f64 / 1.25) as usize;
        if max_k < MIN_BITS {
            return None;
        }
        let words = max_k.div_ceil(64);
        let rows: Vec<Vec<u64>> = eqs.iter().map(|&(bi, bj, b, _)| (0..words).map(|w| gword(level, bi, bj, b, w)).collect()).collect();
        let llr: Vec<f64> = eqs.iter().map(|e| e.3).collect();
        // A k-bit solve uses the most reliable equations, enough for the
        // spare share and no more: its cost follows the message's size,
        // not the evidence's.
        let solve = |k: usize, window: usize| {
            let e = eqs.len().min(2 * k + 64);
            osd(&rows[..e], &llr[..e], k, window)
        };
        // Solving for k bits: below the message's length the equations are
        // inconsistent (its last one bit is missing); at or above it they
        // are, the bits past its end solve to zero, and its header says
        // where it ends. Lengths grow by a quarter (the last one is the
        // most the equations allow), so the solves together cost about two
        // at the message's length.
        let mut k = MIN_BITS;
        loop {
            if let Some(o) = solve(k, 40).filter(|o| o.cost < 0.25 * o.free && o.p_other < MAX_P_WRONG) {
                if let Some((content, bits)) = parse(&o.m, max_k) {
                    if (bits..k).all(|t| get(&o.m, t) == 0) {
                        return Some(Decoded { content, p_wrong: o.p_other, bits, cells_per_flip: cells_in(level) });
                    }
                }
            }
            if k == max_k {
                return None;
            }
            k = (k + k / 4).min(max_k);
        }
    }
}

fn log_sum_exp(v: &[f64]) -> f64 {
    let m = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if m == f64::NEG_INFINITY {
        return m;
    }
    m + v.iter().map(|x| (x - m).exp()).sum::<f64>().ln()
}

/// The message in `m` (zeros past its end), and its length in bits, if it
/// is well formed, at most `max_bits` long, and its CRC is good.
fn parse(m: &[u64], max_bits: usize) -> Option<(Content, usize)> {
    let mut t = 0;
    let mode = read(m, &mut t, 2);
    let (content, len) = match mode {
        MODE_URL => {
            let prefix = *PREFIXES.get(read(m, &mut t, 4) as usize)?;
            let n = read_len(m, &mut t)?;
            if t + 6 * n + CRC > max_bits {
                return None;
            }
            let syms: Vec<u8> = (0..n).map(|_| read(m, &mut t, 6) as u8).collect();
            (url_text(prefix, syms)?, t)
        }
        MODE_BYTES => {
            let n = read_len(m, &mut t)?;
            if t + 8 * n + CRC > max_bits {
                return None;
            }
            (Content::Bytes((0..n).map(|_| read(m, &mut t, 8) as u8).collect()), t)
        }
        _ => return None,
    };
    if read(m, &mut t, CRC) != crc16(m, len) {
        return None;
    }
    Some((content, t))
}

/// A URL from its prefix and symbols.
fn url_text(prefix: &str, syms: Vec<u8>) -> Option<Content> {
    let mut bytes = prefix.as_bytes().to_vec();
    let mut it = syms.into_iter();
    while let Some(s) = it.next() {
        match s {
            SHIFT => bytes.push(ALPHABET.as_bytes().get(it.next()? as usize)?.to_ascii_uppercase()),
            ESC => {
                let (hi, lo) = (it.next()?, it.next()?);
                bytes.push(((hi as u32) << 6 | lo as u32) as u8);
            }
            s => bytes.push(*ALPHABET.as_bytes().get(s as usize)?),
        }
    }
    Some(Content::Url(String::from_utf8_lossy(&bytes).into_owned()))
}

/// Result of [`osd`].
struct Osd {
    /// The likeliest message found.
    m: Vec<u64>,
    /// Summed |llr| of the equations it violates.
    cost: f64,
    /// Summed |llr| of the equations outside the basis (what a random
    /// message would violate about half of).
    free: f64,
    /// Σ exp(best cost − cost) over the other candidates: their
    /// probability relative to the best.
    p_other: f64,
}

/// Ordered-statistics decoding of a `k`-bit message from soft parity
/// equations: `rows[e]` holds equation e's parity vector (at least k bits),
/// `llr[e] > 0` means parity 0 is likelier. Tries the hard decision on the
/// k most reliable independent equations, each single flip of it, and (if
/// `window` > 0) each pair among its `window` least reliable. None if the
/// equations do not span k bits.
fn osd(rows: &[Vec<u64>], llr: &[f64], k: usize, window: usize) -> Option<Osd> {
    let w = k.div_ceil(64);
    let tail = if k.is_multiple_of(64) { u64::MAX } else { (1u64 << (k % 64)) - 1 };
    let trunc = |r: &[u64]| -> Vec<u64> {
        let mut v = r[..w].to_vec();
        v[w - 1] &= tail;
        v
    };
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| llr[b].abs().total_cmp(&llr[a].abs()));
    // Fully reduced echelon rows: (row, combination of basis slots, pivot).
    let mut ech: Vec<(Vec<u64>, Vec<u64>, usize)> = Vec::with_capacity(k);
    let mut basis: Vec<usize> = Vec::with_capacity(k);
    for &e in &order {
        let mut r = trunc(&rows[e]);
        let mut combo = vec![0u64; w];
        let slot = basis.len();
        combo[slot / 64] |= 1 << (slot % 64);
        for (pr, pc, p) in &ech {
            if (r[p / 64] >> (p % 64)) & 1 == 1 {
                r.iter_mut().zip(pr).for_each(|(a, b)| *a ^= b);
                combo.iter_mut().zip(pc).for_each(|(a, b)| *a ^= b);
            }
        }
        let Some(p) = (0..k).find(|&p| (r[p / 64] >> (p % 64)) & 1 == 1) else { continue };
        for (pr, pc, _) in ech.iter_mut() {
            if (pr[p / 64] >> (p % 64)) & 1 == 1 {
                pr.iter_mut().zip(&r).for_each(|(a, b)| *a ^= b);
                pc.iter_mut().zip(&combo).for_each(|(a, b)| *a ^= b);
            }
        }
        ech.push((r, combo, p));
        basis.push(e);
        if basis.len() == k {
            break;
        }
    }
    if basis.len() < k {
        return None;
    }
    let in_basis: std::collections::HashSet<usize> = basis.iter().copied().collect();
    let free = (0..rows.len()).filter(|e| !in_basis.contains(e)).map(|e| llr[e].abs()).sum::<f64>();
    // m_p = XOR of y over the slots in combo_p: column t of the inverse.
    let mut col = vec![vec![0u64; w]; k];
    for (_, c, p) in &ech {
        for (t, ct) in col.iter_mut().enumerate() {
            if (c[t / 64] >> (t % 64)) & 1 == 1 {
                ct[p / 64] |= 1 << (p % 64);
            }
        }
    }
    let mut m0 = vec![0u64; w];
    for (t, &e) in basis.iter().enumerate() {
        if llr[e] < 0.0 {
            m0.iter_mut().zip(&col[t]).for_each(|(a, b)| *a ^= b);
        }
    }
    // Every equation's parity under m0 and under each column flip, as bit
    // sets over equations, so a candidate's cost is a few word operations.
    let n = rows.len();
    let ew = n.div_ceil(64);
    let tr: Vec<Vec<u64>> = rows.iter().map(|r| trunc(r)).collect();
    let par = |v: &[u64], r: &[u64]| (v.iter().zip(r).map(|(a, b)| (a & b).count_ones()).sum::<u32>() & 1) as u64;
    let mut wrong0 = vec![0u64; ew]; // equations m0 violates
    for (e, r) in tr.iter().enumerate() {
        if par(&m0, r) != (llr[e] < 0.0) as u64 {
            wrong0[e / 64] |= 1 << (e % 64);
        }
    }
    let flips: Vec<Vec<u64>> = col
        .iter()
        .map(|c| {
            let mut f = vec![0u64; ew];
            for (e, r) in tr.iter().enumerate() {
                if par(c, r) == 1 {
                    f[e / 64] |= 1 << (e % 64);
                }
            }
            f
        })
        .collect();
    // Weights quantized to 12 bit planes for word-parallel costs.
    let wmax = llr.iter().fold(0.0f64, |a, &l| a.max(l.abs())).max(1e-12);
    const PLANES: usize = 12;
    let q = ((1u32 << PLANES) - 1) as f64 / wmax;
    let mut planes = vec![vec![0u64; ew]; PLANES];
    for (e, &l) in llr.iter().enumerate() {
        let v = (l.abs() * q).round() as u32;
        for (b, pl) in planes.iter_mut().enumerate() {
            if (v >> b) & 1 == 1 {
                pl[e / 64] |= 1 << (e % 64);
            }
        }
    }
    let cost = |wrong: &dyn Fn(usize) -> u64| -> f64 {
        let mut c = 0u64;
        for (b, pl) in planes.iter().enumerate() {
            let s: u64 = pl.iter().enumerate().map(|(x, &p)| (wrong(x) & p).count_ones() as u64).sum();
            c += s << b;
        }
        c as f64 / q
    };
    // Candidates: (cost, flipped basis slots).
    let mut cands: Vec<(f64, [usize; 2])> = vec![(cost(&|x| wrong0[x]), [usize::MAX; 2])];
    for (t, f) in flips.iter().enumerate() {
        cands.push((cost(&|x| wrong0[x] ^ f[x]), [t, usize::MAX]));
    }
    for t in k.saturating_sub(window)..k {
        for u in t + 1..k {
            cands.push((cost(&|x| wrong0[x] ^ flips[t][x] ^ flips[u][x]), [t, u]));
        }
    }
    let (bi, &(best, set)) = cands.iter().enumerate().min_by(|a, b| a.1 .0.total_cmp(&b.1 .0))?;
    let p_other = cands.iter().enumerate().filter(|&(i, _)| i != bi).map(|(_, c)| (best - c.0).exp()).sum::<f64>();
    let mut m = m0;
    for &t in set.iter().filter(|&&t| t != usize::MAX) {
        m.iter_mut().zip(&col[t]).for_each(|(a, b)| *a ^= b);
    }
    Some(Osd { m, cost: best, free, p_other })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{decode_chart, shoot_chart, WINDOW};
    use crate::codes::Rng;
    use crate::decode::{DecodeParams, Image};
    use crate::sim::{CameraModel, PrintModel};

    #[test]
    fn url_round_trip() {
        for url in ["https://example.com/moon", "http://www.Example.org/a?b=1&c=%20", "ftp://x.y/Ünï"] {
            let p = Payload::url(url, 60).unwrap();
            assert_eq!(parse(&p.bits, p.k), Some((Content::Url(url.into()), p.k)), "{url}");
        }
    }

    #[test]
    fn bytes_round_trip() {
        for n in [0, 1, 2, 7, 100, 1000] {
            let data: Vec<u8> = (0..n).map(|i| (i * 37 % 256) as u8).collect();
            let p = Payload::bytes(&data, 400).unwrap();
            assert_eq!(parse(&p.bits, p.k), Some((Content::Bytes(data), p.k)), "{n} bytes");
            assert_eq!(parse(&p.bits, p.k - 1), None, "{n} bytes, too long");
        }
    }

    #[test]
    fn lengths_are_unbounded() {
        for n in [0, 1, 2, 3, 254, 255, 256, 65535, 1 << 30] {
            let (mut bits, mut t) = (Vec::new(), 0);
            put_len(&mut bits, &mut t, n);
            let mut r = 0;
            assert_eq!((read_len(&bits, &mut r), r), (Some(n), t));
        }
    }

    #[test]
    fn density_follows_message_and_view() {
        // 72 bits from a 28-cell view: one flip in 16; 126 bits: one in 8.
        assert_eq!(Payload::url("https://www.mit.edu", 28).unwrap().cells_per_flip(), 16);
        assert_eq!(Payload::url("https://example.com/moon", 28).unwrap().cells_per_flip(), 8);
        assert_eq!(Payload::url("https://www.mit.edu", 60).unwrap().cells_per_flip(), 64);
        assert!(Payload::url("https://example.com/a/long/path/that/does/not/fit", 16).is_err());
    }

    #[test]
    fn one_flip_per_block() {
        for view in [28, 40, 50, 60] {
            let p = Payload::url("https://www.mit.edu", view).unwrap();
            let (w, h) = DENSITIES[p.level];
            for bj in 0..10 {
                for bi in 0..10 {
                    let n: u8 = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| p.flip(bi * w + x, bj * h + y)).sum();
                    assert_eq!(n, 1);
                }
            }
        }
    }

    /// What a reader decodes from `frames` simulated frames of a chart
    /// carrying `payload` (or none), the cells it saw, and the time the
    /// decode took. The frames sweep the chart back and forth in rows, 22
    /// cells apart, as a hand might.
    fn read_frames(payload: Option<Payload>, frames: usize, seed: u64) -> (Option<Decoded>, usize, std::time::Duration) {
        let plain = CodeSet::chart();
        let codes = match payload {
            Some(p) => CodeSet::chart().with_payload(p),
            None => CodeSet::chart(),
        };
        let mut rng = Rng::new(seed);
        let c = (rng.f64() * 2048.0, rng.f64() * 2048.0);
        let cols = (frames as f64).sqrt().ceil() as usize;
        let mut r = Reader::default();
        for f in 0..frames {
            let cam = CameraModel { width: 288, height: 288, px_per_cell: 10.0, angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
            let (row, col) = (f / cols, f % cols);
            let col = if row % 2 == 0 { col } else { cols - 1 - col };
            let at = (c.0 + 22.0 * col as f64, c.1 + 22.0 * row as f64);
            let tone = |i: i64, j: i64| 0.45 + 0.25 * ((i as f32 * 0.11).sin() * (j as f32 * 0.07).cos());
            let s = shoot_chart(&codes, &tone, at, &PrintModel::default(), &cam, &mut rng);
            let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
            if let Ok(fix) = decode_chart(&img, &plain, &DecodeParams::default()) {
                r.add(&fix, &plain);
            }
        }
        let t = std::time::Instant::now();
        (r.decode(), r.cells(), t.elapsed())
    }

    /// A URL read back from single simulated frames of a chart printed for
    /// the decoder's window.
    #[test]
    fn reads_url_from_one_frame() {
        let url = "https://example.com/moon";
        let n = 8;
        let mut ok = 0;
        for seed in 0..n {
            let (d, cells, t) = read_frames(Some(Payload::url(url, WINDOW as usize).unwrap()), 1, seed + 300);
            eprintln!("seed {seed}: {cells} cells, decode {t:?}, {:?}", d.as_ref().map(|d| (d.p_wrong, d.cells_per_flip)));
            if let Some(d) = d {
                assert_eq!(d.content, Content::Url(url.into()), "seed {seed}");
                ok += 1;
            }
        }
        assert!(ok >= n - 1, "{ok} of {n}");
    }

    /// A sparse payload (one flip in 64) too big for one frame, read from
    /// frames sweeping the chart; the density is inferred.
    #[test]
    fn reads_sparse_url_from_frames() {
        let url = "https://example.com/moon";
        let mut ok = 0;
        for seed in 0..3 {
            let (d, cells, _) = read_frames(Some(Payload::url(url, 80).unwrap()), 6, seed + 900);
            eprintln!("seed {seed}: {cells} cells, {:?}", d.as_ref().map(|d| (d.p_wrong, d.cells_per_flip)));
            if let Some(d) = d {
                assert_eq!((d.content, d.cells_per_flip), (Content::Url(url.into()), 64), "seed {seed}");
                ok += 1;
            }
        }
        assert!(ok >= 2, "{ok} of 3");
    }

    /// A chart without a payload reads as none.
    #[test]
    fn no_payload_reads_none() {
        for seed in 0..6 {
            let (d, _, _) = read_frames(None, 2, seed + 700);
            assert!(d.is_none(), "seed {seed}");
        }
    }

    /// Bytes read from frames sweeping a chart printed for a view to fit them.
    #[test]
    fn reads_bytes_from_frames() {
        let data: Vec<u8> = (0..64u32).map(|i| (i * 89 % 251) as u8).collect();
        let mut ok = 0;
        for seed in 0..3 {
            let (d, cells, _) = read_frames(Some(Payload::bytes(&data, 60).unwrap()), 9, seed + 1100);
            eprintln!("seed {seed}: {cells} cells, {:?}", d.as_ref().map(|d| (d.p_wrong, d.bits, d.cells_per_flip)));
            if let Some(d) = d {
                assert_eq!(d.content, Content::Bytes(data.clone()), "seed {seed}");
                ok += 1;
            }
        }
        assert!(ok >= 2, "{ok} of 3");
    }

    /// Decode time against payload size: frames needed and the time of the
    /// final decode. Run with --ignored --nocapture.
    #[test]
    #[ignore]
    fn bytes_scaling() {
        for n in [16usize, 64, 128, 256, 512] {
            let data: Vec<u8> = (0..n).map(|i| (i * 89 % 251) as u8).collect();
            // The densest level, and frames enough for 1.5 times the cells
            // the encoder plans for (484 new cells a frame).
            let k = Payload::bytes(&data, 10_000).unwrap().k;
            let need = SPARE * k as f64 / symbol_bits(0) as f64 * cells_in(0) as f64;
            let p = Payload::bytes(&data, need.sqrt().ceil() as usize).unwrap();
            assert_eq!(p.cells_per_flip(), cells_in(0));
            let frames = (need * 1.5 / 484.0).ceil() as usize;
            let (d, cells, t) = read_frames(Some(p), frames, 1300 + n as u64);
            let ok = d.is_some_and(|d| d.content == Content::Bytes(data));
            eprintln!("{n} bytes ({k} bits): {frames} frames, {cells} cells, read {ok}, decode {t:?}");
        }
    }
}
