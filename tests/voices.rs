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
use supersilvia::midi::{Device, Hand, Kind, Message, Wire};
use supersilvia::{App, Command};

/// Samples in a tick.
const TICK: usize = 800;

/// A keyboard taken apart into a Tone with an Envelope, and a Sound Out that a file is listening to.
struct Show {
    app: App,
    tape: Listening,
    now: f64,
    notes: NodeId,
    gates: NodeId,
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
        let (notes, gates, envelope) = (add("notes"), add("notestogates"), add("envelope"));
        let (tone, end) = (add("tone"), add("soundout"));
        let mut show = Self {
            app,
            tape: Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0)),
            now: 0.0,
            notes,
            gates,
            envelope,
            tone,
            end,
            _alone: alone,
        };
        show.cable(notes, "notes", gates, "notes");
        show.cable(gates, "pitch", tone, "pitch");
        show.cable(gates, "gate", envelope, "gate");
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

    /// A controller of the first keyboard.
    fn control(&mut self, cc: u8, value: u8) {
        let kind = Kind::Control { cc, value };
        let message = Message { channel: 0, kind };
        let wire = Wire::Message(Device(1), message, None);
        self.app.apply_midi_wire(wire);
    }

    fn pedal(&mut self, down: bool) {
        self.control(64, if down { 127 } else { 0 });
    }

    /// The wheel of the first keyboard, on a channel counted from 0.
    fn wheel(&mut self, channel: u8, value: i16) {
        let device = Device(1);
        let wire = Wire::Bend(Hand { device, channel }, value);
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
        self.app.snapshot().lists[&PortRef::new(self.gates, key)].clone()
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
    assert_eq!(show.voices(show.envelope, "sound"), 16);
    assert_eq!(show.voices(show.tone, "sound"), 16);
    assert_eq!(show.voices(echo, "sound"), 1);
    assert_eq!(show.list("note")[..3], [69.0, 73.0, 73.0]);
    assert_eq!(show.list("velocity")[..3], [1.0, 64.0 / 127.0, 0.0]);
    assert!((show.list("pitch")[1] - C).abs() < 0.001);
    assert_eq!(show.list("gate")[..3], [1.0, 1.0, 0.0]);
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
    show.cable(show.gates, "gate", sweep, "gate");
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

/// Another number of voices while a note is held: it goes on as loud as it was, with no step in what is
/// heard past the steepest the note itself has.
#[test]
fn another_number_of_voices_is_faded() {
    let mut show = Show::new();
    // How hard each is struck, of which all but the first are nothing.
    let slice = show.add("slice");
    let loud = show.add("multiply");
    show.set(slice, "count", 2.0);
    show.cable(show.gates, "velocity", slice, "list");
    let steady = show.add("tone");
    show.set(steady, "pitch", 440.0);
    show.cable(steady, "sound", loud, "a");
    show.cable(slice, "output", loud, "b");
    show.cable(loud, "output", show.end, "left");
    show.key(69, 100);
    let before = show.play(30);
    assert_eq!(show.voices(loud, "output"), 2);
    show.set(slice, "count", 5.0);
    let after = show.play(30);
    let step = |s: &[f32]| {
        s.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    };
    assert_eq!(show.voices(loud, "output"), 5);
    let loud = peak(&after[after.len() / 2..]) / peak(&before[before.len() / 2..]);
    assert!((loud - 1.0).abs() < 0.01, "{loud}");
    assert!(step(&after) < step(&before) * 1.1);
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
    assert_eq!(show.list("gate"), [0.0; 16]);
    assert!(peak(&show.play(5)) < 0.001);
}

/// **A note whose cable goes is let go of**, however it goes: taken out of a synth or an Envelope, with
/// the node that plays, replaced by another player's, or by an undo.
#[test]
fn a_cable_that_goes_lets_go() {
    let gate = |show: &Show| PortRef::new(show.envelope, "gate");
    let undone = |slug: &'static str, how: fn(&mut Show, NodeId)| {
        let mut show = Show::new();
        let synth = show.add(slug);
        let (notes, end) = (show.notes, show.end);
        show.cable(synth, "sound", end, "left");
        show.app.end_gesture();
        show.cable(notes, "notes", synth, "notes");
        show.app.end_gesture();
        for note in [60, 64, 67] {
            show.key(note, 100);
        }
        assert!(peak(&show.play(30)) > 0.05);
        how(&mut show, synth);
        show.play(240);
        let left = peak(&show.play(30));
        assert!(left < 1e-3, "{slug}: {left}");
    };
    for slug in ["polymini", "fmsynth", "cozytones", "organ"] {
        undone(slug, |show, synth| {
            let to = PortRef::new(synth, "notes");
            show.app.apply(Command::Disconnect { to }).unwrap();
        });
        undone(slug, |show, _| {
            let gone = Command::RemoveNodes(vec![show.notes]);
            show.app.apply(gone).unwrap();
        });
        undone(slug, |show, synth| {
            let roll = show.add("pianoroll");
            show.option(roll, "mode", "once");
            show.cable(roll, "notes", synth, "notes");
        });
        undone(slug, |show, _| assert!(show.app.undo()));
    }

    let mut show = Show::new();
    show.key(69, 100);
    assert!(peak(&show.play(20)) > 0.1);
    let to = gate(&show);
    show.app.apply(Command::Disconnect { to }).unwrap();
    show.play(20);
    assert!(peak(&show.play(5)) < 0.001);
}

/// What else has a gate down holds it when a cable goes: another button's, and a hand.
#[test]
fn a_gate_is_held_by_what_still_holds_it() {
    let mut show = Show::new();
    let gate = PortRef::new(show.envelope, "gate");
    let (one, other) = (show.add("button"), show.add("button"));
    for button in [one, other] {
        show.cable(button, "trigger", gate.node, "gate");
        show.app.press(PortRef::new(button, "press"), true);
    }
    show.play(20);
    show.app.apply(Command::RemoveNodes(vec![one])).unwrap();
    show.play(20);
    assert!(peak(&show.play(5)) > 0.1, "the other button has it");
    show.app.press(gate, true);
    show.play(5);
    show.app.apply(Command::RemoveNodes(vec![other])).unwrap();
    show.play(20);
    assert!(peak(&show.play(5)) > 0.1, "a hand has it");
    show.app.press(gate, false);
    show.play(20);
    assert!(peak(&show.play(5)) < 0.001);

    // A key's own voice stays, and the others go with the button that had every one.
    show.key(69, 100);
    show.play(20);
    let alone = peak(&show.play(5));
    let button = show.add("button");
    show.cable(button, "trigger", gate.node, "gate");
    show.app.press(PortRef::new(button, "press"), true);
    show.play(20);
    assert!((peak(&show.play(5)) / alone - 1.0).abs() > 0.1);
    show.app.apply(Command::RemoveNodes(vec![button])).unwrap();
    show.play(20);
    let one = peak(&show.play(5));
    assert!((one / alone - 1.0).abs() < 0.01, "{one} of {alone}");
    show.key(69, 0);
    show.play(20);
    assert!(peak(&show.play(5)) < 0.001);
}

/// A channel is a keyboard of its own.
#[test]
fn a_channel_may_be_chosen() {
    let mut show = Show::new();
    show.option(show.notes, "channel", "2");
    show.key(69, 100);
    show.play(2);
    assert_eq!(show.list("gate"), [0.0; 16]);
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
    show.cable(show.gates, "velocity", loud, "b");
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
    let (slew, hertz) = (show.add("slew"), show.add("formula"));
    for key in ["rise", "fall"] {
        show.set(slew, key, 24.0);
    }
    let (node, key, text) = (hertz, "formula", "hz(a)".to_string());
    let write = Command::SetFormula { node, key, text };
    show.app.apply(write).unwrap();
    show.cable(show.gates, "note", slew, "input");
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

/// A key let go of under the pedal sounds on, and ends as the pedal comes up. One with a finger on it
/// does not.
#[test]
fn the_pedal_holds_what_is_let_go_of() {
    let mut show = Show::new();
    show.key(69, 100);
    show.key(73, 100);
    show.play(20);
    show.control(64, 64);
    show.key(69, 0);
    show.play(20);
    let held = show.play(30);
    assert!(power_at(&held, A) > 0.05 && power_at(&held, C) > 0.05);
    assert_eq!(show.list("gate")[..3], [1.0, 1.0, 0.0]);
    show.control(64, 63);
    show.play(20);
    let after = show.play(30);
    assert!(power_at(&after, A) < 0.0001, "the pedal is up");
    assert!(power_at(&after, C) > 0.05, "a finger is on it");
    // And with no pedal a key is let go of at once.
    show.key(73, 0);
    show.play(20);
    assert!(peak(&show.play(5)) < 0.001);
}

/// The same key again under the pedal is struck again.
#[test]
fn a_key_struck_again_under_the_pedal_begins_again() {
    let mut show = Show::new();
    show.set(show.envelope, "decay", 0.05);
    show.set(show.envelope, "sustain", 0.0);
    show.pedal(true);
    show.key(69, 100);
    show.key(69, 0);
    assert!(peak(&show.play(4)) > 0.1);
    show.play(30);
    assert!(peak(&show.play(4)) < 0.001, "it died away");
    show.key(69, 100);
    show.key(69, 0);
    assert!(peak(&show.play(4)) > 0.1);
    assert_eq!(show.list("gate").iter().sum::<f64>(), 1.0);
}

/// A new note takes the voice of one that only the pedal holds, though a finger's is older.
#[test]
fn a_note_of_the_pedals_is_taken_first() {
    let mut show = Show::new();
    show.key(69, 100);
    show.key(73, 100);
    // Every other voice has a finger on it, and is next to silent.
    for low in 30..44 {
        show.key(low, 1);
    }
    show.pedal(true);
    show.key(73, 0);
    show.play(5);
    show.key(76, 100);
    show.play(20);
    let sound = show.play(30);
    assert!(power_at(&sound, A) > 0.05, "a finger is on it");
    assert!(power_at(&sound, 659.255) > 0.05, "the new one");
    assert!(power_at(&sound, C) < 0.001);
}

/// All notes off, and a keyboard that goes, let go of keys and pedal both, and the wheel with the
/// keyboard.
#[test]
fn nothing_hangs_under_the_pedal() {
    for goes in [false, true] {
        let mut show = Show::new();
        show.pedal(true);
        show.wheel(0, 8191);
        show.key(69, 100);
        show.key(73, 100);
        show.key(69, 0);
        show.play(10);
        assert_eq!(show.list("gate")[..3], [1.0, 1.0, 0.0]);
        if goes {
            show.app.apply_midi_wire(Wire::Gone(Device(1)));
        } else {
            show.control(123, 0);
        }
        show.play(20);
        assert_eq!(show.list("gate"), [0.0; 16], "{goes}");
        assert!(peak(&show.play(5)) < 0.001, "{goes}");
        assert_eq!(show.list("note")[0], if goes { 69.0 } else { 71.0 });
        // The pedal is up as far as anybody knows.
        show.key(76, 100);
        show.play(5);
        show.key(76, 0);
        show.play(2);
        assert_eq!(show.list("gate"), [0.0; 16], "{goes}");
    }
}

/// The wheel moves every voice by 2 semitones at its ends, and never steps: a note that goes there in a
/// tick is as smooth as one that stays.
#[test]
fn the_wheel_bends_every_voice_smoothly() {
    let mut show = Show::new();
    show.key(69, 100);
    show.key(73, 100);
    show.play(30);
    let still = show.play(30);
    show.wheel(0, 8191);
    let going = show.play(4);
    show.play(4);
    let up = show.play(30);
    let two = (2.0f64 / 12.0).exp2();
    for hz in [A, C] {
        assert!(power_at(&up, hz * two) > 0.05, "{hz} is bent");
        assert!(power_at(&up, hz) < 0.001, "{hz} is left behind");
    }
    assert_eq!(show.list("note")[..2], [71.0, 75.0]);
    // A step of the pitch or of the wave is a corner, which the second difference shows.
    let corner = |sound: &[f32]| {
        let bends = sound.windows(3).map(|w| (w[0] - 2.0 * w[1] + w[2]).abs());
        bends.fold(0.0, f32::max)
    };
    let most = corner(&still).max(corner(&up));
    assert!(corner(&going) < most * 1.1, "{} {most}", corner(&going));
    show.wheel(0, -8192);
    show.play(4);
    assert!(power_at(&show.play(30), A / two) > 0.05);
    show.wheel(0, 0);
    show.play(4);
    assert!(power_at(&show.play(30), A) > 0.05);
    assert_eq!(show.list("note")[..2], [69.0, 73.0]);
}

/// The pedal and the wheel are those of the channel that is chosen.
#[test]
fn the_pedal_and_the_wheel_have_a_channel() {
    let mut show = Show::new();
    show.option(show.notes, "channel", "2");
    show.wheel(0, 8191);
    show.play(2);
    assert_eq!(show.list("note"), [60.0; 16], "the wheel of channel 1");
    show.wheel(1, 8191);
    show.play(2);
    assert_eq!(show.list("note"), [62.0; 16]);
    // The pedal of channel 1 holds nothing of channel 2.
    let on_two = |show: &mut Show, kind| {
        let message = Message { channel: 1, kind };
        let wire = Wire::Message(Device(1), message, None);
        show.app.apply_midi_wire(wire);
    };
    let note = |on| Kind::Note {
        note: 69,
        on,
        velocity: if on { 100 } else { 0 },
    };
    for held in [false, true] {
        show.pedal(true);
        if held {
            on_two(&mut show, Kind::Control { cc: 64, value: 127 });
        }
        on_two(&mut show, note(true));
        show.play(5);
        on_two(&mut show, note(false));
        show.play(5);
        let down = show.list("gate").iter().sum::<f64>();
        assert_eq!(down, f64::from(u8::from(held)));
    }
}

/// A pedal that is bound to a control turns it and holds the notes.
#[test]
fn a_bound_pedal_does_both() {
    let mut show = Show::new();
    show.app.learn_midi(PortRef::new(show.envelope, "attack"));
    show.pedal(false);
    show.play(2);
    let attack = |show: &Show| {
        let node = show.app.graph().get(show.envelope).unwrap();
        node.controls["attack"]
    };
    let before = attack(&show);
    show.key(69, 100);
    show.play(5);
    show.pedal(true);
    show.key(69, 0);
    show.play(5);
    assert_eq!(show.list("gate")[0], 1.0);
    assert_ne!(attack(&show), before);
}

/// A synth that notes go into, a sine, in place of the patch.
fn with_synth(show: &mut Show) -> NodeId {
    let synth = show.add("fmsynth");
    show.cable(show.notes, "notes", synth, "notes");
    show.cable(synth, "sound", show.end, "left");
    synth
}

/// In Mono the note struck last is all there is of a chord. The one before is gone back to as that is let
/// go of, and it ends with the last finger.
#[test]
fn mono_plays_the_last_note() {
    let mut show = Show::new();
    let synth = with_synth(&mut show);
    show.option(synth, "mono", "on");
    let heard = |show: &mut Show| {
        show.play(10);
        let sound = show.play(20);
        (power_at(&sound, A) > 0.01, power_at(&sound, C) > 0.01)
    };
    show.key(69, 100);
    assert_eq!(heard(&mut show), (true, false));
    assert_eq!(show.voices(synth, "sound"), 1);
    show.key(73, 100);
    assert_eq!(heard(&mut show), (false, true));
    show.key(73, 0);
    assert_eq!(heard(&mut show), (true, false));
    show.key(73, 100);
    show.key(69, 0);
    assert_eq!(heard(&mut show), (false, true), "that one is held still");
    show.key(73, 0);
    show.play(200);
    assert!(peak(&show.play(5)) < 0.001);
}

/// A chord that is held as Mono is turned on or off is heard on, as its last note, and leaves nothing
/// down.
#[test]
fn mono_may_be_turned_while_notes_are_held() {
    for (was, is) in [("off", "on"), ("on", "off")] {
        let mut show = Show::new();
        let synth = with_synth(&mut show);
        show.option(synth, "mono", was);
        show.key(69, 100);
        show.key(73, 100);
        show.play(20);
        show.option(synth, "mono", is);
        show.play(5);
        let sound = show.play(20);
        assert!(power_at(&sound, C) > 0.01, "{was} to {is}");
        assert!(power_at(&sound, A) < 0.002, "{was} to {is}");
        show.key(69, 0);
        show.play(5);
        assert!(peak(&show.play(5)) > 0.01, "{was} to {is}");
        show.key(73, 0);
        show.play(200);
        assert!(peak(&show.play(5)) < 0.001, "{was} to {is} hangs");
    }
}

/// A cable that is taken out while a note is held in Mono lets go of it.
#[test]
fn mono_lets_go_with_its_cable() {
    let mut show = Show::new();
    let synth = with_synth(&mut show);
    show.option(synth, "mono", "on");
    show.key(69, 100);
    show.key(73, 100);
    show.play(20);
    let notes = PortRef::new(synth, "notes");
    show.app.apply(Command::Disconnect { to: notes }).unwrap();
    show.play(200);
    assert!(peak(&show.play(5)) < 0.001);
}

/// In Mono it gives one note at a time to a patch of any nodes: the last, then the one that is held
/// still, and none hangs as the cable is taken out.
#[test]
fn notes_taken_apart_may_be_mono() {
    let mut show = Show::new();
    let gates = show.gates;
    show.option(gates, "mono", "on");
    let heard = |show: &mut Show| {
        show.play(10);
        let sound = show.play(20);
        (power_at(&sound, A) > 0.05, power_at(&sound, C) > 0.05)
    };
    show.key(69, 100);
    show.key(73, 100);
    assert_eq!(heard(&mut show), (false, true));
    assert_eq!(show.voices(show.tone, "sound"), 1);
    show.key(73, 0);
    assert_eq!(heard(&mut show), (true, false));
    show.key(73, 100);
    show.option(gates, "mono", "off");
    assert_eq!(heard(&mut show), (true, true));
    show.option(gates, "mono", "on");
    assert_eq!(heard(&mut show), (false, true));
    let notes = PortRef::new(gates, "notes");
    show.app.apply(Command::Disconnect { to: notes }).unwrap();
    show.play(20);
    assert!(peak(&show.play(5)) < 0.001);
}
