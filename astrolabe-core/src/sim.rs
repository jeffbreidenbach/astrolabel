//! Print + camera simulator used by tests and the `bench` command.

use crate::codes::{CodeSet, Rng};
use crate::encode::{encode, Screen, Separations, ToneImage};

#[derive(Clone, Debug)]
pub struct PrintModel {
    /// Toner spread / optical dot gain, Gaussian sigma in device pixels.
    pub spread_px: f64,
}

impl Default for PrintModel {
    fn default() -> Self {
        PrintModel { spread_px: 0.7 }
    }
}

#[derive(Clone, Debug)]
pub struct CameraModel {
    pub width: usize,
    pub height: usize,
    pub px_per_cell: f64,
    /// Rotation of the camera relative to the page, radians.
    pub angle: f64,
    /// Legacy perspective warp (0 = none; 0.2 ≈ strong). It bends the image
    /// away from the center but leaves the center unforeshortened; use
    /// `tilt_deg` for a physical camera tilt.
    pub tilt: [f64; 2],
    /// Physical tilt between the optical axis and the page normal (degrees),
    /// for a pinhole camera; 0 disables it.
    pub tilt_deg: f64,
    /// Direction of the tilt's foreshortening, measured on the page from the
    /// chart's +x axis (degrees): 0 squashes along x, 45 along a diagonal.
    pub tilt_dir_deg: f64,
    /// Horizontal field of view of the frame (degrees). The decode window of
    /// a phone covers roughly 7-15 degrees.
    pub fov_deg: f64,
    /// Lens/defocus blur, Gaussian sigma in camera pixels.
    pub blur_px: f64,
    /// Additive Gaussian noise, 8-bit units.
    pub noise: f64,
    /// Linear illumination falloff across the frame (0 = even).
    pub shading: f64,
}

impl Default for CameraModel {
    fn default() -> Self {
        CameraModel {
            width: 128,
            height: 128,
            px_per_cell: 5.0,
            angle: 0.3,
            tilt: [0.0, 0.0],
            tilt_deg: 0.0,
            tilt_dir_deg: 0.0,
            fov_deg: 10.0,
            blur_px: 0.8,
            noise: 4.0,
            shading: 0.2,
        }
    }
}

/// Toner absorption per (R, G, B) for C, M, Y, K, with realistic cross-talk.
pub const ABSORB: [[f32; 3]; 4] = [[0.90, 0.25, 0.08], [0.12, 0.88, 0.35], [0.02, 0.08, 0.88], [0.92, 0.92, 0.92]];

pub fn gaussian_blur(data: &mut [f32], w: usize, h: usize, sigma: f64) {
    if sigma < 0.2 {
        return;
    }
    let r = (3.0 * sigma).ceil() as isize;
    let k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp() as f32).collect();
    let sum: f32 = k.iter().sum();
    let k: Vec<f32> = k.iter().map(|v| v / sum).collect();
    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut a = 0.0;
            for (t, &kv) in k.iter().enumerate() {
                let xx = (x as isize + t as isize - r).clamp(0, w as isize - 1) as usize;
                a += kv * data[y * w + xx];
            }
            tmp[y * w + x] = a;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut a = 0.0;
            for (t, &kv) in k.iter().enumerate() {
                let yy = (y as isize + t as isize - r).clamp(0, h as isize - 1) as usize;
                a += kv * tmp[yy * w + x];
            }
            data[y * w + x] = a;
        }
    }
}

/// Simulated printed reflectance (R, G, B planes, 0..1) of 1-bit separations.
pub fn render_print(sep: &crate::encode::Separations, spread_px: f64) -> [Vec<f32>; 3] {
    let (w, h) = (sep.width, sep.height);
    let mut refl = [vec![1.0f32; w * h], vec![1.0f32; w * h], vec![1.0f32; w * h]];
    for (c, plane) in sep.planes.iter().enumerate() {
        if plane.iter().all(|&v| v == 0) {
            continue;
        }
        let mut ink: Vec<f32> = plane.iter().map(|&v| v as f32).collect();
        gaussian_blur(&mut ink, w, h, spread_px);
        for (ch, out) in refl.iter_mut().enumerate() {
            let a = ABSORB[c][ch];
            for (o, &i) in out.iter_mut().zip(&ink) {
                *o *= 1.0 - a * i.clamp(0.0, 1.0);
            }
        }
    }
    refl
}

pub struct Shot {
    /// Interleaved 8-bit RGB camera frame.
    pub rgb: Vec<u8>,
    pub width: usize,
    pub height: usize,
    /// Ground-truth global cell coordinates of the frame center.
    pub x: f64,
    pub y: f64,
}

/// Renders the chart around global cell position `center`, "prints" it and
/// photographs it.
pub fn shoot(
    codes: &CodeSet,
    screen: &Screen,
    tone: &dyn Fn(i64, i64) -> [f32; 4],
    center: (f64, f64),
    print: &PrintModel,
    cam: &CameraModel,
    rng: &mut Rng,
) -> Shot {
    let n = screen.params.cell_px;
    let r = render_radius(cam);
    let (ci, cj) = (center.0.floor() as i64, center.1.floor() as i64);
    let origin = (ci - r, cj - r);
    let cells = (2 * r + 1) as usize;
    let tones = ToneImage {
        width: cells,
        height: cells,
        tones: (0..cells * cells).map(|k| tone(origin.0 + (k % cells) as i64, origin.1 + (k / cells) as i64)).collect(),
    };
    let sep = encode(&tones, origin, codes, screen);
    photograph(&sep, n, origin, center, print, cam, rng)
}

/// Cells (each way) to render around the frame center so that a frame of
/// `cam` sees only chart.
pub fn render_radius(cam: &CameraModel) -> i64 {
    let tilt_margin = (1.0 + 2.0 * (cam.tilt[0].abs() + cam.tilt[1].abs())) / cam.tilt_deg.to_radians().cos().max(0.2).powi(2);
    let radius_cells = ((cam.width * cam.width + cam.height * cam.height) as f64).sqrt() / 2.0 / cam.px_per_cell * tilt_margin + 4.0;
    radius_cells.ceil() as i64
}

/// "Prints" rendered separations whose top-left cell is `origin` (cells of
/// `n` device px) and photographs them around global cell position `center`.
pub fn photograph(sep: &Separations, n: usize, origin: (i64, i64), center: (f64, f64), print: &PrintModel, cam: &CameraModel, rng: &mut Rng) -> Shot {
    let scale = cam.px_per_cell / n as f64; // camera px per device px
    let (w, h) = (sep.width, sep.height);

    let mut refl = render_print(sep, print.spread_px);
    // Anti-alias before resampling to camera resolution.
    if scale < 1.0 {
        for chn in refl.iter_mut() {
            gaussian_blur(chn, w, h, 0.5 / scale);
        }
    }

    // Device position (in device px, fractional) of the frame center.
    let dev_c = ((center.0 - origin.0 as f64 + 0.5) * n as f64, (center.1 - origin.1 as f64 + 0.5) * n as f64);
    let (sa, ca) = cam.angle.sin_cos();
    let (cw, chh) = (cam.width, cam.height);
    let pin = Pinhole::new(cam);
    let mut img = [vec![0.0f32; cw * chh], vec![0.0f32; cw * chh], vec![0.0f32; cw * chh]];
    for v in 0..chh {
        for u in 0..cw {
            let du = (u as f64 + 0.5 - cw as f64 / 2.0) / cw as f64;
            let dv = (v as f64 + 0.5 - chh as f64 / 2.0) / chh as f64;
            let persp = 1.0 + cam.tilt[0] * du + cam.tilt[1] * dv;
            let (x, y) = (du * cw as f64 / persp, dv * chh as f64 / persp);
            let (x, y) = pin.map(x, y);
            let dx = (ca * x - sa * y) / scale + dev_c.0;
            let dy = (sa * x + ca * y) / scale + dev_c.1;
            let (x0, y0) = (dx.floor(), dy.floor());
            if x0 < 0.0 || y0 < 0.0 || x0 as usize + 1 >= w || y0 as usize + 1 >= h {
                continue;
            }
            let (tx, ty) = ((dx - x0) as f32, (dy - y0) as f32);
            let (x0, y0) = (x0 as usize, y0 as usize);
            for c in 0..3 {
                let s = &refl[c];
                img[c][v * cw + u] = (s[y0 * w + x0] * (1.0 - tx) + s[y0 * w + x0 + 1] * tx) * (1.0 - ty)
                    + (s[(y0 + 1) * w + x0] * (1.0 - tx) + s[(y0 + 1) * w + x0 + 1] * tx) * ty;
            }
        }
    }
    for chn in img.iter_mut() {
        gaussian_blur(chn, cw, chh, cam.blur_px);
    }
    let mut rgb = vec![0u8; cw * chh * 3];
    let gdir = rng.f64() * std::f64::consts::TAU;
    for v in 0..chh {
        for u in 0..cw {
            let du = u as f64 / cw as f64 - 0.5;
            let dv = v as f64 / chh as f64 - 0.5;
            let light = 230.0 * (1.0 - cam.shading * (0.5 + du * gdir.cos() + dv * gdir.sin()).clamp(0.0, 1.0));
            for c in 0..3 {
                let val = img[c][v * cw + u] as f64 * light + 12.0 + cam.noise * rng.gauss();
                rgb[(v * cw + u) * 3 + c] = val.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Shot { rgb, width: cw, height: chh, x: center.0, y: center.1 }
}

/// Pinhole camera looking at the page from a tilted direction. Maps image
/// pixels (centered) to page coordinates in camera pixels as seen
/// fronto-parallel, so the frame center keeps its scale along the tilt axis.
struct Pinhole {
    on: bool,
    f: f64,
    e1: [f64; 3],
    e2: [f64; 3],
    n: [f64; 3],
}

impl Pinhole {
    fn new(cam: &CameraModel) -> Self {
        let f = cam.width as f64 / 2.0 / (cam.fov_deg.to_radians() / 2.0).tan();
        let th = cam.tilt_deg.to_radians();
        // Foreshortening direction on the page → in image coordinates (the
        // page is rotated by `angle` relative to the image); the rotation axis
        // is perpendicular to it.
        let phi = cam.tilt_dir_deg.to_radians() - cam.angle + std::f64::consts::FRAC_PI_2;
        let a = [phi.cos(), phi.sin(), 0.0];
        let rot = |v: [f64; 3]| {
            // Rodrigues: v cosθ + (a×v) sinθ + a (a·v)(1−cosθ)
            let (c, s) = (th.cos(), th.sin());
            let axv = [a[1] * v[2] - a[2] * v[1], a[2] * v[0] - a[0] * v[2], a[0] * v[1] - a[1] * v[0]];
            let ad = a[0] * v[0] + a[1] * v[1] + a[2] * v[2];
            [0, 1, 2].map(|k| v[k] * c + axv[k] * s + a[k] * ad * (1.0 - c))
        };
        Pinhole { on: cam.tilt_deg != 0.0, f, e1: rot([1.0, 0.0, 0.0]), e2: rot([0.0, 1.0, 0.0]), n: rot([0.0, 0.0, 1.0]) }
    }

    fn map(&self, u: f64, v: f64) -> (f64, f64) {
        if !self.on {
            return (u, v);
        }
        // Page plane through (0, 0, f) with normal n; ray (u, v, f).
        let d = [u, v, self.f];
        let dn = d[0] * self.n[0] + d[1] * self.n[1] + d[2] * self.n[2];
        let t = self.f * self.n[2] / dn;
        let p = [t * d[0], t * d[1], t * d[2] - self.f];
        let dot = |e: &[f64; 3]| p[0] * e[0] + p[1] * e[1] + p[2] * e[2];
        (dot(&self.e1), dot(&self.e2))
    }
}

/// A smooth, colorful synthetic "photo" covering highlights to shadows.
pub fn synthetic_tone(seed: u64) -> impl Fn(i64, i64) -> [f32; 4] {
    let mut rng = Rng::new(seed);
    let waves: Vec<[f64; 4]> = (0..12).map(|_| [rng.f64() * 0.15, rng.f64() * 0.15, rng.f64() * 6.3, rng.f64()]).collect();
    move |i, j| {
        let f = |c: usize| {
            let mut s = 0.0;
            for (t, wv) in waves.iter().enumerate().filter(|(t, _)| t % 4 == c) {
                let _ = t;
                s += wv[3] * (wv[0] * i as f64 + wv[1] * j as f64 + wv[2]).sin();
            }
            (0.5 + 0.45 * s.tanh() * 1.6).clamp(0.0, 1.0) as f32
        };
        let (r, g, b, l) = (f(0), f(1), f(2), f(3));
        crate::encode::rgb_to_cmyk(r * l + (1.0 - l) * 0.5, g * l + (1.0 - l) * 0.5, b * l + (1.0 - l) * 0.5, 0.7)
    }
}
