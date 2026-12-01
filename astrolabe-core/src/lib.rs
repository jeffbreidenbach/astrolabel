//! Self-locating halftone charts: the position code, the chart encoder and
//! decoder (`lines`), the region check and a print/camera simulator.
//!
//! ```no_run
//! use astrolabe_core::{codes::CodeSet, decode::{DecodeParams, Image}, lines::decode_lines};
//!
//! # let (width, height, rgb_bytes) = (0usize, 0usize, Vec::<u8>::new());
//! let codes = CodeSet::lines();
//! let img = Image::darkness_from_rgb8(width, height, &rgb_bytes);
//! match decode_lines(&img, &codes, &DecodeParams::default()) {
//!     Ok(fix) => println!("chart cell ({:.2}, {:.2}), {:.1} px per cell", fix.x, fix.y, fix.cell_px),
//!     Err(e) => println!("no fix: {e:?}"),
//! }
//! ```

#![forbid(unsafe_code)]
// DecodeError::LowConfidence carries the rejected fix for diagnostics; at
// one error per camera frame its size does not matter.
#![allow(clippy::result_large_err)]

pub mod codes;
pub mod decode;
pub mod encode;
pub mod fft;
pub mod lines;
pub mod region;
pub mod sim;
