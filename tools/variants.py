#!/usr/bin/env python3
"""Side-by-side comparison of chart layouts, for judging print appearance.

Renders the same picture (the color test card) with
different code layouts, using the same displaced-dot screen as the Rust
encoder (exact per-cell coverage, pixels given toner in order of distance from the
displaced dot center, cell-level Floyd-Steinberg, 8 % floor):

  current   column seq XOR row seq XOR 8x8 mask   (what the decoder reads today)
  mask32    column seq XOR row seq XOR 32x32 random mask
  random    independent random bits per cell      (stand-in for a true 2-D
                                                   pseudo-random code: it looks
                                                   the same, by design)

each at 0 deg and with the whole cell grid rotated 45 deg.

Outputs (in out/variants/):
  <variant>-<angle>deg.png  the color test card at 3840x2160, 8 px cells: view
                            full-screen at 1:1 to compare with
                            screen/chart-preview.png
  compare.png               the same 960x540 region of each, at 1:1
  metrics.txt               visible-texture RMS on flat gray

Usage: python3 tools/variants.py   (from the repository root)
"""
import os
import zlib

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

DPI = 600
CELL = 8            # screen pixels per cell, as in screen/chart-preview.png
SHIFT = 0.18        # dot displacement, fraction of a cell
FLOOR = 0.08
GCR = 0.7
PATCH_MM = (88.0, 62.0)
OUT = "out/variants"


def load_codes(path="astrolabe-core/src/default_codes.txt"):
    c = {}
    for line in open(path):
        if line.startswith("#") or not line.strip():
            continue
        k, v = line.split()
        c[k] = v
    bits = lambda s: np.array([int(ch) for ch in s], dtype=np.uint8)
    return {k: bits(c[k]) for k in ("hx", "hy", "vx", "vy", "mh", "mv")}


CODES = load_codes()
RNG = np.random.default_rng(7)
M32H = RNG.integers(0, 2, (32, 32), dtype=np.uint8)
M32V = RNG.integers(0, 2, (32, 32), dtype=np.uint8)


def bits(variant, i, j):
    """(h, v) bit arrays for integer cell index arrays i, j (global addresses)."""
    c = CODES
    if variant == "random":
        # Hash of the address, so neighboring patches don't repeat.
        x = (i.astype(np.int64) * 73856093) ^ (j.astype(np.int64) * 19349663)
        x = (x * 0x9E3779B1) & 0xFFFFFFFF
        return ((x >> 7) & 1).astype(np.uint8), ((x >> 19) & 1).astype(np.uint8)
    sx = lambda s, t: s[np.mod(t, len(s))]
    h = sx(c["hx"], i) ^ sx(c["hy"], j)
    v = sx(c["vx"], i) ^ sx(c["vy"], j)
    if variant == "current":
        k = np.mod(j, 8) * 8 + np.mod(i, 8)
        return h ^ c["mh"][k], v ^ c["mv"][k]
    if variant == "mask32":
        return h ^ M32H[np.mod(i, 32), np.mod(j, 32)], v ^ M32V[np.mod(i, 32), np.mod(j, 32)]
    raise ValueError(variant)


def rgb_to_cmyk(rgb):
    k = GCR * (1.0 - rgb.max(axis=-1))
    d = np.maximum(1.0 - k, 1e-6)[..., None]
    cmy = np.clip((1.0 - rgb - k[..., None]) / d, 0, 1)
    cmy[k >= 1 - 1e-6] = 0
    return np.concatenate([cmy, k[..., None]], axis=-1)


def diffuse(t, levels):
    """Cell-level serpentine Floyd-Steinberg on fractions; floor re-applied per cell."""
    t = np.clip(t, 0, 1 - FLOOR).astype(np.float64).copy()
    rows, cols, _ = t.shape
    q = np.zeros_like(t)
    fl = np.ceil(FLOOR * levels) / levels
    top = np.floor((1 - FLOOR) * levels) / levels
    for r in range(rows):
        rng = range(cols) if r % 2 == 0 else range(cols - 1, -1, -1)
        fwd = 1 if r % 2 == 0 else -1
        for c in rng:
            want = t[r, c]
            qq = np.clip(np.round(want * levels) / levels, 0, top)
            if np.all(qq < fl):
                qq[2] = fl  # yellow floor
            q[r, c] = qq
            err = want - qq
            for dc, dr, w in ((fwd, 0, 7 / 16), (-fwd, 1, 3 / 16), (0, 1, 5 / 16), (fwd, 1, 1 / 16)):
                cc, rr = c + dc, r + dr
                if 0 <= cc < cols and rr < rows:
                    t[rr, cc] = np.clip(t[rr, cc] + err * w, 0, 1 - FLOOR)
    return q


def render(src_rgb, variant, angle_deg, origin=(1000, 2000)):
    """src_rgb: float (H, W, 3) at device resolution. Returns uint8 planes (4, H, W)."""
    H, W, _ = src_rgb.shape
    th = np.radians(angle_deg)
    ct, st = np.cos(th), np.sin(th)
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float64)
    px, py = xx + 0.5 - W / 2, yy + 0.5 - H / 2
    # Lattice coordinates (cells) of each device pixel.
    u = (ct * px + st * py) / CELL
    v = (-st * px + ct * py) / CELL
    ci, cj = np.floor(u).astype(np.int64), np.floor(v).astype(np.int64)
    i0, j0 = ci.min(), cj.min()
    nI, nJ = ci.max() - i0 + 1, cj.max() - j0 + 1

    # Tone per cell: sample the source at the cell center (clamped to the patch).
    gi, gj = np.meshgrid(np.arange(nI) + i0 + 0.5, np.arange(nJ) + j0 + 0.5)
    cx = (ct * gi - st * gj) * CELL + W / 2
    cy = (st * gi + ct * gj) * CELL + H / 2
    sx = np.clip(cx.astype(int), 0, W - 1)
    sy = np.clip(cy.astype(int), 0, H - 1)
    tones = rgb_to_cmyk(src_rgb[sy, sx])           # (nJ, nI, 4)
    q = diffuse(tones, CELL * CELL)

    # Integer cell indices (gi, gj hold cell centers, i + 0.5); floor, not truncation,
    # so negative indices stay distinct.
    ii = np.floor(gi).astype(np.int64)
    jj = np.floor(gj).astype(np.int64)
    hb, vb = bits(variant, ii + origin[0] + 240, jj + origin[1] + 135)
    # Per pixel: distance to the displaced dot center of its cell.
    li, lj = ci - i0, cj - j0
    h = hb[lj, li].astype(np.float64) * 2 - 1
    vv = vb[lj, li].astype(np.float64) * 2 - 1
    fu = u - ci - 0.5 - SHIFT * h
    fv = v - cj - 0.5 - SHIFT * vv
    d = np.hypot(fu, fv) + 1e-6 * np.arctan2(fv, fu)
    cell = (lj * nI + li).ravel()
    order = np.lexsort((d.ravel(), cell))
    sc = cell[order]
    first = np.r_[0, np.flatnonzero(np.diff(sc)) + 1]
    counts = np.diff(np.r_[first, sc.size])
    rank_sorted = np.arange(sc.size) - np.repeat(first, counts)
    rank = np.empty_like(rank_sorted)
    rank[order] = rank_sorted
    npx = np.bincount(cell, minlength=nI * nJ)  # pixels per cell (varies when rotated)
    planes = np.zeros((4, H, W), np.uint8)
    for k in range(4):
        need = np.round(q[..., k].ravel() * npx)
        planes[k] = (rank < need[cell]).reshape(H, W)
    return planes


def to_rgb(planes):
    c, m, y, k = (planes[i].astype(np.float32) for i in range(4))
    rgb = np.stack([(1 - c) * (1 - k), (1 - m) * (1 - k), (1 - y) * (1 - k)], -1)
    return (rgb * 255).astype(np.uint8)


def source(W, H):
    """Gray ramp (left 35 %) next to a parrots crop, at device resolution."""
    img = np.zeros((H, W, 3))
    rw = int(W * 0.35)
    ramp = np.linspace(0.97, 0.05, H)[:, None, None]
    img[:, :rw] = ramp
    par = Image.open("ref/kodim23.png").convert("RGB")
    pw = W - rw
    cw = min(par.width - 180, int(par.height * pw / H))
    crop = par.crop((180, 0, 180 + cw, par.height))
    img[:, rw:] = np.asarray(crop.resize((pw, H), Image.LANCZOS), dtype=np.float64) / 255
    return img


def pdf(patches, labels, path, page=(612.0, 792.0)):
    """Patches: list of (planes, x_pt, y_pt) with y from the page top."""
    objs = []
    content = []
    xobj = []
    for n, ((planes, x, y), label) in enumerate(zip(patches, labels)):
        _, H, W = planes.shape
        inter = np.stack(planes, -1).reshape(H, W * 4)       # C M Y K per pixel
        rowb = (W * 4 + 7) // 8
        packed = np.packbits(inter, axis=1)[:, :rowb]
        data = zlib.compress(packed.tobytes(), 9)
        wpt, hpt = W * 72 / DPI, H * 72 / DPI
        snap = lambda v: round(v * DPI / 72) * 72 / DPI
        xp, yp = snap(x), snap(page[1] - y - hpt)
        objs.append(("img", (W, H, data)))
        xobj.append(f"/Im{n} {{}} 0 R")
        content.append(f"q {wpt:.4f} 0 0 {hpt:.4f} {xp:.4f} {yp:.4f} cm /Im{n} Do Q")
        content.append(f"BT /F1 9 Tf {xp:.2f} {yp + hpt + 4:.2f} Td ({label}) Tj ET")
    content.append("BT /F1 8 Tf 36 30 Td (Chart layout comparison - print at Actual size, color management off. "
                   "600 dpi, 6 px cells = 100 lpi.) Tj ET")
    stream = "\n".join(content).encode()
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offs = []

    def obj(body):
        offs.append(len(out))
        out.extend(f"{len(offs)} 0 obj\n".encode())
        out.extend(body)
        out.extend(b"\nendobj\n")
    n_img = len(objs)
    # 1 catalog, 2 pages, 3 page, 4 content, 5 font, 6.. images
    img_ids = [6 + i for i in range(n_img)]
    xo = " ".join(f"/Im{i} {img_ids[i]} 0 R" for i in range(n_img))
    obj(b"<< /Type /Catalog /Pages 2 0 R >>")
    obj(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    obj(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page[0]} {page[1]}] "
        f"/Resources << /XObject << {xo} >> /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".encode())
    obj(f"<< /Length {len(stream)} >>\nstream\n".encode() + stream + b"\nendstream")
    obj(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    for _, (W, H, data) in objs:
        obj(f"<< /Type /XObject /Subtype /Image /Width {W} /Height {H} /ColorSpace /DeviceCMYK "
            f"/BitsPerComponent 1 /Interpolate false /Filter /FlateDecode /Length {len(data)} >>\nstream\n".encode()
            + data + b"\nendstream")
    xref = len(out)
    out.extend(f"xref\n0 {len(offs) + 1}\n0000000000 65535 f \n".encode())
    for o in offs:
        out.extend(f"{o:010} 00000 n \n".encode())
    out.extend(f"trailer\n<< /Size {len(offs) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode())
    open(path, "wb").write(out)


def texture_metrics(planes):
    """Eye model: luminance blurred by ~1.5 cells. Returns (field, rms, share on 8-cell period)."""
    lum = to_rgb(planes).astype(np.float64).mean(-1)
    b = np.asarray(Image.fromarray(lum.astype(np.uint8)).filter(ImageFilter.GaussianBlur(1.5 * CELL)), float)
    m = 3 * CELL
    f = b[m:-m, m:-m]
    f = f - f.mean()
    # Share of texture energy on the 8-cell period lines (both axes, rotated grid too).
    F = np.abs(np.fft.fft2(f)) ** 2
    ny, nx = f.shape
    fy, fx = np.meshgrid(np.fft.fftfreq(ny), np.fft.fftfreq(nx), indexing="ij")
    return f, f.std(), F


def main():
    """Renders the color test card (screen/screen-input.png, one pixel per cell)
    at the laptop's native 3840x2160 with 8 px cells, once per variant, so each
    can be viewed full-screen at 1:1 like screen/chart-preview.png."""
    os.makedirs(OUT, exist_ok=True)
    W, H = 3840, 2160
    card = Image.open("screen/screen-input.png").convert("RGB").resize((W, H), Image.BILINEAR)
    src = np.asarray(card, dtype=np.float64) / 255
    variants = [("current", 0), ("mask32", 0), ("random", 0), ("current", 45), ("mask32", 45), ("random", 45)]
    names = {"current": "current (8x8 mask)", "mask32": "32x32 mask", "random": "random bits (2-D code look)"}
    crops, lines = [], []
    box = (1500, 800, 1500 + 960, 800 + 540)   # same 1:1 region from each, for the sheet
    for var, ang in variants:
        print("rendering", var, ang, flush=True)
        rgb = to_rgb(render(src, var, ang))
        Image.fromarray(rgb).save(f"{OUT}/{var}-{ang}deg.png")
        crops.append(Image.fromarray(rgb).crop(box))
        _, rms, _ = texture_metrics(render(np.full((480, 480, 3), 0.5), var, ang))
        lines.append(f"{var:8s} {ang:3d} deg   visible texture RMS on flat 50% gray {rms:5.2f} (8-bit levels)")
    open(f"{OUT}/metrics.txt", "w").write("\n".join(lines) + "\n")
    print("\n".join(lines))
    cw, ch = crops[0].size
    sheet = Image.new("RGB", (3 * cw + 40, 2 * (ch + 24) + 10), "white")
    dr = ImageDraw.Draw(sheet)
    for n, ((var, ang), im) in enumerate(zip(variants, crops)):
        x, y = 10 + (n % 3) * (cw + 10), 10 + (n // 3) * (ch + 24)
        sheet.paste(im, (x, y + 16))
        dr.text((x, y + 2), f"{names[var]}, {ang} deg  (1:1 crop)", fill="black")
    sheet.save(f"{OUT}/compare.png")
    print("wrote", OUT)


if __name__ == "__main__":
    main()
