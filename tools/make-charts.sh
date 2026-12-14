#!/bin/sh
# Makes the sample charts: the example charts of examples/README.md and
# the calibration sheet as one multi-page PDF, astrolabel-sample-charts.pdf;
# a small preview of each page (previews/page-<n>.jpg, the README's
# docs/charts/ images); and NOTES.md for the release. The charts workflow (.github/workflows/charts.yml) runs
# it; it runs the same anywhere, given poppler-utils (pdfunite, pdftoppm).
#
# Usage: tools/make-charts.sh <astrolabel binary> <out dir>
set -eu
bin=$1
out=$2
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

ver=$(sed -n 's/^pub const SYMBOLOGY_VERSION: &str = "\(.*\)";$/\1/p' astrolabel-core/src/chart.rs)
[ -n "$ver" ] || { echo "no SYMBOLOGY_VERSION" >&2; exit 1; }

# Each chart at its own origin (see examples/README.md), in page order.
"$bin" encode examples/pillars-of-creation-sheet.jpg --out "$tmp/1.pdf" --origin 0,512
"$bin" encode examples/full-moon-sheet.jpg --out "$tmp/2.pdf" --mono-deep --origin 0,0
"$bin" encode examples/pillars-of-creation-square.jpg --puzzle 3x3 --out "$tmp/3.pdf" --origin 540,300 \
    --text "$(cat examples/astrolabe-treatise.txt)"
"$bin" encode examples/full-moon-square.jpg --puzzle 3x3 --out "$tmp/4.pdf" --mono-deep --origin 1100,300 \
    --url https://bit.ly/4AhJ2S1
"$bin" encode --out "$tmp/5.pdf" --origin 1100,900
"$bin" calibrate --out "$tmp/6.pdf"

pdf="$out/astrolabel-sample-charts.pdf"
pdfunite "$tmp/1.pdf" "$tmp/2.pdf" "$tmp/3.pdf" "$tmp/4.pdf" "$tmp/5.pdf" "$tmp/6.pdf" "$pdf"

mkdir -p "$out/previews"
for n in 1 2 3 4 5 6; do
    pdftoppm -jpeg -jpegopt quality=80 -scale-to 240 -singlefile "$tmp/$n.pdf" "$out/previews/page-$n"
done

cat > "$out/NOTES.md" <<EOF
**Print at Actual size (100 %)**, not "Fit to page".

| Page | Chart |
|---|---|
| 1 | the Pillars of Creation, color |
| 2 | the full Moon, gray with deep blacks |
| 3 | the Pillars, cut into nine puzzle pieces; all nine together carry Chaucer's text |
| 4 | the Moon, cut into nine puzzle pieces; each piece carries a link |
| 5 | flat 25 % gray, black toner only: easiest to print and decode |
| 6 | printer calibration sheet |

EOF
ls -l "$pdf" "$out/previews"
