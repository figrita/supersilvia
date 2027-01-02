// SPDX-License-Identifier: AGPL-3.0-or-later

//! What sound costs: how much of one processor core a patch takes to be played as fast as it is
//! heard, for patches of 10, 50 and 200 nodes, for one voice played as 8 and as 16, for each
//! synth of the Example Library with 8 notes held, for a loop, and for one of each node.
//!
//! ```sh
//! cargo run --release --example sound_bench
//! ```
//!
//! Nothing is heard and no device is opened: the engine plays into a buffer, ten seconds of the
//! show at a time, five times over, and the quickest counts.

use std::collections::HashMap;
use std::time::Instant;
use supersilvia::audio::engine::{Change, Engine, Program, SECOND, Said, What};
use supersilvia::audio::samples::Samples;
use supersilvia::examples::EXAMPLES;
use supersilvia::graph::{ControlValue, Graph, NodeId, PortRef};
use supersilvia::nodes::add_to_graph;
use supersilvia::nodes::cpu::number;
use supersilvia::nodes::sound::analogkit;
use supersilvia::nodes::sound::drumsampler::{self, KEYS};
use supersilvia::nodes::sound::patch::{ends, patch};
use supersilvia::project::{AssetPaths, Project};

/// Seconds of sound a measurement plays.
const LONG: f64 = 10.0;
/// The show's samples between two frames at 60 a second, which is what is asked for at once.
const FRAME: usize = 800;

/// A graph, how many notes every list and every action list in it has, and the files it plays.
struct Patch(Graph, usize, Vec<Samples>);

impl Patch {
    fn new(notes: usize) -> Self {
        Self(Graph::new(), notes, Vec::new())
    }

    fn add(&mut self, slug: &str) -> NodeId {
        add_to_graph(&mut self.0, slug, eframe::egui::Pos2::ZERO).expect(slug)
    }

    fn cable(&mut self, from: NodeId, out: &'static str, to: NodeId, input: &'static str) {
        let (from, to) = (PortRef::new(from, out), PortRef::new(to, input));
        self.0.connect(from, to).unwrap();
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let node = self.0.get_mut(node).unwrap();
        node.controls.insert(key, ControlValue::Float(value));
    }

    fn option(&mut self, node: NodeId, key: &'static str, value: &str) {
        let node = self.0.get_mut(node).unwrap();
        node.options.insert(key, value.to_owned());
    }

    /// Ten nodes that are one voice with nothing in it that adds voices up: its end, its two Tones
    /// and its Envelope.
    fn played(&mut self) -> (NodeId, [NodeId; 2], NodeId) {
        let (one, two, hiss) = (self.add("tone"), self.add("tone"), self.add("hiss"));
        let (both, rough) = (self.add("add"), self.add("add"));
        let (filter, thin) = (self.add("filter"), self.add("filter"));
        let (gate, loud, half) = (
            self.add("envelope"),
            self.add("multiply"),
            self.add("multiply"),
        );
        self.option(one, "waveform", "saw");
        self.option(two, "waveform", "square");
        self.cable(one, "sound", both, "a");
        self.cable(two, "sound", both, "b");
        self.cable(both, "output", rough, "a");
        self.cable(hiss, "sound", rough, "b");
        self.cable(rough, "output", filter, "input");
        self.cable(filter, "sound", thin, "input");
        self.cable(thin, "sound", loud, "a");
        self.cable(gate, "sound", loud, "b");
        self.cable(loud, "output", half, "a");
        self.set(half, "b", 0.5);
        (half, [one, two], gate)
    }

    /// Ten nodes that are one voice, added to what came before it.
    fn voice(&mut self, before: Option<NodeId>, pitch: f32) -> NodeId {
        let (one, two, hiss) = (self.add("tone"), self.add("tone"), self.add("hiss"));
        let (both, filter, gate) = (self.add("add"), self.add("filter"), self.add("envelope"));
        let (loud, echo) = (self.add("multiply"), self.add("echo"));
        let (rough, sum) = (self.add("add"), self.add("add"));
        self.option(one, "waveform", "saw");
        self.option(two, "waveform", "square");
        self.set(one, "pitch", pitch);
        self.set(two, "pitch", pitch * 1.005);
        self.cable(one, "sound", both, "a");
        self.cable(two, "sound", both, "b");
        self.cable(both, "output", rough, "a");
        self.cable(hiss, "sound", rough, "b");
        self.cable(rough, "output", filter, "input");
        self.cable(filter, "sound", loud, "a");
        self.cable(gate, "sound", loud, "b");
        self.cable(loud, "output", echo, "input");
        self.cable(echo, "sound", sum, "a");
        if let Some(before) = before {
            self.cable(before, "output", sum, "b");
        }
        sum
    }

    /// A Drum Sampler with every pad sounding all the time, and all that a pad has turned on.
    fn kit(&mut self) -> NodeId {
        let kit = self.add("drumsampler");
        // With no project, what is read of a file is kept where the program runs.
        let dir = std::env::temp_dir().join("supersilvia sound bench");
        std::fs::create_dir_all(&dir).expect("a temporary folder");
        std::env::set_current_dir(&dir).expect("a temporary folder");
        let file = dir.join("noise.wav");
        let size = 48_000 * 60 * 2_u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + size).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data");
        bytes.extend(size.to_le_bytes());
        bytes.extend(
            (0..size / 2).flat_map(|i| ((i * 7919 % 20_011) as i16 - 10_000).to_le_bytes()),
        );
        std::fs::write(&file, bytes).expect("a file to play");
        for keys in &KEYS {
            self.option(kit, keys.file, file.to_str().expect("a plain path"));
            self.option(kit, keys.filter, "lowpass");
            for (number, value) in [
                (drumsampler::PITCH, 3.0),
                (drumsampler::BEND, 5.0),
                (drumsampler::DRIVE, 0.4),
                (drumsampler::SWEEP, 2.0),
                (drumsampler::SUSTAIN, 0.5),
            ] {
                self.set(kit, keys.numbers[number], value);
            }
        }
        // Read before the clock is started, and held for the patch to find.
        let sound = Samples::named(file.to_str().unwrap(), &AssetPaths::default()).unwrap();
        while sound.landed().is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(sound.landed().unwrap().is_ok(), "{:?}", sound.landed());
        self.2.push(sound);
        kit
    }

    /// Nanoseconds a sample, and the milliseconds it takes to work the patch out from the graph.
    fn costs(&self) -> (f64, f64) {
        let files = AssetPaths::default();
        let began = Instant::now();
        let found = patch(&self.0, &ends(&self.0, |_| true), &files);
        let numbers = found.numbers.iter().enumerate().map(|(i, to)| {
            let value = number(&self.0, &HashMap::new(), *to);
            What::Number(i, value, 0)
        });
        let presses = 0..found.presses.len();
        let presses = presses.map(|i| What::Press(i, None, supersilvia::nodes::Edge::Down));
        let lists = (0..found.lists.len()).map(|i| {
            let notes = (0..self.1).map(|n| 110.0 * 2_f64.powf(n as f64 / 4.0));
            What::List(i, notes.collect(), 0)
        });
        let changes = numbers.chain(lists).chain(presses);
        let changes = changes.map(|what| Change { at: 0, what }).collect();
        let widths = found.plan.widths(|_| self.1, |_| self.1);
        let program = Some(Program::new(&found.plan, &widths).expect("no endless loop"));
        let made = began.elapsed().as_secs_f64() * 1e3;
        let mut engine = Engine::new(0, 0);
        engine.hear(Said {
            from: 0,
            program,
            changes,
            playing: true,
        });
        let frames = (LONG * SECOND) as usize / FRAME;
        let best = (0..5).map(|_| {
            let began = Instant::now();
            for _ in 0..frames {
                std::hint::black_box(engine.play(FRAME));
            }
            began.elapsed().as_secs_f64()
        });
        let best = best.fold(f64::INFINITY, f64::min);
        (best * 1e9 / (frames * FRAME) as f64, made)
    }

    fn heard(&mut self, from: NodeId, out: &'static str) {
        let end = self.add("soundout");
        self.cable(from, out, end, "left");
    }
}

fn say(name: &str, patch: &Patch) {
    let (ns, made) = patch.costs();
    let share = ns * SECOND / 1e9 * 100.0;
    println!("{name:<28} {ns:>9.1} ns a sample {share:>8.3} % of a core {made:>7.3} ms to make");
}

fn main() {
    for voices in [1, 5, 20] {
        let mut patch = Patch::new(1);
        let last = (0..voices).fold(None, |before, i| {
            Some(patch.voice(before, 55.0 * (i + 1) as f32))
        });
        patch.heard(last.unwrap(), "output");
        say(&format!("{} nodes", voices * 10), &patch);
    }

    for notes in [1, 8, 16] {
        let mut patch = Patch::new(notes);
        let (keys, gates) = (patch.add("notes"), patch.add("notestogates"));
        patch.cable(keys, "notes", gates, "notes");
        let (last, tones, gate) = patch.played();
        for tone in tones {
            patch.cable(gates, "pitch", tone, "pitch");
        }
        patch.cable(gates, "gate", gate, "gate");
        patch.heard(last, "output");
        say(&format!("10 nodes, {notes} voices"), &patch);
    }

    for synth in EXAMPLES.iter().filter(|e| e.category == "Sound") {
        let mut patch = Patch::new(16);
        Project::scratch()
            .import_workspace_text(synth.file, synth.title, None, &mut patch.0)
            .expect("an example is a workspace");
        say(synth.title, &patch);
    }

    // The same fifty, with a cable round all of them: a sample at a time.
    let mut patch = Patch::new(1);
    let round = patch.add("echo");
    let start = patch.add("multiply");
    patch.set(start, "b", 0.1);
    patch.cable(round, "sound", start, "a");
    let mut last = start;
    for _ in 0..48 {
        let next = patch.add("filter");
        let out = if last == start { "output" } else { "sound" };
        patch.cable(last, out, next, "input");
        last = next;
    }
    patch.cable(last, "sound", round, "input");
    patch.heard(round, "sound");
    say("50 nodes in one loop", &patch);

    for (name, outs) in [
        ("left", &["left"][..]),
        ("left and right", &["left", "right"]),
    ] {
        let mut patch = Patch::new(1);
        let kit = patch.kit();
        let end = patch.add("soundout");
        for out in outs {
            patch.cable(kit, out, end, out);
        }
        say(&format!("16 pads, {name}"), &patch);
    }

    let mut patch = Patch::new(1);
    let drums = patch.add("analogkit");
    // All sixteen ring on through all that is measured.
    patch.set(drums, "decay", 4.0);
    for keys in &analogkit::KEYS {
        patch.set(drums, keys.numbers[analogkit::DECAY], 5.0);
    }
    patch.heard(drums, "sound");
    say("Analog Kit, all 16 drums", &patch);

    for held in [false, true] {
        let mut patch = Patch::new(16);
        let (keys, synth) = (patch.add("notes"), patch.add("polymini"));
        patch.cable(keys, "notes", synth, "notes");
        if !held {
            // It is out before the first is measured.
            patch.set(synth, "loudSustain", 0.0);
            patch.set(synth, "loudDecay", 0.003);
        }
        patch.heard(synth, "sound");
        let how = if held { "played" } else { "silent" };
        say(&format!("Poly Mini, {how}"), &patch);
    }

    let mut patch = Patch::new(16);
    let (keys, bass) = (patch.add("notes"), patch.add("computerbass"));
    patch.cable(keys, "notes", bass, "notes");
    patch.heard(bass, "sound");
    say("Computer Bass, played", &patch);
    for old in [false, true] {
        let mut patch = Patch::new(16);
        let (keys, synth) = (patch.add("notes"), patch.add("cozytones"));
        patch.cable(keys, "notes", synth, "notes");
        patch.option(synth, "tone", "horn");
        for fault in ["battery", "speaker", "crosstalk"] {
            patch.set(synth, fault, if old { 0.5 } else { 0.0 });
        }
        patch.heard(synth, "sound");
        let how = if old { "old" } else { "new" };
        say(&format!("Cozy Tones, {how}"), &patch);
    }

    for kind in ["tonewheel", "transistor", "combo"] {
        let mut patch = Patch::new(16);
        let (keys, organ) = (patch.add("notes"), patch.add("organ"));
        patch.cable(keys, "notes", organ, "notes");
        patch.option(organ, "type", kind);
        patch.option(organ, "scanner", "c3");
        patch.option(organ, "percussion", "third");
        for bar in supersilvia::nodes::sound::organ::KEYS {
            patch.set(organ, bar, 8.0);
        }
        patch.heard(organ, "sound");
        say(&format!("Drawbar Organ, {kind}"), &patch);
    }

    for (slug, input, out) in [
        ("tone", None, "sound"),
        ("polymini", None, "sound"),
        ("hiss", None, "sound"),
        ("filter", Some("input"), "sound"),
        ("ladder", Some("input"), "sound"),
        ("envelope", None, "sound"),
        ("echo", Some("input"), "sound"),
        ("reverb", Some("input"), "sound"),
        ("spring", Some("input"), "sound"),
        ("chorus", Some("input"), "sound"),
        ("flanger", Some("input"), "sound"),
        ("phaser", Some("input"), "sound"),
        ("tremolo", Some("input"), "sound"),
        ("slicer", Some("input"), "sound"),
        ("rotary", Some("input"), "left"),
        ("autowah", Some("input"), "sound"),
        ("pitchshifter", Some("input"), "sound"),
        ("dirt", Some("input"), "sound"),
        ("amp", Some("input"), "sound"),
        ("compressor", Some("input"), "sound"),
        ("limiter", Some("input"), "sound"),
        ("bitcrusher", Some("input"), "sound"),
        ("graphiceq", Some("input"), "sound"),
        ("pitchsnap", Some("input"), "sound"),
        ("tape", Some("input"), "sound"),
        ("fourtrack", Some("track1"), "left"),
        ("vocoder", Some("voice"), "sound"),
        ("slew", Some("input"), "output"),
        ("add", Some("a"), "output"),
        ("formula", Some("a"), "output"),
        ("lastframe", Some("input"), "output"),
    ] {
        let mut patch = Patch::new(1);
        // A Filter's own steepest is one more of these, and a Pitch Snap works on a voice, not on noise.
        let ladder = slug == "ladder";
        let sings = slug == "pitchsnap";
        let spring = slug == "spring";
        let slug = match slug {
            "ladder" => "filter",
            "spring" => "reverb",
            slug => slug,
        };
        // A hundred of it, so the one around it is no part of the number.
        let quiet = patch.add("hiss");
        let voice = patch.add("tone");
        patch.option(voice, "waveform", "saw");
        patch.set(voice, "pitch", 110.0);
        let mut mix = quiet;
        for _ in 0..100 {
            let one = patch.add(slug);
            if slug == "formula" {
                patch.0.write_formula(one, "formula", "sin(a * 4)").unwrap();
            }
            if ladder {
                patch.option(one, "mode", "ladder");
            }
            if spring {
                patch.option(one, "mode", "spring");
            }
            if let Some(input) = input {
                patch.cable(if sings { voice } else { quiet }, "sound", one, input);
            }
            if slug == "vocoder" {
                patch.cable(voice, "sound", one, "synth");
            }
            let sum = patch.add("add");
            let key = if mix == quiet { "sound" } else { "output" };
            patch.cable(one, out, sum, "a");
            patch.cable(mix, key, sum, "b");
            mix = sum;
        }
        patch.heard(mix, "output");
        let name = match slug {
            _ if ladder => "ladder",
            _ if spring => "spring",
            slug => slug,
        };
        say(&format!("100 {name} and 100 add"), &patch);
    }
}
