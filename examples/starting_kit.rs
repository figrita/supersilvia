// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Drum Sampler's starting kit, made of the app's own sound nodes: every WAV in `assets/kit/`.
//!
//! ```sh
//! cargo run --release --example starting_kit -- assets/kit
//! ```
//!
//! Nothing is heard: each patch is played into a buffer, brought to one loudness and written. The
//! same nodes give the same files to the bit.

use std::collections::HashMap;
use std::path::Path;
use supersilvia::audio::engine::{Change, Engine, Program, SECOND, Said, What};
use supersilvia::graph::{ControlValue, Graph, NodeId, PortRef};
use supersilvia::nodes::Edge;
use supersilvia::nodes::add_to_graph;
use supersilvia::nodes::cpu::number;
use supersilvia::nodes::sound::patch::{ends, patch};
use supersilvia::project::AssetPaths;

/// How much of an Envelope's way up is left off, in samples, so a drum begins with its blow.
const BLOW: usize = 72;
/// How long the last of a file fades, in samples.
const LAST: usize = 480;
/// The highest a file goes.
const PEAK: f32 = 0.9;

#[derive(Default)]
struct Kit(Graph);

/// A Formula that rounds off what goes over 1: the hyperbolic tangent.
fn soft(text: &str) -> String {
    format!("1 - 2 / (exp(2 * ({text})) + 1)")
}

/// An output of a node.
type From = (NodeId, &'static str);

impl Kit {
    fn add(&mut self, slug: &str, numbers: &[(&'static str, f32)]) -> NodeId {
        let id = add_to_graph(&mut self.0, slug, eframe::egui::Pos2::ZERO).expect(slug);
        let node = self.0.get_mut(id).unwrap();
        for (key, value) in numbers {
            node.controls.insert(key, ControlValue::Float(*value));
        }
        id
    }

    fn option(&mut self, node: NodeId, key: &'static str, value: &str) {
        let node = self.0.get_mut(node).unwrap();
        node.options.insert(key, value.to_owned());
    }

    fn cable(&mut self, from: From, to: NodeId, input: &'static str) {
        let from = PortRef::new(from.0, from.1);
        self.0.connect(from, PortRef::new(to, input)).unwrap();
    }

    /// A hit that is gone after `decay` seconds.
    fn fall(&mut self, decay: f32) -> From {
        let numbers = [("attack", 0.0), ("decay", decay), ("sustain", 0.0)];
        (self.add("envelope", &numbers), "sound")
    }

    fn formula(&mut self, text: &str, over: &[(&'static str, From)]) -> From {
        let node = self.add("formula", &[]);
        self.0.write_formula(node, "formula", text).unwrap();
        for (input, from) in over {
            self.cable(*from, node, input);
        }
        self.0.settle_formulas();
        let written = self.0.get(node).unwrap().values["formula"].formula();
        let fault = written.expect("a formula").fault();
        assert!(fault.is_none(), "{text}: {fault:?}");
        (node, "output")
    }

    /// A tone that falls to `pitch` from `over` times that, in `bend` seconds.
    fn drum(&mut self, waveform: &str, pitch: f32, over: f32, bend: f32) -> From {
        let fall = self.fall(bend);
        let up = pitch * (over - 1.0);
        let hertz = self.formula(&format!("{pitch} + a * {up}"), &[("a", fall)]);
        let tone = self.add("tone", &[("level", 1.0)]);
        self.option(tone, "waveform", waveform);
        self.cable(hertz, tone, "pitch");
        (tone, "sound")
    }

    fn noise(&mut self, mode: &str, cutoff: f32, resonance: f32) -> From {
        let mut last = (self.add("hiss", &[("level", 1.0)]), "sound");
        for _ in 0..2 {
            let numbers = [("cutoff", cutoff), ("resonance", resonance)];
            let filter = self.add("filter", &numbers);
            self.option(filter, "mode", mode);
            self.cable(last, filter, "input");
            last = (filter, "sound");
        }
        last
    }

    /// `seconds` of what `from` gives, with every action in the patch hit at each of `hits`.
    fn write(mut self, from: From, seconds: f64, hits: &[i64], path: &Path) {
        let end = self.add("listen", &[]);
        self.cable(from, end, "input");
        let found = patch(&self.0, &ends(&self.0, |_| true), &AssetPaths::default());
        let numbers = found.numbers.iter().enumerate().map(|(i, to)| {
            let what = What::Number(i, number(&self.0, &HashMap::new(), *to), 0);
            Change { at: 0, what }
        });
        let mut changes: Vec<Change> = numbers.collect();
        for at in hits {
            changes.extend((0..found.presses.len()).map(|i| Change {
                at: *at,
                what: What::Press(i, None, Edge::Down),
            }));
        }
        let mut engine = Engine::new(0, 0);
        engine.hear(Said {
            from: 0,
            program: Some(
                Program::new(&found.plan, &found.plan.widths(|_| 1, |_| 1)).expect("no loop"),
            ),
            changes,
            playing: true,
        });
        let played = engine.play(BLOW + (seconds * SECOND) as usize);
        let mut sound: Vec<f32> = played.each[0].1[BLOW..].iter().map(|s| s[0]).collect();
        let top = sound.iter().fold(0.0, |top: f32, v| top.max(v.abs()));
        let len = sound.len();
        for (i, v) in sound.iter_mut().enumerate() {
            *v *= PEAK / top * ((len - i) as f32 / LAST as f32).min(1.0);
        }
        wav(path, &sound);
    }
}

fn wav(path: &Path, sound: &[f32]) {
    let (rate, size) = (SECOND as u32, sound.len() as u32 * 2);
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * 2).to_le_bytes());
    bytes.extend(b"\x02\0\x10\0data");
    bytes.extend(size.to_le_bytes());
    bytes.extend(
        sound
            .iter()
            .flat_map(|v| ((v * 32767.0) as i16).to_le_bytes()),
    );
    std::fs::write(path, bytes).unwrap();
    println!("{}: {size} bytes", path.display());
}

fn main() {
    let out = std::env::args().nth(1).expect("the folder to write in");
    let to = |name: &str| Path::new(&out).join(name).with_extension("wav");

    let mut k = Kit::default();
    let (body, fall) = (k.drum("sine", 48.0, 5.0, 0.09), k.fall(0.42));
    let sum = k.formula(&soft("a * b * 2.2"), &[("a", body), ("b", fall)]);
    k.write(sum, 0.4, &[0], &to("kick"));

    let mut k = Kit::default();
    let (body, short) = (k.drum("triangle", 185.0, 1.7, 0.04), k.fall(0.13));
    let (wires, long) = (k.noise("highpass", 1400.0, 0.6), k.fall(0.24));
    let body = k.formula("a * b", &[("a", body), ("b", short)]);
    let wires = k.formula("a * b", &[("a", wires), ("b", long)]);
    let sum = k.formula(&soft("a * 1.1 + b * 0.9"), &[("a", body), ("b", wires)]);
    k.write(sum, 0.24, &[0], &to("snare"));

    // Four pairs of hands, not quite together.
    let mut k = Kit::default();
    let (hands, fall) = (k.noise("bandpass", 1300.0, 0.9), k.fall(0.2));
    let sum = k.formula(&soft("a * b * 1.5"), &[("a", hands), ("b", fall)]);
    k.write(sum, 0.26, &[0, 480, 1010, 1490], &to("clap"));

    let mut k = Kit::default();
    let (one, two) = (
        k.drum("triangle", 1720.0, 1.1, 0.01),
        k.drum("square", 460.0, 1.2, 0.01),
    );
    let fall = k.fall(0.05);
    let sum = k.formula("(a + b * 0.4) * c", &[("a", one), ("b", two), ("c", fall)]);
    k.write(sum, 0.06, &[0], &to("rim"));

    for (name, decay, long) in [("closed hat", 0.07, 0.08), ("open hat", 0.55, 0.45)] {
        let mut k = Kit::default();
        let (hiss, fall) = (k.noise("highpass", 7800.0, 1.1), k.fall(decay));
        let sum = k.formula("a * b", &[("a", hiss), ("b", fall)]);
        k.write(sum, long, &[0], &to(name));
    }

    let mut k = Kit::default();
    let (body, fall) = (k.drum("sine", 98.0, 1.9, 0.1), k.fall(0.42));
    let sum = k.formula(&soft("a * b * 1.4"), &[("a", body), ("b", fall)]);
    k.write(sum, 0.38, &[0], &to("tom"));
}
