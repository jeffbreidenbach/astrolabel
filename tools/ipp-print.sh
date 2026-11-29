#!/bin/sh
# Prints an Astrolabe PDF straight to a driverless (IPP Everywhere) printer
# as 600 dpi PWG raster, bypassing the CUPS queue.
#
# Why: through CUPS, a driverless queue may convert to Apple raster (URF),
# and some printers (seen on a Brother HL-3170CDW) accept a dense full-page
# chart in that form, report it printed, and print nothing. The same page
# as PWG raster prints.
#
# Usage: tools/ipp-print.sh chart.pdf PRINTER-URI [gray|color]
#   PRINTER-URI: the printer's own IPP address, for example
#   ipp://NAME.local./ipp/print (list with: lpinfo --include-schemes dnssd -v,
#   or ippfind).
set -eu
pdf=$1
uri=$2
mode=${3:-gray}
case $mode in
gray) cs=18 ;;  # sGray, 8 bits
color) cs=19 ;; # sRGB, 8 bits
*) echo "mode must be gray or color" >&2; exit 2 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
gs -q -dSAFER -dNOPAUSE -dBATCH -sDEVICE=pwgraster -r600 \
    -dcupsColorSpace=$cs -dcupsBitsPerColor=8 \
    -sOutputFile="$tmp/page.pwg" "$pdf"
ipptool -tv -f "$tmp/page.pwg" -d filetype=image/pwg-raster "$uri" print-job.test |
    grep -E 'status-code|job-id|\[(PASS|FAIL)\]'
