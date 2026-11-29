#!/usr/bin/env python3
"""Tone-calibration sheets: coded patches (real chart dots, from
astrolabe-cli/examples/calib_patches.rs) beside plain patches the printer
screens itself, per toner, so a photo of the print shows what coverage of
chart dots looks like a given plain tone on this printer.

Usage: tools/calib_sheet.py <patch-dir> <out-dir>
Writes <out-dir>/calib-color.pdf (cyan, magenta, yellow; print in color)
and <out-dir>/calib-black.pdf (black; print in gray, as gray charts are).

Layout (600 dpi pixels; written to <out-dir>/calib-layout.json for the
analysis): per toner a label, then three rows of 15 mm patches in 11
columns (0-100 %): chart dots at 12 px cells (10-90 %), plain (0-100 %),
chart dots at 8 px cells (10-90 %). Black squares mark the corners.
"""
import json
import sys
import zlib

DPI = 600
PT = 72 / DPI
PAGE = (5100, 6600)
PATCH, PITCH = 350, 400          # px: 14.8 mm patches, 16.9 mm apart
X0 = (PAGE[0] - (11 * PITCH - (PITCH - PATCH))) // 2
LABEL = 140
FID = 120                        # corner squares, px
RGB = {"c": (0, 1, 1), "m": (1, 0, 1), "y": (1, 1, 0), "k": (0, 0, 0)}
NAMES = {"c": "Cyan", "m": "Magenta", "y": "Yellow", "k": "Black"}


def pgm(path):
    data = open(path, "rb").read()
    head = data.split(b"\n", 3)
    w, h = map(int, head[1].split())
    return w, h, head[3]


def sheet(toners, patch_dir):
    """Content stream ops, image XObjects and the layout of one sheet."""
    ops, images, layout = [], [], {"patches": []}
    y = 700  # px from the top
    top = y
    for t in toners:
        r, g, b = RGB[t]
        ops.append(f"BT /F1 11 Tf 0 g {X0 * PT:.2f} {(PAGE[1] - y - 40) * PT:.2f} Td ({NAMES[t]}) Tj ET")
        for col in range(11):
            ops.append(f"BT /F1 8 Tf 0 g {(X0 + col * PITCH + 120) * PT:.2f} {(PAGE[1] - y - LABEL + 25) * PT:.2f} Td ({col * 10}) Tj ET")
        y += LABEL
        for row, kind in enumerate(["12", "plain", "8"]):
            ops.append(f"BT /F1 7 Tf 0 g {(X0 - 230) * PT:.2f} {(PAGE[1] - y - PATCH // 2) * PT:.2f} Td ({'plain' if kind == 'plain' else kind + ' px'}) Tj ET")
            for col in range(11):
                pct = col * 10
                x = X0 + col * PITCH
                if kind == "plain":
                    # The tone the printer screens: toner coverage pct of t.
                    c = [1 - pct / 100 * (1 - v) for v in (r, g, b)]
                    ops.append(f"{c[0]:.4f} {c[1]:.4f} {c[2]:.4f} rg {x * PT:.4f} {(PAGE[1] - y - PATCH) * PT:.4f} {PATCH * PT:.4f} {PATCH * PT:.4f} re f")
                    layout["patches"].append({"toner": t, "kind": "plain", "pct": pct, "x": x, "y": y, "w": PATCH, "h": PATCH})
                elif 10 <= pct <= 90:
                    w, h, px = pgm(f"{patch_dir}/{t}_{kind}_{pct}.pgm")
                    # 1-bit mask, 0 = toner (painted).
                    bits = bytearray()
                    for j in range(h):
                        row_px = px[j * w:(j + 1) * w]
                        for i in range(0, w, 8):
                            byte = 0
                            for k in range(8):
                                if i + k < w and row_px[i + k] != 0:
                                    byte |= 0x80 >> k
                                elif i + k >= w:
                                    byte |= 0x80 >> k
                            bits.append(byte)
                    name = f"Im{len(images)}"
                    images.append((name, w, h, zlib.compress(bytes(bits), 9)))
                    ox, oy = x + (PATCH - w) // 2, y + (PATCH - h) // 2
                    ops.append(f"q {r} {g} {b} rg {w * PT:.4f} 0 0 {h * PT:.4f} {ox * PT:.4f} {(PAGE[1] - oy - h) * PT:.4f} cm /{name} Do Q")
                    layout["patches"].append({"toner": t, "kind": f"chart{kind}", "pct": pct, "x": ox, "y": oy, "w": w, "h": h})
            y += PITCH
        y += 120
    bottom = y - 120 - (PITCH - PATCH)
    left, right = X0, X0 + 10 * PITCH + PATCH
    corners = [(left - 250, top - 250), (right + 130, top - 250), (left - 250, bottom + 130), (right + 130, bottom + 130)]
    for cx, cy in corners:
        ops.append(f"0 g {cx * PT:.4f} {(PAGE[1] - cy - FID) * PT:.4f} {FID * PT:.4f} {FID * PT:.4f} re f")
    layout["fiducials"] = [[cx + FID / 2, cy + FID / 2] for cx, cy in corners]
    return ops, images, layout


def pdf(ops, images, path):
    content = ("\n".join(ops) + "\n").encode()
    xobj = " ".join(f"/{n} {7 + i} 0 R" for i, (n, *_) in enumerate(images))
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << {xobj} >> /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".encode(),
        b"<< /Length %d >>\nstream\n" % len(content) + content + b"endstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        b"<< /Title (Astrolabe tone calibration) >>",
    ]
    for _, w, h, data in images:
        objs.append(b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ImageMask true /BitsPerComponent 1 /Filter /FlateDecode /Length %d >>\nstream\n" % (w, h, len(data)) + data + b"\nendstream")
    out, offs = b"%PDF-1.4\n", []
    for i, o in enumerate(objs):
        offs.append(len(out))
        out += b"%d 0 obj\n" % (i + 1) + o + b"\nendobj\n"
    x = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1) + b"".join(b"%010d 00000 n \n" % o for o in offs)
    out += b"trailer\n<< /Size %d /Root 1 0 R /Info 6 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
    open(path, "wb").write(out)


def main():
    patch_dir, out_dir = sys.argv[1], sys.argv[2]
    layouts = {}
    for name, toners in (("calib-color", "cmy"), ("calib-black", "k")):
        ops, images, layout = sheet(toners, patch_dir)
        pdf(ops, images, f"{out_dir}/{name}.pdf")
        layouts[name] = layout
    json.dump(layouts, open(f"{out_dir}/calib-layout.json", "w"), indent=1)


if __name__ == "__main__":
    main()
