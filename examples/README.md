# Example images

## Color

`pillars-of-creation.jpg`: the Pillars of Creation in the Eagle Nebula,
photographed by the James Webb Space Telescope's NIRCam in 2022.

Credit: NASA, ESA, CSA, STScI; J. DePasquale, A. Koekemoer, A. Pagan (STScI).
From [NASA Science](https://science.nasa.gov/asset/webb/pillars-of-creation-nircam-image/)
(ESA/Webb [weic2216a](https://esawebb.org/images/weic2216a/)), 1155 × 2000 px,
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The commands read
the credit from `pillars-of-creation.credit.txt` (or `--credit`) and put it in
the output's metadata and captions.

## Black and white

`full-moon.jpg`: the full Moon, a still from NASA's Scientific Visualization
Studio, [Moon Phase and Libration](https://svs.gsfc.nasa.gov/5048/)
(`phase_full.1571.tif`, 3240 × 3240 px), rendered from Lunar Reconnaissance
Orbiter data. As a work of NASA it is in the public domain; NASA asks for
the credit "NASA's Scientific Visualization Studio". `tools/moon_prep.py`
made the example: gray, its tones stretched to the full range with an
S-curve and light sharpening (the darkest maria a deep gray, not solid
toner), and the 190 mm disk centered on white paper in the shape of US
Letter, so its chart fills the sheet edge to edge without cropping the
Moon. Its chart is black toner only; `--deep-black` makes the darkest
maria solid, adding cyan and magenta between the black lines.

## Making the charts

A 100 mm plain gray chart (no picture; lines 2 px wide), then the pictures. Each has its own `--origin` (in cells; addresses repeat every 1024), so the
charts don't overlap in the app's map:

```bash
./target/release/astrolabe encode out/gray --gray 0.25 --width-mm 100 --height-mm 100 --origin 760,700
./target/release/astrolabe encode examples/full-moon.jpg out/moon --mono --origin 0,0
./target/release/astrolabe encode examples/full-moon.jpg out/moon-deep --mono --deep-black --origin 0,0
./target/release/astrolabe encode examples/pillars-of-creation.jpg out/pillars --origin 0,512
./target/release/astrolabe puzzle examples/pillars-of-creation.jpg out/pillars-puzzle \
    --print --anchor 0.36 --origin 500,420
```

Print the black-only moon with `tools/ipp-print.sh ... gray`; the rest,
deep-black moon included, with `color` (see the main README). Both moons
share an origin: they are one chart in two tones.
