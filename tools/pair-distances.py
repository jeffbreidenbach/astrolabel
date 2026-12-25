#!/usr/bin/env python3
"""Counts how far apart any two places on the chart are, exactly: every pair
of places, at every quarter turn, by the cells that differ. Writes
docs/whitepaper/pair-distances.json, which whitepaper-figures.py draws.

    python3 tools/pair-distances.py        (some minutes; needs gcc)

A view is 16 x 16 cells of a chart whose payload isn't read, so only cells
that are address cells at both places count. Every bit is an XOR of shift
register bits, so the difference of two places is linear in six string states
(column, row and mask, at each place). All are nonzero and, the periods 127
and 63 having no common factor, every combination comes up equally often. So
the differences are the words of a linear code: it is counted through its dual
(MacWilliams), and the nonzero states by inclusion and exclusion.
"""
import ctypes
import itertools
import json
import os
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from math import comb

from chartcode import BLOCKS, MASK, SX, SY, TAPS_M, TAPS_X, TAPS_Y, ROOT

V = 16  # cells across the view
C = """#include <stdint.h>
#include <string.h>
/* Weight counts of all sums of k words, in Gray code order. */
void count(const uint64_t *g, int k, int64_t *c) {
    memset(c, 0, 65 * 8);
    uint64_t w = 0;
    c[0] = 1;
    for (uint64_t i = 1; i < 1ull << k; i++) { w ^= g[__builtin_ctzll(i)]; c[__builtin_popcountll(w)]++; }
}"""


def steps(taps, degree):
    """Bit c of the string from a state, as a mask over the state's bits."""
    n, cols = 2**degree - 1, []
    for b in range(degree):
        st, bits = 1 << b, []
        for _ in range(n):
            bits.append(st & 1)
            st = st >> 1 | (bin(st & taps).count("1") & 1) << degree - 1
        cols.append(bits)
    return [sum(cols[b][c] << b for b in range(degree)) for c in range(n)]


GX, GY, GM = steps(TAPS_X, 7), steps(TAPS_Y, 7), steps(TAPS_M, 6)


def cell(i, j):
    """What the bit of the cell at i, j from a block's corner reads of the
    column, row and mask states there."""
    a, b = i // 4, j // 4
    return (GX[(a + SX[2 * (i % 4) + j % 2]) % 127], GY[(b + SY[2 * (j % 4) + i % 2]) % 127],
            GM[(BLOCKS[1] * a + BLOCKS[0] * b + MASK[i % 4 + 4 * (j % 4)]) % 63])


def reduce(rows):
    basis = {}
    for w in rows:
        while w:
            h = w.bit_length() - 1
            if h not in basis:
                basis[h] = w
                break
            w ^= basis[h]
    return basis


def dual(basis, n):
    heads = sorted(basis)
    for h in heads:
        for g in heads:
            if g > h and basis[g] >> h & 1:
                basis[g] ^= basis[h]
    return [1 << f | sum(1 << h for h in heads if basis[h] >> f & 1) for f in range(n) if f not in basis]


def krawtchouk(n):
    return [[sum((-1) ** s * comb(j, s) * comb(n - j, d - s) for s in range(d + 1)) for d in range(n + 1)] for j in range(n + 1)]


K = {n: krawtchouk(n) for n in (16, 32, 64)}


def weights(lib, rows, n):
    """How many combinations of `rows` have each weight."""
    basis = reduce(rows)
    k, c = len(basis), (ctypes.c_int64 * 65)()
    words = list(basis.values()) if k <= n - k else dual(basis, n)
    lib.count((ctypes.c_uint64 * max(len(words), 1))(*words), len(words), c)
    if k <= n - k:
        out = list(c[: n + 1])
    else:
        out = [sum(c[j] * K[n][j][d] for j in range(n + 1)) for d in range(n + 1)]
        assert all(x % 2 ** (n - k) == 0 for x in out)
        out = [x >> n - k for x in out]
    return [x << len(rows) - k for x in out]


def pairs(lib, turn, f, g):
    """Pairs of places at f and g within their blocks, the second turned."""
    cols = []
    for q, p in itertools.product(range(V), repeat=2):
        P, Q = p, q
        for _ in range(turn):
            P, Q = V - 1 - Q, P
        here, there = (f % 4 + P, f // 4 + Q), (g % 4 + p, g // 4 + q)
        if all(x % 4 < 2 for x in here + there):
            cols.append(cell(*here) + cell(*there))
    n = len(cols)
    if not n:
        return 0, []
    states = [[sum((c[z] >> b & 1) << t for t, c in enumerate(cols)) for b in range((7, 7, 6)[z % 3])] for z in range(6)]
    total = [0] * (n + 1)
    for used in itertools.product((0, 1), repeat=6):
        w = weights(lib, [r for z in range(6) if used[z] for r in states[z]], n)
        total = [t + (-1) ** (6 - sum(used)) * x for t, x in zip(total, w)]
    return n, total[::-1] if turn % 2 else total  # an odd turn swaps the hatch directions


def rivals(view, wanted):
    """Pairs with the same mask phase and turn, by cells that differ, of the
    `wanted` cells: their column and row states differ by any state at all."""
    out = [0] * (view * view + 1)
    odd = lambda x: bin(x).count("1") & 1
    for f in range(16):
        at = [(f % 4 + p, f // 4 + q) for q in range(view) for p in range(view)]
        cs = [cell(*x) for x in at if wanted(*x)]
        xs = [sum(odd(c[0] & s) << t for t, c in enumerate(cs)) for s in range(128)]
        ys = [sum(odd(c[1] & s) << t for t, c in enumerate(cs)) for s in range(128)]
        for x, y in itertools.product(range(128), repeat=2):
            out[bin(xs[x] ^ ys[y]).count("1")] += (126 + (x == 0)) * (126 + (y == 0)) * 63
    return out


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        so = os.path.join(tmp, "count.so")
        subprocess.run(["gcc", "-O3", "-march=native", "-shared", "-fPIC", "-x", "c", "-", "-o", so], input=C.encode(), check=True)
        lib = ctypes.CDLL(so)
        shared = {64: [0] * 65, 32: [0] * 33, 16: [0] * 17}  # by address cells the two views share
        with ThreadPoolExecutor(os.cpu_count() // 2) as pool:
            for n, t in pool.map(lambda a: pairs(lib, *a), itertools.product(range(4), range(16), range(16))):
                if n:
                    shared[n] = [a + b for a, b in zip(shared[n], t)]
    places = 127 * 127 * 63 * 16
    same = rivals(16, lambda i, j: i % 4 < 2 and j % 4 < 2)[:65]
    plain = rivals(10, lambda i, j: True)
    for h in (shared[64], same, plain):
        h[0] -= places  # a place and itself
    out = {"places": places, "rivals": same, "others": [a - b for a, b in zip(shared[64], same)], "rivals_plain_10": plain, "half": shared[32], "quarter": shared[16]}
    json.dump(out, open(os.path.join(ROOT, "docs", "whitepaper", "pair-distances.json"), "w"), indent=0)
    print({k: next(d for d, x in enumerate(v) if x) for k, v in out.items() if k != "places"}, "closest, cells")
