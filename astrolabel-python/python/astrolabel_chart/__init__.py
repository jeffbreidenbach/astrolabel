"""Astrolabel: self-locating halftone charts.

Every small patch of a chart encodes its own position. The symbology is not
final: charts may need reprinting for a later version.
"""

from __future__ import annotations

from importlib import metadata as _metadata
from typing import NamedTuple, Union

import numpy as np

from ._astrolabel import (
    CHART_CELLS,
    DEFAULT_TURN,
    SYMBOLOGY_VERSION,
    Fix,
    LowConfidenceError,
    NoFixError,
    ToneCurves,
    run_cli as _run_cli,
)
from . import _astrolabel

__all__ = [
    "encode",
    "encode_screen",
    "decode",
    "track",
    "read_payload",
    "locate_cells",
    "lattice_residuals",
    "Fix",
    "Payload",
    "PayloadReader",
    "ToneCurves",
    "NoFixError",
    "LowConfidenceError",
    "CELL_DTYPE",
    "CHART_CELLS",
    "DEFAULT_TURN",
    "SYMBOLOGY_VERSION",
]

try:
    __version__ = _metadata.version("astrolabel-chart")
except _metadata.PackageNotFoundError:  # not installed, e.g. run from a source tree
    __version__ = "unknown"

#: Rows of `locate_cells`: chart cell (i, j) and the image position (x, y) of its center.
CELL_DTYPE = np.dtype([("i", "<i8"), ("j", "<i8"), ("x", "<f8"), ("y", "<f8")])


def encode(
    width,
    height,
    coverage=None,
    *,
    picture=None,
    origin=(0, 0),
    dpi=600,
    cell_px=None,
    turn=None,
    tones=None,
    url=None,
    text=None,
    data=None,
):
    """Encodes a chart of `width` x `height` printer px.

    What it shows is one of:

    - `picture`: (H, W, 3) RGB, printed in color, or (H, W) gray, printed
      with black toner alone; uint8. RGBA is put on white. It is scaled to cover the chart, what
      sticks out trimmed evenly. Tones follow the printer's curves, `tones`.
    - `coverage`: the share of the paper each toner covers, 0 to 1, in C, M,
      Y, K order: four numbers for the whole chart, or a (height, width, 4)
      array. To be read, some toner needs 0.125 or more; black should stay
      at 0.75 or less.

    `origin` (x, y) is the part of the position code to print: the cell at
    the corner of the turned sheet's bounding box. It must be within
    `CHART_CELLS`, past which the code repeats. Charts to tell apart need
    parts that don't overlap.

    `dpi` is the printer's resolution. `cell_px` is the cell size in printer
    px, by default 1.355 mm to the nearest px: 32 at 600 dpi. `turn` is how
    many degrees the pattern (not the picture) is turned, by default 22.5.

    `tones` is a `ToneCurves`, by default those of a color laser printer. The
    cell size and turn that curves were measured at become the defaults.

    `url` (an https link), `text` (str) or `data` (bytes), at most one, is
    what the chart carries.

    Returns four (height, width) uint8 arrays, C, M, Y, K, 1 where that toner prints.
    """
    width, height = int(width), int(height)
    if width <= 0 or height <= 0:
        raise ValueError("width and height must be positive")
    if (coverage is None) == (picture is None):
        raise ValueError("give one of coverage and picture")
    if picture is not None:
        picture = _pixels(picture)
    else:
        coverage = np.asarray(coverage, dtype=np.float32)
        if coverage.shape not in ((4,), (height, width, 4)):
            raise ValueError(f"coverage must be (4,) or ({height}, {width}, 4), not {coverage.shape}")
        coverage = np.ascontiguousarray(coverage).reshape(-1)
    x, y = origin
    opt = lambda v: None if v is None else float(v)
    return tuple(_astrolabel.encode(width, height, coverage, picture, (int(x), int(y)), float(dpi), opt(cell_px), opt(turn), tones, url, text, data))


def encode_screen(width, height, picture, *, origin=(0, 0), cell_px=12, turn=DEFAULT_TURN, url=None, text=None, data=None):
    """Encodes a chart to show on a screen, `width` x `height` px.

    `picture` is (H, W, 3) RGB or (H, W) gray uint8 (RGBA is put on white),
    scaled to cover the chart, what sticks out trimmed evenly. The hatching
    darkens it softly. The other arguments are as for `encode`, with cells
    of 12 px.

    Returns a (height, width, 3) RGB uint8 array. Display it without
    rescaling, one image px per screen px.
    """
    width, height = int(width), int(height)
    if width <= 0 or height <= 0:
        raise ValueError("width and height must be positive")
    x, y = origin
    return _astrolabel.encode_screen(width, height, _pixels(picture), (int(x), int(y)), float(cell_px), float(turn), url, text, data)


def _pixels(image):
    """Contiguous flat bytes and shape of an (H, W, 3) RGB, (H, W, 4) RGBA or (H, W) gray uint8 image."""
    a = np.asarray(image)
    if a.dtype != np.uint8:
        raise TypeError(f"image must be uint8, not {a.dtype}")
    if a.ndim == 3 and a.shape[2] == 4:
        rgb, alpha = a[..., :3], a[..., 3:]
        if (alpha != 255).any():
            # On white, as the command does.
            alpha = alpha.astype(np.uint32)
            rgb = ((rgb * alpha + 255 * (255 - alpha) + 127) // 255).astype(np.uint8)
        a = rgb
    if not (a.ndim == 2 or (a.ndim == 3 and a.shape[2] == 3)):
        raise ValueError(f"image must be (H, W, 3) RGB or (H, W) gray, not {a.shape}")
    a = np.ascontiguousarray(a)
    return a.reshape(-1), list(a.shape)


def decode(image):
    """Finds the chart at the center of `image`, which it must cover.

    `image` is (H, W, 3) RGB or (H, W) gray uint8 (RGBA is
    put on white where it is transparent).

    Returns a `Fix`. Raises `NoFixError` if no chart is found, or its subclass
    `LowConfidenceError`, whose `.fix` holds the uncertain guess.
    """
    return _astrolabel.decode(*_pixels(image))


def track(image, previous):
    """`decode` for the next frame of a video, faster and with less of the chart in view.

    Looks only near where `previous`, the `Fix` of a frame of this same size,
    puts the chart. If it raises `NoFixError`, `decode` the frame.
    """
    return _astrolabel.track(*_pixels(image), previous)


def read_payload(image, fix):
    """The `Payload` of the chart that `fix`, this image's own, found.

    None if it has none, or the image shows too little of it: a
    `PayloadReader` adds up several images.
    """
    reader = PayloadReader()
    reader.add(image, fix)
    return reader.decode()


class Payload(NamedTuple):
    """What a chart carries, besides its position."""

    #: "url", "text" or "data": the argument of `encode` that makes it.
    kind: str
    #: str for a link or text, bytes for data.
    content: Union[str, bytes]


class PayloadReader:
    """Reads a payload that takes more than one image.

    What the images show adds up, wherever on the chart they were taken. Use
    a new reader, or `clear`, for another chart.
    """

    def __init__(self):
        self._raw = _astrolabel.RawReader()

    def add(self, image, fix):
        """Adds every cell `image` shows of the chart that `fix`, that image's own, found.

        Returns the number of cells added.
        """
        px, shape = _pixels(image)
        return self._raw.add(px, shape, fix)

    def decode(self):
        """The `Payload`, or None until enough of it has been seen."""
        p = self._raw.decode()
        return None if p is None else Payload(*p)

    def clear(self):
        """Forgets everything seen."""
        self._raw.clear()

    @property
    def cells(self):
        """How many different cells have been seen."""
        return self._raw.cells


def locate_cells(image, fix):
    """Every cell `image` shows of the chart that `fix`, this image's own, found.

    Returns a structured array of `CELL_DTYPE`: chart cell (i, j) and image
    position (x, y) of its center, in pixels, measured from the cell's own
    hatching. Only the surface the fix is on: another piece or chart in the
    same image needs its own, cropped around it.
    """
    ij, xy = _astrolabel.locate(*_pixels(image), fix)
    cells = np.empty(len(ij), dtype=CELL_DTYPE)
    cells["i"], cells["j"] = ij[:, 0], ij[:, 1]
    cells["x"], cells["y"] = xy[:, 0], xy[:, 1]
    return cells


def lattice_residuals(cells):
    """Each cell's offset, in chart cells, from the projective lattice that best fits them all.

    `cells` is `locate_cells`'s array. Returns (N, 2) float64 (di, dj);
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
