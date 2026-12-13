//! Data payloads (experimental): a message printed into a chart's data
//! cells, read back from any part of the chart.
//!
//! A quarter of the cells, the address cells ([`is_address`]), hold the
//! position code alone. Every other cell, a data cell, holds its position
//! bit XOR one parity of the message (a pseudo-random vector seeded by the
//! cell's address), XORed with a scrambling bit keyed the same way. Every
//! region of the chart carries equations about the whole message, so any
//! large enough view (one puzzle piece, say) reads it, and views add up.
//!
//! Nothing travels outside the message. A decoder gets the fix (from the
//! address cells alone, until the payload is known), whose cells say how
//! each one agrees with the position code ([`Fix::soft`]); decides by
//! likelihood whether the data cells carry a payload; turns each data cell
//! into a soft equation; and solves for the message by ordered-statistics
//! decoding. The parity vectors are defined over an unbounded bit index
//! (the message is followed by zeros), so the message length is found by
//! search: equations are consistent for any length at least the message's,
//! and not below it.
//!
//! Message bits, in order: type, then by type (as NFC records are typed)
//! - 0, URL: 1 if it starts with [`HTTPS`] (then left out), symbols;
//! - 1, binary: bytes with no stated meaning;
//! - 2, text: UTF-8 bytes;
//! - 3, MIME: the type (such as text/vcard) as symbols, then bytes;
//!
//! then CRC-16 of all of the above. Numbers (the type, and every count)
//! are Elias gamma codes of n + 1, 2⌊log2(n + 1)⌋ + 1 bits: a URL's type
//! takes 1 bit, binary's and text's 3, MIME's 5 (its type string costs far
//! more anyway), any later ones 5 or more, and no count is out of range. Symbols are a count, then 6 bits each (see [`ALPHABET`]);
//! bytes a count, then 8 bits each.

use crate::codes::CodeSet;
use crate::decode::Fix;
use crate::region::CellRead;
use std::collections::{HashMap, HashSet};

/// EXPERIMENT. Seed of the data cells' parity vectors and scrambling bits.
const SEED: u64 = 4;
/// Period (cells, both axes) of the address cells' pattern.
pub const SPLIT_PERIOD: i64 = 8;
/// Share of cells that are data cells.
pub const SPLIT_DATA: f64 = 0.75;

/// Whether cell (i, j) (absolute address) is an address cell:
/// (j − 3i) mod 8 is 0 or 3. Each column has one on an even row
/// and one on an odd row per period, so it reads both bits of its
/// interleaved symbol (as each row does), and the pattern is the same along
/// (1, 3), so a fix's phase leaves only 8 placements of it. Of the 25%
/// patterns, it keeps windows furthest apart (as far as a random choice of
/// cells would).
pub fn is_address(i: i64, j: i64) -> bool {
    matches!((j - 3 * i).rem_euclid(SPLIT_PERIOD), 0 | 3)
}

/// The placement of the address cells relative to a window whose corner is
/// at (i0, j0): cell (c, r) of it is an address cell when
/// (placement + r − 3c) mod 8 is 0 or 3.
pub fn split_placement(i0: i64, j0: i64) -> i64 {
    (j0 - 3 * i0).rem_euclid(SPLIT_PERIOD)
}

/// Whether cell (c, r) of a window at `placement` is an address cell.
pub fn is_address_at(placement: i64, c: i64, r: i64) -> bool {
    matches!((placement + r - 3 * c).rem_euclid(SPLIT_PERIOD), 0 | 3)
}

/// Equations per message bit the encoder plans for in a view, counting
/// every cell of the view. The decoder reads a message from as few as 1.25
/// per bit of the cells it keeps; a frame keeps about three quarters of a
/// view's cells (cells near the view's edge or the chart's are left out).
pub const SPARE: f64 = 1.7;
/// A decoded message is accepted (besides its CRC) only if the other
/// messages the decoder weighed are, together, at most this likely.
pub const MAX_P_WRONG: f64 = 1e-6;
/// Log-likelihood (nats) by which a payload must beat "no payload".
const MIN_EVIDENCE: f64 = 10.0;
/// Cap on one cell read's log-likelihood ratio (nats). Real reads have a
/// floor of confident errors (about 0.3% of cells on phone recordings,
/// whatever the read's apparent confidence), which this keeps from
/// swamping the other frames' reads.
const MAX_CELL_LLR: f64 = 6.0;
/// The scheme a link's first bit stands for. Any other link (mailto:,
/// tel:, geo:, otpauth://, http://) is spelled out in full.
pub const HTTPS: &str = "https://";
/// The 6-bit URL symbols; 62 shifts the next letter to upper case, 63
/// escapes a byte (two more symbols: its top 2 bits, then its low 6).
pub const ALPHABET: &str = "abcdefghijklmnopqrstuvwxyz0123456789-._~/?=&#%:@+!$,;*()'[]";
const SHIFT: u8 = 62;
const ESC: u8 = 63;
const TYPE_URL: usize = 0;
const TYPE_BINARY: usize = 1;
const TYPE_TEXT: usize = 2;
const TYPE_MIME: usize = 3;
const CRC: usize = 16;
/// The shortest message: empty bytes or text (type, count, CRC).
const MIN_BITS: usize = 3 + 1 + CRC;

/// A message as bits.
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

/// Word `w` of data cell (i, j)'s parity vector.
#[inline]
fn gword(i: i64, j: i64, w: usize) -> u64 {
    mix(i as u64, j as u64, SEED << 48 | (w as u64 + 1))
}

/// A data cell's scrambling bit, so that an empty message prints no pattern.
fn scramble(i: i64, j: i64) -> u8 {
    (mix(i as u64, j as u64, SEED << 48 | 0xFFFF_FFFF) & 1) as u8
}

fn get(bits: &[u64], t: usize) -> u64 {
    bits.get(t / 64).map_or(0, |w| (w >> (t % 64)) & 1)
}

/// Message bits being written.
#[derive(Default)]
struct Writer {
    bits: Vec<u64>,
    n: usize,
}

impl Writer {
    /// The low `n` bits of `v`, least significant first.
    fn put(&mut self, v: u64, n: usize) {
        for b in 0..n {
            if self.n / 64 >= self.bits.len() {
                self.bits.push(0);
            }
            self.bits[self.n / 64] |= ((v >> b) & 1) << (self.n % 64);
            self.n += 1;
        }
    }

    /// `x` as the Elias gamma code of x + 1: as many zeros as x + 1 has bits
    /// after its leading one, then x + 1, most significant bit first.
    fn num(&mut self, x: usize) {
        let v = x as u64 + 1;
        let top = 63 - v.leading_zeros() as usize;
        self.put(0, top);
        for b in (0..=top).rev() {
            self.put((v >> b) & 1, 1);
        }
    }

    /// A count, then 6-bit symbols: [`ALPHABET`], shifted to upper case, or
    /// escaped bytes.
    fn symbols(&mut self, s: &str) {
        let mut syms: Vec<u8> = Vec::new();
        for &byte in s.as_bytes() {
            match ALPHABET.bytes().position(|a| a == byte.to_ascii_lowercase()) {
                Some(c) if byte.is_ascii_uppercase() => syms.extend([SHIFT, c as u8]),
                Some(c) => syms.push(c as u8),
                None => syms.extend([ESC, byte >> 6, byte & 63]),
            }
        }
        self.num(syms.len());
        syms.iter().for_each(|&c| self.put(c as u64, 6));
    }

    /// A count, then bytes.
    fn bytes(&mut self, data: &[u8]) {
        self.num(data.len());
        data.iter().for_each(|&b| self.put(b as u64, 8));
    }
}

/// Message bits being read: zeros past the end of `m`; nothing past `max`.
struct Cursor<'a> {
    m: &'a [u64],
    t: usize,
    max: usize,
}

impl Cursor<'_> {
    fn read(&mut self, n: usize) -> Option<u64> {
        if self.t + n > self.max {
            return None;
        }
        let v = (0..n).fold(0, |a, b| a | get(self.m, self.t + b) << b);
        self.t += n;
        Some(v)
    }

    fn num(&mut self) -> Option<usize> {
        let mut top = 0;
        while self.read(1)? == 0 {
            top += 1;
            if top > 40 {
                return None;
            }
        }
        let mut v = 1u64;
        for _ in 0..top {
            v = v << 1 | self.read(1)?;
        }
        Some(v as usize - 1)
    }

    fn symbols(&mut self) -> Option<String> {
        let n = self.num()?;
        if self.t + 6 * n > self.max {
            return None;
        }
        let mut bytes = Vec::new();
        let mut next = || self.read(6).map(|c| c as u8);
        let mut left = n;
        while left > 0 {
            left -= 1;
            match next()? {
                SHIFT => {
                    left = left.checked_sub(1)?;
                    bytes.push(ALPHABET.as_bytes().get(next()? as usize)?.to_ascii_uppercase())
                }
                ESC => {
                    left = left.checked_sub(2)?;
                    let (hi, lo) = (next()?, next()?);
                    bytes.push(((hi as u32) << 6 | lo as u32) as u8);
                }
                c => bytes.push(*ALPHABET.as_bytes().get(c as usize)?),
            }
        }
        String::from_utf8(bytes).ok()
    }

    fn bytes(&mut self) -> Option<Vec<u8>> {
        let n = self.num()?;
        if self.t + 8 * n > self.max {
            return None;
        }
        (0..n).map(|_| self.read(8).map(|b| b as u8)).collect()
    }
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
    /// A payload that a `view` × `view` cell square reads ([`SPARE`]
    /// equations per bit). Fails if it does not fit the view.
    pub fn new(content: &Content, view: usize) -> Result<Self, String> {
        let mut w = Writer::default();
        match content {
            Content::Url(url) => {
                let https = url.get(..HTTPS.len()).is_some_and(|p| p.eq_ignore_ascii_case(HTTPS));
                w.num(TYPE_URL);
                w.put(https as u64, 1);
                w.symbols(if https { &url[HTTPS.len()..] } else { url });
            }
            Content::Text(text) => {
                w.num(TYPE_TEXT);
                w.bytes(text.as_bytes());
            }
            Content::Mime { mime, data } => {
                w.num(TYPE_MIME);
                w.symbols(mime);
                w.bytes(data);
            }
            Content::Binary(data) => {
                w.num(TYPE_BINARY);
                w.bytes(data);
            }
        }
        let c = crc16(&w.bits, w.n);
        w.put(c, CRC);
        let (bits, k) = (w.bits, w.n);
        if ((view * view) as f64) * SPLIT_DATA < SPARE * k as f64 {
            return Err(format!("{k} bits do not fit a {view} x {view} cell view: use a larger view"));
        }
        Ok(Payload { bits, k })
    }

    /// Message length, bits.
    pub fn len_bits(&self) -> usize {
        self.k
    }

    /// How the payload is printed, in words.
    pub fn describe(&self) -> String {
        format!("data cells, {:.0}% of cells", 100.0 * SPLIT_DATA)
    }

    /// 1 where cell (i, j) (address within the code's period) is printed
    /// opposite to its position bit: never on an address cell; on a data
    /// cell, its parity of the message, scrambled.
    pub fn flip(&self, i: i64, j: i64) -> u8 {
        if is_address(i, j) {
            return 0;
        }
        let mut p = 0u32;
        for (w, &m) in self.bits.iter().enumerate() {
            p ^= (gword(i, j, w) & m).count_ones();
        }
        (p & 1) as u8 ^ scramble(i, j)
    }
}

/// What a payload says.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// A link.
    Url(String),
    /// Text.
    Text(String),
    /// Bytes of a MIME type, such as text/vcard or image/png.
    Mime { mime: String, data: Vec<u8> },
    /// Bytes with no stated meaning.
    Binary(Vec<u8>),
}

#[derive(Clone, Debug)]
pub struct Decoded {
    pub content: Content,
    /// How likely the other messages the decoder weighed are, together,
    /// under its channel model.
    pub p_wrong: f64,
    /// Message length, bits.
    pub bits: usize,
    /// Address of the fix whose chart (cluster of cells) was decoded.
    pub at: (i64, i64),
    /// The payload as printed: with it, the decoder expects every data
    /// cell ([`CodeSet::with_payload`]) and the fix gets every cell back.
    pub printed: Payload,
}

/// Cells linked by a chain of seen cells at most this far apart (cells,
/// about) belong to one chart. A puzzle's pieces lie side by side in
/// address space, wherever they lie on the table, so a skipped piece
/// leaves a gap of about 50 cells; separate charts are printed at origins
/// hundreds of cells apart.
const LINK: i64 = 80;
/// Side (cells) of the tiles clusters are found on.
const TILE: i64 = 16;

/// Accumulates soft cell evidence over frames and decodes the payload of
/// the chart under the latest fix.
///
/// Evidence is kept until [`Reader::clear`], wherever the camera goes.
/// Cells fall into clusters (see [`LINK`]), and only the latest fix's
/// cluster is decoded: a chart's parts join up as they are scanned, in any
/// order, and other charts stay apart.
#[derive(Clone, Default)]
pub struct Reader {
    /// Per cell (address within the code's period): summed log-likelihood
    /// ratio that it agrees with the position code rather than is flipped.
    acc: HashMap<(i64, i64), f64>,
    /// Tiles holding seen cells.
    tiles: HashSet<(i64, i64)>,
    /// The code's period, cells.
    period: (i64, i64),
    /// Address of the latest fix.
    last: Option<(i64, i64)>,
    /// Frames added.
    pub frames: usize,
    /// Payloads decoded so far (see [`Reader::keep`]).
    found: Vec<Decoded>,
}

impl Reader {
    /// Forgets all evidence and everything decoded.
    pub fn clear(&mut self) {
        *self = Reader::default();
    }

    /// Cells seen so far, on every chart.
    pub fn cells(&self) -> usize {
        self.acc.len()
    }

    /// Every cell seen (address within the period) with its summed
    /// log-likelihood ratio that it agrees with the position code.
    pub fn evidence(&self) -> impl Iterator<Item = ((i64, i64), f64)> + '_ {
        self.acc.iter().map(|(&c, &a)| (c, a))
    }

    /// Adds the cells of an accepted `fix`, which becomes the latest.
    /// Returns the cells added.
    pub fn add(&mut self, fix: &Fix, codes: &CodeSet) -> usize {
        self.add_cells((fix.x, fix.y), &fix.soft, codes, false)
    }

    /// Adds the cells of a region verified around a fix at address `at`
    /// ([`crate::region::Region::cell_reads`]: every cell where the fix
    /// holds, read at the frame's full resolution), which becomes the
    /// latest. Returns the cells added.
    pub fn add_region(&mut self, at: (f64, f64), reads: &[(i64, i64, f32)], codes: &CodeSet) -> usize {
        self.add_cells(at, reads, codes, true)
    }

    /// As [`Reader::add_region`], but each cell's evidence is weighed from
    /// both of its carriers ([`carrier_llrs`]) rather than from the
    /// direction measure alone.
    pub fn add_carriers(&mut self, at: (f64, f64), reads: &[CellRead], codes: &CodeSet) -> usize {
        let (px, py) = (codes.period_x() as i64, codes.period_y() as i64);
        self.period = (px, py);
        self.last = Some(((at.0.round() as i64).rem_euclid(px), (at.1.round() as i64).rem_euclid(py)));
        if reads.len() < 64 {
            return 0;
        }
        let Some(m) = carrier_llrs(reads, codes) else { return 0 };
        let cells: Vec<(i64, i64, bool, f64)> = reads.iter().map(|c| (c.i, c.j, codes.position_bit(c.i.rem_euclid(px), c.j.rem_euclid(py)) == 1, 0.0)).collect();
        let keep = inner(&cells.iter().map(|c| (c.0, c.1)).collect(), &cells);
        let mut n = 0;
        for ((&(i, j, bit, _), &l), k) in cells.iter().zip(&m.llr).zip(keep) {
            if !k || !l.is_finite() {
                continue;
            }
            let (i, j) = (i.rem_euclid(px), j.rem_euclid(py));
            // > 0: the cell agrees with the position code.
            let l = with_outliers(l, m.eps);
            *self.acc.entry((i, j)).or_insert(0.0) += if bit { l } else { -l };
            self.tiles.insert((i.div_euclid(TILE), j.div_euclid(TILE)));
            n += 1;
        }
        self.frames += 1;
        n
    }

    /// Adds one frame's cell reads (address, soft h value positive for
    /// h-bit 1). Unless `verified` (the region check already judged them
    /// block by block), only cells where the fix holds are kept ([`holding`]);
    /// either way, cells at the edge are left out.
    fn add_cells(&mut self, at: (f64, f64), soft: &[(i64, i64, f32)], codes: &CodeSet, verified: bool) -> usize {
        let (px, py) = (codes.period_x() as i64, codes.period_y() as i64);
        self.period = (px, py);
        self.last = Some(((at.0.round() as i64).rem_euclid(px), (at.1.round() as i64).rem_euclid(py)));
        if soft.len() < 64 {
            return 0;
        }
        // Addresses as the fix has them (not yet wrapped into the period),
        // so blocks next to each other stay next to each other.
        let cells: Vec<(i64, i64, bool, f64)> = soft.iter().map(|&(i, j, v)| (i, j, codes.position_bit(i.rem_euclid(px), j.rem_euclid(py)) == 1, v as f64)).collect();
        // Only the address cells surely follow the position code (the chart
        // may have data cells): the read channel is calibrated on them, and
        // only they judge where the fix holds.
        let known = |c: &(i64, i64, bool, f64)| is_address(c.0.rem_euclid(px), c.1.rem_euclid(py));
        let addr: Vec<(i64, i64, bool, f64)> = cells.iter().filter(|c| known(c)).copied().collect();
        let Some(llr) = Calibration::of(&addr) else { return 0 };
        let keep = if verified {
            inner(&cells.iter().map(|c| (c.0, c.1)).collect(), &cells)
        } else {
            holding(&cells, &cells.iter().map(|c| if known(c) { llr.of_read(c.3) } else { 0.0 }).collect::<Vec<f64>>(), (at.0.round() as i64, at.1.round() as i64))
        };
        // Calibrated again on the cells kept alone.
        let cells: Vec<(i64, i64, bool, f64)> = cells.into_iter().zip(keep).filter(|c| c.1).map(|c| c.0).collect();
        let addr: Vec<(i64, i64, bool, f64)> = cells.iter().filter(|c| known(c)).copied().collect();
        let Some(llr) = Calibration::of(&addr) else { return 0 };
        for &(i, j, bit, v) in &cells {
            let (i, j) = (i.rem_euclid(px), j.rem_euclid(py));
            // > 0: the cell agrees with the position code.
            let l = llr.of_read(v);
            *self.acc.entry((i, j)).or_insert(0.0) += if bit { l } else { -l };
            self.tiles.insert((i.div_euclid(TILE), j.div_euclid(TILE)));
        }
        self.frames += 1;
        cells.len()
    }

    /// The tiles of the latest fix's cluster: tiles of seen cells reached
    /// from the fix's tile through steps of at most [`LINK`] cells.
    fn cluster(&self) -> HashSet<(i64, i64)> {
        let Some((x, y)) = self.last else { return HashSet::new() };
        let (tx, ty) = ((self.period.0 + TILE - 1) / TILE, (self.period.1 + TILE - 1) / TILE);
        let r = LINK / TILE;
        let start = (x.div_euclid(TILE), y.div_euclid(TILE));
        let mut seen = HashSet::from([start]);
        let mut todo = vec![start];
        while let Some((a, b)) = todo.pop() {
            for da in -r..=r {
                for db in -r..=r {
                    let t = ((a + da).rem_euclid(tx), (b + db).rem_euclid(ty));
                    if self.tiles.contains(&t) && seen.insert(t) {
                        todo.push(t);
                    }
                }
            }
        }
        seen
    }

    /// A payload kept from the latest fix's chart, if any.
    pub fn found(&self) -> Option<&Decoded> {
        if self.found.is_empty() {
            return None;
        }
        let c = self.cluster();
        self.found.iter().rev().find(|d| c.contains(&(d.at.0.div_euclid(TILE), d.at.1.div_euclid(TILE))))
    }

    /// Keeps a payload that [`Reader::decode`] found (on this reader or a
    /// copy of it), for [`Reader::found`].
    pub fn keep(&mut self, d: Decoded) {
        self.found.push(d);
    }

    /// Whether the cluster's data cells carry a payload: each as likely the
    /// position bit as its opposite, P(cell | payload)/P(cell | none) =
    /// (1 + e^(−a))/2, beats the position code by [`MIN_EVIDENCE`].
    fn carries_payload(&self, cluster: &HashSet<(i64, i64)>) -> bool {
        let ll: f64 = self.data_cells(cluster).map(|(_, a)| log_sum_exp(&[0.0, -a]) - std::f64::consts::LN_2).sum();
        ll > MIN_EVIDENCE
    }

    /// The cluster's data cells, with their evidence.
    fn data_cells<'a>(&'a self, cluster: &'a HashSet<(i64, i64)>) -> impl Iterator<Item = ((i64, i64), f64)> + 'a {
        self.acc
            .iter()
            .filter(move |(&(i, j), _)| !is_address(i, j) && cluster.contains(&(i.div_euclid(TILE), j.div_euclid(TILE))))
            .map(|(&c, &a)| (c, a))
    }

    /// Soft equations, one per data cell: (cell, log-likelihood ratio of
    /// parity 0), its agreement with the position bit signed by its
    /// scrambling bit.
    fn equations(&self, cluster: &HashSet<(i64, i64)>) -> Vec<(i64, i64, f64)> {
        self.data_cells(cluster).map(|((i, j), a)| (i, j, if scramble(i, j) == 1 { -a } else { a })).collect()
    }

    /// Tries to decode the payload of the latest fix's chart from all its
    /// cells seen so far.
    pub fn decode(&self) -> Option<Decoded> {
        let at = self.last?;
        let cluster = self.cluster();
        if !self.carries_payload(&cluster) {
            return None;
        }
        let mut eqs = self.equations(&cluster);
        eqs.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
        // Every length tried keeps a fifth of its equations spare.
        let max_k = (eqs.len() as f64 / 1.25) as usize;
        if max_k < MIN_BITS {
            return None;
        }
        let words = max_k.div_ceil(64);
        let rows: Vec<Vec<u64>> = eqs.iter().map(|&(i, j, _)| (0..words).map(|w| gword(i, j, w)).collect()).collect();
        let llr: Vec<f64> = eqs.iter().map(|e| e.2).collect();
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
                        let printed = Payload { bits: o.m[..bits.div_ceil(64)].to_vec(), k: bits };
                        return Some(Decoded { content, p_wrong: o.p_other, bits, at, printed });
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

/// Side (cells) of the blocks [`holding`] judges.
const HOLD: i64 = 5;
/// Fewest cells read for a block to be judged.
const HOLD_MIN: usize = 10;
/// Agreement (see [`holding`]) for a block next to the region to join it; a
/// block reaching only [`HOLD_WEAK`] joins once two of its neighbors are in.
const HOLD_STRONG: f64 = 0.4;
const HOLD_WEAK: f64 = 0.25;
/// Cells kept clear of the region's edge (see [`holding`]). On real scans
/// of puzzle pieces, 2 removed the most wrong evidence for the cells lost.
const HOLD_EDGE: i64 = 1;

/// Which of a fix's cells (address, position bit, read) lie where the fix
/// holds. Past a cut edge, on the table or on a neighboring piece, the
/// fix's lattice runs on over cells that are not its chart's, and their
/// reads, the same frame after frame, would add up to confident nonsense.
/// As [`crate::region`] does from the image, blocks whose reads agree with
/// the position code are grown into a region from the fix's block through
/// its neighbors. A block's agreement is Σ l·s / Σ |l| over its cells, `l`
/// the read's log-likelihood ratio and s = ±1 the position bit: about 0.6
/// on the chart (address cells alone are judged), about 0 ± 0.2 off it.
fn holding(cells: &[(i64, i64, bool, f64)], llr: &[f64], at: (i64, i64)) -> Vec<bool> {
    let block = |i: i64, j: i64| (i.div_euclid(HOLD), j.div_euclid(HOLD));
    // Per block: Σ l·s, Σ |l|, cells.
    let mut sum: HashMap<(i64, i64), (f64, f64, usize)> = HashMap::new();
    for (c, &l) in cells.iter().zip(llr) {
        let e = sum.entry(block(c.0, c.1)).or_default();
        e.0 += if c.2 { l } else { -l };
        e.1 += l.abs();
        e.2 += 1;
    }
    let passes = |b: &(i64, i64), min: f64| sum.get(b).is_some_and(|&(a, m, n)| n >= HOLD_MIN && a >= min * m);
    let start = block(at.0, at.1);
    let mut region = HashSet::new();
    if passes(&start, HOLD_WEAK) {
        region.insert(start);
        loop {
            let join: Vec<(i64, i64)> = sum
                .keys()
                .filter(|b| !region.contains(*b))
                .filter(|b| {
                    let near = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().filter(|d| region.contains(&(b.0 + d.0, b.1 + d.1))).count();
                    (near >= 1 && passes(b, HOLD_STRONG)) || (near >= 2 && passes(b, HOLD_WEAK))
                })
                .copied()
                .collect();
            if join.is_empty() {
                break;
            }
            region.extend(join);
        }
    }
    // Blocks straddle the region's edge, and the frame's edge reads worst
    // (the phase map drifts there): keep only cells at least HOLD_EDGE
    // cells inside both.
    let kept: HashSet<(i64, i64)> = cells.iter().filter(|c| region.contains(&block(c.0, c.1))).map(|c| (c.0, c.1)).collect();
    inner(&kept, cells)
}

/// Per cell: whether every cell within [`HOLD_EDGE`] of it is in `kept`.
fn inner(kept: &HashSet<(i64, i64)>, cells: &[(i64, i64, bool, f64)]) -> Vec<bool> {
    let r = HOLD_EDGE;
    cells.iter().map(|c| (-r..=r).all(|di| (-r..=r).all(|dj| kept.contains(&(c.0 + di, c.1 + dj))))).collect()
}

/// One frame's read channel. Each h-bit is read from one of two carriers,
/// and the two fade independently (motion blur along one hatch direction
/// wipes out that carrier, for one), so a read is v ≈ A1 + noise for h-bit
/// 1 and v ≈ −A0 + noise for h-bit 0, with A1 ≠ A0. The log-likelihood
/// ratio of h-bit 1 is then k·(v − t), t = (A1 − A0)/2 and
/// k = (A1 + A0)/σ²: when one carrier fades, the midpoint moves toward it.
struct Calibration {
    t: f64,
    k: f64,
}

impl Calibration {
    /// Estimated from a fix's cells (address, position bit, read): class
    /// medians and the pooled median absolute deviation, which flipped
    /// (payload) cells, a small share, barely move. None if the frame
    /// cannot tell the two classes apart.
    fn of(cells: &[(i64, i64, bool, f64)]) -> Option<Self> {
        let median = |mut v: Vec<f64>| {
            if v.is_empty() {
                return None;
            }
            let m = v.len() / 2;
            Some(*v.select_nth_unstable_by(m, f64::total_cmp).1)
        };
        let class = |b: bool| cells.iter().filter(|c| c.2 == b).map(|c| c.3).collect::<Vec<f64>>();
        let (m1, m0) = (median(class(true))?, median(class(false))?);
        let gap = m1 - m0;
        if gap.is_nan() || gap <= 0.0 {
            return None;
        }
        let mad = median(cells.iter().map(|c| (c.3 - if c.2 { m1 } else { m0 }).abs()).collect())?;
        let sigma = (1.4826 * mad).max(0.01 * gap);
        Some(Calibration { t: (m1 + m0) / 2.0, k: gap / (sigma * sigma) })
    }

    /// Log-likelihood ratio of h-bit 1 for read `v`, at most [`MAX_CELL_LLR`]
    /// either way.
    fn of_read(&self, v: f64) -> f64 {
        (self.k * (v - self.t)).clamp(-MAX_CELL_LLR, MAX_CELL_LLR)
    }
}

/// One frame's cells weighed from both carriers ([`carrier_llrs`]).
#[derive(Clone, Debug)]
pub struct CarrierLlrs {
    /// Per read, in order: the log-likelihood ratio of h-bit 1 under the
    /// two-carrier Gaussian model, before outliers ([`with_outliers`]); NaN
    /// where the cell cannot be weighed (too few neighbors, say).
    pub llr: Vec<f64>,
    /// The frame's outlier rate: the share of reads flipped outright,
    /// whatever the model says.
    pub eps: f64,
    /// The frame's channel: per carrier (1 then 2), its mean (in units of
    /// the local carrier strength) where present and where absent, and its
    /// noise scale (variance over the local quadrature variance).
    pub channel: [[f64; 3]; 2],
}

/// Neighborhood radius (cells) for a cell's local carrier strength and noise.
const LOCAL: i64 = 2;
/// Fewest neighbors measured for a cell to be weighed.
const LOCAL_MIN: usize = 8;
/// Fewest address cells of each bit for a frame to be calibrated.
const CAL_MIN: usize = 16;

/// Each cell's log-likelihood ratio of h-bit 1 from its two carriers
/// ([`CellRead::carriers`]), calibrated on the frame's own address cells.
///
/// Per cell, from its 5 × 5 neighborhood (itself left out): the noise
/// variance σ², the mean square of the quadrature parts (which hold no
/// signal), and the carrier strength A² (the in-phase parts' mean square
/// less their noise). The hatch line width, so the carrier, follows the
/// picture's tone, and A follows it; in units of A, a cell's in-phase
/// parts u1, u2 are a frame's few physical parameters:
/// u_c ≈ μ_c(present or absent) + noise of variance κ_c·σ²/A².
/// Carrier 1 is present for h-bit 1, carrier 2 for h-bit 0; blur along one
/// hatch direction fades that carrier alone, so each carrier has its own
/// means and scale, taken from the address cells (medians, so the few
/// wrong reads barely move them). The log-likelihood ratio is the sum of
/// the two carriers' Gaussian terms, each weighed by its separation over
/// its noise: a faint cell, a noisy one or one whose carrier has faded
/// counts for less.
///
/// Some reads are wrong outright, whatever the model says (a cell read
/// from its neighbor, glare): the frame's rate of them, eps, is the
/// likeliest given its inner address cells' log-likelihood ratios (with a
/// Jeffreys prior), so a frame bounds its reads' confidence at about
/// log((1 − eps)/eps) by what its own known cells show.
pub fn carrier_llrs(reads: &[CellRead], codes: &CodeSet) -> Option<CarrierLlrs> {
    let (px, py) = (codes.period_x() as i64, codes.period_y() as i64);
    let ok = |c: &CellRead| c.carriers.iter().all(|v| v.is_finite());
    let at: HashMap<(i64, i64), usize> = reads.iter().enumerate().filter(|(_, c)| ok(c)).map(|(k, c)| ((c.i, c.j), k)).collect();
    // Per read: (u1, u2, σ²/A²), or None.
    let norm: Vec<Option<(f64, f64, f64)>> = reads
        .iter()
        .map(|c| {
            if !ok(c) {
                return None;
            }
            let (mut q2, mut x2, mut n) = (0.0, 0.0, 0usize);
            for di in -LOCAL..=LOCAL {
                for dj in -LOCAL..=LOCAL {
                    if (di, dj) == (0, 0) {
                        continue;
                    }
                    if let Some(&k) = at.get(&(c.i + di, c.j + dj)) {
                        let z = reads[k].carriers.map(|v| v as f64);
                        q2 += z[1] * z[1] + z[3] * z[3];
                        x2 += z[0] * z[0] + z[2] * z[2];
                        n += 1;
                    }
                }
            }
            if n < LOCAL_MIN {
                return None;
            }
            let (q2, x2) = (q2 / n as f64, x2 / n as f64);
            // σ² per part; the two in-phase parts carry 2σ² of noise.
            let var = q2 / 2.0;
            let a2 = (x2 - 2.0 * var).max(0.1 * x2);
            if a2 <= 0.0 {
                return None;
            }
            let a = a2.sqrt();
            Some((c.carriers[0] as f64 / a, c.carriers[2] as f64 / a, var / a2))
        })
        .collect();
    let bit = |c: &CellRead| codes.position_bit(c.i.rem_euclid(px), c.j.rem_euclid(py)) == 1;
    // Calibrated on the address cells [`Reader::add_carriers`] keeps (every
    // neighbor read): the region's edge reads far worse, and its cells
    // would raise eps for the cells kept.
    let inside = |c: &CellRead| (-HOLD_EDGE..=HOLD_EDGE).all(|di| (-HOLD_EDGE..=HOLD_EDGE).all(|dj| at.contains_key(&(c.i + di, c.j + dj))));
    let known: Vec<(bool, (f64, f64, f64))> = reads
        .iter()
        .zip(&norm)
        .filter(|(c, _)| is_address(c.i.rem_euclid(px), c.j.rem_euclid(py)) && inside(c))
        .filter_map(|(c, n)| Some((bit(c), (*n)?)))
        .collect();
    let median = |mut v: Vec<f64>| -> Option<f64> {
        if v.is_empty() {
            return None;
        }
        let m = v.len() / 2;
        Some(*v.select_nth_unstable_by(m, f64::total_cmp).1)
    };
    let class = |b: bool, f: fn(&(f64, f64, f64)) -> f64| known.iter().filter(|k| k.0 == b).map(|k| f(&k.1)).collect::<Vec<f64>>();
    if class(true, |n| n.0).len() < CAL_MIN || class(false, |n| n.0).len() < CAL_MIN {
        return None;
    }
    // Means: carrier 1 present (h-bit 1) and absent, carrier 2 present
    // (h-bit 0) and absent.
    let (m1p, m1a) = (median(class(true, |n| n.0))?, median(class(false, |n| n.0))?);
    let (m2p, m2a) = (median(class(false, |n| n.1))?, median(class(true, |n| n.1))?);
    let mean = |b: bool, carrier: usize| match (carrier, b) {
        (0, true) => m1p,
        (0, false) => m1a,
        (_, false) => m2p,
        (_, true) => m2a,
    };
    // Noise scale per carrier: the median of r²/(σ²/A²) is 0.455 κ for a
    // Gaussian of variance κ·σ²/A².
    const MEDIAN_CHI2_1: f64 = 0.454_936;
    let scale = |carrier: usize| {
        median(
            known
                .iter()
                .map(|(b, n)| {
                    let u = if carrier == 0 { n.0 } else { n.1 };
                    (u - mean(*b, carrier)).powi(2) / n.2
                })
                .collect(),
        )
        .map(|m| (m / MEDIAN_CHI2_1).max(1e-3))
    };
    let (k1, k2) = (scale(0)?, scale(1)?);
    // A carrier whose means do not separate (faded or swapped) says nothing.
    let (d1, d2) = ((m1p - m1a).max(0.0), (m2p - m2a).max(0.0));
    if d1 + d2 <= 0.0 {
        return None;
    }
    let llr_of = |n: &(f64, f64, f64)| {
        let (u1, u2, s2) = *n;
        // Each carrier's Gaussian log-likelihood ratio, equal variances:
        // d·(u − midpoint)/variance, carrier 2 counting against h-bit 1.
        d1 * (u1 - (m1p + m1a) / 2.0) / (k1 * s2) - d2 * (u2 - (m2p + m2a) / 2.0) / (k2 * s2)
    };
    let llr: Vec<f64> = norm.iter().map(|n| n.as_ref().map_or(f64::NAN, llr_of)).collect();
    // Outlier rate: maximum a posteriori under a Beta(1/2, 1/2) prior, by
    // expectation-maximization over the address cells' ratios toward their
    // known bit, l: a read is an outlier with odds eps·e^(−l)/(1 − eps).
    let toward: Vec<f64> = known.iter().map(|(b, n)| if *b { llr_of(n) } else { -llr_of(n) }).collect();
    let mut eps: f64 = 0.01;
    for _ in 0..50 {
        let odds = ((1.0 - eps) / eps).ln();
        let w: f64 = toward.iter().map(|&l| 1.0 / (1.0 + (odds + l).min(700.0).exp())).sum();
        let next = (w + 0.5) / (toward.len() as f64 + 1.0);
        if (next - eps).abs() < 1e-7 {
            eps = next;
            break;
        }
        eps = next;
    }
    Some(CarrierLlrs { llr, eps: eps.min(0.5), channel: [[m1p, m1a, k1], [m2p, m2a, k2]] })
}

/// A read's log-likelihood ratio `l` once a share `eps` of reads are
/// flipped outright: log(((1 − eps)·e^l + eps)/((1 − eps) + eps·e^l)), at
/// most log((1 − eps)/eps) either way.
pub fn with_outliers(l: f64, eps: f64) -> f64 {
    if eps <= 0.0 {
        return l;
    }
    let (a, b) = ((1.0 - eps).ln(), eps.ln());
    log_sum_exp(&[a + l, b]) - log_sum_exp(&[a, b + l])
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
    let mut c = Cursor { m, t: 0, max: max_bits };
    let content = match c.num()? {
        TYPE_URL => {
            let prefix = if c.read(1)? == 1 { HTTPS } else { "" };
            Content::Url(format!("{prefix}{}", c.symbols()?))
        }
        TYPE_TEXT => Content::Text(String::from_utf8(c.bytes()?).ok()?),
        TYPE_MIME => Content::Mime { mime: c.symbols()?, data: c.bytes()? },
        TYPE_BINARY => Content::Binary(c.bytes()?),
        _ => return None,
    };
    let len = c.t;
    (c.read(CRC)? == crc16(m, len)).then_some((content, c.t))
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

    fn link(u: &str, view: usize) -> Result<Payload, String> {
        Payload::new(&Content::Url(u.into()), view)
    }

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 89 % 251) as u8).collect()
    }

    #[test]
    fn round_trip() {
        let contents = [
            Content::Url("https://example.com/moon".into()),
            Content::Url("mailto:moon@example.com".into()),
            Content::Url("http://www.Example.org/a?b=1&c=%20".into()),
            Content::Url("ftp://x.y/Ünï".into()),
            Content::Url("".into()),
            Content::Text("Ad Astra Per Astrolabe ✶".into()),
            Content::Text("".into()),
            Content::Mime { mime: "text/vcard".into(), data: b"BEGIN:VCARD".to_vec() },
            Content::Binary(vec![]),
            Content::Binary(data(1)),
            Content::Binary(data(1000)),
        ];
        for c in contents {
            let p = Payload::new(&c, 400).unwrap();
            assert_eq!(parse(&p.bits, p.k), Some((c.clone(), p.k)), "{c:?}");
            assert_eq!(parse(&p.bits, p.k - 1), None, "{c:?}, cut short");
        }
    }

    #[test]
    fn numbers_are_unbounded() {
        for (n, len) in [(0, 1), (1, 3), (2, 3), (3, 5), (254, 15), (255, 17), (65535, 33), (1 << 30, 61)] {
            let mut w = Writer::default();
            w.num(n);
            let mut c = Cursor { m: &w.bits, t: 0, max: usize::MAX };
            assert_eq!((c.num(), c.t, w.n), (Some(n), len, len));
        }
    }

    #[test]
    fn https_takes_one_bit() {
        // "https://x.y" costs no more than "x.y", spelled out.
        let (https, bare) = (link("https://x.y", 28).unwrap(), link("x.y", 28).unwrap());
        assert_eq!(https.k, bare.k);
        assert_eq!(parse(&bare.bits, bare.k).map(|r| r.0), Some(Content::Url("x.y".into())));
        // The scheme in any case reads back as https://.
        let p = link("HTTPS://example.com/Moon", 28).unwrap();
        assert_eq!(parse(&p.bits, p.k).map(|r| r.0), Some(Content::Url("https://example.com/Moon".into())));
    }

    #[test]
    fn fits_view() {
        // 123 bits: 210 equations, 279 cells, a 17-cell view.
        assert!(link("https://example.com/moon", 17).is_ok());
        assert!(link("https://example.com/moon", 16).is_err());
    }

    #[test]
    fn address_cells_keep_the_code() {
        let p = link("https://example.com/moon", 28).unwrap();
        let (mut data, mut flipped) = (0, 0);
        for j in 0..64 {
            for i in 0..64 {
                if is_address(i, j) {
                    assert_eq!(p.flip(i, j), 0);
                } else {
                    data += 1;
                    flipped += p.flip(i, j) as usize;
                }
            }
        }
        assert_eq!(data, 64 * 64 * 3 / 4);
        // Data cells: as often flipped as not.
        assert!((flipped as f64 / data as f64 - 0.5).abs() < 0.05, "{flipped} of {data}");
    }

    /// What a reader decodes from `frames` simulated frames of a chart
    /// carrying `payload` (or none), the cells it saw, and the time the
    /// decode took. The frames sweep the chart back and forth in rows, 22
    /// cells apart, as a hand might.
    fn read_frames(payload: Option<Payload>, frames: usize, seed: u64) -> (Option<Decoded>, usize, std::time::Duration) {
        // A decoder reads a chart with data cells on its address cells.
        let (codes, plain) = match payload {
            Some(p) => (CodeSet::chart().with_payload(p), CodeSet::chart().splitting()),
            None => (CodeSet::chart(), CodeSet::chart()),
        };
        let mut rng = Rng::new(seed);
        let c = (rng.f64() * 2048.0, rng.f64() * 2048.0);
        let mut r = Reader::default();
        for at in sweep(c, frames) {
            if let Some(fix) = shoot(&codes, &plain, at, &mut rng) {
                r.add(&fix, &plain);
            }
        }
        let t = std::time::Instant::now();
        (r.decode(), r.cells(), t.elapsed())
    }

    /// `frames` frame centers from `c`, a serpentine over a square grid 22
    /// cells apart.
    fn sweep(c: (f64, f64), frames: usize) -> Vec<(f64, f64)> {
        let cols = (frames as f64).sqrt().ceil() as usize;
        (0..frames)
            .map(|f| {
                let (row, col) = (f / cols, f % cols);
                let col = if row % 2 == 0 { col } else { cols - 1 - col };
                (c.0 + 22.0 * col as f64, c.1 + 22.0 * row as f64)
            })
            .collect()
    }

    /// A simulated frame centered on chart cell `at` of the chart `codes`
    /// prints, decoded against the position code `plain` (on address cells
    /// alone, for a chart with data cells).
    fn shoot(codes: &CodeSet, plain: &CodeSet, at: (f64, f64), rng: &mut Rng) -> Option<Fix> {
        let cam = CameraModel { width: 288, height: 288, px_per_cell: 10.0, angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
        let tone = |i: i64, j: i64| 0.45 + 0.25 * ((i as f32 * 0.11).sin() * (j as f32 * 0.07).cos());
        let s = shoot_chart(codes, &tone, at, &PrintModel::default(), &cam, rng);
        let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
        decode_chart(&img, plain, &DecodeParams::default()).ok()
    }

    /// Once its payload is known, a chart with data cells still fixes by
    /// the full search (not only by tracking), anywhere on it.
    #[test]
    fn fixes_with_payload_known() {
        let codes = CodeSet::chart().with_payload(link("https://example.com/moon", 28).unwrap());
        let mut rng = Rng::new(77);
        let mut ok = 0;
        for k in 0..6 {
            let at = (300.0 + 37.0 * k as f64, 500.0 + 23.0 * k as f64);
            if let Some(f) = shoot(&codes, &codes, at, &mut rng) {
                assert!((f.x - at.0).abs() < 2.0 && (f.y - at.1).abs() < 2.0, "{k}: {:?} for {at:?}", (f.x, f.y));
                ok += 1;
            }
        }
        assert!(ok >= 5, "{ok} of 6");
    }

    /// Two charts scanned by turns, a plain one and, hundreds of cells away,
    /// one with a link: evidence stays, each chart reads as its own, and a
    /// payload found is kept for its chart.
    #[test]
    fn reads_each_chart_apart() {
        let url = "https://example.com/moon";
        let plain = CodeSet::chart();
        let split = CodeSet::chart().splitting();
        let linked = CodeSet::chart().with_payload(link(url, 80).unwrap());
        let mut rng = Rng::new(901);
        let mut r = Reader::default();
        let mut last_linked = None;
        for (k, at) in sweep((300.0, 300.0), 6).into_iter().enumerate() {
            if let Some(fix) = shoot(&linked, &split, at, &mut rng) {
                r.add(&fix, &split);
                last_linked = Some(fix);
            }
            if let Some(fix) = shoot(&plain, &plain, (900.0 + 20.0 * k as f64, 900.0), &mut rng) {
                r.add(&fix, &plain);
            }
        }
        // The latest fix is on the plain chart.
        assert!(r.decode().is_none());
        r.add(last_linked.as_ref().unwrap(), &split);
        let d = r.decode().expect("the linked chart's frames, read together");
        assert_eq!(d.content, Content::Url(url.into()));
        r.keep(d);
        assert!(r.found().is_some());
        let fix = shoot(&plain, &plain, (950.0, 950.0), &mut rng).unwrap();
        r.add(&fix, &plain);
        assert!(r.found().is_none());
    }

    /// A link too big for the decode window, read from one simulated
    /// 45-cell frame: from every cell where the fix holds (as the app's map
    /// paints them), not from the window alone.
    #[test]
    fn reads_whole_frame() {
        use crate::region::{verified_region, RegionParams};
        let url = "https://example.com/jeffbreidenbach/astrolabe/data/cells/read/from/every/cell/where/the/fix/holds/not/the/window";
        let plain = CodeSet::chart().splitting();
        let codes = CodeSet::chart().with_payload(link(url, 40).unwrap());
        let (mut ok, n) = (0, 4);
        for seed in 0..n {
            let mut rng = Rng::new(700 + seed);
            let at = (rng.f64() * 2048.0, rng.f64() * 2048.0);
            let cam = CameraModel { width: 450, height: 450, px_per_cell: 10.0, angle: rng.f64() * std::f64::consts::TAU, ..Default::default() };
            let s = shoot_chart(&codes, &|_, _| 0.45, at, &PrintModel::default(), &cam, &mut rng);
            let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
            let Ok(fix) = decode_chart(&img, &plain, &DecodeParams::default()) else { continue };
            let mut window = Reader::default();
            window.add(&fix, &plain);
            assert!(window.decode().is_none(), "seed {seed}: the window alone holds too few cells");
            let (w, h) = (s.width, s.height);
            let px = |x: usize, y: usize| -> [f64; 3] { std::array::from_fn(|k| s.rgb[3 * (y.min(h - 1) * w + x.min(w - 1)) + k] as f64) };
            let sample = |x: f64, y: f64| -> [f64; 3] {
                let (x0, y0) = (x.max(0.0) as usize, y.max(0.0) as usize);
                let (tx, ty) = (x.max(0.0) - x0 as f64, y.max(0.0) - y0 as f64);
                let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
                std::array::from_fn(|k| (a[k] * (1.0 - tx) + b[k] * tx) * (1.0 - ty) + (c[k] * (1.0 - tx) + d[k] * tx) * ty)
            };
            let region = verified_region(w, h, sample, &fix.h, &plain, fix.x, fix.y, &RegionParams::default());
            let mut r = Reader::default();
            let added = r.add_carriers((fix.x, fix.y), &region.cell_carriers(), &plain);
            let d = r.decode();
            eprintln!("seed {seed}: window {} cells, region {added} cells, {:?}", fix.soft.len(), d.as_ref().map(|d| d.p_wrong));
            if let Some(d) = d {
                assert_eq!(d.content, Content::Url(url.into()), "seed {seed}");
                ok += 1;
            }
        }
        assert!(ok >= n - 1, "{ok} of {n}");
    }

    /// The outlier bound: unchanged without outliers, odd, and at most
    /// log((1 − eps)/eps).
    #[test]
    fn outliers_bound_reads() {
        assert_eq!(with_outliers(3.0, 0.0), 3.0);
        for eps in [1e-4f64, 1e-2, 0.2] {
            let cap = ((1.0 - eps) / eps).ln();
            for l in [0.5, 4.0, 40.0, 4000.0] {
                let v = with_outliers(l, eps);
                assert!(v > 0.0 && v <= l + 1e-12 && v <= cap + 1e-9, "{l} {eps} {v}");
                assert!((with_outliers(-l, eps) + v).abs() < 1e-9);
            }
            assert!((with_outliers(4000.0, eps) - cap).abs() < 1e-9);
        }
    }

    /// On a simulated frame the carrier model's reads are right where it
    /// is confident, its outlier rate small, and both carriers present.
    #[test]
    fn carrier_model_on_a_frame() {
        use crate::region::{verified_region, RegionParams};
        let codes = CodeSet::chart();
        let mut rng = Rng::new(31);
        let cam = CameraModel { width: 400, height: 400, px_per_cell: 10.0, angle: 0.4, ..Default::default() };
        let s = shoot_chart(&codes, &|_, _| 0.45, (500.0, 800.0), &PrintModel::default(), &cam, &mut rng);
        let img = Image::darkness_from_rgb8(s.width, s.height, &s.rgb);
        let fix = decode_chart(&img, &codes, &DecodeParams::default()).unwrap();
        let (w, h) = (s.width, s.height);
        let sample = |x: f64, y: f64| -> [f64; 3] {
            let (x, y) = (x.clamp(0.0, (w - 1) as f64) as usize, y.clamp(0.0, (h - 1) as f64) as usize);
            std::array::from_fn(|k| s.rgb[3 * (y * w + x) + k] as f64)
        };
        let reads = verified_region(w, h, sample, &fix.h, &codes, fix.x, fix.y, &RegionParams::default()).cell_carriers();
        let m = carrier_llrs(&reads, &codes).unwrap();
        let (px, py) = (codes.period_x() as i64, codes.period_y() as i64);
        let (mut n, mut wrong) = (0, 0);
        for (c, &l) in reads.iter().zip(&m.llr) {
            if l.is_finite() && l.abs() > 6.0 {
                n += 1;
                wrong += ((l > 0.0) != (codes.position_bit(c.i.rem_euclid(px), c.j.rem_euclid(py)) == 1)) as usize;
            }
        }
        eprintln!("{} reads, {n} confident, {wrong} wrong, eps {:.4}, channel {:?}", reads.len(), m.eps, m.channel);
        assert!(n > reads.len() / 2 && wrong * 200 <= n, "{wrong} of {n}");
        assert!(m.eps < 0.01);
        assert!(m.channel.iter().all(|c| c[0] > c[1] + 0.3));
    }

    /// A URL read back from single simulated frames of a chart printed for
    /// the decoder's window.
    #[test]
    fn reads_url_from_one_frame() {
        let url = "https://example.com/moon";
        let n = 8;
        let mut ok = 0;
        for seed in 0..n {
            let (d, cells, t) = read_frames(Some(link(url, WINDOW as usize).unwrap()), 1, seed + 300);
            eprintln!("seed {seed}: {cells} cells, decode {t:?}, {:?}", d.as_ref().map(|d| d.p_wrong));
            if let Some(d) = d {
                assert_eq!(d.content, Content::Url(url.into()), "seed {seed}");
                ok += 1;
            }
        }
        assert!(ok >= n - 1, "{ok} of {n}");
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
        let data = data(64);
        let mut ok = 0;
        for seed in 0..3 {
            let (d, cells, _) = read_frames(Some(Payload::new(&Content::Binary(data.clone()), 60).unwrap()), 9, seed + 1100);
            eprintln!("seed {seed}: {cells} cells, {:?}", d.as_ref().map(|d| (d.p_wrong, d.bits)));
            if let Some(d) = d {
                assert_eq!(d.content, Content::Binary(data.clone()), "seed {seed}");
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
            let data = data(n);
            // Frames enough for 1.5 times the cells the encoder plans for
            // (484 new cells a frame).
            let content = Content::Binary(data);
            let k = Payload::new(&content, 10_000).unwrap().k;
            let need = SPARE * k as f64 / SPLIT_DATA;
            let p = Payload::new(&content, need.sqrt().ceil() as usize).unwrap();
            let frames = (need * 1.5 / 484.0).ceil() as usize;
            let (d, cells, t) = read_frames(Some(p), frames, 1300 + n as u64);
            let ok = d.is_some_and(|d| d.content == content);
            eprintln!("{n} bytes ({k} bits): {frames} frames, {cells} cells, read {ok}, decode {t:?}");
        }
    }
}
