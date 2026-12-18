//! Data payloads (experimental): a message printed into a chart's data
//! cells, read back from any part of the chart.
//!
//! A quarter of the cells, the address cells ([`is_address`]), hold the
//! position code alone. Every other cell, a data cell, holds its position
//! bit XOR the parity of a few bits of the message, which the cell's
//! address chooses (a sparse code: [`SparseCode`]), XORed with a
//! scrambling bit keyed the same way. Every region of the chart carries
//! equations about the whole message, so any large enough view (one puzzle
//! piece, say) reads it, and views add up.
//!
//! Nothing travels outside the message. A decoder gets the fix (from the
//! address cells alone, until the payload is known), whose cells say how
//! each one agrees with the position code ([`Fix::soft`]); decides by
//! likelihood whether the data cells carry a payload; turns each data cell
//! into a soft equation; and solves for the message: short ones by
//! ordered-statistics decoding, long ones by belief propagation. The
//! message is padded with zeros to a span, one of a fixed series of
//! lengths, and nothing marks which: the decoder tries each span the cells
//! could hold (see [`Reader::decode`]).
//!
//! Message bits, in order: type, then by type (as NFC records are typed)
//! - 0, link: an https link, without its [`HTTPS`], as characters;
//! - 1, binary: bytes with no stated meaning;
//! - 2, text: UTF-8 bytes;
//!
//! then CRC-16 of all of the above. Bytes state no type: common formats
//! (PNG, JPEG, PDF, ...) say what they are in their first bytes, and text
//! formats (vCard, iCalendar) are text. Numbers (the type, and every count)
//! are Elias gamma codes of n + 1, 2⌊log2(n + 1)⌋ + 1 bits: a link's type
//! takes 1 bit, binary's and text's 3, any later ones 5 or more, and no
//! count is out of range. Characters are a count, then each one's HPACK
//! Huffman code ([`LINK_CODES`]); bytes a count, then 8 bits each.
//!
//! A link is https only, and holds only the characters RFC 3986 allows
//! ([`check_url`]), when written and when read: no other scheme, and no
//! control, space, non-ASCII or look-alike character, can make a link show
//! one thing and open another. Other links (mailto:, tel:, ...) are text.

use crate::codes::CodeSet;
use crate::decode::Fix;
use crate::region::CellRead;
use std::collections::{HashMap, HashSet};

/// EXPERIMENT. Seed of the data cells' parity vectors and scrambling bits.
const SEED: u64 = 5;
/// Period (cells, both axes) of the address cells' pattern.
pub const SPLIT_PERIOD: i64 = 8;
/// Share of cells that are data cells.
pub const SPLIT_DATA: f64 = 0.75;

/// Whether cell (i, j) (absolute address) is an address cell:
/// (j − 3i) mod 8 is 0 or 3. Each column has one on an even row
/// and one on an odd row per period, so it reads both bits of its
/// interleaved symbol (as each row does), and the pattern is the same along
/// (1, 3), so a fix's phase leaves only 8 placements of it. Of the 25%
/// patterns, it keeps windows furthest apart: read on address cells alone,
/// as far as in a random code of that length (minimum distance 63 in a
/// 28 x 28 window, against about 62).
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

/// What a fix found against the whole position code says about its chart
/// ([`chart_kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKind {
    /// Every cell follows the position code: a chart without data cells.
    Plain,
    /// The address cells follow the position code and the data cells do
    /// not: a chart with data cells, and the address cells alone confirm
    /// the fix. Read it, and its payload, against its address cells
    /// ([`CodeSet::splitting`]).
    DataCells,
    /// A chart with data cells, whose address cells alone do not confirm
    /// the fix: search again on the address cells.
    Unconfirmed,
}

/// Whether the chart under `fix`, found against the whole position code
/// (`codes` neither splitting nor carrying a payload), has data cells.
///
/// On a chart with data cells, three in four cells agree with the position
/// code only by chance, so a fix against the whole code scores about a
/// quarter of a plain chart's: often too little to accept, but sometimes
/// enough, and then the fix is right but its reader would judge every
/// cell against the position code. At the fix's own address its cells
/// tell the two kinds apart, with no search: on a plain chart data cells
/// agree with the code as well as address cells do; on a chart with data
/// cells, not at all. A chart with data cells is then confirmed if its
/// address cells alone are strong enough to accept the fix (`p`'s least
/// strength).
pub fn chart_kind(fix: &Fix, codes: &CodeSet, p: &crate::decode::DecodeParams) -> ChartKind {
    let (px, py) = (codes.period_x() as i64, codes.period_y() as i64);
    // Per kind of cell (address, data): agreement with the position code,
    // read size, and read energy.
    let mut sums = [[0.0f64; 3]; 2];
    for &(i, j, v) in &fix.soft {
        let (i, j, v) = (i.rem_euclid(px), j.rem_euclid(py), v as f64);
        let s = &mut sums[!is_address(i, j) as usize];
        s[0] += if codes.position_bit(i, j) == 1 { v } else { -v };
        s[1] += v.abs();
        s[2] += v * v;
    }
    let [addr, data] = sums;
    // Mean agreement per unit read: about equal for both kinds on a plain
    // chart; about 0 for data cells on a chart with them.
    let (ra, rd) = (addr[0] / addr[1].max(1e-12), data[0] / data[1].max(1e-12));
    if rd >= 0.5 * ra {
        return ChartKind::Plain;
    }
    if addr[0] / addr[2].sqrt().max(1e-12) >= p.min_strength {
        ChartKind::DataCells
    } else {
        ChartKind::Unconfirmed
    }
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
/// Every link's scheme, left out of the message.
pub const HTTPS: &str = "https://";
/// A link's characters, exactly RFC 3986's, and their codes: the HPACK
/// Huffman code (RFC 7541, Appendix B) for each, written first bit first,
/// 5–13 bits. A code for any other character makes a link malformed.
/// (character, code, bits), shortest first.
pub const LINK_CODES: [(u8, u32, u8); 85] = [
    (b'0', 0x0, 5), (b'1', 0x1, 5), (b'2', 0x2, 5), (b'a', 0x3, 5), (b'c', 0x4, 5), (b'e', 0x5, 5),
    (b'i', 0x6, 5), (b'o', 0x7, 5), (b's', 0x8, 5), (b't', 0x9, 5), (b'%', 0x15, 6), (b'-', 0x16, 6),
    (b'.', 0x17, 6), (b'/', 0x18, 6), (b'3', 0x19, 6), (b'4', 0x1a, 6), (b'5', 0x1b, 6), (b'6', 0x1c, 6),
    (b'7', 0x1d, 6), (b'8', 0x1e, 6), (b'9', 0x1f, 6), (b'=', 0x20, 6), (b'A', 0x21, 6), (b'_', 0x22, 6),
    (b'b', 0x23, 6), (b'd', 0x24, 6), (b'f', 0x25, 6), (b'g', 0x26, 6), (b'h', 0x27, 6), (b'l', 0x28, 6),
    (b'm', 0x29, 6), (b'n', 0x2a, 6), (b'p', 0x2b, 6), (b'r', 0x2c, 6), (b'u', 0x2d, 6), (b':', 0x5c, 7),
    (b'B', 0x5d, 7), (b'C', 0x5e, 7), (b'D', 0x5f, 7), (b'E', 0x60, 7), (b'F', 0x61, 7), (b'G', 0x62, 7),
    (b'H', 0x63, 7), (b'I', 0x64, 7), (b'J', 0x65, 7), (b'K', 0x66, 7), (b'L', 0x67, 7), (b'M', 0x68, 7),
    (b'N', 0x69, 7), (b'O', 0x6a, 7), (b'P', 0x6b, 7), (b'Q', 0x6c, 7), (b'R', 0x6d, 7), (b'S', 0x6e, 7),
    (b'T', 0x6f, 7), (b'U', 0x70, 7), (b'V', 0x71, 7), (b'W', 0x72, 7), (b'Y', 0x73, 7), (b'j', 0x74, 7),
    (b'k', 0x75, 7), (b'q', 0x76, 7), (b'v', 0x77, 7), (b'w', 0x78, 7), (b'x', 0x79, 7), (b'y', 0x7a, 7),
    (b'z', 0x7b, 7), (b'&', 0xf8, 8), (b'*', 0xf9, 8), (b',', 0xfa, 8), (b';', 0xfb, 8), (b'X', 0xfc, 8),
    (b'Z', 0xfd, 8), (b'!', 0x3f8, 10), (b'(', 0x3fa, 10), (b')', 0x3fb, 10), (b'?', 0x3fc, 10), (b'\'', 0x7fa, 11),
    (b'+', 0x7fb, 11), (b'#', 0xffa, 12), (b'$', 0x1ff9, 13), (b'@', 0x1ffa, 13), (b'[', 0x1ffb, 13), (b']', 0x1ffc, 13),
    (b'~', 0x1ffd, 13),
];
/// The longest code in [`LINK_CODES`].
const LINK_CODE_MAX: u8 = 13;
const TYPE_URL: usize = 0;
const TYPE_BINARY: usize = 1;
const TYPE_TEXT: usize = 2;
const CRC: usize = 16;
/// The shortest message: empty bytes or text (type, count, CRC).
const MIN_BITS: usize = 3 + 1 + CRC;

/// A message as bits.
#[derive(Clone, Debug, PartialEq)]
pub struct Payload {
    bits: Vec<u64>,
    k: usize,
    /// The span: `k` padded to the next span ([`span_for`]).
    span: usize,
    /// The intermediate bits: the message, zeros to the span, the
    /// precode's parities ([`SparseCode::encode`]).
    inter: Vec<u64>,
}

fn mix(a: u64, b: u64, c: u64) -> u64 {
    let mut x = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ c.wrapping_mul(0x1656_67B1_9E37_79F9) ^ 0x6173_7472_6F6C_6162;
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^ (x >> 33)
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

    /// A count, then each character's code ([`LINK_CODES`]), first bit
    /// first. `s` has passed [`check_url`].
    fn chars(&mut self, s: &str) {
        self.num(s.len());
        for b in s.bytes() {
            let &(_, code, len) = LINK_CODES.iter().find(|e| e.0 == b).expect("checked link");
            for t in (0..len).rev() {
                self.put((code >> t) as u64 & 1, 1);
            }
        }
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

    /// [`Writer::chars`]'s characters; none if a code is not in
    /// [`LINK_CODES`].
    fn chars(&mut self) -> Option<String> {
        let n = self.num()?;
        // Every code is at least 5 bits.
        if self.t + 5 * n > self.max {
            return None;
        }
        let mut s = String::with_capacity(n);
        for _ in 0..n {
            let (mut code, mut len) = (0u32, 0u8);
            let c = loop {
                code = code << 1 | self.read(1)? as u32;
                len += 1;
                if let Some(e) = LINK_CODES.iter().find(|e| e.1 == code && e.2 == len) {
                    break e.0;
                }
                if len == LINK_CODE_MAX {
                    return None;
                }
            };
            s.push(c as char);
        }
        Some(s)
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

/// Whether `url` holds only what RFC 3986 allows in a URI: ASCII letters,
/// digits, `-._~:/?#[]@!$&'()*+,;=`, and `%` followed by two hex digits.
/// Anything else (spaces, controls, non-ASCII) must be percent-encoded, and
/// a non-ASCII host name written in its `xn--` form. Only the characters
/// are checked, not the scheme or the structure.
pub fn check_url(url: &str) -> Result<(), String> {
    let b = url.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b'%' {
            if !(b.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)) {
                return Err(format!("link has '%' not followed by two hex digits at byte {i}"));
            }
        } else if !LINK_CODES.iter().any(|e| e.0 == c) {
            // Every earlier byte is ASCII, so `i` starts a character.
            let ch = url[i..].chars().next().map_or_else(String::new, |ch| format!("{ch:?}"));
            return Err(format!(
                "link has {ch} at byte {i}: links take RFC 3986 characters only; percent-encode others, and write a non-ASCII host name in its xn-- form"
            ));
        }
    }
    Ok(())
}

impl Payload {
    /// The payload of `content`, or why a link cannot be one: not https,
    /// empty, or not RFC 3986 ([`check_url`]).
    pub fn new(content: &Content) -> Result<Self, String> {
        let mut w = Writer::default();
        match content {
            Content::Url(url) => {
                check_url(url)?;
                if !url.get(..HTTPS.len()).is_some_and(|p| p.eq_ignore_ascii_case(HTTPS)) {
                    return Err(format!("links start with {HTTPS}; other links go in as text"));
                }
                // An empty link (18 bits) would also be shorter than any
                // message the decoder looks for ([`MIN_BITS`]).
                if url.len() == HTTPS.len() {
                    return Err(format!("the link is empty after {HTTPS}"));
                }
                w.num(TYPE_URL);
                w.chars(&url[HTTPS.len()..]);
            }
            Content::Text(text) => {
                w.num(TYPE_TEXT);
                w.bytes(text.as_bytes());
            }
            Content::Binary(data) => {
                w.num(TYPE_BINARY);
                w.bytes(data);
            }
        }
        let c = crc16(&w.bits, w.n);
        w.put(c, CRC);
        Ok(Payload::of_bits(&w.bits, w.n))
    }

    /// The payload whose message is the first `k` bits of `m`.
    fn of_bits(m: &[u64], k: usize) -> Self {
        let mut bits = m[..k.div_ceil(64)].to_vec();
        if !k.is_multiple_of(64) {
            bits[k / 64] &= (1 << (k % 64)) - 1;
        }
        let span = span_for(k);
        let inter = SparseCode::new(span).encode(&bits);
        Payload { bits, k, span, inter }
    }

    /// Message length, bits.
    pub fn len_bits(&self) -> usize {
        self.k
    }

    /// Cells a reader must see ([`SPARE`] equations per bit).
    pub fn cells(&self) -> usize {
        (SPARE * self.k as f64 / SPLIT_DATA).ceil() as usize
    }

    /// Side (cells) of the smallest square view that reads the payload.
    pub fn view(&self) -> usize {
        (self.cells() as f64).sqrt().ceil() as usize
    }

    /// How the payload is printed, in words.
    pub fn describe(&self) -> String {
        format!("data cells, {:.0}% of cells, sparse code over {} bits", 100.0 * SPLIT_DATA, self.span)
    }

    /// 1 where cell (i, j) (address within the code's period) is printed
    /// opposite to its position bit: never on an address cell; on a data
    /// cell, the parity of its intermediate bits, scrambled.
    pub fn flip(&self, i: i64, j: i64) -> u8 {
        if is_address(i, j) {
            return 0;
        }
        let mut nb = [0u32; MAX_DEGREE];
        let d = SparseCode::new(self.span).neighbors(i, j, &mut nb);
        nb[..d].iter().fold(scramble(i, j), |p, &v| p ^ get(&self.inter, v as usize) as u8)
    }
}

/// What a payload says.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// A link.
    Url(String),
    /// Text.
    Text(String),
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
        let cells: Vec<(i64, i64, bool, f64)> =
            reads.iter().map(|c| (c.i, c.j, codes.position_bit(c.i.rem_euclid(px), c.j.rem_euclid(py)) == 1, 0.0)).collect();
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
        let cells: Vec<(i64, i64, bool, f64)> =
            soft.iter().map(|&(i, j, v)| (i, j, codes.position_bit(i.rem_euclid(px), j.rem_euclid(py)) == 1, v as f64)).collect();
        // Only the address cells surely follow the position code (the chart
        // may have data cells): the read channel is calibrated on them, and
        // only they judge where the fix holds.
        let known = |c: &(i64, i64, bool, f64)| is_address(c.0.rem_euclid(px), c.1.rem_euclid(py));
        let addr: Vec<(i64, i64, bool, f64)> = cells.iter().filter(|c| known(c)).copied().collect();
        let Some(llr) = Calibration::of(&addr) else { return 0 };
        let keep = if verified {
            inner(&cells.iter().map(|c| (c.0, c.1)).collect(), &cells)
        } else {
            holding(
                &cells,
                &cells.iter().map(|c| if known(c) { llr.of_read(c.3) } else { 0.0 }).collect::<Vec<f64>>(),
                (at.0.round() as i64, at.1.round() as i64),
            )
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
        self.acc.iter().filter(move |(&(i, j), _)| !is_address(i, j) && cluster.contains(&(i.div_euclid(TILE), j.div_euclid(TILE)))).map(|(&c, &a)| (c, a))
    }

    /// Soft equations, one per data cell: (cell, log-likelihood ratio of
    /// parity 0), its agreement with the position bit signed by its
    /// scrambling bit.
    fn equations(&self, cluster: &HashSet<(i64, i64)>) -> Vec<(i64, i64, f64)> {
        self.data_cells(cluster).map(|((i, j), a)| (i, j, if scramble(i, j) == 1 { -a } else { a })).collect()
    }

    /// Tries to decode the payload of the latest fix's chart from all its
    /// cells seen so far. Spans long enough for belief propagation are
    /// looked for first, by their cycles and peeling; failing those, every
    /// shorter span the cells could hold is solved, shortest first: below
    /// the message's span, the equations are inconsistent; at any other
    /// above it, they are too; at its own, they are consistent and the
    /// message's header and CRC check.
    pub fn decode(&self) -> Option<Decoded> {
        let at = self.last?;
        let cluster = self.cluster();
        if !self.carries_payload(&cluster) {
            return None;
        }
        let mut eqs = self.equations(&cluster);
        eqs.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
        // Every span tried keeps a fifth of its equations spare (the
        // precode's checks, exact, count apart).
        let candidates = spans(MIN_BITS, (eqs.len() as f64 / 1.25) as usize);
        let (short, long): (Vec<usize>, Vec<usize>) = candidates.iter().partition(|&&s| s < BP_SPAN);
        if !long.is_empty() {
            match decode_long(&eqs, &long, at) {
                Long::Read(d) => return Some(d),
                // A long message shows: shorter spans would only cost time.
                Long::Shown(shown) => return shown.into_iter().filter(|&s| s <= OSD_SPAN).find_map(|s| decode_span(&eqs, s, at)),
                Long::None => {}
            }
        }
        short.into_iter().find_map(|s| decode_span(&eqs, s, at))
    }
}

// ---------------------------------------------------------------------------
// The sparse code. Each data cell is the parity of a few intermediate bits,
// which its address chooses (an LT code, as in Raptor codes). The
// intermediate bits are the message, padded with zeros to its span (one of
// [`SPANS_PER_OCTAVE`] lengths per octave), then the parities of a sparse
// precode, which mends the few bits that no cell (or no reliable cell)
// covers. Short messages are solved by elimination (ordered-statistics
// decoding), long ones by belief propagation on the soft reads, in time
// linear in the cells.
//
// Nothing marks the span. For a long message, a reader finds it by testing
// each span the cells could hold: under the right one, cells' parities
// agree with what other cells imply (around cycles of cells of one or two
// bits, or by peeling); under any other, about half disagree. A short one
// is found by solving each span in turn.
// ---------------------------------------------------------------------------

/// Spans per octave: a message is padded with zeros to the next span.
const SPANS_PER_OCTAVE: f64 = 32.0;
/// Precode parities: this share of the span, and this many more.
const PRECODE_SHARE: f64 = 0.03;
const PRECODE_MIN: usize = 16;
/// Precode checks each message bit joins.
const PRECODE_DEGREE: usize = 3;
/// Cells' degree distribution: (degree, probability). Shokrollahi's for
/// Raptor codes (IEEE Trans. Inf. Theory 52(6), 2006, table I, k = 65536).
const DEGREES: [(usize, f64); 10] =
    [(1, 0.007969), (2, 0.493570), (3, 0.166220), (4, 0.072646), (5, 0.082558), (8, 0.056058), (9, 0.037229), (19, 0.055590), (65, 0.025023), (66, 0.003135)];
const MAX_DEGREE: usize = 66;
/// Cap on one data cell's log-likelihood ratio (nats) for the sparse decoder.
const MAX_EQ_LLR: f64 = 12.0;
/// A span is decoded if its cycles ([`span_score`]) or its peeling
/// ([`Graph::peel_score`]) score at least this (about normal under a wrong
/// span: a false one in 10⁹ spans tried).
const MIN_SPAN_Z: f64 = 6.0;
/// Failing that, the best span is decoded if its two scores sum to this.
const MIN_WEAK_Z: f64 = 4.0;
/// Spans peeled, best cycle scores ([`span_score`]) first.
const SPANS_TRIED: usize = 8;
/// Sweeps of belief propagation a message that checks is given to firm up.
const FIRM: usize = 4;
/// Belief propagation's iterations, at most.
const MAX_ITERATIONS: usize = 200;

/// Span `g`: 2^(g / [`SPANS_PER_OCTAVE`]), rounded up.
fn span_of(g: u32) -> usize {
    2f64.powf(g as f64 / SPANS_PER_OCTAVE).ceil() as usize
}

/// The shortest span holding `k` bits.
fn span_for(k: usize) -> usize {
    let mut g = ((k.max(2) as f64).log2() * SPANS_PER_OCTAVE).floor() as u32;
    g = g.saturating_sub(1);
    while span_of(g) < k {
        g += 1;
    }
    span_of(g)
}

/// The spans from `lo` to `hi` bits.
fn spans(lo: usize, hi: usize) -> Vec<usize> {
    let mut v = Vec::new();
    let mut s = span_for(lo);
    while s <= hi {
        v.push(s);
        s = span_for(s + 1);
    }
    v
}

/// `h` scaled to 0..n.
#[inline]
fn below(h: u64, n: usize) -> usize {
    ((h as u128 * n as u128) >> 64) as usize
}

/// The sparse code over a span of `s` bits: intermediate bits are the span,
/// then `p` precode parities.
#[derive(Clone, Copy, Debug)]
struct SparseCode {
    s: usize,
    p: usize,
}

impl SparseCode {
    fn new(s: usize) -> Self {
        SparseCode { s, p: (s as f64 * PRECODE_SHARE).ceil() as usize + PRECODE_MIN }
    }

    /// Intermediate bits.
    fn n(&self) -> usize {
        self.s + self.p
    }

    /// Data cell (i, j)'s degree, whatever the span.
    fn degree(i: i64, j: i64) -> usize {
        let u = (mix(i as u64, j as u64, SEED << 48 | 0xFFFF_FF00) >> 11) as f64 / (1u64 << 53) as f64;
        let mut c = 0.0;
        for &(d, p) in &DEGREES {
            c += p;
            if u < c {
                return d;
            }
        }
        DEGREES[DEGREES.len() - 1].0
    }

    /// Data cell (i, j)'s intermediate bits, distinct, into `out`; returns
    /// how many.
    fn neighbors(&self, i: i64, j: i64, out: &mut [u32; MAX_DEGREE]) -> usize {
        self.neighbors_of(i, j, Self::degree(i, j).min(self.n()), out)
    }

    /// [`SparseCode::neighbors`] of a cell whose degree `d` is known.
    fn neighbors_of(&self, i: i64, j: i64, d: usize, out: &mut [u32; MAX_DEGREE]) -> usize {
        let n = self.n();
        let mut c = 0u64;
        let mut k = 0;
        while k < d {
            let t = below(mix(i as u64, j as u64, SEED << 48 | (n as u64) << 16 | c), n) as u32;
            c += 1;
            if !out[..k].contains(&t) {
                out[k] = t;
                k += 1;
            }
        }
        d
    }

    /// The precode checks message bit `t` joins, distinct.
    fn checks(&self, t: usize) -> [u32; PRECODE_DEGREE] {
        let mut out = [0u32; PRECODE_DEGREE];
        let mut c = 0u64;
        let mut k = 0;
        while k < PRECODE_DEGREE {
            let x = below(mix(t as u64, self.s as u64, SEED << 48 | 0xF000_0000 | c), self.p) as u32;
            c += 1;
            if !out[..k].contains(&x) {
                out[k] = x;
                k += 1;
            }
        }
        out
    }

    /// The intermediate bits of message `m` (zeros past its end).
    fn encode(&self, m: &[u64]) -> Vec<u64> {
        let n = self.n();
        let mut x = vec![0u64; n.div_ceil(64)];
        for t in 0..self.s {
            if get(m, t) == 1 {
                x[t / 64] |= 1 << (t % 64);
                for c in self.checks(t) {
                    let q = self.s + c as usize;
                    x[q / 64] ^= 1 << (q % 64);
                }
            }
        }
        x
    }
}

/// Union-find with parities: node → (parent, parity to parent).
struct Parities {
    up: Vec<u32>,
    par: Vec<u8>,
}

impl Parities {
    fn reset(&mut self, n: usize) {
        self.up.clear();
        self.up.extend(0..n as u32);
        self.par.clear();
        self.par.resize(n, 0);
    }

    /// x's root, and x's parity relative to it.
    fn find(&mut self, x: u32) -> (u32, u8) {
        let (mut r, mut acc) = (x, 0u8);
        while self.up[r as usize] != r {
            acc ^= self.par[r as usize];
            r = self.up[r as usize];
        }
        let (mut y, mut a) = (x, acc);
        while self.up[y as usize] != y {
            let (next, q) = (self.up[y as usize], self.par[y as usize]);
            self.up[y as usize] = r;
            self.par[y as usize] = a;
            a ^= q;
            y = next;
        }
        (r, acc)
    }
}

/// Matched-filter score of soft parity checks: Σ x / √(Σ x²), x the
/// product of a check's predicted and observed correlations. About normal
/// when the predictions are unrelated to the observations.
#[derive(Default)]
struct Agreement {
    sum: f64,
    sq: f64,
}

impl Agreement {
    fn add(&mut self, x: f64) {
        self.sum += x;
        self.sq += x * x;
    }

    fn z(&self) -> f64 {
        if self.sq > 0.0 {
            self.sum / self.sq.sqrt()
        } else {
            0.0
        }
    }
}

/// Weight of agreement ([`Agreement::sq`]) at which a span test stops: z
/// can reach 30.
const ENOUGH: f64 = 900.0;

/// How well `code`'s span explains the cells of degree 1 and 2 (address,
/// degree and tanh(llr / 2) of parity 0, most reliable first): each one
/// either joins two groups of bits, fixing their parity, or closes a cycle
/// whose parities agree or not, weighted by the cell's reliability
/// ([`Agreement`]; the cycle's other cells, taken earlier, are more
/// reliable). Under a wrong span, the score is about normal.
fn span_score(code: &SparseCode, low: &[(i64, i64, u8, f32)], uf: &mut Parities) -> f64 {
    let ground = code.n() as u32;
    uf.reset(code.n() + 1);
    let mut agreement = Agreement::default();
    let mut nb = [0u32; MAX_DEGREE];
    for &(i, j, d, te) in low {
        let d = code.neighbors_of(i, j, d as usize, &mut nb);
        let (a, b) = (nb[0], if d == 2 { nb[1] } else { ground });
        let bit = (te < 0.0) as u8;
        let ((ra, pa), (rb, pb)) = (uf.find(a), uf.find(b));
        if ra == rb {
            agreement.add(if pa ^ pb == bit { te.abs() as f64 } else { -te.abs() as f64 });
            if agreement.sq >= ENOUGH {
                break;
            }
        } else {
            uf.up[ra as usize] = rb;
            uf.par[ra as usize] = pa ^ pb ^ bit;
        }
    }
    agreement.z()
}

/// Soft parity equations as a factor graph: per check, its intermediate
/// bits and tanh(llr / 2) of its parity being 0 (1 for a precode check).
struct Graph {
    ptr: Vec<u32>,
    var: Vec<u32>,
    t: Vec<f64>,
    n: usize,
}

impl Graph {
    fn new(code: &SparseCode, eqs: &[(i64, i64, f64)]) -> Self {
        let mut g = Graph { ptr: vec![0], var: Vec::new(), t: Vec::new(), n: code.n() };
        let mut nb = [0u32; MAX_DEGREE];
        for &(i, j, l) in eqs {
            let d = code.neighbors(i, j, &mut nb);
            g.var.extend_from_slice(&nb[..d]);
            g.ptr.push(g.var.len() as u32);
            g.t.push((l / 2.0).tanh());
        }
        let mut members: Vec<Vec<u32>> = vec![Vec::new(); code.p];
        for t in 0..code.s {
            for c in code.checks(t) {
                members[c as usize].push(t as u32);
            }
        }
        for (c, m) in members.into_iter().enumerate() {
            g.var.extend(m);
            g.var.push((code.s + c) as u32);
            g.ptr.push(g.var.len() as u32);
            g.t.push(1.0);
        }
        g
    }

    /// How well the graph's span explains its equations, by peeling: an
    /// equation with one bit left unresolved resolves it, the most reliable
    /// resolution first (a resolved bit's reliability is the product of its
    /// equation's and the other bits'). An equation whose bits all resolve
    /// through others agrees with them or not ([`Agreement`]). Under a wrong
    /// span, the score is about normal.
    fn peel_score(&self) -> f64 {
        use std::collections::BinaryHeap;
        let checks = self.t.len();
        // Bits' equations.
        let mut vptr = vec![0u32; self.n + 1];
        for &v in &self.var {
            vptr[v as usize + 1] += 1;
        }
        for v in 0..self.n {
            vptr[v + 1] += vptr[v];
        }
        let mut fill = vptr.clone();
        let mut vchk = vec![0u32; self.var.len()];
        for c in 0..checks {
            for e in self.ptr[c]..self.ptr[c + 1] {
                let v = self.var[e as usize] as usize;
                vchk[fill[v] as usize] = c as u32;
                fill[v] += 1;
            }
        }
        // Per equation: bits unresolved, and the product of its own tanh
        // and the resolved bits' signed reliabilities (its prediction for
        // the rest).
        let mut deg: Vec<u32> = (0..checks).map(|c| self.ptr[c + 1] - self.ptr[c]).collect();
        let mut pred: Vec<f32> = self.t.iter().map(|&x| x as f32).collect();
        let mut resolved = vec![false; self.n];
        let key = |p: f32| p.abs().to_bits();
        let mut heap: BinaryHeap<(u32, u32)> = (0..checks).filter(|&c| deg[c] == 1).map(|c| (key(pred[c]), c as u32)).collect();
        let mut agreement = Agreement::default();
        while let Some((_, c)) = heap.pop() {
            let c = c as usize;
            if deg[c] != 1 {
                continue;
            }
            let Some(v) = (self.ptr[c]..self.ptr[c + 1]).map(|e| self.var[e as usize] as usize).find(|&v| !resolved[v]) else { continue };
            // E[(−1)^v] as this equation and the bits resolved so far imply.
            let x = pred[c];
            resolved[v] = true;
            deg[c] = 0;
            for &c2 in &vchk[vptr[v] as usize..vptr[v + 1] as usize] {
                let c2 = c2 as usize;
                if c2 == c || deg[c2] == 0 {
                    continue;
                }
                pred[c2] *= x;
                deg[c2] -= 1;
                if deg[c2] == 0 {
                    // pred = t_c2 · Π E[(−1)^u]: agreement, weighted.
                    agreement.add(pred[c2] as f64);
                } else if deg[c2] == 1 {
                    heap.push((key(pred[c2]), c2 as u32));
                }
            }
            if agreement.sq >= ENOUGH {
                break;
            }
        }
        agreement.z()
    }

    /// Belief propagation (sum-product), layered: each check in turn takes
    /// its bits' latest beliefs and updates them at once, which converges in
    /// about half the sweeps of flooding. After each sweep, calls `done`
    /// with the hard decisions and the bits' log-likelihood ratios of 0; stops when it returns true, when the
    /// count of weak bits has not fallen for a while, or after `max` sweeps.
    fn propagate(&self, max: usize, done: &mut dyn FnMut(&[u64], &[f32]) -> bool) -> Vec<f32> {
        // Stops once the count of weak bits has not fallen for STALL sweeps.
        const STALL: usize = 8;
        // |tanh| below 1 by at least this: messages of at most about 2 atanh(1 − 1e-7) ≈ 16.
        const EDGE: f32 = 1e-7;
        let mut c2v = vec![0f32; self.var.len()];
        let mut total = vec![0f32; self.n];
        let t: Vec<f32> = self.t.iter().map(|&x| x as f32).collect();
        let (mut v2c, mut th, mut ext): (Vec<f32>, Vec<f32>, Vec<f32>) = (Vec::new(), Vec::new(), Vec::new());
        let (mut weakest, mut since) = (usize::MAX, 0);
        for _ in 0..max {
            for c in 0..t.len() {
                let (a, b) = (self.ptr[c] as usize, self.ptr[c + 1] as usize);
                let vars = &self.var[a..b];
                v2c.clear();
                v2c.extend(vars.iter().zip(&c2v[a..b]).map(|(&v, &m)| total[v as usize] - m));
                th.clear();
                th.extend(v2c.iter().map(|&x| (0.5 * x).tanh()));
                // Products excluding each edge: prefix products, then suffix.
                ext.clear();
                let mut p = t[c];
                for &x in &th {
                    ext.push(p);
                    p *= x;
                }
                let mut s = 1.0f32;
                for k in (0..th.len()).rev() {
                    ext[k] *= s;
                    s *= th[k];
                }
                for (k, &v) in vars.iter().enumerate() {
                    let x = ext[k].clamp(-1.0 + EDGE, 1.0 - EDGE);
                    let m = ((1.0 + x) / (1.0 - x)).ln();
                    c2v[a + k] = m;
                    total[v as usize] = v2c[k] + m;
                }
            }
            let mut h = vec![0u64; self.n.div_ceil(64)];
            for (i, &l) in total.iter().enumerate() {
                if l < 0.0 {
                    h[i / 64] |= 1 << (i % 64);
                }
            }
            if done(&h, &total) {
                break;
            }
            let weak = total.iter().filter(|l| l.abs() < 4.0).count();
            if weak < weakest {
                (weakest, since) = (weak, 0);
            } else {
                since += 1;
                if since == STALL {
                    break;
                }
            }
        }
        total
    }
}

/// Spans from this length up are found by their cycles and peeling
/// ([`decode_long`]) and decoded by belief propagation; shorter ones by
/// ordered-statistics decoding, each span tried in turn ([`decode_span`]),
/// which is cheap at these lengths and reads from fewer cells.
const BP_SPAN: usize = 512;
/// Longest span ordered-statistics decoding takes on: past this, its cost
/// (cubic in the span) is too much for a phone.
const OSD_SPAN: usize = 1023;
/// Log-likelihood ratio (nats) given the precode's checks, which always hold.
const CHECK_LLR: f64 = 30.0;

/// Decodes span `s` by ordered-statistics decoding over its intermediate
/// bits: the precode's checks, exact, and the most reliable of `eqs`
/// (data cells as soft equations, most reliable first).
fn decode_span(eqs: &[(i64, i64, f64)], s: usize, at: (i64, i64)) -> Option<Decoded> {
    let code = SparseCode::new(s);
    let n = code.n();
    let w = n.div_ceil(64);
    let flip = |r: &mut [u64], v: usize| r[v / 64] ^= 1 << (v % 64);
    let mut rows: Vec<Vec<u64>> = (0..code.p)
        .map(|c| {
            let mut r = vec![0u64; w];
            flip(&mut r, s + c);
            r
        })
        .collect();
    for t in 0..s {
        for c in code.checks(t) {
            flip(&mut rows[c as usize], t);
        }
    }
    let mut llr = vec![CHECK_LLR; code.p];
    // A solve uses enough of the most reliable equations for a fifth to
    // spare and no more: its cost follows the span, not the evidence.
    let mut nb = [0u32; MAX_DEGREE];
    for &(i, j, l) in eqs.iter().take((2 * n + 64).saturating_sub(code.p)) {
        let d = code.neighbors(i, j, &mut nb);
        let mut r = vec![0u64; w];
        for &v in &nb[..d] {
            flip(&mut r, v as usize);
        }
        rows.push(r);
        llr.push(l);
    }
    let o = osd(&rows, &llr, n, 40).filter(|o| o.cost < 0.25 * o.free && o.p_other < MAX_P_WRONG)?;
    let (content, bits) = parse(&o.m, s)?;
    if !(bits..s).all(|t| get(&o.m, t) == 0) {
        return None;
    }
    Some(Decoded { content, p_wrong: o.p_other, bits, at, printed: Payload::of_bits(&o.m, bits) })
}

/// What [`decode_long`] found.
enum Long {
    Read(Decoded),
    /// The cells show a long message's span (these, likeliest first), but
    /// belief propagation does not read it yet.
    Shown(Vec<usize>),
    None,
}

/// Looks for a message of one of the spans `candidates` (at least
/// [`BP_SPAN`]) among `eqs` (most reliable first) and decodes it by belief
/// propagation.
fn decode_long(eqs: &[(i64, i64, f64)], candidates: &[usize], at: (i64, i64)) -> Long {
    // SPARSE_DEBUG: what the decoder tries, on standard error.
    let debug = std::env::var("SPARSE_DEBUG").is_ok();
    let eqs: Vec<(i64, i64, f64)> = eqs.iter().map(|&(i, j, l)| (i, j, l.clamp(-MAX_EQ_LLR, MAX_EQ_LLR))).collect();
    // The span: every one the cells could hold, scored by the cycles of
    // their cells of degree 1 and 2 (cheap; telling with many cells or
    // noisy reads), longest first, as a reader adding cells finds the span
    // among the longest the cells allow. A span the cycles show is decoded
    // at once; failing those, the best few are peeled (telling near the
    // fewest cells that decode, if reads are clean).
    let t0 = std::time::Instant::now();
    let low: Vec<(i64, i64, u8, f32)> = eqs
        .iter()
        .filter_map(|&(i, j, l)| {
            let d = SparseCode::degree(i, j);
            (d <= 2).then_some((i, j, d as u8, (l / 2.0).tanh() as f32))
        })
        .collect();
    let mut uf = Parities { up: Vec::new(), par: Vec::new() };
    let solve = |s: usize, graph: &Graph| -> Option<Decoded> {
        let t = std::time::Instant::now();
        let mut found = None;
        let (mut sweeps, mut good) = (0, 0);
        graph.propagate(MAX_ITERATIONS, &mut |x, llr| {
            sweeps += 1;
            let Some((content, bits)) = parse(x, s).filter(|&(_, bits)| (bits..s).all(|t| get(x, t) == 0)) else {
                (found, good) = (None, 0);
                return false;
            };
            // How likely BP's beliefs make some bit of the message wrong.
            // Once the message checks, beliefs firm up for a few sweeps more.
            let p_wrong: f64 = llr[..bits].iter().map(|&l| 1.0 / (1.0 + (l.abs() as f64).exp())).sum();
            found = Some((content, bits, p_wrong, x.to_vec()));
            good += 1;
            p_wrong < MAX_P_WRONG || good == FIRM
        });
        if debug {
            eprintln!("span {s}: {} edges, {sweeps} sweeps, {:?}, read {}", graph.var.len(), t.elapsed(), found.is_some());
        }
        let (content, bits, p_wrong, m) = found?;
        Some(Decoded { content, p_wrong, bits, at, printed: Payload::of_bits(&m, bits) })
    };
    let mut scored: Vec<(f64, usize)> = Vec::new();
    let mut shown = Vec::new();
    for &s in candidates.iter().rev() {
        let z = span_score(&SparseCode::new(s), &low, &mut uf);
        scored.push((z, s));
        if z >= MIN_SPAN_Z {
            if debug {
                eprintln!("span {s}: cycles z {z:.1} after {:?}", t0.elapsed());
            }
            if let Some(d) = solve(s, &Graph::new(&SparseCode::new(s), &eqs)) {
                return Long::Read(d);
            }
            shown.push(s);
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    if debug {
        eprintln!("{} equations, {} spans scored in {:?}, best {:?}", eqs.len(), scored.len(), t0.elapsed(), &scored[..scored.len().min(3)]);
    }
    let mut weak: Option<(f64, usize, Graph)> = None;
    for &(z, s) in scored.iter().take(SPANS_TRIED).filter(|c| c.0 < MIN_SPAN_Z) {
        let graph = Graph::new(&SparseCode::new(s), &eqs);
        let pz = graph.peel_score();
        if debug {
            eprintln!("span {s}: cycles z {z:.1}, peeling z {pz:.1}");
        }
        if pz >= MIN_SPAN_Z {
            if let Some(d) = solve(s, &graph) {
                return Long::Read(d);
            }
            shown.push(s);
        } else if z + pz >= MIN_WEAK_Z && weak.as_ref().is_none_or(|w| z + pz > w.0) {
            weak = Some((z + pz, s, graph));
        }
    }
    // Failing those, the span the two tests together favor, if they favor
    // one somewhat.
    if let Some((_, s, graph)) = weak {
        if let Some(d) = solve(s, &graph) {
            return Long::Read(d);
        }
    }
    if shown.is_empty() {
        Long::None
    } else {
        Long::Shown(shown)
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
            let url = format!("{HTTPS}{}", c.chars()?);
            check_url(&url).ok()?;
            Content::Url(url)
        }
        TYPE_TEXT => Content::Text(String::from_utf8(c.bytes()?).ok()?),
        TYPE_BINARY => Content::Binary(c.bytes()?),
        _ => return None,
    };
    let len = c.t;
    let good = c.read(CRC)? == crc16(m, len);
    #[cfg(test)]
    if NO_CRC.load(std::sync::atomic::Ordering::Relaxed) {
        return Some((content, c.t));
    }
    good.then_some((content, c.t))
}

/// Tests: parse ignores the CRC (to see what it alone catches).
#[cfg(test)]
static NO_CRC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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
    use crate::chart::{decode_chart, shoot_chart};
    use crate::codes::Rng;
    use crate::decode::{DecodeParams, Image};
    use crate::sim::{CameraModel, PrintModel};

    /// A fix's window of `side` cells at (300, 700): reads of strength `a`
    /// plus unit noise, data cells flipped at random if `data`; and, if
    /// `wrong`, read at another address.
    fn window_fix(side: i64, a: f32, data: bool, wrong: bool, rng: &mut Rng) -> Fix {
        let codes = CodeSet::chart();
        let mut soft = Vec::new();
        for j in 700..700 + side {
            for i in 300..300 + side {
                let (si, sj) = if wrong { (i + 917, j + 41) } else { (i, j) };
                let mut s = if codes.position_bit(si, sj) == 1 { a } else { -a };
                if data && !is_address(si, sj) && rng.bit() == 1 {
                    s = -s;
                }
                soft.push((i, j, s + rng.gauss() as f32));
            }
        }
        Fix {
            x: 300.0,
            y: 700.0,
            angle: 0.0,
            cell_px: 10.0,
            confidence: 3.0,
            strength: 7.0,
            cells: soft.len(),
            h: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            soft,
            whole: false,
        }
    }

    #[test]
    fn chart_kind_from_the_fix() {
        let (codes, p, mut rng) = (CodeSet::chart(), DecodeParams::default(), Rng::new(3));
        for _ in 0..20 {
            assert_eq!(chart_kind(&window_fix(28, 1.0, false, false, &mut rng), &codes, &p), ChartKind::Plain);
            assert_eq!(chart_kind(&window_fix(28, 1.0, true, false, &mut rng), &codes, &p), ChartKind::DataCells);
            // Too few address cells, or the wrong address, confirm nothing.
            assert_eq!(chart_kind(&window_fix(12, 0.5, true, false, &mut rng), &codes, &p), ChartKind::Unconfirmed);
            assert_ne!(chart_kind(&window_fix(28, 1.0, true, true, &mut rng), &codes, &p), ChartKind::DataCells);
        }
    }

    fn link(u: &str) -> Payload {
        Payload::new(&Content::Url(u.into())).unwrap()
    }

    /// Every message the encoder makes is one the decoder looks for: none
    /// shorter than MIN_BITS, so no empty link.
    #[test]
    fn shortest_messages() {
        assert!(Payload::new(&Content::Url("https://".into())).is_err());
        assert!(Payload::new(&Content::Url("HTTPS://".into())).is_err());
        for c in [Content::Url("https://Z".into()), Content::Text("".into()), Content::Binary(vec![])] {
            assert!(Payload::new(&c).unwrap().k >= MIN_BITS, "{c:?}");
        }
    }

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 89 % 251) as u8).collect()
    }

    #[test]
    fn round_trip() {
        let contents = [
            Content::Url("https://example.com/moon".into()),
            Content::Url("https://example.com/Moon".into()),
            Content::Url("https://www.Example.org/a?b=1&c=%20".into()),
            Content::Url("https://x.y/%C3%9Cn%c3%af~[]".into()),
            Content::Url("https://Z".into()),
            Content::Text("Ad Astra Per Astrolabel ✶".into()),
            Content::Text("".into()),
            Content::Text("BEGIN:VCARD".into()),
            Content::Binary(vec![]),
            Content::Binary(data(1)),
            Content::Binary(data(1000)),
        ];
        for c in contents {
            let p = Payload::new(&c).unwrap();
            assert_eq!(parse(&p.bits, p.k), Some((c.clone(), p.k)), "{c:?}");
            assert_eq!(parse(&p.bits, p.k - 1), None, "{c:?}, cut short");
        }
    }

    #[test]
    fn links_take_rfc3986_only() {
        for ok in ["https://example.com/a?b=1&c=%20#x", "mailto:moon@example.com", "http://[::1]:80/~a_b", "%41%c3%bc", ""] {
            assert!(check_url(ok).is_ok(), "{ok}");
        }
        // Space, control, non-ASCII, right-to-left override, look-alike
        // letters, and a broken percent escape.
        for bad in ["mailto:moon@example.com", "http://example.com", "example.com", "", "https:/", "https://a b", "https://a\x1b]8;;", "https://münchen.de", "https://a\u{202e}gpj.exe", "https://pаypal.com", "https://a/%", "https://a/%g1", "https://a/%4", "a\"b", "a<b", "a{b}", "a|b", "a^b", "a`b"] {
            assert!(Payload::new(&Content::Url(bad.into())).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn link_codes_are_rfc3986_and_hpack() {
        // RFC 3986's characters, once each; prefix-free; RFC 7541's code
        // for 'a' and '~'.
        let mut cs: Vec<u8> = LINK_CODES.iter().map(|e| e.0).collect();
        cs.sort();
        cs.dedup();
        assert_eq!(cs.len(), 85);
        assert!(cs.iter().all(|&c| c.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&c)));
        for a in &LINK_CODES {
            for b in &LINK_CODES {
                assert!(a.0 == b.0 || !(a.2 <= b.2 && b.1 >> (b.2 - a.2) == a.1), "{} prefixes {}", a.0 as char, b.0 as char);
            }
        }
        assert!(LINK_CODES.contains(&(b'a', 0x3, 5)) && LINK_CODES.contains(&(b'~', 0x1ffd, 13)));
    }

    #[test]
    fn other_codes_are_malformed() {
        // "https://" then 'a' and a second code: '1' reads; space (RFC 7541
        // 0x14, 6 bits), '"' (0x3f9, 10) and 13 ones (part of a longer
        // code) do not.
        for (code, len, ok) in [(0x1u32, 5u8, true), (0x14, 6, false), (0x3f9, 10, false), (0x1fff, 13, false)] {
            let mut w = Writer::default();
            w.num(TYPE_URL);
            w.num(2);
            for (c, l) in [(0x3, 5), (code, len)] {
                for t in (0..l).rev() {
                    w.put((c >> t) as u64 & 1, 1);
                }
            }
            let c = crc16(&w.bits, w.n);
            w.put(c, CRC);
            let r = parse(&w.bits, w.n).map(|r| r.0);
            assert_eq!(r, ok.then(|| Content::Url("https://a1".into())), "code {code:#x}");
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
    fn link_bits() {
        // Type 1, count 7, codes 84, CRC 16.
        assert_eq!(link("https://bit.ly/4AP1D99").k, 108);
        // Type 1, count 11, codes 207, CRC 16.
        assert_eq!(link("https://github.com/jeffbreidenbach/astrolabel").k, 235);
        // The scheme in any case reads back as https://.
        let p = link("HTTPS://example.com/Moon");
        assert_eq!(parse(&p.bits, p.k).map(|r| r.0), Some(Content::Url("https://example.com/Moon".into())));
    }

    #[test]
    fn view_follows_message() {
        // 116 bits: 198 equations, 263 cells, a 17-cell view.
        assert_eq!((link("https://example.com/moon").cells(), link("https://example.com/moon").view()), (263, 17));
    }

    #[test]
    fn address_cells_keep_the_code() {
        let p = link("https://example.com/moon");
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
        let codes = CodeSet::chart().with_payload(link("https://example.com/moon"));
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
        let linked = CodeSet::chart().with_payload(link(url));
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
        let codes = CodeSet::chart().with_payload(link(url));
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
            let (d, cells, t) = read_frames(Some(link(url)), 1, seed + 300);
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
            let (d, cells, _) = read_frames(Some(Payload::new(&Content::Binary(data.clone())).unwrap()), 9, seed + 1100);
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
            let p = Payload::new(&content).unwrap();
            let (k, need) = (p.k, p.cells() as f64);
            let frames = (need * 1.5 / 484.0).ceil() as usize;
            let (d, cells, t) = read_frames(Some(p), frames, 1300 + n as u64);
            let ok = d.is_some_and(|d| d.content == content);
            eprintln!("{n} bytes ({k} bits): {frames} frames, {cells} cells, read {ok}, decode {t:?}");
        }
    }

    /// The whole decoder (span search included) on a real channel: one
    /// paint's data cells nearest its center, with their carrier-model
    /// LLRs (toward the right bit) carried onto a payload's cells.
    /// CHANNEL=<per-paint data cells: u32 n, then n x (i32 i, j, wi, wj, f32
    /// llr)> URL=<link> TEXT=<text> RATIOS=1.3,1.5 (data cells per message
    /// bit) SUM=s (each patch summed with the next s − 1 paints' reads).
    #[test]
    #[ignore]
    #[allow(clippy::type_complexity)]
    fn replay_channel() {
        let b = std::fs::read(std::env::var("CHANNEL").unwrap()).unwrap();
        let mut paints: Vec<Vec<(i32, i32, i64, i64, f64)>> = Vec::new();
        let mut p = 0;
        let i32_at = |q: usize| i32::from_le_bytes(b[q..q + 4].try_into().unwrap());
        while p < b.len() {
            let n = u32::from_le_bytes(b[p..p + 4].try_into().unwrap()) as usize;
            p += 4;
            paints.push(
                (0..n)
                    .map(|k| {
                        let q = p + 20 * k;
                        (
                            i32_at(q),
                            i32_at(q + 4),
                            i32_at(q + 8) as i64,
                            i32_at(q + 12) as i64,
                            f32::from_le_bytes(b[q + 16..q + 20].try_into().unwrap()) as f64,
                        )
                    })
                    .collect(),
            );
            p += 20 * n;
        }
        let content = match (std::env::var("URL"), std::env::var("TEXT")) {
            (Ok(u), _) => Content::Url(u),
            (_, Ok(t)) => Content::Text(t),
            _ => Content::Url("https://bit.ly/4AP1D99".into()),
        };
        let payload = Payload::new(&content).unwrap();
        let k = payload.len_bits();
        let sum: usize = std::env::var("SUM").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        let ratios: Vec<f64> = std::env::var("RATIOS").unwrap_or("1.2,1.3,1.4,1.5,1.7,2.0".into()).split(',').map(|t| t.parse().unwrap()).collect();
        for ratio in ratios {
            let n_cells = (ratio * k as f64).ceil() as usize;
            let (mut ok, mut wrong, mut tried) = (0, 0, 0);
            let (mut t_ok, mut t_fail) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
            for (pi, cells) in paints.iter().enumerate() {
                if cells.len() < n_cells {
                    continue;
                }
                let (ci, cj) =
                    (cells.iter().map(|c| c.0 as f64).sum::<f64>() / cells.len() as f64, cells.iter().map(|c| c.1 as f64).sum::<f64>() / cells.len() as f64);
                let d2 = |c: &(i32, i32, i64, i64, f64)| (c.0 as f64 - ci).powi(2) + (c.1 as f64 - cj).powi(2);
                let mut near = cells.clone();
                near.sort_by(|a, b| d2(a).total_cmp(&d2(b)));
                near.truncate(n_cells);
                for later in paints.iter().skip(pi + 1).take(sum - 1) {
                    let at: HashMap<(i64, i64), f64> = later.iter().map(|c| ((c.2, c.3), c.4)).collect();
                    near.iter_mut().for_each(|c| c.4 += at.get(&(c.2, c.3)).copied().unwrap_or(0.0));
                }
                let mut r = Reader { period: (2048, 2048), last: Some((near[0].2, near[0].3)), ..Default::default() };
                for &(_, _, i, j, a) in &near {
                    r.acc.insert((i, j), if payload.flip(i, j) == 1 { -a } else { a });
                    r.tiles.insert((i.div_euclid(TILE), j.div_euclid(TILE)));
                }
                tried += 1;
                let t = std::time::Instant::now();
                match r.decode() {
                    Some(d) if d.content == content => {
                        ok += 1;
                        t_ok += t.elapsed();
                    }
                    Some(_) => wrong += 1,
                    None => t_fail += t.elapsed(),
                }
            }
            eprintln!(
                "{k} bits, {ratio:.2} cells/bit ({n_cells} cells), sum {sum}: read {ok} of {tried} ({:.1}%), wrong {wrong}; decode {:?} when read, {:?} when not",
                100.0 * ok as f64 / tried.max(1) as f64,
                t_ok / ok.max(1) as u32,
                t_fail / (tried - ok - wrong).max(1) as u32
            );
        }
    }

    /// A phone scan of a printed payload chart, paint by paint: v3 cell log
    /// records (LOG) from time AFTER (ms since the epoch) on. Prints, per
    /// puzzle piece (PIECES=x0,y0,side: 3 x 3 pieces of `side` cells from
    /// (x0, y0)), the paints whose fix lies on it and how many of them read
    /// the payload alone, and the paint at which the piece's paints summed
    /// first read it.
    #[test]
    #[ignore]
    fn replay_log() {
        let b = std::fs::read(std::env::var("LOG").unwrap()).unwrap();
        let after: u64 = std::env::var("AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let pieces: Vec<f64> = std::env::var("PIECES").unwrap_or("300,1200,26.33".into()).split(',').map(|t| t.parse().unwrap()).collect();
        let codes = CodeSet::chart();
        let mut recs: Vec<((f64, f64), Vec<CellRead>)> = Vec::new();
        let mut p = 0;
        let u16_at = |p: usize| u16::from_le_bytes([b[p], b[p + 1]]);
        let f32_at = |q: usize| f32::from_le_bytes(b[q..q + 4].try_into().unwrap());
        while p + 8 <= b.len() && &b[p..p + 4] == b"ACEL" {
            let (ver, nv) = (u16_at(p + 4), u16_at(p + 6) as usize);
            p += 8;
            let vals: Vec<f64> = (0..nv).map(|k| f64::from_le_bytes(b[p + 8 * k..p + 8 * k + 8].try_into().unwrap())).collect();
            p += 8 * nv;
            let t = u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
            let bi = i64::from_le_bytes(b[p + 8..p + 16].try_into().unwrap());
            let bj = i64::from_le_bytes(b[p + 16..p + 24].try_into().unwrap());
            let n = u32::from_le_bytes(b[p + 24..p + 28].try_into().unwrap()) as usize;
            p += 28;
            let per = if ver >= 3 { 5 } else { 1 };
            let sz = 4 + 4 * per;
            if ver >= 3 && t >= after {
                let cells = (0..n)
                    .map(|k| {
                        let q = p + sz * k;
                        let (i, j) = (bi + i16::from_le_bytes([b[q], b[q + 1]]) as i64, bj + i16::from_le_bytes([b[q + 2], b[q + 3]]) as i64);
                        CellRead { i, j, dir: f32_at(q + 4), carriers: std::array::from_fn(|t| f32_at(q + 8 + 4 * t)) }
                    })
                    .collect();
                recs.push(((vals[0], vals[1]), cells));
            }
            p += sz * n;
        }
        let piece = |at: (f64, f64)| -> Option<usize> {
            let (c, r) = (((at.0 - pieces[0]) / pieces[2]).floor(), ((at.1 - pieces[1]) / pieces[2]).floor());
            ((0.0..3.0).contains(&c) && (0.0..3.0).contains(&r)).then_some(r as usize * 3 + c as usize)
        };
        eprintln!("{} paints", recs.len());
        let mut summed: Vec<Reader> = vec![Reader::default(); 9];
        let mut stats = [(0usize, 0usize, None::<usize>, 0usize, std::time::Duration::ZERO); 9];
        let (mut wrong, mut off) = (0, 0);
        for (at, cells) in &recs {
            let Some(k) = piece(*at) else {
                off += 1;
                continue;
            };
            let mut one = Reader::default();
            let kept = one.add_carriers(*at, cells, &codes);
            summed[k].add_carriers(*at, cells, &codes);
            let st = &mut stats[k];
            st.0 += 1;
            st.3 += kept;
            let t = std::time::Instant::now();
            match one.decode() {
                Some(d) if d.content == Content::Url("https://bit.ly/4AP1D99".into()) => st.1 += 1,
                Some(_) => wrong += 1,
                None => {}
            }
            st.4 += t.elapsed();
            if st.2.is_none() && summed[k].decode().is_some() {
                st.2 = Some(st.0);
            }
        }
        for (k, st) in stats.iter().enumerate() {
            eprintln!(
                "piece {k}: {} paints, {} cells kept per paint, read alone by {} ({:.0}%), summed read at paint {:?}, decode {:?} per paint",
                st.0,
                st.3 / st.0.max(1),
                st.1,
                100.0 * st.1 as f64 / st.0.max(1) as f64,
                st.2,
                st.4 / st.0.max(1) as u32
            );
        }
        eprintln!("wrong reads {wrong}, paints off the pieces {off}");
    }

    /// What the CRC alone catches, on single puzzle pieces carrying a link
    /// (LOG: v3 cell log of the printed sparse puzzle, AFTER as replay_log).
    /// For each paint that reads the link: a near miss m′ (W message bits of
    /// the link's symbols flipped), the cells whose printed bit differs
    /// between m and m′, and a share Q of those misread (their evidence
    /// negated, as confident as it was). Decoded with the CRC check off:
    /// how often the decoder returns a wrong message (m′ or other), which
    /// only the CRC would stop.
    #[test]
    #[ignore]
    fn crc_breaking_point() {
        use std::sync::atomic::Ordering;
        let b = std::fs::read(std::env::var("LOG").unwrap()).unwrap();
        let after: u64 = std::env::var("AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let codes = CodeSet::chart();
        let content = Content::Url("https://bit.ly/4AP1D99".into());
        let truth = Payload::new(&content).unwrap();
        let k = truth.len_bits();
        let mut readers: Vec<Reader> = Vec::new();
        let mut p = 0;
        let u16_at = |p: usize| u16::from_le_bytes([b[p], b[p + 1]]);
        let f32_at = |q: usize| f32::from_le_bytes(b[q..q + 4].try_into().unwrap());
        while p + 8 <= b.len() && &b[p..p + 4] == b"ACEL" {
            let (ver, nv) = (u16_at(p + 4), u16_at(p + 6) as usize);
            p += 8;
            let vals: Vec<f64> = (0..nv).map(|q| f64::from_le_bytes(b[p + 8 * q..p + 8 * q + 8].try_into().unwrap())).collect();
            p += 8 * nv;
            let t = u64::from_le_bytes(b[p..p + 8].try_into().unwrap());
            let bi = i64::from_le_bytes(b[p + 8..p + 16].try_into().unwrap());
            let bj = i64::from_le_bytes(b[p + 16..p + 24].try_into().unwrap());
            let n = u32::from_le_bytes(b[p + 24..p + 28].try_into().unwrap()) as usize;
            p += 28;
            let per = if ver >= 3 { 5 } else { 1 };
            let sz = 4 + 4 * per;
            if ver >= 3 && t >= after {
                let cells: Vec<CellRead> = (0..n)
                    .map(|q| {
                        let o = p + sz * q;
                        let (i, j) = (bi + i16::from_le_bytes([b[o], b[o + 1]]) as i64, bj + i16::from_le_bytes([b[o + 2], b[o + 3]]) as i64);
                        CellRead { i, j, dir: f32_at(o + 4), carriers: std::array::from_fn(|t| f32_at(o + 8 + 4 * t)) }
                    })
                    .collect();
                let mut r = Reader::default();
                r.add_carriers((vals[0], vals[1]), &cells, &codes);
                if r.decode().is_some_and(|d| d.content == content) {
                    readers.push(r);
                }
            }
            p += sz * n;
        }
        // The link's characters: after type (1) and the count.
        let syms = match &content {
            Content::Url(u) => u.len() - HTTPS.len(),
            _ => unreachable!(),
        };
        let count_bits = 2 * (usize::BITS - (syms + 1).leading_zeros()) as usize - 1;
        let (lo, hi) = (1 + count_bits, k - CRC);
        eprintln!("{} paints read the link alone; {k}-bit message, character bits {lo}..{hi}", readers.len());
        let ws: Vec<usize> = std::env::var("W").unwrap_or("1,2,4,8".into()).split(',').map(|t| t.parse().unwrap()).collect();
        let qs: Vec<f64> = std::env::var("Q").unwrap_or("0,0.25,0.5,0.75,1".into()).split(',').map(|t| t.parse().unwrap()).collect();
        let mut rng = crate::codes::Rng::new(11);
        NO_CRC.store(true, Ordering::Relaxed);
        // Bad frames: a share R of all cells misread at random, as
        // confident as they were.
        if let Ok(rs) = std::env::var("R") {
            for r_share in rs.split(',').map(|t| t.parse::<f64>().unwrap()) {
                let (mut right, mut wrong, mut none) = (0, 0, 0);
                for _ in 0..std::env::var("REPEAT").ok().map_or(1, |v| v.parse::<usize>().unwrap()) {
                    for r in &readers {
                        let mut x = r.clone();
                        for v in x.acc.values_mut() {
                            if (rng.next_u64() % 1_000_000) as f64 / 1e6 < r_share {
                                *v = -*v;
                            }
                        }
                        match x.decode() {
                            Some(d) if d.content == content => right += 1,
                            Some(_) => wrong += 1,
                            None => none += 1,
                        }
                    }
                }
                eprintln!("R {:>4.1}% of cells misread: right {right}, wrong {wrong}, none {none}", 100.0 * r_share);
            }
            NO_CRC.store(false, Ordering::Relaxed);
            return;
        }
        for &w in &ws {
            // Per Q: (right, m′, other wrong, none); and cells differing.
            let mut st = vec![(0usize, 0usize, 0usize, 0usize); qs.len()];
            let (mut diff_sum, mut cells_sum) = (0usize, 0usize);
            for r in &readers {
                let mut m = truth.bits.clone();
                let mut picked = Vec::new();
                while picked.len() < w {
                    let t = lo + (rng.next_u64() as usize) % (hi - lo);
                    if !picked.contains(&t) {
                        picked.push(t);
                        m[t / 64] ^= 1 << (t % 64);
                    }
                }
                let near = Payload::of_bits(&m, k);
                let near_content = parse(&near.bits, k).map(|c| c.0);
                let mut d: Vec<(i64, i64)> = r.acc.keys().copied().filter(|&(i, j)| truth.flip(i, j) != near.flip(i, j)).collect();
                d.sort();
                for q in (1..d.len()).rev() {
                    d.swap(q, (rng.next_u64() as usize) % (q + 1));
                }
                diff_sum += d.len();
                cells_sum += r.acc.len();
                for (qi, &q) in qs.iter().enumerate() {
                    let mut x = r.clone();
                    for c in &d[..((q * d.len() as f64).round() as usize)] {
                        if let Some(v) = x.acc.get_mut(c) {
                            *v = -*v;
                        }
                    }
                    let e = &mut st[qi];
                    match x.decode() {
                        Some(dd) if dd.content == content => e.0 += 1,
                        Some(dd) if Some(&dd.content) == near_content.as_ref() => e.1 += 1,
                        Some(_) => e.2 += 1,
                        None => e.3 += 1,
                    }
                }
            }
            eprintln!(
                "W {w}: near miss differs on {:.1}% of a paint's cells ({:.0} of {:.0})",
                100.0 * diff_sum as f64 / cells_sum as f64,
                diff_sum as f64 / readers.len() as f64,
                cells_sum as f64 / readers.len() as f64
            );
            for (qi, &q) in qs.iter().enumerate() {
                let e = st[qi];
                eprintln!("   misread {:>3.0}% of them: right {:3}, near miss {:3}, other wrong {:3}, none {:3}", 100.0 * q, e.0, e.1, e.2, e.3);
            }
        }
        NO_CRC.store(false, Ordering::Relaxed);
    }
}
