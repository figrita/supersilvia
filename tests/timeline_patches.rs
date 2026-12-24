// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: the patches of a timeline's clips, by hand in the whole app: an effect put over what is
//! there, and the panel's row that says which patch a clip goes through.

mod common;

use common::{add_on, picture_on};
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use supersilvia::graph::{NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::timeline::edit::{Change, Edit, Lifted, cutting};
use supersilvia::timeline::layer::Beneath;
use supersilvia::timeline::words::Words;
use supersilvia::timeline::{Clip, ClipId, RowId, Source, Timeline};
use supersilvia::ui::canvas::Layouts;
use supersilvia::{App, Command};

const PICTURES: RowId = RowId(1);
const EFFECT: &str = "An effect over what is at the playhead";

/// The app with a timeline in front: some words, and as many more after them, on one row. The first
/// are chosen.
struct Tab<'a> {
    h: Harness<'a, App>,
    node: NodeId,
    on: WorkspaceId,
}

impl Tab<'_> {
    fn new() -> Self {
        let mut h = Harness::builder()
            .with_size(vec2(1400.0, 1400.0))
            .build_eframe(move |cc| {
                supersilvia::video::ndi::pretend_missing(true);
                supersilvia::platform::syphon::pretend_unavailable(true);
                let works = supersilvia::video::hardware::StandIn::Works;
                supersilvia::video::hardware::pretend(Some(works));
                App::new(cc, supersilvia::preferences::Store::in_memory())
            });
        h.step();
        let app = h.state_mut();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().expect("a new tab shows");
        let (node, _) = app.graph().timeline_on(on).expect("born holding one");
        app.fold_main_input(true);
        let mut tab = Self { h, node, on };
        tab.edit(vec![words(10, "Evening", 0), words(11, "Sea", 90)]);
        tab.select(&[10]);
        tab
    }

    fn edit(&mut self, changes: Vec<Change>) {
        let (node, edit) = (self.node, Edit::new("Set up", changes));
        let app = self.h.state_mut();
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.end_gesture();
        self.h.run_steps(3);
    }

    /// Make a patch of this clip, stay on the timeline, and hand back its Output.
    fn patch(&mut self, id: u32) -> NodeId {
        let (node, on, app) = (self.node, self.on, self.h.state_mut());
        app.make_patch_of(node, ClipId(id));
        app.open_workspace(on);
        self.h.run_steps(3);
        self.through(id).expect("a patch")
    }

    fn timeline(&self) -> &Timeline {
        let node = self.h.state().graph().get(self.node).unwrap();
        node.timeline().unwrap()
    }

    fn through(&self, id: u32) -> Option<NodeId> {
        self.timeline().clip(ClipId(id)).unwrap().through
    }

    fn slug(&self, node: NodeId) -> &'static str {
        self.h.state().graph().get(node).unwrap().def.slug
    }

    /// The kinds on the way to this Output along its cables, from the first.
    fn way(&self, output: NodeId) -> Vec<&'static str> {
        let graph = self.h.state().graph();
        let mut way = vec![output];
        while let Some(cable) = graph.cables_into(way[0]).first() {
            way.insert(0, cable.from.node);
        }
        way.into_iter().map(|node| self.slug(node)).collect()
    }

    fn select(&mut self, clips: &[u32]) {
        let clips = clips.iter().map(|id| ClipId(*id)).collect();
        let node = self.node;
        self.h.state_mut().desk_mut(node).selected = clips;
        self.h.run_steps(2);
    }

    fn selected(&mut self) -> Vec<ClipId> {
        let node = self.node;
        let selected = &self.h.state_mut().desk_mut(node).selected;
        selected.iter().copied().collect()
    }

    fn steps(&self) -> usize {
        self.h.state().undo_len()
    }

    /// What one undo takes back is called, having done it.
    fn undo(&mut self) -> String {
        let last = self.h.state().history().last().cloned().unwrap();
        let app = self.h.state_mut();
        let after = app.graph().clone();
        assert!(app.undo());
        let called = last.name(&[app.graph(), &after]);
        self.h.run_steps(3);
        called
    }

    fn there(&self, name: &str) -> bool {
        self.h.query_by_label(name).is_some()
    }

    /// Whether something has this in its name.
    fn says(&self, words: &str) -> bool {
        self.h.query_all_by_label_contains(words).next().is_some()
    }

    /// Where what has this in its name is.
    fn at(&self, name: &str) -> Rect {
        self.h.get_by_label_contains(name).rect()
    }

    fn press(&mut self, at: Pos2, button: PointerButton) {
        let events = &mut self.h.input_mut().events;
        events.push(Event::PointerMoved(at));
        for pressed in [true, false] {
            events.push(Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        self.h.run_steps(3);
    }

    /// Two clicks here, soon after one another.
    fn open(&mut self, at: Pos2) {
        self.h.hover_at(at);
        self.h.step();
        for pressed in [true, false, true, false] {
            let button = PointerButton::Primary;
            let modifiers = Modifiers::NONE;
            self.h.input_mut().events.push(Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers,
            });
        }
        self.h.run_steps(3);
    }

    fn click(&mut self, name: &str) {
        let at = self.h.get_by_label(name).rect().center();
        self.press(at, PointerButton::Primary);
    }

    /// Look for this in the search that is open, and take the first there is.
    fn find(&mut self, words: &str) {
        self.type_text(words);
        self.key(Key::Enter);
    }

    fn type_text(&mut self, text: &str) {
        self.h.input_mut().events.push(Event::Text(text.to_owned()));
        self.h.run_steps(2);
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    /// Open the panel's list of patches, and this one of it.
    fn choose(&mut self, patch: &str) {
        self.open_list();
        self.click(patch);
    }

    fn open_list(&mut self) {
        let name = "choose patch";
        self.h.get_by_label_contains(name).scroll_to_me();
        self.h.run_steps(20);
        let at = self.at(name).center();
        self.press(at, PointerButton::Primary);
    }

    /// Every node of the workspace in front is on its canvas, and on no other node.
    fn all_in_sight(&self) {
        let app = self.h.state();
        let nodes = nodes_of(app, app.active_workspace().unwrap());
        let view = app.canvas_transform();
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(app.canvas_width(), app.canvas_height()));
        for (slug, node) in &nodes {
            let seen = view.to_screen_rect(Pos2::ZERO, *node);
            assert!(
                canvas.contains_rect(seen),
                "{slug} at {seen:?} is off {canvas:?}"
            );
        }
        apart(&nodes);
    }
}

fn words(id: u32, says: &str, start: i64) -> Change {
    let source = Source::Text(Words::new(says));
    let clip = Clip::new(ClipId(id), source, start, 90);
    Change::Put {
        row: PICTURES,
        clip,
    }
}

/// The nodes of a workspace and where they are, left to right.
fn nodes_of(app: &App, workspace: WorkspaceId) -> Vec<(&'static str, Rect)> {
    let mut layouts = Layouts::default();
    layouts.lay_out(app.graph(), workspace);
    let slug = |id| app.graph().get(id).unwrap().def.slug;
    let mut nodes: Vec<_> = layouts.iter().map(|l| (slug(l.id), l.rect)).collect();
    nodes.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
    nodes
}

/// No node is on another, and each is well clear of the one before it.
fn apart(nodes: &[(&str, Rect)]) {
    for (i, one) in nodes.iter().enumerate() {
        for other in &nodes[i + 1..] {
            let clear = one.1.expand(20.0);
            assert!(!clear.intersects(other.1), "{one:?} is on {other:?}");
        }
    }
}

/// **An effect is a clip in front of what it is over**: at the playhead, chosen, with its handles
/// on the picture, and in one step. A double click opens its patch, with all of it in sight.
#[test]
fn an_effect_goes_over_what_is_at_the_playhead() {
    let mut tab = Tab::new();
    let node = tab.node;
    let seek = supersilvia::transport::Command::Seek(1.0);
    tab.h.state_mut().timeline_transport(node, seek);
    tab.h.run_steps(3);
    let (was, steps) = (tab.timeline().clone(), tab.steps());
    let spaces = tab.h.state().graph().workspaces().len();
    tab.click(EFFECT);
    tab.find("blur");
    assert_eq!(tab.steps(), steps + 1);
    assert_eq!(tab.h.state().active_workspace(), Some(tab.on));
    let front = &tab.timeline().rows[0];
    assert_eq!(front.clips.len(), 1);
    let made = front.clips[0].clone();
    // For five seconds.
    assert_eq!((made.start, made.end(), made.through), (30, 180, None));
    assert_eq!(tab.selected(), [made.id]);
    assert!(tab.there("scale top left") && tab.there("Blur Effect"));
    let output = made.source.output().expect("a patch");
    assert_eq!(tab.way(output), ["lens", "blur", "output"]);
    let size = supersilvia::nodes::output::resolution_of;
    let graph = tab.h.state().graph();
    assert_eq!(size(graph.get(output).unwrap()), was.frame);
    assert_eq!(graph.workspaces().last().unwrap().name, "Blur");

    let at = tab.at("Blur, Picture 2").center();
    tab.open(at);
    let app = tab.h.state();
    let patch = app.graph().workspaces().last().unwrap().id;
    assert_eq!(app.active_workspace(), Some(patch));
    tab.all_in_sight();

    let on = tab.on;
    tab.h.state_mut().open_workspace(on);
    assert_eq!(tab.undo(), "Add Blur");
    assert_eq!(*tab.timeline(), was);
    assert_eq!(tab.h.state().graph().workspaces().len(), spaces);
}

/// From the menu of the rows it begins at the pointer.
#[test]
fn an_effect_goes_where_the_menu_was_opened() {
    let mut tab = Tab::new();
    tab.edit(vec![words(12, "End", 300)]);
    tab.click("Fit the whole timeline");
    let (sea, end) = (tab.at("Sea, Picture 1"), tab.at("End, Picture 1"));
    let between = Pos2::new(f32::midpoint(sea.max.x, end.min.x), sea.center().y);
    tab.press(between, PointerButton::Secondary);
    tab.click("Add an effect to what is below…");
    tab.find("blur");
    let made = &tab.timeline().rows[0].clips[0];
    assert!((235..=245).contains(&made.start), "{}", made.start);
    assert_eq!(made.length, 150);
}

/// An effect just put over a picture has the handles that move its box, though the last clip was being
/// cut, and with them those of the box's edge.
#[test]
fn a_new_effect_has_the_handles_of_its_box() {
    let mut tab = Tab::new();
    for kind in ["mask", "blur"] {
        tab.click(EFFECT);
        tab.find(kind);
        for handle in ["scale top left", "turn", "feather", "round"] {
            assert!(tab.there(handle), "{handle} of a new {kind}");
        }
        tab.click("handles Crop");
        assert!(tab.there("crop left") && !tab.there("turn"));
    }
}

/// Only what can be an effect is found, by what it is for as well as by its name, and `Escape`
/// leaves everything as it was, the clips chosen too.
#[test]
fn the_search_holds_effects_and_is_put_away() {
    let mut tab = Tab::new();
    let steps = tab.steps();
    for (words, kind, there) in [
        ("checkerboard", "checkerboard", false),
        ("heart", "mask", true),
        ("green screen", "chromakey", true),
        ("white balance", "coloradjust", true),
        ("cinematic", "lut", true),
    ] {
        tab.click(EFFECT);
        tab.type_text(words);
        assert_eq!(tab.there(&format!("add {kind}")), there, "{words}");
        tab.key(Key::Escape);
        assert!(!tab.there(&format!("add {kind}")), "the search is gone");
    }
    assert_eq!((tab.steps(), tab.selected()), (steps, vec![ClipId(10)]));
}

/// **Every kind the search holds goes between the picture and the Output**, whatever its ports are
/// called, with no node of its patch on another, however wide it is. A kind that makes a picture of
/// nothing is refused, and leaves everything as it was.
#[test]
fn every_effect_is_cabled_and_clear_of_the_next() {
    let mut app = App::headless();
    app.add_workspace(WorkspaceKind::Timeline);
    let on = app.active_workspace().unwrap();
    let (node, _) = app.graph().timeline_on(on).unwrap();
    app.end_gesture();
    let over = Beneath {
        clicked: None,
        at: 0,
    };
    let kinds = supersilvia::nodes::attach::effects();
    assert!(kinds.len() > 40, "{}", kinds.len());
    for slug in kinds {
        app.add_effect(node, slug, over);
        app.end_gesture();
        let made = app.graph().workspaces().last().unwrap().id;
        let nodes = nodes_of(&app, made);
        let slugs: Vec<_> = nodes.iter().map(|n| n.0).collect();
        assert_eq!(slugs, ["lens", slug, "output"]);
        apart(&nodes);
        let on = |slug| {
            let mut nodes = app.graph().on_workspace(made);
            nodes.find(|(_, n)| n.def.slug == slug).unwrap().0
        };
        let from = |id| app.graph().cables_into(id).iter().map(|c| c.from.node);
        assert!(from(on("output")).eq([on(slug)]), "{slug}");
        assert!(from(on(slug)).any(|id| id == on("lens")), "{slug}");
        assert!(app.undo());
    }
    let (graph, steps) = (app.graph().clone(), app.undo_len());
    app.add_effect(node, "checkerboard", over);
    assert!(app.graph().same_document(&graph) && app.undo_len() == steps);
}

/// **The panel says which patch a clip goes through**, out of those that take one, and each choice
/// is one step.
#[test]
fn a_clips_patch_is_chosen_in_the_panel() {
    let mut tab = Tab::new();
    let sea = tab.patch(11);
    let app = tab.h.state_mut();
    let first = app.graph().default_workspace();
    picture_on(app, first);
    tab.open_list();
    let first = tab.h.state().graph().workspace(first).unwrap().name.clone();
    assert!(!tab.there(&first), "nothing in it takes a clip");
    let steps = tab.steps();
    tab.click("Sea");
    assert_eq!((tab.through(10), tab.steps()), (Some(sea), steps + 1));
    assert!(tab.says("choose patch Sea"));
    // A patch made of a clip has its name, which is said once.
    assert!(tab.says("Evening · Sea, Picture 1") && tab.there("Sea, Picture 1, 00:03:00"));
    tab.choose("Sea");
    assert_eq!(tab.steps(), steps + 1, "it has it already");
    tab.choose("None");
    assert_eq!((tab.through(10), tab.steps()), (None, steps + 2));
    assert_eq!(tab.undo(), "Take patch off");
    assert_eq!(tab.undo(), "Put patch on clip");
    assert_eq!((tab.through(10), tab.through(11)), (None, Some(sea)));
}

/// "New patch" makes one of the clip and opens it, as the clip's menu does.
#[test]
fn a_new_patch_is_made_in_the_panel() {
    let mut tab = Tab::new();
    let steps = tab.steps();
    tab.choose("New patch");
    let through = tab.through(10).expect("a patch");
    assert_eq!(tab.steps(), steps + 1);
    assert_eq!(tab.way(through), ["clip", "output"]);
    let app = tab.h.state();
    let made = app.graph().workspaces().last().unwrap();
    assert_eq!(made.name, "Evening");
    assert_eq!(app.active_workspace(), Some(made.id));
}

/// Clips chosen together are put through one patch together. A new one is of one clip.
#[test]
fn several_clips_go_through_a_patch_together() {
    let mut tab = Tab::new();
    let sea = tab.patch(11);
    tab.select(&[10, 11]);
    assert!(!tab.there("open the patch"), "they have not the same");
    tab.open_list();
    assert!(!tab.there("New patch"));
    let steps = tab.steps();
    tab.click("Sea");
    assert_eq!((tab.through(10), tab.through(11)), (Some(sea), Some(sea)));
    assert_eq!(tab.steps(), steps + 1);
    assert!(tab.there("open the patch"));
    tab.choose("None");
    assert_eq!((tab.through(10), tab.through(11)), (None, None));
}

/// The button beside a patch opens it, and shows it where it was left the next time. A clip that
/// is a patch has its name in place of the list.
#[test]
fn the_patch_is_opened_from_the_panel() {
    let mut tab = Tab::new();
    assert!(!tab.there("open the patch"), "there is none yet");
    let patch = tab.patch(10);
    let home = |tab: &Tab<'_>, node| {
        let node = tab.h.state().graph().get(node).unwrap();
        node.workspaces.first().copied()
    };
    tab.click("open the patch");
    assert_eq!(tab.h.state().active_workspace(), home(&tab, patch));

    let (on, app) = (tab.on, tab.h.state_mut());
    let first = app.graph().default_workspace();
    let own = picture_on(app, first);
    app.open_workspace(on);
    let clip = Clip::new(ClipId(12), Source::Output(own), 200, 90);
    tab.edit(vec![Change::Put {
        row: PICTURES,
        clip,
    }]);
    tab.select(&[12]);
    let name = tab.h.state().graph().workspace(first).unwrap().name.clone();
    assert!(tab.says(&format!("Patch {name}")) && !tab.says("choose patch"));
    tab.click("open the patch");
    assert_eq!(tab.h.state().active_workspace(), Some(first));
}

/// Under the pointer the row says who else has the patch, on any timeline.
#[test]
fn the_row_says_who_shares_the_patch() {
    let mut tab = Tab::new();
    let patch = tab.patch(10);
    let one = "Another clip has this patch too. A change in it changes both.";
    let two = "2 other clips have this patch too. A change in it changes all of them.";
    let says = |tab: &mut Tab<'_>| {
        let row = tab.at("choose patch");
        tab.h.hover_at(row.left_center() - vec2(30.0, 0.0));
        tab.h.run_steps(10);
        let said = [one, two].map(|said| tab.there(said));
        tab.h.hover_at(Pos2::ZERO);
        tab.h.run_steps(4);
        said
    };
    assert_eq!(says(&mut tab), [false, false]);
    let app = tab.h.state_mut();
    app.add_workspace(WorkspaceKind::Timeline);
    let other = app.active_workspace().unwrap();
    let (node, _) = app.graph().timeline_on(other).unwrap();
    let clip = Clip::new(ClipId(1), Source::Output(patch), 0, 90);
    let row = PICTURES;
    let edit = Edit::new("Add clips", vec![Change::Put { row, clip }]);
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    let on = tab.on;
    tab.h.state_mut().open_workspace(on);
    tab.h.run_steps(3);
    assert_eq!(says(&mut tab), [true, false]);
    tab.select(&[11]);
    tab.choose("Evening");
    assert_eq!(says(&mut tab), [false, true]);
}

/// On a locked row the patch is not changed.
#[test]
fn a_locked_clip_keeps_its_patch() {
    let mut tab = Tab::new();
    let patch = tab.patch(10);
    tab.edit(vec![Change::Lock(PICTURES, true)]);
    tab.open_list();
    assert!(!tab.there("New patch") && !tab.there("None"));
    assert_eq!(tab.through(10), Some(patch));
}

/// Halves and copies of a clip go through the patch it does.
#[test]
fn copies_of_a_clip_keep_its_patch() {
    let mut tab = Tab::new();
    let patch = Some(tab.patch(10));
    let one = [ClipId(10)].into();
    tab.edit(cutting(tab.timeline(), &one, 45));
    let lifted = Lifted::of(tab.timeline(), &one);
    tab.edit(lifted.pasted(tab.timeline(), 400).0);
    let shown = tab.timeline().clips().filter(|c| c.through == patch);
    assert_eq!(shown.count(), 3);
}

/// A patch opens where it was left, however much was put in it meanwhile.
#[test]
fn a_patch_opens_where_it_was_left() {
    let mut tab = Tab::new();
    let patch = tab.patch(10);
    let from = tab
        .h
        .state()
        .graph()
        .source_of(PortRef::new(patch, "input"));
    assert_eq!(tab.slug(from.unwrap().node), "clip");
    tab.click("open the patch");
    tab.h.run_steps(3);
    tab.all_in_sight();
    let left = tab.h.state().canvas_transform();
    let (on, app) = (tab.on, tab.h.state_mut());
    let made = app.active_workspace().unwrap();
    app.open_workspace(on);
    add_on(app, "blur", made);
    tab.h.run_steps(3);
    tab.click("open the patch");
    tab.h.run_steps(3);
    assert_eq!(tab.h.state().canvas_transform(), left);
}
