# <img src="docs/logo.svg" alt="" width="40" align="top"> Astrolabel: a self-locating halftone

A halftone that is also a 2-D position code. The picture is printed as fine
hatching; each small cell is hatched one way or the other, and that direction
is one bit of a position code. A camera that sees a patch about the size of a
thumbnail can tell exactly where on the image it is looking.

<img src="docs/chart.png" alt="A chart of the Pillars of Creation, and a 5 mm patch of it at printer resolution">

*A chart, and a 5 mm patch of it as the printer draws it: each cell is
hatched one way or the other. Picture: NASA, ESA, CSA, STScI; J. DePasquale,
A. Koekemoer, A. Pagan (STScI), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).*

## Getting Started

1. Get the app for [Android](https://play.google.com/store/apps/details?id=org.jab.astrolabe).
2. Scan a [sample chart](https://jeffbreidenbach.github.io/astrolabel/).
3. Create your own [chart](https://jeffbreidenbach.github.io/astrolabel/encode/).

You can also print sample charts using PDF or PostScript.

| <img src="docs/charts/page-1.jpg" alt="The Pillars of Creation chart" width="100"> | <img src="docs/charts/page-2.jpg" alt="The full Moon chart" width="100"> | <img src="docs/charts/page-3.jpg" alt="The Moon as nine puzzle pieces" width="100"> | <img src="docs/charts/page-4.jpg" alt="The Pillars as nine puzzle pieces" width="100"> | <img src="docs/charts/page-5.jpg" alt="A flat gray chart" width="100"> | <img src="docs/charts/page-6.jpg" alt="The printer calibration sheet" width="100"> |
|:---:|:---:|:---:|:---:|:---:|:---:|
| [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/1-pillars.pdf) · [PS](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/1-pillars.ps) | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/2-moon.pdf) · [PS](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/2-moon.ps) | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/3-moon-puzzle.pdf) · [PS](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/3-moon-puzzle.ps) | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/4-pillars-puzzle.pdf) · [PS](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/4-pillars-puzzle.ps) | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/5-gray.pdf) · [PS](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/5-gray.ps) | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/6-calibration.pdf) · [PS](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/6-calibration.ps) |

## Version

The current **symbology is version 0.6**: the cells, hatching and position
code together. The symbology is not final: until its version 1.0, new software
may not read charts printed under an older one. Each chart records its symbology
version in electronic metadata, and `astrolabel --version` shows the supported
one. Most recent breaking change was 2026-12-24, obsoleting all previous charts.

**[White paper](docs/whitepaper.md)** for engineers and engineers-at-heart.

## Hatches

* **Hatching.** Cells are 1.355 mm across by default (0.677 mm for a finer
  look; see Printing), with hatch strokes half a cell apart along each edge.
  Each cell's strokes run one of two directions, at right angles to each
  other. The direction is the cell's bit, 0 or 1.
* **Tone.** Hatch stroke width carries the tone, from 12.5 % (an eighth of the
  spacing) to 75 % (a quarter of the spacing left white). With color, every toner hatches in the same
  places, each as wide as its own coverage; where every toner is under
  12.5 %, yellow hatches at 12.5 %, so each cell still shows its
  direction. In dark colors cyan, magenta and
  yellow may fill the gaps between black hatch strokes; black hatch strokes
  stay darker than any two colored toners, so the camera still reads them.
* **Tone curves.** Hatching can look lighter than its coverage. For example
  a 50 % black Astrolabel chart looks like a native halftone of 44 %.
  Hatch-specific tone curves can be calibrated for the printer.
* **Turn.** By default, the hatching runs at 22.5° and 112.5° and the picture
  stays square to it. The best value for a particular laser printer can depend on
  its laser's alignment. The turn is not part of the symbology and the
  decoder reads any angle.

  <img src="docs/hatching.png" alt="One cell of hatching, turned 22.5°, at printer pixels" width="260">

## Position and Payload

Each cell holds one bit. Any patch of cells, seen through a large enough
window, has a pattern found nowhere else on the chart, so seeing that patch
is enough to know where you are. The window can be as small as about 10 × 10
cells, or 14 mm on a side at the default cell size. Blur, glare and poor
light call for a larger one.

The largest chart is 3556 × 4572 cells, about 4.8 × 6.2 m with the default
1.355 mm cells. Past that the pattern repeats, with no visible seam. Most
charts use only a small region of it. Giving each chart its own region, with
`--origin`, lets a decoder tell them apart.

A chart can also carry a message: a link, text, or bytes. To make room, a
quarter of the cells, the *address cells*, keep the plain position code, and
the rest become *data cells*. Here is one patch of a chart, without a message
and with one. Each dot is a data cell:

```
Position only                With a payload

1 0 1 0 1 0 1 1 0 1 0 0      1 0 · · 1 0 · · 0 1 · ·
0 1 0 0 1 1 1 1 0 0 0 1      0 1 · · 1 1 · · 0 0 · ·
1 0 0 0 0 1 0 1 0 0 0 1      · · · · · · · · · · · ·
1 1 1 1 0 1 0 0 1 1 0 1      · · · · · · · · · · · ·
1 1 1 0 1 1 0 1 0 1 0 1      1 1 · · 1 1 · · 0 1 · ·
1 1 0 0 1 1 0 1 0 0 1 1      1 1 · · 1 1 · · 0 0 · ·
0 1 0 1 1 1 1 0 0 1 0 1      · · · · · · · · · · · ·
0 0 1 0 0 1 0 0 0 0 1 1      · · · · · · · · · · · ·
1 1 1 0 1 0 0 0 1 0 0 0      1 1 · · 1 0 · · 1 0 · ·
0 0 0 0 1 1 1 1 1 0 1 1      0 0 · · 1 1 · · 1 0 · ·
1 1 1 0 1 1 1 1 0 1 1 0      · · · · · · · · · · · ·
0 0 1 1 0 0 1 0 0 1 1 0      · · · · · · · · · · · ·
```

The address cells tell the camera where it is before it knows the message.
With fewer of them to go on, it needs a larger window, about 16 × 16 cells.
Once it knows where it is, it can take the position code away from the data
cells and read what is left.

The message is not written in any one place. Every data cell holds a small
clue about the whole of it, so it doesn't matter which part of the chart the
camera sees, only how much. A short link can be read from one small view. A
longer message comes together as the camera scans more of the chart, in any
order.

## Installing

Rust crates

```bash
cargo install astrolabel
```

Homebrew

```bash
brew install jeffbreidenbach/astrolabel/astrolabel
```

PyPI

```bash
uv tool install astrolabel-chart
```

Phone app

<a href="https://play.google.com/store/apps/details?id=org.jab.astrolabe"><img src="https://play.google.com/intl/en_us/badges/static/images/badges/en_badge_web_generic.png" alt="Get it on Google Play" height="80"></a>

[Prebuilt executables](https://github.com/jeffbreidenbach/astrolabel/releases/latest)
for Linux, macOS and Windows

[Web interface](https://jeffbreidenbach.github.io/astrolabel/encode/)

## Encoding

Encoding creates an Astrolabel chart.

```bash
astrolabel encode pictures/pillars-of-creation-sheet.jpg --out out/pillars.pdf --origin 0,512
```

The chart looks like the input picture, or plain gray without one. `--origin`,
optional, is where on the position code the chart starts.

Output is PDF or PostScript 3 for printing, PNG for screens, or TIFF with CMYK
separations for commercial printing. Charts can be monochrome, and can carry a
caption and a message: an https link, text, or a file's bytes.

## Printing

1. **PostScript gives the best results.** If your printer speaks PostScript 3,
   make a `.ps` chart. It tells the printer which toner goes on every pixel,
   for more vibrant color, and prints at its exact size. Send it from
   the command line, not from a viewer's print dialog, so that nothing converts
   it on the way.

   ```bash
   astrolabel encode picture.jpg --out out/chart.ps
   lpstat -e    # lists your printers
   lp -d my-printer -o raw out/chart.ps
   ```

2. **PDF works with any printer.** Print at Actual Size (100 %), not Fit to
   Page. Even then, some printers shrink it to fit their margins, which blurs
   the hatching. To avoid that, `tools/ipp-print.sh` sends just the printable
   area to a driverless (IPP Everywhere) printer.
   Use `gray` instead of `color` for monochrome printing. If more than one
   printer is on the network, it lists them; select the one you want after
   the PDF.

   ```bash
   astrolabel encode picture.jpg --out out/chart.pdf
   tools/ipp-print.sh out/chart.pdf color
   ```

3. **Optimize the printer.** Run the printer's own color registration and
   calibration, usually in its menu or maintenance tool. Turn off color
   management in the driver, if you can.

4. **Calibrate for a new printer.** Print the calibration sheet, from the
   sample charts or with the command below. For best results, match the
   calibration sheet to your planned prints as closely as possible.
   Use the same file format (`.ps` or `.pdf`) and the same cell size.

   ```bash
   astrolabel calibrate --out out/calibrate.ps
   ```

   Scan it at 300 dpi or more, or photograph it flat, evenly lit and
   filling the frame. Measure the printer's tones and toner colors, to
   generate a tone curve file for use in chart creation.
   The default tone curves suit a Brother HL-3170CDW. Splotches the size of
   cells usually mean poor color registration in the printer, which software
   can only partly correct.

   ```bash
   astrolabel calibrate --image photo.jpg --tones out/my-printer.json
   astrolabel encode picture.jpg --tones out/my-printer.json --out out/chart.ps
   ```

5. **Finer cells.** Charts print with 1.355 mm cells by default. For
   a finer look, with more of the picture's detail and less visible hatching,
   print 0.677 mm cells. Finer cells require better imaging to decode.

   ```bash
   astrolabel encode picture.jpg --cell-mm 0.677 --out out/chart.pdf
   ```

6. **Commercial printing.** A print shop's offset or digital press normally
   re-screens images with its own halftone, which would erase the hatching.
   Make the chart at the press's resolution as a `.tif` (for example
   `--dpi 2400 --out out/chart.tif`; cells keep their size on paper): CMYK separations,
   one 1-bit image per ink. Ask the shop to output them as is, a
   "copydot" pass-through, with no re-screening. Each press needs its own
   tone curves.

## Screens

Screens control the color of every pixel, so a screen chart is continuous tone,
darkened by soft hatching. Don't print it, and show it without rescaling, which
blurs the hatching and may stop it from decoding. See the
[sample charts for computer displays](https://jeffbreidenbach.github.io/astrolabel/).

```bash
astrolabel encode pictures/pillars-of-creation.jpg --screen --out screen/pillars.png --size-px 1236x2160 --origin 700,0
```

## Puzzles

<img src="docs/puzzle.png" alt="Astrolabel chart cut into nine jigsaw pieces">

Puzzles demonstrate self-location: a square chart is cut into 3 × 3 jigsaw
pieces and scattered, and each piece decodes to where it belongs.

```bash
astrolabel encode pictures/pillars-of-creation-square.jpg --screen --puzzle 3x3 --out screen/puzzle.png --origin 700,300
astrolabel encode pictures/pillars-of-creation-square.jpg --puzzle 3x3 --out out/pillars-puzzle.pdf --origin 540,300
```

Puzzles can also demonstrate data payloads. One sample chart carries a short hyperlink, to
illustrate message extraction from any small piece of a chart. The other puzzle
carries a larger payload, the opening text of Chaucer's *Treatise on the Astrolabe*.
Like the apocryphal treasure map split between pirates, the information
can only be extracted once multiple pieces are combined.

```bash
astrolabel encode pictures/full-moon-square.jpg --puzzle 3x3 --mono-deep --origin 1100,300 --url https://is.gd/vdSKsH --out out/moon-puzzle-url.pdf
astrolabel encode pictures/pillars-of-creation-square.jpg --puzzle 3x3 --origin 540,300 --out out/pillars-puzzle-text.pdf --text "$(cat pictures/astrolabe-treatise.txt)"
```

## Decoding

```bash
astrolabel decode photo.jpg
```

prints the chart cell at the photo's center, the chart's angle and scale, the
confidence, and the chart's payload, if it has one. `--data <file>` writes the
payload to a file. The chart must cover the center of the photo. It can be at
any angle, and needs about 9 pixels per cell. `--homography` also prints the
map from chart cells to photo pixels:

```
homography
    1.10845e1    -4.59171e0    -2.23554e3
    4.59125e0     1.10835e1    -3.99387e3
   4.61883e-8   -7.38479e-7     1.00000e0
```

Decoding can also measure, finding the exact position of every cell in the
image. A scan of a flat gray chart (`encode --out out/gray.pdf`) works best:

```bash
astrolabel decode scan.png --measure measure.html
```

This writes a plot of how far, and which way, each cell sits from a perfect
lattice fitted to them all: hue for direction, color strength for size, a
cell's numbers on hover. Name the output `.csv` for a table instead: each
cell's address `i,j`, its position `x,y` in image pixels, and its deviation
`di,dj` in cells. Cells, unlike pixels, compare between images taken from
different distances.

At best, a default chart scanned at 300 dpi is measured to within about
1 µm (1/2000 of a 1.355 mm cell, RMS). That is from simulation
(`jitterbench`), with a perfect print and scanner. Real measurements are
only as good as the weakest link: measuring print requires high quality
imaging, and measuring imaging requires high quality print.

<img src="docs/measure-sim.jpg" alt="A measured scan: bands of cells shifted up and down" width="400">

*A simulated print with 4 µm banding down the sheet (an 11 mm sine),
scanned at 600 dpi.*

## Smartphone App

**Astrolabel** for Android and iPhone decodes in real time: point the phone at
a chart and it shows where you are, then paints what it sees into a larger
picture of the whole chart as you move. Both apps decode and paint with the
same Rust code as the command line; only the camera and the screen are
written for each phone.

<img src="docs/fix-view.jpg" alt="Fix View locked on one screen puzzle piece" width="350"> &nbsp; <img src="docs/chart-view.jpg" alt="Chart View zoomed in where pieces meet" width="350">

*Left: Fix View locked on one piece of the screen puzzle. Right: Chart View,
zoomed in where the pieces meet. Both are from the Android app.*

<img src="docs/measure-phone.jpg" alt="A measured photo in the app: smooth bands of color across 16,537 cells" width="600">

*A flat gray chart drawn on a color computer display, photographed with a
smartphone (Pixel 8a, 4032 × 3024) and measured on the phone: 16,537 cells,
RMS 4.2 px (0.159 cell). The lens distortion is clearly visible: the lattice fitted to
the whole photo absorbs tilt, not the lens, so the colors sweep smoothly
from center to edge.*

* **Fix View** shows the camera with a small crosshair. Once a fix
  is accepted the status line says *Locked* with the cell under the
  crosshair, and the view is painted into Chart View. Tap the Chart View
  in the corner to open.
  **Clear** empties the chart and drops the payload. It turns into
  **Undo** until the next paint lands. The **⋮** menu holds **Overlay**
  (draws the chart seen so far over the camera view), a link to
  sample charts, and information about the software.
* The **shutter** takes a full-resolution photo and measures it: each
  cell's deviation from the projective lattice that best fits all the
  cells in it, plotted over the photo (darkened) with hue as the
  direction and color strength as the size. Deviations are in chart
  cells, so they do not depend on the camera's resolution, distance or
  perspective. The color wheel shows the deviation at full color
  saturation and can be adjusted with a slider. The status line provides
  the detected cell count and the RMS deviation, in cells and in photo px.
* **Chart View** and the measured photo pan, zoom and turn (two fingers);
  double-tap to fit. The astrolabe tile returns to the camera.

A payload shows as a chip: 🔗 opens a web link (the chip shows its host), 📋
copies text, and 💾 saves bytes to a file you choose (never opened by the
app). A longer message comes together as you paint more of the chart. Moving to another
chart needs no **Clear**.

## API

The Rust library, `astrolabel-core`, has no dependencies. The Python package
can do all the same things; see [its README](astrolabel-python/README.md).

**Encode.** The picture is scaled to cover the chart. You get four bitmaps, for
cyan, magenta, yellow and black, marking every printer pixel that gets that
toner:

```rust
use astrolabel_core::{Chart, Image};

let chart = Chart::new(5100, 6600)  // US Letter at 600 dpi
    .url("https://example.com");
let [c, m, y, k] = chart.picture(&Image::rgb(width, height, &rgb_bytes))?;
```

Everything else about a chart has a default, which you can change:

```rust
let chart = Chart::new(10200, 13200)
    .dpi(1200.0)       // the printer's resolution
    .cell_px(32.0)     // cell size, in printer pixels
    .turn(30.0)        // the pattern's angle, in degrees
    .origin(540, 512)  // where on the position code the chart starts
    .text("Hello");    // or .url or .data
```

You can also set the toner yourself, as the share of the paper each color
covers, from 0 to 1:

```rust
let chart = Chart::new(5100, 6600);

// 25% black all over.
let [c, m, y, k] = chart.coverage(|_x, _y| [0.0, 0.0, 0.0, 0.25])?;

// Black fading from 20% on the left to 70% on the right.
let [c, m, y, k] = chart.coverage(|x, _y| [0.0, 0.0, 0.0, 0.2 + 0.5 * x as f32 / 5100.0])?;
```

For a screen rather than paper, `screen` gives one RGB image. Display it
without rescaling, one image pixel per screen pixel:

```rust
let chart = Chart::new(3840, 2160).url("https://example.com");
let rgb = chart.screen(&Image::rgb(width, height, &rgb_bytes))?;
```

Tone curves are those of a Brother HL-3170CDW laser printer. For your own,
give `tones` the file that `astrolabel calibrate` writes:

```rust
use astrolabel_core::ToneCurves;

let tones = ToneCurves::from_json(&std::fs::read_to_string("my-printer.json")?)?;
let chart = Chart::new(5100, 6600).tones(&tones);
```

**Decode.** The chart must cover the center of the image:

```rust
let photo = Image::rgb(width, height, &rgb_bytes);
let fix = photo.decode()?;
println!("cell ({:.2}, {:.2}) at the center", fix.x, fix.y);
println!("payload: {:?}", photo.payload(&fix));
for c in photo.locate_cells(&fix) {
    println!("cell ({}, {}) at pixel ({:.1}, {:.1})", c.i, c.j, c.x, c.y);
}
```

* The fix also has the angle, the scale and the homography from chart cells
  to image pixels, which locates any other pixel.
* In a video, `track` finds the chart faster near the previous frame's fix.
* A long payload may need several images: `PayloadReader` adds them up.
* `locate_cells` returns the precise position of every visible cell. If an
  image shows several charts or puzzle pieces, crop to each one first.
* `lattice_residuals` gives each cell's offset from a perfectly regular grid,
  in cells. This is what `--measure` reports.
* Images can be gray too, which is faster; color charts read best in RGB.

## Building

```
astrolabel-core/     Rust library: code, chart encoder and decoder, region check, simulator (no dependencies)
astrolabel-cli/      `astrolabel` command: charts for paper and screens, puzzles, decode, printer check
astrolabel-live/     what the phone apps share: live decoding, the painted chart, payload tracking, measuring (internal: not published, may change any time)
astrolabel-android/  JNI bridge (cdylib) from the Android app to astrolabel-live
astrolabel-ios/      C bridge (static library) from the iPhone app to astrolabel-live
astrolabel-python/   Python package astrolabel-chart (PyO3, built with maturin from pyproject.toml)
astrolabel-web/      chart maker for the browser (WebAssembly, built with build.sh)
android/            Kotlin + CameraX app
ios/                Swift app for iPhone
pictures/           source pictures for the sample charts, and their captions
screen/index.html   shows screen charts one image pixel per screen pixel
tools/              printing (ipp-print.sh), the sample charts (make-charts.sh), the white paper's figures
```

To test and lint the software:

```bash
cargo test --release
cargo clippy --workspace --all-targets
cargo fmt --all --check     # rustfmt.toml: 160 columns
```

Benchmarks and tools in `astrolabel-core/examples/`, run with
`cargo run --release -p astrolabel-core --example <name>`:

* `jitterbench`: position precision on simulated scans, with and without
  known jitter.
* `scanbench`: `locate_cells` speed and lattice residuals on a real scan.

**Android.** To build the app:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
# and the Android NDK, from Android Studio: SDK Manager → SDK Tools → NDK (Side by side)
cd android && ./gradlew assembleDebug     # runs cargo ndk first
```

Debug builds (installable beside the release) keep
a telemetry log (`files/telemetry.log`) and support saving both frames (long-press the
status line) and the whole chart (long-press Chart View).

**iPhone.** The app builds on a Mac, from `ios/Astrolabel.xcodeproj` in Xcode.

The sample charts, for printing and for computer displays, can be made
locally:

```bash
tools/make-charts.sh target/release/astrolabel out/sample
```

This also writes a gallery at `out/sample/screen/index.html`. `SCREEN_PX`
sets the screen charts' size in pixels (default 2560x1440).

Private symbology experiments should use the supplied private mask, to reduce
the possibility of confusion with Astrolabel charts.

```bash
RUSTFLAGS="--cfg astrolabel_private" cargo build --release -p astrolabel
cd android && ./gradlew assembleDebug -Pprivate
```

The release process of this GitHub repository is partially automated.
Sample charts are generated from a GitHub action triggered by hand.
Software builds are also produced by a GitHub action, triggered by
a version tag such as `v1.1.0`: prebuilt programs, install scripts and the
Homebrew formula. This will also kick off publication to PyPI and crates.io.
The software version is set in `[workspace.package]` in the root
`Cargo.toml`, and the git tag must match it.

## License

Apache 2.0 (see `LICENSE`). The pictures in `pictures/` have their own licenses; see
`pictures/README.md`.
