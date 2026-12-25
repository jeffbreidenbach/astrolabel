"""The chart's position code for the tools here, from the constants of
astrolabel-core/src/codes.rs, so they can't drift from it."""
import os
import re

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
_src = open(os.path.join(ROOT, "astrolabel-core", "src", "codes.rs")).read()
_nums = lambda name: [int(x) for x in re.findall(r"\d+", re.search(rf"const {name}: .*? = (.*);", _src)[1])]

TAPS_X, *SX = _nums("SEQUENCE_X")
TAPS_Y, *SY = _nums("SEQUENCE_Y")
TAPS_M, = _nums("MASK_TAPS")
BLOCKS = _nums("MASK_BLOCKS")  # the mask, in blocks of 4 x 4 cells
MASK = [r * r % 63 for r in range(16)]  # starts of a block's places


def shift_register(taps, degree):
    st, out = 1, []
    for _ in range(2**degree - 1):
        out.append(st & 1)
        st = st >> 1 | (bin(st & taps).count("1") & 1) << degree - 1
    return out


X, Y, M = shift_register(TAPS_X, 7), shift_register(TAPS_Y, 7), shift_register(TAPS_M, 6)
MASK_W, MASK_H = 4 * BLOCKS[0], 4 * BLOCKS[1]
W, H = 127 * MASK_W, 127 * MASK_H


def parts(i, j):
    """What the bit of cell (i, j) is made of: column, row, mask."""
    i, j = i % W, j % H
    a, b = i // 4, j // 4
    return (X[(a + SX[2 * (i % 4) + j % 2]) % 127], Y[(b + SY[2 * (j % 4) + i % 2]) % 127],
            M[(BLOCKS[1] * a + BLOCKS[0] * b + MASK[i % 4 + 4 * (j % 4)]) % 63])


def bit(i, j):
    """The position bit of cell (i, j), as CodeSet::position_bit."""
    a, b, c = parts(i, j)
    return a ^ b ^ c


# The bits printed (codes.rs, printed_bits_are_fixed).
for _r, _hex in enumerate(re.findall(r'"([0-9a-f]{8})"', _src)[:4]):
    assert int("".join(str(bit(3540 + c, 4570 + _r)) for c in range(32)), 2) == int(_hex, 16)
