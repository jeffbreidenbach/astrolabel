# Pictures

Source pictures for the sample charts, not charts themselves. For the
charts, download the
[sample charts](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/astrolabel-sample-charts.pdf)
or run `tools/make-charts.sh`. Below: two pictures with their crops, and
the commands that make them into Astrolabel charts.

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
Visualized by Ernie Wright (STC) from Lunar Reconnaissance Orbiter data.
Public domain; NASA asks for the credit "NASA's Scientific Visualization
Studio". Its tones were stretched (the darkest maria a deep
gray, not solid) and the disk centered on a white background. The caption
is in `full-moon.caption.txt`.

**`pillars-of-creation-square.jpg`** and **`full-moon-square.jpg`**: square
crops of the two, for puzzles. The Pillars keep the 1155 px square from 304 px
down, the Moon the 3154 px square at its center.

**`pillars-of-creation-sheet.jpg`** and **`full-moon-sheet.jpg`**: are
cropped at their centers to the default chart's shape (207 x 262 mm), for
printing on US Letter size paper.

**`astrolabe-treatise.txt`**: the Pillars puzzle's payload, the opening of
Chaucer's *Treatise on the Astrolabe* in W. W. Skeat's edition (public domain,
[Project Gutenberg](https://www.gutenberg.org/ebooks/45027)), cut to fit.

## Charts

Charts have 1.355 mm cells. The second Pillars has 0.677 mm cells, to compare:
finer to look at, but it decodes best with a good phone held steady. The
Moon puzzle carries a link, readable from any one piece; the Pillars puzzle
carries text, readable once all nine pieces are seen.

```bash
astrolabel encode pictures/full-moon-sheet.jpg --out out/moon.pdf --mono-deep --origin 0,0
astrolabel encode pictures/pillars-of-creation-sheet.jpg --out out/pillars.pdf --origin 0,512
astrolabel encode pictures/pillars-of-creation-sheet.jpg --cell-mm 0.677 --out out/pillars-0.677mm.pdf --origin 0,1100
astrolabel encode pictures/pillars-of-creation-square.jpg --puzzle 3x3 --out out/pillars-puzzle.pdf --origin 540,300 --text "$(cat pictures/astrolabe-treatise.txt)"
astrolabel encode pictures/full-moon-square.jpg --puzzle 3x3 --out out/moon-puzzle.pdf --mono-deep --origin 1100,300 --url https://bit.ly/4AhJ2S1
astrolabel encode --out out/gray.pdf --origin 1100,900
astrolabel calibrate --out out/calibrate.pdf

astrolabel encode pictures/pillars-of-creation.jpg --screen --out screen/pillars.png --size-px 1236x2160 --origin 700,0
astrolabel encode pictures/pillars-of-creation-square.jpg --screen --puzzle 3x3 --out screen/puzzle.png --origin 700,300
```
