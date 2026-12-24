// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use crate::nodes::add_to_graph;

/// A graph, and the cables a test joins it with.
#[derive(Default)]
struct Bench(Graph);

impl Bench {
    fn add(&mut self, slug: &str) -> NodeId {
        add_to_graph(&mut self.0, slug, Pos2::ZERO).unwrap()
    }

    fn join(&mut self, from: (NodeId, &'static str), to: (NodeId, &'static str)) {
        let (from, to) = (PortRef::new(from.0, from.1), PortRef::new(to.0, to.1));
        self.0.connect(from, to).unwrap();
    }

    fn chain(&self, output: NodeId) -> Chain {
        Chain::of(&self.0, output)
    }
}

/// What takes a picture and gives one is offered, and what only makes, measures, paints with or
/// ends one is not.
#[test]
fn what_carries_a_picture_can_be_an_effect() {
    let kinds = kinds();
    for slug in ["blur", "vignette", "invert", "chromakey", "tile", "palette"] {
        assert!(kinds.contains(&slug), "{slug}");
    }
    for slug in ["output", "clip", "lens", "circle", "mastergear", "timeline"] {
        assert!(!kinds.contains(&slug), "{slug}");
    }
}

/// The nodes on the way are told from the clip on, and one that only turns a knob is not.
#[test]
fn a_line_of_effects_is_told_upstream_first() {
    let mut b = Bench::default();
    let output = b.add("output");
    let vignette = b.add("vignette");
    let blur = b.add("blur");
    let clip = b.add("clip");
    let turning = b.add("oscillator");
    b.join((clip, "frame"), (blur, "input"));
    b.join((blur, "output"), (vignette, "input"));
    b.join((vignette, "color"), (output, "input"));
    let before = b.chain(output);
    assert_eq!(before.effects, [blur, vignette]);
    assert!(before.plain && !before.beneath);

    let number = b.0.get(turning).unwrap().def.outputs[0].key;
    let knob = b.0.get(vignette).unwrap().inputs[1].key;
    b.join((turning, number), (vignette, knob));
    assert_eq!(b.chain(output), before, "a number in is no picture in");
}

/// Two pictures mixed are both told, the one behind first, and are no plain line.
#[test]
fn a_branch_is_told_whole() {
    let mut b = Bench::default();
    let (one, two) = (b.add("clip"), b.add("clip"));
    let (blur, invert) = (b.add("blur"), b.add("invert"));
    let mix = b.add("layerblend");
    let output = b.add("output");
    b.join((one, "frame"), (blur, "input"));
    b.join((two, "frame"), (invert, "input"));
    b.join((blur, "output"), (mix, "background"));
    b.join((invert, "output"), (mix, "foreground"));
    b.join((mix, "output"), (output, "input"));
    let chain = b.chain(output);
    assert_eq!(chain.effects, [blur, invert, mix]);
    assert!(!chain.plain);
}

/// A node that is come to twice is told once, where it is first come to.
#[test]
fn a_fork_that_joins_again_is_told_once() {
    let mut b = Bench::default();
    let (clip, blur) = (b.add("clip"), b.add("blur"));
    let (invert, mix) = (b.add("invert"), b.add("layerblend"));
    let output = b.add("output");
    b.join((clip, "frame"), (blur, "input"));
    b.join((blur, "output"), (invert, "input"));
    b.join((blur, "output"), (mix, "background"));
    b.join((invert, "output"), (mix, "foreground"));
    b.join((mix, "output"), (output, "input"));
    let chain = b.chain(output);
    assert_eq!(chain.effects, [blur, invert, mix]);
    assert!(!chain.plain);
}

/// A number measured off the picture that comes back into it through a Last Frame changes nothing
/// that is told, and what measures it is not on the way.
#[test]
fn a_loop_of_numbers_is_not_on_the_way() {
    let mut b = Bench::default();
    let (clip, vignette, output) = (b.add("clip"), b.add("vignette"), b.add("output"));
    b.join((clip, "frame"), (vignette, "input"));
    b.join((vignette, "color"), (output, "input"));
    let before = b.chain(output);
    let (measure, last) = (b.add("autoexposure"), b.add("lastframe"));
    b.join((vignette, "color"), (measure, "input"));
    let node = b.0.get(measure).unwrap();
    let mut measured = node.outputs.iter().filter(|p| p.ty.is_uniform());
    let number = measured.next().unwrap().key;
    b.join((measure, number), (last, "input"));
    b.join((last, "output"), (vignette, "strength"));
    assert_eq!(b.chain(output), before);
    assert_eq!(before.effects, [vignette]);
}

/// A loop through the Output's own last frame ends, and is no plain line.
#[test]
fn a_loop_of_pictures_is_told_once_round() {
    let mut b = Bench::default();
    let (clip, mix, output) = (b.add("clip"), b.add("layerblend"), b.add("output"));
    b.join((clip, "frame"), (mix, "background"));
    b.join((output, "frame"), (mix, "foreground"));
    b.join((mix, "output"), (output, "input"));
    let chain = b.chain(output);
    assert_eq!(chain.effects, [mix]);
    assert!(!chain.plain);
}

/// A patch with no clip in it, one with nothing in it, and an Output that is gone.
#[test]
fn a_patch_with_nothing_of_the_clip_is_told_as_it_is() {
    let mut b = Bench::default();
    let (checks, invert, output) = (b.add("checkerboard"), b.add("invert"), b.add("output"));
    let bare = b.chain(output);
    assert!(bare.effects.is_empty() && !bare.plain);
    b.join((checks, "output"), (invert, "input"));
    b.join((invert, "output"), (output, "input"));
    let chain = b.chain(output);
    assert_eq!(chain.effects, [invert]);
    assert!(!chain.plain);
    b.0.remove_node(output).unwrap();
    assert!(b.chain(output).effects.is_empty());
}

/// What is beneath is known over any cable, and a line from it is as plain as one from a clip.
#[test]
fn what_is_beneath_is_known() {
    let mut b = Bench::default();
    let (lens, blur, output) = (b.add("lens"), b.add("blur"), b.add("output"));
    b.join((lens, "frame"), (blur, "input"));
    b.join((blur, "output"), (output, "input"));
    let chain = b.chain(output);
    assert_eq!(chain.effects, [blur]);
    assert!(chain.plain && chain.beneath);
}
