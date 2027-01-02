// SPDX-License-Identifier: AGPL-3.0-or-later

//! Songs played by the app's own synths, whose chords are known because they were written first: a chord part in
//! one of a few rhythms and voicings, a bass that does not stay on the root, drums, and a tune that
//! has notes in it which are of no chord.

use std::fmt::Write as _;
use std::path::Path;
use supersilvia::audio::Monitor;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value};
use supersilvia::nodes::sound::{analogkit, fmsynth, organ, polymini};
use supersilvia::timeline::notes::{Note, NoteId, Notes};
use supersilvia::{App, Command};

/// Sixteen bars of four beats.
const BARS: usize = 16;

/// Four bars of each, as steps over the key in semitones and the kind of chord. A bar of two chords has both.
const MAJOR: &[[&[(u8, &str)]; 4]] = &[
    [&[(0, "")], &[(7, "")], &[(9, "m")], &[(5, "")]],
    [&[(0, "")], &[(9, "m")], &[(5, "")], &[(7, "")]],
    [&[(2, "m7")], &[(7, "7")], &[(0, "maj7")], &[(0, "maj7")]],
    [&[(0, "")], &[(5, "")], &[(0, "")], &[(7, "7")]],
    [&[(0, "")], &[(4, "m")], &[(5, "")], &[(5, "m")]],
    [&[(5, "maj7")], &[(4, "m7")], &[(2, "m7")], &[(0, "maj7")]],
    [&[(0, "")], &[(10, "")], &[(5, "")], &[(0, "")]],
    [
        &[(0, ""), (5, "")],
        &[(0, ""), (7, "")],
        &[(9, "m")],
        &[(5, ""), (7, "")],
    ],
];
const MINOR: &[[&[(u8, &str)]; 4]] = &[
    [&[(0, "m")], &[(8, "")], &[(3, "")], &[(10, "")]],
    [&[(0, "m")], &[(10, "")], &[(8, "")], &[(7, "")]],
    [&[(0, "m7")], &[(5, "m7")], &[(0, "m7")], &[(7, "m7")]],
    [&[(0, "m")], &[(5, "m")], &[(7, "7")], &[(0, "m")]],
    [&[(0, "m")], &[(0, "m")], &[(5, "m")], &[(5, "m")]],
    [&[(0, "m7")], &[(5, "7")], &[(0, "m7")], &[(5, "7")]],
    [&[(8, "maj7")], &[(7, "m7")], &[(0, "m7")], &[(0, "m7")]],
    [
        &[(0, "m"), (10, "")],
        &[(8, ""), (10, "")],
        &[(0, "m")],
        &[(7, "")],
    ],
];

/// And of more, each with how many beats it has: on the last beat of a bar, the second, over a bar line, or in
/// threes.
const ANYWHERE: &[&[(u8, &str, u8)]] = &[
    &[
        (0, "", 3),
        (7, "", 1),
        (9, "m", 3),
        (7, "", 1),
        (5, "", 4),
        (7, "sus4", 2),
        (7, "", 2),
    ],
    &[
        (0, "m", 3),
        (10, "", 1),
        (8, "", 3),
        (10, "", 1),
        (0, "m", 8),
    ],
    &[
        (0, "", 1),
        (5, "", 3),
        (0, "", 1),
        (7, "", 3),
        (0, "sus4", 4),
        (0, "", 4),
    ],
    &[(0, "m7", 3), (5, "7", 5), (2, "m7b5", 3), (7, "7", 5)],
    &[
        (0, "", 3),
        (9, "m", 3),
        (5, "", 2),
        (0, "", 3),
        (11, "dim", 3),
        (7, "", 2),
    ],
    &[
        (0, "5", 3),
        (3, "5", 1),
        (5, "5", 4),
        (0, "5", 3),
        (10, "5", 1),
        (8, "5", 4),
    ],
    &[
        (2, "m7", 2),
        (7, "7", 2),
        (0, "maj7", 7),
        (9, "m7", 1),
        (2, "m7", 4),
    ],
    &[
        (8, "maj7", 2),
        (7, "m7", 1),
        (5, "m7", 1),
        (0, "m7", 4),
        (0, "m", 7),
        (7, "", 1),
    ],
];

/// What plays the chords, and the tune.
const PLAYERS: &[(&str, &str)] = &[
    ("cozytones", "piano"),
    ("organ", "plain"),
    ("polymini", "strings"),
    ("fmsynth", ""),
    ("cozytones", "harpsichord"),
    ("organ", "gospel"),
    ("polymini", "clavichord"),
    ("cozytones", "vibraphone"),
];

/// Where a chord is struck in its bar and for how long, in beats.
const RHYTHMS: &[&[(f64, f64)]] = &[
    &[(0.0, 3.8)],
    &[(0.0, 0.9), (1.0, 0.9), (2.0, 0.9), (3.0, 0.9)],
    &[(0.0, 1.4), (1.5, 1.0), (3.0, 0.9)],
    &[(0.5, 0.3), (1.5, 0.3), (2.5, 0.3), (3.5, 0.3)],
];

const NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// How many songs change at a bar or in the middle of one, and how many there are with those that change anywhere.
const HALVES: usize = 32;
const SONGS: usize = 64;

/// Where a chord of so many beats is struck that begins on a beat of a bar: as it begins, and in the rhythm of
/// each bar it is in.
fn across(rhythm: &[(f64, f64)], from: usize, long: usize) -> Vec<(f64, f64)> {
    let bars = (0..=(from + long) / 4).map(|bar| bar as f64 * 4.0 - from as f64);
    let strikes = bars.flat_map(|bar| rhythm.iter().map(move |(on, held)| (bar + on, *held)));
    let mut strikes: Vec<(f64, f64)> = strikes.filter(|(on, _)| *on >= 0.0).collect();
    if strikes.first().is_none_or(|(on, _)| *on > 0.0) {
        strikes.insert(0, (0.0, 0.4));
    }
    strikes
}

/// The same numbers every time.
struct Random(u64);

impl Random {
    fn to(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % below
    }
}

/// Beats, and keys: 60 is middle C.
type Part = Vec<(f64, f64, u8)>;

struct Song {
    beats: f64,
    chords: Vec<(f64, f64, String)>,
    part: Part,
    bass: Part,
    tune: Part,
    has_drums: bool,
}

impl Song {
    fn of(nth: usize) -> Self {
        let mut random = Random(0x9e37_79b9_7f4a_7c15 ^ (nth as u64 + 1).wrapping_mul(0x2545_f491));
        (0..8).for_each(|_| _ = random.to(2));
        let key = random.to(12) as u8;
        let of = if nth.is_multiple_of(2) { MAJOR } else { MINOR };
        let (verse, other) = (of[nth / 2 % of.len()], of[random.to(of.len())]);
        let rhythm = RHYTHMS[nth / 3 % RHYTHMS.len()];
        let mut song = Self {
            beats: 72.0 + random.to(68) as f64,
            chords: Vec::new(),
            part: Vec::new(),
            bass: Vec::new(),
            tune: Vec::new(),
            has_drums: nth % 4 != 3,
        };
        let scale: &[u8] = if nth.is_multiple_of(2) {
            &[0, 2, 4, 5, 7, 9, 11]
        } else {
            &[0, 2, 3, 5, 7, 8, 10]
        };
        // The chords of four bars, over and over.
        let mut at = 0;
        while nth >= HALVES && at < BARS * 4 {
            for (over, kind, long) in ANYWHERE[nth % ANYWHERE.len()] {
                let long = usize::from(*long);
                let root = (key + over) % 12;
                let strikes = across(rhythm, at % 4, long);
                song.chord(at as f64, long as f64, root, kind, &strikes, &mut random);
                at += long;
            }
        }
        for bar in 0..BARS {
            let four = if bar / 4 == 2 { other } else { verse };
            let chords = four[bar % 4];
            let long = 4.0 / chords.len() as f64;
            for (i, (over, kind)) in chords.iter().enumerate().filter(|_| nth < HALVES) {
                let at = bar as f64 * 4.0 + i as f64 * long;
                let root = (key + over) % 12;
                song.chord(at, long, root, kind, rhythm, &mut random);
            }
            for half in 0..8 {
                // Of the scale, and as like as not of no chord.
                if random.to(3) == 0 {
                    let at = bar as f64 * 4.0 + half as f64 * 0.5;
                    let step = scale[random.to(scale.len())];
                    song.tune.push((at, 0.45, 72 + (key + step) % 12));
                }
            }
        }
        song
    }

    fn chord(
        &mut self,
        at: f64,
        long: f64,
        root: u8,
        kind: &str,
        rhythm: &[(f64, f64)],
        random: &mut Random,
    ) {
        let second = 60.0 / self.beats;
        let name = format!("{}{kind}", NAMES[usize::from(root)]);
        self.chords.push((at * second, (at + long) * second, name));
        let third = if kind == "dim" || kind.starts_with('m') && kind != "maj7" {
            3
        } else {
            4
        };
        let mut over = vec![0, third, 7];
        match kind {
            "7" | "m7" => over.push(10),
            "maj7" => over.push(11),
            "sus4" => over[1] = 5,
            "5" => over = vec![0, 7],
            "dim" => over = vec![0, 3, 6],
            "m7b5" => over = vec![0, 3, 6, 10],
            _ => {}
        }
        // All in an octave about middle C, so it is as often as not turned over.
        let keys: Vec<u8> = over.iter().map(|o| 55 + (root + o + 5) % 12).collect();
        for (on, held) in rhythm.iter().filter(|(on, _)| *on < long) {
            let held = held.min(long - on);
            self.part
                .extend(keys.iter().map(|key| (at + on, held, *key)));
        }
        // The root on the one, and then it, the fifth, the third, or a step on the way.
        let low = 28 + (root + 8) % 12;
        self.bass.push((at, 0.9, low));
        for beat in 1..long as usize {
            let over = [0, over[over.len().min(3) - 1], 0, over[1], 2][random.to(5)];
            self.bass.push((at + beat as f64, 0.9, low + over));
        }
    }
}

struct Band {
    app: App,
    now: f64,
}

impl Band {
    fn add(&mut self, slug: &'static str) -> NodeId {
        let workspace = self.app.graph().default_workspace();
        let at = eframe::egui::Pos2::ZERO;
        let add = Command::AddNode {
            slug,
            at,
            workspace,
        };
        self.app.apply(add).expect("a node of the library");
        let all = self.app.graph().iter().map(|(id, _)| id);
        all.max().expect("the one just added")
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).expect("a control of its");
    }

    fn option(&mut self, node: NodeId, key: &'static str, value: &str) {
        let value = value.to_owned();
        let set = Command::SetOption { node, key, value };
        self.app.apply(set).expect("an option of its");
    }

    fn cable(&mut self, from: (NodeId, &'static str), to: (NodeId, &'static str)) {
        let (from, to) = (PortRef::new(from.0, from.1), PortRef::new(to.0, to.1));
        let connect = Command::Connect { from, to };
        self.app.apply(connect).expect("a legal cable");
    }

    fn player(&mut self, slug: &'static str, sound: &str) -> NodeId {
        let node = self.add(slug);
        let named = |names: &[(&str, &str)]| names.iter().position(|(key, _)| *key == sound);
        let settings = match slug {
            "organ" => named(organ::presets::NAMES).map(organ::presets::settings),
            "polymini" => named(polymini::presets::NAMES).map(polymini::presets::settings),
            "cozytones" => {
                self.option(node, "tone", sound);
                None
            }
            _ => {
                let first = &fmsynth::presets::PRESETS[0];
                Some(first.patch.settings(fmsynth::presets::CHOICES[0].0))
            }
        };
        if let Some(settings) = settings {
            for (key, value) in settings.options {
                self.option(node, key, &value);
            }
            for (key, value) in settings.controls {
                self.set(node, key, value);
            }
        }
        node
    }

    /// Cable a part through a player to the speakers.
    fn plays(&mut self, part: &Part, beats: f64, (slug, sound): (&'static str, &str), level: f32) {
        let roll = self.add("pianoroll");
        let mut notes = Notes::new(String::new());
        let note = |(at, long, key): &(f64, f64, u8)| Note {
            id: NoteId::default(),
            at: *at,
            long: *long,
            key: *key,
            velocity: 0.8,
        };
        notes.put(part.iter().map(note).collect::<Vec<_>>());
        let (node, key, value) = (roll, "snippet", Value::Notes(notes));
        let set = Command::SetValue { node, key, value };
        self.app.apply(set).expect("a roll holds notes");
        self.set(roll, "length", BARS as f32 * 4.0);
        self.timed(roll, beats);
        let player = self.player(slug, sound);
        self.cable((roll, "notes"), (player, "notes"));
        self.out(player, level);
    }

    /// At so many beats a minute, by its own clock.
    fn timed(&mut self, node: NodeId, beats: f64) {
        self.option(node, "clockMode", "free");
        self.set(node, "speed", (beats / 120.0) as f32);
    }

    fn out(&mut self, player: NodeId, level: f32) {
        let end = self.add("soundout");
        self.cable((player, "sound"), (end, "left"));
        self.set(end, "level", level);
    }

    fn run(mut self, seconds: f64) -> Vec<f32> {
        let tape = Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0));
        while self.now < seconds {
            self.app.push_inputs();
            self.app.publish_plan();
            self.app.tick(1.0 / 60.0);
            self.now += 1.0 / 60.0;
        }
        let sound = tape.take(self.now);
        sound
            .iter()
            .map(|both| f32::midpoint(both[0], both[1]))
            .collect()
    }
}

/// Write eight songs for each player, and their chords.
pub fn write(folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for nth in 0..SONGS {
        let song = Song::of(nth);
        let player = PLAYERS[nth / 4 % PLAYERS.len()];
        let mut band = Band {
            app: App::headless(),
            now: 0.0,
        };
        band.plays(&song.part, song.beats, player, 0.5);
        band.plays(&song.bass, song.beats, ("polymini", "pluck"), 0.5);
        band.plays(&song.tune, song.beats, ("cozytones", "flute"), 0.35);
        if song.has_drums {
            let drums = band.add(analogkit::DEF.slug);
            band.timed(drums, song.beats);
            band.out(drums, 0.5);
        }
        let mut sound = band.run(BARS as f64 * 240.0 / song.beats);
        let peak = sound.iter().fold(1e-6_f32, |most, v| most.max(v.abs()));
        for v in &mut sound {
            *v *= 0.8 / peak;
        }
        let name = format!("{nth:02} {} {}", player.0, player.1);
        let file = folder.join(name.trim_end()).with_extension("wav");
        supersilvia::audio::taking::write_all(&file, &sound)
            .map_err(|e| format!("{}: {e}", file.display()))?;
        let mut lab = String::new();
        for (from, to, chord) in &song.chords {
            _ = writeln!(lab, "{from:.3} {to:.3} {chord}");
        }
        std::fs::write(file.with_extension("lab"), lab).map_err(|e| e.to_string())?;
        println!("{}", file.display());
    }
    Ok(())
}
