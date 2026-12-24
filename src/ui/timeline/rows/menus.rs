// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows' right-click menus.

use super::super::{crossings, speeds, voice};
use super::acts::Acts;
use super::{Named, Rename};
use super::{beats, keys};
use crate::timeline::curve::Ease;
use crate::timeline::edit::{are_off, closing, dips, ending, freezing, from_on};
use crate::timeline::{Clip, ClipId, End, Frames, Mark, Row, RowId, RowKind, Timeline};
use crate::ui::icon;
use crate::ui::menu::{self, keys as shared, said};
use crate::ui::timeline::{CaptionFile, On};
use eframe::egui::{KeyboardShortcut, Popup, PopupCloseBehavior, RadioButton, Response, Ui};
use std::collections::BTreeSet;

/// What the menu over the rows was opened on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Clip(ClipId),
    /// A clip's keys on one frame of it.
    Key(ClipId, Frames),
    /// No clip: the frame and the row that were there, and what kind of row belongs there.
    Empty(Frames, Option<RowId>, RowKind),
}

/// Every clip from a place on, on every row.
const FROM_HERE: &str = "Select from here on";

/// One entry. True when it was chosen.
fn entry(ui: &mut Ui, label: &str, key: Option<&KeyboardShortcut>, enabled: bool) -> bool {
    let key = key.map(|key| said(ui.ctx(), key));
    menu::row(ui, label, key, enabled).clicked()
}

fn radio(ui: &mut Ui, label: &str, on: bool, enabled: bool) -> bool {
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
        if entry(ui, label, Some(key), open && !acts.trimmed(end).is_empty()) {
            acts.trim(end);
        }
    }
    if entry(ui, "Duplicate", Some(&shared::DUPLICATE), copies) {
        acts.duplicate();
    }
    if entry(ui, "Copy", Some(&shared::COPY), true) {
        let ctx = ui.ctx().clone();
        acts.copy(&ctx);
    }
    let dresses = open && acts.dresses();
    if entry(ui, menu::DRESS, Some(&keys::DRESS), dresses) {
        acts.dress();
    }
    if entry(ui, "Delete", Some(&shared::DELETE), open) {
        acts.delete();
    }
    let other = menu::delete_other(acts.desk.rippling());
    if entry(ui, other, Some(&keys::DELETE_OTHER), open) {
        acts.delete_other();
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
    beat(ui, acts, &selected);
    transition(ui, acts, &selected);
    let faded = chosen().any(|c| c.fade != (0, 0));
    if entry(ui, "Reset fades", None, open && faded) {
        acts.reset_fades();
    }
    sound(ui, acts);
    patch(ui, acts, clip);
}

/// The volume of a selection's sounds, by how loud they are.
fn sound(ui: &mut Ui, acts: &mut Acts<'_, '_>) {
    let sounds = acts.sounds();
    if sounds.is_empty() {
        return;
    }
    ui.add_enabled_ui(acts.open(), |ui| {
        icon::submenu_button(ui, "Volume", |ui| {
            if entry(ui, "Normalize", None, true) {
                acts.level();
            }
            let dips = dips(acts.view.timeline, &sounds);
            if entry(ui, "Dip under other sounds", None, dips) {
                acts.dip();
            }
        });
    });
    if entry(ui, "Cut out the pauses", None, acts.open()) {
        acts.cut_pauses();
    }
    let long = !ending(acts.view.timeline, &sounds).is_empty();
    if long && entry(ui, "End with the pictures", None, acts.open()) {
        acts.end_with_pictures();
    }
}

/// The pictures of a selection cut to the beats of the music.
fn beat(ui: &mut Ui, acts: &mut Acts<'_, '_>, selected: &BTreeSet<ClipId>) {
    let (timeline, media) = (acts.view.timeline, acts.view.media);
    let pictures = timeline.outward(RowKind::Picture);
    let mut clips = pictures.iter().flat_map(|row| &row.clips);
    let why = if !clips.any(|c| selected.contains(&c.id)) {
        Some("Select the pictures to cut.")
    } else if beats::all(timeline, media).len() < 2 {
        Some("There is no music with a beat on this timeline.")
    } else {
        None
    };
    ui.add_enabled_ui(acts.open() && why.is_none(), |ui| {
        let offered = icon::submenu_button(ui, "Cut to the beat", |ui| {
            for (label, each) in [
                ("Every beat", 1),
                ("Every 2 beats", 2),
                ("Every 4 beats", 4),
                ("Every 8 beats", 8),
            ] {
                if entry(ui, label, None, true) {
                    acts.cut_to_beats(each);
                }
            }
        });
        if let Some(why) = why {
            offered.response.on_disabled_hover_text(why);
        }
    });
}

/// How the pictures of a selection come in from the ones they meet.
fn transition(ui: &mut Ui, acts: &mut Acts<'_, '_>, selected: &BTreeSet<ClipId>) {
    let timeline = acts.view.timeline;
    let on = crossings::Meeting::on(timeline);
    let meeting = |c: &&Clip| {
        let picture = c.source.kind() == RowKind::Picture;
        picture && selected.contains(&c.id) && on.over(c).is_some()
    };
    let meeting: Vec<&Clip> = timeline.clips().filter(meeting).collect();
    ui.add_enabled_ui(acts.open() && !meeting.is_empty(), |ui| {
        let offered = icon::submenu_button(ui, "Transition", |ui| {
            for (label, way) in crossings::ways() {
                let now = |c: &&Clip| on.way(c) == way;
                if radio(ui, label, meeting.iter().all(now), true) {
                    acts.enter(&meeting.iter().map(|c| c.id).collect(), way);
                    ui.close();
                }
            }
        });
        if meeting.is_empty() {
            let why = "It is for a picture that meets the one before it.";
            offered.response.on_disabled_hover_text(why);
        }
    });
}

/// The patch a clip is, or is shown through, or the one that could be made of it.
fn patch(ui: &mut Ui, acts: &mut Acts<'_, '_>, clip: &Clip) {
    let open = acts.open() && !acts.view.timeline.is_locked(clip.id);
    let there = |id| acts.view.graph.get(id).is_some();
    if acts.view.chains.takes(clip) {
        ui.separator();
        if entry(ui, "Add an effect…", None, open) {
            let on = On::Clips(acts.desk.selected.clone());
            acts.desk.add_effect(ui.ctx(), on);
        }
    }
    if let Some(id) = clip.through {
        if entry(ui, "Open its patch", None, there(id)) {
            acts.open_patch(clip);
        }
        let timeline = acts.view.timeline;
        let chosen = timeline
            .clips()
            .filter(|c| acts.desk.selected.contains(&c.id));
        let several = chosen.filter(|c| c.through.is_some()).count() > 1;
        let off = if several {
            "Take their patches off"
        } else {
            "Take its patch off"
        };
        if entry(ui, off, None, open) {
            acts.take_patch_off();
        }
    } else if let Some(id) = clip.source.output() {
        if !acts.view.chains.takes(clip) {
            ui.separator();
        }
        if entry(ui, "Open patch", None, there(id)) {
            acts.open_patch(clip);
        }
    } else if clip.source.is_patchable() && entry(ui, "Make a patch of it", None, open) {
        acts.make_patch(clip.id);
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
    ui.separator();
    for ease in Ease::ALL {
        let on = eases.iter().all(|e| *e == ease);
        if radio(ui, ease.label(), on, open) {
            acts.ease(id, at, ease);
            ui.close();
        }
    }
}

fn empty(ui: &mut Ui, acts: &mut Acts<'_, '_>, at: Frames, (row, kind): (Option<RowId>, RowKind)) {
    let open = acts.open();
    // Grey as well where what is after it has no room to come any nearer.
    let closes = row.filter(|row| !closing(acts.view.timeline, *row, at).is_empty());
    if entry(ui, "Close this gap", None, open && closes.is_some())
        && let Some(row) = closes
    {
        acts.close_gap(row, at);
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
    if entry(ui, "Add color", None, open) {
        acts.add_color();
    }
    if entry(ui, "Captions from a file…", None, open) {
        acts.out.captions = Some(CaptionFile::Read);
    }
    if kind == RowKind::Sound {
        ui.add_enabled_ui(open, |ui| {
            let stays = PopupCloseBehavior::CloseOnClickOutside;
            icon::submenu(ui, "Record a voice", stays, |ui| {
                voice::menu(ui, acts.view, acts.out);
            });
        });
    }
    let below = "Add an effect to what is below…";
    if kind == RowKind::Picture && entry(ui, below, None, open) {
        let on = On::Beneath { clicked: row, at };
        acts.desk.add_effect(ui.ctx(), on);
    }
    if entry(ui, "Add row", None, open) {
        acts.add_row_out(kind);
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
        // One of each kind stays, to put the next clip on.
        let goes = same.len() > 1 && !row.locked;
        if entry(ui, "Remove row", None, open && goes) {
            acts.remove_row(row.id);
        }
    });
}

pub(super) fn mark(response: &Response, mark: &Mark, acts: &mut Acts<'_, '_>) {
    Popup::context_menu(response).show(|ui| {
        ui.set_min_width(140.0);
        let open = acts.open();
        if entry(ui, "Rename", None, open) {
            let rename = Rename::new(Named::Mark(mark.at), mark.name.clone());
            acts.desk.rows.rename = Some(rename);
        }
        if entry(ui, "Delete", None, open) {
            acts.mark(mark.at);
        }
    });
}

/// The ruler's: what is put on it, at the playhead, since that is what a hand has just set.
pub(super) fn ruler(response: &Response, acts: &mut Acts<'_, '_>) {
    Popup::context_menu(response).show(|ui| {
        ui.set_min_width(190.0);
        let (open, head) = (acts.open(), acts.head());
        if entry(ui, "Mark at playhead", Some(&keys::MARK), open) {
            acts.mark(head);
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
    });
}
