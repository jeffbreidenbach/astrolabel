"""Astrolabel: self-locating halftone charts.

Every small patch of a chart encodes its own position. The symbology is not
final: charts may need reprinting for a later version.
"""

from __future__ import annotations

from importlib import metadata as _metadata
from typing import NamedTuple, Union

import numpy as np

from ._astrolabel import (
    PRINT_CELL,
    SYMBOLOGY_VERSION,
    TILT_DEG,
    Fix,
    LowConfidenceError,
    NoFixError,
    run_cli as _run_cli,
)
from . import _astrolabel

__all__ = [
    "SYMBOLOGY_VERSION",
    "PRINT_CELL",
    "TILT_DEG",
    "CELL_DTYPE",
    "Fix",
    "NoFixError",
    "LowConfidenceError",
    "encode",
    "decode",
    "Payload",
    "PayloadReader",
    "locate_cells",
    "lattice_residuals",
]

try:
    __version__ = _metadata.version("astrolabel-chart")
except _metadata.PackageNotFoundError:  # not installed, e.g. run from a source tree
    __version__ = "unknown"

#: Rows of `locate_cells`: chart cell (i, j) and the image position (x, y) of its center.
CELL_DTYPE = np.dtype([("i", "<i8"), ("j", "<i8"), ("x", "<f8"), ("y", "<f8")])


def encode(width, height, origin, coverage, turn=TILT_DEG, cell_px=PRINT_CELL, *, url=None, text=None, data=None):
    """Encodes a chart `width` x `height` device px, turned `turn` degrees.

    `origin` (i, j) is the chart cell at the corner of the turned sheet's
    bounding box. `coverage` is each toner's hatch coverage, 0 to 1, in
    C, M, Y, K order: four numbers for the whole chart, or a
    (height, width, 4) array.

    `cell_px` is the size of a cell in device px. The default, 32, is 1.355 mm
    at 600 dpi; for the same size at another resolution, scale it (64 at
    1200 dpi).

    `url` (an https link), `text` (str) or `data` (bytes), at most one, is a
    payload the chart carries.

    Returns four (height, width) uint8 arrays, C, M, Y, K, 1 where that toner prints.
    """
    width, height = int(width), int(height)
    if width <= 0 or height <= 0:
        raise ValueError("width and height must be positive")
    cov = np.asarray(coverage, dtype=np.float32)
    if cov.shape != (4,) and cov.shape != (height, width, 4):
        raise ValueError(f"coverage must be (4,) or ({height}, {width}, 4), not {cov.shape}")
    cov = np.ascontiguousarray(cov).reshape(-1)
    i, j = origin
    return tuple(_astrolabel.encode(width, height, (int(i), int(j)), cov, float(turn), float(cell_px), url, text, data))


def _pixels(image):
    """Contiguous flat bytes and shape of an (H, W, 3) RGB, (H, W, 4) RGBA or (H, W) gray uint8 image."""
    a = np.asarray(image)
    if a.dtype != np.uint8:
        raise TypeError(f"image must be uint8, not {a.dtype}")
    if a.ndim == 3 and a.shape[2] == 4:
        a = a[..., :3]
    if not (a.ndim == 2 or (a.ndim == 3 and a.shape[2] == 3)):
        raise ValueError(f"image must be (H, W, 3) RGB or (H, W) gray, not {a.shape}")
    a = np.ascontiguousarray(a)
    return a.reshape(-1), list(a.shape)


def decode(image, prior=None, radius=12):
    """Decodes the chart at the image center.

    `image` is (H, W, 3) RGB or (H, W) gray uint8 (RGBA is read as RGB).
    `prior`, a 3 x 3 homography from chart cells to this image's pixels
    (typically a previous fix's, moved), decodes faster within `radius`
    cells of the address it predicts.

    Returns a `Fix`. Raises `NoFixError` if no chart is found, or its subclass
    `LowConfidenceError`, whose `.fix` holds the uncertain guess.
    """
    px, shape = _pixels(image)
    if prior is not None:
        prior = np.ascontiguousarray(prior, dtype=np.float64)
        if prior.shape != (3, 3):
            raise ValueError(f"prior must be 3 x 3, not {prior.shape}")
        prior = prior.reshape(-1)
    return _astrolabel.decode(px, shape, prior, int(radius))


class Payload(NamedTuple):
    """What a chart carries, as `PayloadReader.decode` read it."""

    #: "url", "text" or "data": the argument of `encode` that makes it.
    kind: str
    #: str for a link or text, bytes for data.
    content: Union[str, bytes]
    #: Estimated probability that it was misread.
    p_wrong: float
    #: Its length, bits.
    bits: int


class PayloadReader:
    """Reads a chart's payload from one image, or from several that add up.

    What it has seen is kept until `clear`, wherever on the chart the images
    were taken. Use a new reader, or `clear`, for another chart.
    """

    def __init__(self):
        self._raw = _astrolabel.RawReader()

    def add(self, image, fix):
        """Adds every cell `image` shows. `fix` is what `decode` returned for this same image.

        Returns the number of cells added.
        """
        px, shape = _pixels(image)
        return self._raw.add(px, shape, fix)

    def decode(self):
        """The `Payload`, or None if the chart has none or not enough of it has been seen."""
        p = self._raw.decode()
        return None if p is None else Payload(*p)

    def clear(self):
        """Forgets everything seen."""
        self._raw.clear()

    @property
    def cells(self):
        """How many different cells have been seen."""
        return self._raw.cells


def locate_cells(image):
    """Every chart cell the image shows, on the surface of the fix at its center.

    Returns `(fix, cells)`: `cells` is a structured array of `CELL_DTYPE`,
    chart cell (i, j) and image position (x, y) of its center, in pixels.
    Raises like `decode`.
    """
    px, shape = _pixels(image)
    fix, ij, xy = _astrolabel.locate(px, shape)
    cells = np.empty(len(ij), dtype=CELL_DTYPE)
    cells["i"], cells["j"] = ij[:, 0], ij[:, 1]
    cells["x"], cells["y"] = xy[:, 0], xy[:, 1]
    return fix, cells


def lattice_residuals(cells):
    """Each cell's offset (image px) from the projective lattice that best fits them all.

    `cells` is `locate_cells`'s array. Returns (N, 2) float64 (dx, dy);
    all NaN for fewer than 8 cells.
    """
    cells = np.asarray(cells)
    ij = np.ascontiguousarray(np.stack([cells["i"], cells["j"]], axis=1), dtype=np.int64).reshape(-1, 2)
    xy = np.ascontiguousarray(np.stack([cells["x"], cells["y"]], axis=1), dtype=np.float64).reshape(-1, 2)
    return _astrolabel.residuals(ij, xy)


def main():
    """The `astrolabel` command."""
    import sys

    sys.exit(_run_cli(sys.argv[1:]))
