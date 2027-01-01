// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: the show's sound, from the graph a hand makes to the samples a file of it has. Time is
//! stepped, so the tick plays its own stretch, as a render's does; and no device is ever opened.

#[path = "common/mod.rs"]
mod common;
#[path = "common/media.rs"]
mod media;

use common::{add_on, connect};
use std::sync::{Mutex, MutexGuard, PoisonError};
use supersilvia::audio::Monitor;
use supersilvia::audio::monitor::Listening;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value};
use supersilvia::nodes::{Edge, cpu::Touch};
use supersilvia::transport;
use supersilvia::{App, Command};

/// An app with a file listening to it. One at a time, since a file has whatever is heard.
struct Show {
    app: App,
    tape: Listening,
    now: f64,
    _alone: MutexGuard<'static, ()>,
}

const RATE: f64 = 48_000.0;

impl Show {
    fn new() -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        Self {
            app: App::headless(),
            tape: Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0)),
            now: 0.0,
            _alone: alone,
        }
    }

    fn add(&mut self, slug: &'static str) -> NodeId {
        let on = self.app.graph().default_workspace();
        add_on(&mut self.app, slug, on)
    }

    fn cable(&mut self, from: NodeId, out: &'static str, to: NodeId, input: &'static str) {
        connect(&mut self.app, (from, out), (to, input));
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        self.app
            .apply(Command::SetControl {
                node,
                key,
                value: ControlValue::Float(value),
            })
            .unwrap();
    }

    fn option(&mut self, node: NodeId, key: &'static str, value: &str) {
        let value = value.to_string();
        self.app
            .apply(Command::SetOption { node, key, value })
            .unwrap();
    }

    fn formula(&mut self, node: NodeId, text: &str) {
        self.app
            .apply(Command::SetFormula {
                node,
                key: "formula",
                text: text.to_string(),
            })
            .unwrap();
    }

    /// Everything into a Sound Out at full.
    fn hear(&mut self, from: NodeId, out: &'static str) -> NodeId {
        let end = self.add("soundout");
        self.set(end, "level", 1.0);
        self.cable(from, out, end, "left");
        end
    }

    /// The left of the next `ticks` ticks at 60 a second.
    fn play(&mut self, ticks: u32) -> Vec<f32> {
        for _ in 0..ticks {
            self.app.tick(1.0 / 60.0);
            self.now += 1.0 / 60.0;
        }
        self.tape.take(self.now).iter().map(|s| s[0]).collect()
    }
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().map(|v| v.abs()).fold(0.0, f32::max)
}

/// How often a stretch goes up through nothing, a second.
fn pitch_of(sound: &[f32]) -> f64 {
    let up = (1..sound.len()).filter(|i| sound[i - 1] < 0.0 && sound[*i] >= 0.0);
    let at: Vec<f64> = up
        .map(|i| i as f64 - f64::from(sound[i] / (sound[i] - sound[i - 1])))
        .collect();
    (at.len() - 1) as f64 * RATE / (at[at.len() - 1] - at[0])
}

/// A second of a Tone is a second of a sine at its pitch, from the first sample.
#[test]
fn a_tone_is_heard() {
    let mut show = Show::new();
    let tone = show.add("tone");
    show.hear(tone, "sound");
    let sound = show.play(60);
    assert!((peak(&sound) - 0.3).abs() < 0.01, "{}", peak(&sound));
    assert!(
        (pitch_of(&sound) - 220.0).abs() < 0.1,
        "{}",
        pitch_of(&sound)
    );
}

/// The same patch played twice is the same to the bit, whatever is in it: noise, a loop, a chord, a
/// room.
#[test]
fn a_show_repeats_to_the_bit() {
    let play = || {
        let mut show = Show::new();
        let (hiss, tone, add) = (show.add("hiss"), show.add("tone"), show.add("add"));
        let (echo, reverb, filter) = (show.add("echo"), show.add("reverb"), show.add("filter"));
        let (list, wobble) = (show.add("range"), show.add("oscillator"));
        show.set(list, "count", 3.0);
        show.set(list, "from", 40.0);
        show.set(list, "to", 90.0);
        show.cable(list, "list", tone, "pitch");
        show.cable(hiss, "sound", add, "a");
        show.cable(tone, "sound", add, "b");
        show.cable(add, "output", filter, "input");
        show.cable(wobble, "output", echo, "mix");
        show.cable(filter, "sound", echo, "input");
        show.cable(echo, "sound", reverb, "input");
        show.hear(reverb, "sound");
        show.play(90)
    };
    let once = play();
    assert!(peak(&once) > 0.05);
    assert_eq!(once, play());
}

/// A knob is a line and never a stair: turned all at once, the loudest thing in the sound is the
/// tone.
#[test]
fn a_knob_does_not_click() {
    let mut show = Show::new();
    let tone = show.add("tone");
    show.set(tone, "pitch", 100.0);
    show.set(tone, "level", 0.0);
    show.hear(tone, "sound");
    show.play(6);
    let mut sound = Vec::new();
    for turn in 0..10 {
        show.set(tone, "level", if turn % 2 == 0 { 0.5 } else { 0.1 });
        sound.extend(show.play(1));
    }
    let leap = sound.windows(2).map(|w| (w[1] - w[0]).abs());
    assert!(leap.fold(0.0, f32::max) < 0.012);
}

/// A sequencer's note begins on its step to the sample, not on the frame that found it, and its
/// pitch is the new one from there.
#[test]
fn a_step_is_on_its_sample() {
    let mut show = Show::new();
    let (steps, pitch) = (show.add("stepsequencer"), show.add("formula"));
    let (gate, tone) = (show.add("envelope"), show.add("tone"));
    let count = show.add("counter");
    let cells = Value::Cells(vec!["x...x...x...x...".to_string()]);
    show.app
        .apply(Command::SetValue {
            node: steps,
            key: "pattern",
            value: cells,
        })
        .unwrap();
    show.set(steps, "speed", 1.0);
    show.set(count, "step", 1.0);
    show.set(count, "max", 99.0);
    show.cable(steps, "lane1", count, "increment");
    show.formula(pitch, "300 + 300 * mod(a, 2)");
    show.cable(count, "value", pitch, "a");
    show.cable(pitch, "output", tone, "pitch");
    show.cable(steps, "lane1", gate, "gate");
    show.cable(gate, "sound", tone, "level");
    show.set(gate, "sustain", 0.0);
    show.set(gate, "release", 0.05);
    show.set(gate, "decay", 0.1);
    show.hear(tone, "sound");
    let sound = show.play(130);
    // A bar is two seconds, so every fourth step is half a second on.
    for (beat, hertz) in [(1, 300.0), (2, 600.0), (3, 300.0)] {
        let at = beat * 24_000;
        assert!(
            peak(&sound[at - 200..at - 2]) < 1e-3,
            "{beat}: silent before it"
        );
        assert!(peak(&sound[at..at + 30]) > 1e-3, "{beat}: there at once");
        let after = pitch_of(&sound[at + 100..at + 1300]);
        assert!((after - hertz).abs() < 5.0, "{beat}: {after}");
    }
}

/// An edit that leaves a held note alone leaves it ringing: nothing starts again and nothing clicks.
#[test]
fn a_note_goes_on_through_an_edit() {
    let mut show = Show::new();
    let tone = show.add("tone");
    show.set(tone, "pitch", 200.0);
    let out = show.hear(tone, "sound");
    let mut sound = show.play(10);
    let filter = show.add("filter");
    show.cable(tone, "sound", filter, "input");
    show.set(filter, "cutoff", 20_000.0);
    sound.extend(show.play(5));
    show.cable(filter, "sound", out, "left");
    sound.extend(show.play(5));
    show.option(tone, "waveform", "triangle");
    sound.extend(show.play(10));
    let sound = &sound[600..];
    let leap = sound.windows(2).map(|w| (w[1] - w[0]).abs());
    assert!(leap.fold(0.0, f32::max) < 0.02);
    assert!((pitch_of(sound) - 200.0).abs() < 0.2, "{}", pitch_of(sound));
}

/// The show's pause is silence without a click, and what was played goes on from where it was.
#[test]
fn a_pause_is_silence() {
    let mut show = Show::new();
    let tone = show.add("tone");
    show.hear(tone, "sound");
    let mut sound = show.play(20);
    show.app.transport(transport::Command::Pause);
    sound.extend(show.play(20));
    let quiet = &sound[20 * 800 + 600..];
    assert!(peak(quiet) == 0.0, "{}", peak(quiet));
    show.app.transport(transport::Command::Play);
    sound.extend(show.play(20));
    let leap = sound[600..].windows(2).map(|w| (w[1] - w[0]).abs());
    assert!(leap.fold(0.0, f32::max) < 0.02);
    assert!(peak(&sound[sound.len() - 2000..]) > 0.25);
}

/// A loop that feeds itself more than it loses is silent before it hurts, the node says so, and
/// the show goes on when it is turned down.
#[test]
fn a_runaway_loop_is_silenced_and_said() {
    let mut show = Show::new();
    let (tone, add) = (show.add("tone"), show.add("add"));
    let (more, echo) = (show.add("multiply"), show.add("echo"));
    show.set(more, "b", 3.0);
    show.set(echo, "time", 0.01);
    show.cable(tone, "sound", add, "a");
    show.cable(add, "output", echo, "input");
    show.cable(echo, "sound", more, "a");
    show.cable(more, "output", add, "b");
    show.hear(echo, "sound");
    let sound = show.play(60);
    // What a file has is held under full whatever happens.
    assert!(peak(&sound) <= 1.0);
    assert!(
        show.app
            .faults()
            .iter()
            .any(|(_, why)| why.contains("too loud"))
    );
    let late = &sound[sound.len() / 2..];
    let loud = late.iter().filter(|v| v.abs() > 0.5).count();
    assert!(loud < late.len() / 4, "{loud} of {}", late.len());
    show.set(more, "b", 0.0);
    show.play(260);
    assert!(show.app.faults().is_empty());
    assert!(peak(&show.play(10)) > 0.05);
}

/// A sound moves a number a frame later: Listen says how loud it is, and fires as it starts.
#[test]
fn a_sound_moves_a_number() {
    let mut show = Show::new();
    let (tone, listen, count) = (show.add("tone"), show.add("listen"), show.add("counter"));
    show.set(tone, "level", 0.0);
    show.cable(tone, "sound", listen, "input");
    show.cable(listen, "volumeEvent", count, "increment");
    show.set(listen, "volumeLevel", 0.2);
    let level = PortRef::new(listen, "level");
    show.play(10);
    assert!(show.app.uniform(level).unwrap() < 0.01);
    show.set(tone, "level", 0.8);
    show.play(20);
    assert!(show.app.uniform(level).unwrap() > 0.3);
    assert_eq!(
        show.app
            .uniform(PortRef::new(count, "value"))
            .map(|v| (v * 100.0).round()),
        Some(1.0)
    );
}

/// A node on a workspace with no tab makes no sound, as it draws no picture.
#[test]
fn a_closed_workspace_is_silent() {
    let mut show = Show::new();
    let tone = show.add("tone");
    show.hear(tone, "sound");
    show.play(10);
    let on = show.app.graph().default_workspace();
    show.app.close_workspace(on);
    show.play(2);
    assert_eq!(peak(&show.play(30)[1000..]), 0.0);
}

/// Every way from a sound to a frame is a Listen, offered where the cable is let go, and what it
/// lands is a legal patch.
#[test]
fn a_sound_onto_anything_else_is_a_listen() {
    for (slug, key, label) in [
        ("adsr", "attack", "Loudness"),
        ("output", "input", "Oscilloscope"),
        ("counter", "increment", "When It Sounds"),
        ("get", "list", "Waveform"),
    ] {
        let mut show = Show::new();
        let (tone, to) = (show.add("tone"), show.add(slug));
        let (from, to) = (PortRef::new(tone, "sound"), PortRef::new(to, key));
        assert!(supersilvia::nodes::can_bridge(show.app.graph(), from, to));
        let graph = show.app.graph();
        let end = graph.get(to.node).unwrap().input(key).unwrap();
        let row = supersilvia::nodes::bridges(supersilvia::graph::PortType::SoundNumber, end);
        let row = row.iter().find(|r| r.label == label).unwrap();
        let on = graph.default_workspace();
        let listen = add_on(&mut show.app, row.def.slug, on);
        connect(&mut show.app, (tone, "sound"), (listen, row.inputs[0]));
        connect(&mut show.app, (listen, row.output), (to.node, key));
        show.play(3);
    }
}

/// Any node that works a number out works a sound out: an Add mixes, a Multiply turns down, a
/// Reframe Range shifts, a Formula is whatever is typed.
#[test]
fn numbers_nodes_work_on_sound() {
    let mut show = Show::new();
    let (low, high, add) = (show.add("tone"), show.add("tone"), show.add("add"));
    let (half, bent) = (show.add("multiply"), show.add("formula"));
    show.set(low, "level", 0.5);
    show.set(high, "level", 0.5);
    show.set(half, "b", 0.5);
    show.formula(bent, "clamp(a * 8, -0.25, 0.25)");
    show.cable(low, "sound", add, "a");
    show.cable(high, "sound", add, "b");
    show.cable(add, "output", half, "a");
    show.cable(half, "output", bent, "a");
    let end = show.hear(half, "output");
    let sound = show.play(20);
    assert!((peak(&sound) - 0.5).abs() < 0.01, "{}", peak(&sound));
    show.cable(bent, "output", end, "left");
    show.play(5);
    let sound = show.play(20);
    assert!((peak(&sound) - 0.25).abs() < 0.001, "{}", peak(&sound));
    let flat = sound.iter().filter(|v| v.abs() > 0.249).count();
    assert!(flat > sound.len() * 3 / 4);
}

/// A list at Pitch is a chord, each item a voice, and no louder for being more of them than a
/// chord should be.
#[test]
fn a_list_is_a_chord() {
    let mut show = Show::new();
    let (list, tone) = (show.add("range"), show.add("tone"));
    show.set(list, "count", 3.0);
    show.set(list, "from", 2.0);
    show.set(list, "to", 4.0);
    let hertz = show.add("multiply");
    show.set(hertz, "b", 100.0);
    show.cable(list, "list", hertz, "a");
    show.cable(hertz, "output", tone, "pitch");
    show.set(tone, "level", 0.6);
    show.hear(tone, "sound");
    let sound = show.play(90);
    let sound = &sound[sound.len() - 48_000..];
    let power = |hz: f64| {
        let sums = sound.iter().enumerate().map(|(i, v)| {
            let (s, c) = (i as f64 * hz / RATE * std::f64::consts::TAU).sin_cos();
            [f64::from(*v) * s, f64::from(*v) * c]
        });
        let [s, c] = sums.fold([0.0; 2], |a, b| [a[0] + b[0], a[1] + b[1]]);
        s.hypot(c) * 2.0 / sound.len() as f64
    };
    for hz in [200.0, 300.0, 400.0] {
        assert!(power(hz) > 0.15, "{hz}: {}", power(hz));
    }
    assert!(power(250.0) < 0.01);
    assert!(peak(sound) <= 1.0);
}

/// A Slew on the note, before the Formula that says its pitch, is a glide in even musical steps: one
/// note, a chord of them, and a note that is a sound itself.
#[test]
fn a_slew_glides_from_note_to_note() {
    let semitones = |hertz: f64| 69.0 + 12.0 * (hertz / 440.0).log2();
    for kind in ["number", "list", "sound"] {
        let mut show = Show::new();
        let (slew, hertz) = (show.add("slew"), show.add("formula"));
        let tone = show.add("tone");
        for key in ["rise", "fall"] {
            show.set(slew, key, 24.0);
        }
        show.formula(hertz, "hz(a)");
        show.cable(slew, "output", hertz, "a");
        show.cable(hertz, "output", tone, "pitch");
        let note = match kind {
            "number" => {
                let note = show.add("number");
                show.cable(note, "output", slew, "input");
                (note, "value")
            }
            "list" => {
                let notes = show.add("range");
                show.set(notes, "count", 1.0);
                show.cable(notes, "list", slew, "input");
                (notes, "from")
            }
            _ => {
                let (quiet, add) = (show.add("hiss"), show.add("add"));
                show.set(quiet, "level", 0.0);
                show.cable(quiet, "sound", add, "a");
                show.cable(add, "output", slew, "input");
                (add, "b")
            }
        };
        show.set(note.0, note.1, 57.0);
        show.hear(tone, "sound");
        show.play(20);
        show.set(note.0, note.1, 69.0);
        let sound = show.play(60);
        // Half a second up, so a quarter of an octave every eighth of a second.
        for (at, note) in [(0.125, 60.0), (0.25, 63.0), (0.375, 66.0), (0.7, 69.0)] {
            let at = (at * RATE) as usize;
            // The sound is a tick or two behind.
            let got = semitones(pitch_of(&sound[at - 1000..at + 1000]));
            assert!((got - note).abs() < 1.0, "{kind} {at}: {got}");
        }
        let steps: Vec<f64> = (0..5)
            .map(|i| 6000 + i * 3000)
            .map(|at| semitones(pitch_of(&sound[at - 1000..at + 1000])))
            .collect();
        for step in steps.windows(2) {
            assert!((step[1] - step[0] - 1.5).abs() < 0.1, "{kind}: {steps:?}");
        }
    }
}

/// A field is refused where a sound is, and a sound where a field is.
#[test]
fn a_sound_is_not_mixed_with_a_field() {
    let mut show = Show::new();
    let (tone, add) = (show.add("tone"), show.add("add"));
    let noise = show.add("worldcoordinates");
    show.cable(tone, "sound", add, "a");
    let graph = show.app.graph();
    let cable = (PortRef::new(noise, "x"), PortRef::new(add, "b"));
    assert!(graph.can_connect(cable.0, cable.1).is_err());
    let other = show.add("add");
    show.cable(noise, "x", other, "b");
    let graph = show.app.graph();
    let cable = (PortRef::new(tone, "sound"), PortRef::new(other, "a"));
    assert!(graph.can_connect(cable.0, cable.1).is_err());
}

/// A cable may go round through a Last Frame, which holds a sound over by one sample, and through an
/// Echo.
#[test]
fn a_sound_may_go_round() {
    for (slug, input, out) in [("lastframe", "input", "output"), ("echo", "input", "sound")] {
        let mut show = Show::new();
        let (tone, add) = (show.add("tone"), show.add("add"));
        let (less, late) = (show.add("multiply"), show.add(slug));
        show.set(tone, "level", 0.1);
        show.set(less, "b", 0.5);
        show.cable(tone, "sound", add, "a");
        show.cable(add, "output", late, input);
        show.cable(late, out, less, "a");
        show.cable(less, "output", add, "b");
        show.hear(add, "output");
        let sound = show.play(60);
        assert!(show.app.faults().is_empty(), "{slug}");
        let peak = peak(&sound[24_000..]);
        assert!(peak > 0.05 && peak < 0.25, "{slug}: {peak}");
        // With nothing in it that holds it over, it is refused.
        let graph = show.app.graph();
        let (from, to) = (PortRef::new(add, "output"), PortRef::new(less, "a"));
        assert!(graph.can_connect(from, to).is_err());
    }
}

/// What a sound patch is made of is undone, copied and duplicated as any other is.
#[test]
fn a_sound_patch_is_undone_and_copied() {
    let mut show = Show::new();
    let (tone, filter) = (show.add("tone"), show.add("filter"));
    show.cable(tone, "sound", filter, "input");
    show.hear(filter, "sound");
    show.app.apply(Command::RemoveNodes(vec![filter])).unwrap();
    show.play(3);
    assert_eq!(peak(&show.play(20)[800..]), 0.0);
    show.app.undo();
    show.play(3);
    assert!(peak(&show.play(20)) > 0.1);

    // A copy of the three is a second of the same, in step with the first or not.
    let nodes: Vec<NodeId> = show.app.graph().iter().map(|(id, _)| id).collect();
    let cables = show.app.graph().connections().len();
    let offset = emath::Vec2::new(0.0, 300.0);
    show.app
        .apply(Command::Duplicate { nodes, offset })
        .unwrap();
    assert_eq!(show.app.graph().connections().len(), cables * 2);
    show.play(3);
    assert!(peak(&show.play(20)) > 0.1);
}

/// A Tape with a second of a note in it, read and ready.
fn sampler(show: &mut Show) -> NodeId {
    let file = show.app.project().resolve("assets/note.wav");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let samples = (0..media::RATE).map(|i| media::note(i, 440.0, 0.5));
    media::wav(&file, samples);
    let node = show.add("tape");
    show.option(node, "file", "assets/note.wav");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        show.play(1);
        let sample = show.app.snapshot().samples.get(&node);
        if sample.is_some_and(|s| matches!(s.wave, Some(Ok(_)))) {
            return node;
        }
        assert!(std::time::Instant::now() < until, "the file is read");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Play plays it from the first sample of the frame, Position is how far through it is, Done fires
/// once at its end, and Stop ends it with no Done.
#[test]
fn a_sound_file_says_where_it_is() {
    let mut show = Show::new();
    let node = sampler(&mut show);
    show.hear(node, "sound");
    show.play(3);
    let port = |key| PortRef::new(node, key);
    let done = |show: &Show| {
        let edges = show.app.edges(port("done"));
        edges.iter().filter(|e| e.edge == Edge::Down).count()
    };
    let hit = |show: &mut Show, key| {
        show.app.press(port(key), true);
        let sound = show.play(1);
        show.app.press(port(key), false);
        sound
    };
    hit(&mut show, "play");
    let loud = peak(&show.play(29));
    assert!(loud > 0.2, "{loud}");
    let half = show.app.uniform(port("position")).unwrap();
    assert!((half - 0.5).abs() < 0.04, "{half}");
    let mut fired = 0;
    for _ in 0..60 {
        show.play(1);
        fired += done(&show);
    }
    assert_eq!(fired, 1);
    assert!(peak(&show.play(5)) < 1e-6);

    hit(&mut show, "play");
    show.play(10);
    hit(&mut show, "stop");
    show.play(1);
    assert!(peak(&show.play(5)) < 1e-6);
    for _ in 0..70 {
        show.play(1);
        assert_eq!(done(&show), 0, "it was cut and did not come to its end");
    }
}

impl Show {
    /// Press one of a node's buttons for a tick, and go on until what was recorded is in a file the node
    /// names, other than `was`.
    fn hit(&mut self, node: NodeId, key: &'static str) {
        self.app.press(PortRef::new(node, key), true);
        self.play(1);
        self.app.press(PortRef::new(node, key), false);
        self.play(1);
    }

    fn named(&self, node: NodeId, key: &str) -> String {
        self.app.graph().get(node).unwrap().option(key).to_owned()
    }

    fn kept(&mut self, node: NodeId, key: &str, was: &str) -> String {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            self.play(1);
            let now = self.named(node, key);
            if now != was {
                return now;
            }
            assert!(
                std::time::Instant::now() < until,
                "what was recorded is kept"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// What is recorded into a Tape goes round at once, is a file of the project's a moment later without a
/// break in what is heard, and is undone and done again as any other file is.
#[test]
fn a_take_becomes_a_file() {
    let mut show = Show::new();
    let (tone, tape) = (show.add("tone"), show.add("tape"));
    show.set(tone, "level", 0.5);
    show.set(tape, "level", 1.0);
    show.option(tape, "mode", "loop");
    show.cable(tone, "sound", tape, "input");
    // By itself, with no Sound Out.
    assert!((peak(&show.play(5)) - 0.5).abs() < 0.01);
    show.hit(tape, "rec");
    show.play(28);
    show.hit(tape, "rec");
    show.set(tone, "level", 0.0);
    show.play(5);
    let first = show.kept(tape, "file", "");
    assert!(first.contains("Tape take"), "{first}");
    let heard = show.play(60);
    assert!((peak(&heard) - 0.5).abs() < 0.01, "{}", peak(&heard));
    assert!((pitch_of(&heard[..10_000]) - 220.0).abs() < 3.0);
    let path = show.app.project().resolve(&first);
    let long = std::fs::metadata(path).unwrap().len() - 44;
    assert_eq!(long, 30 * 800 * 4, "it is as long as it was recorded for");

    // A fifth is laid on top, once.
    show.option(tape, "lay", "top");
    show.set(tone, "level", 0.25);
    show.set(tone, "pitch", 330.0);
    show.hit(tape, "rec");
    show.play(28);
    show.hit(tape, "rec");
    show.set(tone, "level", 0.0);
    let second = show.kept(tape, "file", &first);
    show.play(5);
    assert!(peak(&show.play(30)) > 0.7);
    show.app.undo();
    assert_eq!(show.named(tape, "file"), first);
    show.play(5);
    let alone = peak(&show.play(30));
    assert!((alone - 0.5).abs() < 0.02, "the first alone: {alone}");
    show.app.redo();
    assert_eq!(show.named(tape, "file"), second);
    show.play(20);
    assert!(peak(&show.play(30)) > 0.7);
    // And from the disk, where nobody holds it.
    show.hit(tape, "stop");
    show.play(5);
    assert!(peak(&show.play(30)) < 1e-6);
}

/// Two tracks of a Four-Track recorded together are two files and one step of undo, and a third is
/// heard over them in their length.
#[test]
fn a_four_track_keeps_what_was_recorded_together() {
    let mut show = Show::new();
    let (low, high) = (show.add("tone"), show.add("tone"));
    let desk = show.add("fourtrack");
    for (tone, pitch) in [(low, 220.0), (high, 330.0)] {
        show.set(tone, "pitch", pitch);
        show.set(tone, "level", 0.25);
    }
    show.set(desk, "level", 1.0);
    for key in ["level1", "level2", "level3"] {
        show.set(desk, key, 1.0);
    }
    for key in ["pan2", "pan3"] {
        show.set(desk, key, 0.0);
    }
    show.cable(low, "sound", desk, "track1");
    show.cable(high, "sound", desk, "track2");
    show.option(desk, "arm2", "on");
    show.play(5);
    show.hit(desk, "rec");
    show.play(28);
    show.hit(desk, "rec");
    for tone in [low, high] {
        show.set(tone, "level", 0.0);
    }
    let first = show.kept(desk, "file1", "");
    let second = show.named(desk, "file2");
    assert!(!second.is_empty() && first != second, "{first} {second}");
    show.play(5);
    let both = peak(&show.play(30));
    assert!((both - 0.5).abs() < 0.03, "{both}");

    // A third, for half of a turn: its file is no longer than the others.
    show.option(desk, "arm1", "off");
    show.option(desk, "arm2", "off");
    show.option(desk, "arm3", "on");
    show.cable(low, "sound", desk, "track3");
    show.set(low, "level", 0.25);
    show.hit(desk, "rec");
    show.play(13);
    show.hit(desk, "rec");
    show.set(low, "level", 0.0);
    let third = show.kept(desk, "file3", "");
    let long = |show: &Show, file: &str| {
        let path = show.app.project().resolve(file);
        std::fs::metadata(path).unwrap().len()
    };
    assert_eq!(long(&show, &first) - 44, 30 * 800 * 4);
    assert!(long(&show, &third) <= long(&show, &first));
    assert_eq!(show.named(desk, "file1"), first, "nobody touched it");

    show.app.undo();
    assert_eq!(show.named(desk, "file3"), "");
    assert_eq!(show.named(desk, "file2"), second);
    show.app.redo();
    assert_eq!(show.named(desk, "file3"), third);
}

/// A step that picks a slice and plays it plays that one, and not the one before it: the numbers that
/// come with a Play are there on its first sample.
#[test]
fn a_slice_is_the_one_just_picked() {
    let mut show = Show::new();
    let (button, pick, node) = (
        show.add("button"),
        show.add("triggeredrandom"),
        sampler(&mut show),
    );
    show.set(pick, "min", 0.0);
    show.set(pick, "max", 0.0);
    show.cable(button, "trigger", pick, "trigger");
    show.cable(button, "trigger", node, "play");
    show.cable(pick, "value", node, "start");
    show.hear(node, "sound");
    show.play(3);
    let place = |show: &mut Show, at| {
        show.set(pick, "min", at);
        show.set(pick, "max", at);
        show.app.press(PortRef::new(button, "press"), true);
        show.play(2);
        show.app.press(PortRef::new(button, "press"), false);
        show.play(2);
        show.app.uniform(PortRef::new(node, "position")).unwrap()
    };
    for at in [0.7, 0.2, 0.6] {
        let was = place(&mut show, at);
        assert!((was - f64::from(at)).abs() < 0.09, "{at}: {was}");
    }
}

/// With its Speakers off a patch is not made at all, unless something else has it: here a cable from
/// where its file is.
#[test]
fn what_nobody_hears_is_not_made() {
    let mut show = Show::new();
    let node = sampler(&mut show);
    let out = show.add("soundout");
    show.cable(node, "sound", out, "left");
    for it in [node, out] {
        show.option(it, "speakers", "off");
    }
    let place = |show: &mut Show| {
        show.app.press(PortRef::new(node, "play"), true);
        show.play(10);
        show.app.press(PortRef::new(node, "play"), false);
        show.play(2);
        show.app.uniform(PortRef::new(node, "position")).unwrap()
    };
    assert_eq!(place(&mut show), 0.0);
    let add = show.add("add");
    show.cable(node, "position", add, "a");
    show.play(2);
    assert!(place(&mut show) > 0.05);
}

/// A click on its wave is heard on the speakers alone: no file has it, its own Position and Sound
/// do not know of it, it ends by itself, and a second click stops it.
#[test]
fn a_preview_is_in_no_file() {
    let mut show = Show::new();
    let node = sampler(&mut show);
    show.play(3);
    let at = |show: &Show| show.app.snapshot().playheads.get(&node).copied();
    assert_eq!(at(&show), None);
    let click = |show: &mut Show| show.app.touch(node, Touch::Preview);
    for is_cabled in [false, true] {
        if is_cabled {
            show.hear(node, "sound");
        }
        click(&mut show);
        assert!(peak(&show.play(20)) < 1e-9);
        let place = at(&show).expect("it is playing");
        assert!((0.2..0.4).contains(&place), "{place}");
        assert_eq!(show.app.uniform(PortRef::new(node, "position")), Some(0.0));
        click(&mut show);
        show.play(2);
        assert_eq!(at(&show), None, "a second click stops it");
        click(&mut show);
        assert!(peak(&show.play(80)) < 1e-9);
        assert_eq!(at(&show), None, "it ends by itself");
    }
    show.app.transport(transport::Command::Pause);
    show.play(5);
    click(&mut show);
    show.play(20);
    let place = at(&show).expect("it plays while the show is paused");
    assert!((0.2..0.4).contains(&place), "{place}");
}
