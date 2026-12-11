#!/bin/sh
# Makes the sample charts: the example charts of examples/README.md and
# the calibration sheet as one multi-page PDF, astrolabe-sample-charts.pdf;
# a small preview of each page (previews/page-<n>.jpg, the README's
# docs/charts/ images); and NOTES.md for the release. The charts workflow (.github/workflows/charts.yml) runs
# it; it runs the same anywhere, given poppler-utils (pdfunite, pdftoppm).
#
# Usage: tools/make-charts.sh <astrolabe binary> <out dir>
set -eu
bin=$1
out=$2
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

ver=$(sed -n 's/^pub const SYMBOLOGY_VERSION: &str = "\(.*\)";$/\1/p' astrolabe-core/src/chart.rs)
[ -n "$ver" ] || { echo "no SYMBOLOGY_VERSION" >&2; exit 1; }

# Each chart at its own origin (see examples/README.md), in page order.
"$bin" encode examples/pillars-of-creation-sheet.jpg --out "$tmp/1.pdf" --origin 0,512
"$bin" encode examples/full-moon-sheet.jpg --out "$tmp/2.pdf" --mono-deep --origin 0,0
"$bin" encode examples/pillars-of-creation-square.jpg --puzzle 3x3 --out "$tmp/3.pdf" --origin 540,300
"$bin" encode examples/full-moon-square.jpg --puzzle 3x3 --out "$tmp/4.pdf" --mono-deep --origin 1100,300
"$bin" encode --out "$tmp/5.pdf" --origin 1100,900
"$bin" calibrate --out "$tmp/6.pdf"

pdf="$out/astrolabe-sample-charts.pdf"
pdfunite "$tmp/1.pdf" "$tmp/2.pdf" "$tmp/3.pdf" "$tmp/4.pdf" "$tmp/5.pdf" "$tmp/6.pdf" "$pdf"

mkdir -p "$out/previews"
for n in 1 2 3 4 5 6; do
    pdftoppm -jpeg -jpegopt quality=80 -scale-to 240 -singlefile "$tmp/$n.pdf" "$out/previews/page-$n"
done

cat > "$out/NOTES.md" <<EOF
Ready-to-print Astrolabe charts in one PDF, one per page, and a sheet to calibrate your printer. Print the pages you want.

**Print at Actual size (100 %)**, not "Fit to page", on a laser printer. Fitting resamples the hatching and can stop it from decoding. The printer leaves off a few millimeters at the edges; that does no harm.

US Letter, cells 1.355 mm. Tones are tuned for a Brother HL-3170CDW; other printers print a little lighter or darker, which matters little for decoding.

| Page | Chart | Origin |
|---|---|---|
| 1 | the Pillars of Creation, color | 0, 512 |
| 2 | the full Moon, gray with deep blacks | 0, 0 |
| 3 | the Pillars, cut into nine puzzle pieces | 540, 300 |
| 4 | the Moon, cut into nine puzzle pieces | 1100, 300 |
| 5 | flat 25 % gray, black toner only: easiest to print and decode | 1100, 900 |
| 6 | printer calibration sheet | 1580, 1500 |

To tune the tones to your printer, print page 6, scan it (or photograph it flat and evenly lit), run \`astrolabe calibrate --image scan.jpg --tones my-printer.json\`, and make charts with \`encode --tones my-printer.json\`. The README has the details, and shows how to make charts of your own pictures.

Pillars of Creation: NASA, ESA, CSA, STScI; J. DePasquale, A. Koekemoer, A. Pagan (STScI), CC BY 4.0. The Moon: NASA's Scientific Visualization Studio. Symbology $ver.
EOF
ls -l "$pdf" "$out/previews"
