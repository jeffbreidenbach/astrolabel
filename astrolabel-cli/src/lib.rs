//! `astrolabel` — command-line encoder / decoder / benchmark for
//! self-locating halftone charts. A library so the Python package can run
//! it too (see `astrolabel-python`); `main.rs` only passes the arguments.

#![forbid(unsafe_code)]

use astrolabel_core::chart::{decode_photo, Tones, SYMBOLOGY_VERSION};
use astrolabel_core::codes::{CodeSet, Rng};
use astrolabel_core::decode::{DecodeError, DecodeParams, Image};
use astrolabel_core::encode::{rgb_to_cmyk, CHANNELS};
use std::collections::HashMap;

mod calib;

const USAGE: &str = "\
astrolabel — self-locating halftone charts

USAGE
  astrolabel encode [<picture>] --out <file> [options]
      --size-mm <w>x<h>     output size; the chart fills it as far as it can
                            while retaining the picture's aspect ratio
                            (default 207x262)
      --size-px <w>x<h>     the same in device px (default 3840x2160 with
                            --screen)
      --gray <f>            plain gray chart's black coverage (default 0.25)
      --dpi <n>             device resolution (default 600; 96 with --screen)
      --cell-mm <mm>        cell size (default 1.355); 0.677 looks finer, but
                            decodes best with a good phone held steady
      --cell-px <px>        cell size in device px (default 12 with --screen)
      --origin <x>,<y>      address of the top-left cell (default 0,0)
      --turn <deg>          how far the chart is turned (default 22.5)
      --mono                black toner only (with --screen, grayscale)
      --mono-deep           --mono, and printed, the darkest tone uses cyan
                            and magenta filling between the black hatch strokes
      --tones <file>        the printer's tone curves, from calibrate; also
                            the default --turn and --cell-mm (default:
                            Brother HL-3170CDW)
      --linear              printed: no tone curves
      --out <file>          write the chart; .pdf, .png or .tif
      --caption <text>      caption in metadata, and under PDF charts
                            (default: <picture stem>.caption.txt)
      --screen              optimize for computer display instead of printer
      --puzzle <c>x<r>      cut into c x r jigsaw pieces
      --url <url>           embed an optional data payload: an https link,
      --text <text>         UTF-8 text,
      --data <file>         or a file's bytes

  astrolabel decode <chart image> [options]
      --homography          print the homography from chart cells to
                            image pixels (3 x 3, row-major, last entry 1;
                            pixel centers at integers)
      --measure <file>      write every cell's position and how far each
                            sits from a perfect lattice: .html, a plot;
                            .csv, a table (x,y,dx,dy,i,j)
      --data <file>         write the data payload: the link, text or bytes

  astrolabel calibrate [options]
      --out <file>          write calibration PDF for printing
      --tones <file>        tone curves file
      --image <file>        calculate tone curves from a photo or scan of
                            the sheet, and write them to any --tones file
      --caption <text>      add caption to calibration sheet
      --turn <deg>          how far the chart is turned, a multiple of 0.5
                            (default 22.5)
      --cell-mm <mm>        cell size (default 1.355)
";

/// Runs the `astrolabel` command on `args` (without the program name);
/// returns the exit status.
pub fn run(args: &[String]) -> u8 {
    let version =
        format!("astrolabel {}, symbology {SYMBOLOGY_VERSION} (not final: charts may need reprinting for a later version)", env!("CARGO_PKG_VERSION"));
    let Some(cmd) = args.first() else {
        eprint!("{USAGE}");
        eprintln!("\n{version}");
        return 1;
    };
    match cmd.as_str() {
        "--help" | "-h" => {
            print!("{USAGE}");
            println!("\n{version}");
            return 0;
        }
        "--version" | "-V" => {
            println!("{version}");
            return 0;
        }
        _ => {}
    }
    let res = parse(cmd, &args[1..]).and_then(|(pos, opts)| {
        if opts.contains_key("help") {
            print!("{USAGE}");
            println!("\n{version}");
            return Ok(());
        }
        check_opts(cmd, &pos, &opts)?;
        match cmd.as_str() {
            "encode" => cmd_encode(&pos, &opts),
            "decode" => cmd_decode(&pos, &opts),
            _ => cmd_calibrate(&pos, &opts),
        }
    });
    match res {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

type Opts = HashMap<String, String>;

/// Splits `args` into positional arguments and options. Each `--out <file>`
/// becomes option `out.pdf`, `out.png` or `out.tiff` by the file's extension.
/// `--help` or `-h` becomes option `help`. Fails on an unknown option, one
/// given twice, a missing value or an unknown --out extension.
fn parse(cmd: &str, args: &[String]) -> Result<(Vec<String>, Opts), String> {
    // Each mode's options: switches, then those taking a value.
    let (switches, valued): (&[&str], &[&str]) = match cmd {
        "encode" => (
            &["mono", "mono-deep", "linear", "screen"],
            &["out", "size-mm", "size-px", "gray", "dpi", "cell-mm", "cell-px", "origin", "turn", "caption", "puzzle", "tones", "url", "text", "data"],
        ),
        "decode" => (&["homography"], &["measure", "data"]),
        "calibrate" => (&[], &["out", "caption", "turn", "cell-mm", "image", "tones"]),
        _ => return Err(format!("{cmd}: not a command; see astrolabel --help")),
    };
    let (mut pos, mut opts) = (Vec::new(), HashMap::new());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            opts.insert("help".into(), String::new());
            continue;
        }
        let Some(name) = arg.strip_prefix("--") else {
            pos.push(arg.clone());
            continue;
        };
        if switches.contains(&name) {
            opts.insert(name.into(), String::new());
            continue;
        }
        if !valued.contains(&name) {
            return Err(format!("{cmd} takes no --{name}"));
        }
        // An option's name is no value: the value was left out.
        let is_option = |v: &str| v.strip_prefix("--").is_some_and(|n| switches.contains(&n) || valued.contains(&n));
        let Some(v) = args.next().filter(|v| !is_option(v)) else {
            return Err(format!("--{name} wants a value"));
        };
        let mut key = name.to_string();
        if name == "out" {
            let ext = std::path::Path::new(v).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            key = match ext.as_str() {
                "pdf" => "out.pdf".into(),
                "png" => "out.png".into(),
                "tif" | "tiff" => "out.tiff".into(),
                _ => return Err(format!("{v}: --out writes .pdf, .png or .tif")),
            };
        }
        if let Some(old) = opts.insert(key, v.clone()) {
            return Err(match name {
                "out" => format!("two --out files of the same type: {old} and {v}"),
                _ => format!("--{name} is given twice"),
            });
        }
    }
    Ok((pos, opts))
}

/// Fails on options that would have no effect together, or on this chart.
fn check_opts(cmd: &str, pos: &[String], o: &Opts) -> Result<(), String> {
    let has = |k: &str| o.contains_key(k);
    let clash = |a: &str, b: &str| if has(a) && has(b) { Err(format!("give --{a} or --{b}, not both")) } else { Ok(()) };
    if cmd == "encode" {
        clash("size-mm", "size-px")?;
        clash("cell-mm", "cell-px")?;
        clash("linear", "tones")?;
        if has("gray") && !pos.is_empty() {
            return Err("--gray is for a chart without a picture".into());
        }
        for k in ["linear", "tones"] {
            if has("screen") && has(k) {
                return Err(format!("--{k} is for printed charts, not --screen"));
            }
        }
    }
    if cmd == "calibrate" {
        if has("out.png") || has("out.tiff") {
            return Err("calibrate --out writes a .pdf".into());
        }
        for k in ["turn", "cell-mm"] {
            if has(k) && !has("out.pdf") {
                return Err(format!("--{k} is for the sheet that --out writes; --image finds the sheet's own"));
            }
        }
    }
    Ok(())
}

fn opt<T: std::str::FromStr>(o: &Opts, k: &str, default: T) -> Result<T, String> {
    match o.get(k) {
        None => Ok(default),
        Some(v) => v.parse().map_err(|_| format!("bad value for --{k}: {v}")),
    }
}

/// --gray, or the default: a share, 0 to 1.
fn gray_opt(o: &Opts) -> Result<f32, String> {
    let g: f32 = opt(o, "gray", GRAY_DEFAULT)?;
    if !(0.0..=1.0).contains(&g) {
        return Err(format!("--gray {g}: must be from 0 to 1"));
    }
    Ok(g)
}

/// --turn, or `default`, degrees.
fn turn_opt(o: &Opts, default: f64) -> Result<f64, String> {
    let t: f64 = opt(o, "turn", default)?;
    if !(-360.0..=360.0).contains(&t) {
        return Err(format!("--turn {t}: must be from -360 to 360"));
    }
    Ok(t)
}

/// --dpi, or `default`: a positive resolution, at most 9600.
fn dpi_opt(o: &Opts, default: u32) -> Result<u32, String> {
    let dpi: u32 = opt(o, "dpi", default)?;
    if !(1..=9600).contains(&dpi) {
        return Err(format!("--dpi {dpi}: must be from 1 to 9600"));
    }
    Ok(dpi)
}

/// Caption for a chart made from `input`: --caption, or else the first
/// line of `<input stem>.caption.txt` beside the picture. It travels with
/// the chart as metadata and, printed, under it; never drawn into the picture.
fn caption_for(input: &str, o: &Opts) -> Result<Option<String>, String> {
    if let Some(c) = o.get("caption") {
        return Ok(Some(c.clone()));
    }
    let side = std::path::Path::new(input).with_extension("caption.txt");
    match std::fs::read_to_string(&side) {
        Ok(t) => Ok(t.lines().map(str::trim).find(|l| !l.is_empty()).map(String::from)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", side.display())),
    }
}

/// PNG with the chart's description and the caption, if any, in its standard
/// text fields (Description, Copyright), where viewers and image tools show
/// them.
fn save_png(img: &image::RgbImage, out: &str, about: &str, caption: Option<&str>) -> Result<(), String> {
    let f = std::fs::File::create(out).map_err(|e| format!("{out}: {e}"))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), img.width(), img.height());
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.add_itxt_chunk("Software".into(), format!("astrolabel, symbology {SYMBOLOGY_VERSION}")).map_err(|e| e.to_string())?;
    if !about.is_empty() {
        enc.add_itxt_chunk("Description".into(), about.into()).map_err(|e| e.to_string())?;
    }
    if let Some(c) = caption {
        enc.add_itxt_chunk("Copyright".into(), c.into()).map_err(|e| e.to_string())?;
    }
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(img.as_raw()).map_err(|e| e.to_string())?;
    w.finish().map_err(|e| e.to_string())
}

/// The sRGB sent for each mix of toners, by [`toner_mix`]: a single toner as
/// its pure primary, which a printer makes with that toner alone (as the
/// tone curves were measured); a mix of colors as the color that mix makes on
/// paper (Ghostscript's default CMYK profile, solid toners), not the pure
/// RGB, whose c+m+y would be 0 0 0 like the black lines. A printer makes
/// these from the same toners, but with each running on to the black line's
/// edge, so when its toner planes land a little off each other, colored
/// toner slides under the black instead of opening a sliver of paper; at big
/// cells those slivers made blotches that follow the cells. Black: 0 0 0.
const TONER_RGB: [[u8; 3]; 9] = [
    [255, 255, 255], // paper
    [0, 255, 255],   // c
    [255, 0, 255],   // m
    [46, 48, 146],   // c m
    [255, 255, 0],   // y
    [0, 166, 80],    // c y
    [237, 28, 36],   // m y
    [54, 54, 57],    // c m y
    [0, 0, 0],       // k, over anything
];

/// Index in [`TONER_RGB`] of the toners at pixel `k`: c | m << 1 | y << 2,
/// or 8 where black covers them.
fn toner_mix(planes: &[Vec<u8>; 4], k: usize) -> u8 {
    if planes[3][k] != 0 {
        8
    } else {
        planes[0][k] | planes[1][k] << 1 | planes[2][k] << 2
    }
}

/// A sheet as a PNG at full resolution, every printer pixel the solid color
/// the PDF gives it (see [`pdf_pages`]): 1-bit gray for `mono`, else the
/// [`TONER_RGB`] palette. Its resolution is `dpi`; `about` and the caption go in
/// its text fields, as in [`save_png`].
fn save_sheet_png(sep: &astrolabel_core::encode::Separations, dpi: u32, mono: bool, out: &str, about: &str, caption: Option<&str>) -> Result<(), String> {
    let (w, h) = (sep.width, sep.height);
    let f = std::fs::File::create(out).map_err(|e| format!("{out}: {e}"))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    let ppm = (dpi as f64 / 0.0254).round() as u32;
    enc.set_pixel_dims(Some(png::PixelDimensions { xppu: ppm, yppu: ppm, unit: png::Unit::Meter }));
    // Palette index (or gray bit) of each pixel.
    let (bits, index): (usize, Box<dyn Fn(usize) -> u8>) = if mono {
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::One);
        (1, Box::new(|k| 1 - sep.planes[3][k]))
    } else {
        enc.set_color(png::ColorType::Indexed);
        enc.set_depth(png::BitDepth::Four);
        enc.set_palette(TONER_RGB.concat());
        (4, Box::new(|k| toner_mix(&sep.planes, k)))
    };
    enc.add_itxt_chunk("Software".into(), format!("astrolabel, symbology {SYMBOLOGY_VERSION}")).map_err(|e| e.to_string())?;
    enc.add_itxt_chunk("Description".into(), about.into()).map_err(|e| e.to_string())?;
    if let Some(c) = caption {
        enc.add_itxt_chunk("Copyright".into(), c.into()).map_err(|e| e.to_string())?;
    }
    let row_bytes = (bits * w).div_ceil(8);
    let mut data = vec![0u8; row_bytes * h];
    for y in 0..h {
        for x in 0..w {
            let v = index(y * w + x);
            let bit = bits * x;
            data[y * row_bytes + bit / 8] |= v << (8 - bits - bit % 8);
        }
    }
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(&data).map_err(|e| e.to_string())?;
    wr.finish().map_err(|e| e.to_string())
}

/// Metadata text on one line: `text`'s lines joined by "; ".
fn one_line(text: &str) -> String {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("; ")
}

/// Tell the user how to show a screen chart.
fn print_view_hint(out: &str) {
    let name = std::path::Path::new(out).file_name().map_or(out.into(), |n| n.to_string_lossy());
    println!("show 1:1 with screen/index.html?img={name}");
}

/// The picture `input`, or without one a flat gray of `w` x `h` (the
/// screen tone of --gray's coverage).
fn picture_or_gray(input: Option<&str>, o: &Opts, w: u32, h: u32) -> Result<image::RgbImage, String> {
    match input {
        Some(input) => calib::load_upright(input),
        None => {
            let v = ((1.0 - gray_opt(o)?) * 255.0).round() as u8;
            Ok(image::RgbImage::from_pixel(w.max(1), h.max(1), image::Rgb([v; 3])))
        }
    }
}

/// `img` in gray (its luma) with --mono, for screen charts.
fn mono_screen(img: image::RgbImage, o: &Opts) -> image::RgbImage {
    if !is_mono(o) {
        return img;
    }
    let mut img = img;
    for p in img.pixels_mut() {
        let y = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).round() as u8;
        p.0 = [y; 3];
    }
    img
}

/// --mono, or --mono-deep, which implies it.
fn is_mono(o: &Opts) -> bool {
    o.contains_key("mono") || o.contains_key("mono-deep")
}

/// The picture argument, if any.
fn picture_arg(pos: &[String]) -> Result<Option<&str>, String> {
    match pos {
        [input] => Ok(Some(input.as_str())),
        [] => Ok(None),
        _ => Err(format!("encode takes one picture, not {}: {}", pos.len(), pos.join(", "))),
    }
}

/// [`caption_for`] a picture, if any; fails if a PDF wanted can't show it.
fn caption_opt(input: Option<&str>, o: &Opts) -> Result<Option<String>, String> {
    let caption = match input {
        Some(i) => caption_for(i, o)?,
        None => o.get("caption").cloned(),
    };
    if o.contains_key("out.pdf") {
        caption.as_deref().map_or(Ok(()), pdf_can_show)?;
    }
    Ok(caption)
}

/// A chart for a screen (see `screen_chart`): the picture (or plain gray)
/// scaled to the largest whole-cell size that fits --size-px (default
/// 3840x2160).
fn cmd_screen(pos: &[String], o: &Opts) -> Result<(), String> {
    let input = picture_arg(pos)?;
    want_output(o)?;
    let codes = chart_codes(o)?;
    let origin = parse_origin(o)?;
    let dpi = dpi_opt(o, SCREEN_DPI)?;
    let cell = screen_cell(o, dpi)?;
    let (cw, ch) = size_px(o, dpi, (3840, 2160))?;
    let caption = caption_opt(input, o)?;
    let src = mono_screen(picture_or_gray(input, o, cw, ch)?, o);
    // The largest whole-cell size of the picture's shape that fits (Lanczos,
    // sharpening gently when enlarging so detail survives on screen).
    if (cw.min(ch) as usize) < cell {
        return Err("output would be empty".into());
    }
    let src = fit_picture(&src, cw, ch, cell);
    let (cols, rows) = (src.width() as usize / cell, src.height() as usize / cell);
    payload_fits(&codes, cols * rows)?;
    let (w, h) = (cols * cell, rows * cell);
    let mut img = image::RgbImage::new(w as u32, h as u32);
    screen_chart(&src, &mut img, cell, origin, &codes, o)?;
    let about = format!("Astrolabel screen chart; {cols} x {rows} cells of {cell} px; origin {} {}", origin.0, origin.1);
    let wrote = save_screen(&img, o, dpi, &about, caption.as_deref())?;
    println!("wrote {}: {about}", wrote.join(", "));
    Ok(())
}

/// The most device px an output may have: a full sheet at 4800 dpi.
const MAX_PX: f64 = 2e9;

/// The output size in device px: --size-px <w>x<h>, else --size-mm <w>x<h>
/// at `dpi`, else `default`; at most [`MAX_PX`] in all.
fn size_px(o: &Opts, dpi: u32, default: (u32, u32)) -> Result<(u32, u32), String> {
    let pair = |k: &str| -> Result<Option<(f64, f64)>, String> {
        let Some(v) = o.get(k) else { return Ok(None) };
        let bad = || format!("--{k} wants <w>x<h>, not {v}");
        let (a, b) = v.split_once('x').ok_or_else(bad)?;
        Ok(Some((a.trim().parse().map_err(|_| bad())?, b.trim().parse().map_err(|_| bad())?)))
    };
    let (w, h) = if let Some((w, h)) = pair("size-px")? {
        (w.floor(), h.floor())
    } else if let Some((w, h)) = pair("size-mm")? {
        let px = |mm: f64| (mm / 25.4 * dpi as f64).round();
        (px(w), px(h))
    } else {
        (default.0 as f64, default.1 as f64)
    };
    // Not `w < 1.0`, which NaN would pass.
    if !(w >= 1.0 && h >= 1.0) {
        return Err("output would be empty".into());
    }
    if w * h > MAX_PX {
        return Err(format!("output would be {w} x {h} px: too large"));
    }
    Ok((w as u32, h as u32))
}

/// Cell size in device px: --cell-px, else --cell-mm at `dpi`, else
/// `default`.
fn cell_px(o: &Opts, dpi: u32, default: f64) -> Result<f64, String> {
    let px = match (o.contains_key("cell-px"), o.contains_key("cell-mm")) {
        (true, _) => opt(o, "cell-px", default)?,
        (false, true) => opt::<f64>(o, "cell-mm", 0.0)? / 25.4 * dpi as f64,
        _ => default,
    };
    if px > 0.0 {
        Ok(px)
    } else {
        Err("cell size must be positive".into())
    }
}

/// `px` in whole device px, if a chart with such cells can be read.
fn whole_cell(px: f64) -> Result<f64, String> {
    use astrolabel_core::chart::MIN_CELL_PX;
    let whole = px.round();
    if whole < MIN_CELL_PX {
        return Err(format!("cells would be {whole} px: under {MIN_CELL_PX} px a chart can't be read; use larger cells or a higher --dpi"));
    }
    Ok(whole)
}

/// A screen chart's cell size: whole px (default 12).
fn screen_cell(o: &Opts, dpi: u32) -> Result<usize, String> {
    Ok(whole_cell(cell_px(o, dpi, 12.0)?)? as usize)
}

/// Fail unless --out names an output.
fn want_output(o: &Opts) -> Result<(), String> {
    if ["out.pdf", "out.png", "out.tiff"].iter().any(|k| o.contains_key(*k)) {
        Ok(())
    } else {
        Err("encode wants --out <file> (.pdf, .png or .tif)".into())
    }
}

/// How much a screen chart's hatch lines darken it.
const SCREEN_STRENGTH: f64 = 0.5;
/// A screen chart's hatch line, as a share of its period.
const SCREEN_HATCH_WIDTH: f32 = 0.5;
/// How far a screen chart lifts pure black, so the deepest shadows still
/// carry hatch lines.
const SCREEN_BLACK: f64 = 0.06;

/// --dpi of screen charts: CSS px, so a PDF viewer at 100 % shows them
/// about 1:1, and --size-mm means about what it says.
const SCREEN_DPI: u32 = 96;

/// Write a screen image to each --out given (PDF, PNG, TIFF); returns
/// the paths written.
fn save_screen<'a>(img: &image::RgbImage, o: &'a Opts, dpi: u32, about: &str, caption: Option<&str>) -> Result<Vec<&'a str>, String> {
    let mut wrote = vec![];
    if let Some(path) = o.get("out.pdf") {
        std::fs::write(path, pdf_rgb(img, dpi, about, caption)).map_err(|e| format!("{path}: {e}"))?;
        wrote.push(path.as_str());
    }
    if let Some(path) = o.get("out.png") {
        save_png(img, path, about, caption)?;
        wrote.push(path.as_str());
    }
    if let Some(path) = o.get("out.tiff") {
        write_rgb_tiff(img, dpi, about, caption, path)?;
        wrote.push(path.as_str());
    }
    if let Some(path) = o.get("out.png") {
        print_view_hint(path);
    }
    Ok(wrote)
}

/// `--origin x,y` (default 0,0): an address, so within the address space.
/// One outside it would print the same cells as its address within, and
/// decode as that one.
fn parse_origin(o: &Opts) -> Result<(i64, i64), String> {
    let Some(s) = o.get("origin") else { return Ok((0, 0)) };
    let (a, b) = s.split_once(',').ok_or("--origin wants x,y")?;
    let (x, y): (i64, i64) = (a.trim().parse().map_err(|_| "bad origin")?, b.trim().parse().map_err(|_| "bad origin")?);
    let codes = CodeSet::chart();
    let (px, py) = (codes.period_x() as i64, codes.period_y() as i64);
    if !(0..px).contains(&x) || !(0..py).contains(&y) {
        return Err(format!(
            "--origin {x},{y} is outside the address space (0 to {} by 0 to {}): the same cells are at {},{}",
            px - 1,
            py - 1,
            x.rem_euclid(px),
            y.rem_euclid(py)
        ));
    }
    Ok((x, y))
}

/// Screen chart: the picture in continuous tone, each cell's
/// hatch lines darkening it softly (by [`SCREEN_STRENGTH`], each line
/// [`SCREEN_HATCH_WIDTH`] of the period), drawn as charts draw them, turned
/// --turn (default as printed, so the app shows the picture upright), and
/// anti-aliased from 4 x 4 samples per screen pixel. A screen shows any
/// tone exactly, so nothing is screened and the hatch lines need no fixed pixel
/// widths. Darkening is proportional to the pixel's value, keeping the
/// picture's color; [`SCREEN_BLACK`] lifts pure black so the deepest
/// shadows still carry hatch lines.
fn screen_chart(src: &image::RgbImage, img: &mut image::RgbImage, cell: usize, origin: (i64, i64), codes: &CodeSet, o: &Opts) -> Result<(), String> {
    use astrolabel_core::chart::{hatch_at, tilted_map, CELL, PERIOD, TILT_DEG};
    let (strength, width, black) = (SCREEN_STRENGTH, SCREEN_HATCH_WIDTH, SCREEN_BLACK);
    let turn = turn_opt(o, TILT_DEG)?;
    let (w, h) = (img.width() as usize, img.height() as usize);
    // Chart px per screen px.
    let scale = CELL as f64 / cell as f64;
    let map = tilted_map((w as f64 * scale).round() as usize, (h as f64 * scale).round() as usize, turn);
    let (gx0, gy0) = ((origin.0 * CELL as i64) as f64, (origin.1 * CELL as i64) as f64);
    let mut cache = HashMap::new();
    const SS: usize = 4;
    for y in 0..h {
        for x in 0..w {
            let mut on = 0usize;
            for sy in 0..SS {
                for sx in 0..SS {
                    let (px, py) = ((x as f64 + (sx as f64 + 0.5) / SS as f64) * scale, (y as f64 + (sy as f64 + 0.5) / SS as f64) * scale);
                    let (mx, my) = map(px, py);
                    let (cx, cy) = (gx0 + mx, gy0 + my);
                    let c = ((cx / CELL as f64).floor() as i64, (cy / CELL as f64).floor() as i64);
                    let bit = *cache.entry(c).or_insert_with(|| codes.cell_bit(c.0, c.1));
                    on += hatch_at(cx, cy, bit, width * PERIOD as f32) as usize;
                }
            }
            let dark = strength * on as f64 / (SS * SS) as f64;
            let p = src.get_pixel(x as u32, y as u32).0;
            let q = p.map(|c| {
                let c = c as f64 / 255.0;
                ((black + (1.0 - black) * c) * (1.0 - dark) * 255.0).round().clamp(0.0, 255.0) as u8
            });
            img.put_pixel(x as u32, y as u32, image::Rgb(q));
        }
        if cache.len() > 1 << 16 {
            cache.clear();
        }
    }
    Ok(())
}

/// Scale `src` to the largest size that fits `cw` x `ch` in whole cells.
/// Enlargements get an unsharp mask (sigma 2 px, 60 %, threshold 2 levels).
fn fit_picture(src: &image::RgbImage, cw: u32, ch: u32, cell: usize) -> image::RgbImage {
    let c = cell as u32;
    let s = (cw as f64 / src.width() as f64).min(ch as f64 / src.height() as f64);
    // (The small allowance keeps a side that should fit exactly, such as cw,
    // from losing a cell to rounding.)
    let w = ((src.width() as f64 * s + 1e-6) as u32 / c).max(1) * c;
    let h = ((src.height() as f64 * s + 1e-6) as u32 / c).max(1) * c;
    if (w, h) == src.dimensions() {
        return src.clone();
    }
    let big = image::imageops::resize(src, w, h, image::imageops::FilterType::Lanczos3);
    if s <= 1.0 {
        return big;
    }
    let blur = image::imageops::blur(&big, 2.0);
    let mut out = big.clone();
    for (o, b) in out.pixels_mut().zip(blur.pixels()) {
        for k in 0..3 {
            let d = o.0[k] as f64 - b.0[k] as f64;
            if d.abs() >= 2.0 {
                o.0[k] = (o.0[k] as f64 + 0.6 * d).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// A chart (see astrolabel_core::chart) filling the sheet: the picture's
/// colors as toner hatch lines, black only with --mono; without a picture, a flat
/// gray chart in black toner (--gray).
fn cmd_encode(pos: &[String], o: &Opts) -> Result<(), String> {
    use astrolabel_core::chart::{coverage_for, CELL};
    if o.contains_key("puzzle") {
        return cmd_puzzle(pos, o);
    }
    if o.contains_key("screen") {
        return cmd_screen(pos, o);
    }
    let input = picture_arg(pos)?;
    want_output(o)?;
    let (pdf, png, tiff) = (o.get("out.pdf"), o.get("out.png"), o.get("out.tiff"));
    let codes = chart_codes(o)?;
    let deep = o.contains_key("mono-deep");
    let dpi = dpi_opt(o, 600)?;
    let origin = parse_origin(o)?;
    let caption = caption_opt(input, o)?;
    // Cells keep their size on paper at any --dpi: PRINT_CELL px at 600 dpi
    // (1.355 mm), or --cell-px, --cell-mm or the --tones' (chart_cell). `scale`:
    // chart px per device px.
    let cell_dev = chart_cell(o, dpi)?;
    let scale = CELL as f64 / cell_dev;
    let tones = tones(o, cell_dev / dpi as f64 * 25.4)?;
    let tones = tones.as_ref();
    let mm = |v: f64| (v / 25.4 * dpi as f64).round() as u32;
    let (sw, sh) = size_px(o, dpi, (mm(FILL_MM.0), mm(FILL_MM.1)))?;
    let cells = |px: u32| ((px as f64 / cell_dev + 1e-9).floor() * cell_dev).round() as usize;
    let (mut w, mut h) = (cells(sw), cells(sh));
    // A picture keeps its shape: the chart shrinks to it, to the nearest
    // whole cell (stretching it under half a cell).
    let src = match input {
        Some(input) => Some(calib::load_upright(input)?),
        None => None,
    };
    if let Some(src) = &src {
        let aspect = src.width() as f64 / src.height() as f64;
        let nearest = |px: f64, max: usize| (((px / cell_dev).round() * cell_dev).round() as usize).min(max);
        if aspect > w as f64 / h as f64 {
            h = nearest(w as f64 / aspect, h);
        } else {
            w = nearest(h as f64 * aspect, w);
        }
    }
    let (w, h) = (w, h);
    if w == 0 || h == 0 {
        return Err("output would be empty".into());
    }
    payload_fits(&codes, ((w as f64 * scale / CELL as f64) * (h as f64 * scale / CELL as f64)) as usize)?;
    // Toner coverage per device pixel: black only with --mono (or without a
    // picture), else the picture's colors as CMYK hatch lines, yellow lifting the
    // highlights to the floor.
    let mono = is_mono(o) || input.is_none();
    let turn = chart_turn(o)?;
    let fill_planes =
        |cov: &(dyn Fn(usize, usize) -> [f32; 4] + Sync)| astrolabel_core::chart::encode_chart_cmyk_scaled(w, h, origin, turn, scale, &codes, cov);
    let planes = match &src {
        Some(src) => {
            let big = resize_triangle(src, w as u32, h as u32);
            let raw = big.as_raw();
            let px = |x: usize, y: usize| {
                let k = (y * w + x) * 3;
                [raw[k], raw[k + 1], raw[k + 2]].map(|v| v as f32 / 255.0)
            };
            let luma = |x: usize, y: usize| {
                let [r, g, b] = px(x, y);
                0.299 * r + 0.587 * g + 0.114 * b
            };
            // With --mono-deep, the picture's darkest tone (its 99.5th
            // percentile) becomes solid, so its darks reach past the ceiling.
            let gain = if deep { deep_gain((0..w * h).step_by(7).map(|n| 1.0 - luma(n % w, n / w)).collect()) } else { 1.0 };
            if mono {
                fill_planes(&|x, y| deep_coverage((1.0 - luma(x, y)) * gain, deep, tones))
            } else {
                fill_planes(&|x, y| {
                    let [r, g, b] = px(x, y);
                    hatch_color(r, g, b, tones)
                })
            }
        }
        None => {
            let g = coverage_for(gray_opt(o)?);
            fill_planes(&|_, _| [0.0, 0.0, 0.0, g])
        }
    };
    // Turned, the sheet covers more chart than its size: warn if it runs
    // past the end of the code's period, where addresses wrap to its start.
    let (ex, ey) = astrolabel_core::chart::tilted_extent((w as f64 * scale).round() as usize, (h as f64 * scale).round() as usize, turn);
    let (px, py) = (codes.period_x() as f64, codes.period_y() as f64);
    let (endx, endy) = (origin.0 as f64 + ex, origin.1 as f64 + ey);
    if origin.0 < 0 || origin.1 < 0 || endx > px || endy > py {
        eprintln!(
            "warning: the turned chart covers cells {}..{:.0} x {}..{:.0}, past the code's period ({px} x {py}): addresses there wrap to the period's start",
            origin.0, endx, origin.1, endy
        );
    }
    let sep = astrolabel_core::encode::Separations { width: w, height: h, planes };
    let names = ["cyan", "magenta", "yellow", "black"];
    let cov = (0..4)
        .map(|c| format!("{} {:.1}%", names[c], 100.0 * sep.planes[c].iter().map(|&v| v as f64).sum::<f64>() / (w * h) as f64))
        .collect::<Vec<_>>()
        .join(", ");
    let meta = format!(
        "Astrolabel chart\nsymbology {SYMBOLOGY_VERSION}\nturned {} deg\ncells {} x {} (turned: chart cells {} to {:.0} x {} to {:.0})\norigin {} {}\ncell_px {cell_dev:.2}\ndpi {dpi}\nsize_mm {:.2} x {:.2}\ncoverage {cov}\n",
        turn,
        (w as f64 * scale / CELL as f64).round(),
        (h as f64 * scale / CELL as f64).round(),
        origin.0,
        endx,
        origin.1,
        endy,
        origin.0,
        origin.1,
        w as f64 / dpi as f64 * 25.4,
        h as f64 / dpi as f64 * 25.4,
    );
    let about = one_line(&meta);
    let mut wrote = vec![];
    if let Some(path) = pdf {
        std::fs::write(path, pdf_page(&sep, dpi, mono && !deep, &about, caption.as_deref(), &[])).map_err(|e| format!("{path}: {e}"))?;
        wrote.push(path.as_str());
    }
    if let Some(path) = png {
        save_sheet_png(&sep, dpi, mono && !deep, path, &about, caption.as_deref())?;
        wrote.push(path);
    }
    if let Some(path) = tiff {
        write_cmyk_tiff(&sep, dpi, &about, caption.as_deref(), path)?;
        wrote.push(path);
    }
    print!("wrote {}\n{meta}", wrote.join(", "));
    Ok(())
}

/// Hatch coverages (C, M, Y, K) for a color in color charts: its toner
/// tones, through the printer's measured curves (unless `linear`), then
/// [`astrolabel_core::chart::color_coverage`].
fn hatch_color(r: f32, g: f32, b: f32, tones: Option<&Tones>) -> [f32; 4] {
    use astrolabel_core::chart::{color_coverage, HATCH_GCR};
    let t = rgb_to_cmyk(r, g, b, HATCH_GCR);
    let t = tones.map_or(t, |c| c.coverages(t));
    color_coverage(t, astrolabel_core::encode::YELLOW)
}

/// Today's date as YYYY-MM-DD, for labeling test sheets: local, from
/// `date`, else UTC.
fn today() -> String {
    if let Ok(o) = std::process::Command::new("date").arg("+%F").output() {
        let d = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if o.status.success() && d.len() == 10 {
            return d;
        }
    }
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400) as i64;
    // Civil from days (H. Hinnant).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + (m <= 2) as i64)
}

/// A Letter sheet for checking how a printer prints charts. Every patch
/// is drawn by the encoder's own hatch line function at the chart's spacing and
/// turn, its left half with one hatch line direction (22.5 deg as seen), its right
/// half with the other (112.5 deg), so the two can be compared side by side.
/// Left: each colored toner at five coverages, alone and with black hatch lines at
/// 0.15, 0.25 and 0.40 (color fills around the black, as in dark colors).
/// Right: black alone at every pair of directions (0 / 90, 22.5 / 112.5,
/// 45 / 135, 67.5 / 157.5), to compare printers; below it, dark colors
/// through the color hatch line encoder, as charts print them.
fn cmd_calibrate(pos: &[String], o: &Opts) -> Result<(), String> {
    use astrolabel_core::chart::{hatch_at, CELL, PERIOD, TILT_DEG};
    if !pos.is_empty() {
        return Err(format!("calibrate takes no {}; a photo goes after --image", pos[0]));
    }
    // --out prints the calibration sheet; --image measures a photo or scan
    // of it (into the --tones file, if given).
    let image = o.get("image");
    let out_path = o.get("out.pdf");
    if image.is_none() && out_path.is_none() {
        return Err("calibrate wants --out <file.pdf> or --image <file>".into());
    }
    let tones_path = o.get("tones");
    if tones_path.is_some() && image.is_none() {
        return Err("calibrate --tones is written from --image <file>".into());
    }
    // The title: name, date and any --caption (the page is a full Letter
    // sheet, so no room for one under it).
    let caption = o.get("caption");
    caption.map_or(Ok(()), |c| pdf_can_show(c))?;
    let title = match caption {
        Some(c) => format!("Astrolabel Calibration   {}   {c}", today()),
        None => format!("Astrolabel Calibration   {}", today()),
    };
    let dpi = 600;
    let mm = |v: f64| (v * dpi as f64 / 25.4).round() as usize;
    let (w, h) = (mm(215.9), mm(279.4));
    let codes = CodeSet::chart();
    // Fixed, so every sheet has the same addresses (those of the release's).
    let origin = (1580i64, 1500i64);
    let (gx0, gy0) = ((origin.0 * CELL as i64) as f64, (origin.1 * CELL as i64) as f64);
    let chart_turn = turn_opt(o, TILT_DEG)?;
    // The sheet says its turn in half degrees.
    if (chart_turn * 2.0).fract() != 0.0 {
        return Err("calibrate --turn must be a multiple of 0.5".into());
    }
    // The patches' cell size: whole px at 600 dpi (the sheet says it).
    let chart_cell: i64 = match o.get("cell-mm") {
        None => astrolabel_core::chart::PRINT_CELL as i64,
        Some(_) => {
            let c = (opt::<f64>(o, "cell-mm", 0.0)? / 25.4 * 600.0).round() as i64;
            if !calib::CELLS.contains(&c) {
                return Err(format!("calibrate --cell-mm must be {} to {} mm", calib::cell_mm(*calib::CELLS.start()), calib::cell_mm(*calib::CELLS.end())));
            }
            c
        }
    };
    // The sheet's Astrolabel patches: three references (fixed turn and
    // addresses, far from the sheet's own) and one at the sheet's turn.
    let ref_g0 = ((REF_ORIGIN.0 * CELL as i64) as f64, (REF_ORIGIN.1 * CELL as i64) as f64);
    let marks = calib::Marks {
        h,
        size: mm(25.0) as f64,
        refs: [(mm(10.0), mm(10.0)), (w - mm(35.0), mm(10.0)), (w - mm(35.0), mm(245.0))].map(|(x, y)| (x as f64, y as f64)).to_vec(),
        ref_frame: calib::Frame::new(w, h, TILT_DEG, ref_g0),
        turn_patch: (mm(160.0) as f64, mm(186.0) as f64),
    };
    // The sheet: tone calibration. Per toner a plain ramp the printer screens
    // itself (0-100 %) and chart hatch lines at 10-80 % coverage below it, then
    // hatch lines inside 75 % hatch lines of another toner (every pair of
    // colored toners; magenta in yellow as in oranges), each
    // from 0 % (the outer lines alone, what the row is read against); a photo of it,
    // measured by `calibrate --image` (calib.rs), gives the coverage that looks
    // like each plain tone (chart::HATCH_COVERAGE / HATCH_LOOKS).
    let sheet3 = |chart_turn: f64, chart_cell: i64| {
        let mut planes: [Vec<u8>; 4] = std::array::from_fn(|_| vec![0u8; w * h]);
        let mut rects: Vec<Rect> = Vec::new();
        let mut labels: Vec<Label> = Vec::new();
        let (pw, pitch, rpitch) = (mm(13.0), mm(15.0), mm(16.0));
        let mut patches: Vec<calib::Patch> = Vec::new();
        let patch = |toner, kind, pct: usize, coverage: Option<f64>, x: usize, y: usize| calib::Patch {
            toner,
            kind,
            pct: pct as u32,
            coverage,
            x: x as f64,
            y: y as f64,
            w: pw as f64,
            h: pw as f64,
        };
        let x0 = (w - (10 * pitch + pw)) / 2;
        let top = mm(48.0);
        labels.push((mm(40.0), mm(25.0), 16.0, title.clone()));
        labels.push((mm(40.0), mm(32.0), 7.0, "Tone calibration: photograph or scan flat and evenly lit, then run".into()));
        labels.push((mm(40.0), mm(36.0), 7.0, "astrolabel calibrate --image <file> --tones <file>.".into()));
        for i in 0..=10 {
            labels.push((x0 + i * pitch, top - mm(3.0), 7.0, format!("{}%", i * 10)));
        }
        // Chart frames, sheet px → chart px: the sheet's own, the
        // references', and the turn patch's: turned about its center, where
        // its address says the turn (calib::turn_address).
        let (main, refs) = (astrolabel_core::chart::tilted_map(w, h, chart_turn), astrolabel_core::chart::tilted_map(w, h, TILT_DEG));
        let tc = (marks.turn_patch.0 + marks.size / 2.0, marks.turn_patch.1 + marks.size / 2.0);
        let ta = calib::turn_address(chart_turn, chart_cell);
        // Chart px per sheet px: cells of `chart_cell` sheet px.
        let k = CELL as f64 / chart_cell as f64;
        let (sn, cs) = chart_turn.to_radians().sin_cos();
        type ChartMap<'a> = Box<dyn Fn(f64, f64) -> (f64, f64) + 'a>;
        let frames: [ChartMap; 3] = [
            Box::new(move |x, y| {
                let (mx, my) = main(x, y);
                (gx0 + k * mx, gy0 + k * my)
            }),
            Box::new(|x, y| {
                let (mx, my) = refs(x, y);
                (ref_g0.0 + mx, ref_g0.1 + my)
            }),
            Box::new(move |x, y| {
                let (dx, dy) = (x - tc.0, y - tc.1);
                ((ta.0 as f64 + 0.5) * CELL as f64 + cs * dx + sn * dy, (ta.1 as f64 + 0.5) * CELL as f64 - sn * dx + cs * dy)
            }),
        ];
        let mut cache = std::collections::HashMap::new();
        // Hatch lines of coverages `cov` in a `size` patch of frame `f`, as
        // the chart draws them; returns each toner's share of its pixels.
        let mut lines = |x0: usize, y0: usize, size: usize, cov: [f32; 4], f: usize| -> [f64; 4] {
            let mut n = [0usize; 4];
            for y in y0..y0 + size {
                for x in x0..x0 + size {
                    let (cx, cy) = frames[f](x as f64 + 0.5, y as f64 + 0.5);
                    let cell = ((cx / CELL as f64).floor() as i64, (cy / CELL as f64).floor() as i64);
                    let bit = *cache.entry(cell).or_insert_with(|| codes.cell_bit(cell.0, cell.1));
                    for t in 0..4 {
                        if hatch_at(cx, cy, bit, cov[t] * PERIOD as f32) {
                            planes[t][y * w + x] = 1;
                            n[t] += 1;
                        }
                    }
                }
            }
            n.map(|v| v as f64 / (size * size) as f64)
        };
        let toners = [("c", "cyan"), ("m", "magenta"), ("y", "yellow"), ("k", "black")];
        let mut y = top;
        for (t, (_, name)) in toners.iter().enumerate() {
            labels.push((mm(5.0), y + pw / 2 + 20, 7.0, format!("{name} plain")));
            for i in 0..=10 {
                let v = i as f32 / 10.0;
                // The toner's plain tone as sRGB: what the chart asks for.
                let rgb = match t {
                    0 => [1.0 - v, 1.0, 1.0],
                    1 => [1.0, 1.0 - v, 1.0],
                    2 => [1.0, 1.0, 1.0 - v],
                    _ => [1.0 - v; 3],
                };
                let x = x0 + i * pitch;
                rects.push((x, y, pw, pw, rgb));
                patches.push(patch(t, "plain", i * 10, None, x, y));
            }
            y += rpitch;
            labels.push((mm(5.0), y + pw / 2 + 20, 7.0, format!("{name} hatched")));
            for i in 1..=8 {
                let mut cov = [0.0f32; 4];
                cov[t] = i as f32 / 10.0;
                let x = x0 + i * pitch;
                let got = lines(x, y, pw, cov, 0)[t];
                patches.push(patch(t, "chart", i * 10, Some(got), x, y));
            }
            y += rpitch;
        }
        for (inner, outer, kind) in [(1, 0, "in c"), (2, 0, "in c"), (0, 1, "in m"), (2, 1, "in m"), (0, 2, "in y"), (1, 2, "in y")] {
            labels.push((mm(5.0), y + pw / 2 + 20, 7.0, format!("{} in {}", toners[inner].1, toners[outer].1)));
            for i in 0..=7 {
                let x = x0 + i * pitch;
                let mut cov = [0.0f32; 4];
                (cov[inner], cov[outer]) = (i as f32 / 10.0, 0.75);
                let got = lines(x, y, pw, cov, 0)[inner];
                patches.push(patch(inner, kind, i * 10, Some(got), x, y));
            }
            y += rpitch;
        }
        // The Astrolabel patches that place the sheet and give its turn.
        let gray = [0.0, 0.0, 0.0, astrolabel_core::chart::coverage_for(MARK_GRAY)];
        let size = marks.size as usize;
        for &(x, y) in &marks.refs {
            lines(x as usize, y as usize, size, gray, 1);
        }
        let (tx, ty) = (marks.turn_patch.0 as usize, marks.turn_patch.1 as usize);
        lines(tx, ty, size, gray, 2);
        labels.push((tx, ty + size + mm(4.0), 7.0, format!("turn {chart_turn} deg, cells {} mm", calib::cell_mm(chart_cell))));
        ((astrolabel_core::encode::Separations { width: w, height: h, planes }, rects, labels), patches)
    };
    // With --image: find the sheet and its turn and cell size, measure it
    // at those, write the tones.
    if let Some(image) = image {
        let photo = calib::load(image)?;
        let (place, turn, cell, report) = calib::locate(&photo, &marks)?;
        print!("{report}");
        let (report, measured) = calib::measure(&photo, &place, &sheet3(turn, cell).1)?;
        print!("{report}");
        match tones_path {
            Some(path) => {
                std::fs::write(path, calib::tones_json(&measured, caption.map(String::as_str), turn, calib::cell_mm(cell)))
                    .map_err(|e| format!("{path}: {e}"))?;
                println!("wrote {path} (for encode --tones)");
            }
            None => println!("to write these tone curves, use --tones <file>"),
        }
    }
    let Some(out_path) = out_path else { return Ok(()) };
    let (sep, rects, labels) = sheet3(chart_turn, chart_cell).0;
    let refs: Vec<Page> = vec![(&sep, rects.as_slice(), labels.as_slice())];
    std::fs::write(out_path, pdf_pages(&refs, dpi, false, &caption.map_or("Astrolabel calibration".into(), |c| format!("Astrolabel calibration; {c}")), None))
        .map_err(|e| format!("{out_path}: {e}"))?;
    println!("wrote {out_path}");
    Ok(())
}

/// For --mono-deep: the gain that makes a picture's darkest tone (the
/// 99.5th percentile of `dark`) solid.
fn deep_gain(mut dark: Vec<f32>) -> f32 {
    dark.sort_by(f32::total_cmp);
    1.0 / dark[dark.len() * 995 / 1000].max(0.05)
}

/// Hatch coverages (C, M, Y, K) for a black-only darkness: black hatch lines
/// through the printer's measured black curve (unless `linear`), and with
/// `deep`, darks past the ceiling also get cyan and magenta hatch lines that fill
/// the gaps (narrower ones would lie hidden under the black).
fn deep_coverage(dark: f32, deep: bool, tones: Option<&Tones>) -> [f32; 4] {
    use astrolabel_core::chart::{coverage_for, CEILING};
    let dark = dark.clamp(0.0, 1.0);
    let fill = if deep && dark > CEILING { dark } else { 0.0 };
    let k = tones.map_or(dark, |c| c.coverage(3, dark));
    [fill, fill, 0.0, coverage_for(k)]
}

/// The printer's tone curves: --tones, or the built-in ones for cells of
/// `cell_mm`; none with --linear.
fn tones(o: &Opts, cell_mm: f64) -> Result<Option<Tones>, String> {
    if o.contains_key("linear") {
        return Ok(None);
    }
    let Some(path) = o.get("tones") else { return Ok(Some(Tones::brother(cell_mm))) };
    Ok(Some(calib::read_tones(path)?.tones(cell_mm)))
}

/// A printed chart's turn: --turn; else the turn its --tones were measured
/// at (they hold only there); else the default.
fn chart_turn(o: &Opts) -> Result<f64, String> {
    let default = astrolabel_core::chart::TILT_DEG;
    if o.contains_key("turn") || o.contains_key("screen") || o.contains_key("linear") {
        return turn_opt(o, default);
    }
    if let Some(path) = o.get("tones") {
        if let Some(t) = calib::read_tones(path)?.turn {
            println!("turn {t} deg (from {path})");
            return Ok(t);
        }
    }
    Ok(default)
}

/// A printed chart's cell size in device px at `dpi`: --cell-px or
/// --cell-mm; else the size its --tones were measured at; else the default
/// (1.355 mm). Whole px, the nearest: then every cell's hatching sits on the
/// printer's grid the same way (0.677 mm is 15.99 px at 600 dpi; 16 is
/// 0.6773 mm).
fn chart_cell(o: &Opts, dpi: u32) -> Result<f64, String> {
    let default = astrolabel_core::chart::PRINT_CELL as f64 / 600.0 * dpi as f64;
    let px = if o.contains_key("cell-px") || o.contains_key("cell-mm") || o.contains_key("screen") || o.contains_key("linear") {
        cell_px(o, dpi, default)?
    } else if let Some(path) = o.get("tones") {
        let c = calib::read_tones(path)?.cell_mm();
        println!("cells {c} mm (from {path})");
        c / 25.4 * dpi as f64
    } else {
        default
    };
    whole_cell(px)
}

/// Addresses of calibrate's reference patches (top-left cell of their
/// turned frame): far from the sheet's own, so the two never mix.
const REF_ORIGIN: (i64, i64) = (556, 476);

/// Black coverage of a chart made without a picture (--gray).
const GRAY_DEFAULT: f32 = 0.25;

/// Black coverage of calibrate's Astrolabel patches.
const MARK_GRAY: f32 = 0.45;

/// `image::imageops::resize` with `FilterType::Triangle`, the same to the
/// bit, its rows spread over all cores: a vertical pass to f32, then a
/// horizontal pass rounded to bytes.
fn resize_triangle(src: &image::RgbImage, w: u32, h: u32) -> image::RgbImage {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let (w, h) = (w as usize, h as usize);
    if (w, h) == (sw, sh) {
        return src.clone();
    }
    let tmp_rows = resize_taps(sh, h);
    let mut tmp = vec![0f32; sw * h * 3];
    par_rows(&mut tmp, sw * 3, |y, row| {
        let (left, ws) = &tmp_rows[y];
        for x in 0..sw {
            let mut t = [0f32; 3];
            for (i, &wt) in ws.iter().enumerate() {
                let p = src.get_pixel(x as u32, (left + i) as u32).0;
                for c in 0..3 {
                    t[c] += p[c] as f32 * wt;
                }
            }
            row[x * 3..x * 3 + 3].copy_from_slice(&t);
        }
    });
    let cols = resize_taps(sw, w);
    let mut out = vec![0u8; w * h * 3];
    par_rows(&mut out, w * 3, |y, row| {
        let line = &tmp[y * sw * 3..(y + 1) * sw * 3];
        for (x, (left, ws)) in cols.iter().enumerate() {
            let mut t = [0f32; 3];
            for (i, &wt) in ws.iter().enumerate() {
                let k = (left + i) * 3;
                for c in 0..3 {
                    t[c] += line[k + c] * wt;
                }
            }
            for c in 0..3 {
                row[x * 3 + c] = t[c].clamp(0.0, 255.0).round() as u8;
            }
        }
    });
    image::RgbImage::from_raw(w as u32, h as u32, out).unwrap()
}

/// For each of `n` output samples from `len` input ones: the first input
/// sample used and the normalized triangle weights, as `image` computes them.
fn resize_taps(len: usize, n: usize) -> Vec<(usize, Vec<f32>)> {
    let ratio = len as f32 / n as f32;
    let sratio = if ratio < 1.0 { 1.0 } else { ratio };
    let support = sratio;
    (0..n)
        .map(|o| {
            let at = (o as f32 + 0.5) * ratio;
            let left = ((at - support).floor() as i64).clamp(0, len as i64 - 1);
            let right = ((at + support).ceil() as i64).clamp(left + 1, len as i64);
            let at = at - 0.5;
            let mut ws: Vec<f32> = (left..right)
                .map(|i| {
                    let x = ((i as f32 - at) / sratio).abs();
                    if x < 1.0 {
                        1.0 - x
                    } else {
                        0.0
                    }
                })
                .collect();
            let sum: f32 = ws.iter().sum();
            for v in &mut ws {
                *v /= sum;
            }
            (left as usize, ws)
        })
        .collect()
}

/// Runs `f(y, row)` over every `row_len`-long row of `out`, in bands of
/// rows on all cores.
fn par_rows<T: Send>(out: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let rows = out.len() / row_len;
    let band = rows.div_ceil(threads * 4).max(1);
    let next = std::sync::Mutex::new(out.chunks_mut(band * row_len).enumerate());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let Some((b, chunk)) = next.lock().unwrap().next() else { break };
                for (dy, row) in chunk.chunks_mut(row_len).enumerate() {
                    f(b * band + dy, row);
                }
            });
        }
    });
}

/// Default printed size (mm) of a chart: US Letter (215.9 × 279.4 mm) to
/// within 4.3 mm of each edge (what color lasers commonly reach), less room
/// at the bottom for a caption.
const FILL_MM: (f64, f64) = (207.0, 262.0);

/// A printed puzzle's chart: its longer side as a share of the sheet's
/// shorter side. One piece of a 3x3 puzzle is about 27 cells square, enough
/// for a short link in data cells, and the nine pieces scatter over one
/// sheet with room between them.
const SHEET_SHARE: f64 = 0.52;

/// Fails if the chart, `cells` in all, is too small to read its payload.
fn payload_fits(codes: &CodeSet, cells: usize) -> Result<(), String> {
    match &codes.payload {
        Some(p) if p.cells() > cells => Err(format!("the payload ({} bits) needs {} cells, the chart has {cells}", p.len_bits(), p.cells())),
        _ => Ok(()),
    }
}

/// The chart code, carrying the payload of --url, --text or --data if given.
fn chart_codes(o: &Opts) -> Result<CodeSet, String> {
    use astrolabel_core::payload::{Content, Payload};
    let codes = CodeSet::chart();
    let content = match (o.get("url"), o.get("text"), o.get("data")) {
        (None, None, None) => return Ok(codes),
        (Some(url), None, None) => Content::Url(url.clone()),
        (None, Some(text), None) => Content::Text(text.clone()),
        (None, None, Some(file)) => Content::Binary(std::fs::read(file).map_err(|e| format!("{file}: {e}"))?),
        _ => return Err("give one of --url, --text and --data".into()),
    };
    let p = Payload::new(&content)?;
    println!("payload: {} ({} bits, {}, read from a view {} cells across)", payload_text(&content), p.len_bits(), p.describe(), p.view());
    Ok(codes.with_payload(p))
}

/// A payload for a terminal: a link as is (RFC 3986 characters only, so
/// nothing in it acts on the terminal), text quoted and escaped, bytes by
/// type and count with the first 32 in hex.
fn payload_text(c: &astrolabel_core::payload::Content) -> String {
    use astrolabel_core::payload::Content;
    let bytes = |what: &str, b: &[u8]| {
        let hex: String = b.iter().take(32).map(|x| format!("{x:02x}")).collect();
        format!("{what}, {} bytes: {hex}{}", b.len(), if b.len() > 32 { "..." } else { "" })
    };
    match c {
        Content::Url(u) => u.clone(),
        Content::Text(t) => format!("{t:?}"),
        Content::Binary(data) => bytes("binary", data),
    }
}

/// Why an image gave no position, in words.
fn no_fix(e: &DecodeError) -> String {
    match e {
        DecodeError::TooSmall => "image too small (at least 32 x 32 px)".into(),
        DecodeError::NoLattice => "no chart found at the image center".into(),
        DecodeError::TooFewCells { cols, rows, need } => format!("too few cells read ({cols} x {rows}, {need} needed)"),
        DecodeError::LowConfidence(f) => {
            format!("rejected: confidence {:.2}, strength {:.1} (best guess x {:.1} y {:.1})", f.confidence, f.strength, f.x, f.y)
        }
    }
}

fn cmd_decode(pos: &[String], o: &Opts) -> Result<(), String> {
    let [input] = pos else { return Err("decode wants one image".into()) };
    let src = image::open(input).map_err(|e| format!("{input}: {e}"))?.to_rgb8();
    let img = Image::darkness_from_rgb8(src.width() as usize, src.height() as usize, src.as_raw());
    let p = DecodeParams::default();
    let t = std::time::Instant::now();
    // Either kind of chart: the fix says which.
    let r = decode_photo(&img, &CodeSet::chart(), &p);
    let codes = CodeSet::chart().found(r.as_ref().is_ok_and(|f| f.data_cells));
    if codes.split {
        println!("data cells: fix from the address cells");
    }
    let ms = t.elapsed().as_secs_f64() * 1e3;
    match r {
        Ok(f) => {
            println!(
                "x {:.2}  y {:.2}  (cells)\nangle {:.1}°  cell {:.2} px  confidence {:.2}  strength {:.1}  cells used {}  time {ms:.1} ms",
                f.x,
                f.y,
                f.angle.to_degrees(),
                f.cell_px,
                f.confidence,
                f.strength,
                f.cells
            );
            // The payload is read from every cell where the fix holds, not
            // only the decode window.
            let region = fix_region(&src, &codes, &f);
            let mut reader = astrolabel_core::payload::Reader::default();
            reader.add_carriers((f.x, f.y), &region.cell_carriers(), &codes);
            let t = std::time::Instant::now();
            match reader.decode() {
                Some(d) => {
                    let ms = t.elapsed().as_secs_f64() * 1e3;
                    println!("payload: {}  ({} bits, {}, p wrong {:.0e}, {ms:.1} ms)", payload_text(&d.content), d.bits, d.printed.describe(), d.p_wrong);
                    if let Some(out) = o.get("data") {
                        use astrolabel_core::payload::Content;
                        let b = match &d.content {
                            Content::Url(s) | Content::Text(s) => s.as_bytes(),
                            Content::Binary(data) => data,
                        };
                        std::fs::write(out, b).map_err(|e| format!("{out}: {e}"))?;
                        println!("wrote {out}");
                    }
                }
                None => println!("payload: none found in {} cells", reader.cells()),
            }
            if o.contains_key("homography") {
                let m = f.h.map(|v| v / f.h[8]);
                println!("homography");
                for r in m.chunks(3) {
                    println!("{:>13.5e} {:>13.5e} {:>13.5e}", r[0], r[1], r[2]);
                }
            }
            if let Some(out) = o.get("measure") {
                write_cell_plot(input, &src, &codes, out)?;
            }
            Ok(())
        }
        Err(e) => Err(no_fix(&e)),
    }
}

/// Where fix `f` holds in `src`: the chart surface the fix is on, checked
/// against the code block by block outward from it.
fn fix_region(src: &image::RgbImage, codes: &CodeSet, f: &astrolabel_core::decode::Fix) -> astrolabel_core::region::Region {
    use astrolabel_core::region::{verified_region, RegionParams};
    let (w, h) = (src.width(), src.height());
    let sample = |x: f64, y: f64| -> [f64; 3] {
        let (x0, y0) = (x.floor().max(0.0) as u32, y.floor().max(0.0) as u32);
        let (tx, ty) = (x - x0 as f64, y - y0 as f64);
        let g = |xx: u32, yy: u32| src.get_pixel(xx.min(w - 1), yy.min(h - 1)).0;
        let (a, b, c, d) = (g(x0, y0), g(x0 + 1, y0), g(x0, y0 + 1), g(x0 + 1, y0 + 1));
        std::array::from_fn(|k| (a[k] as f64 * (1.0 - tx) + b[k] as f64 * tx) * (1.0 - ty) + (c[k] as f64 * (1.0 - tx) + d[k] as f64 * tx) * ty)
    };
    verified_region(w as usize, h as usize, sample, &f.h, codes, f.x, f.y, &RegionParams::default())
}

/// Finds every cell in `src` and writes `out`, a zoomable HTML plot of each
/// cell's deviation from the projective lattice that best fits them all, in
/// chart cells, over the dimmed image (as the app's Measure); or,
/// for a `.csv` `out`, a table: each cell's position (x, y), deviation
/// (dx, dy), both image px, and address (i, j).
fn write_cell_plot(name: &str, src: &image::RgbImage, codes: &CodeSet, out: &str) -> Result<(), String> {
    use astrolabel_core::region::{lattice_residuals, lattice_residuals_cells, locate_cells, Pixels};
    let (w, h) = (src.width() as usize, src.height() as usize);
    let gray: Vec<u8> = src.pixels().map(|p| ((299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32 + 500) / 1000) as u8).collect();
    let t = std::time::Instant::now();
    let (fix, cells) = locate_cells(w, h, Pixels::Gray(&gray), codes).map_err(|e| no_fix(&e))?;
    let secs = t.elapsed().as_secs_f64();
    if cells.len() < 8 {
        return Err(format!("only {} cells found", cells.len()));
    }
    let dev = lattice_residuals(&cells);
    let mut mags: Vec<f64> = dev.iter().map(|d| d.0.hypot(d.1)).collect();
    let rms = (mags.iter().map(|m| m * m).sum::<f64>() / mags.len() as f64).sqrt();
    mags.sort_by(f64::total_cmp);
    let p95 = mags[(mags.len() - 1) * 95 / 100];
    let csv = std::path::Path::new(out).extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    if csv {
        let mut t = String::with_capacity(cells.len() * 48 + 16);
        t += "x,y,dx,dy,i,j\n";
        for (c, d) in cells.iter().zip(&dev) {
            t += &format!("{:.2},{:.2},{:.4},{:.4},{},{}\n", c.x, c.y, d.0, d.1, c.i, c.j);
        }
        std::fs::write(out, t).map_err(|e| format!("{out}: {e}"))?;
        println!("{} cells in {secs:.1} s; off the lattice: RMS {rms:.3} px, 95% under {p95:.3} px\nwrote {out}", cells.len());
        return Ok(());
    }
    // As the app's Measure: each deviation also in chart cells, pointing the
    // way it lies in the image, and the photo itself under the plot.
    let cl = lattice_residuals_cells(&cells);
    let in_cells: Vec<(f64, f64)> = dev
        .iter()
        .zip(&cl)
        .map(|(p, c)| {
            let (lp, lc) = (p.0.hypot(p.1), c.0.hypot(c.1));
            let k = if lp > 0.0 && lc.is_finite() { lc / lp } else { 0.0 };
            (p.0 * k, p.1 * k)
        })
        .collect();
    let mut cmags: Vec<f64> = in_cells.iter().map(|d| d.0.hypot(d.1)).collect();
    let rms_cells = (cmags.iter().map(|m| m * m).sum::<f64>() / cmags.len() as f64).sqrt();
    cmags.sort_by(f64::total_cmp);
    let p95_cells = cmags[(cmags.len() - 1) * 95 / 100];
    let mut jpeg = Vec::new();
    let photo = match image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85).encode_image(src) {
        Ok(()) => js_string(&format!("data:image/jpeg;base64,{}", base64(&jpeg))),
        Err(_) => "null".into(),
    };
    let mut data = String::with_capacity(cells.len() * 64);
    for ((c, d), e) in cells.iter().zip(&dev).zip(&in_cells) {
        data += &format!("{:.2},{:.2},{:.4},{:.4},{},{},{:.5},{:.5},", c.x, c.y, d.0, d.1, c.i, c.j, e.0, e.1);
    }
    data.pop();
    let json = format!(
        "{{\"name\":{},\"width\":{w},\"height\":{h},\"cell_px\":{:.3},\"rms\":{rms:.4},\"p95\":{p95:.4},\"rms_cells\":{rms_cells:.5},\"p95_cells\":{p95_cells:.5},\"photo\":{photo},\"cells\":[{data}]}}",
        js_string(&std::path::Path::new(name).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()),
        fix.cell_px,
    );
    std::fs::write(out, include_str!("cells.html").replacen("/*DATA*/", &json, 1)).map_err(|e| format!("{out}: {e}"))?;
    println!("{} cells in {secs:.1} s; off the lattice: RMS {rms:.3} px, 95% under {p95:.3} px\nwrote {out}", cells.len());
    Ok(())
}

/// `bytes` in standard base64, padded.
fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k <= c.len() { A[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// `v` as a JSON string literal that is also safe inside an HTML
/// `<script>`: no `</script>`, `<!--` or line separators get through raw.
fn js_string(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 2);
    out.push('"');
    for ch in v.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => out.push_str(&format!("\\u{:04x}", ch as u32)),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A chart cut into jigsaw pieces and scattered, for testing the app's map:
/// on a sheet (toner hatch lines, as `encode` prints them) or, with --screen, on
/// a --size-px screen over black (soft hatch lines, as `encode --screen` draws
/// them). The picture becomes a chart of its own shape (sized to the output), cut into --puzzle CxR
/// pieces with tabs and blanks, each placed at a random spot (fixed seed)
/// and turned --turn plus a random quarter turn. Every pixel is drawn from
/// its chart point, so turned pieces keep straight hatch lines. Writes the image
/// (PDF, PNG or TIFF), its metadata listing each piece's cells, center and
/// angle.
fn cmd_puzzle(pos: &[String], o: &Opts) -> Result<(), String> {
    let input = picture_arg(pos)?;
    want_output(o)?;
    let caption = caption_opt(input, o)?;
    let codes = chart_codes(o)?;
    let print = !o.contains_key("screen");
    let (pdf, png, tiff) = (o.get("out.pdf"), o.get("out.png"), o.get("out.tiff"));
    let dpi = dpi_opt(o, if print { 600 } else { SCREEN_DPI })?;
    let hatch_turn = chart_turn(o)?;
    let deep = o.contains_key("mono-deep");
    let mono = is_mono(o) || input.is_none();
    // `cell`: picture px per cell, CELL printed (chart px, as hatch lines
    // are drawn). `cellf`: device px per cell on the output, --cell-px or
    // --cell-mm (printed default 1.355 mm, as encode).
    let chart_cell = astrolabel_core::chart::CELL;
    let (cell, cellf) = if print {
        (chart_cell, self::chart_cell(o, dpi)?)
    } else {
        let c = screen_cell(o, dpi)?;
        (c, c as f64)
    };
    let (strength, width, black) = (SCREEN_STRENGTH, SCREEN_HATCH_WIDTH, SCREEN_BLACK);
    let seed: u64 = 1;
    let wh = |k: &str, d: (u32, u32)| -> Result<(u32, u32), String> {
        match o.get(k) {
            None => Ok(d),
            Some(s) => {
                let (a, b) = s.split_once('x').ok_or(format!("--{k} wants AxB"))?;
                Ok((a.parse().map_err(|_| format!("bad --{k}"))?, b.parse().map_err(|_| format!("bad --{k}"))?))
            }
        }
    };
    // Printed: the default chart size, as encode fills the sheet.
    let print_canvas = {
        let mm = |v: f64| (v / 25.4 * dpi as f64).round() as u32;
        (mm(FILL_MM.0), mm(FILL_MM.1))
    };
    let (cw, ch) = size_px(o, dpi, if print { print_canvas } else { (3840, 2160) })?;
    let (pc, pr) = wh("puzzle", (3, 3))?;
    let (pc, pr) = (pc.max(1) as usize, pr.max(1) as usize);
    let origin = parse_origin(o)?;
    // The chart's longer side: a share of the output's shorter side (79
    // cells on the default sheet, 120 on a 3840x2160 screen); the other side
    // follows the picture's shape.
    // Without a picture, a square of plain gray.
    let src = picture_or_gray(input, o, 1000, 1000)?;
    let src = if print { src } else { mono_screen(src, o) };
    let share = if print { SHEET_SHARE } else { 2.0 / 3.0 };
    let n = (share * cw.min(ch) as f64 / cellf).floor() as usize;
    if n < pc.max(pr) {
        return Err(format!("--puzzle {pc}x{pr}: the chart is only {n} cells across"));
    }
    let aspect = src.width() as f64 / src.height() as f64;
    let (nx, ny) = if aspect >= 1.0 { (n, ((n as f64 / aspect).round() as usize).max(pr)) } else { (((n as f64 * aspect).round() as usize).max(pc), n) };
    payload_fits(&codes, nx * ny)?;

    // The picture as an nx × ny-cell chart, scaled to cover it (trimming
    // under a cell of rounding).
    let (sw, sh) = ((nx * cell) as u32, (ny * cell) as u32);
    let s = (sw as f64 / src.width() as f64).max(sh as f64 / src.height() as f64);
    let big = fit_picture(
        &src,
        ((src.width() as f64 * s).ceil() as u32).div_ceil(cell as u32) * cell as u32,
        ((src.height() as f64 * s).ceil() as u32).div_ceil(cell as u32) * cell as u32,
        cell,
    );
    let pic = image::imageops::crop_imm(&big, (big.width() - sw) / 2, (big.height() - sh) / 2, sw, sh).to_image();
    let pic_at = |x: f64, y: f64| -> [f64; 3] {
        let (x, y) = (x.clamp(0.0, sw as f64 - 1.001), y.clamp(0.0, sh as f64 - 1.001));
        let (ix, iy) = (x as u32, y as u32);
        let (fx, fy) = (x - ix as f64, y - iy as f64);
        let p = |a: u32, b: u32| pic.get_pixel(a.min(sw - 1), b.min(sh - 1)).0;
        let (a, b, c, d) = (p(ix, iy), p(ix + 1, iy), p(ix, iy + 1), p(ix + 1, iy + 1));
        std::array::from_fn(|k| ((1.0 - fy) * ((1.0 - fx) * a[k] as f64 + fx * b[k] as f64) + fy * ((1.0 - fx) * c[k] as f64 + fx * d[k] as f64)) / 255.0)
    };
    // Screen color at continuous chart point (x, y), cells (cell centers at
    // integers): the picture, darkened where a hatch line runs (as printed).
    let chart_at = |x: f64, y: f64| -> [f64; 3] {
        let cf = astrolabel_core::chart::CELL as f64;
        let (cx, cy) = ((x + 0.5 + origin.0 as f64) * cf, (y + 0.5 + origin.1 as f64) * cf);
        let bit = codes.cell_bit((cx / cf).floor() as i64, (cy / cf).floor() as i64);
        let dark = strength * astrolabel_core::chart::hatch_at(cx, cy, bit, width * astrolabel_core::chart::PERIOD as f32) as u8 as f64;
        let c = pic_at((x + 0.5) * cell as f64 - 0.5, (y + 0.5) * cell as f64 - 0.5);
        c.map(|c| (black + (1.0 - black) * c) * (1.0 - dark))
    };

    // Printed hatch lines: each toner's hatch coverage per chart pixel, following
    // the picture pixel by pixel. The hatch lines themselves are drawn per sheet
    // pixel, at the piece's turn (see the scatter below).
    let tones = tones(o, cellf / dpi as f64 * 25.4)?;
    let gray = gray_opt(o)?;
    let hatch_cov: Option<Vec<[f32; 4]>> = print.then(|| {
        if input.is_none() {
            // As encode prints plain gray: black toner at --gray's coverage.
            let g = astrolabel_core::chart::coverage_for(gray);
            return vec![[0.0, 0.0, 0.0, g]; pic.width() as usize * pic.height() as usize];
        }
        let dark: Vec<f32> = pic.pixels().map(|p| 1.0 - (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0).collect();
        let gain = if deep { deep_gain(dark.iter().step_by(7).copied().collect()) } else { 1.0 };
        let tones = tones.as_ref();
        pic.pixels()
            .zip(&dark)
            .map(|(p, &d)| {
                if mono {
                    return deep_coverage(d * gain, deep, tones);
                }
                let [r, g, b] = p.0.map(|v| v as f32 / 255.0);
                hatch_color(r, g, b, tones)
            })
            .collect()
    });
    let mut sheet = print.then(|| astrolabel_core::encode::Separations {
        width: cw as usize,
        height: ch as usize,
        planes: std::array::from_fn(|_| vec![0u8; cw as usize * ch as usize]),
    });

    // Jigsaw cut: piece (a, b) covers cells [a·pw, (a+1)·pw) × [b·ph, (b+1)·ph)
    // of the chart, with classic tabs on inner edges (see jigsaw_edge). Pieces
    // are polygons in chart cells, filled into a label map at LR samples per
    // cell so membership is a lookup.
    let (pw, ph) = (nx as f64 / pc as f64, ny as f64 / pr as f64);
    let mut rng = Rng::new(seed);
    let corner = |a: usize, b: usize| (a as f64 * pw - 0.5, b as f64 * ph - 0.5);
    let mut edge = |rng: &mut Rng, p: (f64, f64), q: (f64, f64), inner: bool| {
        if inner {
            jigsaw_edge(rng, p, q)
        } else {
            vec![p, q]
        }
    };
    let mut hedge = HashMap::new(); // (a, b): top edge of row b at column a, left → right
    let mut vedge = HashMap::new(); // (a, b): left edge of column a at row b, top → bottom
    for b in 0..=pr {
        for a in 0..pc {
            hedge.insert((a, b), edge(&mut rng, corner(a, b), corner(a + 1, b), b > 0 && b < pr));
        }
    }
    for a in 0..=pc {
        for b in 0..pr {
            vedge.insert((a, b), edge(&mut rng, corner(a, b), corner(a, b + 1), a > 0 && a < pc));
        }
    }
    const LR: usize = 8;
    let (lw, lh) = (nx * LR, ny * LR);
    // Piece ids, u32::MAX where no piece is: any number of pieces.
    let mut label = vec![u32::MAX; lw * lh];
    for b in 0..pr {
        for a in 0..pc {
            // Clockwise: top, right, bottom (reversed), left (reversed); each list
            // includes both ends, so drop the last point of each.
            let mut poly: Vec<(f64, f64)> = Vec::new();
            let mut push = |v: &[(f64, f64)], rev: bool| {
                let mut v = v.to_vec();
                if rev {
                    v.reverse();
                }
                v.pop();
                poly.extend(v);
            };
            push(&hedge[&(a, b)], false);
            push(&vedge[&(a + 1, b)], false);
            push(&hedge[&(a, b + 1)], true);
            push(&vedge[&(a, b)], true);
            let id = (b * pc + a) as u32;
            let to_l = |c: f64| (c + 0.5) * LR as f64 - 0.5;
            let (ymin, ymax) = poly.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| (m.0.min(p.1), m.1.max(p.1)));
            let (r0, r1) = (to_l(ymin).floor().max(0.0) as usize, (to_l(ymax).ceil() as usize).min(lh - 1));
            let mut xs = Vec::new();
            for row in r0..=r1 {
                let y = (row as f64 + 0.5) / LR as f64 - 0.5;
                xs.clear();
                for k in 0..poly.len() {
                    let (p, q) = (poly[k], poly[(k + 1) % poly.len()]);
                    if (p.1 <= y) != (q.1 <= y) {
                        xs.push(p.0 + (y - p.1) / (q.1 - p.1) * (q.0 - p.0));
                    }
                }
                xs.sort_by(|u, v| u.total_cmp(v));
                for pair in xs.chunks(2) {
                    if pair.len() < 2 {
                        break;
                    }
                    let c0 = to_l(pair[0]).ceil().max(0.0) as usize;
                    let c1 = (to_l(pair[1]).floor() as i64).min(lw as i64 - 1);
                    for c in c0 as i64..=c1 {
                        label[row * lw + c as usize] = id;
                    }
                }
            }
        }
    }
    let _ = &mut edge;
    // Which piece chart point (x, y) belongs to.
    let owner = |x: f64, y: f64| -> Option<(usize, usize)> {
        let (c, r) = (((x + 0.5) * LR as f64).floor(), ((y + 0.5) * LR as f64).floor());
        if c < 0.0 || r < 0.0 || c >= lw as f64 || r >= lh as f64 {
            return None;
        }
        let id = label[r as usize * lw + c as usize];
        (id != u32::MAX).then(|| (id as usize % pc, id as usize / pc))
    };

    // Scatter: random spots and turns, each piece (tabs included) inside the
    // sheet and clear of those placed, as far from them as can be. Shapes are
    // kept on a grid of 1 mm samples, a placed piece grown by its clearance:
    // printed, 2 mm; on a screen, where a mm is a few px, the widest of 8 to
    // 1 cells that fits, so the camera sees one piece at a time.
    let reach = pw.max(ph) * cellf * 1.05; // half-diagonal plus a tab, px
    let mut places: Vec<(f64, f64, f64)> = Vec::new();
    let order: Vec<(usize, usize)> = {
        let mut v: Vec<_> = (0..pr).flat_map(|b| (0..pc).map(move |a| (a, b))).collect();
        for i in (1..v.len()).rev() {
            v.swap(i, (rng.next_u64() % (i as u64 + 1)) as usize);
        }
        v
    };
    let gap = dpi as f64 / 25.4;
    let (gw, gh) = ((cw as f64 / gap) as i64, (ch as f64 / gap) as i64);
    let (clears, tries): (Vec<i64>, usize) =
        if print { (vec![2], 100) } else { ([8.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0].iter().map(|c: &f64| (c * cellf / gap).ceil() as i64).collect(), 10) };
    // Tries again from a new start when a piece finds no room, then with
    // less clearance.
    'clear: for &grow in &clears {
        for _ in 0..tries {
            let mut taken = vec![false; (gw * gh) as usize];
            for &(a, b) in &order {
                let (ccx, ccy) = ((a as f64 + 0.5) * pw - 0.5, (b as f64 + 0.5) * ph - 0.5);
                // The samples piece (a, b) covers, centered at (x, y) px and turned by
                // ang; None if it leaves the sheet or meets a placed piece.
                let cover = |x: f64, y: f64, ang: f64| -> Option<Vec<i64>> {
                    let (cs, sn) = (ang.cos(), ang.sin());
                    let r = (reach / gap).ceil() as i64;
                    let (gx, gy) = ((x / gap) as i64, (y / gap) as i64);
                    let mut v = Vec::new();
                    for qy in gy - r..=gy + r {
                        for qx in gx - r..=gx + r {
                            let (dx, dy) = ((qx as f64 + 0.5) * gap - x, (qy as f64 + 0.5) * gap - y);
                            if owner(ccx + (cs * dx + sn * dy) / cellf, ccy + (-sn * dx + cs * dy) / cellf) != Some((a, b)) {
                                continue;
                            }
                            if qx < 0 || qy < 0 || qx >= gw || qy >= gh || taken[(qy * gw + qx) as usize] {
                                return None;
                            }
                            v.push(qy * gw + qx);
                        }
                    }
                    Some(v)
                };
                let mut best: Option<(f64, f64, f64, Vec<i64>)> = None;
                let mut far = -1.0;
                for _ in 0..600 {
                    let (x, y) = (rng.f64() * cw as f64, rng.f64() * ch as f64);
                    // Pieces turn by --turn plus quarter turns, so their hatch lines print
                    // at the chart's angles (see chart::TILT_DEG).
                    let ang = (hatch_turn + 90.0 * (rng.next_u64() % 4) as f64).to_radians();
                    let d = places.iter().map(|p| ((p.0 - x).powi(2) + (p.1 - y).powi(2)).sqrt()).fold(f64::INFINITY, f64::min);
                    if d <= far {
                        continue;
                    }
                    if let Some(v) = cover(x, y, ang) {
                        (far, best) = (d, Some((x, y, ang, v)));
                    }
                }
                let Some((x, y, ang, v)) = best else {
                    places.clear();
                    break;
                };
                for k in v {
                    let (qx, qy) = (k % gw, k / gw);
                    for sy in (qy - grow).max(0)..=(qy + grow).min(gh - 1) {
                        for sx in (qx - grow).max(0)..=(qx + grow).min(gw - 1) {
                            taken[(sy * gw + sx) as usize] = true;
                        }
                    }
                }
                places.push((x, y, ang));
            }
            if places.len() == order.len() {
                break 'clear;
            }
        }
    }
    if places.len() < order.len() {
        return Err("the pieces don't fit on the sheet".into());
    }

    let mut img = if print { image::RgbImage::new(1, 1) } else { image::RgbImage::new(cw, ch) };
    let mut listing = format!("Astrolabel puzzle\nsymbology {SYMBOLOGY_VERSION}\n");
    const SS: usize = 3;
    for (k, &(a, b)) in order.iter().enumerate() {
        let (px, py, ang) = places[k];
        // Piece center in chart cells, and canvas px → chart cells.
        let (ccx, ccy) = ((a as f64 + 0.5) * pw - 0.5, (b as f64 + 0.5) * ph - 0.5);
        let (cs, sn) = (ang.cos(), ang.sin());
        let to_chart = |x: f64, y: f64| {
            let (dx, dy) = (x - px, y - py);
            (ccx + (cs * dx + sn * dy) / cellf, ccy + (-sn * dx + cs * dy) / cellf)
        };
        let (x0, x1) = ((px - reach).max(0.0) as u32, ((px + reach) as u32).min(cw - 1));
        let (y0, y1) = ((py - reach).max(0.0) as u32, ((py + reach) as u32).min(ch - 1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                if let (Some(sheet), Some(lc)) = (sheet.as_mut(), hatch_cov.as_ref()) {
                    // Printed hatch lines: drawn from the hatch line at this pixel's
                    // chart point, so they stay straight at any turn.
                    let (u, v) = to_chart(x as f64, y as f64);
                    if owner(u, v) != Some((a, b)) {
                        continue;
                    }
                    let ccf = chart_cell as f64;
                    let (lx, ly) = ((u + 0.5) * ccf, (v + 0.5) * ccf);
                    let (sx, sy) = ((lx.floor().max(0.0) as usize).min(sw as usize - 1), (ly.floor().max(0.0) as usize).min(sh as usize - 1));
                    let (cx, cy) = (lx + origin.0 as f64 * ccf, ly + origin.1 as f64 * ccf);
                    let bit = codes.cell_bit((cx / ccf).floor() as i64, (cy / ccf).floor() as i64);
                    let di = y as usize * cw as usize + x as usize;
                    for (q, &c) in lc[sy * sw as usize + sx].iter().enumerate() {
                        if astrolabel_core::chart::hatch_at(cx, cy, bit, c * astrolabel_core::chart::PERIOD as f32) {
                            sheet.planes[q][di] = 1;
                        }
                    }
                    continue;
                }
                let (mut acc, mut hits) = ([0.0f64; 3], 0);
                for sy in 0..SS {
                    for sx in 0..SS {
                        let (fx, fy) = (x as f64 + (sx as f64 + 0.5) / SS as f64 - 0.5, y as f64 + (sy as f64 + 0.5) / SS as f64 - 0.5);
                        let (u, v) = to_chart(fx, fy);
                        if owner(u, v) == Some((a, b)) {
                            let c = chart_at(u, v);
                            for q in 0..3 {
                                acc[q] += c[q];
                            }
                            hits += 1;
                        }
                    }
                }
                if hits == 0 {
                    continue;
                }
                // Edge pixels blend with what is underneath (antialiased cut).
                let wgt = hits as f64 / (SS * SS) as f64;
                let p = img.get_pixel_mut(x, y);
                for q in 0..3 {
                    let v = acc[q] / hits as f64 * 255.0;
                    p.0[q] = (wgt * v + (1.0 - wgt) * p.0[q] as f64).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        let (i0, j0) = ((a as f64 * pw).round() as i64 + origin.0, (b as f64 * ph).round() as i64 + origin.1);
        listing += &format!(
            "piece {k}: chart cells x {i0}..{} y {j0}..{} (+ tabs), center px ({px:.0}, {py:.0}), angle {:.1} deg, center cell ({:.1}, {:.1})\n",
            ((a + 1) as f64 * pw).round() as i64 + origin.0 - 1,
            ((b + 1) as f64 * ph).round() as i64 + origin.1 - 1,
            ang.to_degrees(),
            ccx + origin.0 as f64,
            ccy + origin.1 as f64
        );
    }
    if let Some(sheet) = &sheet {
        let coverage: Vec<String> =
            sheet.planes.iter().zip(CHANNELS).map(|(p, n)| format!("{n} {:.1}%", 100.0 * p.iter().map(|&v| v as f64).sum::<f64>() / p.len() as f64)).collect();
        listing += &format!("cell_px {cellf}\ndpi {dpi}\ncoverage {}\n", coverage.join(", "));
        let about = one_line(&listing);
        let mut wrote = vec![];
        if let Some(path) = pdf {
            std::fs::write(path, pdf_page(sheet, dpi, mono && !deep, &about, caption.as_deref(), &[])).map_err(|e| format!("{path}: {e}"))?;
            wrote.push(path.as_str());
        }
        if let Some(path) = png {
            save_sheet_png(sheet, dpi, mono && !deep, path, &about, caption.as_deref())?;
            wrote.push(path);
        }
        if let Some(path) = tiff {
            write_cmyk_tiff(sheet, dpi, &about, caption.as_deref(), path)?;
            wrote.push(path);
        }
        print!("{listing}");
        println!("wrote {}", wrote.join(", "));
        return Ok(());
    }
    print!("{listing}");
    let wrote = save_screen(&img, o, dpi, &one_line(&listing), caption.as_deref())?;
    println!("wrote {}", wrote.join(", "));
    Ok(())
}

/// One jigsaw edge from p to q (chart cells): the classic tab profile of three
/// cubic Béziers (shoulder, round head on a narrower neck, shoulder), bulging
/// to a random side, every control point jittered so no two tabs match.
/// Returns points from p to q inclusive.
fn jigsaw_edge(rng: &mut Rng, p: (f64, f64), q: (f64, f64)) -> Vec<(f64, f64)> {
    let mut jit = |j: f64| (rng.f64() * 2.0 - 1.0) * j;
    let (t, j) = (0.1, 0.04);
    let (a, b, c, d, e) = (jit(j), jit(j), jit(j), jit(j), jit(j));
    let side = if jit(1.0) > 0.0 { 1.0 } else { -1.0 };
    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
    let (nx, ny) = (-dy * side, dx * side);
    let pt = |l: f64, w: f64| (p.0 + dx * l + nx * w, p.1 + dy * l + ny * w);
    let k = [
        pt(0.0, 0.0),
        pt(0.2, a),
        pt(0.5 + b + d, -t + c),
        pt(0.5 - t + b, t + c),
        pt(0.5 - 2.0 * t + b - d, 3.0 * t + c),
        pt(0.5 + 2.0 * t + b - d, 3.0 * t + c),
        pt(0.5 + t + b, t + c),
        pt(0.5 + b + d, -t + c),
        pt(0.8, e),
        pt(1.0, 0.0),
    ];
    let mut out = Vec::new();
    for seg in 0..3 {
        let [p0, p1, p2, p3] = [k[3 * seg], k[3 * seg + 1], k[3 * seg + 2], k[3 * seg + 3]];
        for i in 0..32 {
            let s = i as f64 / 32.0;
            let m = 1.0 - s;
            let w = [m * m * m, 3.0 * m * m * s, 3.0 * m * s * s, s * s * s];
            out.push((w[0] * p0.0 + w[1] * p1.0 + w[2] * p2.0 + w[3] * p3.0, w[0] * p0.1 + w[1] * p1.1 + w[2] * p2.1 + w[3] * p3.1));
        }
    }
    out.push(q);
    out
}

/// A TIFF text field in UTF-8, as image tools read it; the `tiff` crate's
/// own takes ASCII only.
struct TiffText<'a>(&'a str);

impl tiff::encoder::TiffValue for TiffText<'_> {
    const BYTE_LEN: u8 = 1;
    const FIELD_TYPE: tiff::tags::Type = tiff::tags::Type::ASCII;

    fn count(&self) -> usize {
        self.data().len()
    }

    fn data(&self) -> std::borrow::Cow<'_, [u8]> {
        // A zero byte ends the text.
        self.0.bytes().filter(|&b| b != 0).chain([0]).collect::<Vec<u8>>().into()
    }
}

/// Writes separations as a CMYK TIFF with 0/255 samples (LZW), tagged
/// with the dpi and any caption, so a RIP passes them through unscreened.
/// Every toner keeps its own pixels: color runs on under black, as a press
/// prints black over the colors.
fn write_cmyk_tiff(sep: &astrolabel_core::encode::Separations, dpi: u32, about: &str, caption: Option<&str>, path: &str) -> Result<(), String> {
    let (w, h) = (sep.width, sep.height);
    let mut cmyk = vec![0u8; w * h * 4];
    for (c, plane) in sep.planes.iter().enumerate() {
        for (k, &v) in plane.iter().enumerate() {
            cmyk[k * 4 + c] = v * 255;
        }
    }
    let f = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
    let mut enc = tiff::encoder::TiffEncoder::new(std::io::BufWriter::new(f)).map_err(|e| e.to_string())?.with_compression(tiff::encoder::Compression::Lzw);
    let mut img = enc.new_image::<tiff::encoder::colortype::CMYK8>(w as u32, h as u32).map_err(|e| e.to_string())?;
    img.resolution(tiff::tags::ResolutionUnit::Inch, tiff::encoder::Rational { n: dpi, d: 1 });
    img.encoder().write_tag(tiff::tags::Tag::ImageDescription, TiffText(about)).map_err(|e| e.to_string())?;
    if let Some(c) = caption {
        img.encoder().write_tag(tiff::tags::Tag::Copyright, TiffText(c)).map_err(|e| e.to_string())?;
    }
    img.write_data(&cmyk).map_err(|e| e.to_string())
}

/// An RGB image as a TIFF at `dpi`, with `about` and the caption in its text
/// fields, as in [`write_cmyk_tiff`].
fn write_rgb_tiff(img: &image::RgbImage, dpi: u32, about: &str, caption: Option<&str>, path: &str) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
    let mut enc = tiff::encoder::TiffEncoder::new(std::io::BufWriter::new(f)).map_err(|e| e.to_string())?.with_compression(tiff::encoder::Compression::Lzw);
    let mut t = enc.new_image::<tiff::encoder::colortype::RGB8>(img.width(), img.height()).map_err(|e| e.to_string())?;
    t.resolution(tiff::tags::ResolutionUnit::Inch, tiff::encoder::Rational { n: dpi, d: 1 });
    t.encoder().write_tag(tiff::tags::Tag::ImageDescription, TiffText(about)).map_err(|e| e.to_string())?;
    if let Some(c) = caption {
        t.encoder().write_tag(tiff::tags::Tag::Copyright, TiffText(c)).map_err(|e| e.to_string())?;
    }
    t.write_data(img.as_raw()).map_err(|e| e.to_string())
}

/// The byte of `c` in a PDF page's text (WinAnsi), if it has one.
fn win_ansi(c: char) -> Option<u8> {
    // 0x80 to 0x9F; elsewhere WinAnsi is Latin-1.
    const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    match c {
        ' '..='~' | '\u{a0}'..='\u{ff}' => Some(c as u8),
        _ if c.is_control() => None,
        _ => HIGH.chars().position(|h| h == c).map(|k| 0x80 + k as u8),
    }
}

/// Fails if a PDF page can't show all of `t` (control characters print as
/// spaces).
fn pdf_can_show(t: &str) -> Result<(), String> {
    match t.chars().find(|&c| !c.is_control() && win_ansi(c).is_none()) {
        Some(c) => Err(format!("the caption has {c:?}, which a PDF chart can't show: it has Western European letters only")),
        None => Ok(()),
    }
}

/// `t` in a PDF page's text: the inside of a literal string in WinAnsi.
fn pdf_text(t: &str) -> String {
    t.chars().map(|c| win_ansi(c).unwrap_or(b' ')).fold(String::new(), |s, b| match b {
        b'(' | b')' | b'\\' => s + "\\" + &(b as char).to_string(),
        b' '..=b'~' => s + &(b as char).to_string(),
        _ => s + &format!("\\{b:03o}"),
    })
}

/// `t` as a string of a PDF's document info: UTF-16 unless it is ASCII.
fn pdf_info(t: &str) -> String {
    if t.is_ascii() {
        format!("({})", pdf_text(t))
    } else {
        format!("<FEFF{}>", t.encode_utf16().map(|u| format!("{u:04X}")).collect::<String>())
    }
}

/// A PDF's document info: `subject` (none if empty) and the caption.
fn pdf_info_dict(subject: &str, caption: Option<&str>) -> Vec<u8> {
    let mut info = format!("<< /Producer (astrolabel, symbology {SYMBOLOGY_VERSION})");
    if !subject.is_empty() {
        info += &format!(" /Subject {}", pdf_info(subject));
    }
    if let Some(c) = caption {
        info += &format!(" /Copyright {}", pdf_info(c));
    }
    (info + " >>").into_bytes()
}

/// `data` compressed for a PDF's /FlateDecode.
fn zlib(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(data).unwrap();
    z.finish().unwrap()
}

/// A PDF stream object: `data`, with `dict`'s entries and its length.
fn pdf_stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// A PDF page's drawing commands (ending in a newline) as a stream object.
fn pdf_content(content: &str) -> Vec<u8> {
    format!("<< /Length {} >>\nstream\n{content}endstream", content.len()).into_bytes()
}

/// The PDF file of `objs`, objects 1 up: 1 the catalog, `info` the document info.
fn pdf_file(objs: &[Vec<u8>], info: usize) -> Vec<u8> {
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}

/// One-page PDF holding an RGB image (8 bits, lossless) at `dpi`, the page
/// the image's size (plus a strip for a caption). `about` and the caption go in the document info, as in
/// [`pdf_pages`].
fn pdf_rgb(img: &image::RgbImage, dpi: u32, about: &str, caption: Option<&str>) -> Vec<u8> {
    let (w, h) = (img.width(), img.height());
    let (pw, ph) = (w as f64 * 72.0 / dpi as f64, h as f64 * 72.0 / dpi as f64);
    // A caption goes in a 14 pt strip under the image, as in [`pdf_pages`].
    let pad = if caption.is_some() { 14.0 } else { 0.0 };
    let mut content = format!("q {pw:.4} 0 0 {ph:.4} 0 {pad:.4} cm /Im0 Do Q\n");
    if let Some(c) = caption {
        content += &format!("BT /F1 6 Tf 0 g 2 {:.2} Td ({}) Tj ET\n", pad - 8.0, pdf_text(c));
    }
    let image = pdf_stream(
        &format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode"),
        &zlib(img.as_raw()),
    );
    let objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {:.2}] /Resources << /XObject << /Im0 5 0 R >> /Font << /F1 7 0 R >> >> /Contents 4 0 R >>",
            ph + pad
        )
        .into_bytes(),
        pdf_content(&content),
        image,
        pdf_info_dict(about, caption),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
    ];
    pdf_file(&objs, 6)
}

/// A text label on a PDF page: device px (x, y) of the image where its
/// baseline starts, size (pt), text; text starting with `*` is set in bold,
/// without the `*`.
type Label = (usize, usize, f32, String);

/// A filled rectangle on a PDF page, drawn over the image for the printer to
/// screen itself: device px (x, y, w, h) of the image, sRGB color 0..=1.
type Rect = (usize, usize, usize, usize, [f32; 3]);

/// One PDF page: the image, its rectangles and its labels.
type Page<'a> = (&'a astrolabel_core::encode::Separations, &'a [Rect], &'a [Label]);

/// One-page PDF holding the separations as an image at exactly `dpi`;
/// see [`pdf_pages`].
fn pdf_page(sep: &astrolabel_core::encode::Separations, dpi: u32, mono: bool, about: &str, caption: Option<&str>, labels: &[Label]) -> Vec<u8> {
    pdf_pages(&[(sep, &[], labels)], dpi, mono, about, caption)
}

/// PDF with one page per separations, each an image at exactly `dpi`.
///
/// Color: a 4-bit indexed RGB image, each pixel the mix of toners there as
/// a solid color from [`TONER_RGB`], no interpolation. Driverless printers
/// take only sRGB or gray raster, and solid colors pass through to solid
/// toner, where CMYK would be converted and screened. Mono: an /ImageMask filled with DeviceGray 0, which
/// renderers treat like text, at device resolution with no halftoning at
/// all. Gray 0, not CMYK (0, 0, 0, 1): color management turns CMYK black
/// into gray 32, which the printer would screen.
///
/// Pages are US Letter (or larger if the image doesn't fit), and each image
/// sits on a whole number of device pixels so it lines up with the printer's
/// grid when printed at actual size. `about` goes in the document info's
/// Subject. A caption goes there too, and is set small in the margin under
/// each image, not on it.
fn pdf_pages(pages: &[Page], dpi: u32, mono: bool, about: &str, caption: Option<&str>) -> Vec<u8> {
    // Objects 1-5: catalog, page tree, fonts, info; then per page: page,
    // contents, image.
    let page_obj = |i: usize| 6 + 3 * i;
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", page_obj(i))).collect();
    let subject: Vec<String> = [about.to_string(), caption.map_or(String::new(), |c| format!("caption: {c}"))].into_iter().filter(|t| !t.is_empty()).collect();
    let mut objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".to_vec(),
        pdf_info_dict(&subject.join("; "), caption),
    ];
    for (i, (sep, rects, labels)) in pages.iter().enumerate() {
        let (w, h) = (sep.width, sep.height);
        let bits = if mono { 1 } else { 4 };
        let row_bytes = (bits * w).div_ceil(8);
        let mut raw = vec![0u8; row_bytes * h];
        for y in 0..h {
            for x in 0..w {
                let k = y * w + x;
                // ImageMask: sample 0 paints (Decode [0 1]).
                let v = if mono { 1 - sep.planes[3][k] } else { toner_mix(&sep.planes, k) };
                let bit = bits * x;
                raw[y * row_bytes + bit / 8] |= v << (8 - bits - bit % 8);
            }
        }
        let pt = |px: f64| px * 72.0 / dpi as f64;
        let (img_w, img_h) = (pt(w as f64), pt(h as f64));
        // A margin only for the caption; a chart without one may fill the page.
        let pad = if caption.is_some() { 24.0 } else { 0.0 };
        let page_w = 612f64.max(img_w + pad);
        let page_h = 792f64.max(img_h + pad);
        // Centered on the page, snapped to device pixels; with a caption, the
        // image sits higher, leaving room for the caption under it.
        let snap = |v: f64| pt((v * dpi as f64 / 72.0).round());
        let lift = if caption.is_some() { 6.0 } else { 0.0 };
        let (ox, oy) = (snap((page_w - img_w) / 2.0), snap((page_h - img_h) / 2.0 + lift));
        let mut content = if mono {
            format!("q 0 g {img_w:.4} 0 0 {img_h:.4} {ox:.4} {oy:.4} cm /Im0 Do Q\n")
        } else {
            format!("q {img_w:.4} 0 0 {img_h:.4} {ox:.4} {oy:.4} cm /Im0 Do Q\n")
        };
        for (x, y, rw, rh, [r, g, b]) in rects.iter() {
            content += &format!(
                "{r:.4} {g:.4} {b:.4} rg {:.4} {:.4} {:.4} {:.4} re f\n",
                ox + pt(*x as f64),
                oy + img_h - pt((*y + *rh) as f64),
                pt(*rw as f64),
                pt(*rh as f64)
            );
        }
        if let Some(c) = caption {
            // 6 pt, its baseline 8 pt below the image.
            content += &format!("BT /F1 6 Tf 0 g {ox:.2} {:.2} Td ({}) Tj ET\n", oy - 8.0, pdf_text(c));
        }
        for (x, y, size, t) in labels.iter() {
            let (font, t) = match t.strip_prefix('*') {
                Some(t) => ("F2", t),
                None => ("F1", t.as_str()),
            };
            content += &format!("BT /{font} {size} Tf 0 g {:.2} {:.2} Td ({}) Tj ET\n", ox + pt(*x as f64), oy + img_h - pt(*y as f64), pdf_text(t));
        }
        let palette: String = TONER_RGB.concat().iter().map(|v| format!("{v:02x}")).collect();
        let image_dict = if mono {
            format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ImageMask true /BitsPerComponent 1 /Decode [0 1] /Interpolate false /Filter /FlateDecode")
        } else {
            format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace [/Indexed /DeviceRGB 8 <{palette}>] /BitsPerComponent 4 /Interpolate false /Filter /FlateDecode")
        };
        let n = page_obj(i);
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2} {page_h:.2}] /Resources << /XObject << /Im0 {} 0 R >> /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>",
            n + 2,
            n + 1
        ).into_bytes());
        objs.push(pdf_content(&content));
        objs.push(pdf_stream(&image_dict, &zlib(&raw)));
    }

    pdf_file(&objs, 5)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses and checks a command line.
    fn check(line: &str) -> Result<Opts, String> {
        let args: Vec<String> = line.split(' ').map(String::from).collect();
        let (pos, o) = parse(&args[0], &args[1..])?;
        check_opts(&args[0], &pos, &o)?;
        Ok(o)
    }

    /// Transparent parts of a picture are white, half-transparent black gray.
    #[test]
    fn transparent_pictures_load_on_white() {
        let path = std::env::temp_dir().join(format!("astrolabel-clear-{}.png", std::process::id()));
        image::RgbaImage::from_fn(3, 1, |x, _| image::Rgba([0, 0, 0, [0, 128, 255][x as usize]])).save(&path).unwrap();
        let img = calib::load_upright(path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(img.unwrap().as_raw()[..], [255, 255, 255, 127, 127, 127, 0, 0, 0]);
    }

    /// Cells too small to read are refused, not drawn.
    #[test]
    fn tiny_cells_are_refused() {
        let cell = |k: &str, v: &str| chart_cell(&HashMap::from([(k.to_string(), v.to_string())]), 600);
        assert!(cell("cell-px", "5").is_err() && cell("cell-mm", "0.1").is_err());
        assert_eq!(cell("cell-px", "6").unwrap(), 6.0);
    }

    /// A tone file nested past any profile is an error, not a stack overflow.
    #[test]
    fn deep_tone_files_are_refused() {
        let path = std::env::temp_dir().join(format!("astrolabel-deep-{}.json", std::process::id()));
        std::fs::write(&path, "[".repeat(200_000)).unwrap();
        let r = calib::read_tones(path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(r.is_err());
    }

    /// A photo stored sideways, as phones store them, loads upright.
    #[test]
    fn photos_load_upright() {
        use image::ImageEncoder;
        let path = std::env::temp_dir().join(format!("astrolabel-upright-{}.png", std::process::id()));
        // 3 x 2, its left column white; EXIF orientation 6: turn it a quarter clockwise.
        let side = image::RgbImage::from_fn(3, 2, |x, _| image::Rgb([if x == 0 { 255 } else { 0 }; 3]));
        let exif = [b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0];
        let mut enc = image::codecs::png::PngEncoder::new(std::fs::File::create(&path).unwrap());
        enc.set_exif_metadata(exif.to_vec()).unwrap();
        enc.write_image(side.as_raw(), 3, 2, image::ExtendedColorType::Rgb8).unwrap();
        let img = calib::load_upright(path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
        let img = img.unwrap();
        assert_eq!(img.dimensions(), (2, 3));
        assert!((0..3).all(|y| (0..2).all(|x| img.get_pixel(x, y)[0] == if y == 0 { 255 } else { 0 })));
    }

    #[test]
    fn options() {
        assert_eq!(check("encode p.jpg --mono --out a.pdf --out b.TIF").unwrap()["out.tiff"], "b.TIF");
        assert!(check("decode --help").unwrap().contains_key("help"));
        assert!(check("encode --origin -5,0 --out a.png").is_ok(), "a value may start with a dash");
        for bad in [
            "paint",
            "encode --bogus 1",
            "encode --out a.jpg",
            "encode --out a.png --out b.png",
            "encode --gray 0.2 --gray 0.3",
            "encode --caption",
            "encode --caption --out a.png",
            "encode p.jpg --gray 0.3",
            "encode --size-mm 5x5 --size-px 5x5",
            "encode --cell-mm 1 --cell-px 9",
            "encode --linear --tones t.json",
            "encode --screen --linear",
            "calibrate --out a.png",
            "calibrate --image a.jpg --turn 45",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn numbers() {
        let o = |k: &str, v: &str| Opts::from([(k.to_string(), v.to_string())]);
        assert_eq!(size_px(&o("size-mm", "25.4x50.8"), 600, (1, 1)), Ok((600, 1200)));
        for v in ["nanx5", "-5x5", "0x5", "infx5", "99999999x99999999"] {
            assert!(size_px(&o("size-px", v), 600, (1, 1)).is_err(), "{v}");
        }
        assert_eq!(gray_opt(&o("gray", "0.3")), Ok(0.3));
        assert!(["25", "-1", "nan"].iter().all(|v| gray_opt(&o("gray", v)).is_err()));
        assert!(["inf", "nan"].iter().all(|v| turn_opt(&o("turn", v), 0.0).is_err()));
    }

    #[test]
    fn pdf_strings() {
        assert_eq!(pdf_text("José (©) — a\\b\n"), r"Jos\351 \(\251\) \227 a\\b ");
        assert_eq!(pdf_info("a(b"), r"(a\(b)");
        assert_eq!(pdf_info("é"), "<FEFF00E9>");
        assert!(pdf_can_show("Zoë’s 5 € map").is_ok());
        assert!(pdf_can_show("月").is_err());
    }
}
