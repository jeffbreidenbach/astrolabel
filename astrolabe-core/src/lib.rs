#![forbid(unsafe_code)]
// DecodeError::LowConfidence carries the rejected fix for diagnostics; at
// one error per camera frame its size does not matter.
#![allow(clippy::result_large_err)]

pub mod codes;
pub mod decode;
pub mod encode;
pub mod fft;
pub mod region;
pub mod sim;
