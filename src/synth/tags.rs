// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is on the tags of the timelines on one tick, and the order the Outputs draw in for it.
//!
//! **A tag's picture is of the clips on this frame**, and an Output on one of those draws before
//! what reads the tag. So the order is worked out each tick from what is on: two clips that are
//! never on one frame put no Output before another. The plan's own order stands for the rest, and
//! is the whole of it where no tag is read.
//!
//! **A tag is one picture, the same for all that read it.** An Output that is a clip on a tag it
//! reads is a loop, and so is one on a tag whose picture is made of its own. It reads the last frame
//! where it comes round, as every loop of Outputs does, and stands still while the playhead does.

use super::Synth;
use crate::graph::{Graph, NodeId, PortRef};
use crate::nodes::output::DEFAULT_RESOLUTION;
use crate::render::TagJob;
use crate::render::last::OutputClip;
use crate::timeline::{Laid, Layer, Layers};
use std::collections::{BTreeSet, HashSet};

/// Every clip on a timeline of `graph` that is an Output that reads a tag.
pub(super) fn own_clips(graph: &Graph) -> HashSet<OutputClip> {
    let tags = graph.iter().filter(|(_, n)| n.tag().is_some());
    let readers: HashSet<NodeId> = tags
        .flat_map(|(id, _)| graph.downstream_outputs(id))
        .collect();
    if readers.is_empty() {
        return HashSet::new();
    }
    let timelines = graph.iter().filter_map(|(id, n)| Some((id, n.timeline()?)));
    let clips = timelines.flat_map(|(id, held)| held.clips().map(move |clip| (id, clip)));
    let own = clips.filter_map(|(timeline, clip)| {
        Some(OutputClip {
            output: clip.source.output().filter(|o| readers.contains(o))?,
            timeline,
            clip: clip.id,
        })
    });
    own.collect()
}

impl Synth {
    /// What is on a tag this tick.
    fn on(&self, tag: PortRef) -> Option<&Laid> {
        self.layers_of(self.plan.tag(tag)?.timeline)?.of(tag.node)
    }

    /// The Outputs on these tags this tick.
    fn outputs_on<'a>(
        &'a self,
        tags: impl IntoIterator<Item = &'a PortRef>,
    ) -> impl Iterator<Item = NodeId> {
        let laid = tags.into_iter().filter_map(|tag| self.on(*tag));
        let shots = laid.flat_map(|laid| laid.layers.iter().flat_map(Layer::shots));
        shots.filter_map(|(_, shot)| shot.output())
    }

    /// The tags that what draws this tick samples, the passes and the inlets among that.
    fn sampled(&self, drawing: &HashSet<NodeId>) -> BTreeSet<PortRef> {
        let plan = &self.plan;
        let outputs = plan.outputs.iter().filter(|o| drawing.contains(&o.node));
        let passes = plan.passes.iter().filter(|p| p.draws(drawing));
        (outputs.flat_map(|o| &o.tags))
            .chain(passes.flat_map(|p| &p.tags))
            .chain(plan.inlets.iter().flat_map(|i| &i.tags))
            .copied()
            .collect()
    }

    /// The Outputs that `drawing` needs beside it this tick: those on the timelines that draw, and
    /// on the tags that what draws samples.
    pub(super) fn on_frame(&self, drawing: &HashSet<NodeId>) -> HashSet<NodeId> {
        let outputs = self.plan.outputs.iter();
        let timelines = outputs.filter(|o| o.composed && drawing.contains(&o.node));
        let layers = timelines.filter_map(|o| self.layers_of(o.node));
        let on = layers.flat_map(Layers::outputs);
        on.chain(self.outputs_on(&self.sampled(drawing))).collect()
    }

    /// Of these Outputs, those whose picture this tick is made of their own last one by way of a
    /// tag.
    pub(super) fn looped(&self, drawing: &HashSet<NodeId>) -> HashSet<NodeId> {
        if self.plan.outputs.iter().all(|o| o.tags.is_empty()) {
            return HashSet::new();
        }
        let outputs = self.plan.outputs.iter();
        let read = outputs.filter(|o| drawing.contains(&o.node) && !o.composed);
        let read: Vec<(NodeId, Vec<NodeId>)> = read
            .map(|o| {
                (
                    o.node,
                    self.outputs_on(&o.tags).chain(o.reads.clone()).collect(),
                )
            })
            .collect();
        let comes_round = |of: &NodeId| {
            let mut seen = HashSet::new();
            let mut stack = vec![*of];
            while let Some(id) = stack.pop() {
                let from = read.iter().find(|(reader, _)| *reader == id);
                for next in from.into_iter().flat_map(|(_, from)| from) {
                    if next == of {
                        return true;
                    }
                    if seen.insert(*next) {
                        stack.push(*next);
                    }
                }
            }
            false
        };
        read.iter().map(|(id, _)| *id).filter(comes_round).collect()
    }

    /// The places in the plan of its Outputs, in the order to draw them: the plan's, but for one on
    /// a tag, which comes with what it reads before the first that reads the tag.
    pub(super) fn order(&self, drawing: &HashSet<NodeId>) -> Vec<usize> {
        let outputs = &self.plan.outputs;
        let mut order = Vec::with_capacity(outputs.len());
        let mut begun = vec![false; outputs.len()];
        for at in 0..outputs.len() {
            self.put(at, drawing, &mut begun, &mut order);
        }
        order
    }

    fn put(
        &self,
        at: usize,
        drawing: &HashSet<NodeId>,
        begun: &mut [bool],
        order: &mut Vec<usize>,
    ) {
        if std::mem::replace(&mut begun[at], true) {
            return;
        }
        let of = &self.plan.outputs[at];
        let place = |id: &NodeId| self.plan.outputs.iter().position(|o| o.node == *id);
        if !self.plan.tags.is_empty() && drawing.contains(&of.node) {
            // One that comes later in the plan is read as it was last tick.
            let read = of.reads.iter().filter_map(place).filter(|read| *read < at);
            let on: Vec<NodeId> = self.outputs_on(&of.tags).collect();
            for first in read.chain(on.iter().filter_map(place)) {
                self.put(first, drawing, begun, order);
            }
        }
        order.push(at);
    }

    /// Every tag this tick draws.
    pub(super) fn tag_jobs(&self, drawing: &HashSet<NodeId>) -> Vec<TagJob> {
        let size = |of: Option<NodeId>| {
            let mut outputs = self.plan.outputs.iter();
            let of = outputs.find(|o| Some(o.node) == of);
            of.map_or(DEFAULT_RESOLUTION, |o| o.resolution)
        };
        let job = |port| {
            let film = size(self.plan.tag(port).map(|tag| tag.timeline));
            let laid = self.on(port).cloned().unwrap_or_default();
            let through = laid.through;
            TagJob {
                port,
                resolution: (through.as_ref()).map_or(film, |shot| size(shot.output())),
                layers: laid.layers,
                through: through.map(|shot| (shot, film)),
            }
        };
        self.sampled(drawing).into_iter().map(job).collect()
    }
}
