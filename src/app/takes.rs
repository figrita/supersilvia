// SPDX-License-Identifier: AGPL-3.0-or-later

//! Recording into the rows of a timeline, those of sounds and those of notes, from the editor's side: which rows are armed, what
//! Record asks for, and what is recorded put down as clips.
//!
//! **Which rows are armed is no part of the project**, as what is selected is not, and nothing about
//! it is undone. What goes into a row is ([`Command::RowInput`]): it is a cable. An armed row's input
//! is awake, and hears a microphone, while the timeline has a tab.
//!
//! **A take is a file of the project's from its first moment** ([`crate::audio::taking`]), and becomes
//! a clip once the roll is over: every row's together, in one step. Its row's rule for clips that meet
//! holds as for one let go of there: it goes on the next row with the room where its own has none. So
//! nothing that was there is touched.
//!
//! **Its rows are not armed after it**, so that the take is what is heard next.

use super::App;
use super::leaving::Pending;
use crate::audio::ear;
use crate::audio::taking::{AHEAD, Taken, Want};
use crate::audio::track::RATE;
use crate::command::{Command, RowSource};
use crate::graph::{Node, NodeId, PortRef};
use crate::nodes::{NodeDef, noterow, rowinput};
use crate::synth::Msg;
use crate::synth::takes::{RollRequest, TakeEnd};
use crate::timeline::edit;
use crate::timeline::{Clip, ClipId, Frames, RowId, Source, Timeline};
use std::collections::BTreeSet;

/// What the editor keeps of recording into rows.
#[derive(Default)]
pub(super) struct Takes {
    /// The inputs of the rows that are armed, and the rows of notes that are.
    armed: BTreeSet<NodeId>,
    seq: u64,
    roll: Option<Roll>,
    /// What waits for the roll to be over.
    then: Option<Pending>,
}

/// A roll, from the press to its clips.
struct Roll {
    seq: u64,
    timeline: NodeId,
    rows: Vec<Recorded>,
    /// The rows of notes.
    notes: Vec<NodeId>,
}

/// One row of it.
struct Recorded {
    input: NodeId,
    row: RowId,
    /// The file, as the project names it.
    file: String,
    live: bool,
    /// It has been said that no more of it is written.
    failed: bool,
}

impl Takes {
    /// Another project, or no synth: nothing is armed and nothing will come.
    pub(super) fn clear(&mut self) {
        (self.armed, self.roll) = (BTreeSet::new(), None);
    }

    /// What was to be done once the roll was over, where it is.
    pub(super) fn next(&mut self) -> Option<Pending> {
        self.then.take_if(|_| self.roll.is_none())
    }
}

impl App {
    /// The inputs of the armed rows of timelines with a tab, and of those that are recorded.
    pub(super) fn armed(&self) -> BTreeSet<NodeId> {
        let graph = self.doc.graph();
        let open = &self.project.session().open;
        let recorded = |id: &NodeId| {
            let roll = self.takes.roll.as_ref();
            roll.is_some_and(|roll| {
                roll.notes.contains(id) || roll.rows.iter().any(|row| row.input == *id)
            })
        };
        let armed = self.takes.armed.iter().copied().filter(|id| {
            let into = PortRef::new(*id, noterow::INPUT);
            let notes = |n: &Node| n.notes().is_some() && graph.source_of(into).is_some();
            let node = graph.get(*id);
            let node = node.filter(|n| n.records().is_some() || notes(n));
            node.is_some_and(|n| recorded(id) || n.workspaces.iter().any(|w| open.contains(w)))
        });
        armed.collect()
    }

    /// Arm a row to record what goes into it, or let it be.
    pub fn arm(&mut self, timeline: NodeId, row: RowId, on: bool) {
        let graph = self.doc.graph();
        let Some(input) = graph.input_of(timeline, row) else {
            return self.fail("nothing goes into this row yet: choose its input".to_owned());
        };
        let held = graph.get(timeline).and_then(|n| n.timeline());
        if on && held.and_then(|t| t.row(row)).is_none_or(|row| row.locked) {
            return self.fail("this row is locked".to_owned());
        }
        if self.taking() {
            return self.fail("stop recording first".to_owned());
        }
        if on {
            self.takes.armed.insert(input);
        } else {
            self.takes.armed.remove(&input);
        }
    }

    /// The same for a row of notes, which is a node.
    pub fn arm_notes(&mut self, row: NodeId, on: bool) {
        let into = PortRef::new(row, noterow::INPUT);
        if self.doc.graph().source_of(into).is_none() {
            return self.fail("nothing goes into this row yet: choose its input".to_owned());
        }
        if self.taking() {
            return self.fail("stop recording first".to_owned());
        }
        if on {
            self.takes.armed.insert(row);
        } else {
            self.takes.armed.remove(&row);
        }
    }

    /// Have a new node of this kind, on a workspace of its own, go into a row.
    pub(super) fn new_input(&mut self, timeline: NodeId, row: RowId, def: &'static NodeDef) {
        let from = RowSource::New {
            slug: def.slug,
            name: self.free_name(def.label),
            layout: self.prefs.get().default_layout,
        };
        let feed = Command::RowInput {
            timeline,
            row,
            from,
        };
        if let Err(e) = self.apply(feed) {
            self.fail(format!("nothing goes into the row: {e}"));
        }
    }

    /// The same for a row of notes: a keyboard.
    pub(super) fn new_keyboard(&mut self, row: NodeId) {
        let def = &crate::nodes::sound::notes::DEF;
        let new = Command::NewSource {
            to: PortRef::new(row, crate::nodes::noterow::INPUT),
            slug: def.slug,
            name: self.free_name(def.label),
            layout: self.prefs.get().default_layout,
        };
        if let Err(e) = self.apply(new) {
            self.fail(format!("nothing goes into the row: {e}"));
        }
    }

    /// This name for a workspace, with a number where there is one of it.
    fn free_name(&self, label: &str) -> String {
        let workspaces = self.doc.graph().workspaces();
        let names = (2..).map(|nth| format!("{label} {nth}"));
        let mut names = std::iter::once(label.to_owned()).chain(names);
        let free = names.find(|name| workspaces.iter().all(|w| w.name != *name));
        free.unwrap_or_default()
    }

    /// What the rows of this timeline are drawn from.
    pub(super) fn takes_of(&self, timeline: NodeId) -> crate::ui::timeline::Takes {
        let graph = self.doc.graph();
        let row_of = |id: NodeId| {
            let on = graph.timeline_of(id)?.0 == timeline;
            graph.get(id)?.records().filter(|_| on)
        };
        let ours = |roll: &&Roll| roll.timeline == timeline;
        let roll = self.takes.roll.as_ref().filter(ours);
        let waves = roll.and_then(|roll| {
            let snapshot = self.link.snapshot();
            let so_far = snapshot.roll.as_ref().filter(|r| r.seq == roll.seq)?;
            let live = |id: NodeId| roll.rows.iter().any(|r| r.input == id && r.live);
            let waves = so_far.waves.iter().filter_map(|(id, wave)| {
                let before = if live(*id) {
                    AHEAD as f64 / f64::from(RATE)
                } else {
                    0.0
                };
                Some((row_of(*id)?, std::sync::Arc::clone(wave), before))
            });
            Some(crate::ui::timeline::Roll {
                range: (so_far.from, so_far.to),
                waves: waves.collect(),
                notes: so_far.notes.clone(),
            })
        });
        crate::ui::timeline::Takes {
            armed: self.armed().into_iter().filter_map(row_of).collect(),
            notes: self
                .armed()
                .into_iter()
                .filter(|id| graph.get(*id).is_some_and(|n| n.notes().is_some()))
                .collect(),
            records: roll.is_some(),
            roll: waves,
        }
    }

    /// Whether a timeline's rows are being recorded, until the clips are there.
    pub fn taking(&self) -> bool {
        self.takes.roll.is_some()
    }

    /// Record: play this timeline and write down what comes to its armed rows, or stop.
    pub fn toggle_take(&mut self, timeline: NodeId) {
        if self.taking() {
            self.link.send(Msg::EndRoll);
            return;
        }
        if let Err(why) = self.start_take(timeline) {
            self.fail(format!("record: {why}"));
        }
    }

    /// # Errors
    /// No row is armed, something else has the clock, or no file can be made.
    fn start_take(&mut self, id: NodeId) -> Result<(), String> {
        if self.rendering() {
            return Err("a render is running: stop it first".to_owned());
        }
        self.synth_runs()?;
        let graph = self.doc.graph();
        let held = graph.get(id).and_then(|n| n.timeline());
        let timeline = held.ok_or("there is no timeline")?;
        let armed = self.armed();
        let mut rows = Vec::new();
        let mut wants = Vec::new();
        for row in timeline.rows.iter().filter(|row| !row.locked) {
            let input = graph.input_of(id, row.id);
            let Some(input) = input.filter(|input| armed.contains(input)) else {
                continue;
            };
            let live = rowinput::ears(graph, input);
            let live = live.iter().any(|whose| ear::of(*whose).is_live());
            let name = format!("{} take.wav", timeline.row_name(row.id));
            let made = self.project.new_asset(&name);
            let (file, path) = made.map_err(|e| format!("no file can be made: {e}"))?;
            let right = PortRef::new(input, rowinput::RIGHT);
            wants.push(Want {
                node: input,
                path,
                wide: graph.source_of(right).is_some(),
                live,
            });
            rows.push(Recorded {
                input,
                row: row.id,
                file,
                live,
                failed: false,
            });
        }
        let notes = graph.notes_of(id).map(|(row, _)| row);
        let notes: Vec<NodeId> = notes.filter(|row| armed.contains(row)).collect();
        if rows.is_empty() && notes.is_empty() {
            return Err("arm a row first, with its record button".to_owned());
        }
        let range = timeline.range;
        self.takes.seq += 1;
        let seq = self.takes.seq;
        self.takes.roll = Some(Roll {
            seq,
            timeline: id,
            rows,
            notes: notes.clone(),
        });
        self.link.send(Msg::Roll(RollRequest {
            timeline: id,
            seq,
            range,
            wants,
            notes,
        }));
        Ok(())
    }

    /// Say what is not being recorded any more, and put down what has been.
    pub(super) fn collect_takes(&mut self) {
        self.say_take_faults();
        let taken = (self.link.snapshot().events.taken).unseen("takes");
        let ends: Vec<TakeEnd> = taken.map(|(_, end)| end.clone()).collect();
        for end in ends {
            if let Some(roll) = self.takes.roll.take_if(|roll| roll.seq == end.seq) {
                self.land(&roll, &end);
            }
        }
    }

    /// Say once of each row that no more of it is written, while it is still being played.
    fn say_take_faults(&mut self) {
        let Some(roll) = &mut self.takes.roll else {
            return;
        };
        let snapshot = self.link.snapshot();
        let so_far = snapshot.roll.as_ref().filter(|r| r.seq == roll.seq);
        let faults = so_far.map_or(&[][..], |so_far| &so_far.faults);
        let held = self.doc.graph().get(roll.timeline);
        let timeline = held.and_then(|n| n.timeline());
        let mut wrong = Vec::new();
        for (input, why) in faults {
            let row = roll.rows.iter_mut().find(|r| r.input == *input);
            if let Some(row) = row.filter(|row| !row.failed) {
                row.failed = true;
                let name = timeline.map_or_else(String::new, |t| t.row_name(row.row));
                wrong.push(format!("{name} is not recorded any more: {why}"));
            }
        }
        if !wrong.is_empty() {
            self.fail(format!("record: {}", wrong.join("; ")));
        }
    }

    fn land(&mut self, roll: &Roll, end: &TakeEnd) {
        for row in &roll.rows {
            self.takes.armed.remove(&row.input);
        }
        for row in &roll.notes {
            self.takes.armed.remove(row);
        }
        let held = self.doc.graph().get(roll.timeline);
        let Some(timeline) = held.and_then(|n| n.timeline()).cloned() else {
            return self.media.refresh_assets(&self.project);
        };
        let (mut takes, mut wrong) = (Vec::new(), Vec::new());
        for row in &roll.rows {
            let name = timeline.row_name(row.row);
            let Some(taken) = end.taken.iter().find(|t| t.node == row.input) else {
                wrong.push(format!("{name} was not recorded"));
                continue;
            };
            let error = taken.error.iter().filter(|_| !row.failed);
            wrong.extend(error.map(|e| format!("{name}: {e}")));
            if let Some(clip) = clip(&timeline, row, end.range, taken) {
                takes.push((row.row, clip));
                if taken.peak > 1.0 {
                    let by = 20.0 * taken.peak.log10();
                    wrong.push(format!("{name} is {by:.1} dB too loud: turn it down"));
                }
            } else if taken.len > 0 {
                wrong.push(format!("the take of {name} is in Media and not on its row"));
            } else {
                wrong.push(format!("nothing was recorded into {name}"));
                if let Err(e) = std::fs::remove_file(&taken.path) {
                    log::warn!("{}: {e}", taken.path.display());
                }
            }
        }
        self.media.refresh_assets(&self.project);
        let count = takes.len();
        let (changes, ids) = edit::recorded(&timeline, takes);
        if ids.len() < count {
            wrong.push("a take fits on no row, and is in Media".to_owned());
        }
        let mut notes = Vec::new();
        for id in &roll.notes {
            let Some(row) = self.doc.graph().get(*id).and_then(|n| n.notes()) else {
                continue;
            };
            let played = end.notes.iter().find(|(of, _)| of == id);
            let played = played.map(|(_, played)| played.clone()).unwrap_or_default();
            if played.is_empty() {
                wrong.push(format!("nothing was played into {}", row.name));
                continue;
            }
            let mut row = row.clone();
            row.put(played);
            notes.push((*id, row));
        }
        let count = ids.len() + notes.len();
        if count > 0 {
            let command = Command::Record {
                timeline: roll.timeline,
                changes: if ids.is_empty() { Vec::new() } else { changes },
                notes,
            };
            match self.apply(command) {
                Ok(()) => {
                    let desk = self.desks.entry(roll.timeline).or_default();
                    desk.selected = ids.into_iter().collect();
                    let rows = if count == 1 { "row" } else { "rows" };
                    self.media.set_status(format!("recorded {count} {rows}"));
                }
                Err(e) => wrong.push(format!("the takes are in Media and not on the rows: {e}")),
            }
        }
        if !wrong.is_empty() {
            self.fail(format!("record: {}", wrong.join("; ")));
        }
    }

    /// Whether this has to wait until what is being recorded is on its rows, which is stopped for it.
    pub(super) fn after_take(&mut self, pending: &Pending) -> bool {
        if !self.taking() {
            return false;
        }
        self.link.send(Msg::EndRoll);
        self.takes.then = Some(pending.clone());
        true
    }
}

/// The clip of a take: from the frame it was recorded from, over the frames there are of it. `None`
/// where there is not one whole.
fn clip(
    timeline: &Timeline,
    row: &Recorded,
    (mut start, to): (Frames, Option<Frames>),
    taken: &Taken,
) -> Option<Clip> {
    let fps = timeline.fps;
    let second = f64::from(RATE);
    let mut from = if row.live {
        taken.begins / second + f64::from(timeline.late) / 1000.0
    } else {
        0.0
    };
    while from < 0.0 {
        start += 1;
        from += fps.seconds(1);
    }
    let there = taken.len as f64 / second - from;
    let length = fps.frame(there.max(0.0));
    let length = to.map_or(length, |to| length.min(to - start));
    if length < 1 {
        return None;
    }
    let mut clip = Clip::new(ClipId(0), Source::Sound(row.file.clone()), start, length);
    clip.from = from;
    Some(clip)
}
