# Examples

Two pictures, and the commands that make the example charts from them.

## Pictures

**`pillars-of-creation.jpg`** (color): the Pillars of Creation, photographed
by the James Webb Space Telescope in 2022. NASA, ESA, CSA, STScI;
J. DePasquale, A. Koekemoer, A. Pagan (STScI),
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), from
[NASA Science](https://science.nasa.gov/asset/webb/pillars-of-creation-nircam-image/).
The credit is in `pillars-of-creation.credit.txt`; charts carry it in their
metadata and a caption.

**`full-moon.jpg`** (gray): the full Moon, from NASA's Scientific
Visualization Studio, [Moon Phase and Libration](https://svs.gsfc.nasa.gov/5048/).
Public domain; NASA asks for the credit "NASA's Scientific Visualization
Studio". `tools/moon_prep.py` stretched its tones (the darkest maria a deep
gray, not solid) and centered the disk on a US Letter-size white sheet, so
its chart fills the sheet without cropping the Moon.

## Charts

```bash
cargo build --release

./target/release/astrolabe encode out/gray --gray 0.25 --origin 540,512

./target/release/astrolabe encode examples/full-moon.jpg out/moon --mono --origin 0,0
./target/release/astrolabe encode examples/full-moon.jpg out/moon-deep --mono --deep-black --origin 0,0

./target/release/astrolabe encode examples/pillars-of-creation.jpg out/pillars --origin 0,512

./target/release/astrolabe puzzle examples/pillars-of-creation.jpg out/pillars-puzzle --print --anchor 0.36 --origin 540,300
./target/release/astrolabe screen examples/pillars-of-creation.jpg screen/pillars.png --canvas 3840x2160 --origin 700,0
./target/release/astrolabe puzzle examples/pillars-of-creation.jpg screen/puzzle.png --origin 700,300
```
