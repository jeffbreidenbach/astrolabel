//! `astrolabel` — command-line encoder and decoder for
//! self-locating halftone charts. A library so the Python package can run
//! it too (see `astrolabel-python`); `main.rs` only passes the arguments.

#![forbid(unsafe_code)]

use astrolabel_core::chart::{coverage_for, luma_coverage, Tones, SOLIDS, SYMBOLOGY_VERSION};
use astrolabel_core::codes::{CodeSet, Rng};
use astrolabel_core::encode::{Separations, CHANNELS};
use astrolabel_core::{Cell, Chart, EncodeError, Fix, Image, Payload, PayloadReader, ToneCurves, CHART_CELLS, DEFAULT_TURN};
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
      --out <file>          write the chart; .pdf, .png or .tif, or .ps, CMYK
                            for PostScript 3 printers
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
                            .csv, a table (i,j,x,y,di,dj)
      --data <file>         write the data payload: the link, text or bytes

  astrolabel calibrate [options]
      --out <file>          write calibration PDF for printing, or .ps to
                            calibrate for .ps charts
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
/// becomes option `out.pdf`, `out.png`, `out.tiff` or `out.ps` by the file's extension.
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
                "ps" => "out.ps".into(),
                _ => return Err(format!("{v}: --out writes .pdf, .png, .tif or .ps")),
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
        for (k, name) in [("linear", "--linear"), ("tones", "--tones"), ("out.ps", "a .ps file")] {
            if has("screen") && has(k) {
                return Err(format!("{name} is for printed charts, not --screen"));
            }
        }
    }
    if cmd == "calibrate" {
        if has("out.png") || has("out.tiff") {
            return Err("calibrate --out writes a .pdf or .ps".into());
        }
        for k in ["turn", "cell-mm"] {
            if has(k) && !has("out.pdf") && !has("out.ps") {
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

/// [`caption_for`] a picture, if any; fails if a PDF or .ps wanted can't show it.
fn caption_opt(input: Option<&str>, o: &Opts) -> Result<Option<String>, String> {
    let caption = match input {
        Some(i) => caption_for(i, o)?,
        None => o.get("caption").cloned(),
    };
    if o.contains_key("out.pdf") || o.contains_key("out.ps") {
        caption.as_deref().map_or(Ok(()), pdf_can_show)?;
    }
    Ok(caption)
}

/// A chart for a screen ([`Chart::screen`]): the picture (or plain gray)
/// scaled to the largest whole-cell size that fits --size-px (default
/// 3840x2160).
fn cmd_screen(pos: &[String], o: &Opts) -> Result<(), String> {
    let input = picture_arg(pos)?;
    want_output(o)?;
    let payload = payload_opt(o)?;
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
    let carries = payload_line(&payload, src.width() as f64 * src.height() as f64 / (cell * cell) as f64)?;
    let mut chart = Chart::new(src.width() as usize, src.height() as usize).origin(origin.0, origin.1).cell_px(cell as f64).turn(turn_opt(o, DEFAULT_TURN)?);
    if let Some(p) = payload {
        chart = chart.payload(p);
    }
    let img = on_screen(&chart, &src)?;
    let (cols, rows) = (img.width() as usize / cell, img.height() as usize / cell);
    let about = format!("Astrolabel screen chart; {cols} x {rows} cells of {cell} px; origin {} {}", origin.0, origin.1);
    let wrote = save_screen(&img, o, dpi, &about, caption.as_deref())?;
    print!("wrote {}: {about}\n{carries}", wrote.join(", "));
    Ok(())
}

/// `chart` drawn for a screen over `src`, a picture of its size.
fn on_screen(chart: &Chart, src: &image::RgbImage) -> Result<image::RgbImage, String> {
    let rgb = chart.screen(&picture(src)).map_err(|e| e.to_string())?;
    Ok(image::RgbImage::from_raw(src.width(), src.height(), rgb).unwrap())
}

/// `img` as the library takes it.
fn picture(img: &image::RgbImage) -> Image<'_> {
    Image::rgb(img.width() as usize, img.height() as usize, img.as_raw())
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

/// `px` in whole device px, at least one.
fn whole_cell(px: f64) -> Result<f64, String> {
    let whole = px.round();
    if whole < 1.0 {
        return Err("cells would be under 1 px: use larger cells or a higher --dpi".into());
    }
    Ok(whole)
}

/// A screen chart's cell size: whole px (default 12).
fn screen_cell(o: &Opts, dpi: u32) -> Result<usize, String> {
    Ok(whole_cell(cell_px(o, dpi, 12.0)?)? as usize)
}

/// Fail unless --out names an output.
fn want_output(o: &Opts) -> Result<(), String> {
    if ["out.pdf", "out.png", "out.tiff", "out.ps"].iter().any(|k| o.contains_key(*k)) {
        Ok(())
    } else {
        Err("encode wants --out <file> (.pdf, .png, .tif or .ps)".into())
    }
}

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
    if o.contains_key("puzzle") {
        return cmd_puzzle(pos, o);
    }
    if o.contains_key("screen") {
        return cmd_screen(pos, o);
    }
    let input = picture_arg(pos)?;
    want_output(o)?;
    let payload = payload_opt(o)?;
    let dpi = dpi_opt(o, 600)?;
    let origin = parse_origin(o)?;
    let caption = caption_opt(input, o)?;
    // Cells keep their size on paper at any --dpi: 1.355 mm, or --cell-px,
    // --cell-mm or the --tones' (chart_cell).
    let cell_dev = chart_cell(o, dpi)?;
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
    let turn = chart_turn(o)?;
    let carries = payload_line(&payload, w as f64 * h as f64 / (cell_dev * cell_dev))?;
    let chart = paper_chart(o, (w, h), origin, cell_dev, turn, payload)?;
    let src = src.map(|src| resize(&src, w as u32, h as u32));
    let sep = on_paper(&chart, (w, h), src.as_ref(), deep_gain(src.as_ref(), o), cell_dev / dpi as f64 * 25.4, o)?;
    // Turned, the sheet covers more chart than its size: warn if it runs
    // past the end of the code's period, where addresses wrap to its start.
    let (sn, cs) = turn.to_radians().sin_cos();
    let (nx, ny) = (w as f64 / cell_dev, h as f64 / cell_dev);
    let (ex, ey) = (cs.abs() * nx + sn.abs() * ny, sn.abs() * nx + cs.abs() * ny);
    let (px, py) = (CHART_CELLS.0 as f64, CHART_CELLS.1 as f64);
    let (endx, endy) = (origin.0 as f64 + ex, origin.1 as f64 + ey);
    if origin.0 < 0 || origin.1 < 0 || endx > px || endy > py {
        eprintln!(
            "warning: the turned chart covers cells {}..{:.0} x {}..{:.0}, past the code's period ({px} x {py}): addresses there wrap to the period's start",
            origin.0, endx, origin.1, endy
        );
    }
    let names = ["cyan", "magenta", "yellow", "black"];
    let cov = (0..4)
        .map(|c| format!("{} {:.1}%", names[c], 100.0 * sep.planes[c].iter().map(|&v| v as f64).sum::<f64>() / (w * h) as f64))
        .collect::<Vec<_>>()
        .join(", ");
    let meta = format!(
        "Astrolabel chart\nsymbology {SYMBOLOGY_VERSION}\nturned {} deg\ncells {} x {} (turned: chart cells {} to {:.0} x {} to {:.0})\norigin {} {}\ncell_px {cell_dev:.2}\ndpi {dpi}\nsize_mm {:.2} x {:.2}\ncoverage {cov}\n",
        turn,
        nx.round(),
        ny.round(),
        origin.0,
        endx,
        origin.1,
        endy,
        origin.0,
        origin.1,
        w as f64 / dpi as f64 * 25.4,
        h as f64 / dpi as f64 * 25.4,
    );
    let wrote = save_sheet(&sep, black_only(input, o), o, dpi, &one_line(&meta), caption.as_deref())?;
    print!("wrote {}\n{meta}{carries}", wrote.join(", "));
    Ok(())
}

/// A chart to print, `size` device px, with --tones' curves (the built-in
/// ones by default, none with --linear).
fn paper_chart(o: &Opts, size: (usize, usize), origin: (i64, i64), cell: f64, turn: f64, payload: Option<Payload>) -> Result<Chart, String> {
    let chart = Chart::new(size.0, size.1).origin(origin.0, origin.1).dpi(dpi_opt(o, 600)? as f64).cell_px(cell).turn(turn).tones(&tones(o)?);
    Ok(match payload {
        Some(p) => chart.payload(p),
        None => chart,
    })
}

/// `chart`, with cells of `cell_mm`, printed over `src`, a picture of its
/// size, or plain --gray: in color, or black only with --mono. With
/// --mono-deep, `gain` ([`deep_gain`]) reaches past the ceiling.
fn on_paper(chart: &Chart, (width, height): (usize, usize), src: Option<&image::RgbImage>, gain: f32, cell_mm: f64, o: &Opts) -> Result<Separations, String> {
    let gray = gray_opt(o)?;
    let (deep, tones) = (o.contains_key("mono-deep"), tones(o)?.at(cell_mm));
    let planes = match src {
        None => chart.coverage(|_, _| [0.0, 0.0, 0.0, coverage_for(gray)]),
        Some(src) if is_mono(o) => chart.coverage(|x, y| deep_coverage(darkness(src.get_pixel(x as u32, y as u32)) * gain, deep, tones.as_ref())),
        Some(src) => chart.picture(&picture(src)),
    };
    let planes = planes.map_err(|e| e.to_string())?;
    Ok(Separations { width, height, planes })
}

/// Writes a printed sheet (`gray`: black toner alone) to every --out file; returns their paths.
fn save_sheet<'a>(sep: &Separations, gray: bool, o: &'a Opts, dpi: u32, about: &str, caption: Option<&str>) -> Result<Vec<&'a str>, String> {
    let mut wrote = vec![];
    if let Some(path) = o.get("out.pdf") {
        std::fs::write(path, pdf_pages(&[(&pack(sep, gray), &[], &[])], LETTER, dpi, gray, about, caption)).map_err(|e| format!("{path}: {e}"))?;
        wrote.push(path.as_str());
    }
    if let Some(path) = o.get("out.png") {
        save_sheet_png(sep, dpi, gray, path, about, caption)?;
        wrote.push(path.as_str());
    }
    if let Some(path) = o.get("out.tiff") {
        write_cmyk_tiff(sep, dpi, about, caption, path)?;
        wrote.push(path.as_str());
    }
    if let Some(path) = o.get("out.ps") {
        std::fs::write(path, ps_page(&(&pack_toners(sep, gray), &[], &[]), LETTER, dpi, gray, about, caption)).map_err(|e| format!("{path}: {e}"))?;
        wrote.push(path.as_str());
    }
    Ok(wrote)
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
    let (pdf_path, ps_path) = (o.get("out.pdf"), o.get("out.ps"));
    if image.is_none() && pdf_path.is_none() && ps_path.is_none() {
        return Err("calibrate wants --out <file.pdf or .ps> or --image <file>".into());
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
    if pdf_path.is_none() && ps_path.is_none() {
        return Ok(());
    }
    let (sep, rects, labels) = sheet3(chart_turn, chart_cell).0;
    let about = caption.map_or("Astrolabel calibration".into(), |c| format!("Astrolabel calibration; {c}"));
    if let Some(path) = pdf_path {
        std::fs::write(path, pdf_pages(&[(&pack(&sep, false), &rects, &labels)], LETTER, dpi, false, &about, None)).map_err(|e| format!("{path}: {e}"))?;
        println!("wrote {path}");
    }
    if let Some(path) = ps_path {
        std::fs::write(path, ps_page(&(&pack_toners(&sep, false), &rects, &labels), LETTER, dpi, false, &about, None)).map_err(|e| format!("{path}: {e}"))?;
        println!("wrote {path}");
    }
    Ok(())
}

/// How dark a picture's px is, 0 to 1.
fn darkness(p: &image::Rgb<u8>) -> f32 {
    let [r, g, b] = p.0.map(|v| v as f32 / 255.0);
    1.0 - (0.299 * r + 0.587 * g + 0.114 * b)
}

/// With --mono-deep, the gain that makes the picture's darkest tone (its
/// 99.5th percentile) solid, so its darks reach past the ceiling; else 1.
fn deep_gain(src: Option<&image::RgbImage>, o: &Opts) -> f32 {
    let Some(src) = src.filter(|_| o.contains_key("mono-deep")) else { return 1.0 };
    let mut dark: Vec<f32> = src.pixels().step_by(7).map(darkness).collect();
    dark.sort_by(f32::total_cmp);
    1.0 / dark[dark.len() * 995 / 1000].max(0.05)
}

/// Whether a printed chart is of black toner alone.
fn black_only(input: Option<&str>, o: &Opts) -> bool {
    (is_mono(o) || input.is_none()) && !o.contains_key("mono-deep")
}

/// Hatch coverages (C, M, Y, K) for a black-only darkness: black hatch lines
/// through the printer's measured black curve (unless `linear`), and with
/// `deep`, darks past the ceiling also get cyan and magenta hatch lines that fill
/// the gaps (narrower ones would lie hidden under the black).
fn deep_coverage(dark: f32, deep: bool, tones: Option<&Tones>) -> [f32; 4] {
    use astrolabel_core::chart::CEILING;
    let dark = dark.clamp(0.0, 1.0);
    let fill = if deep && dark > CEILING { dark } else { 0.0 };
    [fill, fill, 0.0, luma_coverage(dark, tones)]
}

/// The printer's tone curves: --tones, or the built-in ones; none with
/// --linear.
fn tones(o: &Opts) -> Result<ToneCurves, String> {
    match o.get("tones") {
        _ if o.contains_key("linear") => Ok(ToneCurves::linear()),
        Some(path) => calib::read_tones(path),
        None => Ok(ToneCurves::default()),
    }
}

/// A printed chart's turn: --turn; else the turn its --tones were measured
/// at (they hold only there); else the default.
fn chart_turn(o: &Opts) -> Result<f64, String> {
    let default = astrolabel_core::chart::TILT_DEG;
    if o.contains_key("turn") || o.contains_key("screen") || o.contains_key("linear") {
        return turn_opt(o, default);
    }
    if let Some(path) = o.get("tones") {
        if let Some(t) = calib::read_tones(path)?.turn() {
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

/// `src` at `w` × `h` px.
fn resize(src: &image::RgbImage, w: u32, h: u32) -> image::RgbImage {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    image::RgbImage::from_raw(w, h, astrolabel_core::picture::resize::<3>(src.as_raw(), sw, sh, w as usize, h as usize)).unwrap()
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

/// The payload --url, --text or --data gives, if any.
fn payload_opt(o: &Opts) -> Result<Option<Payload>, String> {
    Ok(Some(match (o.get("url"), o.get("text"), o.get("data")) {
        (None, None, None) => return Ok(None),
        (Some(url), None, None) => Payload::Url(url.clone()),
        (None, Some(text), None) => Payload::Text(text.clone()),
        (None, None, Some(file)) => Payload::Data(std::fs::read(file).map_err(|e| format!("{file}: {e}"))?),
        _ => return Err("give one of --url, --text and --data".into()),
    }))
}

/// What encode says of its payload, if any: a link, or the size of anything
/// else, and about how much of a chart of `cells` cells it takes to read it.
#[doc(hidden)] // (Public for astrolabel-web.)
pub fn payload_line(payload: &Option<Payload>, cells: f64) -> Result<String, String> {
    use astrolabel_core::payload::{len_bits, NEEDED, SPLIT_DATA};
    let Some(p) = payload else { return Ok(String::new()) };
    let what = match p {
        Payload::Url(url) => url.clone(),
        Payload::Text(text) => format!("text, {} bytes", text.len()),
        Payload::Data(data) => format!("binary, {} bytes", data.len()),
    };
    let share = (100.0 * NEEDED * len_bits(p)? as f64 / (SPLIT_DATA * cells)).round().min(100.0);
    let share = if share < 1.0 { "under 1%".into() } else { format!("about {share}%") };
    Ok(format!("payload: {what}; needs {share} of the chart to decode\n"))
}

/// A payload for a terminal: a link as is (RFC 3986 characters only, so
/// nothing in it acts on the terminal), text quoted and escaped, bytes by
/// type and count with the first 32 in hex.
fn payload_text(c: &Payload) -> String {
    let bytes = |what: &str, b: &[u8]| {
        let hex: String = b.iter().take(32).map(|x| format!("{x:02x}")).collect();
        format!("{what}, {} bytes: {hex}{}", b.len(), if b.len() > 32 { "..." } else { "" })
    };
    match c {
        Payload::Url(u) => u.clone(),
        Payload::Text(t) => format!("{t:?}"),
        Payload::Data(data) => bytes("binary", data),
    }
}

fn cmd_decode(pos: &[String], o: &Opts) -> Result<(), String> {
    let [input] = pos else { return Err("decode wants one image".into()) };
    // As stored, not turned upright, so positions are the file's own px.
    let src = calib::on_white(image::open(input).map_err(|e| format!("{input}: {e}"))?);
    let photo = Image::rgb(src.width() as usize, src.height() as usize, src.as_raw());
    let t = std::time::Instant::now();
    let f = photo.decode().map_err(|e| e.to_string())?;
    let ms = t.elapsed().as_secs_f64() * 1e3;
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
    let mut reader = PayloadReader::new();
    reader.add(&photo, &f);
    match reader.decode() {
        Some(payload) => {
            println!("payload: {}", payload_text(&payload));
            if let Some(out) = o.get("data") {
                let b = match &payload {
                    Payload::Url(s) | Payload::Text(s) => s.as_bytes(),
                    Payload::Data(data) => data,
                };
                std::fs::write(out, b).map_err(|e| format!("{out}: {e}"))?;
                println!("wrote {out}");
            }
        }
        None if f.has_payload => println!("payload: too little of it in {} cells", reader.cells()),
        None => println!("payload: none"),
    }
    if o.contains_key("homography") {
        let m = f.homography.map(|v| v / f.homography[8]);
        println!("homography");
        for r in m.chunks(3) {
            println!("{:>13.5e} {:>13.5e} {:>13.5e}", r[0], r[1], r[2]);
        }
    }
    if let Some(out) = o.get("measure") {
        write_cell_plot(input, &src, &f, out)?;
    }
    Ok(())
}

/// Finds every cell in `src`, which `fix` is of, and writes `out`, a zoomable
/// HTML plot of each cell's deviation from the projective lattice that best
/// fits them all, over the dimmed image (as the app's Measure); or, for a
/// `.csv` `out`, a table: each cell's address (i, j), position (x, y) in image
/// px, and deviation (di, dj) in chart cells.
fn write_cell_plot(name: &str, src: &image::RgbImage, fix: &Fix, out: &str) -> Result<(), String> {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let gray: Vec<u8> = src.pixels().map(|p| ((299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32 + 500) / 1000) as u8).collect();
    let t = std::time::Instant::now();
    let cells = Image::gray(w, h, &gray).locate_cells(fix);
    let secs = t.elapsed().as_secs_f64();
    if cells.len() < 8 {
        return Err(format!("only {} cells found", cells.len()));
    }
    let dev = astrolabel_core::lattice_residuals(&cells);
    let mut mags: Vec<f64> = dev.iter().map(|d| d.0.hypot(d.1)).collect();
    let rms = (mags.iter().map(|m| m * m).sum::<f64>() / mags.len() as f64).sqrt();
    // In px too, as the app gives it: a lens's distortion is a matter of px,
    // whatever the distance.
    let px = astrolabel_core::region::lattice_residuals_px(&cells);
    let rms_px = (px.iter().map(|d| d.0 * d.0 + d.1 * d.1).sum::<f64>() / px.len() as f64).sqrt();
    mags.sort_by(f64::total_cmp);
    let p95 = mags[(mags.len() - 1) * 95 / 100];
    let summary = format!("{} cells in {secs:.1} s; off the lattice: RMS {rms:.5} cell ({rms_px:.3} px), 95% under {p95:.5} cell\nwrote {out}", cells.len());
    if std::path::Path::new(out).extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        let mut t = String::with_capacity(cells.len() * 48 + 16);
        t += "i,j,x,y,di,dj\n";
        for (c, d) in cells.iter().zip(&dev) {
            t += &format!("{},{},{:.2},{:.2},{:.5},{:.5}\n", c.i, c.j, c.x, c.y, d.0, d.1);
        }
        std::fs::write(out, t).map_err(|e| format!("{out}: {e}"))?;
        println!("{summary}");
        return Ok(());
    }
    // The plot points each deviation the way it lies in the image, as long as
    // it is in cells.
    let at = |i: f64, j: f64| {
        let m = &fix.homography;
        let k = m[6] * i + m[7] * j + m[8];
        ((m[0] * i + m[1] * j + m[2]) / k, (m[3] * i + m[4] * j + m[5]) / k)
    };
    let in_image = |c: &Cell, d: &(f64, f64)| {
        let (i, j) = (c.i as f64, c.j as f64);
        let (p, q) = (at(i, j), at(i + d.0, j + d.1));
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let k = d.0.hypot(d.1) / dx.hypot(dy);
        if k.is_finite() {
            (dx * k, dy * k)
        } else {
            (0.0, 0.0)
        }
    };
    let mut jpeg = Vec::new();
    let photo = match image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85).encode_image(src) {
        Ok(()) => js_string(&format!("data:image/jpeg;base64,{}", base64(&jpeg))),
        Err(_) => "null".into(),
    };
    let mut data = String::with_capacity(cells.len() * 48);
    for (c, d) in cells.iter().zip(&dev) {
        let e = in_image(c, d);
        data += &format!("{:.2},{:.2},{},{},{:.5},{:.5},", c.x, c.y, c.i, c.j, e.0, e.1);
    }
    data.pop();
    let json = format!(
        "{{\"name\":{},\"width\":{w},\"height\":{h},\"cell_px\":{:.3},\"rms\":{rms:.5},\"rms_px\":{rms_px:.5},\"p95\":{p95:.5},\"photo\":{photo},\"cells\":[{data}]}}",
        js_string(&std::path::Path::new(name).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()),
        fix.cell_px,
    );
    std::fs::write(out, include_str!("cells.html").replacen("/*DATA*/", &json, 1)).map_err(|e| format!("{out}: {e}"))?;
    println!("{summary}");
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
/// on a sheet to print or, with --screen, on a black screen. The picture,
/// turned as far as the chart is, is drawn as one chart, its edges along the
/// cells'; the pieces are cut from that and turned by quarter turns alone, so
/// every hatch line keeps the angle and the px it was drawn with. Writes the
/// image (PDF, PNG or TIFF), its metadata listing each piece's cells, center
/// and angle.
fn cmd_puzzle(pos: &[String], o: &Opts) -> Result<(), String> {
    let input = picture_arg(pos)?;
    want_output(o)?;
    let caption = caption_opt(input, o)?;
    let payload = payload_opt(o)?;
    let print = !o.contains_key("screen");
    let dpi = dpi_opt(o, if print { 600 } else { SCREEN_DPI })?;
    let turn = chart_turn(o)?;
    let cell = if print { chart_cell(o, dpi)? as usize } else { screen_cell(o, dpi)? };
    // The sheet, by default as large as encode's.
    let mm = |v: f64| (v / 25.4 * dpi as f64).round() as u32;
    let (cw, ch) = size_px(o, dpi, if print { (mm(FILL_MM.0), mm(FILL_MM.1)) } else { (3840, 2160) })?;
    let grid = &o["puzzle"];
    let count = |v: &str| v.parse::<usize>().ok().filter(|&n| n > 0);
    let (pc, pr) = grid.split_once('x').and_then(|(c, r)| Some((count(c)?, count(r)?))).ok_or(format!("--puzzle wants <c>x<r>, not {grid}"))?;
    let origin = parse_origin(o)?;
    // The chart takes the picture's shape, its longer side a share of the
    // output's shorter side (79 cells on the default sheet, 120 on a
    // 3840x2160 screen). Without a picture, a square of plain gray.
    let src = picture_or_gray(input, o, 1000, 1000)?;
    let src = if print { src } else { mono_screen(src, o) };
    let share = if print { SHEET_SHARE } else { 2.0 / 3.0 };
    let n = (share * cw.min(ch) as f64 / cell as f64).floor() as usize;
    if n < pc.max(pr) {
        return Err(format!("--puzzle {pc}x{pr}: the chart is only {n} cells across"));
    }
    let aspect = src.width() as f64 / src.height() as f64;
    let (nx, ny) = if aspect >= 1.0 { (n, ((n as f64 / aspect).round() as usize).max(pr)) } else { (((n as f64 * aspect).round() as usize).max(pc), n) };
    let (w, h) = (nx * cell, ny * cell);
    // (The library checks the payload against the turned chart below, which is
    // larger: only the picture is cut out.)
    let needed = match &payload {
        Some(p) => astrolabel_core::payload::cells_for(astrolabel_core::payload::len_bits(p)?),
        None => 0,
    };
    if needed > nx * ny {
        return Err(EncodeError::PayloadTooLong { needed, available: nx * ny }.to_string());
    }
    let carries = payload_line(&payload, (nx * ny) as f64)?;

    // One chart, large enough for the turned picture, and the picture on it:
    // `place` takes chart cells, from the picture's corner, to chart px.
    let (sn, cs) = turn.to_radians().sin_cos();
    let extent = |x: f64, y: f64| (cs.abs() * x + sn.abs() * y, sn.abs() * x + cs.abs() * y);
    let (ex, ey) = extent(nx as f64, ny as f64);
    // Its sides, in cells.
    let (tx, ty) = (ex.ceil() + 2.0, ey.ceil() + 2.0);
    // The chart's cells start at the corner of its own turned bounding box. The
    // picture starts a whole number of them (mx, my) in, about centered.
    let (bx, by) = extent(tx, ty);
    let (mx, my) = (((bx - nx as f64) / 2.0).round(), ((by - ny as f64) / 2.0).round());
    let c = cell as f64;
    let place = |x: f64, y: f64| {
        let (x, y) = (x + mx - bx / 2.0, y + my - by / 2.0);
        ((tx / 2.0 + cs * x - sn * y) * c, (ty / 2.0 + sn * x + cs * y) * c)
    };
    let fitted = astrolabel_core::picture::cover::<3>(src.as_raw(), src.width() as usize, src.height() as usize, w, h);
    let fitted = image::RgbImage::from_raw(w as u32, h as u32, fitted).unwrap();
    let (tw, th) = (tx as usize * cell, ty as usize * cell);
    let (left, top) = place(0.0, 0.0);
    let turned = image::RgbImage::from_fn(tw as u32, th as u32, |x, y| {
        let (x, y) = (x as f64 + 0.5 - left, y as f64 + 0.5 - top);
        let (x, y) = (cs * x + sn * y - 0.5, -sn * x + cs * y - 0.5);
        image::imageops::interpolate_bilinear(&fitted, x.clamp(0.0, w as f64 - 1.0) as f32, y.clamp(0.0, h as f64 - 1.0) as f32).unwrap()
    });
    // So that the picture's corner is at --origin. (The code repeats without a
    // seam, so cells before 0 are those at its end.)
    let start = ((origin.0 - mx as i64).rem_euclid(CHART_CELLS.0), (origin.1 - my as i64).rem_euclid(CHART_CELLS.1));

    let mut rng = Rng::new(1);
    let mut pieces = jigsaw(&mut rng, (pc, pr), (nx as f64 / pc as f64, ny as f64 / pr as f64), place);
    for i in (1..pieces.len()).rev() {
        pieces.swap(i, (rng.next_u64() % (i as u64 + 1)) as usize);
    }
    // Printed, pieces lie 2 mm apart at least; on a screen, where a mm is a few
    // px, the most of 8 to 1 cells that fits, so the camera sees one piece at a
    // time.
    let mm_px = (dpi as f64 / 25.4).round().max(1.0) as i64;
    let (clears, tries) = if print { (vec![2], 100) } else { ([8, 6, 5, 4, 3, 2, 1].map(|n| (n * cell as i64 + mm_px - 1) / mm_px).to_vec(), 10) };
    let spots = clears
        .iter()
        .flat_map(|&clear| std::iter::repeat_n(clear, tries))
        .find_map(|clear| scatter(&mut rng, &pieces, (cw as i64, ch as i64), mm_px, clear))
        .ok_or("the pieces don't fit on the sheet")?;

    let mut listing = format!("Astrolabel puzzle\nsymbology {SYMBOLOGY_VERSION}\n");
    for (k, (p, &(x, y, quarter))) in pieces.iter().zip(&spots).enumerate() {
        let [i0, i1] = [p.col, p.col + 1].map(|a| (a as f64 * nx as f64 / pc as f64).round() as i64 + origin.0);
        let [j0, j1] = [p.row, p.row + 1].map(|b| (b as f64 * ny as f64 / pr as f64).round() as i64 + origin.1);
        listing += &format!(
            "piece {k}: chart cells x {i0}..{} y {j0}..{} (+ tabs), center px ({x}, {y}), angle {:.1} deg, center cell ({:.1}, {:.1})\n",
            i1 - 1,
            j1 - 1,
            turn + 90.0 * quarter as f64,
            (p.col as f64 + 0.5) * nx as f64 / pc as f64 - 0.5 + origin.0 as f64,
            (p.row as f64 + 0.5) * ny as f64 / pr as f64 - 0.5 + origin.1 as f64
        );
    }
    let lay = |chart: &[u8], channels: usize| {
        let mut sheet = vec![0u8; cw as usize * ch as usize * channels];
        for (p, &spot) in pieces.iter().zip(&spots) {
            p.paste(chart, tw, &mut sheet, cw as usize, channels, spot);
        }
        sheet
    };
    let wrote = if print {
        let chart = paper_chart(o, (tw, th), start, c, turn, payload)?;
        let src = input.map(|_| &turned);
        let whole = on_paper(&chart, (tw, th), src, deep_gain(input.map(|_| &fitted), o), c / dpi as f64 * 25.4, o)?;
        let sheet = Separations { width: cw as usize, height: ch as usize, planes: whole.planes.map(|p| lay(&p, 1)) };
        let coverage: Vec<String> =
            sheet.planes.iter().zip(CHANNELS).map(|(p, n)| format!("{n} {:.1}%", 100.0 * p.iter().map(|&v| v as f64).sum::<f64>() / p.len() as f64)).collect();
        listing += &format!("cell_px {cell}\ndpi {dpi}\ncoverage {}\n", coverage.join(", "));
        print!("{listing}");
        save_sheet(&sheet, black_only(input, o), o, dpi, &one_line(&listing), caption.as_deref())?
    } else {
        let mut chart = Chart::new(tw, th).origin(start.0, start.1).cell_px(c).turn(turn);
        if let Some(p) = payload {
            chart = chart.payload(p);
        }
        let img = image::RgbImage::from_raw(cw, ch, lay(on_screen(&chart, &turned)?.as_raw(), 3)).unwrap();
        print!("{listing}");
        save_screen(&img, o, dpi, &one_line(&listing), caption.as_deref())?
    };
    print!("wrote {}\n{carries}", wrote.join(", "));
    Ok(())
}

/// A jigsaw piece, as the px it takes from the chart.
struct Piece {
    col: usize,
    row: usize,
    /// Its middle (tabs aside), chart px.
    center: (i64, i64),
    /// Runs of px from its middle: row, first, one past the last.
    runs: Vec<(i64, i64, i64)>,
}

/// Where a piece lies: its middle on the sheet, px, and clockwise quarter
/// turns.
type Spot = (i64, i64, u8);

/// (x, y) turned `quarter` quarter turns clockwise.
fn quarter_turn((x, y): (i64, i64), quarter: u8) -> (i64, i64) {
    match quarter {
        0 => (x, y),
        1 => (-y, x),
        2 => (-x, -y),
        _ => (y, -x),
    }
}

impl Piece {
    /// Copies the piece from `chart` (rows of `cw` px of `channels` bytes)
    /// onto `sheet` (rows of `sw`).
    fn paste(&self, chart: &[u8], cw: usize, sheet: &mut [u8], sw: usize, channels: usize, (x, y, quarter): Spot) {
        for &(dy, x0, x1) in &self.runs {
            for dx in x0..x1 {
                let (tx, ty) = quarter_turn((dx, dy), quarter);
                let from = ((self.center.1 + dy) as usize * cw + (self.center.0 + dx) as usize) * channels;
                let to = ((y + ty) as usize * sw + (x + tx) as usize) * channels;
                sheet[to..to + channels].copy_from_slice(&chart[from..from + channels]);
            }
        }
    }
}

/// Cuts a chart into `cols` × `rows` pieces of `size` cells, with classic tabs
/// on inner edges ([`jigsaw_edge`]). `place` takes cells to chart px. Pieces
/// share their edges, so every px falls in one piece.
fn jigsaw(rng: &mut Rng, (cols, rows): (usize, usize), size: (f64, f64), place: impl Fn(f64, f64) -> (f64, f64)) -> Vec<Piece> {
    let corner = |a: usize, b: usize| (a as f64 * size.0, b as f64 * size.1);
    let mut edge = |p, q, inner| if inner { jigsaw_edge(rng, p, q, size.0.min(size.1)) } else { vec![p, q] };
    // Top edges (left to right) of each row, and left edges (down) of each
    // column, and the last ones' far sides.
    let across: Vec<Vec<_>> = (0..=rows).map(|b| (0..cols).map(|a| edge(corner(a, b), corner(a + 1, b), b > 0 && b < rows)).collect()).collect();
    let down: Vec<Vec<_>> = (0..=cols).map(|a| (0..rows).map(|b| edge(corner(a, b), corner(a, b + 1), a > 0 && a < cols)).collect()).collect();
    let mut pieces = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            let (top, right) = (across[row][col].iter(), down[col + 1][row].iter());
            let (bottom, left) = (across[row + 1][col].iter().rev(), down[col][row].iter().rev());
            let outline: Vec<_> = top.chain(right).chain(bottom).chain(left).map(|&(x, y)| place(x, y)).collect();
            let (x, y) = place((col as f64 + 0.5) * size.0, (row as f64 + 0.5) * size.1);
            let center = (x.round() as i64, y.round() as i64);
            pieces.push(Piece { col, row, center, runs: fill(&outline, center) });
        }
    }
    pieces
}

/// The px whose centers are inside `outline`, as a [`Piece`]'s runs.
fn fill(outline: &[(f64, f64)], center: (i64, i64)) -> Vec<(i64, i64, i64)> {
    let (top, bottom) = outline.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| (m.0.min(p.1), m.1.max(p.1)));
    let mut runs = Vec::new();
    for row in top.floor() as i64..bottom.ceil() as i64 {
        let y = row as f64 + 0.5;
        let sides = outline.iter().zip(outline.iter().cycle().skip(1));
        // (Each side from its upper end, so both pieces it parts round alike.)
        let mut xs: Vec<f64> = sides
            .filter(|(p, q)| (p.1 <= y) != (q.1 <= y))
            .map(|(p, q)| if p.1 <= q.1 { (p, q) } else { (q, p) })
            .map(|(p, q)| p.0 + (y - p.1) / (q.1 - p.1) * (q.0 - p.0))
            .collect();
        xs.sort_by(f64::total_cmp);
        let px = |x: f64| (x - 0.5).ceil() as i64 - center.0;
        runs.extend(xs.as_chunks().0.iter().map(|&[a, b]| (row - center.1, px(a), px(b))));
    }
    runs
}

/// Random spots and quarter turns for the pieces on a `sheet` (px): each
/// wholly on it, `clear` mm from the others, and as far from them as can be.
/// None if a piece finds no room.
fn scatter(rng: &mut Rng, pieces: &[Piece], sheet: (i64, i64), mm_px: i64, clear: i64) -> Option<Vec<Spot>> {
    // The sheet in squares of 1 mm, and which are taken.
    let (gw, gh) = (sheet.0 / mm_px + 1, sheet.1 / mm_px + 1);
    let mut taken = vec![false; (gw * gh) as usize];
    let mut spots: Vec<Spot> = Vec::new();
    for p in pieces {
        // A px of the piece in each square, and its extent.
        let samples: Vec<(i64, i64)> = p
            .runs
            .iter()
            .filter(|r| r.0.rem_euclid(mm_px) == 0)
            .flat_map(|&(y, x0, x1)| (x0..x1).filter(|x| x.rem_euclid(mm_px) == 0).map(move |x| (x, y)))
            .collect();
        let ends = p.runs.iter().flat_map(|&(y, x0, x1)| [(x0, y), (x1 - 1, y)]);
        let (lo, hi) = ends.fold(((0, 0), (0, 0)), |(lo, hi), (x, y)| ((x.min(lo.0), y.min(lo.1)), (x.max(hi.0), y.max(hi.1))));
        let mut best = None;
        let mut far = -1.0;
        for _ in 0..600 {
            let (x, y) = ((rng.f64() * sheet.0 as f64) as i64, (rng.f64() * sheet.1 as f64) as i64);
            let quarter = (rng.next_u64() % 4) as u8;
            let d = spots.iter().map(|s| ((s.0 - x) as f64).hypot((s.1 - y) as f64)).fold(f64::INFINITY, f64::min);
            let on_sheet = [lo, hi].map(|c| quarter_turn(c, quarter)).iter().all(|c| (0..sheet.0).contains(&(x + c.0)) && (0..sheet.1).contains(&(y + c.1)));
            if d <= far || !on_sheet {
                continue;
            }
            let square = |&s: &(i64, i64)| {
                let (dx, dy) = quarter_turn(s, quarter);
                ((x + dx) / mm_px, (y + dy) / mm_px)
            };
            if samples.iter().map(square).all(|(i, j)| !taken[(j * gw + i) as usize]) {
                (far, best) = (d, Some(((x, y, quarter), samples.iter().map(square).collect::<Vec<_>>())));
            }
        }
        let (spot, squares) = best?;
        for (i, j) in squares {
            for j in (j - clear).max(0)..=(j + clear).min(gh - 1) {
                for i in (i - clear).max(0)..=(i + clear).min(gw - 1) {
                    taken[(j * gw + i) as usize] = true;
                }
            }
        }
        spots.push(spot);
    }
    Some(spots)
}

/// One jigsaw edge from p to q (chart cells): the classic tab profile of three
/// cubic Béziers (shoulder, round head on a narrower neck, shoulder), bulging
/// to a random side, every control point jittered so no two tabs match. The
/// tab is sized for an edge of `most` cells at most, so thin pieces hold it.
/// Returns points from p to q inclusive.
fn jigsaw_edge(rng: &mut Rng, p: (f64, f64), q: (f64, f64), most: f64) -> Vec<(f64, f64)> {
    let mut jit = |j: f64| (rng.f64() * 2.0 - 1.0) * j;
    let (t, j) = (0.1, 0.04);
    let (a, b, c, d, e) = (jit(j), jit(j), jit(j), jit(j), jit(j));
    let side = if jit(1.0) > 0.0 { 1.0 } else { -1.0 };
    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
    let (nx, ny) = (-dy * side, dx * side);
    let size = (most / dx.hypot(dy)).min(1.0);
    let pt = |l: f64, w: f64| (p.0 + dx * (0.5 + (l - 0.5) * size) + nx * w * size, p.1 + dy * (0.5 + (l - 0.5) * size) + ny * w * size);
    let k = [
        p,
        pt(0.2, a),
        pt(0.5 + b + d, -t + c),
        pt(0.5 - t + b, t + c),
        pt(0.5 - 2.0 * t + b - d, 3.0 * t + c),
        pt(0.5 + 2.0 * t + b - d, 3.0 * t + c),
        pt(0.5 + t + b, t + c),
        pt(0.5 + b + d, -t + c),
        pt(0.8, e),
        q,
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
type Page<'a> = (&'a Packed, &'a [Rect], &'a [Label]);

/// US Letter, pt.
const LETTER: (f64, f64) = (612.0, 792.0);

/// Rows of a chart, packed as a PDF's image takes them.
struct Packed {
    width: usize,
    height: usize,
    data: Vec<u8>,
}

/// Packs separations for [`pdf_pages`]: 1 bit a pixel for `mono`, else 4.
fn pack(sep: &Separations, mono: bool) -> Packed {
    if mono {
        pack_mono(sep)
    } else {
        pack_bits(sep, 4, |k| toner_mix(&sep.planes, k))
    }
}

/// Packs separations for [`ps_page`]: 1 bit a pixel for `mono`, else 4, a bit
/// per toner (c | m << 1 | y << 2 | k << 3). Color runs on [`UNDER_BLACK`]
/// pixels under black, so toners a little out of line leave no sliver of
/// paper; all the way under, dark pictures would pile up about 300 % toner.
fn pack_toners(sep: &Separations, mono: bool) -> Packed {
    if mono {
        return pack_mono(sep);
    }
    let ([c, m, y, black], w) = (&sep.planes, sep.width);
    let near = |k: usize| (1..=UNDER_BLACK).flat_map(move |n| [k.wrapping_sub(n), k + n, k.wrapping_sub(n * w), k + n * w]);
    pack_bits(sep, 4, |k| match black[k] {
        1 if near(k).all(|n| black.get(n) != Some(&0)) => 8,
        v => c[k] | m[k] << 1 | y[k] << 2 | v << 3,
    })
}

/// How far color runs on under black in a .ps chart, px.
const UNDER_BLACK: usize = 2;

/// Black alone, as an image mask: sample 0 paints (Decode [0 1]).
fn pack_mono(sep: &Separations) -> Packed {
    pack_bits(sep, 1, |k| 1 - sep.planes[3][k])
}

/// `value` of each pixel in `bits` bits, rows on whole bytes.
fn pack_bits(sep: &Separations, bits: usize, value: impl Fn(usize) -> u8) -> Packed {
    let (w, h) = (sep.width, sep.height);
    let row_bytes = (bits * w).div_ceil(8);
    let mut data = vec![0u8; row_bytes * h];
    for y in 0..h {
        for x in 0..w {
            let bit = bits * x;
            data[y * row_bytes + bit / 8] |= value(y * w + x) << (8 - bits - bit % 8);
        }
    }
    Packed { width: w, height: h, data }
}

/// For the web page (astrolabel-web), not a public API: rows of a chart
/// packed for [`web_sheet`] (`ps`: for a .ps file), and as an RGB image `1 / shrink` their size, about
/// as they look printed: in the toners' measured colors, not the pure ones a
/// PDF asks for them with ([`TONER_RGB`]), mixed as light is in paper.
#[doc(hidden)]
pub fn web_rows(planes: [Vec<u8>; 4], width: usize, mono: bool, ps: bool, shrink: usize) -> (Vec<u8>, Vec<u8>) {
    let sep = Separations { width, height: planes[3].len() / width, planes };
    let (w, h) = (width / shrink, sep.height / shrink);
    // Each toner mix's color, to the power 1 / 2.5, in which they average.
    let looks: [[f32; 3]; 9] = std::array::from_fn(|mix| {
        let has = |t: usize| if mix == 8 { t == 3 } else { mix >> t & 1 == 1 };
        std::array::from_fn(|c| (0..4).filter(|&t| has(t)).map(|t| SOLIDS[t][c].powf(1.0 / 2.5)).product())
    });
    let srgb = |v: f32| if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let mut small = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0; 3];
            for k in (0..shrink).flat_map(|dy| (0..shrink).map(move |dx| (y * shrink + dy) * width + x * shrink + dx)) {
                let look = looks[toner_mix(&sep.planes, k) as usize];
                (0..3).for_each(|c| sum[c] += look[c]);
            }
            small.extend(sum.map(|v| (255.0 * srgb((v / (shrink * shrink) as f32).powf(2.5))).round() as u8));
        }
    }
    let packed = if ps && !mono { pack_bits(&sep, 4, |k| (0..4).map(|t| sep.planes[t][k] << t).sum()) } else { pack(&sep, mono) };
    (packed.data, small)
}

/// For the web page too: the PDF, or .ps file, on `paper` (mm), of every row
/// from [`web_rows`], in order.
#[doc(hidden)]
pub fn web_sheet(rows: Vec<u8>, (width, height): (usize, usize), paper: (f64, f64), dpi: u32, mono: bool, ps: bool, about: &str) -> Vec<u8> {
    let paper = (paper.0 / 25.4 * 72.0, paper.1 / 25.4 * 72.0);
    let mut sheet = Packed { width, height, data: rows };
    if !ps {
        return pdf_pages(&[(&sheet, &[], &[])], paper, dpi, mono, about, None);
    }
    if !mono {
        // Only the whole sheet shows how far each pixel is from black's edge.
        let row = width.div_ceil(2);
        let toners = |k: usize| sheet.data[k / width * row + k % width / 2] >> (4 - k % width % 2 * 4);
        let planes = std::array::from_fn(|t| (0..width * height).map(|k| toners(k) >> t & 1).collect());
        sheet = pack_toners(&Separations { width, height, planes }, false);
    }
    ps_page(&(&sheet, &[], &[]), paper, dpi, mono, about, None)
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
/// Pages are `paper` pt (or larger if the image doesn't fit), and each image
/// sits on a whole number of device pixels so it lines up with the printer's
/// grid when printed at actual size. `about` goes in the document info's
/// Subject. A caption goes there too, and is set small in the margin under
/// each image, not on it.
fn pdf_pages(pages: &[Page], paper: (f64, f64), dpi: u32, mono: bool, about: &str, caption: Option<&str>) -> Vec<u8> {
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
    for (i, page) in pages.iter().enumerate() {
        let (w, h) = (page.0.width, page.0.height);
        let (content, page_w, page_h) = page_content(page, paper, dpi, mono, caption);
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
        objs.push(pdf_stream(&image_dict, &zlib(&page.0.data)));
    }

    pdf_file(&objs, 5)
}

/// A page's drawing commands and size (pt). [`ps_page`] draws the same ones,
/// so they are only those its prolog defines.
fn page_content((sheet, rects, labels): &Page, paper: (f64, f64), dpi: u32, mono: bool, caption: Option<&str>) -> (String, f64, f64) {
    let (w, h) = (sheet.width, sheet.height);
    let pt = |px: f64| px * 72.0 / dpi as f64;
    let (img_w, img_h) = (pt(w as f64), pt(h as f64));
    // A margin only for the caption; a chart without one may fill the page.
    let pad = if caption.is_some() { 24.0 } else { 0.0 };
    let page_w = paper.0.max(img_w + pad);
    let page_h = paper.1.max(img_h + pad);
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
    (content, page_w, page_h)
}

/// The PDF drawing commands [`page_content`] uses, in PostScript, and fonts
/// in WinAnsi. Do paints the chart, whose data follows it in the file.
const PS_PROLOG: &str = "\
/q /gsave load def /Q /grestore load def /cm {6 array astore concat} def
/g /setgray load def /rg /setrgbcolor load def /re /rectfill load def /f {} def
/BT {} def /ET {} def /Td /moveto load def /Tj /show load def
/Tf {exch findfont exch scalefont setfont} def
/WinAnsi ISOLatin1Encoding 256 array copy def
WinAnsi 39 /quotesingle put WinAnsi 45 /hyphen put WinAnsi 96 /grave put
WinAnsi 128 [/Euro /.notdef /quotesinglbase /florin /quotedblbase /ellipsis /dagger /daggerdbl
/circumflex /perthousand /Scaron /guilsinglleft /OE /.notdef /Zcaron /.notdef /.notdef /quoteleft
/quoteright /quotedblleft /quotedblright /bullet /endash /emdash /tilde /trademark /scaron
/guilsinglright /oe /.notdef /zcaron /Ydieresis] putinterval
[/F1 /Helvetica /F2 /Helvetica-Bold] aload length 2 idiv {
findfont dup length dict copy dup /Encoding WinAnsi put dup /FID undef definefont pop} repeat
";

/// PostScript 3 of one page like [`pdf_pages`]', but in the printer's own
/// CMYK, `page`'s image from [`pack_toners`]: each pixel gets just its
/// toners, all or nothing, with nothing to convert or screen. (A Brother
/// HL-3170CDW screens the mixes it makes of a PDF's RGB.)
/// Printed at its size whatever the paper: page size policy 5 takes the nearest
/// paper, unscaled. A wide page is turned to print on upright paper.
fn ps_page(page: &Page, paper: (f64, f64), dpi: u32, mono: bool, about: &str, caption: Option<&str>) -> Vec<u8> {
    let (w, h) = (page.0.width, page.0.height);
    let (content, page_w, page_h) = page_content(page, paper, dpi, mono, caption);
    let line = |t: &str| t.chars().map(|c| if c.is_ascii() && !c.is_control() { c } else { ' ' }).take(200).collect::<String>();
    let toners: String = (0..16u8).flat_map(|v| (0..4).map(move |t| if v >> t & 1 == 1 { "ff" } else { "00" })).collect();
    let (space, bits, paint) = match mono {
        true => (String::new(), 1, "imagemask"),
        false => (format!("[/Indexed /DeviceCMYK 15 <{toners}>] setcolorspace "), 4, "image"),
    };
    let decode = if mono { 1 } else { 15 };
    let (paper_w, paper_h, turn) = if page_w > page_h {
        // (By whole pixels, to stay on the printer's grid.)
        let px = 72.0 / dpi as f64;
        (page_h, page_w, format!("90 rotate 0 -{:.4} translate\n", (page_h / px).floor() * px))
    } else {
        (page_w, page_h, String::new())
    };
    let head = format!(
        "%!PS-Adobe-3.0\n%%LanguageLevel: 3\n%%Title: {}\n%%Creator: astrolabel, symbology {SYMBOLOGY_VERSION}\n%%BoundingBox: 0 0 {} {}\n%%Pages: 1\n%%EndComments\n\
         {PS_PROLOG}/Do {{pop {space}/A currentfile /ASCII85Decode filter def
<</ImageType 1 /Width {w} /Height {h} /ImageMatrix [{w} 0 0 -{h} 0 {h}] /BitsPerComponent {bits} /Decode [0 {decode}]
/Interpolate false /DataSource A /FlateDecode filter>> {paint} A flushfile}} def
%%Page: 1 1
mark {{<</HWResolution [{dpi} {dpi}]>> setpagedevice}} stopped cleartomark
mark {{<</Policies <</PageSize 5>>>> setpagedevice}} stopped cleartomark
<</PageSize [{paper_w:.2} {paper_h:.2}] /ImagingBBox null>> setpagedevice\n{turn}",
        line(about),
        paper_w.ceil(),
        paper_h.ceil()
    );
    let (before, after) = content.split_once("/Im0 Do ").expect("the page draws its image");
    let mut out = format!("{head}{before}/Im0 Do\n").into_bytes();
    out.extend(ascii85(&zlib(&page.0.data)));
    out.extend(format!("\n{after}showpage\n%%EOF\n").as_bytes());
    out
}

/// `data` for PostScript's ASCII85Decode, its end mark included.
fn ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 4 * 5 + data.len() / 60 + 10);
    for (k, c) in data.chunks(4).enumerate() {
        // (No line may start with %, which a spooler could take for a comment.)
        if k % 16 == 0 && k > 0 {
            out.extend(b"\n ");
        }
        let mut word = [0; 4];
        word[..c.len()].copy_from_slice(c);
        let v = u32::from_be_bytes(word);
        if v == 0 && c.len() == 4 {
            out.push(b'z');
        } else {
            let digits = [85u32.pow(4), 85u32.pow(3), 85 * 85, 85, 1].map(|p| (v / p % 85) as u8 + b'!');
            out.extend(&digits[..c.len() + 1]);
        }
    }
    out.extend(b"~>");
    out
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

    /// Jigsaw pieces together take every px of the picture, each once, and keep
    /// apart on the sheet, wherever they are turned.
    #[test]
    fn jigsaw_pieces() {
        let (w, h) = (600usize, 400usize);
        let (sn, cs) = 22.5f64.to_radians().sin_cos();
        let place = |x: f64, y: f64| (200.0 + 10.0 * (cs * x - sn * y), 20.0 + 10.0 * (sn * x + cs * y));
        let mut rng = Rng::new(3);
        let pieces = jigsaw(&mut rng, (3, 2), (10.0, 10.0), place);
        let mut taken = vec![0u8; w * h];
        for p in &pieces {
            for &(y, x0, x1) in &p.runs {
                for x in x0..x1 {
                    taken[(p.center.1 + y) as usize * w + (p.center.0 + x) as usize] += 1;
                }
            }
        }
        for (k, &n) in taken.iter().enumerate() {
            let (x, y) = ((k % w) as f64 + 0.5 - 200.0, (k / w) as f64 + 0.5 - 20.0);
            let (u, v) = ((cs * x + sn * y) / 10.0, (-sn * x + cs * y) / 10.0);
            assert_eq!(n, ((0.0..30.0).contains(&u) && (0.0..20.0).contains(&v)) as u8, "at ({u}, {v})");
        }
        let sheet = (700, 700);
        let spots = (0..50).find_map(|_| scatter(&mut rng, &pieces, sheet, 5, 2)).unwrap();
        let mut laid = vec![0u8; 700 * 700];
        for (p, &spot) in pieces.iter().zip(&spots) {
            p.paste(&vec![1; w * h], w, &mut laid, 700, 1, spot);
        }
        let px = |v: &[u8]| v.iter().filter(|&&v| v == 1).count();
        assert_eq!(px(&laid), px(&taken));
    }

    /// The web page's .ps, drawn in strips, has the toners of one drawn whole.
    #[test]
    fn web_strips_join() {
        let (w, h) = (41, 24);
        let mut rng = Rng::new(5);
        let blocks: Vec<u8> = (0..4 * w * h).map(|_| !rng.next_u64().is_multiple_of(4) as u8).collect();
        let planes: [Vec<u8>; 4] = std::array::from_fn(|t| (0..w * h).map(|k| blocks[t * w * h + k / w / 6 * w + k % w / 6]).collect());
        let rows = (0..h).step_by(8).flat_map(|y| web_rows(std::array::from_fn(|t| planes[t][y * w..(y + 8) * w].to_vec()), w, false, true, 4).0).collect();
        let whole = pack_toners(&Separations { width: w, height: h, planes }, false);
        assert!(
            web_sheet(rows, (w, h), (100.0, 100.0), 600, false, true, "")
                == ps_page(&(&whole, &[], &[]), (100.0 / 25.4 * 72.0, 100.0 / 25.4 * 72.0), 600, false, "", None)
        );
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

    #[test]
    fn ascii85_as_postscript_reads_it() {
        assert_eq!(ascii85(b"Man sure."), b"9jqo^F*2M7/c~>");
        assert_eq!(ascii85(&[0; 5]), b"z!!~>");
    }

    /// Cells under a pixel are refused, not drawn larger than asked.
    #[test]
    fn tiny_cells_are_refused() {
        let cell = |k: &str, v: &str| chart_cell(&HashMap::from([(k.to_string(), v.to_string())]), 600);
        assert!(cell("cell-px", "0.4").is_err() && cell("cell-mm", "0.01").is_err());
        assert_eq!((cell("cell-px", "3").unwrap(), cell("cell-px", "5.5").unwrap()), (3.0, 6.0));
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
            "encode --screen --out a.ps",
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
