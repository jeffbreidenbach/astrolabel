#!/usr/bin/env python3
"""Sheet "composite-black": dark code lines made of color toners instead of
black toner, so misregistration cannot open white slivers.

The HL-3170CDW clears color under black toner (even when sent KCMY planes
directly), and its color toners drift up to a pixel or so against black.
Wherever color runs up to a black line the drift uncovers paper on one side,
more for one line direction than the other: one cell direction loses color.
A dark line made by adding the missing color toners on top of the region's
own color clears nothing; a drift only slides toner around, and the
region's color stays continuous.

PCL KCMY raster, 1 bit per toner. Each patch: left half lines 22.5 deg,
right half 112.5 deg. Columns:
  K line           black toner line, color cleared under it (as today);
  K line, shift 1  same, color planes shifted 1 px right of black on purpose;
  CMY line         line = the color toners the region lacks, on top of it;
  CMY line, shift 1  same, the added toners shifted 1 px right on purpose.
Rows: cyan, magenta, yellow, blue (C+M), red (M+Y), green (C+Y) at full
coverage with lines 0.40 wide; then cyan and yellow with lines 0.25.

Usage: composite_black_sheet.py <out-dir>; send <out-dir>/composite-black.pcl
with tools/raw-print.sh.
"""
import datetime, os, sys
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
NAME = "composite-black"
DPI = 600
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(12) // 8 * 8
STEP = PATCH + mm(5)
ROWH = PATCH + mm(7)
SPACING = 8 / np.sqrt(2)
W = 4800
X0 = mm(45)
TOP = mm(50)

gy, gx = np.mgrid[0:PATCH, 0:PATCH] + 0.5
t = np.where(gx < PATCH // 2, np.radians(22.5), np.radians(112.5))
u = gx * np.sin(t) + gy * np.cos(t)
d = np.abs(np.mod(u + SPACING / 2, SPACING) - SPACING / 2)

ROWS = [("cyan", "C", 0.40), ("magenta", "M", 0.40), ("yellow", "Y", 0.40), ("blue", "CM", 0.40),
        ("red", "MY", 0.40), ("green", "CY", 0.40), ("cyan", "C", 0.25), ("yellow", "Y", 0.25)]
COLS = ["K line", "K line, shift 1", "CMY line", "CMY line, shift 1"]
H = len(ROWS) * ROWH
planes = {p: np.zeros((H, W), bool) for p in "KCMY"}
labels = []
labels.append((mm(18), mm(30), f"Sheet: {NAME}   {datetime.date.today().isoformat()}   (PCL KCMY, after auto-registration)"))
labels.append((mm(18), mm(35), "Dark lines of black toner vs of color toners. Each patch: left half 22.5 deg, right half 112.5 deg."))
labels.append((mm(18), mm(40), "Shift 1: toners moved 1 px right on purpose, as a drifting printer would."))
for i, c in enumerate(COLS):
    labels.append((X0 + i * STEP, TOP - mm(2), c))
full = np.ones((PATCH, PATCH), bool)
for r, (name, have, k) in enumerate(ROWS):
    y = r * ROWH
    labels.append((mm(18), TOP + y + PATCH // 2, f"{name} K{k:.2f}"))
    line = d < k * SPACING / 2
    for i, col in enumerate(COLS):
        x = X0 + i * STEP
        shift = 1 if "shift" in col else 0
        sl = (slice(y, y + PATCH), slice(x, x + PATCH))
        if col.startswith("K"):
            planes["K"][sl] |= line
            for p in have:
                planes[p][sl] |= np.roll(full & ~line, shift, axis=1) & full
        else:
            for p in have:
                planes[p][sl] |= full
            for p in "CMY":
                if p not in have:
                    planes[p][sl] |= np.roll(line, shift, axis=1)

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
        dd = packbits(packed[p][y].tobytes())
        pcl += E + b"*b%dV" % len(dd) + dd
    dd = packbits(packed["Y"][y].tobytes())
    pcl += E + b"*b%dW" % len(dd) + dd
pcl += E + b"*rC" + E + b"*r1U" + E + b"E" + E + b"%-12345X@PJL EOJ\r\n" + E + b"%-12345X"
open(f"{out}/{NAME}.pcl", "wb").write(pcl)
rgb = np.ones((H, W, 3))
rgb[..., 0] -= planes["C"]; rgb[..., 1] -= planes["M"]; rgb[..., 2] -= planes["Y"]
rgb = np.clip(rgb, 0, 1) * (~planes["K"])[..., None]
Image.fromarray((rgb * 255).astype(np.uint8)).resize((W // 4, H // 4), Image.BOX).save(f"{out}/{NAME}-preview.png")
print("ok", len(pcl), "bytes")
