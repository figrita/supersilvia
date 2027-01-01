// SPDX-License-Identifier: AGPL-3.0-or-later

//! The node a timeline is: an Output whose picture is laid together from clips instead of drawn
//! from a cable.
//!
//! It is an Output in every other way, down to the options, so a deck, a window, a render, a
//! recording and a send ask nothing new of it. It stands on a workspace of its own kind
//! ([`WorkspaceKind::Timeline`](crate::graph::WorkspaceKind)) with its
//! [automation](super::automationrow) and [action rows](super::actionrow) and nothing else. That has no canvas, so the library
//! does not offer it and nothing draws it as a node.
//!
//! What it plays is its one value, a [`Timeline`](crate::timeline::Timeline). Each tick its CPU half finds the frame under
//! the playhead and what is on it ([`near`]), brings every clip's picture to it and publishes
//! them ([`pictures`]), hands the synth the [`Layers`] the renderer lays together, and plays the
//! sound from the last tick's place to this one's ([`sounds`]).
//!
//! **It says what is on its [tags](super::tag) too**, of those that something reads: the layers of a
//! picture's, among the [`Layers`], and how loud a sound's is and what captions say, which it publishes
//! on the tag's own port. It ticks ahead of every node that is not its own, so that is this tick's number.
//!
//! **Live, a picture that is not ready is never a hole.** A clip shows the last frame its decoder
//! gave until the next is here, and one whose decoder is still opening leaves the whole picture
//! as it was, for a second at most. **A render waits** for all of it, so it is the same film
//! twice.

mod files;
mod near;
mod pictures;
mod sounds;

use crate::audio::cut::Now;
use crate::graph::{NodeId, PortRef};
use crate::nodes::cpu::Brought;
use crate::nodes::output::{
    FRAME, OFFLINE, RECORD, RECORD_FPS, RECORD_RATE, SEND, SHOW_A, SHOW_B, SNAP, VIDEO,
    output_options,
};
use crate::nodes::{Category, CpuDef, CpuNode, NodeDef, TickContext, ValueDef, ValueKind};
use crate::timeline::tag::Of;
use crate::timeline::wave::Loud;
use crate::timeline::{Clip, Layer, Layers, Picture, RowId, Source, Timeline};
use near::{Near, Place, Want};
use pictures::{Folder, Pictures, State};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The key its [`Timeline`](crate::timeline::Timeline) is held under.
pub const CLIPS: &str = "clips";

/// The choice of a render's and a recording's Sound that is the timeline's own.
pub const SOUND: &str = "timeline";

/// What a file of a timeline may listen to.
const SOUNDS: &[(&str, &str)] = &[
    (SOUND, "The timeline"),
    ("heard", "What you hear"),
    ("none", "None"),
];

pub static DEF: NodeDef = NodeDef {
    slug: "timeline",
    category: Category::Output,
    icon: "🎬",
    label: "Timeline",
    tooltip: "Clips on rows, cut together into one picture and one sound.",
    inputs: &[SHOW_A, SHOW_B, SNAP],
    hidden: &[RECORD_RATE],
    outputs: &[FRAME],
    options: output_options!(SOUNDS, VIDEO, []),
    values: &[ValueDef {
        key: CLIPS,
        label: "",
        kind: ValueKind::Timeline,
    }],
    is_output: true,
    devices: crate::nodes::device::SENDS,
    row_headings: &[OFFLINE, RECORD, SEND],
    unbindable: &[RECORD_FPS],
    regions: &[crate::nodes::Region::Render],
    cpu: Some(CpuDef {
        create: || Box::new(Player::default()),
        live: false,
        integrates: false,
    }),
    offered: || false,
    ..NodeDef::EMPTY
};

/// How long the picture is kept as it was for a clip that is not ready.
const HOLD: Duration = Duration::from_secs(1);

/// A move farther than this between two ticks went somewhere else, in seconds.
const JUMP: f64 = 1.0;

/// Plays one timeline.
#[derive(Default)]
struct Player {
    layers: Arc<Layers>,
    pictures: Pictures,
    sounds: sounds::Sounds,
    /// Where it was at the last tick, in seconds.
    was: Option<f64>,
    /// The way it was last going.
    backward: bool,
    /// Since when the picture is kept as it was.
    kept: Option<Instant>,
    /// Clips on screen show patches that are gone.
    gone: bool,
    /// What the film being rendered goes without: its files and patches that were not there when it
    /// came to them, in the order they are on it.
    without: Vec<String>,
}

impl Player {
    /// Which way it is going, from its last place to `at`.
    fn turn(&mut self, at: f64, playing: bool) {
        let moved = at - self.was.replace(at).unwrap_or(at);
        if playing || moved.abs() > JUMP {
            self.backward = false;
        } else if moved != 0.0 {
            self.backward = moved < 0.0;
        }
    }

    /// The ports what is on screen is made of, on the frame and in the tags.
    fn on_screen(&self) -> BTreeSet<&'static str> {
        let tags = self.layers.tags.iter().flat_map(|(_, layers)| layers);
        let shots = self.layers.layers.iter().chain(tags).flat_map(Layer::shots);
        shots
            .filter_map(|(_, shot)| match shot.picture {
                Picture::Source(port) => Some(port.key),
                Picture::Output(_) => None,
            })
            .collect()
    }

    /// Keep what a film of `timeline` turns out to go without, with these tags of it read.
    fn note_missing(&mut self, timeline: &Timeline, tags: &[(PortRef, Of)]) {
        const PATCH: &str = "a patch";
        let lost: BTreeSet<String> = (self.all_faults().map(|(file, _)| file))
            .filter(|file| !file.is_empty())
            .collect();
        if lost.is_empty() && !self.gone {
            return;
        }
        let mut without: Vec<String> = Vec::new();
        let tags: Vec<&Of> = tags.iter().map(|(_, of)| of).collect();
        for clip in timeline.filmed(&tags) {
            let patch = clip.source.patch();
            let file = clip.source.asset().map(str::to_owned);
            let file = file.or_else(|| self.sounds.files.file(patch?));
            let (name, lost) = match &file {
                Some(file) => (named(file), lost.contains(file)),
                None => (PATCH, self.gone && patch.is_some()),
            };
            let was = || self.without.iter().any(|n| n == name);
            if !without.iter().any(|n| n == name) && (lost || was()) {
                without.push(name.to_owned());
            }
        }
        self.without = without;
    }

    /// Every file that is wrong, of its pictures and its sounds, and why.
    fn all_faults(&self) -> impl Iterator<Item = (String, String)> {
        let pictures = self.pictures.faults();
        let pictures = pictures.map(|(file, why)| (file.to_owned(), why));
        pictures.chain(self.sounds.faults())
    }

    /// What is wrong, by the file it is wrong with.
    fn faults(&self) -> Vec<String> {
        let gone = self
            .gone
            .then(|| (String::new(), "a patch on it is gone".to_owned()));
        let all = self.all_faults();
        let mut seen = BTreeSet::new();
        // A video and its own sound are one file.
        let all = all.filter(|(file, _)| file.is_empty() || seen.insert(file.clone()));
        all.chain(gone)
            .map(|(file, why)| {
                let name = named(&file);
                if name.is_empty() || why.contains(name) {
                    why
                } else {
                    format!("{name}: {why}")
                }
            })
            .collect()
    }
}

/// The timeline with these rows off.
fn hushed<'t>(timeline: &'t Arc<Timeline>, rows: &[RowId]) -> Cow<'t, Timeline> {
    if rows.is_empty() {
        return Cow::Borrowed(timeline);
    }
    let mut timeline = Timeline::clone(timeline);
    let hushed = timeline.rows.iter_mut();
    hushed
        .filter(|row| rows.contains(&row.id))
        .for_each(|row| row.off = true);
    Cow::Owned(timeline)
}

/// What a file is called.
fn named(file: &str) -> &str {
    file.rsplit('/').next().unwrap_or(file)
}

impl CpuNode for Player {
    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let Some(timeline) = ctx.node(id).and_then(|n| n.timeline()).cloned() else {
            return;
        };
        let cue = ctx.cue().clone();
        // Where its pictures are: while nobody sees them, where they were last seen, so that none
        // is read.
        let mut seen_at = cue.head;
        if cue.unseen {
            seen_at.at = self.was.unwrap_or(seen_at.at);
            seen_at.playing = false;
        }
        self.turn(seen_at.at, seen_at.playing);
        let frame = timeline.fps.frame(seen_at.at);
        let from = timeline.span().0;
        let place = Place {
            frame,
            playing: seen_at.playing,
            backward: self.backward,
            before: (cue.rendering && frame < from).then_some(from),
        };
        let exists = |output: NodeId| ctx.node(output).is_some();
        let of = |key| move |tag: &&(PortRef, Of)| tag.0.key == key;
        let seen: Vec<_> = cue.tags.iter().filter(of(super::tag::FRAME)).collect();
        let read: Vec<&Of> = seen.iter().map(|(_, of)| of).collect();
        let near = Near::of(&timeline, place, &read, exists);
        let resolve = |file: &str| ctx.resolve(file);
        let cache = ctx.cache_dir();
        let folder = Folder {
            resolve: &resolve,
            cache: &cache,
        };
        self.pictures
            .follow(&timeline, &near, &folder, &self.on_screen());
        let now = Now {
            elapsed: ctx.heard_at(cue.head.at, None).elapsed,
            head: cue.head,
            changed: false,
            rendering: cue.rendering,
            scrubs: cue.scrubs,
        };
        let heard = timeline.clips().filter_map(|clip| match clip.source {
            Source::Heard(node) => Some(node),
            _ => None,
        });
        let heard: BTreeSet<NodeId> = heard.collect();
        let is_file = |id: &NodeId| {
            ctx.node(*id)
                .is_some_and(|n| n.def.slug == super::sound::tape::DEF.slug)
        };
        let (files, outs): (Vec<_>, Vec<_>) = heard.into_iter().partition(is_file);
        self.sounds.files.follow(&files, now.elapsed, ctx);
        self.sounds.follow(&timeline, &folder);
        let heard = hushed(&timeline, &cue.hushed);
        self.sounds.play(id, &heard, (now, cue.volume));
        let tags = cue.tags.iter().filter(of(super::tag::VOLUME));
        let into = |node| PortRef::new(node, super::tag::SOUND);
        let cabled = tags
            .clone()
            .filter(|(port, _)| ctx.is_read(port.node, super::tag::SOUND))
            .map(|(port, of)| (into(port.node), of));
        self.sounds.bring(&timeline, cabled, now);
        self.sounds.set(id, &heard, outs.into_iter(), now);
        let loud: Vec<_> = tags
            .map(|(port, of)| (port, self.sounds.loud_of(&timeline, of, cue.head.at)))
            .collect();

        let is_gone = |clip: &Clip| clip.source.patch().is_some_and(|patch| !exists(patch));
        self.gone = near.showing.iter().any(|want| is_gone(want.clip));
        if cue.rendering {
            self.note_missing(&timeline, &cue.tags);
        }
        let picture = |clip: &Clip| match &clip.source {
            Source::Output(node) => exists(*node).then_some(Picture::Output(*node)),
            _ => match self.pictures.of(clip.id) {
                State::In(port) => Some(Picture::Source(PortRef::new(id, port))),
                State::Coming | State::Nowhere => None,
            },
        };
        let layers = |of: Option<&Of>| {
            let mut layers = timeline.layers(frame, of, picture);
            for layer in &mut layers {
                layer.shot.fine = self.pictures.fine(layer.clip);
                if let Some(over) = &mut layer.over {
                    over.shot.fine = self.pictures.fine(over.clip);
                }
            }
            layers
        };
        let layers = Layers {
            layers: layers(None),
            tags: (seen.iter())
                .map(|(port, of)| (port.node, layers(Some(of))))
                .collect(),
            warming: near.warming,
        };
        let coming = |want: &Want<'_>| self.pictures.of(want.clip.id) == State::Coming;
        let late = !cue.rendering && near.showing.iter().any(coming);
        let since = late.then(|| self.kept.unwrap_or_else(Instant::now));
        self.kept = since;
        let keep = since.is_some_and(|since| since.elapsed() < HOLD);
        if !keep && *self.layers != layers {
            self.layers = Arc::new(layers);
        }
        for (port, loud) in loud {
            ctx.publish(port.node, port.key, loud.into());
        }
        // Where it is, and not where it was last seen: words are read with no picture of them.
        let now = timeline.fps.frame(cue.head.at);
        for (port, of) in cue.tags.iter().filter(of(super::tag::SAID)) {
            if let Of::Words(row) = of {
                ctx.publish_text(port.node, port.key, timeline.said(*row, now));
            }
        }
        for (port, frame) in self.pictures.frames() {
            match frame {
                Some(frame) => ctx.publish_frame(id, port, Arc::clone(frame)),
                None => ctx.withdraw_frame(id, port),
            }
        }
    }

    /// Where it is and what it has played. Its decoders, its files and its sounds stay open.
    fn reset(&mut self) {
        self.layers = Arc::default();
        self.sounds.rewind();
        (self.was, self.backward, self.kept) = (None, false, None);
        self.without.clear();
    }

    fn reset_in_place(&self) -> bool {
        true
    }

    fn waiting(&self) -> bool {
        self.pictures.waiting() || self.sounds.waiting()
    }

    fn preparing(&self) -> bool {
        self.pictures.preparing() || self.sounds.waiting()
    }

    fn layers(&self) -> Option<&Arc<Layers>> {
        Some(&self.layers)
    }

    fn sounds(&self) -> &[Brought] {
        self.sounds.brought()
    }

    fn loud(&self) -> Option<Loud> {
        Some(self.sounds.loud())
    }

    fn without(&self) -> &[String] {
        &self.without
    }

    fn error(&self) -> Option<String> {
        let faults = self.faults();
        let first = faults.first()?;
        Some(match faults.len() - 1 {
            0 => first.clone(),
            more => format!("{first}, and {more} more"),
        })
    }

    fn status(&self) -> Option<String> {
        if let Some((files, far, took)) = self.pictures.converting() {
            let what = if files == 1 {
                "clip".to_owned()
            } else {
                format!("{files} clips")
            };
            let far = far * 100.0;
            let took = super::video::clock(took);
            return Some(format!("Preparing {what}… {far:.0}%  {took}"));
        }
        if self.sounds.loading() {
            return Some("Reading sound…".to_owned());
        }
        self.error()
    }

    fn progress(&self) -> Option<f32> {
        self.pictures.converting().map(|(_, far, _)| far)
    }

    fn debug(&self) -> Option<String> {
        Some(self.pictures.open()).filter(|open| !open.is_empty())
    }
}
