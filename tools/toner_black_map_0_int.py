#!/usr/bin/env python3
"""Sheet "toner-black-map-0-int": colored lines with black inside, at 0 / 90
degrees, every line a whole number of pixels wide.

Like toner-black-map (tools/toner_black_map.py): each patch has horizontal
lines in its left half and vertical lines in its right half, 6 px apart, so a
difference between directions shows as a step between the halves. Unlike
toner-black-map-0-v2 there is no fractional width at all (no fringe rows,
which lined up from line to line into a 16 px moire): every line is the same
whole number of pixels, so the coverages are coarse:

  color lines 3, 4, 5 px or solid (0.50, 0.67, 0.83, 1.0) across,
  black inside none, 1 or 2 px (0, 0.17, 0.33) down;
  black alone 1, 2, 3, 4 px (0.17, 0.33, 0.50, 0.67).

Usage: toner_black_map_0_int.py <out-dir>
"""
import datetime, os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
NAME = "toner-black-map-0-int"
DPI, S = 600, 6
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(12) // 12 * 12
STEP = PATCH + mm(2.5)
DOWN = mm(15)
COLS = [3, 4, 5, 6]
ROWS = [0, 1, 2]

def lines(w, n):
    """w px lines every S px, centered on u = 0 (an odd pixel to one side);
    horizontal in the left half, vertical in the right."""
    if w <= 0:
        return np.zeros((n, n), bool)
    gy, gx = np.mgrid[0:n, 0:n]
    u = np.where(gx < n // 2, gy, gx)
    return np.mod(u + w // 2, S) < w

W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
texts = []
bw = len(COLS) * STEP
x0, y0 = mm(22), mm(40) + DOWN
blocks = [("cyan", 0, x0, y0), ("magenta", 1, x0 + bw + mm(20), y0), ("yellow", 2, x0, y0 + len(ROWS) * STEP + mm(22))]
texts.append((x0, mm(14) + DOWN, 11, f"Sheet: {NAME}   {datetime.date.today().isoformat()}"))
texts.append((x0, mm(20) + DOWN, 8, "Whole-pixel lines 6 px apart: left half horizontal, right half vertical. Color line width across, black inside down."))
for name, ch, bx, by in blocks:
    texts.append((bx, by - mm(7), 9, name))
    for i, c in enumerate(COLS):
        texts.append((bx + i * STEP, by - mm(1.5), 7, "solid" if c >= S else f"{c} px ({c / S:.2f})"))
    for j, k in enumerate(ROWS):
        texts.append((bx - mm(11), by + j * STEP + PATCH // 2 + 20, 7, f"K {k} px"))
        for i, c in enumerate(COLS):
            x, y = bx + i * STEP, by + j * STEP
            reg = page[y:y + PATCH, x:x + PATCH]
            reg[..., ch] &= ~(np.ones((PATCH, PATCH), bool) if c >= S else lines(c, PATCH))
            reg[lines(k, PATCH)] = False
bx, by = blocks[1][2], blocks[2][3]
texts.append((bx, by - mm(7), 9, "black alone"))
for i, k in enumerate([1, 2, 3, 4]):
    x = bx + i * STEP
    texts.append((x, by - mm(1.5), 7, f"{k} px ({k / S:.2f})"))
    page[by:by + PATCH, x:x + PATCH][lines(k, PATCH)] = False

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
