# Example images

## Color

`pillars-of-creation.jpg`: the Pillars of Creation in the Eagle Nebula,
photographed by the James Webb Space Telescope's NIRCam in 2022.

**Credit: NASA, ESA, CSA, STScI; J. DePasquale, A. Koekemoer, A. Pagan (STScI).**

Source: [NASA Science, "Pillars of Creation (NIRCam Image)"](https://science.nasa.gov/asset/webb/pillars-of-creation-nircam-image/),
the 1155 × 2000 px rendition of the full 8423 × 14589 image, saved as JPEG.
The same image is ESA/Webb release [weic2216a](https://esawebb.org/images/weic2216a/),
released under the [Creative Commons Attribution 4.0 International](https://creativecommons.org/licenses/by/4.0/)
license. Anything made from this image must carry the credit line above,
with the wording unchanged. This license covers the image only; the rest of
this repository is under the MIT license (see `LICENSE`).

`pillars-of-creation.credit.txt` holds the credit line. The `astrolabe`
commands pick it up from beside the picture and carry it in the PNG and TIFF
metadata, in the PDF's document info and as a caption in the margin under the
image, and as an on-screen caption in `screen/view.html`. Use `--credit` to supply one for other pictures.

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

Each has its own `--origin` (in cells; addresses repeat every 1024), so the
charts don't overlap in the app's map:

```bash
./target/release/astrolabe encode examples/full-moon.jpg out/moon --lines --mono --origin 0,0
./target/release/astrolabe encode examples/full-moon.jpg out/moon-deep --lines --mono --deep-black --origin 0,0
./target/release/astrolabe encode examples/pillars-of-creation.jpg out/pillars --lines --origin 0,512
./target/release/astrolabe puzzle examples/pillars-of-creation.jpg out/pillars-puzzle \
    --print --lines --anchor 0.36 --origin 500,420
```

Print the black-only moon with `tools/ipp-print.sh ... gray`; the rest,
deep-black moon included, with `color` (see the main README). Both moons
share an origin: they are one chart in two tones.
