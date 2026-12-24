// SPDX-License-Identifier: AGPL-3.0-or-later

//! A clip's number moving: keys, and how it goes from each to the next.
//!
//! **A key is counted from the clip's first frame**, so a clip that is moved takes its curve with
//! it. One trimmed at its start keeps every key where it was on the timeline, which puts the ones
//! before the new start below zero: out of sight, and still what the number comes from. Drawing
//! the start out again brings them back.
//!
//! **What a number has come to since the first frame is exact** ([`Curve::sum`]), between two keys
//! as at them, and so is how long it takes to come to anything ([`Curve::when`]). A clip whose
//! speed has keys is where it is in its source by these, so it is the same however it is come to.

use super::{FURTHEST, Frames};
use serde::{Deserialize, Serialize};

/// How a number leaves a key on its way to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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

    /// How much [`Self::gone`] has come to by this much of the time: the area under it.
    pub fn sum(self, time: f64) -> f64 {
        let left = 1.0 - time;
        match self {
            Self::Smooth => time * time * time * (1.0 - time * 0.5),
            Self::Straight => time * time * 0.5,
            Self::In => time.powi(4) * 0.25,
            Self::Out => time - (1.0 - left.powi(4)) * 0.25,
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

impl Key {
    /// What the number comes to from this key to `next`.
    fn area(&self, next: &Self) -> f64 {
        self.area_in(next, 1.0)
    }

    /// What it comes to over the first `time` of the way there, 0 to 1.
    fn area_in(&self, next: &Self, time: f64) -> f64 {
        let (from, to) = (f64::from(self.value), f64::from(next.value));
        (next.at - self.at) as f64 * ((to - from) * self.ease.sum(time) + from * time)
    }

    /// How much of the way to `next` it has gone when it has come to `area`: by Newton's steps,
    /// and by halves where one would leave what is known to hold it.
    fn time_of(&self, next: &Self, area: f64) -> f64 {
        let (from, to) = (f64::from(self.value), f64::from(next.value));
        let long = (next.at - self.at) as f64;
        let (mut low, mut high) = (0.0, 1.0);
        let mut time = area / self.area(next);
        for _ in 0..64 {
            let over = self.area_in(next, time) - area;
            if over > 0.0 {
                high = time;
            } else {
                low = time;
            }
            let step = over / (long * ((to - from) * self.ease.gone(time) + from));
            let nearer = time - step;
            let nearer = if nearer >= low && nearer <= high {
                nearer
            } else {
                f64::midpoint(low, high)
            };
            if (nearer - time).abs() < 1e-15 {
                break;
            }
            time = nearer;
        }
        time
    }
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

    /// What the number comes to over the first `into` frames of the clip, and below zero before
    /// them: a frame at 1 is 1.
    pub fn sum(&self, into: f64) -> f64 {
        self.until(into) - self.until(0.0)
    }

    /// The same from the first key.
    fn until(&self, into: f64) -> f64 {
        let first = self.0[0];
        let after = into - first.at as f64;
        if after <= 0.0 {
            return after * f64::from(first.value);
        }
        let next = self.0.partition_point(|key| key.at as f64 <= into);
        let whole = self.0[..next].windows(2).map(|pair| pair[0].area(&pair[1]));
        let last = self.0[next - 1];
        let into = into - last.at as f64;
        let part = match self.0.get(next) {
            Some(key) => last.area_in(key, into / (key.at - last.at) as f64),
            None => f64::from(last.value) * into,
        };
        whole.sum::<f64>() + part
    }

    /// How many frames into the clip the number has come to `sum`: [`Self::sum`] the other way
    /// about. For a number that is above zero all the way.
    pub fn when(&self, sum: f64) -> f64 {
        let mut left = sum + self.until(0.0);
        let first = self.0[0];
        if left <= 0.0 {
            return first.at as f64 + left / f64::from(first.value);
        }
        for pair in self.0.windows(2) {
            let area = pair[0].area(&pair[1]);
            if left < area {
                let long = (pair[1].at - pair[0].at) as f64;
                return pair[0].at as f64 + long * pair[0].time_of(&pair[1], left);
            }
            left -= area;
        }
        let last = self.0[self.0.len() - 1];
        last.at as f64 + left / f64::from(last.value)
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

    /// The same curve on a clip that begins `by` frames earlier.
    #[must_use]
    pub fn later(&self, by: Frames) -> Self {
        let keys = self.0.iter();
        let keys = keys.map(|key| Key {
            at: key.at + by,
            ..*key
        });
        Self(keys.collect())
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

    /// Every key where the number has come to what it had there as `was`, to the nearest frame,
    /// so it is on what a clip played there however the way to it has changed. The one on
    /// `stays` is where it is.
    pub(super) fn follow(&mut self, was: &Self, stays: Option<Frames>) {
        for i in 0..self.0.len() {
            let key = self.0[i];
            if key.at <= 0 {
                continue;
            }
            let least = i.checked_sub(1).map_or(0, |i| self.0[i].at + 1).max(0);
            if stays == Some(key.at) {
                self.0[i].at = key.at.max(least);
                continue;
            }
            // What it comes to by there, which is more the later that is.
            let come = |at: Frames| {
                let before = self.0[..i].iter().copied();
                let keys = before.chain([Key { at, ..key }]);
                Self(keys.collect()).sum(at as f64)
            };
            let sum = was.sum(key.at as f64);
            let mut long = 1;
            while come(least + long) < sum {
                long *= 2;
            }
            let (mut low, mut high) = (least, least + long);
            while high - low > 1 {
                let half = low + (high - low) / 2;
                if come(half) < sum {
                    low = half;
                } else {
                    high = half;
                }
            }
            let near = sum - come(low) < come(high) - sum;
            self.0[i].at = if near { low } else { high };
        }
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

    /// Worked by hand: over eight frames from 1 to 3, half the time is 4 frames, and the way gone
    /// by then has come to 3/32, 1/8, 1/64, 17/64 and 0 of the time.
    #[test]
    fn what_a_number_has_come_to_is_the_area_under_it() {
        for (ease, half, whole) in [
            (Ease::Smooth, 4.0 + 16.0 * 3.0 / 32.0, 16.0),
            (Ease::Straight, 4.0 + 2.0, 16.0),
            (Ease::In, 4.0 + 0.25, 12.0),
            (Ease::Out, 4.0 + 4.25, 20.0),
            (Ease::Hold, 4.0, 8.0),
        ] {
            let c = curve(&[key(10, 1.0, ease), key(18, 3.0, Ease::Hold)]);
            // Ten frames at 1 before the first key, and three to a frame after the last.
            for (into, sum) in [
                (-2.0, -2.0),
                (0.0, 0.0),
                (10.0, 10.0),
                (14.0, 10.0 + half),
                (18.0, 10.0 + whole),
                (20.0, 16.0 + whole),
            ] {
                assert!((c.sum(into) - sum).abs() < 1e-12, "{ease:?} {into}");
                assert!((c.when(sum) - into).abs() < 1e-9, "{ease:?} {sum}");
            }
        }
        // Counted from the first frame, whatever was trimmed off before it.
        let c = curve(&[key(-4, 2.0, Ease::Straight), key(4, 4.0, Ease::Hold)]);
        assert_eq!((c.sum(0.0), c.sum(4.0), c.sum(-4.0)), (0.0, 14.0, -10.0));
        assert_eq!((c.when(14.0), c.when(-10.0)), (4.0, -4.0));
    }

    /// Any curve at all: a million thin slices come to what it says, it goes up all the way, and
    /// each frame is found again from what it has come to.
    #[test]
    fn a_sum_and_its_inverse_agree_over_any_curve() {
        let mut seed = 7_u64;
        let mut roll = |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % below
        };
        for _ in 0..300 {
            let mut at = roll(60) as Frames - 30;
            let keys: Vec<Key> = (0..=roll(7))
                .map(|_| {
                    at += 1 + roll(50) as Frames;
                    let value = 2.0_f32.powf(roll(800) as f32 / 100.0 - 4.0);
                    key(at, value, Ease::ALL[roll(5) as usize])
                })
                .collect();
            let c = curve(&keys);
            let (mut slices, mut before) = (0.0, 0.0);
            for step in 1..=400 {
                let into = f64::from(step) * 0.5;
                let thin = (0..200).map(|i| into - 0.5 + (f64::from(i) + 0.5) / 400.0);
                slices += thin.map(|t| f64::from(c.at(t))).sum::<f64>() / 400.0;
                let sum = c.sum(into);
                assert!((sum - slices).abs() < 2e-3 * sum, "{keys:?} at {into}");
                assert!(sum > before);
                assert!((c.when(sum) - into).abs() < 1e-8, "{keys:?} at {into}");
                assert!((c.sum(c.when(-sum)) + sum).abs() < 1e-8 * sum, "{keys:?}");
                before = sum;
            }
        }
    }

    #[test]
    fn a_key_stays_on_what_was_under_it() {
        let was = curve(&[
            key(0, 1.0, Ease::Straight),
            key(10, 1.0, Ease::Straight),
            key(20, 2.0, Ease::Hold),
            key(30, 1.0, Ease::Hold),
        ]);
        let after = |was: &Curve, stays, change: &dyn Fn(&mut Curve)| {
            let mut now = was.clone();
            change(&mut now);
            now.follow(was, stays);
            now.keys().iter().map(|k| k.at).collect::<Vec<_>>()
        };
        assert_eq!(after(&was, None, &|_| {}), [0, 10, 20, 30]);
        // Half as fast at 10: the 10 to there are at 0.75 a frame, the 15 after it at 1.25 and
        // the 20 after those at 2.
        let slower = |c: &mut Curve| c.put(10, 0.5);
        assert_eq!(after(&was, None, &slower), [0, 13, 25, 35]);
        // Held where it is there are 7.5 to it, and 17.5 from it to the next.
        assert_eq!(after(&was, Some(10), &slower), [0, 10, 24, 34]);
        // Taken away: from 1 to 2 in a straight line, 25 are 16.7 frames.
        let taken = |c: &mut Curve| assert!(c.take(10));
        assert_eq!(after(&was, None, &taken), [0, 17, 27]);
        // Moved past the next one: that is where it is without it, 25.5 along, and at 2 for five
        // frames from there. The last has 9.5 more to go at 1.
        let past = |c: &mut Curve| c.shift_key(10, 22);
        assert_eq!(after(&was, Some(22), &past), [0, 17, 22, 32]);
        // With one before the start: what it comes to from there on is what counts. Level at 2
        // the 5 to the next are 2.5 frames, and from there 9 are left at 1.5.
        let was = curve(&[
            key(-5, 1.0, Ease::Straight),
            key(5, 1.0, Ease::Straight),
            key(15, 1.0, Ease::Straight),
        ]);
        let twice = |c: &mut Curve| {
            c.put(-5, 2.0);
            c.put(5, 2.0);
        };
        assert_eq!(after(&was, None, &twice), [-5, 3, 9]);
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
