// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: the synths of the Example Library, as they are bundled: added to a project and played,
//! by their own tune and by a keyboard's messages, to the samples that are heard. Time is stepped,
//! and no keyboard and no speakers are opened.

use std::sync::{Mutex, MutexGuard, PoisonError};
use supersilvia::audio::Monitor;
use supersilvia::audio::monitor::Listening;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::examples::EXAMPLES;
use supersilvia::graph::{ControlValue, NodeId};
use supersilvia::midi::{Device, Kind, Message, Wire};
use supersilvia::{App, Command};

const ANALOG: &str = "Analog synth";
const FM: &str = "FM electric piano";

/// Notes that are far from one another and none an overtone of another's.
const CHORD: [u8; 8] = [45, 52, 57, 60, 64, 67, 71, 76];

struct Show {
    app: App,
    tape: Listening,
    now: f64,
    _alone: MutexGuard<'static, ()>,
}

impl Show {
    /// The example of this title, by itself in a project, and nothing played yet.
    fn new(title: &str) -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut app = App::headless();
        let index = EXAMPLES.iter().position(|e| e.title == title);
        app.add_example(index.expect("an example of that title"));
        Self {
            app,
            tape: Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0)),
            now: 0.0,
            _alone: alone,
        }
    }

    /// The nodes of a kind, in the order they were made.
    fn all(&self, slug: &str) -> Vec<NodeId> {
        let nodes = self.app.graph().iter();
        let mut found: Vec<NodeId> = (nodes.filter(|(_, n)| n.def.slug == slug))
            .map(|(id, _)| id)
            .collect();
        found.sort();
        found
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).unwrap();
    }

    fn option(&mut self, node: NodeId, key: &'static str, value: &str) {
        let value = value.to_string();
        let set = Command::SetOption { node, key, value };
        self.app.apply(set).unwrap();
    }

    /// A key goes down, or up at a velocity of 0.
    fn key(&mut self, note: u8, velocity: u8) {
        let on = velocity > 0;
        let kind = Kind::Note { note, on, velocity };
        let message = Message { channel: 0, kind };
        let wire = Wire::Message(Device(1), message, None);
        self.app.apply_midi_wire(wire);
    }

    /// The left of the next `seconds`, at 60 ticks a second.
    fn play(&mut self, seconds: f64) -> Vec<f32> {
        for _ in 0..(seconds * 60.0).round() as u32 {
            self.app.tick(1.0 / 60.0);
            self.now += 1.0 / 60.0;
        }
        assert!(self.app.faults().is_empty(), "{:?}", self.app.faults());
        self.tape.take(self.now).iter().map(|s| s[0]).collect()
    }
}

fn hz(note: f64) -> f64 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().map(|v| v.abs()).fold(0.0, f32::max)
}

/// How much of a stretch is at `hz`, through a window that keeps what is beside it out.
fn power_at(sound: &[f32], hz: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let (mut s, mut c) = (0.0, 0.0);
    for (i, v) in sound.iter().enumerate() {
        let window = 1.0 - (i as f64 / sound.len() as f64 * tau).cos();
        let (sin, cos) = (i as f64 * hz / 48_000.0 * tau).sin_cos();
        s += f64::from(*v) * window * sin;
        c += f64::from(*v) * window * cos;
    }
    s.hypot(c) * 2.0 / sound.len() as f64
}

/// How much of a note is in a stretch, where the two Tones of it are a little out of tune.
fn power_of(sound: &[f32], note: u8) -> f64 {
    let cents = (-6..=6).map(|cents| f64::from(note) + f64::from(cents) / 100.0);
    cents.map(|n| power_at(sound, hz(n))).fold(0.0, f64::max)
}

/// Each plays as it opens, a chord a bar, never as loud as can be, and the same each time.
#[test]
fn a_synth_plays_its_tune_the_same_to_the_bit() {
    for title in [ANALOG, FM] {
        let first = Show::new(title).play(4.5);
        for (bar, sound) in first.chunks(4 * 48_000).enumerate() {
            assert!(peak(sound) > 0.1, "{title}: bar {bar} is quiet");
        }
        assert!(peak(&first) < 0.9, "{title}: {}", peak(&first));
        let again = Show::new(title).play(4.5);
        assert!(first == again, "{title}: another time is another sound");
    }
}

/// The first key takes over from the tune, which is not heard again.
#[test]
fn a_key_takes_over_from_the_tune() {
    for title in [ANALOG, FM] {
        for before in [0.0, 1.0] {
            let mut show = Show::new(title);
            show.play(before);
            show.key(81, 127);
            show.play(1.0);
            let held = show.play(0.5);
            let (key, tune) = (power_of(&held, 81), power_of(&held, 57));
            assert!(key > 0.01, "{title} after {before} s: {key}");
            assert!(tune < key * 0.01, "{title} after {before} s: {tune}");
            show.key(81, 0);
            show.play(3.0);
            let after = peak(&show.play(1.0));
            assert!(after < 1e-4, "{title} after {before} s: {after}");
        }
    }
}

/// Eight keys as hard as they go, held, are all heard and are not clipped.
#[test]
fn eight_held_notes_are_not_clipped() {
    for title in [ANALOG, FM] {
        let mut show = Show::new(title);
        for note in CHORD {
            show.key(note, 127);
        }
        let sound = show.play(3.0);
        assert!(peak(&sound) < 0.9, "{title}: {}", peak(&sound));
        for note in CHORD {
            let power = power_of(&sound[48_000..96_000], note);
            assert!(power > 0.005, "{title}: {note} is {power}");
        }
    }
}

/// Two voices glide at once, one up and one down, each from its own last note to its own next: half
/// way there each is half way, and nothing is at either end.
#[test]
fn each_voice_glides_from_its_own_note() {
    let mut show = Show::new(ANALOG);
    let (tones, glide) = (show.all("tone"), show.all("slew")[0]);
    // The first Tone alone, a sine at the key's own pitch.
    show.option(tones[0], "waveform", "sine");
    show.set(tones[1], "level", 0.0);
    show.set(tones[2], "level", 0.0);
    let hiss = show.all("hiss")[0];
    show.set(hiss, "level", 0.0);
    let pitch = show.app.graph().connections().iter();
    let pitch = pitch.filter(|c| c.to.node == tones[0] && c.to.key == "pitch");
    let pitch = pitch.map(|c| c.from.node).next().unwrap();
    show.set(pitch, "c", 0.0);
    // The others are taken, so there are two to play with.
    for low in 20..34 {
        show.key(low, 1);
    }
    show.option(glide, "shape", "rate");
    let pace = |show: &mut Show, semitones: f32| {
        show.set(glide, "rise", semitones);
        show.set(glide, "fall", semitones);
    };
    pace(&mut show, 1000.0);
    for note in [57, 69] {
        show.key(note, 100);
        show.play(0.2);
    }
    for note in [57, 69] {
        show.key(note, 0);
        show.play(0.1);
    }
    pace(&mut show, 4.0);
    show.key(61, 100);
    show.key(65, 100);
    show.play(0.4);
    let middle = show.play(0.2);
    show.play(1.0);
    let end = show.play(0.2);
    let of = |sound: &[f32]| [57, 59, 61, 65, 67, 69].map(|n| power_at(sound, hz(f64::from(n))));
    let (middle, end) = (of(&middle), of(&end));
    for (sound, there) in [(middle, [1, 4]), (end, [2, 3])] {
        for (i, power) in sound.iter().enumerate() {
            let loudest = sound[there[0]].min(sound[there[1]]);
            assert!(loudest > 0.02);
            assert!(there.contains(&i) || *power < loudest * 0.1);
        }
    }
}

/// Of the FM synth a harder key is not only louder: more of it is over the key's own pitch.
#[test]
fn a_harder_key_is_brighter() {
    let bright = |velocity: u8| {
        let mut show = Show::new(FM);
        show.key(57, velocity);
        let sound = show.play(0.5);
        let over = (2..12).map(|n| power_at(&sound, hz(57.0) * f64::from(n)));
        over.map(|p| p * p).sum::<f64>().sqrt() / power_at(&sound, hz(57.0))
    };
    let (soft, hard) = (bright(30), bright(127));
    assert!(hard > soft * 2.0, "soft {soft}, hard {hard}");
}
