// SPDX-License-Identifier: AGPL-3.0-or-later

//! The timeline tab, answered: what it is drawn from, and what it asked for.

use super::App;
use super::render::Outcome;
use crate::graph::{NodeId, WorkspaceId};
use crate::render::picture::Shown;
use crate::timeline::wave::Wave;
use crate::timeline::{Shape, Source};
use crate::ui::timeline::{Desk, Ended, Film, Media, State, View};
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

    /// Draw the timeline of this workspace where it is one, and answer it. False where it is
    /// not.
    pub(super) fn show_timeline(&mut self, ui: &mut eframe::egui::Ui, on: WorkspaceId) -> bool {
        let Some((node, timeline)) = self.doc.graph().timeline_on(on) else {
            return false;
        };
        let timeline = Arc::clone(timeline);
        let mut desk = self.desks.remove(&node).unwrap_or_default();
        let reading = self.canvas_reading(on);
        let frame = self.canvas_frame(on, &reading, None);
        let readout = reading.readouts.get(&node).cloned().unwrap_or_default();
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
            render: reading.render,
            popped: self.wall.open(),
            frame: &frame,
            ended: self.render_ended(node),
        };
        // To the tab's own edges: each part of it has margins of its own.
        let margin = eframe::egui::Frame::central_panel(ui.style()).inner_margin;
        let whole = eframe::egui::UiBuilder::new().max_rect(ui.max_rect() + margin);
        let shown = ui.scope_builder(whole, |ui| crate::ui::timeline::show(ui, &mut desk, &view));
        let out = shown.inner;
        self.desks.insert(node, desk);
        for command in out.transport {
            self.timeline_transport(node, command);
        }
        if let Some(line) = out.said {
            self.say(line);
        }
        if let Some(file) = out.reveal {
            if file.is_dir() {
                crate::platform::files::reveal(file);
            } else {
                crate::platform::files::reveal_file(file);
            }
        }
        self.apply_canvas(ui, out.effects);
        true
    }

    /// How this timeline is being looked at: what is selected, and what its panel is for.
    pub fn desk_mut(&mut self, timeline: NodeId) -> &mut Desk {
        self.desks.entry(timeline).or_default()
    }

    /// Play, stop or move this timeline's own playhead.
    pub fn timeline_transport(&mut self, timeline: NodeId, command: crate::transport::Command) {
        let command = crate::synth::Msg::Head(timeline, command);
        self.link.send(command);
    }

    /// How the last render ended, where it was of this timeline.
    fn render_ended(&self, node: NodeId) -> Option<Ended<'_>> {
        if self.media.render_output() != Some(node) {
            return None;
        }
        Some(match self.render_outcome()? {
            Outcome::Done { destination, .. } => Ended::Made(destination),
            Outcome::Canceled => Ended::Canceled,
            Outcome::Failed(why) => Ended::Failed(why),
        })
    }
}
