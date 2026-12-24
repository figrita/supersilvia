// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a key, a button and a menu's entry do to a timeline: one function each, whichever of the
//! three asked.

use super::super::{Clipboard, Desk, Drawn, View, crossings, speeds};
use super::Soloed;
use crate::command::Command;
use crate::graph::{NodeId, Value};
use crate::nodes::automationrow::KEYS;
use crate::timeline::automation::{Automation, Automations};
use crate::timeline::curve::Ease;
use crate::timeline::edit::{self, Change, Edit, Keys, Lifted, Paces};
use crate::timeline::words::{self, Words};
use crate::timeline::{
    Clip, ClipId, End, Frames, Knob, Mark, Row, RowId, RowKind, Shape, Source, Timeline,
};
use eframe::egui::Context;
use std::collections::{BTreeMap, BTreeSet};

/// A timeline, how it is looked at, and what has been asked of it this pass.
pub(super) struct Acts<'a, 'v> {
    pub desk: &'a mut Desk,
    pub view: &'a View<'v>,
    pub out: &'a mut Drawn,
}

/// Several, or the one, for a step's name.
fn many(ids: &BTreeSet<ClipId>, timeline: &Timeline) -> bool {
    // A video and its own sound are one thing to a hand.
    let first = ids.iter().next().map(|id| timeline.linked(*id));
    !first.is_some_and(|pair| ids.is_subset(&pair))
}

impl Acts<'_, '_> {
    fn timeline(&self) -> &Timeline {
        self.view.timeline
    }

    /// Whether anything here may change.
    pub fn open(&self) -> bool {
        self.view.open()
    }

    pub fn head(&self) -> Frames {
        self.desk.rows.head(self.view)
    }

    pub fn edit(&mut self, edit: Edit) {
        if self.open() {
            self.out.edit(self.view.node, edit);
        }
    }

    /// An edit of what is selected. Where all of that is on locked rows, say why nothing is done.
    fn change(&mut self, edit: Edit) {
        let some = !self.desk.selected.is_empty();
        if some && edit.changes.is_empty() && self.open() && self.free().is_empty() {
            self.out.said = Some("What is selected is on a locked row.".to_owned());
        }
        self.edit(edit);
    }

    /// The selection with what is linked to it, but for what is on locked rows.
    pub fn free(&self) -> BTreeSet<ClipId> {
        let timeline = self.timeline();
        timeline.free(timeline.with_links(&self.desk.selected))
    }

    fn shape(&self, source: &Source) -> Shape {
        self.view.media.shape(source).unwrap_or_default()
    }

    /// Put the playhead on a frame and bring it in sight.
    pub fn seek(&mut self, to: Frames) {
        if self.open() {
            let to = to.max(0);
            self.desk.rows.ask(self.view.head.at, to);
            self.desk.rows.reveal = true;
            self.out.seek(self.view.timeline, to);
        }
    }

    pub fn step(&mut self, by: Frames) {
        self.seek(self.head() + by);
    }

    /// To the nearest edge of a clip that is on, on a row that is, or mark, before the playhead or
    /// after it.
    pub fn seek_cut(&mut self, forward: bool) {
        let head = self.head();
        let clips = self.timeline().rows.iter().flat_map(Row::clips_on);
        let marks = self.timeline().marks.iter().map(|m| m.at);
        let cuts = clips.flat_map(|c| [c.start, c.end()]);
        let cuts = cuts.chain(marks).chain([0]);
        let to = if forward {
            cuts.filter(|at| *at > head).min()
        } else {
            cuts.filter(|at| *at < head).max()
        };
        if let Some(to) = to {
            self.seek(to);
        }
    }

    pub fn loop_on(&mut self) {
        let on = !self.timeline().looping;
        self.edit(Edit::new("Loop", vec![Change::Looping(on)]));
    }

    pub fn cut(&mut self) {
        let changes = edit::cutting(self.timeline(), &self.desk.selected, self.head());
        self.change(Edit::new("Cut at playhead", changes));
    }

    /// The selection off, or on again where it is.
    pub fn turn_off(&mut self) {
        let (timeline, ids) = (self.timeline(), &self.desk.selected);
        let name = if edit::are_off(timeline, ids) {
            "Turn clips on"
        } else {
            "Turn clips off"
        };
        let changes = edit::turning_off(timeline, ids);
        self.change(Edit::new(name, changes));
    }

    /// What is dragged catches on the edges near by, or passes them.
    pub fn catch(&mut self) {
        self.desk.catching = !self.desk.catching;
    }

    /// What comes after an edit moves with it, or not.
    pub fn ripple(&mut self) {
        let on = self.desk.rippling();
        self.desk.ripple(!on);
    }

    /// One end of what is under the playhead to it: of the clips a cut there would be of. Rippling
    /// it is of the film's clip there, and the playhead goes with its picture.
    pub fn trim(&mut self, end: End) {
        let start = self.trims(end).filter(|_| end == End::Start);
        let start = start.and_then(|id| Some(self.timeline().clip(id)?.start));
        let edit = self.trimmed(end);
        self.change(edit);
        if let Some(start) = start {
            self.seek(start);
        }
    }

    pub fn trimmed(&self, end: End) -> Edit {
        let (timeline, at) = (self.timeline(), self.head());
        let mut keys = self.along();
        let changes = match (self.trims(end), &mut keys) {
            (Some(id), Some(keys)) => {
                edit::ripple::trimming(timeline, id, end, at, keys, |s| self.shape(s))
            }
            _ => edit::trimming_to(timeline, &self.desk.selected, end, at),
        };
        Edit::new("Trim to playhead", changes).along(keys)
    }

    /// The automation rows' keys, where what comes after an edit goes along.
    pub fn along(&self) -> Option<Automations> {
        self.desk.along(self.view.graph, self.view.node)
    }

    /// The film's clip that is trimmed to the playhead where that ripples.
    fn trims(&self, end: End) -> Option<ClipId> {
        let (timeline, selected) = (self.timeline(), &self.desk.selected);
        let clip = || edit::ripple::under(timeline, selected, end, self.head());
        self.desk.rippling().then(clip).flatten()
    }

    pub fn delete(&mut self) {
        let name = if many(&self.desk.selected, self.timeline()) {
            "Delete clips"
        } else {
            "Delete clip"
        };
        self.take_out(name);
    }

    /// Take the selection out as the switch has it: with the gap left, or closed.
    fn take_out(&mut self, name: &'static str) {
        let (timeline, selected) = (self.timeline(), &self.desk.selected);
        let mut keys = self.along();
        let changes = match &mut keys {
            Some(keys) => edit::ripple::removing(timeline, selected, keys),
            None => edit::removing(timeline, selected),
        };
        self.change(Edit::new(name, changes).along(keys));
    }

    /// Take the selection out the other way round: close the gap it leaves, as far as there is room
    /// to, or leave it where [`Self::delete`] closes it.
    pub fn delete_other(&mut self) {
        let (timeline, selected) = (self.timeline(), &self.desk.selected);
        let edit = if self.desk.rippling() {
            let changes = edit::removing(timeline, selected);
            Edit::new("Delete and leave gap", changes)
        } else {
            let changes = edit::extracting(timeline, selected);
            Edit::new("Delete and close gap", changes)
        };
        self.change(edit);
    }

    /// What closes the gap that `at` is in on this row. Nothing where there is none, or where what
    /// is after it has no room to come any nearer.
    pub fn closing(&self, row: RowId, at: Frames) -> Edit {
        let mut keys = self.along();
        let changes = match &mut keys {
            Some(keys) => edit::ripple::closing(self.timeline(), row, at, keys),
            None => edit::closing(self.timeline(), row, at),
        };
        Edit::new("Close gap", changes).along(keys)
    }

    pub fn select_all(&mut self) {
        self.desk.selected = self.timeline().clips().map(|c| c.id).collect();
    }

    /// Everything that starts at `at` or after it, on every row, to be moved together.
    pub fn select_from(&mut self, at: Frames) {
        self.desk.selected = edit::from_on(self.timeline(), at);
    }

    /// Keep copies of the selection. The words that go on the system's clipboard are what says
    /// to the window system that there is something to paste.
    pub fn copy(&mut self, ctx: &Context) -> bool {
        let lifted = Lifted::of(self.timeline(), &self.desk.selected);
        if lifted.is_empty() {
            return false;
        }
        let ids = self.timeline().with_links(&self.desk.selected);
        let named: Vec<String> = (self.timeline().clips())
            .filter(|c| ids.contains(&c.id))
            .map(|c| self.view.media.name(&c.source))
            .collect();
        ctx.copy_text(named.join("\n"));
        self.out.copied = Some(lifted);
        true
    }

    pub fn cut_out(&mut self, ctx: &Context) {
        if self.open() && self.copy(ctx) {
            self.take_out("Cut out clips");
        }
    }

    /// Whether there is anything to paste.
    pub fn copied(&self) -> bool {
        !matches!(self.view.clipboard, Clipboard::Empty)
    }

    /// Put what was copied down at `at`, and the playhead after it, so the next goes there.
    pub fn paste(&mut self, at: Frames) {
        match self.view.clipboard {
            _ if !self.open() => {}
            Clipboard::Empty => {}
            Clipboard::Here(lifted) => {
                let mut keys = self.along();
                let copies = match &mut keys {
                    Some(keys) => edit::ripple::pasting(self.timeline(), lifted, at, keys),
                    None => lifted.pasted(self.timeline(), at),
                };
                let end = self.put_down("Paste clips", copies, keys);
                self.seek(end.unwrap_or(at));
            }
            Clipboard::Elsewhere => self.out.paste = Some(at),
        }
    }

    /// The look and the sound of what was copied, on the selection.
    pub fn dress(&mut self) {
        match self.view.clipboard {
            Clipboard::Here(lifted) => {
                let changes = edit::dressing(self.timeline(), &self.desk.selected, lifted);
                self.change(Edit::new("Paste attributes", changes));
            }
            // It has patches and files that are not here.
            Clipboard::Elsewhere => {
                let why = "Attributes are pasted from a clip of the same project.";
                self.out.said = Some(why.to_owned());
            }
            Clipboard::Empty => {}
        }
    }

    /// Whether there are any to paste.
    pub fn dresses(&self) -> bool {
        matches!(self.view.clipboard, Clipboard::Here(_))
    }

    /// The selected sounds end with the pictures.
    pub fn end_with_pictures(&mut self) {
        let changes = edit::ending(self.timeline(), &self.sounds());
        self.edit(Edit::new("End with the pictures", changes));
    }

    /// The sounds of the selection that can change, a video's own with it.
    pub fn sounds(&self) -> BTreeSet<ClipId> {
        let mut ids = self.free();
        ids.retain(|id| {
            let clip = self.timeline().clip(*id);
            clip.is_some_and(|c| c.source.kind() == RowKind::Sound)
        });
        ids
    }

    /// Copies of the selection, right after it.
    pub fn duplicate(&mut self) {
        let (timeline, selected) = (self.timeline(), &self.desk.selected);
        let ids = timeline.with_links(selected);
        let clips = timeline.clips().filter(|c| ids.contains(&c.id));
        let Some(end) = clips.map(Clip::end).max().filter(|_| self.open()) else {
            return;
        };
        let mut keys = self.along();
        let copies = match &mut keys {
            Some(keys) => edit::ripple::duplicating(timeline, selected, keys),
            None => Lifted::of(timeline, selected).pasted(timeline, end),
        };
        self.put_down("Duplicate clips", copies, keys);
    }

    /// Put copies down and select them. The frame after the last of them.
    fn put_down(
        &mut self,
        name: &'static str,
        (changes, ids): (Vec<Change>, Vec<ClipId>),
        keys: Option<Automations>,
    ) -> Option<Frames> {
        let ids: BTreeSet<ClipId> = ids.into_iter().collect();
        let end = edit::end_of(&changes, &ids);
        self.edit(Edit::new(name, changes).along(keys));
        self.desk.selected = ids;
        end
    }

    /// The selection a frame or more along, up to what is beside it. Held down or pressed again
    /// and again it is one step to undo, as a drag is.
    pub fn nudge(&mut self, by: Frames) {
        let changes = edit::nudging(self.timeline(), &self.desk.selected, by);
        self.change(Edit::live("Nudge clips", changes));
    }

    pub fn link(&mut self) {
        let changes = edit::linking(self.timeline(), &self.desk.selected);
        self.change(Edit::new("Link clips", changes));
    }

    pub fn unlink(&mut self) {
        let changes = edit::unlinking(self.timeline(), &self.desk.selected);
        self.change(Edit::new("Unlink clips", changes));
    }

    /// Change the speed of `ids`, or its keys, and of what is linked to them.
    fn pace(&mut self, name: &'static str, ids: &BTreeSet<ClipId>, set: impl Fn(&mut Clip)) {
        let of = Paces {
            ids,
            head: self.head(),
            keys: Keys::Follow,
        };
        self.edit(speeds::pacing(
            self.view,
            name,
            self.timeline(),
            of,
            self.along(),
            |clip, _| set(clip),
        ));
    }

    /// The selection at `speed`, each the way round it plays.
    pub fn speed(&mut self, speed: f64) {
        let ids = self.timeline().with_links(&self.desk.selected);
        self.pace("Change speed", &ids, |clip| {
            clip.set(Knob::Speed, speed as f32);
        });
    }

    pub fn reverse(&mut self) {
        let ids = self.timeline().with_links(&self.desk.selected);
        self.pace("Reverse", &ids, |clip| clip.speed = -clip.speed);
    }

    /// Two seconds of the frame a video is on, between its halves. It is what is selected then.
    pub fn freeze(&mut self, id: ClipId) {
        let (timeline, at) = (self.timeline(), self.head());
        let mut keys = self.along();
        let frozen = match &mut keys {
            Some(keys) => edit::ripple::freezing(timeline, id, at, keys),
            None => edit::freezing(timeline, id, at),
        };
        if let Some((changes, still)) = frozen {
            self.edit(Edit::new("Freeze frame", changes).along(keys));
            self.desk.selected = BTreeSet::from([still]);
        }
    }

    /// A cross-fade at the cuts a key is for, or a cut again where every one of them has it.
    pub fn cross(&mut self) {
        let (timeline, at) = (self.view.timeline, self.head());
        let meeting = crossings::Meeting::on(timeline);
        let ids = meeting.meant(timeline, &self.desk.selected, at);
        let half = crossings::half(timeline.fps);
        let long = |over: Frames| match (meeting.all_cross(timeline, &ids), over) {
            (true, _) => 0,
            (false, 0) => half,
            (false, over) => over,
        };
        let changes = crossings::crossed(self.view, timeline, &ids, long);
        self.change(Edit::new("Change cross-fade", changes));
    }

    pub fn reset_fades(&mut self) {
        let changes = edit::setting(self.timeline(), &self.desk.selected, |clip| {
            clip.fade = (0, 0);
        });
        self.edit(Edit::new("Reset fades", changes));
    }

    /// Take every key on `at` frames into a clip away.
    pub fn unkey(&mut self, id: ClipId, at: Frames) {
        self.pace("Delete key", &BTreeSet::from([id]), |clip| {
            let knobs: Vec<_> = clip.curves.keys().copied().collect();
            for knob in knobs {
                clip.unkey(knob, clip.start + at);
            }
        });
    }

    /// How every key on `at` frames into a clip leaves it.
    pub fn ease(&mut self, id: ClipId, at: Frames, ease: Ease) {
        self.pace("Change ease", &BTreeSet::from([id]), |clip| {
            for curve in clip.curves.values_mut() {
                curve.ease(at, ease);
            }
        });
    }

    /// An automation row as it is from now on.
    pub fn automate(&mut self, node: NodeId, row: Automation) {
        if self.open() {
            self.out.effects.commands.push(Command::SetValue {
                node,
                key: KEYS,
                value: Value::Automation(row),
            });
        }
    }

    pub fn remove_automation(&mut self, node: NodeId) {
        if self.open() {
            let remove = Command::RemoveNodes(vec![node]);
            self.out.effects.commands.push(remove);
        }
    }

    /// Words at the playhead, in front of what is there: on the front row where that has the room
    /// for all of them, and on one of their own where it has not. Never among the captions, whose
    /// row has one look for all of them.
    pub fn add_text(&mut self) {
        let at = self.head();
        let timeline = self.timeline();
        let media = [(Source::Text(Words::new("Text")), Shape::default())];
        let rows = timeline.outward(RowKind::Picture);
        let (changes, ids) = edit::placing(timeline, &media, at, rows.len());
        let there = |then: Timeline| Some(then.clip(*ids.first()?)?.end());
        let Some(end) = timeline.apply(&changes).ok().and_then(there) else {
            return;
        };
        let mut plain = (rows.iter().enumerate()).filter(|(_, row)| row.captions.is_none());
        let front = plain.next_back().filter(|(_, row)| {
            let mut clips = row.clips.iter();
            !row.locked && !clips.any(|c| c.start < end && at < c.end())
        });
        let (changes, ids) = match front {
            Some((row, _)) => edit::placing(timeline, &media, at, row),
            None => (changes, ids),
        };
        self.edit(Edit::new("Add text", changes));
        if let Some(text) = ids.first() {
            self.desk.retype(*text);
        }
    }

    /// A line of captions at the playhead, on the row of them in front that is not locked or on a new
    /// one, or the line that is there.
    pub fn add_line(&mut self) {
        let at = self.head();
        let timeline = self.timeline();
        let rows = timeline.outward(RowKind::Picture).into_iter();
        let mut rows = rows.rev().filter(|row| !row.locked);
        let row = rows.find(|row| row.captions.is_some());
        let there = row.and_then(|row| row.clips.iter().find(|c| c.holds(at)));
        if let Some(line) = there {
            let line = line.id;
            self.desk.retype(line);
            return;
        }
        let (mut changes, row) = match row {
            Some(row) => (Vec::new(), row.id),
            None => words::captioning(timeline, &[]),
        };
        let then = timeline.apply(&changes).ok();
        let said = then.and_then(|then| words::saying(&then, row, at, "New line"));
        if let Some((put, line)) = said {
            changes.push(put);
            self.edit(Edit::new("Add caption", changes));
            self.desk.retype(line.id);
        }
    }

    /// A mark on `at`, or none where there was one.
    pub fn mark(&mut self, at: Frames) {
        let mut marks = self.timeline().marks.clone();
        let was = marks.len();
        marks.retain(|m| m.at != at);
        let name = if marks.len() < was {
            "Delete mark"
        } else {
            let name = String::new();
            marks.push(Mark { at, name });
            "Add mark"
        };
        self.edit(Edit::new(name, vec![Change::Marks(marks)]));
    }

    pub fn name_mark(&mut self, at: Frames, name: &str) {
        let mut marks = self.timeline().marks.clone();
        for mark in marks.iter_mut().filter(|m| m.at == at) {
            name.trim().clone_into(&mut mark.name);
        }
        if marks != self.timeline().marks {
            self.edit(Edit::new("Rename mark", vec![Change::Marks(marks)]));
        }
    }

    /// Play and export from `at` on, or up to and with it.
    pub fn range_from(&mut self, at: Frames) {
        let end = self.timeline().end().max(at + 1);
        let to = self.timeline().range.map_or(end, |r| r.1);
        let to = if to > at { to } else { end };
        self.range(Some((at, to)));
    }

    pub fn range_to(&mut self, at: Frames) {
        // On the frame after the last there is none to take in.
        let to = (at + 1).min(self.timeline().end().max(1));
        let from = self.timeline().range.map_or(0, |r| r.0);
        let from = if from < to { from } else { 0 };
        self.range(Some((from, to)));
    }

    pub fn range(&mut self, range: Option<(Frames, Frames)>) {
        if range != self.timeline().range {
            self.edit(Edit::new("Set range", vec![Change::Range(range)]));
        }
    }

    /// A row of this one's kind beside it.
    pub fn add_row(&mut self, beside: RowId, below: bool) {
        let at = self.timeline().rows.iter().position(|r| r.id == beside);
        if let Some((at, kind)) = at.map(|at| (at, self.timeline().rows[at].kind)) {
            let row = Row::new(RowId(self.timeline().next()), kind);
            let at = at + usize::from(below);
            self.edit(Edit::new("Add row", vec![Change::AddRow { row, at }]));
        }
    }

    /// A row of this kind past the last one out from the middle.
    pub fn add_row_out(&mut self, kind: RowKind) {
        let row = Row::new(RowId(self.timeline().next()), kind);
        let at = match kind {
            RowKind::Picture => 0,
            RowKind::Sound => usize::MAX,
        };
        self.edit(Edit::new("Add row", vec![Change::AddRow { row, at }]));
    }

    pub fn remove_row(&mut self, id: RowId) {
        self.edit(Edit::new("Remove row", vec![Change::RemoveRow(id)]));
    }

    /// Put a row at this place down the timeline.
    pub fn move_row(&mut self, id: RowId, to: usize) {
        let from = self.timeline().rows.iter().position(|r| r.id == id);
        if from.is_some_and(|from| from != to) {
            self.edit(Edit::new("Move row", vec![Change::MoveRow { id, to }]));
        }
    }

    /// Name a row, or turn it on or off: what is `None` stays.
    pub fn set_row(&mut self, id: RowId, name: Option<&str>, off: Option<bool>) {
        let Some(row) = self.timeline().row(id) else {
            return;
        };
        let step = match off {
            Some(true) => "Turn row off",
            Some(false) => "Turn row on",
            None => "Rename row",
        };
        let said = name.map_or(row.name.as_str(), str::trim);
        // The name its place gives it is no name of its own.
        let said = if said == self.timeline().row_name(id) {
            row.name.clone()
        } else {
            said.to_owned()
        };
        let off = off.unwrap_or(row.off);
        if said != row.name || off != row.off {
            let name = said;
            self.edit(Edit::new(step, vec![Change::SetRow { id, name, off }]));
        }
    }

    /// Keep what is on a row as it is, or let it be changed again.
    pub fn lock_row(&mut self, id: RowId, locked: bool) {
        let name = if locked { "Lock row" } else { "Unlock row" };
        self.edit(Edit::new(name, vec![Change::Lock(id, locked)]));
    }

    /// Only this row of its kind on, and the same again puts the others back. From one alone to
    /// another alone is still from what there was before the first.
    pub fn only_row(&mut self, id: RowId) {
        let timeline = self.timeline();
        let Some(row) = timeline.row(id).filter(|_| self.open()) else {
            return;
        };
        let (kind, now) = (row.kind, edit::alone(timeline, id));
        let soloed = self.desk.rows.soloed.get(&kind);
        let kept = soloed.filter(|s| now == Some(s.row));
        let was = kept.map_or_else(
            || timeline.rows.iter().map(|r| (r.id, r.off)).collect(),
            |s| s.was.clone(),
        );
        let (name, changes) = if now != Some(id) {
            ("Turn other rows off", edit::soloing(timeline, id, &was))
        } else if kept.is_some() {
            ("Put other rows back", edit::soloing(timeline, id, &was))
        } else {
            let all = edit::soloing(timeline, id, &BTreeMap::new());
            ("Put other rows back", all)
        };
        self.edit(Edit::new(name, changes));
        self.desk.rows.soloed.insert(kind, Soloed { row: id, was });
    }

    /// Ask for a patch of a clip, which the app makes: it is a workspace as well as an edit.
    pub fn make_patch(&mut self, clip: ClipId) {
        self.out.patch = Some(clip);
    }

    /// Show the selected clips as they are again.
    pub fn take_patch_off(&mut self) {
        let changes = edit::setting(self.timeline(), &self.desk.selected, |clip| {
            clip.through = None;
        });
        self.edit(Edit::new("Take patch off", changes));
    }

    /// Show the patch that draws a clip, on its own workspace.
    pub fn open_patch(&mut self, clip: &Clip) {
        let patch = clip
            .patch()
            .and_then(|id| Some((id, self.view.graph.get(id)?)));
        if let Some((id, node)) = patch
            && let Some(on) = node.workspaces.iter().next()
        {
            self.out.effects.navigate = Some((*on, id));
        }
    }
}
