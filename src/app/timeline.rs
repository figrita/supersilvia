// SPDX-License-Identifier: AGPL-3.0-or-later

//! The timeline tab, answered: what it is drawn from, and what it asked for.

mod arrivals;
mod captions;
mod copied;
mod facing;
mod looks;
mod patching;
mod shelf;
#[cfg(test)]
mod tests;
mod voice;

use super::App;
use super::render::Outcome;
use crate::graph::{NodeId, WorkspaceId};
use crate::nodes::effects::Chains;
use crate::render::picture::Shown;
use crate::timeline::wave::Wave;
use crate::timeline::words::Look;
use crate::timeline::{ClipId, Picture, Shape, Source, Timeline};
use crate::ui::timeline::{
    Choice, Desk, Ended, Film, LetGo, Levels, LookAsk, Media, State, View, Voice,
};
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
    voices: voice::Voices,
    looks: looks::Looks,
    facing: facing::Facing,
    /// Files let go of over the window while this timeline was in front, and where its rows say
    /// that was, once they have been drawn.
    held: Option<(NodeId, Vec<PathBuf>)>,
    dropped: Vec<(Vec<PathBuf>, LetGo)>,
    /// Where the rows are, on a frame that has drawn them: they show what is in the hand
    /// themselves.
    pub(super) rows: Option<Rect>,
    /// What is in the patches of each timeline's clips, and the shape the graph had then.
    chains: HashMap<NodeId, (u64, Arc<Chains>)>,
}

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
            Source::Color(paint) => paint.name().to_owned(),
        }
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
            Source::Text(_) | Source::Color(_) => State::Ready,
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
        let (file, stage) = (source.asset()?, &self.app.backstage);
        (stage.shelf.wave(file)).or_else(|| stage.voices.wave(file))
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
        let over = self.skims.take_over();
        self.backstage.shelf.keep(
            ctx,
            (self.doc.graph(), &open),
            (&self.project, self.media.shapes()),
            over.as_deref(),
            busy,
        );
        let shape = over.as_ref().and_then(|file| self.media.shapes().get(file));
        let fps = shape.and_then(|s| s.as_ref().ok()?.fps);
        let film = over
            .as_ref()
            .and_then(|file| self.backstage.shelf.film(file));
        self.skims.know(over, fps, film);
        for file in self.backstage.shelf.changed() {
            self.media.look_again(&file);
        }
        let arriving = self.backstage.arrivals.files().map(str::to_owned);
        let first: Vec<String> = arriving
            .chain(self.backstage.shelf.present().cloned())
            .collect();
        self.media.measure(ctx, &self.project, &first);
        self.put_arrivals_down(ctx);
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
        let timeline = (self.with_voice(node, timeline)).unwrap_or_else(|| Arc::clone(timeline));
        let (inputs, input) = self.voices_offered();
        let mut desk = self.desks.remove(&node).unwrap_or_default();
        let chains = self.chains_of(node, &timeline);
        let mut selected = desk.selected.iter().filter_map(|id| timeline.clip(*id));
        if selected.any(|clip| matches!(clip.source, Source::Text(_))) {
            let looks = &mut self.backstage.looks;
            let kept = &self.prefs.get().looks;
            looks.keep(ui.ctx(), Look::ready().iter().chain(kept));
        }
        let reading = self.canvas_reading(on);
        let frame = self.canvas_frame(on, &reading, None);
        let readout = reading.readouts.get(&node).cloned().unwrap_or_default();
        let head = self.link.snapshot().heads.get(&node).copied();
        let loud = self.link.snapshot().loud.get(&node).copied();
        let view = View {
            graph: self.doc.graph(),
            node,
            timeline: &timeline,
            head: head.unwrap_or_default(),
            loud: loud.unwrap_or_default(),
            media: &Known { app: self },
            chains: &chains,
            lettered: &self.lettered(node, &timeline),
            looks: self.backstage.looks.pictures(),
            kept: &self.prefs.get().looks,
            theme: &self.theme,
            lock_cursor: self.prefs.get().lock_cursor_while_scrubbing,
            readout: &readout,
            render: reading.render,
            popped: self.wall.open(),
            frame: &frame,
            ended: self.render_ended(node),
            clipboard: self.clipboard(),
            voice: Voice {
                inputs: &inputs,
                chosen: input.as_deref(),
                now: self.voice_on(node),
            },
            trying: self.is_trying(),
        };
        // To the tab's own edges: each part of it has margins of its own.
        let margin = eframe::egui::Frame::central_panel(ui.style()).inner_margin;
        let whole = eframe::egui::UiBuilder::new().max_rect(ui.max_rect() + margin);
        let shown = ui.scope_builder(whole, |ui| crate::ui::timeline::show(ui, &mut desk, &view));
        let mut out = shown.inner;
        self.desks.insert(node, desk);
        (self.backstage.dropped, self.backstage.rows) = (out.dropped, out.rows);
        if let Some((media, to)) = out.landed {
            self.expect_on_timeline(node, media, to);
        }
        for command in out.transport {
            self.timeline_transport(node, command);
        }
        if let Some(line) = out.said {
            self.say(line);
        }
        if let Some(clips) = out.copied {
            self.keep_copied(clips);
        }
        if let Some(at) = out.paste {
            self.bring_clips(node, at);
        }
        if let Some(file) = out.captions {
            self.ask_captions(node, file);
        }
        if let Some(clip) = out.patch {
            self.make_patch_of(node, clip);
        }
        if let Some((slug, on)) = out.effect {
            self.add_effect(node, slug, on);
        }
        let pointed = out.pointed.and_then(|choice| match choice {
            Choice::Effect(slug, on) => self.effect_on(node, (slug, None), on),
        });
        if let Some(edit) = pointed {
            self.point_at(edit);
        }
        if let Some((clip, file)) = out.given {
            self.give_clip_file(node, clip, file);
        }
        if let Some(ask) = out.voice {
            self.answer_voice(node, ask);
        }
        match out.look {
            Some(LookAsk::Keep(look)) => self.prefs.keep_look(look),
            Some(LookAsk::Rename(from, to)) => self.prefs.rename_look(&from, &to),
            Some(LookAsk::Remove(name)) => self.prefs.remove_look(&name),
            None => {}
        }
        if let Some(file) = out.reveal {
            if file.is_dir() {
                crate::platform::files::reveal(file);
            } else {
                crate::platform::files::reveal_file(file);
            }
        }
        // The way into a patch is to all of it, and to any other node it is to that one.
        if let Some((workspace, node)) = out.effects.navigate
            && self.doc.graph().get(node).is_some_and(|n| n.def.is_output)
        {
            out.effects.navigate = None;
            self.open_patch(workspace, node);
        }
        if let Some(levels) = out.levels {
            self.draw_levels(ui, node, levels);
        }
        self.apply_canvas(ui, out.effects);
        // After the frame's own picture was offered, which this is read in place of.
        if let Some((clip, at)) = out.color_of {
            self.offer_clip(node, clip, at);
        }
        true
    }

    /// Put the levels of a timeline's picture in their slot, once there is what counts them.
    fn draw_levels(&self, ui: &eframe::egui::Ui, node: NodeId, levels: Levels) {
        let Some(viewer) = &self.viewer else {
            return;
        };
        let ctx = ui.ctx().clone();
        let made = move || ctx.request_repaint();
        let Levels { rect, slot, places } = levels;
        let published = self.link.published();
        if let Some(drawn) = viewer.scopes_callback(published, rect, node, places, made) {
            ui.painter().set(slot, drawn);
        }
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

    /// How large the words on this timeline's frame are drawn, by their clip, and how much larger
    /// that is than at a Scale of 1.
    fn lettered(&self, node: NodeId, timeline: &Timeline) -> HashMap<ClipId, ((u32, u32), f32)> {
        let snapshot = self.link.snapshot();
        let layers = snapshot.layers.get(&node).into_iter();
        let shots = layers.flat_map(|l| &l.layers).flat_map(|layer| {
            let over = layer.over.as_ref().map(|over| (over.clip, &over.shot));
            std::iter::once((layer.clip, &layer.shot)).chain(over)
        });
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
