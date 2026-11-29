#!/usr/bin/env python3
"""How small a window can locate a fix, for interleaved position codes.

Today's code (m = 1): h(i, j) = X[i] xor Y[j] (xor a fixed mask): every column
bit X[i] is repeated in every visible row. Interleaved (m > 1):
h(i, j) = X[i][j mod m] xor Y[j][i mod m], so each column carries m bits, read
by every m-th row. m = window size would be a fully 2-D code (each cell its own
bits). The address space is held at today's: one plane locates x mod L and
y mod L (L = 331); the other plane, mod 330, completes it by CRT. Both planes
must be right.

Each cell's reading is mu * (+-1) + N(0, 1): mu = 0.71 matches the ~76 %
per-cell agreement measured on real phone frames. Decoding is exact maximum
likelihood over all L x L offsets per plane, with the lattice, rotation and
mask phase taken as known (they are separate steps). Reported: the fraction
of windows decoded right, and the median margin of the best score over the
runner-up in noise units (larger = safer against accepting a wrong answer).

Usage: python3 tools/code_study.py [trials]
"""
import sys
import numpy as np

rng = np.random.default_rng(1)
TRIALS = int(sys.argv[1]) if len(sys.argv) > 1 else 300


def plane_ok(L, m, w, mu, C, R):
    ox, oy = rng.integers(L), rng.integers(L)
    i = np.arange(w)
    # Pattern and noisy reading.
    P = C[(ox + i)[:, None] % L, (i % m)[None, :]] * R[(oy + i)[None, :] % L, (i % m)[:, None]]
    obs = mu * P + rng.standard_normal((w, w))
    # Score of every offset pair: sum over residue classes (a = j mod m, b = i mod m).
    S = np.zeros((L, L))
    offs = (np.arange(L)[:, None] + i[None, :]) % L          # L x w
    for a in range(m):
        ja = i[i % m == a]
        for b in range(m):
            ib = i[i % m == b]
            if len(ja) == 0 or len(ib) == 0:
                continue
            Ca = C[offs[:, ib], a]                            # L x |ib|
            Rb = R[offs[:, ja], b]                            # L x |ja|
            S += Ca @ obs[np.ix_(ib, ja)] @ Rb.T
    best = np.unravel_index(np.argmax(S), S.shape)
    flat = np.sort(S.ravel())
    return best == (ox, oy), (flat[-1] - flat[-2]) / np.sqrt(w * w)


def builtin():
    """Today's sequences (searched for window distance), as +-1 columns."""
    seqs = {}
    for line in open("astrolabe-core/src/default_codes.txt"):
        k, _, v = line.strip().partition(" ")
        if k in ("hx", "hy", "vx", "vy"):
            seqs[k] = (1.0 - 2.0 * np.array([int(c) for c in v]))[:, None]
    return {331: (seqs["hx"], seqs["hy"]), 330: (seqs["vx"], seqs["vy"])}


BUILTIN = builtin()


def study(m, w, mu, trials=TRIALS):
    """m = 1 uses today's sequences; m > 1 random ones (no distance search)."""
    ok, margins = 0, []
    for _ in range(trials):
        good = True
        for L in (331, 330):
            if m == 1:
                C, R = BUILTIN[L]
            else:
                C = rng.choice([-1.0, 1.0], size=(L, m))
                R = rng.choice([-1.0, 1.0], size=(L, m))
            r, mg = plane_ok(L, m, w, mu, C, R)
            good &= r
            margins.append(mg)
        ok += good
    return ok / trials, np.median(margins)


if __name__ == "__main__":
    import os
    ms = [int(x) for x in os.environ.get("MS", "1,2,3").split(",")]
    for mu in [float(x) for x in os.environ.get("MUS", "0.71,1.0").split(",")]:
        print(f"\nper-cell signal/noise {mu}  ({100 * (0.5 + 0.5 * __import__('math').erf(mu / 2 ** 0.5)):.0f} % of cells agree)")
        print("window | " + " | ".join(f"m={m}{' (today)' if m == 1 else ''}" for m in ms))
        for w in (7, 8, 9, 10, 11, 12, 13, 15):
            cols = []
            for m in ms:
                p, mg = study(m, w, mu)
                cols.append(f"{100 * p:5.1f}% margin {mg:4.2f}")
            print(f"{w:4}   | " + " | ".join(cols))
