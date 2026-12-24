// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pictures of a timeline's clips: what is open, and the frame each is at.
//!
//! **Every clip on screen has a slot of its own**, a port the renderer finds its texture under,
//! and holds it for as long as it plays. A slot holds one decoder, one still, one picture of
//! words or one color. The clips that come next have theirs before they are seen, so a cut finds
//! its first frame decoded and uploaded.
//!
//! **A decoder belongs to a file and not to a clip.** A clip that wants one takes the nearest one
//! open on its file: its own while it plays, the one that was waiting for it at a cut, and the
//! same one across a cut that shows no cut. Two clips of one file on screen at once have two.
//!
//! **A video plays from its conversion** (`video/clip.rs`), the one a Video node makes and plays,
//! so the file is converted once for both. The clips near the playhead are converted first and at
//! once, and the rest of the timeline one file at a time.
//!
//! Nothing here waits. What is not ready is [`State::Coming`], and what a render holds for is
//! [`Pictures::waiting`].

use super::near::{Near, Want};
use super::paint::painted;
use crate::nodes::Frame;
use crate::timeline::paint::Paint;
use crate::timeline::{ClipId, Frames, Knob, RowKind, Source, Timeline};
use crate::video::clip::{Codec, Settings};
use crate::video::lettering::Lettering;
use crate::video::reel::{Film, Openings, Reel};
use crate::video::roll::Roll;
use crate::video::stills::Stills;
use crate::video::text::Words;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The ports a timeline's pictures are published under.
pub const SLOTS: [&str; 32] = [
    "clip0", "clip1", "clip2", "clip3", "clip4", "clip5", "clip6", "clip7", "clip8", "clip9",
    "clip10", "clip11", "clip12", "clip13", "clip14", "clip15", "clip16", "clip17", "clip18",
    "clip19", "clip20", "clip21", "clip22", "clip23", "clip24", "clip25", "clip26", "clip27",
    "clip28", "clip29", "clip30", "clip31",
];

/// The cap on a video's shorter side, as the Video node has it unless it is told another.
const SHORT_SIDE: u32 = 1080;

/// How long a slot no clip wants is kept, for a hand that goes back and forth over a cut.
const IDLE: Duration = Duration::from_secs(1);

/// How many slots that no clip wants are kept, which is the clips of a quick run just passed.
const IDLERS: usize = 4;

/// How many stills are kept once no clip near the playhead wants them.
const STILLS: usize = 4;

/// How long until a still that would not open is tried again.
const AGAIN: Duration = Duration::from_secs(2);

/// How many pictures of words are drawn at once, but for those on the frame.
const DRAWINGS: usize = 3;

/// How many are with those, which wait for none that a hand has passed over.
const AT_ONCE: usize = 6;

/// How many of one clip on the frame are: the one that is under way as its style is dragged, and
/// the one it has come to.
const OF_ONE: usize = 2;

/// The most the drawn words that are not wanted now may take, in bytes.
const WORDS: usize = 128 << 20;

/// The most words drawn for no more than being near may take of that.
const ABOUT: usize = WORDS / 2;

/// Where a clip's picture is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// In this slot.
    In(&'static str),
    /// On its way, in moments.
    Coming,
    /// Nowhere: its file is missing, or is being converted with nothing to show for it yet.
    Nowhere,
}

struct Slot {
    clip: ClipId,
    /// The file it shows, and nothing where it shows words or a color.
    file: Option<String>,
    /// The color it shows, and the frame it was made for.
    paint: Option<(Paint, (u32, u32))>,
    /// Words in the middle of the whole frame, for a patch ([`Lettering::whole`]).
    whole: bool,
    /// The second of the file it was last asked for.
    second: f64,
    reel: Option<Reel>,
    roll: Roll,
    frame: Option<Arc<Frame>>,
    /// How much larger that is drawn than its clip has it at a Scale of 1, a shot's `fine`.
    fine: f32,
    /// The frame is the one its clip wants.
    exact: bool,
    wanted: Instant,
}

/// One picture of words, being drawn.
struct Drawing {
    clip: ClipId,
    words: Lettering,
    /// How much larger it is drawn than its clip has it at a Scale of 1.
    fine: f32,
    on: Words,
    /// Its turn is yet to come: it is for a word that is not lit, or a clip that is only near.
    ahead: bool,
}

/// One picture of words, drawn.
struct Drawn {
    picture: Result<Arc<Frame>, String>,
    /// The tick that last wanted it.
    wanted: u64,
}

impl Drawn {
    fn bytes(&self) -> usize {
        let frame = self.picture.as_ref().ok();
        frame.map_or(0, |f| f.width as usize * f.height as usize * 4)
    }
}

/// A still, or a GIF.
struct Still {
    stills: Stills,
    opened: Instant,
    /// Why it would not open, kept while it is tried again.
    fault: Option<String>,
    /// The tick that last wanted it.
    wanted: u64,
}

/// Where a project's files are.
pub struct Folder<'a> {
    /// `None` for one that is on its way into the project.
    pub resolve: &'a dyn Fn(&str) -> Option<PathBuf>,
    pub cache: &'a Path,
}

/// What is held of `file`, made now where there is nothing yet and it can be.
fn held<T>(
    all: &mut BTreeMap<String, T>,
    file: String,
    make: impl FnOnce(&str) -> Option<T>,
) -> Option<&mut T> {
    Some(match all.entry(file) {
        Entry::Occupied(there) => there.into_mut(),
        Entry::Vacant(empty) => {
            let made = make(empty.key())?;
            empty.insert(made)
        }
    })
}

#[derive(Default)]
pub struct Pictures {
    /// What this machine converts with: the outer `None` until it is known, and the inner one
    /// where it cannot.
    #[allow(clippy::option_option)]
    codec: Option<Option<Codec>>,
    cache: PathBuf,
    films: BTreeMap<String, Film>,
    stills: BTreeMap<String, Still>,
    drawn: HashMap<Lettering, Drawn>,
    drawing: Vec<Drawing>,
    slots: [Option<Slot>; SLOTS.len()],
    openings: Openings,
    /// Counts the ticks.
    tick: u64,
    /// Where each clip that is part of what is drawn now has its picture.
    there: BTreeMap<ClipId, State>,
    /// What a render holds its frame for: a decoder's next frame, and anything longer.
    waiting: bool,
    preparing: bool,
    room: Room,
}

/// Whether every clip on screen has a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
enum Room {
    #[default]
    Enough,
    /// One has none for as long as those of the last frame are drawn from, which is a tick.
    Soon,
    /// More are on screen than there are slots.
    Never,
}

impl Pictures {
    /// Bring everything to what `near` wants. The slots under the ports in `held` are on screen
    /// and stay.
    pub fn follow(
        &mut self,
        timeline: &Timeline,
        near: &Near<'_>,
        folder: &Folder<'_>,
        held: &BTreeSet<&'static str>,
    ) {
        self.tick += 1;
        if self.cache != folder.cache {
            *self = Self {
                codec: self.codec,
                cache: folder.cache.to_path_buf(),
                tick: self.tick,
                ..Self::default()
            };
        }
        self.know(timeline, near, folder);
        self.look_up(near, folder);
        let taken = self.assign(timeline, near, held);
        self.land();
        self.draw(timeline, near);
        for (want, slot) in near.wants().zip(&taken) {
            if let Some(slot) = slot {
                self.fill(*slot, want, timeline);
            }
        }
        self.settle(near, &taken);
        self.tidy(timeline, &taken, held);
    }

    /// Find and convert the videos, those near the playhead first.
    fn know(&mut self, timeline: &Timeline, near: &Near<'_>, folder: &Folder<'_>) {
        let video = |source: &Source| match source {
            Source::Video(file) => Some(file.clone()),
            _ => None,
        };
        let rows = timeline.rows.iter().filter(|r| r.kind == RowKind::Picture);
        let clips = || rows.clone().flat_map(|row| &row.clips);
        let files: BTreeSet<String> = clips().filter_map(|c| video(&c.source)).collect();
        self.films.retain(|file, _| files.contains(file));
        if self.codec.is_none() && !files.is_empty() {
            self.codec = Codec::ready();
        }
        let Some(Some(codec)) = self.codec else {
            return;
        };
        let settings = Settings {
            short_side: SHORT_SIDE,
            codec,
        };
        let find = |file: &str| {
            let path = (folder.resolve)(file)?;
            Some(Film::find(path, folder.cache.to_path_buf(), settings))
        };
        for film in self.films.values_mut() {
            film.poll();
        }
        for want in near.wants() {
            if let Some(film) = video(&want.clip.source)
                .and_then(|file| held(&mut self.films, file, |file| find(file)))
            {
                film.convert();
            }
        }
        // The rest one at a time, so what is being played keeps the decoders and the encoder.
        let busy = |film: &Film| film.is_unknown() || film.converting().is_some();
        if self.films.values().any(busy) {
            return;
        }
        let frame = near.frame;
        let away = |clip: &crate::timeline::Clip| (clip.start - frame).max(frame - clip.end());
        let next = clips()
            .filter_map(|clip| Some((away(clip), video(&clip.source)?)))
            .filter(|(_, file)| self.films.get(file).is_none_or(Film::is_raw))
            .filter(|(_, file)| (folder.resolve)(file).is_some())
            .min_by_key(|(away, _)| *away);
        if let Some(film) = next.and_then(|(_, file)| held(&mut self.films, file, find)) {
            film.convert();
        }
    }

    /// Open the stills that are wanted, and take what has been read.
    fn look_up(&mut self, near: &Near<'_>, folder: &Folder<'_>) {
        for want in near.wants() {
            let Source::Picture(file) = &want.clip.source else {
                continue;
            };
            let Some(path) = (folder.resolve)(file) else {
                continue;
            };
            let open = || Stills::open(path.clone());
            let still = self.stills.entry(file.clone()).or_insert_with(|| Still {
                stills: open(),
                opened: Instant::now(),
                fault: None,
                wanted: 0,
            });
            still.wanted = self.tick;
            still.stills.poll();
            if let Some(e) = still.stills.error() {
                still.fault = Some(e.to_owned());
                if still.opened.elapsed() > AGAIN {
                    (still.stills, still.opened) = (open(), Instant::now());
                }
            } else if !still.stills.decoding() {
                still.fault = None;
            }
        }
    }

    /// Which slot each clip that is wanted has, in the order they are wanted.
    fn assign(
        &mut self,
        timeline: &Timeline,
        near: &Near<'_>,
        held: &BTreeSet<&'static str>,
    ) -> Vec<Option<usize>> {
        self.room = Room::Enough;
        let mut taken: Vec<Option<usize>> = Vec::new();
        for (i, want) in near.wants().enumerate() {
            let file = match &want.clip.source {
                Source::Output(_) => {
                    taken.push(None);
                    continue;
                }
                Source::Text(_) | Source::Color(_) => None,
                source => source.asset().map(str::to_owned),
            };
            let second = want.clip.second_at(want.frame, timeline.fps);
            let free = |i: &usize| !taken.contains(&Some(*i));
            // Words and a color are the clip's own, and a file's decoder is anyone's.
            let whole = file.is_none() && want.through.is_some();
            let color = matches!(want.clip.source, Source::Color(_));
            let own = |slot: &Slot| {
                let same = slot.paint.is_some() == color && slot.whole == whole;
                same && slot.clip == want.clip.id
            };
            let fits = |slot: &Slot| slot.file == file && (file.is_some() || own(slot));
            let there = (0..SLOTS.len()).filter(free).filter_map(|i| {
                let slot = self.slots[i].as_ref().filter(|slot| fits(slot))?;
                Some((slot.clip != want.clip.id, (slot.second - second).abs(), i))
            });
            let there = there.min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            let slot = there.map(|(_, _, i)| i).or_else(|| {
                let now = i < near.now();
                if !now && !self.can_wait(want) {
                    return None;
                }
                let empty = (0..SLOTS.len()).find(|i| self.slots[*i].is_none());
                // Or the one that has gone unwanted the longest.
                let idle = || {
                    (0..SLOTS.len())
                        .filter(free)
                        .filter(|i| !held.contains(SLOTS[*i]))
                        .min_by_key(|i| self.slots[*i].as_ref().map(|s| s.wanted))
                };
                let slot = empty.or_else(idle);
                if now && slot.is_none() {
                    let soon = (0..SLOTS.len()).any(|i| free(&i));
                    let room = if soon { Room::Soon } else { Room::Never };
                    self.room = self.room.max(room);
                }
                let slot = slot?;
                self.slots[slot] = Some(Slot {
                    clip: want.clip.id,
                    file,
                    paint: None,
                    whole,
                    second,
                    reel: None,
                    roll: Roll::default(),
                    frame: None,
                    fine: 1.0,
                    exact: false,
                    wanted: Instant::now(),
                });
                Some(slot)
            });
            if let Some(slot) = slot.and_then(|i| self.slots[i].as_mut()) {
                (slot.clip, slot.second) = (want.clip.id, second);
                slot.wanted = Instant::now();
            }
            taken.push(slot);
        }
        taken
    }

    /// Whether a clip that is not on screen yet has anything to open.
    fn can_wait(&self, want: &Want<'_>) -> bool {
        match &want.clip.source {
            Source::Video(file) => {
                let ready = self.films.get(file).is_some_and(|f| f.ready().is_some());
                // Leaving room for one a hand jumps to.
                ready && self.openings.room(1)
            }
            _ => true,
        }
    }

    /// Bring the picture in `slot` to what `want` wants of it.
    fn fill(&mut self, slot: usize, want: &Want<'_>, timeline: &Timeline) {
        let tick = self.tick;
        let Some(slot) = self.slots[slot].as_mut() else {
            return;
        };
        slot.exact = false;
        match &want.clip.source {
            Source::Video(file) => {
                let Some(film) = self.films.get_mut(file) else {
                    return;
                };
                if let Some(path) = film.ready()
                    && slot.reel.is_none()
                    && self.openings.room(0)
                {
                    let reel = Reel::open(path.to_path_buf(), slot.second, &self.openings);
                    slot.reel = Some(reel);
                }
                if let Some(reel) = &mut slot.reel {
                    reel.show(slot.second);
                    if let Some(why) = reel.failed() {
                        film.lose(&why);
                        slot.reel = None;
                        return;
                    }
                    if reel.lacks().is_some_and(|frame| film.doubt(frame)) {
                        slot.reel = None;
                        return;
                    }
                    slot.exact = !reel.waiting();
                    if slot.exact {
                        film.played();
                    }
                    if let Some(frame) = reel.frame() {
                        slot.frame = Some(Arc::clone(frame));
                    }
                } else if film.preparing() && slot.frame.is_none() {
                    slot.frame = film.poster().cloned();
                }
            }
            Source::Picture(file) => {
                // A hair on, so a frame that begins where one of the timeline's does is on it.
                let second = slot.second + 1e-4;
                if let Some(still) = self.stills.get_mut(file) {
                    let index = still.stills.index_at(second);
                    if let Some(frame) = slot.roll.at(&still.stills, index) {
                        slot.frame = Some(frame);
                        slot.exact = true;
                    } else if let Some(why) = slot.roll.fault() {
                        still.fault = Some(why);
                    }
                }
            }
            Source::Text(_) => match lettering(want, timeline.frame) {
                Some((words, fine)) => {
                    if let Some(drawn) = self.drawn.get_mut(&words) {
                        drawn.wanted = tick;
                        slot.exact = true;
                        slot.frame = drawn.picture.as_ref().ok().cloned();
                        slot.fine = fine;
                    }
                }
                // It says nothing now, whatever it said.
                None => slot.frame = None,
            },
            Source::Color(paint) => {
                let of = (paint.clone(), timeline.frame);
                if slot.paint.as_ref() != Some(&of) {
                    slot.frame = Some(Arc::new(painted(paint, timeline.frame)));
                    slot.paint = Some(of);
                }
                slot.exact = true;
            }
            Source::Output(_) | Source::Sound(_) => {}
        }
    }

    /// Take the words that have been drawn.
    fn land(&mut self) {
        let mut drawing = Vec::new();
        for mut one in std::mem::take(&mut self.drawing) {
            let Some(picture) = one.on.poll() else {
                drawing.push(one);
                continue;
            };
            let Drawing {
                clip,
                words,
                fine,
                ahead,
                ..
            } = one;
            // Shown until the one wanted by now is in, so a style that is dragged is seen to
            // change. A word is not lit before its turn.
            let slots = self.slots.iter_mut().flatten();
            let is_its =
                |s: &&mut Slot| s.clip == clip && s.file.is_none() && s.whole == words.whole;
            for slot in slots.filter(|_| !ahead).filter(is_its) {
                if let Ok(frame) = &picture {
                    (slot.frame, slot.fine) = (Some(Arc::clone(frame)), fine);
                }
            }
            let wanted = self.tick;
            self.drawn.insert(words, Drawn { picture, wanted });
        }
        self.drawing = drawing;
    }

    /// Start on the words wanted now, then on those wanted next: a word that is to be lit, and a
    /// clip that is to come. With nothing else to draw it is those about the playhead, one at a
    /// time, so a hand that goes over captions finds them drawn.
    fn draw(&mut self, timeline: &Timeline, near: &Near<'_>) {
        let words = |want: &Want<'_>, ahead| {
            let words = lettering(want, timeline.frame)?;
            Some((want.clip.id, words, ahead))
        };
        let now = near.showing.iter().chain(&near.beside);
        let now: Vec<_> = now.filter_map(|want| words(want, false)).collect();
        let next = near.next.iter().filter_map(|want| words(want, false));
        let soon = near.showing.iter().flat_map(|want| {
            let lit = lettering(want, timeline.frame);
            [1, 2].into_iter().filter_map(move |more| {
                let (mut words, fine) = lit.clone()?;
                let turn = words.lit.as_mut()?;
                *turn += more;
                (*turn < words.text.split_whitespace().count()).then_some((
                    want.clip.id,
                    (words, fine),
                    true,
                ))
            })
        });
        for one in now {
            let of_it = self.drawing.iter().filter(|d| d.clip == one.0 && !d.ahead);
            let room = self.drawing.len() < AT_ONCE && of_it.count() < OF_ONE;
            self.want_words(one, room);
        }
        for one in soon.chain(next).collect::<Vec<_>>() {
            let room = self.drawing.len() < DRAWINGS;
            self.want_words(one, room);
        }
        let mut held = 0;
        for want in &near.about {
            if held > ABOUT {
                break;
            }
            let room = self.drawing.is_empty();
            held += words(want, true).map_or(0, |one| self.want_words(one, room));
        }
    }

    /// Keep these words, or start drawing them where there is room to. How many bytes they are,
    /// once they are drawn.
    fn want_words(
        &mut self,
        (clip, (words, fine), ahead): (ClipId, (Lettering, f32), bool),
        room: bool,
    ) -> usize {
        if let Some(drawn) = self.drawn.get_mut(&words) {
            drawn.wanted = self.tick;
            return drawn.bytes();
        }
        if room && !self.drawing.iter().any(|d| d.words == words) {
            let on = words.render();
            self.drawing.push(Drawing {
                clip,
                words,
                fine,
                on,
                ahead,
            });
        }
        0
    }

    /// What became of the clips that are part of what is drawn now, and whether anything of
    /// theirs is on its way.
    fn settle(&mut self, near: &Near<'_>, taken: &[Option<usize>]) {
        self.there.clear();
        (self.waiting, self.preparing) = (self.room == Room::Soon, false);
        for (want, slot) in near.wants().zip(taken).take(near.now()) {
            let index = *slot;
            let slot = index.and_then(|i| self.slots[i].as_ref());
            let shown = slot.is_some_and(|s| s.frame.is_some());
            let exact = slot.is_some_and(|s| s.exact);
            // Short waits, and those as long as a file is.
            let (coming, preparing) = match &want.clip.source {
                Source::Video(file) => {
                    let film = self.films.get(file);
                    let long = film.is_some_and(|f| f.preparing() && !f.is_unknown());
                    let failed = matches!(self.codec, Some(None))
                        || film.is_some_and(|f| f.error().is_some());
                    let open = slot.is_some_and(|s| s.reel.as_ref().is_some_and(|r| !r.opening()));
                    (!long && !failed, !failed && !open)
                }
                Source::Picture(file) => {
                    let read = |s: &Still| s.fault.is_none() && s.stills.decoding();
                    let reading = self.stills.get(file).is_some_and(read)
                        || slot.is_some_and(|s| s.roll.waiting());
                    (reading, reading)
                }
                Source::Text(words) => {
                    let blank = words.text.trim().is_empty();
                    (!blank && !exact, false)
                }
                Source::Output(_) | Source::Sound(_) | Source::Color(_) => (false, false),
            };
            // A slot that was never to be had is not waited for.
            if index.is_some() {
                self.waiting |= coming && !exact;
                self.preparing |= preparing;
            }
            let state = match index {
                Some(i) if shown => State::In(SLOTS[i]),
                Some(_) if coming => State::Coming,
                _ => State::Nowhere,
            };
            self.there.insert(want.clip.id, state);
        }
    }

    /// Close what nothing near the playhead wants, and let go of what the timeline no longer has.
    fn tidy(
        &mut self,
        timeline: &Timeline,
        taken: &[Option<usize>],
        held: &BTreeSet<&'static str>,
    ) {
        let mut idle: Vec<(Instant, usize)> = Vec::new();
        for (i, slot) in self.slots.iter().enumerate() {
            if let Some(slot) = slot
                && !taken.contains(&Some(i))
                && !held.contains(SLOTS[i])
            {
                idle.push((slot.wanted, i));
            }
        }
        // The one wanted last first.
        idle.sort_by_key(|(wanted, _)| std::cmp::Reverse(*wanted));
        for (n, (wanted, i)) in idle.into_iter().enumerate() {
            if n >= IDLERS || wanted.elapsed() > IDLE {
                self.slots[i] = None;
            }
        }
        let files = timeline.assets();
        self.stills.retain(|file, _| files.contains(file.as_str()));
        let tick = self.tick;
        let mut unwanted: Vec<_> = (self.stills.iter())
            .filter(|(_, still)| still.wanted < tick)
            .map(|(file, still)| (still.wanted, file.clone()))
            .collect();
        unwanted.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        for (_, file) in unwanted.into_iter().skip(STILLS) {
            self.stills.remove(&file);
        }
        let mut unwanted: Vec<_> = (self.drawn.iter())
            .filter(|(_, drawn)| drawn.wanted < tick)
            .map(|(words, drawn)| (drawn.wanted, drawn.bytes(), words.clone()))
            .collect();
        unwanted.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
        let mut held = 0;
        for (_, size, words) in unwanted {
            held += size;
            if held > WORDS {
                self.drawn.remove(&words);
            }
        }
    }
    /// Where the picture of a clip on the frame is, or of one a patch is made of beside it.
    pub fn of(&self, clip: ClipId) -> State {
        self.there.get(&clip).copied().unwrap_or(State::Nowhere)
    }

    /// How much larger that picture is drawn than the clip has it at a Scale of 1.
    pub fn fine(&self, clip: ClipId) -> f32 {
        let State::In(port) = self.of(clip) else {
            return 1.0;
        };
        let slot = SLOTS.iter().zip(&self.slots).find(|(p, _)| **p == port);
        slot.and_then(|(_, s)| s.as_ref()).map_or(1.0, |s| s.fine)
    }

    /// Every port, and the frame that is under it.
    pub fn frames(&self) -> impl Iterator<Item = (&'static str, Option<&Arc<Frame>>)> {
        let slots = SLOTS.into_iter().zip(&self.slots);
        slots.map(|(port, slot)| (port, slot.as_ref().and_then(|s| s.frame.as_ref())))
    }

    /// Whether a clip on screen is not at the frame it wants.
    pub fn waiting(&self) -> bool {
        self.waiting || self.preparing
    }

    /// Whether that is for longer than a decoder takes to a frame: a file is being looked for,
    /// converted, read or opened.
    pub fn preparing(&self) -> bool {
        self.preparing
    }

    /// The videos being converted: how many, how far they are together, 0 to 1, and how long the
    /// longest has taken.
    pub fn converting(&self) -> Option<(usize, f32, Duration)> {
        let jobs: Vec<_> = self.films.values().filter_map(Film::converting).collect();
        let far: f32 = jobs.iter().map(|(far, _)| far).sum();
        let longest = jobs.iter().map(|(_, took)| *took).max()?;
        Some((jobs.len(), far / jobs.len() as f32, longest))
    }

    /// Every file that will not play and why, and what else is wrong under no name.
    pub fn faults(&self) -> impl Iterator<Item = (&str, String)> {
        let films = self.films.iter();
        let films =
            films.filter_map(|(file, film)| Some((file.as_str(), film.error()?.to_owned())));
        let stills = self.stills.iter();
        let stills = stills.filter_map(|(file, s)| Some((file.as_str(), s.fault.clone()?)));
        let words = self.drawn.values().filter(|d| d.wanted == self.tick);
        let words = words.filter_map(|d| Some(("", d.picture.as_ref().err()?.clone())));
        let codec = matches!(self.codec, Some(None)).then(|| {
            let hint = crate::platform::video::CODEC_HINT;
            let why = format!("no hardware video encoder: {hint} is needed to play a video");
            ("", why)
        });
        let crowded = (self.room == Room::Never).then(|| {
            let most = SLOTS.len();
            (
                "",
                format!("more than {most} pictures at once: the rest are left out"),
            )
        });
        films
            .chain(stills)
            .chain(codec)
            .chain(crowded)
            .chain(words.take(1))
    }

    /// What each slot holds: `clip0 a.mp4 12`, the last the frame of a video it is at. After them
    /// is how many pictures of words there are.
    pub fn open(&self) -> String {
        let slots = SLOTS.iter().zip(&self.slots);
        let open = slots.filter_map(|(port, slot)| {
            let slot = slot.as_ref()?;
            let own = slot.paint.as_ref().map_or("words", |_| "color");
            let what = slot.file.as_deref().unwrap_or(own);
            let at = slot.reel.as_ref().map(|reel| match reel.at() {
                Some(frame) => format!(" {frame}"),
                None => " opening".to_string(),
            });
            Some(format!("{port} {what}{}", at.unwrap_or_default()))
        });
        let words = self.drawn.len();
        let words = (words > 0).then(|| format!("{words} words drawn"));
        open.chain(words).collect::<Vec<_>>().join(", ")
    }
}

/// The words of a text clip as they are on the frame it is wanted for, and how much larger they
/// are drawn than at a Scale of 1. `None` for any other clip, and for one that says nothing.
///
/// They are as large as the clip shows them where it is largest, so words are redrawn when a
/// clip is changed and not while its Scale moves. A patch has them in a picture as large as the
/// frame, and what it makes of that is what is scaled.
fn lettering(want: &Want<'_>, frame: (u32, u32)) -> Option<(Lettering, f32)> {
    let Source::Text(words) = &want.clip.source else {
        return None;
    };
    if words.text.trim().is_empty() {
        return None;
    }
    let style = Timeline::style_of(want.row, words);
    let through = through(want.clip.start, want.clip.length, want.frame);
    let words = Lettering {
        whole: want.through.is_some(),
        lit: style.lit.and_then(|_| words.turn(through)),
        ..Lettering::new(words.text.clone(), style.clone(), frame)
    };
    Some(if words.whole {
        (words, 1.0)
    } else {
        words.larger(want.clip.most(Knob::Scale).into())
    })
}

/// How far through a clip a frame is, 0 to 1.
fn through(start: Frames, length: Frames, frame: Frames) -> f64 {
    (frame - start) as f64 / length.max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::super::near::{Patches, Place};
    use super::*;
    use crate::timeline::edit::Change;
    use crate::timeline::words::Words;
    use crate::timeline::{Clip, Row, RowId};

    /// What is made of `timeline` on `frame`, with the slots on screen until now `held`: those in
    /// use after it.
    fn follow(
        pictures: &mut Pictures,
        timeline: &Timeline,
        frame: Frames,
        held: &BTreeSet<&'static str>,
    ) -> BTreeSet<&'static str> {
        let place = Place {
            frame,
            playing: false,
            backward: false,
            before: None,
        };
        let patches = Patches {
            exists: &|_| false,
            looked_at: &[],
        };
        let near = Near::of(timeline, place, &patches);
        let folder = Folder {
            resolve: &|_| None,
            cache: Path::new("nowhere"),
        };
        pictures.follow(timeline, &near, &folder, held);
        let shown = near.showing.iter().filter_map(|w| {
            let State::In(port) = pictures.of(w.clip.id) else {
                return None;
            };
            Some(port)
        });
        shown.collect()
    }

    /// Where twenty pictures cut to twenty others, those that find no slot free are waited for
    /// and there on the next tick, and nobody is told there are too many.
    #[test]
    fn a_cut_of_everything_at_once_is_waited_for() {
        let mut changes = Vec::new();
        for i in 0..20 {
            let mut row = Row::new(RowId(100 + i), RowKind::Picture);
            for (n, start) in [(0, 0), (1, 30)] {
                let source = Source::Color(Paint::default());
                let clip = Clip::new(ClipId(200 + 2 * i + n), source, start, 30);
                row.clips.push(clip);
            }
            changes.push(Change::AddRow { row, at: 0 });
        }
        let timeline = Timeline::default().apply(&changes).unwrap();
        let mut pictures = Pictures::default();
        let held = follow(&mut pictures, &timeline, 29, &BTreeSet::new());
        assert_eq!(held.len(), 20);
        assert!(!pictures.waiting());
        let held = follow(&mut pictures, &timeline, 30, &held);
        assert_eq!(held.len(), 12, "the rest of the slots were on screen");
        assert!(pictures.waiting());
        assert_eq!(pictures.room, Room::Soon);
        assert_eq!(follow(&mut pictures, &timeline, 30, &held).len(), 20);
        assert!(!pictures.waiting());
    }

    /// A clip whose words are rubbed out shows none, on the tick it says nothing.
    #[test]
    fn no_words_are_no_picture() {
        let says = |text: &str| {
            let timeline = Timeline::default();
            let row = timeline.rows[0].id;
            let clip = Clip::new(ClipId(200), Source::Text(Words::new(text)), 0, 30);
            timeline.apply(&[Change::Put { row, clip }]).unwrap()
        };
        let (said, blank) = (says("Hello"), says(" \n"));
        let mut pictures = Pictures::default();
        let mut held = BTreeSet::new();
        let began = Instant::now();
        while held.is_empty() {
            held = follow(&mut pictures, &said, 5, &held);
            assert!(began.elapsed() < Duration::from_secs(30), "never drawn");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(follow(&mut pictures, &blank, 5, &held).is_empty());
        assert!(!pictures.waiting());
    }
}
