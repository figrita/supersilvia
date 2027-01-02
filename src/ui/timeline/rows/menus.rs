// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows' right-click menus.

use super::super::{crossings, speeds};
use super::acts::Acts;
use super::verbs::Verb;
use super::{Named, Rename, inputs, keys, rolls};
use crate::graph::NodeId;
use crate::timeline::curve::Ease;
use crate::timeline::edit::{Change, Edit, are_off, closing, ending, freezing, from_on};
use crate::timeline::hits::Hits;
use crate::timeline::notes::OCTAVE;
use crate::timeline::{ClipId, End, Frames, Row, RowId, RowKind, Source, Timeline};
use crate::ui::icon;
use crate::ui::menu::{self, keys as shared, said};
use crate::ui::timeline::{CaptionFile, Clipboard, Find};
use eframe::egui::{Checkbox, KeyboardShortcut, Popup, RadioButton, Response, Ui};

/// What the menu over the rows was opened on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Clip(ClipId),
    /// A clip's keys on one frame of it.
    Key(ClipId, Frames),
    /// A row that is a node.
    Node(NodeId),
    /// An automation row's key on this frame.
    Number(NodeId, Frames),
    /// An event row's event, by its number.
    Hit(NodeId, u32),
    /// A row of notes, and whether a note of it was there.
    Notes(NodeId, bool),
    /// No clip: the frame and the row that were there, and what kind of row belongs there.
    Empty(Frames, Option<RowId>, RowKind),
}

/// Every clip from a place on, on every row.
const FROM_HERE: &str = "Select from here on";

/// One entry. True when it was chosen.
pub(super) fn entry(
    ui: &mut Ui,
    label: &str,
    key: Option<&KeyboardShortcut>,
    enabled: bool,
) -> bool {
    let key = key.map(|key| said(ui.ctx(), key));
    menu::row(ui, label, key, enabled).clicked()
}

pub(super) fn radio(ui: &mut Ui, label: &str, on: bool, enabled: bool) -> bool {
    let button = ui.add_enabled(enabled, RadioButton::new(on, label));
    crate::ui::pointing(&button);
    button.clicked()
}

/// The menu over the rows, on what was under the pointer when it opened.
pub(super) fn rows(lanes: &Response, acts: &mut Acts<'_, '_>) {
    let Some(target) = acts.desk.rows.menu else {
        return;
    };
    Popup::context_menu(lanes).show(|ui| {
        ui.set_min_width(190.0);
        match target {
            Target::Clip(id) => clip(ui, acts, id),
            Target::Key(id, at) => key(ui, acts, id, at),
            Target::Number(id, at) => automation_key(ui, acts, id, at),
            Target::Hit(id, number) => hit(ui, acts, id, number),
            Target::Notes(id, note) => notes(ui, acts, id, note),
            Target::Node(id) => of_node(ui, acts, id),
            Target::Empty(at, row, kind) => empty(ui, acts, at, (row, kind)),
        }
    });
}

fn clip(ui: &mut Ui, acts: &mut Acts<'_, '_>, id: ClipId) {
    let timeline = acts.view.timeline;
    let Some(clip) = timeline.clip(id) else {
        ui.close();
        return;
    };
    // What is on a locked row can be copied, and nothing else is done to it.
    let selected = acts.free();
    let copies = acts.open();
    let open = copies && !selected.is_empty();
    let chosen = || timeline.clips().filter(|c| selected.contains(&c.id));
    let head = acts.head();
    let cuts = chosen().any(|c| c.start < head && head < c.end());
    if entry(ui, "Cut at playhead", Some(&keys::CUT), open && cuts) {
        acts.cut();
    }
    for (label, key, end) in [
        ("Trim start to playhead", &keys::TRIM_START, End::Start),
        ("Trim end to playhead", &keys::TRIM_END, End::Finish),
    ] {
        let trims = !acts.trimmed(end).is_empty();
        if entry(ui, label, Some(key), open && trims) {
            acts.trim(end);
        }
    }
    let lanes = || acts.view.graph.hits_of(acts.view.node);
    let splits = |row: &Hits| !acts.split_places(row).is_empty();
    let some = open && lanes().any(|(_, row)| splits(row));
    let mut at = None;
    ui.add_enabled_ui(some, |ui| {
        icon::submenu_button(ui, "Split at events", |ui| {
            for (_, row) in lanes() {
                if entry(ui, &row.name, None, splits(row)) {
                    at = Some(row);
                }
            }
        });
    });
    if let Some(row) = at {
        acts.split_at(row);
    }
    if entry(ui, "Duplicate", Some(&shared::DUPLICATE), copies) {
        acts.duplicate();
    }
    if entry(ui, "Copy", Some(&shared::COPY), true) {
        let ctx = ui.ctx().clone();
        acts.copy(&ctx);
    }
    if entry(ui, "Delete", Some(&shared::DELETE), open) {
        acts.delete();
    }
    if entry(ui, FROM_HERE, None, true) {
        acts.select_from(clip.start);
    }
    ui.separator();
    // Linked is all of one link, and nothing beside it.
    let all = timeline.with_links(&acts.desk.selected);
    let mut all = timeline.clips().filter(|c| all.contains(&c.id));
    if all.all(|c| c.link.is_some() && c.link == clip.link) {
        if entry(ui, "Unlink", None, open) {
            acts.unlink();
        }
    } else if entry(ui, "Link", None, open && selected.len() > 1) {
        acts.link();
    }
    let off = if !selected.is_empty() && are_off(timeline, &selected) {
        "Turn on"
    } else {
        "Turn off"
    };
    if entry(ui, off, Some(&keys::OFF), open) {
        acts.turn_off();
    }
    ui.separator();
    let timed = chosen().any(|c| c.source.is_timed());
    ui.add_enabled_ui(open && timed, |ui| {
        icon::submenu_button(ui, "Speed", |ui| {
            for (speed, _) in speeds::OFFERED {
                if radio(ui, &speeds::times(speed), speeds::is_at(clip, speed), true) {
                    acts.speed(speed);
                    ui.close();
                }
            }
        });
    });
    let running = chosen().any(|c| c.source.is_timed() && c.speed != 0.0);
    if entry(ui, "Reverse", None, open && running) {
        acts.reverse();
    }
    let freezes = freezing(timeline, id, head).is_some();
    if entry(ui, "Freeze frame", None, open && freezes) {
        acts.freeze(id);
    }
    let meeting = crossings::Meeting::on(timeline);
    let cuts = meeting.of(timeline, &selected);
    let cross = if !cuts.is_empty() && meeting.all_cross(timeline, &cuts) {
        "Take the cross-fade off"
    } else {
        "Cross-fade"
    };
    if entry(ui, cross, Some(&keys::CROSS), open && !cuts.is_empty()) {
        acts.cross();
    }
    let faded = chosen().any(|c| c.fade != (0, 0));
    if entry(ui, "Reset fades", None, open && faded) {
        acts.reset_fades();
    }
    let long = !ending(timeline, &acts.sounds()).is_empty();
    if long && entry(ui, "End with the pictures", None, open) {
        acts.end_with_pictures();
    }
    if matches!(clip.source, Source::Video(_) | Source::Sound(_)) {
        ui.separator();
        ui.add_enabled_ui(Find::ALL.iter().any(|what| acts.finds(clip, *what)), |ui| {
            icon::submenu_button(ui, "Find", |ui| {
                for what in Find::ALL {
                    if entry(ui, what.label(), None, acts.finds(clip, what)) {
                        acts.out.find = Some((id, what));
                    }
                }
            });
        });
    }
    if let Some(patch) = clip.source.patch() {
        ui.separator();
        let there = acts.view.graph.get(patch).is_some();
        if entry(ui, "Open patch", None, there) {
            acts.open_patch(clip);
        }
        let changes = there && acts.open() && !timeline.is_locked(id);
        if entry(ui, "Duplicate patch for this clip", None, changes) {
            acts.out.duplicate = Some(id);
        }
    }
}

fn key(ui: &mut Ui, acts: &mut Acts<'_, '_>, id: ClipId, at: Frames) {
    let open = acts.open();
    let keys = acts.view.timeline.clip(id).map(|clip| {
        let curves = clip.curves.values();
        curves.filter_map(|c| c.key(at)).map(|k| k.ease).collect()
    });
    let eases: Vec<Ease> = keys.unwrap_or_default();
    if eases.is_empty() {
        ui.close();
        return;
    }
    if entry(ui, "Delete key", None, open) {
        acts.unkey(id, at);
    }
    if let Some(ease) = pick_ease(ui, &eases, open) {
        acts.ease(id, at, ease);
    }
}

/// The ways to leave the keys that are left as `eases`, and the one chosen.
fn pick_ease(ui: &mut Ui, eases: &[Ease], open: bool) -> Option<Ease> {
    ui.separator();
    let mut picked = None;
    for ease in Ease::ALL {
        let on = eases.iter().all(|e| *e == ease);
        if radio(ui, ease.label(), on, open) {
            picked = Some(ease);
            ui.close();
        }
    }
    picked
}

fn automation_key(ui: &mut Ui, acts: &mut Acts<'_, '_>, id: NodeId, at: Frames) {
    let row = acts.view.graph.get(id).and_then(|n| n.automation());
    let Some((mut row, key)) = row.and_then(|row| Some((row.clone(), *row.keys.key(at)?))) else {
        ui.close();
        return;
    };
    let (open, last) = (acts.open(), row.keys.keys().len() == 1);
    if entry(ui, "Delete key", None, open && !last) {
        row.keys.take(at);
        acts.automate(id, row);
    } else if let Some(ease) = pick_ease(ui, &[key.ease], open) {
        row.keys.ease(at, ease);
        acts.automate(id, row);
    }
}

fn hit(ui: &mut Ui, acts: &mut Acts<'_, '_>, id: NodeId, number: u32) {
    let row = acts.view.graph.get(id).and_then(|n| n.hits());
    let Some((row, hit)) = row.and_then(|row| Some((row, row.numbered(number)?))) else {
        ui.close();
        return;
    };
    let open = acts.open();
    if entry(ui, "Go to event", None, open) {
        acts.seek(acts.view.timeline.fps.frame(hit.at));
    }
    if entry(ui, "Rename event", None, open) {
        let rename = Rename::new(Named::Hit(id, number), hit.name.clone());
        acts.desk.rows.rename = Some(rename);
    }
    if entry(ui, "Delete event", None, open) {
        let mut row = row.clone();
        row.take(hit.at);
        acts.strike(id, row);
    }
}

/// Of the notes that are chosen, or of the row where there is no note.
fn notes(ui: &mut Ui, acts: &mut Acts<'_, '_>, id: NodeId, note: bool) {
    let (open, ctx) = (acts.open(), ui.ctx().clone());
    if note {
        for (label, key, verb, changes) in [
            ("Duplicate", &shared::DUPLICATE, Verb::Duplicate, true),
            ("Copy", &shared::COPY, Verb::Copy, false),
            ("Delete", &shared::DELETE, Verb::Delete, true),
        ] {
            if entry(ui, label, Some(key), open || !changes) {
                acts.verb_on_notes(&ctx, verb);
            }
        }
        ui.separator();
        for (label, keys) in [("An octave up", OCTAVE), ("An octave down", -OCTAVE)] {
            if entry(ui, label, None, open) {
                acts.nudge_notes(rolls::Ask::Up(keys));
            }
        }
        return;
    }
    let some = matches!(acts.view.clipboard, Clipboard::Notes(_));
    if entry(ui, "Paste notes", Some(&shared::PASTE), open && some) {
        acts.verb_on_notes(&ctx, Verb::Paste);
    }
    if entry(ui, "Select all notes", Some(&shared::SELECT_ALL), true) {
        acts.verb_on_notes(&ctx, Verb::SelectAll);
    }
    ui.separator();
    of_node(ui, acts, id);
}

fn of_node(ui: &mut Ui, acts: &mut Acts<'_, '_>, id: NodeId) {
    let open = acts.open();
    let Some(name) = acts.view.graph.get(id).and_then(|n| n.row_name()) else {
        ui.close();
        return;
    };
    if entry(ui, "Rename", None, open) {
        acts.desk.rows.rename = Some(Rename::new(Named::Node(id), name.to_owned()));
    }
    if entry(ui, "Remove row", None, open) {
        acts.remove_node(id);
    }
}

/// The menu of a row that is a node, on its name.
pub(super) fn node_row(response: &Response, id: NodeId, acts: &mut Acts<'_, '_>) {
    Popup::context_menu(response).show(|ui| {
        ui.set_min_width(140.0);
        of_node(ui, acts, id);
    });
}

fn empty(ui: &mut Ui, acts: &mut Acts<'_, '_>, at: Frames, (row, kind): (Option<RowId>, RowKind)) {
    let open = acts.open();
    let closed = row.map(|row| closing(acts.view.timeline, row, at));
    let closed = closed.filter(|changes| open && !changes.is_empty());
    let chosen = entry(ui, "Close this gap", None, closed.is_some());
    if let Some(changes) = closed.filter(|_| chosen) {
        acts.edit(Edit::new("Close gap", changes));
    }
    ui.separator();
    let some = acts.copied();
    if entry(ui, "Paste", Some(&shared::PASTE), open && some) {
        acts.paste(at);
    }
    if entry(ui, "Add text", Some(&keys::TEXT), open) {
        acts.add_text();
    }
    if entry(ui, "Add a line of captions", Some(&keys::LINE), open) {
        acts.add_line();
    }
    if entry(ui, "Captions from a file…", None, open) {
        acts.out.captions = Some(CaptionFile::Read);
    }
    let covers = kind == RowKind::Picture && acts.covers(row, at);
    if entry(ui, "Add patch of the layers under", None, open && covers) {
        acts.out.cover = Some((row, at));
    }
    if entry(ui, "Add row", None, open) {
        acts.add_row_out(kind);
    }
    if entry(ui, "Add event row", None, open) {
        acts.add_event_row();
    }
    if entry(ui, "Add note row", None, open) {
        acts.add_note_row();
    }
    let some = !from_on(acts.view.timeline, at).is_empty();
    if entry(ui, FROM_HERE, None, some) {
        acts.select_from(at);
    }
    ui.separator();
    if entry(ui, "Fit", Some(&keys::FIT), true) {
        acts.desk.zoom(menu::Zoom::Actual);
    }
}

/// A row's own menu, on its name.
pub(super) fn row(response: &Response, row: &Row, acts: &mut Acts<'_, '_>) {
    Popup::context_menu(response).show(|ui| {
        ui.set_min_width(160.0);
        let open = acts.open();
        let timeline: &Timeline = acts.view.timeline;
        let of = timeline.rows.iter().enumerate();
        let same: Vec<usize> = of
            .filter(|(_, r)| r.kind == row.kind)
            .map(|(i, _)| i)
            .collect();
        let here = timeline.rows.iter().position(|r| r.id == row.id);
        let here = here.unwrap_or(0);
        if entry(ui, "Rename", None, open) {
            let name = timeline.row_name(row.id);
            acts.desk.rows.rename = Some(Rename::new(Named::Row(row.id), name));
        }
        ui.separator();
        if row.kind == RowKind::Sound {
            inputs::entries(ui, acts, row);
            ui.separator();
        }
        if entry(ui, "Add row above", None, open) {
            acts.add_row(row.id, false);
        }
        if entry(ui, "Add row below", None, open) {
            acts.add_row(row.id, true);
        }
        ui.separator();
        if entry(ui, "Move up", None, open && same.first() != Some(&here)) {
            acts.move_row(row.id, here.saturating_sub(1));
        }
        if entry(ui, "Move down", None, open && same.last() != Some(&here)) {
            acts.move_row(row.id, here + 1);
        }
        ui.separator();
        // The last of them too: a clip that is put down where there is no row for it brings one.
        if entry(ui, "Remove row", None, open && !row.locked) {
            acts.remove_row(row.id);
        }
    });
}

/// The ruler's: what is put on it, at the playhead, since that is what a hand has just set.
pub(super) fn ruler(response: &Response, acts: &mut Acts<'_, '_>) {
    Popup::context_menu(response).show(|ui| {
        ui.set_min_width(190.0);
        let (open, head) = (acts.open(), acts.head());
        if entry(ui, "Event at playhead", Some(&keys::MARK), open) {
            acts.mark();
        }
        ui.separator();
        if entry(ui, "Range from playhead", Some(&keys::FROM), open) {
            acts.range_from(head);
        }
        if entry(ui, "Range to playhead", Some(&keys::TO), open) {
            acts.range_to(head);
        }
        let some = acts.view.timeline.range.is_some();
        if entry(ui, "Clear range", None, open && some) {
            acts.range(None);
        }
        ui.separator();
        let mut on = acts.view.timeline.on_open;
        let tick = ui.add_enabled(open, Checkbox::new(&mut on, "Play on open"));
        crate::ui::pointing(&tick);
        if tick.clicked() {
            acts.edit(Edit::new("Play on open", vec![Change::OnOpen(on)]));
            ui.close();
        }
    });
}
