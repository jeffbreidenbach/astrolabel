#!/usr/bin/env python3
"""Black line tone by line direction.

The HL-3170CDW prints black lines running "\\" (down-right) noticeably wider
than the same lines running "/", while colored toners print alike either way.
This sheet measures black's tone curve for each direction with the chart's
own line geometry (turn 8/16, the chart's start phases), every cell forced to
one direction:

  rows 1-2: black alone, coverage 0.10-0.75, "/" then "\\"
  rows 3-4: the same black inside cyan lines at 0.9 (as in a chart's cyan),
            "/" then "\\"

Usage: black_direction_sheet.py <out-dir>; photograph square-on.
"""
import os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
DPI, CELL, PERIOD = 600, 16, 8
START = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15]
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(14) // CELL * CELL
STEP = PATCH + mm(2.5)
LEVELS = [0.10, 0.15, 0.20, 0.25, 0.30, 0.35, 0.40, 0.45, 0.50, 0.60, 0.75]

def plane(bit, cov, n):
    gy, gx = np.mgrid[0:n, 0:n]
    if bit == 1:  # "/": u = gx + gy + 1 (as encode_lines_cmyk, bit 1)
        u, v = gx + gy + 1, gx - gy
    else:  # "\": u = gx - gy
        u, v = gx - gy, gx + gy + 1
    start = np.array(START)[(v // 2) % 16] / 16.0 - 15.0 / 32.0
    t = u + start
    w = cov * PERIOD
    return np.mod(t + w / 2, PERIOD) < w

W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
texts = []
left, top = (W - (len(LEVELS) * STEP - mm(2.5))) // 2, mm(30)
rows = [("black alone, lines /", 1, None), ("black alone, lines \\\\", 0, None),
        ("black in cyan 0.9, lines /", 1, 0.9), ("black in cyan 0.9, lines \\\\", 0, 0.9)]
for i, lv in enumerate(LEVELS):
    texts.append((left + i * STEP + PATCH // 2 - 40, top - mm(2), 7, f"{lv:.2f}"))
for r, (label, bit, cyan) in enumerate(rows):
    y = top + r * (STEP + mm(6))
    texts.append((left, y + PATCH + mm(4), 8, label))
    for i, lv in enumerate(LEVELS):
        x = left + i * STEP
        k = plane(bit, lv, PATCH)
        reg = page[y:y + PATCH, x:x + PATCH]
        if cyan is not None:
            reg[..., 0] &= ~plane(bit, cyan, PATCH)
        reg[k] = False
texts.append((left, mm(16), 9, "Black line coverage by line direction (top labels: black coverage)"))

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
open(f"{out}/black-direction.pdf", "wb").write(pdf)
Image.fromarray(page.astype(np.uint8) * 255).resize((W // 6, H // 6), Image.BOX).save(f"{out}/black-direction-preview.png")
import json
json.dump({"left": left, "top": top, "step": STEP, "row_step": STEP + mm(6), "patch": PATCH, "levels": LEVELS,
           "rows": [r[0] for r in rows]}, open(f"{out}/layout.json", "w"))
print("ok", PATCH, STEP)
