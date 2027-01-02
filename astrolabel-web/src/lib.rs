//! What the chart maker web page (index.html, by way of worker.js) calls.
//! A browser gives this one thread, so the page runs several copies, each
//! drawing a strip of the chart; one of them then puts the strips in
//! a PDF or .ps file.
//! One call at a time; results stay until the next.

use astrolabel_core::{Chart, EncodeError, Image, Payload};
use std::sync::Mutex;

const DPI: u32 = 600;
const MM: f64 = 25.4 / DPI as f64;
/// Cells: standard, and fine.
const CELL_MM: [f64; 2] = [1.355, 0.677];
/// The preview is this much smaller than the sheet.
const SHRINK: usize = 4;

/// The last call's results: the file or a strip of it, the preview (RGB), and
/// what to say of them, or of why there are none.
static OUT: Mutex<[Vec<u8>; 3]> = Mutex::new([vec![], vec![], vec![]]);

#[no_mangle]
pub extern "C" fn out_ptr(which: usize) -> *const u8 {
    OUT.lock().unwrap()[which].as_ptr()
}

#[no_mangle]
pub extern "C" fn out_len(which: usize) -> usize {
    OUT.lock().unwrap()[which].len()
}

/// The file the last strip belongs to.
static SHEET: Mutex<Option<Sheet>> = Mutex::new(None);

struct Sheet {
    size: (usize, usize),
    paper: (f64, f64),
    mono: bool,
    ps: bool,
    subject: String,
}

/// `len` bytes for the page to fill and hand back in a call, which frees them.
#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()) as *mut u8
}

/// Bare paper left at each edge, mm: what most printers can't reach.
const MARGIN: f64 = 6.35;

/// Makes a chart of `picture`, RGB, `pw` × `ph` px (0 × 0: plain gray), that
/// carries `message`: a link, any other text, or empty. For a sheet of
/// `width` × `height` mm, turned to suit the picture, as a PDF or, if `ps`,
/// PostScript, with fine cells if `fine`; or if `screen`, for a screen of
/// `width` × `height` px, the preview then being the chart itself.
/// Draws strip `part` of `parts`. Returns the preview's width, or 0 if the
/// chart can't be made.
///
/// # Safety
/// `picture` and `message` are from [`alloc`], with these lengths.
#[no_mangle]
pub unsafe extern "C" fn encode(
    picture: *mut u8,
    pw: usize,
    ph: usize,
    message: *mut u8,
    len: usize,
    width: f64,
    height: f64,
    mono: bool,
    screen: bool,
    ps: bool,
    fine: bool,
    part: usize,
    parts: usize,
) -> usize {
    let taken = |p, n| Vec::from_raw_parts(p, n, n);
    let (rgb, message) = (taken(picture, pw * ph * 3), taken(message, len));
    let ask = Ask { rgb, size: (pw, ph), message: String::from_utf8_lossy(&message).trim().into(), mono, ps, fine };
    let made = if screen { ask.screen(width, height, (part, parts)) } else { ask.paper(width, height, (part, parts)) };
    let (out, w) = match made {
        Ok((strip, small, about, w)) => ([strip, small, about.into_bytes()], w),
        Err(why) => ([vec![], vec![], why.into_bytes()], 0),
    };
    *OUT.lock().unwrap() = out;
    w
}

/// Puts `rows`, every strip in order, in the file of the last one drawn here.
///
/// # Safety
/// `rows` is from [`alloc`], with this length.
#[no_mangle]
pub unsafe extern "C" fn finish(rows: *mut u8, len: usize) {
    let rows = Vec::from_raw_parts(rows, len, len);
    if let Some(s) = SHEET.lock().unwrap().take() {
        OUT.lock().unwrap()[0] = astrolabel_cli::web_sheet(rows, s.size, s.paper, DPI, s.mono, s.ps, &s.subject);
    }
}

/// The strip, the preview, what to say of them, and the preview's width.
type Made = (Vec<u8>, Vec<u8>, String, usize);

/// The rows of strip `part` of `parts`: whole rows of the preview.
fn strip(h: usize, part: usize, parts: usize) -> std::ops::Range<usize> {
    let n = (h / SHRINK).div_ceil(parts) * SHRINK;
    (part * n).min(h)..((part + 1) * n).min(h)
}

/// Why there is no chart, for the page to say.
fn why(e: EncodeError) -> String {
    match e {
        EncodeError::PayloadTooLong { .. } => "That message is too long for a chart this size. Shorten it, or choose a larger size.".into(),
        e => e.to_string(),
    }
}

/// A chart the page asks for.
struct Ask {
    rgb: Vec<u8>,
    size: (usize, usize),
    message: String,
    mono: bool,
    ps: bool,
    fine: bool,
}

impl Ask {
    fn paper(mut self, width: f64, height: f64, (part, parts): (usize, usize)) -> Result<Made, String> {
        let paper = if (self.size.0 > self.size.1) != (width > height) && !self.plain() { (height, width) } else { (width, height) };
        let cell_mm = CELL_MM[self.fine as usize];
        let cell = (cell_mm / MM).round();
        let (nx, ny) = self.cells((paper.0 - 2.0 * MARGIN) / MM / cell, (paper.1 - 2.0 * MARGIN) / MM / cell)?;
        let (w, h) = ((nx * cell) as usize, (ny * cell) as usize);
        let chart = self.carry(Chart::new(w, h).dpi(DPI as f64).cell_px(cell)).rows(strip(h, part, parts));
        let planes = if self.plain() {
            chart.coverage(|_, _| [0.0, 0.0, 0.0, 0.25])
        } else if self.mono {
            self.gray();
            let gray: Vec<u8> = self.rgb.iter().step_by(3).copied().collect();
            chart.picture(&Image::gray(self.size.0, self.size.1, &gray))
        } else {
            chart.picture(&Image::rgb(self.size.0, self.size.1, &self.rgb))
        };
        let planes = planes.map_err(why)?;
        let about = self.needs(nx * ny)?;
        let subject = format!("Astrolabel chart; {nx} x {ny} cells of {cell_mm} mm");
        let mono = self.plain() || self.mono;
        let (strip, small) = astrolabel_cli::web_rows(planes, w, mono, self.ps, SHRINK);
        *SHEET.lock().unwrap() = Some(Sheet { size: (w, h), paper, mono, ps: self.ps, subject });
        Ok((strip, small, about, w / SHRINK))
    }

    fn screen(mut self, width: f64, height: f64, (part, parts): (usize, usize)) -> Result<Made, String> {
        const CELL: f64 = 12.0;
        let (nx, ny) = self.cells(width / CELL, height / CELL)?;
        let (w, h) = ((nx * CELL) as usize, (ny * CELL) as usize);
        let chart = self.carry(Chart::new(w, h).cell_px(CELL)).rows(strip(h, part, parts));
        if self.plain() {
            (self.rgb, self.size) = (vec![191; 3], (1, 1));
        } else if self.mono {
            self.gray();
        }
        let rgb = chart.screen(&Image::rgb(self.size.0, self.size.1, &self.rgb)).map_err(why)?;
        Ok((vec![], rgb, self.needs(nx * ny)?, w))
    }

    fn plain(&self) -> bool {
        self.rgb.is_empty()
    }

    /// The most whole cells in the picture's shape within `x` × `y`.
    fn cells(&self, x: f64, y: f64) -> Result<(f64, f64), String> {
        let (mut nx, mut ny) = (x.floor(), y.floor());
        if !self.plain() {
            let aspect = self.size.0 as f64 / self.size.1 as f64;
            if aspect > nx / ny {
                ny = (nx / aspect).round().min(ny);
            } else {
                nx = (ny * aspect).round().min(nx);
            }
        }
        // (The decoder needs a view about this large.)
        if nx < 14.0 || ny < 14.0 {
            return Err("That size is too small for a chart.".into());
        }
        Ok((nx, ny))
    }

    fn payload(&self) -> Option<Payload> {
        // (A phone's keyboard may make it "Https://".)
        let https = |s: &str| s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"));
        match self.message.as_str() {
            "" => None,
            link if https(link) && !link.contains(char::is_whitespace) => Some(Payload::Url(link.into())),
            text => Some(Payload::Text(text.into())),
        }
    }

    fn carry(&self, chart: Chart) -> Chart {
        match self.payload() {
            Some(p) => chart.payload(p),
            None => chart,
        }
    }

    fn needs(&self, cells: f64) -> Result<String, String> {
        astrolabel_cli::payload_line(&self.payload(), cells)
    }

    /// Turns the picture gray.
    fn gray(&mut self) {
        for p in self.rgb.as_chunks_mut::<3>().0 {
            let y = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).round() as u8;
            p.fill(y);
        }
    }
}
