# <img src="docs/logo.svg" alt="" width="40" align="top"> Astrolabel: a self-locating halftone

A halftone that is also a 2-D position code. The picture is printed as fine
hatching; each small cell is hatched one way or the other, and that direction
is one bit of a position code. A camera that sees a few millimeters of the
print can tell exactly where on the image it is looking.

<img src="docs/chart.png" alt="A chart of the Pillars of Creation, and a 5 mm patch of it at printer resolution">

*A chart, and a 5 mm patch of it as the printer draws it: each cell is
hatched one way or the other. Picture: NASA, ESA, CSA, STScI; J. DePasquale,
A. Koekemoer, A. Pagan (STScI), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).*

**[White paper](docs/whitepaper.md)**: how a chart knows where it is, and why it is designed this way.

## Sample charts

**[Sample charts for printing](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/astrolabel-sample-charts.pdf)**: one PDF (9 MB), a chart on each
US Letter page, and a sheet to calibrate your printer. Print the pages you want **at Actual size (100 %)**, not
"Fit to page", on a laser printer.

**[Sample charts for computer displays](https://jeffbreidenbach.github.io/astrolabel/)**: the same five charts.

| 1 | 2 | 3 | 4 | 5 | 6 |
|---|---|---|---|---|---|
| <img src="docs/charts/page-1.jpg" alt="The Pillars of Creation chart" width="100"> | <img src="docs/charts/page-2.jpg" alt="The full Moon chart" width="100"> | <img src="docs/charts/page-3.jpg" alt="The Moon as nine puzzle pieces" width="100"> | <img src="docs/charts/page-4.jpg" alt="The Pillars as nine puzzle pieces" width="100"> | <img src="docs/charts/page-5.jpg" alt="A flat gray chart" width="100"> | <img src="docs/charts/page-6.jpg" alt="The printer calibration sheet" width="100"> |

## Version

This is **Astrolabel v0.5**: the cells, hatching and position code
together. This digital visual language is not final: until 1.0, a new version
may not read charts printed under an older one. Each chart records its
version in electronic metadata, and `astrolabel --version` shows the
supported version. Most recent breaking change was 2026-12-22, for all
charts: new sequences and a new mask.

## Hatches

* **Hatching.** Hatch strokes are drawn 8 px apart in 16 × 16 px cells,
  printed 1.355 mm across by default (0.677 mm for a finer look; see
  Printing). Each cell's strokes run one of two directions,
  at right angles to each other. The direction is the cell's bit, 0 or 1.
* **Tone.** Hatch stroke width carries the tone, from 12.5 % (one pixel per
  row, the thinnest unbroken hatch stroke) to 75 % (two white pixels per row
  between hatch strokes). With color, every toner hatches in the same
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

## Position Code

One bit per cell, `h(i, j) = hx[i] ⊕ hy[j] ⊕ mask`, from 2-bit interleaved
sequences of 2048 symbols and a 32 × 32 mask that breaks up visible plaid.
Every window of 10 symbols and every window's complement differ in at least
2 bits, and in at least 5 where the mask cannot tell them apart, so about
13 cells along each axis fix an address. Addresses repeat
every 2048 cells (about 2.8 m with 1.355 mm cells) each way, therefore 
multiple charts can be spatially separated by using a different origin.
With 1.355 mm cells, size 2048 covers about 7.7 square meters or approximately
128 sheets of US Letter paper.

The sequences and the 32 × 32 mask are in `astrolabel-core/src/codes.txt`.
The mask breaks up the plaid or banding artifacts the sequences alone would
print, and tells the decoder the address modulo 32. Private symbology
experiments should use the supplied private mask, to reduce the possibility
of confusion with Astrolabel charts. 

```bash
RUSTFLAGS="--cfg astrolabel_private" cargo build --release -p astrolabel
cd android && ./gradlew assembleDebug -Pprivate
```

```
1 1 1 1 0 0 0 1 0 0 1 1
1 0 1 0 1 1 1 1 0 0 1 1
1 0 0 1 0 0 1 1 0 0 0 1
1 0 1 1 1 0 1 0 0 0 1 0
0 1 0 0 1 1 1 1 1 0 0 1
0 1 1 1 0 0 1 0 0 0 1 0
0 1 1 0 0 1 0 1 1 1 0 1
1 1 1 1 0 0 0 0 1 1 0 0
0 0 0 0 1 0 0 0 0 1 1 0
0 1 1 0 1 1 1 0 0 1 1 1
1 0 1 0 0 0 0 0 1 1 1 0
0 0 0 1 1 0 1 0 0 1 1 1
```

## Payload

A chart can optionally carry a message: a link, text, or bytes. Its cells
split into address cells, which keep the position code, and data cells,
which carry the message; the decoder reads the data cells against the code.
Just like we can fix a position from examining a small portion of an Astrolabel
chart, the payload message can be similarly obtained if sufficiently small.

* **Address cells.** Cells where i mod 4 and j mod 4 are both 0 or 1,
  2 × 2 blocks every 4 cells, a quarter of all cells, hold the position
  code alone. Address rows and columns have both parities, so each reads
  both bits of its interleaved symbol. Cells 4 apart along a row or column
  are both address cells or both data cells, so one search finds a chart
  with or without data cells, and says which: it pairs cells 4 apart to
  find the mask phase, then scores each address, both on every cell and on
  the address cells alone.

  ```
  1 1 · · 0 0 · · 0 0 · ·
  1 0 · · 1 1 · · 0 0 · ·
  · · · · · · · · · · · ·
  · · · · · · · · · · · ·
  0 1 · · 1 1 · · 1 0 · ·
  0 1 · · 0 0 · · 0 0 · ·
  · · · · · · · · · · · ·
  · · · · · · · · · · · ·
  0 0 · · 1 0 · · 0 1 · ·
  0 1 · · 1 1 · · 0 1 · ·
  · · · · · · · · · · · ·
  · · · · · · · · · · · ·
  ```
  
* **Data cells.** The other three quarters each hold the position bit XOR
  the parity of a few message bits, which the cell's address chooses, then
  scrambled: a Raptor code. The message is padded with zeros to a span, one
  of 32 lengths per octave, and followed by a sparse precode's parities (3 %
  of the span, plus 16). Every part of the chart carries equations
  about the whole message, so any large enough view reads it, and views
  add up: scan more of the chart, and a longer message comes together.
  Short messages are solved by elimination, long ones by belief propagation,
  in linear time with cell count.

## Encoding

Encoding creates an Astrolabel chart.

```bash
astrolabel encode pictures/pillars-of-creation-sheet.jpg --out out/pillars.pdf --origin 0,512
```

In this example, the Astrolabel chart will have the cosmetic appearance
of an astronomy photograph. If no input picture is supplied, the chart
will print as a smooth gray pattern. Origin refers to the starting position
in the position code, and is optional.

The output format is typically PDF for printing. The encoder also supports
TIFF, containing CMYK color separations for commercial printing. There are
options for optimizing for RGB computer screens and monochrome printers.
The encoder includes a mechanism to label the Astrolabel chart with a caption.
Optional data payloads may be provided, as either an https link, UTF-8 text, or binary
data supplied from a file.

## Printing

1. **Print every pixel 1:1.** Printers shrink full-sheet rasters to fit
   their margins, which resamples the hatching. The small included utility
   `tools/ipp-print.sh` sends a driverless (IPP Everywhere) printer a 600
   dpi raster of just its printable area:

   ```bash
   tools/ipp-print.sh out/pillars.pdf color
   ```

   Use `gray` instead of `color` for monochrome printing. If more than one
   printer is on the network, it lists them; give the one you want after
   the PDF.
2. **Set up the printer.** Astrolabel charts look best with a well tuned
   printer. Look for and run any built in color registration and calibration
   routines, usually in the printer's menu or maintenance tool. Turn off
   color management in the printer driver, if available.
3. **Calibrate a new printer.** For best results, Astrolabel charts can
   be calibrated to a particular brand of printer. Print the calibration
   sheet. The calibration sheet can be found in the sample charts, or can
   be generated from the command line.

   ```bash
   astrolabel calibrate --out out/calibrate.pdf
   ```

   Scan it at 300 dpi or more, or photograph it flat, evenly lit and
   filling the frame, then measure the printer's tone curves and print
   with them:

   ```bash
   astrolabel calibrate --image photo.jpg --tones out/my-printer.json
   astrolabel encode picture.jpg --tones out/my-printer.json --out out/chart.pdf
   ```

   If no custom calibration is provided, Astrolabel will default to
   settings appropriate for a Brother HL-3170CDW. If you see cell
   size splotches in an Astrolabel chart, this is likely from poor
   color registration within the printer itself, which can only partly
   be compensated in software.
   
4. **Finer cells.** Charts print with 1.355 mm cells by default. For
   a finer look, with more of the picture's detail and less visible hatching,
   print 0.677 mm cells. Tone curves vary with cell size, so best practice is
   to calibrate with the same cell size you print with.

   ```bash
   astrolabel encode picture.jpg --cell-mm 0.677 --out out/chart.pdf
   ```

5. **Commercial printing.** A print shop's offset or digital press normally
   re-screens images with its own halftone, which would erase the hatching.
   Make the chart at the press's resolution as a `.tif` (for example
   `--dpi 2400 --out out/chart.tif`; cells keep their size on paper): CMYK separations,
   one 1-bit image per ink. Ask the shop to output them as is, a
   "copydot" pass-through, with no re-screening. Each press needs its own
   tone curves.

## Screens

Unlike printing, a color computer display has more precise control of color
for individual pixels. An Astrolabel chart optimized for computer displays
utilizes continuous tone with soft hatching darkening it. It should not be
printed.

```bash
astrolabel encode pictures/pillars-of-creation.jpg --screen --out screen/pillars.png --size-px 1236x2160 --origin 700,0
```

Display the chart on the screen without rescaling; rescaling blurs the
hatching and may stop it from decoding. `screen/index.html` is a small
utility to assist with this: open `screen/index.html?img=pillars.png` in
a browser and click for fullscreen.

`tools/make-charts.sh` generates the sample charts, for printing and for
computer displays:

```bash
tools/make-charts.sh target/release/astrolabel out/sample
```

It also writes a gallery at `out/sample/screen/index.html`.
`SCREEN_PX` sets the image size in pixels (default 2560x1440).

## Puzzles

<img src="docs/puzzle.png" alt="Astrolabel chart cut into nine jigsaw pieces">

Astrolabel jigsaw puzzles help demonstrate self-location. A square chart is 
cut into 3 x 3 jigsaw pieces, and scattered. One can decode them a single
piece at a time, effectively reassembling the chart and identifying where
each piece belongs in context of the whole.

```bash
astrolabel encode pictures/pillars-of-creation-square.jpg --screen --puzzle 3x3 --out screen/puzzle.png --origin 700,300
astrolabel encode pictures/pillars-of-creation-square.jpg --puzzle 3x3 --out out/pillars-puzzle.pdf --origin 540,300
```

Puzzles can demonstrate data payloads. One sample chart carries a short hyperlink, to
illustrate message extraction from any small piece of a chart. The other puzzle
carries a larger payload, the opening text of Chaucer's *Treatise on the Astrolabe*.
Like the apocryphal treasure map split between pirates, the information
can only be extracted once multiple pieces are combined.

```bash
astrolabel encode pictures/full-moon-square.jpg --puzzle 3x3 --mono-deep --origin 1100,300 --url https://is.gd/vdSKsH --out out/moon-puzzle-url.pdf
astrolabel encode pictures/pillars-of-creation-square.jpg --puzzle 3x3 --origin 540,300 --out out/pillars-puzzle-text.pdf --text "$(cat pictures/astrolabe-treatise.txt)"
```

## Decoding

The decoder (`astrolabel-core/src/chart.rs`) finds the two hatch directions in
the spectrum, fits a projective map to their phases, reads each cell's
direction, screens the mask phases and rotations, and aligns the cells
against the code by maximum likelihood. It needs about 9 decoder pixels per
cell and reads a chart in any orientation. The [white paper](docs/whitepaper.md) explains
how it works, and why the symbology is the way it is.

```bash
astrolabel decode photo.jpg
```

prints the chart cell at the photo's center, the chart's angle and scale,
and the confidence. The chart must cover the center of the photo.
`--homography` prints the map from chart cells to photo pixels. The decoder
can also extract the chart's payload, if present.

```
homography
    1.10845e1    -4.59171e0    -2.23554e3
    4.59125e0     1.10835e1    -3.99387e3
   4.61883e-8   -7.38479e-7     1.00000e0
```

## Smartphone App

**Astrolabel** for Android decodes in real time: point the phone at a chart
and it shows where you are, then paints what it sees into a larger picture
of the whole chart as you move.

The app decodes and paints with the same Rust code as the command line,
using a small JNI bridge (`astrolabel-android`); Kotlin only
runs the camera and the screen.

<img src="docs/fix-view.jpg" alt="Fix View locked on one screen puzzle piece" width="350"> &nbsp; <img src="docs/chart-view.jpg" alt="Chart View zoomed in where pieces meet" width="350">

*Left: Fix View locked on one piece of the screen puzzle. Right: Chart View,
zoomed in where the pieces meet.*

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
  double-tap to fit. The astrolabe tile, or Back, returns to the camera.

To paint the chart, the app checks the fix's homography against the frame's
own hatching, block by block, growing outward from the fix while they agree
with the code, and follows cut edges to the cell. Each pixel is blended into
the chart, weighted by how well its block agreed.

Each paint also adds the cells it painted to the payload reader. A payload
shows as a chip: 🔗 opens a web link (the chip shows its host), 📋 copies
text, and 💾 saves bytes to a file you choose (never opened by the app).
Like the paint, the evidence stays until **Clear** (and **Undo** brings it
back). Moving to another payload chart needs no Clear: a fix whose data
cells don't agree with the payload read starts a new one, and sets the old
one aside. Back on that chart, a fix or paint that agrees with it brings it
back at once, so a misjudged frame costs nothing.

Debug builds (`org.jab.astrolabe.debug`, installable beside the release)
keep a telemetry log (`files/telemetry.log`) and save both frames (long-press
the status line) and the whole chart (long-press Chart View).

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
# and the Android NDK, from Android Studio: SDK Manager → SDK Tools → NDK (Side by side)
cd android && ./gradlew assembleDebug     # runs cargo ndk first
```

## Measure

Measuring finds the position of every cell of a chart in an image.

```bash
astrolabel decode scan.png --measure measure.html
```

measures every cell of a scanned flat gray chart (`encode --out out/gray.pdf`)
and writes **Astrolabel Measure**, a plot of how far, and
which way, each cell sits from a perfect lattice fitted to them all: hue for
direction, color strength for size, a cell's numbers on hover. Name the
output `.csv` for a table instead: each cell's position `x,y` and deviation
`dx,dy` in image pixels, and its address `i,j`. The measurement's
maximum accuracy is about 0.015 px RMS at 600 dpi (0.6 µm, 1/1000 cell) and
0.02 px at 300 dpi (1.5 µm), as per `jitterbench` simulation. Remember that
measurement is only as good as the weakest link, e.g. measuring print requires
high quality imaging, and measuring imaging requires high quality print.

<img src="docs/measure-sim.jpg" alt="Astrolabel Measure: bands of cells shifted up and down" width="400">

*A simulated print with 4 µm banding down the sheet (an 11 mm sine),
scanned at 600 dpi.*

## API

`astrolabel-core` is a Rust library with no dependencies.

One call encodes a chart, as four binary bitmaps, one each for cyan,
magenta, yellow and black toner, marking every printer pixel that gets that
toner. You give it each pixel's coverage per
toner, from 0 to 1:

```rust
use astrolabel_core::{chart::{encode_chart_cmyk_tilted, TILT_DEG}, codes::CodeSet};

// A US Letter sheet at 600 dpi, 25 % black, turned 22.5°, origin (540, 512).
let codes = CodeSet::chart();
let [c, m, y, k] = encode_chart_cmyk_tilted(5100, 6600, (540, 512), TILT_DEG, &codes, &|_x, _y| [0.0, 0.0, 0.0, 0.25]);
```

`chart::color_coverage` and `chart::Tones::coverages` turn a color into
hatch coverages and apply the tone curves, as `encode` does.

One call decodes a frame:

```rust
use astrolabel_core::{codes::CodeSet, decode::{DecodeParams, Image}, chart::decode_chart};

let codes = CodeSet::chart();
let img = Image::darkness_from_rgb8(width, height, &rgb_bytes);
match decode_chart(&img, &codes, &DecodeParams::default()) {
    Ok(fix) => println!("chart cell ({:.2}, {:.2})", fix.x, fix.y),
    Err(e) => println!("no fix: {e:?}"),
}
```

The decoder reads the cells around the image center, so the chart must cover
it; `fix.x`, `fix.y` is the cell there. `Fix` also has the angle, scale and
`h`, the homography from chart cells to image pixels, which locates any
other pixel; `decode_chart_tracked` decodes faster near a previous fix.

To find every cell in an image, with its position:

```rust
use astrolabel_core::{codes::CodeSet, region::{locate_cells, Pixels}};

let (fix, cells) = locate_cells(width, height, Pixels::Rgb(&rgb_bytes), &CodeSet::chart())?;
for c in &cells {
    println!("cell ({}, {}) at pixel ({:.1}, {:.1})", c.i, c.j, c.x, c.y);
}
```

It decodes the fix, then checks the code cell by cell outward from it, and
returns the cells that agree, each with the image position of its center,
measured from its own hatching to about 1/1000 cell (see `--measure`). It 
returns only the surface the fix is on; another piece or chart
in the same image needs its own call, cropped around it.
`region::lattice_residuals` gives each cell's offset from the lattice that
best fits them all. `Pixels::Gray` is
faster than `Pixels::Rgb`; color charts read best in RGB.

## Software

```
astrolabel-core/     Rust library: code, chart encoder and decoder, region check, simulator (no dependencies)
astrolabel-cli/      `astrolabel` command: charts for paper and screens, puzzles, decode, printer check
astrolabel-live/     what the phone apps share: live decoding, the painted chart, payload tracking, measuring (internal: not published, may change any time)
astrolabel-android/  JNI bridge (cdylib) from the Android app to astrolabel-live
astrolabel-ios/      C bridge (static library) from the iPhone app to astrolabel-live
astrolabel-python/   Python package astrolabel-chart (PyO3, built with maturin from pyproject.toml)
android/            Kotlin + CameraX app
ios/                Swift app for iPhone
pictures/           source pictures for the sample charts, and their captions
screen/index.html   shows screen charts one image pixel per screen pixel
tools/              printing (ipp-print.sh), the sample charts (make-charts.sh)
```

This software publication strategy is to be as low friction and painless
as possible. The implementation language is Rust, and may be installed 
using Rust packages.

```
cargo install astrolabel
```

Python developers may utilize the Python bindings published through PyPi.
The language bindings include API calls for encode, decode, and cell
location measurements. See `astrolabel-python/README.md` for more details.
Where applicable, numpy is used for representing arrays of numbers. The
Python to Rust bindings are implemented using `maturin`

```
uv add astrolabel-chart
```

The release process of this GitHub repository is partially automated.
Sample charts are generated from a GitHub action triggered by hand.
Software builds are also produced by a GitHub action, triggered by
a version tag such as `v0.1.0`. Builds are produced for Linux, MacOS,
and Windows, along with install scripts and a Homebrew formula. This
will also kick off publication to PyPI and crates.io. A prerelease tag,
such as `v1.1.0-rc.1`, skips the Homebrew formula.
The software version is set in `[workspace.package]` in the root
`Cargo.toml`, and the git tag must match it.

To test and lint the software:

```bash
cargo test --release
cargo clippy --workspace --all-targets
cargo fmt --all --check     # rustfmt.toml: 160 columns
```

Benchmarks and tools in `astrolabel-core/examples/`, run with
`cargo run --release -p astrolabel-core --example <name>`:

* `codebench`: code lengths on simulated camera frames: fixes, confidence,
  speed, false fixes.
* `jitterbench`: position precision on simulated scans, with and without
  known jitter.
* `spreadcodes`: makes the position code's sequences.
* `scanbench`: `locate_cells` speed and lattice residuals on a real scan.

## License

Apache 2.0 (see `LICENSE`). The pictures in `pictures/` have their own licenses; see
`pictures/README.md`.
