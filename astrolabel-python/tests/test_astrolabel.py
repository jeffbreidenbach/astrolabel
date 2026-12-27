import math

import numpy as np
import pytest

import astrolabel_chart as ac

ORIGIN = (100, 200)
SIZE = 512


def render(planes):
    """Toner planes to an RGB print on white paper."""
    c, m, y, k = (p.astype(np.float32) for p in planes)
    rgb = np.stack([(1 - c) * (1 - k), (1 - m) * (1 - k), (1 - y) * (1 - k)], axis=-1)
    return (255 * rgb).round().astype(np.uint8)


def expected_center(turn):
    """Chart cell at the image center of a SIZE x SIZE chart turned `turn` degrees (see chart::tilted_map)."""
    sn, cs = math.sin(math.radians(turn)), math.cos(math.radians(turn))
    to = lambda x, y: (cs * x + sn * y, -sn * x + cs * y)
    corners = [to(x, y) for x in (0, SIZE) for y in (0, SIZE)]
    x0, y0 = min(p[0] for p in corners), min(p[1] for p in corners)
    cx, cy = to(SIZE / 2, SIZE / 2)
    return ORIGIN[0] + (cx - x0) / 16 - 0.5, ORIGIN[1] + (cy - y0) / 16 - 0.5


def test_version():
    assert ac.SYMBOLOGY_VERSION == "0.6"


@pytest.mark.parametrize("turn", [0.0, ac.TILT_DEG])
def test_encode_decode(turn):
    planes = ac.encode(SIZE, SIZE, ORIGIN, [0, 0, 0, 0.3], turn=turn)
    assert len(planes) == 4
    for p in planes:
        assert p.shape == (SIZE, SIZE) and p.dtype == np.uint8
    assert planes[0].max() == 0 and 0.2 < planes[3].mean() < 0.4
    fix = ac.decode(render(planes))
    ex, ey = expected_center(turn)
    assert abs(fix.x - ex) < 0.1 and abs(fix.y - ey) < 0.1, (fix, ex, ey)
    assert abs(fix.cell_px - 16) < 0.2
    h = fix.homography
    assert h.shape == (3, 3)
    # The homography maps the fix's cell to the image center.
    p = h @ [fix.x, fix.y, 1]
    assert np.allclose(p[:2] / p[2], [SIZE / 2, SIZE / 2], atol=0.5)


def test_decode_gray_and_prior():
    gray = render(ac.encode(SIZE, SIZE, ORIGIN, [0, 0, 0, 0.3]))[..., 0]
    fix = ac.decode(gray)
    again = ac.decode(gray, prior=fix.homography)
    assert abs(again.x - fix.x) < 0.05 and abs(again.y - fix.y) < 0.05


def test_coverage_array():
    cov = np.zeros((SIZE, SIZE, 4), np.float32)
    cov[..., 1] = 0.25
    cov[..., 3] = np.linspace(0.1, 0.4, SIZE)[None, :]
    planes = ac.encode(SIZE, SIZE, ORIGIN, cov)
    assert planes[0].max() == 0 and planes[1].mean() > 0.15
    assert planes[3][:, :64].mean() < planes[3][:, -64:].mean()
    ex, ey = expected_center(ac.TILT_DEG)
    fix = ac.decode(render(planes))
    assert abs(fix.x - ex) < 0.1 and abs(fix.y - ey) < 0.1


def test_locate_cells():
    image = render(ac.encode(SIZE, SIZE, ORIGIN, [0, 0, 0, 0.3], turn=0.0))
    fix, cells = ac.locate_cells(image)
    assert cells.dtype == ac.CELL_DTYPE
    assert len(cells) > 500
    # Turned 0: cell (i, j) spans px 16 (i - origin) to 16 (i - origin + 1); pixel centers are integers.
    assert np.allclose(cells["x"], 16 * (cells["i"] - ORIGIN[0]) + 7.5, atol=0.01)
    assert np.allclose(cells["y"], 16 * (cells["j"] - ORIGIN[1]) + 7.5, atol=0.01)
    r = ac.lattice_residuals(cells)
    assert r.shape == (len(cells), 2) and np.abs(r).max() < 0.1


def test_odd_arguments():
    k = (0, 0, 0, 0.25)
    for bad in (dict(dpi=1e-3), dict(dpi=np.nan), dict(turn=np.nan), dict(turn=np.inf)):
        with pytest.raises(ValueError):
            ac.encode(64, 64, (0, 0), k, **bad)
    with pytest.raises(ValueError):
        ac.encode(2**40, 2**40, (0, 0), k)
    # An origin a period away draws the same cells.
    a, b = (ac.encode(200, 200, o, k)[3] for o in ((5, 6), (5 - 3556, 6 + 4572)))
    assert (a == b).all()
    im = (255 * (1 - ac.encode(200, 200, (100, 200), k)[3])).astype(np.uint8)
    fix = ac.decode(im)
    near = ac.decode(im, prior=fix.homography, radius=10**12)
    assert abs(near.x - fix.x) < 0.1 and abs(near.y - fix.y) < 0.1


def test_no_fix():
    with pytest.raises(ac.NoFixError):
        ac.decode(np.full((256, 256), 255, np.uint8))
    with pytest.raises(ac.NoFixError):
        ac.decode(np.zeros((8, 8), np.uint8))
    with pytest.raises(TypeError):
        ac.decode(np.zeros((64, 64), np.float32))


def test_cli():
    with pytest.raises(SystemExit) as e:
        import sys

        argv, sys.argv = sys.argv, ["astrolabel"]
        try:
            ac.main()
        finally:
            sys.argv = argv
    assert e.value.code == 1
