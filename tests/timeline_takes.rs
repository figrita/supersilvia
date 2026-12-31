// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: recording into the rows of a timeline by hand: a row's input and its tag, the buttons
//! and the keys, and the take as it grows.

mod common;
#[path = "common/window.rs"]
mod window;

use common::{add_on, connect};
use eframe::egui::{Key, PointerButton, ViewportCommand, ViewportEvent, ViewportId, vec2};
use egui_kittest::kittest::Queryable as _;
use std::path::PathBuf;
use supersilvia::Command;
use supersilvia::graph::{NodeId, PortRef};
use supersilvia::nodes::rowinput;
use supersilvia::timeline::edit::Change;
use supersilvia::timeline::{Row, RowId, RowKind, Source};
use window::{Window, open};

const ONE: RowId = RowId(2);
const TWO: RowId = RowId(50);

/// A timeline of two sound rows in a project of its own, and a patch that sounds.
struct Tab<'a> {
    w: Window<'a>,
    out: NodeId,
    root: PathBuf,
}

impl Drop for Tab<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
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
    fn new(name: &str) -> Self {
        let name = format!("supersilvia-takes-ui-{name}-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut h = open(vec2(1400.0, 900.0));
        let app = h.state_mut();
        app.new_project(root.clone());
        let on = app.graph().default_workspace();
        let [tone, out] = ["tone", "soundout"].map(|slug| add_on(app, slug, on));
        connect(app, (tone, "sound"), (out, "left"));
        app.fold_main_input(true);
        let mut tab = Self {
            w: Window::new(h),
            out,
            root,
        };
        let row = Row::new(TWO, RowKind::Sound);
        let at = tab.timeline().rows.len();
        tab.edit(vec![Change::AddRow { row, at }]);
        tab
    }

    /// What goes into a row.
    fn fed(&self, row: RowId) -> Option<PortRef> {
        let graph = self.h.state().graph();
        let input = graph.input_of(self.node, row)?;
        graph.source_of(PortRef::new(input, rowinput::LEFT))
    }

    /// Choose the patch's Sound Out in the menu that is up.
    fn choose_out(&mut self) {
        let on = self.h.state().graph().default_workspace();
        let patch = self.h.state().graph().workspace(on).unwrap().name.clone();
        let at = (self.h.get_all_by_label(&patch))
            .map(|n| n.rect())
            .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
            .unwrap();
        self.click(at.center());
        self.h.run_steps(3);
        self.click_on("Sound Out");
        self.h.run_steps(3);
    }
}

/// With nothing to record, the button that arms a row asks what, and arms it for that. The row says
/// what goes in, and no row is taller for it.
#[test]
fn arming_a_row_asks_what_goes_into_it() {
    let mut tab = Tab::new("arm");
    let tall =
        |tab: &Tab<'_>| ["Row Sound 1", "Row Sound 2"].map(|name| tab.h.get_by_label(name).rect());
    let was = tall(&tab);
    tab.click_on("Arm Sound 1");
    assert!(tab.there("New Audio In") && tab.there("New Main Input"));
    tab.choose_out();
    assert_eq!(tab.fed(ONE), Some(PortRef::new(tab.out, "leftOut")));
    assert!(tab.there("Disarm Sound 1"));
    assert!(
        tab.h
            .query_by_label_contains("Input of Sound 1: Sound Out")
            .is_some()
    );
    assert_eq!(tall(&tab), was);
    // One that has an input is armed at a click, and not at the next.
    tab.click_on("Disarm Sound 1");
    assert!(!tab.there("New Audio In"));
    tab.click_on("Arm Sound 1");
    assert!(tab.there("Disarm Sound 1"));
}

/// The row's own menu has the other rows and an input that is made for it, on a workspace named for
/// it, and takes the cable away.
#[test]
fn a_rows_menu_has_its_input() {
    let mut tab = Tab::new("menu");
    let head = tab.h.get_by_label("Row Sound 2").rect().left_top() + vec2(30.0, 10.0);
    let open_input = |tab: &mut Tab<'_>| {
        tab.click_with(PointerButton::Secondary, head);
        tab.click_on("Input");
        tab.h.run_steps(3);
    };
    open_input(&mut tab);
    tab.click_on("Sound 1");
    let graph = tab.h.state().graph();
    let from = tab.fed(TWO).unwrap();
    assert!(graph.get(from.node).unwrap().tag().is_some());
    open_input(&mut tab);
    tab.click_on("New Audio In");
    let graph = tab.h.state().graph();
    let from = tab.fed(TWO).unwrap();
    assert_eq!(graph.get(from.node).unwrap().def.slug, "audioin");
    let on = graph.workspaces().last().unwrap();
    assert_eq!(on.name, "Audio In");
    // Only for what comes from outside is it asked whether it is heard.
    tab.click_with(PointerButton::Secondary, head);
    tab.click_on("Hear the microphone");
    let graph = tab.h.state().graph();
    let input = graph.input_of(tab.node, TWO).unwrap();
    assert_eq!(graph.get(input).unwrap().option(rowinput::HEAR), "on");
    open_input(&mut tab);
    tab.click_on("Nothing");
    assert_eq!(tab.fed(TWO), None);
}

/// Record plays and records, the take grows on its row at the row's own height, and Escape, Space and
/// the key again all stop it and keep it.
#[test]
fn a_take_grows_on_its_row_and_every_way_to_stop_keeps_it() {
    for (nth, stop) in [Key::Escape, Key::Space, Key::R].into_iter().enumerate() {
        let mut tab = Tab::new(&format!("stop{nth}"));
        let timeline = tab.node;
        let from = supersilvia::command::RowSource::Port(PortRef::new(tab.out, "leftOut"));
        let row = ONE;
        let feed = Command::RowInput {
            timeline,
            row,
            from,
        };
        tab.h.state_mut().apply(feed).unwrap();
        tab.h.run_steps(2);
        // Nothing is armed: it says so.
        tab.press(Key::R);
        assert!(!tab.h.state().taking());
        tab.click_on("Arm Sound 1");
        let was = tab.h.get_by_label("Row Sound 2").rect();
        tab.press(Key::R);
        assert!(tab.h.state().taking(), "{}", tab.h.state().file_status());
        assert!(tab.there("Stop recording"));
        tab.until("the wave grows", |tab| {
            let snapshot = tab.h.state().snapshot();
            let roll = snapshot.roll.as_ref();
            roll.is_some_and(|roll| roll.waves[0].1.lock().unwrap().peaks.len() > 30)
        });
        assert_eq!(tab.h.get_by_label("Row Sound 2").rect(), was);
        tab.press(stop);
        tab.until("the take lands", |tab| !tab.h.state().taking());
        tab.h.run_steps(2);
        let clips = tab.timeline().row(ONE).unwrap().clips.clone();
        assert!(
            matches!(&clips[..], [clip] if matches!(clip.source, Source::Sound(_))),
            "{clips:?}"
        );
        assert!(tab.desk().selected.contains(&clips[0].id));
        assert!(tab.there("Arm Sound 1") && tab.there("Record"));
        assert!(!tab.h.state().timeline_head(tab.node).playing);
        // Once more it is what clears the selection.
        tab.press(Key::Escape);
        assert!(tab.desk().selected.is_empty());
    }
}

/// Closing the window while a take runs keeps the take: it is on its row when the question about unsaved
/// work is asked.
#[test]
fn closing_the_window_keeps_the_take() {
    let mut tab = Tab::new("close");
    let timeline = tab.node;
    let from = supersilvia::command::RowSource::Port(PortRef::new(tab.out, "leftOut"));
    let row = ONE;
    let feed = Command::RowInput {
        timeline,
        row,
        from,
    };
    tab.h.state_mut().apply(feed).unwrap();
    tab.h.run_steps(2);
    tab.click_on("Arm Sound 1");
    tab.press(Key::R);
    tab.until("some of it is there", |tab| {
        let snapshot = tab.h.state().snapshot();
        let roll = snapshot.roll.as_ref();
        roll.is_some_and(|roll| roll.waves[0].1.lock().unwrap().peaks.len() > 30)
    });
    let input = tab.h.input_mut();
    let window = input.viewports.entry(ViewportId::ROOT).or_default();
    window.events.push(ViewportEvent::Close);
    tab.h.step();
    let commands = &tab.h.output().viewport_output[&ViewportId::ROOT].commands;
    assert!(commands.contains(&ViewportCommand::CancelClose));
    tab.until("the take lands", |tab| !tab.h.state().taking());
    assert_eq!(tab.timeline().row(ONE).unwrap().clips.len(), 1);
    tab.h.run_steps(3);
    assert!(tab.there("Cancel"), "it asks about what is not saved");
}

/// How much earlier what is played live goes is a number of the timeline's, in its panel.
#[test]
fn the_panel_has_the_recording_delay() {
    let mut tab = Tab::new("late");
    let at = tab.h.get_by_label_contains("recording delay ").rect();
    tab.click(at.center());
    tab.typed("35");
    tab.press(Key::Enter);
    assert_eq!(tab.timeline().late, 35.0);
}
