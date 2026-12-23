//! Decodes real camera photos, which the simulated frames of the unit tests
//! only approximate. The charts in them were printed with the sequences and
//! mask of symbology 0.4, kept in `data/codes-0.4.txt` for these tests.

use astrolabel_core::chart::decode_chart;
use astrolabel_core::codes::CodeSet;
use astrolabel_core::decode::{DecodeParams, Image};

/// An 8-bit binary PGM (P5) as darkness, as the app reads a camera's luma.
fn pgm(bytes: &[u8]) -> Image {
    let mut fields = Vec::new();
    let mut at = 2;
    while fields.len() < 3 {
        while bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(std::str::from_utf8(&bytes[start..at]).unwrap().parse::<usize>().unwrap());
    }
    assert_eq!((&bytes[..2], fields[2]), (&b"P5"[..], 255), "an 8-bit binary PGM");
    let (w, h) = (fields[0], fields[1]);
    Image::darkness_from_luma8(w, h, w, &bytes[at + 1..])
}

/// A whole Pixel 8a photo of a printed chart, held nearly flat, scaled down
/// 12× to 385 × 289 px and turned to gray ((R + G + B) / 3). Its phase map's
/// horizon falls inside a block strip, where the decoder once summed no
/// pixels and failed with NoLattice. Neighboring photos of the same session
/// decode to x 48 to 267, y 734 to 943.
#[test]
fn decodes_phone_photo() {
    let img = pgm(include_bytes!("data/phone-photo.pgm"));
    let codes = CodeSet::from_text(include_str!("data/codes-0.4.txt")).unwrap();
    let f = decode_chart(&img, &codes, &DecodeParams::default()).expect("decodes");
    assert!((f.x - 169.0).abs() < 0.5 && (f.y - 921.7).abs() < 0.5, "at ({:.2}, {:.2}), want (169.0, 921.7)", f.x, f.y);
    assert!(f.confidence > 8.0, "confidence {:.2}", f.confidence);
}
