#!/usr/bin/env python3
"""Color patch sheet: each color printed plain (the printer's own halftone),
as a line chart with gap fill variant P, and with variant O, side by side.

Usage: color_patches.py <out-dir>
Needs target/release/astrolabe built with the temporary LINE_WIDEST_ONLY
switch (variant O); without it both line columns come out as P.
Every line patch is cut from one chart per variant (P at origin 0,0, O at
400,0), so each has its own addresses.
"""
import colorsys, os, subprocess, sys, zlib
import numpy as np
from PIL import Image

Image.MAX_IMAGE_PIXELS = None
out = sys.argv[1]
os.makedirs(out, exist_ok=True)
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
cli = os.path.join(root, "target/release/astrolabe")

names = ["red", "orange", "yellow", "lime", "green", "teal", "cyan", "azure", "blue", "violet", "magenta", "rose"]
colors = []
for i, n in enumerate(names):
    h = i / 12
    colors.append((n, tuple(round(v * 255) for v in colorsys.hsv_to_rgb(h, 0.75, 0.62))))
for i, n in enumerate(names):
    h = i / 12
    colors.append(("dark " + n, tuple(round(v * 255) for v in colorsys.hsv_to_rgb(h, 0.8, 0.32))))
colors += [
    ("pillar orange", (159, 102, 54)),
    ("pillar brown", (106, 85, 80)),
    ("sky blue", (51, 62, 90)),
    ("deep navy", (18, 24, 52)),
]
COLS, ROWS = 4, 7
assert len(colors) == COLS * ROWS

# The grid picture: one block per color, encoded at BLOCK_MM per block.
BLOCK_MM, CROP_MM = 17.0, 15.0
B = 200
grid = np.zeros((ROWS * B, COLS * B, 3), np.uint8)
for k, (_, rgb) in enumerate(colors):
    r, c = divmod(k, COLS)
    grid[r * B:(r + 1) * B, c * B:(c + 1) * B] = rgb
Image.fromarray(grid).save(f"{out}/grid.png")

def chart(tag, origin, env):
    e = dict(os.environ)
    e.pop("LINE_WIDEST_ONLY", None)
    e.update(env)
    r = subprocess.run([cli, "encode", f"{out}/grid.png", f"{out}/{tag}", "--lines", "--rgb",
                        "--width-mm", str(COLS * BLOCK_MM), "--height-mm", str(ROWS * BLOCK_MM), "--origin", origin],
                       env=e, capture_output=True, text=True, check=True)
    open(f"{out}/{tag}.txt", "w").write(r.stdout + r.stderr)
    subprocess.run(["pdfimages", "-png", f"{out}/{tag}.pdf", f"{out}/{tag}"], check=True)
    return np.asarray(Image.open(f"{out}/{tag}-000.png").convert("RGB")) > 127

charts = {"P": chart("P", "0,0", {}), "O": chart("O", "400,0", {"LINE_WIDEST_ONLY": "1"})}

DPI = 600
mm = lambda v: round(v * DPI / 25.4)
W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
crop = mm(CROP_MM)
gap_in, gap_group = 24, 90
group_w = 3 * crop + 2 * gap_in
left = (W - (COLS * group_w + (COLS - 1) * gap_group)) // 2
top, row_h = 330, crop + 190
plain_rects, texts = [], []
for k, (name, rgb) in enumerate(colors):
    r, c = divmod(k, COLS)
    gx, gy = left + c * (group_w + gap_group), top + r * row_h
    plain_rects.append((gx, gy, rgb))
    for j, v in enumerate(["P", "O"]):
        im = charts[v]
        bh, bw = im.shape[0] / ROWS, im.shape[1] / COLS
        cy, cx = round((r + 0.5) * bh - crop / 2), round((c + 0.5) * bw - crop / 2)
        x = gx + (j + 1) * (crop + gap_in)
        page[gy:gy + crop, x:x + crop] = im[cy:cy + crop, cx:cx + crop]
    texts.append((gx, gy + crop + 70, 8, f"{name}  {rgb[0]},{rgb[1]},{rgb[2]}"))
for c in range(COLS):
    gx = left + c * (group_w + gap_group)
    for j, v in enumerate(["plain", "P", "O"]):
        texts.append((gx + j * (crop + gap_in), top - 40, 8, v))
texts.append((left, 150, 10, "Line gap fill: plain vs P (colors widened in proportion) vs O (only the widest color widened)"))

bits = np.packbits(page.reshape(H, W * 3), axis=1).tobytes()
data = zlib.compress(bits, 6)
PT = 72 / DPI
ops = [f"q {W*PT:.4f} 0 0 {H*PT:.4f} 0 0 cm /Im0 Do Q"]
for x, y, rgb in plain_rects:
    ops.append(f"{rgb[0]/255:.4f} {rgb[1]/255:.4f} {rgb[2]/255:.4f} rg {x*PT:.3f} {(H-y-crop)*PT:.3f} {crop*PT:.3f} {crop*PT:.3f} re f")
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
open(f"{out}/patches.pdf", "wb").write(pdf)

# Preview with the plain patches painted in.
prev = page.astype(np.uint8) * 255
for x, y, rgb in plain_rects:
    prev[y:y + crop, x:x + crop] = rgb
Image.fromarray(prev).resize((W // 6, H // 6), Image.BOX).save(f"{out}/patches-preview.png")
print("ok", {k: open(f"{out}/{k}.txt").read().split("coverage")[1].splitlines()[0] for k in "PO"})
