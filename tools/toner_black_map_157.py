#!/usr/bin/env python3
"""Sheet "toner-black-map-157": toner-black-map-22 mirrored left to right: lines at 157.5 (left half) and 67.5 degrees (right half).

Same layout as toner-black-map (tools/toner_black_map.py) but each patch's
left half has lines 22.5 degrees from horizontal and its right half lines at
112.5 degrees (orthogonal), at the chart's line spacing (8 px along a row at
45 degrees, so 5.66 px apart), plain lines without the chart's start phases.
A fourth block is black alone. Original description follows.

Sheet "toner-black-map": where do colored lines with black inside turn patchy?

On the HL-3170CDW each toner alone prints chart lines evenly in both
directions, but black 0.30 or wider inside cyan turns patchy (black eats the
cyan around it, more in one line direction). This maps it: one block per
toner (cyan, magenta, yellow), color coverage 0.5-1.0 across, black
0.10-0.40 down. Each patch has lines running "/" in its left half and "\\"
in its right half (the chart's line geometry), so a direction difference
shows as a step between the halves.

Usage: toner_black_map.py <out-dir>; photograph square-on, whole sheet.
"""
import datetime, json, os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
NAME = "toner-black-map-157"
DPI, CELL, PERIOD = 600, 16, 8
START = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15]
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(12) // CELL * CELL
STEP = PATCH + mm(2.5)
COLS = [0.5, 0.6, 0.7, 0.8, 0.9, 1.0]
ROWS = [0.10, 0.15, 0.20, 0.25, 0.30, 0.40]
DOWN = mm(15)  # clear of the printer's top edge

SPACING = PERIOD / np.sqrt(2)  # px between lines, as the chart's

def lines(bits, cov, n):
    if cov >= 1.0:
        return np.ones((n, n), bool)
    gy, gx = np.mgrid[0:n, 0:n] + 0.5  # pixel centers
    # Line direction (cos t, -sin t) on the page (y down); u runs across it.
    t = np.where(gx < n // 2, np.radians(157.5), np.radians(67.5))
    u = gx * np.sin(t) + gy * np.cos(t)
    w = cov * SPACING
    return np.mod(u + w / 2, SPACING) < w

W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
texts = []
bw = len(COLS) * STEP
blocks = [("cyan", 0, mm(18), (mm(36) + DOWN)), ("magenta", 1, mm(18) + bw + mm(16), (mm(36) + DOWN)),
          ("yellow", 2, mm(18), (mm(36) + DOWN) + len(ROWS) * STEP + mm(20))]
texts.append((mm(18), mm(14) + DOWN, 11, f"Sheet: {NAME}   {datetime.date.today().isoformat()}"))
texts.append((mm(18), mm(20) + DOWN, 8, "Color line coverage across, black inside down. Each patch: left half lines at 157.5 deg, right half at 67.5 deg (toner-black-map-22 mirrored). Bottom right: black alone."))
layout = {"patch": PATCH, "step": STEP, "cols": COLS, "rows": ROWS, "blocks": {}}
for name, ch, bx, by in blocks:
    layout["blocks"][name] = [bx, by]
    texts.append((bx, by - mm(6), 9, name))
    for i, c in enumerate(COLS):
        texts.append((bx + i * STEP + PATCH // 2 - 30, by - mm(1.5), 7, f"{c:.1f}"))
    for j, k in enumerate(ROWS):
        texts.append((bx - mm(9), by + j * STEP + PATCH // 2 + 20, 7, f"K {k:.2f}"))
        for i, c in enumerate(COLS):
            x, y = bx + i * STEP, by + j * STEP
            bits = None
            reg = page[y:y + PATCH, x:x + PATCH]
            reg[..., ch] &= ~lines(bits, c, PATCH)
            reg[lines(bits, k, PATCH)] = False
bx, by = blocks[1][2], blocks[2][3]
layout["blocks"]["black"] = [bx, by]
texts.append((bx, by - mm(6), 9, "black alone"))
for j, k in enumerate(ROWS):
    texts.append((bx - mm(9), by + j * STEP + PATCH // 2 + 20, 7, f"K {k:.2f}"))
    y = by + j * STEP
    page[y:y + PATCH, bx:bx + PATCH][lines(None, k, PATCH)] = False
json.dump(layout, open(f"{out}/layout.json", "w"))

bits = np.packbits(page.reshape(H, W * 3), axis=1).tobytes()
data = zlib.compress(bits, 6)
PT = 72 / DPI
ops = [f"q {W*PT:.4f} 0 0 {H*PT:.4f} 0 0 cm /Im0 Do Q"]
for x, y, size, t in texts:
    ops.append(f"BT /F1 {size} Tf 0 g {x*PT:.2f} {(H-y)*PT:.2f} Td ({t}) Tj ET")
content = ("\n".join(ops) + "\n").encode()
objs = [
    b"<< /Type /Catalog /Pages 2 0 R >>",
    b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Im0 6 0 R >> /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
    b"<< /Length %d >>\nstream\n" % len(content) + content + b"endstream",
    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceRGB /BitsPerComponent 1 /Interpolate false /Filter /FlateDecode /Length %d >>\nstream\n" % (W, H, len(data)) + data + b"\nendstream",
]
pdf, offs = b"%PDF-1.4\n", []
for i, o in enumerate(objs):
    offs.append(len(pdf))
    pdf += b"%d 0 obj\n" % (i + 1) + o + b"\nendobj\n"
x = len(pdf)
pdf += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1) + b"".join(b"%010d 00000 n \n" % o for o in offs)
pdf += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
open(f"{out}/{NAME}.pdf", "wb").write(pdf)
Image.fromarray(page.astype(np.uint8) * 255).resize((W // 6, H // 6), Image.BOX).save(f"{out}/{NAME}-preview.png")
print("ok")
