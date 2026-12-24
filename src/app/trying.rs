// SPDX-License-Identifier: AGPL-3.0-or-later

//! A choice shown on the picture while it is pointed at, before it is chosen.
//!
//! **What is tried is the edit that choosing it would be**, applied to a copy of the document that
//! only the synth is handed: [`App::publish_graph`] and [`App::with_link`] are where a graph
//! crosses, and while something is tried both hand over the copy's. Everything else in the app
//! reads the document, so the panels, the undo history, what is unsaved, a save and a copy know
//! nothing of it.
//!
//! The copy counts its nodes on from the document and the document does not count them, so choosing
//! what is on the picture already makes the same nodes under the same ids, and the shaders on
//! screen stay. It also means two choices can be two kinds of node under one id, which the synth
//! watches for ([`crate::synth::Msg::Graph`]).

use super::App;
use super::document::{Env, Origin};
use crate::command::Command;
use crate::graph::{Graph, NodeId};
use eframe::egui;
use std::sync::Arc;

/// How long a choice is pointed at before it is tried, in seconds, so a pointer on its way to a
/// list or down it builds nothing. One that needs no shader waits only where nothing is tried yet.
const WAIT: f64 = 0.1;

#[derive(Default)]
pub(super) struct Trying {
    /// What is pointed at on this frame.
    pointed: Option<Command>,
    /// What was on the last one, and since when: never, for one that is not to be tried.
    at: Option<(Command, f64)>,
    shown: Option<Shown>,
    /// How many have been shown.
    count: u64,
}

/// What is on the picture and not in the document.
struct Shown {
    by: Command,
    graph: Arc<Graph>,
    shape: u64,
    /// The Outputs it changes the shaders of.
    stale: Vec<NodeId>,
}

impl Trying {
    /// The graph the synth has in place of the document's, and the count of its shape.
    pub(super) fn graph(&self) -> Option<(&Graph, u64)> {
        let shown = self.shown.as_ref()?;
        Some((&shown.graph, shown.shape))
    }
}

impl App {
    /// This edit is what is pointed at on this frame. Asked again on each frame it is.
    pub fn point_at(&mut self, command: Command) {
        self.trying.pointed = Some(command);
    }

    /// Whether what is on the picture is a choice that is only pointed at.
    pub fn is_trying(&self) -> bool {
        self.trying.shown.is_some()
    }

    /// Show what is pointed at, or put the picture back. Once a frame, after everything that may
    /// point at something or change the document.
    pub(super) fn try_what_is_pointed_at(&mut self, ctx: &egui::Context) {
        let (now, escape) = ctx.input(|i| (i.time, i.key_pressed(egui::Key::Escape)));
        let pointed = self.trying.pointed.take();
        let Some(pointed) = pointed.filter(|_| !self.is_out()) else {
            self.trying.at = None;
            self.stop_trying();
            return;
        };
        let since = match &self.trying.at {
            _ if escape => f64::INFINITY,
            Some((at, since)) if *at == pointed => *since,
            _ => now,
        };
        self.trying.at = Some((pointed.clone(), since));
        if since == f64::INFINITY {
            self.stop_trying();
        } else if self.trying.shown.as_ref().is_none_or(|s| s.by != pointed) {
            self.try_on(pointed, now - since >= WAIT);
        }
    }

    /// Whether a picture goes anywhere but the editor, where a choice not made yet has no business:
    /// into a window of its own, to another app or into a file. Any picture, since one patch can be
    /// in several.
    fn is_out(&self) -> bool {
        let mix = self.sending.mix.syphon || self.sending.mix.ndi;
        let sent = mix || !self.sent_outputs().is_empty();
        sent || !self.wall.open().is_empty() || self.recording() || self.rendering()
    }

    /// Show what this edit makes, where it has been pointed at for long enough or takes nothing to
    /// be shown after another.
    fn try_on(&mut self, command: Command, waited: bool) {
        if !waited && !self.is_trying() {
            return;
        }
        let env = Env {
            project: &self.project,
            output_resolution: self.prefs.get().output_resolution,
        };
        let mut copy = self.doc.aside();
        let applied = copy.apply(command.clone(), &env, Origin::Hand);
        let Some(applied) = applied.ok().filter(|applied| !applied.nothing) else {
            // Refused, or as it is already: not asked again until something else is pointed at.
            self.trying.at = Some((command, f64::INFINITY));
            self.stop_trying();
            return;
        };
        if !waited && !applied.stale.is_empty() {
            return;
        }
        self.forget_tried();
        self.link.mark_stale(applied.stale.iter().copied());
        self.trying.count += 1;
        let shown = Shown {
            by: command,
            graph: Arc::clone(copy.shared()),
            // Down from the top, where no document's gets.
            shape: u64::MAX - self.trying.count,
            stale: applied.stale,
        };
        self.link.publish_graph(&shown.graph);
        self.trying.shown = Some(shown);
    }

    /// Put the picture back, where something is tried on it.
    pub(super) fn stop_trying(&mut self) {
        if self.is_trying() {
            self.publish_graph();
        }
    }

    /// Nothing is tried from here on, and what was is built again as the document has it. For
    /// whoever hands the synth a graph next.
    pub(super) fn forget_tried(&mut self) {
        if let Some(shown) = self.trying.shown.take() {
            let graph = self.doc.graph();
            let stale = shown.stale.into_iter();
            self.link
                .mark_stale(stale.filter(|id| graph.get(*id).is_some()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::PortRef;

    /// **What a node keeps goes when its id is another kind of node's**, though the id was never
    /// gone: a Fluid that was only tried is not worked out for as long as what came after it is
    /// there, and one tried again starts from nothing.
    #[test]
    fn a_choice_tried_after_another_starts_from_nothing() {
        let mut app = App::headless();
        let workspace = app.graph().default_workspace();
        let id = app.graph().free_node_id();
        let steps = |app: &App| Some(app.simulation(PortRef::new(id, "dye"))?.steps);
        let add = |slug| Command::AddNode {
            slug,
            at: emath::Pos2::ZERO,
            workspace,
        };
        app.try_on(add("fluid"), true);
        app.tick(0.02);
        let first = steps(&app).expect("it flows");
        for _ in 0..10 {
            app.tick(0.02);
        }
        assert!(steps(&app) > Some(first));
        app.try_on(add("blur"), true);
        app.tick(0.02);
        assert_eq!(steps(&app), None);
        app.try_on(add("fluid"), true);
        app.tick(0.02);
        assert_eq!(steps(&app), Some(first));
        assert!(app.graph().get(id).is_none(), "and the document has none");
    }
}
