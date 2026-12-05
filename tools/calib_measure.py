#!/usr/bin/env python3
"""Measures a photo of a tone-calibration sheet and fits, per toner, the
chart coverage that looks like each plain tone the printer screens itself.

Usage: tools/calib_measure.py <layout.json> <sheet> <photo> <out.json> [x,y x,y x,y x,y]
  <layout.json>, <sheet>: for charts, the file written by
  `astrolabe printer-check --out <out.pdf> --layout <layout.json>` and
  sheet printer-check (its third
  page). The optional points are rough photo
  positions of the corner marks (top-left, top-right, bottom-left,
  bottom-right), when the automatic guess finds something else.

Each patch is read in the camera channel its toner absorbs (red for cyan,
green for magenta, blue for yellow, green for black), linearized from
sRGB, and divided column by column by the bare paper just above and below
it, which cancels uneven light and banding. A chart patch of coverage c
then matches the plain patch of the same reflectance: plain coverage
p(c), interpolated along the plain ramp. Comparing within one photo
cancels the camera's own tone curve.
"""
import json
import sys

import numpy as np
from PIL import Image, ImageOps

CHANNEL = {"c": 0, "m": 1, "y": 2, "k": 1}


def lin(v):
    v = v / 255.0
    return np.where(v <= 0.04045, v / 12.92, ((v + 0.055) / 1.055) ** 2.4)


def homography(src, dst):
    a = []
    for (x, y), (u, v) in zip(src, dst):
        a.append([x, y, 1, 0, 0, 0, -u * x, -u * y, -u])
        a.append([0, 0, 0, x, y, 1, -v * x, -v * y, -v])
    _, _, vt = np.linalg.svd(np.array(a, float))
    return vt[-1].reshape(3, 3) / vt[-1][-1]


def apply(h, x, y):
    p = h @ np.array([x, y, np.ones_like(x)], float)
    return p[0] / p[2], p[1] / p[2]


def find_fiducials(gray, guesses):
    """Centroids of the dark corner squares near each guess (photo px)."""
    out = []
    h, w = gray.shape
    for gx, gy in guesses:
        r = int(0.035 * max(w, h))
        x0, y0 = max(0, int(gx) - r), max(0, int(gy) - r)
        win = gray[y0:int(gy) + r, x0:int(gx) + r]
        dark = win < 0.45 * np.percentile(win, 90)
        ys, xs = np.nonzero(dark)
        if len(xs) < 50:
            raise SystemExit(f"no corner mark near {gx:.0f},{gy:.0f}")
        # Twice: centroid, then only the dark pixels near it (the square).
        mx, my = xs.mean(), ys.mean()
        for _ in range(3):
            keep = (abs(xs - mx) < r / 2) & (abs(ys - my) < r / 2)
            mx, my = xs[keep].mean(), ys[keep].mean()
        out.append((x0 + mx, y0 + my))
    return out


def corner_guesses(gray, n=4):
    """Guess the four marks: the solid dark squares on paper nearest the
    image corners. Text is never solid over a square's width, and a dark
    background is not mostly paper around, so neither is taken."""
    h, w = gray.shape
    step = 4
    small = gray[::step, ::step]
    dark = (small < 0.5 * np.median(small)).astype(float)
    k = max(3, int(0.010 * max(small.shape)))
    s = np.pad(dark, ((1, 0), (1, 0))).cumsum(0).cumsum(1)

    def box(n):
        """Dark share of the n x n box around each pixel (edges excluded)."""
        r = n // 2
        hh, ww = dark.shape
        out = np.ones_like(dark)
        y0, y1 = np.arange(hh) - r, np.arange(hh) - r + n
        x0, x1 = np.arange(ww) - r, np.arange(ww) - r + n
        oky = (y0 >= 0) & (y1 <= hh)
        okx = (x0 >= 0) & (x1 <= ww)
        Y0, Y1 = np.meshgrid(y0[oky], x0[okx], indexing="ij")[0], np.meshgrid(y1[oky], x1[okx], indexing="ij")[0]
        X0, X1 = np.meshgrid(y0[oky], x0[okx], indexing="ij")[1], np.meshgrid(y1[oky], x1[okx], indexing="ij")[1]
        out[np.ix_(oky, okx)] = (s[Y1, X1] - s[Y0, X1] - s[Y1, X0] + s[Y0, X0]) / (n * n)
        return out

    solid = (box(k) > 0.9) & (box(4 * k) < 0.4)
    ys, xs = np.nonzero(solid)
    if len(xs) == 0:
        raise SystemExit("no solid corner marks found; give their positions")
    pts = np.stack([xs, ys], 1) * step
    guesses = []
    for cx, cy in ((0, 0), (w, 0), (0, h), (w, h)):
        d = np.hypot(pts[:, 0] - cx, pts[:, 1] - cy)
        guesses.append(tuple(pts[np.argmin(d)]))
    return guesses


def main():
    layout_path, sheet, photo = sys.argv[1:4]
    out_path = sys.argv[4]
    given = [tuple(map(float, a.split(","))) for a in sys.argv[5:9]]
    layout = json.load(open(layout_path))[sheet]
    im = ImageOps.exif_transpose(Image.open(photo)).convert("RGB")
    rgb = np.asarray(im).astype(float)
    gray = rgb.mean(2)
    fids = find_fiducials(gray, given if len(given) == 4 else corner_guesses(gray))
    print("corner marks at", " ".join(f"{x:.0f},{y:.0f}" for x, y in fids))
    lrgb = lin(rgb)
    # Layout corners: top-left, top-right, bottom-left, bottom-right. The
    # page may be turned in the photo: of the four quarter turns, take the
    # one under which the darkest plain patch reads darkest against the
    # lightest (only the right one puts them on those patches).
    plains = [p for p in layout["patches"] if p["kind"] == "plain"]
    darkest = max(plains, key=lambda p: (p["toner"] == "k", p["pct"]))
    lightest = min(plains, key=lambda p: p["pct"])

    def center(h, p):
        u, v = apply(h, np.array([p["x"] + p["w"] / 2]), np.array([p["y"] + p["h"] / 2]))
        u, v = int(round(u[0])), int(round(v[0]))
        if not (0 <= v < gray.shape[0] and 0 <= u < gray.shape[1]):
            return None
        return gray[max(0, v - 5):v + 6, max(0, u - 5):u + 6].mean()

    ring = [0, 1, 3, 2]  # corners in order around the page
    best = None
    for r in range(4) if len(given) != 4 else [0]:
        order = [fids[ring[(ring.index(i) + r) % 4]] for i in range(4)]
        hh = homography(layout["fiducials"], order)
        d, l = center(hh, darkest), center(hh, lightest)
        if d is None or l is None:
            continue
        if best is None or d / l < best[0]:
            best = (d / l, hh, r)
    if best is None:
        raise SystemExit("could not place the layout on the photo")
    h = best[1]
    if best[2]:
        print(f"page turned {90 * best[2]} deg in the photo")

    def read(p):
        """Patch reflectance relative to the paper above and below it."""
        ch = CHANNEL[p["toner"]]
        inset = 0.15
        xs = np.linspace(p["x"] + inset * p["w"], p["x"] + (1 - inset) * p["w"], 40)
        ys = np.linspace(p["y"] + inset * p["h"], p["y"] + (1 - inset) * p["h"], 40)
        gx, gy = np.meshgrid(xs, ys)
        u, v = apply(h, gx.ravel(), gy.ravel())
        vals = lrgb[v.round().astype(int), u.round().astype(int), ch].reshape(40, 40)
        # Paper strips 12-22 layout px above and below, same columns.
        paper = []
        for yy in list(np.linspace(p["y"] - 22, p["y"] - 12, 4)) + list(np.linspace(p["y"] + p["h"] + 12, p["y"] + p["h"] + 22, 4)):
            pu, pv = apply(h, xs, np.full_like(xs, yy))
            paper.append(lrgb[pv.round().astype(int), pu.round().astype(int), ch])
        paper = np.median(np.array(paper), 0)
        return float(np.mean(vals.mean(0) / paper))

    # Smooth paper model (CALIB_PAPER=model): a quadratic in x, y fitted to
    # wide blank spots (the empty 0 % and 100 % places in the chart rows,
    # the paper above and below the patches), for photos without banding,
    # where the strips beside each patch could catch its edge if the photo
    # maps a few pixels off (lens distortion).
    model = None
    if __import__("os").environ.get("CALIB_PAPER") == "model":
        pts = [tuple(q) for q in layout.get("paper", [])]
        for p in layout["patches"] if not pts else []:
            if p["kind"] != "plain" or p["pct"] not in (0, 100):
                continue
            for dy in (-400, 400):  # the chart rows' empty places at 0 and 100 %
                pts.append((p["x"] + p["w"] / 2, p["y"] + p["h"] / 2 + dy))
        fx = [f[0] for f in layout["fiducials"]]
        fy = [f[1] for f in layout["fiducials"]]
        for x in np.linspace(min(fx) + 200, max(fx) - 200, 9) if "paper" not in layout else []:
            pts += [(x, min(fy) + 40), (x, max(fy) - 40)]
        pts = np.array(pts)
        vals = []
        for x, y in pts:
            gx, gy = np.meshgrid(np.linspace(x - 60, x + 60, 9), np.linspace(y - 60, y + 60, 9))
            u, v = apply(h, gx.ravel(), gy.ravel())
            vals.append(np.median(lrgb[v.round().astype(int), u.round().astype(int)], 0))
        vals = np.array(vals)
        A = np.stack([np.ones(len(pts)), pts[:, 0], pts[:, 1], pts[:, 0] ** 2, pts[:, 0] * pts[:, 1], pts[:, 1] ** 2], 1)
        coef = np.linalg.lstsq(A, vals, rcond=None)[0]
        resid = vals - A @ coef
        print(f"paper model from {len(pts)} spots, residual {np.abs(resid / vals).mean():.1%}")
        model = coef

    def read_model(p):
        ch = CHANNEL[p["toner"]]
        xs = np.linspace(p["x"] + 0.15 * p["w"], p["x"] + 0.85 * p["w"], 40)
        ys = np.linspace(p["y"] + 0.15 * p["h"], p["y"] + 0.85 * p["h"], 40)
        gx, gy = np.meshgrid(xs, ys)
        u, v = apply(h, gx.ravel(), gy.ravel())
        vals = lrgb[v.round().astype(int), u.round().astype(int), ch]
        x, y = gx.ravel(), gy.ravel()
        A = np.stack([np.ones_like(x), x, y, x * x, x * y, y * y], 1)
        return float(np.mean(vals / (A @ model[:, ch])))

    # Reflectance per toner, kind and coverage (the patch's measured coverage
    # in percent when the layout gives it); patches repeated on the sheet
    # (two plain ramps) are averaged.
    acc = {}
    for p in layout["patches"]:
        c = round(100 * p["coverage"], 1) if "coverage" in p else p["pct"]
        acc.setdefault(p["toner"], {}).setdefault(p["kind"], {}).setdefault(c, []).append(read_model(p) if model is not None else read(p))
    res = {t: {k: {c: float(np.mean(v)) for c, v in d.items()} for k, d in kinds.items()} for t, kinds in acc.items()}
    curves = {}
    for t, kinds in res.items():
        plain = kinds["plain"]
        pp = np.array(sorted(plain))
        pr = np.array([plain[k] for k in pp])
        print(f"{t} plain reflectance: " + " ".join(f"{k}:{plain[k]:.3f}" for k in pp))
        for kind in [k for k in kinds if k != "plain"]:
            chart = kinds[kind]
            row = []
            for c in sorted(chart):
                r = chart[c]
                # Plain coverage of the same reflectance (plain ramp falls with p).
                eff = float(np.interp(-r, -pr, pp))
                row.append((c, round(eff, 1)))
            curves[f"{t}{kind[5:]}" if kind.startswith("chart") else f"{t} {kind}"] = row
            print(f"  {kind}: chart % -> looks like plain %: " + "  ".join(f"{c}->{e:.0f}" for c, e in row))
    json.dump({"reflectance": res, "looks_like": curves}, open(out_path, "w"), indent=1)


if __name__ == "__main__":
    main()
