#!/usr/bin/env python3
"""Draws the white paper's figures (docs/whitepaper/*.svg). The hero,
the code figure and the interleave figure are drawn from the chart's own code
(astrolabel-core/src/codes.txt), so they can't drift from it.

    python3 tools/whitepaper-figures.py
"""
import math
import os

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "docs", "whitepaper")


def load_code():
    d = {}
    for line in open(os.path.join(ROOT, "astrolabel-core", "src", "codes.txt")):
        if line[0] != "#" and " " in line:
            k, v = line.split(None, 1)
            d[k] = v.strip()
    hx, hy, mh = d["hx"], d["hy"], d["mh"]
    il, m = int(d["il"]), int(d["m"])
    n = len(hx) // il

    def parts(i, j):
        """What the bit of cell (i, j) is made of: column, row, mask."""
        return int(hx[(i % n) * il + (j % n) % il]), int(hy[(j % n) * il + (i % n) % il]), int(mh[(j % m) * m + i % m])

    def bit(i, j):
        """The position bit of cell (i, j), as CodeSet::position_bit."""
        a, b, c = parts(i, j)
        return a ^ b ^ c

    return bit, parts


def is_address(i, j):
    """As payload::is_address: 2 x 2 blocks every 4 cells."""
    return i % 4 < 2 and j % 4 < 2


def hero(bit):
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


def code(bit, parts):
    """32 x 32 cells from (704, 288): column, row and mask bits, and their XOR."""
    w, h, n, s, gap = 640, 196, 32, 4, 36
    i0, j0 = 704, 288  # multiples of 32: the mask from its corner
    panels = [
        ("column bits", lambda i, j: parts(i, j)[0]),
        ("row bits", lambda i, j: parts(i, j)[1]),
        ("mask", lambda i, j: parts(i, j)[2]),
        ("the chart's bits", bit),
    ]
    x0 = (w - 4 * n * s - 3 * gap) // 2
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
        "<title>32 by 32 cells of the position code: column bits, XOR row bits, XOR mask, give the chart's bits</title>",
        f'<rect width="{w}" height="{h}" fill="#fff"/>',
    ]
    for p, (name, f) in enumerate(panels):
        x, y = x0 + p * (n * s + gap), 20
        d = "".join(f"M{x + c * s} {y + r * s}h{s}v{s}h-{s}z" for r in range(n) for c in range(n) if f(i0 + c, j0 + r))
        out.append(f'<path d="{d}" fill="#111" shape-rendering="crispEdges"/><rect x="{x}" y="{y}" width="{n * s}" height="{n * s}" fill="none" stroke="#777"/>')
        out.append(f'<text x="{x + n * s // 2}" y="{y + n * s + 24}" font-size="14" fill="#111" text-anchor="middle">{name}</text>')
        if p < 3:
            out.append(f'<text x="{x + n * s + gap // 2}" y="{y + n * s // 2 + 8}" font-size="24" fill="#111" text-anchor="middle">{"⊕⊕="[p]}</text>')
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


def rivals(bit):
    """The true place and its rivals on the whole chart, and its cells against
    a rival 2 column bits away and the closest the chart allows, 5."""
    n, k, m, s = 2048, 10, 32, 15
    row, here, rival = 980, 211, 1139
    cells = lambda i: [[bit(i + c, row + r) for c in range(k)] for r in range(k)]
    # Two column bits flipped, those of columns 4 and 8 in even rows: not a
    # place on the chart, but what a rule of 2 bits would allow.
    near = [[b ^ (r % 2 == 0 and c in (3, 7)) for c, b in enumerate(line)] for r, line in enumerate(cells(here))]
    diff = lambda other: sum(a != b for p, q in zip(cells(here), other) for a, b in zip(p, q))
    assert (rival - here) % m == 0 and (diff(near), diff(cells(rival))) == (10, 25)
    w, h, x0, y0, side = 780, 262, 16, 36, 150
    at = lambda v: side * v / n
    blue, orange, gray = "#1a50c8", "#d9480f", "#555"
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
           "<title>Rivals look the same to the mask. One 2 bits apart would differ in only 10 of 100 cells; the closest on the chart is 5 bits apart and differs in 25</title>",
           f'<rect width="{w}" height="{h}" fill="#fff"/>',
           f'<text x="{x0}" y="24" font-size="15" font-weight="bold" fill="#111">The whole chart</text>',
           f'<rect x="{x0}" y="{y0}" width="{side}" height="{side}" fill="#f6f6f6" stroke="#bbb"/>']
    dots = "".join(f"M{x0 + at(i):.1f} {y0 + at(j):.1f}h0" for j in range(row % m, n, m) for i in range(here % m, n, m))
    out.append(f'<path d="{dots}" stroke="#e8a878" stroke-width="1.1" stroke-linecap="round"/>')
    for i, c, t in ((here, blue, "A"), (rival, orange, "B")):
        x, y = x0 + at(i), y0 + at(row)
        out.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="5" fill="{c}" stroke="#fff" stroke-width="1.5"/>'
                   f'<text x="{x:.1f}" y="{y - 10:.1f}" font-size="16" font-weight="bold" fill="{c}" stroke="#f6f6f6" stroke-width="5" paint-order="stroke" text-anchor="middle">{t}</text>')
    for l, text in enumerate(("Dots: places where the", "mask looks as it does at A")):
        out.append(f'<text x="{x0}" y="{y0 + side + 20 + 17 * l}" font-size="13" fill="{gray}">{text}</text>')
    for q, (grid, c, t, note) in enumerate(((cells(here), blue, "A, the true place", ("what the camera sees", "")),
                                            (near, gray, "A rival 2 bits apart", ("10 of 100 cells differ:", "too close, not allowed")),
                                            (cells(rival), orange, "B, 5 bits apart", ("25 of 100 cells differ:", "as close as rivals get")))):
        x = 212 + q * 192
        out.append(f'<text x="{x}" y="24" font-size="15" font-weight="bold" fill="{c}">{t}</text>')
        for r, (line, true) in enumerate(zip(grid, cells(here))):
            for p, (b, a) in enumerate(zip(line, true)):
                X, Y = x + p * s, y0 + r * s
                fill, ink = ("#ffb566", "#000") if a != b else ("#fff", "#777")
                out.append(f'<rect x="{X}" y="{Y}" width="{s}" height="{s}" fill="{fill}" stroke="#ddd"/>'
                           f'<text x="{X + s / 2}" y="{Y + 11.5}" font-size="11.5" font-family="monospace" fill="{ink}" text-anchor="middle">{int(b)}</text>')
        for l, text in enumerate(note):
            out.append(f'<text x="{x}" y="{y0 + k * s + 20 + 17 * l}" font-size="13" fill="{c}">{text}</text>')
    return "\n".join(out + ["</svg>"]) + "\n"


def plot(title, xs, lines, notes=()):
    """Position found (%) against cells across the view: `lines` of (name,
    color, values), a name of None repeating the color above; `notes` of
    (x, percent, text)."""
    w, h, x0, y0, pw, ph = 560, 330, 56, 58, 480, 214
    px = lambda x: x0 + pw * (x - xs[0]) / (xs[-1] - xs[0])
    py = lambda y: y0 + ph * (1 - y / 100)
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif" font-size="13" fill="#666">',
           f"<title>{title}</title>", f'<rect width="{w}" height="{h}" fill="#fff"/>',
           f'<text x="{x0 - 40}" y="20" font-size="15" fill="#191919">Position found, by size of view</text>']
    x = x0 - 40
    for name, color, _ in lines:
        if name:
            out.append(f'<path d="M{x} 38h18" stroke="{color}" stroke-width="2"/><circle cx="{x + 9}" cy="38" r="4" fill="{color}"/><text x="{x + 24}" y="42.5">{name}</text>')
            x += 38 + 6.2 * len(name)
    for y in range(0, 101, 25):
        out.append(f'<path d="M{x0} {py(y):.1f}h{pw}" stroke="{"#bbb" if y == 0 else "#e6e6e6"}"/><text x="{x0 - 8}" y="{py(y) + 4.5:.1f}" text-anchor="end">{y}%</text>')
    for v in xs:
        out.append(f'<text x="{px(v):.1f}" y="{y0 + ph + 20}" text-anchor="middle">{v}</text>')
    out.append(f'<text x="{x0 + pw / 2}" y="{y0 + ph + 42}" text-anchor="middle">Cells across the view</text>')
    for _, color, ys in reversed(lines):
        pts = [(px(a), py(b)) for a, b in zip(xs, ys)]
        out.append(f'<path d="M{"L".join(f"{a:.1f} {b:.1f}" for a, b in pts)}" fill="none" stroke="{color}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/>')
        out += [f'<circle cx="{a:.1f}" cy="{b:.1f}" r="4" fill="{color}" stroke="#fff" stroke-width="2" paint-order="stroke"/>' for a, b in pts]
    for x, y, text in notes:
        out.append(f'<text x="{px(x):.1f}" y="{py(y):.1f}" fill="#191919">{text}</text>')
    return "\n".join(out + ["</svg>"]) + "\n"


BLUE, ORANGE, AQUA = "#257de0", "#f47230", "#00b894"


def sizes():
    """Logged camera reads placed on charts of two sizes."""
    return plot("On logged camera reads, sizes 2048 and 4096 do equally well except in small views of a chart with a payload, where 2048 does better",
                (14, 16, 18, 22, 28),
                (("Size 2048", BLUE, (26, 54, 62, 74, 83)), ("Size 4096", ORANGE, (19, 49, 59, 73, 83)),
                 (None, BLUE, (83, 87, 89, 93, 95)), (None, ORANGE, (83, 87, 89, 92, 95))),
                ((19.4, 80, "Plain chart"), (19.4, 56, "Small data payload, not yet read")))


def shares():
    """A quarter or an eighth of the cells as address cells, simulated."""
    return plot("With an eighth of the cells as address cells, no view 16 cells across finds its position; with a quarter, 96% do",
                (14, 16, 20, 24, 28),
                (("A quarter", BLUE, (75, 96, 99, 98, 99)), ("An eighth, half of each block", ORANGE, (0, 0, 54, 88, 93)),
                 ("An eighth, half as many blocks", AQUA, (0, 0, 55, 91, 98))))


def noise():
    """Position found against noise at three chart sizes, simulated."""
    levels = (5, 15, 25, 35, 50)
    panels = (("Plain chart", ((91.8, 75.0, 56.9, 44.4, 29.3), (91.4, 74.5, 56.4, 43.7, 29.4), (91.5, 74.7, 56.8, 45.2, 28.7))),
              ("Small data payload, not yet read", ((85.6, 70.8, 53.1, 40.4, 25.6), (83.9, 69.2, 51.3, 40.1, 26.4), (79.7, 66.2, 51.1, 40.5, 25.4))))
    sizes = (("Size 1024", AQUA), ("Size 2048", BLUE), ("Size 4096", ORANGE))
    w, h, y0, pw, ph = 720, 320, 84, 290, 180
    py = lambda y: y0 + ph * (1 - y / 100)
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif" font-size="13" fill="#666">',
           "<title>Position found falls with noise in the same way at sizes 1024, 2048 and 4096; only with a payload and light noise does 4096 fall behind</title>",
           f'<rect width="{w}" height="{h}" fill="#fff"/>', '<text x="12" y="20" font-size="15" fill="#191919">Position found, by amount of noise</text>']
    for k, (name, color) in enumerate(sizes):
        x = 12 + 108 * k
        out.append(f'<path d="M{x} 40h18" stroke="{color}" stroke-width="2"/><circle cx="{x + 9}" cy="40" r="4" fill="{color}"/><text x="{x + 24}" y="44.5">{name}</text>')
    for q, (name, values) in enumerate(panels):
        x0 = 54 + q * 350
        px = lambda v: x0 + pw * (v - levels[0]) / (levels[-1] - levels[0])
        out.append(f'<text x="{x0}" y="72" font-size="14" fill="#191919">{name}</text>')
        for y in range(0, 101, 25):
            out.append(f'<path d="M{x0} {py(y):.1f}h{pw}" stroke="{"#bbb" if y == 0 else "#e6e6e6"}"/><text x="{x0 - 8}" y="{py(y) + 4.5:.1f}" text-anchor="end">{y}%</text>')
        out.append(f'<text x="{x0}" y="{y0 + ph + 20}">Light noise</text><text x="{x0 + pw}" y="{y0 + ph + 20}" text-anchor="end">Nearly hopeless</text>')
        for k in (0, 2, 1):
            pts = [(px(a), py(b)) for a, b in zip(levels, values[k])]
            out.append(f'<path d="M{"L".join(f"{a:.1f} {b:.1f}" for a, b in pts)}" fill="none" stroke="{sizes[k][1]}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/>')
            out += [f'<circle cx="{a:.1f}" cy="{b:.1f}" r="4" fill="{sizes[k][1]}" stroke="#fff" stroke-width="2" paint-order="stroke"/>' for a, b in pts]
    return "\n".join(out + ["</svg>"]) + "\n"


def interleave(parts):
    """Column bits at two places whose symbols share every first bit."""
    w, h, n, rows, s = 640, 350, 12, 6, 20
    a, b = 120, 1816  # apart by a multiple of 32: the mask is the same
    ink = [("#111", "#e4e4e4"), ("#1a50c8", "#d3def6")]  # first and second bits: 1, 0
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" font-family="sans-serif">',
        "<title>Column bits at two places on the chart: the same without interleave, different with it</title>",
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


SPECTRUM = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 300" width="640" height="300" font-family="sans-serif">
<title>Sketch of the power spectrum: two strong peaks at right angles inside a search ring, each with a mirror image through the origin</title>
<rect width="640" height="300" fill="#fff"/>
<g stroke="#777" stroke-width="1">
<line x1="40" y1="150" x2="600" y2="150"/><line x1="320" y1="15" x2="320" y2="285"/>
<line x1="320" y1="150" x2="392" y2="78"/><line x1="320" y1="150" x2="392" y2="222"/>
</g>
<g fill="none" stroke="#777" stroke-dasharray="4 4">
<circle cx="320" cy="150" r="40"/><circle cx="320" cy="150" r="128"/>
</g>
<circle cx="392" cy="78" r="9" fill="#111"/><circle cx="392" cy="222" r="9" fill="#111"/>
<circle cx="248" cy="222" r="9" fill="#999"/><circle cx="248" cy="78" r="9" fill="#999"/>
<g font-size="14" fill="#111"><text x="404" y="74">carrier 1, g₁</text><text x="404" y="236">carrier 2, g₂</text></g>
<g font-size="13" fill="#555"><text x="160" y="72">mirror</text><text x="160" y="240">mirror</text>
<text x="452" y="152">search ring</text><text x="575" y="168">fₓ</text><text x="328" y="28">f_y</text></g>
</svg>
"""

if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    bit, parts = load_code()
    # The drawn bits are the chart's: cells 700 to 715 of row 300, as printed.
    assert "".join(str(bit(700 + c, 300)) for c in range(16)) == "1100000101001010"
    open(os.path.join(OUT, "hero.svg"), "w").write(hero(bit))
    open(os.path.join(OUT, "spectrum.svg"), "w").write(SPECTRUM)
    open(os.path.join(OUT, "hatch.svg"), "w").write(hatch())
    open(os.path.join(OUT, "code.svg"), "w").write(code(bit, parts))
    open(os.path.join(OUT, "interleave.svg"), "w").write(interleave(parts))
    open(os.path.join(OUT, "layouts.svg"), "w").write(layouts())
    open(os.path.join(OUT, "rivals.svg"), "w").write(rivals(bit))
    open(os.path.join(OUT, "shares.svg"), "w").write(shares())
    open(os.path.join(OUT, "noise.svg"), "w").write(noise())
    open(os.path.join(OUT, "sizes.svg"), "w").write(sizes())
