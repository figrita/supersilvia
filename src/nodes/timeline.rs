// SPDX-License-Identifier: AGPL-3.0-or-later

//! The node a timeline is: an Output whose picture is laid together from clips instead of drawn
//! from a cable.
//!
//! It is an Output in every other way, down to the options, so a deck, a window, a render, a
//! recording and a send ask nothing new of it. It stands on a workspace of its own kind
//! ([`WorkspaceKind::Timeline`](crate::graph::WorkspaceKind)) with its
//! [automation rows](super::automationrow) and nothing else. That has no canvas, so the library
//! does not offer it and nothing draws it as a node.
//!
//! What it plays is its one value, a [`Timeline`](crate::timeline::Timeline). Each tick its CPU half finds the frame under
//! the playhead and what is on it ([`near`]), brings every clip's picture to it and publishes
//! them ([`pictures`]), hands the synth the [`Layers`] the renderer lays together, and plays the
//! sound from the last tick's place to this one's ([`sounds`]).
//!
//! **A clip shown through an Output is a layer of that Output, and its own picture is what the
//! Output is made of for it** ([`Feed`]), which the synth hands the Clip nodes there. Two of an
//! Output's clips on one frame are two pictures, and the renderer draws the Output from each.
//!
//! **Live, a picture that is not ready is never a hole.** A clip shows the last frame its decoder
//! gave until the next is here, and one whose decoder is still opening leaves the whole picture
//! as it was, for a second at most. **A render waits** for all of it, so it is the same film
//! twice.

mod near;
mod paint;
mod pictures;
mod sounds;

use crate::audio::cut::Now;
use crate::graph::{NodeId, PortRef};
use crate::nodes::output::{
    FRAME, OFFLINE, RECORD, RECORD_FPS, RECORD_RATE, SEND, SHOW_A, SHOW_B, SNAP, VIDEO,
    output_options,
};
use crate::nodes::{Category, CpuDef, CpuNode, NodeDef, TickContext, ValueDef, ValueKind};
use crate::timeline::wave::Loud;
use crate::timeline::{Clip, Feed, Layers, Picture, Source, Timeline};
use near::{Near, Patches, Place, Want};
use pictures::{Folder, Pictures, State};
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

    /// The ports the picture on screen is made of, and the patches on it.
    fn on_screen(&self) -> BTreeSet<&'static str> {
        let shots = self.layers.layers.iter().flat_map(|layer| {
            let over = layer.over.as_ref().map(|over| &over.shot);
            std::iter::once(&layer.shot).chain(over)
        });
        let port = |picture| match picture {
            Picture::Source(port) => Some(port.key),
            Picture::Output(_) => None,
        };
        let feeds = self.layers.feeds.iter().map(|feed| feed.picture.key);
        let shots = shots.filter_map(|shot| port(shot.picture));
        shots.chain(feeds).collect()
    }

    /// The picture of each clip that is shown through an Output: those on the frame, front first,
    /// those that patches warm up for, and the ones nearest to it. One of those that is on its
    /// way leaves its patch with what it had, unless it is for a film.
    fn feeds(&self, id: NodeId, near: &Near<'_>, rendering: bool) -> Vec<Feed> {
        let port = |clip| match self.pictures.of(clip) {
            State::In(port) => Some(PortRef::new(id, port)),
            State::Coming | State::Nowhere => None,
        };
        let front = near.front_first(|clip| port(clip).is_some());
        let on = front.len();
        let wants = front.iter().chain(&near.beside).enumerate();
        wants
            .filter_map(|(i, want)| {
                let output = want.through?;
                let had = || {
                    let late = self.pictures.of(want.clip.id) == State::Coming && !rendering;
                    let mut feeds = self.layers.feeds.iter();
                    Some(feeds.find(|feed| late && feed.output == output)?.picture)
                };
                Some(Feed {
                    output,
                    clip: want.clip.id,
                    picture: port(want.clip.id).or_else(had)?,
                    on: i < on || near.warming.contains(&output),
                })
            })
            .collect()
    }

    /// Keep what a film of `timeline` turns out to go without.
    fn note_missing(&mut self, timeline: &Timeline) {
        const PATCH: &str = "a patch";
        let faults = self.pictures.faults().chain(self.sounds.faults());
        let lost: BTreeSet<&str> = (faults.map(|(file, _)| file))
            .filter(|file| !file.is_empty())
            .collect();
        if lost.is_empty() && !self.gone {
            return;
        }
        let mut without: Vec<String> = Vec::new();
        for clip in timeline.filmed() {
            let (name, lost) = match clip.source.asset() {
                Some(file) => (named(file), lost.contains(file)),
                None => (PATCH, self.gone && clip.source.output().is_some()),
            };
            let was = || self.without.iter().any(|n| n == name);
            if !without.iter().any(|n| n == name) && (lost || was()) {
                without.push(name.to_owned());
            }
        }
        self.without = without;
    }

    /// What is wrong, by the file it is wrong with.
    fn faults(&self) -> Vec<String> {
        let gone = self.gone.then(|| ("", "a patch on it is gone".to_owned()));
        let all = self.pictures.faults().chain(self.sounds.faults());
        let mut seen = BTreeSet::new();
        // A video and its own sound are one file.
        let all = all.filter(|(file, _)| file.is_empty() || seen.insert((*file).to_owned()));
        all.chain(gone)
            .map(|(file, why)| {
                let name = named(file);
                if name.is_empty() || why.contains(name) {
                    why
                } else {
                    format!("{name}: {why}")
                }
            })
            .collect()
    }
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
        self.turn(cue.head.at, cue.head.playing);
        let frame = timeline.fps.frame(cue.head.at);
        let from = timeline.span().0;
        let place = Place {
            frame,
            playing: cue.head.playing,
            backward: self.backward,
            before: (cue.rendering && frame < from).then_some(from),
        };
        let exists = |output: NodeId| ctx.node(output).is_some();
        let patches = Patches {
            exists: &exists,
            looked_at: &cue.looked_at,
        };
        let near = Near::of(&timeline, place, &patches);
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
        self.sounds.play(id, &timeline, &folder, (now, cue.volume));

        let is_gone = |clip: &Clip| clip.patch().is_some_and(|output| !exists(output));
        self.gone = near.showing.iter().any(|want| is_gone(want.clip));
        if cue.rendering {
            self.note_missing(&timeline);
        }
        let picture = |clip: &Clip| match &clip.source {
            Source::Output(node) => (!is_gone(clip)).then_some(Picture::Output(*node)),
            _ => match self.pictures.of(clip.id) {
                // One whose patch is gone is shown as it is.
                State::In(port) => Some(match clip.through.filter(|_| !is_gone(clip)) {
                    Some(output) => Picture::Output(output),
                    None => Picture::Source(PortRef::new(id, port)),
                }),
                State::Coming | State::Nowhere => None,
            },
        };
        let mut layers = timeline.layers(frame, picture);
        for layer in &mut layers {
            layer.shot.fine = self.pictures.fine(layer.clip);
            if let Some(over) = &mut layer.over {
                over.shot.fine = self.pictures.fine(over.clip);
            }
        }
        let layers = Layers {
            layers,
            feeds: self.feeds(id, &near, cue.rendering),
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
