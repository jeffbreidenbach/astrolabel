#!/usr/bin/env python3
"""Test sheet for a line-screen code: black slanted lines whose stretches
carry one bit per cell, beside the current chart dots and the printer's own
tone, to judge by eye and by phone camera which prints better.

Usage: tools/line_test.py <dot-patch-dir> <out-dir> [light]
  <dot-patch-dir>: patches from astrolabe-cli/examples/calib_patches.rs.
Writes <out-dir>/line-test.pdf (print in gray) and line-test-layout.json,
or with `light` line-test-light.pdf and line-test-light-layout.json.

Rows (each across tones 20, 40, 50, 60, 80 %; the light sheet 5-20 %, its
lines wider apart and its cells larger, and dots only where patches exist):
  phase L/C: lines at 45 degrees, L device px apart along a row (L/sqrt 2
    apart across the lines); in each C x C px cell the lines sit a quarter
    period to one side or the other (half a period apart), by the cell's bit;
  turn L/C: the cell's lines run at +45 or -45 degrees, by its bit;
  dots 12 / dots 8: the current chart dots in 12 and 8 px cells;
  plain: the tone screened by the printer.
Cell bits are random, so no pattern repeats to beat against anything.
A line is a whole number of pixels thick in each row; an ordered dither
along it gives the tones in between. Below one pixel per row (12.5 % at 8 px
apart) it breaks into a dotted line.
"""
import importlib.util
import json
import os
import sys

import numpy as np

DPI = 600
PT = 72 / DPI
PAGE = (5100, 6600)
PATCH, PITCH = 354, 420
SHEETS = {
    "": ([20, 40, 50, 60, 80], [("phase", 6, 12), ("phase", 8, 12), ("phase", 8, 16), ("phase", 10, 16), ("phase", 12, 16), ("turn", 8, 16)]),
    "light": ([5, 7.5, 10, 12.5, 15, 20], [("turn", 8, 16), ("turn", 12, 16), ("turn", 16, 16), ("turn", 12, 24), ("turn", 16, 24), ("phase", 8, 16), ("phase", 12, 24)]),
}
X0 = 900
Y0 = 700
FID = 120


def line_patch(kind, period, cell, tone, rng):
    """1 = toner. Lines along u = x + y (or x - y when turned)."""
    n = PATCH
    y, x = np.mgrid[0:n, 0:n]
    bits = rng.integers(0, 2, size=(n // cell + 1, n // cell + 1))
    b = bits[y // cell, x // cell]
    if kind == "phase":
        u = x + y
        v = x - y
        phase = np.where(b == 1, period / 4, -period / 4)
    else:
        u = np.where(b == 1, x + y, x - y)
        v = np.where(b == 1, x - y, x + y)
        phase = np.zeros_like(u, dtype=float)
    # A line covers the pixels whose u falls in [center - w/2, center + w/2):
    # floor(w) or ceil(w) of them, by where the interval starts. Dithering
    # that start along the line (ordered, period 16, so widths below a pixel
    # come out in steps of 1/16) averages to w.
    width = tone / 100 * period
    # Along a 45° line v steps by 2 per pixel (u and v share parity).
    start = (np.array([0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15]) / 16)[np.mod(v // 2, 16)]
    d = np.mod(u - phase + width / 2 + start, period)
    return (d < width).astype(np.uint8)


def pgm(path):
    data = open(path, "rb").read()
    head = data.split(b"\n", 3)
    w, h = map(int, head[1].split())
    return np.frombuffer(head[3], np.uint8)[: w * h].reshape(h, w) == 0


def mask_image(m, images):
    """PDF image mask XObject (1 = paper), returns its name."""
    h, w = m.shape
    paper = np.pad(~m.astype(bool), ((0, 0), (0, (-w) % 8)), constant_values=True)
    bits = np.packbits(paper, axis=1).tobytes()
    import zlib
    name = f"Im{len(images)}"
    images.append((name, w, h, zlib.compress(bits, 9)))
    return name


def main():
    patch_dir, out_dir = sys.argv[1], sys.argv[2]
    sheet = sys.argv[3] if len(sys.argv) > 3 else ""
    TONES, LINE_ROWS = SHEETS[sheet]
    stem = "line-test" + (f"-{sheet}" if sheet else "")
    spec = importlib.util.spec_from_file_location("calib_sheet", os.path.join(os.path.dirname(os.path.abspath(__file__)), "calib_sheet.py"))
    cs = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(cs)
    rng = np.random.default_rng(7)
    ops, images, layout = [], [], {"patches": []}
    ops.append(f"BT /F1 11 Tf 0 g {X0 * PT:.2f} {(PAGE[1] - Y0 + 150) * PT:.2f} Td (Line screen test{' (light)' if sheet else ''}) Tj ET")
    for col, t in enumerate(TONES):
        ops.append(f"BT /F1 8 Tf 0 g {(X0 + col * PITCH + 140) * PT:.2f} {(PAGE[1] - Y0 + 30) * PT:.2f} Td ({t:g}) Tj ET")
    rows = [(f"{k} {L}/{C}", ("line", k, L, C)) for k, L, C in LINE_ROWS] + [("dots 12", ("dots", 12)), ("dots 8", ("dots", 8)), ("plain", ("plain",))]
    y = Y0
    for label, what in rows:
        ops.append(f"BT /F1 7 Tf 0 g {(X0 - 380) * PT:.2f} {(PAGE[1] - y - PATCH // 2) * PT:.2f} Td ({label}) Tj ET")
        for col, t in enumerate(TONES):
            x = X0 + col * PITCH
            if what[0] == "plain":
                g = 1 - t / 100
                ops.append(f"{g:.4f} g {x * PT:.4f} {(PAGE[1] - y - PATCH) * PT:.4f} {PATCH * PT:.4f} {PATCH * PT:.4f} re f")
                w = h = PATCH
                cov = t / 100
            elif what[0] == "dots" and not os.path.exists(f"{patch_dir}/k_{what[1]}_{t:g}.pgm"):
                continue
            else:
                m = line_patch(what[1], what[2], what[3], t, rng) if what[0] == "line" else pgm(f"{patch_dir}/k_{what[1]}_{t:g}.pgm")
                h, w = m.shape
                cov = float(m.mean())
                name = mask_image(m, images)
                ops.append(f"q 0 g {w * PT:.4f} 0 0 {h * PT:.4f} {x * PT:.4f} {(PAGE[1] - y - h) * PT:.4f} cm /{name} Do Q")
            layout["patches"].append({"row": label, "pct": t, "coverage": round(cov, 4), "x": x, "y": y, "w": w, "h": h})
            print(f"{label:12s} {t:4g}%  coverage {cov:.3f}")
        y += PITCH
    bottom = y - (PITCH - PATCH)
    left, right = X0 - 400, X0 + (len(TONES) - 1) * PITCH + PATCH
    corners = [(left - 150, Y0 - 300), (right + 100, Y0 - 300), (left - 150, bottom + 100), (right + 100, bottom + 100)]
    for cx, cy in corners:
        ops.append(f"0 g {cx * PT:.4f} {(PAGE[1] - cy - FID) * PT:.4f} {FID * PT:.4f} {FID * PT:.4f} re f")
    layout["fiducials"] = [[cx + FID / 2, cy + FID / 2] for cx, cy in corners]
    cs.pdf(ops, images, f"{out_dir}/{stem}.pdf")
    json.dump(layout, open(f"{out_dir}/{stem}-layout.json", "w"), indent=1)


if __name__ == "__main__":
    main()
