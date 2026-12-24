// SPDX-License-Identifier: AGPL-3.0-or-later

//! A media file, opened: what is in it, and what it may not do.
//!
//! Every pipeline that reads a file the app was handed is made by [`launch`], and what a clip
//! is — its size as it stands, its rate, its length — is read by [`probe`].
//!
//! **A media file never makes the app fetch anything.** A playlist or a manifest — HLS, DASH,
//! Smooth Streaming, SDP — is a small text that names addresses, and `decodebin` answers one by
//! opening them, whatever the file is called. So `decodebin` asks here before it takes a stream
//! any further, at every depth, since a playlist can sit behind an ID3 tag: a type in
//! [`PLAYLISTS`], or one whose demuxer is of a kind that reads other files ([`REACHES`]), is
//! refused with an error on the bus before that demuxer exists. That is also why nothing here is
//! `GstDiscoverer`, whose own `uridecodebin` has nowhere to ask.
//!
//! **The rate of an uneven clip is read off its frames.** A phone drops frames and slows down
//! in the dark, and a container then gives an average, which is the time of no frame in it.
//! [`cadence`] finds the finest step the frames are really laid on, so that a clip prepared at
//! that rate has a place for every one of them.

use super::{bt709, matte};
use crate::nodes::Matte;
use crate::timeline::Shape;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_pbutils::MissingPluginMessage;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Types that name other files or addresses and hold no media.
const PLAYLISTS: &[&str] = &[
    "application/x-hls",
    "application/dash+xml",
    "application/vnd.ms-sstr+xml",
    "application/sdp",
    "application/smil",
    "application/xspf+xml",
    "application/xges",
    "text/uri-list",
];

/// What the class of an element that reads more than the file it was given says.
const REACHES: &[&str] = &["Adaptive", "Network", "Editing", "Source"];

/// How long a file may take to say what it is.
const PATIENCE: Duration = Duration::from_secs(10);

/// The rate of a file that names none and whose frames say nothing.
const UNSAID: (i32, i32) = (30, 1);

/// A file's name, as a message says it.
fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Whether a stream of these caps would have the app read something other than the file.
fn reaches(caps: &gst::CapsRef) -> bool {
    if caps.iter().any(|s| PLAYLISTS.contains(&s.name().as_str())) {
        return true;
    }
    let caps = caps.to_owned();
    gst::ElementFactory::factories_with_type(
        gst::ElementFactoryType::DECODABLE,
        gst::Rank::MARGINAL,
    )
    .iter()
    .filter(|f| f.can_sink_any_caps(&caps) && !caps.is_any())
    .any(|f| {
        f.metadata("klass")
            .is_some_and(|class| class.split('/').any(|part| REACHES.contains(&part)))
    })
}

/// A pipeline that reads the file at `path`: `filesrc`, a `decodebin` or a `parsebin` named
/// `dec`, and `rest`, which links from `dec.`. The one way a file reaches a decoder, and only an
/// ordinary file does: a pipe would be waited on for good.
pub(crate) fn launch(path: &Path, bin: &str, rest: &str) -> Result<gst::Pipeline, String> {
    crate::folder::check(path).map_err(|e| format!("{}: {e}", name(path)))?;
    gst::init().map_err(|e| format!("gstreamer: {e}"))?;
    let description = format!("filesrc name=in ! {bin} name=dec {rest}");
    let pipeline = gst::parse::launch(&description)
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "not a pipeline".to_string())?;
    crate::platform::video::one_display(&pipeline);
    crate::video::locate(&pipeline, "in", path)?;
    let dec = pipeline.by_name("dec").ok_or("no decodebin")?;
    dec.connect_pad_added(|_, pad| bt709::name_whole(pad));
    let refusal = format!(
        "{} is a playlist, not a media file. supersilvia does not open what it points to.",
        name(path)
    );
    dec.connect("autoplug-continue", false, move |args| {
        let caps = args.get(2).and_then(|v| v.get::<gst::Caps>().ok())?;
        let refused = reaches(&caps);
        if refused && let Ok(dec) = args[0].get::<gst::Element>() {
            gst::element_error!(dec, gst::StreamError::WrongType, ("{refusal}"), ["{caps}"]);
        }
        Some((!refused).to_value())
    });
    Ok(pipeline)
}

/// What a pipeline on a file has said against it: the decoders it wanted and did not find, and
/// the error that ended it.
pub(crate) struct Trouble<'a> {
    path: &'a Path,
    /// Each missing decoder as GStreamer names it, `H.265 (Main Profile) decoder`, and whether it
    /// is a picture's.
    missing: Vec<(String, bool)>,
}

impl<'a> Trouble<'a> {
    pub(crate) fn new(path: &'a Path) -> Self {
        Self {
            path,
            missing: Vec::new(),
        }
    }

    /// Take one message in. The error to show, where it is one that ends the pipeline.
    pub(crate) fn heard(&mut self, message: &gst::MessageRef) -> Option<String> {
        match message.view() {
            gst::MessageView::Element(_) => {
                if let Ok(missing) = MissingPluginMessage::parse(message) {
                    let pictures = missing.installer_detail().contains("|decoder-video/");
                    self.missing
                        .push((missing.description().to_string(), pictures));
                }
                None
            }
            gst::MessageView::Error(e) => Some(
                if e.error().matches(gst::StreamError::WrongType)
                    && e.src().is_some_and(|s| s.name() == "dec")
                {
                    e.error().message().to_string()
                } else {
                    self.lacks()
                        .unwrap_or_else(|| format!("{}: {}", name(self.path), e.error()))
                },
            ),
            _ => None,
        }
    }

    /// Which decoders the file needs that this machine has not, or `None`.
    pub(crate) fn lacks(&self) -> Option<String> {
        self.wanting(|_| true)
    }

    /// The same of what its pictures need. A phone's film holds streams of its own beside them,
    /// which nothing here is for.
    fn unseen(&self) -> Option<String> {
        self.wanting(|pictures| pictures)
    }

    fn wanting(&self, of: impl Fn(bool) -> bool) -> Option<String> {
        let missing = self.missing.iter().filter(|(_, pictures)| of(*pictures));
        let missing: Vec<_> = missing.map(|(name, _)| name.as_str()).collect();
        (!missing.is_empty()).then(|| {
            format!(
                "{} needs a decoder that is not installed: {}",
                name(self.path),
                missing.join(", ")
            )
        })
    }
}

/// What a file holds, before a frame of it is kept.
#[derive(Debug, Clone)]
pub(crate) struct Probed {
    /// Its picture's size as it stands: turned where the file says to turn it, and in square pixels
    /// where the file's are not.
    pub width: u32,
    pub height: u32,
    /// Whether the file says its picture is to be turned or mirrored.
    pub turned: bool,
    /// Where the alpha lies in a converted copy of a file that can be seen through. The size is
    /// the picture's alone.
    pub matte: Option<Matte>,
    /// Whether the file has sound as well.
    pub sound: bool,
    /// What its decoder hands on.
    caps: gst::Caps,
    /// Frames per second as the container gives them, if it does.
    pub rate: Option<gst::Fraction>,
    pub duration: Duration,
}

impl Probed {
    /// What makes the picture one to show, at the head of a chain that reads the file: whole
    /// frames ([`woven`]), BT.709 where it is HDR or in other primaries, and the way it was filmed, by the turn a phone
    /// writes beside a picture held on its side. Nothing where it is both already. `videoflip`
    /// takes the note off with the turn, so nothing after it turns the picture again. A picture
    /// wanted at `short_side`, where that is not 0, may come out smaller, but not than that.
    pub fn standing(&self, short_side: u32) -> String {
        let (whole, color) = (woven(&self.caps), bt709::chain(&self.caps, short_side));
        let turn = if self.turned {
            "videoconvert ! videoflip video-direction=auto ! "
        } else {
            ""
        };
        format!("{whole}{color}{turn}")
    }

    /// Whether its picture has an alpha channel, as far as [`Self::standing`] keeps it.
    pub fn is_seen_through(&self) -> bool {
        matte::is_in(&self.caps) && bt709::chain(&self.caps, 0).is_empty()
    }
}

/// What makes whole frames of a picture of these `caps`, at the head of a chain: nothing, but for
/// one a camcorder or a broadcast has in halves, every other line a fiftieth or a sixtieth of a
/// second after the ones between, which is combs on whatever moves. The first half stays and the
/// other's lines are made to go with it, so the file keeps its rate.
pub(super) fn woven(caps: &gst::CapsRef) -> &'static str {
    let mode = caps
        .structure(0)
        .and_then(|s| s.get::<&str>("interlace-mode").ok());
    match mode {
        None | Some("progressive") => "",
        Some(_) => "video/x-raw ! deinterlace fields=top ! ",
    }
}

/// How large a picture of these raw `caps` is shown: one whose pixels are not square, as a disc's
/// or a camcorder's are not, is wider or narrower than it has pixels.
pub(super) fn squared(caps: &gst::CapsRef) -> Option<(u32, u32)> {
    let shape = caps.structure(0)?;
    let side = |key| u32::try_from(shape.get::<i32>(key).ok()?).ok();
    let square = shape
        .get::<gst::Fraction>("pixel-aspect-ratio")
        .ok()
        .filter(|r| r.numer() > 0 && r.denom() > 0)
        .map_or(1.0, |r| f64::from(r.numer()) / f64::from(r.denom()));
    let width = (f64::from(side("width")?) * square).round() as u32;
    Some((width, side("height")?))
}

/// The streams a file has turned out to hold so far.
#[derive(Default)]
struct Streams {
    /// The first picture's pad.
    picture: Option<gst::Pad>,
    sound: bool,
}

/// Every pad of `dec` into a sink of its own that keeps nothing and waits for nobody but, where
/// `holds`, the first picture's. Returns what streams there are, as they turn up.
fn drain(
    pipeline: &gst::Pipeline,
    holds: bool,
    picture: impl Fn(&gst::Pad) + Send + Sync + 'static,
) -> Arc<Mutex<Streams>> {
    let streams: Arc<Mutex<Streams>> = Arc::default();
    if let Some(dec) = pipeline.by_name("dec") {
        let (streams, pipeline) = (Arc::clone(&streams), pipeline.downgrade());
        dec.connect_pad_added(move |_, pad| {
            let Some(pipeline) = pipeline.upgrade() else {
                return;
            };
            let mut streams = streams.lock().unwrap_or_else(PoisonError::into_inner);
            let caps = pad.current_caps().unwrap_or_else(|| pad.query_caps(None));
            let is = |kind| {
                caps.structure(0)
                    .is_some_and(|s| s.name().starts_with(kind))
            };
            streams.sound |= is("audio/");
            let chosen = is("video/") && streams.picture.is_none();
            let Ok(sink) = gst::ElementFactory::make("fakesink")
                .property("async", chosen && holds)
                .property("sync", false)
                .build()
            else {
                return;
            };
            if chosen {
                picture(pad);
                streams.picture = Some(pad.clone());
            }
            drop(streams);
            if pipeline.add(&sink).is_ok()
                && let Some(into) = sink.static_pad("sink")
                && pad.link(&into).is_ok()
            {
                let _ = sink.sync_state_with_parent();
            }
        });
    }
    streams
}

/// Read what a file holds. Blocks for up to [`PATIENCE`] on a slow disk.
///
/// # Errors
/// It is a playlist, it needs a decoder this machine has not, it holds no picture, or it is no
/// media at all.
pub(crate) fn probe(path: &Path) -> Result<Probed, String> {
    look(path).and_then(|(probed, _, trouble)| {
        let none = || format!("{}: no video stream", name(path));
        probed.ok_or_else(|| trouble.lacks().unwrap_or_else(none))
    })
}

/// How long a clip or a sound plays, how large and at what rate its picture is where it has
/// one, and whether it has sound. With it, why its picture is not seen, where it has one that no
/// decoder here reads. Blocks as [`probe`] does.
///
/// # Errors
/// As [`probe`], but for a file with no picture, which is one where it has sound.
pub(crate) fn shape(path: &Path) -> Result<(Shape, Option<String>), String> {
    let (probed, (sound, duration), trouble) = look(path)?;
    if probed.is_none() && !sound {
        let none = || format!("{}: nothing in it plays", name(path));
        return Err(trouble.lacks().unwrap_or_else(none));
    }
    let unseen = trouble.unseen().filter(|_| probed.is_none());
    let rate = probed.as_ref().and_then(|p| p.rate);
    let shape = Shape {
        from: 0.0,
        seconds: (!duration.is_zero()).then_some(duration.as_secs_f64()),
        size: probed.map(|p| (p.width, p.height)),
        fps: rate.map(|r| f64::from(r.numer()) / f64::from(r.denom())),
        sound,
    };
    Ok((shape, unseen))
}

/// What is read of a file: its picture where it has one, whether it has sound and how long it
/// is, and what it said against itself, which is the decoders it wants that are not here.
type Looked<'a> = (Option<Probed>, (bool, Duration), Trouble<'a>);

fn look(path: &Path) -> Result<Looked<'_>, String> {
    let pipeline = launch(path, "decodebin", "")?;
    let streams = drain(&pipeline, true, |_| {});
    let read = settle(&pipeline, path).and_then(|trouble| {
        let streams = streams.lock().unwrap_or_else(PoisonError::into_inner);
        let (pad, sound) = (streams.picture.clone(), streams.sound);
        // Not held while the length is waited for: a stream may still turn up.
        drop(streams);
        let duration = length(&pipeline);
        let probed = pad.map(|pad| probed(&pad, duration)).transpose()?;
        let probed = probed.map(|probed| Probed { sound, ..probed });
        Ok((probed, (sound, duration), trouble))
    });
    let _ = pipeline.set_state(gst::State::Null);
    read
}

/// A settled picture's pad, read.
fn probed(pad: &gst::Pad, duration: Duration) -> Result<Probed, String> {
    let caps = pad.current_caps().ok_or("no caps")?;
    let shape = caps.structure(0).ok_or("no caps")?;
    let (width, height) = squared(&caps).unwrap_or_default();
    let matte = matte::marked(pad);
    let (width, height) = matte.map_or((width, height), |way| way.picture((width, height)));
    let orientation = orientation(pad).unwrap_or_default();
    let on_its_side = orientation.ends_with("90") || orientation.ends_with("270");
    let (width, height) = if on_its_side {
        (height, width)
    } else {
        (width, height)
    };
    Ok(Probed {
        width,
        height,
        turned: !orientation.is_empty() && orientation != "rotate-0",
        matte,
        sound: false,
        caps: caps.clone(),
        rate: shape
            .get::<gst::Fraction>("framerate")
            .ok()
            .filter(|r| r.numer() > 0 && r.denom() > 0),
        duration,
    })
}

/// The size of a settled pipeline's picture as it stands, where it has one.
pub(super) fn size(pipeline: &gst::Pipeline) -> Option<(u32, u32)> {
    let mut pads = pipeline.by_name("dec")?.src_pads().into_iter();
    let first = pads.find_map(|pad| {
        let caps = pad.current_caps()?;
        let is_picture = caps.structure(0)?.name().starts_with("video/");
        is_picture.then(|| probed(&pad, Duration::ZERO).ok())?
    })?;
    Some((first.width, first.height))
}

/// Take a probe's pipeline to its first frame, or say why it has none. What it lacks is in what is
/// handed back, where it settled without everything the file holds.
pub(crate) fn settle<'a>(pipeline: &gst::Pipeline, path: &'a Path) -> Result<Trouble<'a>, String> {
    let bus = pipeline.bus().ok_or("no bus")?;
    let started = pipeline.set_state(gst::State::Paused);
    // A start that failed has said why already.
    let patience = if started.is_ok() {
        PATIENCE
    } else {
        Duration::from_millis(200)
    };
    let deadline = Instant::now() + patience;
    let mut trouble = Trouble::new(path);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let Some(message) = bus.timed_pop(gst::ClockTime::from_nseconds(
            u64::try_from(left.as_nanos()).unwrap_or(0),
        )) else {
            return Err(format!("{}: it could not be read in time", name(path)));
        };
        if let Some(e) = trouble.heard(&message) {
            return Err(e);
        }
        if started.is_ok()
            && matches!(
                message.view(),
                gst::MessageView::AsyncDone(_) | gst::MessageView::Eos(_)
            )
        {
            return Ok(trouble);
        }
    }
}

/// The turn a stream's tags ask for, in GStreamer's words: `rotate-90`, `flip-rotate-0`.
fn orientation(pad: &gst::Pad) -> Option<String> {
    let mut found = None;
    pad.sticky_events_foreach(|event| {
        if let gst::EventView::Tag(tag) = event.view()
            && let Some(turn) = tag.tag().get::<gst::tags::ImageOrientation>()
        {
            found = Some(turn.get().to_string());
        }
        std::ops::ControlFlow::Continue(gst::EventForeachAction::Keep)
    });
    found
}

/// How long a settled pipeline's file is. A stream with no index says only once it has played a
/// little, so it is let run for up to a second.
fn length(pipeline: &gst::Pipeline) -> Duration {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        if let Some(d) = pipeline.query_duration::<gst::ClockTime>() {
            return Duration::from_nanos(d.nseconds());
        }
        if Instant::now() > deadline || pipeline.set_state(gst::State::Playing).is_err() {
            return Duration::ZERO;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How many of a clip's frames [`rate_of`] reads the times of: eleven minutes at 30 fps. A
/// count and not a time, so that a clip has one rate on every machine.
const FRAMES_READ: usize = 20_000;

/// The rate a clip is prepared at: the container's where its frames keep it, and otherwise the
/// one its frames are laid on. The file is read through and nothing of it is decoded.
pub(crate) fn rate_of(
    path: &Path,
    said: Option<gst::Fraction>,
    stopped: &dyn Fn() -> bool,
) -> Result<gst::Fraction, String> {
    let pipeline = launch(path, "parsebin", "")?;
    let times: Arc<Mutex<Vec<u64>>> = Arc::default();
    let untimed = Arc::new(AtomicBool::new(false));
    let (kept, some_untimed) = (Arc::clone(&times), Arc::clone(&untimed));
    let picture = drain(&pipeline, false, move |pad| {
        let (times, untimed) = (Arc::clone(&kept), Arc::clone(&some_untimed));
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(gst::PadProbeData::Buffer(buffer)) = &info.data {
                if let Some(pts) = buffer.pts() {
                    times
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(pts.nseconds());
                } else {
                    untimed.store(true, Ordering::Relaxed);
                }
            }
            gst::PadProbeReturn::Ok
        });
    });
    let bus = pipeline.bus().ok_or("no bus")?;
    let _ = pipeline.set_state(gst::State::Playing);
    let mut trouble = Trouble::new(path);
    let read = loop {
        if stopped() {
            break Err("canceled".to_string());
        }
        if let Some(message) = bus.timed_pop(gst::ClockTime::from_mseconds(20)) {
            if let Some(e) = trouble.heard(&message) {
                break Err(e);
            }
            if matches!(message.view(), gst::MessageView::Eos(_)) {
                break Ok(());
            }
        }
        if times.lock().unwrap_or_else(PoisonError::into_inner).len() >= FRAMES_READ {
            break Ok(());
        }
    };
    let _ = pipeline.set_state(gst::State::Null);
    drop(picture);
    read?;
    // A disc's file times one frame in several, and the rest come at the rate it names.
    if let Some(said) = said.filter(|_| untimed.load(Ordering::Relaxed)) {
        return Ok(said);
    }
    let mut times = std::mem::take(&mut *times.lock().unwrap_or_else(PoisonError::into_inner));
    times.truncate(FRAMES_READ);
    Ok(cadence(times, said))
}

/// The rates cameras and screens run at, which a measured one is taken to where it is within
/// three parts in a hundred.
const KNOWN: &[(i32, i32)] = &[
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (48, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
    (120_000, 1001),
    (120, 1),
    (240, 1),
];

/// The fastest rate an uneven clip is prepared at, in frames a second.
const FASTEST: f64 = 240.0;

/// The rate frames shown at `times`, in nanoseconds and any order, are laid on.
///
/// `said` where every frame keeps it, within a tenth of a frame or a container's millisecond, and
/// all of them together within half of one: an MP4's is its frames through its length, which is
/// longer by where the first begins, and a copy at that rate leaves one out. Otherwise the finest step that is more than a stray: the tenth percentile of the gaps, and
/// the mean step of every gap that is a few of them to within a quarter, so that a dropped frame
/// counts as the two steps it is and a timer's jitter cancels.
fn cadence(mut times: Vec<u64>, said: Option<gst::Fraction>) -> gst::Fraction {
    times.sort_unstable();
    times.dedup();
    let mut gaps: Vec<f64> = times
        .windows(2)
        .map(|pair| (pair[1] - pair[0]) as f64 / 1e9)
        .collect();
    let unsaid = gst::Fraction::new(UNSAID.0, UNSAID.1);
    if gaps.is_empty() {
        return said.unwrap_or(unsaid);
    }
    if let Some(said) = said {
        let frame = f64::from(said.denom()) / f64::from(said.numer());
        let slack = (frame * 0.1).max(0.0011);
        let all = gaps.iter().sum::<f64>() - frame * gaps.len() as f64;
        if gaps.iter().all(|gap| (gap - frame).abs() <= slack) && all.abs() < frame / 2.0 {
            return said;
        }
    }
    gaps.sort_unstable_by(f64::total_cmp);
    // Twice, since the first starts from a gap that is itself early. A gap of a few steps
    // counts as so many: a container that rounds its times rounds a whole run of them as one.
    let step = (0..2).fold(gaps[gaps.len() / 10], |step, _| {
        let (sum, count) = gaps
            .iter()
            .map(|gap| (gap, (gap / step).round()))
            .filter(|(gap, steps)| {
                (1.0..=4.0).contains(steps) && (*gap - steps * step).abs() <= step / 4.0
            })
            .fold((0.0, 0.0), |(sum, count), (gap, steps)| {
                (sum + gap, count + steps)
            });
        if count == 0.0 { step } else { sum / count }
    });
    let fps = (1.0 / step).min(FASTEST);
    let off = |&(n, d): &(i32, i32)| (fps * f64::from(d) / f64::from(n)).ln().abs();
    let (n, d) = KNOWN
        .iter()
        .copied()
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .filter(|known| off(known) < 0.03)
        .unwrap_or(if fps >= 1.0 {
            (fps.round() as i32, 1)
        } else {
            (1, (1.0 / fps).round().min(3600.0) as i32)
        });
    gst::Fraction::new(n, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(times_ms: impl IntoIterator<Item = f64>, said: Option<(i32, i32)>) -> (i32, i32) {
        gst::init().unwrap();
        let times = times_ms.into_iter().map(|ms| (ms * 1e6) as u64).collect();
        let r = cadence(times, said.map(|(n, d)| gst::Fraction::new(n, d)));
        (r.numer(), r.denom())
    }

    /// A clip whose frames keep the rate it names plays at that rate, whatever it is.
    #[test]
    fn an_even_clip_keeps_the_rate_it_names() {
        let even = |fps: f64| (0..200).map(move |i| f64::from(i) * 1000.0 / fps);
        assert_eq!(rate(even(17.0), Some((17, 1))), (17, 1));
        assert_eq!(rate(even(1000.0), Some((1000, 1))), (1000, 1));
        assert_eq!(rate(even(0.5), Some((1, 2))), (1, 2));
        assert_eq!(
            rate(even(29.97).map(f64::round), Some((30_000, 1001))),
            (30_000, 1001),
            "a container that counts in milliseconds"
        );
        assert_eq!(rate([], Some((25, 1))), (25, 1));
        assert_eq!(rate([0.0], None), (30, 1));
    }

    /// An MP4 whose first frame is two frames into it, as most with B-frames are, names a rate a
    /// frame short of its own: 120 frames in 4 seconds are 119 to it.
    #[test]
    fn a_rate_that_leaves_a_frame_out_is_not_believed() {
        let even = |n: u32, fps: f64| (0..n).map(move |i| f64::from(i) * 1000.0 / fps);
        assert_eq!(rate(even(120, 30.0), Some((119, 4))), (30, 1));
        assert_eq!(rate(even(96, 24.0 / 1.001), Some((95, 4))), (24_000, 1001));
        assert_eq!(rate(even(5000, 30.0), Some((29_994, 1000))), (30, 1));
    }

    /// A picture in halves is made whole, and one that is whole is left as it is. A camcorder's
    /// pixels are a third wider than they are tall.
    #[test]
    fn halves_are_made_whole_and_pixels_square() {
        gst::init().unwrap();
        let caps = |s: &str| s.parse::<gst::Caps>().unwrap();
        let whole = "video/x-raw, width=1440, height=1080, pixel-aspect-ratio=4/3";
        assert_eq!(woven(&caps(whole)), "");
        assert_eq!(
            woven(&caps(&format!("{whole}, interlace-mode=progressive"))),
            ""
        );
        for mode in ["interleaved", "mixed"] {
            let caps = caps(&format!("{whole}, interlace-mode={mode}"));
            assert!(woven(&caps).contains("deinterlace"), "{mode}");
        }
        assert_eq!(squared(&caps(whole)), Some((1920, 1080)));
        assert_eq!(squared(&caps("video/x-raw, width=1440")), None);
    }

    /// An uneven clip plays at the rate its frames are laid on, not at the average named.
    #[test]
    fn an_uneven_clip_takes_the_rate_its_frames_are_laid_on() {
        let thirty = (0..300).map(|i| f64::from(i) * 100.0 / 3.0);
        let dropped = thirty.clone().enumerate().filter(|(i, _)| i % 17 != 16);
        assert_eq!(rate(dropped.map(|(_, t)| t), Some((2824, 100))), (30, 1));
        let ntsc = (0..300).filter(|i| i % 5 != 4);
        let ntsc = ntsc.map(|i| (f64::from(i) * 1001.0 / 30.0).round());
        assert_eq!(rate(ntsc, None), (30_000, 1001));
        let slowing = (0..100).map(|i| f64::from(i) * 50.0 / 3.0);
        let slowed = (0..200).map(|i| 1700.0 + f64::from(i) * 100.0 / 3.0);
        assert_eq!(rate(slowing.chain(slowed), Some((37, 1))), (60, 1));
        let fifteen = (0..100).filter(|i| i % 3 != 2);
        assert_eq!(
            rate(fifteen.map(|i| f64::from(i) * 1000.0 / 15.0), None),
            (15, 1)
        );
        let sparse = (0..50).filter(|i| i % 4 != 3);
        assert_eq!(rate(sparse.map(|i| f64::from(i) * 5000.0), None), (1, 5));
        let jitter = (0..120u32).map(|i| f64::from(i * 50 / 3 + [0, 1, 2, 1, 0][i as usize % 5]));
        assert_eq!(rate(jitter, None), (60, 1));
        let burst = (0..400).map(|i| f64::from(i) + f64::from(i % 3));
        assert_eq!(rate(burst, None), (240, 1), "no faster than this");
    }

    /// The decoder a file wants is named, and a type that reads other files is told by its
    /// demuxer's class as well as by its own name.
    #[test]
    fn a_missing_decoder_is_named_and_a_playlist_is_known() {
        gst::init().unwrap();
        let caps = |s: &str| s.parse::<gst::Caps>().unwrap();
        let mut trouble = Trouble::new(Path::new("/a/b/clip.mp4"));
        let missing =
            MissingPluginMessage::builder_for_decoder(&caps("video/x-h265, profile=main"))
                .src(&gst::Bin::new())
                .build();
        assert_eq!(trouble.heard(&missing), None);
        let said = trouble.lacks().unwrap();
        assert!(
            said.starts_with("clip.mp4 needs a decoder that is not installed: H.265")
                && said.ends_with("decoder"),
            "{said}"
        );
        assert_eq!(trouble.unseen(), Some(said));
        let mut trouble = Trouble::new(Path::new("film.mov"));
        let other = MissingPluginMessage::builder_for_decoder(&caps("audio/x-ac3"))
            .src(&gst::Bin::new())
            .build();
        assert_eq!(trouble.heard(&other), None);
        assert!(trouble.lacks().is_some() && trouble.unseen().is_none());
        for playlist in PLAYLISTS {
            assert!(reaches(&caps(playlist)), "{playlist}");
        }
        for media in [
            "video/quicktime",
            "video/x-matroska",
            "video/mpegts, systemstream=true",
            "video/x-h264",
            "video/x-raw",
            "audio/mpeg, mpegversion=1",
            "application/ogg",
            "application/x-id3",
            "image/png",
        ] {
            assert!(!reaches(&caps(media)), "{media}");
        }
    }
}
