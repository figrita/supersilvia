// SPDX-License-Identifier: AGPL-3.0-or-later

//! What goes into a row to be recorded: the field for it in the row's head, the button that arms the
//! row, the menu it is chosen from, and the take as it grows.
//!
//! **What goes in is a cable**, so the field has a port in it, and a cable in the hand is let go of on
//! it. It is a recess, where what the row goes into is a raised button, so the two are told apart by
//! their shape.
//!
//! **Red is for recording and nothing else here.** A row that is armed has a full dot, one that is not
//! has a ring, and the take is red until it is a clip.

use super::acts::Acts;
use super::clips::Drawing;
use super::lay::{Lane, Lay};
use super::menus::{entry, radio};
use crate::command::{Command, RowSource};
use crate::graph::PortType::SoundNumber as Sound;
use crate::graph::{Graph, NodeId, PortRef, PortType};
use crate::nodes::noterow;
use crate::nodes::rowinput::{self, HEAR, LEFT};
use crate::nodes::sound::Role;
use crate::nodes::{NodeDef, OFF, ON};
use crate::timeline::notes::Note;
use crate::timeline::tag::Of;
use crate::timeline::wave::Wave;
use crate::timeline::{Frames, Row, RowId, RowKind, Timeline};
use crate::ui::held::End;
use crate::ui::icon::{self, Icon};
use crate::ui::plug::{self, DotLook, Hole, Offer, Plug};
use crate::ui::{surface, theme};
use eframe::egui::{
    Checkbox, CornerRadius, Id, Painter, Popup, Rangef, Rect, Response, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo, WidgetType, pos2, vec2,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

/// How far the two lines of a head are apart, and how tall the field on the second is.
pub(super) const LINE: f32 = 20.0;
const TALL: f32 = 17.0;

/// The room for the button that arms a row of notes.
pub(super) const RING: f32 = 20.0;

/// The middle of its port, from its left, and how wide the icon beside that is.
const PORT: f32 = 10.0;
const ICON: f32 = 12.0;

/// How thick the line under a head is that says how loud what goes in is.
const LOUD: f32 = 3.0;

/// How tall a list of patches or their sounds is at most.
const LIST: f32 = 360.0;

/// What is armed and recorded of one timeline.
#[derive(Debug, Clone, Default)]
pub struct Takes {
    pub armed: BTreeSet<RowId>,
    /// The rows of notes that are.
    pub notes: BTreeSet<NodeId>,
    /// It is being recorded, until the clips are there.
    pub records: bool,
    pub roll: Option<Roll>,
}

impl Takes {
    /// Whether any row is armed.
    fn is_ready(&self) -> bool {
        !self.armed.is_empty() || !self.notes.is_empty()
    }
}

/// What a timeline that is recorded has so far.
#[derive(Debug, Clone)]
pub struct Roll {
    /// The frames that are recorded, and with no end where it goes on until it is stopped.
    pub range: (Frames, Option<Frames>),
    /// The wave of each row, and how many seconds of it are from before the first frame.
    pub waves: Vec<(RowId, Arc<Mutex<Wave>>, f64)>,
    /// The notes each row of them has.
    pub notes: Vec<(NodeId, Vec<Note>)>,
}

/// What a row is asked to do.
#[derive(Clone, Copy)]
pub enum RowAsk {
    Arm(RowId, bool),
    /// Have a new node of this kind go into it.
    New(RowId, &'static NodeDef),
    ArmNotes(NodeId, bool),
    /// Have a new keyboard go into this row of notes.
    Keyboard(NodeId),
}

fn input(acts: &Acts<'_, '_>, row: RowId) -> Option<NodeId> {
    acts.view.graph.input_of(acts.view.node, row)
}

/// The ports at the two ends of the cable into this row.
fn cable(graph: &Graph, input: NodeId) -> Option<[PortRef; 2]> {
    let near = PortRef::new(input, LEFT);
    Some([near, graph.source_of(near)?])
}

/// Whether anything goes into this row.
fn is_fed(acts: &Acts<'_, '_>, row: &Row) -> bool {
    input(acts, row.id).is_some_and(|id| cable(acts.view.graph, id).is_some())
}

/// The field in the head of a row that says what goes into it: a recess with a port in it, a ring
/// until it is fed.
struct Slot<'s> {
    ty: PortType,
    /// The row, as its button is called.
    name: &'s str,
    /// The port that what goes in comes from.
    from: Option<PortRef>,
    /// A cable in the hand goes in here.
    takes: bool,
}

fn slot(ui: &Ui, acts: &Acts<'_, '_>, (id, rect): (Id, Rect), slot: &Slot<'_>) -> Response {
    let (view, theme) = (acts.view, acts.view.theme);
    let response = ui.interact(rect, id, Sense::click());
    let far = |from: PortRef| crate::ui::far_name(view.frame, from);
    let far = slot.from.and_then(far);
    let what = far.as_deref().unwrap_or("nothing");
    crate::ui::accessible(
        &response,
        WidgetType::Button,
        format!("Input of {}: {what}", slot.name),
    );
    crate::ui::pointing(&response);
    let painter = ui.painter();
    surface::recessed(painter, rect, theme::RADIUS_SM, theme.well(), theme.edge());
    surface::lip(painter, rect, theme);
    let offer = match (slot.takes, view.held.is_some()) {
        (true, _) => Offer::Takes,
        (false, true) => Offer::Refuses,
        (false, false) => Offer::None,
    };
    let look = DotLook {
        hole: Some(Hole::only(slot.ty)),
        plug: slot.from.map(|_| Plug::new(slot.ty)),
        offer,
        ..DotLook::default()
    };
    let y = rect.center().y;
    plug::dot(painter, pos2(rect.min.x + PORT, y), 1.0, &look, theme);
    let mut words = rect.with_min_x(rect.min.x + 2.0 * PORT);
    words.max.x -= 4.0;
    let node = slot.from.and_then(|from| view.graph.get(from.node));
    if let Some(node) = node {
        let at = pos2(words.min.x + ICON * 0.5, y);
        crate::ui::emoji::paint(painter, at, ICON, node.def.icon, theme.text_primary());
        words.min.x += ICON + 4.0;
    }
    let said = slot
        .from
        .and_then(|from| crate::ui::far_label(view.frame, from));
    let ink = match (&said, response.hovered()) {
        (_, true) => theme.text_primary(),
        (Some(_), false) => theme.text_secondary(),
        (None, false) => theme.text_muted(),
    };
    let font = theme::ui_font(theme::FONT_TINY);
    let said = said.unwrap_or_else(|| "Input".to_owned());
    let said = super::clips::cut_off(painter, said, font, ink, words.width());
    painter.galley(pos2(words.min.x, y - said.size().y * 0.5), said, ink);
    let tip = far.map_or_else(
        || "Choose what to record".to_owned(),
        |far| format!("Records {far}"),
    );
    if view.held.is_none() {
        return response.on_hover_text(tip);
    }
    response
}

/// Where that is under the name in a head this tall, from `left` to the row's button.
pub(super) fn under(head: Rect, (left, right): (f32, f32)) -> Option<Rect> {
    (head.height() >= 2.0 * LINE).then(|| {
        let y = head.center().y + LINE * 0.5 - 2.0;
        Rect::from_x_y_ranges(left..=right, Rangef::point(y).expand(TALL * 0.5))
    })
}

/// What goes into a row of sounds.
pub(super) fn sounds(ui: &Ui, acts: &mut Acts<'_, '_>, (row, name): (&Row, &str), rect: Rect) {
    let from = input(acts, row.id).and_then(|id| cable(acts.view.graph, id));
    let is = Slot {
        ty: Sound,
        name,
        from: from.map(|[_, from]| from),
        takes: acts.open() && offered(acts, row).is_some(),
    };
    let id = ui.id().with(("row input", row.id));
    let response = slot(ui, acts, (id, rect), &is);
    if acts.open() && acts.view.held.is_none() {
        Popup::menu(&response).show(|ui| choose(ui, acts, row, false));
    }
}

/// What goes into a row of notes, which is a node and has the port itself.
pub(super) fn notes(ui: &Ui, acts: &mut Acts<'_, '_>, (row, name): (NodeId, &str), rect: Rect) {
    let (graph, to) = (acts.view.graph, PortRef::new(row, noterow::INPUT));
    let held = acts.view.held.and_then(|held| match held.end {
        End::Port(from) => graph.can_connect(from, to).ok().map(|()| from),
        End::Tag { .. } => None,
    });
    let held = held.filter(|_| acts.open());
    let is = Slot {
        ty: PortType::Notes,
        name,
        from: graph.source_of(to),
        takes: held.is_some(),
    };
    let id = ui.id().with(("row input", row));
    let response = slot(ui, acts, (id, rect), &is);
    if let Some(from) = held {
        let lands = acts.view.held.is_some_and(|held| held.lets_go(ui));
        if lands && ui.rect_contains_pointer(rect.expand(4.0)) {
            acts.out.plugged = true;
            let connect = Command::Connect { from, to };
            acts.out.effects.commands.push(connect);
        }
    } else if acts.open() && acts.view.held.is_none() {
        Popup::menu(&response).show(|ui| choose_notes(ui, acts, to, false));
    }
}

/// The entry of an input's menu that shows where what goes in comes from.
fn go(ui: &mut Ui, acts: &mut Acts<'_, '_>, from: Option<PortRef>) {
    let frame = acts.view.frame;
    let to = from.and_then(|from| Some((from, crate::ui::far_name(frame, from)?)));
    if let Some((from, name)) = to {
        if entry(ui, &format!("Go to {name}"), None, true) {
            let home = crate::ui::tag_home(frame, from.node);
            acts.out.effects.navigate = home.map(|(home, _)| (home.id, from.node));
            ui.close();
        }
        ui.separator();
    }
}

/// The menu of what can go into a row of notes: all that gives them, on the canvases and the timelines.
/// `arms` it for what is chosen.
fn choose_notes(ui: &mut Ui, acts: &mut Acts<'_, '_>, to: PortRef, arms: bool) {
    ui.set_min_width(170.0);
    let graph = acts.view.graph;
    let now = graph.source_of(to);
    go(ui, acts, now);
    if radio(ui, "Nothing", now.is_none(), true) {
        if now.is_some() {
            acts.out.effects.commands.push(Command::Disconnect { to });
        }
        ui.close();
    }
    ui.separator();
    if entry(ui, "New Notes from a keyboard", None, true) {
        acts.out.asked.push(RowAsk::Keyboard(to.node));
        if arms {
            acts.out.asked.push(RowAsk::ArmNotes(to.node, true));
        }
        ui.close();
    }
    let from = graph.iter().filter_map(|(id, node)| {
        let port = node.def.outputs.iter().find(|out| out.ty.is_notes())?;
        let from = PortRef::new(id, port.key);
        let free = now == Some(from) || graph.can_connect(from, to).is_ok();
        let name = match node.row_name() {
            Some(row) => {
                let (home, _) = crate::ui::tag_home(acts.view.frame, id)?;
                let is_here = graph
                    .timeline_of(id)
                    .is_some_and(|(on, _)| on == acts.view.node);
                if is_here {
                    row.to_owned()
                } else {
                    format!("{row} on {}", home.name)
                }
            }
            None => crate::ui::far_name(acts.view.frame, from)?,
        };
        (free && id != to.node).then_some((from, name))
    });
    let from: Vec<_> = from.collect();
    ScrollArea::vertical().max_height(LIST).show(ui, |ui| {
        for (from, name) in from {
            if radio(ui, &name, now == Some(from), true) {
                let connect = Command::Connect { from, to };
                acts.out.effects.commands.push(connect);
                if arms {
                    acts.out.asked.push(RowAsk::ArmNotes(to.node, true));
                }
                ui.close();
            }
        }
    });
}

/// The button that arms the row. With nothing to record it asks for that first, and arms the row for
/// what is chosen.
pub(super) fn arm(ui: &Ui, acts: &mut Acts<'_, '_>, (row, name): (&Row, &str), rect: Rect) {
    let on = acts.view.takes.armed.contains(&row.id);
    let fed = is_fed(acts, row);
    let response = ring(
        ui,
        acts,
        (ui.id().with(("row arm", row.id)), rect),
        name,
        (on, fed),
    );
    if !fed && acts.open() {
        Popup::menu(&response).show(|ui| choose(ui, acts, row, true));
    } else if response.clicked() {
        acts.out.asked.push(RowAsk::Arm(row.id, !on));
    }
}

/// The same of a row of notes.
pub(super) fn arm_notes(ui: &Ui, acts: &mut Acts<'_, '_>, (row, name): (NodeId, &str), rect: Rect) {
    let on = acts.view.takes.notes.contains(&row);
    let to = PortRef::new(row, noterow::INPUT);
    let fed = acts.view.graph.source_of(to).is_some();
    let response = ring(
        ui,
        acts,
        (ui.id().with(("row arm", row)), rect),
        name,
        (on, fed),
    );
    if !fed && acts.open() {
        Popup::menu(&response).show(|ui| choose_notes(ui, acts, to, true));
    } else if response.clicked() {
        acts.out.asked.push(RowAsk::ArmNotes(row, !on));
    }
}

/// The button itself: a dot where the row is armed, a ring where it is not.
fn ring(
    ui: &Ui,
    acts: &Acts<'_, '_>,
    (id, rect): (Id, Rect),
    name: &str,
    (on, fed): (bool, bool),
) -> Response {
    let theme = acts.view.theme;
    let side = 22.0_f32.min(rect.height() - 2.0).min(rect.width());
    let square = Rect::from_center_size(rect.center(), vec2(side, side));
    let response = ui.interact(square, id, Sense::click());
    let does = if on { "Disarm" } else { "Arm" };
    response.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::Button,
            acts.open(),
            on,
            format!("{does} {name}"),
        )
    });
    crate::ui::pointing(&response);
    if response.hovered() {
        ui.painter()
            .rect_filled(square, theme::RADIUS_SM, theme.bg_interactive());
    }
    let (icon, ink) = match (on, response.hovered()) {
        (true, _) => (Icon::Dot, theme.recording()),
        (false, true) => (Icon::Ring, theme.recording()),
        (false, false) => (Icon::Ring, theme.text_muted()),
    };
    icon::paint(ui.painter(), square.shrink(1.0), icon, ink);
    response.on_hover_text(match (on, fed) {
        (true, _) => "Do not record into this row",
        (false, true) => "Record into this row",
        (false, false) => "Record into this row: choose what",
    })
}

/// How loud what goes into an armed row is, along the foot of its head.
pub(super) fn loudness(ui: &Ui, acts: &Acts<'_, '_>, row: &Row, head: Rect) {
    let loud = input(acts, row.id).and_then(|id| acts.view.frame.loud.get(&id));
    let Some(loud) = loud.filter(|_| acts.view.takes.armed.contains(&row.id)) else {
        return;
    };
    let most = loud.sides[0].max(loud.sides[1]).min(1.0);
    if most <= 0.0 {
        return;
    }
    let foot = head.max.y - 1.0;
    let mut bar = Rect::from_x_y_ranges(head.x_range(), foot - LOUD..=foot);
    // As far along as the wave of it is tall.
    bar.max.x = bar.min.x + bar.width() * most.powf(0.55);
    let theme = acts.view.theme;
    let ink = if loud.is_over() {
        theme.danger()
    } else {
        super::clips::wave_ink(theme)
    };
    ui.painter().rect_filled(bar, 0.0, ink);
    ui.ctx().request_repaint();
}

/// What the cable in the hand would have go into this row.
fn offered(acts: &Acts<'_, '_>, row: &Row) -> Option<RowSource> {
    let graph = acts.view.graph;
    match &acts.view.held?.end {
        End::Port(from) => {
            let port = graph.get(from.node)?.output(from.key)?;
            port.ty.is_sound().then_some(RowSource::Port(*from))
        }
        End::Tag {
            timeline,
            of: Of::Row(of),
        } => {
            let held = graph.get(*timeline)?.timeline()?;
            let sounds = held.row(*of)?.kind == RowKind::Sound;
            let own = *timeline == acts.view.node && *of == row.id;
            (sounds && !own).then_some(RowSource::Row(*timeline, *of))
        }
        End::Tag { .. } => None,
    }
}

/// Take the cable in the hand where it is let go of on the head of a sound row.
pub(super) fn land(
    ui: &Ui,
    lay: &Lay,
    acts: &mut Acts<'_, '_>,
    row: &Row,
    (head, field): (Rect, Option<Rect>),
) {
    if row.kind != RowKind::Sound || !acts.open() {
        return;
    }
    let Some(from) = offered(acts, row) else {
        return;
    };
    let on = ui.rect_contains_pointer(head)
        && ui
            .ctx()
            .pointer_latest_pos()
            .is_some_and(|at| !lay.on_button(at));
    let ink = acts.view.theme.port(Sound);
    let line = Stroke::new(if on { 2.0 } else { 1.0 }, ink);
    // Anywhere on the head will do, and the field is where it goes.
    let place = field.unwrap_or(head.shrink(1.0));
    ui.painter()
        .rect_stroke(place, theme::RADIUS_SM, line, StrokeKind::Inside);
    if on && acts.view.held.is_some_and(|held| held.lets_go(ui)) {
        acts.out.plugged = true;
        feed(acts, row.id, from);
    }
}

fn feed(acts: &mut Acts<'_, '_>, row: RowId, from: RowSource) {
    let timeline = acts.view.node;
    let feed = Command::RowInput {
        timeline,
        row,
        from,
    };
    acts.out.effects.commands.push(feed);
}

/// The entries of a row's own menu that are about its input.
pub(super) fn entries(ui: &mut Ui, acts: &mut Acts<'_, '_>, row: &Row) {
    let open = acts.open();
    ui.add_enabled_ui(open, |ui| {
        icon::submenu_button(ui, "Input", |ui| choose(ui, acts, row, false));
    });
    let Some(id) = input(acts, row.id) else {
        return;
    };
    // Only what comes in from outside howls, and only that is asked about.
    let Some(node) = acts.view.graph.get(id) else {
        return;
    };
    if rowinput::ears(acts.view.graph, id).is_empty() {
        return;
    }
    let mut on = node.option(HEAR) != OFF;
    let tick = ui.add_enabled(open, Checkbox::new(&mut on, "Hear the microphone"));
    crate::ui::pointing(&tick);
    let tick = tick.on_hover_text(
        "Send it to the speakers while the row is armed. Wear headphones, or it howls.",
    );
    if tick.clicked() {
        acts.out.effects.commands.push(Command::SetOption {
            node: id,
            key: HEAR,
            value: if on { ON } else { OFF }.to_owned(),
        });
        ui.close();
    }
}

/// A sound that a patch has: the port, and what it is called there.
type Heard = (PortRef, String);

/// What there is to record: the inputs from outside, and each patch with its sounds, the ones it is
/// heard by first.
fn there_is(graph: &Graph) -> (Vec<Heard>, Vec<(String, Vec<Heard>)>) {
    let (mut outside, mut patches) = (Vec::new(), Vec::new());
    let mut seen = BTreeSet::new();
    for on in graph.workspaces().iter().filter(|w| w.kind.is_canvas()) {
        let (mut ends, mut others) = (Vec::new(), Vec::new());
        let mut count: HashMap<&str, usize> = HashMap::new();
        for (id, node) in graph.on_workspace(on.id) {
            let sounds = node.def.outputs.iter().filter(|out| out.ty.is_sound());
            let sounds: Vec<_> = sounds.collect();
            if sounds.is_empty() || !seen.insert(id) {
                continue;
            }
            let from = PortRef::new(id, sounds[0].key);
            if rowinput::own(node).is_some() {
                outside.push((from, format!("{} on {}", node.def.label, on.name)));
                continue;
            }
            let nth = count.entry(node.def.label).or_default();
            *nth += 1;
            let name = match nth {
                1 => node.def.label.to_owned(),
                _ => format!("{} {nth}", node.def.label),
            };
            // Its two sides are one sound.
            if matches!(node.def.sound, Some(Role::Ends(_))) {
                ends.push((from, name));
                continue;
            }
            let many = sounds.len() > 1;
            others.extend(sounds.into_iter().map(|out| {
                let name = if many {
                    format!("{name} · {}", out.label)
                } else {
                    name.clone()
                };
                (PortRef::new(id, out.key), name)
            }));
        }
        ends.append(&mut others);
        if !ends.is_empty() {
            patches.push((on.name.clone(), ends));
        }
    }
    (outside, patches)
}

/// The sound rows of this timeline but this one, and those of the others.
fn rows(graph: &Graph, (node, row): (NodeId, RowId)) -> Vec<(NodeId, RowId, String)> {
    let mut found = Vec::new();
    for on in graph.workspaces() {
        let Some((id, timeline)) = graph.timeline_on(on.id) else {
            continue;
        };
        let sounds = timeline.rows.iter().filter(|r| r.kind == RowKind::Sound);
        for other in sounds.filter(|r| (id, r.id) != (node, row)) {
            let name = timeline.row_name(other.id);
            let name = if id == node {
                name
            } else {
                format!("{name} on {}", on.name)
            };
            found.push((id, other.id, name));
        }
    }
    found.sort_by_key(|(id, ..)| *id != node);
    found
}

/// The menu of what can go into a row. `arms` it for what is chosen.
fn choose(ui: &mut Ui, acts: &mut Acts<'_, '_>, row: &Row, arms: bool) {
    ui.set_min_width(170.0);
    let graph = acts.view.graph;
    let now = input(acts, row.id).and_then(|id| cable(graph, id));
    let now = now.map(|[_, from]| from);
    let row_now = now.and_then(|from| match graph.get(from.node)?.tag()? {
        Of::Row(of) => Some((graph.timeline_of(from.node)?.0, *of)),
        _ => None,
    });
    let mut chosen = None;
    go(ui, acts, now);
    if radio(ui, "Nothing", now.is_none(), true) {
        chosen = Some(RowSource::Nothing);
    }
    ui.separator();
    let (outside, patches) = there_is(graph);
    for (from, name) in &outside {
        if radio(ui, name, now == Some(*from), true) {
            chosen = Some(RowSource::Port(*from));
        }
    }
    for def in rowinput::OUTSIDE {
        if entry(ui, &format!("New {}", def.label), None, true) {
            acts.out.asked.push(RowAsk::New(row.id, def));
            if arms {
                acts.out.asked.push(RowAsk::Arm(row.id, true));
            }
            ui.close();
        }
    }
    let rows = rows(graph, (acts.view.node, row.id));
    if !rows.is_empty() {
        ui.separator();
    }
    for (timeline, of, name) in rows {
        if radio(ui, &name, row_now == Some((timeline, of)), true) {
            chosen = Some(RowSource::Row(timeline, of));
        }
    }
    if !patches.is_empty() {
        ui.separator();
    }
    ScrollArea::vertical().max_height(LIST).show(ui, |ui| {
        for (name, sounds) in patches {
            icon::submenu_button(ui, &name, |ui| {
                ScrollArea::vertical().max_height(LIST).show(ui, |ui| {
                    for (from, name) in sounds {
                        if radio(ui, &name, now == Some(from), true) {
                            chosen = Some(RowSource::Port(from));
                        }
                    }
                });
            });
        }
    });
    if let Some(from) = chosen {
        let arms = arms && from != RowSource::Nothing;
        feed(acts, row.id, from);
        if arms {
            acts.out.asked.push(RowAsk::Arm(row.id, true));
        }
        ui.close();
    }
}

/// Over the rows: what is recorded so far, each on its row up to the playhead.
pub(super) fn growing(ui: &Ui, drawing: &Drawing<'_, '_>, place: f64) {
    let (view, lay) = (drawing.view, drawing.lay);
    let Some(roll) = &view.takes.roll else {
        return;
    };
    let painter = ui.painter().with_clip_rect(lay.lanes);
    for (row, wave, before) in &roll.waves {
        let lane = lay.rows.iter().find(|lane| lane.id == *row);
        if let Some(lane) = lane.filter(|lane| lane.rect.intersects(lay.lanes)) {
            let wave = wave.lock().unwrap_or_else(PoisonError::into_inner);
            grown(&painter, drawing, lane, (&wave, *before), (roll, place));
        }
    }
    ui.ctx().request_repaint();
}

fn grown(
    painter: &Painter,
    drawing: &Drawing<'_, '_>,
    lane: &Lane,
    (wave, before): (&Wave, f64),
    (roll, place): (&Roll, f64),
) {
    let (lay, theme) = (drawing.lay, drawing.view.theme);
    let (from, to) = roll.range;
    let end = to.map_or(place, |to| place.min(to as f64));
    if end <= from as f64 {
        return;
    }
    let ink = theme.recording();
    let rect = Rect::from_x_y_ranges(lay.x(from as f64)..=lay.x(end), lane.rect.y_range());
    let rect = rect.shrink2(vec2(0.0, 2.0));
    let round = CornerRadius::same(if rect.width() > 6.0 {
        theme::RADIUS_SM
    } else {
        0
    });
    painter.rect_filled(rect, round, theme.bg_sunken().lerp_to_gamma(ink, 0.22));
    let seen = rect.intersect(lay.lanes);
    // Where the clip has its wave, so that it is no taller or lower once it is one.
    let room = super::clips::wave_room(rect);
    if seen.is_positive() && room.height() + 4.0 >= super::clips::DEEP {
        let fps = drawing.timeline.fps;
        let second = |x: f32| before + fps.seconds(1) * f64::from((x - rect.min.x) / lay.scale);
        let first = (seen.min.x - rect.min.x).floor() as i64;
        let last = (seen.max.x - rect.min.x).ceil() as i64;
        painter.add(crate::ui::wave::strip(room, first..=last, |column| {
            let x = rect.min.x + column as f32;
            (wave.between(second(x), second(x + 1.0)), ink)
        }));
    }
    painter.rect_stroke(rect, round, Stroke::new(1.0, ink), StrokeKind::Inside);
}

/// Whether the clips on a row are silent, since what goes into it is heard instead.
pub(super) fn is_armed(takes: &Takes, row: &Row) -> bool {
    takes.armed.contains(&row.id)
}

/// Whether the range is what is recorded.
pub(super) fn is_marked(takes: &Takes, timeline: &Timeline) -> bool {
    timeline.range.is_some() && (takes.records || takes.is_ready())
}

/// The Record button: a red dot in the bar, on a red ground while it records.
pub(super) fn record(ui: &mut Ui, acts: &mut Acts<'_, '_>) -> Response {
    let takes = &acts.view.takes;
    let on = takes.records;
    let theme = acts.view.theme;
    let high = ui.spacing().interact_size.y;
    let (does, says) = if on {
        ("Stop recording", "Stop, and keep what was recorded")
    } else {
        ("Record", "Record into the rows that are armed")
    };
    let button = eframe::egui::Button::new("").min_size(vec2(high, high));
    let response = surface::RaisedButton::raised_enabled(ui, true, button);
    let square = response.rect;
    let ink = if on {
        ui.painter()
            .rect_filled(square, theme::RADIUS_SM, theme.recording());
        theme.text_primary()
    } else if !takes.is_ready() && !response.hovered() {
        theme.recording().gamma_multiply(0.6)
    } else {
        theme.recording()
    };
    let side = Rect::from_center_size(square.center(), vec2(high, high));
    if on {
        let stop = Rect::from_center_size(square.center(), vec2(high, high) * 0.4);
        ui.painter().rect_filled(stop, 1.0, ink);
    } else {
        icon::paint(ui.painter(), side, Icon::Dot, ink);
    }
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, enabled, on, does));
    crate::ui::pointing(&response);
    let key = crate::ui::menu::said(ui.ctx(), &super::keys::RECORD);
    let response = response.on_hover_text(format!("{does} ({key})\n{says}"));
    if response.clicked() {
        acts.record();
    }
    response
}
