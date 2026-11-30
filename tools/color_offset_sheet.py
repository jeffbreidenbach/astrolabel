#!/usr/bin/env python3
"""Sheet "color-offset": which way of combining color with black code lines
survives black-to-color misregistration?

The HL-3170CDW clears color under black, and its color toners drift a
fraction of a pixel to a pixel off black between registrations. Where color
runs along a black line, the drift opens a white sliver on one side, widest
for lines across the drift: one cell direction loses color, which draws the
code. Here we shift the color ourselves, after clearing it under black (as
the printer does), by 1 px in each direction, so every design is judged at
a known misregistration instead of whatever the printer has today.

Each patch: left half lines 22.5 deg, right half 112.5 deg (5.66 px apart).
Columns: color offset none, right 1, down 1, left 1, up 1 (px).
Rows, for cyan, yellow and blue (cyan + magenta):
  nested     color line 0.9, black 0.30 inside (as the chart does now);
  thin K     color line 0.9, black 0.15 inside;
  gap 0.5    as nested, with a 0.5 px white gap each side of black;
  dither     black 0.30 lines; color as a 2x2-pixel blue-noise dither, same
             color area as nested, no line structure.
A step between halves, or a change from the "none" column, is damage.

Usage: color_offset_sheet.py <out-dir>
"""
import datetime, os, sys, zlib
import numpy as np
from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
NAME = "color-offset"
DPI = 600
mm = lambda v: round(v * DPI / 25.4)
PATCH = mm(11) // 8 * 8
STEP = PATCH + mm(3.5)
DOWN = mm(15)
S = 8 / np.sqrt(2)
OFFS = [("none", 0, 0), ("right 1", 1, 0), ("down 1", 0, 1), ("left 1", -1, 0), ("up 1", 0, -1)]
rng = np.random.default_rng(5)

gy, gx = np.mgrid[0:PATCH, 0:PATCH] + 0.5
t = np.where(gx < PATCH // 2, np.radians(22.5), np.radians(112.5))
u = gx * np.sin(t) + gy * np.cos(t)
d = np.abs(np.mod(u + S / 2, S) - S / 2)

def blue_noise(n, density):
    """2x2-pixel dots, blue-ish noise (high-passed white noise, ranked)."""
    m = n // 2
    w = rng.standard_normal((m, m))
    f = np.fft.fft2(w)
    fy, fx = np.meshgrid(np.fft.fftfreq(m), np.fft.fftfreq(m), indexing="ij")
    r = np.hypot(fx, fy)
    w = np.real(np.fft.ifft2(f * np.clip(r / 0.25, 0, 1) ** 2))
    th = np.argsort(np.argsort(w.ravel())).reshape(m, m) / (m * m)
    return np.kron(th < density, np.ones((2, 2), bool))[:n, :n]

def design(kind):
    """(color mask, black mask) before misregistration."""
    if kind == "nested":
        k = d < 0.30 * S / 2; return (d < 0.9 * S / 2) & ~k, k
    if kind == "thin K":
        k = d < 0.15 * S / 2; return (d < 0.9 * S / 2) & ~k, k
    if kind == "gap 0.5":
        k = d < 0.30 * S / 2; return (d < 0.9 * S / 2) & (d >= 0.30 * S / 2 + 0.5), k
    k = d < 0.30 * S / 2
    area = ((d < 0.9 * S / 2) & ~k).mean()
    c = blue_noise(PATCH, area / (1 - k.mean())) & ~k
    return c, k

W, H = 5100, 6600
page = np.ones((H, W, 3), bool)
texts = []
x0, y0 = mm(42), mm(40) + DOWN
texts.append((mm(18), mm(14) + DOWN, 11, f"Sheet: {NAME}   {datetime.date.today().isoformat()}   (after auto-registration)"))
texts.append((mm(18), mm(20) + DOWN, 8, "Color shifted against black on purpose (columns). Each patch: left half 22.5 deg, right half 112.5 deg."))
texts.append((mm(18), mm(25) + DOWN, 8, "Good design: no step between halves, same as the 'none' column."))
for i, (lab, dx, dy) in enumerate(OFFS):
    texts.append((x0 + i * STEP, y0 - mm(1.5), 8, lab))
KINDS = ["nested", "thin K", "gap 0.5", "dither"]
designs = {k: design(k) for k in KINDS}
r = 0
for cname, chans in (("cyan", [0]), ("yellow", [2]), ("blue", [0, 1])):
    for kind in KINDS:
        y = y0 + r * STEP + (r // 4) * mm(4)
        texts.append((mm(18), y + PATCH // 2 + 20, 8, f"{cname} {kind}"))
        c, k = designs[kind]
        for i, (lab, dx, dy) in enumerate(OFFS):
            x = x0 + i * STEP
            cs = np.roll(c, (dy, dx), axis=(0, 1))
            reg = page[y:y + PATCH, x:x + PATCH]
            for ch in chans:
                reg[..., ch] &= ~cs
            reg[k] = False
        r += 1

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
