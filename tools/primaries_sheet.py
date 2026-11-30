#!/usr/bin/env python3
"""Diagnostic sheet: does the printer print pure RGB colors as solid toner?

For each pure color (cyan, magenta, yellow, red, green, blue, black), one row:
a 12 mm solid patch, then patches of isolated lines 1, 2 and 3 px wide, 8 px
apart, at 0°, 90°, +45° and -45°. Under a microscope: a solid that shows
white specks or a pattern is being screened by the printer; lines that break
into dots or come and go are being re-screened.

Usage: primaries_sheet.py <out-dir>
"""
import os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
DPI = 600
mm = lambda v: round(v * DPI / 25.4)
P = mm(12)
GAP = mm(2)
W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
colors = [("cyan", (0, 1, 1)), ("magenta", (1, 0, 1)), ("yellow", (1, 1, 0)), ("red", (1, 0, 0)),
          ("green", (0, 1, 0)), ("blue", (0, 0, 1)), ("black", (0, 0, 0))]
gy, gx = np.mgrid[0:P, 0:P]
patterns = [("solid", np.ones((P, P), bool))]
for w in (1, 2, 3):
    for name, u in (("0", gy), ("90", gx), ("+45", gx + gy), ("-45", gx - gy)):
        patterns.append((f"{w}px {name}", np.mod(u, 8) < w))
texts = []
left, top = mm(12), mm(22)
for c, (name, rgb) in enumerate(patterns):
    texts.append((left + c * (P + GAP) // 1, top - mm(2), 5, name))
for r, (cname, rgb) in enumerate(colors):
    y = top + r * (P + mm(5))
    texts.append((left, y + P + mm(3), 7, cname))
    for c, (pname, mask) in enumerate(patterns):
        x = left + c * (P + GAP) // 1
        if x + P > W - mm(6):
            continue
        reg = page[y:y + P, x:x + P]
        for ch in range(3):
            if rgb[ch] == 0:
                reg[..., ch] &= ~mask
# 13 patterns at 14 mm each is 182 mm: fits Letter's 216 mm.
bits = np.packbits(page.reshape(H, W * 3), axis=1).tobytes()
data = zlib.compress(bits, 6)
PT = 72 / DPI
ops = [f"q {W*PT:.4f} 0 0 {H*PT:.4f} 0 0 cm /Im0 Do Q"]
for x, y, size, t in texts:
    ops.append(f"BT /F1 {size} Tf 0 g {x*PT:.2f} {(H-y)*PT:.2f} Td ({t}) Tj ET")
ops.append(f"BT /F1 9 Tf 0 g {left*PT:.2f} {(H-mm(12))*PT:.2f} Td (Pure RGB colors: solid, and lines 1-3 px wide, 8 px apart, at 0, 90, +45, -45 degrees) Tj ET")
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
open(f"{out}/primaries.pdf", "wb").write(pdf)
Image.fromarray(page.astype(np.uint8) * 255).resize((W // 6, H // 6), Image.BOX).save(f"{out}/primaries-preview.png")
print("ok", len(patterns))
