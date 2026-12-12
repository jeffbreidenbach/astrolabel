//! Data payloads (experimental): a message printed into a chart as sparse
//! flips of the h-bit, read back from any part of the chart.
//!
//! Cells are grouped by address into blocks of [`BW`] × [`BH`]. In every
//! block exactly one cell's h-bit is flipped against the position code;
//! which one (0..8) is a 3-bit symbol: three parities of the message, each
//! with a pseudo-random vector seeded by the block's address, XORed with a
//! scrambler keyed by the address. Every region of the chart carries
//! equations about the whole message, so any large enough view (one puzzle
//! piece, say) can read it, and views add up.
//!
//! No header travels outside the message. A decoder gets the fix, reads how
//! strongly each cell agrees with the position code, turns each block into
//! three soft equations, and solves for the message by ordered-statistics
//! decoding. The parity vectors are defined over an unbounded bit index
//! (the message is followed by zeros), so the decoder tries message lengths
//! in turn and keeps the shortest that checks out.
//!
//! Message bits, in order: mode (2 bits; 0 = URL), scheme prefix (4 bits,
//! see [`PREFIXES`]), length n (8 bits), n symbols of 6 bits (see
//! [`ALPHABET`]), CRC-16 of all of the above.

use crate::codes::CodeSet;
use crate::decode::{inv3, Fix, Image};
use std::collections::HashMap;

/// Block width and height, cells; one flip per block.
pub const BW: i64 = 4;
pub const BH: i64 = 2;
const BLOCK: usize = (BW * BH) as usize;
/// Acceptance: the decoded message must beat the next candidate by this
/// much log-likelihood (nats), besides passing its CRC.
pub const MIN_MARGIN: f64 = 20.0;
/// URL scheme prefixes, by code (as NFC URI records do).
pub const PREFIXES: [&str; 5] = ["", "https://", "https://www.", "http://", "http://www."];
/// The 6-bit URL symbols; 62 shifts the next letter to upper case, 63
/// escapes a byte (two more symbols: its top 2 bits, then its low 6).
pub const ALPHABET: &str = "abcdefghijklmnopqrstuvwxyz0123456789-._~/?=&#%:@+!$,;*()'[]";
const SHIFT: u8 = 62;
const ESC: u8 = 63;
const MODE_URL: u64 = 0;
const HEADER: usize = 2 + 4 + 8;
const CRC: usize = 16;

/// A message as bits, ready to print.
#[derive(Clone, Debug, PartialEq)]
pub struct Payload {
    bits: Vec<u64>,
    k: usize,
}

fn mix(a: u64, b: u64, c: u64) -> u64 {
    let mut x = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ c.wrapping_mul(0x1656_67B1_9E37_79F9) ^ 0x6173_7472_6F6C_6162;
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^ (x >> 33)
}

/// Word `w` of the parity vector for bit `b` (0..3) of block (bi, bj).
#[inline]
fn gword(bi: i64, bj: i64, b: usize, w: usize) -> u64 {
    mix(bi as u64, bj as u64, ((b as u64) << 32) | (w as u64 + 1))
}

fn scramble(bi: i64, bj: i64) -> usize {
    (mix(bi as u64, bj as u64, 0xFFFF_FFFF) & 7) as usize
}

/// Block of cell (i, j) and the cell's index in it.
#[inline]
fn block_of(i: i64, j: i64) -> (i64, i64, usize) {
    (i.div_euclid(BW), j.div_euclid(BH), (i.rem_euclid(BW) + BW * j.rem_euclid(BH)) as usize)
}

fn get(bits: &[u64], t: usize) -> u64 {
    (bits[t / 64] >> (t % 64)) & 1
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
    /// A URL payload. Fails if the URL needs more than 255 symbols.
    pub fn url(url: &str) -> Result<Self, String> {
        let (code, rest) = PREFIXES
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, p)| url.to_ascii_lowercase().starts_with(*p))
            .max_by_key(|(_, p)| p.len())
            .map_or((0, url), |(c, p)| (c, &url[p.len()..]));
        let mut syms: Vec<u8> = Vec::new();
        for &byte in rest.as_bytes() {
            let lower = byte.to_ascii_lowercase();
            match ALPHABET.bytes().position(|a| a == lower) {
                Some(s) if byte.is_ascii_uppercase() => syms.extend([SHIFT, s as u8]),
                Some(s) => syms.push(s as u8),
                None => syms.extend([ESC, byte >> 6, byte & 63]),
            }
        }
        if syms.len() > 255 {
            return Err(format!("URL too long: {} symbols, at most 255", syms.len()));
        }
        let mut bits = Vec::new();
        let mut t = 0;
        put(&mut bits, &mut t, MODE_URL, 2);
        put(&mut bits, &mut t, code as u64, 4);
        put(&mut bits, &mut t, syms.len() as u64, 8);
        for &s in &syms {
            put(&mut bits, &mut t, s as u64, 6);
        }
        let c = crc16(&bits, t);
        put(&mut bits, &mut t, c, CRC);
        Ok(Payload { bits, k: t })
    }

    /// Message length, bits.
    pub fn len_bits(&self) -> usize {
        self.k
    }

    /// 1 if cell (i, j)'s h-bit is flipped. `i`, `j` are taken modulo the
    /// chart code's period by the caller ([`CodeSet::cell_bit`] passes them
    /// as printed; blocks never straddle the period, which BW and BH divide).
    pub fn flip(&self, i: i64, j: i64) -> u8 {
        let (bi, bj, k) = block_of(i.rem_euclid(PERIOD), j.rem_euclid(PERIOD));
        (self.symbol(bi, bj) == k) as u8
    }

    fn symbol(&self, bi: i64, bj: i64) -> usize {
        let mut d = 0;
        for b in 0..3 {
            let mut p = 0u32;
            for (w, &m) in self.bits.iter().enumerate() {
                p ^= (gword(bi, bj, b, w) & m).count_ones();
            }
            d |= ((p & 1) as usize) << b;
        }
        d ^ scramble(bi, bj)
    }
}

/// The chart code's period, cells (2048 each way); block addresses wrap with it.
const PERIOD: i64 = 2048;

/// A decoded payload.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Url(String),
}

#[derive(Clone, Debug)]
pub struct Decoded {
    pub content: Content,
    /// Log-likelihood margin over the next candidate (nats).
    pub margin: f64,
    /// Message length, bits.
    pub bits: usize,
}

fn apply(h: &[f64; 9], x: f64, y: f64) -> (f64, f64) {
    let w = h[6] * x + h[7] * y + h[8];
    ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w)
}

fn sample(img: &Image, x: f64, y: f64) -> Option<f32> {
    let (x0, y0) = (x.floor(), y.floor());
    if x0 < 0.0 || y0 < 0.0 || x0 as usize + 1 >= img.width || y0 as usize + 1 >= img.height {
        return None;
    }
    let (tx, ty) = ((x - x0) as f32, (y - y0) as f32);
    let (x0, y0, w) = (x0 as usize, y0 as usize, img.width);
    let d = &img.data;
    Some((d[y0 * w + x0] * (1.0 - tx) + d[y0 * w + x0 + 1] * tx) * (1.0 - ty) + (d[(y0 + 1) * w + x0] * (1.0 - tx) + d[(y0 + 1) * w + x0 + 1] * tx) * ty)
}

/// Every cell of `img` under `fix`: (i, j, signed hatch line strength),
/// positive for hatch lines along x + y (h-bit 1). Cells are read from
/// their inner 12 × 12 chart px, by the two carriers' amplitudes.
pub fn read_cells(img: &Image, fix: &Fix) -> Vec<(i64, i64, f64)> {
    use crate::chart::{CELL, PERIOD as LINE};
    let h = &fix.h;
    let Some(inv) = inv3(h) else { return Vec::new() };
    let corners = [(0.0, 0.0), (img.width as f64, 0.0), (0.0, img.height as f64), (img.width as f64, img.height as f64)].map(|(x, y)| apply(&inv, x, y));
    let (mut i0, mut i1, mut j0, mut j1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for (x, y) in corners {
        i0 = i0.min(x);
        i1 = i1.max(x);
        j0 = j0.min(y);
        j1 = j1.max(y);
    }
    if !(i1 - i0).is_finite() || i1 - i0 > 400.0 || j1 - j0 > 400.0 {
        return Vec::new();
    }
    let tau = std::f64::consts::TAU;
    // Carrier phasors over the inner cell, the same for every cell (global
    // device px of a cell start are multiples of 16, of the line period 8).
    let mut ph = Vec::with_capacity(144);
    for y in 2..14 {
        for x in 2..14 {
            let (gx, gy) = (x as f64 + 0.5, y as f64 + 0.5);
            let (s1, c1) = (tau * (gx + gy) / LINE as f64).sin_cos();
            let (s0, c0) = (tau * (gx - gy) / LINE as f64).sin_cos();
            ph.push((gx, gy, c1, s1, c0, s0));
        }
    }
    let mut out = Vec::new();
    for j in j0.floor() as i64..=j1.ceil() as i64 {
        'cell: for i in i0.floor() as i64..=i1.ceil() as i64 {
            let (mut a1, mut b1, mut a0, mut b0) = (0.0, 0.0, 0.0, 0.0);
            for &(gx, gy, c1, s1, c0, s0) in &ph {
                // Cell (i, j) spans chart coordinates i − 0.5 .. i + 0.5.
                let (px, py) = apply(h, i as f64 - 0.5 + gx / CELL as f64, j as f64 - 0.5 + gy / CELL as f64);
                let Some(d) = sample(img, px, py) else { continue 'cell };
                let d = d as f64;
                a1 += d * c1;
                b1 += d * s1;
                a0 += d * c0;
                b0 += d * s0;
            }
            let v = ((a1 * a1 + b1 * b1).sqrt() - (a0 * a0 + b0 * b0).sqrt()) / ph.len() as f64;
            out.push((i, j, v));
        }
    }
    out
}

/// Accumulates soft cell evidence over frames and decodes the payload.
#[derive(Default)]
pub struct Reader {
    /// Per cell (address mod the period): summed log-likelihood ratio that
    /// it agrees with the position code (positive) rather than flipped.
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

    /// Adds a frame's cells, read under an accepted `fix`. A fix far from
    /// the last one (another chart, most likely) starts over. Returns the
    /// cells added.
    pub fn add(&mut self, img: &Image, fix: &Fix, codes: &CodeSet) -> usize {
        let per = PERIOD as f64;
        let (fx, fy) = (fix.x.rem_euclid(per), fix.y.rem_euclid(per));
        if let Some((lx, ly)) = self.last {
            let d = |a: f64, b: f64| {
                let d = (a - b).rem_euclid(per);
                d.min(per - d)
            };
            if d(fx, lx).hypot(d(fy, ly)) > 150.0 {
                self.clear();
            }
        }
        self.last = Some((fx, fy));
        let cells = read_cells(img, fix);
        if cells.len() < 64 {
            return 0;
        }
        // r > 0: agrees with the position code.
        let mut rs: Vec<(i64, i64, f64)> = cells
            .into_iter()
            .map(|(i, j, v)| {
                let (i, j) = (i.rem_euclid(PERIOD), j.rem_euclid(PERIOD));
                (i, j, if codes.position_bit(i, j) == 1 { v } else { -v })
            })
            .collect();
        // Clip outliers (glare, scratches) at 3× the median size.
        let mut mags: Vec<f64> = rs.iter().map(|c| c.2.abs()).collect();
        mags.sort_by(f64::total_cmp);
        let lim = 3.0 * mags[mags.len() / 2];
        rs.iter_mut().for_each(|c| c.2 = c.2.clamp(-lim, lim));
        // Channel: r ≈ ±mu + noise, one cell in BLOCK flipped.
        let n = rs.len() as f64;
        let mu = rs.iter().map(|c| c.2).sum::<f64>() / n / (1.0 - 2.0 / BLOCK as f64);
        if mu <= 0.0 {
            return 0;
        }
        let var = (rs.iter().map(|c| (c.2.abs() - mu).powi(2)).sum::<f64>() / n).max(1e-6 * mu * mu);
        let lam = 2.0 * mu / var;
        for &(i, j, r) in &rs {
            *self.acc.entry((i, j)).or_insert(0.0) += lam * r;
        }
        self.frames += 1;
        rs.len()
    }

    /// Soft equations (parity vector seed, log-likelihood ratio of parity 0).
    fn equations(&self) -> Vec<(i64, i64, usize, f64)> {
        let mut blocks: HashMap<(i64, i64), [Option<f64>; BLOCK]> = HashMap::new();
        for (&(i, j), &a) in &self.acc {
            let (bi, bj, k) = block_of(i, j);
            blocks.entry((bi, bj)).or_insert([None; BLOCK])[k] = Some(a);
        }
        let mut eqs = Vec::new();
        for ((bi, bj), cells) in blocks {
            if cells.iter().filter(|c| c.is_some()).count() < BLOCK / 2 {
                continue;
            }
            // log P(flipped cell = k), up to a constant: −(agreement of k).
            let ll: Vec<f64> = cells.iter().map(|c| -c.unwrap_or(0.0)).collect();
            let mx = ll.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let p: Vec<f64> = ll.iter().map(|l| (l - mx).exp()).collect();
            let s = scramble(bi, bj);
            for b in 0..3 {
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
        let mut eqs = self.equations();
        eqs.sort_by(|a, b| b.3.abs().total_cmp(&a.3.abs()));
        eqs.truncate(1500);
        // Each candidate length needs some spare equations.
        let max_k = (eqs.len() as f64 / 1.25) as usize;
        let words = max_k.div_ceil(64).max(1);
        let rows: Vec<Vec<u64>> = eqs.iter().map(|&(bi, bj, b, _)| (0..words).map(|w| gword(bi, bj, b, w)).collect()).collect();
        let llr: Vec<f64> = eqs.iter().map(|e| e.3).collect();
        for n in 0..=255usize {
            let k = HEADER + 6 * n + CRC;
            if k > max_k {
                break;
            }
            let Some((m, cost, next)) = osd(&rows, &llr, k) else { break };
            if next - cost < MIN_MARGIN {
                continue;
            }
            if let Some(content) = parse(&m, n) {
                return Some(Decoded { content, margin: next - cost, bits: k });
            }
        }
        None
    }
}

/// The message in `m` if it is a well-formed URL of `n` symbols with a good CRC.
fn parse(m: &[u64], n: usize) -> Option<Content> {
    let mut t = 0;
    if read(m, &mut t, 2) != MODE_URL {
        return None;
    }
    let prefix = *PREFIXES.get(read(m, &mut t, 4) as usize)?;
    if read(m, &mut t, 8) as usize != n {
        return None;
    }
    let syms: Vec<u8> = (0..n).map(|_| read(m, &mut t, 6) as u8).collect();
    let body_end = t;
    if read(m, &mut t, CRC) != crc16(m, body_end) {
        return None;
    }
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

/// Ordered-statistics decoding (order 2 over the least reliable basis
/// positions) of a `k`-bit message from soft parity equations: `rows[e]`
/// holds equation e's parity vector (at least k bits), `llr[e] > 0` means
/// parity 0 is likelier. Returns the message, its cost (summed |llr| of the
/// equations it violates) and the best cost of any other candidate; None if
/// the equations do not span k bits.
fn osd(rows: &[Vec<u64>], llr: &[f64], k: usize) -> Option<(Vec<u64>, f64, f64)> {
    let w = k.div_ceil(64);
    let tail = if k.is_multiple_of(64) { u64::MAX } else { (1u64 << (k % 64)) - 1 };
    let trunc = |r: &[u64]| -> Vec<u64> {
        let mut v = r[..w].to_vec();
        v[w - 1] &= tail;
        v
    };
    let cw = k.div_ceil(64);
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| llr[b].abs().total_cmp(&llr[a].abs()));
    // Fully reduced echelon rows: (row, combination of basis slots, pivot).
    let mut ech: Vec<(Vec<u64>, Vec<u64>, usize)> = Vec::with_capacity(k);
    let mut basis: Vec<usize> = Vec::with_capacity(k);
    for &e in &order {
        let mut r = trunc(&rows[e]);
        let mut combo = vec![0u64; cw];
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
            let mut s = 0u64;
            for (x, &p) in pl.iter().enumerate() {
                s += (wrong(x) & p).count_ones() as u64;
            }
            c += s << b;
        }
        c as f64 / q
    };
    let mut best: (f64, Vec<usize>) = (cost(&|x| wrong0[x]), vec![]);
    let mut second = f64::INFINITY;
    let consider = |c: f64, set: Vec<usize>, best: &mut (f64, Vec<usize>), second: &mut f64| {
        if c < best.0 {
            *second = best.0;
            *best = (c, set);
        } else if c < *second {
            *second = c;
        }
    };
    for (t, f) in flips.iter().enumerate() {
        let c = cost(&|x| wrong0[x] ^ f[x]);
        consider(c, vec![t], &mut best, &mut second);
    }
    let lo = k.saturating_sub(40);
    for t in lo..k {
        for u in t + 1..k {
            let c = cost(&|x| wrong0[x] ^ flips[t][x] ^ flips[u][x]);
            consider(c, vec![t, u], &mut best, &mut second);
        }
    }
    let mut m = m0;
    for &t in &best.1 {
        m.iter_mut().zip(&col[t]).for_each(|(a, b)| *a ^= b);
    }
    Some((m, best.0, second))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{decode_chart, shoot_chart};
    use crate::codes::Rng;
    use crate::decode::DecodeParams;
    use crate::sim::{CameraModel, PrintModel};

    #[test]
    fn url_round_trip() {
        for url in ["https://example.com/moon", "http://www.Example.org/a?b=1&c=%20", "ftp://x.y/Ünï"] {
            let p = Payload::url(url).unwrap();
            let n = (p.k - HEADER - CRC) / 6;
            assert_eq!(parse(&p.bits, n), Some(Content::Url(url.into())), "{url}");
        }
    }

    #[test]
    fn one_flip_per_block() {
        let p = Payload::url("https://example.com/moon").unwrap();
        for bj in 0..20 {
            for bi in 0..20 {
                let n: u8 = (0..BH).flat_map(|y| (0..BW).map(move |x| (x, y))).map(|(x, y)| p.flip(bi * BW + x, bj * BH + y)).sum();
                assert_eq!(n, 1);
            }
        }
    }

    /// A URL read back from simulated single frames of a chart carrying it.
    #[test]
    fn reads_url_from_frames() {
        let url = "https://example.com/moon";
        let codes = CodeSet::chart().with_payload(Payload::url(url).unwrap());
        let plain = CodeSet::chart();
        let mut ok = 0;
        let n = 8;
        for seed in 0..n {
            let mut rng = Rng::new(seed + 300);
            let cam = CameraModel { width: 288, height: 288, px_per_cell: 10.0, angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
            let c = (rng.f64() * 2048.0, rng.f64() * 2048.0);
            let tone = |i: i64, j: i64| 0.45 + 0.25 * ((i as f32 * 0.11).sin() * (j as f32 * 0.07).cos());
            let s = shoot_chart(&codes, &tone, c, &PrintModel::default(), &cam, &mut rng);
            let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
            let Ok(fix) = decode_chart(&img, &plain, &DecodeParams::default()) else { continue };
            let mut r = Reader::default();
            r.add(&img, &fix, &plain);
            let t = std::time::Instant::now();
            let got = r.decode();
            eprintln!("seed {seed}: {} cells, decode {:?}, margin {:?}", r.cells(), t.elapsed(), got.as_ref().map(|d| d.margin));
            match got {
                Some(d) => {
                    assert_eq!(d.content, Content::Url(url.into()), "seed {seed}");
                    ok += 1;
                }
                None => eprintln!("seed {seed}: no payload from {} cells", r.cells()),
            }
        }
        assert!(ok >= n - 2, "{ok} of {n}");
    }

    /// A chart without a payload reads as none.
    #[test]
    fn no_payload_reads_none() {
        let codes = CodeSet::chart();
        for seed in 0..6 {
            let mut rng = Rng::new(seed + 700);
            let cam = CameraModel { width: 288, height: 288, px_per_cell: 10.0, angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
            let c = (rng.f64() * 2048.0, rng.f64() * 2048.0);
            let s = shoot_chart(&codes, &|_, _| 0.4, c, &PrintModel::default(), &cam, &mut rng);
            let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
            let Ok(fix) = decode_chart(&img, &codes, &DecodeParams::default()) else { continue };
            let mut r = Reader::default();
            r.add(&img, &fix, &codes);
            assert!(r.decode().is_none(), "seed {seed}");
        }
    }
}
