#!/usr/bin/env python3
"""Sheet "pcl-kcmy": can we drive each toner directly, with color under black?

Everything else we print goes in as sRGB raster, so the printer converts our
colors to toner and screens any toner that does not come out at 100%. This
sheet goes in as PCL with a 4-plane KCMY raster (PCL "simple color" -4),
1 bit per toner per pixel. If the printer honors it, every dot is 0 or 100%
of one toner, nothing gets screened, and cyan can run under black.

Rows (each patch half 22.5 deg lines, half 112.5 deg; black at 0.25 / 0.40):
  magenta check: solid; 1 px and 2 px lines at 0 and 45 deg (sRGB magenta
                 printed holes, broken lines);
  cyan, magenta, yellow: color 1.0 with black lines, color cut out under
                 black (as now) vs color running under black;
  black alone.

Usage: pcl_kcmy_sheet.py <out-dir>; then send <out-dir>/pcl-kcmy.pcl raw to
port 9100 (tools/raw-print.sh).
"""
import datetime, os, sys
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
NAME = "pcl-kcmy"
DPI = 600
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(14) // 8 * 8
STEP = PATCH + mm(5)
SPACING = 8 / np.sqrt(2)
W = 4800                       # raster width, px (8 in)
X0 = mm(30)                    # patches start here within the raster
TOP = mm(45)                   # raster starts this far down the page
ROWH = PATCH + mm(9)

def lines(cov, n, angles=(22.5, 112.5)):
    gy, gx = np.mgrid[0:n, 0:n] + 0.5
    t = np.where(gx < n // 2, np.radians(angles[0]), np.radians(angles[1]))
    u = gx * np.sin(t) + gy * np.cos(t)
    w = cov * SPACING
    return np.mod(u + w / 2, SPACING) < w

def straight(wpx, n, angle):
    gy, gx = np.mgrid[0:n, 0:n]
    u = gy if angle == 0 else gx + gy
    return np.mod(u, 8) < wpx

rows = []   # (label, [(patch label, {plane: mask})])
P = PATCH
full = np.ones((P, P), bool)
rows.append(("magenta alone: solid, 1 px 0, 1 px 45, 2 px 0, 2 px 45 deg",
             [("solid", {"M": full}), ("1px 0", {"M": straight(1, P, 0)}), ("1px 45", {"M": straight(1, P, 45)}),
              ("2px 0", {"M": straight(2, P, 0)}), ("2px 45", {"M": straight(2, P, 45)})]))
for c in ("C", "M", "Y"):
    cells = []
    for k in (0.25, 0.40):
        kl = lines(k, P)
        cells.append((f"K{k:.2f} cut", {c: ~kl, "K": kl}))
        cells.append((f"K{k:.2f} under", {c: full, "K": kl}))
    name = {"C": "cyan", "M": "magenta", "Y": "yellow"}[c]
    rows.append((f"{name} 1.0 + black lines: color cut out under black / color under black", cells))
rows.append(("black alone 0.25, 0.40", [("K0.25", {"K": lines(0.25, P)}), ("K0.40", {"K": lines(0.40, P)})]))

H = len(rows) * ROWH
planes = {p: np.zeros((H, W), bool) for p in "KCMY"}
labels = []   # (x, y page px, text)
today = datetime.date.today().isoformat()
labels.append((X0, mm(30), f"Sheet: {NAME}   {today}   (PCL KCMY raster, 1 bit per toner)"))
labels.append((X0, mm(36), "Each patch: left half lines 22.5 deg, right half 112.5 deg."))
for r, (label, cells) in enumerate(rows):
    y = r * ROWH + mm(5)
    labels.append((X0, TOP + y - mm(1.5), label))
    for i, (tag, masks) in enumerate(cells):
        x = X0 + i * STEP
        labels.append((x, TOP + y + PATCH + mm(3), tag))
        for p, m in masks.items():
            planes[p][y:y + P, x:x + P] |= m

def packbits(row):
    out, i, n = bytearray(), 0, len(row)
    while i < n:
        j = i
        while j + 1 < n and row[j + 1] == row[i] and j - i < 127:
            j += 1
        if j > i:
            out += bytes([257 - (j - i + 1), row[i]]); i = j + 1
        else:
            j = i
            while j < n and j - i < 128 and not (j + 1 < n and row[j + 1] == row[j]):
                j += 1
            out += bytes([j - i - 1]) + row[i:j]; i = j
    return bytes(out)

E = b"\x1b"
pcl = bytearray(E + b"%-12345X@PJL JOB NAME=\"" + NAME.encode() + b"\"\r\n@PJL ENTER LANGUAGE=PCL\r\n")
pcl += E + b"E" + E + b"&l2A" + E + b"&l0O" + E + b"&u600D" + E + b"(s0p16h10v0s0b3T"
for x, y, t in labels:
    pcl += E + b"*p%dx%dY" % (x, y) + t.encode()
pcl += E + b"*t600R" + E + b"*r%dS" % W + E + b"*r%dT" % H + E + b"*r-4U"
pcl += E + b"*p0x%dY" % TOP + E + b"*r1A" + E + b"*b2M"
packed = {p: np.packbits(planes[p], axis=1) for p in "KCMY"}
for y in range(H):
    for p in "KCM":
        d = packbits(packed[p][y].tobytes())
        pcl += E + b"*b%dV" % len(d) + d
    d = packbits(packed["Y"][y].tobytes())
    pcl += E + b"*b%dW" % len(d) + d
pcl += E + b"*rC" + E + b"*r1U" + E + b"E" + E + b"%-12345X@PJL EOJ\r\n" + E + b"%-12345X"
open(f"{out}/{NAME}.pcl", "wb").write(pcl)

# preview: paper minus toners
rgb = np.ones((H, W, 3))
rgb[..., 0] -= planes["C"]; rgb[..., 1] -= planes["M"]; rgb[..., 2] -= planes["Y"]
rgb = np.clip(rgb, 0, 1) * (~planes["K"])[..., None]
Image.fromarray((rgb * 255).astype(np.uint8)).resize((W // 4, H // 4), Image.BOX).save(f"{out}/{NAME}-preview.png")
print("ok", len(pcl), "bytes")
