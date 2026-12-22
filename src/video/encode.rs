// SPDX-License-Identifier: AGPL-3.0-or-later

//! A video file written one frame at a time, for an offline render and a live recording.
//!
//! The machine's hardware encoder, the first [`super::hardware`] found to work, in a delivery's
//! shape rather than the cache's: constant quality and the encoder's own keyframe interval,
//! since a render is a thing you send someone and nobody scrubs it here. Frames go in as
//! RGBA8 rows-top-first — what `nodes::Frame` and the capture readback already are — each
//! stamped with its index over the frame rate, so the file's clock is the render's and not
//! the wall's. It writes to a `.part` beside the destination and renames at the end, so a
//! half-written file is never mistaken for a clip; a whole one that cannot take its name stays
//! under the `.part`, and the error says so.
//!
//! **A live recording is a performance nobody can give again**, so what is written of it plays
//! whatever happens next ([`Encoder::live`]). It is written in pieces of [`PIECE_MS`] as
//! `.unfinished.mp4`, each playable once it is on disk, and closing it makes one ordinary MP4 of
//! them, as a render's is ([`super::unfinished`]). A failure keeps the pieces under the
//! recording's name ([`Encoder::keep`]). It stamps its frames as a render does, one per slot of
//! the show's clock, and fills a slot no picture reached with [`Encoder::repeat`], the frame
//! before sent again over the same memory (`video/record.rs`).
//!
//! **A pipeline that fails says so here.** Its error is on its bus alone, so every push reads
//! the bus and [`Encoder::finish`] waits on it, and what comes back is the reason
//! ([`super::fault`]).
//!
//! **A push waits for room**: at most [`WAITING`] frames stand between the caller and the
//! encoder, so a slow one holds the writer thread rather than filling memory. That wait and the
//! close have no length limit, since a long film on a slow disk takes what it takes; they give up
//! when nothing has moved through the pipeline for a while ([`Patience`]).
//!
//! **Alpha is dropped** by the conversion to the encoder's format, so the render hands a
//! frame over premultiplied, as the graph holds it (`render::readback::Alpha`): premultiplied
//! color with its alpha dropped is the picture over black, which is what every viewer shows.

use crate::video::clip::Codec;
use crate::video::fault;
use crate::video::hardware::{self, StandIn};
use crate::video::locate;
use crate::video::png::launch;
use crate::video::unfinished;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How many times a finished file's rename is tried, and the wait between two: a virus scanner,
/// a search indexer or a player that has the file open lets go within it or not at all.
const RENAMES: u32 = 20;
const RENAME_WAIT: Duration = Duration::from_millis(50);

/// How long each piece of a live recording is, in milliseconds: the most a crash takes with it,
/// beside the frames still in the encoder.
const PIECE_MS: u32 = 1000;

/// How many frames may wait for the encoder before a push waits for room.
const WAITING: u64 = 4;

/// How long nothing may move before the pipeline is given up on: before the first of the file is
/// written, which is an encoder that has never worked, and after, which may be a disk writing out
/// what it has cached.
#[derive(Debug, Clone, Copy)]
struct Patience {
    first: Duration,
    after: Duration,
}

const PATIENCE: Patience = Patience {
    first: Duration::from_secs(10),
    after: Duration::from_secs(30),
};

/// What has gone through the pipeline: buffers into the encoder, and out of it to the file.
#[derive(Default)]
struct Moved {
    taken: AtomicU64,
    written: AtomicU64,
}

impl Moved {
    /// Count the buffers through `pad` in the counter `which` picks.
    fn count(self: &Arc<Self>, pad: &gst::Pad, which: fn(&Self) -> &AtomicU64) {
        let moved = Arc::clone(self);
        let kinds = gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST;
        pad.add_probe(kinds, move |_, _| {
            which(&moved).fetch_add(1, Ordering::Release);
            gst::PadProbeReturn::Ok
        });
    }

    fn now(&self) -> (u64, u64) {
        (
            self.taken.load(Ordering::Acquire),
            self.written.load(Ordering::Acquire),
        )
    }
}

/// One wait on the pipeline, which lasts for as long as something moves.
struct Watch<'a> {
    moved: &'a Moved,
    patience: Patience,
    last: (u64, u64),
    since: Instant,
}

impl<'a> Watch<'a> {
    fn new(moved: &'a Moved, patience: Patience) -> Self {
        Self {
            moved,
            patience,
            last: moved.now(),
            since: Instant::now(),
        }
    }

    /// # Errors
    /// Nothing has moved for as long as it may.
    fn check(&mut self) -> Result<(), String> {
        let now = self.moved.now();
        if now != self.last {
            self.last = now;
            self.since = Instant::now();
        }
        let (limit, what) = if now.1 == 0 {
            (self.patience.first, "the video encoder gave nothing back")
        } else {
            (
                self.patience.after,
                "nothing more was written: the video encoder or the disk stopped",
            )
        };
        if self.since.elapsed() < limit {
            return Ok(());
        }
        log::warn!(
            "video: stalled with {} frames taken and {} pieces written",
            now.0,
            now.1
        );
        Err(what.to_string())
    }
}

/// An encode in progress.
pub struct Encoder {
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
    dest: PathBuf,
    partial: PathBuf,
    width: u32,
    height: u32,
    /// Nanoseconds per frame.
    frame_ns: u64,
    /// Frames pushed so far, which is also the next frame's index.
    frames: u64,
    /// The frame pushed last, for [`Encoder::repeat`]: a buffer shares its memory with its
    /// copies.
    last: Option<gst::Buffer>,
    /// A live recording, whose pieces are kept when it fails.
    live: bool,
    /// The partial is a whole file that could not take its name, and outlives this.
    keep: bool,
    /// A live recording's first piece from before it was closed.
    first: unfinished::First,
    moved: Arc<Moved>,
    patience: Patience,
    /// Why the pipeline stopped, once it has.
    fault: Option<String>,
}

impl Encoder {
    /// Open `dest` for `width`x`height` frames at `fps`, on the machine's hardware encoder.
    ///
    /// # Errors
    /// No hardware encoder that works, a size it does not take, or a file that could not be
    /// made.
    pub fn start(dest: &Path, width: u32, height: u32, fps: f64) -> Result<Self, String> {
        Self::open(dest, width, height, fps, false)
    }

    /// Open `dest` as [`Encoder::start`] does, for a live recording.
    ///
    /// # Errors
    /// As [`Encoder::start`].
    pub fn live(dest: &Path, width: u32, height: u32, fps: f64) -> Result<Self, String> {
        Self::open(dest, width, height, fps, true)
    }

    fn open(dest: &Path, width: u32, height: u32, fps: f64, live: bool) -> Result<Self, String> {
        let partial = dest.with_extension(if live { UNFINISHED } else { "part" });
        crate::folder::clear_the_way(&partial);
        Self::over(partial, dest, (width, height), fps, live)
    }

    /// [`Self::open`], written into `partial` until it is whole.
    fn over(
        partial: PathBuf,
        dest: &Path,
        (width, height): (u32, u32),
        fps: f64,
        live: bool,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("a video of no size".to_string());
        }
        if fps.is_nan() || fps <= 0.0 {
            return Err(format!("a video at {fps} fps"));
        }
        gst::init().map_err(|e| e.to_string())?;
        let (name, chain) = if let Some(StandIn::Chain(chain)) = hardware::stand_in() {
            ("a stand-in", chain.to_string())
        } else {
            let codec: Codec = hardware::writer()?;
            codec.fits(width, height)?;
            let muxer = if live {
                live_muxer()
            } else {
                "mp4mux".to_string()
            };
            (
                codec.encoder,
                format!("{} ! {muxer}", codec.delivery_chain()),
            )
        };
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        // A quiet picture's pieces are small enough to wait in a buffer a crash would take.
        let buffering = if live { "buffer-mode=unbuffered" } else { "" };
        // The rate as a fraction with a thousandth's precision, so 29.97 survives.
        let rate = gst::Fraction::new((fps * 1000.0).round() as i32, 1000);
        let description = format!(
            "appsrc name=src format=time is-live=false ! videoconvert ! queue ! {chain} \
             ! filesink name=file {buffering}",
        );
        let pipeline = launch(&description)?;
        locate(&pipeline, "file", &partial)?;
        crate::platform::video::settle_before_eos(&pipeline);
        let src = pipeline
            .by_name("src")
            .ok_or("no appsrc")?
            .downcast::<gst_app::AppSrc>()
            .map_err(|_| "src is not an appsrc".to_string())?;
        let moved = Arc::new(Moved::default());
        if let Some(pad) = src.static_pad("src") {
            moved.count(&pad, |m| &m.taken);
        }
        if let Some(pad) = pipeline.by_name("file").and_then(|f| f.static_pad("sink")) {
            moved.count(&pad, |m| &m.written);
        }
        let info = gst_video::VideoInfo::builder(gst_video::VideoFormat::Rgba, width, height)
            .fps(rate)
            .build()
            .map_err(|e| e.to_string())?;
        src.set_caps(Some(&info.to_caps().map_err(|e| e.to_string())?));
        src.set_format(gst::Format::Time);
        log::info!(
            "video: {name}, {width}x{height} at {fps} fps, to {}",
            dest.display()
        );
        if let Err(e) = pipeline.set_state(gst::State::Playing) {
            let why = fault::posted(&pipeline).unwrap_or_else(|| e.to_string());
            let _ = pipeline.set_state(gst::State::Null);
            let _ = std::fs::remove_file(&partial);
            return Err(why);
        }
        Ok(Self {
            pipeline,
            src,
            dest: dest.to_path_buf(),
            partial,
            width,
            height,
            frame_ns: (1.0e9 / fps).round() as u64,
            frames: 0,
            last: None,
            live,
            keep: false,
            first: Vec::new(),
            moved,
            patience: PATIENCE,
            fault: None,
        })
    }

    /// Frames pushed so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// One frame, RGBA8 rows top first, at the size the encoder was opened with. Waits while
    /// the encoder has as many as it may hold.
    ///
    /// # Errors
    /// The wrong number of bytes, or the pipeline has stopped, and why.
    pub fn push(&mut self, rgba: &[u8]) -> Result<(), String> {
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if rgba.len() != expected {
            return Err(format!(
                "{}x{} wants {expected} bytes, got {}",
                self.width,
                self.height,
                rgba.len()
            ));
        }
        let mut buffer = gst::Buffer::with_size(rgba.len()).map_err(|e| e.to_string())?;
        {
            let reference = buffer.get_mut().ok_or("buffer is shared")?;
            reference.set_pts(gst::ClockTime::from_nseconds(self.frames * self.frame_ns));
            reference.set_duration(gst::ClockTime::from_nseconds(self.frame_ns));
            let mut map = reference.map_writable().map_err(|e| e.to_string())?;
            map.copy_from_slice(rgba);
        }
        self.send(buffer)
    }

    /// The frame pushed last, once more, at the next frame's time. Its memory is shared, not
    /// copied.
    ///
    /// # Errors
    /// Nothing was pushed yet, or the pipeline has stopped, and why.
    pub fn repeat(&mut self) -> Result<(), String> {
        let mut buffer = self.last.as_ref().ok_or("no frame to repeat")?.copy();
        {
            let reference = buffer.get_mut().ok_or("buffer is shared")?;
            reference.set_pts(gst::ClockTime::from_nseconds(self.frames * self.frame_ns));
            reference.set_duration(gst::ClockTime::from_nseconds(self.frame_ns));
        }
        self.send(buffer)
    }

    fn send(&mut self, buffer: gst::Buffer) -> Result<(), String> {
        self.room()?;
        self.last = Some(buffer.clone());
        if let Err(e) = self.src.push_buffer(buffer) {
            self.running()?;
            return Err(format!("the video encoder stopped taking frames ({e})"));
        }
        self.frames += 1;
        Ok(())
    }

    /// Wait until fewer than [`WAITING`] frames stand before the encoder.
    fn room(&mut self) -> Result<(), String> {
        self.running()?;
        let moved = Arc::clone(&self.moved);
        let mut watch = Watch::new(&moved, self.patience);
        while self.queued() >= WAITING {
            std::thread::sleep(Duration::from_millis(2));
            self.running()?;
            watch.check()?;
        }
        Ok(())
    }

    /// # Errors
    /// The pipeline has stopped, and why.
    fn running(&mut self) -> Result<(), String> {
        if self.fault.is_none() {
            self.fault = fault::posted(&self.pipeline);
        }
        self.fault.clone().map_or(Ok(()), Err)
    }

    /// Frames handed to the pipeline that it has not yet taken in.
    fn queued(&self) -> u64 {
        let frame = u64::from(self.width) * u64::from(self.height) * 4;
        self.src.current_level_bytes() / frame.max(1)
    }

    /// End the stream, wait for the file to close for as long as it is being written, and put it
    /// under its name, waiting up to a second for the name.
    ///
    /// # Errors
    /// The encoder failed on the way out or the file came out empty, and the file is gone but
    /// for a live recording's, which [`Encoder::keep`] keeps; or the rename failed, and the file
    /// is whole at the path the error names.
    pub fn finish(mut self) -> Result<PathBuf, String> {
        self.end()
    }

    pub(super) fn end(&mut self) -> Result<PathBuf, String> {
        let result = self
            .close()
            // Ready closes the file and leaves the bus to be read, which Null empties.
            .and_then(|()| {
                let _ = self.pipeline.set_state(gst::State::Ready);
                self.running()
            })
            .and_then(|()| fault::whole(&self.partial));
        let _ = self.pipeline.set_state(gst::State::Null);
        match result {
            Ok(()) => {
                renamed(&self.partial, &self.dest).map_err(|e| {
                    self.keep = true;
                    format!(
                        "{}: {e} — the finished video is kept as {}",
                        self.dest.display(),
                        self.partial.display()
                    )
                })?;
                log::info!("video: {} frames in {}", self.frames, self.dest.display());
                Ok(self.dest.clone())
            }
            Err(e) => {
                if !self.live {
                    let _ = std::fs::remove_file(&self.partial);
                }
                Err(e)
            }
        }
    }

    /// After a failure, what is whole of a live recording, put under its name, and how many
    /// frames are in it. `None` where nothing of it plays, and the file is gone.
    pub(super) fn keep(&mut self) -> Option<(PathBuf, u64)> {
        let _ = self.pipeline.set_state(gst::State::Null);
        if !self.live || self.keep || !self.partial.exists() {
            return None;
        }
        let kept = match unfinished::cut(&self.partial, &self.first) {
            Ok(Some(frames)) => Ok(frames),
            Ok(None) => Err("not a second of it was written".to_string()),
            Err(e) => Err(e.to_string()),
        };
        let frames = match kept {
            Ok(frames) => frames,
            Err(e) => {
                log::warn!("video: nothing to keep of {}: {e}", self.dest.display());
                let _ = std::fs::remove_file(&self.partial);
                return None;
            }
        };
        let file = match renamed(&self.partial, &self.dest) {
            Ok(()) => self.dest.clone(),
            Err(e) => {
                log::warn!("video: {}: {e}", self.dest.display());
                self.keep = true;
                self.partial.clone()
            }
        };
        log::info!("video: kept {frames} frames in {}", file.display());
        Some((file, frames))
    }
}

/// What a live recording is called while it runs, in place of `mp4`: a name a player opens.
pub const UNFINISHED: &str = "unfinished.mp4";

/// The muxer that writes a live recording's pieces and makes one file of them at the end.
fn live_muxer() -> String {
    format!("mp4mux fragment-duration={PIECE_MS} fragment-mode=first-moov-then-finalise")
}

impl Encoder {
    /// End the stream and wait for the last of it to be written.
    fn close(&mut self) -> Result<(), String> {
        self.running()?;
        let bus = self.pipeline.bus().ok_or("no bus")?;
        if self.live {
            self.first = unfinished::first(&self.partial);
        }
        if let Err(e) = self.src.end_of_stream() {
            self.running()?;
            return Err(format!("the video encoder stopped taking frames ({e})"));
        }
        let mut watch = Watch::new(&self.moved, self.patience);
        let step = gst::ClockTime::from_mseconds(50);
        let end = [gst::MessageType::Eos, gst::MessageType::Error];
        loop {
            match bus.timed_pop_filtered(step, &end) {
                Some(m) if m.type_() == gst::MessageType::Error => {
                    return Err(fault::read(&bus, &m));
                }
                Some(_) => return Ok(()),
                None => watch.check()?,
            }
        }
    }
}

/// Rename `from` to `to`, tried [`RENAMES`] times.
pub(super) fn renamed(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 1..RENAMES {
        if std::fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(RENAME_WAIT);
    }
    std::fs::rename(from, to)
}

impl Drop for Encoder {
    /// A dropped encoder is an abandoned file: stop the pipeline and take the partial away, or
    /// keep what there is of a live recording. After `finish` the partial is already renamed, so
    /// there is nothing to take, or it is the finished file and is kept.
    fn drop(&mut self) {
        let _ = self.keep();
        if !self.keep {
            let _ = std::fs::remove_file(&self.partial);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (64, 36);

    /// An encoder writing through `chain` in place of the hardware, into a folder of its own.
    fn encoder(name: &str, chain: &'static str) -> (Result<Encoder, String>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("supersilvia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        hardware::pretend(Some(StandIn::Chain(chain)));
        let encoder = Encoder::start(&dir.join("film.mp4"), SIZE.0, SIZE.1, 30.0);
        hardware::pretend(None);
        (encoder, dir)
    }

    fn frame() -> Vec<u8> {
        vec![90; (SIZE.0 * SIZE.1 * 4) as usize]
    }

    /// **An encoder that fails stops the push that follows, and says why**, rather than taking
    /// frames into a queue nothing empties.
    #[test]
    fn a_push_into_a_failed_encoder_says_why() {
        let (encoder, dir) = encoder("encode-fails", "identity error-after=2");
        let mut encoder = encoder.unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let why = loop {
            if let Err(e) = encoder.push(&frame()) {
                break e;
            }
            assert!(Instant::now() < deadline, "the failure is never said");
        };
        assert!(why.starts_with("identity: "), "{why}");
        assert_eq!(encoder.push(&frame()), Err(why), "and goes on saying it");
        drop(encoder);
        assert!(!dir.join("film.part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file with nothing in it is a failure, not a film.
    #[test]
    fn a_file_that_came_out_empty_is_a_failure() {
        let (encoder, dir) = encoder("encode-empty", "identity drop-probability=1");
        let mut encoder = encoder.unwrap();
        encoder.push(&frame()).unwrap();
        let why = encoder.finish().unwrap_err();
        assert!(why.contains("empty"), "{why}");
        assert!(!dir.join("film.mp4").exists());
        assert!(!dir.join("film.part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An encoder that will not take the picture's format is said in words, not as a flow
    /// return.
    #[test]
    fn a_picture_the_encoder_refuses_is_said_plainly() {
        let (encoder, dir) = encoder("encode-format", "capsfilter caps=video/x-raw,width=10");
        let mut encoder = encoder.unwrap();
        let result = encoder
            .push(&frame())
            .and_then(|()| encoder.finish().map(|_| ()));
        assert_eq!(
            result,
            Err("the video encoder refused the picture's size or format".to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A link lying where a film is about to be written is replaced, never written through.
    #[cfg(unix)]
    #[test]
    fn a_film_is_written_through_no_link() {
        let dir = std::env::temp_dir().join(format!("supersilvia-planted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let precious = dir.join("precious.txt");
        std::fs::write(&precious, "precious").unwrap();
        std::os::unix::fs::symlink(&precious, dir.join("film.part")).unwrap();
        hardware::pretend(Some(StandIn::Chain("identity")));
        let encoder = Encoder::start(&dir.join("film.mp4"), SIZE.0, SIZE.1, 30.0);
        hardware::pretend(None);
        let mut encoder = encoder.unwrap();
        encoder.push(&frame()).unwrap();
        encoder.finish().unwrap();
        assert!(!dir.join("film.mp4").is_symlink());

        std::os::unix::fs::symlink(&precious, dir.join("loop.part")).unwrap();
        let mut gif = crate::video::gif::Writer::start(&dir.join("loop.gif"), 4, 2, 10.0).unwrap();
        gif.push(&[200; 4 * 4 * 2]).unwrap();
        gif.finish().unwrap();
        assert!(!dir.join("loop.gif").is_symlink());
        assert_eq!(std::fs::read_to_string(&precious).unwrap(), "precious");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A full disk is said as one.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_said() {
        let dir = std::env::temp_dir().join(format!("supersilvia-full-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("film.part");
        std::os::unix::fs::symlink("/dev/full", &part).unwrap();
        hardware::pretend(Some(StandIn::Chain("identity")));
        let encoder = Encoder::over(part, &dir.join("film.mp4"), SIZE, 30.0, false);
        hardware::pretend(None);
        let mut encoder = encoder.unwrap();
        let mut result = Ok(());
        for _ in 0..20 {
            result = result.and_then(|()| encoder.push(&frame()));
        }
        let result = result.and_then(|()| encoder.finish().map(|_| ()));
        assert_eq!(result, Err("the disk is full".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder nothing may be written into is refused at the start, with the system's reason.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_that_cannot_be_made_is_refused_at_the_start() {
        let dir = std::env::temp_dir().join(format!("supersilvia-taken-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("film.part")).unwrap();
        hardware::pretend(Some(StandIn::Chain("identity")));
        let encoder = Encoder::start(&dir.join("film.mp4"), SIZE.0, SIZE.1, 30.0);
        hardware::pretend(None);
        let why = encoder.err().expect("a folder has the name");
        assert_eq!(why, "the file could not be written: Is a directory");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **A close that is slow and moving is waited for; one that has stopped is not.** Each
    /// frame takes 50 ms to write, and the close takes longer than nothing may move for.
    #[test]
    fn a_close_waits_for_as_long_as_the_file_is_being_written() {
        let short = Patience {
            first: Duration::from_millis(250),
            after: Duration::from_millis(250),
        };
        let (encoder, dir) = encoder("encode-slow", "identity sleep-time=50000");
        let mut encoder = encoder.unwrap();
        encoder.patience = short;
        for _ in 0..16 {
            encoder.push(&frame()).unwrap();
        }
        let closing = Instant::now();
        let file = encoder.finish().expect("slow, not stopped");
        assert!(
            closing.elapsed() > short.after,
            "the close outlasted the limit: {:?}",
            closing.elapsed()
        );
        assert_eq!(
            std::fs::metadata(&file).unwrap().len() % frame().len() as u64,
            0
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **A push waits for room**, so the frames held stay at the bound, and an encoder that has
    /// stopped without a word is given up on.
    #[test]
    fn frames_wait_for_an_encoder_that_stopped_only_so_long() {
        let (encoder, dir) = encoder("encode-stuck", "identity name=stuck");
        let mut encoder = encoder.unwrap();
        encoder.patience = Patience {
            first: Duration::from_millis(300),
            after: Duration::from_millis(300),
        };
        // Blocked at the source, so nothing is taken at all.
        let pad = encoder.src.static_pad("src").unwrap();
        pad.add_probe(gst::PadProbeType::BLOCK_DOWNSTREAM, |_, _| {
            gst::PadProbeReturn::Ok
        });
        let mut pushed = 0;
        let why = loop {
            match encoder.push(&frame()) {
                Ok(()) => pushed += 1,
                Err(e) => break e,
            }
            assert!(encoder.queued() <= WAITING, "{} held", encoder.queued());
            assert!(pushed < 50, "never given up on");
        };
        assert_eq!(why, "the video encoder gave nothing back");
        drop(encoder);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A picture larger than the encoder takes is refused before a file is made.
    #[test]
    fn a_size_the_encoder_does_not_take_is_refused_before_it_starts() {
        let Ok(codec) = hardware::writer() else {
            eprintln!("no hardware encoder here; skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("supersilvia-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A range no hardware encoder reaches, where this one declares any.
        if codec.fits(100_000, 100_000).is_ok() {
            eprintln!("{} declares no sizes; skipping", codec.encoder);
            return;
        }
        let refused = Encoder::start(&dir.join("film.mp4"), 100_000, 100_000, 30.0);
        let why = refused.err().expect("no encoder takes that");
        assert!(why.starts_with("100000x100000 does not fit"), "{why}");
        assert!(why.contains(" to "), "the limit is named: {why}");
        assert!(!dir.exists(), "nothing was made");
    }
    /// **What a live recording wrote plays, whether it was closed, cut off or failed.** Three
    /// seconds of pictures: closed, they are one ordinary MP4 with no pieces in it; left as a
    /// crash leaves them, they play up to the last whole second; and one whose writing fails
    /// takes its name with what it has.
    #[test]
    fn a_live_recording_plays_however_it_ends() {
        let Ok(codec) = hardware::writer() else {
            eprintln!("no hardware encoder here; skipping");
            return;
        };
        let size = (640, 360);
        let dir = std::env::temp_dir().join(format!("supersilvia-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let picture = vec![90; size.0 as usize * size.1 as usize * 4];
        let live = |name: &str| Encoder::live(&dir.join(name), size.0, size.1, 30.0).unwrap();
        let pieces = |file: &Path| {
            let bytes = std::fs::read(file).unwrap();
            bytes.windows(4).filter(|w| w == b"moof").count()
        };
        let frames = |file: &Path| {
            crate::video::clip::write_poster(file, &dir.join("poster.png")).expect("it plays");
            unfinished::cut(file, &Vec::new()).unwrap()
        };

        let mut encoder = live("closed.mp4");
        for _ in 0..90 {
            encoder.push(&picture).unwrap();
        }
        let file = encoder.finish().unwrap();
        assert_eq!(crate::video::clip::discover(&file).unwrap().frames, 90);
        let ordinary = std::fs::read(&file).unwrap();
        let index = ordinary.windows(4).rposition(|w| w == b"moov").unwrap();
        assert!(index > ordinary.windows(4).position(|w| w == b"mdat").unwrap());
        assert!(!dir.join("closed.unfinished.mp4").exists());

        let mut encoder = live("crashed.mp4");
        for _ in 0..90 {
            encoder.push(&picture).unwrap();
        }
        let partial = dir.join("crashed.unfinished.mp4");
        let deadline = Instant::now() + Duration::from_secs(10);
        while pieces(&partial) < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let left = dir.join("left.mp4");
        std::fs::copy(&partial, &left).unwrap();
        assert!(frames(&left).unwrap() >= 60, "two whole seconds");
        drop(encoder);

        let chain = format!(
            "{} ! {} ! identity error-after=150",
            codec.delivery_chain(),
            live_muxer()
        );
        hardware::pretend(Some(StandIn::Chain(chain.leak())));
        let mut encoder = live("failed.mp4");
        hardware::pretend(None);
        let failed = (0..600).find_map(|_| encoder.push(&picture).err());
        let failed = failed.or_else(|| encoder.end().err()).expect("it fails");
        assert!(failed.starts_with("identity: "), "{failed}");
        let (file, kept) = encoder.keep().expect("what was written is kept");
        assert_eq!(file, dir.join("failed.mp4"));
        assert!(kept >= 30 && kept % 30 == 0, "whole seconds: {kept}");
        assert_eq!(frames(&file), Some(kept));
        drop(encoder);
        assert!(file.exists(), "and stays");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
