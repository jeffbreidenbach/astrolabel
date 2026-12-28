import math
import struct
import zlib

import numpy as np
import pytest

import astrolabel_chart as ac

ORIGIN = (100, 200)
SIZE = 1024
CELL = 32  # the default cell_px: 1.355 mm at 600 dpi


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
    return ORIGIN[0] + (cx - x0) / CELL - 0.5, ORIGIN[1] + (cy - y0) / CELL - 0.5


def test_version():
    assert ac.SYMBOLOGY_VERSION == "0.6"


@pytest.mark.parametrize("turn", [0.0, ac.DEFAULT_TURN])
def test_encode_decode(turn):
    planes = ac.encode(SIZE, SIZE, [0, 0, 0, 0.3], origin=ORIGIN, turn=turn)
    assert len(planes) == 4
    for p in planes:
        assert p.shape == (SIZE, SIZE) and p.dtype == np.uint8
    assert planes[0].max() == 0 and 0.2 < planes[3].mean() < 0.4
    fix = ac.decode(render(planes))
    ex, ey = expected_center(turn)
    assert abs(fix.x - ex) < 0.1 and abs(fix.y - ey) < 0.1, (fix, ex, ey)
    assert abs(fix.cell_px - CELL) < 0.2
    h = fix.homography
    assert h.shape == (3, 3)
    # The homography maps the fix's cell to the image center.
    p = h @ [fix.x, fix.y, 1]
    assert np.allclose(p[:2] / p[2], [SIZE / 2, SIZE / 2], atol=0.5)


def test_decode_gray_and_track():
    gray = render(ac.encode(SIZE, SIZE, [0, 0, 0, 0.3], origin=ORIGIN))[..., 0]
    fix = ac.decode(gray)
    again = ac.track(gray, fix)
    assert abs(again.x - fix.x) < 0.05 and abs(again.y - fix.y) < 0.05


def test_coverage_array():
    cov = np.zeros((SIZE, SIZE, 4), np.float32)
    cov[..., 1] = 0.25
    cov[..., 3] = np.linspace(0.1, 0.4, SIZE)[None, :]
    planes = ac.encode(SIZE, SIZE, cov, origin=ORIGIN)
    assert planes[0].max() == 0 and planes[1].mean() > 0.15
    assert planes[3][:, :64].mean() < planes[3][:, -64:].mean()
    ex, ey = expected_center(ac.DEFAULT_TURN)
    fix = ac.decode(render(planes))
    assert abs(fix.x - ex) < 0.1 and abs(fix.y - ey) < 0.1


def test_picture():
    ramp = np.linspace(40, 200, 300).astype(np.uint8)
    gray = np.tile(ramp, (200, 1))
    planes = ac.encode(SIZE, SIZE, picture=gray, origin=ORIGIN)
    assert all(p.max() == 0 for p in planes[:3])
    assert planes[3][:, :100].mean() > planes[3][:, -100:].mean()
    ex, ey = expected_center(ac.DEFAULT_TURN)
    color = ac.encode(SIZE, SIZE, picture=np.dstack([gray, gray[:, ::-1], gray]), origin=ORIGIN)
    assert color[1].max() == 1
    for p in (planes, color):
        fix = ac.decode(render(p))
        assert abs(fix.x - ex) < 0.1 and abs(fix.y - ey) < 0.1
    for bad in (dict(), dict(coverage=[0, 0, 0, 0.3], picture=gray), dict(picture=gray[:0])):
        with pytest.raises(ValueError):
            ac.encode(SIZE, SIZE, **bad)


def test_locate_cells():
    image = render(ac.encode(SIZE, SIZE, [0, 0, 0, 0.3], origin=ORIGIN, turn=0.0))
    cells = ac.locate_cells(image, ac.decode(image))
    assert cells.dtype == ac.CELL_DTYPE
    assert len(cells) > 500
    # Turned 0: cell (i, j) spans px CELL (i - origin) to CELL (i - origin + 1); pixel centers are integers.
    assert np.allclose(cells["x"], CELL * (cells["i"] - ORIGIN[0]) + 15.5, atol=0.01)
    assert np.allclose(cells["y"], CELL * (cells["j"] - ORIGIN[1]) + 15.5, atol=0.01)
    r = ac.lattice_residuals(cells)
    assert r.shape == (len(cells), 2) and np.abs(r).max() < 0.1 / CELL


def test_odd_arguments():
    k = (0, 0, 0, 0.25)
    for bad in (dict(cell_px=0.5), dict(cell_px=np.nan), dict(cell_px=np.inf), dict(turn=np.nan), dict(turn=np.inf), dict(dpi=0), dict(dpi=np.nan)):
        with pytest.raises(ValueError):
            ac.encode(64, 64, k, **bad)
    with pytest.raises(ValueError):
        ac.encode(2**40, 2**40, k)
    for origin in ((-1, 0), (ac.CHART_CELLS[0], 0), (0, ac.CHART_CELLS[1])):
        with pytest.raises(ValueError):
            ac.encode(64, 64, k, origin=origin)


def test_transparent_is_white():
    rgba = np.zeros((40, 40, 4), np.uint8)
    rgba[:20, :, 3] = 255
    rgba[30:, :, 3] = 128
    rgb = np.zeros((40, 40, 3), np.uint8)
    rgb[20:30], rgb[30:] = 255, 127
    for a, b in zip(ac.encode(200, 200, picture=rgba), ac.encode(200, 200, picture=rgb)):
        assert (a == b).all()


def test_cell_px():
    fix = ac.decode(render(ac.encode(600, 600, [0, 0, 0, 0.3], origin=ORIGIN, cell_px=16)))
    assert abs(fix.cell_px - 16) < 0.2


def test_screen():
    blue = np.full((4, 6, 3), (60, 90, 200), np.uint8)
    rgb = ac.encode_screen(640, 480, blue, origin=ORIGIN, url="https://example.com/a")
    assert rgb.shape == (480, 640, 3) and rgb.dtype == np.uint8
    fix = ac.decode(rgb)
    assert abs(fix.cell_px - 12) < 0.1 and ac.read_payload(rgb, fix).content == "https://example.com/a"
    gray = ac.encode_screen(64, 48, blue[..., 0], cell_px=9, turn=0)
    assert (gray[..., 0] == gray[..., 2]).all()
    for bad in (dict(cell_px=0), dict(turn=np.nan), dict(origin=(-1, 0)), dict(url="x"), dict(text="a", data=b"b")):
        with pytest.raises(ValueError):
            ac.encode_screen(64, 48, blue, **bad)


def test_dpi_and_tones():
    pic = np.full((8, 8), 128, np.uint8)
    k = lambda **kw: ac.encode(640, 640, picture=pic, **kw)[3]
    assert (k(dpi=1200) == k(dpi=1200, cell_px=64)).all() and (k(dpi=1200) != k()).any()
    assert (k(tones=ac.ToneCurves()) == k()).all()
    assert abs(k(tones=ac.ToneCurves.linear()).mean() - 0.5) < 0.01
    line = "[[0, 0], [100, 100]]"
    text = f'{{"turn": 10, "cell mm": 0.677, "c": {line}, "m": {line}, "y": {line}, "k": [[0, 0], [70, 50], [100, 100]]}}'
    mine = ac.ToneCurves.from_json(text)
    assert abs(k(tones=mine).mean() - 0.7) < 0.01
    assert (k(tones=mine) == k(tones=mine, turn=10, cell_px=16)).all()
    with pytest.raises(ValueError):
        ac.ToneCurves.from_json("{}")


def save_gray(path, a):
    """A (height, width) uint8 array as a PNG."""
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    h, w = a.shape
    rows = b"".join(b"\0" + row.tobytes() for row in a)
    head = struct.pack(">IIBBBBB", w, h, 8, 0, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


@pytest.mark.parametrize(
    "payload, want",
    [(dict(url="https://example.com/a"), "https://example.com/a"), (dict(text="héllo"), "héllo"), (dict(data=b"\x01\xff"), "01ff")],
)
def test_payload(payload, want, tmp_path, capfd):
    k = (0, 0, 0, 0.3)
    planes = ac.encode(SIZE, SIZE, k, origin=ORIGIN, **payload)
    assert (planes[3] != ac.encode(SIZE, SIZE, k, origin=ORIGIN)[3]).any()
    save_gray(tmp_path / "chart.png", 255 * (1 - planes[3]))
    assert ac._run_cli(["decode", str(tmp_path / "chart.png")]) == 0
    assert want in capfd.readouterr().out
    # The same from Python, in gray and RGB.
    for image in (255 * (1 - planes[3]), render(planes)):
        fix = ac.decode(image)
        assert fix.has_payload
        reader = ac.PayloadReader()
        assert ac.read_payload(image, ac.track(image, fix)) == ac.read_payload(image, fix)
        assert reader.decode() is None and reader.cells == 0
        assert reader.add(image, fix) > 300 and reader.cells > 300
        p = reader.decode()
        assert {p.kind: p.content} == payload and p == ac.read_payload(image, fix)
        reader.clear()
        assert reader.decode() is None and reader.cells == 0


def test_no_payload():
    image = render(ac.encode(SIZE, SIZE, [0, 0, 0, 0.3], origin=ORIGIN))
    fix = ac.decode(image)
    reader = ac.PayloadReader()
    assert not fix.has_payload and reader.add(image, fix) > 300
    assert reader.decode() is None and ac.read_payload(image, fix) is None


def test_payload_adds_up():
    """Four quarters of a chart, none enough alone, together give the text."""
    text = "The opening of a longer text, too long for a quarter of this chart. " * 2
    n = 2 * SIZE
    image = 255 * (1 - ac.encode(n, n, (0, 0, 0, 0.3), origin=ORIGIN, text=text)[3])
    reader = ac.PayloadReader()
    for x, y in ((0, 0), (SIZE, 0), (0, SIZE), (SIZE, SIZE)):
        quarter = image[y : y + SIZE, x : x + SIZE]
        fix = ac.decode(quarter)
        one = ac.PayloadReader()
        one.add(quarter, fix)
        assert one.decode() is None
        reader.add(quarter, fix)
    assert reader.decode().content == text


def test_bad_payloads():
    k = (0, 0, 0, 0.3)
    for bad in (dict(url="https://a.com", text="b"), dict(url="not a link"), dict(data=bytes(100000))):
        with pytest.raises(ValueError):
            ac.encode(SIZE, SIZE, k, origin=ORIGIN, **bad)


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
