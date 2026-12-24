// SPDX-License-Identifier: AGPL-3.0-or-later

//! The effects on the clips chosen: each node of their patch that works on the picture, in the
//! order it does, with the rows it has on a canvas.
//!
//! They are the patch's own nodes and these are the canvas's own controls, so a number turned here
//! is turned there. A patch wired by hand is shown as it is wired: whatever a picture goes through
//! on its way to the Output is here, and what only turns a number is not.

use super::super::viewer::Handles;
use super::super::{Desk, Drawn, On, View, node_ctx};
use super::clip::Set;
use super::{LEFT, RIGHT, Rows, Side, ZOOM, mark};
use crate::command::Command;
use crate::graph::{Node, NodeId, PortRef, PortType};
use crate::timeline::Clip;
use crate::ui::canvas::{
    self, HEADING_HEIGHT, NodeLayout, OPTION_ROW_PITCH, Region, RegionBox, Row, RowBox,
};
use crate::ui::context::NodeCtx;
use crate::ui::icon::{self, Icon};
use crate::ui::{
    Effects, OpenControl, Over, accessible, cursor, emoji, node_widget, popups, surface, theme,
};
use crate::widgets::HEADING_WORDS;
use eframe::egui::{
    Align, Align2, CursorIcon, Layout, Pos2, Rect, Ui, UiBuilder, WidgetType, pos2, vec2,
};
use std::borrow::Cow;
use std::collections::HashMap;

pub(super) const EFFECTS: &str = "Effects";

/// How far in an effect is from the bar over all of them, at either side.
const IN: f32 = 7.0;

/// Room under an effect's last row.
const FOOT: f32 = 6.0;

pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    desk: &mut Desk,
    view: &View<'_>,
    clips: &[&Clip],
    out: &mut Drawn,
) {
    let takes = Set::of(clips, |clip| view.chains.takes(clip));
    let new = std::mem::take(&mut desk.side.new);
    if new {
        desk.side.unfold(EFFECTS);
    }
    if takes.is_empty() || !rows.section(ui, EFFECTS, &mut desk.side) {
        return;
    }
    // Shown for all of them where they have one patch between them.
    let home = takes.same(|clip| view.chains.home(clip)).flatten();
    let chain = home.and_then(|output| view.chains.get(output));
    let before = desk.side.open;
    let mut open = before;
    let (mut origins, mut newest) = (Vec::new(), None);
    for id in chain.iter().flat_map(|chain| &chain.effects) {
        let Some(node) = view.graph.get(*id) else {
            continue;
        };
        let own = Own::of(view, *id, node);
        newest = Some(ui.cursor().min);
        if !head(ui, rows, &mut desk.side, view, &own, out) {
            continue;
        }
        let origin = body(ui, rows, view, &own, &mut out.effects, &mut open);
        origins.push((*id, origin));
    }
    // One popup for all of them, over the last, from the row of the one that has it up.
    let whose = open.map(OpenControl::node);
    let at = origins.iter().find(|(id, _)| Some(*id) == whose);
    if let Some((_, origin)) = at {
        let over = Over {
            frame: view.frame,
            t: zoomed(),
            origin: *origin,
        };
        popups(
            ui,
            &mut desk.side.open,
            over,
            before,
            open,
            &mut out.effects,
        );
    } else {
        desk.side.open = None;
    }
    foot(ui, desk, view, &takes, home, out);
    if new {
        // A mask is laid by hand on the picture.
        let last = chain.and_then(|chain| view.graph.get(*chain.effects.last()?));
        if last.is_some_and(|node| node.def.outline.is_some()) {
            desk.viewer.handles = Handles::Mask;
        }
        // What was put on is the last of them, and its rows are what a hand goes to next: the
        // panel moves only where some of them are out of sight, and then to show the most.
        let (end, seen) = (ui.cursor().min, ui.clip_rect());
        let last = Rect::from_min_max(newest.unwrap_or(end), end);
        if last.min.y < seen.min.y || last.max.y > seen.max.y {
            ui.scroll_to_rect(last, Some(Align::TOP));
        }
    }
}

fn zoomed() -> canvas::Transform {
    canvas::Transform {
        zoom: ZOOM,
        ..canvas::Transform::default()
    }
}

/// One effect, and what of its node is shown: all a canvas would but the pictures that come in and
/// go out, which are what the order of them says.
struct Own<'a> {
    id: NodeId,
    node: Cow<'a, Node>,
    rows: Vec<RowBox>,
    regions: Vec<(usize, f32)>,
    /// How far down the rows reach, and the regions under them.
    split: f32,
    tall: f32,
}

impl<'a> Own<'a> {
    fn of(view: &View<'_>, id: NodeId, node: &'a Node) -> Self {
        // A node folded up on its canvas has its rows here all the same.
        let node = if node.collapsed {
            let mut open = node.clone();
            open.collapsed = false;
            Cow::Owned(open)
        } else {
            Cow::Borrowed(node)
        };
        let varying = |from: PortRef| {
            let port = view.graph.get(from.node).and_then(|n| n.output(from.key));
            port.is_some_and(|p| p.ty.is_varying())
        };
        // A picture has no row, whether it is here yet or a color stands in for it, and nor has
        // what can only be cabled and is not.
        let left_out = |i: usize| {
            let port = &node.inputs[i];
            let from = view.graph.source_of(PortRef::new(id, port.key));
            let set = node.controls.contains_key(port.key);
            match from {
                Some(from) => port.ty == PortType::VaryingColor && (!set || varying(from)),
                None => !set,
            }
        };
        let (mut rows, mut tall) = (Vec::new(), 0.0);
        let mut last = canvas::HEADER_HEIGHT;
        for (row, top, height) in canvas::rows_with_top(&node) {
            // The air between two rows stays, without that of a row that is left out.
            let air = top - last;
            last = top + height;
            let left_out = match row {
                Row::Output(_) => true,
                Row::Input(i) => left_out(i),
                _ => false,
            };
            if !left_out {
                tall += air;
                rows.push(RowBox {
                    row,
                    top: tall,
                    height,
                });
                tall += height;
            }
        }
        let split = tall;
        let mut regions = Vec::new();
        for i in 0..node.def.regions.len() {
            if let Some(height) = canvas::region_height(&node, Region::Declared(i)) {
                regions.push((i, height));
                tall += height;
            }
        }
        Self {
            id,
            node,
            rows,
            regions,
            split,
            tall,
        }
    }

    /// Whether it has anything to set.
    fn sets(&self) -> bool {
        self.tall > 0.0
    }

    fn called(&self) -> String {
        format!("{}{}", self.node.def.slug, self.id)
    }
}

/// The bar over an effect, with its icon, its name and what takes it off. Whether its rows are
/// out.
fn head(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    own: &Own<'_>,
    out: &mut Drawn,
) -> bool {
    let theme = rows.theme;
    let band = Rows::band(ui, HEADING_HEIGHT + 2.0);
    let band = band.shrink2(vec2(IN, 0.0));
    let called = own.called();
    let open = own.sets() && !side.shut.contains(&own.id);
    if own.sets() {
        let name = format!("effect {called}");
        let bar = crate::widgets::heading_bar(ui, band, [0.0; 2], "", &name, open, ZOOM, theme);
        if bar && !side.shut.remove(&own.id) {
            side.shut.insert(own.id);
        }
    } else {
        // Nothing to fold.
        crate::widgets::heading_ground(ui.painter(), band, [0.0; 2], 0.0, ZOOM, theme);
    }
    let middle = band.center().y + canvas::HEADING_GAP * ZOOM * 0.5;
    let icon = pos2(
        band.min.x + HEADING_WORDS * ZOOM + 3.0 + theme::ICON * 0.5,
        middle,
    );
    let ink = theme.text_primary();
    emoji::paint(ui.painter(), icon, theme::ICON, own.node.def.icon, ink);
    let close = Rect::from_center_size(pos2(band.max.x - RIGHT - 4.0, middle), vec2(12.0, 12.0));
    let at = pos2(icon.x + theme::ICON * 0.5 + 6.0, middle);
    let font = theme::ui_font(theme::FONT_BASE);
    let room = close.min.x - 8.0 - at.x;
    let keep = node_widget::Keep::Start;
    let (label, _) = node_widget::fit_text(ui.ctx(), &font, own.node.def.label, room, keep);
    ui.painter().text(at, Align2::LEFT_CENTER, label, font, ink);
    let off = format!("remove {called}");
    if mark(ui, close, Icon::Close, &off, "Take this effect off", theme) && view.open() {
        let commands = &mut out.effects.commands;
        commands.push(Command::RemoveEffect(own.id));
    }
    open
}

/// An effect's own rows and regions, and where the corner of them is.
fn body(
    ui: &mut Ui,
    rows: Rows<'_>,
    view: &View<'_>,
    own: &Own<'_>,
    fx: &mut Effects,
    open: &mut Option<OpenControl>,
) -> Pos2 {
    let band = Rows::band(ui, own.tall + FOOT);
    let band = band.shrink2(vec2(IN, 0.0));
    let wide = band.width() / ZOOM;
    let mut top = own.split;
    let regions = own.regions.iter().map(|(i, height)| {
        let rect = Rect::from_min_size(pos2(0.0, top), vec2(wide, *height));
        top += height;
        RegionBox {
            region: Region::Declared(*i),
            height: *height,
            rect,
        }
    });
    let regions: Vec<RegionBox> = regions.collect();
    let layout = NodeLayout {
        id: own.id,
        rect: Rect::from_min_size(Pos2::ZERO, vec2(wide, own.tall)),
        height: own.tall,
        rows: &own.rows,
        regions: &regions,
        ports: &[],
        // Its numbers are under the clip's own, which have room for their keys at the end.
        end: Some((rows.end - IN) / ZOOM),
    };
    let fires = HashMap::new();
    if let Some(cx) = node_ctx(view, layout, (band.min, ZOOM), &fires) {
        let cx = NodeCtx {
            node: &own.node,
            ..cx
        };
        node_widget::inside(ui, &cx, fx, open);
    }
    band.min
}

/// What puts another on, and the way to the patch they are in.
fn foot(
    ui: &mut Ui,
    desk: &mut Desk,
    view: &View<'_>,
    takes: &Set<'_>,
    home: Option<NodeId>,
    out: &mut Drawn,
) {
    let band = Rows::band(ui, OPTION_ROW_PITCH + 12.0);
    let row = band.with_min_x(band.min.x + LEFT).shrink2(vec2(0.0, 5.0));
    let left = UiBuilder::new()
        .max_rect(row)
        .layout(Layout::left_to_right(Align::Center));
    let mut ui = ui.new_child(left);
    ui.spacing_mut().item_spacing.x = 6.0;
    let mut button = |icon: Icon, word: &str, name: &str| {
        let add = |ui: &mut Ui| icon::labeled(ui, icon, word, None, true);
        let button = surface::on_raised(&mut ui, add, |r| r);
        accessible(&button, WidgetType::Button, name);
        cursor(&button, CursorIcon::PointingHand);
        button.clicked()
    };
    let more = button(Icon::Plus, "Effect", "add an effect");
    let on = home.and_then(|id| {
        let node = view.graph.get(id)?;
        Some((*node.workspaces.iter().next()?, id))
    });
    if on.is_some() && button(Icon::Patch, "Open patch", "open the patch") {
        out.effects.navigate = on;
    }
    if more && view.open() {
        desk.add_effect(ui.ctx(), On::Clips(takes.ids.clone()));
    }
}
