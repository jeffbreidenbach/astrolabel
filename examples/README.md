# Examples

Two pictures, square crops of them, and the commands that make the example charts from them.

## Pictures

**`pillars-of-creation.jpg`** (color): the Pillars of Creation, photographed
by the James Webb Space Telescope in 2022. NASA, ESA, CSA, STScI;
J. DePasquale, A. Koekemoer, A. Pagan (STScI),
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), from
[NASA Science](https://science.nasa.gov/asset/webb/pillars-of-creation-nircam-image/).
The caption is in `pillars-of-creation.caption.txt`; charts carry it in their
metadata and under the printed chart.

**`full-moon.jpg`** (gray): the full Moon, from NASA's Scientific
Visualization Studio, [Moon Phase and Libration](https://svs.gsfc.nasa.gov/5048/).
Public domain; NASA asks for the credit "NASA's Scientific Visualization
Studio". `tools/moon_prep.py` stretched its tones (the darkest maria a deep
gray, not solid) and centered the disk on a US Letter-size white sheet, so
its chart fills the sheet without cropping the Moon.

**`pillars-of-creation-square.jpg`** and **`full-moon-square.jpg`**: square
crops of the two, for puzzles. The Pillars keep the 1155 px square from 304 px
down, the Moon the 3154 px square at its center.

**`pillars-of-creation-sheet.jpg`** and **`full-moon-sheet.jpg`**: the two
cropped at their centers to the default chart's shape (207 x 262 mm), so
their charts fill the sheet.

## Charts

Each sheet has its own place in the address space, so Chart View never
paints two sheets over each other. `tools/make-charts.sh` makes the printed
ones, for the charts release.

```bash
astrolabe encode examples/full-moon-sheet.jpg --pdf out/moon.pdf --mono --deep-black --origin 0,0
astrolabe encode examples/pillars-of-creation-sheet.jpg --pdf out/pillars.pdf --origin 0,512
astrolabe encode examples/pillars-of-creation-square.jpg --puzzle 3x3 --pdf out/pillars-puzzle.pdf --origin 540,300
astrolabe encode examples/full-moon-square.jpg --puzzle 3x3 --pdf out/moon-puzzle.pdf --mono --deep-black --origin 1100,300
astrolabe encode --pdf out/gray.pdf --gray 0.25 --origin 1100,900
astrolabe printer-check --pdf out/printer-check.pdf --layout out/printer-check-layout.json --origin 1580,1500

astrolabe encode examples/pillars-of-creation.jpg --screen --png screen/pillars.png --size-px 1236x2160 --origin 700,0
astrolabe encode examples/pillars-of-creation-square.jpg --screen --puzzle 3x3 --png screen/puzzle.png --origin 700,300
```
