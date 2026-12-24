// SPDX-License-Identifier: AGPL-3.0-or-later

//! A photo stands the way it was taken, wherever it is shown: a camera writes it as it lay on the
//! sensor and says in its EXIF how it is to be turned.

use image::codecs::{jpeg::JpegEncoder, png::PngEncoder, webp::WebPEncoder};
use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use supersilvia::video::look::{self, Kind};
use supersilvia::video::preview::Preview;
use supersilvia::video::stills::Stills;

/// The pictures here are three squares across and two down, each of a color of its own.
const COLORS: [Rgb<u8>; 6] = [
    Rgb([255, 0, 0]),
    Rgb([0, 255, 0]),
    Rgb([0, 0, 255]),
    Rgb([255, 255, 0]),
    Rgb([0, 255, 255]),
    Rgb([255, 255, 255]),
];

/// The squares as they were seen, by the letters of [`COLORS`].
const TAKEN: &[&str] = &["ABC", "DEF"];

/// How they lie in the file for each orientation of EXIF, 1 to 8. The standard says where the
/// file's first row and first column were: at 6 the first row was the right side and the first
/// column the top, so the row is C, F, from the top down.
const LYING: [&[&str]; 8] = [
    &["ABC", "DEF"],
    &["CBA", "FED"],
    &["FED", "CBA"],
    &["DEF", "ABC"],
    &["AD", "BE", "CF"],
    &["CF", "BE", "AD"],
    &["FC", "EB", "DA"],
    &["DA", "EB", "FC"],
];

/// How large a square is: whole blocks of a JPEG.
const SIDE: u32 = 32;

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("supersilvia-photos-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// EXIF that says this and nothing else: a TIFF header, one entry, 0x0112, one SHORT.
fn exif(orientation: u8) -> Vec<u8> {
    let mut exif = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    exif.extend([orientation, 0, 0, 0, 0, 0, 0]);
    exif
}

/// Encode the picture with this EXIF beside it.
fn put(mut encoder: impl ImageEncoder, exif: Vec<u8>, picture: &RgbImage) {
    encoder.set_exif_metadata(exif).unwrap();
    let (width, height) = picture.dimensions();
    encoder
        .write_image(picture, width, height, ExtendedColorType::Rgb8)
        .unwrap();
}

fn write(path: &Path, squares: &[&str], orientation: u8) {
    let (width, height) = (squares[0].len() as u32 * SIDE, squares.len() as u32 * SIDE);
    let picture = RgbImage::from_fn(width, height, |x, y| {
        let letter = squares[(y / SIDE) as usize].as_bytes()[(x / SIDE) as usize];
        COLORS[usize::from(letter - b'A')]
    });
    let (file, exif) = (std::fs::File::create(path).unwrap(), exif(orientation));
    match path.extension().unwrap().to_str().unwrap() {
        "png" => put(PngEncoder::new(file), exif, &picture),
        "webp" => put(WebPEncoder::new_lossless(file), exif, &picture),
        _ => put(JpegEncoder::new_with_quality(file, 95), exif, &picture),
    }
}

/// The squares of a picture, by its colors.
fn squares((width, height): (u32, u32), rgba: &[u8]) -> Vec<String> {
    let side = width.max(height) / 3;
    let letter = |x: u32, y: u32| {
        let at = (((y * side + side / 2) * width + x * side + side / 2) * 4) as usize;
        let near = |c: &Rgb<u8>| {
            c.0.iter()
                .zip(&rgba[at..])
                .all(|(a, b)| a.abs_diff(*b) < 40)
        };
        COLORS
            .iter()
            .position(near)
            .map_or('?', |i| (b'A' + i as u8) as char)
    };
    (0..height / side)
        .map(|y| (0..width / side).map(|x| letter(x, y)).collect())
        .collect()
}

fn within<T>(what: &str, mut ask: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(answer) = ask() {
            return answer;
        }
        assert!(Instant::now() < deadline, "{what} in time");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The picture a node, the Main Input and a timeline show, the card, the preview, and the size it is
/// placed by before any of it is decoded.
fn stands(dir: &Path, path: &Path) {
    let name = path.display();
    let size = (3 * SIDE, 2 * SIDE);
    let shape = look::shape(path, Kind::Picture).unwrap().unwrap();
    assert_eq!(shape.size, Some(size), "{name}: its size");

    let mut stills = Stills::open(path.to_path_buf());
    let frame = within("a picture", || {
        stills.poll();
        assert_eq!(stills.error(), None, "{name}");
        stills.frame(0).cloned()
    });
    assert_eq!((frame.width, frame.height), size, "{name}: the picture");
    assert_eq!(
        squares(size, frame.bytes().unwrap()),
        TAKEN,
        "{name}: the picture"
    );

    let card = look::poster(&dir.join("cache"), path, Kind::Picture).expect("a card");
    let of = (card.width, card.height);
    assert_eq!(squares(of, &card.rgba), TAKEN, "{name}: its card");

    let preview = Preview::open(path.to_path_buf(), || {});
    let shown = within("a preview", || {
        Some(preview.shown()).filter(|s| s.pictures > 0)
    });
    assert_eq!(shown.size, Some(size), "{name}: the preview");
    let picture = shown.picture.unwrap();
    let of = (picture.width, picture.height);
    assert_eq!(squares(of, &picture.rgba), TAKEN, "{name}: the preview");
    preview.close();
}

#[test]
fn a_photo_stands_whichever_way_the_camera_was_held() {
    let dir = scratch("eight");
    for (orientation, lying) in (1..).zip(LYING) {
        let path = dir.join(format!("photo {orientation}.jpg"));
        write(&path, lying, orientation);
        stands(&dir, &path);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn every_format_that_says_how_it_was_held_is_turned() {
    let dir = scratch("formats");
    for ending in ["png", "webp"] {
        let path = dir.join(format!("photo.{ending}"));
        write(&path, LYING[5], 6);
        stands(&dir, &path);
    }
    // What says something else than the eight stands as it lies.
    let path = dir.join("odd.jpg");
    write(&path, TAKEN, 9);
    stands(&dir, &path);
    std::fs::remove_dir_all(&dir).unwrap();
}
