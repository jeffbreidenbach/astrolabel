#!/usr/bin/env python3
"""Sheet "color-alone": do colored lines alone, with no black, show the
direction step?

Every 22.5 deg sheet so far had black inside the color, and the step
(one half of a patch losing color, which half flipping between sheets)
survived color under black and white gaps around black. This removes
black: cyan, magenta and yellow lines alone at 0.30-0.90 coverage, left
half of each patch at 22.5 deg, right half at 112.5 deg. A last row repeats
the worst known patches (color 1.0 with black 0.40) and black alone, for
reference. Printed twice in a row ("copy 1", "copy 2"): if the losing half
differs between copies, the cause is printer state, not geometry.

Usage: color_alone_sheet.py <out-dir> <copy number>
"""
import datetime, os, sys, zlib
import numpy as np
from PIL import Image

out, copy = sys.argv[1], sys.argv[2]
NOTE = sys.argv[3] if len(sys.argv) > 3 else ""
os.makedirs(out, exist_ok=True)
NAME = "color-alone"
DPI = 600
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(14) // 8 * 8
STEP = PATCH + mm(4)
DOWN = mm(15)
S = 8 / np.sqrt(2)
COVS = [0.30, 0.45, 0.60, 0.75, 0.90]

def dist(n):
    gy, gx = np.mgrid[0:n, 0:n] + 0.5
    t = np.where(gx < n // 2, np.radians(22.5), np.radians(112.5))
    u = gx * np.sin(t) + gy * np.cos(t)
    return np.abs(np.mod(u + S / 2, S) - S / 2)

W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
texts = []
x0, y0 = mm(40), mm(42) + DOWN
texts.append((mm(18), mm(14) + DOWN, 11, f"Sheet: {NAME}  copy {copy}   {datetime.date.today().isoformat()}   ({NOTE})"))
texts.append((mm(18), mm(20) + DOWN, 8, "Colored lines alone, no black. Each patch: left half 22.5 deg, right half 112.5 deg. Last row: references."))
d = dist(PATCH)
rows = [(n, [(f"{c:.2f}", {ch: d < c * S / 2}) for c in COVS]) for n, ch in (("cyan", 0), ("magenta", 1), ("yellow", 2))]
full = np.ones_like(d, bool)
k40 = d < 0.40 * S / 2
rows.append(("reference", [("C1.0 K0.40", {0: full, "K": k40}), ("M1.0 K0.40", {1: full, "K": k40}),
                           ("Y1.0 K0.40", {2: full, "K": k40}), ("K0.40", {"K": k40})]))
for j, (name, cells) in enumerate(rows):
    y = y0 + j * (STEP + mm(3))
    texts.append((mm(18), y + PATCH // 2 + 20, 8, name))
    for i, (tag, masks) in enumerate(cells):
        x = x0 + i * STEP
        texts.append((x, y - mm(1.2), 7, tag))
        reg = page[y:y + PATCH, x:x + PATCH]
        for ch, m in masks.items():
            if ch != "K":
                reg[..., ch] &= ~m
        if "K" in masks:
            reg[masks["K"]] = False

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
open(f"{out}/{NAME}-copy{copy}.pdf", "wb").write(pdf)
Image.fromarray(page.astype(np.uint8) * 255).resize((W // 6, H // 6), Image.BOX).save(f"{out}/{NAME}-copy{copy}-preview.png")
print("ok")
