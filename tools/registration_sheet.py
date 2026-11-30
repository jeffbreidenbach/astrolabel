#!/usr/bin/env python3
"""Toner registration sheet for line charts.

Each patch has black lines 3 px wide per row with one colored toner's lines
on the same centers, 2 px wide: in register the color hides under black. Cells turn their lines +45° or -45° at random, as
in a chart. The colored plane is shifted by (dx, dy) device pixels against
black: one 7 x 7 block per toner, dx -3..3 across, dy -3..3 down (positive =
color moved right / down on the sheet).

Where the printer lays that toner down exactly on black, the patch shows the
least color (nearly black and white). Off register the color peeks out beside
the black lines, more in one line direction than the other (blotchy). The
printer's offset is the least colorful patch.

Usage: registration_sheet.py <out-dir>
"""
import os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
DPI, CELL, PERIOD = 600, 16, 8
START = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15]
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(8.0) // CELL * CELL
STEP = PATCH + mm(1.6)
K_COV, C_COV = 0.375, 0.25
rng = np.random.default_rng(7)

def plane(bits, cov, w, h):
    gy, gx = np.mgrid[0:h, 0:w]
    b = bits[gy // CELL, gx // CELL]
    u = np.where(b == 1, gx + gy + 1, gx - gy)
    v = np.where(b == 1, gx - gy, gx + gy + 1)
    start = np.array(START)[(v // 2) % 16] / 16.0 - 15.0 / 32.0
    t = u + start
    wd = cov * PERIOD
    return np.mod(t + wd / 2, PERIOD) < wd

def patch(dx, dy):
    pad = 8
    n = PATCH + 2 * pad
    bits = rng.integers(0, 2, (n // CELL + 2, n // CELL + 2))
    k = plane(bits, K_COV, n, n)
    c = plane(bits, C_COV, n, n)
    c = np.roll(c, (dy, dx), axis=(0, 1))
    s = np.s_[pad:pad + PATCH, pad:pad + PATCH]
    return k[s], c[s]

W, H = 5100, 6600
page = np.ones((H, W, 3), bool)  # True = paper in that RGB channel
texts = []
blocks = [("cyan", 0, mm(14), mm(22)), ("magenta", 1, mm(14) + 7 * STEP + mm(12), mm(22)),
          ("yellow", 2, mm(14), mm(22) + 7 * STEP + mm(18))]
PT = 72 / DPI
for name, ch, bx, by in blocks:
    texts.append((bx, by - mm(9), 9, f"{name}: color shifted dx px right (columns), dy px down (rows)"))
    for i, d in enumerate(range(-3, 4)):
        texts.append((bx + i * STEP + PATCH // 2 - 20, by - mm(2.5), 7, f"{d:+d}"))
        texts.append((bx - mm(5), by + i * STEP + PATCH // 2 + 20, 7, f"{d:+d}"))
    for r, dy in enumerate(range(-3, 4)):
        for c, dx in enumerate(range(-3, 4)):
            k, col = patch(dx, dy)
            x, y = bx + c * STEP, by + r * STEP
            region = page[y:y + PATCH, x:x + PATCH]
            # The toner's RGB channel goes dark where it prints (cyan = no red).
            region[..., ch] &= ~col
            region[k] = False  # black: RGB black, printed with black toner
texts.append((mm(14) + 7 * STEP + mm(12), mm(22) + 7 * STEP + mm(18) + mm(4), 8,
              "In each block, the least colorful patch marks where the printer puts that toner."))

bits = np.packbits(page.reshape(H, W * 3), axis=1).tobytes()
data = zlib.compress(bits, 6)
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
open(f"{out}/registration.pdf", "wb").write(pdf)
Image.fromarray(page.astype(np.uint8) * 255).resize((W // 6, H // 6), Image.BOX).save(f"{out}/registration-preview.png")
Image.fromarray(page[mm(22):mm(22) + 2 * STEP, mm(14) + 3 * STEP:mm(14) + 4 * STEP].astype(np.uint8) * 255).save(f"{out}/zoom.png")
print("ok", PATCH, STEP)
