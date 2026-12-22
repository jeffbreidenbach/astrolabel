#!/bin/sh
# Copies a debug build's logs and saved frames (its Documents folder) from the
# connected iPhone into the folder given (default: out/iphone). Run it on the Mac.
set -eu
to=${1:-"$(dirname "$0")/../out/iphone"}
mkdir -p "$to"
id=${DEVICE:-$(xcrun devicectl list devices | sed -n 's/.* \([0-9A-F]\{8\}-[0-9A-F]\{16\}\) .*/\1/p' | head -1)}
[ -n "$id" ] || { echo "no iPhone found; set DEVICE to its UDID" >&2; exit 1; }
xcrun devicectl device copy from --device "$id" --domain-type appDataContainer \
    --domain-identifier org.jab.astrolabel.debug --source Documents --destination "$to"
ls -la "$to"
