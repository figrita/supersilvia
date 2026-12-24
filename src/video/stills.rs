// SPDX-License-Identifier: AGPL-3.0-or-later

//! A picture file, still or an animated GIF, decoded into frames.
//!
//! **The decode is off the frame thread**: a worker reads the file and sends the frames back
//! through a channel, and [`Stills::poll`] never waits. A still is one frame; a GIF is as many as
//! it holds, each with the delay it was authored with. Which one shows is a function of the time
//! asked for, so the same time is the same frame however it was reached, and there is no playhead
//! here: the Image/GIF node reads it at its Time, and the Main Input at its position.
//!
//! **A GIF that would take more than [`WHOLE`] is not held.** It is gone through once, for how many
//! frames it has and how long each is on, and whoever shows it reads the frames as they come to be
//! wanted, through a [`Roll`](super::roll::Roll).
//!
//! **A frame is premultiplied once, as it is decoded.** A PNG's and a GIF's pixels are
//! straight and every picture in the graph is premultiplied
//! ([decisions.md](../../../docs/decisions.md#colors-in-the-graph-are-premultiplied)), so the
//! worker converts each frame before it is sent, and the frame the tick publishes is uploaded
//! as it is.
//!
//! **A picture is measured before it is read.** A file says how large it is in its first
//! bytes, and what it says is not evidence: a GIF of 43 bytes can claim 65535 pixels a side.
//! So the size is read alone, held to what a texture can be and what is worth holding, and
//! only then is anything allocated for it.
//!
//! **A picture stands the way it was taken.** A camera held on its side writes the picture as it lay
//! on the sensor and beside it, in EXIF, how it is to be turned: any of eight ways, four of them
//! mirrored. [`upright`] turns it as it is decoded and [`head`] says the turned size, so nobody else
//! knows of it.
//!
//! **The GIF is why there is an image crate here at all.** PNG in and out is GStreamer's, in
//! `video/png.rs`, and `decodebin` decodes a PNG, a JPEG and a WebP too — but no machine this
//! has run on has a gif loader for it, so `decodebin` refuses `image/gif` outright. See
//! `docs/decisions.md`.

use crate::nodes::phasor;
use crate::nodes::{Frame, Pixels, alpha};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;

/// The bytes a GIF's frames may take together and be held, all of them. It is also the most one
/// frame may take.
const WHOLE: usize = 256 * 1024 * 1024;

/// The most frames a GIF may have, and the bytes they may come to: 43 minutes of them at 25 a
/// second, or five and a half at 1080p. A GIF says nowhere how long it is, and a small file can go
/// on for days.
const MAX_FRAMES: usize = 1 << 16;
const MAX_BYTES: u64 = 64 << 30;

/// The bytes a still may take, decoded.
const STILL_BYTES: usize = 512 * 1024 * 1024;

/// The shortest delay a frame is held for. A GIF may say zero, which every player clamps,
/// and without a floor a large `speed` would spin the playhead for as long as the frame
/// budget let it.
const MIN_DELAY: f32 = 0.01;

/// What has been read of a file.
#[derive(Default)]
struct Read {
    /// How long each frame is on.
    delays: Vec<f32>,
    /// Every frame, or none of a GIF that takes more than [`WHOLE`].
    frames: Vec<Arc<Frame>>,
}

/// How far the file has got from being named to being playable.
enum Load {
    /// It would not decode; `error` says why.
    Failed,
    /// A worker is reading. [`Stills::poll`] never waits.
    Decoding {
        rx: mpsc::Receiver<Result<Read, String>>,
        /// Frames decoded so far, written by the worker.
        done: Arc<AtomicU32>,
    },
    Ready(Read),
}

/// A picture file, from being named to being shown.
pub struct Stills {
    source: PathBuf,
    load: Load,
    error: Option<String>,
}

impl Stills {
    /// Start reading a file on a worker.
    pub fn open(source: PathBuf) -> Self {
        Self::holding(source, WHOLE)
    }

    /// And hold a GIF of no more than `whole` bytes.
    pub(super) fn holding(source: PathBuf, whole: usize) -> Self {
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&done);
        let file = source.clone();
        std::thread::spawn(move || {
            // Whoever asked may be gone by now, and a send to nobody is not an error.
            let _ = tx.send(decode(&file, whole, &counter));
        });
        Self {
            source,
            load: Load::Decoding { rx, done },
            error: None,
        }
    }

    /// Take a finished decode, if one finished. Never waits.
    pub fn poll(&mut self) {
        let Load::Decoding { rx, .. } = &self.load else {
            return;
        };
        let failed = match rx.try_recv() {
            Ok(Ok(read)) => {
                self.load = Load::Ready(read);
                return;
            }
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(Err(e)) => e,
            // The worker died without answering, which is a failure like any other.
            Err(mpsc::TryRecvError::Disconnected) => "no answer from the decoder".to_string(),
        };
        self.error = Some(failed);
        self.load = Load::Failed;
    }

    fn read(&self) -> Option<&Read> {
        match &self.load {
            Load::Ready(read) => Some(read),
            _ => None,
        }
    }

    fn delays(&self) -> &[f32] {
        self.read().map_or(&[], |read| &read.delays)
    }

    /// How many frames it has: none until it has decoded.
    pub fn count(&self) -> usize {
        self.delays().len()
    }

    /// Frame `index`, where it is held. A [`Roll`](super::roll::Roll) has those of a long GIF too.
    pub fn frame(&self, index: usize) -> Option<&Arc<Frame>> {
        self.read()?.frames.get(index)
    }

    /// The file, where it is a GIF too long to be held.
    pub(super) fn long(&self) -> Option<&Path> {
        let read = self.read()?;
        read.frames.is_empty().then_some(&self.source)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Still being read.
    pub fn decoding(&self) -> bool {
        matches!(self.load, Load::Decoding { .. })
    }

    /// How far the read has got, while there is one: a GIF says nowhere in its header how many
    /// frames it holds, so the only honest figure is how many have arrived.
    pub fn status(&self) -> Option<String> {
        match &self.load {
            Load::Decoding { done, .. } => {
                Some(format!("decoding, {} frames", done.load(Ordering::Relaxed)))
            }
            _ => None,
        }
    }

    /// The animation's length in its own seconds: every delay, each held for at least
    /// [`MIN_DELAY`]. `None` until it has decoded, and for a still, which has nowhere to go.
    pub fn length(&self) -> Option<f64> {
        let delays = self.delays();
        (delays.len() > 1).then(|| {
            delays
                .iter()
                .map(|delay| f64::from(delay.max(MIN_DELAY)))
                .sum()
        })
    }

    /// The frame showing `t` seconds into the animation, wrapped at its end: the one whose
    /// delay `t` falls inside.
    pub fn index_at(&self, t: f64) -> usize {
        let Some(length) = self.length() else {
            return 0;
        };
        let mut t = phasor::fraction(t, length);
        for (i, delay) in self.delays().iter().enumerate() {
            let delay = f64::from(delay.max(MIN_DELAY));
            if t < delay {
                return i;
            }
            t -= delay;
        }
        // Only a rounding at the very end lands past the last delay.
        self.count() - 1
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Whether a picture that says it is this size can be a texture here and is worth `bytes`, or
/// what to say.
fn fits(path: &Path, (width, height): (u32, u32), bytes: usize) -> Result<(), String> {
    let name = file_name(path);
    let side = crate::nodes::output::MAX_SIDE;
    if width.max(height) > side {
        return Err(format!(
            "{name} is {width}x{height}: the largest picture is {side} on a side"
        ));
    }
    if u64::from(width) * u64::from(height) * 4 > bytes as u64 {
        return Err(format!("{name} is {width}x{height}: too large to load"));
    }
    Ok(())
}

/// Read a file into frames, and hold them where they are no more than `whole` bytes. Runs on a
/// worker; `done` is how far it has got.
fn decode(path: &Path, whole: usize, done: &AtomicU32) -> Result<Read, String> {
    let (mut out, mut bytes) = (Read::default(), 0);
    each(path, |picture, delay| {
        out.delays.push(delay);
        done.store(out.delays.len() as u32, Ordering::Relaxed);
        bytes += picture.len();
        if out.delays.len() == 1 || bytes <= whole {
            out.frames.push(Arc::new(rgba(picture)));
        } else {
            out.frames = Vec::new();
        }
        ControlFlow::Continue(())
    })?;
    Ok(out)
}

/// A picture file's size, and how long it plays where it is one that moves. Blocks for as long as
/// decoding a GIF takes, and holds one frame of it at a time.
pub(super) fn measure(path: &Path) -> Result<((u32, u32), Option<f64>), String> {
    let (size, animated) = head(path)?;
    if !animated {
        return Ok((size, None));
    }
    let (mut frames, mut seconds) = (0, 0.0);
    each(path, |_, delay| {
        frames += 1;
        seconds += f64::from(delay.max(MIN_DELAY));
        ControlFlow::Continue(())
    })?;
    Ok((size, (frames > 1).then_some(seconds)))
}

/// What a file shows at each of `times`, in seconds and in order, made `width` by `height` and
/// straight. Past its end it is the last picture.
pub(super) fn small(
    path: &Path,
    (width, height): (u32, u32),
    times: &[f64],
) -> Result<Vec<image::RgbaImage>, String> {
    let made = |picture: &image::RgbaImage| image::imageops::thumbnail(picture, width, height);
    let (mut out, mut until, mut last) = (Vec::new(), 0.0, None);
    each(path, |picture, delay| {
        until += f64::from(delay.max(MIN_DELAY));
        let shown = times[out.len()..].iter().take_while(|at| **at < until);
        let shown = shown.count();
        if shown > 0 {
            out.resize(out.len() + shown, made(&picture));
        }
        last = Some(picture);
        if out.len() < times.len() {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    })?;
    if let Some(last) = last {
        out.resize_with(times.len(), || made(&last));
    }
    Ok(out)
}

/// What a picture file says of itself in its first bytes: its size as it stands, and whether it is
/// a kind that can move.
fn head(path: &Path) -> Result<((u32, u32), bool), String> {
    let (mut decoder, animated) = begin(path)?;
    let (width, height) = decoder.dimensions();
    let on_its_side = matches!(
        turn(&mut decoder),
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let size = if on_its_side {
        (height, width)
    } else {
        (width, height)
    };
    Ok((size, animated))
}

/// A picture file read as far as its size, which is held to what is worth loading, and whether it
/// is a kind that can move.
fn begin(path: &Path) -> Result<(impl ImageDecoder, bool), String> {
    let reader = open(path)?;
    let animated = reader.format() == Some(image::ImageFormat::Gif);
    let decoder = reader
        .into_decoder()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let most = if animated { WHOLE } else { STILL_BYTES };
    fits(path, decoder.dimensions(), most)?;
    Ok((decoder, animated))
}

/// How a picture is to be turned to stand as it was taken. One whose EXIF cannot be read stands
/// as it lies.
fn turn(decoder: &mut impl ImageDecoder) -> Orientation {
    decoder.orientation().unwrap_or(Orientation::NoTransforms)
}

/// The picture of `decoder`, standing as it was taken.
fn upright(mut decoder: impl ImageDecoder) -> image::ImageResult<DynamicImage> {
    let turn = turn(&mut decoder);
    let mut limits = image::Limits::default();
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turn);
    Ok(picture)
}

/// A picture file's picture, or the first of a GIF's, standing as it was taken and straight.
/// Blocks for as long as decoding it takes.
pub(super) fn first(path: &Path) -> Result<DynamicImage, String> {
    upright(begin(path)?.0).map_err(|e| format!("{}: {e}", path.display()))
}

fn open(path: &Path) -> Result<image::ImageReader<std::io::BufReader<std::fs::File>>, String> {
    let named = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    crate::folder::check(path).map_err(|e| named(&e))?;
    image::ImageReader::open(path)
        .map_err(|e| named(&e))?
        .with_guessed_format()
        .map_err(|e| named(&e))
}

/// Hand over the frames of a file and how long each is on, for as long as `keep` goes on. A GIF of
/// more than [`MAX_FRAMES`] or [`MAX_BYTES`] is refused when it gets there.
pub(super) fn each(
    path: &Path,
    mut keep: impl FnMut(image::RgbaImage, f32) -> ControlFlow<()>,
) -> Result<(), String> {
    use image::AnimationDecoder as _;

    let named = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let (decoder, animated) = begin(path)?;

    // A still is one frame held for as long as anybody looks at it.
    if !animated {
        let _ = keep(upright(decoder).map_err(|e| named(&e))?.into_rgba8(), 0.0);
        return Ok(());
    }

    let mut decoder =
        image::codecs::gif::GifDecoder::new(open(path)?.into_inner()).map_err(|e| named(&e))?;
    // A frame has a size of its own, which the picture's does not bound. Decoding holds the
    // picture so far, the frame, and the two laid together.
    let mut limits = image::Limits::no_limits();
    limits.max_alloc = Some(3 * WHOLE as u64);
    decoder.set_limits(limits).map_err(|e| named(&e))?;
    let (mut frames, mut bytes) = (0, 0u64);
    for frame in decoder.into_frames() {
        let frame = frame.map_err(|e| match e {
            image::ImageError::Limits(_) => {
                format!("{} holds a frame too large to load", file_name(path))
            }
            e => named(&e),
        })?;
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let delay = if denominator == 0 {
            0.0
        } else {
            numerator as f32 / denominator as f32 / 1000.0
        };
        let picture = frame.into_buffer();
        bytes += picture.len() as u64;
        frames += 1;
        if frames > MAX_FRAMES || bytes > MAX_BYTES {
            let name = file_name(path);
            return Err(format!("{name} is too long for a GIF: make a video of it"));
        }
        if keep(picture, delay).is_break() {
            break;
        }
    }
    if frames == 0 {
        return Err(format!("{}: no frames in it", path.display()));
    }
    Ok(())
}

/// An `image` buffer as a [`Frame`]: its straight bytes premultiplied, rows top first, which
/// both agree on.
pub(super) fn rgba(picture: image::RgbaImage) -> Frame {
    let (width, height) = picture.dimensions();
    let mut bytes = picture.into_raw();
    alpha::premultiply_rgba8(&mut bytes);
    Frame {
        width,
        height,
        pixels: Pixels::Bytes(bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn animation(frames: usize, delay: f32) -> Stills {
        let frame = |_| Arc::new(Frame::solid(1, 1, [0, 0, 0, 255]));
        let read = Read {
            delays: vec![delay; frames],
            frames: (0..frames).map(frame).collect(),
        };
        Stills {
            source: PathBuf::new(),
            load: Load::Ready(read),
            error: None,
        }
    }

    /// The frame is the one whose delay the time falls inside, wrapped at the end, and a
    /// time before the start is the end played backwards.
    #[test]
    fn the_frame_follows_the_delays() {
        let picture = animation(4, 0.25);
        assert_eq!(picture.index_at(0.125), 0, "half a delay is the same frame");
        assert_eq!(picture.index_at(0.25), 1, "and a whole one is the next");
        assert_eq!(
            picture.index_at(0.875),
            3,
            "three and a half are the fourth"
        );
        assert_eq!(picture.index_at(1.0), 0, "and the end wraps to the start");
        assert_eq!(picture.index_at(-0.125), 3, "before the start is the end");
    }

    /// A GIF says nowhere how long it is. One that goes on and on is refused by name where it has
    /// gone too far, and the pictures along it are the ones on at their times.
    #[test]
    fn a_gif_that_goes_on_is_refused_and_its_pictures_are_on_time() {
        // A picture of one black or white pixel, on for a tenth of a second.
        let gif = |count: usize| {
            let mut bytes = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff".to_vec();
            for n in 0..count {
                bytes.extend(b"\x21\xf9\x04\0\x0a\0\0\0\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02");
                bytes.extend([if n % 2 == 0 { 0x44 } else { 0x4c }, 0x01, 0]);
            }
            bytes.push(0x3b);
            let name = format!("supersilvia-{}-{count}.gif", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let long = gif(MAX_FRAMES + 1);
        let why = measure(&long).unwrap_err();
        assert!(
            why.ends_with("too long for a GIF: make a video of it"),
            "{why}"
        );

        let three = gif(3);
        let (size, seconds) = measure(&three).unwrap();
        assert_eq!(size, (1, 1));
        assert!((seconds.unwrap() - 0.3).abs() < 1e-6);
        let at = [0.0, 0.05, 0.15, 0.25, 9.0];
        let shown = small(&three, (1, 1), &at).unwrap();
        let light: Vec<u8> = shown.iter().map(|p| p.as_raw()[0]).collect();
        assert_eq!(light, [0, 0, 255, 0, 0]);
        for path in [long, three] {
            std::fs::remove_file(path).unwrap();
        }
    }

    /// A still has one frame whatever the time, and a delay of zero — which a GIF may carry
    /// and every player clamps — is held for the shortest delay rather than skipped.
    #[test]
    fn a_still_has_nowhere_to_go_and_a_zero_delay_is_held() {
        let single = animation(1, 0.0);
        assert_eq!(single.index_at(10.0), 0, "a still cannot advance");
        assert_eq!(single.length(), None);

        let picture = animation(8, 0.0);
        assert!((picture.length().unwrap() - 8.0 * f64::from(MIN_DELAY)).abs() < 1e-9);
        assert_eq!(picture.index_at(f64::from(MIN_DELAY) * 2.5), 2);
    }
}
