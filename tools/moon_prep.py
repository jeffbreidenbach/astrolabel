import sys
from PIL import Image, ImageFilter
import numpy as np
src, out = sys.argv[1], sys.argv[2]
a = np.asarray(Image.open(src)).astype(np.float32)
alpha = a[..., 3] / 255.0
g = 0.299 * a[..., 0] + 0.587 * a[..., 1] + 0.114 * a[..., 2]
m = alpha > 0.5
lo, hi = np.percentile(g[m], [0.5, 99.7])
t = np.clip((g - lo) / (hi - lo), 0, 1)
# S-curve for punch in the mid-tones, then local contrast (unsharp mask).
t = t * t * (3 - 2 * t) * 0.6 + t * 0.4
# Fill the sky with the limb's typical tone so sharpening leaves no ring.
t = np.where(alpha > 0.99, t, np.median(t[(alpha > 0.99) & (alpha < 1.01)]))
img = Image.fromarray((t * 255).astype(np.uint8))
img = img.filter(ImageFilter.UnsharpMask(radius=6, percent=80, threshold=0))
t = np.asarray(img).astype(np.float32) / 255
# Darkest maria a dark gray, not solid toner.
t = 0.16 + 0.84 * t
# Disk on white paper.
v = t * alpha + (1 - alpha)
ys, xs = np.nonzero(m)
cx, cy = (xs.min() + xs.max()) / 2, (ys.min() + ys.max()) / 2
d = max(xs.max() - xs.min(), ys.max() - ys.min())
# Letter, edge to edge; the disk 190 mm of the 215.9 mm width.
W = int(round(d * 215.9 / 190)); H = int(round(W * 279.4 / 215.9))
canvas = np.ones((H, W), np.float32)
x0, y0 = int(round(W / 2 - cx)), int(round(H / 2 - cy))
h, w = v.shape
cx0, cy0 = max(0, -x0), max(0, -y0)
canvas[max(0, y0):max(0, y0) + h - cy0, max(0, x0):max(0, x0) + w - cx0] = v[cy0:cy0 + min(h - cy0, H - max(0, y0)), cx0:cx0 + min(w - cx0, W - max(0, x0))]
Image.fromarray((canvas * 255).round().astype(np.uint8)).save(out, quality=88)
print(W, H, 'disk', d, 'stretch', lo, hi)
