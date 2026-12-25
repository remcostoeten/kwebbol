use std::io::Cursor;

use image::{DynamicImage, ImageFormat, RgbImage};
use kwebbol::images::{decode, profile_picture};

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

#[test]
fn very_large_photos_are_refused_before_they_are_decoded() {
    let mut data = photo(8, 8);
    let frame = data
        .windows(2)
        .position(|pair| pair == [0xFF, 0xC0])
        .expect("photo has a frame header");
    let side = 12_000_u16.to_be_bytes();
    data[frame + 5..frame + 7].copy_from_slice(&side);
    data[frame + 7..frame + 9].copy_from_slice(&side);
    assert!(decode(&data, 800).is_none());
}

#[test]
fn a_profile_picture_is_a_square_jpeg_of_at_most_640_pixels() {
    for (width, height, side) in [(1600, 1200, 640), (300, 500, 300)] {
        let jpeg = profile_picture(&photo(width, height)).expect("photo is cut");
        assert_eq!(image::guess_format(&jpeg).ok(), Some(ImageFormat::Jpeg));
        let cut = decode(&jpeg, 2000).expect("picture is decoded");
        assert_eq!((cut.width(), cut.height()), (side, side));
    }
    assert!(profile_picture(b"not a photo").is_none());
}
