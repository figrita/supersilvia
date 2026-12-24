// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a file is before anything plays it: a small picture of it for a card, and how long, how
//! large and how fast it is.
//!
//! A clip's picture is one frame of it, a picture's is itself made small, and a sound's is the
//! shape of its loudness, white on nothing so it is drawn in whatever color the theme says. A
//! color look's is what it does to every hue, from white down to black.
//! Each is written into the project's `cache/` the first time and read back after that.

use super::png::Image;
use super::{clip, cube, file, png, stills};
use crate::nodes::Accepts;
use crate::nodes::hsla::hsl2rgb;
use crate::timeline::Shape;
use std::collections::HashMap;
use std::path::Path;

/// What a file is, by its extension, which is all its name tells without opening it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Picture,
    Clip,
    Sound,
    Model,
    /// A table of what each color turns into.
    Look,
    Other,
}

impl Kind {
    pub fn of(name: &str) -> Self {
        [
            Self::Picture,
            Self::Clip,
            Self::Sound,
            Self::Model,
            Self::Look,
        ]
        .into_iter()
        .find(|kind| kind.accepts().matches(name))
        .unwrap_or(Self::Other)
    }

    /// The files of this kind, as a dialog filters to them.
    pub fn accepts(self) -> Accepts {
        match self {
            Self::Picture => Accepts::IMAGE,
            Self::Clip => Accepts::VIDEO,
            Self::Sound => Accepts::AUDIO,
            Self::Model => Accepts::MODEL,
            Self::Look => Accepts::LOOK,
            Self::Other => Accepts::ANY,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Picture => "Image",
            Self::Clip => "Video",
            Self::Sound => "Audio",
            Self::Model => "3D model",
            Self::Look => "Color look",
            Self::Other => "File",
        }
    }
}

/// What is known of each file that has been measured, by its reference: its shape, or why it
/// cannot be read.
pub type Shapes = HashMap<String, Result<Shape, String>>;

/// The pictures phones and browsers make that nothing here reads, by their endings.
const UNREAD: [(&str, &str); 4] = [
    ("heic", "HEIC"),
    ("heif", "HEIC"),
    ("hif", "HEIC"),
    ("avif", "AVIF"),
];

/// What to say of `files` that are pictures nothing here reads, and what to do about them. `None`
/// where none is.
pub fn unread(files: &[String]) -> Option<String> {
    let unread = files.iter().filter_map(|file| {
        let (_, ending) = file.rsplit_once('.')?;
        let known = UNREAD.iter().find(|(e, _)| ending.eq_ignore_ascii_case(e));
        known.map(|(_, kind)| (file, *kind))
    });
    let unread: Vec<_> = unread.collect();
    match unread[..] {
        [] => None,
        [(file, kind)] => Some(format!(
            "{file} was not added: {kind} pictures can't be read here. Export it as a JPEG."
        )),
        [(_, kind), ..] => {
            let both = unread.iter().any(|(_, other)| *other != kind);
            let kind = if both { "HEIC and AVIF" } else { kind };
            Some(format!(
                "{} files were not added: {kind} pictures can't be read here. Export them as JPEGs.",
                unread.len()
            ))
        }
    }
}

/// The shape a sound's picture and a look's are drawn in.
const CARD: (u32, u32) = (clip::POSTER_WIDTH, 180);
/// A sound's is a bar every [`STEP`] pixels, [`BAR`] wide.
const STEP: u32 = 4;
const BAR: u32 = 2;

/// How long, how large and how fast the file at `path` is, which is a `kind`, or why it cannot be
/// read. `None` for a kind that neither plays nor shows. Blocks for as long as opening it takes,
/// and for a GIF as decoding it does: **call this on a worker.**
pub fn shape(path: &Path, kind: Kind) -> Option<Result<Shape, String>> {
    measured(path, kind).map(|measured| measured.map(|(shape, _)| shape))
}

/// [`shape`], and with it why a clip's picture is not seen, where it has one that no decoder here
/// reads: it is a sound here then.
pub fn measured(path: &Path, kind: Kind) -> Option<Result<(Shape, Option<String>), String>> {
    match kind {
        Kind::Clip => Some(file::shape(path)),
        // The picture in a sound's file is its cover.
        Kind::Sound => Some(file::shape(path).map(|(shape, _)| {
            let heard = Shape {
                size: None,
                fps: None,
                ..shape
            };
            (heard, None)
        })),
        Kind::Picture => Some(stills::measure(path).map(|(size, seconds)| {
            let shape = Shape {
                seconds,
                size: Some(size),
                ..Shape::default()
            };
            (shape, None)
        })),
        Kind::Model | Kind::Look | Kind::Other => None,
    }
}

/// A small picture of the file at `path`, which is a `kind`, where there is one of it, kept in
/// `cache`. Blocks for as long as decoding takes: **call this on a worker.**
pub fn poster(cache: &Path, path: &Path, kind: Kind) -> Option<Image> {
    let kept = clip::poster_path(cache, path)?;
    if kept.is_file() {
        return png::read(&kept).ok();
    }
    let made = match kind {
        Kind::Picture => picture(path, &kept),
        Kind::Clip => clip::write_poster(path, &kept).and_then(|()| png::read(&kept)),
        Kind::Sound => crate::audio::track::peaks(path)
            .map(|peaks| bars(&peaks))
            .and_then(|image| png::write(&kept, &image).map(|()| image)),
        Kind::Look => cube::Table::open(path)
            .map(|look| hues(&look))
            .and_then(|image| png::write(&kept, &image).map(|()| image)),
        Kind::Model | Kind::Other => return None,
    };
    made.inspect_err(|e| log::debug!("no picture of {}: {e}", path.display()))
        .ok()
}

/// A picture no wider than a poster, kept where making it small was work.
fn picture(path: &Path, kept: &Path) -> Result<Image, String> {
    let full = stills::first(path)?;
    let small = full.width() > clip::POSTER_WIDTH || full.height() > clip::POSTER_WIDTH;
    let shown = if small {
        full.thumbnail(clip::POSTER_WIDTH, clip::POSTER_WIDTH)
    } else {
        full
    }
    .into_rgba8();
    let shown = Image {
        width: shown.width(),
        height: shown.height(),
        rgba: shown.into_raw(),
    };
    if small {
        png::write(kept, &shown)?;
    }
    Ok(shown)
}

/// What a look does to colors: every hue across, from white down through it to black.
fn hues(look: &cube::Table) -> Image {
    let (width, height) = CARD;
    let mut image = Image::new(width, height);
    for (i, texel) in (0u32..).zip(image.rgba.as_chunks_mut::<4>().0) {
        let part = |at: u32, of: u32| (at as f32 + 0.5) / of as f32;
        let (hue, dark) = (part(i % width, width), part(i / width, height));
        let [r, g, b] = look.look(hsl2rgb(hue, 1.0, 1.0 - dark));
        *texel = [r, g, b, 1.0].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    }
    image
}

/// The shape of a sound: its peaks as bars about the middle, the loudest the full height.
fn bars(peaks: &[f32]) -> Image {
    let (width, height) = CARD;
    let mut image = Image::new(width, height);
    let count = width / STEP;
    let top = peaks.iter().copied().fold(0.01, f32::max);
    for bar in 0..count {
        let at = |bar: u32| bar as usize * peaks.len() / count as usize;
        let loudest = peaks[at(bar)..at(bar + 1).max(at(bar) + 1).min(peaks.len())]
            .iter()
            .copied()
            .fold(0.0, f32::max);
        let half = ((loudest / top * height as f32 * 0.45) as u32).max(1);
        for y in height / 2 - half..height / 2 + half {
            for x in bar * STEP..bar * STEP + BAR {
                let i = ((y * width + x) * 4) as usize;
                image.rgba[i..i + 4].fill(255);
            }
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is said of pictures nothing here reads: of one by its name, of more by how many.
    #[test]
    fn what_cannot_be_read_says_what_to_do() {
        let said =
            |files: &[&str]| unread(&files.iter().map(|f| (*f).to_owned()).collect::<Vec<_>>());
        assert_eq!(said(&["a.jpg", "b.mp4", "heic"]), None);
        assert_eq!(
            said(&["a.jpg", "New picture.avif"]).unwrap(),
            "New picture.avif was not added: AVIF pictures can't be read here. Export it as a JPEG."
        );
        assert_eq!(
            said(&["1.heic", "2.HEIF", "3.png"]).unwrap(),
            "2 files were not added: HEIC pictures can't be read here. Export them as JPEGs."
        );
        assert_eq!(
            said(&["1.heic", "2.avif"]).unwrap(),
            "2 files were not added: HEIC and AVIF pictures can't be read here. Export them as JPEGs."
        );
    }

    #[test]
    fn a_sounds_picture_is_tall_where_it_is_loud() {
        let mut peaks = vec![0.1; 500];
        peaks.extend(vec![0.8; 500]);
        let image = bars(&peaks);
        let lit = |x: u32| {
            (0..image.height)
                .filter(|y| image.rgba[((y * image.width + x) * 4 + 3) as usize] > 0)
                .count()
        };
        assert!(lit(0) * 4 < lit(image.width - STEP), "quiet, then loud");
        assert_eq!(lit(BAR), 0, "a gap between two bars");
        // A sound too short for a bar each, and none at all, are still a line.
        assert!(bars(&[0.5]).rgba.iter().any(|b| *b > 0));
        assert!(bars(&[]).rgba.iter().any(|b| *b > 0));
    }

    /// A look's card is made once and kept, and what is no look has none.
    #[test]
    fn a_looks_picture_is_kept() {
        let dir = std::env::temp_dir().join(format!("ssv-look-card-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (good, bad) = (dir.join("good.cube"), dir.join("bad.cube"));
        std::fs::write(&good, "LUT_1D_SIZE 2\n0 0 0\n1 0 0\n").unwrap();
        std::fs::write(&bad, "LUT_1D_SIZE 2\n0 0 0\n").unwrap();
        let cache = dir.join("cache");
        let card = |path| poster(&cache, path, Kind::of("a.cube"));
        let made = card(&good).expect("a picture");
        assert_eq!((made.width, made.height), CARD);
        assert!(made.rgba.as_chunks::<4>().0.iter().all(|p| p[1] == 0));
        let kept = clip::poster_path(&cache, &good).unwrap();
        assert!(kept.is_file() && card(&good) == Some(made));
        assert!(card(&bad).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The Main Input shows every clip and every picture there is, and nothing else.
    #[test]
    fn the_main_inputs_files_are_the_clips_and_the_pictures() {
        let either: Vec<_> = [Kind::Clip, Kind::Picture]
            .iter()
            .flat_map(|kind| kind.accepts().extensions)
            .collect();
        let shown: Vec<_> = Accepts::CLIP_OR_IMAGE.extensions.iter().collect();
        assert_eq!(shown, either);
    }
}
