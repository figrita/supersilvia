// SPDX-License-Identifier: AGPL-3.0-or-later

//! The patch of the clips chosen, by its name: the one they go through, or the one they are.
//!
//! What is in it is seen and changed on its canvas, and nowhere here.

use super::super::{Drawn, View};
use super::clip::{Set, set};
use super::{Rows, Side};
use crate::graph::NodeId;
use crate::timeline::{Clip, ClipId, Source};
use crate::ui::canvas::OPTION_ROW_PITCH;
use eframe::egui::{Sense, Ui};
use std::collections::BTreeSet;

const PATCH: &str = "Patch";

pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    clips: &[&Clip],
    out: &mut Drawn,
) {
    let through = Set::of(clips, |clip| clip.source.is_patchable());
    let (of, band) = if through.is_empty() {
        let own = Set::of(clips, |clip| clip.source.output().is_some());
        let Some(patch) = own.same(Clip::patch).flatten() else {
            return;
        };
        let name = view.media.name(&Source::Output(patch));
        (own, rows.words(ui, PATCH, &name))
    } else {
        let band = Rows::band(ui, OPTION_ROW_PITCH);
        rows.label(ui, band, PATCH);
        list(ui, rows, side, view, &through, band, out);
        (through, band)
    };
    let Some(patch) = of.same(Clip::patch).flatten() else {
        return;
    };
    // Where a number has its keys, which this has none of.
    let past = Rows { end: 0.0, ..rows };
    let on = view.graph.get(patch).and_then(|n| n.workspaces.first());
    if let Some(on) = on
        && past.button(ui, band, "Open", "open the patch")
    {
        out.effects.navigate = Some((*on, patch));
    }
    let row = ui.interact(band, ui.id().with(PATCH), Sense::hover());
    if row.hovered()
        && let Some(said) = shared(others(view, patch, &of.ids), of.clips.len())
    {
        row.on_hover_text(said);
    }
}

/// Which patch they go through: none, one of the project's that takes a clip, or a new one, which
/// is made of one clip.
fn list(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    of: &Set<'_>,
    band: eframe::egui::Rect,
    out: &mut Drawn,
) {
    let now = of.same(|clip| clip.through);
    let mut patches = view.media.patches();
    // One that takes a clip no more is still the one it has.
    if let Some(Some(id)) = now
        && patches.iter().all(|(patch, _)| *patch != id)
    {
        patches.push((id, view.media.name(&Source::Output(id))));
    }
    let names = patches.iter().map(|(_, name)| name.as_str());
    let new = (of.clips.len() == 1).then_some("New patch");
    let choices: Vec<&str> = std::iter::once("None").chain(names).chain(new).collect();
    let chosen = now.and_then(|now| match now {
        None => Some(0),
        Some(id) => (patches.iter().position(|(patch, _)| *patch == id)).map(|at| at + 1),
    });
    let band = band.with_max_x(band.max.x - super::RIGHT - rows.end);
    let place = (band, band.width() * 0.6);
    match rows.list(ui, place, PATCH, side, &choices, chosen) {
        None => {}
        Some(0) => set(view, out, "Take patch off", &of.ids, |c| c.through = None),
        Some(at) => match patches.get(at - 1) {
            Some((patch, _)) => {
                let patch = Some(*patch);
                let put = |clip: &mut Clip| clip.through = patch;
                set(view, out, "Put patch on clip", &of.ids, put);
            }
            None => out.patch = of.clips.first().map(|clip| clip.id),
        },
    }
}

/// How many clips have this patch besides these, on every timeline.
fn others(view: &View<'_>, patch: NodeId, these: &BTreeSet<ClipId>) -> usize {
    let on = |(id, node): (NodeId, &crate::graph::Node)| {
        let clips = node.timeline().map(|t| t.clips()).into_iter().flatten();
        let here = |clip: &&Clip| id == view.node && these.contains(&clip.id);
        let theirs = clips.filter(|clip| clip.patch() == Some(patch) && !here(clip));
        theirs.count()
    };
    view.graph.iter().map(on).sum()
}

/// What a row of `these` clips says of the others that have their patch.
fn shared(others: usize, these: usize) -> Option<String> {
    let all = if others + these == 2 {
        "both"
    } else {
        "all of them"
    };
    match others {
        0 => None,
        1 => Some(format!(
            "Another clip has this patch too. A change in it changes {all}."
        )),
        n => Some(format!(
            "{n} other clips have this patch too. A change in it changes {all}."
        )),
    }
}
