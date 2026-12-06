#!/bin/sh
# Makes the downloadable chart set: the example charts of examples/README.md
# and the calibration sheets, with a README, in a folder astrolabe-<symbology>/,
# zipped as astrolabe-<symbology>.zip; and NOTES.md for the release. The
# charts workflow (.github/workflows/charts.yml) runs it; it runs the same
# anywhere.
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

# Each sheet at its own origin (see examples/README.md).
"$bin" encode examples/full-moon-sheet.jpg --out "$tmp/moon.pdf" --mono-deep --origin 0,0
"$bin" encode examples/pillars-of-creation-sheet.jpg --out "$tmp/pillars.pdf" --origin 0,512
"$bin" encode examples/pillars-of-creation-sheet.jpg --cell-mm 0.677 --out "$tmp/pillars-0.677mm.pdf" --origin 0,1100
"$bin" encode examples/pillars-of-creation-square.jpg --puzzle 3x3 --out "$tmp/pillars-puzzle.pdf" --origin 540,300
"$bin" encode examples/full-moon-square.jpg --puzzle 3x3 --out "$tmp/moon-puzzle.pdf" --mono-deep --origin 1100,300
"$bin" encode --out "$tmp/gray.pdf" --origin 1100,900
"$bin" calibrate --out "$tmp/calibrate.pdf"

dir="$out/astrolabe-$ver"
rm -rf "$dir" "$dir.zip"
mkdir -p "$dir"
for n in moon pillars pillars-0.677mm pillars-puzzle moon-puzzle gray calibrate; do
    cp "$tmp/$n.pdf" "$dir/$n.pdf"
done

cat > "$out/NOTES.md" <<EOF
Ready-to-print Astrolabe charts, symbology $ver, in astrolabe-$ver.zip. **Not final:** charts printed now may not read with a later version.

**Print at Actual size (100 %)**, not "Fit to page", on a laser printer. Fitting resamples the hatching and can stop it from decoding. The printer leaves off a few millimeters at the edges; that does no harm.

US Letter, cells 1.355 mm. Tones are tuned for a Brother HL-3170CDW; other printers print a little lighter or darker, which matters little for decoding.

| File | Chart | Origin |
|---|---|---|
| moon.pdf | the full Moon, gray with deep blacks | 0, 0 |
| pillars.pdf | the Pillars of Creation, color | 0, 512 |
| pillars-0.677mm.pdf | the Pillars with 0.677 mm cells: finer, but decodes best with a good phone held steady | 0, 1100 |
| pillars-puzzle.pdf | the Pillars, cut into nine pieces | 540, 300 |
| moon-puzzle.pdf | the Moon, cut into nine pieces | 1100, 300 |
| gray.pdf | flat 25 % gray, easiest to print and decode | 1100, 900 |
| calibrate.pdf | tone calibration | 1580, 1500 |

To calibrate a printer, scan calibrate.pdf (or photograph it flat and evenly lit), run \`astrolabe calibrate --image scan.jpg --tones my-printer.json\`, and make charts with \`encode --tones my-printer.json\`.

Pillars of Creation: NASA, ESA, CSA, STScI; J. DePasquale, A. Koekemoer, A. Pagan (STScI), CC BY 4.0. The Moon: NASA's Scientific Visualization Studio.
EOF
cp "$out/NOTES.md" "$dir/README.md"
(cd "$out" && zip -q -r "astrolabe-$ver.zip" "astrolabe-$ver")
ls "$out" "$dir"
