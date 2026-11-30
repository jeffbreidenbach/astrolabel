#!/usr/bin/env python3
"""Sheet "black-null": how much narrower should black be in "\\" cells?

The HL-3170CDW prints black lines running "\\" (down-right) thicker than
lines running "/". In a chart, where each cell's direction follows its code,
that makes cell-sized blotches. Each patch here is chart-like (the chart's
line geometry, random cell directions) with black at coverage k in "/" cells
and k - d in "\\" cells; d runs across the columns. The evenest patch in a
row (no blotches) gives d for that row's color.

Rows: black 0.30 alone; black 0.45 in cyan 0.9 (the "cyan 40,158,158"
patch); black 0.20 in cyan 0.6.

Usage: black_null_sheet.py <out-dir>
"""
import datetime, os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
NAME = "black-null"
DPI, CELL, PERIOD = 600, 16, 8
START = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15]
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(16) // CELL * CELL
STEP = PATCH + mm(3)
DS = [-0.06, -0.03, 0.0, 0.03, 0.06, 0.09, 0.12, 0.15, 0.19, 0.23]
ROWS = [("black 0.30 alone", 0.30, None), ("black 0.45 in cyan 0.9", 0.45, 0.9), ("black 0.20 in cyan 0.6", 0.20, 0.6)]
rng = np.random.default_rng(11)

def lines(bits, cov_of_bit, n):
    gy, gx = np.mgrid[0:n, 0:n]
    b = bits[gy // CELL, gx // CELL]
    u = np.where(b == 1, gx + gy + 1, gx - gy)
    v = np.where(b == 1, gx - gy, gx + gy + 1)
    start = np.array(START)[(v // 2) % 16] / 16.0 - 15.0 / 32.0
    t = u + start
    w = np.where(b == 1, cov_of_bit[1], cov_of_bit[0]) * PERIOD
    return np.mod(t + w / 2, PERIOD) < w

W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
texts = []
left = (W - (len(DS) * STEP - mm(3))) // 2
top = mm(34)
today = datetime.date.today().isoformat()
texts.append((left, mm(14), 11, f"Sheet: {NAME}   {today}"))
texts.append((left, mm(20), 8, "Black narrower by d in cells whose lines run \\\\ (columns). Find the evenest patch in each row."))
for i, d in enumerate(DS):
    texts.append((left + i * STEP + PATCH // 2 - 60, top - mm(2), 8, f"d {d:+.2f}"))
for r, (label, k, cyan) in enumerate(ROWS):
    y = top + r * (STEP + mm(8))
    texts.append((left, y + PATCH + mm(4.5), 8, label))
    for i, d in enumerate(DS):
        x = left + i * STEP
        bits = rng.integers(0, 2, (PATCH // CELL + 1, PATCH // CELL + 1))
        reg = page[y:y + PATCH, x:x + PATCH]
        if cyan is not None:
            reg[..., 0] &= ~lines(bits, (cyan, cyan), PATCH)
        reg[lines(bits, (k - d, k), PATCH)] = False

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
print("ok", PATCH, STEP)
