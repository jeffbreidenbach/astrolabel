# <img src="docs/logo.svg" alt="" width="40" align="top"> Astrolabe: a self-locating halftone

A halftone that is also a 2-D position code. The picture is printed as fine
hatching; each small cell is hatched one way or the other, and that direction
is one bit of a position code. A camera that sees a few millimeters of the
print can tell exactly where on the image it is looking.

<img src="docs/chart.png" alt="A chart of the Pillars of Creation, and a 5 mm patch of it at printer resolution">

*A chart, and a 5 mm patch of it as the printer draws it: each cell is
hatched one way or the other. Picture: NASA, ESA, CSA, STScI; J. DePasquale,
A. Koekemoer, A. Pagan (STScI), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).*

## Sample charts

**[Download the sample charts](https://github.com/jeffbreidenbach/astrolabe/releases/download/sample-charts/astrolabe-sample-charts.pdf)**: one PDF (9 MB), a chart on each
US Letter page, and a sheet to calibrate your printer. Print the pages you want **at Actual size (100 %)**, not
"Fit to page", on a laser printer.

| 1 | 2 | 3 | 4 | 5 | 6 |
|---|---|---|---|---|---|
| <img src="docs/charts/page-1.jpg" alt="The Pillars of Creation chart" width="120"> | <img src="docs/charts/page-2.jpg" alt="The full Moon chart" width="120"> | <img src="docs/charts/page-3.jpg" alt="The Pillars as nine puzzle pieces" width="120"> | <img src="docs/charts/page-4.jpg" alt="The Moon as nine puzzle pieces" width="120"> | <img src="docs/charts/page-5.jpg" alt="A flat gray chart" width="120"> | <img src="docs/charts/page-6.jpg" alt="The printer calibration sheet" width="120"> |
| Pillars of Creation, color | full Moon, gray | Pillars puzzle | Moon puzzle | flat gray: easiest to print and decode | printer calibration (see Printing) |

To make charts of your own pictures, see Printing below and
`examples/README.md`.

## Version

This is **Astrolabe symbology 0.1**: the cells, hatching and position code
together. It is not final: until 1.0, a new version may not read charts
printed under an older one. While each chart records its version in electronic
metadata, `astrolabe --version` shows the software and symbology versions.

## Hatches

* **Hatching.** Hatch strokes are drawn 8 px apart in 16 × 16 px cells,
  printed 1.355 mm across by default (0.677 mm for a finer look; see
  Printing). Each cell's strokes run one of two directions,
  at right angles to each other. The direction is the cell's bit, 0 or 1.
* **Tone.** Hatch stroke width carries the tone, from 12.5 % (one pixel per
  row, the thinnest unbroken hatch stroke) to 75 % (two white pixels per row
  between hatch strokes). With color, every toner hatches in the same
  places, each as wide as its own coverage; where no toner reaches the
  floor, yellow hatching lifts it there. In dark colors cyan, magenta and
  yellow may fill the gaps between black hatch strokes; black hatch strokes
  stay darker than any two colored toners, so the camera still reads them.
* **Tone curves.** Hatching looks lighter than its coverage. For example
  a 50 % black Astrolabe chart looks like a native halftone of 44 %. So each
  toner color goes through a curve calibrated for the printer.
* **Turn.** By default, the hatching runs at 22.5° and 112.5° and the picture
  stays square to it. At other angles a Brother HL-3170CDW draws one
  direction thicker than the other, probably from its laser's alignment,
  blotching the chart. The turn is not part of the symbology and the
  decoder reads any angle.

  <img src="docs/hatching.png" alt="One cell of hatching, turned 22.5°, at printer pixels" width="260">

## Position Code

One bit per cell, `h(i, j) = hx[i] ⊕ hy[j] ⊕ mask`, from 2-bit interleaved
sequences of 2048 symbols and a 32 × 32 mask that breaks up visible plaid.
Every window of 10 symbols and every window's complement differ in at least
2 bits, so about 13 cells along each axis fix an address. Addresses repeat
every 2048 cells (about 2.8 m with 1.355 mm cells) each way, therefore multiple charts
can be spatially separated by using a different origin.

Why 2048? A longer code gives more room, but more places for a misread to
match by chance. Size 2048 covers about 18 sheets of US Letter paper. In
simulation, size 4096 decoded 25 % slower, with lower confidence, and made about
20 times as many false fixes on frames of a chart made with another code,
Size 1024 gained nothing over 2048.

```
0 0 1 1 1 1 1 1 0 0 0 1
0 0 1 1 0 1 1 1 1 1 1 0
0 0 0 0 0 0 1 0 1 1 1 1
1 0 0 1 0 0 1 0 0 1 1 1
1 1 1 0 0 1 1 0 1 1 0 1
0 1 1 1 1 0 1 0 0 0 1 1
1 0 0 1 1 1 1 1 0 0 0 0
1 0 1 0 1 1 1 1 0 1 0 0
1 1 0 0 1 0 1 1 1 1 0 1
0 0 1 0 1 0 1 1 1 1 0 0
0 0 1 0 1 1 0 1 1 0 0 1
0 1 1 1 0 0 1 1 0 0 0 0
```

### Payload (experimental)

A chart can also carry a message: a link, text, or bytes. The position code
stays in every chart; a payload changes some of its bits, in one of two
layouts, and the decoder reads the changes against the code. The sparsest
layout that carries the message is printed, so a chart moves gracefully
from pure position to payload bearing.

* **Flips.** Cells are grouped by address into blocks of 8, 16, 32 or 64
  (4 × 2, 4 × 4, 8 × 4 or 8 × 8). Exactly one cell in each block is
  flipped, and which one is a symbol of 3 to 6 bits. Every cell still
  serves the position code, which loses a share 2/cells of its strength: a
  quarter at one flip in 8, a thirty-second at one in 64. Flipping more
  than one cell in 8 costs first fixes dearly (in simulation, 1 in 4 lost
  half of them).
* **Data cells.** Past the densest flips, cells split into address cells
  and data cells. Address cells, where (j − 3i) mod 8 is 0 or 3, are a
  quarter of all cells and hold the position code alone. Each row and each
  column has address cells of both parities, so each reads both bits of
  its interleaved symbol, and the pattern repeats along (1, 3), so a fix's
  mask phase leaves only 8 placements of it. Windows of address cells stay
  as far apart as on a random quarter of the cells. The other three
  quarters are data cells: each holds its position bit XOR one bit of the
  message's code.
* **Equations.** A block's symbol, or a data cell's bit, is a parity of the
  whole message, with pseudo-random vectors seeded by address and layout,
  then scrambled. Every part of the chart carries equations about the
  whole message, so any large enough view reads it, and views add up: scan
  more of the chart, and a longer message comes together. Equations follow
  address, not paper, so a puzzle's pieces add up unassembled.
* **Nothing else is printed.** No header, length or layout marker: the
  decoder infers the layout (or that there is no payload) by likelihood,
  and the message length by search.
* **Message.** Its type, its contents and a CRC-16. Types are, in order,
  link, bytes, text and MIME; as Elias gamma codes they take 1, 3, 3 and 5
  bits. A link is a scheme prefix (`https://`, `https://www.`, …; 4 bits)
  and 6-bit symbols, upper case by a shift symbol; bytes have no stated
  meaning; text is UTF-8; MIME is bytes with a type such as `text/vcard`.
  Counts are Elias gamma codes too, so no length is out of range. A link
  of `bit.ly/` and 7 characters is 132 bits.
* **Capacity.** The decoder reads a k-bit message from about 1.25k
  equations of the cells it keeps; a frame keeps about three quarters of a
  view, so a layout is planned for 1.7k equations over the view that must
  read it. A block gives 3 to 6 equations, a data cell 1. A 132-bit link
  needs a 25-cell view at one flip in 8, or an 18-cell view of data cells;
  a 248-bit link 34 or 24. A US Letter sheet of data cells, some 29,000
  cells, holds about 1.6 kB.
* **Reading.** The payload is read from every cell where the fix holds,
  checked against the position code as for the app's Chart View, not only
  from the decode window. Each frame's reads are calibrated on their own
  (on address cells, for data cells), since motion blur can fade one hatch
  direction. Until the payload is read, a chart with data cells fixes from
  its address cells alone. From then on the decoder expects the code as
  printed, every cell serves the fix, and the fix is stronger than on a
  chart with no payload.

## Encoding

Encoding creates an Astrolabe chart.

```bash
astrolabe encode examples/pillars-of-creation-sheet.jpg --out out/pillars.pdf --origin 0,512
```

`--out` writes the format its extension names, and may be
repeated. A PDF carries metadata giving the chart's origin, turn and size,
and holds every device pixel as a solid RGB color (or, with `--mono`, a
black image mask) so the printer has nothing to re-screen. A `.png` is
full resolution. A `.tif` holds CMYK separations for commercial printing. Without a picture, `encode --out out/gray.pdf`
makes a flat gray chart in black toner, every hatch stroke 2 px wide
(25 %, or `--gray`), the easiest to print and decode. A caption
(`<picture>.caption.txt` or `--caption`) goes in the metadata and under
the printed chart. Run `astrolabe` alone for every option.

`--url`, `--text` or `--data <file>` (with `--mime <type>`, such as
`text/vcard`) prints a payload. `--payload-view <n>` is the side, in cells,
of the square view that must read it (default 28: the decode window);
`encode` picks the sparsest layout (flips, then data cells) that fits
the message in that view, or says it does not fit.

## Printing

1. **Print every pixel 1:1.** Printers shrink full-sheet rasters to fit
   their margins, which resamples the hatching. `tools/ipp-print.sh` sends a
   driverless (IPP Everywhere) printer a 600 dpi raster of just its
   printable area:

   ```bash
   tools/ipp-print.sh out/pillars.pdf color
   ```

   Use `gray` for `--mono` charts. It finds the printer with `ippfind`; with
   more than one on the network, give its address after the PDF
   (`ippfind` lists them).
2. **Set up the printer.** Run its color registration and calibration
   routines, if it has them (usually in its menu or maintenance tool), and
   turn off color management in the driver.
3. **Calibrate a new printer.** Print the calibration sheet (page 6 of the
   sample charts, or make it):

   ```bash
   astrolabe calibrate --out out/calibrate.pdf
   ```

   Scan it at 300 dpi or more, or photograph it flat, evenly lit and
   filling the frame, then measure the printer's tone curves and print
   with them:

   ```bash
   astrolabe calibrate --image photo.jpg --tones out/my-printer.json
   astrolabe encode picture.jpg --tones out/my-printer.json --out out/chart.pdf
   ```

   Calibration prints should match the `turn` and `cell-mm` you plan to
   use, as this affects the tone curve. If no tone curve is provided,
   Astrolabe will default to settings appropriate for a Brother HL-3170CDW.
   If you see cell size splotches in an Astrolabe chart, this is likely
   from poor color registration within the printer itself, which can
   only partly be compensated here (mixes of toners are sent as the colors
   they make on paper, so the printer runs them up to the black lines).
   
4. **Finer cells.** Charts print with 1.355 mm cells by default, which an
   ordinary phone decodes even in an unsteady hand. For a finer look, with
   more of the picture's detail and less visible hatching, print 0.677 mm
   cells:

   ```bash
   astrolabe encode picture.jpg --cell-mm 0.677 --out out/chart.pdf
   ```

   These decode best with a good phone held steady. The built-in Brother
   tones cover both sizes; for another printer, calibrate at the size you
   print (`astrolabe calibrate --cell-mm 0.677 --out out/calibrate.pdf`).

5. **Commercial printing.** A print shop's offset or digital press normally
   re-screens images with its own halftone, which would erase the hatching.
   Make the chart at the press's resolution as a `.tif` (for example
   `--dpi 2400 --out out/chart.tif`; cells keep their size on paper): CMYK separations,
   one 1-bit image per ink. Ask the shop to output them as is, a
   "copydot" pass-through, with no re-screening. Each press needs its own
   tone curves.

## Screens

Unlike printing, a color computer display has precise control of color for every pixel.
An Astrolabe Chart optimized for displays is the picture in continuous tone with soft 
hatching darkening it.

```bash
astrolabe encode examples/pillars-of-creation.jpg --screen --out screen/pillars.png --size-px 1236x2160 --origin 700,0
```

Display the image on the screen without rescaling; rescaling blurs the
hatching and may stop it from decoding. `screen/view.html` does this: serve `screen/`
over http (`python3 -m http.server`) and open `view.html?img=pillars.png`.
Click for fullscreen.

## Puzzles

<img src="docs/puzzle.png" alt="A chart cut into nine jigsaw pieces, scattered on a black screen">

`encode --puzzle 3x3` makes a test puzzle to demonstrate self-location: a
square chart cut into 3 x 3 jigsaw pieces and scattered. Puzzles are printed,
or shown on a black screen with `--screen`.
The chart keeps the picture's shape; `examples/` has square crops of
both pictures for puzzles.

```bash
astrolabe encode examples/pillars-of-creation-square.jpg --screen --puzzle 3x3 --out screen/puzzle.png --origin 700,300
astrolabe encode examples/pillars-of-creation-square.jpg --puzzle 3x3 --out out/pillars-puzzle.pdf --origin 540,300
```

Two puzzles carry payloads. A printed piece is about 38 cells across plus
its tabs, some 1,500 cells. The link (248 bits) needs a 34-cell view, about
1,150 cells, so any one piece carries it. The text, the opening of Chaucer's
*Treatise on the Astrolabe* (1016 bits), needs a 68-cell view: three or four
of the nine pieces.

```bash
astrolabe encode examples/full-moon-square.jpg --puzzle 3x3 --mono-deep --origin 1100,300 --url https://github.com/jeffbreidenbach/astrolabe --payload-view 34 --out out/moon-puzzle-url.pdf
astrolabe encode examples/pillars-of-creation-square.jpg --puzzle 3x3 --origin 540,300 --payload-view 68 --out out/pillars-puzzle-text.pdf --text "Lyte Lowys my sone, I aperceyve wel by certeyne evidences thyn abilite to lerne sciences touching nombres and proporciouns."
```

## Decoding

The decoder (`astrolabe-core/src/chart.rs`) finds the two hatch directions in
the spectrum, fits a projective map to their phases, reads each cell's
direction, screens the mask phases and rotations, and aligns the cells
against the code by maximum likelihood. It needs about 9 decoder pixels per
cell and reads a chart in any orientation.

```bash
astrolabe decode photo.jpg
```

prints the chart cell at the photo's center, the chart's angle and scale,
and the confidence. The chart must cover the center of the photo.
`--homography` also prints the map from chart cells to photo pixels (pixel
centers at integers), and
`--mask mask.png` writes a mask, white where the fix holds. A payload
prints as `payload: …`; `--payload-out <file>` writes its text or bytes.

```
homography
    1.10845e1    -4.59171e0    -2.23554e3
    4.59125e0     1.10835e1    -3.99387e3
   4.61883e-8   -7.38479e-7     1.00000e0
```

<img src="docs/mask.png" alt="A mask: one puzzle piece in white" width="300">

*The mask for the screen puzzle above: the fix holds on one piece.*

## Smartphone App

**Astrolabe** for Android decodes in real time: point the phone at a chart
and it shows where you are, then paints what it sees into a picture of the
whole chart as you move.

The app decodes and paints with the same Rust code as the command line,
built into it through a small JNI bridge (`astrolabe-android`); Kotlin only
runs the camera and the screen. One decoder means the app and `astrolabe`
always read the same symbology.

<img src="docs/fix-view.jpg" alt="Fix View locked on one screen puzzle piece" width="350"> &nbsp; <img src="docs/chart-view.jpg" alt="Chart View zoomed in where pieces meet" width="350">

*Left: Fix View locked on one piece of the screen puzzle. Right: Chart View,
zoomed in where the pieces meet.*

* **Fix View** shows the camera with a small crosshair. Aim at a chart:
  once a fix is accepted the status line says *Locked* with the cell under
  the crosshair, and the view is painted into Chart View, whose thumbnail
  sits in the corner; tap it to open it. Too close, and the view holds too
  few cells to fix.
* **Chart View** pans, zooms and turns (two fingers); double-tap to fit. The
  astrolabe tile, or Back, returns to Fix View. **Clear** empties the chart
  and turns into **Undo** until you go back.

To paint the chart, the app checks the fix's homography against the frame's
own hatching, block by block, growing outward from the fix while they agree
with the code, and follows cut edges to the cell. Each pixel is blended into
the chart, weighted by how well its block agreed.

Each paint also adds the cells it painted to the payload reader. A payload
shows as a chip: 🔗 opens a link, 📋 copies text. Like the paint, the
evidence stays until **Clear** (and **Undo** brings it back). It is grouped
by chart: cells within about 80 cells of each other belong together, so a
puzzle's pieces join up in any order, while other charts, printed at other
origins, stay apart.

Debug builds (`org.jab.astrolabe.debug`, installable beside the release)
keep a telemetry log (`files/telemetry.log`) and save frames (long-press the
status line) and the whole chart (long-press Chart View).

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
# and the Android NDK, from Android Studio: SDK Manager → SDK Tools → NDK (Side by side)
cd android && ./gradlew assembleDebug     # runs cargo ndk first
```

## Measure

Measuring finds the position of every cell of a chart in an image.

```bash
astrolabe decode scan.png --measure measure.html
```

measures every cell of a scanned flat gray chart (`encode --out out/gray.pdf`) and writes **Astrolabe Measure**, a plot of how far, and
which way, each cell sits from a perfect lattice fitted to them all: hue for
direction, color strength for size, a cell's numbers on hover. Name the
output `.csv` for a table instead: each cell's position `x,y` and deviation
`dx,dy` in image pixels, and its address `i,j`. In simulation the measurement's accuracy is about 0.015 px RMS 
at 600 dpi (0.6 µm, 1/1000 cell) and 0.02 px at 300 dpi (1.5 µm), as per
`jitterbench` simulation. Remember that measurement is only as good as the
weakest link, e.g. measuring print requires high quality imaging, and 
measuring imaging reqires high quality print.

<img src="docs/cells-plot.jpg" alt="Astrolabe Measure: bands of cells shifted up and down" width="400">

*A simulated print with 4 µm banding down the sheet (an 11 mm sine),
scanned at 600 dpi.*

## API

`astrolabe-core` is a Rust library with no dependencies.

One call encodes a chart, as four binary bitmaps, one each for cyan,
magenta, yellow and black toner, marking every printer pixel that gets that
toner. You give it each pixel's coverage per
toner, from 0 to 1:

```rust
use astrolabe_core::{chart::{encode_chart_cmyk_tilted, TILT_DEG}, codes::CodeSet};

// A US Letter sheet at 600 dpi, 25 % black, turned 22.5°, origin (540, 512).
let codes = CodeSet::chart();
let [c, m, y, k] = encode_chart_cmyk_tilted(5100, 6600, (540, 512), TILT_DEG, &codes, &|_x, _y| [0.0, 0.0, 0.0, 0.25]);
```

`chart::color_coverage` and `chart::Tones::coverages` turn a color into
hatch coverages and apply the tone curves, as `encode` does.

One call decodes a frame:

```rust
use astrolabe_core::{codes::CodeSet, decode::{DecodeParams, Image}, chart::decode_chart};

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
use astrolabe_core::{codes::CodeSet, region::{locate_cells, Pixels}};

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
astrolabe-core/     Rust library: code, chart encoder and decoder, region check, simulator (no dependencies)
astrolabe-cli/      `astrolabe` command: charts for paper and screens, puzzles, decode, printer check
astrolabe-android/  JNI bridge (cdylib) and the store behind the app's Chart View
astrolabe-python/   Python package astrolabe-chart (PyO3, built with maturin from pyproject.toml)
android/            Kotlin + CameraX app
examples/           example pictures and their captions
screen/view.html    shows a screen chart one image pixel per screen pixel
tools/              printing (ipp-print.sh), the sample charts (make-charts.sh)
```

Install the `astrolabe` command with `cargo install --path astrolabe-cli`.
`pip install .` installs the Python package, with the same command;
`astrolabe-python/README.md` shows its API (`encode`, `decode`,
`locate_cells`, `lattice_residuals`, over numpy arrays). Its tests:
`maturin develop --release && pytest`.

A version tag (`v0.1.0`) builds the `astrolabe` command for Linux, macOS
and Windows on GitHub Releases, with install scripts and a Homebrew formula
(`dist-workspace.toml`, made with `cargo-dist`), and builds the Python
package, publishing it to PyPI once the repository variable `PYPI_PUBLISH`
is `true`. A prerelease tag (`v0.1.0-alpha.1`) makes a prerelease and skips
Homebrew. The version is set in one place, `[workspace.package]` in the root
`Cargo.toml`, and the tag must match it. The sample charts don't wait for a version: the
**charts** workflow, run by hand from GitHub's Actions tab, makes them
(`tools/make-charts.sh`) and publishes the PDF as the release **Sample
Astrolabe Charts**, replacing the last one at the same link. The previews
in `docs/charts/` come from the same script; copy them in when the charts
change.

Test and lint:

```bash
cargo test --release
cargo clippy --workspace --all-targets
cargo fmt --all --check     # rustfmt.toml: 160 columns
```

Benchmarks in `astrolabe-core/examples/`, run with
`cargo run --release -p astrolabe-core --example <name>`:

* `codebench`: code lengths on simulated camera frames: fixes, confidence,
  speed, false fixes.
* `jitterbench`: position precision on simulated scans, with and without
  known jitter.
* `scanbench`: `locate_cells` speed and lattice residuals on a real scan.

## Acknowledgments

Inspired by Xerox PARC's DataGlyph address carpets. Astrolabe is an
independently developed symbology, unaffiliated with Xerox or PARC.

## License

Apache 2.0 (see `LICENSE`). The example pictures have their own licenses; see
`examples/README.md`.
