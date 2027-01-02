// SPDX-License-Identifier: AGPL-3.0-or-later

//! A file's soundtrack, decoded to stereo once and kept in the project's cache.
//!
//! It is read two ways. The analyzer hears both sides as one ([`Reader::advance_to`]); the
//! speakers and a file being made get both ([`Reader::play`]).
//!
//! **Why decoded once, and why not from the transcoded cache.** The cache is an all-intra
//! video written so any frame can be drawn in any order; it carries no audio, and giving it
//! one would mean re-encoding a soundtrack lossily on top of the source for a track only the
//! analyzer ever reads. Decoding the *original* once instead buys three things a playing
//! pipeline cannot:
//!
//! - **Seek-exact.** A `video` node's position may be driven by a cable, backwards, or
//!   scrubbed. Samples indexed by time answer all of that; a second playback pipeline chasing
//!   the picture answers none of it well.
//! - **Repeatable.** Frame *n* analyzed twice gives the same numbers, which is what a render
//!   against an audio track needs and what a live device can never promise.
//! - **Sub-frame.** The whole span a frame covers is available at once, so a threshold
//!   crossing inside it is found at the sample it happened on rather than at the frame that
//!   noticed it.
//!
//! This is silvia's shadow player — a second, hidden media element analyzed independently of
//! the visible one — with the playing part taken out, because we do not need it to play.
//!
//! **The samples live beside the transcode, not on the heap.** Stereo `i16` at 48 kHz is about
//! twelve megabytes a minute; an hour-long file is seven hundred, and a VHS transfer is an
//! hour-long file. Holding that in memory per node was the first shape of this and it does
//! not survive contact with a real library. Written into the cache directory instead, it is
//! read a few kilobytes at a time as the playhead needs them — the page cache does the rest —
//! and it is decoded once *ever* rather than once per launch, which is how the video cache
//! beside it already works.

use super::ear::Ear;
use super::tape::{Stereo, grid};
use super::{Analysis, Analyzer, FFT_SIZE};
use crate::video::file;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

/// What the track is resampled to on the way in. One rate everywhere means a microphone and
/// a file are analyzed by identical code with identical constants.
pub const RATE: u32 = 48_000;

/// Where a track's samples are.
#[derive(Debug)]
enum Store {
    /// In the cache, as little-endian `i16`. What a real file uses.
    File(std::sync::Mutex<std::fs::File>),
    /// On the heap. For tests, and for a track short enough that a file would be silly.
    Memory(Vec<Stereo>),
}

/// A decoded soundtrack: stereo at `RATE`.
#[derive(Debug)]
pub struct Track {
    store: Store,
    /// Stereo samples, however they are stored.
    len: usize,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            store: Store::Memory(Vec::new()),
            len: 0,
        }
    }
}

/// Decodes started in this process, which names each one's temporary.
static DECODES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The tracks being decoded in this process, each with the lock its decode holds.
static TURNS: Mutex<Vec<(PathBuf, Weak<Mutex<()>>)>> = Mutex::new(Vec::new());

/// The lock for decoding into `cached`.
fn turn(cached: &Path) -> Arc<Mutex<()>> {
    let mut turns = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
    turns.retain(|(_, turn)| turn.strong_count() > 0);
    let taken = turns.iter().find(|(path, _)| path == cached);
    if let Some(turn) = taken.and_then(|(_, turn)| turn.upgrade()) {
        return turn;
    }
    let turn = Arc::default();
    turns.push((cached.to_path_buf(), Arc::downgrade(&turn)));
    turn
}

/// Bytes per stored sample of one side. `i16` rather than `f32`: it halves a long file, and sixteen bits
/// is four more than the dynamic range any of this measures.
const SAMPLE_BYTES: usize = 2;

/// Bytes per stored moment: both sides, left first.
const STEREO_BYTES: usize = 2 * SAMPLE_BYTES;

/// What came of a decode: the track, or why there is none.
type Decoded = Result<Arc<Track>, String>;

/// A decode, by its file and the cache it is written into.
type Named = ((PathBuf, PathBuf), Weak<OnceLock<Decoded>>);

/// The tracks something holds, which the next to ask for one is handed.
static HELD: Mutex<Vec<Named>> = Mutex::new(Vec::new());

/// A file's track, decoded on a thread of its own. Everyone who asks for one file while
/// anyone holds it has the one decode and the one track.
#[derive(Clone, Debug)]
pub struct Loading(Arc<OnceLock<Decoded>>);

impl Loading {
    /// Start decoding `source` into `cache`, or join whoever has. One that failed is tried
    /// again. Never waits.
    pub fn start(source: PathBuf, cache: PathBuf) -> Self {
        let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
        let failed = |track: &OnceLock<Decoded>| matches!(track.get(), Some(Err(_)));
        held.retain(|(_, track)| track.upgrade().is_some_and(|t| !failed(&t)));
        let name = (source, cache);
        let there = held.iter().find(|(of, _)| *of == name);
        if let Some(there) = there.and_then(|(_, track)| track.upgrade()) {
            return Self(there);
        }
        let slot = Arc::new(OnceLock::new());
        held.push((name.clone(), Arc::downgrade(&slot)));
        let landing = Arc::clone(&slot);
        std::thread::spawn(move || {
            let _ = landing.set(Track::decode(&name.0, &name.1).map(Arc::new));
        });
        Self(slot)
    }

    /// A track already here, for tests.
    pub fn ready(track: Track) -> Self {
        Self(Arc::new(OnceLock::from(Ok(Arc::new(track)))))
    }

    /// The track, or why there is none. `None` while it is decoded.
    pub fn landed(&self) -> Option<&Decoded> {
        self.0.get()
    }
}

/// One moment as it is stored.
pub fn stereo(bytes: &[u8; STEREO_BYTES]) -> Stereo {
    let [a, b, c, d] = *bytes;
    [[a, b], [c, d]].map(|side| f32::from(i16::from_le_bytes(side)) / 32768.0)
}

impl Track {
    /// Decode the audio of `path` into `cache`, or open what is already there.
    ///
    /// Blocks for as long as reading the file takes, so it runs on a worker. A file with no
    /// audio track is not an error — it is a silent track, because a video without sound is an
    /// ordinary thing and the node should still work.
    ///
    /// Where two threads want one file, the second waits for the first and opens what it wrote.
    /// Two processes may both decode it: each writes a temporary named for itself and renames it
    /// over the same track, so both get the whole of it.
    pub fn decode(path: &Path, cache: &Path) -> Result<Self, String> {
        let cached = crate::video::clip::audio_cache_path(cache, path);
        let turn = cached.as_deref().map(turn);
        let _turn = turn.as_ref().map(|t| t.lock());
        if let Some(cached) = &cached
            && cached.is_file()
        {
            return Self::open(cached);
        }

        // Written straight through to a temporary, so an hour of audio never sits in memory
        // on the way to the disk it is going to anyway.
        let Some(cached) = cached else {
            return Err(format!("{}: cannot read", path.display()));
        };
        if let Some(dir) = cached.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let partial = cached.with_extension(format!(
            "pcm.{}-{}.part",
            std::process::id(),
            DECODES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let mut out = std::io::BufWriter::new(
            crate::folder::create(&partial).map_err(|e| format!("{}: {e}", partial.display()))?,
        );

        // Ends at EOS, or at the first error, which leaves no track behind.
        let unwritten = |e: std::io::Error| format!("{}: {e}", partial.display());
        let written = pull(path, (RATE, 2), |bytes| {
            out.write_all(bytes).map_err(unwritten)
        })
        .and_then(|()| out.flush().map_err(unwritten))
        .and_then(|()| out.get_ref().sync_all().map_err(unwritten));
        // Without another try at what could not be written.
        drop(out.into_parts());
        if let Err(e) = written {
            let _ = std::fs::remove_file(&partial);
            return Err(e);
        }

        // Renamed only once whole and on the disk, so an interrupted decode never leaves a short
        // track that the next launch would trust, nor one with holes in it.
        std::fs::rename(&partial, &cached).map_err(|e| format!("{}: {e}", cached.display()))?;
        Self::open(&cached)
    }

    /// Open an already-decoded track.
    fn open(cached: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(cached).map_err(|e| format!("{}: {e}", cached.display()))?;
        let len = file
            .metadata()
            .map_err(|e| format!("{}: {e}", cached.display()))?
            .len() as usize
            / STEREO_BYTES;
        Ok(Self {
            store: Store::File(std::sync::Mutex::new(file)),
            len,
        })
    }

    /// A track of known samples, the same on both sides, for tests.
    pub fn from_samples(samples: Vec<f32>) -> Self {
        Self::from_stereo(samples.into_iter().map(|s| [s; 2]).collect())
    }

    /// A track of known samples, for tests.
    pub fn from_stereo(samples: Vec<Stereo>) -> Self {
        Self {
            len: samples.len(),
            store: Store::Memory(samples),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// Seconds of audio.
    pub fn duration(&self) -> f64 {
        self.len as f64 / f64::from(RATE)
    }

    /// The sample index a time lands on, clamped into the track.
    fn index(&self, t: f64) -> usize {
        if t <= 0.0 {
            return 0;
        }
        ((t * f64::from(RATE)) as usize).min(self.len)
    }

    /// Add samples `a..b` to the end of `out`, each as `each` makes it.
    ///
    /// A read failure is silence rather than an error: the file is in a cache directory
    /// somebody may empty at any moment, and a graph that stops drawing because of that would
    /// be worse than one that goes quiet.
    fn read<T>(&self, a: usize, b: usize, out: &mut Vec<T>, each: impl Fn(Stereo) -> T) {
        let _ = self.try_read(a, b, out, each);
    }

    fn try_read<T>(
        &self,
        a: usize,
        b: usize,
        out: &mut Vec<T>,
        each: impl Fn(Stereo) -> T,
    ) -> std::io::Result<()> {
        let b = b.min(self.len);
        if a >= b {
            return Ok(());
        }
        match &self.store {
            Store::Memory(samples) => out.extend(samples[a..b].iter().map(|s| each(*s))),
            Store::File(file) => {
                let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
                file.seek(std::io::SeekFrom::Start((a * STEREO_BYTES) as u64))?;
                let mut bytes = vec![0u8; (b - a) * STEREO_BYTES];
                file.read_exact(&mut bytes)?;
                out.extend(bytes.as_chunks().0.iter().map(|s| each(stereo(s))));
            }
        }
        Ok(())
    }

    /// Both sides of samples `a..b`.
    ///
    /// # Errors
    /// They could not be read.
    pub fn both(&self, a: usize, b: usize) -> Result<Vec<Stereo>, String> {
        let mut out = Vec::new();
        let read = self.try_read(a, b, &mut out, |s| s);
        read.map_err(|e| format!("its sound could not be read: {e}"))?;
        Ok(out)
    }

    /// The first `most` samples, or all there are, both sides as one.
    ///
    /// # Errors
    /// They could not be read.
    pub fn middles(&self, most: usize) -> Result<Vec<f32>, String> {
        let mut out = Vec::new();
        let read = self.try_read(0, most, &mut out, middle);
        read.map_err(|e| format!("its sound could not be read: {e}"))?;
        Ok(out)
    }

    /// Both sides of the `len` samples from `from`, which may be before the start or past the
    /// end: silence there, or round again where the track comes back every `every` samples.
    pub(super) fn stretch(&self, from: i64, len: usize, every: Option<i64>) -> Vec<Stereo> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let at = from + out.len() as i64;
            let at = every.map_or(at, |every| at.rem_euclid(every));
            let left = len - out.len();
            // How far this run goes before the track comes round.
            let run = every.map_or(left, |every| left.min((every - at) as usize));
            let before = usize::try_from(-at).unwrap_or(0).min(run);
            let want = out.len() + run;
            out.resize(out.len() + before, [0.0; 2]);
            if let Ok(at) = usize::try_from(at + before as i64) {
                self.read(at, at + run - before, &mut out, |s| s);
            }
            out.resize(want, [0.0; 2]);
        }
        out
    }

    /// Both sides as one, from `from` to `to` into `out`, empty when the range is backwards or
    /// outside.
    pub fn read_between(&self, from: f64, to: f64, out: &mut Vec<f32>) {
        out.clear();
        self.read(self.index(from), self.index(to), out, middle);
    }

    /// The samples ending at `t`, zero-padded at the start of the track.
    ///
    /// What a seek needs: a window to analyze at the destination, with nothing carried over
    /// from where the playhead was before.
    fn window_ending_at(&self, t: f64, out: &mut Vec<f32>) {
        let end = self.index(t);
        let start = end.saturating_sub(FFT_SIZE);
        let mut have = Vec::new();
        self.read(start, end, &mut have, middle);
        out.clear();
        out.resize(FFT_SIZE - have.len(), 0.0);
        out.extend_from_slice(&have);
    }
}

/// Both sides as one: what is analyzed.
pub(crate) fn middle(s: Stereo) -> f32 {
    f32::midpoint(s[0], s[1])
}

/// How far a sound may be from the times its file gives it before it is put back on them, in
/// seconds. A container rounds a time, and a decoder's is a guess between two.
const STRAY: f64 = 0.04;

/// How far back a sound may go on from and still be one that runs a little long, in seconds. One
/// that goes back farther has started its times over.
const BACK: f64 = 1.0;

/// The longest hole in a sound that is left as silence, in seconds. Past it the times are wrong.
const HOLE: f64 = 4.0 * 3600.0;

/// Where a sound's pieces go by the times its file gives them: a sound that starts after its
/// picture starts that late, and what is missing in the middle is silent and moves nothing after
/// it.
struct Laid {
    rate: f64,
    /// Samples so far.
    len: i64,
    /// What the file's times are out by, once they have started over.
    off: i64,
}

impl Laid {
    fn new(rate: u32) -> Self {
        Self {
            rate: f64::from(rate),
            len: 0,
            off: 0,
        }
    }

    /// How many samples of silence go before the next `len`, which the file has at `at` seconds,
    /// and how many of them come too late and are left out.
    fn next(&mut self, at: Option<f64>, len: usize) -> (usize, usize) {
        let len = i64::try_from(len).unwrap_or(0);
        let far = |seconds: f64| (seconds * self.rate) as i64;
        let due = at.map(|at| (at * self.rate).round() as i64 + self.off);
        let mut away = due.map_or(0, |due| due - self.len);
        if self.len > 0 && away.abs() <= far(STRAY) {
            away = 0;
        } else if away > far(HOLE) || (self.len > 0 && away < -far(BACK)) {
            self.off -= away;
            away = 0;
        }
        let late = (-away).clamp(0, len);
        self.len += away.max(0) + len - late;
        let count = |samples: i64| usize::try_from(samples).unwrap_or(0);
        (count(away), count(late))
    }
}

/// When a decoded piece plays, in seconds of its file, which may be before its start: an encoder
/// begins with some samples of its own, and the file says where the sound does.
fn plays_at(sample: &gst::Sample) -> Option<f64> {
    let pts = sample.buffer()?.pts()?;
    let segment = sample.segment()?.downcast_ref::<gst::ClockTime>()?;
    Some(match segment.to_running_time_full(pts)? {
        gst::Signed::Positive(at) => at.nseconds() as f64 / 1e9,
        gst::Signed::Negative(at) => at.nseconds() as f64 / -1e9,
    })
}

/// Have `pipeline`'s `decodebin` decode no pictures: one leaves it as it is in the file. A film
/// is then read for its sound as fast as the disk gives it.
fn only_sound(pipeline: &gst::Pipeline) {
    let Some(dec) = pipeline.by_name("dec") else {
        return;
    };
    let holds = gst::ElementFactory::factories_with_type(
        gst::ElementFactoryType::DEMUXER,
        gst::Rank::MARGINAL,
    );
    dec.connect("autoplug-continue", false, move |args| {
        let caps = args.get(2).and_then(|v| v.get::<gst::Caps>().ok())?;
        let picture = caps.structure(0).is_some_and(|s| {
            let name = s.name();
            name.starts_with("video/") || name.starts_with("image/")
        });
        // A file's own type is named as a picture's is.
        let picture = picture && !holds.iter().any(|f| f.can_sink_any_caps(&caps));
        Some((!picture).to_value())
    });
}

/// Decode the sound of `path` to `i16`, `channels` of it at `rate`, handing `take` each piece as
/// it comes, from the start of the file with silence where there is none. A file with no sound
/// hands over nothing.
///
/// # Errors
/// It could not be decoded, or what `take` says.
fn pull(
    path: &Path,
    (rate, channels): (u32, usize),
    mut take: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let each = channels * SAMPLE_BYTES;
    let pipeline = file::launch(
        path,
        "decodebin",
        &format!(
            "dec. ! queue ! audioconvert ! audioresample \
             ! audio/x-raw,format=S16LE,channels={channels},rate={rate},layout=interleaved \
             ! appsink name=sink sync=false max-buffers=64"
        ),
    )?;
    super::lead::settle(&pipeline);
    only_sound(&pipeline);
    let sink = pipeline
        .by_name("sink")
        .ok_or("no appsink")?
        .downcast::<gst_app::AppSink>()
        .map_err(|_| "sink is not an appsink".to_string())?;
    // The video pads have to go somewhere or `decodebin` errors with *not-linked*, which
    // is the same trap the transcode falls into — and the same one that lost the audio
    // there by sinking it and never putting it back.
    sink_other_streams(&pipeline, "dec", &sink);
    let bus = pipeline.bus().ok_or("no bus")?;

    pipeline
        .set_state(gst::State::Playing)
        .map_err(|e| format!("decode audio: {e}"))?;

    let mut laid = Laid::new(rate);
    let mut trouble = file::Trouble::new(path);
    let mut failed = None;
    while failed.is_none() {
        while let Some(message) = bus.pop() {
            failed = failed.or(trouble.heard(&message));
        }
        if failed.is_some() {
            break;
        }
        let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(100)) else {
            if sink.is_eos() {
                // Nothing heard, for want of a decoder, is not a file with no sound.
                if laid.len == 0 {
                    failed = bus
                        .iter()
                        .find_map(|m| trouble.heard(&m))
                        .or_else(|| trouble.lacks());
                }
                break;
            }
            continue;
        };
        let Some(buffer) = sample.buffer() else {
            continue;
        };
        let Ok(map) = buffer.map_readable() else {
            continue;
        };
        // S16LE, asked for explicitly in the caps rather than in native order, so this
        // does not quietly depend on the machine.
        let bytes = map.as_slice();
        let whole = bytes.len() - bytes.len() % each;
        let (silence, late) = laid.next(plays_at(&sample), whole / each);
        let quiet = vec![0; silence.min(rate as usize) * each];
        let mut left = silence * each;
        while left > 0 && failed.is_none() {
            let some = left.min(quiet.len());
            failed = take(&quiet[..some]).err();
            left -= some;
        }
        if failed.is_none() {
            failed = take(&bytes[late * each..whole]).err();
        }
    }
    let _ = pipeline.set_state(gst::State::Null);
    failed.map_or(Ok(()), Err)
}

/// How finely [`peaks`] cuts a sound, and the rate it is heard at for it.
const PEAK_RATE: u32 = 8_000;
const PEAKS_PER_SECOND: u32 = 50;

/// The loudest sample of every fiftieth of a second of `path`, 0 to 1, for drawing the shape of
/// a sound. Blocks for as long as reading the file takes, and keeps nothing on the disk.
///
/// # Errors
/// The file could not be decoded.
pub fn peaks(path: &Path) -> Result<Vec<f32>, String> {
    let each = (PEAK_RATE / PEAKS_PER_SECOND) as usize;
    let (mut out, mut loudest, mut heard) = (Vec::new(), 0u16, 0);
    pull(path, (PEAK_RATE, 1), |bytes| {
        for sample in bytes.as_chunks::<SAMPLE_BYTES>().0 {
            loudest = loudest.max(i16::from_le_bytes(*sample).unsigned_abs());
            heard += 1;
            if heard == each {
                out.push(f32::from(loudest) / 32768.0);
                (loudest, heard) = (0, 0);
            }
        }
        Ok(())
    })?;
    Ok(out)
}

/// A crossing placed inside the read that found it.
///
/// `Crossing::at` counts samples since the analyzer started, which is the right thing for the
/// analyzer and the wrong thing for a consumer. This is what a tick wants: seconds after the
/// start of the read, which is exactly `nodes::Event::at`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub band: u8,
    pub down: bool,
    /// Seconds after the moment this read started.
    pub at: f32,
}

/// What one move of the playhead produced.
pub struct Read {
    pub analysis: Analysis,
    /// Empty in the ordinary frame, which is why it costs no allocation there.
    pub crossings: Vec<Placed>,
}

/// An analyzer following something that plays, handed each stretch of it in turn.
pub struct Listener {
    /// For setting band configuration and thresholds.
    pub analyzer: Analyzer,
    /// How many crossings the consumer has taken.
    seen: u64,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            analyzer: Analyzer::new(RATE),
            seen: 0,
        }
    }
}

impl Listener {
    /// One that can find the beat too: the Main Input's.
    pub fn with_beat() -> Self {
        Self {
            analyzer: Analyzer::with_beat(RATE),
            seen: 0,
        }
    }

    /// The one window the sound was put at, with nothing carried over from where it was before.
    pub fn land(&mut self, window: &[f32]) -> Read {
        self.analyzer.reset();
        let analysis = self.analyzer.push(window);
        // Everything the jump's own window produced is dropped: a seek is not a beat. The
        // gates go with it, so a level that is already above its threshold at the
        // destination reports a proper `Down` on the next read rather than leaving an
        // `Up` to arrive later with nothing to close.
        self.seen = analysis.crossings.total;
        self.analyzer.clear_gates();
        Read {
            analysis,
            crossings: Vec::new(),
        }
    }

    /// What played since the last read, every sample of it.
    pub fn follow(&mut self, sound: &[f32]) -> Read {
        // Where the analyzer's sample count stood before this read, so a crossing's absolute
        // position can be turned into an offset inside it.
        let base = self.analyzer.samples_seen();
        let analysis = self.analyzer.push(sound);
        let (edges, _) = analysis.crossings.since(self.seen);
        let crossings = edges
            .map(|c| Placed {
                band: c.band,
                down: c.down,
                at: c.at.saturating_sub(base) as f32 / RATE as f32,
            })
            .collect();
        self.seen = analysis.crossings.total;
        Read {
            analysis,
            crossings,
        }
    }
}

/// A playhead over a track, and the analyzer following it.
///
/// Owns its own `Analyzer` because the exciter's running median is a property of *this*
/// reading of *this* track: two nodes on the same file, at different positions, hear
/// different things.
pub struct Reader {
    track: Arc<Track>,
    listener: Listener,
    /// Where the analysis has reached, in seconds. `None` before the first read.
    at: Option<f64>,
    /// The samples this read is about, kept between frames so a tick allocates nothing.
    scratch: Vec<f32>,
    /// What the last read produced, so the canvas can draw between ticks.
    last: Analysis,
    /// Where the playing has reached: apart from the analysis, which reads where a picture is.
    head: Option<Head>,
}

/// Where a source is, for [`Reader::play`].
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    /// The show's clock, in seconds.
    pub elapsed: f64,
    /// Where in the track, in seconds.
    pub position: f64,
    /// How long before it comes back to its start, in seconds, where it does.
    pub every: Option<f64>,
}

/// Where the playing of a track has reached, and how it was going.
#[derive(Debug, Clone, Copy)]
struct Head {
    elapsed: f64,
    position: f64,
    /// Seconds of the track a second.
    speed: f64,
    /// The last sample played.
    last: Stereo,
}

/// The fastest a source is taken to be playing. Past it, it was put somewhere else.
const FASTEST: f64 = 8.0;

/// The slowest a source is heard at: under it a stopped one would hold one sample.
pub(super) const SLOWEST: f64 = 0.001;

/// The longest between two ticks that is still playing, in seconds. Past it the source was
/// asleep, on a closed tab or behind a stall.
pub(super) const ASLEEP: f64 = 0.5;

/// How many samples a break in the sound is smoothed over, two milliseconds: under it a cut is
/// a click.
const SMOOTH: usize = 96;

/// The longest stretch fed sample by sample before a move counts as a jump.
///
/// A quarter of a second is fifteen frames at 60 Hz: long enough that an ordinary stutter
/// still analyzes every sample it skipped over, short enough that scrubbing across a
/// three-minute clip does not decide to analyze three minutes of audio inside one frame.
pub(super) const CONTINUOUS: f64 = 0.25;

impl Reader {
    pub fn new(track: Arc<Track>) -> Self {
        Self::hearing(track, Listener::default())
    }

    /// One that can find the beat too: the Main Input's.
    pub fn with_beat(track: Arc<Track>) -> Self {
        Self::hearing(track, Listener::with_beat())
    }

    fn hearing(track: Arc<Track>, listener: Listener) -> Self {
        Self {
            listener,
            track,
            at: None,
            scratch: Vec::with_capacity(FFT_SIZE * 2),
            last: Analysis::default(),
            head: None,
        }
    }

    /// The analyzer, for setting band configuration and thresholds.
    pub fn analyzer_mut(&mut self) -> &mut Analyzer {
        &mut self.listener.analyzer
    }

    pub fn track(&self) -> &Arc<Track> {
        &self.track
    }

    /// The most recent analysis, for a scope drawn between reads.
    pub fn last(&self) -> &Analysis {
        &self.last
    }

    /// Play the track from where it was to where it is, over the time that went by, into
    /// `send`.
    ///
    /// The sound of a speed, of a scrub and of playing backwards are this one reading: the
    /// stretch passed over, fitted to its moments. A source put somewhere else plays on from
    /// there as it was going, and a stopped one is silent.
    ///
    /// The patches hear it by `ear`, where it has one.
    pub fn play(&mut self, now: Moment, send: &super::monitor::Send, ear: Option<&Ear>) {
        let ear = ear.filter(|ear| ear.is_read());
        let was = self.head;
        let mut head = Head {
            elapsed: now.elapsed,
            position: now.position,
            speed: was.map_or(1.0, |h| h.speed),
            last: was.map_or([0.0; 2], |h| h.last),
        };
        let heard = !self.track.is_empty() && (send.wanted() || ear.is_some());
        if let Some(was) = was.filter(|_| heard) {
            let gone = now.elapsed - was.elapsed;
            if gone <= 0.0 {
                // The same moment again: a render waiting for a picture.
                return;
            }
            if gone <= ASLEEP {
                let mut moved = now.position - was.position;
                if let Some(every) = now.every.filter(|e| *e > 0.0) {
                    moved -= every * (moved / every).round();
                }
                let speed = moved / gone;
                let put = speed.abs() > FASTEST;
                if !put {
                    head.speed = speed;
                }
                let from = if put {
                    now.position - head.speed * gone
                } else {
                    was.position
                };
                let sound = self.stretched(from, &head, was.elapsed, now.every);
                // Where the sound does not follow on, what is left of the last one falls away
                // under the new.
                let sound = joined(sound, was.last, put || starts(was.speed, head.speed));
                head.last = sound.last().copied().unwrap_or(was.last);
                send.play(grid(was.elapsed), &sound);
                if let Some(ear) = ear {
                    ear.lay(grid(was.elapsed), &sound);
                }
            }
        }
        self.head = Some(head);
    }

    /// The track from `from` at `head`'s speed, for every sample of the clock from `since` to
    /// `head`.
    fn stretched(&self, from: f64, head: &Head, since: f64, every: Option<f64>) -> Vec<Stereo> {
        let rate = f64::from(RATE);
        let (first, end) = (grid(since), grid(head.elapsed));
        let len = usize::try_from(end - first).unwrap_or(0);
        if head.speed.abs() < SLOWEST || len == 0 {
            return vec![[0.0; 2]; len];
        }
        let place =
            |i: usize| (from + ((first + i as i64) as f64 / rate - since) * head.speed) * rate;
        let (a, b) = (place(0), place(len - 1));
        let low = (a.min(b) + 1e-4).floor() as i64 - 1;
        let high = (a.max(b) + 1e-4).floor() as i64 + 3;
        let every = every.map(|e| ((e * rate).round() as i64).max(1));
        let near = self.track.stretch(low, (high - low) as usize, every);
        (0..len)
            .map(|i| {
                let at = place(i) + 1e-4;
                let whole = at.floor();
                let i = (whole as i64 - low) as usize;
                between(&near[i - 1..i + 3], (at - whole) as f32)
            })
            .collect()
    }

    /// Make the next move a jump, however near it lands. For a render's start and a reset,
    /// which must not hear what was playing before them.
    pub fn rewind(&mut self) {
        self.at = None;
        self.head = None;
    }

    /// Move the playhead to `t` and analyze what was passed over.
    ///
    /// A short forward move feeds every sample between where it was and where it is, so the
    /// analysis is continuous and a crossing inside the move is dated by its own sample. A
    /// backwards move or a long one is a **jump**: the analyzer is reset and given one window
    /// at the destination, and no crossing is reported for it, because arriving somewhere is
    /// not the same as something happening there.
    pub fn advance_to(&mut self, t: f64) -> Read {
        let read = self.read_at(t, None);
        self.last = read.analysis;
        read
    }

    /// The same for a track that starts again at its end, where going round is playing on: a beat
    /// is counted through it. A jump has the beat looked for in the `lead` seconds before it.
    pub fn advance_round(&mut self, t: f64, lead: f64) -> Read {
        let read = self.read_at(t, Some(lead));
        self.last = read.analysis;
        read
    }

    fn read_at(&mut self, t: f64, round: Option<f64>) -> Read {
        if self.track.is_empty() {
            return Read {
                analysis: Analysis::default(),
                crossings: Vec::new(),
            };
        }
        let previous = self.at;
        self.at = Some(t);
        if let (Some(was), true) = (previous, round.is_some())
            && t < was
            && self.track.duration() - was + t <= CONTINUOUS
        {
            let (from, to, end) = (self.track.index(was), self.track.index(t), self.track.len);
            self.scratch.clear();
            self.track.read(from, end, &mut self.scratch, middle);
            self.track.read(0, to, &mut self.scratch, middle);
            return self.listener.follow(&self.scratch);
        }
        let jumped = match previous {
            None => true,
            Some(was) => t < was || t - was > CONTINUOUS,
        };

        if jumped {
            self.track.window_ending_at(t, &mut self.scratch);
            let mut read = self.listener.land(&self.scratch);
            let lead = (round.unwrap_or(0.0) * f64::from(RATE)) as usize;
            if lead > 0 && self.listener.analyzer.seeks_beat() {
                let (to, len) = (self.track.index(t) as i64, self.track.len as i64);
                let before = self.track.stretch(to - lead as i64, lead, Some(len));
                let before: Vec<f32> = before.into_iter().map(middle).collect();
                read.analysis.beat = self.listener.analyzer.find_beat(&before);
            }
            return read;
        }
        // Exclusive of where we were, so no sample is analyzed twice.
        let was = previous.expect("only a first read has no previous, and that jumped");
        self.track.read_between(was, t, &mut self.scratch);
        self.listener.follow(&self.scratch)
    }
}

/// Whether a source stopped or started between two speeds.
fn starts(was: f64, is: f64) -> bool {
    (was.abs() < SLOWEST) != (is.abs() < SLOWEST)
}

/// `sound` after a sample of `last`, eased from it over [`SMOOTH`] samples where it is a break.
pub(super) fn joined(mut sound: Vec<Stereo>, last: Stereo, broken: bool) -> Vec<Stereo> {
    let Some(first) = sound.first().copied().filter(|_| broken) else {
        return sound;
    };
    let step = [last[0] - first[0], last[1] - first[1]];
    for (i, s) in sound.iter_mut().take(SMOOTH).enumerate() {
        let left = 1.0 - (i + 1) as f32 / SMOOTH as f32;
        s[0] += step[0] * left;
        s[1] += step[1] * left;
    }
    sound
}

/// The sound `t` of the way from the second of four samples to the third, along the curve
/// through them. A sample itself where `t` is next to nothing, so a track played as it is comes
/// out as it is.
pub(super) fn between(near: &[Stereo], t: f32) -> Stereo {
    std::array::from_fn(|side| {
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| near[i][side]);
        if t < 0.001 {
            return b;
        }
        let slope = (c - a) * 0.5;
        let bend = a - 2.5 * b + 2.0 * c - 0.5 * d;
        let turn = (d - a) * 0.5 + 1.5 * (b - c);
        ((turn * t + bend) * t + slope) * t + b
    })
}

/// Everything that is not audio goes to a `fakesink`, or `decodebin` errors with *not-linked*.
///
/// A file whose streams are all out with no audio among them ends `sink` at once, since
/// nothing will ever be linked to it and it would otherwise wait for a first sample for ever.
fn sink_other_streams(pipeline: &gst::Pipeline, decodebin: &str, sink: &gst_app::AppSink) {
    let Some(dec) = pipeline.by_name(decodebin) else {
        return;
    };
    let heard = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sink = sink.clone();
    let any_audio = Arc::clone(&heard);
    dec.connect_no_more_pads(move |_| {
        if !any_audio.load(std::sync::atomic::Ordering::Relaxed)
            && let Some(pad) = sink.static_pad("sink")
        {
            pad.send_event(gst::event::Eos::new());
        }
    });
    // Held weakly: the pipeline holds `dec`, and `dec` this.
    let pipeline = pipeline.downgrade();
    dec.connect_pad_added(move |_, pad| {
        let is_audio = pad
            .current_caps()
            .and_then(|c| c.structure(0).map(|s| s.name().starts_with("audio/")))
            .unwrap_or(false);
        if is_audio {
            heard.store(true, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        if pad.is_linked() {
            return;
        }
        if let Some(pipeline) = pipeline.upgrade() {
            crate::video::drain(&pipeline, pad);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pieces of 480 samples at 48000 a second, each at the time the file gives it, and where each
    /// lands: the samples of silence before it and those of it left out.
    #[test]
    fn a_piece_is_laid_where_its_file_has_it() {
        let laid = |times: &[f64]| -> Vec<(usize, usize)> {
            let mut laid = Laid::new(48_000);
            times.iter().map(|at| laid.next(Some(*at), 480)).collect()
        };
        assert_eq!(laid(&[0.0, 0.01, 0.02]), [(0, 0); 3]);
        assert_eq!(laid(&[1.5, 1.51]), [(72_000, 0), (0, 0)], "it starts late");
        assert_eq!(
            laid(&[-0.015, -0.005, 0.005]),
            [(0, 480), (0, 240), (0, 0)],
            "what is before the start is not in it"
        );
        assert_eq!(laid(&[0.0, 0.014, 0.017]), [(0, 0); 3], "rounded times");
        assert_eq!(
            laid(&[0.0, 0.11, 0.12]),
            [(0, 0), (4800, 0), (0, 0)],
            "a hole"
        );
        // 60 ms behind: it has run long, and gives that up.
        assert_eq!(
            laid(&[0.0, 0.01, 0.02, 0.03, 0.04, 0.05, 0.06, 0.01]),
            [&[(0, 0); 7][..], &[(0, 480)]].concat()
        );
        // Times that start over go on from where it is, and so does what follows them.
        let mut again = Laid::new(48_000);
        for i in 0..200 {
            assert_eq!(again.next(Some(f64::from(i) * 0.01), 480), (0, 0));
        }
        for i in 0..200 {
            assert_eq!(again.next(Some(f64::from(i) * 0.01), 480), (0, 0));
        }
        assert_eq!(again.next(Some(2.1), 480), (4800, 0));
        assert_eq!(again.next(Some(1e9), 480), (0, 0), "no such hole");
        assert_eq!(again.next(None, 480), (0, 0));
    }

    fn tone(hz: f32, seconds: f64) -> Track {
        let n = (seconds * f64::from(RATE)) as usize;
        Track::from_samples(
            (0..n)
                .map(|i| {
                    let t = i as f32 / RATE as f32;
                    (2.0 * std::f32::consts::PI * hz * t).sin()
                })
                .collect(),
        )
    }

    #[test]
    fn a_track_knows_how_long_it_is_and_what_is_where() {
        let t = tone(100.0, 2.0);
        assert!((t.duration() - 2.0).abs() < 1e-6);
        let mut out = Vec::new();
        t.read_between(0.5, 1.0, &mut out);
        assert_eq!(out.len(), RATE as usize / 2);
        t.read_between(1.0, 0.5, &mut out);
        assert!(out.is_empty(), "backwards is empty");
        t.read_between(5.0, 6.0, &mut out);
        assert!(out.is_empty(), "and so is past the end");
    }

    /// What is held whole is there or is not: a file that has less than it had is no short sound.
    #[test]
    fn a_track_that_cannot_be_read_says_so() {
        let path = std::env::temp_dir().join(format!("supersilvia-short-{}", std::process::id()));
        std::fs::write(&path, [0; 400]).unwrap();
        let track = Track::open(&path).unwrap();
        assert_eq!(track.middles(1000).unwrap().len(), 100);
        std::fs::write(&path, [0; 40]).unwrap();
        assert!(track.middles(1000).is_err());
        assert_eq!(track.stretch(0, 100, None), [[0.0; 2]; 100]);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_window_at_the_start_is_padded_rather_than_short() {
        let t = tone(100.0, 2.0);
        let mut w = Vec::new();
        t.window_ending_at(0.0, &mut w);
        assert_eq!(w.len(), FFT_SIZE);
        assert!(w.iter().all(|s| *s == 0.0), "before the start is silence");

        t.window_ending_at(1.0, &mut w);
        assert!(w.iter().any(|s| s.abs() > 0.5), "and inside it is the tone");
    }

    #[test]
    fn reading_forward_analyzes_every_sample_it_passed_over() {
        let mut r = Reader::new(Arc::new(tone(100.0, 2.0)));
        r.advance_to(0.5);
        let before = r.listener.analyzer.samples_seen();
        // A sixtieth of a second later.
        r.advance_to(0.5 + 1.0 / 60.0);
        let moved = r.listener.analyzer.samples_seen() - before;
        assert!(
            (moved as i64 - 800).abs() < 8,
            "a frame of audio is 800 samples at 48 kHz: {moved}"
        );
    }

    #[test]
    fn a_jump_resets_rather_than_analyzing_everything_between() {
        let mut r = Reader::new(Arc::new(tone(100.0, 120.0)));
        r.advance_to(1.0);
        let before = r.listener.analyzer.samples_seen();
        // Sixty seconds forward: nearly three million samples, which a frame may not spend.
        r.advance_to(61.0);
        let moved = r.listener.analyzer.samples_seen() - before;
        assert!(
            moved <= FFT_SIZE as u64,
            "a jump analyzes one window, not the minute it skipped: {moved}"
        );
    }

    #[test]
    fn what_follows_a_rewind_is_the_same_whatever_was_playing() {
        let track = Arc::new(tone(97.0, 10.0));
        let film = |before: &[f64]| {
            let mut r = Reader::new(Arc::clone(&track));
            r.analyzer_mut().thresholds[0] = 0.05;
            for t in before {
                r.advance_to(*t);
            }
            r.rewind();
            (0..30)
                .map(|i| {
                    let read = r.advance_to(f64::from(i) / 60.0);
                    let a = read.analysis;
                    (
                        (a.rms, a.bands, a.spectrum),
                        (a.raw_spectrum, a.waveform),
                        read.crossings,
                    )
                })
                .collect::<Vec<_>>()
        };
        let fresh = film(&[]);
        assert!(fresh.iter().any(|f| !f.2.is_empty()), "the band fires");
        // Just before the start, inside the reach of a continuous move; and far into the track,
        // on a step that leaves a hop part filled.
        assert_eq!(film(&[0.0]), fresh);
        assert_eq!(film(&[3.0, 3.0131, 3.0333]), fresh);
    }

    #[test]
    fn a_jump_reports_no_crossing_but_leaves_the_gates_honest() {
        let mut r = Reader::new(Arc::new(tone(100.0, 10.0)));
        r.analyzer_mut().thresholds[0] = 0.05;
        r.analyzer_mut().debounce = std::time::Duration::ZERO;
        let first = r.advance_to(1.0);
        assert!(
            first.crossings.is_empty(),
            "the first read is a jump: {:?}",
            first.crossings
        );

        // Reading on from there does report them.
        let mut fired = Vec::new();
        let mut t = 1.0;
        for _ in 0..20 {
            t += 1.0 / 60.0;
            fired.extend(r.advance_to(t).crossings);
        }
        assert!(
            !fired.is_empty(),
            "the gate the jump closed has to open again on the next read, or a later fall \
             would deliver an up that nothing opened"
        );
        assert!(
            fired.iter().all(|c| (0.0..=1.0 / 60.0).contains(&c.at)),
            "and every one is placed inside the read that found it: {fired:?}"
        );
    }

    #[test]
    fn a_silent_track_is_not_an_error() {
        let mut r = Reader::new(Arc::new(Track::default()));
        let read = r.advance_to(1.0);
        assert_eq!(read.analysis.bands, [0.0; super::super::BANDS]);
        assert!(read.crossings.is_empty());
    }

    /// A reader playing onto a tape: what is heard at each place it is put, a tick apart.
    fn played(track: Track, tick: f64, every: Option<f64>, at: &[f64]) -> Vec<Stereo> {
        use crate::audio::monitor::{Monitor, Source};
        use crate::audio::tape::{Takes, Tape};
        let monitor = Monitor::alone();
        let tape = monitor.listen(Tape::new(Takes::Main, 0.0, 0.0));
        let send = monitor.open(Source::Main);
        let mut reader = Reader::new(Arc::new(track));
        for (i, position) in at.iter().enumerate() {
            let now = Moment {
                elapsed: i as f64 * tick,
                position: *position,
                every,
            };
            reader.play(now, &send, None);
        }
        tape.rest((at.len() - 1) as f64 * tick)
    }

    /// A track whose every sample says which it is.
    fn counted(len: usize) -> Track {
        Track::from_stereo(
            (0..len)
                .map(|i| [i as f32 * 1e-5, -(i as f32) * 1e-5])
                .collect(),
        )
    }

    /// Played as it is, a track comes out as it is, each side, whatever the tick: no sample
    /// twice and none left out where a tick is not a whole number of them.
    #[test]
    fn a_track_at_its_own_speed_is_played_sample_for_sample() {
        for fps in [30.0, 29.97, 60.0, 74.3] {
            let at: Vec<f64> = (0..40).map(|i| f64::from(i) / fps).collect();
            let out = played(counted(80_000), 1.0 / fps, None, &at);
            assert_eq!(out.len() as i64, grid(39.0 / fps));
            for (i, s) in out.iter().enumerate() {
                let want = i as f32 * 1e-5;
                assert!(
                    (s[0] - want).abs() < 1e-6 && (s[1] + want).abs() < 1e-6,
                    "{fps}: {i}"
                );
            }
        }
    }

    /// Twice as fast is every other sample, and backwards is backwards.
    #[test]
    fn speed_and_direction_are_heard() {
        let tick = 1.0 / 50.0;
        let at: Vec<f64> = (0..10).map(|i| f64::from(i) * tick * 2.0).collect();
        let out = played(counted(60_000), tick, None, &at);
        assert!(
            (out[1000][0] - 2000.0 * 1e-5).abs() < 1e-5,
            "{:?}",
            out[1000]
        );
        let at: Vec<f64> = (0..10).map(|i| 0.5 - f64::from(i) * tick).collect();
        let out = played(counted(60_000), tick, None, &at);
        assert!(
            (out[1000][0] - 23_000.0 * 1e-5).abs() < 1e-5,
            "{:?}",
            out[1000]
        );
    }

    /// A loop goes round without a break, a stop is silence, and a jump lands and plays on,
    /// eased in rather than clicked.
    #[test]
    fn a_loop_a_stop_and_a_jump() {
        let tick = 1.0 / 50.0;
        // A second long, come round to its start on the sixth tick.
        let at: Vec<f64> = (0..10)
            .map(|i| (0.9 + f64::from(i) * tick).rem_euclid(1.0))
            .collect();
        let out = played(counted(48_000), tick, Some(1.0), &at);
        for (i, s) in out.iter().enumerate() {
            let want = ((43_200 + i) % 48_000) as f32 * 1e-5;
            assert!((s[0] - want).abs() < 1e-5, "{i}: {s:?} for {want}");
        }

        let mut at = vec![0.1, 0.1 + tick, 0.1 + tick, 0.1 + tick];
        let out = played(counted(96_000), tick, None, &at);
        assert!(out[960][0] > 0.05, "it falls away: {:?}", out[960]);
        assert_eq!(out[960 + SMOOTH..], vec![[0.0; 2]; 1920 - SMOOTH]);

        at = vec![0.1, 0.1 + tick, 1.5, 1.5 + tick];
        let out = played(counted(96_000), tick, None, &at);
        let step = (out[960][0] - out[959][0]).abs();
        assert!(step < 0.02, "a cut is no click: {step}");
        let landed = (1.5 * 48_000.0 - 960.0 + 500.0) * 1e-5;
        assert!((out[1460][0] - landed).abs() < 1e-4, "{:?}", out[1460]);
    }
}
