// SPDX-License-Identifier: AGPL-3.0-or-later

//! The way of a row into the patches: the button at the right of its head, which has a dot for what it
//! gives, how many cables that has where there are more than one, and opens on the list of them.
//!
//! **A dot is an output like a node's**, and the cable that is dragged from the button, or let go of on
//! it, is the one in the hand everywhere ([`crate::ui::held`]). A row that is a node has its ports: an
//! event row a dot for each of its three. A row of
//! clips has a tag, which is there while it has a cable, so a first one begins at the row itself
//! ([`End::Tag`]). One of captions has two, its picture and its words, and a dot for each.

use super::acts::Acts;
use super::heads;
use super::lay::Lay;
use crate::command::Command;
use crate::graph::PortType::{self, UniformNumber};
use crate::graph::{Graph, Node, NodeId, PortRef};
use crate::nodes::{actionrow, tag};
use crate::timeline::tag::{Gives, Of};
use crate::timeline::{Clip, Row, Source, Timeline};
use crate::ui::held::{End, HeldCable};
use crate::ui::icon::{self, Icon};
use crate::ui::plug::{self, DotLook, Offer, Plug};
use crate::ui::{Link, surface, theme};
use eframe::egui::{
    Align2, Atom, Button, CursorIcon, Id, Popup, PopupCloseBehavior, Pos2, Rect, Sense, Ui,
    UiBuilder, Vec2, WidgetType, pos2,
};

/// How wide the list of a row's cables is.
const LIST: f32 = 250.0;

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

/// One way out of a row.
pub(super) struct Out {
    end: End,
    ty: PortType,
    /// What it is of a row that has several, for its name.
    what: &'static str,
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
                what: if ty.is_text() { " · Text" } else { "" },
                from: ports.filter(|port| is_cabled(graph, *port)).collect(),
            }
        })
    }

    /// Every one of a row that is a node.
    pub fn of_node(graph: &Graph, row: NodeId) -> Vec<Self> {
        let ways = graph.get(row).into_iter().flat_map(Node::ways).enumerate();
        let ways = ways.map(|(nth, out)| {
            let port = PortRef::new(row, out.key);
            Self {
                end: End::Port(port),
                ty: out.ty,
                what: match (nth, out.key) {
                    (0, _) => "",
                    (_, actionrow::NAME) => " · Name",
                    _ => " · Progress",
                },
                from: Vec::from_iter(is_cabled(graph, port).then_some(port)),
            }
        });
        ways.collect()
    }

    /// What a cable of it carries, in a word.
    fn kind(&self) -> &'static str {
        match self.ty {
            // A row of clips that is a number is a row of sounds, which is both.
            UniformNumber if matches!(self.end, End::Tag { .. }) => "sound",
            UniformNumber => "number",
            PortType::VaryingColor => "picture",
            ty => ty.name(),
        }
    }

    /// Every input it goes into.
    fn into(&self, graph: &Graph) -> Vec<PortRef> {
        let targets = self.from.iter().flat_map(|from| graph.targets_of(*from));
        targets.collect()
    }
}

/// Every row's button.
pub(super) fn show(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>, timeline: &Timeline) {
    let both = lay.heads.union(lay.lanes);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(both));
    ui.set_clip_rect(both.intersect(ui.clip_rect()));
    let (graph, node) = (acts.view.graph, acts.view.node);
    for lane in &lay.rows {
        if let Some(row) = timeline.row(lane.id) {
            let name = timeline.row_name(row.id);
            let less = row.clips.iter().any(|clip| plays_itself(graph, clip));
            let ways: Vec<Out> = Out::all(graph, node, row).collect();
            let (id, at) = (
                ui.id().with(("cables", row.id)),
                lay.button(lane.rect, lane.ways),
            );
            button(&mut ui, (id, at), acts, (&name, &ways, less));
        }
    }
    for (row, at) in lay.node_buttons() {
        let name = graph.get(row).and_then(Node::row_name);
        let name = heads::called(name.unwrap_or_default(), row);
        let (id, out) = (ui.id().with(("cables", row)), Out::of_node(graph, row));
        if !out.is_empty() {
            button(&mut ui, (id, at), acts, (&name, &out, false));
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

/// The button of a row: a cable is dragged from it, or let go of on it, and a click opens the list.
fn button(
    ui: &mut Ui,
    (id, rect): (Id, Rect),
    acts: &mut Acts<'_, '_>,
    (name, ways, less): (&str, &[Out], bool),
) {
    let (view, theme) = (acts.view, acts.view.theme);
    let dots: Vec<Rect> = Lay::dots(rect, ways.len()).collect();
    for (out, dot) in ways.iter().zip(&dots) {
        if view.held.is_some_and(|held| held.end == out.end) {
            acts.out.wire = Some(ui.clip_rect().clamp(dot.center()));
        }
    }
    if !rect.intersects(ui.clip_rect()) {
        return;
    }
    let into: Vec<Vec<PortRef>> = ways.iter().map(|out| out.into(view.graph)).collect();
    let many: usize = into.iter().map(Vec::len).sum();
    let response = ui.interact(rect, id, Sense::click_and_drag());
    crate::ui::accessible(
        &response,
        WidgetType::Button,
        format!("Cables of {name}, {many}"),
    );
    crate::ui::pointing(&response);
    // The way that a place on it is of: the dot there, or the last for the rest of it.
    let way = |at: Pos2| {
        let on = dots.iter().position(|dot| at.x < dot.max.x);
        on.unwrap_or(ways.len() - 1)
    };
    let offers = ways.iter().map(|out| {
        view.held.map_or(Offer::None, |held| {
            held.offered(view.graph, &out.end, out.ty)
        })
    });
    let offers: Vec<Offer> = offers.collect();

    let hot =
        response.hovered() || Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
    let ground = if hot {
        theme.bg_interactive()
    } else {
        theme.bg_tertiary()
    };
    let painter = ui.painter();
    surface::raised(painter, rect, theme::RADIUS_SM, ground, theme.edge());
    for (nth, ((out, dot), offer)) in ways.iter().zip(&dots).zip(&offers).enumerate() {
        let called = format!("Drag {name}{} into a patch{}", out.what, offer.said());
        let place = ui.interact(*dot, id.with(("dot", nth)), Sense::hover());
        crate::ui::accessible(&place, WidgetType::Other, &called);
        let look = DotLook {
            plug: Some(Plug::new(out.ty)),
            offer: *offer,
            ..DotLook::default()
        };
        plug::dot(painter, dot.center(), 1.0, &look, theme);
    }
    let ink = if hot {
        theme.text_secondary()
    } else {
        theme.text_muted()
    };
    let arrow = pos2(rect.max.x - 7.0, rect.center().y);
    let arrow = Rect::from_center_size(arrow, Vec2::splat(10.0));
    icon::paint(painter, arrow, Icon::ChevronRight, ink);
    if many > 1 {
        let last = dots.last().map_or(rect.min.x, |dot| dot.max.x);
        let at = pos2(last.midpoint(arrow.min.x), rect.center().y);
        let font = theme::ui_font(theme::FONT_TINY);
        let ink = theme.text_primary();
        painter.text(at, Align2::CENTER_CENTER, many, font, ink);
    }

    if let Some(held) = view.held {
        let on = ui.rect_contains_pointer(rect);
        let at = ui.ctx().pointer_latest_pos().map(way);
        let takes = |nth: &usize| offers[*nth] == Offer::Takes;
        let nth = at.filter(takes).or_else(|| (0..ways.len()).find(takes));
        if on
            && held.lets_go(ui)
            && let Some((nth, to)) = nth.zip(held.end.port())
        {
            acts.out.effects.commands.push(ways[nth].end.cable_to(to));
            acts.out.plugged = true;
        }
        return;
    }
    if response.drag_started() {
        let from = ui.input(|i| i.pointer.press_origin()).map_or(0, way);
        let out = &ways[from];
        acts.out.cable = Some(HeldCable::new(out.end.clone(), out.ty));
    }
    // As on any output.
    if response.secondary_clicked() {
        let cut = ways.iter().flat_map(|out| &out.from).copied();
        let cut = cut.map(Command::DisconnectPort);
        acts.out.effects.commands.extend(cut);
    }
    Popup::menu(&response)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(LIST);
            for (out, into) in ways.iter().zip(&into) {
                list(ui, acts, out, into);
            }
        });
    let what = if less {
        "Where this goes, without its Sound Out clips"
    } else {
        "Where this goes"
    };
    response.on_hover_text(format!("{what}\nDrag to pull out a cable"));
}

/// The cables of one way out: each goes to its node with a click, and out with its cross. Under them a
/// new one is taken up.
fn list(ui: &mut Ui, acts: &mut Acts<'_, '_>, out: &Out, into: &[PortRef]) {
    const SIDE: f32 = 16.0;
    let theme = acts.view.theme;
    for to in into {
        let Some(link) = Link::of(acts.view.frame, *to) else {
            continue;
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let tall = ui.spacing().interact_size.y;
            let room = Vec2::new(ui.available_width() - tall - 2.0, tall);
            let mark = Atom::custom(Id::new("icon"), Vec2::splat(SIDE));
            let row = Button::new((mark, link.name.as_str()))
                .shortcut_text(link.on.as_str())
                .truncate()
                .min_size(room);
            let row = ui.add_sized(room, row);
            let at = pos2(
                row.rect.min.x + ui.spacing().button_padding.x + SIDE * 0.5,
                row.rect.center().y,
            );
            crate::ui::emoji::paint(ui.painter(), at, SIDE, link.icon, theme.text_primary());
            let named = format!("{} on {}", link.name, link.on);
            crate::ui::accessible(&row, WidgetType::Link, format!("Go to {named}"));
            crate::ui::pointing(&row);
            if row.clicked() {
                acts.out.effects.navigate = Some(link.at);
                ui.close();
            }
            let (cross, off) = ui.allocate_exact_size(Vec2::splat(tall), Sense::click());
            crate::ui::accessible(&off, WidgetType::Button, format!("Unplug {named}"));
            crate::ui::pointing(&off);
            let ink = if off.hovered() {
                theme.text_primary()
            } else {
                theme.text_muted()
            };
            icon::paint(ui.painter(), cross.shrink(tall * 0.2), Icon::Close, ink);
            if off.on_hover_text("Unplug").clicked() {
                let cut = Command::Disconnect { to: *to };
                acts.out.effects.commands.push(cut);
            }
        });
    }
    let mark = Atom::custom(Id::new("icon"), Vec2::splat(SIDE));
    let wide = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
    let new = Button::new((mark, format!("New {} cable", out.kind())));
    let new = ui.add_sized(wide, new.right_text(""));
    let look = DotLook {
        plug: Some(Plug::new(out.ty)),
        offer: Offer::None,
        ..DotLook::default()
    };
    let at = ui.spacing().button_padding.x + SIDE * 0.5;
    let at = pos2(new.rect.min.x + at, new.rect.center().y);
    plug::dot(ui.painter(), at, 1.0, &look, theme);
    crate::ui::pointing(&new);
    if new.clicked() {
        let cable = HeldCable::new(out.end.clone(), out.ty);
        acts.out.cable = Some(cable.by_click(ui));
        ui.close();
    }
}

/// Where the wire in the hand is drawn over a timeline: from the dot or the clip it came out of, to
/// the pointer.
pub(in crate::ui::timeline) fn wire(ui: &Ui, held: &HeldCable, from: Option<Pos2>, droop: bool) {
    if let Some((from, to)) = from.or(held.through).zip(ui.ctx().pointer_latest_pos()) {
        held.paint(ui.painter(), (from, to), droop);
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
}
