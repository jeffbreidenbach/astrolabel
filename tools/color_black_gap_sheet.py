#!/usr/bin/env python3
"""Sheet "color-black-gap": does a white gap between color and black stop
the color loss?

The HL-3170CDW clears color under black, and black sits a fraction of a
pixel off the color toners (by an offset that changes when the printer
re-registers). Where color touches black, the offset opens a white sliver
along one side of every black line, widest for lines across the offset:
that is the color loss in one half of the toner-black-map patches. With a
gap between color and black, an offset only slides the color around.

Each patch: left half lines at 22.5 deg, right half at 112.5 deg (the
chart's 5.66 px spacing), color around black lines. Columns: gap 0 (color
touching black, as now), 0.5, 1.0, 1.5 px on each side of the black line.
Rows: cyan, magenta, yellow, each at black 0.25 and 0.40; color fills the
rest (1.0) less the gap.

Usage: color_black_gap_sheet.py <out-dir>
"""
import datetime, os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
NAME = "color-black-gap"
DPI = 600
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(14) // 8 * 8
STEP = PATCH + mm(4)
DOWN = mm(15)
S = 8 / np.sqrt(2)
GAPS = [0.0, 0.5, 1.0, 1.5]
ROWS = [(n, ch, k) for n, ch in (("cyan", 0), ("magenta", 1), ("yellow", 2)) for k in (0.25, 0.40)]

def dist(n):
    """Distance (px) from each pixel center to the nearest line center."""
    gy, gx = np.mgrid[0:n, 0:n] + 0.5
    t = np.where(gx < n // 2, np.radians(22.5), np.radians(112.5))
    u = gx * np.sin(t) + gy * np.cos(t)
    return np.abs(np.mod(u + S / 2, S) - S / 2)

W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
texts = []
x0, y0 = mm(40), mm(42) + DOWN
texts.append((mm(18), mm(14) + DOWN, 11, f"Sheet: {NAME}   {datetime.date.today().isoformat()}"))
texts.append((mm(18), mm(20) + DOWN, 8, "Color 1.0 around black lines, with a white gap between them (columns). Each patch: left half 22.5 deg, right half 112.5 deg."))
for i, g in enumerate(GAPS):
    texts.append((x0 + i * STEP, y0 - mm(2), 8, "touching" if g == 0 else f"gap {g:.1f} px"))
d = dist(PATCH)
for j, (name, ch, k) in enumerate(ROWS):
    y = y0 + j * (STEP + mm(2))
    texts.append((mm(18), y + PATCH // 2 + 20, 8, f"{name} K {k:.2f}"))
    for i, g in enumerate(GAPS):
        x = x0 + i * STEP
        black = d < k * S / 2
        color = d >= k * S / 2 + g
        reg = page[y:y + PATCH, x:x + PATCH]
        reg[..., ch] &= ~color
        reg[black] = False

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
# area fractions per column, for the report
for g in GAPS:
    print(f"gap {g}: color area K0.25 {(d >= 0.25*S/2+g).mean():.2f}  K0.40 {(d >= 0.40*S/2+g).mean():.2f}")
print("ok")
