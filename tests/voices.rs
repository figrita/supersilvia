// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a patch played with several notes at once, from a keyboard's messages to the samples
//! that are heard. Time is stepped, and no keyboard and no speakers are opened.

#[path = "common/mod.rs"]
mod common;

use common::{add_on, connect};
use std::sync::{Mutex, MutexGuard, PoisonError};
use supersilvia::audio::Monitor;
use supersilvia::audio::monitor::Listening;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId, PortRef};
use supersilvia::midi::{Device, Kind, Message, Wire};
use supersilvia::{App, Command};

/// Samples in a tick.
const TICK: usize = 800;

/// A keyboard into a Tone with an Envelope, and a Sound Out that a file is listening to.
struct Show {
    app: App,
    tape: Listening,
    now: f64,
    notes: NodeId,
    envelope: NodeId,
    tone: NodeId,
    end: NodeId,
    _alone: MutexGuard<'static, ()>,
}

impl Show {
    fn new() -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut app = App::headless();
        let on = app.graph().default_workspace();
        let mut add = |slug| add_on(&mut app, slug, on);
        let (notes, envelope) = (add("notes"), add("envelope"));
        let (tone, end) = (add("tone"), add("soundout"));
        let mut show = Self {
            app,
            tape: Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0)),
            now: 0.0,
            notes,
            envelope,
            tone,
            end,
            _alone: alone,
        };
        show.cable(notes, "pitch", tone, "pitch");
        show.cable(notes, "gate", envelope, "gate");
        show.cable(envelope, "sound", tone, "level");
        show.cable(tone, "sound", end, "left");
        show.set(end, "level", 1.0);
        show.set(envelope, "release", 0.02);
        show
    }

    fn add(&mut self, slug: &'static str) -> NodeId {
        let on = self.app.graph().default_workspace();
        add_on(&mut self.app, slug, on)
    }

    fn cable(&mut self, from: NodeId, out: &'static str, to: NodeId, input: &'static str) {
        connect(&mut self.app, (from, out), (to, input));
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

    /// A key of the first keyboard goes down, or up at a velocity of 0.
    fn key(&mut self, note: u8, velocity: u8) {
        let on = velocity > 0;
        let kind = Kind::Note { note, on, velocity };
        let message = Message { channel: 0, kind };
        let wire = Wire::Message(Device(1), message, None);
        self.app.apply_midi_wire(wire);
    }

    /// The left of the next `ticks` ticks at 60 a second.
    fn play(&mut self, ticks: u32) -> Vec<f32> {
        for _ in 0..ticks {
            self.app.tick(1.0 / 60.0);
            self.now += 1.0 / 60.0;
        }
        self.tape.take(self.now).iter().map(|s| s[0]).collect()
    }

    fn voices(&self, node: NodeId, out: &'static str) -> usize {
        let port = PortRef::new(node, out);
        self.app.snapshot().voices.get(&port).copied().unwrap_or(0)
    }

    fn list(&self, key: &'static str) -> Vec<f64> {
        self.app.snapshot().lists[&PortRef::new(self.notes, key)].clone()
    }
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

const A: f64 = 440.0;
const C: f64 = 554.365;

/// A patch is as wide as the keyboard's lists, to the node that adds the voices up; and what leaves
/// the keyboard says which note is whose.
#[test]
fn a_patch_has_as_many_voices_as_its_notes() {
    let mut show = Show::new();
    let echo = show.add("echo");
    show.cable(show.tone, "sound", echo, "input");
    show.cable(echo, "sound", show.end, "right");
    show.key(69, 127);
    show.key(73, 64);
    show.play(2);
    assert_eq!(show.voices(show.envelope, "sound"), 8);
    assert_eq!(show.voices(show.tone, "sound"), 8);
    assert_eq!(show.voices(echo, "sound"), 1);
    assert_eq!(show.list("note")[..3], [69.0, 73.0, 73.0]);
    assert_eq!(show.list("velocity")[..3], [1.0, 64.0 / 127.0, 0.0]);
    assert!((show.list("pitch")[1] - C).abs() < 0.001);
    assert_eq!(show.list("gate")[..3], [1.0, 1.0, 0.0]);
    show.option(show.notes, "voices", "3");
    show.play(4);
    assert_eq!(show.voices(show.tone, "sound"), 3);
}

/// Letting go of one note of a chord is of that one alone: once it has died away, what is heard is
/// to the bit what the other makes by itself. So the rest are no louder for it either.
#[test]
fn letting_go_of_a_note_leaves_the_others_alone() {
    let play = |chord: bool| {
        let mut show = Show::new();
        show.key(69, 100);
        show.play(10);
        if chord {
            show.key(73, 100);
        }
        let both = show.play(30);
        if chord {
            show.key(73, 0);
        }
        show.play(30);
        (both, show.play(30))
    };
    let ((chord, left), (_, alone)) = (play(true), play(false));
    let end = &chord[chord.len() / 2..];
    assert!(power_at(end, A) > 0.1 && power_at(end, C) > 0.1);
    assert!(peak(&alone) > 0.1);
    assert_eq!(left, alone);
}

/// Each note has an envelope of its own: one that was struck a while ago has died down while one that
/// is new is as loud as it gets.
#[test]
fn each_note_has_an_envelope_of_its_own() {
    let mut show = Show::new();
    show.set(show.envelope, "sustain", 0.0);
    show.set(show.envelope, "decay", 0.3);
    show.key(69, 100);
    let first = show.play(6);
    show.play(60);
    show.key(73, 100);
    let second = show.play(6);
    assert!(power_at(&first, A) > 0.15);
    assert!(
        power_at(&second, A) < 0.005,
        "the A has died away, and is not struck again"
    );
    assert!(power_at(&second, C) > 0.15);
}

/// And a filter of its own: two saws, one just struck and bright, one old and dull.
#[test]
fn each_note_has_a_filter_of_its_own() {
    let mut show = Show::new();
    let (filter, sweep) = (show.add("filter"), show.add("envelope"));
    show.option(show.tone, "waveform", "saw");
    show.set(sweep, "sustain", 0.0);
    show.set(sweep, "decay", 0.3);
    let up = show.add("formula");
    show.app
        .apply(Command::SetFormula {
            node: up,
            key: "formula",
            text: "200 + a * 8000".to_string(),
        })
        .unwrap();
    show.cable(show.notes, "gate", sweep, "gate");
    show.cable(sweep, "sound", up, "a");
    show.cable(up, "output", filter, "cutoff");
    show.cable(show.tone, "sound", filter, "input");
    show.cable(filter, "sound", show.end, "left");
    show.key(69, 100);
    let first = show.play(6);
    show.play(60);
    show.key(73, 100);
    let second = show.play(6);
    // The sixth of each: 2640 Hz and 3326 Hz.
    assert!(power_at(&first, A * 6.0) > 0.01);
    assert!(power_at(&second, A * 6.0) < 0.001, "the A stays dull");
    assert!(power_at(&second, C * 6.0) > 0.01, "the C begins bright");
    assert!(power_at(&second, A) > 0.02, "and the A is still held");
}

/// The same key up and down again within a tick is a new note.
#[test]
fn a_quick_repeat_is_heard() {
    let mut show = Show::new();
    show.set(show.envelope, "sustain", 0.0);
    show.set(show.envelope, "decay", 0.1);
    show.key(69, 100);
    show.play(40);
    assert!(peak(&show.play(5)) < 0.001);
    show.key(69, 0);
    show.key(69, 100);
    assert!(peak(&show.play(5)) > 0.15);
}

/// A tenth of a second of a chord that comes and goes, the same each time.
#[test]
fn a_chord_repeats_to_the_bit() {
    let play = || {
        let mut show = Show::new();
        show.option(show.notes, "voices", "4");
        let mut all = Vec::new();
        for note in [60, 64, 67, 71, 74, 60] {
            show.key(note, 90);
            all.extend(show.play(4));
            show.key(note - 3, 0);
            all.extend(show.play(3));
        }
        all
    };
    let first = play();
    assert!(first.len() > 40 * TICK);
    assert!(peak(&first) > 0.1);
    assert_eq!(first, play());
}

/// More voices while a note is held: it goes on, with no step in what is heard past the steepest the
/// note itself has.
#[test]
fn another_number_of_voices_is_faded() {
    let mut show = Show::new();
    show.key(69, 100);
    let before = show.play(30);
    show.option(show.notes, "voices", "2");
    let after = show.play(30);
    let step = |s: &[f32]| {
        s.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    };
    // One of two is twice as loud as one of eight.
    let loud = peak(&after[after.len() / 2..]) / peak(&before[before.len() / 2..]);
    assert!((loud - 2.0).abs() < 0.02, "{loud}");
    assert!(step(&after) < step(&before) * 2.1);
    assert!((power_at(&after[after.len() / 2..], A) - f64::from(peak(&after))).abs() < 0.02);
}

/// A keyboard that is pulled out holds nothing.
#[test]
fn a_keyboard_that_goes_lets_go() {
    let mut show = Show::new();
    show.key(69, 100);
    show.play(10);
    assert_eq!(show.list("gate")[0], 1.0);
    show.app.apply_midi_wire(Wire::Gone(Device(1)));
    show.play(20);
    assert_eq!(show.list("gate"), [0.0; 8]);
    assert!(peak(&show.play(5)) < 0.001);
}

/// A channel is a keyboard of its own.
#[test]
fn a_channel_may_be_chosen() {
    let mut show = Show::new();
    show.option(show.notes, "channel", "2");
    show.key(69, 100);
    show.play(2);
    assert_eq!(show.list("gate"), [0.0; 8]);
    show.option(show.notes, "channel", "1");
    show.key(69, 100);
    show.play(2);
    assert_eq!(show.list("gate")[0], 1.0);
}

/// A list beside a sound is an item a voice.
#[test]
fn a_list_beside_a_sound_goes_voice_by_voice() {
    let mut show = Show::new();
    let loud = show.add("multiply");
    show.cable(show.tone, "sound", loud, "a");
    show.cable(show.notes, "velocity", loud, "b");
    show.cable(loud, "output", show.end, "left");
    show.key(69, 127);
    show.key(73, 32);
    show.play(30);
    let sound = show.play(30);
    let share = power_at(&sound, C) / power_at(&sound, A);
    assert!((share - 32.0 / 127.0).abs() < 0.01, "{share}");
}

/// A Slew on Note, and a Formula's `hz` after it, glide each voice from its own last note. The other
/// stays where it is.
#[test]
fn each_voice_glides_by_itself() {
    let mut show = Show::new();
    show.option(show.notes, "voices", "2");
    let (slew, hertz) = (show.add("slew"), show.add("formula"));
    for key in ["rise", "fall"] {
        show.set(slew, key, 24.0);
    }
    let (node, key, text) = (hertz, "formula", "hz(a)".to_string());
    let write = Command::SetFormula { node, key, text };
    show.app.apply(write).unwrap();
    show.cable(show.notes, "note", slew, "input");
    show.cable(slew, "output", hertz, "a");
    show.cable(hertz, "output", show.tone, "pitch");
    show.key(45, 100);
    show.key(57, 100);
    show.play(90);
    show.key(57, 0);
    show.key(69, 100);
    let sound = show.play(60);
    // An octave up in half a second, so half way after a quarter of one.
    let half = &sound[11_000..13_800];
    let (low, way, there) = (110.0, 311.127, 440.0);
    assert!(power_at(half, way) > 5.0 * power_at(half, there));
    assert!(power_at(half, low) > 0.1, "the low note stays");
    let end = &sound[36_000..46_000];
    assert!(power_at(end, there) > 0.1 && power_at(end, low) > 0.1);
    assert!(power_at(end, way) < 0.005);
}
