# astrolabe-chart

Astrolabe is a self-locating halftone: a printed chart whose hatching encodes,
in every small patch, its own position. A camera that sees a few dozen cells
of a chart knows where on the chart it is looking, its angle and its scale.

**Symbology 0.1 is not final.** Charts printed now may need reprinting for a
later version.

```bash
pip install astrolabe-chart
```

This installs the Python module `astrolabe_chart` and the `astrolabe` command
(`astrolabe encode`, `decode`, `puzzle`, `screen`, `printer-check`).

## Encode

```python
import astrolabe_chart as ac

# 1024 x 1024 px at 600 dpi, 30 % black, origin cell (100, 200), turned 22.5°.
c, m, y, k = ac.encode(1024, 1024, (100, 200), [0, 0, 0, 0.3])
```

Each plane is a (height, width) uint8 array, 1 where that toner prints.
Coverage is each toner's hatch coverage, 0 to 1, C, M, Y, K: four numbers
for the whole chart, or a (height, width, 4) array. Cells are 16 px at
600 dpi at any `dpi`.

## Decode

```python
fix = ac.decode(rgb)            # (H, W, 3) RGB or (H, W) gray uint8
fix.x, fix.y                    # chart cell at the image center
fix.angle, fix.cell_px          # rotation (radians) and cell pitch (px)
fix.homography                  # 3 x 3, chart cells to image pixels
ac.decode(next_rgb, prior=fix.homography)   # faster near a previous fix
```

The chart must cover the image center. `NoFixError` means no chart there;
its subclass `LowConfidenceError` carries the uncertain guess in `.fix`.

## Locate every cell

```python
fix, cells = ac.locate_cells(rgb)
cells["i"], cells["j"]          # chart cell
cells["x"], cells["y"]          # image position of its center, px
ac.lattice_residuals(cells)     # (N, 2) offsets from the best-fit lattice
```

Cell positions are measured from each cell's own hatching to about 1/1000
cell. Only the surface the fix is on is returned.

## License

Apache 2.0. Source: <https://github.com/jeffbreidenbach/astrolabe>.
