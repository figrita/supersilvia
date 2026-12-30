// SPDX-License-Identifier: AGPL-3.0-or-later

//! The way of a row into the patches: the dot at the right edge of its head, and under its name
//! the tag of what it goes into.
//!
//! **A dot is an output like a node's**, and the cable that begins or ends at it is the one in the
//! hand everywhere ([`crate::ui::held`]). An automation or action row is a node and has its port. A row of
//! clips has a tag, which is there while it has a cable, so a first one begins at the row itself
//! ([`End::Tag`]). One of captions has two, its picture and its words, and a dot for each.

use super::acts::Acts;
use super::heads;
use super::lay::Lay;
use crate::graph::PortType::{self, ListNumber, UniformNumber};
use crate::graph::{Graph, Node, NodeId, PortRef};
use crate::nodes::{noterow, tag};
use crate::timeline::tag::{Gives, Of};
use crate::timeline::{Clip, Row, Source, Timeline};
use crate::ui::held::{End, HeldCable};
use crate::ui::node_widget::{self, DotLook, Offer};
use crate::ui::theme;
use eframe::egui::{
    Align2, CursorIcon, Id, Pos2, Rangef, Rect, Sense, Ui, UiBuilder, WidgetType, pos2, vec2,
};

/// The room for how many more patches a row goes into, beside the first one's tag.
const MORE_ROOM: f32 = 26.0;

/// What a tag that gives this carries, as its cable is drawn. Sounds are drawn as the number they are
/// in most inputs, since an input for a sound takes one too.
pub(in crate::ui::timeline) fn carried(gives: Gives) -> PortType {
    let (def, key) = tag::of(gives, UniformNumber);
    def.output(key).map_or(UniformNumber, |port| port.ty)
}

/// What a row of clips goes into the patches as, each with what it is then: a picture or how loud it
/// is, and the words of captions.
pub(super) fn ways(row: &Row) -> impl Iterator<Item = (Gives, Of)> {
    let words = (row.captions.is_some()).then_some((Gives::Words, Of::Words(row.id)));
    std::iter::once((row.kind.into(), Of::Row(row.id))).chain(words)
}

/// Whether this clip is a Sound Out, which is no part of what its row goes into the patches as.
pub(super) fn plays_itself(graph: &Graph, clip: &Clip) -> bool {
    let Source::Heard(node) = clip.source else {
        return false;
    };
    graph.get(node).is_some_and(|node| !node.def.sounds())
}

fn is_cabled(graph: &Graph, port: PortRef) -> bool {
    graph.targets_of(port).next().is_some()
}

/// The ways out of a row that is a node: what each cable comes out of, what it carries to most inputs,
/// and what that is called after the row's name.
pub(in crate::ui) fn ways_of(
    row: NodeId,
    node: &Node,
) -> impl Iterator<Item = (End, PortType, &'static str)> {
    let port = |key| End::Port(PortRef::new(row, key));
    let first = node.def.outputs.first();
    if node.notes().is_some() {
        vec![
            (End::Notes(row), PortType::Notes, ""),
            (port(noterow::VELOCITY), ListNumber, " · Velocity"),
        ]
    } else {
        let out = first.map(|out| (port(out.key), out.ty, ""));
        out.into_iter().collect()
    }
    .into_iter()
}

/// One way out of a row.
pub(super) struct Out {
    end: End,
    ty: PortType,
    /// The ports its cables come from: a row of sounds has two, its sound and how loud it is.
    from: Vec<PortRef>,
}

impl Out {
    /// Every one of a row of clips.
    pub fn all(graph: &Graph, timeline: NodeId, row: &Row) -> impl Iterator<Item = Self> {
        ways(row).map(move |(gives, of)| {
            let ty = carried(gives);
            let tag = graph.tags_of(timeline).find(|(_, held)| **held == of);
            let ports = tag.and_then(|(id, _)| Some((id, graph.get(id)?.def.outputs)));
            let ports = ports
                .into_iter()
                .flat_map(|(id, outs)| outs.iter().map(move |o| PortRef::new(id, o.key)));
            Self {
                end: End::Tag { timeline, of },
                ty,
                from: ports.filter(|port| is_cabled(graph, *port)).collect(),
            }
        })
    }

    /// Every one of a row that is a node: one, and of notes a second, which is how hard each is
    /// played.
    pub fn of_row(graph: &Graph, row: NodeId) -> Vec<Self> {
        let Some(node) = graph.get(row).filter(|node| node.notes().is_some()) else {
            return vec![Self::of_node(graph, row)];
        };
        let cabled = |keys: &'static [&'static str]| {
            let ports = keys.iter().map(|key| PortRef::new(row, key));
            ports.filter(|port| is_cabled(graph, *port)).collect()
        };
        let from = [
            cabled(&[noterow::NOTES, noterow::PITCH, noterow::GATE]),
            cabled(&[noterow::VELOCITY]),
        ];
        let outs = ways_of(row, node).zip(from);
        outs.map(|((end, ty, _), from)| Self { end, ty, from })
            .collect()
    }

    /// That of a row that is a node with one port.
    pub fn of_node(graph: &Graph, row: NodeId) -> Self {
        let port = graph.get(row).and_then(|node| node.def.outputs.first());
        let (key, ty) = port.map_or(("", UniformNumber), |port| (port.key, port.ty));
        let port = PortRef::new(row, key);
        Self {
            end: End::Port(port),
            ty,
            from: Vec::from_iter(is_cabled(graph, port).then_some(port)),
        }
    }

    /// Whether it goes anywhere.
    pub fn is_tagged(&self) -> bool {
        !self.from.is_empty()
    }

    /// Where it goes: one port of each node.
    fn into(&self, graph: &Graph) -> Vec<PortRef> {
        let mut into: Vec<PortRef> = Vec::new();
        for to in self.from.iter().flat_map(|from| graph.targets_of(*from)) {
            if into.iter().all(|seen| seen.node != to.node) {
                into.push(to);
            }
        }
        into
    }

    /// The tag of the first node it goes into, and how many more there are, which says them all.
    pub fn tag(&self, ui: &mut Ui, room: Rangef, y: f32, acts: &mut Acts<'_, '_>) {
        let frame = acts.view.frame;
        let into = self.into(acts.view.graph);
        let Some((from, (first, rest))) = self.from.first().zip(into.split_first()) else {
            return;
        };
        let left = room.span() - if rest.is_empty() { 0.0 } else { MORE_ROOM };
        let (at, end) = (pos2(room.min, y), ([*from, *first], self.ty, false));
        let fx = &mut acts.out.effects;
        let drawn = crate::ui::far_end(ui, at, frame, end, (1.0, Some(left)), fx);
        if let Some(first) = drawn.map(|tag| tag.rect).filter(|_| !rest.is_empty()) {
            let more = Rect::from_x_y_ranges(first.max.x..=room.max, first.y_range());
            let ink = acts.view.theme.tag_text(self.ty);
            let font = theme::ui_font(theme::FONT_TINY);
            let (at, said) = (
                more.left_center() + vec2(5.0, 0.0),
                format!("+{}", rest.len()),
            );
            ui.painter().text(at, Align2::LEFT_CENTER, &said, font, ink);
            let rest = named(acts, rest);
            let response = ui.interact(more, ui.id().with(("more", from.node)), Sense::hover());
            crate::ui::accessible(&response, WidgetType::Label, format!("{said}: {rest}"));
            response.on_hover_text(rest);
        }
    }
}

/// These nodes, and where they are, a line each.
fn named(acts: &Acts<'_, '_>, into: &[PortRef]) -> String {
    let names = into.iter();
    let names = names.filter_map(|to| crate::ui::far_name(acts.view.frame, *to));
    names.collect::<Vec<_>>().join("\n")
}

/// Every row's dots, over the line the rows begin at.
pub(super) fn show(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>, timeline: &Timeline) {
    let both = lay.heads.union(lay.lanes);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(both));
    ui.set_clip_rect(both.intersect(ui.clip_rect()));
    let (graph, node) = (acts.view.graph, acts.view.node);
    for lane in &lay.rows {
        if let Some(row) = timeline.row(lane.id) {
            let mut name = timeline.row_name(row.id);
            let less = row.clips.iter().any(|clip| plays_itself(graph, clip));
            let ways = Out::all(graph, node, row).zip(lay.dots(lane.rect, lane.ways));
            for (out, at) in ways {
                if out.ty.is_text() {
                    name.push_str(" · Text");
                }
                let id = ui.id().with(("dot", row.id, out.ty.is_text()));
                dot(&ui, (id, at), acts, (&name, &out, less));
            }
        }
    }
    for (row, dots) in lay.node_dots() {
        let name = graph.get(row).and_then(Node::row_name);
        let name = heads::called(name.unwrap_or_default(), row);
        let outs = Out::of_row(graph, row);
        for (nth, (out, at)) in outs.iter().zip(dots).enumerate() {
            let of = if nth > 0 { "velocity of " } else { "" };
            let id = ui.id().with(("dot", row, nth));
            dot(&ui, (id, at), acts, (&format!("{of}{name}"), out, false));
        }
    }
    if let Some(End::Tag {
        timeline: of,
        of: Of::Clips(clips),
    }) = acts.view.held.map(|h| &h.end)
        && *of == node
        && let Some((row, clip)) = clips.iter().find_map(|id| timeline.find(*id))
        && let Some(lane) = lay.rows.iter().find(|lane| lane.id == row.id)
    {
        // The middle of what is seen of it.
        let seen = lay.clip(lane, clip).intersect(lay.lanes);
        acts.out.wire = Some(lay.lanes.clamp(seen.center()));
    }
}

fn dot(
    ui: &Ui,
    (id, hit): (Id, Rect),
    acts: &mut Acts<'_, '_>,
    (name, out, less): (&str, &Out, bool),
) {
    let (view, at) = (acts.view, hit.center());
    if view.held.is_some_and(|held| held.end == out.end) {
        acts.out.wire = Some(ui.clip_rect().clamp(at));
    }
    if !hit.intersects(ui.clip_rect()) {
        return;
    }
    let response = ui.interact(hit, id, Sense::click_and_drag());
    let offer = view.held.map_or(Offer::None, |held| {
        held.offered(view.graph, &out.end, out.ty)
    });
    let called = format!("Drag {name} into a patch{}", offer.said());
    crate::ui::accessible(&response, WidgetType::Other, &called);
    crate::ui::cursor(&response, CursorIcon::Grab);
    let look = DotLook {
        several: false,
        ty: out.ty,
        offer,
        full: true,
        lit: response.hovered(),
        outline: None,
        fire: 0.0,
    };
    node_widget::dot(ui.painter(), at, 1.0, &look, view.theme);
    if response.drag_started() {
        acts.out.cable = Some(HeldCable::new(out.end.clone(), out.ty));
    }
    let let_go = ui.input(|i| i.pointer.any_released()) && ui.rect_contains_pointer(hit);
    if offer == Offer::Takes
        && let_go
        && let Some(to) = view.held.and_then(|held| held.end.port())
    {
        acts.out
            .effects
            .commands
            .push(out.end.cable_to(view.graph, to));
    }
    // As on any output.
    if response.secondary_clicked() {
        let cut = out.from.iter().copied();
        let cut = cut.map(crate::command::Command::DisconnectPort);
        acts.out.effects.commands.extend(cut);
    }
    let into = out.into(view.graph);
    let into = (!into.is_empty()).then(|| format!("\nInto {}", named(acts, &into)));
    let velocity = (out.end.port()).is_some_and(|port| port.key == noterow::VELOCITY);
    let what = if out.ty.is_text() {
        "Drag the text into a patch"
    } else if less {
        "Drag into a patch, without its Sound Out clips"
    } else if matches!(out.end, End::Notes(_)) {
        "Notes\nDrag into a synth, or into a number for the pitches and a button for the gates"
    } else if velocity {
        "Velocity\nDrag into a patch: how hard each voice is played"
    } else {
        "Drag into a patch"
    };
    response.on_hover_text(format!("{what}{}", into.unwrap_or_default()));
}

/// Where the wire in the hand is drawn over a timeline: from the dot or the clip it came out of, to
/// the pointer.
pub(in crate::ui::timeline) fn wire(ui: &Ui, held: &HeldCable, from: Option<Pos2>, droop: bool) {
    if let Some((from, to)) = from.or(held.through).zip(ui.ctx().pointer_latest_pos()) {
        held.paint(ui.painter(), (from, to), droop);
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
}
