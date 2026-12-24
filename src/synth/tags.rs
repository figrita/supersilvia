// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is on the tags of the timelines on one tick, and the order the Outputs draw in for it.
//!
//! **A tag's picture is of the clips on this frame**, and an Output on one of those draws before
//! what reads the tag. So the order is worked out each tick from what is on: two clips that are
//! never on one frame put no Output before another. The plan's own order stands for the rest, and
//! is the whole of it where no tag is read.
//!
//! **An Output on a clip of a tag it reads has the tag without itself**
//! ([`before_patch`]), so what is shown through it is no loop. A loop that is one all the same, an
//! Output that reads a tag with another on it that reads the first, reads the last frame where it
//! comes round, as every loop of Outputs does, and stands still while the playhead does.

use super::Synth;
use crate::graph::{Graph, NodeId};
use crate::nodes::output::DEFAULT_RESOLUTION;
use crate::render::TagJob;
use crate::render::composite::TagView;
use crate::render::last::OutputClip;
use crate::timeline::{Layer, before_patch};
use std::borrow::Cow;
use std::collections::HashSet;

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
    /// The layers of a tag this tick, as `view` has it.
    fn on(&self, view: &TagView) -> Cow<'_, [Layer]> {
        let tag = self.plan.tag(view.port);
        let layers = tag.and_then(|tag| self.layers_of(tag.timeline));
        let layers = layers.map_or(&[][..], |layers| layers.of(view.port.node));
        match view.before {
            None => Cow::Borrowed(layers),
            Some(output) => Cow::Owned(before_patch(output, layers)),
        }
    }

    /// The Outputs on these tags this tick.
    fn outputs_on(&self, tags: &[TagView]) -> Vec<NodeId> {
        let mut outputs = Vec::new();
        for view in tags {
            let layers = self.on(view);
            let shots = layers.iter().flat_map(Layer::shots);
            outputs.extend(shots.filter_map(|(_, shot)| shot.output()));
        }
        outputs
    }

    /// The Outputs that `drawing` needs beside it this tick: those on the timelines that draw, and
    /// on the tags that what draws samples.
    pub(super) fn on_frame(&self, drawing: &HashSet<NodeId>) -> HashSet<NodeId> {
        let mut on = HashSet::new();
        for o in self
            .plan
            .outputs
            .iter()
            .filter(|o| drawing.contains(&o.node))
        {
            if o.composed {
                let layers = self.cpu.get(&o.node).and_then(|(_, node)| node.layers());
                on.extend(layers.iter().flat_map(|layers| layers.outputs()));
            }
            on.extend(self.outputs_on(&o.tags));
        }
        let passes = self.plan.passes.iter().filter(|p| p.draws(drawing));
        let beside = passes.map(|p| &p.tags);
        for tags in beside.chain(self.plan.inlets.iter().map(|i| &i.tags)) {
            on.extend(self.outputs_on(tags));
        }
        on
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
            .map(|o| (o.node, [self.outputs_on(&o.tags), o.reads.clone()].concat()))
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
            let on = self.outputs_on(&of.tags);
            for first in read.chain(on.iter().filter_map(place)) {
                self.put(first, drawing, begun, order);
            }
        }
        order.push(at);
    }

    /// The tags that a pass or an inlet drawn this tick samples.
    pub(super) fn beside(&self, drawing: &HashSet<NodeId>) -> Vec<TagView> {
        let passes = self.plan.passes.iter().filter(|p| p.draws(drawing));
        let passes = passes.flat_map(|p| &p.tags);
        let mut tags: Vec<TagView> = passes
            .chain(self.plan.inlets.iter().flat_map(|i| &i.tags))
            .copied()
            .collect();
        tags.sort_unstable();
        tags.dedup();
        tags
    }

    /// Every tag this tick draws, as each of its readers has it.
    pub(super) fn tag_jobs(&self, drawing: &HashSet<NodeId>, beside: &[TagView]) -> Vec<TagJob> {
        let outputs = self.plan.outputs.iter();
        let drawn = outputs.filter(|o| drawing.contains(&o.node));
        let mut views: Vec<TagView> = drawn.flat_map(|o| &o.tags).chain(beside).copied().collect();
        views.sort_unstable();
        views.dedup();
        let job = |view: TagView| {
            let timeline = self.plan.tag(view.port).map(|tag| tag.timeline);
            let mut outputs = self.plan.outputs.iter();
            let timeline = outputs.find(|o| Some(o.node) == timeline);
            TagJob {
                view,
                resolution: timeline.map_or(DEFAULT_RESOLUTION, |o| o.resolution),
                layers: self.on(&view).into_owned(),
            }
        };
        views.into_iter().map(job).collect()
    }
}
