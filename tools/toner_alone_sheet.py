#!/usr/bin/env python3
"""Sheet "toner-alone": which toners turn patchy in chart geometry?

Each patch is chart-like (the chart's line geometry, random cell directions)
with a single toner at one coverage; blotches mean that toner prints its
lines differently by direction. The last rows add black lines inside cyan.

Rows: cyan, magenta, yellow, black alone at 0.3, 0.45, 0.6, 0.75, 0.9;
then cyan 0.6 and 0.9 with black 0.2 and 0.45 inside.

Usage: toner_alone_sheet.py <out-dir>
"""
import datetime, os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
NAME = "toner-alone"
DPI, CELL, PERIOD = 600, 16, 8
START = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15]
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(16) // CELL * CELL
STEP = PATCH + mm(4)
rng = np.random.default_rng(13)

def lines(bits, cov, n):
    gy, gx = np.mgrid[0:n, 0:n]
    b = bits[gy // CELL, gx // CELL]
    u = np.where(b == 1, gx + gy + 1, gx - gy)
    v = np.where(b == 1, gx - gy, gx + gy + 1)
    start = np.array(START)[(v // 2) % 16] / 16.0 - 15.0 / 32.0
    w = cov * PERIOD
    return np.mod(u + start + w / 2, PERIOD) < w

LEVELS = [0.3, 0.45, 0.6, 0.75, 0.9]
# (label, channel index for the color or None, [(color cov, black cov)])
rows = [(f"{n} alone", ch, [(c, 0.0) for c in LEVELS]) for n, ch in (("cyan", 0), ("magenta", 1), ("yellow", 2))]
rows.append(("black alone", None, [(0.0, c) for c in LEVELS]))
rows.append(("cyan 0.6 with black 0.10 / 0.20 / 0.30 / 0.45", 0, [(0.6, 0.1), (0.6, 0.2), (0.6, 0.3), (0.6, 0.45)]))
rows.append(("cyan 0.9 with black 0.10 / 0.20 / 0.30 / 0.45", 0, [(0.9, 0.1), (0.9, 0.2), (0.9, 0.3), (0.9, 0.45)]))

W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
texts = []
left, top = mm(16), mm(34)
texts.append((left, mm(14), 11, f"Sheet: {NAME}   {datetime.date.today().isoformat()}"))
texts.append((left, mm(20), 8, "Chart-like patches, random line direction per cell. Which patches look blotchy?"))
for r, (label, ch, cells) in enumerate(rows):
    y = top + r * (STEP + mm(6))
    texts.append((left, y + PATCH + mm(4.5), 8, label))
    for i, (c, k) in enumerate(cells):
        x = left + i * STEP
        bits = rng.integers(0, 2, (PATCH // CELL + 1, PATCH // CELL + 1))
        reg = page[y:y + PATCH, x:x + PATCH]
        if c > 0:
            reg[..., ch] &= ~lines(bits, c, PATCH)
        if k > 0:
            reg[lines(bits, k, PATCH)] = False
        tag = (f"{c:.2f}" if c > 0 else "") + (" + K " if c > 0 and k > 0 else "") + (f"{k:.2f}" if k > 0 else "")
        texts.append((x, y - mm(1.2), 6, tag))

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
