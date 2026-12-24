// SPDX-License-Identifier: AGPL-3.0-or-later

//! A clip's number moving: keys, and how it goes from each to the next.
//!
//! **A key is counted from the clip's first frame**, so a clip that is moved takes its curve with
//! it. One trimmed at its start keeps every key where it was on the timeline, which puts the ones
//! before the new start below zero: out of sight, and still what the number comes from. Drawing
//! the start out again brings them back.

use super::{FURTHEST, Frames};
use serde::{Deserialize, Serialize};

/// How a number leaves a key on its way to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ease {
    /// Slow away and slow to arrive.
    #[default]
    Smooth,
    /// As fast all the way.
    Straight,
    /// Slow away.
    In,
    /// Slow to arrive.
    Out,
    /// Where it is until the next.
    Hold,
}

impl Ease {
    pub const ALL: [Self; 5] = [
        Self::Smooth,
        Self::Straight,
        Self::In,
        Self::Out,
        Self::Hold,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Smooth => "Smooth",
            Self::Straight => "Straight",
            Self::In => "Ease in",
            Self::Out => "Ease out",
            Self::Hold => "Hold",
        }
    }

    /// How much of the way it has gone with this much of the time gone, both 0 to 1.
    pub fn gone(self, time: f64) -> f64 {
        let left = 1.0 - time;
        match self {
            Self::Smooth => time * time * (3.0 - 2.0 * time),
            Self::Straight => time,
            Self::In => time * time * time,
            Self::Out => 1.0 - left * left * left,
            Self::Hold => 0.0,
        }
    }
}

/// Where a number is on one frame, and how it leaves it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Frames after the clip's first.
    pub at: Frames,
    pub value: f32,
    #[serde(default, skip_serializing_if = "super::is_default")]
    pub ease: Ease,
}

/// Keys in order, no two on one frame, and at least one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Key>", into = "Vec<Key>")]
pub struct Curve(Vec<Key>);

impl From<Curve> for Vec<Key> {
    fn from(curve: Curve) -> Self {
        curve.0
    }
}

impl TryFrom<Vec<Key>> for Curve {
    type Error = &'static str;

    fn try_from(mut keys: Vec<Key>) -> Result<Self, Self::Error> {
        let near = -FURTHEST..=FURTHEST;
        keys.retain(|key| key.value.is_finite() && near.contains(&key.at));
        keys.sort_by_key(|key| key.at);
        keys.dedup_by_key(|key| key.at);
        if keys.is_empty() {
            return Err("a curve with no keys");
        }
        Ok(Self(keys))
    }
}

impl Curve {
    pub fn new(key: Key) -> Self {
        Self(vec![key])
    }

    pub fn keys(&self) -> &[Key] {
        &self.0
    }

    /// The number `into` frames after the clip's first, between two keys or level with the first
    /// or the last.
    pub fn at(&self, into: f64) -> f32 {
        self.by(into, |from, to, gone| (to - from).mul_add(gone, from))
    }

    /// The same, where `way` says what is between two values with this much of the way from the
    /// one to the other gone.
    pub fn by(&self, into: f64, way: impl Fn(f64, f64, f64) -> f64) -> f32 {
        let next = self.0.partition_point(|key| key.at as f64 <= into);
        let Some(before) = next.checked_sub(1).map(|i| self.0[i]) else {
            return self.0[0].value;
        };
        let Some(after) = self.0.get(next) else {
            return before.value;
        };
        let time = (into - before.at as f64) / (after.at - before.at) as f64;
        let (from, to) = (f64::from(before.value), f64::from(after.value));
        way(from, to, before.ease.gone(time)) as f32
    }

    /// The key on this frame.
    pub fn key(&self, at: Frames) -> Option<&Key> {
        let i = self.0.binary_search_by_key(&at, |key| key.at).ok()?;
        self.0.get(i)
    }

    /// The nearest key before this frame, and the nearest after it.
    pub fn beside(&self, at: Frames) -> (Option<Frames>, Option<Frames>) {
        let before = self.0.iter().rev().find(|key| key.at < at);
        let after = self.0.iter().find(|key| key.at > at);
        (before.map(|k| k.at), after.map(|k| k.at))
    }

    /// Put the number at `value` on this frame, leaving as the key there did, or as the one
    /// before it does.
    pub fn put(&mut self, at: Frames, value: f32) {
        match self.0.binary_search_by_key(&at, |key| key.at) {
            Ok(i) => self.0[i].value = value,
            Err(i) => {
                let beside = i.saturating_sub(1);
                let ease = self.0.get(beside).map_or(Ease::default(), |key| key.ease);
                self.0.insert(i, Key { at, value, ease });
            }
        }
    }

    /// Take the key on this frame away. False where it is the only one, or none is there.
    pub fn take(&mut self, at: Frames) -> bool {
        if self.0.len() < 2 || self.key(at).is_none() {
            return false;
        }
        self.0.retain(|key| key.at != at);
        true
    }

    /// Move the key on `from` to `to`, over any key that is there.
    pub fn shift_key(&mut self, from: Frames, to: Frames) {
        if let Some(key) = self.key(from).copied()
            && from != to
        {
            self.0.retain(|k| k.at != from && k.at != to);
            let i = self.0.partition_point(|k| k.at < to);
            self.0.insert(i, Key { at: to, ..key });
        }
    }

    /// How the number leaves the key on this frame.
    pub fn ease(&mut self, at: Frames, ease: Ease) {
        if let Ok(i) = self.0.binary_search_by_key(&at, |key| key.at) {
            self.0[i].ease = ease;
        }
    }

    /// Take every key from `from` up to `to` away. The last of them all stays where none would be
    /// left, so the number is what it came to.
    pub(super) fn cut(&mut self, (from, to): (Frames, Frames)) {
        let last = self.0.last().copied();
        self.0.retain(|key| !(from..to).contains(&key.at));
        if self.0.is_empty() {
            self.0.extend(last);
        }
    }

    /// Every key at another frame, in the order they were. Two that come to one frame are the
    /// later of them.
    pub(super) fn retime(&mut self, to: impl Fn(Frames) -> Frames) {
        for key in &mut self.0 {
            key.at = to(key.at);
        }
        self.0.reverse();
        self.0.dedup_by_key(|key| key.at);
        self.0.reverse();
    }

    /// Every value inside a range.
    pub(super) fn fit(&mut self, fitted: impl Fn(f32) -> f32) {
        for key in &mut self.0 {
            key.value = fitted(key.value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(at: Frames, value: f32, ease: Ease) -> Key {
        Key { at, value, ease }
    }

    fn curve(keys: &[Key]) -> Curve {
        Curve::try_from(keys.to_vec()).unwrap()
    }

    #[test]
    fn it_is_level_outside_its_keys_and_goes_between_them() {
        let c = curve(&[key(10, 1.0, Ease::Straight), key(20, 3.0, Ease::Hold)]);
        assert_eq!(c.at(-5.0), 1.0);
        assert_eq!(c.at(10.0), 1.0);
        assert_eq!(c.at(15.0), 2.0);
        assert_eq!(c.at(17.5), 2.5);
        assert_eq!(c.at(20.0), 3.0);
        assert_eq!(c.at(99.0), 3.0);
    }

    #[test]
    fn each_ease_leaves_as_it_says() {
        let half = |ease| curve(&[key(0, 0.0, ease), key(8, 8.0, Ease::Hold)]).at(4.0);
        assert_eq!(half(Ease::Straight), 4.0);
        assert_eq!(half(Ease::Smooth), 4.0);
        assert_eq!(half(Ease::In), 1.0);
        assert_eq!(half(Ease::Out), 7.0);
        assert_eq!(half(Ease::Hold), 0.0);
        // A quarter of the way in time: 3/16 - 2/64 = 5/32 of the way.
        let c = curve(&[key(0, 0.0, Ease::Smooth), key(4, 32.0, Ease::Hold)]);
        assert_eq!(c.at(1.0), 5.0);
        for ease in Ease::ALL.into_iter().filter(|e| *e != Ease::Hold) {
            assert_eq!((ease.gone(0.0), ease.gone(1.0)), (0.0, 1.0), "{ease:?}");
        }
    }

    #[test]
    fn a_key_is_put_moved_and_taken() {
        let mut c = Curve::new(key(5, 1.0, Ease::In));
        c.put(9, 2.0);
        assert_eq!(c.key(9), Some(&key(9, 2.0, Ease::In)), "as the one before");
        c.put(5, 4.0);
        assert_eq!(c.keys().len(), 2, "one to a frame");
        assert_eq!(c.beside(7), (Some(5), Some(9)));
        assert_eq!(c.beside(5), (None, Some(9)));
        c.shift_key(5, 12);
        assert_eq!(c.keys().iter().map(|k| k.at).collect::<Vec<_>>(), [9, 12]);
        c.shift_key(9, 12);
        assert_eq!(c.keys(), [key(12, 2.0, Ease::In)], "over the one there");
        assert!(!c.take(12), "the last stays");
        c.put(1, 0.0);
        assert!(!c.take(2));
        assert!(c.take(12));
    }

    #[test]
    fn a_file_with_no_order_or_no_keys_is_put_right_or_refused() {
        let text = r#"[{"at":9,"value":2.0,"ease":"hold"},{"at":3,"value":1.0}]"#;
        let c: Curve = serde_json::from_str(text).unwrap();
        assert_eq!(
            c.keys(),
            [key(3, 1.0, Ease::Smooth), key(9, 2.0, Ease::Hold)]
        );
        assert!(serde_json::from_str::<Curve>("[]").is_err());
        let again = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Curve>(&again).unwrap(), c);
    }
}
