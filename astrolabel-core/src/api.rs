//! The library's public face: [`Chart`] encodes; [`Image`] decodes, and
//! reads the payload and every cell. The other modules are the workings.

use crate::chart::{decode_chart_tracked, decode_photo, encode_chart_rows, hatch_color, luma_coverage, TILT_DEG};
use crate::codes::CodeSet;
use crate::decode::{DecodeError, DecodeParams, Fix, Image as Darkness};
use crate::payload::{cells_for, len_bits, Message, Payload, Reader};
use crate::region::{locate_cells_at, Cell, Pixels};
use crate::tones::ToneCurves;
use std::sync::OnceLock;

/// Default turn of a [`Chart`] on the paper, degrees.
pub const DEFAULT_TURN: f64 = TILT_DEG;
/// Cells across and down before a chart repeats. Every address decoded is
/// in 0..3556, 0..4572.
pub const CHART_CELLS: (i64, i64) = (3556, 4572);
/// The most px a chart may have: a full sheet at 4800 dpi.
const MAX_PX: f64 = 2e9;
/// A screen chart's cell size, px, unless set.
const SCREEN_CELL_PX: f64 = 12.0;
/// How far (cells) from where the previous fix puts it [`Image::track`]
/// looks for the chart.
const TRACK_RADIUS: i64 = 12;

fn codes() -> &'static CodeSet {
    static CODES: OnceLock<CodeSet> = OnceLock::new();
    CODES.get_or_init(CodeSet::chart)
}

/// A chart to encode.
///
/// Set what it shows and how large it is, then encode a [`picture`] or
/// toner [`coverage`] of your own. Each gives four planes, cyan, magenta,
/// yellow and black, of `width × height` bytes, row-major, 1 where the
/// printer puts that toner. Print them without scaling. For a
/// screen rather than paper, [`screen`] gives an image to show.
///
/// ```
/// # fn main() -> Result<(), astrolabel_core::EncodeError> {
/// use astrolabel_core::Chart;
///
/// // A US Letter sheet at 600 dpi, 25 % black, that carries a link.
/// # let small = Chart::new(1024, 1024).url("https://example.com").coverage(|_x, _y| [0.0, 0.0, 0.0, 0.25])?;
/// # if false {
/// let [c, m, y, k] = Chart::new(5100, 6600).url("https://example.com").coverage(|_x, _y| [0.0, 0.0, 0.0, 0.25])?;
/// # }
/// # Ok(())
/// # }
/// ```
///
/// [`picture`]: Chart::picture
/// [`coverage`]: Chart::coverage
/// [`screen`]: Chart::screen
#[derive(Clone, Debug)]
pub struct Chart {
    width: usize,
    height: usize,
    origin: (i64, i64),
    dpi: f64,
    // As the tone curves have them, unless set.
    turn: Option<f64>,
    cell_px: Option<f64>,
    tones: ToneCurves,
    payload: Option<Payload>,
    rows: std::ops::Range<usize>,
}

impl Chart {
    /// A chart of `width × height` printer px.
    pub fn new(width: usize, height: usize) -> Self {
        Chart { width, height, origin: (0, 0), dpi: 600.0, turn: None, cell_px: None, tones: ToneCurves::default(), payload: None, rows: 0..height }
    }

    /// The part of the position code to print: (x, y) is the cell at the
    /// corner of the turned sheet's bounding box, so no cell on the sheet is
    /// before it. Default (0, 0); must be within [`CHART_CELLS`], past which
    /// the code repeats. Charts to tell apart need parts that don't overlap.
    pub fn origin(mut self, x: i64, y: i64) -> Self {
        self.origin = (x, y);
        self
    }

    /// The printer's resolution, px per inch; default 600. It sets the
    /// default cell size in px, and which tone curves fit the cells.
    pub fn dpi(mut self, dpi: f64) -> Self {
        self.dpi = dpi;
        self
    }

    /// Cell size in printer px. By default 1.355 mm, to the nearest px: 32 at
    /// 600 dpi. For a screen, 12.
    pub fn cell_px(mut self, px: f64) -> Self {
        self.cell_px = Some(px);
        self
    }

    /// Degrees the pattern is turned on the paper (the picture is not);
    /// default 22.5, which keeps the hatching away from the printer's grid.
    pub fn turn(mut self, degrees: f64) -> Self {
        self.turn = Some(degrees);
        self
    }

    /// The printer's tone curves, which [`Chart::picture`] applies. The cell
    /// size and turn they were measured at become the chart's defaults.
    pub fn tones(mut self, curves: &ToneCurves) -> Self {
        self.tones = curves.clone();
        self
    }

    /// What the chart carries besides its position. By default nothing.
    pub fn payload(mut self, payload: Payload) -> Self {
        self.payload = Some(payload);
        self
    }

    /// Carries an https link. Short for [`Chart::payload`].
    pub fn url(self, url: &str) -> Self {
        self.payload(Payload::Url(url.into()))
    }

    /// Carries text. Short for [`Chart::payload`].
    pub fn text(self, text: &str) -> Self {
        self.payload(Payload::Text(text.into()))
    }

    /// Carries bytes. Short for [`Chart::payload`].
    pub fn data(self, data: &[u8]) -> Self {
        self.payload(Payload::Data(data.into()))
    }

    /// Draws only these rows of the chart, for the web page
    /// (astrolabel-web), whose workers each draw a strip; not a public API.
    #[doc(hidden)]
    pub fn rows(mut self, rows: std::ops::Range<usize>) -> Self {
        self.rows = rows;
        self
    }

    /// Encodes a picture, scaled to cover the chart (what sticks out is
    /// trimmed evenly). RGB prints in color, gray with black toner alone.
    /// Tones follow the printer's curves ([`Chart::tones`]).
    pub fn picture(&self, picture: &Image) -> Result<[Vec<u8>; 4], EncodeError> {
        let codes = self.check_print()?;
        if picture.width == 0 || picture.height == 0 {
            return Err(EncodeError::Size);
        }
        let (w, h, y0) = (self.width, self.height, self.rows.start);
        let tones = self.tones.at(self.cell() / self.dpi * 25.4);
        let tones = tones.as_ref();
        Ok(match picture.pixels {
            Pixels::Rgb(rgb) => {
                let px = crate::picture::cover_rows::<3>(rgb, picture.width, picture.height, w, h, self.rows.clone());
                let toners = crate::picture::ByColor::new(&px, |p| {
                    let [r, g, b] = p.map(|v| v as f32 / 255.0);
                    hatch_color(r, g, b, tones)
                });
                self.draw(&codes, &|x, y| toners.get(&px[3 * ((y - y0) * w + x)..]))
            }
            Pixels::Gray(gray) => {
                let px = crate::picture::cover_rows::<1>(gray, picture.width, picture.height, w, h, self.rows.clone());
                self.draw(&codes, &|x, y| [0.0, 0.0, 0.0, luma_coverage(1.0 - px[(y - y0) * w + x] as f32 / 255.0, tones)])
            }
        })
    }

    /// Encodes toners as you give them: the share of the paper each covers
    /// (cyan, magenta, yellow, black), 0 to 1, at each printer px (x, y). To be
    /// read, some toner needs 0.125 or more; black should stay at 0.75 or less.
    /// Tone curves are not applied.
    pub fn coverage(&self, toners: impl Fn(usize, usize) -> [f32; 4] + Sync) -> Result<[Vec<u8>; 4], EncodeError> {
        Ok(self.draw(&self.check_print()?, &toners))
    }

    /// Draws the chart for a screen, over a picture scaled to cover it (what
    /// sticks out is trimmed evenly): one RGB image, `width × height × 3` bytes,
    /// row-major, to show at its own size, unscaled. The hatching darkens the
    /// picture softly, and cells are 12 px unless [`Chart::cell_px`] is set.
    /// [`Chart::dpi`] and [`Chart::tones`] are for paper, and change nothing.
    pub fn screen(&self, picture: &Image) -> Result<Vec<u8>, EncodeError> {
        let (cell, turn) = (self.cell_px.unwrap_or(SCREEN_CELL_PX), self.turn.unwrap_or(DEFAULT_TURN));
        let codes = self.check(cell, turn)?;
        if picture.width == 0 || picture.height == 0 {
            return Err(EncodeError::Size);
        }
        let rgb = match picture.pixels {
            Pixels::Rgb(rgb) => crate::picture::cover_rows::<3>(rgb, picture.width, picture.height, self.width, self.height, self.rows.clone()),
            Pixels::Gray(gray) => crate::picture::cover_rows::<1>(gray, picture.width, picture.height, self.width, self.height, self.rows.clone())
                .iter()
                .flat_map(|&v| [v; 3])
                .collect(),
        };
        Ok(crate::screen::draw(&rgb, (self.width, self.height), self.rows.clone(), self.origin, turn, cell, &codes))
    }

    fn draw(&self, codes: &CodeSet, cov: &(dyn Fn(usize, usize) -> [f32; 4] + Sync)) -> [Vec<u8>; 4] {
        encode_chart_rows(self.width, self.height, self.rows.clone(), self.origin, self.angle(), self.cell(), codes, cov)
    }

    /// Cell size, printer px.
    fn cell(&self) -> f64 {
        self.cell_px.unwrap_or_else(|| (self.tones.cell_mm() / 25.4 * self.dpi).round())
    }

    /// The turn, degrees.
    fn angle(&self) -> f64 {
        self.turn.or(self.tones.turn()).unwrap_or(DEFAULT_TURN)
    }

    /// The code to print, if the chart can be printed.
    fn check_print(&self) -> Result<CodeSet, EncodeError> {
        // (Not `<=`, which NaN would pass.)
        if !(self.dpi > 0.0 && self.dpi.is_finite()) {
            return Err(EncodeError::Dpi);
        }
        self.check(self.cell(), self.angle())
    }

    /// The code to draw, if the chart can be, with these cells and turn.
    fn check(&self, cell: f64, turn: f64) -> Result<CodeSet, EncodeError> {
        let (w, h) = (self.width as f64, self.height as f64);
        if w < 1.0 || h < 1.0 || w * h > MAX_PX {
            return Err(EncodeError::Size);
        }
        if !(0..CHART_CELLS.0).contains(&self.origin.0) || !(0..CHART_CELLS.1).contains(&self.origin.1) {
            return Err(EncodeError::Origin);
        }
        // (Not `<`, which NaN would pass.)
        if !(cell >= 1.0 && cell.is_finite()) {
            return Err(EncodeError::CellSize);
        }
        if !turn.is_finite() {
            return Err(EncodeError::Turn);
        }
        let Some(payload) = &self.payload else { return Ok(codes().clone()) };
        // (Before the message is made, which takes long for a huge one.)
        let bits = len_bits(payload).map_err(EncodeError::Payload)?;
        let (needed, available) = (cells_for(bits), (w / cell * (h / cell)) as usize);
        if needed > available {
            return Err(EncodeError::PayloadTooLong { needed, available });
        }
        Ok(codes().clone().with_payload(Message::new(payload).map_err(EncodeError::Payload)?))
    }
}

/// Why a [`Chart`] can't be encoded.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum EncodeError {
    /// The chart or the picture is empty, or the chart over 2 billion px.
    Size,
    /// The origin is outside [`CHART_CELLS`].
    Origin,
    /// The resolution is not a positive number.
    Dpi,
    /// Cells are under 1 px.
    CellSize,
    /// The turn is not a finite number.
    Turn,
    /// The tone curves can't be read.
    Tones(String),
    /// The payload is not one a chart can carry (a link must be https, say).
    Payload(String),
    /// The payload needs more cells than the chart has.
    PayloadTooLong { needed: usize, available: usize },
}

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            EncodeError::Size => write!(f, "the chart or picture is empty, or too large"),
            EncodeError::Origin => write!(f, "the origin must be within 0 to {} by 0 to {}", CHART_CELLS.0 - 1, CHART_CELLS.1 - 1),
            EncodeError::Dpi => write!(f, "the dpi must be a positive number"),
            EncodeError::CellSize => write!(f, "cells must be at least 1 px"),
            EncodeError::Turn => write!(f, "the turn must be a finite number of degrees"),
            EncodeError::Payload(why) | EncodeError::Tones(why) => write!(f, "{why}"),
            EncodeError::PayloadTooLong { needed, available } => write!(f, "the payload needs {needed} cells, the chart has {available}"),
        }
    }
}

impl std::error::Error for EncodeError {}

/// An image: a photo, scan or video frame to decode, or a picture to encode.
///
/// ```no_run
/// # fn main() -> Result<(), astrolabel_core::DecodeError> {
/// # let (width, height, rgb) = (0, 0, vec![0u8; 0]);
/// use astrolabel_core::Image;
///
/// let photo = Image::rgb(width, height, &rgb);
/// let fix = photo.decode()?;
/// println!("cell ({:.2}, {:.2}) at the center", fix.x, fix.y);
/// println!("payload: {:?}", photo.payload(&fix));
/// for c in photo.locate_cells(&fix) {
///     println!("cell ({}, {}) at pixel ({:.1}, {:.1})", c.i, c.j, c.x, c.y);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Image<'a> {
    width: usize,
    height: usize,
    pixels: Pixels<'a>,
}

impl<'a> Image<'a> {
    /// 3 bytes per pixel (red, green, blue), row by row.
    ///
    /// Panics unless there are 3 · `width` · `height`.
    pub fn rgb(width: usize, height: usize, bytes: &'a [u8]) -> Self {
        assert_eq!(Some(bytes.len()), width.checked_mul(height).and_then(|n| n.checked_mul(3)), "bytes in a {width} × {height} RGB image");
        Image { width, height, pixels: Pixels::Rgb(bytes) }
    }

    /// 1 byte per pixel, 0 (black) to 255 (white), row by row. Faster than
    /// RGB, but yellow hatching hardly shows in it.
    ///
    /// Panics unless there are `width` · `height`.
    pub fn gray(width: usize, height: usize, bytes: &'a [u8]) -> Self {
        assert_eq!(Some(bytes.len()), width.checked_mul(height), "bytes in a {width} × {height} gray image");
        Image { width, height, pixels: Pixels::Gray(bytes) }
    }

    fn darkness(&self) -> Darkness {
        match self.pixels {
            Pixels::Rgb(rgb) => Darkness::darkness_from_rgb8(self.width, self.height, rgb),
            Pixels::Gray(gray) => Darkness::darkness_from_luma8(self.width, self.height, self.width, gray),
        }
    }

    /// Finds the chart at the image's center, which it must cover.
    pub fn decode(&self) -> Result<Fix, DecodeError> {
        decode_photo(&self.darkness(), codes(), &DecodeParams::default())
    }

    /// [`Image::decode`] for the next frame of a video, faster and with less
    /// of the chart in view: looks only near where `previous`, a fix of a
    /// frame of this same size, puts the chart. If it fails, `decode` the
    /// frame. If you know how the camera moved, move
    /// [`Fix::homography`] along first.
    pub fn track(&self, previous: &Fix) -> Result<Fix, DecodeError> {
        // On a payload chart only the address cells follow the position code.
        let codes = codes().found(previous.has_payload);
        decode_chart_tracked(&self.darkness(), &codes, &DecodeParams::default(), &previous.homography, TRACK_RADIUS)
    }

    /// The payload of the chart that `fix`, this image's own, found. None if
    /// it has none, or the image shows too little of it: a [`PayloadReader`]
    /// adds up several images.
    pub fn payload(&self, fix: &Fix) -> Option<Payload> {
        let mut reader = PayloadReader::new();
        reader.add(self, fix);
        reader.decode()
    }

    /// Every cell the image shows of the chart that `fix`, this image's own,
    /// found, each measured from its own hatching to about 1/2000 cell. Only
    /// the surface the fix is on: another piece or chart in the same image
    /// needs its own, cropped around it.
    pub fn locate_cells(&self, fix: &Fix) -> Vec<Cell> {
        locate_cells_at(self.width, self.height, self.pixels, fix, codes())
    }
}

/// Reads a payload that takes more than one image. What the images show adds
/// up, wherever on the chart they were taken.
#[derive(Clone, Default)]
pub struct PayloadReader(Reader);

impl PayloadReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds every cell `image` shows of the chart that `fix`, that image's
    /// own, found. Returns how many.
    pub fn add(&mut self, image: &Image, fix: &Fix) -> usize {
        self.0.add_image(image.width, image.height, image.pixels, fix, codes())
    }

    /// The payload, once enough of it has been seen.
    pub fn decode(&self) -> Option<Payload> {
        self.0.decode().map(|d| d.content)
    }

    /// How many different cells have been seen.
    pub fn cells(&self) -> usize {
        self.0.cells()
    }

    /// Forgets everything, for another chart.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: fn(usize, usize) -> [f32; 4] = |_, _| [0.0, 0.0, 0.0, 0.3];

    /// One toner's plane as a gray image: black where it prints.
    fn printed(plane: &[u8]) -> Vec<u8> {
        plane.iter().map(|&v| 255 * (1 - v)).collect()
    }

    #[test]
    fn chart_cells_is_the_codes_period() {
        assert_eq!(CHART_CELLS, (codes().period_x() as i64, codes().period_y() as i64));
    }

    #[test]
    fn encodes_tracks_and_locates() {
        let n = 1024;
        let k = printed(&Chart::new(n, n).origin(100, 200).coverage(BLACK).unwrap()[3]);
        let image = Image::gray(n, n, &k);
        let fix = image.decode().unwrap();
        assert!((fix.cell_px - 32.0).abs() < 0.2 && !fix.has_payload, "{fix:?}");
        let again = image.track(&fix).unwrap();
        assert!((again.x - fix.x).abs() < 0.05 && (again.y - fix.y).abs() < 0.05);
        assert_eq!(image.payload(&fix), None);
        assert!(image.locate_cells(&fix).len() > 500);
    }

    #[test]
    fn payloads_come_back() {
        let n = 1024;
        for p in [Payload::Url("https://example.com/a".into()), Payload::Text("héllo".into()), Payload::Data(vec![1, 255])] {
            let k = printed(&Chart::new(n, n).payload(p.clone()).coverage(BLACK).unwrap()[3]);
            let image = Image::gray(n, n, &k);
            let fix = image.decode().unwrap();
            assert!(fix.has_payload);
            assert_eq!(image.payload(&fix), Some(p.clone()));
            let again = image.track(&fix).unwrap();
            assert!(again.has_payload && again.confidence > 0.9 * fix.confidence, "{} after {}", again.confidence, fix.confidence);
            assert_eq!(image.payload(&again), Some(p));
        }
    }

    /// Color pictures use every toner, gray ones black alone, and both decode.
    #[test]
    fn pictures_encode() {
        let (n, w, h) = (1024, 300, 200);
        let rgb: Vec<u8> = (0..w * h).flat_map(|k| [200, (k % w * 160 / w) as u8 + 40, 90]).collect();
        let planes = Chart::new(n, n).picture(&Image::rgb(w, h, &rgb)).unwrap();
        assert!(planes[1].contains(&1) && planes[2].contains(&1));
        let paper: Vec<u8> = (0..n * n).flat_map(|i| [0, 1, 2].map(|c| 255 * (1 - planes[c][i].max(planes[3][i])))).collect();
        assert!(Image::rgb(n, n, &paper).decode().is_ok());
        let gray: Vec<u8> = (0..w * h).map(|k| (k % w * 160 / w) as u8 + 40).collect();
        let planes = Chart::new(n, n).picture(&Image::gray(w, h, &gray)).unwrap();
        assert!(planes[..3].iter().all(|p| !p.contains(&1)));
        assert!(Image::gray(n, n, &printed(&planes[3])).decode().is_ok());
        // Dark at the left, light at the right.
        let side = |x0: usize| (0..n).map(|y| planes[3][y * n + x0..][..100].iter().map(|&v| v as usize).sum::<usize>()).sum::<usize>();
        assert!(side(0) > side(n - 100));
    }

    /// Cells keep their size on paper at any resolution, and so their tones.
    #[test]
    fn dpi_scales_cells_and_tones() {
        let pic = [128u8];
        let pic = Image::gray(1, 1, &pic);
        let c = Chart::new(256, 256);
        let k = |c: Chart| c.picture(&pic).unwrap()[3].clone();
        assert_eq!(k(c.clone().dpi(1200.0)), k(c.clone().dpi(1200.0).cell_px(64.0)));
        assert_eq!(k(c.clone().dpi(300.0)), k(c.clone().dpi(300.0).cell_px(16.0)));
        // 32 px cells are half the size at 1200 dpi, where toner fills more.
        assert_ne!(k(c.clone().cell_px(32.0)), k(c.dpi(1200.0).cell_px(32.0)));
    }

    #[test]
    fn screen_charts() {
        let (w, h) = (640, 480);
        let blue = Image::rgb(1, 1, &[60, 90, 200]);
        let rgb = Chart::new(w, h).origin(100, 200).url("https://example.com/a").screen(&blue).unwrap();
        assert_eq!(rgb.len(), w * h * 3);
        assert!(rgb.chunks(3).all(|p| p[2] > p[0]), "keeps its color");
        let shown = Image::rgb(w, h, &rgb);
        let fix = shown.decode().unwrap();
        assert!((fix.cell_px - 12.0).abs() < 0.1);
        assert_eq!(shown.payload(&fix), Some(Payload::Url("https://example.com/a".into())));
        // Paper's settings change nothing.
        let gray = Image::gray(1, 1, &[128]);
        let c = Chart::new(w, h);
        assert_eq!(c.screen(&gray), c.clone().dpi(1200.0).tones(&ToneCurves::linear()).screen(&gray));
        assert_eq!(c.screen(&Image::gray(0, 0, &[])), Err(EncodeError::Size));
        assert_eq!(c.cell_px(0.0).screen(&gray), Err(EncodeError::CellSize));
    }

    #[test]
    fn tone_curves() {
        let pic = [128u8];
        let pic = Image::gray(1, 1, &pic);
        let c = Chart::new(640, 640);
        let toner = |c: &Chart| c.picture(&pic).unwrap()[3].iter().map(|&v| v as f64).sum::<f64>() / 640.0 / 640.0;
        let line = "[[0, 0], [100, 100]]";
        let file = |k: &str, more: &str| format!("{{{more}\"c\": {line}, \"m\": {line}, \"y\": {line}, \"k\": {k}}}");
        // Linear: half black is half covered. Light-printing: more.
        assert!((toner(&c.clone().tones(&ToneCurves::linear())) - 0.5).abs() < 0.01);
        let light = ToneCurves::from_json(&file("[[0, 0], [70, 50], [100, 100]]", "")).unwrap();
        assert!((toner(&c.clone().tones(&light)) - 0.7).abs() < 0.01);
        assert_eq!(c.picture(&pic), c.clone().tones(&ToneCurves::default()).picture(&pic));
        // The chart takes on the size and turn they were measured at, unless told.
        let own = ToneCurves::from_json(&file(line, "\"turn\": 10, \"cell mm\": 0.677, ")).unwrap();
        let same = |c: Chart, d: Chart| assert_eq!(c.coverage(BLACK), d.coverage(BLACK));
        same(c.clone().tones(&own), c.clone().turn(10.0).cell_px(16.0));
        same(c.clone().turn(5.0).cell_px(20.0).tones(&own), c.clone().turn(5.0).cell_px(20.0));
        for bad in ["", "[]", "{}", &file("[[0, 0], [50, 60], [100, 40]]", "")] {
            assert!(matches!(ToneCurves::from_json(bad), Err(EncodeError::Tones(_))), "{bad}");
        }
    }

    #[test]
    fn bad_charts_are_refused() {
        let c = || Chart::new(256, 256);
        assert_eq!(Chart::new(0, 5).coverage(BLACK), Err(EncodeError::Size));
        assert_eq!(Chart::new(1 << 31, 1 << 31).coverage(BLACK), Err(EncodeError::Size));
        assert_eq!(c().picture(&Image::gray(0, 0, &[])), Err(EncodeError::Size));
        for (x, y) in [(-1, 0), (0, -1), (CHART_CELLS.0, 0), (0, CHART_CELLS.1), (i64::MAX, 0)] {
            assert_eq!(c().origin(x, y).coverage(BLACK), Err(EncodeError::Origin));
        }
        assert!(c().origin(CHART_CELLS.0 - 1, CHART_CELLS.1 - 1).coverage(BLACK).is_ok());
        for px in [0.5, f64::NAN, f64::INFINITY] {
            assert_eq!(c().cell_px(px).coverage(BLACK), Err(EncodeError::CellSize));
        }
        for dpi in [0.0, -600.0, f64::NAN, f64::INFINITY] {
            assert_eq!(c().dpi(dpi).coverage(BLACK), Err(EncodeError::Dpi));
        }
        assert_eq!(c().dpi(5.0).coverage(BLACK), Err(EncodeError::CellSize));
        assert_eq!(c().turn(f64::NAN).coverage(BLACK), Err(EncodeError::Turn));
        assert!(matches!(c().url("http://example.com").coverage(BLACK), Err(EncodeError::Payload(_))));
        assert!(matches!(c().data(&[0; 1000]).coverage(BLACK), Err(EncodeError::PayloadTooLong { .. })));
    }
}
