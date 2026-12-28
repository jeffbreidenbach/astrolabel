//! Self-locating halftone charts: printed pictures whose every small patch
//! says where on the picture it is, and which can carry a link, text or data.
//!
//! [`Chart`] encodes one. [`Image`] decodes a photo of one: where it looks,
//! what the chart carries, and every cell it shows.
//!
//! ```
//! use astrolabel_core::{Chart, Image, Payload};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let chart = Chart::new(1024, 1024).origin(100, 200).url("https://example.com");
//! let [_c, _m, _y, k] = chart.coverage(|_x, _y| [0.0, 0.0, 0.0, 0.25])?;
//!
//! // Black where the printer puts toner: as good as a photo.
//! let photo: Vec<u8> = k.iter().map(|&toner| 255 * (1 - toner)).collect();
//! let photo = Image::gray(1024, 1024, &photo);
//! let fix = photo.decode()?;
//! println!("cell ({:.2}, {:.2}), {:.1} px per cell", fix.x, fix.y, fix.cell_px);
//! assert_eq!(photo.payload(&fix), Some(Payload::Url("https://example.com".into())));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
// DecodeError::LowConfidence carries the rejected fix for diagnostics; at
// one error per camera frame its size does not matter.
#![allow(clippy::result_large_err)]

mod api;
mod screen;
mod tones;
pub use api::{Chart, EncodeError, Image, PayloadReader, CHART_CELLS, DEFAULT_TURN};
pub use chart::SYMBOLOGY_VERSION;
pub use decode::{DecodeError, Fix};
pub use payload::Payload;
pub use region::{lattice_residuals, Cell};
pub use tones::ToneCurves;

// The workings, public only for this project's own command, apps and
// benchmarks: they may change in any release.
#[doc(hidden)]
pub mod chart;
#[doc(hidden)]
pub mod codes;
#[doc(hidden)]
pub mod decode;
#[doc(hidden)]
pub mod encode;
#[doc(hidden)]
pub mod fft;
#[doc(hidden)]
pub mod payload;
#[doc(hidden)]
pub mod picture;
#[doc(hidden)]
pub mod region;
#[doc(hidden)]
pub mod sim;
