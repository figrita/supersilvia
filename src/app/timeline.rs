// SPDX-License-Identifier: AGPL-3.0-or-later

//! The timeline tab, answered: what it is drawn from, and what it asked for.

mod arrivals;
mod captions;
mod copied;
mod facing;
mod finding;
mod shelf;
pub(super) mod songs;
#[cfg(test)]
mod tests;

use super::App;
use super::render::Outcome;
use crate::command::Command;
use crate::graph::{NodeId, PortRef, WorkspaceId};
use crate::render::picture::Shown;
use crate::timeline::wave::Wave;
use crate::timeline::{Clip, ClipId, Frames, Picture, RowId, Shape, Source, Timeline};
use crate::ui::timeline::{Desk, Ended, Film, LetGo, Media, RowAsk, State, View};
use eframe::egui::Rect;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub(super) use copied::Copied;

/// How each timeline is being looked at, while the project is open.
pub(super) type Desks = HashMap<NodeId, Desk>;

/// What the timelines have beside their desks: what is known of the files on them, what is on
/// its way onto one, which is in front, and what was let go of over the window this frame.
#[derive(Default)]
pub(super) struct Backstage {
    pub(super) shelf: shelf::Shelf,
    pub(super) arrivals: arrivals::Arrivals,
    facing: facing::Facing,
    finding: finding::Finding,
    /// Files let go of over the window while this timeline was in front, and where its rows say
    /// that was, once they have been drawn.
    held: Option<(NodeId, Vec<PathBuf>)>,
    dropped: Vec<(Vec<PathBuf>, LetGo)>,
    /// Where the rows are, on a frame that has drawn them: they show what is in the hand
    /// themselves.
    pub(super) rows: Option<Rect>,
}

/// What the project knows of its media, as the rows ask for it.
struct Known<'a> {
    app: &'a App,
}

impl Media for Known<'_> {
    fn name(&self, source: &Source) -> String {
        self.app.doc.graph().source_name(source)
    }

    fn shape(&self, source: &Source) -> Option<Shape> {
        let Some(file) = source.asset() else {
            return self.app.patch_shape(source);
        };
        self.app.media.shapes().get(file)?.as_ref().ok().copied()
    }

    fn state(&self, source: &Source) -> State {
        match source {
            Source::Output(node) => match self.app.doc.graph().get(*node) {
                Some(n) if n.def.is_output && n.timeline().is_none() => State::Ready,
                _ => State::Missing,
            },
            Source::Video(file) | Source::Picture(file) | Source::Sound(file) => {
                if crate::nodes::Assets::is_coming(&self.app.project, file) {
                    return State::Preparing(None);
                }
                let state = self.app.backstage.shelf.state(file);
                let unread = matches!(self.app.media.shapes().get(file), Some(Err(_)));
                match (state, source) {
                    (State::Missing, _) => State::Missing,
                    _ if unread => State::Unreadable,
                    // What is heard of a video is its own sound, which is not converted.
                    (_, Source::Sound(_)) => State::Ready,
                    (state, _) => state,
                }
            }
            Source::Heard(node) => match self.app.doc.graph().clip_of(*node) {
                Some(Source::Heard(_)) => State::Ready,
                _ => State::Missing,
            },
            Source::Text(_) => State::Ready,
        }
    }

    fn film(&self, source: &Source) -> Option<Film> {
        let seen = matches!(source, Source::Video(_) | Source::Picture(_));
        self.app
            .backstage
            .shelf
            .film(source.asset().filter(|_| seen)?)
    }

    fn wave(&self, source: &Source) -> Option<Arc<Wave>> {
        self.app.backstage.shelf.wave(source.asset()?)
    }

    fn pictured(&self, timeline: NodeId, clip: ClipId) -> bool {
        let published = self.app.link.published();
        published.clips.contains_key(&(timeline, clip))
    }
}

impl App {
    /// Keep up with the media on the timelines that are open, and measure the project's files,
    /// those first. Once a frame, whatever it is drawing; it never waits.
    pub(super) fn keep_media(&mut self, ctx: &eframe::egui::Context) {
        let front = self.active_workspace();
        let open = self.project.session().open.iter().copied();
        let open: Vec<WorkspaceId> = (front.into_iter())
            .chain(open.filter(|id| Some(*id) != front))
            .collect();
        let busy = self.rendering();
        self.backstage.shelf.keep(
            ctx,
            (self.doc.graph(), &open),
            (&self.project, self.media.shapes()),
            busy,
        );
        for file in self.backstage.shelf.changed() {
            self.media.look_again(&file);
        }
        let arriving = self.backstage.arrivals.files().map(str::to_owned);
        let first: Vec<String> = arriving
            .chain(self.backstage.shelf.present().cloned())
            .collect();
        self.media.measure(ctx, &self.project, &first);
        self.put_arrivals_down(ctx);
        self.land_found();
    }

    /// The timeline in front, by its own tab or by a patch of it, where it may take the show's
    /// playhead: not while anything but the timeline itself is going out, in a window, over the
    /// network or into a file.
    pub(super) fn timeline_in_front(&self) -> Option<NodeId> {
        let id = self.faced()?;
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
        let throb = self.canvas.throb_at(ui.input(|i| i.time));
        let mut desk = self.desks.remove(&node).unwrap_or_default();
        let reading = self.canvas_reading(on);
        let frame = self.canvas_frame(on, &reading, None);
        let readout = reading.readouts.get(&node).cloned().unwrap_or_default();
        let head = self.timeline_head(node);
        let loud = self.link.snapshot().loud.get(&node).copied();
        let view = View {
            graph: self.doc.graph(),
            node,
            timeline: &timeline,
            head,
            loud: loud.unwrap_or_default(),
            media: &Known { app: self },
            lettered: &self.lettered(node, &timeline),
            theme: &self.theme,
            lock_cursor: self.prefs.get().lock_cursor_while_scrubbing,
            readout: &readout,
            render: reading.render,
            popped: self.wall.open(),
            frame: &frame,
            ended: self.render_ended(node),
            clipboard: self.clipboard(node),
            held: self.canvas.held(),
            throb,
            takes: self.takes_of(node),
        };
        // To the tab's own edges: each part of it has margins of its own.
        let margin = eframe::egui::Frame::central_panel(ui.style()).inner_margin;
        let whole = eframe::egui::UiBuilder::new().max_rect(ui.max_rect() + margin);
        let shown = ui.scope_builder(whole, |ui| crate::ui::timeline::show(ui, &mut desk, &view));
        let out = shown.inner;
        self.desks.insert(node, desk);
        (self.backstage.dropped, self.backstage.rows) = (out.dropped, out.rows);
        if let Some((media, to)) = out.landed {
            self.expect_on_timeline(node, media, to);
        }
        for command in out.transport {
            self.timeline_transport(node, command);
        }
        if out.plugged {
            self.canvas.let_go();
        }
        if let Some(cable) = out.cable {
            self.canvas.hold(cable);
        }
        if let Some(line) = out.said {
            self.say(line);
        }
        if let Some(clips) = out.copied {
            self.keep_copied(node, clips);
        }
        if let Some(at) = out.paste {
            self.bring_clips(node, at);
        }
        if let Some(file) = out.captions {
            self.ask_captions(node, file);
        }
        if let Some(file) = out.reveal {
            if file.is_dir() {
                crate::platform::files::reveal(file);
            } else {
                crate::platform::files::reveal_file(file);
            }
        }
        if let Some((row, at)) = out.cover {
            self.cover(node, row, at);
        }
        if let Some(clip) = out.duplicate {
            self.duplicate_patch(node, clip);
        }
        if let Some(patch) = out.open {
            self.open_workspace(patch);
        }
        if let Some((clip, what)) = out.find {
            self.find_in(ui.ctx(), node, clip, what);
        }
        self.apply_canvas(ui, out.effects);
        for asked in out.asked {
            match asked {
                RowAsk::Arm(row, on) => self.arm(node, row, on),
                RowAsk::New(row, def) => self.new_input(node, row, def),
                RowAsk::ArmNotes(row, on) => self.arm_notes(row, on),
                RowAsk::Keyboard(row) => self.new_keyboard(row),
            }
        }
        if out.record {
            self.toggle_take(node);
        }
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

    /// Pause a timeline that plays, or play one that does not.
    pub(super) fn toggle_timeline(&mut self, timeline: NodeId) {
        use crate::transport::Command::{Pause, Play};
        let playing = self.timeline_head(timeline).playing;
        self.timeline_transport(timeline, if playing { Pause } else { Play });
    }

    /// Where a timeline is, as the last tick left it.
    pub fn timeline_head(&self, timeline: NodeId) -> crate::timeline::Head {
        let heads = &self.link.snapshot().heads;
        heads.get(&timeline).copied().unwrap_or_default()
    }

    /// Have this number of a patch move along a timeline, from where it stands at the playhead
    /// there. Where that is one made for it, it gets a tab and the patch stays in front.
    pub fn automate(&mut self, to: PortRef, timeline: Option<NodeId>) {
        let made = if let Some(timeline) = timeline {
            let Some(held) = self.doc.graph().get(timeline).and_then(|n| n.timeline()) else {
                return;
            };
            let at = held.fps.frame(self.timeline_head(timeline).at);
            self.apply(Command::Automate { to, timeline, at })
        } else {
            let name = self.new_name(crate::graph::WorkspaceKind::Timeline);
            let layout = self.prefs.get().default_layout;
            self.apply(Command::AutomateNew { to, name, layout })
        };
        if let Err(e) = made {
            self.fail(format!("no row was made: {e}"));
        } else if timeline.is_none() {
            let new = self.doc.graph().workspaces().last().map(|w| w.id);
            self.project.session_mut().open.extend(new);
        }
    }

    /// Lay a patch of the layers under a row over them from `at`, with its clip selected, and show
    /// that patch, which has nothing in it yet but its Output.
    pub fn cover(&mut self, timeline: NodeId, row: Option<RowId>, at: Frames) {
        let made = self.apply(Command::Cover {
            timeline,
            row,
            at,
            name: self.new_name(crate::graph::WorkspaceKind::Video),
            layout: self.prefs.get().default_layout,
            width: self.canvas.width(),
        });
        if let Err(e) = made {
            self.fail(format!("no patch was made: {e}"));
            return;
        }
        let graph = self.doc.graph();
        let Some(on) = graph.workspaces().last().map(|w| w.id) else {
            return;
        };
        let held = graph.get(timeline).and_then(|n| n.timeline());
        let of_it = |clip: &&Clip| clip.source.output().and_then(|o| graph.patch_of(o)) == Some(on);
        let clip = held.and_then(|held| held.clips().find(of_it));
        let selected = clip.map(|clip| clip.id).into_iter().collect();
        self.desk_mut(timeline).selected = selected;
        // It was laid out for this canvas from its corner, as any new workspace is.
        let views = &mut self.project.session_mut().views;
        views.insert(on, crate::project::View::default());
        self.open_workspace(on);
    }

    /// How large the words on this timeline's frame are drawn, by their clip, and how much larger
    /// that is than at a Scale of 1.
    fn lettered(&self, node: NodeId, timeline: &Timeline) -> HashMap<ClipId, ((u32, u32), f32)> {
        let snapshot = self.link.snapshot();
        let layers = snapshot.layers.get(&node).into_iter();
        let shots = layers.flat_map(|layers| layers.shots());
        let says = |clip| {
            let source = timeline.clip(clip).map(|c| &c.source);
            matches!(source, Some(Source::Text(_)))
        };
        shots
            .filter(|(clip, _)| says(*clip))
            .filter_map(|(clip, shot)| {
                let Picture::Source(port) = shot.picture else {
                    return None;
                };
                let frame = snapshot.frames.get(&port)?;
                Some((clip, ((frame.width, frame.height), shot.fine)))
            })
            .collect()
    }

    /// How the last render ended, where it was of this timeline.
    fn render_ended(&self, node: NodeId) -> Option<Ended<'_>> {
        if self.media.render_output() != Some(node) {
            return None;
        }
        Some(match self.render_outcome()? {
            Outcome::Done {
                destination,
                without,
                ..
            } => Ended::Made(destination, without),
            Outcome::Canceled => Ended::Canceled,
            Outcome::Failed(why) => Ended::Failed(why),
        })
    }
}
