#!/bin/sh
# Makes the downloadable chart set: the example charts of examples/README.md
# and printer-check sheets 1 and 2, as astrolabe-<symbology>-<name>.pdf, plus
# NOTES.md for the release. The charts workflow (.github/workflows/charts.yml)
# runs it; it runs the same anywhere.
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
"$bin" encode examples/full-moon.jpg "$tmp/moon" --mono --deep-black --origin 0,0
"$bin" encode examples/pillars-of-creation.jpg "$tmp/pillars" --origin 0,512
"$bin" puzzle examples/pillars-of-creation.jpg "$tmp/pillars-puzzle" --print --anchor 0.36 --origin 540,300
"$bin" puzzle examples/full-moon.jpg "$tmp/moon-puzzle" --print --mono --deep-black --origin 1100,300
"$bin" encode "$tmp/gray" --gray 0.25 --origin 1100,900
"$bin" printer-check "$tmp/printer-check" --origin 1580,1500

for n in moon pillars pillars-puzzle moon-puzzle gray; do
    cp "$tmp/$n.pdf" "$out/astrolabe-$ver-$n.pdf"
done
# Sheets 1 and 2 only: sheet 3 is tone calibration, for this repository's tools.
pdfseparate -f 1 -l 2 "$tmp/printer-check.pdf" "$tmp/printer-check-%d.pdf"
pdfunite "$tmp/printer-check-1.pdf" "$tmp/printer-check-2.pdf" "$out/astrolabe-$ver-printer-check.pdf"

cat > "$out/NOTES.md" <<EOF
Ready-to-print Astrolabe charts, symbology $ver. **Not final:** charts printed now may not read with a later version.

**Print at Actual size (100 %)**, not "Fit to page", on a laser printer. Fitting resamples the hatching and can stop it from decoding. The printer leaves off a few millimeters at the edges; that does no harm.

US Letter. Tones are tuned for a Brother HL-3170CDW; other printers print a little lighter or darker, which matters little for decoding.

| File | Chart | Origin |
|---|---|---|
| astrolabe-$ver-moon.pdf | the full Moon, gray with deep blacks | 0, 0 |
| astrolabe-$ver-pillars.pdf | the Pillars of Creation, color | 0, 512 |
| astrolabe-$ver-pillars-puzzle.pdf | the Pillars, cut into nine pieces | 540, 300 |
| astrolabe-$ver-moon-puzzle.pdf | the Moon, cut into nine pieces | 1100, 300 |
| astrolabe-$ver-gray.pdf | flat 25 % gray, easiest to print and decode | 1100, 900 |
| astrolabe-$ver-printer-check.pdf | printer check, sheets 1 and 2 | 1580, 1500 |

Every copy of a sheet has the same addresses. Charts of your own should use other origins.

Pillars of Creation: NASA, ESA, CSA, STScI; J. DePasquale, A. Koekemoer, A. Pagan (STScI), CC BY 4.0. The Moon: NASA's Scientific Visualization Studio.
EOF
ls "$out"
