//! Charts for screens, which show any tone: the picture itself, softly
//! darkened along the hatch lines.

use crate::chart::{hatch_at, tilted_map, CELL, PERIOD};
use crate::codes::CodeSet;
use crate::picture::par_rows;
use std::collections::HashMap;
use std::ops::Range;

/// How much hatch lines darken the picture.
const STRENGTH: f64 = 0.5;
/// A hatch line, as a share of its period.
const HATCH_WIDTH: f32 = 0.5;
/// How far pure black is lifted, so the deepest shadows still carry hatch
/// lines.
const BLACK: f64 = 0.06;
/// Samples per px, across and down: the lines are anti-aliased.
const SS: usize = 4;

/// Draws the given `rows` of a `width × height` px chart over `rgb`, those
/// rows of a picture of the chart's size.
///
/// A screen shows any tone exactly, so nothing is screened and the hatch
/// lines need no fixed px widths. Darkening is proportional to the px's
/// value, keeping the picture's color.
pub(crate) fn draw(rgb: &[u8], (width, height): (usize, usize), rows: Range<usize>, origin: (i64, i64), turn: f64, cell_px: f64, codes: &CodeSet) -> Vec<u8> {
    // Chart px per screen px.
    let scale = CELL as f64 / cell_px;
    let map = tilted_map((width as f64 * scale).round() as usize, (height as f64 * scale).round() as usize, turn);
    let (gx0, gy0) = ((origin.0 * CELL as i64) as f64, (origin.1 * CELL as i64) as f64);
    let mut out = vec![0u8; rgb.len()];
    par_rows(&mut out, width * 3, |dy, row| {
        let y = rows.start + dy;
        let mut bits = HashMap::new();
        // The last cell and its bit: most samples are in the same one.
        let mut last = ((i64::MIN, i64::MIN), 0);
        for x in 0..width {
            let mut on = 0;
            for sy in 0..SS {
                for sx in 0..SS {
                    let (px, py) = ((x as f64 + (sx as f64 + 0.5) / SS as f64) * scale, (y as f64 + (sy as f64 + 0.5) / SS as f64) * scale);
                    let (mx, my) = map(px, py);
                    let (cx, cy) = (gx0 + mx, gy0 + my);
                    let c = ((cx / CELL as f64).floor() as i64, (cy / CELL as f64).floor() as i64);
                    if c != last.0 {
                        last = (c, *bits.entry(c).or_insert_with(|| codes.cell_bit(c.0, c.1)));
                    }
                    on += hatch_at(cx, cy, last.1, HATCH_WIDTH * PERIOD as f32) as usize;
                }
            }
            let dark = STRENGTH * on as f64 / (SS * SS) as f64;
            for k in 3 * x..3 * x + 3 {
                let c = rgb[3 * dy * width + k] as f64 / 255.0;
                row[k] = ((BLACK + (1.0 - BLACK) * c) * (1.0 - dark) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    out
}
