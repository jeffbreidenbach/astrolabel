# <img src="docs/logo.svg" alt="" width="40" align="top"> Astrolabel: a self-locating halftone

A halftone that is also a 2-D position code. The picture is printed as fine
hatching; each small cell is hatched one way or the other, and that direction
is one bit of a position code. A camera that sees a few millimeters of the
print can tell exactly where on the image it is looking.

<img src="docs/chart.png" alt="A chart of the Pillars of Creation, and a 5 mm patch of it at printer resolution">

*A chart, and a 5 mm patch of it as the printer draws it: each cell is
hatched one way or the other. Picture: NASA, ESA, CSA, STScI; J. DePasquale,
A. Koekemoer, A. Pagan (STScI), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).*

## Sample charts

**[Download the sample charts](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/astrolabel-sample-charts.pdf)**: one PDF (9 MB), a chart on each
US Letter page, and a sheet to calibrate your printer. Print the pages you want **at Actual size (100 %)**, not
"Fit to page", on a laser printer.

| 1 | 2 | 3 | 4 | 5 | 6 |
|---|---|---|---|---|---|
| <img src="docs/charts/page-1.jpg" alt="The Pillars of Creation chart" width="120"> | <img src="docs/charts/page-2.jpg" alt="The full Moon chart" width="120"> | <img src="docs/charts/page-3.jpg" alt="The Pillars as nine puzzle pieces" width="120"> | <img src="docs/charts/page-4.jpg" alt="The Moon as nine puzzle pieces" width="120"> | <img src="docs/charts/page-5.jpg" alt="A flat gray chart" width="120"> | <img src="docs/charts/page-6.jpg" alt="The printer calibration sheet" width="120"> |
| Pillars of Creation, color | full Moon, gray | Pillars puzzle | Moon puzzle | flat gray: easiest to print and decode | printer calibration (see Printing) |

To make charts of your own pictures, see Printing below and
`pictures/README.md`.

## Version

This is **Astrolabel symbology 0.2**: the cells, hatching and position code
together. It is not final: until 1.0, a new version may not read charts
printed under an older one. While each chart records its version in electronic
metadata, `astrolabel --version` shows the software and symbology versions.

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
  a 50 % black Astrolabel chart looks like a native halftone of 44 %. So each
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

The sequences and the 32 × 32 mask are in `astrolabel-core/src/codes.txt`.
The mask breaks up the plaid the sequences alone would print, and tells the
decoder the address modulo 32. Private symbology experiments should use the 
private mask. Official decoders should find no fix on such charts, reducing 
the possibility of confusion with Astrolabel charts.

```bash
cargo build --release -p astrolabel-cli --features private
cd android && ./gradlew assembleDebug -Pprivate
```

Why size 2048? A longer code gives more room, but more places for a misread to
match by chance. With 1.355 mm cells, size 2048 covers about 140 sheets of
US Letter paper. In simulation, size 4096 decoded 25 % slower, with lower confidence, and made about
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

## Payload

A chart can optionally carry a message: a link, text, or bytes. Its cells
split into address cells, which keep the position code, and data cells,
which carry the message; the decoder reads the data cells against the code.
Just like we can fix a position from examining a small portion of an Astrolabel
chart, the payload message can be similarly obtained if sufficiently small.

* **Address cells.** Cells where (j − 3i) mod 8 is 0 or 3, a quarter of
  all cells, hold the position code alone. Each row and each column has
  address cells of both parities, so each reads both bits of its
  interleaved symbol, and the pattern repeats along (1, 3), so a fix's
  mask phase leaves only 8 placements of it. Windows of address cells stay
  as far apart as on a random quarter of the cells.

  ```
  0 · · · · · · 1 0 · · ·
  · · 1 1 · · · · · · 1 0
  · · · · · 0 1 · · · · ·
  1 0 · · · · · · 0 1 · ·
  · · · 0 0 · · · · · · 1
  · · · · · · 1 0 · · · ·
  · 0 0 · · · · · · 0 0 ·
  · · · · 1 1 · · · · · ·
  1 · · · · · · 1 1 · · ·
  · · 1 0 · · · · · · 0 0
  · · · · · 1 0 · · · · ·
  0 1 · · · · · · 0 0 · ·
  ```
  
* **Data cells.** The other three quarters each hold the position bit XOR
  the parity of a few message bits, which the cell's address chooses (a
  sparse code, as in Raptor codes), then scrambled. The message is padded
  with zeros to a span, one of 32 lengths per octave, and followed by a
  few parities of its own bits. Every part of the chart carries equations
  about the whole message, so any large enough view reads it, and views
  add up: scan more of the chart, and a longer message comes together.
  Short messages are solved by elimination, long ones by belief propagation,
  in linear time with cell count.
* **Nothing else is printed.** No header, length or marker: the decoder
  decides by likelihood whether the data cells carry a payload, and finds
  the span by search.

* **Capacity.** One equation per data cell. The decoder reads a k-bit
  message from about 1.25k equations of the cells it keeps; a frame keeps
  about three quarters of a view, so a message is planned for 1.7k
  equations over the view that must read it. A 115-bit link needs a
  17-cell view, a 245-bit link a 24-cell view. A US Letter sheet, some
  29,000 cells, holds about 1.6 kB.


* **Message.** 
  A message is these fields in order, then zeros to its span. A number is
  the Elias gamma code of n + 1, most significant bit first:
  2⌊log2(n + 1)⌋ + 1 bits, so no count has an upper limit. Other fields are
  written least significant bit first.

  | Field | Bits | Value |
  |---|---|---|
  | type | gamma | 0 link (`1`), 1 bytes (`010`), 2 text (`011`) |
  | body | | by type, below |
  | CRC | 16 | CRC-16/CCITT-FALSE (polynomial 0x1021, initial 0xFFFF) of all bits before it |

  | Type | Field | Bits | Value |
  |---|---|---|---|
  | link | count | gamma | number of characters after `https://` |
  | | pairs | 13 each | two characters, 85 × first + second; 7225–8191 unused |
  | | last | 7 | when the count is odd, the last character; 85–127 unused |
  | bytes | count | gamma | number of bytes |
  | | bytes | 8 each | no stated meaning; common formats (PNG, JPEG, PDF) name themselves in their first bytes |
  | text | count | gamma | number of bytes |
  | | bytes | 8 each | UTF-8, which also carries vCards and calendar events |

  | Characters | Values |
  |---|---|
  | `a`–`z` | 0–25 |
  | `A`–`Z` | 26–51 |
  | `0`–`9` | 52–61 |
  | `-._~/?=&#%:@+!$,;*()'[]` | 62–84 |

  A link is https only, and holds only the characters RFC 3986 allows,
  which are exactly the 85 above. The encoder refuses any other link, and
  the decoder rejects a message holding an unused value. Percent-encode
  other characters and write a non-ASCII host name in its `xn--` form. So
  no other scheme, and no space, control, non-ASCII or look-alike
  character, can make a link show one thing and open another. Other
  links (`mailto:`, `tel:`) go in as text.

  Example: the link `https://bit.ly/4AhJ2S1` takes 115 bits.

  | Field | Bits | Value |
  |---|---|---|
  | type | 1 | `1`: link |
  | count | 7 | 14: `bit.ly/4AhJ2S1` |
  | pairs | 91 | 7 × 13 |
  | CRC | 16 | |
  | total | 115 | |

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
also options for optimizing for RGB computer screens and monochrome printers.
The encoder includes a mechanism to label the Astrolabel chart with a caption.
Optional data payloads may be provided, as either an https link, UTF-8 text, or binary
data supplied from a file.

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
   
4. **Finer cells.** Charts print with 1.355 mm cells by default, which an
   ordinary phone decodes even in an unsteady hand. For a finer look, with
   more of the picture's detail and less visible hatching, print 0.677 mm
   cells. For best results, calibrate with the same cell size you print with.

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

Unlike printing, a color computer display has precise control of color for every pixel.
An Astrolabel Chart optimized for displays is the picture in continuous tone with soft 
hatching darkening it.

```bash
astrolabel encode pictures/pillars-of-creation.jpg --screen --out screen/pillars.png --size-px 1236x2160 --origin 700,0
```

Display the image on the screen without rescaling; rescaling blurs the
hatching and may stop it from decoding. `screen/view.html` does this: open
`screen/view.html?img=pillars.png` in a browser and click for fullscreen.

To test the app on paper and on a screen side by side,

```bash
tools/make-charts.sh target/release/astrolabel out/sample
```

writes the sample charts' PDF and the same five charts for screens, at the
same addresses, with a gallery: open `out/sample/screen/index.html`. Left and
Right switch charts, a drag pans, a click goes fullscreen. `SCREEN_PX`
sets the image size (default 2560x1440).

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

Puzzles can also demonstrate data payloads. One carries a short hyperlink, to illustrate
message extraction from any small piece of an Astrolabel Chart. The other
carries as much as it can hold, the opening of Chaucer's *Treatise on the Astrolabe*
(2,700 bits). Like the apocryphal treasure map split between pirates, the information
can only be extracted once all nine pieces are combined. The sample charts carry both.

```bash
astrolabel encode pictures/full-moon-square.jpg --puzzle 3x3 --mono-deep --origin 1100,300 --url https://bit.ly/4AhJ2S1 --out out/moon-puzzle-url.pdf
astrolabel encode pictures/pillars-of-creation-square.jpg --puzzle 3x3 --origin 540,300 --out out/pillars-puzzle-text.pdf --text "$(cat pictures/astrolabe-treatise.txt)"
```

## Decoding

The decoder (`astrolabel-core/src/chart.rs`) finds the two hatch directions in
the spectrum, fits a projective map to their phases, reads each cell's
direction, screens the mask phases and rotations, and aligns the cells
against the code by maximum likelihood. It needs about 9 decoder pixels per
cell and reads a chart in any orientation.

```bash
astrolabel decode photo.jpg
```

prints the chart cell at the photo's center, the chart's angle and scale,
and the confidence. The chart must cover the center of the photo.
`--homography` also prints the map from chart cells to photo pixels (pixel
centers at integers), and
`--mask mask.png` writes a mask, white where the fix holds. A payload
prints as `payload: …`; `--data <file>` writes its link, text or bytes.

```
homography
    1.10845e1    -4.59171e0    -2.23554e3
    4.59125e0     1.10835e1    -3.99387e3
   4.61883e-8   -7.38479e-7     1.00000e0
```

<img src="docs/mask.png" alt="A mask: one puzzle piece in white" width="300">

*The mask for the screen puzzle above: the fix holds on one piece.*

## Smartphone App

**Astrolabel** for Android decodes in real time: point the phone at a chart
and it shows where you are, then paints what it sees into a picture of the
whole chart as you move.

The app decodes and paints with the same Rust code as the command line,
built into it through a small JNI bridge (`astrolabel-android`); Kotlin only
runs the camera and the screen. One decoder means the app and `astrolabel`
always read the same symbology.

<img src="docs/fix-view.jpg" alt="Fix View locked on one screen puzzle piece" width="350"> &nbsp; <img src="docs/chart-view.jpg" alt="Chart View zoomed in where pieces meet" width="350">

*Left: Fix View locked on one piece of the screen puzzle. Right: Chart View,
zoomed in where the pieces meet.*

* **Fix View** shows the camera with a small crosshair, framed as a
  photo is (4:3, all of it). Aim at a chart: once a fix is accepted the
  status line says *Locked* with the cell under the crosshair, and the
  view is painted into Chart View, whose thumbnail sits in the corner;
  tap it to open it. Too close, and the view holds too few cells to fix.
  **Clear**, beside the thumbnail, empties the chart and drops the
  payload, as when moving to another chart; it turns into **Undo** until
  the next paint lands. The **⋮** menu holds **Overlay** (the chart drawn
  over the camera) and **About** (the version, and a link to the sample
  charts).
* The **shutter** takes a full-resolution photo and measures it: each
  cell's deviation from the projective lattice that best fits all the
  cells in it, plotted over the photo (darkened) with hue as the
  direction and color strength as the size, as in the plot of
  `astrolabel decode --measure`. The color wheel shows the deviation at
  full color, set with the slider under it. The status line gives the
  cell count and the RMS deviation, in px and as a fraction of a cell.
  Lens distortion shows as a smooth radial pattern: the lattice absorbs
  tilt, not distortion.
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
back). It is grouped by chart: cells within about 80 cells of
each other belong together, so a puzzle's pieces join up in any order,
while other charts, printed at other origins, stay apart.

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
astrolabel decode scan.png --measure measure.html
```

measures every cell of a scanned flat gray chart (`encode --out out/gray.pdf`) and writes **Astrolabel Measure**, a plot of how far, and
which way, each cell sits from a perfect lattice fitted to them all: hue for
direction, color strength for size, a cell's numbers on hover. Name the
output `.csv` for a table instead: each cell's position `x,y` and deviation
`dx,dy` in image pixels, and its address `i,j`. In simulation the measurement's accuracy is about 0.015 px RMS 
at 600 dpi (0.6 µm, 1/1000 cell) and 0.02 px at 300 dpi (1.5 µm), as per
`jitterbench` simulation. Remember that measurement is only as good as the
weakest link, e.g. measuring print requires high quality imaging, and 
measuring imaging requires high quality print.

<img src="docs/measure-phone.jpg" alt="A measured photo in the app: a smooth swirl of color across 26,345 cells" width="600">

*A flat gray chart drawn on a color computer display, photographed with a
smartphone (Pixel 8a, 4032 × 3024) and measured on the phone: 26,345 cells,
RMS 2.7 px. The lens distortion is clearly visible: the lattice fitted to
the whole photo absorbs tilt, not the lens, so the colors sweep smoothly
from center to edge.*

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
astrolabel-android/  JNI bridge (cdylib) and the store behind the app's Chart View
astrolabel-python/   Python package astrolabel-chart (PyO3, built with maturin from pyproject.toml)
android/            Kotlin + CameraX app
pictures/           source pictures for the sample charts, and their captions
screen/view.html    shows a screen chart one image pixel per screen pixel
screen/index.html   the same for the sample charts' screen copies, as a gallery
tools/              printing (ipp-print.sh), the sample charts (make-charts.sh)
```

This software publication strategy is to be as low friction and painless
as possible. The implementation language is Rust, and may be installed 
using Rust packages.

```
cargo install --path astrolabel-cli
```

Python developers may utilize the Python bindings published through PyPi.
The language bindings include API calls for encode, decode, and cell
location measurements. See `astolabel-python/README.md` for more details.
Where applicable, numpy is used for representing arrays of numbers. The
Python to Rust bindings are implemented using `maturin`

```
pip install astrolabel-chart
```

The release process of this GitHub repository is partially automated.
Sample charts are generated from a GitHub action triggered by hand.
Software builds are also produced by a GitHub action, triggered by
a version tag such as `v0.1.0`. Builds are produced for Linux, MacOS,
and Windows, along with install scripts and a Homebrew formula. This
will also kick of publication to PyPi. If a prerelease tag is supplied
such as `v0.1.0-alpha.1`, some of the publication steps are skipped.
The software version is set in one place, `[workspace.package]` in 
the root `Cargo.toml`, and the git tag must match it.

To test and lint the software:

```bash
cargo test --release
cargo clippy --workspace --all-targets
cargo fmt --all --check     # rustfmt.toml: 160 columns
```

Benchmarks in `astrolabel-core/examples/`, run with
`cargo run --release -p astrolabel-core --example <name>`:

* `codebench`: code lengths on simulated camera frames: fixes, confidence,
  speed, false fixes.
* `jitterbench`: position precision on simulated scans, with and without
  known jitter.
* `scanbench`: `locate_cells` speed and lattice residuals on a real scan.

## License

Apache 2.0 (see `LICENSE`). The pictures in `pictures/` have their own licenses; see
`pictures/README.md`.
