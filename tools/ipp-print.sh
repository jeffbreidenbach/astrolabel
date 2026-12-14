#!/bin/sh
# Prints an Astrolabel PDF straight to a driverless (IPP Everywhere) printer
# as 600 dpi PWG raster of just the printable area, bypassing the CUPS queue.
#
# Why: a printer given a full-page raster may shrink it to fit inside its
# margins (a Brother HL-3170CDW shrinks Letter about 5%). Resampled, the
# chart's hatching beats against the printer's pixels in a faint grid, and the
# code suffers. Cropped to the printable area, every pixel prints 1:1 and
# only the strip under the margins is lost, which a chart does not mind.
# Also, through CUPS a driverless queue may send Apple raster (URF), which
# the same printer took, reported printed, and did not print.
#
# Usage: tools/ipp-print.sh chart.pdf [PRINTER-URI] [gray|color]
#   PRINTER-URI: the printer's own IPP address, for example
#   ipp://NAME.local:631/ipp/print. Without it, the one printer ippfind
#   finds on the network; with several, it lists them to choose from.
set -eu
pdf=$1
shift
case ${1:-} in
"" | gray | color)
    found=$(ippfind -T 5 2>/dev/null || true)
    case $(printf '%s\n' "$found" | grep -c . || true) in
    1) uri=$found; echo "printer $uri" ;;
    0) echo "no IPP printer found; give its address (PRINTER-URI)" >&2; exit 2 ;;
    *) printf 'several printers; give one as PRINTER-URI:\n%s\n' "$found" >&2; exit 2 ;;
    esac
    ;;
*) uri=$1; shift ;;
esac
mode=${1:-gray}
case $mode in
gray) cs=18 ;;  # sGray, 8 bits
color) cs=19 ;; # sRGB, 8 bits
*) echo "mode must be gray or color" >&2; exit 2 ;;
esac

# The printer's largest margin on any side, in hundredths of a millimeter
# (the smallest it supports on each side); 4.32 mm if it does not say.
attrs=$(ipptool -tv "$uri" get-printer-attributes.test 2>/dev/null || true)
margin=$(printf '%s\n' "$attrs" |
    sed -nE 's/.*media-(left|right|top|bottom)-margin-supported \(.*\) = //p' |
    awk -F, '{ m = $1; for (i = 2; i <= NF; i++) if ($i < m) m = $i; if (m > max) max = m } END { print (NR ? max : 432) }')

# Page size (points) from the PDF, less the margins.
set -- $(pdfinfo "$pdf" | sed -n 's/^Page size: *\([0-9.]*\) x \([0-9.]*\) pts.*/\1 \2/p')
m=$(echo "$margin" | awk '{ printf "%.4f", $1 / 2540 * 72 }')
w=$(echo "$1 $m" | awk '{ printf "%.4f", $1 - 2 * $2 }')
h=$(echo "$2 $m" | awk '{ printf "%.4f", $1 - 2 * $2 }')
echo "printable area ${w} x ${h} pt (margins $(echo "$margin" | awk '{ printf "%.2f", $1 / 100 }') mm)"

# PageOffset moves the page left by the margin (-x) and down by it (+y),
# so the margins are cut evenly on all sides.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
gs -q -dSAFER -dNOPAUSE -dBATCH -sDEVICE=pwgraster -r600 \
    -dcupsColorSpace=$cs -dcupsBitsPerColor=8 \
    -dDEVICEWIDTHPOINTS="$w" -dDEVICEHEIGHTPOINTS="$h" -dFIXEDMEDIA \
    -sOutputFile="$tmp/page.pwg" \
    -c "<</PageOffset [-$m $m]>> setpagedevice" -f "$pdf" >"$tmp/gs.log" 2>&1 || {
    grep -v '^INFO' "$tmp/gs.log" >&2
    echo "gs failed to render $pdf" >&2
    exit 1
}
grep -v '^INFO' "$tmp/gs.log" || true
[ -s "$tmp/page.pwg" ] || { echo "gs wrote no page for $pdf" >&2; exit 1; }
# A printer still busy with the last job refuses new ones for a while:
# try again every 15 s, up to 5 minutes.
for try in $(seq 20); do
    out=$(ipptool -tv -f "$tmp/page.pwg" -d filetype=image/pwg-raster "$uri" print-job.test 2>&1 || true)
    if printf '%s\n' "$out" | grep -q 'server-error-busy'; then
        echo "printer busy; trying again in 15 s"
        sleep 15
        continue
    fi
    printf '%s\n' "$out" | grep -E 'status-code|job-id|\[(PASS|FAIL)\]' || true
    printf '%s\n' "$out" | grep -q 'job-id' && exit 0
    echo "print failed:" >&2
    printf '%s\n' "$out" | tail -5 >&2
    exit 1
done
echo "printer still busy after 5 minutes" >&2
exit 1
