//! `astrolabe` — command-line encoder / decoder / benchmark for
//! self-locating halftone charts.

#![forbid(unsafe_code)]

use astrolabe_core::chart::{decode_chart, SYMBOLOGY_VERSION};
use astrolabe_core::codes::{CodeSet, Rng};
use astrolabe_core::decode::{DecodeError, DecodeParams, Image};
use astrolabe_core::encode::{rgb_to_cmyk, CHANNELS};
use std::collections::HashMap;
use std::process::ExitCode;

const USAGE: &str = "\
astrolabe — self-locating halftone charts

USAGE
  astrolabe encode [<picture>] <out-prefix> [options]
      --width-mm <mm>       printed width (default: the whole US Letter sheet,
                            the picture cropped to fill it; with a credit,
                            207 x 262 mm with the caption under it)
      --height-mm <mm>      printed height
      --anchor <0-1>        where the crop keeps the picture: 0 = top (left),
                            1 = bottom (right), default 0.5
      --gray <f>            without a picture: black coverage (default 0.45)
      --dpi <n>             device resolution (default 600)
      --cell-mm <mm>        cell size on paper (default 0.677: 16 px at 600 dpi)
      --origin <x>,<y>      address of the top-left cell (default 0,0;
                            addresses repeat every 2048 cells)
      --turn <deg>          how far the chart is turned on the paper (default
                            22.5; Chart View turns it back)
      --mono                black toner only (always without a picture)
      --deep-black          with --mono, the darkest tone solid, cyan and
                            magenta filling between the black hatch strokes
      --linear              skip the printer's measured tone curves
      --tiff                also write <out-prefix>.tif, CMYK for a press
      --credit <text>       picture credit (default: <picture stem>.credit.txt)
    writes <out-prefix>.pdf, <out-prefix>-preview.png and <out-prefix>.txt.
    The credit goes in metadata and a caption under the picture, never on it.

  astrolabe decode <photo> [--min-confidence <z>] [--cells <out.html>]
      --cells <out.html>    also find every cell in the photo and plot how far
                            each sits from a perfect lattice fitted to them all
                            (zoomable; open in a browser). Use a flat gray chart.
  astrolabe region <photo> <overlay.png> [--crop <px>] [--threshold <f>] [--grid]

  astrolabe screen <picture> <out.png> [--cell <px>] [--origin <x>,<y>]
                  [--canvas <w>x<h>] [--fit contain|cover] [--anchor <0-1>]
                  [--strength <a>] [--width <f>] [--black <f>] [--turn <deg>]
      a chart for a screen: the picture in continuous tone, soft hatching
      darkening it (12 px cells, --strength 0.5, --width 0.5, pure black
      lifted to --black 0.06). --canvas centers it on a black screen.

  astrolabe puzzle <picture> <out.png> [--canvas <w>x<h>] [--pieces <c>x<r>]
                  [--chart-cells <n>] [--table black|white|wood|RRGGBB] [--seed <n>]
  astrolabe puzzle <picture> <out-prefix> --print [--mono] [--deep-black] [--linear]
      a chart cut into jigsaw pieces and scattered: on a screen (120 cells
      square), or printed (158 cells), each piece at the chart's turn plus
      quarter turns. Both take --origin, --anchor, --turn and --credit.
  screen and puzzle print how to show the result with screen/view.html.

  astrolabe printer-check <out-prefix> [--origin <x>,<y>] [--turn <deg>]
      a 3-page test sheet: visual patches, the same with codes to decode,
      and tone calibration (measure with tools/calib_measure.py)
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        eprint!("{USAGE}");
        eprintln!("\nSymbology {SYMBOLOGY_VERSION} (not final: charts may need reprinting for a later version)");
        return ExitCode::FAILURE;
    };
    let (pos, opts) = parse(&args[1..]);
    let res = match cmd.as_str() {
        "encode" => cmd_encode(&pos, &opts),
        "decode" => cmd_decode(&pos, &opts),
        "region" => cmd_region(&pos, &opts),
        "puzzle" => cmd_puzzle(&pos, &opts),
        "screen" => cmd_screen(&pos, &opts),
        "printer-check" => cmd_printer_check(&pos, &opts),
        _ => Err(USAGE.to_string()),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

type Opts = HashMap<String, String>;

fn parse(args: &[String]) -> (Vec<String>, Opts) {
    let (mut pos, mut opts) = (Vec::new(), HashMap::new());
    let mut i = 0;
    while i < args.len() {
        if let Some(name) = args[i].strip_prefix("--") {
            // Switches take no value.
            let takes_value = !matches!(name, "mono" | "linear" | "grid" | "tiff" | "print" | "deep-black");
            if takes_value && i + 1 < args.len() {
                opts.insert(name.to_string(), args[i + 1].clone());
                i += 2;
            } else {
                opts.insert(name.to_string(), String::new());
                i += 1;
            }
        } else {
            pos.push(args[i].clone());
            i += 1;
        }
    }
    (pos, opts)
}

fn opt<T: std::str::FromStr>(o: &Opts, k: &str, default: T) -> Result<T, String> {
    match o.get(k) {
        None => Ok(default),
        Some(v) => v.parse().map_err(|_| format!("bad value for --{k}: {v}")),
    }
}

/// Credit line for a chart made from `input`: --credit, or else the first
/// line of `<input stem>.credit.txt` beside the picture. The credit travels
/// with the chart as metadata and captions, never drawn into the picture.
fn credit_for(input: &str, o: &Opts) -> Result<Option<String>, String> {
    if let Some(c) = o.get("credit") {
        return Ok(Some(c.clone()));
    }
    let side = std::path::Path::new(input).with_extension("credit.txt");
    match std::fs::read_to_string(&side) {
        Ok(t) => Ok(t.lines().map(str::trim).find(|l| !l.is_empty()).map(String::from)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", side.display())),
    }
}

/// PNG with the credit, if any, in its standard text fields (Copyright and
/// Source), where viewers and image tools show it.
fn save_png(img: &image::RgbImage, out: &str, credit: Option<&str>) -> Result<(), String> {
    let f = std::fs::File::create(out).map_err(|e| format!("{out}: {e}"))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), img.width(), img.height());
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.add_itxt_chunk("Software".into(), format!("astrolabe, symbology {SYMBOLOGY_VERSION}")).map_err(|e| e.to_string())?;
    if let Some(c) = credit {
        enc.add_itxt_chunk("Copyright".into(), c.into()).map_err(|e| e.to_string())?;
    }
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(img.as_raw()).map_err(|e| e.to_string())?;
    w.finish().map_err(|e| e.to_string())
}

/// Tell the user how to show a screen chart (view.html captions it with
/// the credit stored in the PNG).
fn print_view_hint(out: &str) {
    let name = std::path::Path::new(out).file_name().map_or(out.into(), |n| n.to_string_lossy());
    println!("show 1:1 with screen/view.html?img={name} (served over http)");
}

/// A chart for a screen (see `screen_chart`), fitted to --canvas if given,
/// else the picture trimmed to whole cells.
fn cmd_screen(pos: &[String], o: &Opts) -> Result<(), String> {
    let [input, out] = pos else { return Err(USAGE.into()) };
    let codes = CodeSet::chart();
    let cell: usize = opt(o, "cell", 12)?;
    let origin = parse_origin(o)?;
    let canvas = match o.get("canvas") {
        None => None,
        Some(sz) => {
            let (a, b) = sz.split_once('x').ok_or("--canvas wants WxH")?;
            let wh: (u32, u32) = (a.parse().map_err(|_| "bad canvas")?, b.parse().map_err(|_| "bad canvas")?);
            Some(wh)
        }
    };
    let src = image::open(input).map_err(|e| format!("{input}: {e}"))?.to_rgb8();
    // With a canvas, fit the picture to the largest whole-cell size that fits
    // (Lanczos), sharpening gently when enlarging so detail survives on screen.
    let src = match canvas {
        None => src,
        Some((cw, ch)) => match o.get("fit").map(String::as_str) {
            None | Some("contain") => fit_picture(&src, cw, ch, cell),
            Some("cover") => {
                // Fill the whole canvas: scale to cover it, then crop at --anchor.
                let anchor: f64 = opt(o, "anchor", 0.5)?;
                let s = (cw as f64 / src.width() as f64).max(ch as f64 / src.height() as f64);
                let (bw, bh) = ((src.width() as f64 * s).ceil() as u32, (src.height() as f64 * s).ceil() as u32);
                let big = fit_picture(&src, bw.div_ceil(cell as u32) * cell as u32, bh.div_ceil(cell as u32) * cell as u32, cell);
                let (tw, th) = (cw / cell as u32 * cell as u32, ch / cell as u32 * cell as u32);
                let x0 = ((big.width() - tw) as f64 * anchor.clamp(0.0, 1.0)).round() as u32;
                let y0 = ((big.height() - th) as f64 * anchor.clamp(0.0, 1.0)).round() as u32;
                image::imageops::crop_imm(&big, x0, y0, tw, th).to_image()
            }
            Some(f) => return Err(format!("--fit wants contain or cover, not {f}")),
        },
    };
    let (cols, rows) = (src.width() as usize / cell, src.height() as usize / cell);
    let (w, h) = (cols * cell, rows * cell);
    let mut img = image::RgbImage::new(w as u32, h as u32);
    screen_chart(&src, &mut img, cell, origin, &codes, o)?;
    let img = match canvas {
        None => img,
        Some((cw, ch)) => {
            let mut canvas = image::RgbImage::new(cw, ch);
            let (ox, oy) = ((cw.saturating_sub(w as u32)) / 2, (ch.saturating_sub(h as u32)) / 2);
            image::imageops::overlay(&mut canvas, &img, ox as i64, oy as i64);
            canvas
        }
    };
    let credit = credit_for(input, o)?;
    save_png(&img, out, credit.as_deref())?;
    println!("wrote {out}: {cols} x {rows} cells of {cell} px, origin {} {}", origin.0, origin.1);
    print_view_hint(out);
    Ok(())
}

/// `--origin x,y` (default 0,0).
fn parse_origin(o: &Opts) -> Result<(i64, i64), String> {
    match o.get("origin") {
        None => Ok((0, 0)),
        Some(s) => {
            let (a, b) = s.split_once(',').ok_or("--origin wants x,y")?;
            Ok((a.trim().parse().map_err(|_| "bad origin")?, b.trim().parse().map_err(|_| "bad origin")?))
        }
    }
}

/// Screen chart: the picture in continuous tone, each cell's
/// hatch lines darkening it softly (--strength, default 0.5; --width, the hatch line's
/// share of the period, default 0.5), drawn as charts draw them, turned
/// --turn (default as printed, so the app shows the picture upright), and
/// anti-aliased from 4 x 4 samples per screen pixel. A screen shows any
/// tone exactly, so nothing is screened and the hatch lines need no fixed pixel
/// widths. Darkening is proportional to the pixel's value, keeping the
/// picture's color; --black (default 0.06) lifts pure black so the deepest
/// shadows still carry hatch lines.
fn screen_chart(src: &image::RgbImage, img: &mut image::RgbImage, cell: usize, origin: (i64, i64), codes: &CodeSet, o: &Opts) -> Result<(), String> {
    use astrolabe_core::chart::{hatch_at, tilted_map, CELL, PERIOD, TILT_DEG};
    let strength: f64 = opt(o, "strength", 0.5)?;
    let width: f32 = opt(o, "width", 0.5)?;
    let black: f64 = opt(o, "black", 0.06)?;
    let turn: f64 = opt(o, "turn", TILT_DEG)?;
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
                    let bit = *cache.entry(c).or_insert_with(|| codes.cell_bits(c.0, c.1).0);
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
    let w = ((src.width() as f64 * s) as u32 / c).max(1) * c;
    let h = ((src.height() as f64 * s) as u32 / c).max(1) * c;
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

/// A chart (see astrolabe_core::chart) filling the sheet: the picture's
/// colors as toner hatch lines, black only with --mono; without a picture, a flat
/// gray chart in black toner (--gray).
fn cmd_encode(pos: &[String], o: &Opts) -> Result<(), String> {
    use astrolabe_core::chart::{coverage_for, CELL};
    let (input, prefix) = match pos {
        [input, prefix] => (Some(input.as_str()), prefix),
        [prefix] => (None, prefix),
        _ => return Err(USAGE.into()),
    };
    let codes = CodeSet::chart();
    let deep = o.contains_key("deep-black");
    let linear = o.contains_key("linear");
    let dpi: u32 = opt(o, "dpi", 600)?;
    let origin = match o.get("origin") {
        None => (0i64, 0i64),
        Some(s) => {
            let (a, b) = s.split_once(',').ok_or("--origin wants x,y")?;
            (a.trim().parse().map_err(|_| "bad origin")?, b.trim().parse().map_err(|_| "bad origin")?)
        }
    };
    let credit = match input {
        Some(i) => credit_for(i, o)?,
        None => o.get("credit").cloned(),
    };
    let fill = if credit.is_some() { FILL_MM } else { FILL_GRAY_MM };
    // Cells keep their size on paper at any --dpi: CELL px at 600 dpi
    // (0.68 mm), or --cell-mm. `scale`: chart px per device px.
    let cell_mm: f64 = opt(o, "cell-mm", CELL as f64 / 600.0 * 25.4)?;
    let scale = CELL as f64 / (cell_mm / 25.4 * dpi as f64);
    let cell_dev = CELL as f64 / scale;
    let mm_px = |mm: f64| ((mm / 25.4 * dpi as f64 / cell_dev).floor() * cell_dev).round() as usize;
    let (w, h) = match o.get("width-mm") {
        Some(_) => {
            let w = mm_px(opt(o, "width-mm", 0.0)?);
            (w, mm_px(opt(o, "height-mm", fill.1)?))
        }
        None => (mm_px(fill.0), mm_px(fill.1)),
    };
    if w == 0 || h == 0 {
        return Err("output would be empty".into());
    }
    // Toner coverage per device pixel: black only with --mono (or without a
    // picture), else the picture's colors as CMYK hatch lines, yellow lifting the
    // highlights to the floor.
    let mono = o.contains_key("mono") || input.is_none();
    let turn: f64 = opt(o, "turn", astrolabe_core::chart::TILT_DEG)?;
    let fill_planes = |cov: &dyn Fn(usize, usize) -> [f32; 4]| astrolabe_core::chart::encode_chart_cmyk_scaled(w, h, origin, turn, scale, &codes, cov);
    let planes = match input {
        Some(input) => {
            let src = image::open(input).map_err(|e| format!("{input}: {e}"))?.to_rgb8();
            let src = crop_to(&src, w as f64 / h as f64, opt(o, "anchor", 0.5)?);
            let big = image::imageops::resize(&src, w as u32, h as u32, image::imageops::FilterType::Triangle);
            let raw = big.as_raw();
            let px = |x: usize, y: usize| {
                let k = (y * w + x) * 3;
                [raw[k], raw[k + 1], raw[k + 2]].map(|v| v as f32 / 255.0)
            };
            let luma = |x: usize, y: usize| {
                let [r, g, b] = px(x, y);
                0.299 * r + 0.587 * g + 0.114 * b
            };
            // With --deep-black, the picture's darkest tone (its 99.5th
            // percentile) becomes solid, so its darks reach past the ceiling.
            let gain = if deep { deep_gain((0..w * h).step_by(7).map(|n| 1.0 - luma(n % w, n / w)).collect()) } else { 1.0 };
            if mono {
                fill_planes(&|x, y| deep_coverage((1.0 - luma(x, y)) * gain, deep, linear))
            } else {
                fill_planes(&|x, y| {
                    let [r, g, b] = px(x, y);
                    hatch_color(r, g, b, linear)
                })
            }
        }
        None => {
            let g = coverage_for(opt(o, "gray", GRAY_DEFAULT)?);
            fill_planes(&|_, _| [0.0, 0.0, 0.0, g])
        }
    };
    // Turned, the sheet covers more chart than its size: warn if it runs
    // past the end of the code's period, where positions wrap to its start.
    let (ex, ey) = astrolabe_core::chart::tilted_extent((w as f64 * scale).round() as usize, (h as f64 * scale).round() as usize, turn);
    let (px, py) = (codes.period_x() as f64, codes.period_y() as f64);
    let (endx, endy) = (origin.0 as f64 + ex, origin.1 as f64 + ey);
    if origin.0 < 0 || origin.1 < 0 || endx > px || endy > py {
        eprintln!(
            "warning: the turned chart covers cells {}..{:.0} x {}..{:.0}, past the code's period ({px} x {py}): positions there wrap to the period's start",
            origin.0, endx, origin.1, endy
        );
    }
    let sep = astrolabe_core::encode::Separations { width: w, height: h, planes };
    let pdf_path = format!("{prefix}.pdf");
    std::fs::write(&pdf_path, pdf_page(&sep, dpi, mono && !deep, credit.as_deref(), &[])).map_err(|e| e.to_string())?;
    if o.contains_key("tiff") {
        write_cmyk_tiff(&sep, dpi, credit.as_deref(), &format!("{prefix}.tif"))?;
    }
    let prev_path = format!("{prefix}-preview.png");
    save_png(&preview(&sep), &prev_path, credit.as_deref())?;
    let names = ["cyan", "magenta", "yellow", "black"];
    let cov = (0..4)
        .map(|c| format!("{} {:.1}%", names[c], 100.0 * sep.planes[c].iter().map(|&v| v as f64).sum::<f64>() / (w * h) as f64))
        .collect::<Vec<_>>()
        .join(", ");
    let meta = format!(
        "symbology {SYMBOLOGY_VERSION}\nturned {} deg\ncells {} x {} (turned: chart cells {} to {:.0} x {} to {:.0})\norigin {} {}\ncell_px {CELL}\ndpi {dpi}\nsize_mm {:.2} x {:.2}\ncoverage {cov}\n",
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
    std::fs::write(format!("{prefix}.txt"), &meta).map_err(|e| e.to_string())?;
    print!("wrote {pdf_path}, {prev_path}\n{meta}");
    Ok(())
}

/// A printed sheet's preview at 1/4 scale: each toner's coverage over 4 × 4
/// px, the toners overlapping as filters.
fn preview(sep: &astrolabe_core::encode::Separations) -> image::RgbImage {
    let (w, pw, ph) = (sep.width, sep.width / 4, sep.height / 4);
    let mut prev = image::RgbImage::new(pw as u32, ph as u32);
    for (n, px) in prev.pixels_mut().enumerate() {
        let (x, y) = (n % pw * 4, n / pw * 4);
        let cov: [f32; 4] = std::array::from_fn(|c| (0..16).map(|q| sep.planes[c][(y + q / 4) * w + x + q % 4] as f32).sum::<f32>() / 16.0);
        let rgb: [u8; 3] = std::array::from_fn(|ch| {
            let r: f32 = (0..4).map(|c| 1.0 - astrolabe_core::sim::ABSORB[c][ch] * cov[c]).product();
            (r * 255.0).round() as u8
        });
        *px = image::Rgb(rgb);
    }
    prev
}

/// Hatch coverages (C, M, Y, K) for a color in color charts: its toner
/// tones, through the printer's measured curves (unless `linear`), then
/// [`astrolabe_core::chart::color_coverage`].
fn hatch_color(r: f32, g: f32, b: f32, linear: bool) -> [f32; 4] {
    use astrolabe_core::chart::{color_coverage, printer_coverages, HATCH_GCR};
    let t = rgb_to_cmyk(r, g, b, HATCH_GCR);
    let t = if linear { t } else { printer_coverages(t) };
    color_coverage(t, astrolabe_core::encode::YELLOW)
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
fn cmd_printer_check(pos: &[String], o: &Opts) -> Result<(), String> {
    use astrolabe_core::chart::{hatch_at, CELL, PERIOD, TILT_DEG};
    let prefix = pos.first().ok_or("printer-check wants an output prefix")?;
    let dpi = 600;
    let mm = |v: f64| (v * dpi as f64 / 25.4).round() as usize;
    let (w, h) = (mm(215.9), mm(279.4));
    let p = mm(11.0) / 2 * 2;
    let (step, row) = (mm(14.0), mm(14.0));
    let codes = CodeSet::chart();
    let origin = match o.get("origin") {
        None => (512i64, 0i64),
        Some(s) => {
            let (a, b) = s.split_once(',').ok_or("--origin wants x,y")?;
            (a.trim().parse().map_err(|_| "bad origin")?, b.trim().parse().map_err(|_| "bad origin")?)
        }
    };
    let (gx0, gy0) = ((origin.0 * CELL as i64) as f64, (origin.1 * CELL as i64) as f64);
    let linear = o.contains_key("linear");
    let chart_turn: f64 = opt(o, "turn", TILT_DEG)?;
    // Same pair of directions: turns a quarter turn apart.
    let same_pair = |a: f64, b: f64| {
        let d = (a - b).rem_euclid(90.0);
        d < 1e-6 || d > 90.0 - 1e-6
    };
    // Page 1: each patch's halves forced to the two directions; page 2: the
    // same patches with the code's own directions, to decode.
    let mut pages = Vec::new();
    for coded in [false, true] {
        let mut planes: [Vec<u8>; 4] = std::array::from_fn(|_| vec![0u8; w * h]);
        let mut labels: Vec<Label> = Vec::new();
        let mut cache = std::collections::HashMap::new();
        // A patch's hatch lines turned by `turn` deg: left half at 45 - turn, right
        // half at 135 - turn (as seen); charts are turned by --turn.
        let mut patch = |x0: usize, y0: usize, cov: [f32; 4], turn: f64| {
            // The chart's mapping, as for a chart filling the sheet.
            let map = astrolabe_core::chart::tilted_map(w, h, turn);
            let square = same_pair(turn, 45.0);
            for y in y0..y0 + p {
                for x in x0..x0 + p {
                    let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                    let (mx, my) = map(px, py);
                    let (cx, cy) = (gx0 + mx, gy0 + my);
                    let bit = if coded {
                        let cell = ((cx / CELL as f64).floor() as i64, (cy / CELL as f64).floor() as i64);
                        *cache.entry(cell).or_insert_with(|| codes.cell_bits(cell.0, cell.1).0)
                    } else {
                        (x < x0 + p / 2) as u8
                    };
                    for (plane, &c) in planes.iter_mut().zip(&cov) {
                        // Hatch lines square to the pixels (0 / 90) at the chart's
                        // 5.66 px spacing: one thinner than a pixel can miss
                        // every pixel center and vanish, so each keeps at
                        // least the pixel nearest its center (√2 in u).
                        let wu = c * PERIOD as f32;
                        let wu = if square && c > 0.0 { wu.max(std::f32::consts::SQRT_2) } else { wu };
                        if hatch_at(cx, cy, bit, wu) {
                            plane[y * w + x] = 1;
                        }
                    }
                }
            }
        };
        let row_label = |labels: &mut Vec<Label>, x: usize, y: usize, t: String| labels.push((x, y + p / 2 + 20, 7.0, t));
        if coded {
            labels.push((mm(12.0), mm(30.0), 16.0, format!("Astrolabe Printer Check   {}", today())));
            labels.push((mm(12.0), mm(37.0), 7.0, "Every patch should decode in the app.".into()));
        } else {
            labels.push((mm(12.0), mm(30.0), 16.0, format!("Astrolabe Printer Check   {}", today())));
            labels.push((
                mm(12.0),
                mm(37.0),
                7.0,
                "Visual test, each patch should look even with no banding. For best results, run printer's color registration.".into(),
            ));
        }

        // Left block: toners with black.
        let (lx, x0) = (mm(12.0), mm(36.0));
        let colors = [0.30f32, 0.50, 0.70, 0.90, 1.0];
        let blacks = [0.0f32, 0.15, 0.25, 0.40];
        let mut y = mm(50.0);
        for (i, c) in colors.iter().enumerate() {
            labels.push((x0 + i * step, y - mm(1.5), 7.0, format!("color {c:.2}")));
        }
        for (t, toner) in ["cyan", "magenta", "yellow"].iter().enumerate() {
            for &k in &blacks {
                row_label(&mut labels, lx, y, if k == 0.0 { format!("{toner} alone") } else { format!("{toner} K{k:.2}") });
                for (i, &c) in colors.iter().enumerate() {
                    let mut cov = [0.0; 4];
                    cov[t] = c;
                    cov[3] = k;
                    patch(x0 + i * step, y, cov, chart_turn);
                }
                y += row;
            }
            y += mm(3.0);
        }

        // Right, top: black alone at every pair of hatch line directions 22.5 deg
        // apart (charts: 22.5 / 112.5), to compare printers.
        let (rx, x1) = (mm(112.0), mm(130.0));
        let ks = [0.15f32, 0.25, 0.40, 0.60, 0.75];
        let mut y = mm(50.0);
        for (i, k) in ks.iter().enumerate() {
            labels.push((x1 + i * step, y - mm(1.5), 7.0, format!("{k:.2}")));
        }
        let mut turns = vec![45.0, 22.5, 0.0, -22.5];
        if !turns.iter().any(|&t| same_pair(t, chart_turn)) {
            turns.push(chart_turn);
        }
        for turn in turns {
            let a = |v: f64| {
                let v = (v.rem_euclid(180.0) * 100.0).round() / 100.0;
                format!("{v}").replace(".0", "")
            };
            // Bold: the directions charts print at.
            let t = format!("{}° / {}°", a(45.0 - turn), a(135.0 - turn));
            row_label(&mut labels, rx, y, if same_pair(turn, chart_turn) { format!("*{t}") } else { t });
            for (i, &k) in ks.iter().enumerate() {
                patch(x1 + i * step, y, [0.0, 0.0, 0.0, k], turn);
            }
            y += row;
        }

        // Right, below: dark colors as charts print them.
        let hues: [(&str, [f32; 3]); 8] = [
            ("red", [1.0, 0.0, 0.0]),
            ("orange", [1.0, 0.5, 0.0]),
            ("yellow", [1.0, 1.0, 0.0]),
            ("green", [0.0, 1.0, 0.0]),
            ("teal", [0.0, 1.0, 1.0]),
            ("blue", [0.0, 0.0, 1.0]),
            ("purple", [0.6, 0.0, 1.0]),
            ("gray", [1.0, 1.0, 1.0]),
        ];
        let levels = [0.8f32, 0.6, 0.4, 0.2];
        y += mm(6.0);
        for (i, l) in levels.iter().enumerate() {
            labels.push((x1 + i * step, y - mm(1.5), 7.0, format!("{l:.1}")));
        }
        for (hue, rgb) in hues {
            row_label(&mut labels, rx, y, hue.into());
            for (i, &l) in levels.iter().enumerate() {
                let [r, g, b] = rgb.map(|v| v * l);
                patch(x1 + i * step, y, hatch_color(r, g, b, linear), chart_turn);
            }
            y += row;
        }
        pages.push((astrolabe_core::encode::Separations { width: w, height: h, planes }, Vec::<Rect>::new(), labels));
    }
    // Page 3: tone calibration. Per toner a plain ramp the printer screens
    // itself (0-100 %) and chart hatch lines at 10-80 % coverage below it, then
    // magenta hatch lines inside 75 % yellow hatch lines (as in oranges); a photo of it,
    // measured with tools/calib_measure.py, gives the coverage that looks
    // like each plain tone (chart::HATCH_COVERAGE / HATCH_LOOKS).
    let (cal, layout) = {
        let mut planes: [Vec<u8>; 4] = std::array::from_fn(|_| vec![0u8; w * h]);
        let mut rects: Vec<Rect> = Vec::new();
        let mut labels: Vec<Label> = Vec::new();
        let mut patches: Vec<String> = Vec::new();
        let (pw, pitch, rpitch) = (mm(13.0), mm(15.0), mm(18.0));
        let x0 = (w - (10 * pitch + pw)) / 2;
        let top = mm(52.0);
        labels.push((mm(12.0), mm(30.0), 16.0, format!("Astrolabe Printer Check   {}", today())));
        labels.push((mm(12.0), mm(37.0), 7.0, "Tone calibration: photograph flat and evenly lit, then measure with tools/calib_measure.py.".into()));
        for i in 0..=10 {
            labels.push((x0 + i * pitch, top - mm(3.0), 7.0, format!("{}%", i * 10)));
        }
        let map = astrolabe_core::chart::tilted_map(w, h, chart_turn);
        let mut cache = std::collections::HashMap::new();
        // Hatch lines of coverages `cov` in a patch, as the chart draws them;
        // returns each toner's share of the patch's pixels.
        let mut lines = |x0: usize, y0: usize, cov: [f32; 4]| -> [f64; 4] {
            let mut n = [0usize; 4];
            for y in y0..y0 + pw {
                for x in x0..x0 + pw {
                    let (mx, my) = map(x as f64 + 0.5, y as f64 + 0.5);
                    let (cx, cy) = (gx0 + mx, gy0 + my);
                    let cell = ((cx / CELL as f64).floor() as i64, (cy / CELL as f64).floor() as i64);
                    let bit = *cache.entry(cell).or_insert_with(|| codes.cell_bits(cell.0, cell.1).0);
                    for t in 0..4 {
                        if hatch_at(cx, cy, bit, cov[t] * PERIOD as f32) {
                            planes[t][y * w + x] = 1;
                            n[t] += 1;
                        }
                    }
                }
            }
            n.map(|v| v as f64 / (pw * pw) as f64)
        };
        let toners = [("c", "cyan"), ("m", "magenta"), ("y", "yellow"), ("k", "black")];
        let mut y = top;
        for (t, (code, name)) in toners.iter().enumerate() {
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
                patches.push(format!("{{\"toner\": \"{code}\", \"kind\": \"plain\", \"pct\": {}, \"x\": {x}, \"y\": {y}, \"w\": {pw}, \"h\": {pw}}}", i * 10));
            }
            y += rpitch;
            labels.push((mm(5.0), y + pw / 2 + 20, 7.0, format!("{name} hatched")));
            for i in 1..=8 {
                let mut cov = [0.0f32; 4];
                cov[t] = i as f32 / 10.0;
                let x = x0 + i * pitch;
                let got = lines(x, y, cov)[t];
                patches.push(format!(
                    "{{\"toner\": \"{code}\", \"kind\": \"chart\", \"pct\": {}, \"coverage\": {got:.4}, \"x\": {x}, \"y\": {y}, \"w\": {pw}, \"h\": {pw}}}",
                    i * 10
                ));
            }
            y += rpitch;
        }
        labels.push((mm(5.0), y + pw / 2 + 20, 7.0, "magenta in yellow".into()));
        for i in 1..=7 {
            let x = x0 + i * pitch;
            let got = lines(x, y, [0.0, i as f32 / 10.0, 0.75, 0.0])[1];
            patches.push(format!(
                "{{\"toner\": \"m\", \"kind\": \"chart in yellow\", \"pct\": {}, \"coverage\": {got:.4}, \"x\": {x}, \"y\": {y}, \"w\": {pw}, \"h\": {pw}}}",
                i * 10
            ));
        }
        // Corner marks: solid black squares, their centers in the layout.
        let (fs, fy0, fy1) = (mm(5.0), top - mm(9.0), y + pw + mm(5.0));
        let (fx0, fx1) = (x0 - mm(2.0) - fs, x0 + 10 * pitch + pw + mm(2.0));
        let mut fids = Vec::new();
        for (fx, fy) in [(fx0, fy0), (fx1, fy0), (fx0, fy1), (fx1, fy1)] {
            for yy in fy..fy + fs {
                for xx in fx..fx + fs {
                    planes[3][yy * w + xx] = 1;
                }
            }
            fids.push(format!("[{}, {}]", fx as f64 + fs as f64 / 2.0, fy as f64 + fs as f64 / 2.0));
        }
        let layout = format!("{{\"printer-check\": {{\"fiducials\": [{}], \"patches\": [\n{}\n]}}}}\n", fids.join(", "), patches.join(",\n"));
        ((astrolabe_core::encode::Separations { width: w, height: h, planes }, rects, labels), layout)
    };
    pages.push(cal);
    let layout_path = format!("{prefix}-layout.json");
    std::fs::write(&layout_path, layout).map_err(|e| e.to_string())?;
    let pdf_path = format!("{prefix}.pdf");
    let refs: Vec<Page> = pages.iter().map(|(s, r, l)| (s, r.as_slice(), l.as_slice())).collect();
    std::fs::write(&pdf_path, pdf_pages(&refs, dpi, false, None)).map_err(|e| e.to_string())?;
    println!("wrote {pdf_path} and {layout_path} (for tools/calib_measure.py, sheet printer-check)");
    Ok(())
}

/// For --deep-black: the gain that makes a picture's darkest tone (the
/// 99.5th percentile of `dark`) solid.
fn deep_gain(mut dark: Vec<f32>) -> f32 {
    dark.sort_by(f32::total_cmp);
    1.0 / dark[dark.len() * 995 / 1000].max(0.05)
}

/// Hatch coverages (C, M, Y, K) for a black-only darkness: black hatch lines
/// through the printer's measured black curve (unless `linear`), and with
/// `deep`, darks past the ceiling also get cyan and magenta hatch lines that fill
/// the gaps (narrower ones would lie hidden under the black).
fn deep_coverage(dark: f32, deep: bool, linear: bool) -> [f32; 4] {
    use astrolabe_core::chart::{coverage_for, printer_coverage, CEILING};
    let dark = dark.clamp(0.0, 1.0);
    let fill = if deep && dark > CEILING { dark } else { 0.0 };
    let k = if linear { dark } else { printer_coverage(3, dark) };
    [fill, fill, 0.0, coverage_for(k)]
}

/// Black coverage of a chart made without a picture (--gray).
const GRAY_DEFAULT: f32 = 0.45;

/// The largest part of `src` with aspect `aspect` (width / height), placed
/// at `anchor` (0 = top or left, 1 = bottom or right) along the axis cut.
fn crop_to(src: &image::RgbImage, aspect: f64, anchor: f64) -> image::RgbImage {
    let (w, h) = (src.width() as f64, src.height() as f64);
    let a = anchor.clamp(0.0, 1.0);
    let (cw, ch) = if w / h > aspect { ((h * aspect).round(), h) } else { (w, (w / aspect).round()) };
    let (x0, y0) = (((w - cw) * a).round() as u32, ((h - ch) * a).round() as u32);
    image::imageops::crop_imm(src, x0, y0, cw as u32, ch as u32).to_image()
}

/// Default printed size (mm) of a picture: US Letter (215.9 × 279.4 mm) to
/// within 4.3 mm of each edge (what color lasers commonly reach), less room
/// at the bottom for the credit caption.
const FILL_MM: (f64, f64) = (207.0, 262.0);
/// Default printed size (mm) of a chart without a picture: the whole US
/// Letter sheet, edge to edge; the printer leaves off what it can't reach.
const FILL_GRAY_MM: (f64, f64) = (215.9, 279.4);

fn cmd_decode(pos: &[String], o: &Opts) -> Result<(), String> {
    let [input] = pos else { return Err(USAGE.into()) };
    let codes = CodeSet::chart();
    let src = image::open(input).map_err(|e| format!("{input}: {e}"))?.to_rgb8();
    let img = Image::darkness_from_rgb8(src.width() as usize, src.height() as usize, src.as_raw());
    let p = DecodeParams { min_confidence: opt(o, "min-confidence", DecodeParams::default().min_confidence)?, ..Default::default() };
    let t = std::time::Instant::now();
    let r = decode_chart(&img, &codes, &p);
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
            if let Some(out) = o.get("cells") {
                write_cell_plot(input, &src, &codes, out)?;
            }
            Ok(())
        }
        Err(DecodeError::LowConfidence(f)) => {
            Err(format!("rejected: confidence {:.2}, strength {:.1} (best guess x {:.1} y {:.1})", f.confidence, f.strength, f.x, f.y))
        }
        Err(e) => Err(format!("decode failed: {e:?}")),
    }
}

/// Finds every cell in `src` and writes `out`, a zoomable HTML plot of each
/// cell's deviation from the projective lattice that best fits them all.
fn write_cell_plot(name: &str, src: &image::RgbImage, codes: &CodeSet, out: &str) -> Result<(), String> {
    use astrolabe_core::region::{locate_cells, Pixels};
    let (w, h) = (src.width() as usize, src.height() as usize);
    let t = std::time::Instant::now();
    let (fix, cells) = locate_cells(w, h, Pixels::Rgb(src.as_raw()), codes).map_err(|e| format!("locate_cells: {e:?}"))?;
    let secs = t.elapsed().as_secs_f64();
    if cells.len() < 8 {
        return Err(format!("only {} cells found", cells.len()));
    }
    let lat = LatticeFit::new(&cells);
    let dev: Vec<(f64, f64)> = cells
        .iter()
        .map(|c| {
            let (px, py) = lat.at(c.i as f64, c.j as f64);
            (c.x - px, c.y - py)
        })
        .collect();
    let mut mags: Vec<f64> = dev.iter().map(|d| d.0.hypot(d.1)).collect();
    let rms = (mags.iter().map(|m| m * m).sum::<f64>() / mags.len() as f64).sqrt();
    mags.sort_by(f64::total_cmp);
    let p95 = mags[(mags.len() - 1) * 95 / 100];
    let mut data = String::with_capacity(cells.len() * 48);
    for (c, d) in cells.iter().zip(&dev) {
        data += &format!("{:.2},{:.2},{:.3},{:.3},{},{},", c.x, c.y, d.0, d.1, c.i, c.j);
    }
    data.pop();
    let json = format!(
        "{{\"name\":{:?},\"width\":{w},\"height\":{h},\"cell_px\":{:.3},\"fix_x\":{:.2},\"fix_y\":{:.2},\"rms\":{rms:.4},\"p95\":{p95:.4},\"full\":{:.4},\"cells\":[{data}]}}",
        std::path::Path::new(name).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        fix.cell_px,
        fix.x,
        fix.y,
        (2.0 * rms).max(0.01),
    );
    std::fs::write(out, include_str!("cells.html").replacen("/*DATA*/", &json, 1)).map_err(|e| format!("{out}: {e}"))?;
    println!("{} cells in {secs:.1} s; deviation from the best-fit lattice: RMS {rms:.3} px, 95% under {p95:.3} px\nwrote {out}", cells.len());
    Ok(())
}

/// The projective map from chart cells (i, j) to image pixels that best fits
/// located cells, by least squares (linearized and reweighted), in
/// normalized coordinates.
struct LatticeFit {
    /// a, b, c, d, e, f, g, h of x = (a i + b j + c) / (g i + h j + 1), y = (d i + e j + f) / (...).
    p: [f64; 8],
    /// Mean and scale of i, j and of x, y.
    nij: (f64, f64, f64),
    nxy: (f64, f64, f64),
}

impl LatticeFit {
    fn new(cells: &[astrolabe_core::region::LocatedCell]) -> Self {
        let n = cells.len() as f64;
        let norm = |v: &mut dyn Iterator<Item = (f64, f64)>| {
            let pts: Vec<(f64, f64)> = v.collect();
            let (mx, my) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
            let r = (pts.iter().map(|p| (p.0 - mx).powi(2) + (p.1 - my).powi(2)).sum::<f64>() / n).sqrt().max(1e-9);
            (mx, my, r)
        };
        let nij = norm(&mut cells.iter().map(|c| (c.i as f64, c.j as f64)));
        let nxy = norm(&mut cells.iter().map(|c| (c.x, c.y)));
        let mut fit = LatticeFit { p: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0], nij, nxy };
        // Each pass weights the linearized equations by 1 / denominator² of
        // the last fit, which turns them into geometric residuals.
        for _ in 0..4 {
            let mut a = [[0.0f64; 8]; 8];
            let mut b = [0.0f64; 8];
            for c in cells {
                let (u, v) = ((c.i as f64 - nij.0) / nij.2, (c.j as f64 - nij.1) / nij.2);
                let (x, y) = ((c.x - nxy.0) / nxy.2, (c.y - nxy.1) / nxy.2);
                let den = fit.p[6] * u + fit.p[7] * v + 1.0;
                let wgt = 1.0 / (den * den).max(1e-6);
                for (row, rhs) in [([u, v, 1.0, 0.0, 0.0, 0.0, -x * u, -x * v], x), ([0.0, 0.0, 0.0, u, v, 1.0, -y * u, -y * v], y)] {
                    for r in 0..8 {
                        b[r] += wgt * row[r] * rhs;
                        for k in 0..8 {
                            a[r][k] += wgt * row[r] * row[k];
                        }
                    }
                }
            }
            match solve8(a, b) {
                Some(p) => fit.p = p,
                None => break,
            }
        }
        fit
    }

    fn at(&self, i: f64, j: f64) -> (f64, f64) {
        let (u, v) = ((i - self.nij.0) / self.nij.2, (j - self.nij.1) / self.nij.2);
        let p = &self.p;
        let den = p[6] * u + p[7] * v + 1.0;
        let (x, y) = ((p[0] * u + p[1] * v + p[2]) / den, (p[3] * u + p[4] * v + p[5]) / den);
        (x * self.nxy.2 + self.nxy.0, y * self.nxy.2 + self.nxy.1)
    }
}

/// Solves an 8 × 8 linear system by Gaussian elimination with partial pivoting.
fn solve8(mut a: [[f64; 8]; 8], mut b: [f64; 8]) -> Option<[f64; 8]> {
    for col in 0..8 {
        let piv = (col..8).max_by(|&r, &s| a[r][col].abs().total_cmp(&a[s][col].abs()))?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..8 {
            let f = a[r][col] / a[col][col];
            for k in col..8 {
                a[r][k] -= f * a[col][k];
            }
            b[r] -= f * b[col];
        }
    }
    let mut x = [0.0; 8];
    for r in (0..8).rev() {
        x[r] = (b[r] - (r + 1..8).map(|k| a[r][k] * x[k]).sum::<f64>()) / a[r][r];
    }
    Some(x)
}

/// Decodes the center --crop px of a photo, as the app does, then checks the
/// fix cell by cell over the whole photo and writes an overlay: green blocks
/// are the region the fix describes, red blocks were measured and rejected.
fn cmd_region(pos: &[String], o: &Opts) -> Result<(), String> {
    use astrolabe_core::region::{verified_region, RegionParams};
    let [input, out] = pos else { return Err(USAGE.into()) };
    let codes = CodeSet::chart();
    let src = image::open(input).map_err(|e| format!("{input}: {e}"))?.to_rgb8();
    let (w, h) = (src.width(), src.height());
    let crop: u32 = opt::<u32>(o, "crop", 216)?.min(w).min(h);
    let (ox, oy) = ((w - crop) / 2, (h - crop) / 2);
    let sub = image::imageops::crop_imm(&src, ox, oy, crop, crop).to_image();
    let img = Image::darkness_from_rgb8(crop as usize, crop as usize, sub.as_raw());
    let r = decode_chart(&img, &codes, &DecodeParams::default());
    let f = match r {
        Ok(f) => f,
        Err(DecodeError::LowConfidence(f)) => return Err(format!("rejected: confidence {:.2}", f.confidence)),
        Err(e) => return Err(format!("decode failed: {e:?}")),
    };
    // Crop pixels → photo pixels.
    let m = f.h;
    let (dx, dy) = (ox as f64, oy as f64);
    let hf = [m[0] + dx * m[6], m[1] + dx * m[7], m[2] + dx * m[8], m[3] + dy * m[6], m[4] + dy * m[7], m[5] + dy * m[8], m[6], m[7], m[8]];
    let sample = |x: f64, y: f64| -> [f64; 3] {
        let (x0, y0) = (x.floor().max(0.0) as u32, y.floor().max(0.0) as u32);
        let (tx, ty) = (x - x0 as f64, y - y0 as f64);
        let g = |xx: u32, yy: u32| src.get_pixel(xx.min(w - 1), yy.min(h - 1)).0;
        let (a, b, c, d) = (g(x0, y0), g(x0 + 1, y0), g(x0, y0 + 1), g(x0 + 1, y0 + 1));
        std::array::from_fn(|k| (a[k] as f64 * (1.0 - tx) + b[k] as f64 * tx) * (1.0 - ty) + (c[k] as f64 * (1.0 - tx) + d[k] as f64 * tx) * ty)
    };

    // --drift s: test error, scaling the homography by 1 + s about the fix.
    let drift: f64 = opt(o, "drift", 0.0)?;
    let hf = {
        let k = 1.0 + drift;
        let a = [k, 0.0, f.x * (1.0 - k), 0.0, k, f.y * (1.0 - k), 0.0, 0.0, 1.0];
        let mut r = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                r[3 * i + j] = (0..3).map(|t| hf[3 * i + t] * a[3 * t + j]).sum();
            }
        }
        r
    };
    let p = RegionParams { threshold: opt(o, "threshold", RegionParams::default().threshold)?, ..Default::default() };
    let t = std::time::Instant::now();
    let reg = verified_region(w as usize, h as usize, sample, &hf, &codes, f.x, f.y, &p);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    // Overlay: tint each photo pixel by the block its chart cell falls in.
    let inv = astrolabe_core::region::invert(&hf).ok_or("singular homography")?;
    let mut ov = src.clone();
    for (px, py, pix) in ov.enumerate_pixels_mut() {
        let (x, y) = (px as f64, py as f64);
        let ww = inv[6] * x + inv[7] * y + inv[8];
        if ww <= 0.0 {
            continue;
        }
        let (ci, cj) = (((inv[0] * x + inv[1] * y + inv[2]) / ww).round() as i64, ((inv[3] * x + inv[4] * y + inv[5]) / ww).round() as i64);
        let (bx, by) = (ci.div_euclid(reg.block) - reg.bx0, cj.div_euclid(reg.block) - reg.by0);
        if bx < 0 || by < 0 || bx as usize >= reg.cols || by as usize >= reg.rows {
            continue;
        }
        let k = by as usize * reg.cols + bx as usize;
        let tint = if reg.contains(ci, cj) {
            Some([40u8, 220, 90])
        } else if reg.score[k].is_finite() {
            Some([230, 50, 40])
        } else {
            None
        };
        if let Some(c) = tint {
            for ch in 0..3 {
                pix.0[ch] = ((pix.0[ch] as u16 * 3 + c[ch] as u16 * 2) / 5) as u8;
            }
        }
    }
    ov.save(out).map_err(|e| e.to_string())?;
    // --grid: each block's state, one character per block (# in the region,
    // + passing but out, digit = score tenths, . unmeasured).
    if o.contains_key("grid") {
        for r in 0..reg.rows {
            let line: String = (0..reg.cols)
                .map(|c| {
                    let k = r * reg.cols + c;
                    let s = reg.score[k];
                    if reg.inside[k] {
                        '#'
                    } else if !s.is_finite() {
                        '.'
                    } else if s as f64 >= p.threshold {
                        '+'
                    } else {
                        char::from(b'0' + (s.max(0.0) * 10.0).min(9.0) as u8)
                    }
                })
                .collect();
            println!("{line}");
        }
    }
    let measured = reg.score.iter().filter(|s| s.is_finite()).count();
    let passing = reg.score.iter().filter(|s| s.is_finite() && **s as f64 >= p.threshold).count();
    let mut sc: Vec<f32> = reg.score.iter().copied().filter(|s| s.is_finite()).collect();
    sc.sort_by(|a, b| a.total_cmp(b));
    let q = |f: f64| sc.get(((sc.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(f32::NAN);
    println!("fix x {:.1} y {:.1} conf {:.1} cell {:.2} px", f.x, f.y, f.confidence, f.cell_px);
    println!("blocks measured {measured}, passing {passing}, region {} ({ms:.1} ms), cells {}", reg.count(), reg.cells.iter().filter(|&&c| c).count());
    // Cells and their extent (chart cells), for tracing strays.
    let cwc = reg.cols as i64 * reg.block;
    let on: Vec<(i64, i64)> =
        reg.cells.iter().enumerate().filter(|(_, &c)| c).map(|(k, _)| (reg.bx0 * reg.block + k as i64 % cwc, reg.by0 * reg.block + k as i64 / cwc)).collect();
    if let (Some(x0), Some(y0), Some(x1), Some(y1)) =
        (on.iter().map(|c| c.0).min(), on.iter().map(|c| c.1).min(), on.iter().map(|c| c.0).max(), on.iter().map(|c| c.1).max())
    {
        println!("cell extent {x0},{y0}..{x1},{y1}");
    }
    if let Some(lim) = o.get("report-below") {
        let lim: i64 = lim.parse().map_err(|_| "bad --report-below")?;
        let few: Vec<_> = on.iter().filter(|c| c.1 < lim).collect();
        println!("cells with y < {lim}: {} {:?}", few.len(), &few[..few.len().min(20)]);
    }
    println!("block scores p10 {:.2} p50 {:.2} p90 {:.2}", q(0.1), q(0.5), q(0.9));
    Ok(())
}

/// A chart cut into jigsaw pieces and scattered, for testing the app's map:
/// on a --canvas screen over a --table (soft hatch lines, as `screen` draws them),
/// or with --print on a sheet (toner hatch lines, as `encode` prints them). The
/// picture becomes a --chart-cells square chart, cut into --pieces CxR
/// pieces with tabs and blanks, each placed at a random spot (seed --seed)
/// and turned --turn plus a random quarter turn. Every pixel is drawn from
/// its chart point, so turned pieces keep straight hatch lines. Writes the image
/// (or PDF and preview) and a .txt listing each piece's cells, center and
/// angle.
fn cmd_puzzle(pos: &[String], o: &Opts) -> Result<(), String> {
    let [input, out] = pos else { return Err(USAGE.into()) };
    let codes = CodeSet::chart();
    let print = o.contains_key("print");
    let dpi: u32 = opt(o, "dpi", 600)?;
    let hatch_turn: f64 = opt(o, "turn", astrolabe_core::chart::TILT_DEG)?;
    let deep = o.contains_key("deep-black");
    let mono = o.contains_key("mono");
    // Printed: 16 px cells at 600 dpi. On screen: --cell screen px.
    let cell: usize = if print { astrolabe_core::chart::CELL } else { opt(o, "cell", 12)? };
    let strength: f64 = opt(o, "strength", 0.5)?;
    let width: f32 = opt(o, "width", 0.5)?;
    let black: f64 = opt(o, "black", 0.06)?;
    let n: usize = opt(o, "chart-cells", if print { 158 } else { 120 })?;
    let seed: u64 = opt(o, "seed", 1)?;
    let wh = |k: &str, d: (u32, u32)| -> Result<(u32, u32), String> {
        match o.get(k) {
            None => Ok(d),
            Some(s) => {
                let (a, b) = s.split_once('x').ok_or(format!("--{k} wants AxB"))?;
                Ok((a.parse().map_err(|_| format!("bad --{k}"))?, b.parse().map_err(|_| format!("bad --{k}"))?))
            }
        }
    };
    // Printed: the canvas is what the printer can reach (or, with a credit,
    // the area above its caption), as encode fills the sheet.
    let print_canvas = {
        let mm = |v: f64| (v / 25.4 * dpi as f64).round() as u32;
        if credit_for(input, o)?.is_some() {
            (mm(FILL_MM.0), mm(FILL_MM.1))
        } else {
            (mm(FILL_GRAY_MM.0 - 10.0), mm(FILL_GRAY_MM.1 - 10.0))
        }
    };
    let (cw, ch) = wh("canvas", if print { print_canvas } else { (3840, 2160) })?;
    let (pc, pr) = wh("pieces", (3, 3))?;
    let (pc, pr) = (pc.max(1) as usize, pr.max(1) as usize);
    let origin = parse_origin(o)?;

    // The picture as an n × n-cell chart (cropped square at --anchor, scaled).
    let src = image::open(input).map_err(|e| format!("{input}: {e}"))?.to_rgb8();
    let src = crop_to(&src, 1.0, opt(o, "anchor", 0.5)?);
    let side = (n * cell) as u32;
    let s = (side as f64 / src.width() as f64).max(side as f64 / src.height() as f64);
    let big = fit_picture(
        &src,
        ((src.width() as f64 * s).ceil() as u32).div_ceil(cell as u32) * cell as u32,
        ((src.height() as f64 * s).ceil() as u32).div_ceil(cell as u32) * cell as u32,
        cell,
    );
    let pic = image::imageops::crop_imm(&big, (big.width() - side) / 2, (big.height() - side) / 2, side, side).to_image();
    let pic_at = |x: f64, y: f64| -> [f64; 3] {
        let (x, y) = (x.clamp(0.0, side as f64 - 1.001), y.clamp(0.0, side as f64 - 1.001));
        let (ix, iy) = (x as u32, y as u32);
        let (fx, fy) = (x - ix as f64, y - iy as f64);
        let p = |a: u32, b: u32| pic.get_pixel(a.min(side - 1), b.min(side - 1)).0;
        let (a, b, c, d) = (p(ix, iy), p(ix + 1, iy), p(ix, iy + 1), p(ix + 1, iy + 1));
        std::array::from_fn(|k| ((1.0 - fy) * ((1.0 - fx) * a[k] as f64 + fx * b[k] as f64) + fy * ((1.0 - fx) * c[k] as f64 + fx * d[k] as f64)) / 255.0)
    };
    // Screen color at continuous chart point (x, y), cells (cell centers at
    // integers): the picture, darkened where a hatch line runs (as printed).
    let chart_at = |x: f64, y: f64| -> [f64; 3] {
        let cf = astrolabe_core::chart::CELL as f64;
        let (cx, cy) = ((x + 0.5 + origin.0 as f64) * cf, (y + 0.5 + origin.1 as f64) * cf);
        let bit = codes.cell_bits((cx / cf).floor() as i64, (cy / cf).floor() as i64).0;
        let dark = strength * astrolabe_core::chart::hatch_at(cx, cy, bit, width * astrolabe_core::chart::PERIOD as f32) as u8 as f64;
        let c = pic_at((x + 0.5) * cell as f64 - 0.5, (y + 0.5) * cell as f64 - 0.5);
        c.map(|c| (black + (1.0 - black) * c) * (1.0 - dark))
    };

    // Printed hatch lines: each toner's hatch coverage per chart pixel, following
    // the picture pixel by pixel. The hatch lines themselves are drawn per sheet
    // pixel, at the piece's turn (see the scatter below).
    let hatch_cov: Option<Vec<[f32; 4]>> = print.then(|| {
        let dark: Vec<f32> = pic.pixels().map(|p| 1.0 - (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0).collect();
        let gain = if deep { deep_gain(dark.iter().step_by(7).copied().collect()) } else { 1.0 };
        let linear = o.contains_key("linear");
        pic.pixels()
            .zip(&dark)
            .map(|(p, &d)| {
                if mono {
                    return deep_coverage(d * gain, deep, linear);
                }
                let [r, g, b] = p.0.map(|v| v as f32 / 255.0);
                hatch_color(r, g, b, linear)
            })
            .collect()
    });
    let mut sheet = print.then(|| astrolabe_core::encode::Separations {
        width: cw as usize,
        height: ch as usize,
        planes: std::array::from_fn(|_| vec![0u8; cw as usize * ch as usize]),
    });

    // Jigsaw cut: piece (a, b) covers cells [a·pw, (a+1)·pw) × [b·ph, (b+1)·ph)
    // of the chart, with classic tabs on inner edges (see jigsaw_edge). Pieces
    // are polygons in chart cells, filled into a label map at LR samples per
    // cell so membership is a lookup.
    let (pw, ph) = (n as f64 / pc as f64, n as f64 / pr as f64);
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
    let lsize = n * LR;
    let mut label = vec![u8::MAX; lsize * lsize];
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
            let id = (b * pc + a) as u8;
            let to_l = |c: f64| (c + 0.5) * LR as f64 - 0.5;
            let (ymin, ymax) = poly.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| (m.0.min(p.1), m.1.max(p.1)));
            let (r0, r1) = (to_l(ymin).floor().max(0.0) as usize, (to_l(ymax).ceil() as usize).min(lsize - 1));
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
                    let c1 = (to_l(pair[1]).floor() as i64).min(lsize as i64 - 1);
                    for c in c0 as i64..=c1 {
                        label[row * lsize + c as usize] = id;
                    }
                }
            }
        }
    }
    let _ = &mut edge;
    // Which piece chart point (x, y) belongs to.
    let owner = |x: f64, y: f64| -> Option<(usize, usize)> {
        let (c, r) = (((x + 0.5) * LR as f64).floor(), ((y + 0.5) * LR as f64).floor());
        if c < 0.0 || r < 0.0 || c >= lsize as f64 || r >= lsize as f64 {
            return None;
        }
        let id = label[r as usize * lsize + c as usize];
        (id != u8::MAX).then(|| (id as usize % pc, id as usize / pc))
    };

    // Scatter: random centers at least ~1.2 piece widths apart, random angles.
    let cellf = cell as f64;
    let reach = pw.max(ph) * cellf * 1.05; // half-diagonal plus a tab, px
    let mut places: Vec<(f64, f64, f64)> = Vec::new();
    let order: Vec<(usize, usize)> = {
        let mut v: Vec<_> = (0..pr).flat_map(|b| (0..pc).map(move |a| (a, b))).collect();
        for i in (1..v.len()).rev() {
            v.swap(i, (rng.next_u64() % (i as u64 + 1)) as usize);
        }
        v
    };
    for _ in &order {
        let mut best = (0.0, 0.0, -1.0);
        for _ in 0..400 {
            let x = reach * 0.8 + rng.f64() * (cw as f64 - 1.6 * reach);
            let y = reach * 0.8 + rng.f64() * (ch as f64 - 1.6 * reach);
            let d = places.iter().map(|p| ((p.0 - x).powi(2) + (p.1 - y).powi(2)).sqrt()).fold(f64::INFINITY, f64::min);
            if d > best.2 {
                best = (x, y, d);
            }
        }
        // Pieces turn by --turn plus quarter turns, so their hatch lines print at
        // the chart's angles (see chart::TILT_DEG).
        let ang = hatch_turn + 90.0 * (rng.next_u64() % 4) as f64;
        places.push((best.0, best.1, ang.to_radians()));
    }

    // Table (--table): black (default), white, wood, or a hex color RRGGBB.
    let table = o.get("table").map(String::as_str).unwrap_or("black").to_string();
    let mut img = if print { image::RgbImage::new(1, 1) } else { image::RgbImage::new(cw, ch) };
    if !print {
        let solid = |c: [u8; 3]| move |_: u32, _: u32| c;
        let paint: Box<dyn Fn(u32, u32) -> [u8; 3]> = match table.as_str() {
            "black" => Box::new(solid([0, 0, 0])),
            "white" => Box::new(solid([236, 236, 232])),
            "wood" => Box::new(|x: u32, y: u32| {
                // Grain running along x: slow waves plus fine streaks.
                let (x, y) = (x as f64, y as f64);
                let warp = 18.0 * (x / 410.0).sin() + 9.0 * (x / 137.0 + y / 300.0).sin();
                let g = ((y + warp) / 7.3).sin() * 0.5
                    + ((y + 0.6 * warp) / 2.1).sin() * 0.25
                    + (((x * 12.9898 + y * 78.233).sin() * 43758.5453).fract() - 0.5) * 0.3;
                let k = 1.0 + 0.12 * g;
                [(168.0 * k) as u8, (118.0 * k) as u8, (72.0 * k) as u8]
            }),
            hex => {
                let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).map_err(|_| "--table: black, white, wood or RRGGBB")?;
                Box::new(solid([(v >> 16) as u8, (v >> 8) as u8, v as u8]))
            }
        };
        for (x, y, px) in img.enumerate_pixels_mut() {
            px.0 = paint(x, y);
        }
    }
    let mut listing = format!("symbology {SYMBOLOGY_VERSION}\n");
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
                    let (lx, ly) = ((u + 0.5) * cellf, (v + 0.5) * cellf);
                    let side = n * cell;
                    let (sx, sy) = ((lx.floor().max(0.0) as usize).min(side - 1), (ly.floor().max(0.0) as usize).min(side - 1));
                    let (cx, cy) = (lx + (origin.0 * cell as i64) as f64, ly + (origin.1 * cell as i64) as f64);
                    let bit = codes.cell_bits((cx / cellf).floor() as i64, (cy / cellf).floor() as i64).0;
                    let di = y as usize * cw as usize + x as usize;
                    for (q, &c) in lc[sy * side + sx].iter().enumerate() {
                        if astrolabe_core::chart::hatch_at(cx, cy, bit, c * astrolabe_core::chart::PERIOD as f32) {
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
    let credit = credit_for(input, o)?;
    if let Some(sheet) = &sheet {
        // out is a prefix: out.pdf, out-preview.png, out.txt.
        let pdf_path = format!("{out}.pdf");
        std::fs::write(&pdf_path, pdf_page(sheet, dpi, mono && !deep, credit.as_deref(), &[])).map_err(|e| e.to_string())?;
        let prev_path = format!("{out}-preview.png");
        save_png(&preview(sheet), &prev_path, credit.as_deref())?;
        let coverage: Vec<String> =
            sheet.planes.iter().zip(CHANNELS).map(|(p, n)| format!("{n} {:.1}%", 100.0 * p.iter().map(|&v| v as f64).sum::<f64>() / p.len() as f64)).collect();
        listing += &format!("cell_px {cell}\ndpi {dpi}\ncoverage {}\n", coverage.join(", "));
        let txt = format!("{out}.txt");
        std::fs::write(&txt, &listing).map_err(|e| e.to_string())?;
        print!("{listing}");
        println!("wrote {pdf_path}, {prev_path} and {txt}");
        return Ok(());
    }
    save_png(&img, out, credit.as_deref())?;
    let txt = std::path::Path::new(out).with_extension("txt");
    std::fs::write(&txt, &listing).map_err(|e| e.to_string())?;
    print!("{listing}");
    println!("wrote {out} and {}", txt.display());
    print_view_hint(out);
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

/// Writes separations as a CMYK TIFF with 0/255 samples (LZW), tagged
/// with the dpi and any credit, so a RIP passes them through unscreened.
/// Every toner keeps its own pixels: color runs on under black, as a press
/// prints black over the colors.
fn write_cmyk_tiff(sep: &astrolabe_core::encode::Separations, dpi: u32, credit: Option<&str>, path: &str) -> Result<(), String> {
    let (w, h) = (sep.width, sep.height);
    let mut cmyk = vec![0u8; w * h * 4];
    for (c, plane) in sep.planes.iter().enumerate() {
        for (k, &v) in plane.iter().enumerate() {
            cmyk[k * 4 + c] = v * 255;
        }
    }
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = tiff::encoder::TiffEncoder::new(std::io::BufWriter::new(f)).map_err(|e| e.to_string())?.with_compression(tiff::encoder::Compression::Lzw);
    let mut img = enc.new_image::<tiff::encoder::colortype::CMYK8>(w as u32, h as u32).map_err(|e| e.to_string())?;
    img.resolution(tiff::tags::ResolutionUnit::Inch, tiff::encoder::Rational { n: dpi, d: 1 });
    if let Some(c) = credit {
        img.encoder().write_tag(tiff::tags::Tag::Copyright, c).map_err(|e| e.to_string())?;
    }
    img.write_data(&cmyk).map_err(|e| e.to_string())
}

/// A text label on a PDF page: device px (x, y) of the image where its
/// baseline starts, size (pt), text; text starting with `*` is set in bold,
/// without the `*`.
type Label = (usize, usize, f32, String);

/// A filled rectangle on a PDF page, drawn over the image for the printer to
/// screen itself: device px (x, y, w, h) of the image, sRGB color 0..=1.
type Rect = (usize, usize, usize, usize, [f32; 3]);

/// One PDF page: the image, its rectangles and its labels.
type Page<'a> = (&'a astrolabe_core::encode::Separations, &'a [Rect], &'a [Label]);

/// One-page PDF holding the separations as a 1-bit image at exactly `dpi`;
/// see [`pdf_pages`].
fn pdf_page(sep: &astrolabe_core::encode::Separations, dpi: u32, mono: bool, credit: Option<&str>, labels: &[Label]) -> Vec<u8> {
    pdf_pages(&[(sep, &[], labels)], dpi, mono, credit)
}

/// PDF with one page per separations, each a 1-bit image at exactly `dpi`.
///
/// Color: a 1-bit DeviceRGB image, each pixel the overlap of the toners
/// there as a solid color (black covering everything under it), no
/// interpolation. Driverless printers take only sRGB or gray raster, and
/// solid colors pass through to solid toner, where CMYK would be converted
/// and screened. Mono: an /ImageMask filled with DeviceGray 0, which
/// renderers treat like text, at device resolution with no halftoning at
/// all. Gray 0, not CMYK (0, 0, 0, 1): color management turns CMYK black
/// into gray 32, which the printer would screen.
///
/// Pages are US Letter (or larger if the image doesn't fit), and each image
/// sits on a whole number of device pixels so it lines up with the printer's
/// grid when printed at actual size. A credit goes in the document info and
/// as a small caption in the margin under each image, not on it.
fn pdf_pages(pages: &[Page], dpi: u32, mono: bool, credit: Option<&str>) -> Vec<u8> {
    use std::io::Write;
    // PDF literal string: keep printable ASCII, escape the delimiters.
    let lit = |t: &str| -> String {
        t.chars()
            .filter(|&c| (c.is_ascii() && !c.is_ascii_control()) || c == '°')
            .flat_map(|c| match c {
                '(' | ')' | '\\' => vec!['\\', c],
                // WinAnsi (and PDFDoc) 0xB0.
                '°' => vec!['\\', '2', '6', '0'],
                _ => vec![c],
            })
            .collect()
    };
    // Objects 1-5: catalog, page tree, fonts, info; then per page: page,
    // contents, image.
    let page_obj = |i: usize| 6 + 3 * i;
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", page_obj(i))).collect();
    let info = match credit {
        Some(c) => format!("<< /Producer (astrolabe, symbology {SYMBOLOGY_VERSION}) /Copyright ({0}) /Subject (Picture credit: {0}) >>", lit(c)),
        None => format!("<< /Producer (astrolabe, symbology {SYMBOLOGY_VERSION}) >>"),
    };
    let mut objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".to_vec(),
        info.into_bytes(),
    ];
    for (i, (sep, rects, labels)) in pages.iter().enumerate() {
        let (w, h) = (sep.width, sep.height);
        let comps = if mono { 1 } else { 3 };
        let row_bytes = (comps * w).div_ceil(8);
        let mut raw = vec![0u8; row_bytes * h];
        for y in 0..h {
            for x in 0..w {
                let k = y * w + x;
                let p = |c: usize| sep.planes[c][k];
                let samples: &[u8] = if mono {
                    // ImageMask: sample 0 paints (Decode [0 1]).
                    &[1 - p(3)]
                } else {
                    // The overlap of the toners present, as an RGB solid;
                    // black covers everything under it.
                    &[1 - (p(0) | p(3)), 1 - (p(1) | p(3)), 1 - (p(2) | p(3))]
                };
                for (c, &v) in samples.iter().enumerate() {
                    if v != 0 {
                        let bit = comps * x + c;
                        raw[y * row_bytes + bit / 8] |= 0x80 >> (bit % 8);
                    }
                }
            }
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&raw).unwrap();
        let data = z.finish().unwrap();

        let pt = |px: f64| px * 72.0 / dpi as f64;
        let (img_w, img_h) = (pt(w as f64), pt(h as f64));
        // A margin only for the caption; a chart without one may fill the page.
        let pad = if credit.is_some() { 24.0 } else { 0.0 };
        let page_w = 612f64.max(img_w + pad);
        let page_h = 792f64.max(img_h + pad);
        // Centered on the page, snapped to device pixels; with a credit, the
        // image sits higher, leaving room for the caption under it.
        let snap = |v: f64| pt((v * dpi as f64 / 72.0).round());
        let lift = if credit.is_some() { 6.0 } else { 0.0 };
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
        if let Some(c) = credit {
            // 6 pt, its baseline 8 pt below the image.
            content += &format!("BT /F1 6 Tf 0 g {ox:.2} {:.2} Td ({}) Tj ET\n", oy - 8.0, lit(c));
        }
        for (x, y, size, t) in labels.iter() {
            let (font, t) = match t.strip_prefix('*') {
                Some(t) => ("F2", t),
                None => ("F1", t.as_str()),
            };
            content += &format!("BT /{font} {size} Tf 0 g {:.2} {:.2} Td ({}) Tj ET\n", ox + pt(*x as f64), oy + img_h - pt(*y as f64), lit(t));
        }
        let image_dict = if mono {
            format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ImageMask true /BitsPerComponent 1 /Decode [0 1] /Interpolate false /Filter /FlateDecode /Length {} >>", data.len())
        } else {
            format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 1 /Interpolate false /Filter /FlateDecode /Length {} >>", data.len())
        };
        let n = page_obj(i);
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2} {page_h:.2}] /Resources << /XObject << /Im0 {} 0 R >> /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>",
            n + 2,
            n + 1
        ).into_bytes());
        objs.push(format!("<< /Length {} >>\nstream\n{content}endstream", content.len()).into_bytes());
        let mut img = format!("{image_dict}\nstream\n").into_bytes();
        img.extend_from_slice(&data);
        img.extend_from_slice(b"\nendstream");
        objs.push(img);
    }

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
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}
