#!/usr/bin/env python3
"""A black and white picture as a turned-line screen (the `turn 8/16`
pattern of tools/line_test.py), for judging how a picture looks in it: black
45-degree lines 8 px apart along a row, each 16 x 16 px cell's lines turned
+45 or -45 degrees by a random bit (a stand-in for a position code; nothing
here can be decoded). Line coverage follows the picture's gray, between a
floor and a ceiling where the lines still read (see coverage_for).

Usage: tools/line_picture.py <picture> <out.pdf> [--floor <f>] [--ceiling <f>] [--dpi <n>] [--camera-curve]
  The picture fills a US Letter sheet (crop to fill, centered).
  --floor: least line coverage anywhere (default 0.10: at 8 px apart,
    lines thinner than that break into dots with no visible direction).
  --ceiling: most line coverage anywhere (default 0.80: at 90 % the gaps
    between lines are barely readable, at 95 % they close up).
Writes <out.pdf> (print in gray) and <out>-preview.png.
"""
import importlib.util
import os
import sys
import zlib

import numpy as np
from PIL import Image, ImageOps

PERIOD, CELL = 8, 16
# Plain gray that line coverage c looks like: a cubic fitted to the
# measured patches (within 0.04 of each, 5 to 95 % coverage).
LOOKS = (1.18935805, -1.15297477, 0.87891506)


def looks_like(c):
    return LOOKS[0] * c + LOOKS[1] * c**2 + LOOKS[2] * c**3


def coverage_for(plain, floor, ceiling, camera_curve):
    """Line coverage for plain gray `plain` (0-1), kept between the floor and
    the ceiling. By eye, the pattern's coverage looks like the same plain
    gray (80 % looks like 80-90 %), so by default coverage = gray. With
    camera_curve, the curve measured from a phone photo instead (LOOKS),
    which makes midtones and darks look lighter than the eye sees them,
    perhaps from the phone's local tone mapping."""
    if camera_curve:
        c = np.linspace(0, 0.95, 2001)
        plain = np.interp(plain, looks_like(c), c)
    return np.clip(plain, floor, ceiling)


def main():
    args = sys.argv[1:]
    opts = {}
    camera_curve = "--camera-curve" in args
    args = [a for a in args if a != "--camera-curve"]
    names = ("--floor", "--ceiling", "--dpi")
    while any(a in names for a in args):
        i = next(i for i, a in enumerate(args) if a in names)
        opts[args[i][2:]] = float(args[i + 1])
        del args[i : i + 2]
    src, out = args
    floor = opts.get("floor", 0.10)
    ceiling = opts.get("ceiling", 0.80)
    dpi = int(opts.get("dpi", 600))
    W, H = int(8.5 * dpi), int(11 * dpi)
    pic = ImageOps.fit(Image.open(src).convert("L"), (W, H), Image.LANCZOS)
    rng = np.random.default_rng(1)
    bits = rng.integers(0, 2, size=(H // CELL + 1, W // CELL + 1), dtype=np.uint8)
    start_tab = np.array([0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15], np.float32) / 16
    page = np.zeros((H, W), bool)
    total = 0.0
    strip = 512
    for y0 in range(0, H, strip):
        y1 = min(H, y0 + strip)
        g = np.asarray(pic.crop((0, y0, W, y1)), np.float32) / 255.0
        cov = coverage_for(1.0 - g, floor, ceiling, camera_curve).astype(np.float32)
        y, x = np.mgrid[y0:y1, 0:W]
        b = bits[y // CELL, x // CELL]
        u = np.where(b == 1, x + y, x - y)
        v = np.where(b == 1, x - y, x + y)
        # As tools/line_test.py: a line covers the pixels whose u falls within
        # its width, its start dithered along the line in steps of 1/16 px.
        width = cov * PERIOD
        start = start_tab[np.mod(v // 2, 16)]
        page[y0:y1] = np.mod(u + width / 2 + start, PERIOD) < width
        total += float(page[y0:y1].sum())
    print(f"black coverage {total / (W * H):.1%}")
    # PDF: one 1-bit image mask filling the Letter page.
    spec = importlib.util.spec_from_file_location("calib_sheet", os.path.join(os.path.dirname(os.path.abspath(__file__)), "calib_sheet.py"))
    cs = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(cs)
    bits_out = np.packbits(~page, axis=1).tobytes()
    ops = [f"q 0 g {612:.4f} 0 0 {792:.4f} 0 0 cm /Im0 Do Q"]
    cs.pdf(ops, [("Im0", W, H, zlib.compress(bits_out, 6))], out)
    prev = Image.fromarray(np.where(page, 0, 255).astype(np.uint8)).resize((W // 6, H // 6), Image.BOX)
    prev.save(out.rsplit(".", 1)[0] + "-preview.png")


if __name__ == "__main__":
    main()
