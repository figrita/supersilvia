// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a [Tuner](super) hears: which note a string or a voice is on, how far off it is, and when it is
//! struck.
//!
//! **A note is told by two of its periods**, so a low one takes longer to know than a high one
//! ([`pitch`](super::super::pitch)). Strong overtones can pass for a note of their own: two periods of a
//! string are nearly four halves of one. So what two periods say is only taken where they are as good as
//! the same, and else it waits for four, which settles it ([`Ear::is_ready`]).
//!
//! **A strike is heard apart from the pitch**, by how loud it gets or how bright, so the same note struck
//! again is a note again. Which one it is, is then found anew, from what came after the strike alone.
//!
//! **A note is held to.** Another has to be plainly nearer, and for a moment. An octave has to last: a string
//! that dies away leaves one of its overtones behind, and nobody played that.

use super::super::pitch::{COARSE, Finder, Found, Heard, Picks, Range, alike, highest, power, top};
use crate::audio::engine::{SECOND, wave};

/// The lowest and the highest note that is heard, in Hz: under the low B of a bass, and over the
/// last fret of a guitar by an octave.
pub const LOWEST: f64 = 28.0;
pub const HIGHEST: f64 = 2400.0;

/// The longest period, in samples.
const LONG: usize = (SECOND / LOWEST) as usize;

const RANGE: Range = Range {
    short: (SECOND / HIGHEST) as usize / COARSE,
    long: LONG / COARSE + 1,
    least: 96,
};

/// How many samples there are between two looks: 2.7 ms.
const LOOK: usize = 128;

/// A note that is held and does nothing new is looked at once in so many.
const EVERY: usize = 3;

/// So many looks in so many seconds.
const fn looks(seconds: f64) -> usize {
    (seconds * SECOND / LOOK as f64) as usize
}

/// How alike two periods are where a note begins, where they are as good as the same, and where it still
/// goes on.
const BEGINS: f32 = 0.88;
const SAME: f32 = 0.97;
const GOES_ON: f32 = 0.7;

const PICKS: Picks = Picks {
    near: 0.94,
    beside: 0.2,
    after: 0.0,
};

/// Under this many samples a period is so short that one in [`COARSE`] may have gone past it, and its parts
/// are looked at on all of them.
const SHORT: f64 = 250.0;

/// A note that is four periods old need be no older than this to be known, in samples.
const KNOWN: f64 = 0.06 * SECOND;

/// The most of the sound that the pitch of a note that is held is measured over, in samples: 43 ms, and
/// twice as much once it has stood for so many looks, no further off than this from one to the next, in
/// semitones.
const MEASURED: usize = 2048;
const STEADY: usize = looks(0.05) / EVERY;
const STANDS: f64 = 0.04;

/// Where the sound is made dull, in Hz, an octave apart: a pitch is measured on the one of these that is
/// nearest to [`OVERTONES`] of it.
const DULL: [f64; 7] = [100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0, 6400.0];
const OVERTONES: f64 = 3.0;

/// How much louder, and how much brighter, a sound gets by a strike, as powers.
const LOUDER: f32 = 4.0;
const BRIGHTER: f32 = 8.0;

/// How unlike the period before it a strike is, where each period of the note was a quarter of that at the
/// most: this, and so much more for each sample of a period, since a vibrato has longer to go somewhere in a
/// long one. And how much quieter than that note a strike may be, as a power.
const UNLIKE: f32 = 0.06;
const LONGER: f32 = 0.0004;
const QUIETER: f32 = 0.1;

/// A strike is no sooner than this after the last, in samples.
const APART: usize = (0.07 * SECOND) as usize;

/// How many looks of loudness are remembered.
const KEPT: usize = 32;

/// How much nearer the next note is, in semitones, before the last one is let go.
const HOLDS: f64 = 0.1;

/// Further than this from one look to the next is a leap and no bend, in semitones.
const LEAP: f64 = 0.7;

/// How many looks it has to last: a leap, a bend over to the next note, a leap of an octave or another
/// overtone, and no pitch at all.
const LEAPS: usize = 3;
const BENDS: usize = looks(0.03);
const OCTAVES: usize = looks(0.1);
const LOST: usize = looks(0.05);

/// How far the sound falls under the gate before the note ends, as a power: 6 dB.
const SHUTS: f32 = 0.25;

/// What of its power a period has at the least where a note still sounds. One that was cut off has less from one
/// to the next, and what is left of it has the pitch of whatever rings on.
const CUT: f32 = 0.75;

/// How many dB under full a strike of no velocity at all is.
const SOFT: f64 = 48.0;

/// Why a note begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// It was struck, or came out of silence.
    Struck,
    /// The pitch leapt there: a hammer-on, or a voice that goes straight on to another note.
    Leapt,
    /// The pitch was bent there.
    Bent,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Said {
    /// A note begins, so hard, and the one before it is over.
    On(Why, f64),
    /// None sounds any more.
    Off,
}

/// What a note sounds like now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// Its key, where 69 is the A.
    pub key: i32,
    /// In Hz, as it is measured.
    pub pitch: f64,
}

/// A pitch that is not believed yet, and for how many looks it has been there.
#[derive(Debug, Clone, Copy, Default)]
struct Maybe {
    period: f64,
    times: usize,
}

impl Maybe {
    /// It is there again, or another is.
    fn saw(&mut self, period: f64) -> usize {
        let is_same = (period / self.period - 1.0).abs() < 0.01;
        self.times = if is_same { self.times + 1 } else { 1 };
        self.period = period;
        self.times
    }
}

/// A sound with what is over a pitch taken off, by four gentle low passes.
struct Dull {
    share: f64,
    z: [f64; 4],
    heard: Heard,
}

impl Dull {
    fn new(hertz: f64) -> Self {
        Self {
            share: wave::toward(1.0 / (std::f64::consts::TAU * hertz)),
            z: [0.0; 4],
            heard: Heard::new(2 * MEASURED + 16),
        }
    }

    fn hears(&mut self, mut x: f64) {
        for z in &mut self.z {
            *z += (x - *z) * self.share;
            x = *z;
        }
        self.heard.write(x as f32);
    }
}

pub struct Ear {
    finder: Finder,
    /// How far off the middle the sound stands, which is taken out of it: a strike begins to one side.
    stands: f64,
    /// The sound with what is high taken off, which is where a hiss is and a low note is not. And as a filter
    /// closes, what is loudest in the sound, where it rings, comes a little later each time round: on the whole
    /// of it a bass reads 10 cents flat.
    dull: [Dull; DULL.len()],
    /// How loud and how bright it was at the last looks, as powers, and how unlike the period before.
    last: [[f32; 3]; KEPT],
    looks: usize,
    /// When the last strike was, by the count of samples, and whether its note is still to be found.
    struck: usize,
    is_pending: bool,
    /// How loud it was just before that.
    before: f32,
    maybe: Maybe,
    held: Option<Reading>,
    /// The pitch it had one look before.
    was: f64,
    lost: usize,
    bent: usize,
    /// For how many looks it has stood still.
    still: usize,
}

impl Default for Ear {
    fn default() -> Self {
        Self {
            finder: Finder::new(RANGE, 2 * MEASURED + 8),
            stands: 0.0,
            dull: DULL.map(Dull::new),
            last: [[0.0; 3]; KEPT],
            looks: 0,
            struck: 0,
            is_pending: false,
            before: 0.0,
            maybe: Maybe::default(),
            held: None,
            was: 0.0,
            lost: 0,
            bent: 0,
            still: 0,
        }
    }
}

/// What the ear is told beside the sound.
#[derive(Debug, Clone, Copy)]
pub struct Set {
    /// The A, in Hz.
    pub reference: f64,
    /// What is quieter than this is silence, in dB.
    pub gate: f64,
}

/// The key of a pitch, and the part of one.
pub fn key_of(pitch: f64, reference: f64) -> f64 {
    69.0 + 12.0 * wave::log2(pitch / reference)
}

/// The pitch of a key, in Hz.
pub fn pitch_of(key: f64, reference: f64) -> f64 {
    reference * wave::exp2((key - 69.0) / 12.0)
}

/// Whether two notes so many semitones apart are an overtone and the note it is of.
fn is_part(off: f64) -> bool {
    let apart = |n: f64| (off.abs() - n).abs() < 0.5;
    [12.0, 19.0, 24.0].into_iter().any(apart)
}

impl Ear {
    /// The note that sounds.
    pub fn reading(&self) -> Option<Reading> {
        self.held
    }

    /// The next sample comes in. What there is to say of it is so as of this very sample.
    pub fn hears(&mut self, x: f32, set: &Set) -> Option<Said> {
        let x = f64::from(x);
        self.stands += (x - self.stands) * 0.001;
        self.finder.hears(x - self.stands);
        for dull in &mut self.dull {
            dull.hears(x - self.stands);
        }
        let looks = self.finder.heard.count.is_multiple_of(LOOK);
        if looks { self.look(set) } else { None }
    }

    fn now(&self) -> usize {
        self.finder.heard.count
    }

    fn look(&mut self, set: &Set) -> Option<Said> {
        // Over a whole period and no less, or how loud it is would go up and down within one. The edge of a
        // saw is all there is bright in it, and may lie between two that are a sample short.
        let period = self
            .held
            .map(|held| (1.01 * SECOND / held.pitch) as usize + 2);
        let span = period.map_or(LONG, |period| period.clamp(4 * RANGE.least, LONG));
        let heard = &self.finder.heard;
        let run = heard.run(0, span + 1);
        let bright = run.windows(2).map(|w| (w[1] - w[0]) * (w[1] - w[0]));
        // What is left of that after a note is no sound.
        let middle = run[1..].iter().sum::<f32>() / span as f32;
        let loud = (power(&run[1..]) - middle * middle).max(0.0);
        let unlike = self.held.map_or(1.0, |held| {
            let late = (SECOND / held.pitch).round() as usize;
            let over = late.clamp(LOOK, 4 * RANGE.least);
            let (new, old) = (heard.run(0, over), heard.run(late, over));
            let off = new.iter().zip(old).map(|(a, b)| (a - b) * (a - b));
            // Against how loud all of the period is: where it is quiet within one, little is much.
            off.sum::<f32>() / (2.0 * over as f32 * loud).max(1e-12)
        });
        let now = [loud, bright.sum::<f32>() / span as f32, unlike];
        let gate = wave::exp2(set.gate * 2.0 / TWICE) as f32;
        let is_waiting = self.held.is_none() && !self.is_pending;
        if now[0] < gate * if is_waiting { 1.0 } else { SHUTS } {
            self.is_pending = false;
            return self.ends();
        } else if is_waiting || self.held.is_some() && self.is_struck(now, span) {
            self.struck = self.now() - LOOK;
            self.is_pending = true;
            self.maybe = Maybe::default();
        }
        let ago = (span / LOOK + 1).min(KEPT - 1).min(self.looks);
        let before = (1..=ago).map(|i| self.last[(self.looks - i) % KEPT][0]);
        let is_cut = loud < CUT * before.fold(0.0, f32::max);
        self.last[self.looks % KEPT] = now;
        self.looks += 1;
        if let Some(held) = self.held.as_mut().filter(|_| is_cut) {
            // The last look may have had the beginning of that in it already.
            held.pitch = self.was;
        }
        if self.is_pending {
            self.seek(now[0], set)
        } else if let Some(held) = self.held
            && !is_cut
            && (self.looks.is_multiple_of(EVERY) || self.is_unsure())
        {
            self.follow(held, set)
        } else {
            None
        }
    }

    /// The period it has now, and no multiple of it.
    fn find(&mut self, least: f32) -> Option<Found> {
        let found = self.finder.find(least, &PICKS)?;
        if found.period > SHORT {
            return Some(found);
        }
        let n = (found.period as usize).max(4 * RANGE.least);
        let heard = &self.finder.heard;
        let parts = (2..=4).rev().map(|many| {
            let late = (found.period / f64::from(many)).round() as usize;
            if late < COARSE * RANGE.short {
                return None;
            }
            let near: [f32; 5] =
                std::array::from_fn(|i| alike(heard.run(0, n), heard.run(late + i - 2, n)));
            let at = highest(&near);
            let (off, alike) = top(&near, at);
            let is_it =
                near[at] > near[at - 1].max(near[at + 1]) && alike >= PICKS.near * found.alike;
            is_it.then_some(Found {
                period: late as f64 - 2.0 + off,
                alike,
            })
        });
        Some(parts.flatten().next().unwrap_or(found))
    }

    /// Whether the note that is held may be going somewhere, or away.
    fn is_unsure(&self) -> bool {
        self.maybe.times + self.bent + self.lost > 0
    }

    fn ends(&mut self) -> Option<Said> {
        self.held.take().map(|_| Said::Off)
    }

    /// Whether it is so much louder, brighter or another thing than it just was.
    fn is_struck(&mut self, [loud, bright, unlike]: [f32; 3], span: usize) -> bool {
        let old = self.now() - self.struck;
        if old < APART {
            return false;
        }
        // Only what is all after the last strike, and a period more for it to come in, says how loud that
        // one's note is.
        let back = (2 * span).max(960).min(old - (2 * span).min(old)) / LOOK;
        let back = back.min(KEPT - 1).min(self.looks);
        let least = (1..=back).map(|i| self.last[(self.looks - i) % KEPT]);
        let least = least.fold([f32::INFINITY; 3], |a, b| {
            std::array::from_fn(|i| a[i].min(b[i]))
        });
        // It takes a few looks to come in, which are no part of what was before.
        let rough = (4..=12).map(|i| self.last[(self.looks - i) % KEPT][2]);
        let rough = rough.fold(0.0, f32::max);
        let period = self.held.map_or(0.0, |held| SECOND / held.pitch) as f32;
        let is_struck = loud > LOUDER * least[0]
            || bright > BRIGHTER * least[1]
            || unlike > (UNLIKE + LONGER * period).max(4.0 * rough);
        if is_struck {
            self.before = least[0];
        }
        is_struck
    }

    /// Look for the note of a strike.
    fn seek(&mut self, loud: f32, set: &Set) -> Option<Said> {
        let old = (self.now() - self.struck) as f64;
        let Some(found) = self.find(BEGINS) else {
            self.maybe = Maybe::default();
            // Nothing came of it, and the note that was there goes on.
            if self.held.is_some() && old > 4.0 * KNOWN {
                self.is_pending = false;
            }
            return None;
        };
        // An overtone of the note before is most likely what is left of that.
        let pitch = SECOND / found.period;
        let was = self.held.map(|held| held.pitch);
        let was = was.filter(|was| is_part(12.0 * wave::log2(pitch / was)));
        let settled = was.is_none_or(|was| old >= 4.0 * SECOND / was);
        if self.maybe.saw(found.period) < 2 || !settled || !Self::is_ready(&found, old) {
            return None;
        }
        self.is_pending = false;
        if self.held.is_some() && loud < QUIETER * self.before {
            // That was a hand on the string and no strike.
            return None;
        }
        let velocity = self.velocity(old as usize);
        let pitch = SECOND / self.measured(found.period);
        Some(self.begins(Why::Struck, velocity, pitch, set))
    }

    /// Whether what is found so long after a strike is the note, and no overtone of it.
    fn is_ready(found: &Found, old: f64) -> bool {
        let enough = if found.alike >= SAME {
            2.0 * found.period
        } else {
            (4.0 * found.period).min(KNOWN.max(2.0 * found.period))
        };
        old >= enough
    }

    fn begins(&mut self, why: Why, velocity: f64, pitch: f64, set: &Set) -> Said {
        let key = key_of(pitch, set.reference).round() as i32;
        self.held = Some(Reading { key, pitch });
        self.was = pitch;
        (self.lost, self.bent, self.still) = (0, 0, 0);
        self.maybe = Maybe::default();
        Said::On(why, velocity)
    }

    /// Stay with the note that is held.
    fn follow(&mut self, held: Reading, set: &Set) -> Option<Said> {
        let Some(found) = self.find(GOES_ON) else {
            self.lost += 1;
            return if self.lost > LOST { self.ends() } else { None };
        };
        self.lost = 0;
        let off = 12.0 * wave::log2(SECOND / found.period / held.pitch);
        if off.abs() > LEAP {
            let times = self.maybe.saw(found.period);
            // Until all that is compared is after the leap.
            let clear = LEAPS + found.period as usize / LOOK;
            let asked = if is_part(off) { OCTAVES } else { clear };
            if times < asked || found.alike < BEGINS {
                return None;
            }
            let velocity = self.velocity(LONG);
            return Some(self.begins(Why::Leapt, velocity, SECOND / found.period, set));
        }
        self.maybe = Maybe::default();
        let pitch = SECOND / self.measured(found.period);
        // Where it moves it is followed at once, and where it stands the looks are evened out.
        let moved = (12.0 * wave::log2(pitch / held.pitch)).abs();
        self.still = if moved < STANDS { self.still + 1 } else { 0 };
        let share = (0.25 + 3.0 * moved).min(1.0);
        let pitch = held.pitch + (pitch - held.pitch) * share;
        let at = key_of(pitch, set.reference);
        let is_bent = (at - f64::from(held.key)).abs() > 0.5 + HOLDS;
        self.bent = if is_bent { self.bent + 1 } else { 0 };
        self.was = held.pitch;
        self.held = Some(Reading { pitch, ..held });
        if self.bent < BENDS {
            return None;
        }
        let velocity = self.velocity(LONG);
        Some(self.begins(Why::Bent, velocity, pitch, set))
    }

    /// The period made exact: over as many of them as there are since the strike, up to [`MEASURED`].
    fn measured(&self, period: f64) -> f64 {
        /// How far to either side it is looked for over one period, which is known the least, and then over
        /// twice as many each time.
        const WIDE: usize = 12;
        const CLOSE: usize = 2;
        let most = MEASURED * if self.still >= STEADY { 2 } else { 1 };
        let reach = (self.now() - self.struck).min(most);
        let off = |hertz: f64| wave::log2(hertz * period / (OVERTONES * SECOND)).abs();
        let dull = (1..DULL.len()).fold(0, |a, b| if off(DULL[b]) < off(DULL[a]) { b } else { a });
        let heard = &self.dull[dull].heard;
        let (mut exact, mut many) = (period, 1.0);
        let mut round = (period as usize / 50).clamp(CLOSE, WIDE);
        while 2.0 * many * exact + round as f64 <= reach as f64 {
            let late = (many * exact).round() as usize;
            // Over whole periods, or how loud a part of one is would have a say.
            let over = (reach - late - round).min(2 * late) as f64;
            let over = ((over / exact + 0.01).floor() * exact) as usize;
            let mut near = [0.0f32; 2 * WIDE + 1];
            let near = &mut near[..=2 * round];
            for (i, near) in near.iter_mut().enumerate() {
                *near = alike(heard.run(0, over), heard.run(late + i - round, over));
            }
            let at = highest(near);
            let (off, high) = top(near, at);
            if high < GOES_ON || near[at] < near[at - 1].max(near[at + 1]) {
                break;
            }
            exact = (late as f64 - round as f64 + off) / many;
            (many, round) = (2.0 * many, CLOSE);
        }
        exact
    }

    /// How hard a note is played, by the loudest of the last samples.
    fn velocity(&self, over: usize) -> f64 {
        let run = self.finder.heard.run(0, over.min(LONG));
        let peak = run.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        let under = TWICE * wave::log2(f64::from(peak).max(1e-6));
        (1.0 + under / SOFT).clamp(0.05, 1.0)
    }
}

/// What twice as loud is, in dB.
const TWICE: f64 = 6.020_599_913_279_624;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
