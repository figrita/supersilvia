// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows of clips, the ruler over them and every gesture on them.
//!
//! One pass goes: where everything is ([`lay`]), what the wheel and the keys ask, what a hand is
//! doing ([`hand`]), then the drawing. The rows are drawn first and their names, the ruler and
//! the bar over them on grounds of their own, so what is scrolled goes under, the live picture on
//! a patch's clip with it.

mod actions;
mod acts;
mod automation;
mod bar;
mod beat;
mod clips;
pub(super) mod dots;
mod drops;
mod hand;
mod heads;
mod inputs;
pub(crate) mod keys;
mod lay;
mod menus;
mod renaming;
mod rolls;
mod ruler;
mod shuttle;
pub(super) mod time;
mod verbs;

use super::{Desk, Drawn, View};
use crate::graph::NodeId;
use crate::timeline::tag::Of;
use crate::timeline::{Clip, Frames, Row, RowId, RowKind, Source, Timeline};
use crate::ui::menu;
use crate::ui::theme::{self, Theme};
use acts::Acts;
use clips::{Drawing, Spot};
use eframe::egui::{
    Align2, PointerButton, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
    WidgetType, pos2, vec2,
};
use hand::Hand;
pub use inputs::{Roll, RowAsk, Takes};
use lay::{Extent, Heights, Lay, MIDDLE, Seen, Sight};
use renaming::Rename;
use std::collections::{BTreeMap, BTreeSet, HashMap};
pub use verbs::{Clips, Reach, Verb};

/// What is held between passes.
#[derive(Debug, Clone, Default)]
pub(super) struct Rows {
    hand: Option<Hand>,
    /// What the pointer is over and could take hold of.
    hot: Option<Spot>,
    seen: Option<Seen>,
    /// What there was on it.
    on: Option<On>,
    /// Whether the timeline has rows of pictures. Its first one shows the picture, and the last to go
    /// puts it away.
    pub(super) pictures: Option<bool>,
    asked: Option<Asked>,
    now: shuttle::Now,
    /// The playhead on its way at a rate that is not the transport's.
    shuttle: Option<shuttle::Shuttle>,
    told: Option<shuttle::Told>,
    /// Bring the playhead in sight.
    pub(super) reveal: bool,
    /// Bring what this tag is of in sight, or the row that this node is.
    pub(super) sought: Option<NodeId>,
    zoom: Option<menu::Zoom>,
    reach: Reach,
    /// What the Edit menu has asked for.
    verbs: Vec<Verb>,
    playhead: Playhead,
    menu: Option<menus::Target>,
    /// What is open of the tempo and the grid.
    beat: Option<beat::Open>,
    rename: Option<Rename>,
    /// The event row a hand was last on.
    lane: Option<NodeId>,
    /// How tall the rows are that are not as they come.
    heights: Heights,
    /// The rows of notes: which are open, and what is chosen.
    rolls: rolls::Rolls,
    /// The row of each kind that was last put on alone.
    soloed: HashMap<RowKind, Soloed>,
    /// How many clips the last pass drew.
    drawn: usize,
    /// A box or a popup had the keyboard when the last pass ended, so the `Escape` that took it
    /// away is not the rows' as well.
    pub(super) keyboard_elsewhere: bool,
}

/// The playhead as the last pass left it.
#[derive(Debug, Clone, Copy, Default)]
struct Playhead {
    playing: bool,
    in_sight: bool,
}

/// What there is on a timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Nothing,
    /// Rows that are nodes and no clip.
    Lanes,
    Clips,
}

/// Where the playhead was sent, until it is known to have gone: the next key or the next moment
/// of a drag goes on from there.
#[derive(Debug, Clone, Copy)]
struct Asked {
    to: Frames,
    /// Where it was then.
    was: f64,
}

/// A row that was put on alone, and which rows were off before that.
#[derive(Debug, Clone)]
struct Soloed {
    row: RowId,
    was: BTreeMap<RowId, bool>,
}

/// What is being typed: a name, and of what, or a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    Row(RowId),
    /// A row that is a node.
    Node(NodeId),
    /// The event of an event row that has this number.
    Hit(NodeId, u32),
    /// Where the playhead is to go.
    Time,
}

impl Rows {
    /// The frame the playhead is on, or is on its way to.
    fn head(&self, view: &View<'_>) -> Frames {
        if let Some(shuttle) = &self.shuttle {
            return shuttle.frame();
        }
        match self.asked.filter(|a| a.was == view.head.at) {
            Some(asked) => asked.to,
            None => view.timeline.fps.frame(view.head.at),
        }
    }

    /// The same, with its part of a frame, for drawing one that moves.
    fn place(&self, view: &View<'_>) -> f64 {
        if let Some(shuttle) = &self.shuttle {
            return shuttle.at();
        }
        match self.asked.filter(|a| a.was == view.head.at) {
            Some(asked) => asked.to as f64,
            None => view.timeline.fps.frames(view.head.at),
        }
    }

    /// The playhead, at `was` seconds, has been asked to go to this frame.
    pub(super) fn ask(&mut self, was: f64, to: Frames) {
        self.asked = Some(Asked { to, was });
        self.shuttle = None;
    }

    /// Let go of where the playhead was asked to go once it has gone anywhere, since it can come
    /// back to where it was then.
    fn arrive(&mut self, view: &View<'_>) {
        self.asked = self.asked.filter(|a| a.was == view.head.at);
    }

    /// Make a row this tall. Its top stays where it is and what is under it makes room, so its
    /// foot goes with a hand.
    fn raise(&mut self, row: &Row, to: f32) {
        let was = self.heights.of(row);
        self.heights.set(row, to);
        if let Some(seen) = self.seen.as_mut().filter(|_| row.kind == RowKind::Picture) {
            seen.taller(self.heights.of(row) - was);
        }
    }

    fn is_renaming(&self, what: Named) -> bool {
        self.rename.as_ref().is_some_and(|r| r.of == what)
    }
}

impl Desk {
    /// Look closer, less closely, or at all of it: the next pass does, about the playhead where
    /// it is in sight and about the middle where it is not.
    pub fn zoom(&mut self, step: menu::Zoom) {
        self.rows.zoom = Some(step);
    }

    /// How many clips the last pass drew.
    #[doc(hidden)]
    pub fn drawn(&self) -> usize {
        self.rows.drawn
    }

    fn sight(&self) -> Sight {
        Sight {
            first: self.first,
            scale: self.scale.unwrap_or(1.0),
            down: self.down,
        }
    }

    fn look(&mut self, sight: Sight) {
        self.first = sight.first;
        self.scale = Some(sight.scale);
        self.down = sight.down;
    }

    /// Scroll under a hand held at an edge: `by` is how far what is there moves, in points.
    fn creep(&mut self, lay: &Lay, timeline: &Timeline, by: Vec2) {
        let mut sight = self.sight();
        let least = -f64::from(lay::LEAD / sight.scale);
        // Past the last clip as well: there is somewhere to drag it.
        sight.first = (sight.first - f64::from(by.x / sight.scale)).max(least.min(sight.first));
        let stack = self.rows.heights.stack(timeline);
        sight.creep(lay.lanes.height(), stack, -by.y);
        self.look(sight);
    }
}

pub(super) fn show(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, out: &mut Drawn) {
    desk.rows.arrive(view);
    shuttle::go(ui, desk, view, out);
    desk.rows.rolls.follow(view.graph, view.node);
    if !desk.selected.is_empty() {
        desk.rows.rolls.leave();
    }
    desk.rows.rolls.wheel(ui);
    let rows = &mut desk.rows;
    rows.heights.follow(view.graph, view.node, &rows.rolls);
    let mut lay = Lay::new(ui.max_rect());
    let lanes = ui.interact(lay.lanes, ui.id().with("lanes"), Sense::click_and_drag());
    lanes.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, "Rows"));
    look(ui, desk, view, &lay, &lanes);
    let sight = desk.sight();
    (lay.first, lay.scale) = (sight.first, sight.scale);
    stand(&mut lay, desk, view.timeline);
    if let Some(node) = desk.rows.sought.take() {
        seek(desk, view, &lay, node);
        lay.first = desk.first;
        stand(&mut lay, desk, view.timeline);
    }

    let mut acts = Acts { desk, view, out };
    for verb in std::mem::take(&mut acts.desk.rows.verbs) {
        verbs::one(ui.ctx(), &mut acts, verb);
    }
    keys::answer(ui, &mut acts);
    hand::press(ui, &lanes, &lay, &mut acts);
    clicks(&lanes, &lay, &mut acts);
    let hand = hand::follow(ui, &lay, &mut acts);
    if hand.as_ref().is_some_and(Hand::raises) {
        let rows = &mut acts.desk.rows;
        rows.heights.follow(view.graph, view.node, &rows.rolls);
        stand(&mut lay, acts.desk, view.timeline);
    }
    let over = drops::inside(ui, &lay, &mut acts);
    // Drawn as it will be: the document hears of it at the end of this pass.
    let then = hand.as_ref().and_then(|h| h.then.clone());
    let shown = over.as_ref().map(|o| &o.then);
    let shown = shown.or(then.as_deref()).unwrap_or(view.timeline);
    lay.seat(shown);
    let none = BTreeSet::new();
    let hot = match &hand {
        Some(hand) => hand.spot(),
        None => acts.desk.rows.hot.filter(|_| lanes.contains_pointer()),
    };
    let drawing = Drawing {
        view,
        lay: &lay,
        timeline: shown,
        selected: &acts.desk.selected,
        hot,
        ghosts: over.as_ref().map_or(&none, |o| &o.ghosts),
    };
    let drawn = drawing.show(ui, &mut acts.out.effects.thumbnails);
    acts.desk.rows.drawn = drawn;
    inputs::growing(ui, &drawing, acts.desk.rows.place(view));
    automation::draw(ui, &lay, view, &lanes, hand.as_ref());
    let typed = acts.desk.rows.rename.as_ref().map(|r| r.of);
    actions::draw(ui, &lay, view, (&lanes, typed), hand.as_ref());
    rolls::draw(
        ui,
        &lay,
        view,
        &mut acts.desk.rows.rolls,
        &lanes,
        hand.as_ref(),
    );
    let caught = match &over {
        Some(over) => over.caught,
        None => hand.as_ref().and_then(|hand| hand.caught),
    };
    over_clips(ui, &lay, &acts, shown, hand.as_ref(), caught);
    actions::typing(ui, &lay, &mut acts);
    let onto = drops::outside(ui, &lay, &mut acts);
    heads::show(ui, &lay, &mut acts, shown, hand.as_ref());
    ruler::show(ui, &lay, &mut acts, shown);
    beat::show(ui, &lay, &mut acts);
    say_unseen(&mut acts);
    bar::show(ui, &lay, &mut acts);
    menus::rows(&lanes, &mut acts);
    if let Some(clip) = over.as_ref().and_then(|o| o.replaced).or(onto) {
        drops::says_replace(ui, &lay, view, shown, clip);
    }
    if let Some(hand) = hand.filter(|h| h.moved)
        && let Some(said) = &hand.said
    {
        pill(ui, &lay, view.theme, hand.at, said);
    }
}

/// Put every row where it is, as tall as it is.
fn stand(lay: &mut Lay, desk: &Desk, timeline: &Timeline) {
    lay.heights = desk.rows.heights.clone();
    lay.middle = lay.lanes.min.y + desk.sight().middle(lay.heights.stack(timeline));
    lay.seat(timeline);
}

/// To where its last clip ends, or with none to where it is said to play or its lanes do.
fn extent(view: &View<'_>) -> Extent {
    let timeline = view.timeline;
    let end = if timeline.range.is_some() || view.is_bare(timeline) {
        timeline.last()
    } else {
        timeline.end()
    };
    Extent {
        end,
        fps: timeline.fps,
    }
}

/// Where the rows are looked at from: all of them the first time, then what the wheel, a pinch,
/// a middle drag and the playhead do.
fn look(ui: &Ui, desk: &mut Desk, view: &View<'_>, lay: &Lay, lanes: &Response) {
    let timeline = view.timeline;
    let of = extent(view);
    let on = if timeline.clips().next().is_some() {
        On::Clips
    } else if view.is_bare(timeline) {
        On::Lanes
    } else {
        On::Nothing
    };
    let was = desk.rows.on.replace(on);
    let mut sight = desk.sight();
    let down = sight.down;
    if desk.scale.is_none() {
        sight = Sight::whole(lay.lanes, of);
    } else if was.is_some_and(|was| was != on) && on == On::Clips {
        sight = Sight::begun(lay.lanes, timeline);
    } else if was == Some(On::Nothing) && on == On::Lanes {
        sight = Sight::whole(lay.lanes, of);
    }
    sight.down = down;
    let held = desk.rows.hand.as_ref().is_some_and(Hand::holds_rows)
        || eframe::egui::DragAndDrop::has_any_payload(ui.ctx());
    let room = lay.lanes.height();
    let stack = desk.rows.heights.stack(timeline);
    sight.settle(room, stack, &mut desk.rows.seen, held);

    let place = desk.rows.place(view);
    let shows = |sight: &Sight| {
        let x = (place - sight.first) * f64::from(sight.scale);
        (0.0..=f64::from(lay.lanes.width())).contains(&x)
    };
    match desk.rows.zoom.take() {
        Some(menu::Zoom::Actual) => {
            let down = sight.down;
            sight = Sight::whole(lay.lanes, of);
            sight.down = down;
        }
        Some(step) => {
            let x = if shows(&sight) {
                lay.lanes.min.x + ((place - sight.first) * f64::from(sight.scale)) as f32
            } else {
                lay.lanes.center().x
            };
            let by = match step {
                menu::Zoom::Out => 1.0 / CLOSER,
                _ => CLOSER,
            };
            sight.zoom(lay.lanes, of, x, by);
        }
        None => {}
    }
    if std::mem::take(&mut desk.rows.reveal) {
        sight.reveal(lay.lanes, place);
    }
    // Playing, the view goes with the playhead a page at a time: when it goes out of sight by
    // itself, and not when the rows were scrolled away from it.
    let rate = desk.rate(view);
    let started = rate != 0 && !desk.rows.playhead.playing;
    let left = desk.rows.playhead.in_sight && !shows(&sight);
    if rate != 0 && desk.rows.hand.is_none() && !shows(&sight) && (started || left) {
        let lead = if rate > 0 {
            lay::LEAD
        } else {
            lay.lanes.width() - lay::LEAD
        };
        sight.first = place - f64::from(lead / sight.scale);
        let least = -f64::from(lay::LEAD / sight.scale);
        sight.first = sight.first.max(least);
    }
    desk.rows.playhead.playing = rate != 0;

    let whole = lay.heads.union(lay.lanes).union(lay.ruler);
    if ui.rect_contains_pointer(whole) {
        let (scroll, zoom, at) = ui.input(|i| {
            let at = i.pointer.latest_pos();
            (i.smooth_scroll_delta, i.zoom_delta(), at)
        });
        if (zoom - 1.0).abs() > 1e-4 {
            let x = at.map_or(lay.lanes.center().x, |at| at.x);
            sight.zoom(lay.lanes, of, x.max(lay.lanes.min.x), zoom);
        } else if scroll != Vec2::ZERO {
            sight.slide(lay.lanes, of, -scroll.x);
            sight.scroll(room, stack, -scroll.y);
        }
    }
    if lanes.dragged_by(PointerButton::Middle) {
        let by = lanes.drag_delta();
        sight.slide(lay.lanes, of, -by.x);
        sight.scroll(room, stack, -by.y);
        ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::Grabbing);
    }
    desk.rows.playhead.in_sight = shows(&sight);
    desk.rows.reach = sight.reach(lay.lanes, of);
    desk.look(sight);
}

/// The first clip there is that this tag is of, where it is of clips, and its row.
fn tagged<'t>(view: &View<'t>, node: NodeId) -> Option<(&'t Row, &'t Clip)> {
    let Of::Clips(clips) = view.graph.get(node)?.tag()? else {
        return None;
    };
    clips.iter().find_map(|id| view.timeline.find(*id))
}

/// Where the row is that this node is, or that this tag is of or its first clip is on.
fn row_of(view: &View<'_>, lay: &Lay, node: NodeId) -> Option<Rect> {
    let row = match view.graph.get(node)?.tag() {
        None => {
            return lay.nodes().find_map(|(id, r)| (id == node).then_some(r));
        }
        Some(Of::Row(row) | Of::Words(row) | Of::Under(row)) => *row,
        Some(Of::Clips(_)) => tagged(view, node)?.0.id,
        Some(Of::All) => return None,
    };
    let mut lanes = lay.rows.iter();
    lanes.find_map(|lane| (lane.id == row).then_some(lane.rect))
}

/// Bring that in sight, and the beginning of the clip.
fn seek(desk: &mut Desk, view: &View<'_>, lay: &Lay, node: NodeId) {
    let Some(rect) = row_of(view, lay, node) else {
        return;
    };
    let mut sight = desk.sight();
    let (above, below) = (rect.min.y - lay.lanes.min.y, rect.max.y - lay.lanes.max.y);
    let stack = desk.rows.heights.stack(view.timeline);
    sight.scroll(lay.lanes.height(), stack, above.min(0.0) + below.max(0.0));
    if let Some((_, clip)) = tagged(view, node) {
        sight.reveal(lay.lanes, clip.start as f64);
    }
    desk.look(sight);
}

/// How much closer a step looks.
const CLOSER: f32 = 1.5;

/// What a click on the rows does that a press does not: the menu, and a patch opened.
fn clicks(lanes: &Response, lay: &Lay, acts: &mut Acts<'_, '_>) {
    let Some(at) = lanes.interact_pointer_pos() else {
        return;
    };
    if automation::clicks(lanes, lay, acts, at)
        || actions::clicks(lanes, lay, acts, at)
        || rolls::clicks(lanes, lay, acts, at)
    {
        return;
    }
    let timeline = acts.view.timeline;
    let spot = clips::spot(lay, timeline, &acts.desk.selected, at);
    if lanes.secondary_clicked() {
        acts.desk.rows.menu = Some(match spot {
            Some(Spot::Key(id, key)) => menus::Target::Key(id, key),
            Some(spot) => {
                let id = spot.clip();
                hand::take(acts, id, false);
                menus::Target::Clip(id)
            }
            None => {
                let kind = if at.y > lay.sounds() - MIDDLE * 0.5 {
                    RowKind::Sound
                } else {
                    RowKind::Picture
                };
                let row = lay.lane_at(at.y).map(|lane| lane.id);
                menus::Target::Empty(lay.frame(at.x).floor() as Frames, row, kind)
            }
        });
    }
    // Anywhere on it but a key: a clip's ends are where the playhead often is.
    if crate::ui::clicked_twice(lanes)
        && let Some(spot) = spot.filter(|spot| !matches!(spot, Spot::Key(..)))
        && let Some(clip) = timeline.clip(spot.clip())
    {
        if matches!(clip.source, Source::Text(_)) {
            if !timeline.is_locked(clip.id) {
                acts.desk.retype(clip.id);
            }
        } else {
            acts.open_patch(clip);
        }
    }
}

/// What lies over the clips: the range, the named events and the playhead, where an edge has caught, the
/// box round a selection, and one line where there is nothing.
fn over_clips(
    ui: &Ui,
    lay: &Lay,
    acts: &Acts<'_, '_>,
    timeline: &Timeline,
    hand: Option<&Hand>,
    caught: Option<Frames>,
) {
    let theme = acts.view.theme;
    let painter = ui.painter().with_clip_rect(lay.lanes);
    // On a row it could go on, or in the middle where there is no row of any sort.
    let of_pictures = lay.rows.iter().find(|l| l.kind == RowKind::Picture);
    let row = of_pictures.or(lay.rows.first()).map(|l| l.rect);
    let row = row.or_else(|| lay.nodes().next().is_none().then_some(lay.lanes));
    if let Some(row) = row.filter(|_| timeline.clips().next().is_none()) {
        let y = row.center().y;
        painter.text(
            pos2(lay.lanes.center().x, y),
            Align2::CENTER_CENTER,
            "Drag files here from Media or from a folder",
            theme::ui_font(theme::FONT_BASE),
            theme.text_muted(),
        );
    }
    ruler::over_rows(&painter, lay, acts, timeline);
    if let Some(at) = caught {
        let stroke = Stroke::new(1.0, theme.primary());
        painter.vline(lay.x(at as f64), lay.lanes.y_range(), stroke);
    }
    if let Some(band) = hand.and_then(|hand| hand.band(lay)) {
        let ink = theme.primary();
        painter.rect(
            band,
            0.0,
            ink.gamma_multiply(0.12),
            Stroke::new(1.0, ink),
            StrokeKind::Inside,
        );
    }
}

/// What a drag comes to, beside the hand and out of its way.
fn pill(ui: &Ui, lay: &Lay, theme: &Theme, hand: Pos2, said: &str) {
    let whole = lay.ruler.union(lay.lanes);
    let painter = ui.painter().with_clip_rect(whole);
    let font = theme::ui_font(theme::FONT_BASE - 1.0);
    let text = painter.layout_no_wrap(said.to_owned(), font, theme.text_primary());
    let size = text.size() + vec2(12.0, 6.0);
    let corner = hand + vec2(14.0, -size.y - 10.0);
    let most = whole.max - size - vec2(2.0, 2.0);
    let corner = corner.max(whole.min + vec2(2.0, 2.0)).min(most);
    let rect = Rect::from_min_size(corner, size);
    painter.rect(
        rect,
        theme::RADIUS_SM,
        theme.bg_header(),
        Stroke::new(1.0, theme.border_normal()),
        StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(6.0, 3.0), text, theme.text_primary());
}

/// The field something is typed in, and what it says once that is said.
fn rename_field(ui: &mut Ui, rect: Rect, desk: &mut Desk) -> Option<String> {
    let (name, size) = match desk.rows.rename.as_ref()?.of {
        Named::Time => ("Go to", 1.0),
        Named::Row(_) | Named::Node(_) | Named::Hit(..) => ("Name", -0.5),
    };
    let font = theme::ui_font(theme::FONT_BASE + size);
    let said = Rename::field(&mut desk.rows.rename, ui, (rect, font), name);
    said.map(|done| done.text)
}

/// Say the name whose field was not drawn. Where what it is of is gone there is nothing to name.
fn say_unseen(acts: &mut Acts<'_, '_>) {
    let done = Rename::unseen(&mut acts.desk.rows.rename);
    let timeline = acts.view.timeline;
    match done.map(|done| (done.of, done.text)) {
        Some((Named::Row(id), text)) if timeline.row(id).is_some() => {
            acts.set_row(id, Some(&text), None);
        }
        Some((Named::Node(id), text)) => acts.name_node(id, &text),
        Some((Named::Hit(id, number), text)) => acts.name_event(id, number, &text),
        _ => {}
    }
}
