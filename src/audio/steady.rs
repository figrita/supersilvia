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

use super::monitor;
use super::{Analysis, BANDS, BandConfig, Capture, Crossing, Crossings, Device};
use crate::video::silence::Silence;
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

/// How long after a try began the next one may.
pub const AGAIN: Duration = Duration::from_secs(2);

/// What an input that was heard and then went says until it is heard again.
pub const STOPPED_SAYS: &str = "the sound input stopped: it comes back when it is plugged in again";

/// What an input that sends nothing says.
pub const SILENT_SAYS: &str = "the sound input is not responding: nothing from it for 10 s";

type Opener = Arc<dyn Fn() -> Result<Capture, String> + Send + Sync>;

/// One sound input, opened again whenever it goes.
pub struct Steady {
    /// What the log calls it.
    name: String,
    open: Opener,
    capture: Option<Capture>,
    /// A try in flight.
    opening: Option<mpsc::Receiver<Result<Capture, String>>>,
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
    /// Listen to `device`, on the monitor's channel `whose`.
    pub fn device(device: &Device, whose: monitor::Source, now: Instant) -> Self {
        let name = match device {
            Device::Default => "the default sound input".to_string(),
            system if system.is_system() => "the system audio".to_string(),
            Device::Pulse { name } => format!("the sound input {name}"),
        };
        let device = device.clone();
        #[cfg(test)]
        if let Some(bench) = bench::installed() {
            return Self::open(name, Arc::new(move || bench.open(&device)), now);
        }
        let open = move || Capture::open_device(&device, whose);
        Self::open(name, Arc::new(open), now)
    }

    /// Listen to the sound of the NDI source NDI names `name`.
    pub fn ndi(name: &str, now: Instant) -> Self {
        let source = name.to_string();
        let open = move || Capture::open_ndi(&source);
        Self::open(format!("the sound of {name}"), Arc::new(open), now)
    }

    fn open(name: String, open: Opener, now: Instant) -> Self {
        let mut steady = Self {
            name,
            open,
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
            Err(e) => self.lost(&format!("no thread to open it on: {e}")),
        }
    }

    fn land(&mut self, opened: Result<Capture, String>, now: Instant) {
        match opened {
            Ok(capture) => {
                self.capture = Some(capture);
                self.silence = Silence::new(now);
                (self.samples, self.crossed) = (0, 0);
            }
            Err(why) => self.lost(&why),
        }
    }

    /// It is not there, for this reason, which the log says once until it is back.
    fn lost(&mut self, why: &str) {
        if !std::mem::replace(&mut self.missing, true) {
            log::warn!("{} is missing: {why}", self.name);
        }
        self.error = Some(if self.heard { STOPPED_SAYS } else { why }.to_string());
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
            if analysis.samples != self.samples {
                self.samples = analysis.samples;
                self.silence.heard(now);
                self.heard = true;
                self.error = None;
                if std::mem::take(&mut self.missing) {
                    log::info!("{} is back", self.name);
                }
            }
            for crossing in analysis.crossings.since(self.crossed).0 {
                self.open_gates[usize::from(crossing.band)] = crossing.down;
                self.crossings.push(crossing);
            }
            self.crossed = analysis.crossings.total;
            let silent = !capture.may_be_silent && self.silence.not_responding(now);
            if let Some(why) = gone.or_else(|| silent.then(|| SILENT_SAYS.to_string())) {
                self.capture = None;
                self.lost(&why);
                if silent {
                    self.error = Some(SILENT_SAYS.to_string());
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

/// A machine whose sound inputs are the test's to plug in, in place of the real one's.
#[cfg(test)]
pub mod bench {
    use super::*;
    use crate::audio::Fault;
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    type Analyze = Box<dyn FnMut(&[f32]) + Send>;

    #[derive(Default)]
    struct Machine {
        plugged: BTreeSet<String>,
        /// Every device asked for, in turn, there or not.
        asked: Vec<String>,
        /// What is open: its device, what it hands blocks to and where it says it has gone.
        open: Vec<(String, Analyze, Fault)>,
    }

    #[derive(Clone, Default)]
    pub struct Bench(Arc<Mutex<Machine>>);

    thread_local! {
        static INSTALLED: RefCell<Option<Bench>> = const { RefCell::new(None) };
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
        pub(super) fn open(&self, device: &Device) -> Result<Capture, String> {
            let name = key(device);
            let mut machine = self.0.lock().unwrap();
            machine.asked.push(name.clone());
            if !machine.plugged.contains(&name) {
                return Err(format!("{name} is not plugged in"));
            }
            let (capture, analyze) = Capture::pretend(&name);
            let fault = Arc::clone(&capture.fault);
            machine.open.push((name, Box::new(analyze), fault));
            Ok(capture)
        }

        pub fn plug(&self, name: &str) {
            self.0.lock().unwrap().plugged.insert(name.to_string());
        }

        /// Pull it out: whoever hears it is told.
        pub fn unplug(&self, name: &str) {
            let mut machine = self.0.lock().unwrap();
            machine.plugged.remove(name);
            for (_, _, fault) in machine.open.extract_if(.., |(n, ..)| n == name) {
                *fault.lock().unwrap() = Some("pulled out".to_string());
            }
        }

        /// A block of a loud low tone on everything open.
        pub fn sound(&self) {
            let block: Vec<f32> = (0..2048)
                .map(|i| (i as f32 * std::f32::consts::TAU * 90.0 / 48_000.0).sin())
                .collect();
            for (_, analyze, _) in &mut self.0.lock().unwrap().open {
                analyze(&block);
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
        let open = Arc::new(move || open.open(&wanted));
        Steady::open("the test's input".to_string(), open, now)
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
        assert_eq!(steady.error(), Some(STOPPED_SAYS));
        settle(&mut steady, at(9.5));
        assert_eq!(steady.error(), Some(STOPPED_SAYS), "one reason throughout");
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
}
