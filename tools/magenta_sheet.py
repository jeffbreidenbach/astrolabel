#!/usr/bin/env python3
"""Which RGB value does the printer print as solid magenta (no screen)?

Pure sRGB magenta (255,0,255) comes out screened on the HL-3170CDW: 2 px
diagonal lines break into dashes along the printer's own screen. This sheet
tries RGB values near it, and for red and blue (magenta overlaps), each as a
solid patch and 2 px lines both diagonals, 8 px apart. Under a microscope,
the right value gives unbroken lines.

Usage: magenta_sheet.py <out-dir>
"""
import os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
DPI = 600
mm = lambda v: round(v * DPI / 25.4)
P = mm(10)
cands = {
    "magenta": [(255, 0, 255), (255, 0, 230), (255, 0, 200), (255, 0, 170), (255, 0, 140), (230, 0, 255), (200, 0, 255), (230, 0, 200)],
    "red": [(255, 0, 0), (230, 0, 0), (255, 0, 40), (255, 30, 0), (200, 0, 0)],
    "blue": [(0, 0, 255), (0, 0, 230), (40, 0, 255), (0, 30, 255), (0, 0, 200)],
}
W, H = 5100, 6600
page = np.full((H, W, 3), 255, np.uint8)
gy, gx = np.mgrid[0:P, 0:P]
pats = [np.ones((P, P), bool), np.mod(gx + gy, 8) < 2, np.mod(gx - gy, 8) < 2]
texts = []
left, top = mm(14), mm(24)
y = top
for name, lst in cands.items():
    texts.append((left, y - mm(3), 8, f"{name}: solid, 2 px /, 2 px \\\\ per candidate"))
    for i, rgb in enumerate(lst):
        col, row = i % 4, i // 4
        x0 = left + col * (3 * P + mm(10))
        y0 = y + row * (P + mm(9))
        for j, m in enumerate(pats):
            x = x0 + j * (P + mm(1))
            page[y0:y0 + P, x:x + P][m] = rgb
        texts.append((x0, y0 + P + mm(4), 7, f"{rgb[0]},{rgb[1]},{rgb[2]}"))
    y += ((len(lst) + 3) // 4) * (P + mm(9)) + mm(10)
# 8-bit RGB image: the printer sees exactly these values.
data = zlib.compress(page.tobytes(), 6)
PT = 72 / DPI
ops = [f"q {W*PT:.4f} 0 0 {H*PT:.4f} 0 0 cm /Im0 Do Q"]
for x, yy, size, t in texts:
    ops.append(f"BT /F1 {size} Tf 0 g {x*PT:.2f} {(H-yy)*PT:.2f} Td ({t}) Tj ET")
content = ("\n".join(ops) + "\n").encode()
objs = [
    b"<< /Type /Catalog /Pages 2 0 R >>",
    b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Im0 6 0 R >> /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
    b"<< /Length %d >>\nstream\n" % len(content) + content + b"endstream",
    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceRGB /BitsPerComponent 8 /Interpolate false /Filter /FlateDecode /Length %d >>\nstream\n" % (W, H, len(data)) + data + b"\nendstream",
]
pdf, offs = b"%PDF-1.4\n", []
for i, o in enumerate(objs):
    offs.append(len(pdf))
    pdf += b"%d 0 obj\n" % (i + 1) + o + b"\nendobj\n"
x = len(pdf)
pdf += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1) + b"".join(b"%010d 00000 n \n" % o for o in offs)
pdf += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
open(f"{out}/magenta.pdf", "wb").write(pdf)
Image.fromarray(page).resize((W // 6, H // 6), Image.BOX).save(f"{out}/magenta-preview.png")
print("ok")
