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
//!   built on. What is neither, a sus4 or a dim, is not scored.
//! - **root** is the same of the root alone.
//! - **changes** is how many times as often the chord changes as it should: 1 is right, and 2 flickers.
//! - How long it took is the whole of the listening, beats and all.

mod synth;

use std::path::{Path, PathBuf};
use std::time::Instant;
use supersilvia::audio::song::hear::Heard;
use supersilvia::audio::song::{Asked, Root, Song};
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
    println!("{:>6} {:>6} {:>8}", "right", "root", "changes");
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
                println!("    {from:7.2} {to:7.2} {}", chord.chord());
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

/// What is written of a stretch: its root, and whether it is minor, where it is one or the other.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Want {
    from: f64,
    to: f64,
    root: Option<u8>,
    is_minor: Option<bool>,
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
    let (root, is_minor) = match named(name) {
        Some((root, is_minor)) => (Some(root), is_minor),
        None if matches!(name, "N" | "X") => (None, None),
        None => return None,
    };
    Some(Want {
        from,
        to,
        root,
        is_minor,
    })
}

fn named(name: &str) -> Option<(u8, Option<bool>)> {
    let mut left = name.chars();
    let at = "C.D.EF.G.A.B".find(left.next()?.to_ascii_uppercase())? as u8;
    let mut kind = left.as_str();
    let mut root = at;
    while let Some(sign) = kind.chars().next().filter(|c| matches!(c, '#' | 'b')) {
        root = (root + if sign == '#' { 1 } else { 11 }) % 12;
        kind = &kind[1..];
    }
    let kind = kind.trim_start_matches(':');
    let kind = kind.split(['/', '(']).next().unwrap_or_default();
    let neither = ["sus", "dim", "hdim", "aug", "5", "1", "m7b5"];
    let is_minor = if neither.iter().any(|of| kind.starts_with(of)) {
        None
    } else {
        Some(kind.starts_with('m') && !kind.starts_with("maj"))
    };
    Some((root, is_minor))
}

#[derive(Default)]
struct Score {
    /// Seconds: that are scored, that are right, that have a root, and that have the right one.
    scored: f64,
    right: f64,
    rooted: f64,
    root: f64,
    /// How often it changes, and how often it should.
    changes: usize,
    wanted: usize,
    took: f64,
    long: f64,
}

impl Score {
    fn of(wants: &[Want], found: &[(f64, f64, Root)], took: f64, long: f64) -> Self {
        let mut score = Self {
            took,
            long,
            changes: found.len().saturating_sub(1),
            ..Self::default()
        };
        let mut last = None;
        for want in wants {
            let Some(root) = want.root else { continue };
            let is = Some((want.root, want.is_minor));
            score.wanted += usize::from(last.is_some() && last != is);
            last = is;
            // How much of it a chord of this sort is over.
            let over = |of: &dyn Fn(&Root) -> bool| -> f64 {
                let those = found.iter().filter(|(.., chord)| of(chord));
                those
                    .map(|(a, b, _)| (b.min(want.to) - a.max(want.from)).max(0.0))
                    .sum()
            };
            score.rooted += want.to - want.from;
            score.root += over(&|chord| chord.note == root);
            if let Some(is_minor) = want.is_minor {
                score.scored += want.to - want.from;
                score.right += over(&|chord| chord.note == root && chord.minor == is_minor);
            }
        }
        score
    }

    fn add(&mut self, other: &Self) {
        self.scored += other.scored;
        self.right += other.right;
        self.rooted += other.rooted;
        self.root += other.root;
        self.changes += other.changes;
        self.wanted += other.wanted;
        self.took += other.took;
        self.long += other.long;
    }

    fn say(&self, name: &str) {
        println!(
            "{:5.1}% {:5.1}% {:8.2}  {name}",
            100.0 * self.right / self.scored.max(1e-9),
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
        for (name, is) in [
            ("C", (0, Some(false))),
            ("A:min7", (9, Some(true))),
            ("Am7", (9, Some(true))),
            ("Bb:maj7", (10, Some(false))),
            ("F#7/A#", (6, Some(false))),
            ("Cb", (11, Some(false))),
            ("G:sus4", (7, None)),
            ("B:hdim7", (11, None)),
        ] {
            assert_eq!(named(name), Some(is), "{name}");
        }
        assert_eq!(named("N"), None);
    }

    #[test]
    fn the_time_is_scored() {
        let wants = [want("0 4 Am").unwrap(), want("4 8 C:maj").unwrap()];
        let root = |note, minor| Root { note, minor };
        let found = [(0.0, 3.0, root(9, true)), (3.0, 8.0, root(0, true))];
        let score = Score::of(&wants, &found, 0.0, 8.0);
        assert_eq!((score.right, score.scored), (3.0, 8.0));
        assert_eq!(score.root, 7.0);
        assert_eq!((score.changes, score.wanted), (1, 1));
    }
}
