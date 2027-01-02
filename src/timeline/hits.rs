// SPDX-License-Identifier: AGPL-3.0-or-later

//! Events along a timeline: what an event row's node holds, and what of it is pressed as the playhead
//! goes by. A drum's hits, the beats of a song, where a film cuts, the chords under it and the places that are
//! jumped to are all this.
//!
//! **Each has a number that it keeps**, whatever others come and go: a Timeline node goes to it by that.
//! It is the lowest that was free when it was put down, and one found in a file is in order from 1.
//!
//! **A hit is in seconds from the timeline's start, not in frames**, since a beat is seldom on one.
//! So another rate moves none.
//!
//! **A hit is pressed by playing over where it begins**, and let go where it ends. One the playhead
//! was put past is not, and one it is put in the middle of is not either: what was not played was not
//! struck.

use super::FURTHEST;
use crate::nodes::Edge;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Two moments nearer than this are one, which is far over what adding up a show's ticks comes to.
pub const NEAR: f64 = 1e-6;

/// The shortest one is held, in seconds, and how long one is that a click made.
pub const LEAST: f64 = 0.01;
pub const CLICKED: f64 = 0.1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    /// The second of the timeline it is pressed on.
    pub at: f64,
    /// How many it is held for.
    pub long: f64,
    /// 0 in a new one, for the row to give it one.
    #[serde(default)]
    pub number: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

impl Hit {
    /// One with no name, and no number yet.
    pub fn new(at: f64, long: f64) -> Self {
        Self {
            at,
            long,
            number: 0,
            name: String::new(),
        }
    }

    #[must_use]
    pub fn named(self, name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..self
        }
    }

    /// Whether it is held for longer than a click holds one, so that where it ends is a place as well.
    pub fn is_held(&self) -> bool {
        self.long > CLICKED + NEAR
    }

    /// The second it is let go on.
    pub fn end(&self) -> f64 {
        self.at + self.long
    }
}

/// Hits in order, none over another, and what they are called.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Saved")]
pub struct Hits {
    pub name: String,
    #[expect(clippy::struct_field_names, reason = "what a file calls them")]
    hits: Vec<Hit>,
    /// The edges of clips pass these by.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub passed: bool,
}

/// A row as a file says it is.
#[derive(Deserialize)]
struct Saved {
    name: String,
    #[serde(default)]
    hits: Vec<Hit>,
    #[serde(default)]
    passed: bool,
}

impl From<Saved> for Hits {
    fn from(saved: Saved) -> Self {
        let passed = saved.passed;
        Self {
            passed,
            ..Self::of(saved.name, saved.hits)
        }
    }
}

/// What a playhead went over on one tick, in seconds of its timeline: from after `from` to `to`.
///
/// So a hit on a frame is pressed on the tick that shows the frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Span {
    pub from: f64,
    pub to: f64,
    /// How far into the tick it came to `to`, in seconds.
    pub at: f64,
    /// It was put at `from` rather than having played there, so what is there is still to come.
    pub lands: bool,
    /// It goes on somewhere else than `to`, or not at all: what is there is not played.
    pub leaves: bool,
}

impl Hits {
    pub fn new(name: String) -> Self {
        Self {
            name,
            ..Self::default()
        }
    }

    /// All of these at once.
    pub fn of(name: String, hits: Vec<Hit>) -> Self {
        let mut row = Self {
            hits,
            ..Self::new(name)
        };
        row.settle();
        row
    }

    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// Put this one down. One that is held there is let go as it begins, one at its own moment is
    /// it from now on, and it is held no longer than to the next.
    pub fn put(&mut self, hit: Hit) {
        self.hits.retain(|other| (other.at - hit.at).abs() >= LEAST);
        self.hits.push(hit);
        self.settle();
    }

    /// Take out the one that is pressed at this second.
    pub fn take(&mut self, at: f64) {
        self.hits.retain(|hit| (hit.at - at).abs() >= NEAR);
    }

    /// The one with this number.
    pub fn numbered(&self, number: u32) -> Option<&Hit> {
        self.hits.iter().find(|hit| hit.number == number)
    }

    /// Another name for the one with this number.
    pub fn rename(&mut self, number: u32, name: &str) {
        for hit in self.hits.iter_mut().filter(|hit| hit.number == number) {
            name.trim().clone_into(&mut hit.name);
        }
    }

    /// The last one that began by this second.
    pub fn last(&self, at: f64) -> Option<&Hit> {
        let after = self.hits.partition_point(|hit| hit.at <= at + NEAR);
        self.hits.get(after.checked_sub(1)?)
    }

    /// The moment the last one before `at` is pressed.
    pub fn before(&self, at: f64) -> Option<f64> {
        let first = self.hits.partition_point(|hit| hit.at < at - NEAR);
        Some(self.hits.get(first.checked_sub(1)?)?.at)
    }

    /// How many have gone by since the first, and how much of the way it is to the next: what a gear's
    /// Cycles are, with a turn from each to the next. Past the last it goes on as fast as it came there, and
    /// it stands at 0 up to the first.
    pub fn cycles(&self, at: f64) -> f64 {
        let after = self.hits.partition_point(|hit| hit.at <= at + NEAR);
        let Some(from) = after.checked_sub(1) else {
            return 0.0;
        };
        // The gap it is in, or the last there is.
        let gap = from.min(self.hits.len().saturating_sub(2));
        let Some([a, b]) = self.hits.get(gap..gap + 2) else {
            return 0.0;
        };
        let past = (at - self.hits[from].at).max(0.0) / (b.at - a.at);
        from as f64 + if from == gap { past.min(1.0) } else { past }
    }

    /// The one held at this second, by its place.
    pub fn on(&self, at: f64) -> Option<usize> {
        let before = self
            .hits
            .partition_point(|hit| hit.at <= at)
            .checked_sub(1)?;
        (at < self.hits[before].end()).then_some(before)
    }

    /// The moment the next one after `at` is pressed.
    pub fn after(&self, at: f64) -> Option<f64> {
        let next = self.hits.partition_point(|hit| hit.at <= at + NEAR);
        self.hits.get(next).map(|hit| hit.at)
    }

    /// Every number in it one a row can have, in order, and none over another.
    fn settle(&mut self) {
        let is = 0.0..=FURTHEST as f64;
        self.hits
            .retain(|hit| is.contains(&hit.at) && hit.long.is_finite());
        self.hits.sort_by(|a, b| a.at.total_cmp(&b.at));
        self.hits.dedup_by(|b, a| b.at - a.at < LEAST);
        let next: Vec<f64> = self.hits.iter().skip(1).map(|hit| hit.at).collect();
        let next = next.into_iter().map(Some).chain([None]);
        for (hit, next) in self.hits.iter_mut().zip(next) {
            let room = next.map_or(FURTHEST as f64, |next| next - hit.at);
            hit.long = hit.long.max(LEAST).min(room);
        }
        self.number();
    }

    /// A number of its own for each that has none, or one that is taken.
    fn number(&mut self) {
        let mut taken = BTreeSet::new();
        let bare: Vec<usize> = (self.hits.iter().enumerate())
            .filter(|(_, hit)| hit.number == 0 || !taken.insert(hit.number))
            .map(|(i, _)| i)
            .collect();
        let mut free = 1;
        for i in bare {
            while !taken.insert(free) {
                free += 1;
            }
            self.hits[i].number = free;
        }
    }

    /// Say what is pressed and let go over `span`, and how far into the tick, in seconds. `held` is
    /// where the one held down ends, from one tick to the next.
    pub fn play(&self, span: &Span, held: &mut Option<f64>, mut say: impl FnMut(Edge, f64)) {
        let into = |at: f64| (span.at - (span.to - at)).max(0.0);
        if span.lands && held.take().is_some() {
            say(Edge::Up, into(span.from));
        }
        let sign = |yes| if yes { -NEAR } else { NEAR };
        let from = span.from + sign(span.lands);
        let to = span.to + sign(span.leaves);
        let first = self.hits.partition_point(|hit| hit.at <= from);
        for hit in self.hits[first..].iter().take_while(|hit| hit.at <= to) {
            if let Some(end) = held.replace(hit.end()) {
                say(Edge::Up, into(end.min(hit.at)));
            }
            say(Edge::Down, into(hit.at));
        }
        if let Some(end) = held.take_if(|end| *end <= span.to + NEAR) {
            say(Edge::Up, into(end));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(hits: &[(f64, f64)]) -> Hits {
        let mut row = Hits::new("Kick".to_owned());
        for (at, long) in hits {
            row.put(Hit::new(*at, *long));
        }
        row
    }

    fn is(row: &Hits) -> Vec<(f64, f64)> {
        let hits = row.hits().iter();
        let near = |x: f64| (x * 1e6).round() / 1e6;
        hits.map(|hit| (near(hit.at), near(hit.long))).collect()
    }

    /// What it says over spans that are each a tick long, by the second it says it.
    fn said(row: &Hits, spans: &[Span], tick: f64) -> Vec<(char, f64)> {
        let (mut held, mut out) = (None, Vec::new());
        for (i, span) in spans.iter().enumerate() {
            row.play(span, &mut held, |edge, at| {
                let when = i as f64 * tick + at;
                let edge = if edge == Edge::Down { 'd' } else { 'u' };
                out.push((edge, (when * 1e6).round() / 1e6));
            });
        }
        out
    }

    /// Ticks of `tick` seconds that play from `from` to `to`.
    fn played(from: f64, to: f64, tick: f64) -> Vec<Span> {
        let count = ((to - from) / tick).round() as usize;
        let mut at = from;
        let spans = (0..count).map(|i| {
            let from = at;
            at += tick;
            Span {
                from,
                to: at,
                at: tick,
                lands: i == 0,
                leaves: false,
            }
        });
        spans.collect()
    }

    #[test]
    fn a_hit_is_pressed_once_where_it_is_and_held_for_as_long() {
        let row = row(&[(0.0, 0.1), (0.5, 0.25), (1.013, 0.01)]);
        for tick in [1.0 / 30.0, 1.0 / 60.0, 1.0 / 144.0, 0.0173, 0.4] {
            let said = said(&row, &played(0.0, 2.0, tick), tick);
            let told = [
                ('d', 0.0),
                ('u', 0.1),
                ('d', 0.5),
                ('u', 0.75),
                ('d', 1.013),
                ('u', 1.023),
            ];
            assert_eq!(said, told, "a tick of {tick}");
        }
    }

    /// One on the frame a film shows is on that frame, not the one after it.
    #[test]
    fn a_hit_on_a_frame_is_on_the_tick_that_shows_it() {
        let row = row(&[(1.0, 0.1)]);
        let tick = 1.0 / 30.0;
        for (frame, span) in played(0.0, 2.0, tick).iter().enumerate() {
            let mut downs = 0;
            row.play(span, &mut None, |edge, _| {
                downs += usize::from(edge == Edge::Down);
            });
            assert_eq!(downs, usize::from(frame + 1 == 30), "frame {}", frame + 1);
        }
    }

    #[test]
    fn what_a_playhead_was_put_past_is_not_pressed() {
        let row = row(&[(0.5, 0.1), (1.0, 0.5), (2.0, 0.1)]);
        // From the start, put into the middle of the second as the first is held.
        let mut spans = played(0.0, 0.55, 0.05);
        spans.extend(played(1.2, 2.2, 0.05));
        let told = [('d', 0.5), ('u', 0.55), ('d', 1.35), ('u', 1.45)];
        assert_eq!(said(&row, &spans, 0.05), told);
    }

    /// Round from one second to nothing: what is on the first is pressed each time, and what is on
    /// the last never.
    #[test]
    fn a_loop_has_its_start_and_not_its_end() {
        let row = row(&[(0.0, 0.2), (0.9, 0.5), (1.0, 0.1)]);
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
        let (mut held, mut out) = (Some(1.0), Vec::new());
        for span in &round {
            row.play(span, &mut held, |edge, at| out.push((edge, at)));
        }
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(
            matches!(out[..], [(Edge::Up, a), (Edge::Down, b)] if near(a, 0.02) && near(b, 0.02))
        );
        assert_eq!(held, Some(0.2));
    }

    #[test]
    fn no_hit_is_over_another() {
        let mut row = row(&[(1.0, 0.5), (0.0, 0.25), (1.2, 0.5)]);
        assert_eq!(is(&row), [(0.0, 0.25), (1.0, 0.2), (1.2, 0.5)]);
        // One where another begins is that one from now on.
        row.put(Hit::new(1.0, 0.05));
        assert_eq!(is(&row), [(0.0, 0.25), (1.0, 0.05), (1.2, 0.5)]);
        assert_eq!(
            [0.1, 0.25, 1.21].map(|at| row.on(at)),
            [Some(0), None, Some(2)]
        );
        assert_eq!(
            [0.0, 1.1, 1.2].map(|at| row.after(at)),
            [Some(1.0), Some(1.2), None]
        );
        row.take(1.0);
        assert_eq!(is(&row), [(0.0, 0.25), (1.2, 0.5)]);
    }

    #[test]
    fn a_file_says_only_what_a_row_can_have() {
        let says = r#"{"name": "Snare", "hits": [{"at": 2.0, "long": 9.0}, {"at": -1.0, "long": 1.0},
            {"at": 1.0, "long": -3.0}, {"at": 1e99, "long": 1.0}, {"at": 2.5, "long": 0.5}]}"#;
        let row: Hits = serde_json::from_str(says).unwrap();
        assert_eq!(is(&row), [(1.0, LEAST), (2.0, 0.5), (2.5, 0.5)]);
        let back: Hits = serde_json::from_str(&serde_json::to_string(&row).unwrap()).unwrap();
        assert_eq!(back, row);
    }

    /// The number a button goes by stays with its event, whatever comes before it, and a new one has the
    /// lowest that is free.
    #[test]
    fn an_event_keeps_its_number() {
        let mut row = row(&[(1.0, 0.1), (2.0, 0.1), (3.0, 0.1)]);
        let numbers = |row: &Hits| row.hits().iter().map(|hit| hit.number).collect::<Vec<_>>();
        assert_eq!(numbers(&row), [1, 2, 3]);
        row.put(Hit::new(0.5, 0.1).named("Intro"));
        assert_eq!(numbers(&row), [4, 1, 2, 3]);
        row.take(1.0);
        row.put(Hit::new(9.0, 0.1));
        assert_eq!(numbers(&row), [4, 2, 3, 1]);
        assert_eq!(row.numbered(4).unwrap().name, "Intro");
        row.rename(2, " Drop ");
        assert_eq!(row.numbered(2).unwrap().name, "Drop");
        // Two that say the same number: the later one gets another.
        let hits = vec![
            Hit {
                number: 5,
                ..Hit::new(0.0, 0.1)
            },
            Hit {
                number: 5,
                ..Hit::new(1.0, 0.1)
            },
        ];
        assert_eq!(numbers(&Hits::of(String::new(), hits)), [5, 1]);
    }

    #[test]
    fn its_cycles_are_a_turn_from_each_to_the_next() {
        let row = row(&[(1.0, 0.1), (2.0, 0.1), (4.0, 0.1)]);
        let near = |at: f64, is: f64| assert!((row.cycles(at) - is).abs() < 1e-9, "{at}");
        for (at, is) in [
            (0.0, 0.0),
            (1.0, 0.0),
            (1.5, 0.5),
            (2.0, 1.0),
            (3.0, 1.5),
            (4.0, 2.0),
            (5.0, 2.5),
        ] {
            near(at, is);
        }
        assert_eq!(Hits::new(String::new()).cycles(3.0), 0.0);
        assert_eq!(
            [0.0, 1.0, 1.1, 9.0].map(|at| row.before(at)),
            [None, None, Some(1.0), Some(4.0)]
        );
        assert_eq!(row.last(3.9).map(|hit| hit.at), Some(2.0));
    }
}
