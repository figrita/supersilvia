// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is known of the files on the timelines that are open: whether each is there and
//! converted, its pictures and its loudness.
//!
//! **Nothing here is read on the frame.** Whether a file is there is asked on a thread every
//! [`SURVEY`]; the pictures and the loudness are made by one worker each, a file at a time and
//! the timeline in front first, and only for a file on a timeline whose tab is open. What they
//! make is in the project's `cache/` ([`strip`], [`loudness`]), so a second look at a file is a
//! read of one image.
//!
//! **A video the pointer rests on in Media is before them all**, since somebody is looking along it
//! ([`crate::ui::skim`]), and the last [`SKIMMED`] of those keep their pictures.

use crate::audio::loudness;
use crate::graph::{Graph, WorkspaceId};
use crate::nodes::Assets as _;
use crate::project::{AssetPaths, Project};
use crate::timeline::Source;
use crate::timeline::wave::Wave;
use crate::ui::timeline::{Film, State};
use crate::video::clip::{self, Codec, SHORT_SIDES, Settings};
use crate::video::look::{Kind, Shapes};
use crate::video::strip::{self, Plan};
use eframe::egui;
use std::collections::{BTreeSet, HashMap};
use std::fs::Metadata;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

/// How often the files on a timeline are looked for.
const SURVEY: Duration = Duration::from_secs(1);

/// How long the pointer is on a file in Media before its pictures are wanted: one on its way across
/// the list asks for none.
const REST: Duration = Duration::from_millis(150);

/// How many of the files looked along in Media keep their pictures, whether or not they are on a
/// timeline: a project of hundreds has no more of them in memory than this.
const SKIMMED: usize = 8;

/// What the disk says of one file.
#[derive(Debug, Clone, Default, PartialEq)]
struct Found {
    /// How large it is and since when, which tells it from another file of its name. `None` where
    /// it is not there.
    file: Option<(u64, Option<SystemTime>)>,
    /// Where its converted copy is, or will be. `None` for what is not converted: anything but
    /// a video, and a video on a machine that converts none.
    copy: Option<PathBuf>,
    converted: bool,
}

/// What is known of the conversion of a file that has no copy yet.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Conversion {
    /// Nobody has asked for it.
    #[default]
    Waiting,
    /// This far through, 0 to 1.
    Running(f32),
    /// It has ended, and the next survey says whether it left a copy.
    Ended,
    /// It left none.
    Failed,
}

/// One file on an open timeline, or looked along in Media.
#[derive(Default)]
struct File {
    /// Whether a row draws its pictures, and whether one draws its loudness.
    seen: bool,
    heard: bool,
    /// `None` until it has been looked for.
    found: Option<Found>,
    conversion: Conversion,
    film: Made<(egui::TextureHandle, Film)>,
    wave: Made<Arc<Wave>>,
}

/// What a worker makes of a file.
#[derive(Default)]
enum Made<T> {
    /// It has not been asked for, or has not come.
    #[default]
    Wanted,
    /// It has none.
    Nothing,
    Here(T),
}

impl<T> Made<T> {
    fn new(made: Option<T>) -> Self {
        made.map_or(Self::Nothing, Self::Here)
    }

    fn is_wanted(&self) -> bool {
        matches!(self, Self::Wanted)
    }

    fn here(&self) -> Option<&T> {
        match self {
            Self::Here(made) => Some(made),
            Self::Wanted | Self::Nothing => None,
        }
    }
}

/// A worker making one thing of one file. Dropped, it is told to stop.
struct Job<T> {
    file: String,
    stop: Arc<AtomicBool>,
    done: Receiver<Option<T>>,
}

impl<T: Send + 'static> Job<T> {
    /// Have `make` do this file on a thread, which it is to leave as soon as what it is handed
    /// says to stop.
    fn start(
        ctx: &egui::Context,
        file: &str,
        make: impl FnOnce(&dyn Fn() -> bool) -> Result<Option<T>, String> + Send + 'static,
    ) -> Self {
        let (tx, done) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, wake) = (Arc::clone(&stop), ctx.clone());
        std::thread::spawn(move || {
            let made = make(&|| stopped.load(Ordering::Relaxed));
            let _ = tx.send(made.unwrap_or_else(|e| {
                log::debug!("{e}");
                None
            }));
            wake.request_repaint();
        });
        Self {
            file: file.to_owned(),
            stop,
            done,
        }
    }

    /// What it made, once it has. A worker that died made nothing.
    fn collect(job: &mut Option<Self>) -> Option<(String, Option<T>)> {
        let made = match job.as_ref()?.done.try_recv() {
            Ok(made) => made,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
        };
        let file = std::mem::take(&mut job.take()?.file);
        Some((file, made))
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The videos the pointer has rested on in Media, by reference.
#[derive(Default)]
struct Skimmed {
    /// The last one first, and no more than [`SKIMMED`].
    files: Vec<String>,
    /// The one the pointer is on, and since when.
    over: Option<(String, Instant)>,
}

impl Skimmed {
    /// Follow the pointer, which is `over` this file at `now`. How long until it has rested there,
    /// where it has yet to.
    fn follow(&mut self, over: Option<&str>, now: Instant) -> Option<Duration> {
        let Some(over) = over.filter(|file| Kind::of(file) == Kind::Clip) else {
            self.over = None;
            return None;
        };
        let since = match &self.over {
            Some((file, since)) if file == over => *since,
            _ => now,
        };
        self.over = Some((over.to_owned(), since));
        let left = REST.saturating_sub(now.saturating_duration_since(since));
        if !left.is_zero() {
            return Some(left);
        }
        self.files.retain(|file| file != over);
        self.files.insert(0, over.to_owned());
        self.files.truncate(SKIMMED);
        None
    }

    /// The one being looked along.
    fn now(&self) -> Option<&String> {
        let (over, _) = self.over.as_ref()?;
        self.files.first().filter(|file| *file == over)
    }

    /// Put these among the files that are `wanted`: the one being looked along first, and the ones
    /// before it last.
    fn join(&self, wanted: &mut Vec<(String, bool, bool)>) {
        let now = self.now();
        for file in &self.files {
            let at = wanted.iter().position(|(name, ..)| name == file);
            let first = Some(file) == now;
            match at {
                Some(at) if first => {
                    let found = wanted.remove(at);
                    wanted.insert(0, (found.0, true, found.2));
                }
                Some(at) => wanted[at].1 = true,
                None if first => wanted.insert(0, (file.clone(), true, false)),
                None => wanted.push((file.clone(), true, false)),
            }
        }
    }
}

/// The files on the timelines that are open and the ones looked along, by reference.
#[derive(Default)]
pub(in crate::app) struct Shelf {
    files: HashMap<String, File>,
    /// The files again, in the order they are wanted.
    order: Vec<String>,
    skimmed: Skimmed,
    survey: Option<Receiver<HashMap<String, Found>>>,
    surveyed: Option<Instant>,
    /// The files that are not the ones they were, for whoever has measured them.
    changed: Vec<String>,
    film: Option<Job<(Plan, egui::ColorImage)>>,
    wave: Option<Job<Wave>>,
}

/// The files on the timelines of these workspaces, the first ones' first, each with whether a
/// row draws its pictures and whether one draws its loudness.
fn wanted(graph: &Graph, open: &[WorkspaceId]) -> Vec<(String, bool, bool)> {
    let mut found: Vec<(String, bool, bool)> = Vec::new();
    let mut place: HashMap<&str, usize> = HashMap::new();
    let timelines = open.iter().filter_map(|id| graph.timeline_on(*id));
    for clip in timelines.flat_map(|(_, timeline)| timeline.clips()) {
        let (file, seen, heard) = match &clip.source {
            Source::Video(file) => (file, true, true),
            Source::Picture(file) => (file, true, false),
            Source::Sound(file) => (file, false, true),
            Source::Output(_) | Source::Text(_) | Source::Color(_) => continue,
        };
        let at = *place.entry(file.as_str()).or_insert_with(|| {
            found.push((file.clone(), false, false));
            found.len() - 1
        });
        found[at].1 |= seen;
        found[at].2 |= heard;
    }
    found
}

impl Shelf {
    /// The files to measure before any other: the ones that are there.
    pub(super) fn present(&self) -> impl Iterator<Item = &String> {
        let there = |f: &&String| {
            let file = self.files.get(*f).and_then(|f| f.found.as_ref());
            file.is_some_and(|f| f.file.is_some())
        };
        self.order.iter().filter(there)
    }

    /// The files that have been found to be others than they were, since it was last asked.
    pub(super) fn changed(&mut self) -> Vec<String> {
        std::mem::take(&mut self.changed)
    }

    /// Keep up with the timelines on the workspaces that are `open`, the one in front first:
    /// collect what has been made, look for the files, and start what is wanted next, unless
    /// the machine is `busy`. `over` is the file the pointer is on in Media. Never waits.
    pub(super) fn keep(
        &mut self,
        ctx: &egui::Context,
        (graph, open): (&Graph, &[WorkspaceId]),
        (project, shapes): (&Project, &Shapes),
        over: Option<&str>,
        busy: bool,
    ) {
        if let Some(left) = self.skimmed.follow(over, Instant::now()) {
            ctx.request_repaint_after(left);
        }
        let mut wanted = wanted(graph, open);
        self.skimmed.join(&mut wanted);
        if wanted.is_empty() {
            let skimmed = std::mem::take(&mut self.skimmed);
            *self = Self {
                skimmed,
                ..Self::default()
            };
            return;
        }
        let names: BTreeSet<&String> = wanted.iter().map(|(file, ..)| file).collect();
        self.files.retain(|file, _| names.contains(file));
        for (name, seen, heard) in &wanted {
            let file = self.files.entry(name.clone()).or_default();
            (file.seen, file.heard) = (*seen, *heard);
            // Another file of that name: what was made is of the last one.
            if !shapes.contains_key(name) {
                (file.film, file.wave) = (Made::Wanted, Made::Wanted);
            }
        }
        self.film.take_if(|job| !names.contains(&job.file));
        self.wave.take_if(|job| !names.contains(&job.file));
        self.order = wanted.into_iter().map(|(file, ..)| file).collect();

        self.look_for(ctx, project);
        self.collect(ctx, shapes);
        if !busy {
            self.start(ctx, &project.asset_paths(), shapes);
        }
    }

    /// Take a finished survey, follow the conversions, and look again when it is time.
    fn look_for(&mut self, ctx: &egui::Context, project: &Project) {
        let mut due = self.surveyed.is_none_or(|at| at.elapsed() >= SURVEY);
        if let Some(rx) = &self.survey {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.follow();
                    return;
                }
                Err(TryRecvError::Disconnected) => {}
                Ok(found) => {
                    for (name, found) in found {
                        if let Some(file) = self.files.get_mut(&name)
                            && file.take(found)
                        {
                            self.changed.push(name);
                        }
                    }
                }
            }
            self.survey = None;
            self.surveyed = Some(Instant::now());
            due = false;
        }
        // A conversion that has just ended may have left a copy, and a file that has just come
        // has not been looked for.
        due |= self.follow();
        due |= self.files.values().any(|f| f.found.is_none());
        if !due {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.survey = Some(rx);
        let (paths, files) = (project.asset_paths(), self.order.clone());
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(survey(&paths, files));
            wake.request_repaint();
        });
    }

    /// Read how far each conversion has got. Whether one ended.
    fn follow(&mut self) -> bool {
        let mut ended = false;
        for file in self.files.values_mut() {
            let found = file.found.as_ref().filter(|f| !f.converted);
            let running = found.and_then(|f| clip::progress_of(f.copy.as_ref()?));
            match (running, file.conversion) {
                (Some(far), _) => {
                    file.conversion = Conversion::Running(far);
                }
                (None, Conversion::Running(_)) => {
                    (file.conversion, ended) = (Conversion::Ended, true);
                }
                _ => {}
            }
        }
        ended
    }

    /// Take what the workers have made.
    fn collect(&mut self, ctx: &egui::Context, shapes: &Shapes) {
        if let Some((name, made)) = Job::collect(&mut self.film)
            && let Some(file) = self.files.get_mut(&name)
        {
            let shape = shapes.get(&name).and_then(|s| s.as_ref().ok());
            let size = shape.and_then(|s| s.size);
            file.film = Made::new(made.zip(size).map(|((plan, image), (width, height))| {
                let options = egui::TextureOptions::LINEAR;
                let texture = ctx.load_texture(format!("film {name}"), image, options);
                let film = Film {
                    texture: texture.id(),
                    grid: plan.grid,
                    count: plan.count,
                    every: plan.every,
                    aspect: width as f32 / height as f32,
                };
                (texture, film)
            }));
        }
        if let Some((name, made)) = Job::collect(&mut self.wave)
            && let Some(file) = self.files.get_mut(&name)
        {
            file.wave = Made::new(made.map(Arc::new));
        }
    }

    /// Start on the next file with no pictures yet, and on the next that has not been listened
    /// to, where nobody is at one already.
    fn start(&mut self, ctx: &egui::Context, paths: &AssetPaths, shapes: &Shapes) {
        // A file that is there, and has been measured.
        let ready = |name: &String| {
            let file = &self.files[name];
            let found = file.found.as_ref().filter(|f| f.file.is_some())?;
            let shape = shapes.get(name)?.as_ref().ok()?;
            Some((name.clone(), file, found, *shape))
        };
        let (mut film, mut wave) = (None, None);
        // Somebody waits for the one being looked along, and nobody for another, which is begun
        // again after it.
        let now = self.skimmed.now().filter(|now| {
            let kept = self.files.get(*now);
            kept.is_some_and(|file| file.film.is_wanted()) && ready(now).is_some()
        });
        let other = |job: &Job<_>| now.is_some_and(|now| job.file != *now);
        if self.film.as_ref().is_none_or(other) {
            film = self.order.iter().filter_map(ready).find_map(|it| {
                let (name, file, found, shape) = it;
                let kind = Kind::of(&name);
                let wanted = file.seen && file.film.is_wanted();
                (wanted && Plan::of(kind, &shape).is_some()).then(|| {
                    let copy = found.copy.clone().filter(|_| found.converted);
                    (name, kind, shape, copy)
                })
            });
        }
        if self.wave.is_none() {
            wave = (self.order.iter().filter_map(ready))
                .find(|(_, file, _, shape)| file.heard && file.wave.is_wanted() && shape.sound)
                .map(|(name, ..)| name);
        }
        if let Some((name, kind, shape, copy)) = film {
            let (path, cache) = (paths.resolve(&name), paths.cache_dir());
            self.film = Some(Job::start(ctx, &name, move |stopped| {
                let of = (kind, &shape);
                let (plan, image) = strip::at(&cache, &path, of, copy.as_deref(), stopped)?;
                Ok(Some((plan, crate::app::media::colors(&image))))
            }));
        }
        if let Some(name) = wave {
            let (path, cache) = (paths.resolve(&name), paths.cache_dir());
            self.wave = Some(Job::start(ctx, &name, move |stopped| {
                loudness::at(&cache, &path, stopped)
            }));
        }
    }

    /// Whether a file can be shown. One that has not been looked for yet is taken to be there.
    pub(super) fn state(&self, name: &str) -> State {
        let Some(file) = self.files.get(name) else {
            return State::Ready;
        };
        let Some(found) = &file.found else {
            return State::Ready;
        };
        if found.file.is_none() {
            return State::Missing;
        }
        if found.converted || found.copy.is_none() {
            return State::Ready;
        }
        match file.conversion {
            Conversion::Waiting => State::Preparing(None),
            Conversion::Running(far) => State::Preparing(Some(far)),
            Conversion::Ended => State::Preparing(Some(1.0)),
            Conversion::Failed => State::Unreadable,
        }
    }

    pub(super) fn film(&self, name: &str) -> Option<Film> {
        let (_, film) = self.files.get(name)?.film.here()?;
        Some(*film)
    }

    pub(super) fn wave(&self, name: &str) -> Option<Arc<Wave>> {
        self.files.get(name)?.wave.here().cloned()
    }

    /// A file has come into the project, so what was seen of its place before says nothing.
    pub(in crate::app) fn landed(&mut self, name: &str) {
        self.survey = None;
        if let Some(file) = self.files.get_mut(name) {
            file.found = None;
        }
    }

    /// A file has another name, and keeps what was made of it.
    pub(in crate::app) fn rename(&mut self, from: &str, to: &str) {
        for file in self.skimmed.files.iter_mut().filter(|file| *file == from) {
            to.clone_into(file);
        }
        if let Some(file) = self.files.remove(from) {
            self.files.insert(
                to.to_owned(),
                File {
                    found: None,
                    ..file
                },
            );
        }
    }
}

impl File {
    /// Take what a survey says of it. Whether it is another file than the last time.
    fn take(&mut self, found: Found) -> bool {
        if self.conversion == Conversion::Ended && !found.converted {
            self.conversion = Conversion::Failed;
        }
        let file = found.file;
        let was = self.found.replace(found);
        file.is_some() && was.is_some_and(|was| was.file != file)
    }
}

/// Look for `files`, and for the converted copy of each that is a video.
fn survey(paths: &AssetPaths, files: Vec<String>) -> HashMap<String, Found> {
    let cache = paths.cache_dir();
    let codec = Codec::ready().flatten();
    let one = |name: String| {
        let path = paths.resolve(&name);
        let file = path.metadata().ok().filter(Metadata::is_file);
        let file = file.map(|file| (file.len(), file.modified().ok()));
        let settings = codec.filter(|_| file.is_some() && Kind::of(&name) == Kind::Clip);
        let copy = settings.and_then(|codec| {
            let short_side = SHORT_SIDES[1];
            clip::cache_path(&cache, &path, Settings { short_side, codec })
        });
        let converted = copy.as_ref().is_some_and(|copy| copy.is_file());
        let found = Found {
            file,
            copy,
            converted,
        };
        (name, found)
    };
    files.into_iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A hundred files looked along keep the pictures of the last few**, and one the pointer only
    /// crosses is none of them.
    #[test]
    fn a_file_is_looked_along_once_the_pointer_rests() {
        let (mut skimmed, start) = (Skimmed::default(), Instant::now());
        let at = |ms: u64| start + Duration::from_millis(ms);
        let left = skimmed.follow(Some("assets/a.mp4"), at(0));
        assert_eq!(left, Some(REST));
        let left = skimmed.follow(Some("assets/a.mp4"), at(100));
        assert_eq!(left, Some(Duration::from_millis(50)));
        // It went on to another, which has the whole wait before it.
        assert_eq!(skimmed.follow(Some("assets/b.mp4"), at(160)), Some(REST));
        assert!(skimmed.files.is_empty() && skimmed.now().is_none());
        assert_eq!(skimmed.follow(Some("assets/b.mp4"), at(310)), None);
        assert_eq!(skimmed.now().unwrap(), "assets/b.mp4");
        // A sound has no pictures.
        assert_eq!(skimmed.follow(Some("assets/a.wav"), at(320)), None);
        assert_eq!(skimmed.follow(Some("assets/a.wav"), at(900)), None);
        assert!(skimmed.now().is_none());

        for n in 0..100 {
            let file = format!("assets/{n}.mp4");
            skimmed.follow(Some(&file), at(1000 + n * 1000));
            skimmed.follow(Some(&file), at(1500 + n * 1000));
        }
        let kept: Vec<_> = (92..100).rev().map(|n| format!("assets/{n}.mp4")).collect();
        assert_eq!(skimmed.files, kept);
    }

    /// The one being looked along is before the timelines' own, and the ones before it are after
    /// them.
    #[test]
    fn the_one_under_the_pointer_is_first() {
        let start = Instant::now();
        let mut skimmed = Skimmed::default();
        for (n, file) in (0..).zip(["assets/b.mp4", "assets/c.mp4", "assets/a.mp4"]) {
            for ms in [0, 200] {
                skimmed.follow(Some(file), start + Duration::from_millis(n * 1000 + ms));
            }
        }
        let of = |file: &str, seen, heard| (file.to_owned(), seen, heard);
        // Of `a` the rows only draw what is heard.
        let rows = || {
            vec![
                of("assets/song.wav", false, true),
                of("assets/a.mp4", false, true),
            ]
        };
        let mut wanted = rows();
        skimmed.join(&mut wanted);
        let song = of("assets/song.wav", false, true);
        let after = [
            of("assets/c.mp4", true, false),
            of("assets/b.mp4", true, false),
        ];
        let looked = [of("assets/a.mp4", true, true), song.clone()];
        assert_eq!(wanted, [&looked[..], &after[..]].concat());

        // The pointer has left, and what was made is kept.
        skimmed.follow(None, start + Duration::from_secs(9));
        let mut wanted = rows();
        skimmed.join(&mut wanted);
        let looked = [song, of("assets/a.mp4", true, true)];
        assert_eq!(wanted, [&looked[..], &after[..]].concat());
    }
}
