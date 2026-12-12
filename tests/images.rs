use std::io::Cursor;

use image::{DynamicImage, ImageFormat, RgbImage};
use kwebbol::images::decode;

fn photo(width: u32, height: u32) -> Vec<u8> {
    let mut data = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::new(width, height))
        .write_to(&mut data, ImageFormat::Jpeg)
        .expect("photo is encoded");
    data.into_inner()
}

#[test]
fn large_photos_are_scaled_down_in_proportion() {
    let shown = decode(&photo(1600, 1200), 800).expect("photo is decoded");
    assert_eq!((shown.width(), shown.height()), (800, 600));
}

#[test]
fn small_photos_keep_their_size() {
    let shown = decode(&photo(64, 48), 800).expect("photo is decoded");
    assert_eq!((shown.width(), shown.height()), (64, 48));
}

#[test]
fn damaged_files_are_refused() {
    assert!(decode(b"not a photo", 800).is_none());
}
