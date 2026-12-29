// SPDX-License-Identifier: AGPL-3.0-or-later

//! The action rows, among the automation: each a button that the playhead presses, as hits along the
//! whole of the timeline.
//!
//! **A press where there is nothing puts a hit down, and a click on one takes it out**, as the cells
//! of a sequencer go on and off. A hit is taken along by its middle and held longer by its end.
//!
//! With the grid on, hits begin and end on its steps and catch on nothing else. With it off they
//! catch on what clips do and on the hits of the other rows. Either way `Shift` passes it by.

use super::acts::Acts;
use super::clips::cut_off;
use super::dots::Out;
use super::hand::{Grab, Hand};
use super::heads::called;
use super::lay::Lay;
use super::ruler::take;
use super::{Named, Rename, menus, rename_field};
use crate::graph::PortType::Action;
use crate::graph::{Graph, NodeId};
use crate::timeline::edit;
use crate::timeline::grid::{BAR, Grid};
use crate::timeline::hits::{CLICKED, Hit, Hits, LEAST};
use crate::timeline::{Fps, Timeline};
use crate::ui::theme;
use crate::ui::timeline::View;
use eframe::egui::{
    CursorIcon, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    WidgetType, pos2, vec2,
};
use std::collections::BTreeSet;

/// The most of a hit's end that a hand holds it longer by, and how far past it one still does.
const END: f32 = 6.0;
const PAST: f32 = 3.0;

/// The narrowest a hit is drawn, and the least from one line of the grid to the next.
const THIN: f32 = 3.0;
const APART: f32 = 6.0;

/// How near something is caught.
const REACH: f32 = 8.0;

/// What a hand has hold of on a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Held {
    /// One that it is putting down, from this second.
    New(f64),
    /// The one that is on this second, or a copy of it.
    Hit { at: f64, copy: bool },
    /// The end of that.
    End(f64),
}

/// One row on screen.
#[derive(Clone, Copy)]
pub(super) struct Shown<'g> {
    pub id: NodeId,
    pub row: &'g Hits,
    pub rect: Rect,
}

/// Every row on screen, down it.
pub(super) fn rows<'g>(lay: &Lay, graph: &'g Graph) -> impl Iterator<Item = Shown<'g>> {
    lay.nodes().filter_map(|(id, rect)| {
        let row = graph.get(id)?.hits()?;
        Some(Shown { id, row, rect })
    })
}

/// The second at `x`.
fn second(lay: &Lay, fps: Fps, x: f32) -> f64 {
    fps.second(lay.frame(x))
}

impl Shown<'_> {
    /// Where one of its hits is drawn.
    fn block(&self, lay: &Lay, fps: Fps, hit: &Hit) -> Rect {
        let x = |at: f64| lay.x(fps.frames(at));
        let (from, to) = (x(hit.at), x(hit.end()));
        // Clear of one that begins as it ends.
        let to = (to - 1.0).max(from + THIN);
        Rect::from_x_y_ranges(from..=to, self.rect.y_range()).shrink2(vec2(0.0, 5.0))
    }

    /// What is under `at`, on this row, with `copy` held or not.
    fn held(&self, lay: &Lay, fps: Fps, at: Pos2, copy: bool) -> Held {
        let hits = self.row.hits().iter();
        let blocks = hits.map(|hit| (hit.at, self.block(lay, fps, hit)));
        for (hit, block) in blocks {
            let end = END.min(block.width() / 3.0);
            if (block.min.x..block.max.x - end).contains(&at.x) {
                return Held::Hit { at: hit, copy };
            }
            if (block.max.x - end..block.max.x + PAST).contains(&at.x) {
                // One that begins there is what is under the hand.
                let next = self.row.after(hit).map(|next| lay.x(fps.frames(next)));
                if next.is_none_or(|next| at.x < next) {
                    return Held::End(hit);
                }
            }
        }
        Held::New(second(lay, fps, at.x).max(0.0))
    }
}

/// The row at this place in the lanes.
fn row_at<'g>(lay: &Lay, graph: &'g Graph, at: Pos2) -> Option<Shown<'g>> {
    rows(lay, graph).find(|row| row.rect.y_range().contains(at.y))
}

/// The lines of the grid over a row, as many as can be told apart: a bar's over a beat's over a
/// step's.
pub(super) fn lines(painter: &Painter, lay: &Lay, view: &View<'_>, rect: Rect) {
    let grid: &Grid = &view.timeline.grid;
    let Some(to_beat) = grid.step.to_beat() else {
        return;
    };
    let fps = view.timeline.fps;
    let wide = |seconds: f64| (fps.frames(seconds) * f64::from(lay.scale)) as f32;
    let (beat, ink) = (grid.beat(), view.theme.border_normal());
    let sorts = [
        (beat / f64::from(to_beat), 0.35),
        (beat, 0.7),
        (beat * f64::from(BAR), 1.6),
    ];
    let ppp = painter.pixels_per_point();
    for (i, (every, strong)) in sorts.iter().enumerate() {
        if wide(*every) < APART {
            continue;
        }
        let over = sorts
            .get(i + 1)
            .map(|(over, _)| (over / every).round() as i64);
        let first = (second(lay, fps, lay.lanes.min.x) / every).ceil().max(0.0) as i64;
        let last = (second(lay, fps, lay.lanes.max.x) / every).floor() as i64;
        for at in first..=last {
            // A line of the next sort is that sort's own.
            if over.is_some_and(|over| over > 0 && at % over == 0) {
                continue;
            }
            let x = lay.x(fps.frames(at as f64 * every));
            let x = ((x * ppp).floor() + 0.5) / ppp;
            let stroke = Stroke::new(1.0 / ppp, ink.gamma_multiply(*strong));
            painter.vline(x, rect.y_range(), stroke);
        }
    }
}

/// Draw every row, with what the pointer is over or has hold of brighter, and what is held down as it
/// plays.
pub(super) fn draw(ui: &Ui, lay: &Lay, view: &View<'_>, lanes: &Response, hand: Option<&Hand>) {
    let theme = view.theme;
    let fps = view.timeline.fps;
    let painter = ui.painter().with_clip_rect(lay.lanes);
    let ink = theme.port(Action);
    let hot = match hand.map(|hand| &hand.grab) {
        Some(Grab::Hit { id, held, .. }) => Some((*id, *held)),
        Some(_) => None,
        None => lanes.hover_pos().and_then(|at| {
            let row = row_at(lay, view.graph, at)?;
            Some((row.id, row.held(lay, fps, at, false)))
        }),
    };
    let head = view.head;
    for row in rows(lay, view.graph) {
        let hot = hot.filter(|(id, _)| *id == row.id).map(|(_, held)| held);
        painter.rect_filled(row.rect, 0.0, theme.bg_sunken());
        lines(&painter, lay, view, row.rect);
        painter.hline(
            row.rect.x_range(),
            row.rect.max.y - 0.5,
            Stroke::new(1.0, theme.edge()),
        );
        let pressed = head.playing.then(|| row.row.on(head.at)).flatten();
        for (i, hit) in row.row.hits().iter().enumerate() {
            let block = row.block(lay, fps, hit);
            if !block.intersects(lay.lanes) {
                continue;
            }
            let is = |at: f64| at == hit.at;
            let on = matches!(hot, Some(Held::Hit { at, .. } | Held::End(at)) if is(at));
            let body = if pressed == Some(i) {
                theme.text_primary()
            } else if on {
                ink
            } else {
                ink.gamma_multiply(0.82)
            };
            painter.rect_filled(block, 2.0, body);
            if on {
                let line = Stroke::new(1.0, theme.text_primary());
                painter.rect_stroke(block, 2.0, line, StrokeKind::Inside);
            }
        }
        if row.row.hits().is_empty() && hand.is_none() {
            let (font, ink) = (theme::ui_font(theme::FONT_BASE - 0.5), theme.text_muted());
            let words = "Click to put a hit down".to_owned();
            let words = painter.layout_no_wrap(words, font, ink);
            let at = Rect::from_center_size(row.rect.center(), words.size());
            // Clear of the lines of the grid.
            painter.rect_filled(at.expand2(vec2(6.0, 2.0)), 0.0, theme.bg_sunken());
            painter.galley(at.min, words, ink);
        }
    }
}

/// Every row's name and the patches it goes into.
pub(super) fn heads(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>) {
    let view = acts.view;
    let theme = view.theme;
    for row in rows(lay, view.graph) {
        let rect = Rect::from_x_y_ranges(lay.heads.x_range(), row.rect.y_range());
        let response = ui.interact(rect, ui.id().with(("actions", row.id)), Sense::click());
        response.widget_info(|| {
            let name = format!("Row {}", called(&row.row.name, row.id));
            WidgetInfo::labeled(WidgetType::Button, acts.open(), name)
        });
        let ground = if response.hovered() {
            theme.bg_tertiary()
        } else {
            theme.body()
        };
        ui.painter()
            .rect_filled(rect.with_max_y(rect.max.y - 1.0), 0.0, ground);
        let out = Out::of_node(view.graph, row.id);
        let words = rect.shrink2(vec2(10.0, 0.0));
        let y = if out.is_tagged() {
            rect.center().y - 10.0
        } else {
            rect.center().y
        };
        out.tag(ui, words.x_range(), y + 20.0, acts);
        name(ui, acts, (row.id, &row.row.name), (words, y), &response);
        menus::node_row(&response, row.id, acts);
    }
}

/// The name of a row that is a node, on the line at `y` of `words`, or the field it is typed in. Two
/// clicks on `head` type another.
pub(super) fn name(
    ui: &mut Ui,
    acts: &mut Acts<'_, '_>,
    (id, name): (NodeId, &str),
    (words, y): (Rect, f32),
    head: &Response,
) {
    let named = Named::Node(id);
    if acts.desk.rows.is_renaming(named) {
        let field =
            Rect::from_center_size(pos2(words.center().x, y), vec2(words.width() + 8.0, 20.0));
        if let Some(said) = rename_field(ui, field, acts.desk) {
            acts.name_node(id, &said);
        }
        return;
    }
    let ink = acts.view.theme.text_secondary();
    let font = theme::ui_font(theme::FONT_BASE - 0.5);
    let said = cut_off(ui.painter(), name.to_owned(), font, ink, words.width());
    let at = pos2(words.min.x, y - said.size().y * 0.5);
    ui.painter().galley(at, said, ink);
    if crate::ui::clicked_twice(head) && acts.open() {
        acts.desk.rows.rename = Some(Rename::new(named, name.to_owned()));
    }
}

/// A press on a row: what it takes hold of, or puts down. False where there is no row.
pub(super) fn press(ui: &Ui, lay: &Lay, acts: &mut Acts<'_, '_>, at: Pos2, pressed: bool) -> bool {
    let Some(row) = row_at(lay, acts.view.graph, at) else {
        return false;
    };
    if acts.open() {
        let copy = ui.input(|i| i.modifiers.alt);
        let held = row.held(lay, acts.view.timeline.fps, at, copy);
        ui.ctx().set_cursor_icon(cursor(held));
        if pressed {
            let (id, began) = (row.id, row.row.clone());
            take(acts, lay, Grab::Hit { id, began, held }, at);
        }
    }
    true
}

pub(super) fn cursor(held: Held) -> CursorIcon {
    match held {
        Held::New(_) => CursorIcon::Crosshair,
        Held::Hit { copy: true, .. } => CursorIcon::Copy,
        Held::Hit { .. } => CursorIcon::PointingHand,
        Held::End(_) => CursorIcon::ResizeEast,
    }
}

/// The menu of a row, or of the hit under the pointer. False where there is no row.
pub(super) fn clicks(lanes: &Response, lay: &Lay, acts: &mut Acts<'_, '_>, at: Pos2) -> bool {
    let Some(row) = row_at(lay, acts.view.graph, at) else {
        return false;
    };
    if lanes.secondary_clicked() {
        let hit = match row.held(lay, acts.view.timeline.fps, at, false) {
            Held::Hit { at, .. } | Held::End(at) => {
                let mut hits = row.row.hits().iter();
                hits.position(|hit| hit.at == at)
            }
            Held::New(_) => None,
        };
        acts.desk.rows.menu = Some(match hit {
            Some(hit) => menus::Target::Hit(row.id, hit),
            None => menus::Target::Node(row.id),
        });
    }
    true
}

/// What moments of a row that is `held` are put right to.
pub(super) struct Catch {
    /// A step of the grid, in seconds, where that is on.
    every: Option<f64>,
    /// The seconds there are to catch on where it is not, and how near is near enough.
    on: Vec<f64>,
    reach: f64,
}

impl Catch {
    /// Everything there is to catch on but the hits of `row`, or nothing where a hand passes it by.
    pub fn of(lay: &Lay, acts: &Acts<'_, '_>, row: NodeId, catching: bool) -> Self {
        let timeline: &Timeline = acts.view.timeline;
        let every = timeline.grid.every().filter(|_| catching);
        let mut on = Vec::new();
        if catching && every.is_none() {
            let frames = edit::catches(timeline, &BTreeSet::new(), acts.head());
            on.extend(frames.into_iter().map(|at| timeline.fps.seconds(at)));
            let others = acts.view.graph.hits_of(acts.view.node);
            let others = others.filter(|(id, _)| *id != row);
            on.extend(others.flat_map(|(_, row)| row.hits().iter().map(|hit| hit.at)));
        }
        let reach = timeline.fps.second(f64::from(REACH / lay.scale));
        Self { every, on, reach }
    }

    /// A step of the grid, where that is caught on.
    pub fn every(&self) -> Option<f64> {
        self.every
    }

    /// `at`, put right to what is nearest.
    pub fn near(&self, at: f64) -> f64 {
        let at = at.max(0.0);
        if let Some(every) = self.every {
            return (at / every).round() * every;
        }
        let off = |on: &f64| (on - at).abs();
        let nearest = self.on.iter().copied();
        let nearest = nearest.min_by(|a, b| off(a).total_cmp(&off(b)));
        nearest.filter(|on| off(on) <= self.reach).unwrap_or(at)
    }

    /// Where one begins that a hand puts down at `at`: on the grid, the step that is on.
    fn begins(&self, at: f64) -> f64 {
        match self.every {
            // The start of a step a rounding error short of it is its own.
            Some(every) => (at / every + 1e-6).floor() * every,
            None => self.near(at),
        }
    }

    /// Where one begins and how long it is that a hand puts down by a drag from `from` to `to`, or by a
    /// click, which makes one of `clicked` seconds where there is no grid.
    pub fn new_from(&self, from: f64, to: f64, clicked: f64) -> (f64, f64) {
        let (a, b) = (from.min(to), from.max(to));
        let at = self.begins(a);
        let long = match self.every {
            Some(every) => ((b - at) / every - 1e-6).ceil().max(1.0) * every,
            None if b - a <= self.reach * 0.5 => clicked,
            None => self.near(b) - at,
        };
        (at, long)
    }

    /// The row with what `held` is of it where the hand has it, from `from` to `to`, and the hit that
    /// is.
    pub fn moved(&self, began: &Hits, held: Held, from: f64, to: f64) -> (Hits, Hit) {
        let mut row = began.clone();
        let was = |at: f64| {
            let mut hits = began.hits().iter();
            hits.find(|hit| hit.at == at).copied()
        };
        let hit = match held {
            Held::New(from) => {
                let (at, long) = self.new_from(from, to, CLICKED);
                Hit { at, long }
            }
            Held::Hit { at, copy } => {
                let long = was(at).map_or(CLICKED, |hit| hit.long);
                if !copy {
                    row.take(at);
                }
                let at = self.near(at + to - from);
                Hit { at, long }
            }
            Held::End(at) => {
                let long = was(at).map_or(CLICKED, |hit| hit.long);
                let end = self.near(at + long + to - from);
                // A step is the least there is on the grid.
                let least = self.every.unwrap_or(LEAST);
                let long = (end - at).max(least);
                Hit { at, long }
            }
        };
        row.put(hit);
        let put = row.hits().iter().find(|now| now.at == hit.at);
        let put = put.copied().unwrap_or(hit);
        (row, put)
    }
}
