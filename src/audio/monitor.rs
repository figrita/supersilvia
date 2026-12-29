// SPDX-License-Identifier: AGPL-3.0-or-later

//! Hearing what is being analyzed.
//!
//! **A `video` node makes no sound without this.** The transcoded cache is a picture format,
//! and its soundtrack is decoded for the analyzer. This plays that decode, on the output
//! device and onto the [`Tape`] of any file being made.
//!
//! **What is played is the track between where a source was and where it is** ([`Reader::play`]
//! in [`super::track`]), fitted to the time that went by. So speed, direction and scrubbing need
//! nothing of their own:
//!
//! - at 2x the tick reads two seconds of sound a second and plays them in one, so it pitches up
//!   like tape;
//! - a negative speed plays backwards;
//! - dragging `position` plays what is dragged over, which is the sound of scrubbing tape;
//! - a jump lands and plays on, so a cut sounds like a cut.
//!
//! [`Reader::play`]: super::track::Reader::play
//!
//! One device, opened once, shared by every source that asks. A source that is silent never
//! opens it, so a graph with the monitor off costs nothing.
//!
//! **A device that is not there is tried again**, every [`AGAIN`] while something is to be heard, and
//! so is one that goes: it says it is gone, or it asks for nothing any more, which is all there is to
//! hear of a sound server that stopped. It is opened on a thread of its own, since that takes as long as it
//! takes and a tick waits for nothing.
//!
//! **The device and a file are one mix.** A channel hands the same samples to both, and both hold
//! the sum under full with a [`Limiter`]. It looks a few milliseconds ahead, and the device is
//! that much later for it; a file is not ([`Tape::take`]).
//!
//! **A channel lives exactly as long as its handles.** [`Monitor::open`] adds one to the mix
//! and the last [`Send`] onto it to be dropped — the node's, the capture's, or the clone its
//! audio thread holds, whichever goes last — takes it out again, so a node deleted or a Main
//! Input switched to another source leaves nothing behind for the output callback to walk.

use super::limit::Limiter;
use super::tape::{Stereo, Takes, Tape};
use super::track::RATE;
use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// The most audio a channel will hold before it starts dropping the oldest.
///
/// A quarter of a second. A source pushes a frame's worth at a time and the device takes a
/// few milliseconds at a time, so a healthy channel holds almost nothing; this only bounds
/// what happens when a source runs ahead of the device, and the right thing then is to lose
/// the stale audio rather than the recent audio.
const CAPACITY: usize = 12_000;

/// How long after a device could not be opened it is tried again.
const AGAIN: Duration = Duration::from_secs(2);

/// How long a device asks for nothing before it is taken to be gone.
const GONE: Duration = Duration::from_secs(1);

/// Whose a channel is, which is which files it can be in ([`Takes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A node's.
    Node,
    /// The Main Input's.
    Main,
    /// The editor's own, a file heard before it is imported: in no file.
    Aside,
    /// A timeline's.
    Timeline(crate::graph::NodeId),
}

/// One source's channel into the monitor.
///
/// Dropping the last handle onto a channel removes the channel from the mix.
pub struct Send {
    channel: Arc<Channel>,
    monitor: &'static Monitor,
}

struct Channel {
    /// Which channel it is, to a [`Tape`].
    id: u64,
    source: Source,
    /// Samples waiting to be played, at the device's own rate.
    ///
    /// A mutex rather than a lock-free ring, because a lock-free ring means `unsafe` and
    /// `unsafe` lives in `render/` and nowhere else. The output callback uses `try_lock` and
    /// plays silence rather than waiting, so a contended lock is a click and never a stall.
    /// The frame thread holds it for the length of a `memcpy` once a frame; if that ever
    /// measures as a problem, the answer is a real-time ring crate, not a longer lock.
    samples: Mutex<VecDeque<Stereo>>,
    /// Volume, as bits. Zero means the source is not monitoring and pushes nothing.
    volume: AtomicU32,
    /// Where the resampler has reached between two input samples.
    phase: Mutex<f64>,
    /// The same on the way to a tape, whose rate is not the device's.
    taped: Mutex<f64>,
    /// The sample of the show's clock that follows the last a tick put in it.
    said: AtomicI64,
    /// How many [`Send`]s are onto this channel.
    handles: AtomicUsize,
}

impl Channel {
    fn new(source: Source) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            source,
            samples: Mutex::new(VecDeque::with_capacity(CAPACITY)),
            volume: AtomicU32::new(0.0f32.to_bits()),
            phase: Mutex::new(0.0),
            taped: Mutex::new(0.0),
            said: AtomicI64::new(i64::MIN),
            handles: AtomicUsize::new(1),
        }
    }
}

impl Drop for Send {
    fn drop(&mut self) {
        if self.channel.handles.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.monitor.close(&self.channel);
        }
    }
}

impl Send {
    /// How loud this source plays, 0 to 1. Zero costs nothing: nothing is pushed, and the
    /// device is not opened until something asks to be heard.
    pub fn set_volume(&self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        self.channel
            .volume
            .store(volume.to_bits(), Ordering::Relaxed);
        if volume > 0.0 {
            self.monitor.start();
        }
    }

    /// Be in a file that has what is heard, as loud as it is, without the device: what plays in
    /// stepped time.
    pub fn hear_in_files(&self) {
        let full = 1.0f32.to_bits();
        self.channel.volume.store(full, Ordering::Relaxed);
    }

    /// A second handle onto the same channel, for a source whose samples are produced on a
    /// different thread from the one that sets its volume — a capture callback, say.
    #[must_use]
    pub fn clone_handle(&self) -> Self {
        self.channel.handles.fetch_add(1, Ordering::Relaxed);
        Self {
            channel: Arc::clone(&self.channel),
            monitor: self.monitor,
        }
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.channel.volume.load(Ordering::Relaxed))
    }

    /// Whether anything would hear this now: the speakers or a file.
    pub fn wanted(&self) -> bool {
        self.volume() > 0.0 || self.monitor.tapes().iter().any(|t| self.gain(t) > 0.0)
    }

    /// How loud this is on `tape`.
    fn gain(&self, tape: &Tape) -> f32 {
        match (tape.takes(), self.channel.source) {
            (_, Source::Aside) => 0.0,
            (Takes::Heard, _) => self.volume(),
            (Takes::Main, Source::Main) => 1.0,
            (Takes::Timeline(a), Source::Timeline(b)) if a == b => 1.0,
            (Takes::Main | Takes::Timeline(_), _) => 0.0,
        }
    }

    /// Play a device's next block, recorded at `rate`: now, to the speakers and to any file. Not
    /// to one being rendered, whose clock is not the one the device plays by.
    pub fn push(&self, sound: &[Stereo], rate: u32) {
        let rendering = self.monitor.rendering.load(Ordering::Relaxed);
        for tape in self.monitor.tapes().iter().filter(|_| !rendering) {
            let gain = self.gain(tape);
            if gain > 0.0
                && let Ok(mut phase) = self.channel.taped.lock()
            {
                let mut out = Vec::new();
                resample(sound, rate, RATE, &mut phase, |s| out.push(s));
                tape.follow(self.channel.id, &out, gain);
            }
        }
        self.speak(sound, rate);
    }

    /// Play `sound`, at [`RATE`], from sample `at` of the show's clock. A file being rendered
    /// takes it and the speakers do not, since it is made faster or slower than it plays.
    pub fn play(&self, at: i64, sound: &[Stereo]) {
        for tape in self.monitor.tapes().iter() {
            let gain = self.gain(tape);
            if gain > 0.0 {
                tape.add(at, sound, gain);
            }
        }
        let next = at + sound.len() as i64;
        self.channel.said.store(next, Ordering::Relaxed);
        if !self.monitor.rendering.load(Ordering::Relaxed) {
            self.speak(sound, RATE);
        }
    }

    /// Play `sound` as [`Self::play`] does, from a thread that goes on by itself: a render, whose
    /// clock is not the one it plays by, gets none of it.
    pub fn stream(&self, at: i64, sound: &[Stereo]) {
        // The tapes first. One that a render put there since is not among them, and one it put there
        // before is after the mark it set.
        let tapes = self.monitor.tapes();
        if self.monitor.rendering.load(Ordering::SeqCst) {
            return;
        }
        for tape in tapes.iter() {
            let gain = self.gain(tape);
            if gain > 0.0 {
                tape.add(at, sound, gain);
            }
        }
        self.speak(sound, RATE);
    }

    /// How many samples of [`RATE`] the device has still to play of this, and the most it has asked
    /// for at once. `None` where nothing is playing it.
    pub fn ahead(&self) -> Option<(usize, usize)> {
        if self.volume() <= 0.0 || !self.monitor.is_open() {
            return None;
        }
        let queued = self.channel.samples.lock().map_or(0, |queue| queue.len());
        let ours = f64::from(RATE) / f64::from(self.monitor.rate().max(1));
        let ours = |n: usize| (n as f64 * ours) as usize;
        let asked = self.monitor.asked.load(Ordering::Relaxed);
        Some((ours(queued), ours(asked)))
    }

    /// Queue `sound` for the device. Nothing at all at a volume of zero, so a graph that is not
    /// monitoring touches no lock and opens no device.
    fn speak(&self, sound: &[Stereo], rate: u32) {
        if self.volume() <= 0.0 || sound.is_empty() {
            return;
        }
        let (Ok(mut queue), Ok(mut phase)) =
            (self.channel.samples.lock(), self.channel.phase.lock())
        else {
            return;
        };
        resample(sound, rate, self.monitor.rate(), &mut phase, |s| {
            queue.push_back(s);
        });
        // Oldest first: a source that ran ahead should be caught up with, not waited for.
        while queue.len() > CAPACITY {
            queue.pop_front();
        }
    }
}

/// `sound` at `from` samples a second as `to` of them, one at a time to `each`. `phase` is where
/// between two samples the last block ended, kept so the next goes on from it. A straight line
/// between samples: what is for keeps is at [`RATE`] already and passes through untouched.
fn resample(sound: &[Stereo], from: u32, to: u32, phase: &mut f64, mut each: impl FnMut(Stereo)) {
    let step = f64::from(from) / f64::from(to.max(1));
    let mut at = *phase;
    while at < sound.len() as f64 {
        let i = at as usize;
        let frac = (at - i as f64) as f32;
        let a = sound[i];
        let b = *sound.get(i + 1).unwrap_or(&a);
        each([a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac]);
        at += step;
    }
    *phase = at - sound.len() as f64;
}

/// A file listening. Dropping it takes the file out of the mix.
pub struct Listening {
    tape: Arc<Tape>,
    monitor: &'static Monitor,
}

impl std::ops::Deref for Listening {
    type Target = Tape;
    fn deref(&self) -> &Tape {
        &self.tape
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let mut tapes = self
            .monitor
            .tapes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *tapes = tapes
            .iter()
            .filter(|t| !Arc::ptr_eq(t, &self.tape))
            .cloned()
            .collect();
    }
}

/// The output device, and everything monitoring through it.
pub struct Monitor {
    channels: Mutex<Vec<Arc<Channel>>>,
    /// The files being made. Replaced whole, so a source holds no lock while it adds to them.
    tapes: Mutex<Arc<[Arc<Tape>]>>,
    /// A render owns the clock: see [`Send::play`].
    rendering: AtomicBool,
    /// The device may be opened: see [`Monitor::enable`].
    enabled: AtomicBool,
    rate: AtomicU32,
    /// The most samples the device has asked for at once.
    asked: AtomicUsize,
    /// When it last asked, for how many seconds of sound, and how long after that the first of it is
    /// heard, as far as it says.
    plays: Mutex<Option<(Instant, f64, f64)>>,
    /// The device is playing.
    open: AtomicBool,
    /// When it last asked, in milliseconds since `born`.
    asked_at: AtomicU64,
    born: Instant,
    /// Held for its lifetime only: cpal stops the stream on drop.
    stream: Mutex<Option<cpal::Stream>>,
    /// It is being opened.
    trying: AtomicBool,
    /// When it last could not be.
    failed: Mutex<Option<Instant>>,
    error: Mutex<Option<String>>,
}

// The stream is not `Send`, and the monitor is only ever touched from the frame thread and
// the audio callback it owns. `Monitor::shared` hands out `&'static Monitor`, so this is the
// claim that makes a static of it legal.
//
// SAFETY-style note without `unsafe`: rather than assert that, the static holds the monitor
// behind a `OnceLock` created on the frame thread and every method takes `&self`, so nothing
// moves it. The stream lives in a `Mutex` that only `open` and `shutdown` touch.
static MONITOR: OnceLock<Monitor> = OnceLock::new();

impl Monitor {
    /// The one monitor. Opening the device is deferred until something actually monitors.
    pub fn shared() -> &'static Monitor {
        MONITOR.get_or_init(Monitor::new)
    }

    /// A monitor of a test's own, so nothing else is in its mix.
    #[cfg(test)]
    pub fn alone() -> &'static Monitor {
        Box::leak(Box::new(Monitor::new()))
    }

    /// A monitor with no channels and no device.
    fn new() -> Self {
        Monitor {
            channels: Mutex::new(Vec::new()),
            tapes: Mutex::new(Arc::new([])),
            rendering: AtomicBool::new(false),
            enabled: AtomicBool::new(false),
            rate: AtomicU32::new(48_000),
            asked: AtomicUsize::new(0),
            plays: Mutex::new(None),
            open: AtomicBool::new(false),
            asked_at: AtomicU64::new(0),
            born: Instant::now(),
            stream: Mutex::new(None),
            trying: AtomicBool::new(false),
            failed: Mutex::new(None),
            error: Mutex::new(None),
        }
    }

    /// The device's sample rate, which is what `Send::push` resamples to.
    pub fn rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed)
    }

    /// Whether the device is there and playing.
    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Relaxed)
    }

    /// How many seconds ago what is heard now was taken out of a channel. `None` with no device.
    pub fn behind(&self) -> Option<f64> {
        if !self.is_open() {
            return None;
        }
        let (at, long, late) = (*self.plays.lock().ok()?)?;
        let held = Limiter::new(self.rate()).ahead() as f64 / f64::from(self.rate());
        Some(long + late + held - at.elapsed().as_secs_f64())
    }

    /// The sample of the show's clock that is heard now, of what a tick puts into a channel of this
    /// source: `None` where nothing of it is heard.
    pub fn hears(&self, source: Source) -> Option<f64> {
        let behind = self.behind()? * f64::from(RATE);
        let ours = f64::from(RATE) / f64::from(self.rate().max(1));
        let channels = self.channels.lock().ok()?;
        channels.iter().find_map(|channel| {
            let said = channel.said.load(Ordering::Relaxed);
            let volume = f32::from_bits(channel.volume.load(Ordering::Relaxed));
            if channel.source != source || said == i64::MIN || volume <= 0.0 {
                return None;
            }
            let queued = channel.samples.lock().ok()?.len() as f64 * ours;
            Some(said as f64 - queued - behind)
        })
    }

    /// The device asked for `n` samples of a rate of its own, the first of which it plays `late`
    /// seconds from now.
    fn asked_for(&self, n: usize, late: f64) {
        // Whoever reads it holds it for as long as that takes, and the next one says it again.
        if let Ok(mut plays) = self.plays.try_lock() {
            let long = n as f64 / f64::from(self.rate().max(1));
            *plays = Some((Instant::now(), long, late));
        }
    }

    /// Whether a render owns the clock.
    pub fn is_rendering(&self) -> bool {
        self.rendering.load(Ordering::SeqCst)
    }

    /// What is wrong with the device, for a node's status line.
    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }

    /// Let the device be opened by whatever is heard first. The program says so as it starts, and
    /// without that nothing makes a sound: a timeline is heard from the moment it is in front, and
    /// a test puts one there.
    pub fn enable(&self) {
        self.enabled.store(true, Ordering::Relaxed);
    }

    /// Whether a render owns the clock, which silences what plays by it.
    pub fn set_rendering(&self, on: bool) {
        self.rendering.store(on, Ordering::SeqCst);
    }

    /// A file that listens from now on.
    pub fn listen(&'static self, tape: Tape) -> Listening {
        let tape = Arc::new(tape);
        let mut tapes = self.tapes.lock().unwrap_or_else(PoisonError::into_inner);
        *tapes = tapes.iter().cloned().chain([Arc::clone(&tape)]).collect();
        Listening {
            tape,
            monitor: self,
        }
    }

    fn tapes(&self) -> Arc<[Arc<Tape>]> {
        Arc::clone(&self.tapes.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// A new channel, opening the device on the first one.
    pub fn open(&'static self, source: Source) -> Send {
        let channel = Arc::new(Channel::new(source));
        if let Ok(mut channels) = self.channels.lock() {
            channels.push(Arc::clone(&channel));
        }
        // Deliberately not opened here. A node that exists is not a node that is monitoring,
        // and taking the output device from whatever else is using it because a graph was
        // loaded would be rude.
        Send {
            channel,
            monitor: self,
        }
    }

    /// Take a channel out of the mix: its last handle has gone.
    fn close(&self, channel: &Arc<Channel>) {
        if let Ok(mut channels) = self.channels.lock() {
            channels.retain(|live| !Arc::ptr_eq(live, channel));
        }
    }

    /// Mix every live channel into `speakers`' next buffer: what the output callback does. Returns
    /// how many channels it walked.
    fn mix(&self, out: &mut [f32], speakers: &mut Speakers) -> usize {
        let asked = out.len().div_ceil(speakers.channels);
        self.asked.fetch_max(asked, Ordering::Relaxed);
        let Ok(sources) = self.channels.lock() else {
            out.fill(0.0);
            return 0;
        };
        speakers.fill(out, &sources);
        sources.len()
    }

    /// Open the device if it is not open. Idempotent, and it waits for nothing.
    fn start(&'static self) {
        if !self.enabled.load(Ordering::Relaxed) || !self.is_due(Instant::now()) {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("speakers".into())
            .spawn(move || {
                // One that went is let go of before there is another.
                let mut slot = self.stream.lock().unwrap_or_else(PoisonError::into_inner);
                *slot = None;
                match self.build() {
                    Ok((stream, rate)) => {
                        *slot = Some(stream);
                        self.opened(rate, Instant::now());
                    }
                    Err(e) => self.failed(e, Instant::now()),
                }
            });
        if let Err(e) = spawned {
            self.failed(e.to_string(), Instant::now());
        }
    }

    /// Whether to open the device at `now`. One that is told so says how it went, with
    /// [`Self::opened`] or [`Self::failed`].
    fn is_due(&self, now: Instant) -> bool {
        if self.trying.load(Ordering::Relaxed) {
            return false;
        }
        if self.is_open() {
            let last = Duration::from_millis(self.asked_at.load(Ordering::Relaxed));
            if now.saturating_duration_since(self.born + last) < GONE {
                return false;
            }
            self.lost("the device stopped".into());
        }
        let failed = *self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        failed.is_none_or(|at| now.saturating_duration_since(at) >= AGAIN)
            && !self.trying.swap(true, Ordering::AcqRel)
    }

    /// The device asked for samples.
    fn asked_at(&self, now: Instant) {
        let since = now.saturating_duration_since(self.born).as_millis();
        self.asked_at.store(since as u64, Ordering::Relaxed);
    }

    fn opened(&self, rate: u32, now: Instant) {
        self.asked_at(now);
        self.rate.store(rate, Ordering::Relaxed);
        self.say(None);
        // What waited for it is late by now.
        for channel in self.channels.lock().iter().flat_map(|all| all.iter()) {
            if let Ok(mut queue) = channel.samples.lock() {
                queue.clear();
            }
        }
        self.open.store(true, Ordering::Relaxed);
        self.trying.store(false, Ordering::Release);
    }

    fn failed(&self, why: String, now: Instant) {
        self.say(Some(why));
        *self.failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
        self.trying.store(false, Ordering::Release);
    }

    /// The device that was playing is gone.
    fn lost(&self, why: String) {
        self.say(Some(why));
        *self.failed.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.open.store(false, Ordering::Relaxed);
    }

    fn say(&self, error: Option<String>) {
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = error;
    }

    fn build(&'static self) -> Result<(cpal::Stream, u32), String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no audio output device".to_string())?;
        let name = device
            .description()
            .map_or_else(|_| "unnamed".to_string(), |d| d.to_string());
        let supported = device
            .default_output_config()
            .map_err(|e| format!("{name}: {e}"))?;
        let rate = supported.sample_rate();
        let channels = usize::from(supported.channels()).max(1);
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        let mut speakers = Speakers::new(rate, channels);
        let mut mix = move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
            self.asked_at(Instant::now());
            let at = info.timestamp();
            let late = at.playback.duration_since(at.callback);
            self.asked_for(out.len() / channels, late.as_secs_f64());
            self.mix(out, &mut speakers);
        };

        let err = move |e: cpal::Error| {
            use cpal::ErrorKind::{DeviceNotAvailable, StreamInvalidated};
            log::error!("audio output: {e}");
            if matches!(e.kind(), DeviceNotAvailable | StreamInvalidated) {
                self.lost(e.to_string());
            }
        };
        let stream = match format {
            cpal::SampleFormat::F32 => device.build_output_stream(
                config,
                move |data: &mut [f32], info: &_| mix(data, info),
                err,
                None,
            ),
            cpal::SampleFormat::I16 => {
                let mut buf: Vec<f32> = Vec::new();
                device.build_output_stream(
                    config,
                    move |data: &mut [i16], info: &_| {
                        buf.resize(data.len(), 0.0);
                        mix(&mut buf, info);
                        for (out, v) in data.iter_mut().zip(&buf) {
                            *out = (v * 32767.0) as i16;
                        }
                    },
                    err,
                    None,
                )
            }
            other => return Err(format!("{name}: unsupported sample format {other:?}")),
        }
        .map_err(|e| format!("{name}: {e}"))?;
        stream.play().map_err(|e| format!("{name}: {e}"))?;
        Ok((stream, rate))
    }
}

/// The device's end of the mix: what its callback keeps from one buffer to the next.
///
/// Separated from the callback so it can be tested: the callback needs a device, and what is
/// worth checking is the arithmetic.
struct Speakers {
    /// How many the device has.
    channels: usize,
    /// The sum of the sources for one buffer. As long as a channel holds from the start, which is
    /// longer than any device asks for, so the callback does not allocate.
    sum: Vec<Stereo>,
    limit: Limiter,
}

impl Speakers {
    fn new(rate: u32, channels: usize) -> Self {
        Self {
            channels: channels.max(1),
            sum: Vec::with_capacity(CAPACITY),
            limit: Limiter::new(rate),
        }
    }

    /// Sum every source, hold it under full, and lay it over the device's channels.
    fn fill(&mut self, out: &mut [f32], sources: &[Arc<Channel>]) {
        self.sum.clear();
        self.sum.resize(out.len().div_ceil(self.channels), [0.0; 2]);
        for source in sources {
            let volume = f32::from_bits(source.volume.load(Ordering::Relaxed));
            if volume <= 0.0 {
                continue;
            }
            // Never waits: a contended channel is silent for one callback, which is a click,
            // where waiting would be a gap in everybody's audio.
            let Ok(mut queue) = source.samples.try_lock() else {
                continue;
            };
            let there = queue.len().min(self.sum.len());
            for (sum, sample) in self.sum.iter_mut().zip(queue.drain(..there)) {
                sum[0] += sample[0] * volume;
                sum[1] += sample[1] * volume;
            }
        }
        for (frame, sum) in out.chunks_mut(self.channels).zip(&self.sum) {
            let sample = self.limit.next(*sum);
            // Left and right by turns over however many the device has, and both on one.
            if let [only] = frame {
                *only = f32::midpoint(sample[0], sample[1]);
                continue;
            }
            for (slot, side) in frame.iter_mut().zip(sample.into_iter().cycle()) {
                *slot = side;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A monitor of the test's own, so no other test's channels are counted in it. The
    /// device is never opened in a test: nothing here sets a volume above zero through
    /// `Send::set_volume`, which is the one thing that opens it.
    fn fresh() -> &'static Monitor {
        Box::leak(Box::new(Monitor::new()))
    }

    /// A channel of a monitor of its own, at full volume.
    fn channel() -> Send {
        let send = fresh().open(Source::Node);
        send.channel
            .volume
            .store(1.0f32.to_bits(), Ordering::Relaxed);
        send
    }

    fn loaded(volume: f32, samples: &[f32]) -> Arc<Channel> {
        let channel = Channel::new(Source::Node);
        *channel.samples.lock().unwrap() = samples.iter().map(|s| [*s; 2]).collect();
        channel.volume.store(volume.to_bits(), Ordering::Relaxed);
        Arc::new(channel)
    }

    /// What `sources` sound like on a device of `channels`, `len` samples of it from the first.
    fn spoken(sources: &[Arc<Channel>], channels: usize, len: usize) -> Vec<f32> {
        let mut speakers = Speakers::new(RATE, channels);
        let late = speakers.limit.ahead() * channels;
        let mut out = vec![9.0; late + len];
        speakers.fill(&mut out, sources);
        out.split_off(late)
    }

    fn live(monitor: &Monitor) -> usize {
        monitor.channels.lock().unwrap().len()
    }

    /// A device that is not there is tried again, but not at every tick, and by one at a time. What
    /// waited for it is not played late, and one that goes is tried for at once.
    #[test]
    fn a_device_that_is_not_there_is_tried_again() {
        let monitor = fresh();
        let send = monitor.open(Source::Node);
        send.hear_in_files();
        let now = Instant::now();
        assert!(monitor.is_due(now));
        assert!(!monitor.is_due(now), "it is being opened");
        monitor.failed("no device".into(), now);
        assert_eq!(monitor.error().as_deref(), Some("no device"));
        assert!(!monitor.is_due(now + AGAIN / 2));
        assert!(monitor.is_due(now + AGAIN));
        send.speak(&[[0.5; 2]; 100], RATE);
        monitor.opened(44_100, now);
        assert!(monitor.is_open() && monitor.error().is_none());
        assert_eq!(send.ahead(), Some((0, 0)));
        assert!(!monitor.is_due(now + GONE / 2));
        // One that says nothing and asks for nothing is gone too.
        assert!(monitor.is_due(now + GONE * 2));
        monitor.opened(44_100, now);
        monitor.asked_at(now + GONE);
        assert!(!monitor.is_due(now + GONE * 3 / 2));
        monitor.lost("unplugged".into());
        assert!(send.ahead().is_none() && monitor.error().is_some());
        assert!(monitor.is_due(now));
    }

    /// What is heard now is what was put in, less what waits, what the device holds and what the limiter
    /// does.
    #[test]
    fn it_knows_what_is_heard_now() {
        let monitor = fresh();
        let send = monitor.open(Source::Main);
        send.hear_in_files();
        assert_eq!(monitor.hears(Source::Main), None, "no device");
        monitor.opened(RATE, Instant::now());
        assert_eq!(
            monitor.hears(Source::Main),
            None,
            "which has asked for nothing"
        );
        monitor.asked_for(480, 0.02);
        assert_eq!(monitor.hears(Source::Main), None, "and nothing was put in");
        send.play(10_000, &[[0.1; 2]; 800]);
        let heard = monitor.hears(Source::Main).unwrap();
        let ahead = Limiter::new(RATE).ahead() as f64;
        let still = 10_800.0 - 800.0 - 480.0 - 960.0 - ahead;
        // And as far on as this took.
        assert!((still..still + 2_000.0).contains(&heard), "{heard} {still}");
        assert_eq!(monitor.hears(Source::Node), None);
    }

    /// Every way an owner comes and goes — a `video` node made and deleted, a capture whose
    /// audio thread holds a clone and lets it go on its own thread, a Main Input switching
    /// source — over and over, and the mix is back to what it was, walking only what is live.
    #[test]
    fn owners_that_come_and_go_leave_no_channel_behind() {
        let monitor = fresh();
        let keeper = monitor.open(Source::Node);
        let baseline = live(monitor);
        assert_eq!(baseline, 1);
        let mut main_input: Option<Send> = None;

        for round in 0..500 {
            let node = monitor.open(Source::Node);
            let capture = monitor.open(Source::Node);
            let audio_thread = capture.clone_handle();
            main_input = Some(monitor.open(Source::Node));
            assert_eq!(live(monitor), baseline + 3, "round {round}");

            drop(capture);
            assert_eq!(
                live(monitor),
                baseline + 3,
                "the audio thread's clone keeps it"
            );
            std::thread::spawn(move || drop(audio_thread))
                .join()
                .unwrap();
            assert_eq!(live(monitor), baseline + 2, "round {round}");

            node.channel
                .volume
                .store(1.0f32.to_bits(), Ordering::Relaxed);
            node.push(&[[0.5; 2]; 64], monitor.rate());
            drop(node);
            assert_eq!(live(monitor), baseline + 1, "round {round}");
        }
        main_input = main_input.take().map(|_| monitor.open(Source::Node));
        assert_eq!(live(monitor), baseline + 1);
        drop(main_input);
        assert_eq!(live(monitor), baseline);

        keeper
            .channel
            .volume
            .store(1.0f32.to_bits(), Ordering::Relaxed);
        keeper.push(&[[0.25; 2]; 4], monitor.rate());
        let mut speakers = Speakers::new(RATE, 1);
        let late = speakers.limit.ahead();
        let mut out = vec![0.0f32; late + 8];
        assert_eq!(
            monitor.mix(&mut out, &mut speakers),
            1,
            "the callback walks the keeper alone"
        );
        assert_eq!(
            out[late..late + 4],
            [0.25; 4],
            "the deleted nodes' queued audio is gone with them"
        );
        assert_eq!(out[late + 4..], [0.0; 4]);

        drop(keeper);
        assert_eq!(live(monitor), 0);
        assert_eq!(monitor.mix(&mut out, &mut speakers), 0);
        assert!(out.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn a_mix_scales_by_volume_and_writes_every_channel() {
        let source = loaded(0.5, &[1.0, 1.0, 1.0, 1.0]);
        let out = spoken(&[source], 2, 8);
        assert_eq!(out, [0.5; 8], "both sides, halved");
    }

    #[test]
    fn two_sources_sum_and_the_sum_is_bounded() {
        let a = loaded(1.0, &[0.8; 4]);
        let b = loaded(1.0, &[0.8; 4]);
        let out = spoken(&[a, b], 1, 4);
        assert!(
            out.iter().all(|s| (*s - 0.99).abs() < 1e-5),
            "1.6 is held under full: {out:?}"
        );
    }

    #[test]
    fn a_channel_at_zero_contributes_nothing_and_keeps_its_audio() {
        let quiet = loaded(0.0, &[1.0; 4]);
        let out = spoken(&[Arc::clone(&quiet)], 1, 4);
        assert_eq!(out, [0.0; 4]);
        assert_eq!(
            quiet.samples.lock().unwrap().len(),
            4,
            "a muted source is not a drained one"
        );
    }

    #[test]
    fn a_channel_that_runs_dry_leaves_the_rest_of_the_buffer_silent() {
        let short = loaded(1.0, &[1.0, 1.0]);
        let out = spoken(&[short], 1, 6);
        assert!(out[0] > 0.9 && out[1] > 0.9);
        assert_eq!(out[2..], [0.0; 4]);
    }

    #[test]
    fn a_silent_channel_queues_nothing() {
        let send = channel();
        send.set_volume(0.0);
        send.push(&[[1.0; 2]; 100], 48_000);
        assert_eq!(send.channel.samples.lock().unwrap().len(), 0);
    }

    #[test]
    fn samples_at_the_device_rate_pass_through_one_for_one() {
        let send = channel();
        send.push(&[[0.5; 2]; 480], send.monitor.rate());
        let queued = send.channel.samples.lock().unwrap().len();
        assert!(
            (queued as i64 - 480).abs() <= 1,
            "expected about 480, got {queued}"
        );
    }

    #[test]
    fn a_lower_rate_stretches_and_a_higher_one_compresses() {
        let half = channel();
        let out = half.monitor.rate();
        half.push(&[[0.5; 2]; 480], out / 2);
        let stretched = half.channel.samples.lock().unwrap().len();
        assert!(
            stretched > 900,
            "half rate should roughly double: {stretched}"
        );

        let double = channel();
        double.push(&[[0.5; 2]; 480], out * 2);
        let squashed = double.channel.samples.lock().unwrap().len();
        assert!(
            squashed < 260,
            "double rate should roughly halve: {squashed}"
        );
    }

    #[test]
    fn a_source_that_runs_ahead_loses_the_stale_audio_not_the_recent() {
        let send = channel();
        for i in 0..40 {
            let block = vec![[i as f32; 2]; 1000];
            send.push(&block, send.monitor.rate());
        }
        let queue = send.channel.samples.lock().unwrap();
        assert!(queue.len() <= CAPACITY + 1);
        assert_eq!(
            *queue.back().unwrap(),
            [39.0; 2],
            "the newest audio is what survives"
        );
    }

    /// Pushing across block boundaries has to keep the fractional position, or every block
    /// restarts the interpolation and the output ticks at the block rate.
    #[test]
    fn the_resampler_carries_its_phase_between_pushes() {
        let send = channel();
        let rate = send.monitor.rate() * 3 / 2;
        for _ in 0..10 {
            send.push(&[[0.25; 2]; 300], rate);
        }
        let queued = send.channel.samples.lock().unwrap().len();
        let expected = 10.0 * 300.0 * 2.0 / 3.0;
        assert!(
            (queued as f32 - expected).abs() < 5.0,
            "expected about {expected}, got {queued}"
        );
    }

    /// Left stays left, on a device of two channels or of six, and one channel gets both.
    #[test]
    fn each_side_stays_on_its_side() {
        let source = || {
            let channel = Channel::new(Source::Node);
            channel.samples.lock().unwrap().push_back([0.2, 0.6]);
            channel.volume.store(1.0f32.to_bits(), Ordering::Relaxed);
            [Arc::new(channel)]
        };
        assert_eq!(spoken(&source(), 2, 2), [0.2, 0.6]);
        assert_eq!(spoken(&source(), 6, 6), [0.2, 0.6, 0.2, 0.6, 0.2, 0.6]);
        assert!((spoken(&source(), 1, 1)[0] - 0.4).abs() < 1e-6);
    }

    /// The speakers and a file get one mix, sample for sample; a file of the Main Input has it
    /// at full however far down it is, and nothing else; and the editor's own sound is in none.
    #[test]
    fn a_file_has_what_the_speakers_have() {
        let monitor = fresh();
        let heard = monitor.listen(Tape::new(Takes::Heard, 0.0, 0.0));
        let main = monitor.listen(Tape::new(Takes::Main, 0.0, 0.0));
        let turned = |source, volume: f32| {
            let send = monitor.open(source);
            send.channel
                .volume
                .store(volume.to_bits(), Ordering::Relaxed);
            send
        };
        let sources = [
            turned(Source::Node, 0.5),
            turned(Source::Main, 0.25),
            turned(Source::Aside, 1.0),
        ];
        assert!(sources.iter().all(Send::wanted));
        // Over full in the middle, on one side.
        let sound: Vec<Stereo> = (0..480)
            .map(|i| [if i == 300 { 1.98 } else { i as f32 / 480.0 }, 0.3])
            .collect();
        for source in &sources[..2] {
            source.play(0, &sound);
        }
        sources[2].play(0, &[]);
        let mut speakers = Speakers::new(RATE, 2);
        let late = 2 * speakers.limit.ahead();
        let mut out = vec![0.0f32; 960 + late];
        monitor.mix(&mut out, &mut speakers);
        let file = heard.rest(0.01);
        assert_eq!(file.as_flattened(), &out[late..], "and at its own place");
        let full = main.rest(0.01);
        assert!((full[300][0] - 0.99).abs() < 1e-5, "{:?}", full[300]);
        assert_eq!(full[..60], sound[..60], "the Main Input as it is");
        // The editor's own, which no file has and the speakers do.
        let heard = monitor.listen(Tape::new(Takes::Heard, 0.0, 0.0));
        sources[2].play(0, &sound);
        assert!(heard.rest(0.01).iter().all(|s| *s == [0.0; 2]));
        monitor.mix(&mut out, &mut speakers);
        assert!(out.iter().any(|s| *s > 0.5));

        // A render takes the sound and leaves the speakers alone.
        let heard = monitor.listen(Tape::new(Takes::Heard, 0.0, 0.0));
        monitor.set_rendering(true);
        sources[0].push(&sound, RATE);
        monitor.mix(&mut out, &mut speakers);
        sources[0].play(0, &sound);
        monitor.mix(&mut out, &mut Speakers::new(RATE, 2));
        assert!(out.iter().all(|s| *s == 0.0));
        let rendered = heard.rest(0.01);
        assert_eq!(rendered[20], sound[20].map(|s| s * 0.5), "and no device");

        sources[1].channel.volume.store(0, Ordering::Relaxed);
        assert!(sources[1].wanted(), "a file wants it at no volume");
        drop((heard, main));
        assert!(
            !sources[1].wanted(),
            "and nobody does once the file is done"
        );
    }
}
