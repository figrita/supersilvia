// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which voice plays which note: [`Voices`], for whatever gives notes to a patch that has a few
//! voices, a keyboard or a row of a timeline.
//!
//! A voice is an item of three lists that go side by side: a pitch, a velocity and a gate, which is a
//! list of events ([`crate::graph::PortType::ListAction`]). **A note has its voice until that is
//! needed again**, so it rings on after it is let go of. The next note takes the voice that was let
//! go of the longest ago. Where every one is held, it takes the one a pedal alone has held the longest,
//! and only then one a finger is on.
//!
//! It is plain bookkeeping: no clock and nothing random, so the same notes always get the same
//! voices.

use super::action::{Edge, Event};
use crate::audio::engine::wave;

/// The most voices there are, which is the most sounds in one cable.
pub const MOST: usize = 16;

/// What a note sounds like, as long as its voice is its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    /// Its number on a keyboard, where 69 is the A at 440 Hz and one more is a semitone.
    pub number: f64,
    /// The same in Hz.
    pub pitch: f64,
    /// 0 to 1.
    pub velocity: f64,
}

impl Note {
    pub fn numbered(number: f64, velocity: f64) -> Self {
        Self {
            number,
            pitch: 440.0 * wave::exp2((number - 69.0) / 12.0),
            velocity,
        }
    }
}

#[derive(Debug, Clone)]
struct Voice<K> {
    note: Note,
    /// What holds it, while something does.
    held: Option<K>,
    /// The finger is off, and a pedal holds it.
    stays: bool,
    /// How many things had happened when it was last taken or let go of. 0 before its first note.
    since: u64,
}

/// The voices of one keyboard or one row. `K` is what tells one held note from another: the key
/// of a keyboard, a note's place in a row.
#[derive(Debug, Clone)]
pub struct Voices<K> {
    voices: Vec<Voice<K>>,
    happened: u64,
}

impl<K: Copy + PartialEq> Voices<K> {
    /// So many voices, from 1 to [`MOST`].
    pub fn new(count: usize) -> Self {
        let mut voices = Self {
            voices: Vec::new(),
            happened: 0,
        };
        voices.resize(count, 0.0, &mut Vec::new());
        voices
    }

    /// How many there are.
    pub fn count(&self) -> usize {
        self.voices.len()
    }

    /// Have so many from now on. The notes of those that go are let go of first.
    pub fn resize(&mut self, count: usize, at: f32, out: &mut Vec<Event>) {
        let count = count.clamp(1, MOST);
        for i in count..self.voices.len() {
            self.free(i, at, out);
        }
        let note = Note::numbered(60.0, 0.0);
        self.voices.resize_with(count, || Voice {
            note,
            held: None,
            stays: false,
            since: 0,
        });
    }

    /// `key` goes down, `at` seconds into the tick. What happens to the voices is put in `out` in
    /// order, and the voice it got is given back.
    ///
    /// A key that is down already is let go of first, so a note that comes twice is heard twice.
    /// So is the note a voice is taken from.
    pub fn press(&mut self, key: K, note: Note, at: f32, out: &mut Vec<Event>) -> usize {
        self.release(key, at, out);
        let oldest = |(_, v): &(usize, &Voice<K>)| (v.held.is_some(), !v.stays, v.since);
        let free = self.voices.iter().enumerate().min_by_key(oldest);
        let i = free.map_or(0, |(i, _)| i);
        self.free(i, at, out);
        self.happened += 1;
        self.voices[i] = Voice {
            note,
            held: Some(key),
            stays: false,
            since: self.happened,
        };
        out.push(Event::at(Edge::Down, at).of(i as u8));
        // A voice that has played nothing waits where the last note is, so one that glides to its
        // first note comes from there.
        for unplayed in self.voices.iter_mut().filter(|v| v.since == 0) {
            unplayed.note = Note {
                velocity: 0.0,
                ..note
            };
        }
        i
    }

    /// `key` comes up. Nothing where its voice was taken from it.
    pub fn release(&mut self, key: K, at: f32, out: &mut Vec<Event>) {
        let held = self.voices.iter().position(|v| v.held == Some(key));
        if let Some(i) = held {
            self.free(i, at, out);
        }
    }

    /// `key` comes up while the pedal is down: its voice is held until the pedal comes up too.
    pub fn stay(&mut self, key: K) {
        if let Some(voice) = self.voices.iter_mut().find(|v| v.held == Some(key)) {
            self.happened += 1;
            (voice.stays, voice.since) = (true, self.happened);
        }
    }

    /// A pedal comes up, and with it every note it alone held of those `which` picks.
    pub fn lift(&mut self, which: impl Fn(K) -> bool, at: f32, out: &mut Vec<Event>) {
        for i in 0..self.voices.len() {
            if self.voices[i].stays && self.voices[i].held.is_some_and(&which) {
                self.free(i, at, out);
            }
        }
    }

    /// Every key that `which` picks comes up.
    pub fn release_where(&mut self, which: impl Fn(K) -> bool, at: f32, out: &mut Vec<Event>) {
        for i in 0..self.voices.len() {
            if self.voices[i].held.is_some_and(&which) {
                self.free(i, at, out);
            }
        }
    }

    fn free(&mut self, i: usize, at: f32, out: &mut Vec<Event>) {
        if self.voices[i].held.take().is_some() {
            self.happened += 1;
            self.voices[i].since = self.happened;
            self.voices[i].stays = false;
            out.push(Event::at(Edge::Up, at).of(i as u8));
        }
    }

    /// The note of each voice, that of one let go of too. One that had none yet is at the pitch of
    /// the last note of any, or middle C, and has no velocity.
    pub fn notes(&self) -> impl Iterator<Item = Note> + '_ {
        self.voices.iter().map(|v| v.note)
    }

    /// Whether each voice is held.
    pub fn down(&self) -> impl Iterator<Item = bool> + '_ {
        self.voices.iter().map(|v| v.held.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(out: &mut Vec<Event>) -> Vec<(Edge, u8)> {
        let out = std::mem::take(out);
        out.iter().map(|e| (e.edge, e.item.unwrap())).collect()
    }

    fn a(number: u8) -> Note {
        Note::numbered(f64::from(number), 1.0)
    }

    /// A chord is a voice a note, and letting go of one is of that one alone, whose pitch stays.
    #[test]
    fn a_note_keeps_its_voice() {
        let (mut voices, mut out) = (Voices::new(4), Vec::new());
        for key in [69, 73, 76] {
            voices.press(key, a(key), 0.0, &mut out);
        }
        assert_eq!(
            said(&mut out),
            [(Edge::Down, 0), (Edge::Down, 1), (Edge::Down, 2)]
        );
        voices.release(73, 0.01, &mut out);
        assert_eq!(out[0].at, 0.01);
        assert_eq!(said(&mut out), [(Edge::Up, 1)]);
        assert!(voices.down().eq([true, false, true, false]));
        let pitches: Vec<f64> = voices.notes().map(|n| n.pitch).collect();
        assert!((pitches[1] - 554.365).abs() < 0.001, "{pitches:?}");
        let last = voices.notes().last().unwrap();
        assert_eq!((pitches[0], last.number, last.velocity), (440.0, 76.0, 0.0));
        voices.release(99, 0.0, &mut out);
        assert!(out.is_empty(), "nobody held it");
    }

    /// First the voices nobody holds, that let go of the longest ago before the others, and then
    /// the one held the longest, whose note is let go of.
    #[test]
    fn the_oldest_goes_first() {
        let (mut voices, mut out) = (Voices::new(3), Vec::new());
        for key in [1, 2, 3] {
            voices.press(key, a(key), 0.0, &mut out);
        }
        voices.release(3, 0.0, &mut out);
        voices.release(1, 0.0, &mut out);
        out.clear();
        assert_eq!(voices.press(4, a(4), 0.0, &mut out), 2);
        assert_eq!(voices.press(5, a(5), 0.0, &mut out), 0);
        assert_eq!(said(&mut out), [(Edge::Down, 2), (Edge::Down, 0)]);
        // All held: 2 is the oldest, then 4.
        assert_eq!(voices.press(6, a(6), 0.0, &mut out), 1);
        assert_eq!(said(&mut out), [(Edge::Up, 1), (Edge::Down, 1)]);
        assert_eq!(voices.press(7, a(7), 0.0, &mut out), 2);
        out.clear();
        voices.release(2, 0.0, &mut out);
        assert!(out.is_empty(), "its voice is another's by now");
    }

    /// A pedal holds a note until it comes up, and a finger's note is taken after every one of those.
    #[test]
    fn a_pedals_notes_go_before_a_fingers() {
        let (mut voices, mut out) = (Voices::new(3), Vec::new());
        for key in [1, 2, 3] {
            voices.press(key, a(key), 0.0, &mut out);
        }
        voices.stay(3);
        voices.stay(2);
        assert!(voices.down().eq([true; 3]));
        out.clear();
        assert_eq!(voices.press(4, a(4), 0.0, &mut out), 2);
        // The same key again begins again, in the voice it had.
        assert_eq!(voices.press(2, a(2), 0.0, &mut out), 1);
        let (up, down) = (Edge::Up, Edge::Down);
        assert_eq!(said(&mut out), [(up, 2), (down, 2), (up, 1), (down, 1)]);
        // A finger is on each by now, so the longest held goes.
        assert_eq!(voices.press(5, a(5), 0.0, &mut out), 0);
        voices.stay(5);
        out.clear();
        voices.lift(|_| true, 0.5, &mut out);
        assert_eq!(out[0].at, 0.5);
        assert_eq!(said(&mut out), [(up, 0)]);
        assert!(voices.down().eq([false, true, true]));
    }

    /// The same key again, let go of or not, is an up and a down.
    #[test]
    fn a_repeat_is_heard() {
        let (mut voices, mut out) = (Voices::new(1), Vec::new());
        voices.press(60, a(60), 0.0, &mut out);
        voices.release(60, 0.0, &mut out);
        voices.press(60, a(60), 0.0, &mut out);
        voices.press(60, a(60), 0.0, &mut out);
        let (up, down) = ((Edge::Up, 0), (Edge::Down, 0));
        assert_eq!(said(&mut out), [down, up, down, up, down]);
    }

    /// Fewer voices let go of those that go, and more begin silent.
    #[test]
    fn there_may_be_more_or_fewer() {
        let (mut voices, mut out) = (Voices::new(100), Vec::new());
        assert_eq!(voices.count(), MOST);
        for key in 0..4 {
            voices.press(key, a(key), 0.0, &mut out);
        }
        out.clear();
        voices.resize(2, 0.0, &mut out);
        assert_eq!(said(&mut out), [(Edge::Up, 2), (Edge::Up, 3)]);
        voices.resize(3, 0.0, &mut out);
        assert!(out.is_empty() && voices.down().eq([true, true, false]));
        voices.release_where(|key| key < 1, 0.0, &mut out);
        assert_eq!(said(&mut out), [(Edge::Up, 0)]);
    }
}
