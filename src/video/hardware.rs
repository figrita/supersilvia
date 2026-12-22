// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which of the machine's hardware encoders work, found by encoding with them.
//!
//! **An encoder that is installed is not one that runs.** GStreamer registers NVENC's elements
//! where the driver opens a session, and a driver can still refuse the first frame: NVIDIA's
//! newer ones no longer serve the presets GStreamer 1.24's `nvh264enc` asks for. So each codec
//! in [`CODECS`] is tried in order, a few frames through its delivery settings, until one that
//! can be imported with too has worked. A plugin that is not installed, a plugin that found no
//! encoder on this GPU and an encoder the driver refused are three things to a person fixing
//! it, and [`Survey`] keeps them apart.
//!
//! **Asked once, on a thread of its own**, since opening a video engine takes a fraction of a
//! second: [`start`] at launch, and [`state`] reads where it stands without waiting, which is
//! how the Render and Record controls say beforehand that there is no encoder. A machine that
//! had none is asked [`again`] when a person presses either all the same, so an encoder that was
//! only busy is found without a restart.
//!
//! There is no software encoder behind these: a machine with none writes PNG sequences and
//! GIFs.

use super::clip::Codec;
use super::fault;
use crate::platform::video::{CODEC_HINT, CODECS};
use gstreamer as gst;
use gstreamer::prelude::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// The frames a trial encodes, and their size: one every encoder here takes.
const TRIAL_FRAMES: u32 = 5;
const TRIAL_SIZE: (u32, u32) = (640, 360);

/// How long one encoder may take over a trial before it counts as refused.
const TRIAL_LIMIT: gst::ClockTime = gst::ClockTime::from_seconds(5);

/// How long [`writer`] waits for a survey still running.
const SURVEY_LIMIT: Duration = Duration::from_secs(10);

/// What came of one codec's encoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// It encoded the trial's frames.
    Works,
    /// It is installed and did not, and why.
    Refused(String),
    /// Its plugin is installed and registered no such encoder: this GPU or its driver has none.
    Unoffered,
    /// The plugin named is not installed.
    Missing(&'static str),
}

/// What each codec came to, in [`CODECS`]' order, as far as the survey went: it ends at the
/// first that encodes and can be decoded again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Survey(pub Vec<(Codec, Found)>);

impl Survey {
    /// Try the machine's codecs. Blocks while it encodes.
    pub fn run() -> Self {
        let mut tried = Vec::new();
        for codec in CODECS {
            let found = try_codec(codec);
            match &found {
                Found::Works => log::info!("video encoder: {} works", codec.encoder),
                Found::Refused(why) => {
                    log::warn!("video encoder: {} refused: {why}", codec.encoder);
                }
                Found::Unoffered | Found::Missing(_) => {}
            }
            let done = found == Found::Works && codec.available();
            tried.push((*codec, found));
            if done {
                break;
            }
        }
        Self(tried)
    }

    /// The codec a render or a recording is written with: the first that encodes.
    pub fn writer(&self) -> Option<Codec> {
        self.working().next()
    }

    /// The codec a clip is imported with: the first that encodes and has its decoder.
    pub fn importer(&self) -> Option<Codec> {
        self.working().find(Codec::available)
    }

    fn working(&self) -> impl Iterator<Item = Codec> + '_ {
        self.0
            .iter()
            .filter(|(_, found)| *found == Found::Works)
            .map(|(codec, _)| *codec)
    }

    /// The first encoder that is installed and refused, with its reason.
    fn refusal(&self) -> Option<(Codec, &str)> {
        self.0.iter().find_map(|(codec, found)| match found {
            Found::Refused(why) => Some((*codec, why.as_str())),
            _ => None,
        })
    }

    /// Why nothing here encodes, in one line: the encoder the driver refused where there is
    /// one, and otherwise which plugins are missing and which found nothing.
    pub fn why(&self) -> String {
        if let Some((codec, why)) = self.refusal() {
            // An element's own name is not said twice.
            let why = why
                .strip_prefix(codec.encoder)
                .and_then(|w| w.strip_prefix(": "))
                .unwrap_or(why);
            return format!(
                "the hardware video encoder does not work: {}: {why}",
                codec.encoder
            );
        }
        let mut missing: Vec<&str> = Vec::new();
        let mut idle: Vec<&str> = Vec::new();
        for (codec, found) in &self.0 {
            let (list, name) = match found {
                Found::Missing(plugin) => (&mut missing, *plugin),
                Found::Unoffered => (&mut idle, codec.plugin),
                Found::Works | Found::Refused(_) => continue,
            };
            if !list.contains(&name) {
                list.push(name);
            }
        }
        let missing = (!missing.is_empty())
            .then(|| format!("GStreamer plugin not installed: {}", missing.join(", ")));
        let idle = (!idle.is_empty())
            .then(|| format!("nothing for this GPU or its driver in: {}", idle.join(", ")));
        let detail: Vec<String> = [missing, idle].into_iter().flatten().collect();
        format!(
            "no hardware video encoder, needs {CODEC_HINT} ({})",
            detail.join("; ")
        )
    }
}

/// One codec's encoder, looked for and then tried.
fn try_codec(codec: &Codec) -> Found {
    if gst::init().is_err() {
        return Found::Missing("gstreamer");
    }
    if gst::ElementFactory::find(codec.encoder).is_none() {
        return if gst::Registry::get().find_plugin(codec.plugin).is_some() {
            Found::Unoffered
        } else {
            Found::Missing(codec.plugin)
        };
    }
    if gst::ElementFactory::find(codec.parser).is_none() {
        return Found::Missing("videoparsersbad");
    }
    match trial(&codec.delivery_chain()) {
        Ok(()) => Found::Works,
        Err(why) => Found::Refused(why),
    }
}

/// Encode [`TRIAL_FRAMES`] frames through `chain`, an encoder and its parser.
fn trial(chain: &str) -> Result<(), String> {
    let (width, height) = TRIAL_SIZE;
    let pipeline = super::png::launch(&format!(
        "videotestsrc num-buffers={TRIAL_FRAMES} \
         ! video/x-raw,format=RGBA,width={width},height={height},framerate=30/1 \
         ! videoconvert ! queue ! {chain} ! fakesink name=out sync=false"
    ))?;
    crate::platform::video::settle_before_eos(&pipeline);
    let encoded = Arc::new(AtomicU32::new(0));
    let pad = pipeline
        .by_name("out")
        .and_then(|e| e.static_pad("sink"))
        .ok_or("no sink")?;
    let count = Arc::clone(&encoded);
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
        count.fetch_add(1, Ordering::Release);
        gst::PadProbeReturn::Ok
    });
    let result = play(&pipeline);
    let _ = pipeline.set_state(gst::State::Null);
    result?;
    if encoded.load(Ordering::Acquire) == 0 {
        return Err("it took the frames and gave nothing back".to_string());
    }
    Ok(())
}

/// Run a trial's pipeline to its end.
fn play(pipeline: &gst::Pipeline) -> Result<(), String> {
    let bus = pipeline.bus().ok_or("no bus")?;
    if pipeline.set_state(gst::State::Playing).is_err() {
        return Err(fault::posted(pipeline).unwrap_or_else(|| "it does not start".to_string()));
    }
    let end = [gst::MessageType::Eos, gst::MessageType::Error];
    match bus.timed_pop_filtered(TRIAL_LIMIT, &end) {
        Some(m) if m.type_() == gst::MessageType::Error => Err(fault::read(&bus, &m)),
        Some(_) => Ok(()),
        None => Err("it did not answer".to_string()),
    }
}

/// Where the survey stands for a control that needs an encoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Still being tried.
    Checking,
    /// There is one that works.
    Ready,
    /// There is none, and why.
    Absent(Arc<str>),
}

/// The survey as the process holds it.
struct Desk {
    /// What the last one found.
    found: Option<Arc<Survey>>,
    /// Where that leaves a control.
    state: State,
    running: bool,
}

static DESK: Mutex<Desk> = Mutex::new(Desk {
    found: None,
    state: State::Checking,
    running: false,
});
static LANDED: Condvar = Condvar::new();

fn desk() -> MutexGuard<'static, Desk> {
    DESK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Survey the machine on a thread of its own, unless that was done or is under way.
pub fn start() {
    let desk = desk();
    if desk.found.is_none() {
        spawn(desk);
    }
}

/// Survey it again where the last one found no encoder: one that was only busy may be free.
/// [`state`] says what it said until the answer lands.
pub fn again() {
    let desk = desk();
    if matches!(desk.state, State::Absent(_)) {
        spawn(desk);
    }
}

fn spawn(mut desk: MutexGuard<'static, Desk>) {
    if desk.running {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("encoder-check".into())
        .spawn(|| land(Survey::run()));
    match spawned {
        Ok(_) => desk.running = true,
        Err(e) => log::warn!("the video encoder could not be checked: {e}"),
    }
}

fn land(survey: Survey) {
    let mut desk = desk();
    desk.state = match survey.writer() {
        Some(_) => State::Ready,
        None => State::Absent(survey.why().into()),
    };
    desk.found = Some(Arc::new(survey));
    desk.running = false;
    drop(desk);
    LANDED.notify_all();
}

/// Where the survey stands, begun if nothing began it. Never waits.
pub fn state() -> State {
    match stand_in() {
        Some(StandIn::Works | StandIn::Chain(_)) => return State::Ready,
        Some(StandIn::Absent(why)) => return State::Absent(why.into()),
        None => {}
    }
    start();
    desk().state.clone()
}

/// The finished survey, begun if nothing began it; `None` while it runs. Never waits.
pub fn landed() -> Option<Arc<Survey>> {
    start();
    desk().found.clone()
}

/// The finished survey, waited for at most `limit`.
pub fn wait(limit: Duration) -> Option<Arc<Survey>> {
    start();
    let (desk, _) = LANDED
        .wait_timeout_while(desk(), limit, |d| d.found.is_none())
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    desk.found.clone()
}

/// The codec to write a video with, waited for while the survey runs.
///
/// # Errors
/// No encoder here works, and why.
pub(super) fn writer() -> Result<Codec, String> {
    if let Some(StandIn::Absent(why)) = stand_in() {
        return Err(why.to_string());
    }
    let survey = wait(SURVEY_LIMIT).ok_or("the video encoder does not answer")?;
    survey.writer().ok_or_else(|| survey.why())
}

/// What a test has this thread find in place of the machine's encoders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandIn {
    /// [`state`] says there is an encoder, whether or not there is one.
    Works,
    /// There is none, for this reason.
    Absent(&'static str),
    /// Every video is written through these elements in place of the encoder and the muxer.
    Chain(&'static str),
}

std::thread_local! {
    static STAND_IN: RefCell<Option<StandIn>> = const { RefCell::new(None) };
}

/// **Test hook.** What the calling thread alone is told of the machine's encoders: the UI
/// tests' harness, so that a snapshot is the same on every machine, and the tests of an encoder
/// that fails.
#[doc(hidden)]
pub fn pretend(as_if: Option<StandIn>) {
    STAND_IN.with(|s| *s.borrow_mut() = as_if);
}

pub(super) fn stand_in() -> Option<StandIn> {
    STAND_IN.with(|s| *s.borrow())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn survey(found: &[Found]) -> Survey {
        Survey(CODECS.iter().copied().zip(found.iter().cloned()).collect())
    }

    /// A trial is a real encode: elements that fail a frame in and that hand nothing back are
    /// each refused, with the reason.
    #[test]
    fn a_trial_tells_a_working_encoder_from_a_broken_one() {
        gst::init().unwrap();
        assert_eq!(trial("identity"), Ok(()));
        let failed = trial("identity error-after=2").unwrap_err();
        assert!(failed.starts_with("identity: "), "{failed}");
        assert_eq!(
            trial("identity drop-probability=1").unwrap_err(),
            "it took the frames and gave nothing back"
        );
    }

    /// A missing plugin, a plugin with nothing for this GPU and a driver that refuses read
    /// differently, and a refusal is said ahead of the other two.
    #[test]
    fn a_missing_plugin_is_told_from_a_driver_that_refuses() {
        let missing = survey(&[Found::Missing("va")]).why();
        assert!(missing.contains("not installed: va"), "{missing}");
        let idle = survey(&[Found::Unoffered]).why();
        assert!(!idle.contains("not installed"), "{idle}");
        assert!(idle.contains(CODECS[0].plugin), "{idle}");
        let refused = survey(&[
            Found::Unoffered,
            Found::Refused("Failed to init encoder".into()),
        ])
        .why();
        assert_eq!(
            refused,
            format!(
                "the hardware video encoder does not work: {}: Failed to init encoder",
                CODECS[1].encoder
            )
        );
    }

    /// An encoder the driver refuses is passed over for the next that works.
    #[test]
    fn a_refused_encoder_is_passed_over() {
        let survey = survey(&[Found::Refused("no".into()), Found::Works]);
        assert_eq!(survey.writer(), Some(CODECS[1]));
        assert_eq!(self::survey(&[Found::Refused("no".into())]).writer(), None);
    }
}
