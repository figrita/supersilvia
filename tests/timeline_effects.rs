// SPDX-License-Identifier: AGPL-3.0-or-later

//! Effects on a timeline's clips: the command that puts one on and the one that takes it off, and
//! what each leaves in the patch, each one step to undo.

use eframe::egui::{Pos2, Rect};
use std::collections::BTreeSet;
use supersilvia::graph::{Graph, NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::nodes::effects::Chain;
use supersilvia::timeline::edit::{Change, Edit, Lifted};
use supersilvia::timeline::words::Words;
use supersilvia::timeline::{Clip, ClipId, RowId, Source, Timeline};
use supersilvia::ui::canvas::Layouts;
use supersilvia::ui::timeline::On;
use supersilvia::{App, Command};

const PICTURES: RowId = RowId(1);
const SOUNDS: RowId = RowId(2);

/// An app with a timeline in front: two videos, one after the other, a picture and some words.
struct Bench {
    app: App,
    node: NodeId,
    on: WorkspaceId,
}

impl Bench {
    fn new() -> Self {
        let mut app = App::headless();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let (node, _) = app.graph().timeline_on(on).unwrap();
        app.end_gesture();
        let mut bench = Self { app, node, on };
        bench.put(vec![
            clip(10, Source::Video("assets/sea.mp4".into()), 0),
            clip(11, Source::Video("assets/hill.mp4".into()), 90),
            clip(12, Source::Picture("assets/tree.png".into()), 180),
            clip(13, Source::Text(Words::new("Hello")), 270),
        ]);
        bench
    }

    fn put(&mut self, clips: Vec<Clip>) {
        let put = |clip: Clip| {
            let sound = matches!(clip.source, Source::Sound(_));
            let row = if sound { SOUNDS } else { PICTURES };
            Change::Put { row, clip }
        };
        let edit = Edit::new("Add clips", clips.into_iter().map(put).collect());
        self.apply(Command::EditTimeline {
            node: self.node,
            edit,
        });
    }

    fn apply(&mut self, command: Command) {
        self.app.apply(command).unwrap();
        self.app.end_gesture();
    }

    fn graph(&self) -> &Graph {
        self.app.graph()
    }

    fn timeline(&self) -> &Timeline {
        self.graph().get(self.node).unwrap().timeline().unwrap()
    }

    fn through(&self, id: u32) -> Option<NodeId> {
        self.timeline().clip(ClipId(id)).unwrap().through
    }

    fn add(&mut self, slug: &'static str, clips: &[u32]) {
        let on = On::Clips(clips.iter().map(|id| ClipId(*id)).collect());
        self.app.add_effect(self.node, slug, on);
        self.app.end_gesture();
    }

    /// The kinds of the effects on a clip, in picture order.
    fn effects(&self, id: u32) -> Vec<&'static str> {
        let through = self.through(id).expect("a patch");
        self.slugs(through)
    }

    fn slugs(&self, output: NodeId) -> Vec<&'static str> {
        let effects = Chain::of(self.graph(), output).effects.into_iter();
        effects.map(|n| self.slug(n)).collect()
    }

    fn slug(&self, node: NodeId) -> &'static str {
        self.graph().get(node).unwrap().def.slug
    }

    /// The effect of this kind on a clip.
    fn effect(&self, id: u32, slug: &str) -> NodeId {
        let through = self.through(id).expect("a patch");
        let mut effects = Chain::of(self.graph(), through).effects.into_iter();
        effects
            .find(|n| self.slug(*n) == slug)
            .expect("on the clip")
    }

    /// Do this, and see that one undo takes the whole of it back and one redo does it again.
    fn one_step(&mut self, called: &str, change: impl FnOnce(&mut Self)) {
        let (before, steps) = (self.graph().clone(), self.app.undo_len());
        change(self);
        let after = self.graph().clone();
        assert_eq!(self.app.undo_len(), steps + 1, "one step");
        let last = self.app.history().last().cloned().unwrap();
        assert_eq!(last.name(&[&before, &after]), called);
        self.app.undo();
        assert_eq!(self.graph().workspaces(), before.workspaces());
        assert_eq!(self.graph().connections(), before.connections());
        assert!(self.graph().iter().eq(before.iter()), "as it was");
        self.app.redo();
        assert!(self.graph().iter().eq(after.iter()), "and again");
        assert_eq!(self.graph().connections(), after.connections());
    }

    /// Where every node of the patch a clip is shown through is, left to right.
    fn places(&self, id: u32) -> Vec<(&'static str, Rect)> {
        let output = self.graph().get(self.through(id).unwrap()).unwrap();
        let mut layouts = Layouts::default();
        layouts.lay_out(self.graph(), *output.workspaces.first().unwrap());
        let mut places: Vec<_> = layouts.iter().map(|l| (self.slug(l.id), l.rect)).collect();
        places.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
        places
    }
}

fn clip(id: u32, source: Source, start: i64) -> Clip {
    Clip::new(ClipId(id), source, start, 90)
}

/// No node is on another, and each is well clear of the one before it.
fn apart(places: &[(&str, Rect)]) {
    for (i, one) in places.iter().enumerate() {
        for other in &places[i + 1..] {
            let clear = one.1.expand(20.0);
            assert!(!clear.intersects(other.1), "{one:?} is on {other:?}");
        }
    }
}

#[test]
fn an_effect_on_a_clip_with_no_patch_makes_it_one() {
    let mut b = Bench::new();
    let tabs = b.graph().workspaces().len();
    b.one_step("Add Blur", |b| b.add("blur", &[10]));
    assert_eq!(b.effects(10), ["blur"]);
    let made = b.graph().workspaces().last().unwrap();
    assert_eq!(
        (made.name.as_str(), b.graph().workspaces().len()),
        ("sea", tabs + 1)
    );
    assert_eq!(
        b.app.active_workspace(),
        Some(b.on),
        "the timeline is still in front"
    );
    // As large as the frame, for a file nothing is known of.
    let output = b.graph().get(b.through(10).unwrap()).unwrap();
    assert_eq!(output.option("resolution"), "1920x1080");
    assert_eq!(b.through(11), None);
}

#[test]
fn the_next_effect_goes_after_the_last() {
    let mut b = Bench::new();
    b.add("blur", &[10]);
    let tabs = b.graph().workspaces().len();
    b.one_step("Add Vignette", |b| b.add("vignette", &[10]));
    b.add("invert", &[10]);
    assert_eq!(b.effects(10), ["blur", "vignette", "invert"]);
    assert_eq!(b.graph().workspaces().len(), tabs);
    apart(&b.places(10));
}

#[test]
fn a_picture_and_words_have_effects_as_a_video_does() {
    let mut b = Bench::new();
    b.add("blur", &[12]);
    b.add("blur", &[13]);
    assert_eq!((b.effects(12), b.effects(13)), (vec!["blur"], vec!["blur"]));
    let names: Vec<_> = b.graph().workspaces().iter().map(|w| &w.name).collect();
    assert!(
        names.ends_with(&[&"tree".to_owned(), &"Hello".to_owned()]),
        "{names:?}"
    );
}

/// Those with no patch have a new one together, one with a patch has it in its own, and a sound
/// and a patch on the row have none.
#[test]
fn an_effect_on_several_clips_is_one_step() {
    let mut b = Bench::new();
    b.add("vignette", &[11]);
    let own = b.through(11);
    let first = b.graph().default_workspace();
    b.apply(Command::AddNode {
        slug: "output",
        at: Pos2::ZERO,
        workspace: first,
    });
    let other = b.graph().iter().map(|(id, _)| id).last().unwrap();
    b.put(vec![
        clip(14, Source::Sound("assets/sea.mp4".into()), 0),
        clip(15, Source::Output(other), 360),
    ]);
    let tabs = b.graph().workspaces().len();
    b.one_step("Add Blur", |b| b.add("blur", &[10, 11, 12, 14, 15]));
    assert_eq!(b.graph().workspaces().len(), tabs + 1);
    assert_eq!(b.through(10), b.through(12));
    assert_eq!(
        (b.through(11), b.through(14), b.through(15)),
        (own, None, None)
    );
    assert_eq!(b.effects(10), ["blur"]);
    assert_eq!(b.effects(11), ["vignette", "blur"]);
    assert!(b.slugs(other).is_empty());
}

/// Clips that share a patch have an effect once.
#[test]
fn a_shared_patch_gets_an_effect_once() {
    let mut b = Bench::new();
    b.add("blur", &[10, 11]);
    b.add("vignette", &[10, 11]);
    assert_eq!(b.through(10), b.through(11));
    assert_eq!(b.effects(10), ["blur", "vignette"]);
}

/// Nothing to put it on is a refusal that leaves the document and its history as they were.
#[test]
fn an_effect_on_nothing_is_no_step() {
    let mut b = Bench::new();
    let (before, steps) = (b.graph().clone(), b.app.undo_len());
    b.add("blur", &[]);
    b.add("checkerboard", &[10]);
    assert_eq!(b.app.undo_len(), steps);
    assert!(b.graph().iter().eq(before.iter()));
    assert_eq!(b.graph().workspaces(), before.workspaces());
}

#[test]
fn an_effect_on_what_is_below_is_a_clip_of_its_own() {
    let mut b = Bench::new();
    let on = On::Beneath {
        clicked: None,
        at: 30,
    };
    b.one_step("Add Blur", |b| {
        b.app.add_effect(b.node, "blur", on);
        b.app.end_gesture();
    });
    let made = b.timeline().rows[0].clips[0].clone();
    assert_eq!((made.start, made.end()), (30, 180));
    let output = made.source.output().expect("a patch");
    assert_eq!(made.through, None);
    let chain = Chain::of(b.graph(), output);
    assert!(chain.beneath && chain.plain);
    assert_eq!(b.slugs(output), ["blur"]);
    assert_eq!(b.graph().workspaces().last().unwrap().name, "Blur");
    let node = b.node;
    assert_eq!(b.app.desk_mut(node).selected, BTreeSet::from([made.id]));

    // An effect put on it stacks in the same patch.
    b.one_step("Add Vignette", |b| b.add("vignette", &[made.id.0]));
    assert_eq!(b.slugs(output), ["blur", "vignette"]);
}

#[test]
fn taking_an_effect_off_joins_the_rest_up() {
    let mut b = Bench::new();
    for slug in ["blur", "vignette", "invert"] {
        b.add(slug, &[10]);
    }
    let vignette = b.effect(10, "vignette");
    b.one_step("Remove Vignette", |b| {
        b.apply(Command::RemoveEffect(vignette));
    });
    assert_eq!(b.effects(10), ["blur", "invert"]);
    for slug in ["blur", "invert"] {
        let node = b.effect(10, slug);
        b.apply(Command::RemoveEffect(node));
    }
    assert!(b.effects(10).is_empty());
    let chain = Chain::of(b.graph(), b.through(10).unwrap());
    assert!(chain.plain, "the clip goes straight into the Output");
}

/// A node with two pictures in leaves the one it worked on, and one with none leaves its cables
/// cut.
#[test]
fn an_effect_of_two_pictures_leaves_the_one_behind() {
    let mut b = Bench::new();
    b.add("layerblend", &[10]);
    let mix = b.effect(10, "layerblend");
    let on = *b.graph().get(mix).unwrap().workspaces.first().unwrap();
    b.apply(Command::AddNode {
        slug: "checkerboard",
        at: Pos2::new(0.0, 600.0),
        workspace: on,
    });
    let checks = b.graph().iter().map(|(id, _)| id).last().unwrap();
    b.apply(Command::Connect {
        from: PortRef::new(checks, "output"),
        to: PortRef::new(mix, "foreground"),
    });
    b.apply(Command::RemoveEffect(mix));
    let into = PortRef::new(b.through(10).unwrap(), "input");
    let from = b.graph().source_of(into).map(|p| b.slug(p.node));
    assert_eq!(from, Some("clip"));

    b.app.undo();
    b.apply(Command::Disconnect {
        to: PortRef::new(mix, "background"),
    });
    b.apply(Command::Disconnect {
        to: PortRef::new(mix, "foreground"),
    });
    b.apply(Command::RemoveEffect(mix));
    assert_eq!(b.graph().source_of(into), None);
}

/// A patch rewired by hand: with nothing going into the Output the clip does again, from the
/// node there is or a new one.
#[test]
fn an_effect_mends_a_patch_with_its_cable_cut() {
    let mut b = Bench::new();
    b.add("blur", &[10]);
    let into = PortRef::new(b.through(10).unwrap(), "input");
    b.apply(Command::Disconnect { to: into });
    b.add("vignette", &[10]);
    assert_eq!(b.effects(10), ["vignette"]);

    b.apply(Command::Disconnect { to: into });
    let clips: Vec<NodeId> = (b.graph().iter())
        .filter(|(_, n)| n.def.slug == "clip")
        .map(|(id, _)| id)
        .collect();
    b.apply(Command::RemoveNodes(clips));
    b.add("invert", &[10]);
    assert_eq!(b.effects(10), ["invert"]);
    assert!(Chain::of(b.graph(), b.through(10).unwrap()).plain);
}

/// A patch made from the timeline is laid out with nothing on anything else, whatever is in it.
#[test]
fn every_node_of_a_patch_is_clear_of_the_next() {
    let mut b = Bench::new();
    b.app.make_patch_of(b.node, ClipId(10));
    let bare = b.places(10);
    assert_eq!(
        bare.iter().map(|p| p.0).collect::<Vec<_>>(),
        ["clip", "output"]
    );
    apart(&bare);
    for slug in ["blur", "chromakey", "palette", "kaleidoscope", "invert"] {
        b.add(slug, &[10]);
        apart(&b.places(10));
    }
    let order: Vec<_> = b.places(10).into_iter().map(|p| p.0).collect();
    let wanted = [
        "clip",
        "blur",
        "chromakey",
        "palette",
        "kaleidoscope",
        "invert",
        "output",
    ];
    assert_eq!(order, wanted);
}

/// Making room moves what was in the way and nothing else.
#[test]
fn a_node_put_somewhere_by_hand_stays_there() {
    let mut b = Bench::new();
    b.add("blur", &[10]);
    let blur = b.effect(10, "blur");
    let on = *b.graph().get(blur).unwrap().workspaces.first().unwrap();
    let far = Pos2::new(900.0, 900.0);
    b.apply(Command::AddNode {
        slug: "oscillator",
        at: far,
        workspace: on,
    });
    let turning = b.graph().iter().map(|(id, _)| id).last().unwrap();
    let away = Pos2::new(300.0, 400.0);
    b.apply(Command::MoveNodes {
        moves: vec![(blur, away)],
    });
    let output = b.through(10).unwrap();
    let was = b.graph().get(output).unwrap().pos;
    b.add("vignette", &[10]);
    let at = |id| b.graph().get(id).unwrap().pos;
    assert_eq!((at(blur), at(turning)), (away, far));
    // Beside the Blur, well under the Output, which has no need to move.
    assert_eq!((at(b.effect(10, "vignette")).y, at(output)), (away.y, was));
    apart(&b.places(10));
}

/// Copies of a clip are shown through the one patch it is.
#[test]
fn copies_of_a_clip_keep_its_effects() {
    let mut b = Bench::new();
    b.add("blur", &[10]);
    let lifted = Lifted::of(b.timeline(), &BTreeSet::from([ClipId(10)]));
    let (changes, ids) = lifted.pasted(b.timeline(), 400);
    let edit = Edit::new("Paste clips", changes);
    b.apply(Command::EditTimeline { node: b.node, edit });
    assert_eq!(b.through(ids[0].0), b.through(10));
    let halves =
        supersilvia::timeline::edit::cutting(b.timeline(), &BTreeSet::from([ClipId(10)]), 45);
    let edit = Edit::new("Cut", halves);
    b.apply(Command::EditTimeline { node: b.node, edit });
    let shown = b.timeline().clips().filter(|c| c.through == b.through(10));
    assert_eq!(shown.count(), 3, "two halves and the copy");
}
