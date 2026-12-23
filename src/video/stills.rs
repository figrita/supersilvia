// SPDX-License-Identifier: AGPL-3.0-or-later

//! A picture file, still or an animated GIF, decoded into frames.
//!
//! **The decode is off the frame thread**: a worker reads the file and sends the frames back
//! through a channel, and [`Stills::poll`] never waits. A still is one frame; a GIF is as many as
//! it holds, each with the delay it was authored with. Which one shows is a function of the time
//! asked for, so the same time is the same frame however it was reached, and there is no playhead
//! here: the Image/GIF node reads it at its Time, and the Main Input at its position.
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
//! **The GIF is why there is an image crate here at all.** PNG in and out is GStreamer's, in
//! `video/png.rs`, and `decodebin` decodes a PNG, a JPEG and a WebP too — but no machine this
//! has run on has a gif loader for it, so `decodebin` refuses `image/gif` outright. See
//! `docs/decisions.md`.

use crate::nodes::phasor;
use crate::nodes::{Frame, Pixels, alpha};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;

/// The most frames one file contributes. A GIF's length is not in its header, so the only
/// bound available is a count, and a wall of frames is a wall of megabytes.
const MAX_FRAMES: usize = 1024;

/// And the bytes they may take, which is the bound that matters for a large picture: four
/// frames of 4K is already past it.
const MAX_BYTES: usize = 256 * 1024 * 1024;

/// The bytes a still may take, decoded.
const STILL_BYTES: usize = 512 * 1024 * 1024;

/// The shortest delay a frame is held for. A GIF may say zero, which every player clamps,
/// and without a floor a large `speed` would spin the playhead for as long as the frame
/// budget let it.
const MIN_DELAY: f32 = 0.01;

/// One decoded frame and how long it is held.
struct Still {
    frame: Arc<Frame>,
    delay: f32,
}

/// How far the file has got from being named to being playable.
enum Load {
    /// It would not decode; `error` says why.
    Failed,
    /// A worker is reading. [`Stills::poll`] never waits.
    Decoding {
        rx: mpsc::Receiver<Result<Vec<Still>, String>>,
        /// Frames decoded so far, written by the worker.
        done: Arc<AtomicU32>,
    },
    Ready(Vec<Still>),
}

/// A picture file, from being named to being shown.
pub struct Stills {
    load: Load,
    error: Option<String>,
}

impl Stills {
    /// Start reading a file on a worker.
    pub fn open(source: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&done);
        std::thread::spawn(move || {
            // Whoever asked may be gone by now, and a send to nobody is not an error.
            let _ = tx.send(decode(&source, &counter));
        });
        Self {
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
            Ok(Ok(frames)) => {
                self.load = Load::Ready(frames);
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

    fn frames(&self) -> &[Still] {
        match &self.load {
            Load::Ready(frames) => frames,
            _ => &[],
        }
    }

    /// How many frames it holds: none until it has decoded.
    pub fn count(&self) -> usize {
        self.frames().len()
    }

    pub fn frame(&self, index: usize) -> Option<&Arc<Frame>> {
        self.frames().get(index).map(|s| &s.frame)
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
        let frames = self.frames();
        (frames.len() > 1).then(|| {
            frames
                .iter()
                .map(|f| f64::from(f.delay.max(MIN_DELAY)))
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
        for (i, frame) in self.frames().iter().enumerate() {
            let delay = f64::from(frame.delay.max(MIN_DELAY));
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

/// Read a file into frames. Runs on a worker; `done` is how far it has got.
fn decode(path: &Path, done: &AtomicU32) -> Result<Vec<Still>, String> {
    let mut out: Vec<Still> = Vec::new();
    each(path, |picture, delay| {
        out.push(Still {
            frame: Arc::new(rgba(picture)),
            delay,
        });
        done.store(out.len() as u32, Ordering::Relaxed);
    })?;
    Ok(out)
}

/// A picture file's size, and how long it plays where it is one that moves, by the frames
/// [`Stills`] would hold of it. Blocks for as long as decoding a GIF takes, and holds one frame
/// of it at a time.
pub(super) fn measure(path: &Path) -> Result<((u32, u32), Option<f64>), String> {
    let (size, animated) = head(path)?;
    if !animated {
        return Ok((size, None));
    }
    let (mut frames, mut seconds) = (0, 0.0);
    each(path, |_, delay| {
        frames += 1;
        seconds += f64::from(delay.max(MIN_DELAY));
    })?;
    Ok((size, (frames > 1).then_some(seconds)))
}

/// Every picture of a file made `width` by `height`, straight, and when each is shown from, in
/// seconds.
pub(super) fn small(
    path: &Path,
    (width, height): (u32, u32),
) -> Result<Vec<(f64, image::RgbaImage)>, String> {
    let (mut out, mut at) = (Vec::new(), 0.0);
    each(path, |picture, delay| {
        out.push((at, image::imageops::thumbnail(&picture, width, height)));
        at += f64::from(delay.max(MIN_DELAY));
    })?;
    Ok(out)
}

/// What a picture file says of itself in its first bytes: its size, held to what is worth
/// loading, and whether it is a kind that can move.
fn head(path: &Path) -> Result<((u32, u32), bool), String> {
    let reader = open(path)?;
    let animated = reader.format() == Some(image::ImageFormat::Gif);
    let size = reader
        .into_dimensions()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    fits(path, size, if animated { MAX_BYTES } else { STILL_BYTES })?;
    Ok((size, animated))
}

fn open(path: &Path) -> Result<image::ImageReader<std::io::BufReader<std::fs::File>>, String> {
    let named = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    crate::folder::check(path).map_err(|e| named(&e))?;
    image::ImageReader::open(path)
        .map_err(|e| named(&e))?
        .with_guessed_format()
        .map_err(|e| named(&e))
}

/// Hand over every frame of a file and how long it is held, up to [`MAX_FRAMES`] of them and
/// [`MAX_BYTES`].
fn each(path: &Path, mut keep: impl FnMut(image::RgbaImage, f32)) -> Result<(), String> {
    use image::{AnimationDecoder as _, ImageDecoder as _};

    let named = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let (_, animated) = head(path)?;
    let reader = open(path)?;

    // A still is one frame held for as long as anybody looks at it.
    if !animated {
        keep(reader.decode().map_err(|e| named(&e))?.to_rgba8(), 0.0);
        return Ok(());
    }

    let mut decoder =
        image::codecs::gif::GifDecoder::new(reader.into_inner()).map_err(|e| named(&e))?;
    // A frame has a size of its own, which the picture's does not bound. Decoding holds the
    // picture so far, the frame, and the two laid together.
    let mut limits = image::Limits::no_limits();
    limits.max_alloc = Some(3 * MAX_BYTES as u64);
    decoder.set_limits(limits).map_err(|e| named(&e))?;
    let (mut frames, mut bytes) = (0, 0);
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
        bytes += (picture.width() as usize) * (picture.height() as usize) * 4;
        keep(picture, delay);
        frames += 1;
        if frames >= MAX_FRAMES || bytes >= MAX_BYTES {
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
fn rgba(picture: image::RgbaImage) -> Frame {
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

    fn still(delay: f32) -> Still {
        Still {
            frame: Arc::new(Frame::solid(1, 1, [0, 0, 0, 255])),
            delay,
        }
    }

    fn animation(frames: usize, delay: f32) -> Stills {
        Stills {
            load: Load::Ready((0..frames).map(|_| still(delay)).collect()),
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
