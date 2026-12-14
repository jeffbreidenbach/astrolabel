//! Self-locating halftone charts: the position code, the chart encoder and
//! decoder (`chart`), the region check and a print/camera simulator.
//!
//! ```no_run
//! use astrolabel_core::{codes::CodeSet, decode::{DecodeParams, Image}, chart::decode_chart};
//!
//! # let (width, height, rgb_bytes) = (0usize, 0usize, Vec::<u8>::new());
//! let codes = CodeSet::chart();
//! let img = Image::darkness_from_rgb8(width, height, &rgb_bytes);
//! match decode_chart(&img, &codes, &DecodeParams::default()) {
//!     Ok(fix) => println!("chart cell ({:.2}, {:.2}), {:.1} px per cell", fix.x, fix.y, fix.cell_px),
//!     Err(e) => println!("no fix: {e:?}"),
//! }
//! ```
//!
//! Every cell in an image, with the image position of its center:
//!
//! ```no_run
//! # fn main() -> Result<(), astrolabel_core::decode::DecodeError> {
//! use astrolabel_core::{codes::CodeSet, region::{locate_cells, Pixels}};
//!
//! # let (width, height, rgb_bytes) = (0usize, 0usize, Vec::<u8>::new());
//! let (fix, cells) = locate_cells(width, height, Pixels::Rgb(&rgb_bytes), &CodeSet::chart())?;
//! for c in &cells {
//!     println!("cell ({}, {}) at pixel ({:.1}, {:.1})", c.i, c.j, c.x, c.y);
//! }
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
// DecodeError::LowConfidence carries the rejected fix for diagnostics; at
// one error per camera frame its size does not matter.
#![allow(clippy::result_large_err)]

pub mod chart;
pub mod codes;
pub mod decode;
pub mod encode;
pub mod fft;
pub mod payload;
pub mod region;
pub mod sim;
pub mod whole;
