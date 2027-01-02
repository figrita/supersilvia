// SPDX-License-Identifier: AGPL-3.0-or-later

//! The finders: a row of events made of what there is in a clip, its beats, bars, chords and pauses, or its
//! shots.
//!
//! A file is listened to or looked through by a worker, and what is found is put on the timeline where the
//! clip is by then, as one step. **The row is a row like any other from then on.** It does not follow the
//! clip, and nothing says where it came from but its name.

use super::shelf::Job;
use crate::app::App;
use crate::audio::pauses;
use crate::audio::song::hear::Heard;
use crate::audio::song::{Asked, Song};
use crate::audio::track::Track;
use crate::command::Command;
use crate::graph::NodeId;
use crate::nodes::Assets;
use crate::timeline::hits::{CLICKED, Hit, Hits};
use crate::timeline::shots::Shots;
use crate::timeline::{Clip, ClipId, Fps};
use crate::ui::timeline::Find;
use crate::video::shots;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The longest sound that is listened to whole, in seconds. Of a longer one it is what the clip plays.
const WHOLE: f64 = 900.0;

/// A song as it was heard, so its bars are not waited for after its beats.
type Last = Arc<Mutex<Option<(Part, Arc<Song>)>>>;

/// Which sound: its file, and from and to which second of it.
type Part = (PathBuf, (f64, f64));

/// What was found, in the seconds of the file: from when, for how long, and its name.
#[derive(Debug, Clone, PartialEq)]
enum Found {
    Events(Vec<(f64, f64, String)>),
    Shots(Shots),
}

/// One that is under way.
struct One {
    timeline: NodeId,
    clip: ClipId,
    what: Find,
    job: Option<Job<Result<Found, String>>>,
}

#[derive(Default)]
pub(super) struct Finding {
    jobs: Vec<One>,
    last: Last,
}

impl App {
    /// Find something in a clip. It goes on a row of its own once it has been.
    pub fn find_in(&mut self, ctx: &egui::Context, timeline: NodeId, clip: ClipId, what: Find) {
        let held = self.doc.graph().get(timeline).and_then(|n| n.timeline());
        let Some((held, it)) = held.and_then(|t| Some((t, t.clip(clip)?))) else {
            return;
        };
        let Some(file) = it.source.asset().map(str::to_owned) else {
            return;
        };
        let plays = plays(it, held.fps);
        let paths = self.project.asset_paths();
        let (path, cache) = (Assets::resolve(&paths, &file), paths.cache_dir());
        let copy = self.backstage.shelf.copy(&file);
        let last = Arc::clone(&self.backstage.finding.last);
        let job = Job::start(ctx, &file, move |stopped| {
            let found = match what {
                Find::Shots => {
                    shots::at(&cache, &path, copy.as_deref(), (stopped, &|_| ())).map(Found::Shots)
                }
                _ => listened(what, (&path, &cache), plays, &last, stopped).map(Found::Events),
            };
            Ok(Some(found))
        });
        let name = named(&file);
        self.say(format!("Finding the {} of {name}…", what.many()));
        self.backstage.finding.jobs.push(One {
            timeline,
            clip,
            what,
            job: Some(job),
        });
    }

    /// Put down what has been found.
    pub fn land_found(&mut self) {
        let mut done = Vec::new();
        self.backstage.finding.jobs.retain_mut(|one| {
            let Some((file, made)) = Job::collect(&mut one.job) else {
                return true;
            };
            done.push((one.timeline, one.clip, one.what, file, made));
            false
        });
        for (timeline, clip, what, file, made) in done {
            let name = named(&file);
            let made = made.unwrap_or_else(|| Err(format!("{name} could not be read")));
            let line = match made.and_then(|found| self.put_found(timeline, clip, what, &found)) {
                Ok(0) => format!("No {} found in {name}", what.many()),
                Ok(1) => format!("1 {} found in {name}", what.one()),
                Ok(many) => format!("{many} {} found in {name}", what.many()),
                Err(why) => why,
            };
            self.say(line);
        }
    }

    /// How many there are of them in the clip.
    fn put_found(
        &mut self,
        timeline: NodeId,
        clip: ClipId,
        what: Find,
        found: &Found,
    ) -> Result<usize, String> {
        let graph = self.doc.graph();
        let held = graph.get(timeline).and_then(|n| n.timeline());
        let it = held.and_then(|t| Some((t.clip(clip)?, t.fps)));
        let (it, fps) = it.ok_or("The clip is gone that something was found in")?;
        let hits = match found {
            Found::Events(events) => placed(it, fps, events),
            Found::Shots(shots) => shots_of(it, fps, shots),
        };
        if hits.is_empty() {
            return Ok(0);
        }
        let taken: Vec<&str> = graph
            .hits_of(timeline)
            .map(|(_, row)| row.name.as_str())
            .collect();
        let named = what.label();
        let more = (2..).map(|nth| format!("{named} {nth}"));
        let mut names = std::iter::once(named.to_owned()).chain(more);
        let name = names.find(|name| !taken.contains(&name.as_str()));
        let row = Hits::of(name.unwrap_or_default(), hits);
        let many = row.hits().len();
        self.end_gesture();
        let put = self.apply(Command::AddEventRow { timeline, row });
        self.end_gesture();
        put.map(|()| many).map_err(|e| format!("not done: {e}"))
    }
}

/// What a file is called, without its folder.
fn named(file: &str) -> String {
    let name = Path::new(file).file_name();
    name.map_or_else(
        || file.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The seconds of its file that a clip plays, the lower first.
fn plays(clip: &Clip, fps: Fps) -> (f64, f64) {
    let (a, b) = (clip.from, clip.second_at(clip.end(), fps));
    (a.min(b), a.max(b))
}

/// What there is to find in a sound, of which this is played.
fn listened(
    what: Find,
    (path, cache): (&Path, &Path),
    plays: (f64, f64),
    last: &Last,
    stopped: &dyn Fn() -> bool,
) -> Result<Vec<(f64, f64, String)>, String> {
    let track = Track::decode(path, cache)?;
    if what == Find::Pauses {
        let found = pauses::find(&track, plays, stopped).into_iter();
        return Ok(found.map(|(a, b)| (a, b - a, String::new())).collect());
    }
    let long = track.duration();
    let (from, to) = if long <= WHOLE {
        (0.0, long)
    } else {
        let from = plays.0.clamp(0.0, long);
        (from, plays.1.min(from + WHOLE).min(long))
    };
    let part = (path.to_owned(), (from, to));
    // Held while it is listened to, so whoever wants the same song waits for it.
    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
    let song = match &*last {
        Some((of, song)) if *of == part => Arc::clone(song),
        _ => {
            let mut sound = Vec::new();
            track.read_between(from, to, &mut sound);
            let song = Arc::new(Song::of(&Heard::of(&sound), Asked::default()));
            *last = Some((part, Arc::clone(&song)));
            song
        }
    };
    let events = match what {
        Find::Bars => bars(&song),
        Find::Chords => chords(&song),
        _ => beats(&song),
    };
    let events = events.into_iter();
    Ok(events
        .map(|(at, long, name)| (from + at, long, name))
        .collect())
}

/// Every beat. The last of a song's is where it ends, which is none.
fn beats(song: &Song) -> Vec<(f64, f64, String)> {
    let at = song.beats.iter().map(|(at, _)| *at);
    let at = at.filter(|at| *at < song.seconds - 0.06);
    at.map(|at| (at, CLICKED, String::new())).collect()
}

fn bars(song: &Song) -> Vec<(f64, f64, String)> {
    let at = song.bars.iter().map(|bar| song.beats[*bar].0);
    at.map(|at| (at, CLICKED, String::new())).collect()
}

/// Each chord for as long as it is played over.
fn chords(song: &Song) -> Vec<(f64, f64, String)> {
    let found = song.chords().into_iter();
    found
        .map(|(from, to, chord)| (from, to - from, chord.name()))
        .collect()
}

/// These, which are in the seconds of a file, where the clip plays them.
fn placed(clip: &Clip, fps: Fps, events: &[(f64, f64, String)]) -> Vec<Hit> {
    let start = fps.seconds(clip.start);
    let long = fps.seconds(clip.length);
    let into = |second: f64| Some(fps.second(clip.into_at(second, fps)?));
    let place = |(at, held, name): &(f64, f64, String)| {
        let is_click = *held <= CLICKED;
        let (mut from, mut to) = (into(*at)?, into(at + held)?);
        if is_click {
            to = from + CLICKED;
        } else if to < from {
            (from, to) = (to, from);
        }
        // A beat is where it begins, and what lasts is as much of it as is played.
        if is_click && from < -1e-6 {
            return None;
        }
        // The last of a chord that is heard a little past the cut is no chord of this clip.
        let is_cut = from < 0.0 || to > long;
        let (from, to) = (from.max(0.0), to.min(long));
        let least = if is_cut && !is_click { CLICKED } else { 1e-3 };
        (to - from > least).then(|| Hit::new(start + from, to - from).named(name.clone()))
    };
    events.iter().filter_map(place).collect()
}

/// The shots of a clip, the first with them, each to the next.
fn shots_of(clip: &Clip, fps: Fps, shots: &Shots) -> Vec<Hit> {
    let cuts = shots.within(clip, fps);
    if cuts.is_empty() {
        return Vec::new();
    }
    let from = [clip.start].into_iter().chain(cuts.iter().copied());
    let to = cuts.iter().copied().chain([clip.end()]);
    let each = from.zip(to);
    each.map(|(a, b)| Hit::new(fps.seconds(a), fps.seconds(b) - fps.seconds(a)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::song::{Chord, Kind, Played};
    use crate::timeline::Source;

    const FPS: Fps = Fps::whole(30);

    /// Frames 60 to 150 of a timeline, from second 1 of a song on at this speed.
    fn clip(speed: f64) -> Clip {
        let song = Source::Sound("assets/song.ogg".into());
        let mut clip = Clip::new(ClipId(3), song, 60, 90);
        (clip.from, clip.speed) = (1.0, speed);
        clip
    }

    fn event(at: f64, long: f64) -> (f64, f64, String) {
        (at, long, String::new())
    }

    fn is(hits: &[Hit]) -> Vec<(f64, f64)> {
        let near = |x: f64| (x * 1e3).round() / 1e3;
        let hits = hits.iter();
        hits.map(|hit| (near(hit.at), near(hit.long))).collect()
    }

    #[test]
    fn what_is_found_in_a_file_is_where_the_clip_plays_it() {
        let clicks = [0.5, 1.0, 1.5, 3.9, 4.5].map(|at| event(at, CLICKED));
        let then = is(&placed(&clip(1.0), FPS, &clicks));
        assert_eq!(then, [(2.0, 0.1), (2.5, 0.1), (4.9, 0.1)]);
        let fast = is(&placed(&clip(2.0), FPS, &clicks));
        assert_eq!(fast, [(2.0, 0.1), (2.25, 0.1), (3.45, 0.1), (3.75, 0.1)]);
        // What lasts is cut at the ends of the clip, and runs the other way where that does.
        let held = [event(0.0, 1.5), event(2.0, 1.0), event(3.5, 9.0)];
        let then = is(&placed(&clip(1.0), FPS, &held));
        assert_eq!(then, [(2.0, 0.5), (3.0, 1.0), (4.5, 0.5)]);
        let mut back = clip(-1.0);
        back.from = 4.0;
        let then = is(&placed(&back, FPS, &held));
        assert_eq!(then, [(4.5, 0.5), (3.0, 1.0), (2.0, 0.5)]);
        assert!(placed(&clip(0.0), FPS, &clicks).is_empty());
    }

    #[test]
    fn a_chord_lasts_until_another_is_played() {
        let played = |from, to, root, kind| Played {
            from,
            to,
            chord: Chord { root, kind },
        };
        let mut song = Song::default();
        song.seconds = 8.2;
        let each = (0..=16_u8).map(|i| (f64::from(i) * 0.5, usize::from(i % 4)));
        (song.beats, song.meter) = (each.collect(), 4);
        song.bars = vec![0, 4, 8, 12];
        song.played = vec![
            played(0, 8, 9, Kind::MinorSeventh),
            played(8, 9, 5, Kind::Major),
            played(9, 12, 7, Kind::Sus4),
        ];
        let named = |at, long, name: &str| (at, long, name.to_owned());
        let wants = [
            named(0.0, 4.0, "Am7"),
            named(4.0, 0.5, "F"),
            named(4.5, 1.5, "Gsus4"),
        ];
        assert_eq!(chords(&song), wants);
        assert_eq!(bars(&song).len(), 4);
        assert_eq!(beats(&song).len(), 17);
    }

    #[test]
    fn the_shots_of_a_clip_are_next_to_one_another() {
        let shots = Shots {
            fps: 30.0,
            starts: vec![10, 45, 60],
        };
        let then = is(&shots_of(&clip(1.0), FPS, &shots));
        assert_eq!(then, [(2.0, 0.5), (2.5, 0.5), (3.0, 2.0)]);
        assert!(shots_of(&clip(1.0), FPS, &Shots::default()).is_empty());
    }
}
