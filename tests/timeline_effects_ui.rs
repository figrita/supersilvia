// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: effects put on a timeline's clips by hand, from the menus and the panel, and turned and
//! taken off there, without leaving the timeline.

mod common;

use common::picture_on;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use supersilvia::graph::{ControlValue, NodeId, WorkspaceId, WorkspaceKind};
use supersilvia::nodes::{self, effects::Chain};
use supersilvia::render::adapter;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::words::Words;
use supersilvia::timeline::{Clip, ClipId, RowId, Source, Timeline};
use supersilvia::ui::canvas::Layouts;
use supersilvia::ui::timeline::On;
use supersilvia::{App, Command};

/// The one device this process draws its snapshots on: see `tests/ui.rs`.
fn renderer() -> egui_kittest::LazyRenderer {
    static GPU: OnceLock<egui_wgpu::WgpuSetupExisting> = OnceLock::new();
    static SETUP: Mutex<()> = Mutex::new(());
    egui_kittest::LazyRenderer::new(|| {
        let _held = SETUP.lock().unwrap_or_else(PoisonError::into_inner);
        let gpu = GPU.get_or_init(|| {
            let mut setup = egui_kittest::wgpu::default_wgpu_setup();
            if let egui_wgpu::WgpuSetup::CreateNew(new) = &mut setup {
                new.instance_descriptor.backends = adapter::BACKENDS;
                new.native_adapter_selector = Some(Arc::new(|adapters, _surface| {
                    adapter::pick(adapters, &adapter::Asked::integrated())
                }));
            }
            let options = egui_wgpu::RendererOptions::PREDICTABLE;
            let state = egui_kittest::wgpu::create_render_state(setup, options);
            egui_wgpu::WgpuSetupExisting {
                instance: state.instance.clone(),
                adapter: state.adapter.clone(),
                device: state.device.clone(),
                queue: state.queue.clone(),
            }
        });
        let setup = egui_wgpu::WgpuSetup::Existing(gpu.clone());
        egui_kittest::wgpu::WgpuTestRenderer::from_setup(setup)
    })
}

const PICTURES: RowId = RowId(1);

/// The app with a timeline in front: some words, and as many more after them, on one row.
struct Tab<'a> {
    h: Harness<'a, App>,
    node: NodeId,
    on: WorkspaceId,
}

impl Tab<'_> {
    fn new() -> Self {
        let mut h = Harness::builder()
            .renderer(renderer())
            .with_size(vec2(1400.0, 2000.0))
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
        let words = |id, says, start| {
            let source = Source::Text(Words::new(says));
            let clip = Clip::new(ClipId(id), source, start, 90);
            Change::Put {
                row: PICTURES,
                clip,
            }
        };
        let changes = vec![words(10, "Evening", 0), words(11, "Sea", 90)];
        let edit = Edit::new("Add clips", changes);
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.end_gesture();
        let mut tab = Self { h, node, on };
        tab.h.run_steps(3);
        tab.select(&[10]);
        tab
    }

    fn timeline(&self) -> &Timeline {
        let node = self.h.state().graph().get(self.node).unwrap();
        node.timeline().unwrap()
    }

    fn through(&self, id: u32) -> Option<NodeId> {
        self.timeline().clip(ClipId(id)).unwrap().through
    }

    /// The effects on a clip, in picture order.
    fn effects(&self, id: u32) -> Vec<(&'static str, NodeId)> {
        let graph = self.h.state().graph();
        let Some(output) = self.through(id) else {
            return Vec::new();
        };
        let effects = Chain::of(graph, output).effects.into_iter();
        effects
            .map(|n| (graph.get(n).unwrap().def.slug, n))
            .collect()
    }

    fn slugs(&self, id: u32) -> Vec<&'static str> {
        self.effects(id).into_iter().map(|e| e.0).collect()
    }

    fn select(&mut self, clips: &[u32]) {
        let clips = clips.iter().map(|id| ClipId(*id)).collect();
        let node = self.node;
        self.h.state_mut().desk_mut(node).selected = clips;
        self.h.run_steps(2);
    }

    fn put(&mut self, clip: Clip) {
        let row = PICTURES;
        let edit = Edit::new("Add clips", vec![Change::Put { row, clip }]);
        let node = self.node;
        let app = self.h.state_mut();
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.end_gesture();
        self.h.run_steps(2);
        self.click("Fit the whole timeline");
    }

    fn steps(&self) -> usize {
        self.h.state().undo_len()
    }

    fn spaces(&self) -> usize {
        self.h.state().graph().workspaces().len()
    }

    /// Whether something has this in its name.
    fn says(&self, words: &str) -> bool {
        self.h.query_all_by_label_contains(words).next().is_some()
    }

    fn there(&self, name: &str) -> bool {
        self.h.query_by_label(name).is_some()
    }

    fn rect(&self, name: &str) -> Rect {
        self.h.get_by_label(name).rect()
    }

    /// Where what has this in its name is.
    fn rect_of(&self, name: &str) -> Rect {
        self.h.get_by_label_contains(name).rect()
    }

    /// The middle of a clip on its row, or of a number.
    fn clip_at(&self, name: &str) -> Pos2 {
        self.rect_of(name).center()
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

    fn click(&mut self, name: &str) {
        let at = self.rect(name).center();
        self.press(at, PointerButton::Primary);
    }

    fn type_text(&mut self, text: &str) {
        self.h.input_mut().events.push(Event::Text(text.to_owned()));
        self.h.run_steps(2);
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    /// Ask for an effect with the panel's button, and find it by typing.
    fn add(&mut self, words: &str) {
        self.click("add an effect");
        self.type_text(words);
        self.key(Key::Enter);
    }

    /// Open the patch of the first clip, from its menu.
    fn open_patch(&mut self) {
        let clip = self.clip_at("Picture 1, 00:00:00");
        self.choose(clip, "Open its patch");
    }

    /// Every node of the workspace in front is on its canvas, and on no other node.
    fn all_in_sight(&self) {
        let app = self.h.state();
        let mut layouts = Layouts::default();
        layouts.lay_out(app.graph(), app.active_workspace().unwrap());
        let view = app.canvas_transform();
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(app.canvas_width(), app.canvas_height()));
        let nodes: Vec<Rect> = layouts.iter().map(|l| l.rect).collect();
        for (i, node) in nodes.iter().enumerate() {
            let seen = view.to_screen_rect(Pos2::ZERO, *node);
            assert!(canvas.contains_rect(seen), "{seen:?} is off {canvas:?}");
            assert!(nodes[i + 1..].iter().all(|other| !other.intersects(*node)));
        }
    }

    fn undo(&mut self) {
        assert!(self.h.state_mut().undo());
        self.h.run_steps(3);
    }

    /// Type a number into the control whose name has this in it.
    fn set(&mut self, name: &str, text: &str) {
        let at = self.clip_at(name);
        self.press(at, PointerButton::Primary);
        self.type_text(text);
        self.key(Key::Enter);
    }

    /// The menu of what is under `at`, and this entry of it.
    fn choose(&mut self, at: Pos2, entry: &str) {
        self.press(at, PointerButton::Secondary);
        self.click(entry);
    }

    /// Wait for the pictures on the tiles of the looks, which are made on a worker.
    fn pictures_of_looks(&mut self) {
        for _ in 0..2000 {
            self.h.run_steps(1);
            if supersilvia::widgets::looks::sheet(&self.h.ctx).is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("never made");
    }

    /// The kinds the open search offers, from the top.
    fn offered(&self) -> Vec<String> {
        let offered = self.h.query_all_by_label_contains("add ");
        let rows = offered.filter_map(|n| {
            let name = n.accesskit_node().label()?;
            let kind = name.strip_prefix("add ")?;
            nodes::find(kind)?;
            Some((n.rect().min.y, kind.to_owned()))
        });
        let mut rows: Vec<_> = rows.collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|row| row.1).collect()
    }

    /// The panel from this heading of it down to that one, as a picture.
    fn snapshot(&mut self, from: &str, to: &str, name: &str) {
        let (from, to) = (self.rect(from), self.rect(to));
        self.h.input_mut().events.push(Event::PointerGone);
        self.h.run_steps(4);
        let image = self.h.render().expect("a renderer");
        // As large wherever it begins between two pixels.
        let wide = from.max.x.max(to.max.x) - from.min.x;
        let size = vec2(wide, to.min.y - from.min.y).round();
        let part = Rect::from_min_size(from.min.round(), size);
        let part = egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            &image,
        )
        .region(&part, None);
        let size = part.size.map(|side| side as u32);
        let part = image::RgbaImage::from_raw(size[0], size[1], part.as_raw().to_vec());
        egui_kittest::image_snapshot(&part.unwrap(), name);
    }
}

const WORDS: &str = "Evening, Picture 1";

/// **From the menu, by typing, without leaving the timeline**: the clip has it, and says so, and
/// the panel has its rows. One undo takes back all of it.
#[test]
fn an_effect_is_put_on_from_a_clips_menu() {
    let mut tab = Tab::new();
    let (steps, spaces) = (tab.steps(), tab.spaces());
    let clip = tab.clip_at(WORDS);
    tab.choose(clip, "Add an effect…");
    tab.type_text("vign");
    tab.key(Key::Enter);
    assert_eq!(tab.slugs(10), ["vignette"]);
    assert_eq!((tab.steps(), tab.spaces()), (steps + 1, spaces + 1));
    assert_eq!(tab.h.state().active_workspace(), Some(tab.on));
    let (_, id) = tab.effects(10)[0];
    assert!(tab.there(&format!("effect vignette{id}")));
    assert!(tab.says("Evening · Vignette, Picture 1"));

    tab.undo();
    assert_eq!((tab.through(10), tab.spaces()), (None, spaces));
    assert!(tab.says(WORDS) && !tab.there(&format!("effect vignette{id}")));
}

/// Only what can be one is found, and `Escape` leaves everything as it was, the selection too.
#[test]
fn the_search_holds_effects_and_is_put_away() {
    let mut tab = Tab::new();
    let steps = tab.steps();
    tab.click("add an effect");
    tab.type_text("checkerboard");
    assert!(!tab.there("add checkerboard"));
    tab.key(Key::Enter);
    assert_eq!((tab.through(10), tab.steps()), (None, steps));
    tab.key(Key::Escape);
    tab.click("add an effect");
    tab.type_text("blur");
    assert!(tab.there("add blur"));
    tab.key(Key::Escape);
    assert!(!tab.there("add blur"), "the search is gone");
    let node = tab.node;
    let selected = &tab.h.state_mut().desk_mut(node).selected;
    assert_eq!(*selected, [ClipId(10)].into());
    assert_eq!(tab.steps(), steps);
}

/// The list of effects starts with the color looks, which "filter" finds before anything else.
#[test]
fn the_colors_are_the_first_effects_offered() {
    let mut tab = Tab::new();
    let first = |tab: &Tab<'_>| tab.offered().into_iter().next();
    tab.click("add an effect");
    assert_eq!(tab.offered()[..2], ["lut", "coloradjust"]);
    assert!(tab.there("add bloom"), "the rest are under it, by name");
    for word in ["filter", "Look", "lut", "vintage"] {
        tab.type_text(word);
        assert_eq!(first(&tab).as_deref(), Some("lut"), "{word}");
        tab.key(Key::Escape);
        tab.click("add an effect");
    }
    for word in ["brightness", "correction", "white balance"] {
        tab.type_text(word);
        assert_eq!(first(&tab).as_deref(), Some("coloradjust"), "{word}");
        tab.key(Key::Escape);
        tab.click("add an effect");
    }
}

/// Color Adjust has its numbers under two headings in the panel as on a canvas, and each folds
/// its own.
#[test]
fn a_color_adjust_folds_its_light_and_its_color() {
    let mut tab = Tab::new();
    tab.add("coloradjust");
    let [("coloradjust", id)] = tab.effects(10)[..] else {
        panic!("{:?}", tab.effects(10));
    };
    let name = |key: &str| format!("coloradjust{id}.{key}");
    let there = |tab: &Tab<'_>| {
        ["exposure ", "blacks ", "temperature "]
            .map(|key| tab.h.query_by_label_contains(&name(key)).is_some())
    };
    assert_eq!(there(&tab), [true; 3]);
    tab.set(&name("exposure "), "1.5");
    let node = tab.h.state().graph().get(id).unwrap();
    assert_eq!(node.controls["exposure"], ControlValue::Float(1.5));
    tab.click(&name("light"));
    assert_eq!(there(&tab), [false, false, true]);
    tab.click(&name("color"));
    assert_eq!(there(&tab), [false; 3]);
    tab.click(&name("light"));
    assert_eq!(there(&tab), [true, true, false]);
}

/// A Mask is found by its name and by what its shapes are called, and is shaped where it is put on.
#[test]
fn a_mask_is_found_and_shaped_in_the_panel() {
    let mut tab = Tab::new();
    for word in ["oval", "heart", "spotlight", "mask"] {
        tab.click("add an effect");
        tab.type_text(word);
        assert_eq!(
            tab.offered().first().map(String::as_str),
            Some("mask"),
            "{word}"
        );
        tab.key(Key::Escape);
    }
    tab.add("mask");
    let [("mask", id)] = tab.effects(10)[..] else {
        panic!("{:?}", tab.effects(10));
    };
    let steps = tab.steps();
    tab.click(&format!("mask{id}.shape Circle"));
    tab.click("Heart");
    tab.click(&format!("mask{id}.invert"));
    tab.set(&format!("mask{id}.feather "), "0.5");
    let node = tab.h.state().graph().get(id).unwrap();
    assert_eq!(
        (node.option("shape"), node.option("invert")),
        ("heart", "on")
    );
    assert_eq!(node.controls["feather"], ControlValue::Float(0.5));
    assert_eq!(tab.steps(), steps + 3);
}

/// A new mask has the handles on the picture, and a clip with none has its own: Handles offers what
/// the clip chosen has.
#[test]
fn a_new_mask_has_the_handles() {
    let mut tab = Tab::new();
    assert!(!tab.there("handles Mask") && !tab.there("mask feather"));
    tab.add("mask");
    tab.h.run_steps(3);
    assert!(tab.there("mask feather") && !tab.there("scale top left"));
    tab.click("handles Move");
    assert!(!tab.there("mask feather") && tab.there("handles Mask"));
    tab.click("handles Mask");
    assert!(tab.there("mask feather"));
    tab.click(&format!("remove mask{}", tab.effects(10)[0].1));
    assert!(!tab.there("handles Mask") && !tab.there("mask feather"));
}

/// The panel's effects are the patch's own nodes: in picture order, each turned there and taken
/// off there, one step each.
#[test]
fn effects_are_stacked_turned_and_taken_off_in_the_panel() {
    let mut tab = Tab::new();
    tab.add("blur");
    tab.add("vignette");
    assert_eq!(tab.slugs(10), ["blur", "vignette"]);
    let ids: Vec<NodeId> = tab.effects(10).into_iter().map(|e| e.1).collect();
    let (blur, vignette) = (ids[0], ids[1]);
    let bars = [
        format!("effect blur{blur}"),
        format!("effect vignette{vignette}"),
    ];
    assert!(tab.rect(&bars[0]).max.y < tab.rect(&bars[1]).min.y);
    assert!(tab.says("Evening · Blur, Vignette, Picture 1"));

    let steps = tab.steps();
    tab.set(&format!("blur{blur}.blurX "), "12");
    let control = |tab: &Tab<'_>, id, key| {
        let node = tab.h.state().graph().get(id).unwrap();
        node.controls.get(key).copied()
    };
    assert_eq!(
        control(&tab, blur, "blurX"),
        Some(ControlValue::Float(12.0))
    );
    assert_eq!(tab.steps(), steps + 1);

    // A menu of one of them while another is under it.
    tab.click(&format!("blur{blur}.size 3x3 (9)"));
    tab.click("7x7 (49)");
    let node = tab.h.state().graph().get(blur).unwrap();
    assert_eq!(node.option("size"), "7x7");

    let steps = tab.steps();
    tab.click(&format!("remove blur{blur}"));
    assert_eq!((tab.slugs(10), tab.steps()), (vec!["vignette"], steps + 1));
    assert!(tab.says("Evening · Vignette, Picture 1") && !tab.there(&bars[0]));
    tab.undo();
    assert_eq!(tab.slugs(10), ["blur", "vignette"]);
    assert_eq!(
        control(&tab, blur, "blurX"),
        Some(ControlValue::Float(12.0))
    );
}

/// **An effect put on from the menu has its rows in sight**, in a panel too short for all there is
/// of the clip: its heading at the top, or where it stands at the end of the panel.
#[test]
fn a_new_effect_is_where_it_can_be_turned() {
    let mut tab = Tab::new();
    tab.h.set_size(vec2(1600.0, 1000.0));
    tab.h.run_steps(2);
    let rows = [
        ("kaleidoscope", ["segments", "centerY"]),
        ("bloom", ["threshold", "intensity"]),
        ("camcordercrt", ["curvature", "scanlines"]),
    ];
    for (slug, rows) in rows {
        let clip = tab.clip_at("Picture 1, 00:00:00");
        tab.choose(clip, "Add an effect…");
        tab.type_text(nodes::label_of(slug));
        tab.key(Key::Enter);
        tab.h.run_steps(20);
        let (_, id) = *tab.effects(10).last().unwrap();
        let bar = tab.rect(&format!("effect {slug}{id}"));
        let panel = tab.rect("timeline picture").y_range();
        assert!(
            panel.min < bar.min.y && bar.max.y < panel.max,
            "{slug}: {bar:?}"
        );
        for row in rows {
            assert!(tab.says(&format!("{slug}{id}.{row} ")), "{slug}'s {row}");
        }
    }
}

/// Folding one puts its rows away and leaves the others', and is no edit.
#[test]
fn an_effect_folds() {
    let mut tab = Tab::new();
    tab.add("blur");
    tab.add("vignette");
    let ids: Vec<NodeId> = tab.effects(10).into_iter().map(|e| e.1).collect();
    let steps = tab.steps();
    let rows = |tab: &Tab<'_>| {
        let blur = tab.says(&format!("blur{}.blurX ", ids[0]));
        (blur, tab.says(&format!("vignette{}.radius ", ids[1])))
    };
    assert_eq!(rows(&tab), (true, true));
    tab.click(&format!("effect blur{}", ids[0]));
    assert_eq!((rows(&tab), tab.steps()), ((false, true), steps));
    tab.click(&format!("effect blur{}", ids[0]));
    assert_eq!(rows(&tab), (true, true));
}

/// A Color Look is an effect as any is: its look is chosen in the panel by its picture, or from a
/// file, each in one step, and the two are kept beside each other.
#[test]
fn a_color_look_is_chosen_by_its_picture_in_the_panel() {
    let mut tab = Tab::new();
    tab.add("lut");
    let [("lut", look)] = tab.effects(10)[..] else {
        panic!("{:?}", tab.effects(10));
    };
    assert!(tab.says(&format!("lut{look}.amount ")));
    let has = |tab: &Tab<'_>, value: &str, file: &str| {
        let node = tab.h.state().graph().get(look).unwrap();
        assert_eq!((node.option("look"), node.option("file")), (value, file));
    };
    has(&tab, "warm", "");
    let tile = |name: &str| format!("lut{look}.look {name}");
    let steps = tab.steps();
    tab.click(&tile("Noir"));
    has(&tab, "noir", "");
    tab.click(&tile("Noir"));
    assert_eq!(tab.steps(), steps + 1, "the one in use is no edit");

    tab.pictures_of_looks();
    let bar = format!("effect lut{look}");
    tab.snapshot(&bar, "add an effect", "color_look_in_the_panel");

    // The file's tile asks for one where there is none, and is the look once there is.
    let path = std::env::temp_dir().join(format!("ssv-effect-{}.cube", std::process::id()));
    std::fs::write(&path, "LUT_1D_SIZE 2\n1 1 1\n0 0 0\n").unwrap();
    let app = tab.h.state_mut();
    app.answer_file_dialogs(Some(path.clone()));
    tab.click(&tile("File"));
    tab.h.run_steps(4);
    let file = format!("assets/{}", path.file_name().unwrap().to_str().unwrap());
    has(&tab, "file", &file);
    assert_eq!(tab.steps(), steps + 2);
    tab.click(&tile("Night"));
    has(&tab, "night", &file);
    tab.click(&tile("File"));
    has(&tab, "file", &file);
    assert_eq!(tab.steps(), steps + 4);
    std::fs::remove_file(path).unwrap();
}

/// Clips of one patch show its effects together, and those of two only what adds one.
#[test]
fn several_clips_show_the_effects_of_the_patch_they_share() {
    let mut tab = Tab::new();
    tab.select(&[10, 11]);
    tab.add("blur");
    let (_, blur) = tab.effects(10)[0];
    assert_eq!(tab.through(10), tab.through(11));
    assert!(tab.there(&format!("effect blur{blur}")) && tab.there("open the patch"));

    tab.undo();
    tab.select(&[10]);
    tab.add("blur");
    tab.select(&[10, 11]);
    let (_, blur) = tab.effects(10)[0];
    assert!(!tab.there(&format!("effect blur{blur}")) && !tab.there("open the patch"));
    tab.add("vignette");
    assert_eq!(
        (tab.slugs(10), tab.slugs(11)),
        (vec!["blur", "vignette"], vec!["vignette"])
    );
}

#[test]
fn the_patch_is_opened_from_the_panel() {
    let mut tab = Tab::new();
    assert!(!tab.there("open the patch"), "there is none yet");
    tab.add("blur");
    let output = tab.h.state().graph().get(tab.through(10).unwrap()).unwrap();
    let patch = output.workspaces.first().copied();
    tab.click("open the patch");
    assert_eq!(tab.h.state().active_workspace(), patch);
}

/// **A patch nobody has looked at opens with all of it in sight**, on a canvas with a panel either
/// side of it, however many effects were put on it from the timeline, and with none on another. So
/// it does again where it has outgrown the view it was left at, and otherwise it is as it was left.
#[test]
fn a_patch_opens_with_all_of_it_in_sight() {
    for (effects, off) in [(1, None), (3, None), (3, Some(1)), (7, Some(3))] {
        let mut tab = Tab::new();
        tab.h.set_size(vec2(1600.0, 1000.0));
        // The timeline has its own answer to whether that panel is out.
        let (on, app) = (tab.on, tab.h.state_mut());
        let first = app.graph().default_workspace();
        app.open_workspace(first);
        app.fold_main_input(false);
        app.open_workspace(on);
        let node = tab.node;
        let put = |tab: &mut Tab<'_>, slug| {
            let on = On::Clips([ClipId(10)].into());
            tab.h.state_mut().add_effect(node, slug, on);
            tab.h.run_steps(2);
        };
        let slugs = [
            "kaleidoscope",
            "bloom",
            "vignette",
            "blur",
            "camcordercrt",
            "invert",
            "contrast",
        ];
        for slug in &slugs[..effects] {
            put(&mut tab, slug);
        }
        if let Some(off) = off {
            let (_, id) = tab.effects(10)[off];
            tab.h.state_mut().apply(Command::RemoveEffect(id)).unwrap();
        }
        tab.open_patch();
        assert_ne!(tab.h.state().active_workspace(), Some(tab.on));
        assert!(tab.there("Hide Main Mixer"));
        assert!(tab.there("Hide Main Input"));
        tab.all_in_sight();

        // Back on the timeline and grown out of what was seen of it.
        let left = tab.h.state().canvas_transform();
        tab.h.state_mut().open_workspace(on);
        tab.h.run_steps(2);
        tab.open_patch();
        assert_eq!(tab.h.state().canvas_transform(), left);
        tab.h.state_mut().open_workspace(on);
        for slug in ["invert", "kaleidoscope", "bloom"] {
            put(&mut tab, slug);
        }
        tab.open_patch();
        tab.all_in_sight();
    }
}

/// A clip that is a patch has the way into it, and no effects of its own.
#[test]
fn a_clip_that_is_a_patch_has_no_effects() {
    let mut tab = Tab::new();
    let app = tab.h.state_mut();
    let first = app.graph().default_workspace();
    let patch = picture_on(app, first);
    tab.put(Clip::new(ClipId(12), Source::Output(patch), 200, 90));
    tab.select(&[12]);
    assert!(!tab.there("section Effects"));
    let clip = tab.clip_at("Workspace 1, Picture 1");
    tab.press(clip, PointerButton::Secondary);
    assert!(tab.there("Open patch") && !tab.there("Add an effect…"));
}

/// **An effect on what is below is a clip in front of it**, chosen once it is there, called what is
/// in it, and stacked on as any other.
#[test]
fn an_effect_goes_over_what_is_below() {
    let mut tab = Tab::new();
    tab.put(Clip::new(
        ClipId(12),
        Source::Text(Words::new("End")),
        300,
        60,
    ));
    let steps = tab.steps();
    let (sea, end) = (tab.rect_of("Sea, Picture 1"), tab.rect_of("End, Picture 1"));
    let between = Pos2::new(f32::midpoint(sea.max.x, end.min.x), sea.center().y);
    tab.choose(between, "Add an effect to what is below…");
    tab.type_text("blur");
    tab.key(Key::Enter);
    assert_eq!(tab.steps(), steps + 1);
    let front = &tab.timeline().rows[0];
    assert_eq!((front.clips.len(), tab.timeline().rows.len()), (1, 3));
    let made = front.clips[0].clone();
    // From the middle of the gap, for five seconds.
    assert!((235..=245).contains(&made.start), "{}", made.start);
    assert_eq!(made.length, 150);
    let node = tab.node;
    let selected = &tab.h.state_mut().desk_mut(node).selected;
    assert_eq!(*selected, [made.id].into());
    assert!(tab.says("Blur, Picture 2") && tab.there("section Effects"));

    tab.add("vignette");
    assert!(tab.says("Blur, Vignette, Picture 2"));
    let graph = tab.h.state().graph();
    assert_eq!(
        Chain::of(graph, made.source.output().unwrap())
            .effects
            .len(),
        2
    );
    assert_eq!(tab.timeline().rows[0].clips.len(), 1);

    tab.undo();
    tab.undo();
    assert_eq!(tab.timeline().rows.len(), 2);
}

/// A patch with nothing in it adds nothing to a clip's name, and a third effect is counted.
#[test]
fn a_clip_is_named_after_what_is_on_it() {
    let mut tab = Tab::new();
    let node = tab.node;
    tab.h.state_mut().make_patch_of(node, ClipId(10));
    let on = tab.on;
    tab.h.state_mut().open_workspace(on);
    tab.h.run_steps(3);
    assert!(
        tab.says("Evening, Picture 1"),
        "its patch is called Evening too"
    );
    for (words, said) in [
        ("blur", "Evening · Blur, Picture 1"),
        ("vignette", "Evening · Blur, Vignette, Picture 1"),
        ("invert", "Evening · Blur, Vignette, Invert, Picture 1"),
    ] {
        tab.add(words);
        assert!(tab.says(said), "{said}");
    }
}

#[test]
fn the_effects_look_like_this() {
    let mut tab = Tab::new();
    tab.add("blur");
    tab.add("camcorder");
    tab.add("invert");
    tab.add("vignette");
    let (_, crt) = tab.effects(10)[1];
    tab.click(&format!("effect camcordercrt{crt}"));
    // What sets the words is over them and no part of this.
    tab.click("section Text");
    tab.snapshot("section Look", "section Time", "timeline_effects");
}
