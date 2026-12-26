#!/usr/bin/env python3
"""Draws the white paper's figures (docs/whitepaper/*.svg). Those that show
the position code are drawn from the chart's own (chartcode.py), so they can't
drift from it; the distances are counted by pair-distances.py.

    python3 tools/whitepaper-figures.py
"""
import json
import math
import os

from chartcode import BLOCKS, H, MASK_H, MASK_W, ROOT, SX, W, X, bit, parts

OUT = os.path.join(ROOT, "docs", "whitepaper")


def is_address(i, j):
    """As payload::is_address: 2 x 2 blocks every 4 cells."""
    return i % 4 < 2 and j % 4 < 2


def hero():
    """Cells around (708, 304), 40 px each, turned 22.5 degrees as printed."""
    w, h, s, turn = 640, 360, 40, 22.5
    i0, j0 = 700, 300  # the cell at the unturned origin
    # The cells the turned frame can show.
    t = math.radians(-turn)
    pts = [(w / 2 + (x - w / 2) * math.cos(t) - (y - h / 2) * math.sin(t), h / 2 + (x - w / 2) * math.sin(t) + (y - h / 2) * math.cos(t)) for x, y in [(0, 0), (w, 0), (0, h), (w, h)]]
    c0, c1 = math.floor(min(p[0] for p in pts) / s), math.ceil(max(p[0] for p in pts) / s)
    r0, r1 = math.floor(min(p[1] for p in pts) / s), math.ceil(max(p[1] for p in pts) / s)
    lines = lambda y0, y1: " ".join(f"M{x} {y0} L{x + s} {y1}" for x in range(-s, s + 1, s // 2))
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">',
        "<title>Chart cells turned 22.5 degrees as printed; yellow cells are address cells</title>",
        "<defs>",
        # Bit 0: lines along x - y = const; bit 1: along x + y = const.
        f'<pattern id="h0" width="{s}" height="{s}" patternUnits="userSpaceOnUse"><path d="{lines(0, s)}" stroke="#111" stroke-width="4.5"/></pattern>',
        f'<pattern id="h1" width="{s}" height="{s}" patternUnits="userSpaceOnUse"><path d="{lines(s, 0)}" stroke="#111" stroke-width="4.5"/></pattern>',
        "</defs>",
        f'<g transform="rotate({turn} {w / 2} {h / 2})">',
    ]
    for r in range(r0, r1):
        for c in range(c0, c1):
            i, j = i0 + c, j0 + r
            fill = "#ffe600" if is_address(i, j) else "#fff"
            out.append(f'<rect x="{c * s}" y="{r * s}" width="{s}" height="{s}" fill="{fill}"/><rect x="{c * s}" y="{r * s}" width="{s}" height="{s}" fill="url(#h{bit(i, j)})"/>')
    out += ["</g>", "</svg>"]
    return "\n".join(out) + "\n"


def hatch():
    """The two bits at three tones, in the chart's axes and as printed."""
    w, h, s, turn = 640, 330, 64, 22.5
    tones = [("light", 1 / 8), ("medium", 3 / 8), ("dark", 3 / 4)]  # line width / period
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
        "<title>A cell of each bit at three tones, in the chart's own axes and turned 22.5 degrees as printed</title>",
        "<defs>",
    ]
    for t, (_, width) in enumerate(tones):
        for b in (0, 1):
            # A line center wherever (x - y) or (x + y) is a multiple of the
            # period, s / 2; drawn past the cell, which clips them.
            y0, y1 = (-s, 2 * s) if b == 0 else (2 * s, -s)
            d = " ".join(f"M{x} {y0} L{x + 3 * s} {y1}" for x in range(-3 * s, 2 * s + 1, s // 2))
            out.append(f'<pattern id="t{t}b{b}" width="{s}" height="{s}" patternUnits="userSpaceOnUse"><path d="{d}" stroke="#111" stroke-width="{width * s / 2 / math.sqrt(2):.2f}"/></pattern>')
    out += ["</defs>", f'<rect width="{w}" height="{h}" fill="#fff"/>', '<g font-size="14" fill="#111">']
    out += ['<text x="16" y="24">In the chart\'s own axes: lines at 45°</text>', '<text x="16" y="176">As printed, turned 22.5°</text>', "</g>"]
    for t, (name, _) in enumerate(tones):
        cx = 120 + 200 * t
        for cy, a in ((86, 0), (246, turn)):
            out.append(f'<g transform="translate({cx} {cy}) rotate({a}) translate({-s} {-s // 2})">')
            out += [f'<rect x="{b * s}" width="{s}" height="{s}" fill="url(#t{t}b{b})" stroke="#1a50c8" stroke-width="1.5"/>' for b in (0, 1)]
            out.append("</g>")
        out.append(f'<g font-size="13" fill="#555" text-anchor="middle"><text x="{cx - s // 2}" y="48">bit 0</text><text x="{cx + s // 2}" y="48">bit 1</text><text x="{cx}" y="138">{name}</text></g>')
    return "\n".join(out + ["</svg>"]) + "\n"


def code():
    """One whole mask, 28 x 36 cells from (700, 288): column, row and mask bits, and their XOR."""
    w, h, n, rows, s, gap = 640, 212, MASK_W, MASK_H, 4, 44
    i0, j0 = 25 * MASK_W, 8 * MASK_H
    panels = [
        ("column bits", lambda i, j: parts(i, j)[0]),
        ("row bits", lambda i, j: parts(i, j)[1]),
        ("mask", lambda i, j: parts(i, j)[2]),
        ("the chart's bits", bit),
    ]
    x0 = (w - 4 * n * s - 3 * gap) // 2
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
        "<title>28 by 36 cells of the position code: column bits, XOR row bits, XOR mask, give the chart's bits</title>",
        f'<rect width="{w}" height="{h}" fill="#fff"/>',
    ]
    for p, (name, f) in enumerate(panels):
        x, y = x0 + p * (n * s + gap), 20
        d = "".join(f"M{x + c * s} {y + r * s}h{s}v{s}h-{s}z" for r in range(rows) for c in range(n) if f(i0 + c, j0 + r))
        out.append(f'<path d="{d}" fill="#111" shape-rendering="crispEdges"/><rect x="{x}" y="{y}" width="{n * s}" height="{rows * s}" fill="none" stroke="#777"/>')
        out.append(f'<text x="{x + n * s // 2}" y="{y + rows * s + 24}" font-size="14" fill="#111" text-anchor="middle">{name}</text>')
        if p < 3:
            out.append(f'<text x="{x + n * s + gap // 2}" y="{y + rows * s // 2 + 8}" font-size="24" fill="#111" text-anchor="middle">{"⊕⊕="[p]}</text>')
    return "\n".join(out + ["</svg>"]) + "\n"


def layouts():
    """Address cells in blocks every 4 cells and, for comparison, every 8."""
    w, h, n, s = 640, 312, 16, 14
    every8 = lambda i, j: (i // 2 - j // 2) % 4 == 0
    out=[f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
     "<title>Address cells in two layouts: blocks every 4 cells read half the columns, blocks along diagonals every 8 read them all</title>",
     f'<rect width="{w}" height="{h}" fill="#fff"/>']
    for x,name,f,d in ((60,"Every 4 (chosen)",is_address,4),(356,"Every 8, along diagonals",every8,8)):
        y=34
        out.append(f'<text x="{x}" y="22" font-size="15" fill="#111">{name}</text>')
        for j in range(n):
            for i in range(n):
                out.append(f'<rect x="{x+i*s}" y="{y+j*s}" width="{s}" height="{s}" fill="{"#ffe600" if f(i,j) else "#e4e4e4"}" stroke="#fff"/>')
        # A pair the screen multiplies: the same column, d rows apart.
        a,b=[(x+s*.5,y+s*(r+.5)) for r in (0,d)]
        out.append(f'<path d="M{a[0]} {a[1]}V{b[1]}" stroke="#1a50c8" stroke-width="2.5"/><circle cx="{a[0]}" cy="{a[1]}" r="4" fill="#1a50c8"/><circle cx="{b[0]}" cy="{b[1]}" r="4" fill="#1a50c8"/>')
        out.append(f'<text x="{x-10}" y="{(a[1]+b[1])/2+5}" font-size="14" fill="#1a50c8" text-anchor="end">{d}</text>')
        read=[any(f(i,j) for j in range(n)) for i in range(n)]
        for i in range(n):
            out.append(f'<rect x="{x+i*s+1}" y="{y+n*s+8}" width="{s-2}" height="10" fill="{"#2b8a3e" if read[i] else "#fff"}" stroke="#2b8a3e"/>')
        out.append(f'<text x="{x}" y="{y+n*s+38}" font-size="13" fill="#555">{sum(read)} of {n} columns read</text>')
    return "\n".join(out+["</svg>"])+"\n"


def fours():
    """Four blocks of cells, and where the even rows of their address columns
    read the column string."""
    w, h, n, rows, s, x0, y0, i0 = 700, 372, 16, 8, 26, 142, 34, 700
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
           "<title>The same column of each block of 4 cells reads the next bit of the string, so the address columns read runs of bits in a row</title>",
           f'<rect width="{w}" height="{h}" fill="#fff"/>', f'<text x="{x0}" y="20" font-size="15" fill="#111">Four blocks across, columns {i0} to {i0 + n - 1}</text>']
    colors = ("#d9480f", "#1a50c8")
    for r in range(rows):
        for c in range(n):
            out.append(f'<rect x="{x0 + c * s}" y="{y0 + r * s}" width="{s}" height="{s}" fill="{"#ffe600" if is_address(i0 + c, r) else "#f1f1f1"}" stroke="#fff"/>')
            if r % 2 == 0 and is_address(i0 + c, r):
                out.append(f'<text x="{x0 + (c + .5) * s}" y="{y0 + r * s + 18}" font-size="14" font-weight="bold" fill="{colors[c % 4]}" text-anchor="middle">{parts(i0 + c, 0)[0]}</text>')
    d = "".join(f"M{x0 + c * s} {y0 + r * s}h{4 * s}v{4 * s}h-{4 * s}z" for c in range(0, n, 4) for r in range(0, rows, 4))
    out.append(f'<path d="{d}" fill="none" stroke="#777" stroke-width="1.5"/>')
    bottom, y, b, count = y0 + rows * s, 302, 20, 12
    for q, color in enumerate(colors):
        first = (i0 // 4 + SX[2 * q]) % 127 - 4  # bits shown before the run
        X0 = 60 + q * 320
        out.append(f'<text x="{X0}" y="{y + 42}" font-size="13" fill="{color}">{("First", "Second")[q]} column of each block:</text><text x="{X0}" y="{y + 58}" font-size="13" fill="{color}">4 bits in a row, starting at bit {(first + 4) % 127}</text>')
        for t in range(count):
            run = 4 <= t < 8
            v = X[(first + t) % 127]
            out.append(f'<rect x="{X0 + t * b}" y="{y}" width="{b}" height="{b + 2}" fill="{"#ffe600" if run else "#fff"}" stroke="#aaa"/><text x="{X0 + (t + .5) * b}" y="{y + 16}" font-size="14" fill="{color if run else "#999"}" font-weight="{"bold" if run else "normal"}" text-anchor="middle">{v}</text>')
        for k in range(4):
            assert X[(first + 4 + k) % 127] == parts(i0 + 4 * k + q, 0)[0]
            out.append(f'<path d="M{x0 + (4 * k + q + .5) * s} {bottom + 2}L{X0 + (4 + k + .5) * b} {y - 2}" stroke="{color}" stroke-width="1.5"/>')
    return "\n".join(out + ["</svg>"]) + "\n"


def string():
    """The column string, itself moved on, and the XOR of the two."""
    w, h, n, s, x0, move = 700, 206, 127, 5, 32, 11
    moved = [X[(t + move) % n] for t in range(n)]
    both = [a ^ b for a, b in zip(X, moved)]
    at = next(e for e in range(n) if both == [X[(t + e) % n] for t in range(n)])
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
           "<title>A shift register string XORed with a shifted copy of itself is the same string, from another starting point</title>", f'<rect width="{w}" height="{h}" fill="#fff"/>']
    for q, (name, bits, start, color) in enumerate((("The string", X, 0, "#111"), (f"The same string, read from {move} bits on", moved, n - move, "#111"),
                                                    (f"Their XOR: the same string again, read from {at} bits on", both, n - at, "#1a50c8"))):
        y = 28 + 62 * q
        d = "".join(f"M{x0 + t * s} {y}h{s}v22h-{s}z" for t in range(n) if bits[t])
        out.append(f'<text x="{x0}" y="{y - 8}" font-size="14" fill="{color}">{name}</text><path d="{d}" fill="{color}" shape-rendering="crispEdges"/><rect x="{x0}" y="{y}" width="{n * s}" height="22" fill="none" stroke="#777"/>')
        X0 = x0 + start * s
        out.append(f'<path d="M{X0} {y + 25}l-5 8h10z" fill="#d9480f"/>')
        if q:
            out.append(f'<text x="8" y="{y + 17}" font-size="20" fill="#111">{" ⊕="[q]}</text>')
    out.append(f'<path d="M{x0 + 4} 191l-5 8h10z" fill="#d9480f"/><text x="{x0 + 16}" y="200" font-size="13" fill="#555">where the string\'s first bit is</text>')
    return "\n".join(out + ["</svg>"]) + "\n"


def wrap():
    """Where each block of the mask reads its string, and one block more each
    way: the next copy of the mask."""
    (bw, bh), s, x0, y0 = BLOCKS, 34, 16, 34
    w, h = 640, y0 + (bh + 2) * s + 12
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
           "<title>Blocks step 9 along the string going right and 7 going down; past the last block of a row or column the next copy of the mask carries on without a break</title>",
           f'<rect width="{w}" height="{h}" fill="#fff"/>', f'<text x="{x0}" y="22" font-size="15" fill="#111">Where each block reads the string of 63</text>']
    for r in range(bh + 2):
        for c in range(bw + 2):
            v, inside = (bh * c + bw * r) % 63, c < bw and r < bh
            fill = "#ffe600" if v == 0 else "#fff" if inside else "#ececec"
            out.append(f'<rect x="{x0 + c * s}" y="{y0 + r * s}" width="{s}" height="{s}" fill="{fill}" stroke="#ccc"/><text x="{x0 + (c + .5) * s}" y="{y0 + r * s + 22}" font-size="14" fill="{"#111" if inside or v == 0 else "#777"}" text-anchor="middle">{v}</text>')
    out.append(f'<rect x="{x0}" y="{y0}" width="{bw * s}" height="{bh * s}" fill="none" stroke="#1a50c8" stroke-width="3"/>')
    x = x0 + (bw + 2) * s + 24
    for y, color, text in ((60, "#1a50c8", "One mask: 7 × 9 blocks, 28 × 36 cells"), (100, "#111", "Right: 9 steps along the string"), (122, "#111", "Down: 7 steps along the string"),
                           (162, "#111", "7 blocks right: 7 × 9 = 63 steps"), (184, "#111", "9 blocks down: 9 × 7 = 63 steps"), (206, "#111", "Either way, back where it began"),
                           (246, "#555", "Every place on the string is used once."), (268, "#555", "Gray: the next copy of the mask, which"), (290, "#555", "carries on with the same steps.")):
        out.append(f'<text x="{x}" y="{y}" font-size="14" fill="{color}">{text}</text>')
    return "\n".join(out + ["</svg>"]) + "\n"


def separation():
    """Places by how many cells differ from the true one, counted exactly."""
    d = json.load(open(os.path.join(OUT, "pair-distances.json")))
    blue, orange, places = "#257de0", "#f47230", d["places"]
    w, h, x0, pw, ph, lo, hi = 720, 520, 76, 624, 170, -8, 6
    panels = ((78, "Lookalikes where the mask looks different", d["others"], blue, "Closest: 6 cells differ", 6),
              (308, "Rivals: lookalikes where the mask looks the same", d["rivals"], orange, "Closest: 18 cells differ", 18))
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif" font-size="13" fill="#666">',
           "<title>Lookalikes on the chart by how many of 64 address cells differ: the closest differ in 6, and the closest rivals in 18</title>",
           f'<rect width="{w}" height="{h}" fill="#fff"/>', '<text x="16" y="24" font-size="15" fill="#191919">How closely do other places look like this one?</text>',
           '<text x="16" y="44">Lookalikes per place on the chart, by how many of 64 address cells differ (log scale)</text>']
    for y0, name, counts, color, note, first in panels:
        py = lambda v: y0 + ph * (1 - (math.log10(v) - lo) / (hi - lo))
        out.append(f'<text x="{x0}" y="{y0 - 8}" font-size="14" fill="#191919">{name}</text>')
        for e, t in ((-6, "1 in a million"), (-3, "1 in 1,000"), (0, "1"), (3, "1,000"), (6, "1 million")):
            out.append(f'<path d="M{x0} {py(10**e):.1f}h{pw}" stroke="#e6e6e6"/><text x="{x0 - 8}" y="{py(10**e) + 4.5:.1f}" font-size="{9.5 if e < 0 else 12}" text-anchor="end">{t}</text>')
        bw = pw / 65
        for k, n in enumerate(counts):
            if n:
                y = py(n / places)
                out.append(f'<rect x="{x0 + k * bw + 1:.1f}" y="{y:.1f}" width="{bw - 2:.1f}" height="{y0 + ph - y:.1f}" fill="{color}"/>')
        out.append(f'<path d="M{x0} {y0 + ph}h{pw}" stroke="#bbb"/>')
        for k in range(0, 65, 8):
            out.append(f'<text x="{x0 + (k + .5) * bw:.1f}" y="{y0 + ph + 17}" text-anchor="middle">{k}</text>')
        X1, Y1 = x0 + (first + .5) * bw, py(counts[first] / places) - 6
        out.append(f'<path d="M{X1:.1f} {Y1:.1f}V{y0 + 24}" stroke="#777"/><text x="{X1 + 5:.1f}" y="{y0 + 20}" fill="#191919"  stroke="#fff" stroke-width="4" paint-order="stroke">{note}</text>')
    out.append(f'<text x="{x0 + pw / 2}" y="{h - 6}" text-anchor="middle">Cells that differ</text>')
    out.append(f'<text x="{x0}" y="{h - 6}" fill="#191919">← closer lookalikes</text>')
    return "\n".join(out + ["</svg>"]) + "\n"


def rivals():
    """The true place, its closest rival in a 10-cell view, and one that
    differs in as many cells as most do."""
    k, s, row, here = 10, 15, 980, 211
    cells = lambda i, j: [[bit(i + c, j + r) for c in range(k)] for r in range(k)]
    true = cells(here, row)
    diff = lambda other: sum(a != b for p, q in zip(true, other) for a, b in zip(p, q))
    far = {}
    for i in range(here % MASK_W, W - k, MASK_W):
        for j in range(row % MASK_H, H - k, MASK_H):
            if (i, j) != (here, row):
                far.setdefault(diff(cells(i, j)), []).append((i, j))
    assert min(far) >= 30
    apart = lambda p: abs(p[0] - here) + abs(p[1] - row)
    near, usual = max(far[min(far)], key=apart), min(far[50], key=lambda p: abs(p[0] - 1500) + abs(p[1] - 3000))
    w, h, x0, y0, side = 780, 262, 16, 36, 117
    tall = side * H / W
    blue, orange, gray = "#1a50c8", "#d9480f", "#555"
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
           f"<title>Rivals look the same to the mask. The closest to this place still differs in {min(far)} of 100 cells; most differ in about half</title>",
           f'<rect width="{w}" height="{h}" fill="#fff"/>',
           f'<text x="{x0}" y="24" font-size="15" font-weight="bold" fill="#111">The whole chart</text>',
           f'<rect x="{x0}" y="{y0}" width="{side}" height="{tall:.0f}" fill="#f6f6f6" stroke="#bbb"/>']
    dots = "".join(f"M{x0 + side * i / W:.1f} {y0 + tall * j / H:.1f}h0" for j in range(row % MASK_H, H, MASK_H) for i in range(here % MASK_W, W, MASK_W))
    out.append(f'<path d="{dots}" stroke="#e8a878" stroke-width=".5" stroke-linecap="round"/>')
    for (i, j), c, t in (((here, row), blue, "A"), (near, orange, "B"), (usual, gray, "C")):
        x, y = x0 + side * i / W, y0 + tall * j / H
        out.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="5" fill="{c}" stroke="#fff" stroke-width="1.5"/>'
                   f'<text x="{x + 9:.1f}" y="{y + 5:.1f}" font-size="16" font-weight="bold" fill="{c}" stroke="#f6f6f6" stroke-width="5" paint-order="stroke">{t}</text>')
    for l, text in enumerate(("Dots: places where the", "mask looks as it does at A")):
        out.append(f'<text x="{x0}" y="{y0 + tall + 20 + 17 * l:.0f}" font-size="13" fill="{gray}">{text}</text>')
    for q, (grid, c, t, note) in enumerate(((true, blue, "A, the true place", ("what the camera sees", "")),
                                            (cells(*near), orange, "B, its closest rival", (f"{min(far)} of 100 cells differ", "")),
                                            (cells(*usual), gray, "C, a usual rival", ("50 of 100 cells differ", "")))):
        x = 212 + q * 192
        out.append(f'<text x="{x}" y="24" font-size="15" font-weight="bold" fill="{c}">{t}</text>')
        for r, (line, a_line) in enumerate(zip(grid, true)):
            for p, (b, a) in enumerate(zip(line, a_line)):
                fill, ink = ("#ffb566", "#000") if a != b else ("#fff", "#777")
                out.append(f'<rect x="{x + p * s}" y="{y0 + r * s}" width="{s}" height="{s}" fill="{fill}" stroke="#ddd"/>'
                           f'<text x="{x + p * s + s / 2}" y="{y0 + r * s + 11.5}" font-size="11.5" font-family="monospace" fill="{ink}" text-anchor="middle">{b}</text>')
        out.append(f'<text x="{x}" y="{y0 + k * s + 20}" font-size="13" fill="{c}">{note[0]}</text>')
    return "\n".join(out + ["</svg>"]) + "\n"


def interleave():
    """Column bits at two places whose symbols share nearly every first bit."""
    w, h, n, rows, s = 640, 350, 12, 6, 20
    a, b = 508, 1684  # apart by a multiple of 28: the mask is the same
    ink = [("#111", "#e4e4e4"), ("#1a50c8", "#d3def6")]  # first and second bits: 1, 0
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
        "<title>Column bits at two places on the chart: nearly the same without interleave, different with it</title>",
        f'<rect width="{w}" height="{h}" fill="#fff"/>',
    ]
    for x, il, name in ((100, 1, "No interleave"), (380, 2, "Interleave 2")):
        out.append(f'<text x="{x}" y="22" font-size="15" fill="#111">{name}</text>')
        marks = []
        for y, i0 in ((34, a), (186, b)):
            for r in range(rows):
                for c in range(n):
                    v = parts(i0 + c, r % il)[0]
                    out.append(f'<rect x="{x + c * s}" y="{y + r * s}" width="{s}" height="{s}" fill="{ink[r % il][1 - v]}" stroke="#fff"/>')
                    if v != parts(a + c, r % il)[0]:
                        marks.append(f'<rect x="{x + c * s + 2}" y="{y + r * s + 2}" width="{s - 4}" height="{s - 4}" fill="none" stroke="#e8590c" stroke-width="3"/>')
        out += marks
        text, color = (f"{len(marks)} of {n * rows} cells differ", "#c2410c") if marks else ("No cell differs", "#111")
        out.append(f'<text x="{x}" y="332" font-size="14" fill="{color}">{text}</text>')
    for y, name, i in ((90, "Place A", a), (242, "Place B", b)):
        out.append(f'<text x="14" y="{y}" font-size="14" fill="#111">{name}</text><text x="14" y="{y + 18}" font-size="12" fill="#555">column {i}</text>')
    return "\n".join(out + ["</svg>"]) + "\n"


def spectrum():
    """The search ring to scale, and the carriers of 10 px cells."""
    cx, cy, px = 320, 165, 300  # center, and SVG units per cycle/pixel
    outer, inner = 0.47 * px, 2 * math.sqrt(2) / 64 * px
    d = 2 * math.sqrt(2) / 10 * px / math.sqrt(2)
    out = [
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 330" width="640" height="330" font-family="sans-serif">',
        "<title>Sketch of the power spectrum: two strong peaks at right angles inside a search ring, each with a mirror image through the origin</title>",
        '<rect width="640" height="330" fill="#fff"/>',
        f'<path d="M{cx - outer:.1f} {cy}A{outer:.1f} {outer:.1f} 0 0 1 {cx + outer:.1f} {cy}H{cx + inner:.1f}A{inner:.1f} {inner:.1f} 0 0 0 {cx - inner:.1f} {cy}Z" fill="#e8eef7"/>',
        f'<g fill="none" stroke="#777" stroke-dasharray="4 4"><circle cx="{cx}" cy="{cy}" r="{inner:.1f}"/><circle cx="{cx}" cy="{cy}" r="{outer:.1f}"/></g>',
        f'<g stroke="#777"><path d="M130 {cy}H505M{cx} 318V10"/><path d="M{cx} {cy}l{-d:.1f} {-d:.1f}M{cx} {cy}l{d:.1f} {-d:.1f}" stroke="#111" stroke-width="1.5"/></g>',
        f'<path d="M513 {cy}l-9 -4v8zM{cx} 4l-4 9h8z" fill="#777"/>',
    ]
    for sx, sy, color in ((-1, -1, "#111"), (1, -1, "#111"), (1, 1, "#999"), (-1, 1, "#999")):
        out.append(f'<circle cx="{cx + sx * d:.1f}" cy="{cy + sy * d:.1f}" r="7" fill="{color}"/>')

    def sub(x, y, text, low, size, color, anchor="start"):
        return f'<text x="{x}" y="{y}" font-size="{size}" fill="{color}" text-anchor="{anchor}">{text}<tspan font-size="{size - 4}" dy="4">{low}</tspan></text>'

    # The code searches f_y > 0, and labels the pair so that g1 x g2 < 0.
    for sx, sy, text, n, color in ((-1, -1, "carrier 1, g", 1, "#111"), (1, -1, "carrier 2, g", 2, "#111"), (1, 1, "mirror of g", 1, "#555"), (-1, 1, "mirror of g", 2, "#555")):
        y = cy + sy * 105
        out.append(f'<path d="M{cx + sx * (d + 9):.1f} {cy + sy * (d + 4):.1f}L{cx + sx * 158} {y}" stroke="#aaa"/>')
        out.append(sub(cx + sx * 164, y + 5, text, n, 14, color, "start" if sx > 0 else "end"))
    out.append(f'<path d="M{cx + 0.8 * outer:.1f} {cy - 38}L478 {cy - 48}" stroke="#aaa"/><text x="484" y="{cy - 43}" font-size="14" fill="#555">searched half of ring</text>')
    out += [sub(519, cy + 5, "f", "x", 14, "#555"), sub(cx + 10, 16, "f", "y", 14, "#555")]
    return "\n".join(out + ["</svg>"]) + "\n"


if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    for f in (hero, hatch, code, interleave, layouts, fours, string, wrap, separation, rivals, spectrum):
        open(os.path.join(OUT, f.__name__ + ".svg"), "w").write(f())
