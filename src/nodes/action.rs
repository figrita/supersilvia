// SPDX-License-Identifier: AGPL-3.0-or-later

//! Events, and the shape of one. Pure data: an event is a CPU thing and never reaches a
//! uniform.
//!
//! **An action is a gate, not a pulse** (`docs/decisions.md`). An edge fires `Down` when a
//! condition becomes true and `Up` when it stops being true, and a receiver gets both. That
//! is what lets an envelope be held rather than retriggered, a note be released, and a band
//! say when it *stopped* being loud.
//!
//! **An event carries when it happened.** `tick` runs once per frame, but a frame is 16 ms
//! and a beat is not obliged to land on one: a source that knows better than the frame — a
//! clock computing its own phase, an analyzer running at 48 kHz — says exactly where inside
//! the frame the edge fell, and an integrator advances in segments between those moments
//! rather than in one lump per frame. Without it, everything in the event half is quantized
//! to the display, which is audible as jitter on an envelope and visible as a beat landing
//! a frame late.
//!
//! What this does **not** buy is a picture faster than a frame. A `UniformNumber` is
//! sampled into a uniform once per frame however precisely it was computed; sub-frame
//! time removes jitter and fixes phase, and does not make a strobe faster than the display
//! visible.
//!
//! **An event may be one of a list**, and then it says which item ([`Event::item`]): the keys of a
//! keyboard, the notes of a row. Whatever takes one event hears any item's, and an event that is of
//! no item is of every one.
//!
//! Events are delivered inside `tick`, in the topological order `Synth::tick` already walks, so
//! a producer's events are in the map before its consumer looks. They live for exactly one
//! frame: a consumer that wants to remember something remembers it itself, which is why
//! `Gate` exists here rather than in five nodes.

use crate::graph::{Graph, PortRef};

/// Which way an edge went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// The condition became true.
    Down,
    /// The condition stopped being true.
    Up,
}

/// One event on an action port: an edge, and when inside the frame it happened.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    pub edge: Edge,
    /// Seconds after this frame's tick began, in `0..dt`, `dt` being the receiving tick's
    /// own step ([`crate::nodes::TickContext::dt`]): a fraction `at / dt` of the way through
    /// the transport's advance.
    ///
    /// Zero means *as far as this source knows, now* — a hand on a button, a device that
    /// reports a level and not a moment. A source with a phase of its own says where the
    /// crossing actually was, and a consumer that integrates believes it.
    pub at: f32,
    /// Which item of a list of events it is of, or `None` for all of them.
    pub item: Option<u8>,
}

impl Event {
    /// An event a source could not place more precisely than the frame it arrived in.
    pub const fn now(edge: Edge) -> Self {
        Self::at(edge, 0.0)
    }

    pub const fn at(edge: Edge, at: f32) -> Self {
        Self {
            edge,
            at,
            item: None,
        }
    }

    /// The same event, of one item of a list.
    #[must_use]
    pub const fn of(self, item: u8) -> Self {
        Self {
            item: Some(item),
            ..self
        }
    }

    pub fn is_down(self) -> bool {
        self.edge == Edge::Down
    }
}

/// The level a run of events leaves behind, starting from `level`.
///
/// A consumer that cares about *held* rather than *happened* — an envelope, a button with a
/// cable in it — keeps a bool and passes it through here each frame. Only the last event
/// matters: a source that opened and closed within one frame is closed.
pub fn level_after(level: bool, events: &[Event]) -> bool {
    events.last().map_or(level, |e| e.is_down())
}

/// A level turned into edges.
///
/// Most sources have a *condition* rather than an event — a band above a threshold, a
/// button under a finger, a clock inside its gate. This is the one piece of state that turns
/// one into the other, and holding it here means no node re-derives the transition rule.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Gate {
    down: bool,
}

impl Gate {
    /// The edge this level change produced, if any. `None` while nothing changed.
    pub fn set(&mut self, level: bool) -> Option<Edge> {
        if level == self.down {
            return None;
        }
        self.down = level;
        Some(if level { Edge::Down } else { Edge::Up })
    }

    /// Is the gate currently held down?
    pub fn is_down(self) -> bool {
        self.down
    }
}

/// What holds a button down: every output cabled into it that has gone down and not come up, each with
/// its item.
///
/// **An output that is not cabled into it any more holds nothing**, and says nothing as it goes: its
/// `Up` comes to nobody. So a node that is held keeps this and asks it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Holds(Vec<(PortRef, Option<u8>)>);

impl Holds {
    /// Take what came from an output.
    pub fn hear(&mut self, from: PortRef, event: Event) {
        let hold = (from, event.item);
        if !event.is_down() {
            let is = |of: Option<u8>| event.item.is_none() || of == event.item;
            self.0.retain(|(by, of)| *by != from || !is(*of));
        } else if !self.0.contains(&hold) {
            self.0.push(hold);
        }
    }

    /// Whether anything does.
    pub fn is_held(&self) -> bool {
        !self.0.is_empty()
    }

    /// The item each has down.
    pub fn items(&self) -> impl Iterator<Item = Option<u8>> + '_ {
        self.0.iter().map(|(_, item)| *item)
    }

    /// Drop what was held by an output that is not cabled into `to` any more, and say which items
    /// those were.
    pub fn drop_gone(&mut self, graph: &Graph, to: PortRef) -> Vec<Option<u8>> {
        // What is held by `to` itself is under a hand, but for notes a node plays itself.
        let is_own = graph.get(to.node).is_some_and(|n| n.is_its_own(to.key));
        let is_gone = |(from, _): &mut (PortRef, _)| {
            (is_own || *from != to) && graph.sources_of(to).all(|s| s != *from)
        };
        self.0.extract_if(.., is_gone).map(|(_, of)| of).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gate_fires_on_change_and_only_on_change() {
        let mut g = Gate::default();
        assert_eq!(g.set(false), None, "a gate starts up");
        assert_eq!(g.set(true), Some(Edge::Down));
        assert_eq!(g.set(true), None, "held is not retriggered");
        assert_eq!(g.set(false), Some(Edge::Up));
        assert_eq!(g.set(false), None);
    }

    #[test]
    fn a_run_of_events_leaves_the_last_one_standing() {
        assert!(!level_after(false, &[]), "nothing happened");
        assert!(level_after(true, &[]), "and a held gate stays held");
        assert!(level_after(false, &[Event::now(Edge::Down)]));
        // Opened and closed inside one frame: closed.
        assert!(!level_after(
            false,
            &[Event::at(Edge::Down, 0.001), Event::at(Edge::Up, 0.004)]
        ));
    }

    #[test]
    fn a_gate_reports_what_it_is_holding() {
        let mut g = Gate::default();
        assert!(!g.is_down());
        g.set(true);
        assert!(g.is_down());
    }

    /// It is held until each that went down has come up, item by item.
    #[test]
    fn a_button_is_held_by_all_that_hold_it() {
        let port = |id| PortRef::new(crate::graph::NodeId(id), "gate");
        let mut holds = Holds::default();
        for (from, item) in [(1, 0), (1, 0), (1, 3), (2, 0)] {
            holds.hear(port(from), Event::now(Edge::Down).of(item));
        }
        assert!(holds.items().eq([Some(0), Some(3), Some(0)]));
        holds.hear(port(1), Event::now(Edge::Up).of(0));
        assert!(holds.items().eq([Some(3), Some(0)]));
        holds.hear(port(1), Event::now(Edge::Up));
        assert!(holds.is_held());
        assert_eq!(holds.drop_gone(&Graph::new(), port(9)), [Some(0)]);
        assert!(!holds.is_held());
    }
}
