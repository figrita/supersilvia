// SPDX-License-Identifier: AGPL-3.0-or-later

//! `supersilvia --analyze <file>` and `supersilvia --loops <file>`: what a sound is and where it goes
//! round, as JSON on the terminal, for a script or an agent. The window's Find Loops says the same.

use crate::audio::samples::LONGEST;
use crate::audio::song::{
    self, Asked, LENGTHS, Loop, Song, Tempo, bars::METERS, harmony::Root, hear::Heard,
};
use crate::audio::track::{RATE, Track};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};

pub const ANALYZE: &str = "--analyze";
pub const LOOPS: &str = "--loops";

/// What was asked on the command line.
#[derive(Debug, Default, PartialEq)]
struct Args {
    file: PathBuf,
    asked: Asked,
    bars: Option<usize>,
    save: Option<PathBuf>,
}

impl Args {
    fn read(args: impl Iterator<Item = OsString>) -> Result<Self, String> {
        let mut out = Self::default();
        let mut args = args;
        while let Some(arg) = args.next() {
            let mut next = |what: &str| args.next().ok_or(format!("{what} needs a value"));
            let number = |value: OsString, what: &str| {
                let read = value.to_str().and_then(|v| v.parse::<usize>().ok());
                read.ok_or(format!("{what} needs a whole number"))
            };
            match arg.to_str() {
                Some(flag @ "--bars") => {
                    let bars = number(next(flag)?, flag)?;
                    if !LENGTHS.contains(&bars) {
                        return Err(format!("{flag} is one of {LENGTHS:?}"));
                    }
                    out.bars = Some(bars);
                }
                Some(flag @ "--save") => out.save = Some(next(flag)?.into()),
                Some(flag @ "--meter") => {
                    let meter = number(next(flag)?, flag)?;
                    if !METERS.contains(&meter) {
                        return Err(format!(
                            "{flag} is from {} to {}",
                            METERS.start(),
                            METERS.end()
                        ));
                    }
                    out.asked.meter = Some(meter);
                }
                Some(flag @ "--one") => out.asked.one = number(next(flag)?, flag)?,
                Some("--half") => out.asked.tempo = Tempo::Half,
                Some("--double") => out.asked.tempo = Tempo::Double,
                Some(flag) if flag.starts_with("--") => return Err(format!("there is no {flag}")),
                _ if out.file.as_os_str().is_empty() => out.file = arg.into(),
                _ => return Err("one file at a time".to_owned()),
            }
        }
        if out.file.as_os_str().is_empty() {
            return Err("which file?".to_owned());
        }
        Ok(out)
    }
}

/// Answer one of the two flags, and the exit code: 0, 1 where the file could not be read or has no beat,
/// 2 where it was asked wrongly.
pub fn command_line(flag: &str, args: impl Iterator<Item = OsString>) -> i32 {
    let args = match Args::read(args) {
        Ok(args) => args,
        Err(why) => {
            eprintln!("supersilvia {flag}: {why}");
            return 2;
        }
    };
    match answer(flag, &args) {
        Ok(said) => {
            // Whoever reads it may stop before its end.
            let _ = writeln!(std::io::stdout(), "{said:#}");
            0
        }
        Err(why) => {
            eprintln!("supersilvia {flag}: {why}");
            1
        }
    }
}

fn answer(flag: &str, args: &Args) -> Result<Value, String> {
    // Decoded once beside the computer's other temporary files, and gone again: there is no project here.
    let cache = std::env::temp_dir().join(format!("supersilvia-analyze-{}", std::process::id()));
    let said = listen(flag, args, &cache);
    let _ = std::fs::remove_dir_all(&cache);
    said
}

fn listen(flag: &str, args: &Args, cache: &Path) -> Result<Value, String> {
    let sound = Track::decode(&args.file, cache)?.middles(LONGEST)?;
    let heard = Heard::of(&sound);
    let song = Song::of(&heard, args.asked);
    let mut said = summary(&song, &args.file);
    if flag == ANALYZE {
        said["beats"] = (song.beats.iter())
            .map(|(at, place)| json!({ "at": round(*at), "in_bar": place + 1 }))
            .collect();
        said["bars"] = (song.bars.iter())
            .map(|bar| json!({ "at": round(song.beats[*bar].0), "chords": chords(&song, *bar) }))
            .collect();
        said["chords"] = (song.chords().iter())
            .map(|(from, to, chord)| {
                json!({ "from": round(*from), "to": round(*to), "name": chord.name() })
            })
            .collect();
        return Ok(said);
    }
    if song.bars.is_empty() {
        return Err(format!("{}: no bars are heard in it", args.file.display()));
    }
    let lengths = LENGTHS
        .into_iter()
        .filter(|n| args.bars.is_none_or(|bars| bars == *n));
    let mut found = Vec::new();
    for bars in lengths {
        for (i, it) in song.loops(&heard, &sound, bars).iter().enumerate() {
            let mut one = told(&song, it);
            if let Some(folder) = &args.save {
                let stem = args.file.file_stem().unwrap_or_default().to_string_lossy();
                let name = format!("{stem} {} {}.wav", song::named(bars), i + 1);
                let to = folder.join(name);
                std::fs::create_dir_all(folder)
                    .map_err(|e| format!("{}: {e}", folder.display()))?;
                song::save(&args.file, cache, it, &to)?;
                one["file"] = json!(to);
            }
            found.push(one);
        }
    }
    said["loops"] = found.into();
    Ok(said)
}

fn summary(song: &Song, file: &Path) -> Value {
    json!({
        "file": file,
        "seconds": round(song.seconds),
        "bpm": song.tempo().map(|t| (t * 100.0).round() / 100.0),
        "beats_to_a_bar": song.meter,
        "key": song.key.map(Root::key),
        "tuning_cents": song.tuning.round(),
        "is_a_loop_already": song.is_loop,
    })
}

fn told(song: &Song, it: &Loop) -> Value {
    let rate = f64::from(RATE);
    let bars = song.bars.iter().skip(it.bar).take(it.bars);
    json!({
        "bars": it.bars,
        "first_bar": it.bar + 1,
        "from": it.from as f64 / rate,
        "to": it.to as f64 / rate,
        "from_sample": it.from,
        "to_sample": it.to,
        "bar_seconds": it.bar_seconds(),
        "chords": bars.map(|bar| chords(song, *bar)).collect::<Vec<_>>(),
        "match": (f64::from(it.fits) * 1000.0).round() / 1000.0,
    })
}

fn chords(song: &Song, bar: usize) -> String {
    let chords: Vec<String> = song.over(bar).map(|(_, chord)| chord.name()).collect();
    chords.join("/")
}

/// To a tenth of a millisecond.
fn round(seconds: f64) -> f64 {
    (seconds * 1e4).round() / 1e4
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &[&str]) -> Result<Args, String> {
        Args::read(words.iter().map(OsString::from))
    }

    #[test]
    fn a_question_is_read_in_any_order() {
        let asked = Args {
            file: "a.mp3".into(),
            asked: Asked {
                tempo: Tempo::Half,
                meter: Some(3),
                one: 1,
            },
            bars: Some(4),
            save: Some("cuts".into()),
        };
        let words = "--bars 4 --half a.mp3 --save cuts --meter 3 --one 1";
        let words: Vec<&str> = words.split(' ').collect();
        assert_eq!(read(&words), Ok(asked));
    }

    #[test]
    fn a_wrong_question_is_refused() {
        for wrong in [
            &[][..],
            &["a", "b"],
            &["a", "--bars"],
            &["a", "--bars", "5"],
            &["a", "--what"],
        ] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }
}
