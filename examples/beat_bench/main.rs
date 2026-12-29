// SPDX-License-Identifier: AGPL-3.0-or-later

//! How well, and how fast, a small network and a clock find the beat of a track: both run over
//! WAV files whose beats a person marked, a hop at a time as a live sound would arrive, and
//! nothing of the app runs with them.
//!
//! ```sh
//! cargo run --release --example beat_bench -- <beatnn_weights.h> <WAV or folder>... [--runs 5]
//! cargo run --release --example beat_bench -- --synth <folder>    # write tracks to try it on
//! cargo run --release --example beat_bench -- <beatnn_weights.h> <WAV>... --trace <folder>    # every hop, as CSV
//! AUBIO_LEDFX=<checkout> cargo test --example beat_bench          # without it, the network's tests skip
//! ```
//!
//! The weights are not in this repository. They are read out of `src/tempo/beatnn_weights.h` in a
//! checkout of <https://github.com/LedFx/aubio-ledfx> at 6b9c844.
//!
//! # Marks
//!
//! `track.wav` is marked by `track.txt` beside it. One mark a line, its time in seconds first:
//!
//! ```text
//! # Anything after a # at the head of a line is skipped.
//! 0.512 1        a downbeat: the first beat of a bar
//! 0.988          a beat; a 2, 3 or 4 after it says the same
//! 61.200 break   from here the beats are not scored: a breakdown, or a mix of two tempos
//! 92.004 back    the beat is back, and the time to find it again runs from the next mark
//! ```
//!
//! An Audacity label track, exported, is read too: `from`, `to` and `label` between tabs. The
//! label is what follows the time above, and an empty one is a beat. A file with no marks in it
//! says that the track has no beat, and what the clock counts there is wrong.
//!
//! # What is printed
//!
//! - **beat F** at 70 ms: 1 for every mark hit and nothing else. The first five seconds are not in
//!   it, as they are not in published figures. **forgiven** is the best of that, the same against
//!   twice the marks, and against every other mark; **as** says which it was.
//! - **heard F** is the network's own peaks scored the same way, forgiven, with no clock: where it
//!   is low the network did not hear the beat, and where only the clock's is, the clock lost it.
//! - **down F** is the clock's downbeats against the marked ones, not forgiven.
//! - **lock** is from the first mark to the first of eight in a row that the clock hits with no
//!   beat between them, and **relock** the same after each `back`. Both are forgiven.
//! - The time a hop took is the network's and the clock's together.

mod aubio;
mod clock;
mod marks;
mod net;
mod score;
mod synth;
mod wav;

use clock::{Beat, Clock};
use marks::Marks;
use net::{Heard, LATENCY, Net};
use score::{Score, score};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// What the tracker is held to.
const GO_BEAT: f64 = 0.80;
const GO_LOCK: f64 = 8.0;
const GO_MICROS: f64 = 100.0;
const GO_DOWNBEAT: f64 = 0.60;

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    const USAGE: &str = "beat_bench <beatnn_weights.h> <WAV or folder>... [--runs N] \
                         [--trace <folder>], or beat_bench --synth <folder>";
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--synth") {
        return write_synthesized(Path::new(args.get(1).ok_or(USAGE)?));
    }
    let mut runs = 5;
    if let Some(i) = args.iter().position(|a| a == "--runs") {
        runs = (args.get(i + 1).and_then(|n| n.parse().ok())).ok_or(USAGE)?;
        args.drain(i..i + 2);
    }
    let mut trace = None;
    if let Some(i) = args.iter().position(|a| a == "--trace") {
        trace = Some(PathBuf::from(args.get(i + 1).ok_or(USAGE)?));
        args.drain(i..i + 2);
    }
    let [weights, tracks @ ..] = args.as_slice() else {
        return Err(USAGE.to_string());
    };
    let weights = aubio::weights(Path::new(weights))?;
    let mut files = Vec::new();
    for track in tracks {
        files.extend(wavs(Path::new(track))?);
    }

    println!(
        "{:<30.30} {:>5} {:>7} {:>7} {:>8} {:>4} {:>6} {:>6}  relock s",
        "track", "s", "heard F", "beat F", "forgiven", "as", "down F", "lock s"
    );
    let mut sounds = Vec::new();
    let mut scores = Vec::new();
    for path in files {
        let marked = path.with_extension("txt");
        if !marked.exists() {
            println!("{:<30.30} no {}: skipped", name(&path), marked.display());
            continue;
        }
        let marks = Marks::read(&marked)?;
        let sound = wav::read(&path)?;
        let mut net = Net::new(&weights, sound.rate);
        let mut clock = Clock::new(hop(sound.rate));
        let heard = listen(&mut net, &mut clock, &sound, &mut Vec::new());
        if let Some(folder) = &trace {
            let path = folder.join(format!("{}.csv", name(&path)));
            std::fs::create_dir_all(folder)
                .and_then(|()| std::fs::write(&path, &heard.trace))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let seconds = sound.mono.len() as f64 / f64::from(sound.rate);
        if marks.beats.is_empty() {
            println!(
                "{:<30.30} {seconds:>5.0} no beat in it: the clock counted {}",
                name(&path),
                heard.beats.len()
            );
        } else {
            let (peaks, clock) = (
                score(&marks, &heard.peaks, &[]),
                score(&marks, &heard.beats, &heard.downbeats),
            );
            row(&name(&path), seconds, &peaks, &clock);
            scores.push((peaks, clock));
        }
        sounds.push((sound, net, clock));
    }
    if sounds.is_empty() {
        return Err("no track with marks beside it".to_string());
    }
    let micros = (runs > 0).then(|| time(&mut sounds, runs));
    if !scores.is_empty() {
        verdict(&scores, micros);
    }
    Ok(())
}

fn name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The WAV files at `path`, itself or in it, by name.
fn wavs(path: &Path) -> Result<Vec<PathBuf>, String> {
    if !path.is_dir() {
        return Ok(vec![path.to_path_buf()]);
    }
    let entries = std::fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")))
        .collect();
    files.sort();
    Ok(files)
}

fn write_synthesized(folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for (name, sound, marks) in synth::tracks() {
        wav::write(&folder.join(format!("{name}.wav")), synth::RATE, &sound)?;
        let path = folder.join(format!("{name}.txt"));
        std::fs::write(&path, marks.written()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// The times, in seconds, of what was heard and what the clock made of it.
#[derive(Default)]
struct Listened {
    /// The network's peaks that the clock would look at.
    peaks: Vec<f64>,
    beats: Vec<f64>,
    downbeats: Vec<f64>,
    /// Every hop, a line each.
    trace: String,
}

/// Seconds to a hop at `rate`.
fn hop(rate: u32) -> f64 {
    Net::hop_len(rate) as f64 / f64::from(rate)
}

/// Runs the network and the clock over a track from a reset, and adds what each hop took, in
/// microseconds.
fn listen(net: &mut Net, clock: &mut Clock, sound: &wav::Wav, took: &mut Vec<f64>) -> Listened {
    let (len, hop) = (Net::hop_len(sound.rate), hop(sound.rate));
    net.reset();
    clock.reset();
    let mut out = Listened {
        trace: "end,beat,downbeat,count,bpm,bar_slot,confidence,epoch\n".to_string(),
        ..Listened::default()
    };
    let mut before = Beat::default();
    let mut last = [0.0; 2];
    for (n, samples) in sound.mono.chunks_exact(len).enumerate() {
        let started = Instant::now();
        let heard = net.hop(samples);
        let beat = clock.hop(heard);
        took.push(started.elapsed().as_secs_f64() * 1e6);

        let end = (n + 1) as f64 * hop;
        let Heard { beat: chance, .. } = heard;
        if last[1] >= clock::PEAK && last[1] > last[0] && last[1] >= chance {
            out.peaks.push(end - (1 + LATENCY) as f64 * hop);
        }
        last = [last[1], chance];
        if let Some(part) = passed(&before, &beat) {
            let at = end - (1.0 - part) * hop;
            out.beats.push(at);
            if beat.bar_slot == 0 {
                out.downbeats.push(at);
            }
        }
        before = beat;
        let bpm = if beat.period > 0.0 {
            60.0 / beat.period
        } else {
            0.0
        };
        let _ = writeln!(
            out.trace,
            "{end:.4},{:.4},{:.4},{:.4},{bpm:.2},{},{:.3},{}",
            heard.beat, heard.downbeat, beat.count, beat.bar_slot, beat.confidence, beat.epoch
        );
    }
    out
}

/// How far into a hop the count passed a whole number, 0 to 1, or `None` if it did not. A jump
/// passes nothing.
fn passed(before: &Beat, after: &Beat) -> Option<f64> {
    let whole = after.count.floor();
    (after.epoch == before.epoch && after.epoch > 0 && whole > before.count.floor())
        .then(|| (whole - before.count) / (after.count - before.count))
}

fn row(name: &str, seconds: f64, peaks: &Score, clock: &Score) {
    let relocks: Vec<String> = clock.relocks.iter().map(|&s| wait(s)).collect();
    println!(
        "{name:<30.30} {seconds:>5.0} {:>7.2} {:>7.2} {:>8.2} {:>4} {:>6} {:>6}  {}",
        peaks.forgiven,
        clock.beat,
        clock.forgiven,
        clock.level.name(),
        clock
            .downbeat
            .map_or("-".to_string(), |f| format!("{f:.2}")),
        wait(clock.lock),
        relocks.join(" ")
    );
}

fn wait(seconds: f64) -> String {
    if seconds.is_finite() {
        format!("{seconds:.1}")
    } else {
        "never".to_string()
    }
}

/// Times every hop of every track, `runs` times over. The median hop of the slowest run.
fn time(sounds: &mut [(wav::Wav, Net, Clock)], runs: usize) -> f64 {
    println!("\nµs a hop      median     p99   worst");
    let mut slowest = 0.0_f64;
    for run in 1..=runs {
        let mut took = Vec::new();
        for (sound, net, clock) in &mut *sounds {
            listen(net, clock, sound, &mut took);
        }
        took.sort_by(f64::total_cmp);
        let at = |part: f64| took[((took.len() - 1) as f64 * part) as usize];
        println!(
            "run {run:<8} {:>7.1} {:>7.1} {:>7.1}",
            at(0.5),
            at(0.99),
            at(1.0)
        );
        slowest = slowest.max(at(0.5));
    }
    slowest
}

fn verdict(scores: &[(Score, Score)], micros: Option<f64>) {
    let mean = |values: Vec<f64>| values.iter().sum::<f64>() / values.len() as f64;
    let of = |get: fn(&Score) -> f64| mean(scores.iter().map(|(_, clock)| get(clock)).collect());
    let forgiven = of(|s| s.forgiven);
    let locks = median(scores.iter().map(|(_, s)| s.lock).collect());
    let relocks: Vec<f64> = (scores.iter())
        .flat_map(|(_, s)| s.relocks.iter().copied())
        .collect();
    let downbeats: Vec<f64> = scores.iter().filter_map(|(_, s)| s.downbeat).collect();

    println!("\n{} tracks, each counting the same", scores.len());
    println!(
        "heard F             {:.3}",
        mean(scores.iter().map(|(peaks, _)| peaks.forgiven).collect())
    );
    println!("beat F              {:.3}", of(|s| s.beat));
    if !relocks.is_empty() {
        println!("median relock       {} s", wait(median(relocks)));
    }
    let line = |what: &str, value: String, asked: String, ok: bool| {
        let word = if ok { "go" } else { "NO GO" };
        println!("{what:<19} {value:<9} {asked:<16} {word}");
    };
    line(
        "beat F, forgiven",
        format!("{forgiven:.3}"),
        format!("at least {GO_BEAT:.2}"),
        forgiven >= GO_BEAT,
    );
    line(
        "median lock",
        format!("{} s", wait(locks)),
        format!("within {GO_LOCK:.0} s"),
        locks <= GO_LOCK,
    );
    if let Some(micros) = micros {
        line(
            "median hop",
            format!("{micros:.1} µs"),
            format!("at most {GO_MICROS:.0} µs"),
            micros <= GO_MICROS,
        );
    }
    if !downbeats.is_empty() {
        let downbeat = mean(downbeats);
        println!(
            "{:<19} {downbeat:<9.3} at least {GO_DOWNBEAT:.2}    {}",
            "downbeat F",
            if downbeat >= GO_DOWNBEAT {
                "ship the tracked bar"
            } else {
                "ship without the tracked bar"
            }
        );
    }
}

/// The middle one, or the later of the middle two.
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The weights out of an aubio-ledfx checkout, or `None` where there is none.
    fn weights() -> Option<Vec<u8>> {
        let root = aubio::checkout()?;
        Some(aubio::weights(&root.join("src/tempo/beatnn_weights.h")).unwrap())
    }

    fn hear(weights: &[u8], mono: Vec<f32>) -> Listened {
        let sound = wav::Wav {
            rate: synth::RATE,
            mono,
        };
        let mut clock = Clock::new(hop(sound.rate));
        listen(
            &mut Net::new(weights, sound.rate),
            &mut clock,
            &sound,
            &mut Vec::new(),
        )
    }

    /// How far each beat from the eighth second to the last mark is from its mark, late above zero, sorted.
    fn off(heard: &Listened, marks: &Marks) -> Vec<f64> {
        let last = marks.beats[marks.beats.len() - 1].at + 0.1;
        let mut off: Vec<f64> = (heard.beats.iter().filter(|t| **t > 8.0 && **t < last))
            .map(|t| {
                (marks.beats.iter().map(|m| t - m.at))
                    .min_by(|a, b| a.abs().total_cmp(&b.abs()))
                    .unwrap()
            })
            .collect();
        off.sort_by(f64::total_cmp);
        off
    }

    #[test]
    fn a_kick_on_every_beat_is_found() {
        let Some(weights) = weights() else { return };
        for bpm in [90.0, 126.0, 174.0] {
            let (sound, marks) = synth::kicks(bpm, 30.0);
            let heard = hear(&weights, sound);
            let off = off(&heard, &marks);
            let (first, last) = (off[0] * 1e3, off[off.len() - 1] * 1e3);
            eprintln!(
                "{bpm} BPM: {} beats, {first:+.1} to {last:+.1} ms off",
                off.len()
            );
            assert!(first > -20.0 && last < 20.0, "{bpm} BPM: {first} {last}");
        }
    }

    #[test]
    fn silence_and_noise_fire_nothing() {
        let Some(weights) = weights() else { return };
        for (name, sound, marks) in synth::tracks() {
            if marks.beats.is_empty() {
                assert_eq!(hear(&weights, sound).beats, [0.0; 0], "{name}");
            }
        }
    }
}
