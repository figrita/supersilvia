// SPDX-License-Identifier: AGPL-3.0-or-later

//! The timeline tab, answered: what it is drawn from, and what it asked for.

use super::App;
use crate::graph::{NodeId, WorkspaceId, WorkspaceKind};
use crate::render::picture::Shown;
use crate::timeline::wave::Wave;
use crate::timeline::{Shape, Source};
use crate::ui::timeline::{Desk, Film, Media, State, View};
use std::collections::HashMap;
use std::sync::Arc;

/// How each timeline is being looked at, while the project is open.
pub(super) type Desks = HashMap<NodeId, Desk>;

/// What the project knows of its media, as the rows ask for it.
struct Known<'a> {
    app: &'a App,
}

impl Media for Known<'_> {
    fn name(&self, source: &Source) -> String {
        match source {
            Source::Video(file) | Source::Picture(file) | Source::Sound(file) => {
                let name = file.rsplit('/').next().unwrap_or(file);
                name.to_owned()
            }
            Source::Output(node) => (self.app.home_of(*node))
                .and_then(|w| self.app.doc.graph().workspace(w))
                .map_or_else(|| "a patch".to_owned(), |w| w.name.clone()),
            Source::Text(words) => words.name(),
        }
    }

    fn shape(&self, source: &Source) -> Option<Shape> {
        let _ = source;
        None
    }

    fn state(&self, source: &Source) -> State {
        let there = match source {
            Source::Output(node) => self.app.doc.graph().get(*node).is_some(),
            Source::Text(_) => true,
            Source::Video(file) | Source::Picture(file) | Source::Sound(file) => {
                self.app.project.resolve(file).exists()
            }
        };
        if there { State::Ready } else { State::Missing }
    }

    fn film(&self, _source: &Source) -> Option<Film> {
        None
    }

    fn wave(&self, _source: &Source) -> Option<Arc<Wave>> {
        None
    }
}

impl App {
    /// The timeline on screen, where opening its tab may take the show's playhead: not while
    /// anything but the timeline itself is going out, in a window, over the network or into a
    /// file.
    pub(super) fn timeline_in_front(&self) -> Option<NodeId> {
        let (id, _) = self.doc.graph().timeline_on(self.active_workspace()?)?;
        let own = Shown::Node {
            node: id,
            port: None,
        };
        let windows = self.wall.open().iter().any(|p| p.picture != own);
        let sent = self.sent_outputs().iter().any(|o| *o != id);
        let mix = self.sending.mix.ndi || self.sending.mix.syphon;
        let recorded = (self.link.snapshot().recordings.iter()).any(|r| r.output != id);
        (!windows && !sent && !mix && !recorded).then_some(id)
    }

    /// Whether the tab showing is a timeline's, which has rows where another has a canvas: the
    /// keys, the menu's zoom and what is dropped are its own there.
    pub(super) fn shows_timeline(&self) -> bool {
        self.active_kind() == Some(WorkspaceKind::Timeline)
    }

    /// The desk of the timeline showing.
    fn desk_showing(&self) -> Option<(NodeId, &Desk)> {
        let (id, _) = self.doc.graph().timeline_on(self.active_workspace()?)?;
        Some((id, self.desks.get(&id)?))
    }

    /// Whether files let go of here are for the timeline's rows, which place them themselves.
    pub(super) fn rows_take(&self, ctx: &eframe::egui::Context) -> bool {
        let at = ctx.input(|i| i.pointer.latest_pos());
        let desk = self.desk_showing();
        desk.is_some_and(|(_, desk)| at.is_some_and(|at| desk.takes(at)))
    }

    /// The View menu's zoom, and its keys, on the timeline showing.
    pub(super) fn zoom_timeline(&mut self, step: crate::ui::menu::Zoom) {
        let showing = self.desk_showing().map(|(id, _)| id);
        if let Some(desk) = showing.and_then(|id| self.desks.get_mut(&id)) {
            desk.zoom(step);
        }
    }

    /// Draw the timeline of this workspace where it is one, and answer it. False where it is
    /// not.
    pub(super) fn show_timeline(&mut self, ui: &mut eframe::egui::Ui, on: WorkspaceId) -> bool {
        let Some((node, timeline)) = self.doc.graph().timeline_on(on) else {
            return false;
        };
        let timeline = Arc::clone(timeline);
        let mut desk = self.desks.remove(&node).unwrap_or_default();
        let readouts = self.output_readouts();
        let readout = readouts.get(&node).cloned().unwrap_or_default();
        let head = self.link.snapshot().heads.get(&node).copied();
        let view = View {
            graph: self.doc.graph(),
            node,
            timeline: &timeline,
            head: head.unwrap_or_default(),
            media: &Known { app: self },
            theme: &self.theme,
            lock_cursor: self.prefs.get().lock_cursor_while_scrubbing,
            readout: &readout,
            render: self.render_view(),
            popped: self.wall.open(),
        };
        let out = crate::ui::timeline::show(ui, &mut desk, &view);
        self.desks.insert(node, desk);
        for command in out.transport {
            self.link.send(crate::synth::Msg::Head(node, command));
        }
        if let Some(line) = out.said {
            self.say(line);
        }
        self.apply_canvas(ui, out.effects);
        true
    }
}
