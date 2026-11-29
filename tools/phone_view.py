# Simulates a phone photo of one piece of the on-screen puzzle (screen/puzzle.png):
# a 1920x1440 frame centered on canvas pixel (cx, cy) [+ offset], with
# perspective tilt, camera scale, lens blur, motion blur and sensor noise.
# Usage: python3 tools/phone_view.py out.png cx cy [--scale 1.0] [--blur 1.0]
#        [--motion 0] [--noise 5] [--tilt 0.0002] [--seed 1] [--dx 0 --dy 0]
import sys, argparse, numpy as np
from PIL import Image, ImageFilter
ap = argparse.ArgumentParser()
ap.add_argument('out'); ap.add_argument('cx', type=float); ap.add_argument('cy', type=float)
ap.add_argument('--src', default='screen/puzzle.png')
ap.add_argument('--scale', type=float, default=1.0)   # photo px per screen px
ap.add_argument('--blur', type=float, default=1.0)
ap.add_argument('--motion', type=int, default=0)      # px of horizontal motion blur
ap.add_argument('--noise', type=float, default=5.0)
ap.add_argument('--tilt', type=float, default=0.0002)
ap.add_argument('--seed', type=int, default=1)
ap.add_argument('--dx', type=float, default=0); ap.add_argument('--dy', type=float, default=0)
a = ap.parse_args()
rng = np.random.default_rng(a.seed)
src = Image.open(a.src).convert('RGB')
W, H = 1920, 1440
s = 1.0 / a.scale
# Output pixel (u, v) -> source pixel, with a perspective term.
cx, cy = a.cx + a.dx, a.cy + a.dy
x0, y0 = cx - W / 2 * s, cy - H / 2 * s
coeffs = (s, 0.03 * s, x0, -0.02 * s, s, y0, a.tilt, a.tilt * 0.6)
img = src.transform((W, H), Image.PERSPECTIVE, coeffs, resample=Image.BICUBIC)
if a.blur > 0: img = img.filter(ImageFilter.GaussianBlur(a.blur))
arr = np.asarray(img).astype(float)
if a.motion > 1:
    k = a.motion; acc = np.zeros_like(arr)
    for i in range(k): acc += np.roll(arr, i - k // 2, axis=1)
    arr = acc / k
arr += rng.normal(0, a.noise, arr.shape)
Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8)).save(a.out)
