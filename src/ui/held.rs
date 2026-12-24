// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cable in the hand.
//!
//! One for the whole editor, not one to a canvas: a tab it is held over comes to the front with the
//! cable still in the hand (`App::follow_cable`), so it can begin on one canvas and land on another.
//! A canvas lights the ports that take it and lands it ([`crate::ui::show`]). Any other tab has no
//! port to land it on, and can only put it down ([`CanvasState::keep_cable`]).

use super::cable::Curve;
use super::node_widget::Offer;
use super::{CanvasState, phi_cable};
use crate::graph::{Graph, PortRef, PortType, Reach};
use eframe::egui::{Painter, Pos2, Stroke, Ui};

#[derive(Debug)]
pub(super) struct HeldCable {
    /// The port it came out of.
    pub end: PortRef,
    /// What that port carries.
    ty: PortType,
    /// Where that port reaches, walked once for the drag rather than once per candidate port per
    /// frame.
    reach: Option<Reach>,
    /// The step of the hue walk reserved for it, so the wire in flight wears the color it keeps
    /// once it lands.
    pub hue: Option<u32>,
    /// Where on screen it came onto the canvas in front, which its port is not on.
    pub through: Option<Pos2>,
}

impl HeldCable {
    pub fn new(end: PortRef, ty: PortType, hue: Option<u32>) -> Self {
        Self {
            end,
            ty,
            reach: None,
            hue,
            through: None,
        }
    }

    /// What a port says to it.
    pub fn offers<'a>(&'a mut self, graph: &'a Graph) -> impl Fn(PortRef) -> Offer + 'a {
        let end = self.end;
        let reach = self.reach(graph);
        move |port| {
            if port == end {
                return Offer::None;
            }
            let Some((from, to)) = orient(graph, end, port) else {
                return Offer::Refuses;
            };
            if graph.can_connect_within(reach, from, to).is_ok() {
                Offer::Takes
            } else if crate::nodes::can_bridge_within(graph, Some(reach), from, to) {
                // One question, asked of `nodes::can_bridge`: whether the refusal is a type and
                // nothing else, whether the registry holds a conversion for the pair, and whether a
                // node between the two would close a loop are one rule, and it is not the canvas's.
                Offer::Converts
            } else {
                Offer::Refuses
            }
        }
    }

    /// Where its port reaches: walked again only where the graph's cables are not the ones it was
    /// walked for.
    pub fn reach(&mut self, graph: &Graph) -> &Reach {
        let end = self.end;
        if !self
            .reach
            .as_ref()
            .is_some_and(|r| r.is_current(graph, end))
        {
            self.reach = Some(graph.reach(end));
        }
        self.reach.as_ref().expect("just kept")
    }

    /// The wire, from its port or from where it came in, to the pointer.
    pub fn paint(&self, painter: &Painter, (from, to): (Pos2, Pos2), droop: bool) {
        let ink = match self.hue {
            Some(step) => phi_cable(step),
            None => super::theme::of(painter.ctx()).port(self.ty),
        };
        Curve::new(from, to, self.ty, droop).paint(painter, Stroke::new(2.0, ink));
    }
}

/// Put the output first. Returns `None` if both are inputs or both are outputs.
pub(super) fn orient(graph: &Graph, a: PortRef, b: PortRef) -> Option<(PortRef, PortRef)> {
    let a_out = graph.get(a.node)?.output(a.key).is_some();
    let b_out = graph.get(b.node)?.output(b.key).is_some();
    match (a_out, b_out) {
        (true, false) => Some((a, b)),
        (false, true) => Some((b, a)),
        _ => None,
    }
}

impl CanvasState {
    /// Whether a cable is in the hand.
    pub fn holds_cable(&self) -> bool {
        self.held.is_some()
    }

    /// The tab coming to the front was reached with the cable at this place.
    pub fn bring_cable(&mut self, through: Pos2) {
        if let Some(held) = &mut self.held {
            held.through = Some(through);
        }
    }

    /// Before a tab with no ports on it: `Escape`, or letting go, puts the cable down.
    pub fn keep_cable(&mut self, ui: &Ui) {
        if self.held.is_some()
            && ui.input_mut(|i| {
                i.pointer.any_released() || i.consume_shortcut(&super::menu::keys::CANCEL)
            })
        {
            self.held = None;
        }
    }
}
