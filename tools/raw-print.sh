#!/bin/sh
# Sends a ready-made printer job (PJL/PCL) unchanged to a printer's raw
# port 9100. No conversion, no driver: the bytes are the job.
# Usage: tools/raw-print.sh FILE HOST
set -eu
python3 - "$1" "$2" <<'EOF'
import socket, sys
data = open(sys.argv[1], "rb").read()
with socket.create_connection((sys.argv[2], 9100), timeout=30) as s:
    s.sendall(data)
    s.shutdown(socket.SHUT_WR)
print(f"sent {len(data)} bytes to {sys.argv[2]}:9100")
EOF
