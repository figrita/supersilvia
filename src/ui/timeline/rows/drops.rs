// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is carried over the rows: a file or a patch from the project, and files from outside.
//!
//! Things of the project's are drawn as the clips they would be, one after another where they would
//! go, from the same [`edit::placing`] that puts them there. One that is not measured yet is drawn
//! as long as a still, and all of them are put down by the app once it has been
//! ([`Drawn::landed`](crate::ui::timeline::Drawn::landed)). Files from outside are not known yet, so
//! theirs is the place alone: a line on the frame, on the row. Rippling, what is after them is drawn where it is
//! pushed to, with a line at the cut they go in at.
//!
//! With `Alt` held a file is for the clip it is over, which plays it instead and says so. A color
//! look is no clip, and is always for the one it is over.

use super::acts::Acts;
use super::clips::{self, Spot};
use super::lay::{LEAST, Lay};
use crate::timeline::edit::{self, Edit};
use crate::timeline::{Clip, ClipId, Frames, RowKind, Shape, Source, Timeline};
use crate::ui::maininput::Carried;
use crate::ui::theme;
use crate::ui::timeline::{LetGo, View, carried, in_hand, put_down, source_of};
use crate::video::look::Kind;
use eframe::egui::{CursorIcon, DragAndDrop, Pos2, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use std::collections::BTreeSet;

/// Clips in the hand over the rows.
pub(super) struct Over {
    pub then: Timeline,
    pub ghosts: BTreeSet<ClipId>,
    pub caught: Option<Frames>,
    /// The clip it would go on, where it is no clip of its own.
    pub onto: Option<Onto>,
}

/// A clip that would take what is held over it, and what that does.
pub(super) struct Onto {
    clip: ClipId,
    says: &'static str,
}

impl Onto {
    fn replacing(clip: ClipId) -> Self {
        let says = "Replace";
        Self { clip, says }
    }

    fn look(clip: ClipId) -> Self {
        let says = "Color Look";
        Self { clip, says }
    }
}

/// The pointer, where nothing floats over the rows there.
fn pointer(ui: &Ui, lay: &Lay) -> Option<Pos2> {
    let at = ui.input(|i| i.pointer.latest_pos())?;
    ui.rect_contains_pointer(lay.lanes).then_some(at)
}

/// The frame a drop at `at` begins on. The first on a timeline is what it begins with, wherever in
/// the empty rows it is let go.
fn begins(lay: &Lay, timeline: &Timeline, at: Pos2) -> Frames {
    if timeline.clips().next().is_none() {
        return 0;
    }
    lay.nearest(at.x)
}

/// How far these edges of what is held go to catch on what is there, and where that is. `Shift`
/// keeps them where the hand is.
fn caught(ui: &Ui, lay: &Lay, acts: &Acts<'_, '_>, edges: &[Frames]) -> (Frames, Option<Frames>) {
    if !acts.desk.catching || ui.input(|i| i.modifiers.shift) {
        return (0, None);
    }
    let (timeline, none) = (acts.view.timeline, BTreeSet::new());
    let on = edit::catches(timeline, &none, acts.head());
    let beats = super::beats::catching(lay, timeline, &none, acts.view.media);
    super::beats::caught(edges, 0, &on, &beats, lay.reach(LEAST * 0.5))
}

/// What is carried from inside the project: drawn while it is, and put down on the release.
pub(super) fn inside(ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>) -> Option<Over> {
    if let Some(over) = look_inside(ui, lay, acts) {
        return Some(over);
    }
    let media = carried(ui.ctx(), acts.view.media)?;
    let at = pointer(ui, lay).filter(|_| acts.open())?;
    // One of them can be for a clip that is there.
    if let [(source, known)] = &media[..] {
        if let Some(over) = onto_clip(ui, lay, acts, source, at) {
            return Some(over);
        }
        if let Some(clip) = replaced(ui, lay, acts.view.timeline, source, at) {
            return Some(replace(ui, acts, (source, *known), clip));
        }
    }
    let timeline = acts.view.timeline;
    let level = lay.level(media.first()?.0.kind(), at.y);
    let known = media.iter().all(|(_, shape)| shape.is_some());
    let media = media.into_iter();
    let media = media.map(|(source, shape)| (source, shape.unwrap_or_default()));
    let media: Vec<_> = media.collect();
    let rippling = acts.desk.rippling();
    let place = |at: Frames| {
        if rippling {
            edit::ripple::placing(timeline, &media, at, level)
        } else {
            edit::placing(timeline, &media, at, level)
        }
    };
    let frame = begins(lay, timeline, at);
    // How long they come to is known once they are placed, so they are, and then caught.
    let (changes, ids) = place(frame);
    let then = timeline.apply(&changes).ok()?;
    let clips = || ids.iter().filter_map(|id| then.clip(*id));
    let end = clips().map(Clip::end).max()?;
    let long = end - clips().map(|c| c.start).min()?;
    // From where the hand is, which may not be where it goes from there. Its end pushes what it
    // meets, so that is nothing to catch on.
    let edges = [frame, frame + long];
    let edges = if rippling { &edges[..1] } else { &edges };
    let (by, caught) = caught(ui, lay, acts, edges);
    let frame = (frame + by).max(0);
    let (changes, ids) = place(frame);
    let then = timeline.apply(&changes).ok()?;
    let cut = then.clip(*ids.first()?)?.start;
    let ghosts: BTreeSet<ClipId> = ids.into_iter().collect();
    let landed = then.clips().filter(|c| ghosts.contains(&c.id));
    let real = landed.into_iter().flat_map(|c| [c.start, c.end()]);
    let real: BTreeSet<Frames> = real.collect();
    let caught = if rippling {
        Some(cut)
    } else {
        caught.filter(|at| real.contains(at))
    };
    if ui.input(|i| i.pointer.any_released()) {
        let held = in_hand(ui.ctx(), acts.view.media);
        put_down(ui.ctx());
        if known {
            let edit = Edit::new(edit::adding(media.len()), changes);
            acts.out.edit(acts.view.node, edit);
            acts.desk.selected.clone_from(&ghosts);
        } else {
            acts.out.landed = held.map(|held| (held, LetGo::At(frame, level)));
        }
    }
    Some(Over {
        then,
        ghosts,
        caught,
        onto: None,
    })
}

fn is_look(file: &str) -> bool {
    Kind::of(file) == Kind::Look
}

/// The clip a look held here would go on: any that can have an effect and is on no locked row.
fn looked(lay: &Lay, view: &View<'_>, at: Pos2) -> Option<ClipId> {
    let clip = lay.clip_at(view.timeline, at)?;
    let takes = view.chains.takes(clip) && !view.timeline.is_locked(clip.id);
    takes.then_some(clip.id)
}

/// A look of the project's, over the rows.
fn look_inside(ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>) -> Option<Over> {
    let held = DragAndDrop::payload::<Carried>(ui.ctx())?;
    let [(file, _)] = &held.0[..] else {
        return None;
    };
    let at = pointer(ui, lay).filter(|_| is_look(file) && acts.open())?;
    let clip = looked(lay, acts.view, at);
    if clip.is_none() {
        ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
    }
    if ui.input(|i| i.pointer.any_released()) {
        put_down(ui.ctx());
        acts.out.given = clip.map(|clip| (clip, file.clone()));
    }
    Some(Over {
        then: Timeline::clone(acts.view.timeline),
        ghosts: BTreeSet::new(),
        caught: None,
        onto: clip.map(Onto::look),
    })
}

/// The clip a file held here is for, with `Alt` held: one on a row that takes it.
fn replaced(ui: &Ui, lay: &Lay, timeline: &Timeline, source: &Source, at: Pos2) -> Option<ClipId> {
    if source.asset().is_none() || !ui.input(|i| i.modifiers.alt) {
        return None;
    }
    let clip = lay.clip_at(timeline, at)?;
    let (row, _) = timeline.find(clip.id)?;
    row.takes(source).then_some(clip.id)
}

/// A file held on a clip that is to play it. One that is no change there, or is too short for the
/// transition the clip is in, is not taken.
fn replace(
    ui: &Ui,
    acts: &mut Acts<'_, '_>,
    (source, known): (&Source, Option<Shape>),
    clip: ClipId,
) -> Over {
    let timeline = acts.view.timeline;
    let shape = known.unwrap_or_default();
    let changes = if acts.desk.rippling() {
        edit::ripple::replacing(timeline, clip, source, shape)
    } else {
        edit::replacing(timeline, clip, source, shape)
    };
    let then = timeline.apply(&changes);
    let fits = !changes.is_empty();
    if !fits {
        ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
    }
    let ghosts: BTreeSet<ClipId> = fits.then_some(clip).into_iter().collect();
    if ui.input(|i| i.pointer.any_released()) {
        put_down(ui.ctx());
        if known.is_none() {
            acts.out.landed = Some((vec![(source.clone(), None)], LetGo::On(clip)));
        } else {
            if fits {
                acts.desk.selected.clone_from(&ghosts);
            }
            let edit = Edit::new("Replace clip", changes);
            acts.out.edit(acts.view.node, edit);
        }
    }
    Over {
        then: then.unwrap_or_else(|_| Timeline::clone(timeline)),
        onto: fits.then(|| Onto::replacing(clip)),
        ghosts,
        caught: None,
    }
}

/// Mark the clip that would take what is held over it, and say what that does by the hand.
pub(super) fn says(ui: &Ui, lay: &Lay, view: &View<'_>, timeline: &Timeline, onto: &Onto) {
    let Some((row, clip)) = timeline.find(onto.clip) else {
        return;
    };
    let Some(lane) = lay.rows.iter().find(|l| l.id == row.id) else {
        return;
    };
    let theme = view.theme;
    let painter = ui.painter().with_clip_rect(lay.lanes);
    let rect = lay.clip(lane, clip);
    painter.rect(
        rect,
        theme::RADIUS_SM,
        theme.primary().gamma_multiply(0.2),
        Stroke::new(1.5, theme.primary()),
        StrokeKind::Inside,
    );
    if let Some(at) = pointer(ui, lay) {
        super::pill(ui, lay, theme, at, onto.says);
    }
}

/// A patch with a clip in it, held on one that can be shown through it: it goes on that clip and
/// is no clip of its own. At a clip's ends it is one, between that clip and the next.
fn onto_clip(
    ui: &Ui,
    lay: &Lay,
    acts: &mut Acts<'_, '_>,
    source: &Source,
    at: Pos2,
) -> Option<Over> {
    let timeline = acts.view.timeline;
    let patch = source.output()?;
    let spot = clips::spot(lay, timeline, &BTreeSet::new(), at)?;
    if matches!(spot, Spot::End(..)) || !acts.view.graph.takes_a_clip(patch) {
        return None;
    }
    let clip = timeline.clip(spot.clip())?;
    if !clip.source.is_patchable() || timeline.is_locked(clip.id) {
        return None;
    }
    let on = BTreeSet::from([clip.id]);
    let changes = edit::setting(timeline, &on, |clip| clip.through = Some(patch));
    let then = timeline.apply(&changes).ok()?;
    if ui.input(|i| i.pointer.any_released()) {
        put_down(ui.ctx());
        let edit = Edit::new("Put patch on clip", changes);
        acts.out.edit(acts.view.node, edit);
        acts.desk.selected.clone_from(&on);
    }
    Some(Over {
        then,
        ghosts: on,
        caught: None,
        onto: None,
    })
}

/// Files from outside the window: said where they would land, and handed on when they do. The clip
/// one of them is held on for it to play, or to be looked at through.
pub(super) fn outside(ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>) -> Option<Onto> {
    let at = pointer(ui, lay).filter(|_| acts.open())?;
    let (held, let_go) = ui.input(|i| {
        let held = i.raw.hovered_files.iter().map(|f| f.path.clone());
        let let_go = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf());
        (held.collect::<Vec<_>>(), let_go.collect::<Vec<_>>())
    });
    if held.is_empty() && let_go.is_empty() {
        return None;
    }
    let source = |path: &std::path::Path| source_of(&path.to_string_lossy());
    let look = |path: &std::path::Path| is_look(&path.to_string_lossy());
    // A clip has one of them. More, and one on no clip, are left for the app to say so.
    let looks: Vec<_> = let_go.iter().filter(|p| look(p)).cloned().collect();
    if let ([_], Some(clip)) = (&looks[..], looked(lay, acts.view, at)) {
        acts.out.dropped.push((looks, LetGo::On(clip)));
    }
    let frame = begins(lay, acts.view.timeline, at);
    let frame = (frame + caught(ui, lay, acts, &[frame]).0).max(0);
    let files = let_go.into_iter().filter(|p| source(p).is_some());
    let files: Vec<_> = files.collect();
    // One clip plays one file.
    let onto = |source: &Source, files: usize| {
        let timeline = acts.view.timeline;
        replaced(ui, lay, timeline, source, at).filter(|_| files == 1)
    };
    if let Some(first) = files.first().and_then(|p| source(p)) {
        let level = lay.level(first.kind(), at.y);
        let to = onto(&first, files.len()).map_or(LetGo::At(frame, level), LetGo::On);
        acts.out.dropped.push((files, to));
    } else if !held.is_empty() {
        if held.iter().flatten().filter(|p| look(p)).count() == 1
            && let Some(clip) = looked(lay, acts.view, at)
        {
            return Some(Onto::look(clip));
        }
        // One the window system will not name yet is a picture until it does.
        let named = held.iter().flatten().find_map(|p| source(p));
        let unknown = held.iter().any(Option::is_none);
        let unknown = unknown.then(|| Source::Picture(String::new()));
        let source = named.or(unknown)?;
        let onto = onto(&source, held.len());
        if onto.is_none() {
            place(ui, lay, acts, frame, &source, at.y);
        }
        return onto.map(Onto::replacing);
    }
    None
}

/// The place a file would go: its frame, on its row or on the one that would be made.
fn place(ui: &Ui, lay: &Lay, acts: &Acts<'_, '_>, frame: Frames, source: &Source, y: f32) {
    let (kind, timeline) = (source.kind(), acts.view.timeline);
    let level = edit::nearest(timeline, source, lay.level(kind, y));
    let cut = acts.desk.rippling().then(|| {
        let media = [(source.clone(), Shape::default())];
        let (changes, ids) = edit::ripple::placing(timeline, &media, frame, level);
        let then = timeline.apply(&changes).ok()?;
        let (row, clip) = then.find(*ids.first()?)?;
        let rows = then.outward(kind);
        Some((rows.iter().position(|r| r.id == row.id)?, clip.start))
    });
    let plain = || (level, edit::after(timeline, source, level, frame));
    let (level, frame) = cut.flatten().unwrap_or_else(plain);
    let row = lay.rows.iter().find(|l| l.kind == kind && l.level == level);
    let last = lay.rows.iter().filter(|l| l.kind == kind);
    let last = last.max_by_key(|l| l.level).map(|l| l.rect);
    let edge = lay.lanes.with_max_y(lay.middle).with_min_y(lay.middle);
    let past = last.unwrap_or(edge);
    let rect = row.map_or_else(
        || match kind {
            RowKind::Picture => past.translate(vec2(0.0, -28.0)).with_max_y(past.min.y),
            RowKind::Sound => Rect::from_min_size(past.left_bottom(), vec2(past.width(), 28.0)),
        },
        |lane| lane.rect,
    );
    let painter = ui.painter().with_clip_rect(lay.lanes);
    let ink = acts.view.theme.primary();
    painter.rect_filled(rect, 0.0, ink.gamma_multiply(0.12));
    let x = lay.x(frame as f64);
    painter.line_segment(
        [pos2(x, rect.min.y), pos2(x, rect.max.y)],
        Stroke::new(2.0, ink),
    );
}
