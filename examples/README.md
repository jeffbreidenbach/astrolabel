# Example images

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

`moon-daedalus.jpg`: the far-side crater Daedalus, photographed from lunar
orbit by the Apollo 11 crew in 1969 (NASA photo AS11-41-6151), via
[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Daedalus_crater_AS11-41-6151.jpg),
scaled from 3900 × 3900 to 2000 × 2000 px. As a work of NASA it is in the
public domain; no credit is required, so it has no credit file, and its
charts fill the sheet edge to edge. For a light black-toner chart:

```bash
./target/release/astrolabe encode examples/moon-daedalus.jpg out/moon --dpi 600 --cell 12 --mono --toner 0.5
```
