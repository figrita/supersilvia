// SPDX-License-Identifier: AGPL-3.0-or-later

//! A sound input that comes back: what the Audio In node and the Main Input hear a device through.
//!
//! The camera's shape (`crate::video::steady`), for the same loose cable: a [`Steady`] opens its
//! device again every [`AGAIN`] for as long as it was never there, has failed, or has sent no block
//! for [`NOT_RESPONDING`](crate::video::silence::NOT_RESPONDING). A quiet room is no silence here,
//! since its blocks arrive all the same. What this computer plays is left out of that rule: with
//! nothing playing, some systems send nothing.
//!
//! **Every try is a thread's, the first one too.** Opening a device lists the machine's and waits on
//! the sound server, neither of which a tick may wait for; the tick reads the answer from a channel.
//! One try runs at a time, and one that lands after its reader has gone is dropped where it was made.
//!
//! **While it is away there is no sound**, where a camera keeps its last picture up: a level held
//! would be a light left on. A band above its threshold is let go of, so nothing waits for an *Up*
//! that a cable took with it.
//!
//! **The device chosen is the one that comes back.** A sound server puts a reader whose device has
//! gone on another one without a word, so a named device is looked for by name before it is opened,
//! and one moved elsewhere is let go of ([`Capture::gone`]). The default input is whichever the
//! system says.
//!
//! **A channel the device has not is a device that is not there**: silence and the reason, tried
//! again as a missing one is, since an interface may come back with more.

use super::ear::Ear;
use super::monitor;
use super::{Analysis, BANDS, BandConfig, Capture, Crossing, Crossings, Device, Pick, Refused};
use crate::video::silence::Silence;
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

/// How long after a try began the next one may.
pub const AGAIN: Duration = Duration::from_secs(2);

/// What the input called `name` says, once it was heard and then went, until it is heard again.
pub fn stopped_says(name: &str) -> String {
    format!("{name} stopped: it comes back when it is plugged in again")
}

/// What the input called `name` says when it sends nothing.
pub fn silent_says(name: &str) -> String {
    format!("{name} is not responding: nothing from it for 10 s")
}

type Opened = Result<Capture, Refused>;
type Opener = Arc<dyn Fn() -> Opened + Send + Sync>;
/// What the log and the errors call it, asked as they are written: a listing may have named it since.
type Name = Arc<dyn Fn() -> String + Send + Sync>;

/// One sound input, opened again whenever it goes.
pub struct Steady {
    name: Name,
    open: Opener,
    /// The channel chosen, for every capture there will be.
    pick: Arc<Pick>,
    /// What the patches hear it through, over any number of captures.
    ear: Option<Arc<Ear>>,
    capture: Option<Capture>,
    /// A try in flight.
    opening: Option<mpsc::Receiver<Opened>>,
    /// When the last try began.
    tried: Instant,
    /// How long no block has arrived, from when it was opened.
    silence: Silence,
    /// The samples and the crossings the capture had sent when it was last read.
    samples: u64,
    crossed: u64,
    /// It has been heard since it was chosen.
    heard: bool,
    /// The log has said it is missing, and not yet that it is back.
    missing: bool,
    /// Every crossing since it was chosen, over any number of captures, and the thresholds that
    /// stand open.
    crossings: Crossings,
    open_gates: [bool; BANDS + 1],
    error: Option<String>,
}

impl Steady {
    /// Listen to `device`, on the monitor's channel `whose`, as a left and a right.
    pub fn device(device: &Device, whose: monitor::Source, now: Instant) -> Self {
        let (name, open) = opener(device, None, whose);
        Self::open(name, open, Arc::default(), now)
    }

    /// Listen to one `channel` of `device`, or to all of them mixed ([`super::pick::ALL`]), for a
    /// node.
    pub fn channel(device: &Device, channel: u16, now: Instant) -> Self {
        let pick = Arc::new(Pick::default());
        pick.set(channel);
        let (name, open) = opener(device, Some(Arc::clone(&pick)), monitor::Source::Node);
        Self::open(name, open, pick, now)
    }

    /// Listen to the sound of the NDI source NDI names `name`.
    pub fn ndi(name: &str, now: Instant) -> Self {
        let source = name.to_string();
        let open = move || Capture::open_ndi(&source).map_err(Refused::from);
        let name = format!("the sound of {name}");
        let name = Arc::new(move || name.clone());
        Self::open(name, Arc::new(open), Arc::default(), now)
    }

    fn open(name: Name, open: Opener, pick: Arc<Pick>, now: Instant) -> Self {
        let mut steady = Self {
            name,
            open,
            pick,
            ear: None,
            capture: None,
            opening: None,
            tried: now,
            silence: Silence::new(now),
            samples: 0,
            crossed: 0,
            heard: false,
            missing: false,
            crossings: Crossings::default(),
            open_gates: [false; BANDS + 1],
            error: None,
        };
        steady.attempt(now);
        steady
    }

    /// Have the patches hear it too, through `ear`.
    #[must_use]
    pub fn heard_by(mut self, ear: Arc<Ear>) -> Self {
        self.ear = Some(ear);
        self
    }

    /// Listen to `device` from here on, a node's as [`Self::channel`] is. What was open is let go of
    /// as a cable pulled out lets go of it, and the crossings count on.
    pub fn change_device(&mut self, device: &Device, now: Instant) {
        let pick = Some(Arc::clone(&self.pick));
        (self.name, self.open) = opener(device, pick, monitor::Source::Node);
        (self.heard, self.missing, self.error) = (false, false, None);
        self.let_go();
        self.attempt(now);
    }

    /// Hear `channel` of it from here on. The stream goes on, and nobody else on the device hears of
    /// it.
    pub fn change_channel(&mut self, channel: u16, now: Instant) {
        if self.pick.get() == channel {
            return;
        }
        self.pick.set(channel);
        if self.capture.is_none() && self.opening.is_none() {
            self.attempt(now);
        }
    }

    fn attempt(&mut self, now: Instant) {
        self.tried = now;
        let (tx, rx) = mpsc::channel();
        let (dead, open) = (self.capture.take(), Arc::clone(&self.open));
        let started = std::thread::Builder::new()
            .name("sound input".into())
            .spawn(move || {
                // Let go of first: a device still held is busy.
                drop(dead);
                // A reader gone is no error, and the capture it asked for goes with the send.
                let _ = tx.send(open());
            });
        match started {
            Ok(_) => self.opening = Some(rx),
            Err(e) => self.lost(&Refused::Device(format!("no thread to open it on: {e}"))),
        }
    }

    fn land(&mut self, opened: Opened, now: Instant) {
        match opened {
            Ok(capture) => {
                if let Some(ear) = &self.ear {
                    capture.heard_by(ear);
                }
                self.capture = Some(capture);
                self.silence = Silence::new(now);
                (self.samples, self.crossed) = (0, 0);
            }
            Err(why) => self.lost(&why),
        }
    }

    /// It is not there, for this reason, which the log says once until it is back.
    fn lost(&mut self, refused: &Refused) {
        let (Refused::Device(why) | Refused::Channel(why)) = refused;
        if !std::mem::replace(&mut self.missing, true) {
            log::warn!("{} is missing: {why}", (self.name)());
        }
        self.error = Some(match refused {
            Refused::Device(_) if self.heard => stopped_says(&(self.name)()),
            _ => why.clone(),
        });
        self.let_go();
    }

    /// Whatever stood over its threshold comes under it.
    fn let_go(&mut self) {
        for (band, open) in (0u8..).zip(&mut self.open_gates) {
            if std::mem::take(open) {
                let (down, at) = (false, 0);
                self.crossings.push(Crossing { band, down, at });
            }
        }
    }

    /// The newest analysis, or silence while the input is away. Its crossings count on from one
    /// capture to the next. Never waits.
    pub fn latest(&mut self, now: Instant) -> Analysis {
        if let Some(opening) = &self.opening {
            match opening.try_recv() {
                Ok(opened) => {
                    self.opening = None;
                    self.land(opened, now);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.opening = None,
            }
        }
        let mut analysis = Analysis::default();
        if let Some(capture) = &mut self.capture {
            let gone = capture.gone(now);
            analysis = capture.latest();
            let short = self.pick.missing(&*self.name, capture.channels);
            if analysis.samples != self.samples {
                self.samples = analysis.samples;
                self.silence.heard(now);
                if short.is_none() {
                    self.heard = true;
                    self.error = None;
                    if std::mem::take(&mut self.missing) {
                        log::info!("{} is back", (self.name)());
                    }
                }
            }
            for crossing in analysis.crossings.since(self.crossed).0 {
                self.open_gates[usize::from(crossing.band)] = crossing.down;
                self.crossings.push(crossing);
            }
            self.crossed = analysis.crossings.total;
            let silent = !capture.may_be_silent && self.silence.not_responding(now);
            let refused = gone.map(Refused::Device);
            let refused = refused.or_else(|| short.map(Refused::Channel));
            if refused.is_some() || silent {
                let quiet = silent_says(&(self.name)());
                self.capture = None;
                self.lost(&refused.clone().unwrap_or(Refused::Device(quiet.clone())));
                if refused.is_none() {
                    self.error = Some(quiet);
                }
                analysis = Analysis::default();
            }
        }
        if self.capture.is_none()
            && self.opening.is_none()
            && now.saturating_duration_since(self.tried) >= AGAIN
        {
            self.attempt(now);
        }
        analysis.crossings = self.crossings;
        analysis
    }

    /// The device open, or `None` while it is away.
    pub fn capture(&self) -> Option<&Capture> {
        self.capture.as_ref()
    }

    /// Hand the open device the levels its thresholds fire at, where each band listens, whether
    /// anything reads its beat and how loudly it is heard. One that comes back knows none of them
    /// until the next of these.
    pub fn set(&self, levels: [f32; BANDS + 1], config: [BandConfig; BANDS]) {
        if let Some(capture) = &self.capture {
            capture.set_thresholds(levels);
            capture.set_config(config);
        }
    }

    pub fn want_beat(&self, wanted: bool) {
        if let Some(capture) = &self.capture {
            capture.want_beat(wanted);
        }
    }

    pub fn set_monitor(&self, volume: f32) {
        if let Some(capture) = &self.capture {
            capture.set_monitor(volume);
        }
    }

    /// Why nothing is heard.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// What opens `device` and what it is called: every channel it has and the one picked, or a left and a
/// right.
fn opener(device: &Device, pick: Option<Arc<Pick>>, whose: monitor::Source) -> (Name, Opener) {
    let device = device.clone();
    let named = device.clone();
    let name = Arc::new(move || named.called());
    #[cfg(test)]
    if let Some(bench) = bench::installed() {
        return (name, Arc::new(move || bench.open(&device, pick.as_ref())));
    }
    let open = move || Capture::open_device(&device, pick.as_ref(), whose);
    (name, Arc::new(open))
}

/// A machine whose sound inputs are the test's to plug in, in place of the real one's.
#[cfg(test)]
pub mod bench {
    use super::*;
    use crate::audio::Fault;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    type Analyze = Box<dyn FnMut(&[f32]) + Send>;

    #[derive(Default)]
    struct Machine {
        /// Each and how many channels it has.
        plugged: BTreeMap<String, u16>,
        /// Every device asked for, in turn, there or not.
        asked: Vec<String>,
        /// What is open: its device, what it hands blocks to and where it says it has gone.
        open: Vec<(String, Analyze, Fault)>,
        /// Samples played so far, so one block goes on from the last.
        played: usize,
    }

    #[derive(Clone, Default)]
    pub struct Bench(Arc<Mutex<Machine>>);

    thread_local! {
        pub(super) static INSTALLED: RefCell<Option<Bench>> = const { RefCell::new(None) };
    }

    pub(super) fn installed() -> Option<Bench> {
        INSTALLED.with_borrow(Clone::clone)
    }

    /// Every input opened from this thread is the one answered's from here on.
    pub fn install() -> Bench {
        let bench = Bench::default();
        INSTALLED.set(Some(bench.clone()));
        bench
    }

    fn key(device: &Device) -> String {
        match device {
            Device::Default => "default".to_string(),
            Device::Pulse { name } => name.clone(),
        }
    }

    impl Bench {
        pub(super) fn open(&self, device: &Device, pick: Option<&Arc<Pick>>) -> Opened {
            let name = key(device);
            let mut machine = self.0.lock().unwrap();
            machine.asked.push(name.clone());
            let Some(&channels) = machine.plugged.get(&name) else {
                return Err(Refused::Device(format!("{name} is not plugged in")));
            };
            crate::audio::check(pick, device, channels)?;
            let pick = pick.cloned().unwrap_or_default();
            let (capture, analyze) = Capture::pretend(&name, channels, pick);
            let fault = Arc::clone(&capture.fault);
            machine.open.push((name, Box::new(analyze), fault));
            Ok(capture)
        }

        pub fn plug(&self, name: &str) {
            self.plug_wide(name, 1);
        }

        pub fn plug_wide(&self, name: &str, channels: u16) {
            let mut machine = self.0.lock().unwrap();
            machine.plugged.insert(name.to_string(), channels);
        }

        /// Pull it out: whoever hears it is told.
        pub fn unplug(&self, name: &str) {
            let mut machine = self.0.lock().unwrap();
            machine.plugged.remove(name);
            for (_, _, fault) in machine.open.extract_if(.., |(n, ..)| n == name) {
                *fault.lock().unwrap() = Some("pulled out".to_string());
            }
        }

        /// A block of a loud low tone on every channel of everything open.
        pub fn sound(&self) {
            self.play(&[]);
        }

        /// A block of `tones`, each a frequency and how loud, one a channel. A channel past them has
        /// the last.
        pub fn play(&self, tones: &[(f32, f32)]) {
            let mut machine = self.0.lock().unwrap();
            let machine = &mut *machine;
            let from = machine.played;
            machine.played += 2048;
            for (name, analyze, _) in &mut machine.open {
                let channels = usize::from(machine.plugged[name]);
                let sample = |i: usize| {
                    let at = (i % channels).min(tones.len().saturating_sub(1));
                    let (hz, loud) = tones.get(at).copied().unwrap_or((90.0, 1.0));
                    let turns = (from + i / channels) as f32 * hz / 48_000.0;
                    (turns.fract() * std::f32::consts::TAU).sin() * loud
                };
                analyze(&(0..2048 * channels).map(sample).collect::<Vec<_>>());
            }
        }

        pub fn asked(&self) -> Vec<String> {
            self.0.lock().unwrap().asked.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bench::Bench;
    use super::*;

    fn usb() -> Device {
        Device::Pulse {
            name: "usb".to_string(),
        }
    }

    /// Read it at `now` until the try in flight has landed.
    fn settle(steady: &mut Steady, now: Instant) -> Analysis {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let analysis = steady.latest(now);
            if steady.opening.is_none() {
                return analysis;
            }
            assert!(Instant::now() < deadline, "no try landed");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn listen(bench: &Bench, device: &Device, now: Instant) -> Steady {
        let open = bench.clone();
        let wanted = device.clone();
        let open = Arc::new(move || open.open(&wanted, None));
        let name = Arc::new(|| "the test's input".to_string());
        Steady::open(name, open, Arc::default(), now)
    }

    /// **An input that is not there yet is heard once it is, and one pulled out comes back**: tried
    /// every two seconds and no oftener, silent meanwhile, with the reason said, and the same device
    /// each time.
    #[test]
    fn a_sound_input_that_goes_comes_back() {
        let bench = Bench::default();
        let start = Instant::now();
        let at = |s: f32| start + Duration::from_secs_f32(s);
        let mut steady = listen(&bench, &usb(), start);
        settle(&mut steady, at(0.0));
        assert_eq!(steady.error(), Some("usb is not plugged in"));
        assert!(steady.missing, "said in the log");
        for tenth in 1..60 {
            settle(&mut steady, at(tenth as f32 / 10.0));
        }
        assert_eq!(bench.asked().len(), 3, "at 0, 2 and 4 seconds");

        bench.plug("usb");
        settle(&mut steady, at(6.0));
        assert!(steady.capture().is_some());
        assert!(steady.missing, "open is not yet heard");
        bench.sound();
        assert!(settle(&mut steady, at(6.1)).rms > 0.5);
        assert_eq!(steady.error(), None);
        assert!(!steady.missing, "back, said once");

        bench.unplug("usb");
        assert_eq!(settle(&mut steady, at(7.0)).rms, 0.0, "silent at once");
        let stopped = stopped_says("the test's input");
        assert_eq!(steady.error(), Some(&*stopped));
        settle(&mut steady, at(9.5));
        assert_eq!(steady.error(), Some(&*stopped), "one reason throughout");
        bench.plug("usb");
        settle(&mut steady, at(12.0));
        bench.sound();
        assert!(settle(&mut steady, at(12.1)).rms > 0.5);
        assert_eq!(steady.error(), None);
        assert!(bench.asked().iter().all(|name| name == "usb"));
    }

    /// Every *Down* has its *Up* over a cable pulled out, and the crossings count on through the
    /// capture that comes after.
    #[test]
    fn a_threshold_is_not_left_open() {
        let bench = Bench::default();
        bench.plug("usb");
        let now = Instant::now();
        let mut steady = listen(&bench, &usb(), now);
        let mut seen = 0;
        let mut read = |steady: &mut Steady, now| -> Vec<(u8, bool)> {
            let crossings = settle(steady, now).crossings;
            let new = crossings.since(seen).0;
            let new = new.map(|c| (c.band, c.down)).collect();
            seen = crossings.total;
            new
        };
        let levels = [0.2, f32::INFINITY, f32::INFINITY, f32::INFINITY];
        assert_eq!(read(&mut steady, now), []);
        steady.set(levels, crate::audio::bands::DEFAULT);
        bench.sound();
        assert_eq!(read(&mut steady, now), [(0, true)]);
        bench.unplug("usb");
        assert_eq!(read(&mut steady, now), [(0, false)]);
        assert_eq!(read(&mut steady, now), []);
        bench.plug("usb");
        assert_eq!(read(&mut steady, now + AGAIN), []);
        steady.set(levels, crate::audio::bands::DEFAULT);
        bench.sound();
        assert_eq!(read(&mut steady, now + AGAIN), [(0, true)]);
    }

    /// An input that stops sending without a word is opened again after ten seconds. What this
    /// computer plays may be silent for as long as it likes.
    #[test]
    fn an_input_that_sends_nothing_is_opened_again() {
        let bench = Bench::default();
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        for (device, tries) in [(usb(), 2), (Device::system(), 1)] {
            let bench = if device.is_system() {
                Bench::default()
            } else {
                bench.clone()
            };
            let Device::Pulse { name } = &device else {
                unreachable!()
            };
            bench.plug(name);
            let mut steady = listen(&bench, &device, start);
            settle(&mut steady, at(0));
            settle(&mut steady, at(9));
            assert_eq!(steady.error(), None);
            settle(&mut steady, at(10));
            assert_eq!(steady.error().is_some(), tries == 2);
            settle(&mut steady, at(13));
            assert_eq!(bench.asked().len(), tries);
        }
    }

    /// Nobody reads it any more, so nothing is tried any more.
    #[test]
    fn one_let_go_of_is_tried_no_more() {
        let bench = Bench::default();
        let mut steady = listen(&bench, &usb(), Instant::now());
        settle(&mut steady, Instant::now());
        drop(steady);
        std::thread::sleep(AGAIN + Duration::from_millis(200));
        assert_eq!(bench.asked().len(), 1);
    }

    /// Let `steady` hear `blocks` of `tones`, and what crossed meanwhile.
    fn hear(
        steady: &mut Steady,
        bench: &Bench,
        tones: &[(f32, f32)],
        blocks: usize,
    ) -> (Analysis, Vec<(u8, bool)>) {
        let now = Instant::now();
        let seen = settle(steady, now).crossings.total;
        for _ in 0..blocks {
            bench.play(tones);
            settle(steady, now);
        }
        let analysis = settle(steady, now);
        let new = analysis.crossings.since(seen).0.map(|c| (c.band, c.down));
        (analysis, new.collect())
    }

    fn channel(bench: &Bench, channel: u16) -> Steady {
        bench::INSTALLED.set(Some(bench.clone()));
        Steady::channel(&usb(), channel, Instant::now())
    }

    /// Whole turns to a block, so every block is as loud.
    const KICK: (f32, f32) = (93.75, 1.0);
    const VOICE: (f32, f32) = (1500.0, 0.5);
    const NONE: (f32, f32) = (0.0, 0.0);

    /// **Two readers of one interface each hear their own input, and one of all of them the mix.**
    #[test]
    fn a_channel_is_heard_alone() {
        let bench = Bench::default();
        bench.plug_wide("usb", 4);
        let tones = [KICK, NONE, VOICE, NONE];
        let mut heard = [1, 3, 2, super::super::pick::ALL].map(|n| channel(&bench, n));
        let [kick, voice, nothing, all] = &mut heard;
        for steady in [&mut *kick, voice, nothing, all] {
            settle(steady, Instant::now());
        }
        let kick = hear(kick, &bench, &tones, 6).0;
        let [voice, nothing, all] = [voice, nothing, all].map(|s| s.latest(Instant::now()));
        let near = |a: f32, b: f32| (a - b).abs() < 0.03;
        assert!(near(kick.rms, 0.707) && near(voice.rms, 0.354));
        assert_eq!((nothing.rms, nothing.peak), (0.0, 0.0));
        assert!(near(
            all.rms,
            (0.707f32.powi(2) + 0.354f32.powi(2)).sqrt() / 4.0
        ));
        let loudest = |a: &Analysis| {
            (1..200).max_by(|&i, &j| a.raw_spectrum[i].total_cmp(&a.raw_spectrum[j]))
        };
        assert_eq!(loudest(&kick), Some(2), "94 Hz");
        assert_eq!(loudest(&voice), Some(32), "1500 Hz");
        assert!(kick.raw_spectrum[32] < 0.01 && voice.raw_spectrum[2] < 0.01);
        assert!(voice.waveform.iter().any(|s| s.abs() > 0.4));
    }

    /// **Changing the channel is no event**: what stood open is closed, no band is set off by the
    /// change, and a sound that was going on already fires only once it has stopped and come again.
    #[test]
    fn a_change_of_channel_fires_nothing() {
        let bench = Bench::default();
        bench.plug_wide("usb", 3);
        let mut steady = channel(&bench, 1);
        settle(&mut steady, Instant::now());
        steady.set([0.3, 0.3, 0.2, 0.1], crate::audio::bands::DEFAULT);
        let tones = [KICK, NONE, KICK];
        hear(&mut steady, &bench, &tones, 12);
        assert_eq!(steady.open_gates, [true, false, false, true]);

        let now = Instant::now();
        steady.change_channel(2, now);
        let (analysis, mut fired) = hear(&mut steady, &bench, &tones, 12);
        fired.sort_unstable();
        assert_eq!(fired, [(0, false), (3, false)]);
        assert!(analysis.rms < 0.001);

        steady.change_channel(3, now);
        let (analysis, fired) = hear(&mut steady, &bench, &tones, 12);
        assert_eq!(fired, [], "it was loud already");
        assert!(analysis.rms > 0.5);
        // Its own sudden end and start are in every band, so only its own two are read.
        let mut own = |tones| {
            let mut fired = hear(&mut steady, &bench, tones, 12).1;
            fired.retain(|(band, _)| [0, 3].contains(band));
            fired.sort_unstable();
            fired
        };
        assert_eq!(own(&[NONE]), [], "nothing fired, so nothing ends");
        assert_eq!(own(&tones), [(0, true), (3, true)], "it came in");
        assert_eq!(bench.asked().len(), 1, "one stream throughout");
    }

    /// A channel the device has not is silence and says so, and is heard once the device has it.
    #[test]
    fn a_channel_that_is_not_there_is_silence() {
        let bench = Bench::default();
        bench.plug_wide("usb", 2);
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut steady = channel(&bench, 5);
        settle(&mut steady, start);
        assert_eq!(steady.error(), Some("no channel 5: usb has 2 channels"));
        steady.change_channel(2, start);
        settle(&mut steady, start);
        assert!(hear(&mut steady, &bench, &[KICK], 3).0.rms > 0.5);
        assert_eq!(steady.error(), None);

        steady.change_channel(3, start);
        assert_eq!(settle(&mut steady, start).rms, 0.0);
        assert_eq!(steady.error(), Some("no channel 3: usb has 2 channels"));
        bench.unplug("usb");
        bench.plug_wide("usb", 8);
        settle(&mut steady, at(20));
        bench.play(&[KICK]);
        assert!(settle(&mut steady, at(20)).rms > 0.5);
        assert_eq!(steady.error(), None);
    }

    /// Another device goes on from the crossings of the one before, with nothing left open.
    #[test]
    fn a_change_of_device_leaves_nothing_open() {
        let bench = Bench::default();
        bench.plug("usb");
        bench.plug("default");
        let mut steady = channel(&bench, 1);
        settle(&mut steady, Instant::now());
        let levels = [0.3, f32::INFINITY, f32::INFINITY, f32::INFINITY];
        steady.set(levels, crate::audio::bands::DEFAULT);
        assert_eq!(hear(&mut steady, &bench, &[KICK], 6).1, [(0, true)]);
        let seen = steady.crossings.total;
        let now = Instant::now();
        steady.change_device(&Device::Default, now);
        let crossings = settle(&mut steady, now).crossings;
        let new: Vec<_> = crossings.since(seen).0.map(|c| (c.band, c.down)).collect();
        assert_eq!(new, [(0, false)]);
        steady.set(levels, crate::audio::bands::DEFAULT);
        assert_eq!(hear(&mut steady, &bench, &[KICK], 6).1, [(0, true)]);
        assert_eq!(bench.asked(), ["usb", "default"]);
    }
}
