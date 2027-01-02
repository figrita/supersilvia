// SPDX-License-Identifier: AGPL-3.0-or-later

//! How well the chords of a song are heard (`supersilvia::audio::song`), over sound files whose chords are
//! known.
//!
//! ```sh
//! cargo run --release --example chord_bench -- --synth <folder>    # write songs to try it on
//! cargo run --release --example chord_bench -- <file or folder>...    # score them
//! cargo run --release --example chord_bench -- <file>... --tell    # and say each chord
//! ```
//!
//! `song.wav` has its chords in `song.lab` beside it, one a line: from which second, to which, and the
//! chord's name, as `0.000 2.400 Am7` or `0.000 2.400 A:min7`. `N` is where there is none.
//!
//! # What is printed
//!
//! - **right** is how much of the time the chord is the one that is written, as the major or minor triad it is
//!   built on. What is neither, a sus4, a dim or a fifth with no third, is not scored.
//! - **named** is how much of it has the very name that is written, its seventh and all. A ninth or more is read as
//!   its seventh, and what the app has no name for, a sixth or an augmented one, is not scored.
//! - **root** is the same of the root alone.
//! - **changes** is how many times as often the chord changes as it should: 1 is right, and 2 flickers.
//! - How long it took is the whole of the listening, beats and all.

mod synth;

use std::path::{Path, PathBuf};
use std::time::Instant;
use supersilvia::audio::song::hear::Heard;
use supersilvia::audio::song::{Asked, Chord, Kind, Song};
use supersilvia::audio::track::Track;

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let (mut files, mut tells) = (Vec::new(), false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--synth" => {
                let folder = args.next().ok_or("--synth needs a folder")?;
                return synth::write(Path::new(&folder));
            }
            "--tell" => tells = true,
            _ => gather(Path::new(&arg), &mut files)?,
        }
    }
    if files.is_empty() {
        return Err("no sound file with a .lab beside it: see the head of main.rs".to_owned());
    }
    let cache = std::env::temp_dir().join("supersilvia-chord-bench");
    std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let mut all = Score::default();
    println!(
        "{:>6} {:>6} {:>6} {:>8}",
        "right", "named", "root", "changes"
    );
    for file in &files {
        let wants = read(&file.with_extension("lab"))?;
        let track = Track::decode(file, &cache)?;
        let mut sound = Vec::new();
        track.read_between(0.0, track.duration(), &mut sound);
        let from = Instant::now();
        let song = Song::of(&Heard::of(&sound), Asked::default());
        let took = from.elapsed().as_secs_f64();
        let found = song.chords();
        let score = Score::of(&wants, &found, took, track.duration());
        score.say(&file.file_stem().unwrap_or_default().to_string_lossy());
        if tells {
            for (from, to, chord) in &found {
                println!("    {from:7.2} {to:7.2} {}", chord.name());
            }
        }
        all.add(&score);
    }
    all.say(&format!("all {}", files.len()));
    println!(
        "{:.1} ms for each minute of sound",
        all.took * 6e4 / all.long
    );
    Ok(())
}

/// The sound files at `path` that have their chords beside them.
fn gather(path: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    if path.is_file() {
        files.push(path.to_owned());
        return Ok(());
    }
    let read = std::fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut inside: Vec<PathBuf> = read.flatten().map(|entry| entry.path()).collect();
    inside.sort();
    let is_lab = |file: &PathBuf| file.extension().is_some_and(|end| end == "lab");
    files.extend(
        inside
            .into_iter()
            .filter(|file| !is_lab(file) && file.with_extension("lab").is_file()),
    );
    Ok(())
}

/// What is written of a stretch: its root, whether it is minor, where it is one or the other, and which of the
/// kinds that the app knows it is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Want {
    from: f64,
    to: f64,
    root: Option<u8>,
    is_minor: Option<bool>,
    kind: Option<Kind>,
}

fn read(path: &Path) -> Result<Vec<Want>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let lines = text.lines().filter(|line| !line.trim().is_empty());
    lines
        .map(|line| want(line).ok_or_else(|| format!("{}: {line}", path.display())))
        .collect()
}

fn want(line: &str) -> Option<Want> {
    let mut words = line.split_whitespace();
    let (from, to) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
    let name = words.next()?;
    let (root, kind, is_minor) = match named(name) {
        Some((root, kind)) => (Some(root), known(kind), third(kind)),
        None if matches!(name, "N" | "X") => (None, None, None),
        None => return None,
    };
    Some(Want {
        from,
        to,
        root,
        is_minor,
        kind,
    })
}

/// The root of a chord's name, and the rest of it without its bass.
fn named(name: &str) -> Option<(u8, &str)> {
    let mut left = name.chars();
    let at = "C.D.EF.G.A.B".find(left.next()?.to_ascii_uppercase())? as u8;
    let mut kind = left.as_str();
    let mut root = at;
    while let Some(sign) = kind.chars().next().filter(|c| matches!(c, '#' | 'b')) {
        root = (root + if sign == '#' { 1 } else { 11 }) % 12;
        kind = &kind[1..];
    }
    Some((root, kind.trim_start_matches(':').split('/').next()?))
}

/// Whether the third of a kind is minor. `None` where it has none or its fifth is another.
fn third(kind: &str) -> Option<bool> {
    // A list of notes alone has the third that is in it, if any.
    if let Some(notes) = kind.strip_prefix('(') {
        let has = |step: &str| notes.trim_end_matches(')').split(',').any(|n| n == step);
        return match (has("3"), has("b3")) {
            (true, false) => Some(false),
            (false, true) => Some(true),
            _ => None,
        };
    }
    // Or the third is the one that is left out.
    if kind.contains("*3") || kind.contains("*b3") {
        return None;
    }
    let kind = kind.split('(').next().unwrap_or_default();
    let neither = ["sus", "dim", "hdim", "aug", "5", "1", "m7b5"];
    if neither.iter().any(|of| kind.starts_with(of)) {
        return None;
    }
    Some(kind.starts_with('m') && !kind.starts_with("maj"))
}

/// Which of the kinds that the app names it is.
fn known(kind: &str) -> Option<Kind> {
    if kind.contains("*3") || kind.contains("*b3") {
        return None;
    }
    if kind.starts_with('(') {
        return matches!(kind, "(1,5)" | "(5)").then_some(Kind::Fifth);
    }
    Some(match kind.split('(').next().unwrap_or_default() {
        "" | "maj" => Kind::Major,
        "m" | "min" => Kind::Minor,
        "7" | "9" | "11" | "13" => Kind::Seventh,
        "maj7" | "maj9" => Kind::MajorSeventh,
        "m7" | "min7" | "m9" | "min9" | "min11" => Kind::MinorSeventh,
        "m7b5" | "hdim7" => Kind::HalfDiminished,
        "dim" => Kind::Diminished,
        "sus2" => Kind::Sus2,
        "sus4" => Kind::Sus4,
        "5" => Kind::Fifth,
        _ => return None,
    })
}

#[derive(Default)]
struct Score {
    /// Seconds: that are scored, that are right, the same of whole names, that have a root, and that have the right one.
    scored: f64,
    right: f64,
    kinds: f64,
    named: f64,
    rooted: f64,
    root: f64,
    /// How often it changes, and how often it should.
    changes: usize,
    wanted: usize,
    took: f64,
    long: f64,
}

impl Score {
    fn of(wants: &[Want], found: &[(f64, f64, Chord)], took: f64, long: f64) -> Self {
        let mut score = Self {
            took,
            long,
            changes: found.len().saturating_sub(1),
            ..Self::default()
        };
        let mut last = None;
        for want in wants {
            let Some(root) = want.root else { continue };
            let is = Some((want.root, want.is_minor, want.kind));
            score.wanted += usize::from(last.is_some() && last != is);
            last = is;
            // How much of it a chord of this sort is over.
            let over = |of: &dyn Fn(&Chord) -> bool| -> f64 {
                let those = found.iter().filter(|(.., chord)| of(chord));
                those
                    .map(|(a, b, _)| (b.min(want.to) - a.max(want.from)).max(0.0))
                    .sum()
            };
            score.rooted += want.to - want.from;
            score.root += over(&|chord| chord.root == root);
            if let Some(kind) = want.kind {
                score.kinds += want.to - want.from;
                score.named += over(&|chord| *chord == Chord { root, kind });
            }
            if let Some(is_minor) = want.is_minor {
                score.scored += want.to - want.from;
                score.right +=
                    over(&|chord| chord.root == root && chord.kind.third() == Some(is_minor));
            }
        }
        score
    }

    fn add(&mut self, other: &Self) {
        self.scored += other.scored;
        self.right += other.right;
        self.kinds += other.kinds;
        self.named += other.named;
        self.rooted += other.rooted;
        self.root += other.root;
        self.changes += other.changes;
        self.wanted += other.wanted;
        self.took += other.took;
        self.long += other.long;
    }

    fn say(&self, name: &str) {
        println!(
            "{:5.1}% {:5.1}% {:5.1}% {:8.2}  {name}",
            100.0 * self.right / self.scored.max(1e-9),
            100.0 * self.named / self.kinds.max(1e-9),
            100.0 * self.root / self.rooted.max(1e-9),
            self.changes as f64 / self.wanted.max(1) as f64,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_read_either_way() {
        use Kind::*;
        for (name, root, minor, kind) in [
            ("C", 0, Some(false), Some(Major)),
            ("A:min7", 9, Some(true), Some(MinorSeventh)),
            ("Am7", 9, Some(true), Some(MinorSeventh)),
            ("Bb:maj7", 10, Some(false), Some(MajorSeventh)),
            ("F#7/A#", 6, Some(false), Some(Seventh)),
            ("Cb", 11, Some(false), Some(Major)),
            ("G:sus4", 7, None, Some(Sus4)),
            ("B:hdim7", 11, None, Some(HalfDiminished)),
            ("C:maj6(*5)", 0, Some(false), None),
            ("C:(1,5)/1", 0, None, Some(Fifth)),
            ("C:(1,b3,5,2)/1", 0, Some(true), None),
            ("C:7(*3)", 0, None, None),
            ("C:9(*5)", 0, Some(false), Some(Seventh)),
        ] {
            let want = want(&format!("0 1 {name}")).unwrap();
            let is = (want.root, want.is_minor, want.kind);
            assert_eq!(is, (Some(root), minor, kind), "{name}");
        }
        assert_eq!(want("0 1 N").unwrap().root, None);
    }

    #[test]
    fn the_time_is_scored() {
        let wants = [want("0 4 Am").unwrap(), want("4 8 C:maj").unwrap()];
        let chord = |root, kind| Chord { root, kind };
        let am = chord(9, Kind::MinorSeventh);
        let found = [(0.0, 3.0, am), (3.0, 8.0, chord(0, Kind::Minor))];
        let score = Score::of(&wants, &found, 0.0, 8.0);
        assert_eq!((score.right, score.scored), (3.0, 8.0));
        assert_eq!((score.root, score.named), (7.0, 0.0));
        assert_eq!((score.changes, score.wanted), (1, 1));
    }
}
