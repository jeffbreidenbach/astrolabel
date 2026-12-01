# Astrolabe: a self-locating halftone

A color halftone screen that is also a 2-D position code. Every halftone
dot carries two bits through **where** it sits in its cell; the picture's tone
is carried by **how much** toner the dot has. A phone camera that sees a few
millimeters of the print can tell exactly where on the page it is looking.

Vocabulary: a printed pattern is a **chart**; positions on it are **chart
coordinates**, in **cells**; one decoded reading is a **fix**. Every chart
occupies its own region of a shared **address space**, set by its origin.

<img src="docs/puzzle.png" alt="The picture cut into a nine-piece jigsaw puzzle on a laptop screen">

*The picture, halftoned and cut into a nine-piece jigsaw puzzle on a laptop
screen, with the pieces moved and turned out of order. The phone looks at one
piece at a time.*

<img src="docs/chart.png" alt="A chart rebuilt by the phone from the nine-piece jigsaw puzzle">

*The chart rebuilt by the Android app. From each piece's own dots, the phone
read where it belongs and painted it into place. Picture: NASA, ESA, CSA, STScI; J. DePasquale, A. Koekemoer,
A. Pagan (STScI), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).*

```
astrolabe-core/     Rust library: codes, encoder, decoder, region check, simulator (no dependencies)
astrolabe-cli/      `astrolabe` command: encode pictures, screen charts, puzzles, decode, benchmark
astrolabe-android/  JNI bridge (cdylib) and the chart map used by the Android app
android/            Kotlin + CameraX app
examples/           the example picture used throughout this README, and its credit
screen/view.html    shows a screen chart one image pixel per screen pixel
debian/             Debian copyright and changelog for the package
docs/               images for this README
tools/              printing (ipp-print.sh), tone calibration sheets, example preparation
```

### The example picture

The worked examples below use `examples/pillars-of-creation.jpg`, the
Pillars of Creation in the Eagle Nebula as photographed by the James Webb
Space Telescope (ESA/Webb release weic2216a).

> **Image credit: NASA, ESA, CSA, STScI; J. DePasquale, A. Koekemoer, A. Pagan (STScI).**
> Licensed [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
> Anything made from it must carry this credit; see `examples/README.md`.

The credit is never drawn on the picture. The `astrolabe` commands read it
from `examples/pillars-of-creation.credit.txt` (or `--credit`) and carry it
in the output's metadata (PNG text, TIFF Copyright tag, PDF document info),
as a small caption in the PDF's margin under the image, and as an on-screen
caption in `screen/view.html`.

## 1. The cell

A chart is an ordinary clustered-dot screen at 0°, by default 8×8 device
pixels per cell (150 lpi at 1200 dpi, pitch 0.169 mm).

* **Tone**: a cell's coverage is exactly the requested fraction of its pixels.
  Pixels are given toner in order of distance from the dot's center, so the dot
  grows as a round spot. Past 50 % the dot is clipped by the cell and the
  leftover white collects in the far corners.
* **Data**: the dot center is displaced by ±δ (default 0.18 cell) along x and
  along y. The sign of the x shift is the *h-bit* and the sign of the y shift
  is the *v-bit*. Coverage doesn't depend on the shift, so the data doesn't
  change the tone, and the toner centroid moves the same way at every tone from
  8 % to 92 % (see the `encode` unit test).
* **Color, dot-on-dot**: C, M, Y and K share one grid and one fill order, and
  each toner's dot in a cell is shifted the same way. Benefits:
  * no moiré between the toners;
  * every camera channel sees a shift in the same direction, so the decoder
    adds up the R, G and B evidence;
  * in shadows the white "holes" of all toners coincide, so paper shows through
    exactly where the code needs it.
* **Signal floor**: a cell with no toner, or a solid cell, can't carry a shift.
  So no toner exceeds 92 %, and cells that would be blank get 8 % yellow.
  Yellow on white is nearly invisible to the eye but shows strongly in a
  camera's blue channel. Black-only prints (`--mono`) use 8 % black instead.
* **Error diffusion**: per-cell coverage is quantized to whole pixels (65
  levels for 8×8 cells). The rounding error is diffused to neighboring cells
  (Floyd–Steinberg, serpentine), so smooth gradients don't band.

## 2. The position code

Four cyclic sequences of 2-bit symbols, interleaved, plus two 32×32 masks:

```
h(i, j) = hx[i][j mod 2] XOR hy[j][i mod 2] XOR mh[i mod 32][j mod 32]   (x-shift of the dot in column i, row j)
v(i, j) = vx[i][j mod 2] XOR vy[j][i mod 2] XOR mv[i mod 32][j mod 32]   (y-shift)
```

Each column carries a 2-bit symbol: even rows show one bit, odd rows the
other (and likewise for rows). A window of the code therefore holds twice as
many distinct code bits per cell of width, each repeated half as often, so a
smaller patch suffices. Compared with an earlier code of one bit per column
(13-cell windows), it needs about two cells less per axis.

* `len(hx) = 331` and `len(vx) = 330` are coprime, so the column index is
  known modulo 331 · 330 = 109,230 (Chinese remainder theorem). The same holds
  for rows with `hy` and `vy`.
* Each sequence is searched so that every window of 10 symbols (20 bits)
  *and the complement of every window* are pairwise at Hamming distance ≥ 2
  (≥ 4 over 11 symbols). The complement rule is
  needed because a column-times-row code is only known up to a shared sign.
* Column code XOR row code gives the decoder redundancy: each column bit is
  repeated, with known signs, in every other visible row.
* Without the masks, that same structure makes neighboring dots pair up the
  same way along whole rows and columns, which prints as a visible plaid. The
  32×32 pseudo-random masks break it up, so the print shows only fine random
  jitter. Each mask is chosen so that no shifted copy of it differs from it
  by a separable pattern.
* The decoder screens all 1,024 mask phases at once: at the right phase,
  the products of cells two apart are constant along each row pair and
  column pair, within each residue class of the other axis (the column or
  row bit cancels). A wrong rotation leaves no
  phase that does, so the same screen also ranks the rotations. The decoded
  address, mod 32, must then match the phase found, which rejects 1,023 of
  1,024 accidental alignments.

Once the mask is removed, the decoder searches over every (x, y) offset with
a bilinear correlation. The mask phase also gives each axis's position mod 2,
so for each of the 331 × 331 offsets it computes
Σ score · α[i][j mod 2] · β[j][i mod 2] per channel. This is an exact maximum-likelihood
alignment, written as contiguous dot products so it vectorises.

### Address space

| | default |
|---|---|
| unique columns × rows | 109,230 × 109,230 ≈ 1.19 × 10¹⁰ cells (33.5 bits) |
| span at 150 lpi (0.169 mm) | 18.5 m × 18.5 m ≈ 342 m² ≈ 5,700 US-letter pages |
| span at 100 lpi (0.254 mm) | 27.7 m × 27.7 m ≈ 768 m² |
| minimum code window | 10 × 10 cells = 1.7 mm square at 150 lpi |

Each page is printed with its own `--origin`, so every page and every spot on
it has a unique address.

### How small a region identifies a location

* The decoder asks for at least 10 consecutive cells along each chart axis.
* In simulation (5 px per cell, random rotation, `examples/smallframes.rs`),
  a square frame decodes this often:

  | cells across | 11 | 12 | 13 | 14 |
  |---|---|---|---|---|
  | interleaved (default) | 72% | 93% | 100% | 99% |
  | one bit per column (earlier) | 0% | 13% | 54% | 91% |

* The decoder reports the position of the frame center to within about
  0.15 cell (25 µm), plus rotation and scale.

## 3. Decoder pipeline (`astrolabe-core/src/decode.rs`)

1. **Darkness image**: for RGB input, the sum of the three channels'
   absorption. On Android it's Y plus the blue channel recovered from Cb, so
   the yellow floor dots are visible.
2. **Lattice from the spectrum**: Hann-windowed FFT (zero-padded to a power of two, so a small frame uses all its cells), weighted by frequency to
   whiten the picture content, then the strongest peak and its 90° partner.
   The dot shifts put real energy at half-lattice frequencies, which can look
   like a coarser lattice. Candidates are therefore checked by folding the
   image onto them: a real lattice folds into one dot per cell, a false one
   into two copies of the same dot.
3. **Refinement**: the toner centroid of each cell is fitted with an affine map,
   then a homography. The fit grows outward from the frame center so that
   errors at the edges never exceed half a cell. The data shifts average out,
   so the fit lands on the true cell centers.
4. **Per-cell measurement**: the first toner moment along each lattice axis. Blur
   leaks darkness from neighbors in proportion to their tone difference. Bits
   are independent of tone, so the leak coefficient is regressed out using the
   frame itself.
5. **Rotation and mask phase**: 4 rotations × 1,024 phases, screened by
   neighbor-pair agreement.
6. **Alignment**: maximum-likelihood search for the best rotation (and a close
   runner-up), then the CRT, then the position of the frame center.
7. **Acceptance**: all of these must hold:
   * per channel, the margin over the runner-up is at least 1.5σ;
   * per channel, the best score is at least 6σ;
   * the decoded address mod 32 equals the mask phase.

## 4. Simulated performance

`astrolabe bench` renders a chart, models toner spread, then photographs it
with rotation, perspective tilt, blur, noise and uneven lighting. A frame
counts as correct when the position is within 0.5 cell. Results:

| frame px | px/cell | blur σ px | noise | tilt | correct | wrong accepted | rejected | median ms |
|---|---|---|---|---|---|---|---|---|
| 128 | 5 | 0.8 | 4 | 0 | 100.0% | 0.0% | 0.0% | 70.6 |
| 96 | 5 | 0.8 | 4 | 0 | 100.0% | 0.0% | 0.0% | 49.7 |
| 80 | 5 | 0.8 | 4 | 0 | 99.0% | 0.0% | 1.0% | 37.4 |
| 128 | 3 | 0.7 | 4 | 0 | 100.0% | 0.0% | 0.0% | 127.4 |
| 128 | 8 | 1.5 | 4 | 0 | 100.0% | 0.0% | 0.0% | 48.2 |
| 128 | 5 | 1.5 | 4 | 0 | 97.0% | 0.0% | 3.0% | 80.0 |
| 128 | 5 | 0.8 | 12 | 0 | 100.0% | 0.0% | 0.0% | 71.9 |
| 128 | 5 | 0.8 | 4 | 0.15 | 100.0% | 0.0% | 0.0% | 72.4 |
| 256 | 5 | 1 | 6 | 0.2 | 97.0% | 0.0% | 3.0% | 199.0 |
| 256 | 8 | 1.2 | 6 | 0.3 | 86.0% | 0.0% | 14.0% | 146.9 |

Default thresholds, 100 trials per row; two benches ran side by side, so the
ms are inflated. Against the earlier one-bit code in the same run, the interleaved
code was within one trial of it on every row and much better on the last
(86% against 68%), and about 35% slower; neither accepted a wrong answer.

Rough guide for a phone: keep 3–8 px per cell and blur below about 0.25 cell.
A 1920×1080 stream at 6–8 cm gives about 4–6 px per cell at 150 lpi. The app
reads an adaptive center square sized to hold about 35 cells (from the last
measured cell size) and shrinks it to 176 px, so the decoder always sees about
5 px per cell and costs the same at any zoom. Until it locks on, it cycles
through 176, 440 and 1080 px squares, which together cover about 3.5–57 frame
px per cell. A 176 px frame decodes in roughly 50–90 ms on one laptop core;
on the test phone (a Pixel 8a) a tracked frame takes about 20 ms.

## 5. Usage

```bash
cargo build --release
./target/release/astrolabe encode examples/pillars-of-creation.jpg out/pillars --width-mm 180 --origin 0,0
./target/release/astrolabe decode snapshot.png --pitch-mm 0.16933
./target/release/astrolabe bench --trials 100
```

`encode` writes three files:
* a CMYK TIFF whose samples are 0 or 255, tagged with the dpi;
* a PDF holding the same pixels as a 1-bit DeviceCMYK image on a Letter
  page (larger if needed), placed on whole device pixels. With `--mono` it is
  instead a black 1-bit image mask, which printers draw like text and never
  re-screen;
* a simulated-print preview PNG.

Ghostscript renders the PDF pixel-for-pixel identical to the TIFF.

On Debian and Ubuntu, `cargo deb -p astrolabe-cli` (from
[cargo-deb](https://crates.io/crates/cargo-deb)) builds
`target/debian/astrolabe_*.deb`, which installs the command, the viewer
(`/usr/share/astrolabe/view.html`) and the example picture.

### As a library

`astrolabe-core` has no dependencies and no `unsafe` code. Decoding a
photo is three calls:

```rust
use astrolabe_core::{codes::CodeSet, decode::{decode, DecodeParams, Image}};

let codes = CodeSet::builtin();
let img = Image::darkness_from_rgb8(width, height, &rgb_bytes);
match decode(&img, &codes, &DecodeParams::default()) {
    Ok(fix) => println!("chart cell ({:.2}, {:.2}), {:.1} px per cell", fix.x, fix.y, fix.cell_px),
    Err(e) => println!("no fix: {e:?}"),
}
```

`Fix::h` is the homography from chart cells to image pixels;
`decode_tracked` decodes faster near a previous fix;
`pose_from_homography` turns a fix into camera distance and tilt;
`region::verified_region` finds the part of a frame where a fix holds
(below); `encode::encode` makes the halftone separations.

### Printing on a color laser

Every pixel is 0 % or 100 % of a toner, so the printer's own halftoning has
nothing to change, provided the file reaches the engine unaltered:

1. **Match the engine's resolution.** Most color lasers are 600 dpi, the
   default, with 8 px cells (0.339 mm). With the phone's zoom they read well.
   12 px cells (`--cell 12`) read from farther away but look coarse; 6 px
   cells need a floor so large that the picture suffers, and lasers can't
   hold isolated 1–2 px dots reliably. Every cell keeps a minimum of toner
   (the floor) so it has a dot to shift: 10 % black with `--mono`, which looks
   like a light, even gray on white, or 12 % yellow under a color picture.
2. **Print every pixel 1:1.** A printer handed a full-sheet raster may
   shrink it to fit inside its margins even when told not to scale (a
   Brother HL-3170CDW shrinks US Letter about 5 %). Resampled, the dots beat
   against the printer's pixels in a faint grid about 1 cm apart, and the
   code suffers. `tools/ipp-print.sh` sends a driverless (IPP Everywhere)
   printer a 600 dpi raster of just its printable area, so nothing is
   resampled and only the strip under the margins (4.3 mm on that Brother)
   is lost, which a chart doesn't mind:

   ```bash
   tools/ipp-print.sh out/moon.pdf 'ipp://PRINTER.local./ipp/print' gray
   ```

   Find the printer's address with `lpinfo --include-schemes dnssd -v` or
   `ippfind`. Use `color` for color charts. It also avoids a CUPS problem:
   a driverless queue may send Apple raster (URF), and that Brother took a
   dense chart in that form, reported it printed, and printed nothing.
3. **Turn off color management** in the driver ("color matching: off",
   "CMYK simulation: none", or similar). If the driver converts 100 % cyan
   into a mix of toners, the mix gets re-screened and the dots break up.
4. **Try `--mono` first.** A black image mask is the path least likely to be
   altered.
5. **Tone curve.** Chart dots look lighter than the same amount of toner
   screened by the printer itself: on the Brother, 50 % black in 8 px cells
   looks like a plain 37 % gray. So `encode` and `puzzle` give a picture's
   tones the dot coverage that looks like them, measured per toner and cell
   size (`astrolabe-core/src/tone.rs`). That darkens midtones and uses about
   a quarter more toner. `--linear` turns it off. To measure another printer,
   print the sheets from `tools/calib_sheet.py`, photograph them, and run
   `tools/calib_measure.py`.
6. Photograph a patch with the app. If dots look ragged or merged, increase
   `--cell` or `--floor`.
7. **Check line charts on a new printer** with a test sheet:

   ```bash
   ./target/release/astrolabe printer-check out/printer-check --rgb
   tools/ipp-print.sh out/printer-check.pdf 'ipp://PRINTER.local./ipp/print' color
   ```

   Every patch is drawn the way line charts draw their lines, its left half
   with one line direction and its right half with the other: each colored
   toner from 0.30 to solid, alone and around black lines at 0.15 to 0.40;
   red, green and blue likewise; dark colors as charts print them; and black
   alone at 0/90, 22.5/112.5 (as charts print), 45/135 and 67.5/157.5
   degrees. The two halves of a patch should look alike. Where color goes
   missing beside the black lines in one half, the printer's color is out of
   register with its black (run its registration); a printer that prints
   one direction of black darker shows it in the black rows. The chart turn
   of 22.5 degrees was chosen on a Brother HL-3170CDW, where it printed most
   evenly; another printer may favor another pair.

```bash
./target/release/astrolabe encode examples/pillars-of-creation.jpg out/pillars --rgb --origin 0,30000
tools/ipp-print.sh out/pillars.pdf 'ipp://PRINTER.local./ipp/print' color
```

For a commercial press, hand over the TIFF and ask for a 1-bit
"copydot" / pre-screened pass-through.

### Without a picture

`astrolabe encode out/gray` (no input picture) makes a
flat chart in black toner that looks like an even gray: just the code,
200 × 258 mm by default, which fills US Letter (`--width-mm`, `--height-mm`).
Its coverage is 45 % (`--gray`). In simulation (`astrolabe bench --gray`)
darker charts decode small, blurred, noisy frames more often, up to about
80 %, but a 70 % chart printed on a color laser came out nearly solid black
and used a lot of toner. At 45 % it still decodes the hard simulated frames
more often than a chart of a
color picture.

### Charts for a screen

A monitor shows continuous color, so a chart meant for a screen doesn't
need a halftone. `astrolabe screen` keeps the picture as it is and adds one
soft dark spot per cell, nudged `--shift` cells (default 0.15) toward the
cell's code direction:

```bash
# a 4K screen: the 1200 px picture is enlarged to 2160 px = 360×360 cells of 6 px
./target/release/astrolabe screen examples/pillars-of-creation.jpg screen/pillars.png \
    --cell 6 --origin 0,0 --strength 0.45 --canvas 3840x2160
```

With `--canvas`, the picture is scaled (Lanczos, with a gentle unsharp mask
when enlarging) to the largest whole-cell size that fits, and centered on
black. To fill the whole screen instead, add `--fit cover`: the
picture is scaled to cover the canvas and cropped, keeping the middle
(`--anchor 0` keeps the top or left, `1` the bottom or right). On a 4K screen
the Webb picture then becomes a 640 × 360-cell chart with no black sides.
Without `--canvas`, the picture is used at its own size, trimmed to whole
cells. Show the credit line next to the picture whenever the chart is shown.

The spots are always dark, because the decoder centers each cell on its
darkness. Light spots in shadows would put its grid half a cell off. Pure
black is lifted to `--black` (default 0.04), so even the deepest shadows can
carry a spot. At strength
0.45, simulated camera views of a photograph decode with confidence 12–17,
against about 11 for the halftone chart on the same screen.

### A jigsaw puzzle on screen

To test reassembly without printing and cutting, `astrolabe puzzle` cuts a
screen chart into jigsaw pieces and scatters them, turned at random, on a
table that fills the screen (`--table black|white|wood|RRGGBB`):

```bash
./target/release/astrolabe puzzle examples/pillars-of-creation.jpg screen/puzzle.png \
    --canvas 3840x2160 --pieces 3x3 --chart-cells 240 --seed 1
```

Every pixel is rendered from its chart coordinate (3 × 3 supersampled), so
turned pieces keep exact dots. `screen/puzzle.txt` lists each piece's chart
cells, position and angle. Show it with one image pixel per screen pixel —
image viewers and browsers fitting it to a window resample the dots, which
costs most of the code's signal:

```bash
google-chrome "file://$PWD/screen/view.html?img=puzzle.png"   # click once for fullscreen
```

The command prints this line with the credit added (`&credit=…`); without
it, `view.html` reads the credit from the PNG when served over http. Then aim
the phone at each piece: it is charted into its own place, and the
table is not.

### A jigsaw puzzle on paper

`--print` lays the pieces out on a sheet for a printer instead: each piece
carries a halftone chart (toner dots, as `encode` makes), turned with the
piece, and the paper between pieces gets no toner. The sheet fills what the
printer can reach, or the area above the caption for a picture with a
credit:

```bash
./target/release/astrolabe puzzle examples/pillars-of-creation.jpg out/pillars-puzzle \
    --print --rgb --anchor 0.36 --origin 0,29000
tools/ipp-print.sh out/pillars-puzzle.pdf 'ipp://PRINTER.local./ipp/print' color
```

It writes `out/pillars-puzzle.pdf`, a preview PNG and a listing like the
screen puzzle's. The defaults are 8 px cells at 600 dpi and a 315-cell chart
in 3 × 3 pieces (each about 36 mm square); `--mono` prints black toner only.
Each piece gets the nearest chart pixel, so the dots stay 1-bit; turned, their
edges are a pixel rougher, and every piece still decodes in simulation. Give
each sheet its own `--origin`, so its pieces don't overlap other charts in the
app's map.

### Line charts

`encode --lines` makes a different kind of chart: 45° lines 8 device px
apart along a row, like a laser printer's own line screen, in 16 px cells
whose lines run one way or the other by the cell's bit. Printed, the whole
chart is turned 22.5° on the paper, so its lines run at 22.5° and 112.5°. On
the Brother HL-3170CDW, black lines at 45° and 135° printed unequally (the
ones running down to the right thicker, which blotched the chart cell by
cell), while at 22.5° and 112.5° every width printed evenly both ways. The
decoder reads a chart at any turn. The picture stays square to the sheet,
and the app shows a line chart's map turned back by 22.5°, so the picture is
upright and the chart's grid is turned, like a map's graticule. A line
puzzle's pieces carry the picture turned with the chart, so their picture
shows turned 22.5° there. Turned, a sheet covers more of the code than its
size: a whole letter sheet spans about 450 × 500 cells from its `--origin`
(the metadata lists the range), so two fit across the code's 1024-cell
period each way, and `encode` warns when a chart runs past the period's end,
where positions wrap to its start. Line
width carries the tone. The tone is the picture's darkness, kept between
12.5 % and 75 %. At 12.5 % a line is one device pixel per row, an unbroken
staircase of single pixels; thinner lines must drop pixels and break up. At
75 % the gap between lines is two white pixels per row; toner spreads into
the gaps, and narrower ones read less reliably. With a color picture every toner draws
its lines in the same places, each as wide as its own coverage, so the
narrower lines lie inside the wider ones; where no toner reaches the floor,
yellow lines lift it there, as for dot charts. Lines look lighter than their
coverage (50 % looks like a plain 42 % in a photo of printed black lines), so
color line charts pass each toner through that measured curve, as dot charts
do with theirs; `--linear` skips it. In dark colors, cyan, magenta
and yellow may fill the gaps between black lines, up to solid, as far as the
color has black in it; at most two of them fill. The phone reads brightness,
and black lines stay darker than gaps under any two colored toners: on a
printed test sheet the phone read 87–100 % of frames
on every combination, as on plain black lines. `--mono` prints black only;
`--mono --deep-black` makes the picture's darkest tone solid, filling the
gaps of the darks past 75 % with cyan and magenta, for deeper blacks than
black toner's lines alone give.

```bash
./target/release/astrolabe encode examples/full-moon.jpg out/moon-lines --lines --mono --origin 0,0
./target/release/astrolabe encode examples/full-moon.jpg out/moon-lines-deep --lines --mono --deep-black --rgb --origin 0,0
./target/release/astrolabe encode examples/pillars-of-creation.jpg out/pillars-lines --lines --rgb --origin 0,512
./target/release/astrolabe puzzle examples/full-moon.jpg out/moon-lines-puzzle-deep --print --lines --mono --deep-black --rgb --origin 500,600
./target/release/astrolabe puzzle examples/pillars-of-creation.jpg out/pillars-lines-puzzle --print --lines --rgb --anchor 0.36 --origin 500,420
./target/release/astrolabe decode photo.jpg --lines
./target/release/astrolabe region photo.jpg overlay.png --lines
```

Line charts have their own code (`CodeSet::lines`, `astrolabe-core/src/line_codes.txt`):
one bit per cell, with addresses that repeat every 1024 cells (about 69 cm at
600 dpi) each way. `--origin` counts these 16 px cells. The decoder
(`astrolabe-core/src/lines.rs`) finds the two line directions in the
spectrum, fits a projective map to their phases, reads each cell's direction,
and aligns the cells against the code as the dot decoder does. Each cell is
twice the size of a dot cell, and the lines are finer than the dot grid, so
the camera must be closer: about 9 decoder pixels per cell. The Android app
reads both kinds of chart. It tries the kind it last decoded first, and starts
a new map when the kind changes.

`puzzle --print --lines` cuts a line chart into pieces as above, in color (or
black only with `--mono`). Each piece is turned 22.5° plus a whole number of
quarter turns, so its lines print at 22.5° and 112.5° like a full chart, and
they are drawn from the chart at each sheet pixel, so they stay straight.

### Android

The app has two views.

* The **camera view** has a small crosshair. Aim at any part of a
  chart: once a fix is accepted the status line says *Locked* with the chart
  cell under the crosshair, and the piece in view is painted into the
  chart. The live chart sits in the corner; tap it to open it.
* **Chart** is the chart rebuilt so far, which pans and zooms (double-tap to
  fit). The tile with the astrolabe, or Back, returns to the camera. **Clear**
  (top right, red outline) empties the chart and turns into **Undo** until
  you go back to the camera.

Charting one view:

1. The decoder gives a fix and its homography (chart cells → frame pixels).
2. `region::verified_region` checks the homography against the frame's
   own dots, block by block (4 × 4 cells), growing outward from the fix
   while the dots agree with the code, and then follows cut edges to the
   cell. Flat areas (a table, a socket) have no dots, so they never qualify;
   a neighboring piece's dots belong to other cells, so they disagree (but
   for an occasional cell or two along a shared cut).
3. Pixels near the edge also have to differ in color from the table
   around the piece, so a cut edge doesn't drag table in with it.
4. Each painted pixel is blended into the map, weighted by how well its
   block's dots agreed, so better views of a place outweigh worse ones; a
   place seen only once is still painted fully opaque.

A screen chart must be shown one image pixel per screen pixel
(`screen/view.html`); resampling it costs most of the dots' signal. Printed
charts need no such care.

Debug builds keep a telemetry log (`files/telemetry.log`) and save frames
(long-press the status line) and the whole chart (long-press the chart);
release builds do none of this.

Building:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
# install the NDK: Android Studio → SDK Manager → SDK Tools → NDK (Side by side)
cd android && ./gradlew assembleDebug     # runs cargo ndk first
```

The build uses Gradle 9.9, Android Gradle Plugin 9.5 (with its built-in
Kotlin, compiler 2.4) and SDK 37, and runs on Android Studio's bundled JDK.

The Gradle task `cargoNdk` builds `astrolabe-android` into
`app/src/main/jniLibs`. Each fix carries the full homography (`Fix::h`);
given the lens focal length and the printed pitch, `pose_from_homography`
turns it into the camera's tilt and distance.

## 6. Notes

* **Error diffusion**: used at the cell level (above). Pixel-level error
  diffusion (FM screening) isn't used for the carrier. Its 21 µm dots are
  below a phone camera's resolution at reading distance and unstable on
  press, and the decoder relies on a periodic carrier to find the grid.

## 7. Development

```bash
cargo test --release        # includes a synthetic jigsaw-piece region test
cargo clippy --workspace --all-targets
cargo fmt --all --check     # rustfmt.toml: 160 columns
```

## License

MIT (see `LICENSE`). The example picture is CC BY 4.0, with its own credit;
see `examples/README.md`.
