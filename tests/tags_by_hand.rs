// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: rows and clips of a timeline going into patches by hand, in the whole app: the dots
//! on the heads, a clip taken to a tab, and the tags at both ends of the cable.

mod common;
#[path = "common/window.rs"]
mod window;

use common::add_on;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Key, PointerButton, Popup, Pos2, Rect, Shape, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use supersilvia::Command;
use supersilvia::command::Seed;
use supersilvia::graph::{LayoutMode, NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::tag::Of;
use supersilvia::timeline::words::{Style, Words};
use supersilvia::timeline::{Clip, ClipId, Row, RowId, RowKind, Source};
use supersilvia::ui::canvas::Layouts;
use window::Window;

const PICTURES: RowId = RowId(1);
const DOT: &str = "Drag Picture 1 into a patch";
const TAB: &str = "tab Workspace 1";

/// A timeline in front with some words on it, and a patch on the first workspace.
struct Tab<'a> {
    w: Window<'a>,
    /// The workspace of the patch, and its Output.
    patch: WorkspaceId,
    output: NodeId,
}

impl<'a> std::ops::Deref for Tab<'a> {
    type Target = Window<'a>;

    fn deref(&self) -> &Self::Target {
        &self.w
    }
}

impl std::ops::DerefMut for Tab<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.w
    }
}

impl Tab<'_> {
    fn new() -> Self {
        let mut h = window::open(vec2(1400.0, 1000.0));
        h.state_mut().fold_main_input(true);
        let patch = h.state().graph().default_workspace();
        let output = add_on(h.state_mut(), "output", patch);
        // Clear of the canvas's edge, for the tags beside it.
        let moves = vec![(output, Pos2::new(300.0, 150.0))];
        h.state_mut().apply(Command::MoveNodes { moves }).unwrap();
        let mut w = Window::new(h);
        w.edit(vec![words(10, "Evening", 0), words(11, "Sea", 90)]);
        Self { w, patch, output }
    }

    /// Where the Output's Input is, on the tab in front.
    fn input(&self) -> Pos2 {
        self.named(&format!("output{}.input (", self.output))
    }

    /// The middle of what has this in its name.
    fn named(&self, name: &str) -> Pos2 {
        self.h.get_by_label_contains(name).rect().center()
    }

    /// Hold what is in the hand over this tab until it is in front.
    fn over(&mut self, tab: &str) {
        let at = self.at(tab);
        self.point(at);
        let moment = (0.6 / self.h.input().predicted_dt).ceil() as usize;
        self.h.run_steps(moment);
    }

    /// Take hold here, and take that over the patch's tab.
    fn take(&mut self, from: Pos2) {
        self.hold(from, &[from + vec2(8.0, 0.0), from + vec2(30.0, 0.0)]);
        self.over(TAB);
        assert_eq!(self.h.state().active_workspace(), Some(self.patch));
    }

    fn land(&mut self, at: Pos2) {
        self.point(at - vec2(30.0, 20.0));
        self.point(at);
        self.let_go(at);
    }

    /// What the Output is cabled to, where that is a tag.
    fn tagged(&self) -> Option<Of> {
        let graph = self.h.state().graph();
        let from = graph.source_of(PortRef::new(self.output, "input"))?;
        graph.get(from.node)?.tag().cloned()
    }

    fn steps(&self) -> usize {
        self.h.state().undo_len()
    }

    /// Cable this into a port with no hand.
    fn tag(&mut self, of: Of, to: PortRef) {
        let timeline = self.node;
        let app = self.h.state_mut();
        app.apply(Command::Tag { timeline, of, to }).unwrap();
        app.end_gesture();
        self.h.run_steps(3);
    }

    /// Put the patch in front, or the timeline.
    fn show(&mut self, on: WorkspaceId) {
        self.h.state_mut().open_workspace(on);
        self.h.run_steps(30);
    }

    /// Whether these words were drawn in the last pass, and how strongly.
    fn drawn(&self, words: &str) -> Option<u8> {
        let shapes = self.h.output().shapes.iter();
        let mut texts = shapes.filter_map(|shape| match &shape.shape {
            Shape::Text(text) => Some(text),
            _ => None,
        });
        let text = texts.find(|text| text.galley.text() == words)?;
        Some(text.fallback_color.a())
    }

    fn undo(&mut self) {
        assert!(self.h.state_mut().undo());
        self.h.run_steps(3);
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

/// **A row goes into a patch by the dot on its head**, over the patch's tab and onto a port there.
/// That is one step, and a locked row goes as any does.
#[test]
fn a_row_goes_into_a_patch_by_its_dot() {
    let mut tab = Tab::new();
    tab.edit(vec![Change::Lock(PICTURES, true)]);
    let (steps, dot) = (tab.steps(), tab.at(DOT));
    tab.take(dot);
    let input = tab.input();
    tab.land(input);
    assert_eq!(tab.tagged(), Some(Of::Row(PICTURES)));
    assert_eq!(tab.steps(), steps + 1);
    assert!(!tab.h.state().holds_cable());
    tab.undo();
    assert_eq!(tab.tagged(), None);
    let app = tab.h.state();
    assert_eq!(app.graph().tags_of(tab.node).count(), 0);
}

/// **A row that is off is worked on as any other while it goes into a patch**: `Up` and `Down` stop at
/// its cuts, and `X` is for the one nearest to the playhead. With no cable they pass it by.
#[test]
fn the_keys_find_the_cuts_of_a_hidden_row_that_goes_into_a_patch() {
    let mut tab = Tab::new();
    let on = tab.h.state().active_workspace().unwrap();
    let hide = Change::SetRow {
        id: PICTURES,
        name: String::new(),
        off: true,
    };
    let patch = tab.patch;
    let film = Source::Output(add_on(tab.h.state_mut(), "output", patch));
    let clips = [(10, 0), (11, 90)].map(|(id, start)| Change::Put {
        row: PICTURES,
        clip: Clip::new(ClipId(id), film.clone(), start, 90),
    });
    let mut changes = vec![hide];
    changes.extend(clips);
    tab.edit(changes);
    let hits = vec![supersilvia::timeline::hits::Hit::new(4.0, 0.1)];
    let row = supersilvia::timeline::hits::Hits::of("After".into(), hits);
    let timeline = tab.node;
    let add = Command::AddEventRow { timeline, row };
    tab.h.state_mut().apply(add).unwrap();
    tab.h.state_mut().end_gesture();
    let is_at = |tab: &mut Tab<'_>, frame: i64| {
        tab.until("on the frame", |w| {
            let head = w.h.state().snapshot().heads.get(&w.node);
            head.is_some_and(|head| w.timeline().fps.frame(head.at) == frame)
        });
    };
    let crossing = |tab: &Tab<'_>| {
        let clip = |id| tab.timeline().clip(ClipId(id)).unwrap();
        clip(10).end() - clip(11).start
    };
    tab.press(Key::ArrowDown);
    is_at(&mut tab, 120);
    tab.press(Key::X);
    assert_eq!(crossing(&tab), 0, "no film has any of the row");

    let input = PortRef::new(tab.output, "input");
    tab.tag(Of::Row(PICTURES), input);
    tab.show(on);
    tab.seek(0.0);
    is_at(&mut tab, 0);
    tab.press(Key::ArrowDown);
    is_at(&mut tab, 90);
    tab.press(Key::X);
    assert!(crossing(&tab) > 0);
}

/// Let go of anywhere on the timeline, or put down with its key, the cable goes nowhere, and the
/// rows are as they were.
#[test]
fn a_cable_from_a_dot_is_put_down_on_the_rows() {
    let mut tab = Tab::new();
    let row = Row::new(RowId(9), RowKind::Picture);
    tab.edit(vec![Change::AddRow { row, at: 0 }]);
    // By its half on the head, which a row is moved by.
    let (steps, dot) = (tab.steps(), tab.at(DOT) - vec2(4.0, 0.0));
    let row = tab.place("Picture 2", 200);
    let was = tab.timeline().clone();
    tab.hold(dot, &[dot + vec2(8.0, 0.0), row]);
    assert!(tab.h.state().holds_cable());
    tab.let_go(row);
    assert!(!tab.h.state().holds_cable());
    tab.hold(dot, &[dot + vec2(8.0, 0.0), row]);
    tab.press(Key::Escape);
    assert!(!tab.h.state().holds_cable());
    tab.let_go(row);
    assert_eq!(tab.steps(), steps);
    assert_eq!(*tab.timeline(), was);
}

/// A cable from a patch's input ends at a dot as one from a dot ends at the input.
#[test]
fn a_cable_from_a_patch_ends_at_a_dot() {
    let mut tab = Tab::new();
    tab.show(tab.patch);
    let (steps, from) = (tab.steps(), tab.input());
    tab.hold(from, &[from - vec2(8.0, 0.0), from - vec2(30.0, 0.0)]);
    tab.over("tab Timeline 1");
    assert_eq!(tab.h.state().active_workspace(), Some(tab.on));
    // A sound is a number, which an Input for a picture does not take as it is.
    let sound = tab.at("Drag Sound 1 into a patch");
    tab.point(sound);
    let dot = tab.at(&format!("{DOT} (takes the cable)"));
    tab.land(dot);
    assert_eq!(tab.tagged(), Some(Of::Row(PICTURES)));
    assert_eq!(tab.steps(), steps + 1);
}

/// An automation row's dot is its node's own port: it goes into a second number with that.
#[test]
fn an_automation_row_goes_into_another_number_by_its_dot() {
    let mut tab = Tab::new();
    let (timeline, on) = (tab.node, tab.patch);
    let app = tab.h.state_mut();
    let mosaic = add_on(app, "mosaic", on);
    let to = PortRef::new(mosaic, "cellSize");
    let row = Command::Automate {
        to,
        timeline,
        at: 0,
    };
    app.apply(row).unwrap();
    app.end_gesture();
    let row = app.graph().source_of(to).unwrap();
    tab.h.run_steps(3);
    let (steps, dot) = (tab.steps(), tab.named("Drag Cell Freq"));
    tab.take(dot);
    let to = tab.named(&format!("mosaic{mosaic}.randomness ("));
    tab.land(to);
    let graph = tab.h.state().graph();
    assert_eq!(graph.targets_of(row).count(), 2);
    assert_eq!(tab.steps(), steps + 1);
}

/// The list of a row's cables goes to a node of the patch, an Output as any.
#[test]
fn a_row_goes_to_a_node_from_its_list() {
    let mut tab = Tab::new();
    tab.tag(Of::Row(PICTURES), PortRef::new(tab.output, "input"));
    let button = tab.named("Cables of Picture 1, 1");
    tab.click(button);
    tab.h.run_steps(3);
    let link = tab.named("Go to Output");
    tab.click(link);
    let app = tab.h.state();
    assert_eq!(app.active_workspace(), Some(tab.patch));
    assert_eq!(app.canvas_throbbing(), Some(tab.output));
}

/// The list of a row's cables has a new one to take up, which is in the hand with nothing held down and
/// goes in at a click.
#[test]
fn a_new_cable_is_taken_up_from_a_rows_list() {
    let mut tab = Tab::new();
    let button = tab.named("Cables of Picture 1, 0");
    tab.click(button);
    tab.h.run_steps(3);
    let steps = tab.steps();
    let new = tab.named("New picture cable");
    tab.click(new);
    tab.click_on(TAB);
    assert_eq!(tab.h.state().active_workspace(), Some(tab.patch));
    let input = tab.input();
    tab.click(input);
    assert_eq!(tab.tagged(), Some(Of::Row(PICTURES)));
    assert_eq!(tab.steps(), steps + 1);
}

/// A right-click on a row's button takes its cables off, as on any output, and the row says so.
#[test]
fn a_right_click_on_a_dot_takes_its_cables_off() {
    let mut tab = Tab::new();
    tab.tag(Of::Row(PICTURES), PortRef::new(tab.output, "input"));
    let has = |tab: &Tab<'_>, many| tab.there(&format!("Cables of Picture 1, {many}"));
    assert!(has(&tab, 1));
    let (steps, dot) = (tab.steps(), tab.at(DOT));
    tab.click_with(PointerButton::Secondary, dot);
    assert!(tab.tagged().is_none() && has(&tab, 0));
    assert_eq!(tab.steps(), steps + 1);
}

/// **A clip goes into a patch over the patch's tab**, where it is the cable of its tag and is back
/// where it was. Over the rows again it is that cable still.
#[test]
fn a_clip_goes_into_a_patch_over_its_tab() {
    let mut tab = Tab::new();
    let (steps, was) = (tab.steps(), tab.timeline().clone());
    let clip = tab.place("Picture 1", 45);
    tab.take(clip);
    assert!(tab.h.state().holds_cable());
    assert_eq!(*tab.timeline(), was);
    let input = tab.input();
    tab.land(input);
    assert_eq!(tab.tagged(), Some(Of::clip(ClipId(10))));
    assert_eq!(tab.steps(), steps + 1);
    tab.undo();
    assert_eq!(tab.steps(), steps);

    tab.show(tab.on);
    let (over, rows) = (tab.at(TAB), tab.place("Picture 1", 300));
    tab.hold(clip, &[clip + vec2(40.0, 0.0), over, rows]);
    assert!(tab.h.state().holds_cable());
    assert_eq!(*tab.timeline(), was);
    tab.let_go(rows);
    assert!(!tab.h.state().holds_cable());
    assert_eq!(*tab.timeline(), was);
    assert_eq!(tab.steps(), steps);
}

/// **A canvas nobody has looked at opens with all of it in sight**, by two clicks on a clip of its
/// Output, and again where it was left, whatever was put in it meanwhile.
#[test]
fn a_patch_opens_where_it_was_left() {
    let mut tab = Tab::new();
    let app = tab.h.state_mut();
    let workspace = Command::AddWorkspace {
        name: "Night".to_owned(),
        kind: WorkspaceKind::Video,
        layout: LayoutMode::default(),
        seed: Seed::Empty,
    };
    app.apply(workspace).unwrap();
    let night = app.graph().workspaces().last().unwrap().id;
    let nodes = [("output", 2000.0), ("blur", 0.0)].map(|(slug, across)| {
        let node = add_on(app, slug, night);
        let moves = vec![(node, Pos2::new(across, across / 4.0))];
        app.apply(Command::MoveNodes { moves }).unwrap();
        node
    });
    let clip = Clip::new(ClipId(12), Source::Output(nodes[0]), 200, 90);
    let row = PICTURES;
    tab.edit(vec![Change::Put { row, clip }]);
    let clip = tab.place("Picture 1", 245);
    let open = |tab: &mut Tab<'_>| {
        tab.show(tab.on);
        tab.double_click(clip);
        assert_eq!(tab.h.state().active_workspace(), Some(night));
        tab.h.state().canvas_transform()
    };
    let left = open(&mut tab);
    let app = tab.h.state();
    let canvas = Rect::from_min_size(Pos2::ZERO, vec2(app.canvas_width(), app.canvas_height()));
    let mut layouts = Layouts::default();
    layouts.lay_out(app.graph(), night);
    for node in nodes {
        let seen = left.to_screen_rect(Pos2::ZERO, layouts.find(node).unwrap().rect);
        assert!(canvas.contains_rect(seen), "{seen:?} is off {canvas:?}");
    }
    let more = add_on(tab.h.state_mut(), "blur", night);
    let moves = vec![(more, Pos2::new(-4000.0, 0.0))];
    let app = tab.h.state_mut();
    app.apply(Command::MoveNodes { moves }).unwrap();
    assert_eq!(open(&mut tab), left);
}

/// Over its own tab a clip is a clip, and a locked one, which no hand moves, goes into a patch.
#[test]
fn a_locked_clip_goes_into_a_patch_too() {
    let mut tab = Tab::new();
    let clip = tab.place("Picture 1", 45);
    let own = tab.at("tab Timeline 1");
    tab.hold(clip, &[clip + vec2(40.0, 0.0), own]);
    assert!(!tab.h.state().holds_cable());
    tab.press(Key::Escape);
    tab.let_go(own);

    tab.edit(vec![Change::Lock(PICTURES, true)]);
    let clip = tab.place("Picture 1", 45);
    tab.take(clip);
    tab.press(Key::Escape);
    assert!(!tab.h.state().holds_cable());
    tab.let_go(clip);
    tab.show(tab.on);
    let clip = tab.place("Picture 1", 45);
    tab.take(clip);
    let input = tab.input();
    tab.land(input);
    assert_eq!(tab.tagged(), Some(Of::clip(ClipId(10))));
}

/// **In a patch a tag has the name of what it is of**: the row, the clip and how many more were made
/// of it, or that there is none left. One of sounds is their volume.
#[test]
fn a_tag_has_the_name_of_what_it_is_of() {
    let mut tab = Tab::new();
    let on = tab.patch;
    let mosaic = add_on(tab.h.state_mut(), "mosaic", on);
    let sound = tab
        .timeline()
        .rows
        .iter()
        .find(|r| r.kind == RowKind::Sound);
    let sound = sound.unwrap().id;
    let input = PortRef::new(tab.output, "input");
    tab.tag(Of::Row(PICTURES), input);
    tab.tag(Of::Row(sound), PortRef::new(mosaic, "cellSize"));
    tab.show(on);
    assert!(tab.drawn("Picture 1").is_some() && tab.drawn("Sound 1 · Volume").is_some());
    // In an input for a sound it is the sound, by its own name.
    let filter = add_on(tab.h.state_mut(), "filter", on);
    tab.tag(Of::Row(sound), PortRef::new(filter, "input"));
    assert!(tab.drawn("Sound 1").is_some());

    let clips = |ids: &[u32]| Of::Clips(ids.iter().copied().map(ClipId).collect());
    tab.tag(clips(&[10]), input);
    let strong = tab.drawn("Evening").unwrap();
    tab.tag(clips(&[10, 11]), input);
    assert_eq!(tab.drawn("Evening +1"), Some(strong));
    let gone = |id| Change::Take(ClipId(id));
    tab.edit(vec![gone(10)]);
    assert!(tab.drawn("Sea").is_some());
    tab.edit(vec![gone(11)]);
    assert!(tab.drawn("No clip").unwrap() < strong);
}

/// A click on a tag goes to the timeline, with its clips chosen or its row pointed out.
#[test]
fn a_click_on_a_tag_goes_to_what_it_is_of() {
    let mut tab = Tab::new();
    let (input, on) = (PortRef::new(tab.output, "input"), tab.patch);
    tab.tag(Of::Clips([ClipId(11)].into()), input);
    tab.show(on);
    let at = tab.named("tag from track");
    tab.click(at);
    assert_eq!(tab.h.state().active_workspace(), Some(tab.on));
    assert!(tab.desk().selected.iter().eq([&ClipId(11)]));
    assert_eq!(tab.h.state().canvas_throbbing(), None);

    tab.tag(Of::Row(PICTURES), input);
    tab.show(on);
    let at = tab.named("tag from track");
    tab.click(at);
    assert_eq!(tab.h.state().active_workspace(), Some(tab.on));
    let row = tab.h.state().graph().tags_of(tab.node).next().unwrap().0;
    assert_eq!(tab.h.state().canvas_throbbing(), Some(row));
}

/// Every row of the menu that is open, top to bottom, as it is called in the tree.
fn offered(tab: &Tab<'_>) -> Vec<String> {
    let rows = tab.h.query_all_by_label_contains(" on Timeline ");
    let rows = rows.filter(|row| row.accesskit_node().role() == Role::Button);
    let mut rows: Vec<_> = rows
        .map(|row| (row.rect().min.y, row.accesskit_node().label().unwrap()))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, name)| name).collect()
}

impl Tab<'_> {
    /// Right-click this port of the patch, open what the menu has of Timeline 1 and read that.
    fn asked(&mut self, port: &str) -> Vec<String> {
        let at = self.named(port);
        self.click_with(PointerButton::Secondary, at);
        self.h.run_steps(3);
        self.opened("What Timeline 1 has")
    }

    /// Open this part of the menu, where it is there, and read it.
    fn opened(&mut self, name: &str) -> Vec<String> {
        let at = (self.h.query_by_label(name)).map(|part| part.rect().center());
        if let Some(at) = at {
            self.click(at);
            self.h.run_steps(3);
        }
        offered(self)
    }
}

/// **A right-click on a bare input lists the rows that go into it**, front first after the whole
/// timeline, and one chosen is the cable a drag makes, in one step, on a strip and on a canvas. Each says
/// what is on it. Where there is a cable it takes that off.
#[test]
fn a_right_click_on_a_bare_input_lists_the_rows_for_it() {
    let mut tab = Tab::new();
    let row = Row::new(RowId(9), RowKind::Picture);
    tab.edit(vec![Change::AddRow { row, at: 0 }]);
    let workspace = tab.patch;
    let node = add_on(tab.h.state_mut(), "checkerboard", workspace);
    let moves = vec![(node, Pos2::new(300.0, 400.0))];
    tab.h
        .state_mut()
        .apply(Command::MoveNodes { moves })
        .unwrap();
    tab.show(workspace);
    let input = format!("checkerboard{node}.color2 (");
    let rows = [
        "Whole timeline on Timeline 1",
        "Picture 2 on Timeline 1",
        "Picture 1 on Timeline 1",
    ];
    let laid = |mode| Command::SetLayout { workspace, mode };
    let to = PortRef::new(node, "color2");
    for way in [LayoutMode::Linear, LayoutMode::Canvas].map(laid) {
        // The way it is already is refused.
        let _ = tab.h.state_mut().apply(way);
        tab.h.state_mut().end_gesture();
        tab.h.run_steps(30);
        let steps = tab.steps();
        assert_eq!(tab.asked(&input), rows);
        assert!(tab.drawn("empty").is_some() && tab.drawn("Evening +1").is_some());
        let row = tab.named(rows[2]);
        tab.click(row);
        let graph = tab.h.state().graph();
        let from = graph.get(graph.source_of(to).unwrap().node).unwrap();
        assert_eq!(from.tag(), Some(&Of::Row(PICTURES)));
        assert_eq!((tab.steps(), offered(&tab).len()), (steps + 1, 0));
        tab.undo();
        assert_eq!(tab.h.state().graph().source_of(to), None);
        assert_eq!(tab.steps(), steps);
    }

    tab.tag(Of::Row(PICTURES), to);
    assert!(tab.asked(&input).is_empty());
    assert_eq!(tab.h.state().graph().source_of(to), None);
}

/// **The layers under a row are chosen by the row**, in one step, for each but the one at the back, and
/// the patch says which it is. A click there goes to the row.
#[test]
fn the_layers_under_a_row_go_into_a_patch_from_the_menu() {
    let mut tab = Tab::new();
    let (row, clip) = (RowId(9), ClipId(20));
    let source = Source::Output(tab.output);
    tab.edit(vec![
        Change::AddRow {
            row: Row::new(row, RowKind::Picture),
            at: 0,
        },
        Change::Put {
            row,
            clip: Clip::new(clip, source, 30, 60),
        },
    ]);
    tab.show(tab.patch);
    let steps = tab.steps();
    tab.asked(&format!("output{}.input (", tab.output));
    let part = "Layers under a row of Timeline 1";
    let rows = tab.opened(part);
    let under: Vec<_> = rows.iter().filter(|r| r.starts_with("Under ")).collect();
    assert_eq!(under, ["Under Picture 2 on Timeline 1"]);
    let under = tab.named(under[0]);
    tab.click(under);
    assert_eq!(
        (tab.tagged(), tab.steps()),
        (Some(Of::Under(row)), steps + 1)
    );
    assert!(tab.drawn("Under Picture 2").is_some());
    let tag = tab.named("tag from track");
    tab.click(tag);
    assert_eq!(tab.h.state().active_workspace(), Some(tab.on));
    let node = tab.h.state().graph().tags_of(tab.node).next().unwrap().0;
    assert_eq!(tab.h.state().canvas_throbbing(), Some(node));
    tab.undo();
    assert_eq!((tab.tagged(), tab.steps()), (None, steps));
}

/// **A patch of the layers under a row is laid over them from the rows' own menu**, and is in front to have
/// nodes put into it. Back on the timeline its clip is selected, with its picture staying put. Where there
/// is nothing under, or no picture goes, the entry is grey.
#[test]
fn a_patch_of_the_layers_under_is_laid_from_the_rows_menu() {
    const ENTRY: &str = "Add patch of the layers under";
    let mut tab = Tab::new();
    let row = Row::new(RowId(9), RowKind::Picture);
    tab.edit(vec![Change::AddRow { row, at: 0 }]);
    let on = |tab: &Tab<'_>, row: &str| {
        let head = tab.h.get_by_label(&format!("Row {row}")).rect();
        Pos2::new(head.max.x + 700.0, head.center().y)
    };
    let steps = tab.steps();
    for row in ["Picture 1", "Sound 1"] {
        let at = on(&tab, row);
        tab.click_with(PointerButton::Secondary, at);
        tab.h.run_steps(3);
        let entry = tab.h.get_by_label(ENTRY);
        assert!(entry.accesskit_node().is_disabled(), "{row}");
        tab.h.key_press(Key::Escape);
        tab.h.run_steps(3);
    }
    let at = on(&tab, "Picture 2");
    tab.click_with(PointerButton::Secondary, at);
    tab.h.run_steps(3);
    let entry = tab.at(ENTRY);
    tab.click(entry);
    tab.h.run_steps(30);
    assert_eq!(tab.steps(), steps + 1);
    let app = tab.h.state();
    let patch = app.active_workspace().unwrap();
    assert!(patch != tab.on && patch != tab.patch);
    let output = app.graph().shown_output(patch).unwrap();
    let from = app.graph().source_of(PortRef::new(output, "input"));
    let of = app.graph().get(from.unwrap().node).unwrap().tag();
    assert_eq!(of, Some(&Of::Under(RowId(9))));
    assert!(tab.drawn("Under Picture 2").is_some());

    // What it is for: a node into it, from the tag, which still has the layers under in it.
    let tag = tab.named("tag from track");
    tab.click_with(PointerButton::Secondary, tag);
    tab.h.run_steps(3);
    let insert = tab.at("Insert a node…");
    tab.click(insert);
    tab.typed("mosaic");
    tab.press(Key::Enter);
    assert_eq!(tab.steps(), steps + 2);
    let graph = tab.h.state().graph();
    let of = |node| {
        let from = graph.source_of(PortRef::new(node, "input")).unwrap().node;
        (from, graph.get(from).unwrap())
    };
    let (mosaic, node) = of(output);
    assert_eq!(node.def.slug, "mosaic");
    assert_eq!(of(mosaic).1.tag(), Some(&Of::Under(RowId(9))));
    tab.show(tab.on);
    let clip = tab.timeline().row(RowId(9)).unwrap().clips[0].id;
    assert_eq!(tab.desk().selected, [clip].into());
    let stays = tab.h.get_by_label("picture in its box Stays put");
    assert_eq!(stays.accesskit_node().toggled(), Some(Toggled::True));
}

/// **A row of captions has two dots**, its picture and then its words, and the second goes into what takes
/// text and nothing else. The menu of such an input has the row too, and the patch says that it is text.
#[test]
fn the_words_of_captions_go_into_a_patch_by_their_dot() {
    const WORDS: &str = "Drag Captions · Text into a patch";
    let mut tab = Tab::new();
    let id = RowId(9);
    let mut row = Row::new(id, RowKind::Picture);
    row.captions = Some(Style::captions());
    row.name = "Captions".into();
    let said = Source::Text(Words::new("Hello there"));
    let clip = Clip::new(ClipId(20), said, 0, 60);
    let put = Change::Put { row: id, clip };
    tab.edit(vec![Change::AddRow { row, at: 0 }, put]);
    let patch = tab.patch;
    let text = add_on(tab.h.state_mut(), "text", patch);
    let moves = vec![(text, Pos2::new(300.0, 400.0))];
    let moves = Command::MoveNodes { moves };
    tab.h.state_mut().apply(moves).unwrap();
    tab.h.state_mut().end_gesture();
    tab.h.run_steps(3);

    let picture = tab.h.get_by_label("Drag Captions into a patch").rect();
    let words = tab.h.get_by_label(WORDS).rect();
    let head = tab.h.get_by_label("Row Captions").rect();
    assert!(!picture.shrink(0.1).intersects(words) && picture.min.x < words.min.x);
    assert!(head.contains_rect(picture) && head.contains_rect(words));
    assert_eq!(picture.center().y, words.center().y);

    let (steps, to) = (tab.steps(), PortRef::new(text, "words"));
    let source = |tab: &Tab<'_>| {
        let graph = tab.h.state().graph();
        graph.get(graph.source_of(to)?.node)?.tag().cloned()
    };
    tab.take(words.center());
    let input = tab.named(&format!("text{text}.words ("));
    tab.land(input);
    assert_eq!(source(&tab), Some(Of::Words(id)));
    assert_eq!(tab.steps(), steps + 1);
    assert!(tab.drawn("Captions · Text").is_some());
    let pill = tab.named("tag from captions");
    tab.click(pill);
    assert_eq!(tab.h.state().active_workspace(), Some(tab.on));
    let head = tab.h.get_by_label(WORDS).rect().center();
    tab.click_with(PointerButton::Secondary, head);
    assert_eq!((source(&tab), tab.steps()), (None, steps + 2));

    // The picture does not go there, and the words go into no picture.
    tab.take(picture.center());
    let input = tab.named(&format!("text{text}.words ("));
    tab.land(input);
    assert_eq!(source(&tab), None);
    let rows = tab.asked(&format!("text{text}.words ("));
    assert_eq!(rows, ["Captions · Text on Timeline 1"]);
    let entry = tab.named(&rows[0]);
    tab.click(entry);
    assert_eq!(source(&tab), Some(Of::Words(id)));
    let rows = tab.asked(&format!("output{}.input (", tab.output));
    assert!(rows.iter().all(|row| !row.contains("Text")), "{rows:?}");
    assert!(rows.contains(&"Captions on Timeline 1".to_owned()));
}

/// **A clip of a patch says what goes into it**, after its name and fainter, and its menu gives it a copy of
/// the patch: the other clip still plays the one that was there.
#[test]
fn a_clip_has_a_patch_of_its_own_from_its_menu() {
    const ENTRY: &str = "Duplicate patch for this clip";
    let mut tab = Tab::new();
    let output = tab.output;
    let lay = |row: u32| {
        let id = RowId(row);
        let source = Source::Output(output);
        let clip = Clip::new(ClipId(row + 1), source, 200, 200);
        let row = Row::new(id, RowKind::Picture);
        [Change::AddRow { row, at: 0 }, Change::Put { row: id, clip }]
    };
    tab.edit([lay(20), lay(30)].concat());
    let named = |tab: &Tab<'_>, says: &str| tab.h.query_all_by_label_contains(says).count();
    assert_eq!((named(&tab, ", of "), tab.drawn(" · Picture 1")), (0, None));
    tab.tag(Of::Row(PICTURES), PortRef::new(output, "input"));
    assert_eq!(named(&tab, ", of Picture 1"), 2);
    let faint = tab.drawn(" · Picture 1").unwrap();
    assert!(faint < tab.drawn("Workspace 1").unwrap());

    let steps = tab.steps();
    let clip = tab.named("Workspace 1, Picture 2");
    tab.click_with(PointerButton::Secondary, clip);
    tab.h.run_steps(3);
    let entry = tab.at(ENTRY);
    tab.click(entry);
    tab.h.run_steps(3);
    assert_eq!(tab.steps(), steps + 1);
    assert_eq!(tab.h.state().active_workspace(), Some(tab.on));
    let held = tab.timeline();
    let plays = |id| held.clip(ClipId(id)).unwrap().source.output().unwrap();
    assert!(plays(21) != output && plays(31) == output);
    assert_eq!(named(&tab, "Workspace 1 copy, Picture 2"), 1);
    assert_eq!(named(&tab, "Workspace 1, Picture 3"), 1);

    // A file has no patch, and a clip that is locked keeps the one it has.
    let words = tab.named("Evening, Picture 1");
    tab.click_with(PointerButton::Secondary, words);
    tab.h.run_steps(3);
    assert_eq!(named(&tab, ENTRY), 0);
    tab.h.key_press(Key::Escape);
    tab.edit(vec![Change::Lock(RowId(20), true)]);
    tab.click_with(PointerButton::Secondary, clip);
    tab.h.run_steps(3);
    let entry = tab.h.get_by_label(ENTRY);
    assert!(entry.accesskit_node().is_disabled());
}

/// On a folded node, whose inputs are all at one point, the menu is for the first that a row goes
/// into: an Output's picture, and not the last of its buttons.
#[test]
fn a_folded_nodes_menu_is_for_the_input_a_row_goes_into() {
    let mut tab = Tab::new();
    let (on, output) = (tab.patch, tab.output);
    tab.show(on);
    let input = PortRef::new(output, "input");
    let fold = Command::SetCollapsed {
        nodes: vec![output],
        collapsed: true,
    };
    tab.h.state_mut().apply(fold).unwrap();
    tab.h.run_steps(30);
    let rows = tab.asked(&format!("output{output}.snap ("));
    assert_eq!(
        rows,
        ["Whole timeline on Timeline 1", "Picture 1 on Timeline 1"]
    );
    let row = tab.named(&rows[1]);
    tab.click(row);
    assert!(tab.h.state().graph().source_of(input).is_some());
}

/// A number's are the automation rows and the sounds, as their tags are called, and an automation
/// row chosen is its own cable.
#[test]
fn a_bare_numbers_rows_are_automation_and_sounds() {
    let mut tab = Tab::new();
    let (timeline, on) = (tab.node, tab.patch);
    let app = tab.h.state_mut();
    let mosaic = add_on(app, "mosaic", on);
    let (to, at) = (PortRef::new(mosaic, "cellSize"), 0);
    app.apply(Command::Automate { to, timeline, at }).unwrap();
    app.end_gesture();
    let from = app.graph().source_of(to).unwrap();
    tab.show(on);
    let steps = tab.steps();
    let automation = format!("Cell Freq {} on Timeline 1", from.node);
    let rows = tab.asked(&format!("mosaic{mosaic}.randomness ("));
    assert_eq!(rows[..2], [&automation, "Sound 1 · Volume on Timeline 1"]);
    assert!(tab.drawn("Cell Freq").is_some() && tab.drawn("Sound 1 · Volume").is_some());
    let row = tab.named(&automation);
    tab.click(row);
    let to = PortRef::new(mosaic, "randomness");
    assert_eq!(tab.h.state().graph().source_of(to), Some(from));
    assert_eq!(tab.steps(), steps + 1);
    tab.undo();
    assert_eq!(tab.h.state().graph().source_of(to), None);
}

/// A button's are the event rows. One is chosen as any row is, or made there, on that timeline or on a new
/// one, with the patch still in front.
#[test]
fn a_bare_buttons_rows_are_what_presses_it() {
    let mut tab = Tab::new();
    let on = tab.patch;
    let adsr = add_on(tab.h.state_mut(), "adsr", on);
    let counter = add_on(tab.h.state_mut(), "counter", on);
    let moves = vec![(counter, Pos2::new(400.0, 0.0))];
    let app = tab.h.state_mut();
    app.apply(Command::MoveNodes { moves }).unwrap();
    app.end_gesture();
    tab.show(on);
    let [gate, reset] = [(adsr, "gate"), (counter, "reset")].map(|(node, key)| {
        let slug = tab.h.state().graph().get(node).unwrap().def.slug;
        (PortRef::new(node, key), format!("{slug}{node}.{key} ("))
    });
    let steps = tab.steps();
    assert_eq!(tab.asked(&gate.1), ["New event row on Timeline 1"]);
    let make = tab.named("New event row on Timeline 1");
    tab.click(make);
    let from = tab.h.state().graph().source_of(gate.0).unwrap();
    let graph = tab.h.state().graph();
    assert_eq!(graph.timeline_of(from.node).unwrap().0, tab.node);
    assert_eq!(tab.steps(), steps + 1);
    assert_eq!(tab.h.state().active_workspace(), Some(on));

    let row = format!("Gate {} on Timeline 1", from.node);
    let rows = tab.asked(&reset.1);
    assert_eq!(rows, [row.as_str(), "New event row on Timeline 1"]);
    let row = tab.named(&row);
    tab.click(row);
    assert_eq!(tab.h.state().graph().source_of(reset.0), Some(from));
    tab.undo();
    tab.asked(&reset.1);
    let new = tab.named("Event row on a new timeline");
    tab.click(new);
    let graph = tab.h.state().graph();
    let made = graph.source_of(reset.0).unwrap().node;
    let (timeline, held) = graph.timeline_of(made).unwrap();
    assert!(timeline != tab.node && held.rows.is_empty() && held.looping);
    assert_eq!(tab.h.state().active_workspace(), Some(on));
    assert_eq!(tab.steps(), steps + 2);
}

/// Every timeline is a line of the menu, with its rows behind it. One with no rows of pictures is not in
/// a picture's.
#[test]
fn the_rows_of_two_timelines_are_behind_their_names() {
    let mut tab = Tab::new();
    let input = format!("output{}.input (", tab.output);
    window::add_timeline(tab.h.state_mut());
    window::add_timeline(tab.h.state_mut());
    let app = tab.h.state_mut();
    let on = app.active_workspace().unwrap();
    let (node, held) = app.graph().timeline_on(on).unwrap();
    let gone = held.rows.iter().map(|row| Change::RemoveRow(row.id));
    let edit = Edit::new("Remove rows", gone.collect());
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    app.end_gesture();
    tab.show(tab.patch);
    let rows = |on| {
        let rows = ["Whole timeline", "Picture 1"];
        rows.map(|of| format!("{of} on Timeline {on}"))
    };
    assert_eq!(tab.asked(&input), rows(1));
    assert_eq!(tab.opened("What Timeline 2 has"), rows(2));
    assert!(tab.h.query_by_label("What Timeline 3 has").is_none());
    let row = tab.named(&rows(2)[1]);
    tab.click(row);
    let graph = tab.h.state().graph();
    let from = graph.source_of(PortRef::new(tab.output, "input")).unwrap();
    let second = graph.workspaces()[2].id;
    assert_eq!(
        graph.timeline_of(from.node).unwrap().0,
        graph.timeline_on(second).unwrap().0
    );
}

/// Where no row goes into it, or there is no timeline, and on an output, nothing opens.
#[test]
fn a_port_that_no_row_goes_into_has_no_menu() {
    let mut tab = Tab::new();
    let (timeline, on) = (tab.on, tab.patch);
    let pick = add_on(tab.h.state_mut(), "pickline", on);
    let output = tab.output;
    tab.show(on);
    let steps = tab.steps();
    let open = |tab: &Tab<'_>| Popup::is_any_open(&tab.h.ctx);
    for port in [
        format!("pickline{pick}.lines ("),
        format!("output{output}.frame ("),
    ] {
        assert!(tab.asked(&port).is_empty() && !open(&tab), "{port}");
    }
    let input = format!("output{output}.input (");
    assert!(!tab.asked(&input).is_empty() && open(&tab));
    tab.press(Key::Escape);
    let gone = Command::RemoveWorkspace(timeline);
    tab.h.state_mut().apply(gone).unwrap();
    tab.h.run_steps(3);
    assert!(tab.asked(&input).is_empty() && !open(&tab));
    assert_eq!(tab.steps(), steps + 1);
}
