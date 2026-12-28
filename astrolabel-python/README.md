# astrolabel-chart

Astrolabel is a self-locating halftone: a printed chart whose hatching encodes,
in every small patch, its own position. A camera that sees a few dozen cells
of a chart knows where on the chart it is looking, its angle and its scale.

**Symbology 0.6 is not final.** Charts printed now may need reprinting for a
later version.

```bash
pip install astrolabel-chart
```

This installs the Python module `astrolabel_chart` and the `astrolabel` command
(`astrolabel encode`, `decode`, `calibrate`).

## Encode

```python
import astrolabel_chart as ac

# A US Letter sheet at 600 dpi that shows a picture and carries a link.
c, m, y, k = ac.encode(5100, 6600, picture=rgb, url="https://example.com")

# A plain gray one: 25 % black, from origin cell (540, 512).
c, m, y, k = ac.encode(5100, 6600, [0, 0, 0, 0.25], origin=(540, 512))
```

Each plane is a (height, width) uint8 array, 1 where that toner prints. A
picture, (H, W, 3) RGB or (H, W) gray uint8, is scaled to cover the chart.
In place of one, give each toner's coverage, 0 to 1, C, M, Y, K: four numbers
for the whole chart, or a (height, width, 4) array. A chart can carry
`text="..."` or `data=b"..."` instead of a link.

Cells are 1.355 mm, or `cell_px` printer px. Give `dpi` if the printer's
resolution is not 600.

Tone curves are those of a Brother HL-3170CDW laser printer. For your own,
use the file that `astrolabel calibrate` writes:

```python
tones = ac.ToneCurves.from_json(open("my-printer.json").read())
c, m, y, k = ac.encode(5100, 6600, picture=rgb, tones=tones)
```

For a screen rather than paper, `encode_screen` gives one RGB image. Display
it without rescaling, one image pixel per screen pixel:

```python
image = ac.encode_screen(3840, 2160, rgb, url="https://example.com")
```

## Decode

```python
fix = ac.decode(photo)          # (H, W, 3) RGB or (H, W) gray uint8
fix.x, fix.y                    # chart cell at the image center
fix.angle, fix.cell_px          # rotation (radians) and cell pitch (px)
fix.homography                  # 3 x 3, chart cells to image pixels

fix = ac.track(next_frame, fix) # in a video: faster, near the last fix
```

The chart must cover the image center. `NoFixError` means no chart there;
its subclass `LowConfidenceError` carries the uncertain guess in `.fix`.

## Read a payload

```python
payload = ac.read_payload(photo, fix)   # None if there is none, or too little of it
payload.kind, payload.content           # "url", "text" or "data"; str, or bytes
```

One image is often enough. For a long payload, add up several images of the
same chart, each with its own fix:

```python
reader = ac.PayloadReader()
reader.add(photo, fix)
payload = reader.decode()
```

## Locate every cell

```python
cells = ac.locate_cells(photo, fix)
cells["i"], cells["j"]          # chart cell
cells["x"], cells["y"]          # image position of its center, px
ac.lattice_residuals(cells)     # (N, 2) offsets from the best-fit lattice, in cells
```

Cell positions are measured from each cell's own hatching to about 1/2000
cell. Only the surface the fix is on is returned.

## License

Apache 2.0. Source: <https://github.com/jeffbreidenbach/astrolabel>.
