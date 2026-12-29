// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the Edit menu asks of a timeline's clips, done by the rows as their own keys do it.

use super::super::Desk;
use super::acts::Acts;
use crate::timeline::{Clip, ClipId, Timeline};
use eframe::egui::Context;
use std::collections::HashSet;

/// An entry of the Edit menu while a timeline is in front. Where the keys of two that take the
/// clipboard come in one pass, the first of them here is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verb {
    Cut,
    Copy,
    Paste,
    Duplicate,
    SelectAll,
    Delete,
}

/// What there is for those entries to act on, which is what greys them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Clips {
    /// There are clips on the timeline.
    pub any: bool,
    /// How many are selected, a video and its own sound being one.
    pub selected: usize,
    /// Clips have been copied.
    pub copied: bool,
    /// It is notes that these are of, on the row of them that is in hand.
    pub notes: bool,
    pub zoom: Reach,
}

/// How far the rows are from the ends of their own zoom, as they were last drawn, which is what
/// greys the View menu's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reach {
    /// They are looked at as closely as they can be.
    pub closest: bool,
    /// They are as small as they can be.
    pub smallest: bool,
    /// All of the timeline is in sight, from its start.
    pub fits: bool,
}

impl Desk {
    pub fn clips(&self, timeline: &Timeline, copied: bool) -> Clips {
        if let Some(notes) = self.rows.rolls.many() {
            return Clips {
                any: true,
                selected: notes,
                copied,
                notes: true,
                zoom: self.rows.reach,
            };
        }
        // Clips that are linked are one, and one that is linked to nothing is itself.
        let one = |clip: &Clip| clip.link.ok_or(clip.id);
        let selected: HashSet<Result<u32, ClipId>> = (timeline.clips())
            .filter(|clip| self.selected.contains(&clip.id))
            .map(one)
            .collect();
        Clips {
            any: timeline.clips().next().is_some(),
            selected: selected.len(),
            copied,
            notes: false,
            zoom: self.rows.reach,
        }
    }

    /// Have the rows do this: the next pass does.
    pub fn ask(&mut self, verb: Verb) {
        self.rows.verbs.push(verb);
    }
}

pub(super) fn one(ctx: &Context, acts: &mut Acts<'_, '_>, verb: Verb) {
    if acts.verb_on_notes(ctx, verb) {
        return;
    }
    match verb {
        Verb::Cut => acts.cut_out(ctx),
        Verb::Copy => {
            acts.copy(ctx);
        }
        Verb::Paste => acts.paste(acts.head()),
        Verb::Duplicate => acts.duplicate(),
        Verb::SelectAll => acts.select_all(),
        Verb::Delete => acts.delete(),
    }
}
