// SPDX-License-Identifier: AGPL-3.0-or-later

//! A row of a timeline that holds notes: what a note row's node holds, and what of it sounds as the
//! playhead goes by.
//!
//! **A note is in seconds from the timeline's start**, as a [hit](super::hits) is, and on a key of
//! the piano. Notes of one key are never over one another, and those of different keys as they like:
//! that is a chord.
//!
//! **A note begins by being played over, or by the playhead being put into the middle of it**, since
//! what a hand hears from there is the music from there. A hit is not struck late, and a note is
//! held.

use super::FURTHEST;
use super::hits::{NEAR, Span};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The shortest a note is held, in seconds, and how long one is that a click made with no grid.
pub const LEAST: f64 = 0.01;
pub const CLICKED: f64 = 0.25;

/// The highest key there is. The lowest is 0, and 69 is the A of 440 Hz.
pub const TOP: u8 = 127;
pub const OCTAVE: i32 = 12;

/// How hard a note is played until a hand says otherwise.
pub const VELOCITY: f32 = 0.8;

/// How many notes of a row sound at once: to begin with, and at the most.
pub const VOICES: u8 = 8;
pub const MOST_VOICES: u8 = 16;

/// Which note it is while its row is held in memory: a hand chooses by it. No file has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct NoteId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// [`NoteId::default`] on one that is not on a row yet.
    #[serde(skip)]
    pub id: NoteId,
    /// The second of the timeline it begins on.
    pub at: f64,
    /// How many it is held for.
    pub long: f64,
    /// The key it is on, as MIDI counts them.
    pub key: u8,
    /// How hard it is played, 0 to 1.
    pub velocity: f32,
}

impl Note {
    /// The second it ends on.
    pub fn end(&self) -> f64 {
        self.at + self.long
    }

    /// Whether it is held at this second.
    pub fn holds(&self, at: f64) -> bool {
        (self.at..self.end()).contains(&at)
    }
}

/// What a key is called: `C4` is the middle one, 60.
pub fn called(key: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
    ];
    format!(
        "{}{}",
        NAMES[usize::from(key % 12)],
        i32::from(key / 12) - 1
    )
}

/// Whether a key is one of the black ones.
pub fn is_black(key: u8) -> bool {
    matches!(key % 12, 1 | 3 | 6 | 8 | 10)
}

/// Notes in order, and what they are called.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Saved")]
pub struct Notes {
    pub name: String,
    /// How many of them sound at once.
    voices: u8,
    #[serde(rename = "notes")]
    held: Vec<Note>,
}

/// A row as a file says it is.
#[derive(Deserialize)]
struct Saved {
    name: String,
    #[serde(default)]
    voices: Option<u8>,
    #[serde(default)]
    notes: Vec<Note>,
}

impl From<Saved> for Notes {
    fn from(saved: Saved) -> Self {
        let mut row = Self::new(saved.name);
        row.set_voices(saved.voices.unwrap_or(VOICES));
        row.put(saved.notes);
        row
    }
}

/// A note that sounds, from one tick to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sounding {
    pub id: NoteId,
    pub key: u8,
}

/// What a row says as it is played.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Said {
    On { id: NoteId, key: u8, velocity: f32 },
    Off(Sounding),
}

impl Notes {
    pub fn new(name: String) -> Self {
        Self {
            name,
            voices: VOICES,
            held: Vec::new(),
        }
    }

    /// By when they begin, and those of one moment from the lowest up.
    pub fn notes(&self) -> &[Note] {
        &self.held
    }

    pub fn voices(&self) -> u8 {
        self.voices
    }

    pub fn set_voices(&mut self, voices: u8) {
        self.voices = voices.clamp(1, MOST_VOICES);
    }

    pub fn get(&self, id: NoteId) -> Option<&Note> {
        self.held.iter().find(|note| note.id == id)
    }

    /// Those of them that are on the row.
    pub fn chosen<'a>(&'a self, ids: &'a BTreeSet<NoteId>) -> impl Iterator<Item = &'a Note> {
        self.held.iter().filter(|note| ids.contains(&note.id))
    }

    pub fn all(&self) -> BTreeSet<NoteId> {
        self.held.iter().map(|note| note.id).collect()
    }

    /// Put these down, each in the place of the one it is where the row has that, and say which they
    /// are. Another note of the same key that is held where one of these begins is let go there, and
    /// one that begins where one of these does is gone.
    pub fn put(&mut self, notes: Vec<Note>) -> BTreeSet<NoteId> {
        let is = 0.0..=FURTHEST as f64;
        let mut notes = notes;
        notes.retain(|note| is.contains(&note.at) && note.long.is_finite());
        for note in &mut notes {
            note.key = note.key.min(TOP);
            note.long = note.long.clamp(LEAST, FURTHEST as f64);
            note.velocity = if note.velocity.is_finite() {
                note.velocity.clamp(0.0, 1.0)
            } else {
                VELOCITY
            };
        }
        let new: BTreeSet<NoteId> = notes.iter().map(|note| note.id).collect();
        self.held.retain(|was| !new.contains(&was.id));
        let there = self.held.iter().chain(&notes);
        let mut last = there.map(|note| note.id.0).max().unwrap_or(0);
        for note in notes.iter_mut().filter(|n| n.id == NoteId::default()) {
            last += 1;
            note.id = NoteId(last);
        }
        let mut keys: Vec<Vec<Note>> = vec![Vec::new(); usize::from(TOP) + 1];
        for note in self.held.drain(..) {
            keys[usize::from(note.key)].push(note);
        }
        let ids = notes.iter().map(|note| note.id).collect();
        for note in notes {
            let same = &mut keys[usize::from(note.key)];
            let from = same.partition_point(|other| other.at - note.at <= -LEAST);
            let to = same.partition_point(|other| other.at - note.at < LEAST);
            same.splice(from..to, [note]);
        }
        for mut same in keys {
            for i in 1..same.len() {
                let room = same[i].at - same[i - 1].at;
                same[i - 1].long = same[i - 1].long.min(room);
            }
            self.held.append(&mut same);
        }
        let order = |a: &Note, b: &Note| a.at.total_cmp(&b.at).then(a.key.cmp(&b.key));
        self.held.sort_by(order);
        ids
    }

    pub fn take(&mut self, ids: &BTreeSet<NoteId>) {
        self.held.retain(|note| !ids.contains(&note.id));
    }

    /// The row with `change` made to each of these.
    #[must_use]
    pub fn changed(&self, ids: &BTreeSet<NoteId>, change: impl Fn(&mut Note)) -> Self {
        let mut row = self.clone();
        let mut notes: Vec<Note> = self.chosen(ids).copied().collect();
        notes.iter_mut().for_each(change);
        row.put(notes);
        row
    }

    /// How far these can go together of `seconds` along and `keys` up: not before the start, nor past
    /// either end of the keys.
    fn room(&self, ids: &BTreeSet<NoteId>, seconds: f64, keys: i32) -> (f64, i32) {
        let first = self.chosen(ids).map(|n| n.at).fold(f64::INFINITY, f64::min);
        let of = || self.chosen(ids).map(|n| i32::from(n.key));
        let (Some(lowest), Some(highest)) = (of().min(), of().max()) else {
            return (0.0, 0);
        };
        let keys = keys.clamp(-lowest, i32::from(TOP) - highest);
        (seconds.max(-first), keys)
    }

    /// The row with these `seconds` along and `keys` up, or with copies of them there, and which
    /// those are.
    pub fn moved(
        &self,
        ids: &BTreeSet<NoteId>,
        (seconds, keys): (f64, i32),
        copy: bool,
    ) -> (Self, BTreeSet<NoteId>) {
        let (seconds, keys) = self.room(ids, seconds, keys);
        let there = self.chosen(ids).map(|note| Note {
            id: if copy { NoteId::default() } else { note.id },
            at: (note.at + seconds).max(0.0),
            key: (i32::from(note.key) + keys) as u8,
            ..*note
        });
        let there = there.collect();
        let mut row = self.clone();
        let ids = row.put(there);
        (row, ids)
    }

    /// Say what begins and ends over `span`, and how far into the tick, in seconds, in the order it
    /// does: what ends at a moment before what begins there. `sounding` is what does, from one tick to
    /// the next, and holds no key twice.
    pub fn play(&self, span: &Span, sounding: &mut Vec<Sounding>, mut say: impl FnMut(Said, f64)) {
        let into = |at: f64| (span.at - (span.to - at)).max(0.0);
        // A jump lets go of all there is, and an edit of a note that is no longer there.
        sounding.retain(|on| {
            let is = self.get(on.id).is_some_and(|note| note.key == on.key);
            let stays = is && !span.lands;
            if !stays {
                say(Said::Off(*on), into(span.from));
            }
            stays
        });
        let sign = |yes| if yes { -NEAR } else { NEAR };
        let from = span.from + sign(span.lands);
        let to = span.to + sign(span.leaves);
        let first = self.held.partition_point(|note| note.at <= from);
        let (before, after) = self.held.split_at(first);
        // What the playhead was put into the middle of.
        let middle = before.iter();
        let middle = middle.filter(|note| span.lands && note.end() > span.from + NEAR);
        let after = after.iter().take_while(|note| note.at <= to);
        for note in middle.chain(after) {
            // One put back where it has been over is not begun a second time.
            if sounding.iter().any(|on| on.id == note.id) {
                continue;
            }
            let at = note.at.max(span.from);
            self.let_go(sounding, at, span, &mut say);
            let (key, velocity) = (note.key, note.velocity);
            sounding.push(Sounding { id: note.id, key });
            let id = note.id;
            say(Said::On { id, key, velocity }, into(at));
        }
        self.let_go(sounding, span.to, span, &mut say);
    }

    /// Say the end of what ends by `at`, the first to end first.
    fn let_go(
        &self,
        sounding: &mut Vec<Sounding>,
        at: f64,
        span: &Span,
        say: &mut impl FnMut(Said, f64),
    ) {
        let into = |at: f64| (span.at - (span.to - at)).max(0.0);
        loop {
            let ends = sounding.iter().enumerate();
            let ends = ends.filter_map(|(i, on)| Some((i, self.get(on.id)?.end())));
            let first = ends.min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((i, end)) = first.filter(|(_, end)| *end <= at + NEAR) else {
                return;
            };
            let on = sounding.remove(i);
            say(Said::Off(on), into(end.max(span.from).min(at)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(at: f64, long: f64, key: u8) -> Note {
        Note {
            id: NoteId::default(),
            at,
            long,
            key,
            velocity: 0.5,
        }
    }

    fn row(notes: &[(f64, f64, u8)]) -> Notes {
        let mut row = Notes::new("Notes 1".to_owned());
        row.put(notes.iter().map(|n| note(n.0, n.1, n.2)).collect());
        row
    }

    fn near(x: f64) -> f64 {
        (x * 1e6).round() / 1e6
    }

    fn is(row: &Notes) -> Vec<(f64, f64, u8)> {
        let notes = row.notes().iter();
        notes.map(|n| (near(n.at), near(n.long), n.key)).collect()
    }

    /// Ticks of `tick` seconds that play from `from` to `to`.
    fn played(from: f64, to: f64, tick: f64) -> Vec<Span> {
        let count = ((to - from) / tick).round() as usize;
        let spans = (0..count).map(|i| Span {
            from: from + i as f64 * tick,
            to: from + (i + 1) as f64 * tick,
            at: tick,
            lands: i == 0,
            leaves: false,
        });
        spans.collect()
    }

    /// What it says over spans a tick long, by the second it says it: a key that begins, and one that
    /// ends as its negative.
    fn said(row: &Notes, spans: &[Span], tick: f64) -> Vec<(i32, f64)> {
        let (mut on, mut out) = (Vec::new(), Vec::new());
        for (i, span) in spans.iter().enumerate() {
            row.play(span, &mut on, |said, at| {
                let key = match said {
                    Said::On { key, .. } => i32::from(key),
                    Said::Off(on) => -i32::from(on.key),
                };
                out.push((key, near(i as f64 * tick + at)));
            });
        }
        out
    }

    #[test]
    fn a_note_begins_and_ends_on_its_own_moment_however_long_a_tick_is() {
        let row = row(&[
            (0.0, 0.5, 60),
            (0.0, 0.25, 64),
            (0.5, 0.123, 60),
            (0.7001, 0.02, 67),
        ]);
        for tick in [1.0 / 144.0, 1.0 / 60.0, 1.0 / 30.0, 0.05, 1.0] {
            let told = [
                (60, 0.0),
                (64, 0.0),
                (-64, 0.25),
                (-60, 0.5),
                (60, 0.5),
                (-60, 0.623),
                (67, 0.7001),
                (-67, 0.7201),
            ];
            assert_eq!(said(&row, &played(0.0, 1.0, tick), tick), told, "{tick}");
        }
    }

    /// A jump lets go of what it leaves and begins what it lands in, though not what ends just there.
    #[test]
    fn a_jump_cuts_a_note_and_begins_the_one_it_lands_in() {
        let row = row(&[
            (0.0, 1.0, 60),
            (2.0, 1.0, 64),
            (1.5, 1.0, 67),
            (2.5, 1.0, 69),
        ]);
        let mut spans = played(0.0, 0.5, 0.1);
        spans.extend(played(2.5, 2.7, 0.1));
        let told = [(60, 0.0), (-60, 0.5), (64, 0.5), (69, 0.5)];
        assert_eq!(said(&row, &spans, 0.1), told);
    }

    /// Round a loop: what is held over its end is let go there, and what is on its start begins.
    #[test]
    fn a_loop_lets_go_at_its_end_and_begins_again() {
        let row = row(&[(0.0, 0.5, 60), (0.9, 0.5, 64), (1.0, 0.5, 67)]);
        let round = [
            Span {
                from: 0.98,
                to: 1.0,
                at: 0.02,
                lands: false,
                leaves: true,
            },
            Span {
                from: 0.0,
                to: 0.03,
                at: 0.05,
                lands: true,
                leaves: false,
            },
        ];
        let id = row.notes().iter().find(|n| n.key == 64).unwrap().id;
        let (mut on, mut out) = (vec![Sounding { id, key: 64 }], Vec::new());
        for span in &round {
            row.play(span, &mut on, |said, at| out.push((said, near(at))));
        }
        let (off, velocity) = (Sounding { id, key: 64 }, 0.5);
        let (id, key) = (on[0].id, 60);
        let told = [
            (Said::Off(off), 0.02),
            (Said::On { id, key, velocity }, 0.02),
        ];
        assert_eq!(out, told);
        assert_eq!(on.len(), 1);
    }

    /// A note that is taken away or moved to another key as it sounds is let go.
    #[test]
    fn an_edit_lets_go_of_what_it_takes_away() {
        let was = row(&[(0.0, 2.0, 60), (0.0, 2.0, 64)]);
        let ticks = played(0.0, 0.3, 0.1);
        let (mut on, mut out) = (Vec::new(), Vec::new());
        was.play(&ticks[0], &mut on, |_, _| {});
        let mut now = was.clone();
        now.take(&BTreeSet::from([was.notes()[0].id]));
        let ids = BTreeSet::from([was.notes()[1].id]);
        let now = now.moved(&ids, (0.0, 1), false).0;
        now.play(&ticks[1], &mut on, |said, at| out.push((said, near(at))));
        let off = was.notes().iter().map(|n| Sounding {
            id: n.id,
            key: n.key,
        });
        let off: Vec<_> = off.map(|on| (Said::Off(on), 0.0)).collect();
        assert_eq!(out, off);
        assert!(on.is_empty());
    }

    #[test]
    fn no_note_is_over_another_of_its_key() {
        let mut row = row(&[(1.0, 0.5, 60), (0.0, 2.0, 60), (0.0, 2.0, 64)]);
        let told = [(0.0, 1.0, 60), (0.0, 2.0, 64), (1.0, 0.5, 60)];
        assert_eq!(is(&row), told);
        // One where another begins is there in its place.
        let ids = row.put(vec![note(1.001, 0.2, 60)]);
        assert_eq!(is(&row)[2], (1.001, 0.2, 60));
        assert_eq!(row.notes()[2].id, *ids.first().unwrap());
        assert_eq!(row.all().len(), 3, "each its own");
        assert!(!row.all().contains(&NoteId::default()));
    }

    #[test]
    fn notes_go_together_and_no_further_than_there_is() {
        let row = row(&[(0.5, 0.5, 60), (1.0, 0.5, 120)]);
        let all = row.all();
        let (there, ids) = row.moved(&all, (-9.0, 12), false);
        assert_eq!(is(&there), [(0.0, 0.5, 67), (0.5, 0.5, 127)]);
        assert_eq!(ids, all);
        let (there, ids) = row.moved(&all, (2.0, 0), true);
        assert_eq!(there.notes().len(), 4);
        assert!(ids.is_disjoint(&all));
        assert_eq!(row.moved(&BTreeSet::new(), (1.0, 1), false).0, row);
    }

    #[test]
    fn a_file_says_only_what_a_row_can_have() {
        let says = r#"{"name": "Bass", "voices": 90, "notes": [
            {"at": 2.0, "long": 9.0, "key": 40, "velocity": 7.0},
            {"at": -1.0, "long": 1.0, "key": 40, "velocity": 0.5},
            {"at": 1.0, "long": -3.0, "key": 250, "velocity": 0.5},
            {"at": 1e99, "long": 1.0, "key": 40, "velocity": 0.5},
            {"at": 2.5, "long": 0.5, "key": 40, "velocity": 0.25}]}"#;
        let row: Notes = serde_json::from_str(says).unwrap();
        let told = [(1.0, LEAST, TOP), (2.0, 0.5, 40), (2.5, 0.5, 40)];
        assert_eq!(is(&row), told);
        assert_eq!((row.voices(), row.notes()[1].velocity), (MOST_VOICES, 1.0));
        let text = serde_json::to_string(&row).unwrap();
        let back: Notes = serde_json::from_str(&text).unwrap();
        assert_eq!(is(&back), is(&row));
        let none: Notes = serde_json::from_str(r#"{"name": ""}"#).unwrap();
        assert_eq!(none.voices(), VOICES);
    }

    #[test]
    fn a_key_has_its_name() {
        let names = [0, 60, 61, 69, 127].map(called);
        assert_eq!(names, ["C-1", "C4", "C♯4", "A4", "G9"]);
        assert_eq!((0..12).filter(|key| is_black(*key)).count(), 5);
    }
}
