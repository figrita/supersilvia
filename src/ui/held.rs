// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cable in the hand.
//!
//! One for the whole editor, not one to a canvas: a tab it is held over comes to the front with the
//! cable still in the hand (`App::follow_cable`), so it can begin on one canvas, or at a dot of a
//! timeline's row, and land on another. A canvas lights the ports that take it and lands it
//! ([`crate::ui::show`]), and so do a timeline's dots. In front of a tab of neither it can only be
//! put down ([`CanvasState::keep_cable`]).

use super::cable::Curve;
use super::node_widget::Offer;
use super::{CanvasState, phi_cable};
use crate::command::Command;
use crate::graph::{ConnectError, Graph, NodeId, PortRef, PortType, Reach};
use crate::timeline::tag::Of;
use eframe::egui::{Painter, Pos2, Stroke, Ui};

/// What is at one end of a cable: a port, or what of a timeline goes into the patches as a tag,
/// which is a node with a port from its first cable on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Port(PortRef),
    Tag {
        timeline: NodeId,
        of: Of,
    },
    /// A row of notes, which is a list of pitches to a number, and to a button the gates of those.
    Notes(NodeId),
}

impl End {
    pub fn port(&self) -> Option<PortRef> {
        match self {
            Self::Port(port) => Some(*port),
            Self::Tag { .. } | Self::Notes(_) => None,
        }
    }

    /// What it carries to an input of this type, where it carries `ty` to most.
    fn carries(&self, ty: PortType, to: PortType) -> PortType {
        match self {
            Self::Notes(_) => crate::nodes::noterow::of(to).1,
            Self::Port(_) | Self::Tag { .. } => ty,
        }
    }

    /// Whether an input takes what it carries there.
    fn lands(&self, graph: &Graph, ty: PortType, to: PortRef) -> Result<(), ConnectError> {
        let input = graph.get(to.node).and_then(|node| node.input(to.key));
        let ty = input.map_or(ty, |input| self.carries(ty, input.ty));
        graph.can_take(ty, to)
    }

    /// The command that makes a cable from here to an input.
    pub fn cable_to(&self, graph: &Graph, to: PortRef) -> Command {
        match self {
            Self::Notes(row) => {
                let input = graph.get(to.node).and_then(|node| node.input(to.key));
                let ty = input.map_or(PortType::Notes, |input| input.ty);
                let from = PortRef::new(*row, crate::nodes::noterow::of(ty).0);
                Command::Connect { from, to }
            }
            Self::Port(from) => Command::Connect { from: *from, to },
            Self::Tag { timeline, of } => Command::Tag {
                timeline: *timeline,
                of: of.clone(),
                to,
            },
        }
    }
}

#[derive(Debug)]
pub struct HeldCable {
    /// What it came out of.
    pub end: End,
    /// What that carries.
    ty: PortType,
    /// Where its port reaches, walked once for the drag rather than once per candidate port per
    /// frame.
    reach: Option<Reach>,
    /// The step of the hue walk reserved for it, so the wire in flight wears the color it keeps
    /// once it lands.
    pub(super) hue: Option<u32>,
    /// Where on screen it is drawn from where what it came out of is not in front: where it came
    /// onto the tab that is.
    pub through: Option<Pos2>,
}

/// A held cable asking the ports of one graph.
pub(super) struct Asking<'a> {
    graph: &'a Graph,
    ty: PortType,
    held: &'a End,
    /// The port it came out of and where that reaches.
    end: Option<(PortRef, &'a Reach)>,
}

impl Asking<'_> {
    /// Whether it can land on a port: `None` on one of the same side as its own.
    pub fn lands(&self, port: PortRef) -> Option<Result<(), ConnectError>> {
        let Some((end, reach)) = self.end else {
            self.graph.get(port.node)?.input(port.key)?;
            return Some(self.held.lands(self.graph, self.ty, port));
        };
        let (from, to) = orient(self.graph, end, port)?;
        Some(self.graph.can_connect_within(reach, from, to))
    }

    /// What a port says to it.
    pub fn offer(&self, port: PortRef) -> Offer {
        if self.end.is_some_and(|(end, _)| end == port) {
            return Offer::None;
        }
        // One question, asked of `nodes::can_bridge`: whether the refusal is a type and nothing
        // else, whether the registry holds a conversion for the pair, and whether a node between
        // the two would close a loop are one rule, and it is not the canvas's.
        let converts = || {
            let (end, reach) = self.end?;
            let (from, to) = orient(self.graph, end, port)?;
            Some(crate::nodes::can_bridge_within(
                self.graph,
                Some(reach),
                from,
                to,
            ))
        };
        match self.lands(port) {
            Some(Ok(())) => Offer::Takes,
            Some(Err(_)) if converts() == Some(true) => Offer::Converts,
            _ => Offer::Refuses,
        }
    }
}

impl HeldCable {
    pub fn new(end: End, ty: PortType) -> Self {
        Self {
            end,
            ty,
            reach: None,
            hue: None,
            through: None,
        }
    }

    /// Ask the ports of this graph. Where its own reaches is walked again only where the graph's
    /// cables are not the ones it was walked for.
    pub(super) fn on<'a>(&'a mut self, graph: &'a Graph) -> Asking<'a> {
        if let Some(end) = self.end.port()
            && !self
                .reach
                .as_ref()
                .is_some_and(|r| r.is_current(graph, end))
        {
            self.reach = Some(graph.reach(end));
        }
        Asking {
            graph,
            ty: self.ty,
            held: &self.end,
            end: self.end.port().zip(self.reach.as_ref()),
        }
    }

    /// What a dot of a timeline's row, which gives this, says to it.
    pub(super) fn offered(&self, graph: &Graph, dot: &End, ty: PortType) -> Offer {
        if self.end == *dot {
            return Offer::None;
        }
        let takes = self.end.port().is_some_and(|to| match dot {
            End::Port(from) => graph.can_connect(*from, to).is_ok(),
            End::Tag { .. } | End::Notes(_) => dot.lands(graph, ty, to).is_ok(),
        });
        if takes { Offer::Takes } else { Offer::Refuses }
    }

    /// The wire, from where it came out to the pointer.
    pub(super) fn paint(&self, painter: &Painter, (from, to): (Pos2, Pos2), droop: bool) {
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
    /// The cable in the hand.
    pub fn held(&self) -> Option<&HeldCable> {
        self.held.as_ref()
    }

    /// Take up a cable that begins off the canvas.
    pub fn hold(&mut self, cable: HeldCable) {
        self.held = Some(cable);
    }

    /// The tab coming to the front was reached with the cable at this place.
    pub fn bring_cable(&mut self, through: Pos2) {
        if let Some(held) = &mut self.held {
            held.through = Some(through);
        }
    }

    /// Before a tab that is no canvas is drawn: `Escape` puts the cable down, and so does letting
    /// go, once the pass that saw it has had the chance to land it.
    pub fn keep_cable(&mut self, ui: &Ui) {
        if self.held.is_none() {
            return;
        }
        let down = ui.input_mut(|i| {
            let held = i.pointer.any_down() || i.pointer.any_released();
            i.consume_shortcut(&super::menu::keys::CANCEL) || !held
        });
        if down {
            self.held = None;
        } else {
            ui.ctx().request_repaint();
        }
    }
}
