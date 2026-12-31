#!/bin/sh
# Makes the sample charts: the charts of pictures/README.md and
# the calibration sheet as one multi-page PDF, astrolabel-sample-charts.pdf,
# and for PostScript 3 printers as a file each (sent to a printer, a file
# prints whole) in astrolabel-sample-charts-ps.zip;
# a small preview of each page (previews/page-<n>.jpg, the README's
# docs/charts/ images); NOTES.md for the release; and the same charts for
# screens with a gallery to show them (screen/). The charts workflow (.github/workflows/charts.yml) runs
# it; it runs the same anywhere, given poppler-utils (pdfunite, pdftoppm) and zip.
#
# Usage: tools/make-charts.sh <astrolabel binary> <out dir>
set -eu
bin=$1
out=$2
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

ver=$(sed -n 's/^pub const SYMBOLOGY_VERSION: &str = "\(.*\)";$/\1/p' astrolabel-core/src/chart.rs | head -1)
[ -n "$ver" ] || { echo "no SYMBOLOGY_VERSION" >&2; exit 1; }

# Each chart at its own origin (see pictures/README.md), in page order:
# charts <dir> <ext> [<encode option>...] writes <dir>/1.<ext> to 5.<ext>.
charts() {
    d=$1 x=$2
    shift 2
    "$bin" encode pictures/pillars-of-creation-sheet.jpg --out "$d/1.$x" --origin 0,512 "$@"
    "$bin" encode pictures/full-moon-sheet.jpg --out "$d/2.$x" --mono-deep --origin 0,0 "$@"
    "$bin" encode pictures/full-moon-square.jpg --puzzle 3x3 --out "$d/3.$x" --mono-deep --origin 1100,300 \
        --url https://is.gd/vdSKsH "$@"
    "$bin" encode pictures/pillars-of-creation-square.jpg --puzzle 3x3 --out "$d/4.$x" --origin 540,300 \
        --text "$(cat pictures/astrolabe-treatise.txt)" "$@"
    "$bin" encode --out "$d/5.$x" --origin 1100,900 "$@"
}
charts "$tmp" pdf
charts "$tmp" ps
"$bin" calibrate --out "$tmp/6.pdf" --out "$tmp/6.ps"

pdf="$out/astrolabel-sample-charts.pdf"
pdfunite "$tmp/1.pdf" "$tmp/2.pdf" "$tmp/3.pdf" "$tmp/4.pdf" "$tmp/5.pdf" "$tmp/6.pdf" "$pdf"

ps=astrolabel-sample-charts-ps
mkdir "$tmp/$ps"
n=0
for name in pillars moon moon-puzzle pillars-puzzle gray calibration; do
    n=$((n + 1))
    mv "$tmp/$n.ps" "$tmp/$ps/$n-$name.ps"
done
rm -f "$out/$ps.zip"
(cd "$tmp" && zip -q -r "$ps.zip" "$ps")
mv "$tmp/$ps.zip" "$out/"

mkdir -p "$out/previews"
for n in 1 2 3 4 5 6; do
    pdftoppm -jpeg -jpegopt quality=80 -scale-to 240 -singlefile "$tmp/$n.pdf" "$out/previews/page-$n"
done

cat > "$out/NOTES.md" <<'EOF'
**Print at Actual size (100 %)**, not "Fit to page".

| Page | Chart |
|---|---|
| 1 | the Pillars of Creation, color |
| 2 | the full Moon, gray with deep blacks |
| 3 | the Moon, cut into nine puzzle pieces; each piece carries a link |
| 4 | the Pillars, cut into nine puzzle pieces; together they carry Chaucer's text |
| 5 | flat 25 % gray, black toner only: easiest to print and decode |
| 6 | printer calibration sheet |

If your printer speaks PostScript 3, the .zip has the same charts as a file each,
with more vibrant color. Send one straight to the printer, by its name or
address on the network: `nc -N my-printer.local 9100 < 1-pillars.ps`

Sample charts for computer displays: https://jeffbreidenbach.github.io/astrolabel/

EOF
# The same five charts for screens, at the same addresses, and the gallery
# that shows them 1:1 (screen/index.html): open screen/index.html in a
# browser. SCREEN_PX is the image size (default 2560x1440; the Pillars puzzle
# needs 1440 px high to carry its text).
mkdir -p "$out/screen"
charts "$out/screen" png --screen --size-px "${SCREEN_PX:-2560x1440}"
cp screen/index.html "$out/screen/index.html"
# Each chart with its picture's credit, as printed under the PDF charts;
# none on the puzzles, where it would cover a piece.
credit() { head -n 1 "pictures/$1.caption.txt" | sed 's/\\/\\\\/g; s/"/\\"/g'; }
cat > "$out/screen/charts.js" <<EOF2
const CHARTS = [
  ["1.png", "$(credit pillars-of-creation-sheet)"],
  ["2.png", "$(credit full-moon-sheet)"],
  ["3.png", ""],
  ["4.png", ""],
  ["5.png", ""],
];
EOF2

ls -l "$pdf" "$out/$ps.zip" "$out/previews" "$out/screen"
