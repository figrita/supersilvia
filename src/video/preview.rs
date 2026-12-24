// SPDX-License-Identifier: AGPL-3.0-or-later

//! One file, played as it is: the project tab's preview.
//!
//! It is not [`super::clip::Player`], which jumps to any frame of a clip prepared for that. This
//! plays the file somebody brought in, prepared or not, at its own speed with its own sound, and
//! nothing in the graph hears or sees it. The sound goes out of the monitor, as every node's
//! does. A picture is decoded where every other reader of one has it from (`stills`), and stays.
//!
//! A thread owns the pipeline: opening a file, seeking in it and closing it all wait on the
//! disk, and the frame thread waits on none of them. What it shows is read off a lock held for
//! as long as a copy of a few numbers takes.

use super::png::Image;
use super::{bt709, drain, file, look, stills};
use crate::audio::monitor::{Monitor, Send as Out, Source};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::VideoFrameExt as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// The most pixels a side of the picture shown has: twice the preview's own width.
const SIDE: u32 = 640;

/// The rate the sound is handed to the monitor at.
const RATE: u32 = crate::audio::track::RATE;

/// How loud it plays, of the monitor's whole.
const VOLUME: f32 = 0.8;

/// How often a playing file's place is read.
const STEP: Duration = Duration::from_millis(33);

/// How long a seek may take before the next one is asked for.
const PATIENCE: gst::ClockTime = gst::ClockTime::from_mseconds(1000);

/// What the preview shows now.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    /// The newest picture, and how many there have been, which is what tells a new one.
    pub picture: Option<Arc<Image>>,
    pub pictures: u64,
    /// Where it is and how long it is, in seconds. A length of nothing is a still picture, or a
    /// file that does not say.
    pub at: f64,
    pub length: f64,
    pub playing: bool,
    /// The picture's own size and rate, and the sound's rate and channels, as far as each is
    /// known.
    pub size: Option<(u32, u32)>,
    pub fps: Option<f64>,
    pub sound: Option<(u32, u32)>,
    /// Why it does not play.
    pub error: Option<String>,
}

enum Ask {
    Play(bool),
    /// To this many seconds in.
    Seek(f64),
}

/// A file open to be looked at and listened to. Dropping it stops it.
pub struct Preview {
    asks: Option<Sender<Ask>>,
    shown: Arc<Mutex<Shown>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

/// What the worker and its two sinks share.
#[derive(Clone)]
struct Screen {
    shown: Arc<Mutex<Shown>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Screen {
    fn set(&self, change: impl FnOnce(&mut Shown)) {
        change(&mut self.shown.lock().unwrap_or_else(PoisonError::into_inner));
        (self.wake)();
    }
}

impl Preview {
    /// Open `path` and stop at its first picture. `wake` is called whenever there is something
    /// new to draw.
    pub fn open(path: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let screen = Screen {
            shown: Arc::default(),
            wake: Arc::new(wake),
        };
        let shown = Arc::clone(&screen.shown);
        let (asks, asked) = channel();
        let worker = std::thread::Builder::new()
            .name("preview".into())
            .spawn(move || {
                if let Err(e) = run(&path, &screen, &asked) {
                    screen.set(|s| {
                        s.playing = false;
                        s.error = Some(e);
                    });
                }
            })
            .ok();
        Self {
            asks: Some(asks),
            shown,
            worker,
        }
    }

    pub fn shown(&self) -> Shown {
        self.shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Play, from the start where it has ended, or stop where it is.
    pub fn play(&self, on: bool) {
        self.ask(Ask::Play(on));
    }

    pub fn seek(&self, seconds: f64) {
        self.ask(Ask::Seek(seconds));
    }

    fn ask(&self, ask: Ask) {
        if let Some(asks) = &self.asks {
            let _ = asks.send(ask);
        }
    }

    /// Stop it and wait until its file is closed, which a file has to be on Windows before it is
    /// renamed or deleted.
    pub fn close(mut self) {
        self.asks = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// How large a picture is shown: no larger than [`SIDE`] on either side.
fn within((width, height): (u32, u32)) -> (u32, u32) {
    let scale = (f64::from(SIDE) / f64::from(width.max(height).max(1))).min(1.0);
    let side = |n: u32| ((f64::from(n) * scale).round() as u32).max(1);
    (side(width), side(height))
}

/// A picture file, which has nothing to play.
fn still(path: &Path, screen: &Screen, asked: &Receiver<Ask>) -> Result<(), String> {
    let picture = stills::first(path)?;
    let size = (picture.width(), picture.height());
    let (width, height) = within(size);
    let small = picture.thumbnail_exact(width, height).into_rgba8();
    drop(picture);
    screen.set(|s| {
        s.size = Some(size);
        s.picture = Some(Arc::new(Image {
            width,
            height,
            rgba: small.into_raw(),
        }));
        s.pictures += 1;
    });
    // Until nobody is asking any more.
    asked.iter().for_each(drop);
    Ok(())
}

/// The worker: the pipeline, until nobody is asking any more or it fails.
fn run(path: &Path, screen: &Screen, asked: &Receiver<Ask>) -> Result<(), String> {
    if look::Kind::of(&path.to_string_lossy()) == look::Kind::Picture {
        return still(path, screen, asked);
    }
    let pipeline = file::launch(path, "decodebin", "")?;
    let speaker = Monitor::shared().open(Source::Aside);
    speaker.set_volume(0.0);
    let speaker = Arc::new(speaker);
    branches(&pipeline, screen, &speaker);
    let played = play(&pipeline, path, screen, &speaker, asked);
    let _ = pipeline.set_state(gst::State::Null);
    played
}

fn play(
    pipeline: &gst::Pipeline,
    path: &Path,
    screen: &Screen,
    speaker: &Out,
    asked: &Receiver<Ask>,
) -> Result<(), String> {
    let lacks = file::settle(pipeline, path)?.lacks();
    {
        let shown = screen.shown.lock().unwrap_or_else(PoisonError::into_inner);
        if shown.size.is_none() && shown.sound.is_none() {
            return Err(lacks.unwrap_or_else(|| "nothing in it plays".to_string()));
        }
    }
    let seconds = |t: Option<gst::ClockTime>| t.map(|t| t.nseconds() as f64 / 1e9);
    let length = seconds(pipeline.query_duration()).unwrap_or(0.0);
    let size = file::size(pipeline);
    screen.set(|s| (s.length, s.size) = (length, size.or(s.size)));

    let bus = pipeline.bus().ok_or("no bus")?;
    let mut trouble = file::Trouble::new(path);
    let (mut playing, mut ended) = (false, false);
    loop {
        // Nothing moves while it is stopped, so there is nothing to look at but the asks.
        let first = if playing {
            asked.recv_timeout(STEP)
        } else {
            asked.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let first = match first {
            Ok(ask) => Some(ask),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        // A drag asks for a place a frame, and only the last one is worth going to.
        let (mut to, mut run) = (None, None);
        for ask in first.into_iter().chain(asked.try_iter()) {
            match ask {
                Ask::Play(on) => run = Some(on),
                Ask::Seek(at) => to = Some(at),
            }
        }
        if run == Some(true) && ended && to.is_none() {
            to = Some(0.0);
        }
        if let Some(at) = to {
            let at = at.clamp(0.0, length);
            let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE;
            if pipeline
                .seek_simple(flags, gst::ClockTime::from_nseconds((at * 1e9) as u64))
                .is_ok()
            {
                let _ = pipeline.state(PATIENCE);
                ended = false;
                screen.set(|s| s.at = at);
            }
        }
        if let Some(on) = run
            && on != playing
        {
            playing = on;
            // Silent before it stops, and heard once it goes.
            speaker.set_volume(if on { VOLUME } else { 0.0 });
            let state = if on {
                gst::State::Playing
            } else {
                gst::State::Paused
            };
            pipeline.set_state(state).map_err(|e| e.to_string())?;
            screen.set(|s| s.playing = on);
        }
        while let Some(message) = bus.pop() {
            if let Some(e) = trouble.heard(&message) {
                return Err(e);
            }
            // One from before a seek away from the end is not this end.
            if matches!(message.view(), gst::MessageView::Eos(_)) && playing && to.is_none() {
                (playing, ended) = (false, true);
                speaker.set_volume(0.0);
                let _ = pipeline.set_state(gst::State::Paused);
                screen.set(|s| {
                    s.playing = false;
                    s.at = length;
                });
            }
        }
        if playing && let Some(at) = seconds(pipeline.query_position()) {
            screen.set(|s| s.at = at);
        }
    }
}

/// Give each stream of the file its sink as `decodebin` finds it: the first picture's and the
/// first sound's, and somewhere to go for every other.
fn branches(pipeline: &gst::Pipeline, screen: &Screen, speaker: &Arc<Out>) {
    let Some(dec) = pipeline.by_name("dec") else {
        return;
    };
    let (weak, screen, speaker) = (pipeline.downgrade(), screen.clone(), Arc::clone(speaker));
    dec.connect_pad_added(move |_, pad| {
        let Some(pipeline) = weak.upgrade() else {
            return;
        };
        let caps = pad.current_caps().unwrap_or_else(|| pad.query_caps(None));
        let Some(shape) = caps.structure(0) else {
            return;
        };
        let (seen, heard) = {
            let shown = screen.shown.lock().unwrap_or_else(PoisonError::into_inner);
            (shown.size.is_some(), shown.sound.is_some())
        };
        let number = |key| {
            shape
                .get::<i32>(key)
                .ok()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0)
        };
        let branch = if shape.name().starts_with("video/") && !seen {
            let fps = shape
                .get::<gst::Fraction>("framerate")
                .ok()
                .filter(|r| r.numer() > 0 && r.denom() > 0)
                .map(|r| f64::from(r.numer()) / f64::from(r.denom()));
            let size = file::squared(&caps).unwrap_or_default();
            screen.set(|s| (s.size, s.fps) = (Some(size), fps));
            seeing(&screen, &caps, size)
        } else if shape.name().starts_with("audio/") && !heard {
            screen.set(|s| s.sound = Some((number("rate"), number("channels"))));
            hearing(&speaker)
        } else {
            None
        };
        let Some(branch) = branch else {
            drain(&pipeline, pad);
            return;
        };
        if pipeline.add(&branch).is_ok()
            && let Some(into) = branch.static_pad("sink")
            && pad.link(&into).is_ok()
        {
            let _ = branch.sync_state_with_parent();
        }
    });
}

/// A chain from its description, and the appsink it ends in.
fn chain(description: &str) -> Option<(gst::Bin, gst_app::AppSink)> {
    let bin = gst::parse::bin_from_description(description, true)
        .inspect_err(|e| log::warn!("no preview: {e}"))
        .ok()?;
    let sink = bin.by_name("sink")?.downcast().ok()?;
    Some((bin, sink))
}

/// The picture's branch: upright, no larger than it is drawn, one at a time by the clock.
fn seeing(screen: &Screen, caps: &gst::CapsRef, (width, height): (u32, u32)) -> Option<gst::Bin> {
    let (width, height) = within((width, height));
    let (whole, color) = (file::woven(caps), bt709::chain(caps, width.min(height)));
    let (bin, sink) = chain(&format!(
        "queue ! {whole}{color}videoconvert ! videoscale \
         ! video/x-raw,format=RGBA,width={width},height={height},pixel-aspect-ratio=1/1 \
         ! videoflip video-direction=auto ! appsink name=sink max-buffers=1 drop=true"
    ))?;
    let show = {
        let screen = screen.clone();
        move |sample: gst::Sample| {
            if let Some(image) = image_of(&sample) {
                screen.set(|s| {
                    s.picture = Some(Arc::new(image));
                    s.pictures += 1;
                });
            }
            Ok(gst::FlowSuccess::Ok)
        }
    };
    let first = show.clone();
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_preroll(move |sink| first(sink.pull_preroll().map_err(|_| gst::FlowError::Eos)?))
            .new_sample(move |sink| show(sink.pull_sample().map_err(|_| gst::FlowError::Eos)?))
            .build(),
    );
    Some(bin)
}

fn image_of(sample: &gst::Sample) -> Option<Image> {
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(sample.buffer()?, &info).ok()?;
    let row = info.width() as usize * 4;
    let stride = usize::try_from(*frame.plane_stride().first()?).ok()?;
    let rgba: Vec<u8> = frame
        .plane_data(0)
        .ok()?
        .chunks(stride)
        .take(info.height() as usize)
        .filter_map(|line| line.get(..row))
        .flatten()
        .copied()
        .collect();
    (rgba.len() == row * info.height() as usize).then_some(Image {
        width: info.width(),
        height: info.height(),
        rgba,
    })
}

/// The sound's branch: stereo to the monitor by the clock.
fn hearing(speaker: &Arc<Out>) -> Option<gst::Bin> {
    let (bin, sink) = chain(&format!(
        "queue ! audioconvert ! audioresample \
         ! audio/x-raw,format=S16LE,channels=2,rate={RATE},layout=interleaved \
         ! appsink name=sink max-buffers=8"
    ))?;
    let speaker = Arc::clone(speaker);
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                if let Some(bytes) = sample.buffer().and_then(|b| b.map_readable().ok()) {
                    let sound: Vec<_> = (bytes.as_chunks().0.iter())
                        .map(crate::audio::track::stereo)
                        .collect();
                    speaker.push(&sound, RATE);
                }
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );
    Some(bin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::look::{self, Kind};

    /// One second of a tone: mono, sixteen bits, 8 kHz.
    fn tone(path: &Path) {
        let samples: Vec<u8> = (0..8000)
            .flat_map(|i| (((f64::from(i) * 0.3).sin() * 9000.0) as i16).to_le_bytes())
            .collect();
        let size = samples.len() as u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + size).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend(size.to_le_bytes());
        wav.extend(samples);
        std::fs::write(path, wav).unwrap();
    }

    fn until(preview: &Preview, what: &str, done: impl Fn(&Shown) -> bool) -> Shown {
        for _ in 0..3000 {
            let shown = preview.shown();
            if done(&shown) {
                return shown;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("never {what}: {:?}", preview.shown());
    }

    /// A picture in halves whose pixels are twice as wide as they are tall is shown whole and as wide.
    #[test]
    fn a_camcorders_picture_is_as_wide_as_it_filmed() {
        gst::init().unwrap();
        let name = format!("ssv-preview-wide-{}.mkv", std::process::id());
        let path = std::env::temp_dir().join(name);
        let made = gst::parse::launch(&format!(
            "videotestsrc num-buffers=5 \
             ! video/x-raw,format=I420,width=40,height=60,framerate=25/1,pixel-aspect-ratio=2/1,\
             interlace-mode=interleaved,field-order=top-field-first \
             ! matroskamux ! filesink location=\"{}\"",
            path.display()
        ))
        .unwrap();
        made.set_state(gst::State::Playing).unwrap();
        let ends = [gst::MessageType::Eos, gst::MessageType::Error];
        let end = (made.bus().unwrap()).timed_pop_filtered(gst::ClockTime::from_seconds(30), &ends);
        made.set_state(gst::State::Null).unwrap();
        assert!(matches!(end.unwrap().view(), gst::MessageView::Eos(_)));

        let preview = Preview::open(path.clone(), || {});
        let shown = until(&preview, "seen", |s| s.picture.is_some());
        assert_eq!(shown.size, Some((80, 60)));
        let picture = shown.picture.unwrap();
        assert_eq!((picture.width, picture.height), (80, 60));
        preview.close();
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_sound_opens_stopped_and_seeks() {
        let dir = std::env::temp_dir().join(format!("ssv-preview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        tone(&path);

        let shape = look::shape(&path, Kind::Sound).unwrap().unwrap();
        assert!(shape.seconds.is_some_and(|s| (s - 1.0).abs() < 0.05));
        let image = look::poster(&dir.join("cache"), &path, Kind::Sound);
        let image = image.expect("the shape of a sound");
        assert!(image.rgba.iter().any(|b| *b > 0));

        let preview = Preview::open(path, || {});
        let shown = until(&preview, "opened", |s| s.length > 0.0);
        assert!((shown.length - 1.0).abs() < 0.05 && !shown.playing);
        assert_eq!(shown.sound, Some((8000, 1)));
        assert!(shown.size.is_none() && shown.error.is_none());
        preview.seek(0.5);
        until(&preview, "sought", |s| (s.at - 0.5).abs() < 1e-6);
        preview.close();

        let words = dir.join("words.mp4");
        std::fs::write(&words, b"not a film").unwrap();
        until(&Preview::open(words, || {}), "refused", |s| {
            s.error.is_some()
        });
        std::fs::remove_dir_all(&dir).ok();
    }
}
