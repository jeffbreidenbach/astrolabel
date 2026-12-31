#!/bin/sh
# Makes the sample charts: the charts of pictures/README.md and the
# calibration sheet, each as a PDF and as PostScript (print/1-pillars.pdf,
# print/1-pillars.ps and so on); a small preview of each
# (previews/page-<n>.jpg, the README's docs/charts/ images); NOTES.md for the
# release; and the same charts for screens with a gallery to show them
# (screen/). The charts workflow (.github/workflows/charts.yml) runs it; it
# runs the same anywhere, given ghostscript.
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

mkdir -p "$out/print" "$out/previews"
n=0
for name in pillars moon moon-puzzle pillars-puzzle gray calibration; do
    n=$((n + 1))
    # (From the .ps file: its toners show in their printed colors.)
    gs -q -dNOPAUSE -dBATCH -sDEVICE=jpeg -dJPEGQ=80 -r176 -dDownScaleFactor=8 -sOutputFile="$out/previews/page-$n.jpg" "$tmp/$n.ps"
    mv "$tmp/$n.pdf" "$out/print/$n-$name.pdf"
    mv "$tmp/$n.ps" "$out/print/$n-$name.ps"
done

cat > "$out/NOTES.md" <<'EOF'
| Chart | Print it |
|---|---|
| the Pillars of Creation, color | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/1-pillars.pdf) or [PostScript](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/1-pillars.ps) |
| the full Moon, gray with deep blacks | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/2-moon.pdf) or [PostScript](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/2-moon.ps) |
| the Moon, cut into nine puzzle pieces; each piece carries a link | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/3-moon-puzzle.pdf) or [PostScript](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/3-moon-puzzle.ps) |
| the Pillars, cut into nine puzzle pieces; together they carry Chaucer's text | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/4-pillars-puzzle.pdf) or [PostScript](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/4-pillars-puzzle.ps) |
| flat 25 % gray, black toner only: easiest to print and decode | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/5-gray.pdf) or [PostScript](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/5-gray.ps) |
| printer calibration sheet | [PDF](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/6-calibration.pdf) or [PostScript](https://github.com/jeffbreidenbach/astrolabel/releases/download/sample-charts/6-calibration.ps) |

**PostScript** gives the best results, if your printer speaks PostScript 3.
Send it straight to the printer's network address:

```bash
nc -N my-printer.local 9100 < 1-pillars.ps
```

**PDF** works with any printer. Print at Actual Size (100 %), not Fit to Page.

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

ls -l "$out/print" "$out/previews" "$out/screen"
