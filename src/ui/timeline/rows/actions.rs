// SPDX-License-Identifier: AGPL-3.0-or-later

//! The event rows, among the automation: the beats of a song, a drum's hits, its chords, where a film
//! cuts, or the places that are jumped to, along the whole of the timeline.
//!
//! **A press where there is nothing puts an event down, and a click on one takes it out**, as the cells
//! of a sequencer go on and off. One with a name is not lost so easily: a click goes to it, and two
//! give it another. An event is taken along by its middle and held longer by its end.
//!
//! **The edges of clips catch on a row's events** and `Up` and `Down` stop at them, unless its magnet is off,
//! or they are so close together on screen that one of them is always near ([`caught`]).
//!
//! With the grid on, events begin and end on its steps and catch on nothing else. With it off they
//! catch on what clips do, which is the events of the other rows as well. Either way `Shift` passes it by.

use super::acts::Acts;
use super::clips::cut_off;
use super::hand::{Grab, Hand};
use super::heads::{called, switch};
use super::lay::Lay;
use super::ruler::take;
use super::{Named, Rename, menus, rename_field};
use crate::graph::PortType::Action;
use crate::graph::{Graph, NodeId};
use crate::nodes::actionrow;
use crate::timeline::edit;
use crate::timeline::grid::{BAR, Grid};
use crate::timeline::hits::{CLICKED, Hit, Hits, LEAST};
use crate::timeline::{Fps, Timeline};
use crate::ui::icon::Icon;
use crate::ui::roll::Catch;
use crate::ui::theme::{self, Theme};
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

/// The least that is on screen from one event of a row to the next, all along it, for it to be caught on.
const SPARSE: f64 = 12.0;

/// The most of the name of one that is as long as it likes.
const NAMED: f32 = 160.0;
/// How wide the switch of its magnet is.
const MAGNET: f32 = 20.0;

/// The least room a word is put in.
const WORD: f32 = 12.0;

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

/// The event rows that an edge catches on, at this many points to a frame.
pub(super) fn caught<'g>(
    view: &View<'g>,
    scale: f32,
) -> impl Iterator<Item = (NodeId, &'g Hits)> + use<'g> {
    let wide = view.timeline.fps.frames(1.0) * f64::from(scale);
    let sparse = move |row: &Hits| {
        let hits = row.hits();
        let (Some(first), Some(last)) = (hits.first(), hits.last()) else {
            return false;
        };
        (last.at - first.at) * wide >= SPARSE * (hits.len() - 1) as f64
    };
    let rows = view.graph.hits_of(view.node);
    rows.filter(move |(_, row)| !row.passed && sparse(row))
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
pub(super) fn draw(
    ui: &Ui,
    lay: &Lay,
    view: &View<'_>,
    (lanes, typed): (&Response, Option<Named>),
    hand: Option<&Hand>,
) {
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
    // The rows that a Timeline node jumps in, whose events go by their numbers.
    let transports = view
        .graph
        .iter()
        .filter(|(_, n)| n.cue() == Some(view.node));
    let lanes = transports.filter_map(|(id, _)| view.graph.lane_of(id));
    let jumped: BTreeSet<NodeId> = lanes.map(|(row, _)| row).collect();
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
        let numbered = jumped.contains(&row.id);
        let mut hits = row.row.hits().iter().enumerate().peekable();
        while let Some((i, hit)) = hits.next() {
            let block = row.block(lay, fps, hit);
            let next = hits.peek().map(|(_, next)| lay.x(fps.frames(next.at)));
            let room = next.map_or(NAMED, |next| (next - block.min.x).min(NAMED));
            let whole = block.with_max_x(block.max.x.max(block.min.x + room));
            if !whole.intersects(lay.lanes) {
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
            let is_typed = typed == Some(super::Named::Hit(row.id, hit.number));
            if !is_typed {
                let words = (hit.name.as_str(), numbered.then_some(hit.number));
                word(&painter, theme, words, block, whole);
            }
        }
        if row.row.hits().is_empty() && hand.is_none() {
            let (font, ink) = (theme::ui_font(theme::FONT_BASE - 0.5), theme.text_muted());
            let words = "Click to put an event down".to_owned();
            let words = painter.layout_no_wrap(words, font, ink);
            let at = Rect::from_center_size(row.rect.center(), words.size());
            // Clear of the lines of the grid.
            painter.rect_filled(at.expand2(vec2(6.0, 2.0)), 0.0, theme.bg_sunken());
            painter.galley(at.min, words, ink);
        }
    }
}

/// What an event is called, and its number where that is what it goes by: on it where it is long enough,
/// and beside it up to the next where it is not.
fn word(
    painter: &Painter,
    theme: &Theme,
    (name, number): (&str, Option<u32>),
    block: Rect,
    whole: Rect,
) {
    let said = match number {
        Some(number) if name.is_empty() => number.to_string(),
        Some(number) => format!("{number} {name}"),
        None if name.is_empty() => return,
        None => name.to_owned(),
    };
    // What is off the left edge is not where the word begins.
    let seen = painter.clip_rect();
    let on = block.with_min_x(block.min.x.max(seen.min.x));
    let (room, ink) = if on.width() > 2.0 * WORD {
        // Dark on the light of the block.
        (on, theme.bg_header())
    } else {
        let beside = whole.with_min_x((block.max.x - 1.0).max(seen.min.x));
        (beside, theme.text_secondary())
    };
    let room = room.shrink2(vec2(4.0, 0.0));
    if room.width() < WORD {
        return;
    }
    let font = theme::ui_font(theme::FONT_BASE - 1.0);
    let said = cut_off(painter, said, font, ink, room.width());
    let at = pos2(room.min.x, room.center().y - said.size().y * 0.5);
    painter.galley(at, said, ink);
}

/// Every row's name, whether it is caught on, and the patches it goes into. The one that a key puts an
/// event on has a line beside it, where there is another.
pub(super) fn heads(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>) {
    let view = acts.view;
    let theme = view.theme;
    let many = view.graph.hits_of(view.node).count() > 1;
    let lane = acts.lane().map(|(id, _)| id).filter(|_| many);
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
        if lane == Some(row.id) {
            let line = rect.with_max_x(rect.min.x + 2.0).shrink2(vec2(0.0, 4.0));
            ui.painter().rect_filled(line, 0.0, theme.primary());
        }
        if response.clicked() {
            acts.desk.rows.lane = Some(row.id);
        }
        let words = rect.with_min_x(rect.min.x + 10.0);
        let words = words.with_max_x(lay.button(rect, actionrow::DEF.outputs.len()).min.x - 4.0);
        let (upper, lower) = words.split_top_bottom_at_y(words.center().y + 1.0);
        magnet(ui, acts, &row, lower);
        let called = (row.id, row.row.name.as_str());
        name(ui, acts, called, (words, upper.center().y + 2.0), &response);
        menus::node_row(&response, row.id, acts);
    }
}

/// The switch for whether the edges of clips catch on the events of a row.
fn magnet(ui: &Ui, acts: &mut Acts<'_, '_>, row: &Shown<'_>, rect: Rect) {
    let catches = !row.row.passed;
    let does = if catches {
        "Stop clips catching on"
    } else {
        "Let clips catch on"
    };
    let place = Rect::from_center_size(
        pos2(rect.min.x + 6.0, rect.center().y - 1.0),
        vec2(MAGNET, MAGNET),
    );
    let place = (ui.id().with(("row magnet", row.id)), place);
    let name = called(&row.row.name, row.id);
    let response = switch(ui, acts, &name, place, (Icon::Magnet, does, catches));
    let response = response.on_hover_text(if catches {
        "Clips catch on these events"
    } else {
        "Clips pass these events by"
    });
    if response.clicked() {
        let mut now = row.row.clone();
        now.passed = catches;
        acts.strike(row.id, now);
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
            acts.desk.rows.lane = Some(row.id);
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

/// The field that the name of an event is typed in, over it.
pub(super) fn typing(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>) {
    let view = acts.view;
    let Some(Named::Hit(id, number)) = acts.desk.rows.rename.as_ref().map(|r| r.of) else {
        return;
    };
    let Some(row) = rows(lay, view.graph).find(|row| row.id == id) else {
        return;
    };
    let Some(hit) = row.row.numbered(number) else {
        return;
    };
    let block = row.block(lay, view.timeline.fps, hit);
    if !lay.lanes.intersects(block) {
        return;
    }
    let size = vec2(NAMED.min(lay.lanes.width()), 20.0);
    let left = pos2(block.min.x, block.center().y - size.y * 0.5);
    let most = pos2(lay.lanes.max.x - size.x, left.y);
    let field = Rect::from_min_size(left.min(most), size);
    if let Some(name) = rename_field(ui, field, acts.desk) {
        acts.name_event(id, number, &name);
    }
}

/// The menu of a row, or of the event under the pointer, whose name two clicks type. False where there is no row.
pub(super) fn clicks(lanes: &Response, lay: &Lay, acts: &mut Acts<'_, '_>, at: Pos2) -> bool {
    let Some(row) = row_at(lay, acts.view.graph, at) else {
        return false;
    };
    let hit = match row.held(lay, acts.view.timeline.fps, at, false) {
        Held::Hit { at, .. } | Held::End(at) => row.row.hits().iter().find(|hit| hit.at == at),
        Held::New(_) => None,
    };
    if lanes.secondary_clicked() {
        acts.desk.rows.menu = Some(match hit {
            Some(hit) => menus::Target::Hit(row.id, hit.number),
            None => menus::Target::Node(row.id),
        });
    }
    if let Some(hit) = hit.filter(|hit| !hit.name.is_empty())
        && crate::ui::clicked_twice(lanes)
        && acts.open()
    {
        let named = Named::Hit(row.id, hit.number);
        acts.desk.rows.rename = Some(Rename::new(named, hit.name.clone()));
        acts.desk.rows.hand = None;
    }
    true
}

/// Everything there is to catch on but the events of `row`, or nothing where a hand passes it by.
pub(super) fn catch(lay: &Lay, acts: &Acts<'_, '_>, row: NodeId, catching: bool) -> Catch {
    let timeline: &Timeline = acts.view.timeline;
    let every = timeline.grid.every().filter(|_| catching);
    let mut on = Vec::new();
    if catching && every.is_none() {
        let frames = edit::catches(timeline, &BTreeSet::new(), acts.head());
        on.extend(frames.into_iter().map(|at| timeline.fps.seconds(at)));
        let others = caught(acts.view, lay.scale).filter(|(id, _)| *id != row);
        on.extend(others.flat_map(|(_, row)| row.hits().iter().map(|hit| hit.at)));
    }
    let reach = timeline.fps.second(f64::from(REACH / lay.scale));
    Catch { every, on, reach }
}

impl Catch {
    /// The row with what `held` is of it where the hand has it, from `from` to `to`, and the hit that
    /// is.
    pub(super) fn moved(&self, began: &Hits, held: Held, from: f64, to: f64) -> (Hits, Hit) {
        let mut row = began.clone();
        let was = |at: f64| {
            let mut hits = began.hits().iter();
            let hit = hits.find(|hit| hit.at == at).cloned();
            hit.unwrap_or_else(|| Hit::new(at, CLICKED))
        };
        let hit = match held {
            Held::New(from) => {
                let (at, long) = self.new_from(from, to, CLICKED);
                Hit::new(at, long)
            }
            Held::Hit { at, copy } => {
                let mut hit = was(at);
                if copy {
                    hit.number = 0;
                } else {
                    row.take(at);
                }
                hit.at = self.near(at + to - from);
                hit
            }
            Held::End(at) => {
                let hit = was(at);
                let end = self.near(hit.end() + to - from);
                // A step is the least there is on the grid.
                let least = self.every.unwrap_or(LEAST);
                let long = (end - at).max(least);
                Hit { long, ..hit }
            }
        };
        row.put(hit.clone());
        let put = row.hits().iter().find(|now| now.at == hit.at);
        let put = put.cloned().unwrap_or(hit);
        (row, put)
    }
}
