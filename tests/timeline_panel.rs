// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: the timeline tab's picture with its handles, the panel beside it, Export, the line
//! between the picture and the rows, and the Main Mixer's own fold there.
//!
//! The places expected are worked out from the frame's rect on screen and the project's own
//! coordinates, the frame being 2 tall, and never from what the handles say of themselves.

mod common;

use common::{add_on, connect, picture_on};
use eframe::egui::{self, Pos2, Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use supersilvia::graph::{ControlValue, NodeId, PortRef, WorkspaceKind};
use supersilvia::mixer::Method;
use supersilvia::project::Active;
use supersilvia::render::adapter;
use supersilvia::timeline::curve::{Curve, Ease};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::ways::{Crossing, Enter, Way};
use supersilvia::timeline::words::{Align, Ink, Look, Style, Words};
use supersilvia::timeline::{Clip, ClipId, Fit, Fps, Knob, RowId, Source, Timeline};
use supersilvia::transport::Command as Transport;
use supersilvia::ui::theme::Theme;
use supersilvia::{App, Command};

/// The one device every snapshot here is drawn by: see `tests/ui.rs`.
fn shared_gpu() -> egui_wgpu::WgpuSetup {
    static GPU: OnceLock<egui_wgpu::WgpuSetupExisting> = OnceLock::new();
    let made = GPU.get_or_init(|| {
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
    egui_wgpu::WgpuSetup::Existing(made.clone())
}

fn renderer() -> egui_kittest::LazyRenderer {
    static SETUP: Mutex<()> = Mutex::new(());
    egui_kittest::LazyRenderer::new(|| {
        let _held = SETUP.lock().unwrap_or_else(PoisonError::into_inner);
        egui_kittest::wgpu::WgpuTestRenderer::from_setup(shared_gpu())
    })
}

/// A timeline tab in front, over a patch whose Output is a clip's source.
struct Tab<'a> {
    h: Harness<'a, App>,
    node: NodeId,
    patch: NodeId,
    held: egui::Modifiers,
}

const ROW: RowId = RowId(1);
const SOUNDS: RowId = RowId(2);

impl Tab<'_> {
    fn new() -> Self {
        Self::in_theme(None)
    }

    fn in_theme(theme: Option<Theme>) -> Self {
        Self::on_a_screen(theme, 1.0)
    }

    /// Of this many pixels to a point.
    fn on_a_screen(theme: Option<Theme>, fine: f32) -> Self {
        let mut h = Harness::builder()
            .with_pixels_per_point(fine)
            .renderer(renderer())
            .with_size(vec2(1400.0, 1000.0))
            .build_eframe(move |cc| {
                supersilvia::video::ndi::pretend_missing(true);
                supersilvia::platform::syphon::pretend_unavailable(true);
                let works = supersilvia::video::hardware::StandIn::Works;
                supersilvia::video::hardware::pretend(Some(works));
                let mut store = supersilvia::preferences::Store::in_memory();
                if let Some(theme) = theme {
                    store.set_theme(theme);
                }
                App::new(cc, store)
            });
        h.step();
        let app = h.state_mut();
        let first = app.graph().default_workspace();
        let patch = picture_on(app, first);
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().expect("a new tab shows");
        let (node, _) = app.graph().timeline_on(on).expect("born holding one");
        app.end_gesture();
        app.fold_main_input(true);
        let held = egui::Modifiers::NONE;
        let mut tab = Self {
            h,
            node,
            patch,
            held,
        };
        tab.size_patch(1280, 720);
        tab.h.run_steps(2);
        tab
    }

    /// Tall enough for every row a video has.
    fn tall(&mut self) {
        self.h.set_size(vec2(1400.0, 1200.0));
        self.h.run_steps(2);
    }

    /// Click what is in the panel by this name, wherever it is scrolled to.
    fn pick(&mut self, name: &str) {
        self.h.get_by_label(name).scroll_to_me();
        self.h.run_steps(8);
        self.h.get_by_label(name).click();
        self.h.run_steps(2);
    }

    /// Open what sets the letters one thing at a time, or fold it.
    fn letters(&mut self) {
        self.pick("section Letters");
    }

    /// The patch's own picture, which is its clip's.
    fn size_patch(&mut self, w: u32, h: u32) {
        let set = Command::SetOption {
            node: self.patch,
            key: "resolution",
            value: format!("{w}x{h}"),
        };
        self.h.state_mut().apply(set).unwrap();
    }

    fn timeline(&self) -> &Arc<Timeline> {
        let node = self.h.state().graph().get(self.node).unwrap();
        node.timeline().expect("a timeline")
    }

    fn clip(&self, id: u32) -> &Clip {
        self.timeline().clip(ClipId(id)).expect("the clip")
    }

    fn knob(&self, id: u32, knob: Knob) -> f32 {
        let clip = self.clip(id);
        clip.knob(knob, clip.start)
    }

    fn edit(&mut self, changes: Vec<Change>) {
        let edit = Edit::new("Add clips", changes);
        let node = self.node;
        let app = self.h.state_mut();
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.end_gesture();
        self.h.run_steps(2);
    }

    /// The patch as clip `id`, over the first `length` frames from `start`.
    fn patch_clip(&self, id: u32, start: i64, length: i64) -> Clip {
        Clip::new(ClipId(id), Source::Output(self.patch), start, length)
    }

    fn put(&mut self, clip: Clip) {
        self.edit(vec![Change::Put { row: ROW, clip }]);
    }

    /// The playhead, a stopped one, at this many seconds.
    fn seek(&mut self, seconds: f64) {
        let node = self.node;
        let to = Transport::Seek(seconds);
        self.h.state_mut().timeline_transport(node, to);
        self.h.run_steps(3);
    }

    /// Export…, as the rows' bar asks for it.
    fn export(&mut self) {
        let node = self.node;
        self.h.state_mut().desk_mut(node).exporting = true;
        self.h.run_steps(2);
    }

    fn select(&mut self, clips: &[u32]) {
        let node = self.node;
        let clips = clips.iter().map(|id| ClipId(*id));
        self.h.state_mut().desk_mut(node).selected = clips.collect();
        self.h.run_steps(2);
    }

    fn rect(&self, name: &str) -> Rect {
        self.h.get_by_label(name).rect()
    }

    /// Where the frame is on screen: 16:9, in the middle of the picture's part of the tab, 12
    /// points from its sides and 20 from its foot.
    fn frame(&self) -> Rect {
        let area = self.rect("timeline picture");
        let room = Rect::from_min_max(
            area.min + vec2(12.0, 12.0),
            pos2(area.max.x - 12.0, area.max.y - 20.0),
        );
        let (w, h) = self.timeline().frame;
        let aspect = w as f32 / h as f32;
        let wide = room.width().min(room.height() * aspect);
        Rect::from_center_size(room.center(), vec2(wide, wide / aspect))
    }

    fn button(&mut self, at: Pos2, pressed: bool) {
        let modifiers = self.held;
        self.h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        });
    }

    fn secondary(&mut self, at: Pos2) {
        self.move_to(at);
        for pressed in [true, false] {
            let press = egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: self.held,
            };
            self.h.input_mut().events.push(press);
        }
        self.h.run_steps(3);
    }

    fn move_to(&mut self, at: Pos2) {
        let moved = egui::Event::PointerMoved(at);
        self.h.input_mut().events.push(moved);
    }

    fn click(&mut self, at: Pos2) {
        self.move_to(at);
        self.button(at, true);
        self.h.step();
        self.button(at, false);
        self.h.run_steps(2);
    }

    /// Take hold at `from`, go by way of each of `to`, and let go there.
    fn drag(&mut self, from: Pos2, to: &[Pos2]) {
        self.hold(from, to);
        self.button(*to.last().unwrap(), false);
        self.h.run_steps(2);
    }

    fn hold(&mut self, from: Pos2, to: &[Pos2]) {
        self.move_to(from);
        self.h.step();
        self.button(from, true);
        self.h.step();
        for at in to {
            self.move_to(*at);
            self.h.step();
        }
    }

    fn shift(&mut self, on: bool) {
        self.held = if on {
            egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::NONE
        };
        let event = egui::Event::ModifiersChanged(self.held);
        self.h.input_mut().events.push(event);
        self.h.step();
    }

    /// The picture and the panel beside it, without the rows and the window around them.
    fn snapshot(&mut self, name: &str) {
        let whole = self.h.render().expect("a renderer");
        let area = self.rect("timeline picture");
        let (x, y) = (area.min.x as u32, area.min.y as u32);
        let wide = self.rect("picture height").width() as u32;
        let part = image::imageops::crop_imm(&whole, x, y, wide, area.height() as u32);
        egui_kittest::image_snapshot(&part.to_image(), name);
    }

    fn key(&mut self, key: egui::Key) {
        self.h.key_press(key);
        self.h.run_steps(2);
    }
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.004, "{a} is not {b}");
}

fn at(a: Pos2, b: Pos2) {
    assert!((a - b).length() < 1.0, "{a:?} is not at {b:?}");
}

/// A tab with one clip on it, the frame's own shape, chosen.
fn chosen<'a>() -> Tab<'a> {
    let mut tab = Tab::new();
    let clip = tab.patch_clip(10, 0, 90);
    tab.put(clip);
    tab.select(&[10]);
    tab
}

#[test]
fn the_handles_stand_on_the_corners_of_the_picture() {
    let mut tab = chosen();
    let frame = tab.frame();
    at(tab.rect("scale top left").center(), frame.left_top());
    at(
        tab.rect("scale bottom right").center(),
        frame.right_bottom(),
    );

    // A square in a wide frame, fitted inside, is as tall as the frame.
    tab.size_patch(512, 512);
    tab.h.run_steps(2);
    let half = frame.height() / 2.0;
    let square = Rect::from_center_size(frame.center(), Vec2::splat(half * 2.0));
    at(tab.rect("scale top left").center(), square.left_top());
    at(
        tab.rect("scale bottom right").center(),
        square.right_bottom(),
    );

    // Moved half of its height right and a quarter up, at half size, a quarter turn round: the
    // top left corner has gone to the bottom left.
    let mut clip = tab.clip(10).clone();
    clip.set(Knob::X, 0.5);
    clip.set(Knob::Y, 0.25);
    clip.set(Knob::Scale, 0.5);
    clip.set(Knob::Turn, 0.25);
    tab.put(clip);
    let middle = frame.center() + vec2(half * 0.5, -half * 0.25);
    let corner = middle + vec2(-half, half) * 0.5;
    at(tab.rect("scale top left").center(), corner);
    // The turning handle is out from its top edge, which is its left now.
    at(
        tab.rect("turn").center(),
        middle - vec2(half * 0.5 + 22.0, 0.0),
    );
}

#[test]
fn a_picture_that_fills_the_frame_reaches_past_it() {
    let mut tab = chosen();
    tab.size_patch(512, 512);
    let mut clip = tab.clip(10).clone();
    clip.fit = Fit::Fill;
    clip.set(Knob::Scale, 0.5);
    tab.put(clip);
    // As wide as the frame, and as tall as that, at half size.
    let frame = tab.frame();
    let side = Vec2::splat(frame.width() * 0.25);
    at(tab.rect("scale top left").center(), frame.center() - side);
}

#[test]
fn dragging_the_picture_moves_it_in_one_step() {
    let mut tab = chosen();
    let steps = tab.h.state().undo_len();
    let frame = tab.frame();
    let unit = frame.height() / 2.0;
    let by = vec2(unit * 0.5, -unit * 0.25);
    tab.shift(true);
    let from = frame.center() + vec2(30.0, 20.0);
    tab.drag(from, &[from + by * 0.3, from + by * 0.8, from + by]);
    tab.shift(false);
    near(tab.knob(10, Knob::X), 0.5);
    near(tab.knob(10, Knob::Y), 0.25);
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    let name = tab.h.state().undo_name();
    assert_eq!(name.as_deref(), Some("Move picture"));
    assert!(tab.h.state_mut().undo());
    assert_eq!(tab.clip(10).knobs.len(), 0);
}

/// The middle catches on the frame's middle and the sides on its sides, and Shift lets go.
#[test]
fn a_picture_catches_on_the_frame() {
    let mut tab = chosen();
    let mut clip = tab.clip(10).clone();
    clip.set(Knob::Scale, 0.5);
    clip.set(Knob::X, 0.3);
    tab.put(clip);
    let frame = tab.frame();
    let unit = frame.height() / 2.0;
    let from = frame.center() + vec2(unit * 0.3, 0.0);
    // Four points short of where its right side meets the frame's: half the frame's width is
    // 16/9, and half the picture's is half of that.
    let meets = 16.0 / 9.0 / 2.0;
    let to = frame.center() + vec2(unit * meets - 4.0, 3.0);
    tab.drag(from, &[from + vec2(10.0, 0.0), to]);
    near(tab.knob(10, Knob::X), meets);
    assert_eq!(tab.knob(10, Knob::Y).to_bits(), 0.0_f32.to_bits());

    tab.shift(true);
    let from = frame.center() + vec2(unit * meets, 0.0);
    tab.drag(from, &[from + vec2(0.0, 10.0), from + vec2(0.0, 5.0)]);
    tab.shift(false);
    near(tab.knob(10, Knob::Y), -5.0 / unit);
}

#[test]
fn a_corner_scales_about_the_middle_and_catches_on_the_whole_of_it() {
    let mut tab = chosen();
    let steps = tab.h.state().undo_len();
    let frame = tab.frame();
    let arm = frame.size() / 2.0;
    let corner = frame.right_bottom();
    tab.drag(corner, &[corner - arm * 0.2, corner - arm * 0.5]);
    near(tab.knob(10, Knob::Scale), 0.5);
    assert_eq!(tab.h.state().undo_len(), steps + 1);

    let corner = frame.center() + arm * 0.5;
    at(tab.rect("scale bottom right").center(), corner);
    // Three points short of the frame's own corner.
    let short = arm * (1.0 - 3.0 / arm.length());
    tab.drag(corner, &[corner + arm * 0.1, frame.center() + short]);
    near(tab.knob(10, Knob::Scale), 1.0);
}

#[test]
fn the_stalk_turns_against_the_clock() {
    let mut tab = chosen();
    let mut clip = tab.clip(10).clone();
    clip.set(Knob::Scale, 0.5);
    tab.put(clip);
    let steps = tab.h.state().undo_len();
    let middle = tab.frame().center();
    let from = tab.rect("turn").center();
    let long = middle.y - from.y;
    at(from, middle - vec2(0.0, tab.frame().height() / 4.0 + 22.0));
    // Over the top to the left, a little short of level: it catches on the quarter.
    let around = |turns: f32| {
        let angle = turns * std::f32::consts::TAU;
        middle - vec2(angle.sin(), angle.cos()) * long
    };
    tab.drag(from, &[around(0.1), around(0.2), around(0.246)]);
    near(tab.knob(10, Knob::Turn), 0.25);
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    // And on round past the bottom, which is more of the same turn.
    let from = tab.rect("turn").center();
    tab.drag(from, &[around(0.4), around(0.55), around(0.7)]);
    near(tab.knob(10, Knob::Turn), 0.7);
}

#[test]
fn the_handles_cut_the_side_they_are_on() {
    let mut tab = chosen();
    let frame = tab.frame();
    tab.h.get_by_label("handles Crop").click();
    tab.h.run_steps(2);
    let side = tab.rect("crop left").center();
    at(side, frame.left_center());
    tab.shift(true);
    let by = vec2(frame.width() * 0.2, 0.0);
    tab.drag(side, &[side + by * 0.5, side + by]);
    near(tab.knob(10, Knob::Left), 0.2);
    // A corner cuts two: a tenth of the width off the right, and a quarter of the height.
    let corner = frame.right_bottom();
    let by = vec2(-frame.width() * 0.1, -frame.height() * 0.25);
    tab.drag(corner, &[corner + by * 0.5, corner + by]);
    near(tab.knob(10, Knob::Right), 0.1);
    near(tab.knob(10, Knob::Bottom), 0.25);
    tab.shift(false);

    // Mirrored, what is seen on the left is the picture's right.
    let mut clip = tab.clip(10).clone();
    clip.mirror = true;
    tab.put(clip);
    let side = tab.rect("crop left").center();
    near(side.x, frame.min.x + frame.width() * 0.1);
    tab.shift(true);
    let by = vec2(frame.width() * 0.1, 0.0);
    tab.drag(side, &[side + by * 0.5, side + by]);
    tab.shift(false);
    near(tab.knob(10, Knob::Right), 0.2);
    near(tab.knob(10, Knob::Left), 0.2);
}

/// The numbers a slide has to do with, in the order X, Y, and what is cut from the left, the right,
/// the top and the bottom.
fn slid(tab: &Tab<'_>) -> [f32; 6] {
    use Knob::{Bottom, Left, Right, Top, X, Y};
    [X, Y, Left, Right, Top, Bottom].map(|knob| tab.knob(10, knob))
}

fn all_near(is: [f32; 6], to: [f32; 6]) {
    let near = is.iter().zip(to).all(|(a, b)| (a - b).abs() < 0.004);
    assert!(near, "{is:?} is not {to:?}");
}

/// **A picture slides under its cut**, which stays where it is, as far as there is more of it: with
/// the handles cutting, a drag inside is that. The frame is 3.556 wide in the project's own
/// coordinates and 2 tall.
#[test]
fn a_cut_picture_slides_and_its_cut_stays() {
    let mut tab = chosen();
    let frame = tab.frame();
    let mut clip = tab.clip(10).clone();
    clip.set(Knob::Left, 0.3);
    clip.set(Knob::Right, 0.1);
    clip.set(Knob::Bottom, 0.25);
    tab.put(clip);
    tab.h.get_by_label("handles Crop").click();
    tab.h.run_steps(2);
    let steps = tab.h.state().undo_len();
    let edges =
        |tab: &Tab<'_>| ["crop top left", "crop bottom right"].map(|c| tab.rect(c).center());
    let there = edges(&tab);
    let from = frame.center();
    let by = |x: f32, y: f32| from + vec2(frame.width() * x, frame.height() * y);

    // A tenth of its width to the left, and nothing down: the top has nothing more to show.
    tab.shift(true);
    tab.hold(from, &[by(-0.05, 0.02), by(-0.1, 0.1)]);
    all_near(slid(&tab), [-0.3556, 0.0, 0.4, 0.0, 0.0, 0.25]);
    // Further is no further, and a drag back to the right goes on until the left runs out.
    tab.move_to(by(-0.3, 0.0));
    tab.h.step();
    all_near(slid(&tab), [-0.3556, 0.0, 0.4, 0.0, 0.0, 0.25]);
    tab.move_to(by(0.5, -0.1));
    tab.h.step();
    all_near(slid(&tab), [1.0667, 0.2, 0.0, 0.4, 0.1, 0.15]);
    tab.h.run_steps(2);
    for (is, was) in edges(&tab).into_iter().zip(there) {
        at(is, was);
    }
    // Put back, and then let go of: one step.
    tab.key(egui::Key::Escape);
    all_near(slid(&tab), [0.0, 0.0, 0.3, 0.1, 0.0, 0.25]);
    assert_eq!(tab.h.state().undo_len(), steps);
    tab.button(from, false);
    tab.h.step();
    tab.drag(from, &[by(0.02, 0.0), by(0.1, 0.0)]);
    all_near(slid(&tab), [0.3556, 0.0, 0.2, 0.2, 0.0, 0.25]);
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    assert_eq!(tab.h.state().undo_name().as_deref(), Some("Slide picture"));
    tab.shift(false);

    // It catches where as much is cut from either side. That is where it is, three points on.
    tab.drag(from, &[by(0.02, 0.0), from + vec2(3.0, 0.0)]);
    all_near(slid(&tab), [0.3556, 0.0, 0.2, 0.2, 0.0, 0.25]);

    // Mirrored and lying on its side, what is seen at the top is the picture's right. At half its
    // size it is 1.778 long, and a tenth of the frame's height, 0.2, is 0.1125 of that.
    let mut clip = tab.clip(10).clone();
    clip.mirror = true;
    clip.set(Knob::X, 0.0);
    clip.set(Knob::Turn, -0.25);
    clip.set(Knob::Scale, 0.5);
    tab.put(clip);
    let there = edges(&tab);
    tab.shift(true);
    tab.drag(from, &[by(0.0, 0.05), by(0.0, 0.1)]);
    tab.shift(false);
    let [_, y, left, right, ..] = slid(&tab);
    near(y, -0.2);
    near(right, 0.2 - 0.1125);
    near(left, 0.2 + 0.1125);
    for (is, was) in edges(&tab).into_iter().zip(there) {
        at(is, was);
    }
}

/// A slide is set as the cutting handles are: a key where a number has keys, and all through the
/// clip where it has none. What it does not change gets no key.
#[test]
fn a_slide_puts_keys_where_there_are_keys() {
    let mut tab = chosen();
    let mut clip = tab.clip(10).clone();
    for knob in [Knob::Left, Knob::Right, Knob::Top] {
        clip.set(knob, 0.2);
        clip.key(knob, 0);
    }
    tab.put(clip);
    tab.h.get_by_label("handles Crop").click();
    tab.seek(1.0);
    let frame = tab.frame();
    let from = frame.center();
    tab.shift(true);
    let by = vec2(frame.width() * 0.1, 0.0);
    tab.drag(from, &[from + by * 0.5, from + by]);
    tab.shift(false);
    let keys = |tab: &Tab<'_>, knob| {
        let curve = &tab.clip(10).curves[&knob];
        let keys = curve.keys().iter();
        keys.map(|k| (k.at, (k.value * 100.0).round() / 100.0))
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&tab, Knob::Left), [(0, 0.2), (30, 0.1)]);
    assert_eq!(keys(&tab, Knob::Right), [(0, 0.2), (30, 0.3)]);
    assert_eq!(keys(&tab, Knob::Top), [(0, 0.2)]);
    assert!(!tab.clip(10).curves.contains_key(&Knob::X));
    near(tab.knob(10, Knob::X), 0.3556);
}

/// **After a layout the handles are what each clip is for**: they cut and slide one that is over
/// in its cell, and move and scale any other. A click on Handles is for every clip again.
#[test]
fn the_handles_follow_the_clip_after_a_layout() {
    use eframe::egui::accesskit::Toggled;
    let mut tab = Tab::new();
    let clips = [(10, 0), (11, 90)].map(|(id, start)| {
        let clip = tab.patch_clip(id, start, 90);
        Change::Put { row: ROW, clip }
    });
    tab.edit(clips.to_vec());
    let crops = |tab: &Tab<'_>| {
        let button = tab.h.get_by_label("handles Crop").accesskit_node();
        button.toggled() == Some(Toggled::True)
    };
    tab.select(&[10]);
    assert!(!crops(&tab));
    pick(&mut tab, "choose layout", "layout Left third");
    assert!(crops(&tab));
    let from = tab.rect("crop left").center() + vec2(40.0, 0.0);
    let by = vec2(tab.frame().width() * 0.1, 0.0);
    tab.shift(true);
    tab.drag(from, &[from + by * 0.5, from + by]);
    tab.shift(false);
    near(tab.knob(10, Knob::Left), 0.2333);
    near(tab.knob(10, Knob::Right), 0.4333);
    let says = |tab: &Tab<'_>, what: &str| tab.h.query_by_label(what).is_some();
    assert!(says(&tab, "choose layout Left third"), "it is in it still");

    // The next one has nothing cut from it.
    tab.seek(4.0);
    tab.select(&[11]);
    assert!(!crops(&tab) && says(&tab, "scale top left"));
    let from = tab.frame().center();
    tab.drag(from, &[from + vec2(30.0, 0.0), from + vec2(80.0, 0.0)]);
    assert!(tab.knob(11, Knob::X) > 0.1);
    // Told to cut, they cut it, and a drag inside goes on moving what has nothing to slide.
    tab.h.get_by_label("handles Crop").click();
    tab.h.run_steps(2);
    assert!(says(&tab, "crop left"));
    let was = tab.knob(11, Knob::X);
    tab.drag(from, &[from + vec2(30.0, 0.0), from + vec2(80.0, 0.0)]);
    assert!(tab.knob(11, Knob::X) > was + 0.1);
    // And told to move, they do not follow the first one any more.
    tab.h.get_by_label("handles Move").click();
    tab.seek(1.0);
    tab.select(&[10]);
    assert!(!crops(&tab));
}

/// A tab with a picture on it, as wide as the frame and shown through a mask of this shape, and the
/// handles on that.
fn masked<'a>(shape: &str) -> (Tab<'a>, NodeId) {
    let mut tab = Tab::new();
    let source = Source::Picture("assets/evening.png".into());
    tab.put(Clip::new(ClipId(10), source, 0, 90));
    let (node, app) = (tab.node, tab.h.state_mut());
    let timeline = app.active_workspace().unwrap();
    app.make_patch_of(node, ClipId(10));
    let patch = app.active_workspace().unwrap();
    let mask = add_on(app, "mask", patch);
    let output = app.graph().get(node).unwrap().timeline().unwrap();
    let output = output.clip(ClipId(10)).unwrap().through.unwrap();
    let clip = app.graph().source_of(PortRef::new(output, "input"));
    connect(app, (clip.unwrap().node, "frame"), (mask, "input"));
    connect(app, (mask, "color"), (output, "input"));
    app.open_workspace(timeline);
    let (node, key, value) = (mask, "shape", shape.to_owned());
    app.apply(Command::SetOption { node, key, value }).unwrap();
    app.end_gesture();
    tab.select(&[10]);
    tab.h.get_by_label("handles Mask").click();
    tab.h.run_steps(2);
    (tab, mask)
}

/// What a mask's numbers are at.
fn laid<const N: usize>(tab: &Tab<'_>, mask: NodeId, keys: [&str; N]) -> [f32; N] {
    let node = tab.h.state().graph().get(mask).unwrap();
    keys.map(|key| match node.controls[key] {
        ControlValue::Float(v) => v,
        ControlValue::Color(_) => panic!("{key} is a number"),
    })
}

fn laid_near<const N: usize>(tab: &Tab<'_>, mask: NodeId, keys: [&str; N], to: [f32; N]) {
    for (is, to) in laid(tab, mask, keys).into_iter().zip(to) {
        assert!((is - to).abs() < 0.004, "{keys:?}: {is} is not {to}");
    }
}

/// **A mask is laid by hand on the picture**: dragged anywhere on it, sized by its corners and its
/// sides, turned by its stalk, feathered by the ring under it. Each drag is one step, and Escape
/// leaves none. The frame is 2 high, so half its height on screen is 1.
#[test]
fn a_mask_is_laid_by_hand() {
    let (mut tab, mask) = masked("circle");
    let (frame, steps) = (tab.frame(), tab.h.state().undo_len());
    let one = frame.height() * 0.5;
    let middle = frame.center();
    // A new one is 1.33 wide and high, with 0.06 of feather.
    at(tab.rect("mask middle").center(), middle);
    let corner = middle + vec2(-0.665, -0.665) * one;
    at(tab.rect("mask top left").center(), corner);
    let side = middle + vec2(0.665, 0.0) * one;
    at(tab.rect("mask right").center(), side);

    tab.shift(true);
    let from = middle + vec2(1.2, 0.5) * one;
    tab.drag(
        from,
        &[from + vec2(0.1, 0.1) * one, from + vec2(0.4, -0.2) * one],
    );
    laid_near(&tab, mask, ["centerX", "centerY"], [0.4, 0.2]);
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    assert_eq!(tab.clip(10).knobs.len(), 0, "the clip is where it was");
    let middle = middle + vec2(0.4, -0.2) * one;

    // In to four fifths of the way: both by the same share.
    let corner = middle + vec2(0.665, 0.665) * one;
    let out = middle + vec2(0.665, 0.665) * 0.8 * one;
    tab.drag(corner, &[corner - vec2(4.0, 4.0), out]);
    laid_near(&tab, mask, ["width", "height"], [1.064, 1.064]);
    // A side takes the one across from it along, and leaves the height alone.
    let side = middle + vec2(-0.532, 0.0) * one;
    tab.drag(side, &[side - vec2(6.0, 0.0), side + vec2(-0.3, 0.2) * one]);
    laid_near(&tab, mask, ["width", "height"], [1.664, 1.064]);

    // A quarter round with the clock: what was up is to the right.
    let stalk = tab.rect("mask turn").center();
    let arm = (stalk - middle).length();
    at(stalk, middle - vec2(0.0, arm));
    let round = [vec2(0.7, -0.7), vec2(1.0, 0.0)].map(|way| middle + way * arm);
    tab.drag(stalk, &round);
    laid_near(&tab, mask, ["rotation"], [0.25]);
    at(tab.rect("mask turn").center(), middle + vec2(arm, 0.0));

    // The ring is out from its foot, which is on its left now, and pulls both ways from the line.
    let ring = tab.rect("mask feather").center();
    assert!(ring.x < middle.x - 0.532 * one);
    tab.drag(ring, &[ring - vec2(5.0, 0.0), ring - vec2(0.1, 0.0) * one]);
    laid_near(&tab, mask, ["feather"], [0.26]);
    at(
        tab.rect("mask feather").center(),
        ring - vec2(0.1, 0.0) * one,
    );
    assert_eq!(tab.h.state().undo_len(), steps + 5);

    let was = laid(&tab, mask, ["centerX", "centerY", "width", "height"]);
    for (name, by) in [
        ("mask middle", vec2(40.0, 10.0)),
        ("mask bottom", vec2(-30.0, 0.0)),
    ] {
        let from = tab.rect(name).center();
        tab.hold(from, &[from + by * 0.5, from + by]);
        let keys = ["centerX", "centerY", "width", "height"];
        assert_ne!(laid(&tab, mask, keys), was, "{name}");
        tab.key(egui::Key::Escape);
        assert_eq!(laid(&tab, mask, keys), was, "{name}");
        tab.button(from + by, false);
        tab.h.step();
        assert_eq!(tab.h.state().undo_len(), steps + 5, "{name}");
    }
}

/// A mask catches on the middle of the picture and on being as wide as it is high, and Shift lets it
/// go.
#[test]
fn a_mask_catches_on_the_middle_and_on_being_even() {
    let (mut tab, mask) = masked("rectangle");
    let one = tab.frame().height() * 0.5;
    let from = tab.frame().center();
    tab.drag(
        from,
        &[from + vec2(20.0, 30.0), from + vec2(0.3 * one, 4.0)],
    );
    laid_near(&tab, mask, ["centerX", "centerY"], [0.3, 0.0]);
    assert_eq!(laid(&tab, mask, ["centerY"]), [0.0]);
    let side = tab.rect("mask right").center();
    tab.drag(side, &[side + vec2(30.0, 0.0), side + vec2(3.0, 0.0)]);
    assert_eq!(laid(&tab, mask, ["width"]), laid(&tab, mask, ["height"]));
    // Closed to nothing, a side is still one a hand can open it by.
    let foot = tab.rect("mask bottom").center();
    tab.drag(foot, &[foot - vec2(0.0, 30.0), foot - vec2(0.0, 0.8 * one)]);
    laid_near(&tab, mask, ["height"], [0.0]);
    let foot = tab.rect("mask bottom").center();
    tab.drag(
        foot,
        &[foot + vec2(0.0, 30.0), foot + vec2(0.0, 0.665 * one)],
    );
    laid_near(&tab, mask, ["height"], [1.33]);
    tab.shift(true);
    tab.drag(side, &[side + vec2(30.0, 0.0), side + vec2(3.0, 0.0)]);
    let [width, height] = laid(&tab, mask, ["width", "height"]);
    near(width - height, 6.0 / one);
}

/// Whatever the clip's own size, turn and mirroring, what a hand has of its mask stays under it.
#[test]
fn a_mask_follows_the_hand_on_a_clip_that_is_turned_and_mirrored() {
    for (mirror, turn) in [(false, 0.1), (true, 0.0), (true, -0.3)] {
        let (mut tab, _) = masked("heart");
        let mut clip = tab.clip(10).clone();
        clip.mirror = mirror;
        clip.set(Knob::Turn, turn);
        clip.set(Knob::Scale, 0.7);
        clip.set(Knob::X, 0.3);
        tab.put(clip);
        tab.shift(true);
        for (name, by) in [
            ("mask middle", vec2(30.0, -18.0)),
            ("mask turn", vec2(21.0, 9.0)),
            ("mask top right", vec2(12.0, 12.0)),
            ("mask middle", vec2(-20.0, 25.0)),
            ("mask left", vec2(9.0, 3.0)),
            ("mask feather", vec2(5.0, 12.0)),
        ] {
            let from = tab.rect(name).center();
            let middle = tab.rect("mask middle").center();
            // Round for the stalk, and along its own arm for what goes out and in.
            let arm = from - middle;
            let to = match name {
                "mask middle" => from + by,
                "mask turn" => middle + egui::emath::Rot2::from_angle(0.4) * arm,
                _ => middle + arm * 1.2,
            };
            tab.drag(from, &[from + (to - from) * 0.5, to]);
            at(tab.rect(name).center(), to);
        }
    }
}

/// A shape has the handles it has a use for, and a number with a cable in it has none: the shape is
/// where the cable has it. Moved by a field it is no one shape, and the handles are the clip's.
#[test]
fn a_mask_has_the_handles_it_can_be_turned_by() {
    let there = |tab: &Tab<'_>| {
        let names = ["middle", "turn", "feather", "top", "left", "top left"];
        let has = |name: &&str| tab.h.query_by_label(&format!("mask {name}")).is_some();
        names.into_iter().filter(has).collect::<Vec<_>>()
    };
    let (tab, _) = masked("line");
    assert_eq!(there(&tab), ["middle", "turn", "feather"]);
    let (tab, _) = masked("band");
    assert_eq!(there(&tab), ["middle", "turn", "feather", "top"]);
    let (mut tab, mask) = masked("star");
    assert_eq!(there(&tab).len(), 6);

    let cable = |tab: &mut Tab<'_>, slug, from, key| {
        let app = tab.h.state_mut();
        let workspace = app.graph().default_workspace();
        let at = Pos2::ZERO;
        app.apply(Command::AddNode {
            slug,
            at,
            workspace,
        })
        .unwrap();
        let new = app.graph().iter().map(|(id, _)| id).max().unwrap();
        let (from, to) = (PortRef::new(new, from), PortRef::new(mask, key));
        app.apply(Command::Connect { from, to }).unwrap();
        tab.h.run_steps(6);
    };
    cable(&mut tab, "number", "output", "rotation");
    assert_eq!(
        there(&tab),
        ["middle", "feather", "top", "left", "top left"]
    );
    cable(&mut tab, "worldcoordinates", "x", "centerX");
    assert!(there(&tab).is_empty());
    assert!(tab.h.query_by_label("handles Mask").is_none());
    assert!(tab.h.query_by_label("scale top left").is_some());
}

/// `Escape` before letting go: the clip is where it was, and nothing is left to undo.
#[test]
fn escape_puts_a_drag_back() {
    let mut tab = chosen();
    let steps = tab.h.state().undo_len();
    let from = tab.frame().center();
    tab.hold(from, &[from + vec2(20.0, 0.0), from + vec2(60.0, 0.0)]);
    assert!(tab.knob(10, Knob::X) > 0.1);
    tab.key(egui::Key::Escape);
    near(tab.knob(10, Knob::X), 0.0);
    assert_eq!(tab.h.state().undo_len(), steps);
    tab.move_to(from + vec2(90.0, 0.0));
    tab.h.run_steps(2);
    near(tab.knob(10, Knob::X), 0.0);
    tab.button(from, false);
    tab.h.step();
}

/// A drag let go of on another tab is over: the picture stays where it was left.
#[test]
fn a_drag_let_go_of_on_another_tab_is_over() {
    let mut tab = chosen();
    let here = tab.h.state().active();
    let from = tab.frame().center();
    tab.hold(from, &[from + vec2(20.0, 0.0), from + vec2(60.0, 0.0)]);
    let (left, steps) = (tab.knob(10, Knob::X), tab.h.state().undo_len());
    assert!(left > 0.1);
    let first = tab.h.state().graph().default_workspace();
    tab.h.state_mut().activate(Active::Workspace(first));
    tab.h.run_steps(2);
    tab.button(from, false);
    tab.h.step();
    tab.move_to(from + vec2(150.0, 40.0));
    tab.h.step();
    tab.h.state_mut().activate(here);
    tab.h.run_steps(3);
    near(tab.knob(10, Knob::X), left);
    near(tab.knob(10, Knob::Y), 0.0);
    assert_eq!(tab.h.state().undo_len(), steps);
}

/// A click takes the frontmost picture under it, and one on nothing takes none.
#[test]
fn a_click_chooses_the_clip_in_front() {
    let mut tab = Tab::new();
    let mut small = tab.patch_clip(11, 0, 90);
    small.set(Knob::Scale, 0.25);
    let mut back = tab.patch_clip(10, 0, 90);
    back.set(Knob::Scale, 0.75);
    let mut front = supersilvia::timeline::Row::new(RowId(5), small.source.kind());
    front.clips.push(small);
    tab.edit(vec![
        Change::Put {
            row: ROW,
            clip: back,
        },
        Change::AddRow { row: front, at: 0 },
    ]);
    let frame = tab.frame();
    let half = |tab: &Tab<'_>| {
        let corner = tab.rect("scale bottom right").center();
        (corner.y - frame.center().y) / (frame.height() / 2.0)
    };
    tab.click(frame.center());
    near(half(&tab), 0.25);
    // Beside the small one is the large one.
    tab.click(frame.center() + vec2(0.0, frame.height() * 0.25));
    near(half(&tab), 0.75);
    tab.click(frame.left_top() + vec2(3.0, 3.0));
    assert!(tab.h.query_by_label("scale bottom right").is_none());
    assert!(tab.h.query_by_label_contains("Length").is_some());
}

/// **What is on a locked row can be chosen and looked at.** It has no handles and its numbers cannot
/// be turned, and with others chosen the panel is for those.
#[test]
fn a_clip_on_a_locked_row_is_not_changed_by_the_panel_or_the_picture() {
    let mut tab = chosen();
    let clip = tab.patch_clip(11, 0, 90);
    let mut row = supersilvia::timeline::Row::new(RowId(5), clip.source.kind());
    row.clips.push(clip);
    tab.edit(vec![Change::Lock(ROW, true), Change::AddRow { row, at: 1 }]);
    let was = tab.clip(10).clone();
    let steps = tab.h.state().undo_len();
    let middle = tab.frame().center();
    tab.click(middle);
    let chosen = |tab: &mut Tab<'_>| {
        let node = tab.node;
        let desk = tab.h.state_mut().desk_mut(node);
        desk.selected.iter().map(|id| id.0).collect::<Vec<_>>()
    };
    assert_eq!(chosen(&mut tab), [10]);
    assert!(tab.h.query_by_label("scale top left").is_none());
    tab.drag(
        middle,
        &[middle + vec2(20.0, 0.0), middle + vec2(60.0, 9.0)],
    );
    assert!(tab.h.query_by_label_contains("Patch, locked").is_some());
    let number = tab.h.get_by_label_contains("clip x ");
    assert!(number.accesskit_node().is_disabled());
    type_into(&mut tab, "clip x ", "0.5");
    assert_eq!((tab.clip(10), tab.h.state().undo_len()), (&was, steps));

    tab.select(&[10, 11]);
    assert!(tab.h.query_by_label_contains("locked").is_none());
    type_into(&mut tab, "clip x ", "0.5");
    near(tab.knob(11, Knob::X), 0.5);
    assert_eq!(tab.clip(10), &was);
}

/// Type a value into a number, as a click and the keys do.
fn type_into(tab: &mut Tab<'_>, name: &str, text: &str) {
    tab.h.get_by_label_contains(name).scroll_to_me();
    tab.h.run_steps(8);
    let number = tab.h.get_by_label_contains(name).rect().center();
    tab.click(number);
    let typed = egui::Event::Text(text.to_owned());
    tab.h.input_mut().events.push(typed);
    tab.h.step();
    tab.key(egui::Key::Enter);
}

#[test]
fn a_row_sets_its_own_number() {
    let mut tab = chosen();
    for (name, text, knob, value) in [
        ("clip x ", "0.5", Knob::X, 0.5),
        ("clip y ", "-0.25", Knob::Y, -0.25),
        ("clip scale ", "2", Knob::Scale, 2.0),
        ("clip turn ", "0.125", Knob::Turn, 0.125),
        ("clip opacity ", "0.4", Knob::Opacity, 0.4),
    ] {
        let steps = tab.h.state().undo_len();
        type_into(&mut tab, name, text);
        near(tab.knob(10, knob), value);
        assert_eq!(tab.h.state().undo_len(), steps + 1, "{name}");
    }
    assert_eq!(tab.clip(10).knobs.len(), 5);
    // Fades are typed in seconds and kept in frames: 30 to a second.
    type_into(&mut tab, "clip fade in ", "0.5");
    type_into(&mut tab, "clip fade out ", "1");
    assert_eq!(tab.clip(10).fade, (15, 30));
}

/// A panel scrolled with the pointer over its numbers goes past them and turns none. Once the wheel
/// has been still, the one that is under the pointer is turned.
#[test]
fn a_scrolled_panel_turns_no_number() {
    let mut tab = chosen();
    tab.h.set_size(vec2(1400.0, 700.0));
    tab.h.run_steps(2);
    let notch = |tab: &mut Tab<'_>, by: f32| {
        tab.h.input_mut().events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, by),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
        tab.h.step();
    };
    let steps = tab.h.state().undo_len();
    let place = |tab: &Tab<'_>, name| tab.h.get_by_label_contains(name).rect();
    // On the row after the last number, which is Fit.
    let over = place(&tab, "clip turn ").center_bottom() + vec2(0.0, 12.0);
    let below = place(&tab, "clip opacity ").center().y - over.y;
    tab.h
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(over));
    tab.h.run_steps(4);
    for _ in 0..6 {
        notch(&mut tab, -below / 6.0);
    }
    // Now on a number, with the wheel still turning.
    let is_there = |tab: &Tab<'_>| place(tab, "clip opacity ").contains(over);
    for by in [0.0, -4.0, 4.0, -4.0, 4.0] {
        notch(&mut tab, by);
        assert!(is_there(&tab), "scrolled to it");
    }
    assert_eq!(tab.h.state().undo_len(), steps);
    tab.h.run_steps(4);
    notch(&mut tab, -4.0);
    assert!(is_there(&tab));
    assert!(tab.knob(10, Knob::Opacity) < 1.0);
    tab.h.run_steps(4);
    assert_eq!(tab.h.state().undo_len(), steps + 1);
}

/// Two that differ show a dash, and one change makes them the same.
#[test]
fn several_clips_show_a_dash_where_they_differ() {
    let mut tab = Tab::new();
    let mut first = tab.patch_clip(10, 0, 60);
    first.set(Knob::Opacity, 0.5);
    let second = tab.patch_clip(11, 0, 60);
    let mut row = supersilvia::timeline::Row::new(RowId(5), second.source.kind());
    row.clips.push(second);
    let first = Change::Put {
        row: ROW,
        clip: first,
    };
    tab.edit(vec![first, Change::AddRow { row, at: 0 }]);
    let mut front = tab.clip(11).clone();
    front.set(Knob::Scale, 0.5);
    let row = RowId(5);
    tab.edit(vec![Change::Put { row, clip: front }]);
    // The small one in front, and with Shift the one behind it, where it reaches past.
    let frame = tab.frame();
    tab.click(frame.center());
    tab.shift(true);
    tab.click(frame.left_top() + vec2(30.0, 30.0));
    tab.shift(false);
    assert!(tab.h.query_by_label_contains("2 clips").is_some());
    assert!(tab.h.query_by_label("clip opacity —").is_some());
    assert!(tab.h.query_by_label("clip scale —").is_some());
    assert!(tab.h.query_by_label_contains("clip x 0.00").is_some());
    // No handles: they are one picture's.
    assert!(tab.h.query_by_label("turn").is_none());
    let steps = tab.h.state().undo_len();
    type_into(&mut tab, "clip opacity ", "0.8");
    near(tab.knob(10, Knob::Opacity), 0.8);
    near(tab.knob(11, Knob::Opacity), 0.8);
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    assert!(tab.h.query_by_label_contains("clip opacity 0.80").is_some());
}

/// **Every clip chosen is as long as what is typed**, in one step. It stops at the next one, or
/// where the timeline ripples takes what comes after it along.
#[test]
fn a_length_is_typed_for_all_that_are_chosen() {
    let mut tab = Tab::new();
    let clips = [(10, 0, 90), (11, 90, 60), (12, 200, 150)].map(|(id, start, long)| {
        let clip = tab.patch_clip(id, start, long);
        Change::Put { row: ROW, clip }
    });
    tab.edit(clips.to_vec());
    tab.select(&[10, 11, 12]);
    pick(&mut tab, "choose motion", "motion Zoom in");
    let places = |tab: &Tab<'_>| [10, 11, 12].map(|id| (tab.clip(id).start, tab.clip(id).length));
    let steps = tab.h.state().undo_len();
    assert!(tab.h.query_by_label("clip length —").is_some());
    type_into(&mut tab, "clip length ", "2");
    assert_eq!(places(&tab), [(0, 60), (90, 60), (200, 60)]);
    assert!(tab.h.query_by_label("clip length 2.00 s").is_some());
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    // Each still moves for as long as it is on, and nothing has made a transition.
    assert!(tab.h.query_by_label("choose motion Zoom in").is_some());
    type_into(&mut tab, "clip length ", "10");
    assert_eq!(places(&tab), [(0, 90), (90, 110), (200, 300)]);

    // Back to two seconds each, and then to one with all that is after going along.
    assert!(tab.h.state_mut().undo());
    let node = tab.node;
    tab.h.state_mut().desk_mut(node).ripple(true);
    tab.h.run_steps(2);
    let steps = tab.h.state().undo_len();
    type_into(&mut tab, "clip length ", "1");
    assert_eq!(places(&tab), [(0, 30), (60, 30), (140, 30)]);
    assert_eq!(tab.h.state().undo_len(), steps + 1);

    // A drag of the number is one step as well, and one Escape.
    let number = tab.h.get_by_label_contains("clip length ").rect().center();
    let right: Vec<Pos2> = (1..24)
        .map(|i| number + vec2(i as f32 * 5.0, 0.0))
        .collect();
    tab.hold(number, &right);
    let [first, second, third] = places(&tab);
    let longer = first.1 - 30;
    assert!(longer > 10, "{longer} frames longer");
    let went = [(0, 30 + longer), (60 + longer, 30 + longer)];
    assert_eq!([first, second], went);
    assert_eq!(third, (140 + 2 * longer, 30 + longer));
    tab.key(egui::Key::Escape);
    assert_eq!(places(&tab), [(0, 30), (60, 30), (140, 30)]);
    tab.button(right[22], false);
    tab.h.run_steps(2);
    assert_eq!(tab.h.state().undo_len(), steps + 1);
}

/// The words over the end of a picture that is made shorter go with it where the timeline ripples,
/// and that is said.
#[test]
fn a_shorter_picture_says_which_words_it_took() {
    let mut tab = Tab::new();
    let clip = tab.patch_clip(10, 0, 90);
    let words = Clip::new(ClipId(11), Source::Text(Words::new("over")), 60, 20);
    let mut row = supersilvia::timeline::Row::new(RowId(5), words.source.kind());
    row.clips.push(words);
    let first = Change::Put { row: ROW, clip };
    tab.edit(vec![first, Change::AddRow { row, at: 0 }]);
    tab.select(&[10]);
    let node = tab.node;
    tab.h.state_mut().desk_mut(node).ripple(true);
    type_into(&mut tab, "clip length ", "1");
    assert_eq!(tab.clip(10).length, 30);
    assert!(tab.timeline().clip(ClipId(11)).is_none());
    let said = "1 clip of words went with its picture.";
    assert!(tab.h.query_by_label_contains(said).is_some());
}

/// Two patches one over the other, clip 11 in front of clip 10, both chosen.
fn stacked<'a>(back: i64, front: i64) -> Tab<'a> {
    let mut tab = Tab::new();
    let (clip, second) = (tab.patch_clip(10, 0, back), tab.patch_clip(11, 0, front));
    let mut row = supersilvia::timeline::Row::new(RowId(5), second.source.kind());
    row.clips.push(second);
    let first = Change::Put { row: ROW, clip };
    tab.edit(vec![first, Change::AddRow { row, at: 0 }]);
    tab.select(&[10, 11]);
    tab
}

/// **A number dragged on several clips is one step**, and one `Escape`, though one of them is
/// at its end, or is passed by where it was, while the others go on.
#[test]
fn a_drag_on_several_clips_is_one_step() {
    let mut tab = stacked(30, 45);
    let steps = tab.h.state().undo_len();
    let number = tab.h.get_by_label_contains("clip fade in ").rect().center();
    let right: Vec<Pos2> = (1..60)
        .map(|i| number + vec2(i as f32 * 8.0, 0.0))
        .collect();
    tab.drag(number, &right);
    let fades = |tab: &Tab<'_>| (tab.clip(10).fade.0, tab.clip(11).fade.0);
    assert_eq!(fades(&tab), (30, 45), "each as long as it is");
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    assert!(tab.h.state_mut().undo());
    assert_eq!(fades(&tab), (0, 0));

    tab.h.run_steps(2);
    tab.hold(number, &right);
    assert_eq!(fades(&tab), (30, 45));
    tab.key(egui::Key::Escape);
    assert_eq!(fades(&tab), (0, 0));
    assert_eq!(tab.h.state().undo_len(), steps);
}

/// A clip that fades with the one before it is no faster than leaves it a frame past that one:
/// all it plays, 60 frames, in 31.
#[test]
fn a_fast_clip_keeps_its_transition_and_its_row() {
    let mut tab = Tab::new();
    tab.tall();
    let film = |id, start| {
        let source = Source::Video("assets/a.mp4".into());
        let clip = Clip::new(ClipId(id), source, start, 60);
        Change::Put { row: ROW, clip }
    };
    tab.edit(vec![film(10, 0), film(11, 30)]);
    tab.select(&[11]);
    tab.h.get_by_label("speed 4x").click();
    tab.h.run_steps(2);
    let fast = tab.clip(11);
    let (speed, start, length) = (fast.speed, fast.start, fast.length);
    assert_eq!((speed, start, length), (60.0 / 31.0, 30, 31));
    assert_eq!(tab.clip(10).length, 60);
    assert_eq!(tab.timeline().rows.len(), 2);
}

/// Round and Soft are with the crop, for every picture but words, which have no edge to shape. Of
/// several they are the pictures' alone.
#[test]
fn the_edge_of_a_picture_is_shaped_under_crop() {
    let mut tab = chosen();
    let words = Source::Text(Words::new("Hello"));
    tab.put(Clip::new(ClipId(12), words, 100, 60));
    tab.h.get_by_label("section Crop").click();
    tab.h.run_steps(2);
    let there = |tab: &Tab<'_>, name: &str| tab.h.query_by_label_contains(name).is_some();
    for (ids, shown) in [(vec![10], true), (vec![12], false), (vec![10, 12], true)] {
        tab.select(&ids);
        for name in ["clip round ", "clip soft "] {
            assert_eq!(there(&tab, name), shown, "{name} of {ids:?}");
        }
        assert!(there(&tab, "clip crop left "));
    }
    type_into(&mut tab, "clip round ", "0.5");
    type_into(&mut tab, "clip soft ", "0.2");
    near(tab.knob(10, Knob::Round), 0.5);
    near(tab.knob(10, Knob::Soft), 0.2);
    assert_eq!(
        (tab.knob(12, Knob::Round), tab.knob(12, Knob::Soft)),
        (0.0, 0.0)
    );
}

/// **A typed number is a step of its own**, apart from what the keys do to it after, and before.
#[test]
fn a_typed_number_and_a_nudge_are_two_steps() {
    let mut tab = chosen();
    let words = Source::Text(Words::new("Hello"));
    tab.put(Clip::new(ClipId(12), words, 100, 60));
    tab.h.get_by_label("section Crop").click();
    tab.h.run_steps(2);
    let numbers = [
        (10, "clip x ", "0.5"),
        (10, "clip y ", "0.5"),
        (10, "clip crop left ", "0.2"),
        (10, "clip crop right ", "0.2"),
        (10, "clip crop top ", "0.2"),
        (10, "clip opacity ", "0.5"),
        (10, "clip fade in ", "0.5"),
        (12, "text size ", "40"),
    ];
    for (clip, name, typed) in numbers {
        tab.select(&[clip]);
        if clip == 12 {
            tab.letters();
        }
        let steps = tab.h.state().undo_len();
        type_into(&mut tab, name, typed);
        assert_eq!(tab.h.state().undo_len(), steps + 1, "{name} typed");
        let was = Arc::clone(tab.timeline());
        // With the pointer where it was, and no button down since.
        tab.key(egui::Key::ArrowUp);
        tab.key(egui::Key::ArrowUp);
        assert_eq!(tab.h.state().undo_len(), steps + 2, "{name} nudged");
        assert_ne!(tab.timeline().rows, was.rows, "{name}");
        assert!(tab.h.state_mut().undo());
        tab.h.run_steps(2);
        assert_eq!(tab.timeline().rows, was.rows, "{name}: what was typed");
    }
}

/// Lines of captions from 0 to 2 s and 3 to 4 s, the first chosen.
fn captioned<'a>() -> Tab<'a> {
    captioned_on(Tab::new())
}

fn captioned_on(mut tab: Tab<'_>) -> Tab<'_> {
    use supersilvia::timeline::words::{Caption, captioning};
    let line = |from, to, text: &str| Caption {
        from,
        to,
        text: text.into(),
    };
    let lines = [line(0.0, 2.0, "one"), line(3.0, 4.0, "two")];
    let (changes, row) = captioning(tab.timeline(), &lines);
    tab.edit(changes);
    let first = tab.timeline().row(row).unwrap().clips[0].id.0;
    tab.select(&[first]);
    tab
}

/// **What is typed stays on the clip it was typed for**, when another is taken hold of with the field
/// still open: a caption keeps its words, and a number goes to the first alone.
#[test]
fn a_field_left_for_another_clip_writes_nothing_on_it() {
    let mut tab = captioned();
    let said = |tab: &Tab<'_>| -> Vec<String> {
        let words = tab.timeline().clips().filter_map(|c| match &c.source {
            Source::Text(words) => Some(words.text.clone()),
            _ => None,
        });
        words.collect()
    };
    let second = tab.timeline().clips().nth(1).unwrap().id;
    let (rows, row) = (tab.rect("Rows"), tab.rect("Row Captions"));
    let node = tab.node;
    let desk = tab.h.state_mut().desk_mut(node);
    let across = (105.0 - desk.first) as f32 * desk.scale.unwrap();
    let middle = pos2(rows.min.x + across, row.center().y);

    let field = tab.h.get_by_label_contains("clip text ").rect().center();
    tab.click(field);
    tab.drag(
        middle,
        &[middle + vec2(20.0, 0.0), middle + vec2(60.0, 0.0)],
    );
    assert_eq!(tab.h.state_mut().desk_mut(node).selected, [second].into());
    tab.h.event(egui::Event::Text("x".into()));
    tab.h.run_steps(2);
    assert_eq!(said(&tab), ["one", "two"]);

    let first = tab.timeline().clips().next().unwrap().id;
    tab.select(&[first.0]);
    tab.h.get_by_label_contains("clip x ").scroll_to_me();
    tab.h.run_steps(8);
    let number = tab.h.get_by_label_contains("clip x ").rect().center();
    tab.click(number);
    tab.h.event(egui::Event::Text("0.25".into()));
    tab.h.step();
    let middle = middle + vec2(60.0, 0.0);
    tab.drag(
        middle,
        &[middle + vec2(20.0, 0.0), middle + vec2(60.0, 0.0)],
    );
    tab.key(egui::Key::Enter);
    near(tab.knob(first.0, Knob::X), 0.25);
    near(tab.knob(second.0, Knob::X), 0.0);
}

/// *Add line* puts one where nothing is said, and where something is, after it, with the playhead
/// on it and its words chosen: so lines are typed one after another.
#[test]
fn lines_are_added_one_after_another() {
    let mut tab = captioned();
    let add = |tab: &mut Tab<'_>| {
        tab.h.get_by_label("add caption").click();
        tab.h.run_steps(2);
    };
    let starts = |tab: &Tab<'_>| -> Vec<_> { tab.timeline().clips().map(|c| c.start).collect() };
    assert_eq!(starts(&tab), [0, 90]);
    tab.seek(1.0);
    add(&mut tab);
    assert_eq!(starts(&tab), [0, 60, 90], "in the gap after the first");
    tab.h.event(egui::Event::Text("between".into()));
    tab.h.run_steps(2);
    add(&mut tab);
    let last = tab.timeline().clips().last().unwrap().clone();
    assert_eq!(starts(&tab)[..3], [0, 60, 90]);
    let two = tab.timeline().clips().nth(1).unwrap().source.clone();
    assert!(matches!(two, Source::Text(words) if words.text == "between"));
    tab.h.run_steps(4);
    let at = tab.h.state().snapshot().heads[&tab.node].at;
    assert_eq!(
        tab.timeline().fps.frame(at),
        last.start,
        "past the one that was there"
    );
}

/// Two clips that say something, in front of each other, each in its style.
fn two_texts<'a>(back: &Style, front: &Style) -> Tab<'a> {
    let mut tab = stacked(60, 60);
    let put = |row, id, style: &Style| {
        let words = Words {
            text: "said".into(),
            style: style.clone(),
        };
        let clip = Clip::new(ClipId(id), Source::Text(words), 0, 60);
        Change::Put { row, clip }
    };
    tab.edit(vec![put(ROW, 10, back), put(RowId(5), 11, front)]);
    tab
}

fn style(tab: &Tab<'_>, id: u32) -> Style {
    match &tab.clip(id).source {
        Source::Text(words) => words.style.clone(),
        _ => panic!("words"),
    }
}

/// The looks whose tiles are marked.
fn marked(tab: &Tab<'_>) -> Vec<String> {
    use eframe::egui::accesskit::Toggled;
    let looks = Look::ready().iter().map(|look| look.name.clone());
    looks
        .filter(|name| {
            let called = format!("look {name}");
            let tile = tab.h.get_by_label(&called);
            tile.accesskit_node().toggled() == Some(Toggled::True)
        })
        .collect()
}

fn wear(tab: &mut Tab<'_>, look: &str) {
    tab.h.get_by_label(&format!("look {look}")).click();
    tab.h.run_steps(2);
}

fn look(name: &str) -> Style {
    let look = Look::ready().iter().find(|look| look.name == name);
    look.expect("a look").style.clone()
}

/// **A click on a tile is the look**, for every text chosen and in one step. How large the words
/// are and which side their lines are even on stay as they were. Texts in two looks have none
/// marked, and neither has one with anything of its look changed by hand.
#[test]
fn a_click_on_a_tile_puts_a_look_on() {
    let title = Style {
        align: Align::Left,
        size: 210,
        ..look("Label")
    };
    let mut tab = two_texts(&title, &look("Yellow"));
    assert_eq!(marked(&tab), [""; 0]);
    wear(&mut tab, "Sticker");
    assert_eq!(marked(&tab), ["Sticker"]);
    assert_eq!(style(&tab, 11), look("Sticker"));
    let kept = Style {
        align: Align::Left,
        size: 210,
        ..look("Sticker")
    };
    assert_eq!(style(&tab, 10), kept);
    assert!(tab.h.state_mut().undo());
    tab.h.run_steps(2);
    assert_eq!((style(&tab, 10), style(&tab, 11)), (title, look("Yellow")));

    tab.select(&[11]);
    assert_eq!(marked(&tab), ["Yellow"]);
    tab.letters();
    type_into(&mut tab, "text size ", "40");
    tab.letters();
    assert_eq!(marked(&tab), ["Yellow"], "no look has a size");
    tab.letters();
    tab.pick("text outline");
    tab.letters();
    assert_eq!(marked(&tab), [""; 0], "changed by hand");
}

/// **What words look like is kept with one click and is there for every project**: named by typing,
/// put on by its tile, and taken away again with the words that are in it as they were.
#[test]
fn a_look_is_kept_named_and_taken_away() {
    let mine = Style {
        ink: Ink([255, 0, 0, 255]),
        align: Align::Left,
        size: 210,
        ..look("Clean")
    };
    let kept = |tab: &Tab<'_>| -> Vec<Look> { tab.h.state().preferences().looks.clone() };
    let has = |tab: &Tab<'_>, name: &str| tab.h.query_by_label(name).is_some();
    let says = |tab: &mut Tab<'_>, name: &str| {
        tab.h.event(egui::Event::Text(name.into()));
        tab.key(egui::Key::Enter);
        tab.h.run_steps(2);
    };
    let mut tab = two_texts(&mine, &look("Yellow"));
    // What two texts have is no one look, and what is in one already is kept.
    for chosen in [&[10, 11][..], &[11]] {
        tab.select(chosen);
        tab.h.get_by_label("keep this look").click();
        tab.h.run_steps(2);
        assert_eq!(kept(&tab), [], "{chosen:?}");
    }

    tab.select(&[10]);
    let under = tab.rect("section Letters");
    tab.h.get_by_label("keep this look").click();
    tab.h.run_steps(3);
    assert!(has(&tab, "look name"));
    assert_eq!(tab.rect("section Letters"), under, "nothing moves for it");
    says(&mut tab, "Sunday");
    let sunday = Look {
        name: "Sunday".into(),
        style: mine.clone(),
    };
    assert_eq!(kept(&tab), std::slice::from_ref(&sunday));
    assert!(tab.h.get_by_label("look Sunday").rect().is_positive());
    tab.h.get_by_label("keep this look").click();
    tab.h.run_steps(3);
    assert_eq!(kept(&tab).len(), 1, "these words are in it");

    // Another text, whose size and side are its own.
    tab.select(&[11]);
    wear(&mut tab, "Sunday");
    let worn = Style {
        ink: mine.ink,
        size: look("Yellow").size,
        ..look("Clean")
    };
    assert_eq!(style(&tab, 11), worn);

    // A name that is taken has a number after it, and no name is none.
    for (typed, named) in [("Clean", "Clean 2"), ("  ", "Clean 2"), ("Mine", "Mine")] {
        let was = kept(&tab)[0].name.clone();
        let tile = tab.h.get_by_label(&format!("look {was}")).rect().center();
        tab.secondary(tile);
        tab.h.get_by_label("Rename").click();
        tab.h.run_steps(3);
        says(&mut tab, typed);
        assert_eq!(kept(&tab)[0].name, named);
    }
    let tile = tab.h.get_by_label("look Mine").rect().center();
    tab.secondary(tile);
    tab.h.get_by_label("Remove").click();
    tab.h.run_steps(2);
    assert_eq!(kept(&tab), []);
    assert!(!has(&tab, "look Mine"));
    assert_eq!(style(&tab, 10), mine);
    assert_eq!(style(&tab, 11), worn);
    // It is not of the project, so nothing of it is undone.
    assert!(tab.h.state_mut().undo());
    tab.h.run_steps(2);
    assert_eq!(style(&tab, 11), look("Yellow"));
}

/// A look's name is left as it was with `Escape`, and is what was typed where its field goes.
#[test]
fn a_name_being_typed_is_said_when_its_field_goes() {
    let mine = Style {
        capitals: true,
        ..look("Clean")
    };
    let name = |tab: &Tab<'_>| tab.h.state().preferences().looks[0].name.clone();
    let mut tab = two_texts(&mine, &look("Yellow"));
    tab.select(&[10]);
    tab.h.get_by_label("keep this look").click();
    tab.h.run_steps(3);
    tab.h.event(egui::Event::Text("Sun".into()));
    tab.h.run_steps(2);
    tab.key(egui::Key::Escape);
    tab.h.run_steps(2);
    assert_eq!(name(&tab), "My look");
    let tile = tab.h.get_by_label("look My look").rect().center();
    tab.secondary(tile);
    tab.h.get_by_label("Rename").click();
    tab.h.run_steps(3);
    tab.h.event(egui::Event::Text("Moon".into()));
    tab.h.run_steps(2);
    tab.select(&[]);
    tab.h.run_steps(3);
    assert_eq!(name(&tab), "Moon");
}

/// What a panel goes round and what lights a word are asked once there is one, and forgotten
/// with it, so words that look the same are in the same look.
#[test]
fn a_panel_and_a_lit_word_each_come_in_two_kinds() {
    let mut tab = two_texts(&look("Clean"), &look("Clean"));
    tab.select(&[11]);
    tab.letters();
    for (has, kind, is) in [
        (
            "text panel",
            "panel shape Each line",
            (|s| s.hugs) as fn(&Style) -> bool,
        ),
        ("text light each word", "lit with Box", |s| s.boxed),
    ] {
        assert!(tab.h.query_by_label(kind).is_none());
        tab.pick(has);
        assert!(!is(&style(&tab, 11)));
        tab.pick(kind);
        assert!(is(&style(&tab, 11)), "{kind}");
        tab.pick(has);
        assert_eq!(style(&tab, 11), look("Clean"));
    }
    tab.pick("text capitals");
    assert!(style(&tab, 11).capitals);
    assert!(!style(&tab, 10).capitals);
    tab.select(&[10, 11]);
    tab.pick("text capitals");
    assert!(style(&tab, 10).capitals && style(&tab, 11).capitals, "both");
}

/// A look is put on a row of captions, all of it.
#[test]
fn a_look_is_the_whole_rows() {
    let mut tab = captioned();
    let captions = |tab: &Tab<'_>| {
        let mut rows = tab.timeline().rows.iter();
        rows.find_map(|row| row.captions.clone()).expect("a row")
    };
    assert_eq!(captions(&tab).size, 72);
    for name in ["Red label", "Outline"] {
        wear(&mut tab, name);
        assert_eq!(marked(&tab), [name]);
        let size = 72;
        assert_eq!(captions(&tab), Style { size, ..look(name) });
    }
}

/// What is new is in a look already, and its tile says which.
#[test]
fn new_words_are_in_a_look() {
    let mut tab = Tab::new();
    tab.key(egui::Key::T);
    tab.h.run_steps(3);
    assert_eq!(marked(&tab), ["Clean"]);
    tab.key(egui::Key::Escape);
    tab.key(egui::Key::C);
    tab.h.run_steps(3);
    let rows = &tab.timeline().rows;
    let captions = rows.iter().find_map(|row| row.captions.as_ref());
    assert_eq!(captions.map(|style| style.size), Some(72));
    assert_eq!(marked(&tab), ["Subtitle"]);
}

/// The pictures on the tiles are drawn off the frame's thread, once, at the screen's own pixels.
#[test]
fn the_tiles_show_the_looks() {
    let mut tab = captioned_on(Tab::on_a_screen(None, 2.0));
    let by = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let sizes = |tab: &Tab<'_>| -> Vec<[usize; 2]> {
        let textures = tab.h.ctx.tex_manager();
        let textures = textures.read();
        let looks = textures.allocated().filter(|(_, t)| t.name == "look");
        looks.map(|(_, t)| t.size).collect()
    };
    let drawn = |tab: &Tab<'_>| sizes(tab).len();
    while drawn(&tab) < Look::ready().len() {
        assert!(std::time::Instant::now() < by, "{} drawn", drawn(&tab));
        std::thread::sleep(std::time::Duration::from_millis(5));
        tab.h.step();
    }
    tab.h.run_steps(5);
    assert_eq!(drawn(&tab), Look::ready().len());
    // Most of a tile's picture, 66 points by 36, and no more than a shadow past it.
    for [wide, high] in sizes(&tab) {
        let fits = (40..=132).contains(&wide) && (40..=90).contains(&high);
        assert!(fits, "{wide}x{high}");
    }
}

/// **What only some of the texts have is said to be so**: a tick between on and off. A click
/// gives it to the rest and leaves what the others have as it is, and its color is changed for
/// those that have it.
#[test]
fn a_tick_that_only_some_texts_have_is_between() {
    use eframe::egui::accesskit::Toggled;
    let red = Some((10, Ink([255, 0, 0, 255])));
    let ticked = |tab: &Tab<'_>| {
        tab.h
            .get_by_label("text outline")
            .accesskit_node()
            .toggled()
    };
    // Whichever of the two has it.
    for (with, without) in [(10, 11), (11, 10)] {
        let mut tab = stacked(60, 60);
        let mut changes = Vec::new();
        for (row, id) in [(ROW, 10), (RowId(5), 11)] {
            let outline = red.filter(|_| id == with);
            let plain = Style::plain();
            let words = Words {
                text: "said".into(),
                style: Style { outline, ..plain },
            };
            let clip = Clip::new(ClipId(id), Source::Text(words), 0, 60);
            changes.push(Change::Put { row, clip });
        }
        tab.edit(changes);
        tab.letters();
        assert_eq!(ticked(&tab), Some(Toggled::Mixed), "{with}");
        tab.h.get_by_label("text outline").click();
        tab.h.run_steps(2);
        assert_eq!(ticked(&tab), Some(Toggled::True));
        assert_eq!(style(&tab, with).outline, red, "as it was");
        assert!(style(&tab, without).outline.is_some());
        assert!(tab.h.state_mut().undo());
        tab.h.run_steps(2);

        tab.h.get_by_label_contains("text color outline").click();
        tab.h.run_steps(2);
        let field = |n: &egui_kittest::kittest::AccessKitNode<'_>| {
            let hex = n.value().is_some_and(|value| value.starts_with('#'));
            hex && n.role() == egui::accesskit::Role::TextInput
        };
        let hex = tab.h.get_by(field).rect().center();
        tab.click(hex);
        let all = egui::Modifiers::COMMAND;
        tab.h.key_press_modifiers(all, egui::Key::A);
        tab.h.step();
        let typed = egui::Event::Text("#00ff00".into());
        tab.h.input_mut().events.push(typed);
        tab.h.step();
        tab.key(egui::Key::Enter);
        tab.h.run_steps(2);
        assert_eq!(style(&tab, with).outline, Some((10, Ink([0, 255, 0, 255]))));
        assert_eq!(style(&tab, without).outline, None, "it has none to color");
    }
}

/// **The list of captions stays while lines are taken out of it**, the chosen one too.
#[test]
fn the_captions_stay_listed_when_the_chosen_line_goes() {
    let mut tab = captioned();
    tab.h.get_by_label("take out caption 00:00:00").click();
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().clips().count(), 1);
    let next = "take out caption 00:03:00";
    assert!(tab.h.query_by_label(next).is_some());
    // One that was not chosen goes without choosing another.
    tab.seek(1.0);
    tab.h.get_by_label("add caption").click();
    tab.h.run_steps(2);
    tab.h.get_by_label(next).click();
    tab.h.run_steps(2);
    let node = tab.node;
    let left = tab.timeline().clips().next().unwrap().id;
    let chosen = tab.h.state_mut().desk_mut(node).selected.clone();
    assert_eq!(chosen, [left].into());
}

/// Undo after a preset puts the frame back, as it says, and the note over it goes with it.
#[test]
fn undo_takes_back_what_a_preset_did() {
    let mut tab = Tab::new();
    let clip = tab.patch_clip(10, 0, 60);
    tab.put(clip);
    tab.export();
    // Another writer and another frame, at one click.
    tab.h.get_by_label("export gif").click();
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().frame, (640, 360));
    let said = tab.h.state().toast().unwrap_or_default().to_owned();
    assert!(said.contains("Undo puts it back"), "{said:?}");
    assert!(tab.h.state_mut().undo());
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().frame, (1920, 1080));
    assert!(tab.h.query_by_label("put the frame back").is_none());
    let note = "The timeline was 1920×1080";
    assert!(tab.h.query_by_label(note).is_none());
}

/// The way back from a preset's frame is still there after a look at a clip, and *Video* takes it.
/// A frame chosen by hand since is the timeline's own.
#[test]
fn a_presets_frame_is_put_back_after_leaving_export() {
    let mut tab = Tab::new();
    let clip = tab.patch_clip(10, 0, 60);
    tab.put(clip);
    let gif_and_away = |tab: &mut Tab<'_>| {
        tab.export();
        tab.h.get_by_label("export gif").click();
        tab.h.run_steps(2);
        tab.h.get_by_label("close export").click();
        tab.h.run_steps(2);
        assert_eq!(tab.timeline().frame, (640, 360));
    };
    gif_and_away(&mut tab);
    tab.export();
    assert!(tab.h.query_by_label("The timeline was 1920×1080").is_some());
    tab.h.get_by_label("export video").click();
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().frame, (1920, 1080));

    gif_and_away(&mut tab);
    tab.edit(vec![Change::Frame(800, 800)]);
    tab.export();
    assert!(tab.h.query_by_label("put the frame back").is_none());
}

/// A press begins a step of its own, so `Escape` in a drag keeps what was typed before it.
#[test]
fn escape_in_a_drag_keeps_what_was_typed_before_it() {
    let mut tab = chosen();
    let steps = tab.h.state().undo_len();
    type_into(&mut tab, "clip x ", "0.5");
    let from = tab.frame().center() + vec2(tab.frame().height() * 0.25, 0.0);
    let to = [from + vec2(20.0, 0.0), from + vec2(60.0, 0.0)];
    tab.hold(from, &to);
    assert!(tab.knob(10, Knob::X) > 0.55);
    tab.key(egui::Key::Escape);
    near(tab.knob(10, Knob::X), 0.5);
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    tab.button(to[1], false);
    tab.h.step();
    tab.drag(from, &to);
    assert_eq!(tab.h.state().undo_len(), steps + 2);
}

/// A folder with `a.png` and `b.png` in it, beside where the projects of a test go.
struct Away(std::path::PathBuf);

impl Away {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ssv-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        for (file, red) in [("a.png", 200), ("b.png", 100)] {
            let color = image::Rgba([red, 30, 30, 255]);
            let picture = image::RgbaImage::from_pixel(80, 40, color);
            picture.save(dir.join(file)).unwrap();
        }
        Self(dir)
    }
}

impl Drop for Away {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

impl Tab<'_> {
    /// Another project in this folder, with an empty timeline in front.
    fn another_project(&mut self, root: std::path::PathBuf) {
        let app = self.h.state_mut();
        app.new_project(root);
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        self.node = app.graph().timeline_on(on).unwrap().0;
        app.end_gesture();
        self.h.run_steps(3);
    }

    fn send(&mut self, event: egui::Event) {
        self.h.input_mut().events.push(event);
        self.h.run_steps(3);
    }

    fn paste(&mut self) {
        self.send(egui::Event::Paste("clips".into()));
    }

    /// Draw frames until this is so.
    fn until(&mut self, what: &str, so: impl Fn(&Self) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !so(self) {
            assert!(std::time::Instant::now() < deadline, "never {what}");
            self.h.step();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn sources(&self) -> Vec<Source> {
        let clips = self.timeline().clips();
        clips.map(|c| c.source.clone()).collect()
    }
}

/// **Clips copied in one project bring their files into another**, as nodes do: a file of the
/// same name there is another picture, and one that is there already is used as it is. A patch
/// is a workspace and stays where it is, which is said.
#[test]
fn clips_pasted_into_another_project_bring_their_files() {
    let away = Away::new("paste");
    let mut tab = Tab::new();
    tab.another_project(away.0.join("one"));
    let first = tab.h.state().graph().default_workspace();
    tab.patch = picture_on(tab.h.state_mut(), first);
    let a = Clip::new(ClipId(10), Source::Picture("assets/a.png".into()), 0, 45);
    let mut b = Clip::new(ClipId(11), Source::Picture("assets/b.png".into()), 45, 30);
    b.through = Some(tab.patch);
    let again = Clip::new(ClipId(12), Source::Picture("assets/a.png".into()), 75, 30);
    for file in ["a.png", "b.png"] {
        let app = tab.h.state_mut();
        app.import_asset(&away.0.join(file)).unwrap();
    }
    for clip in [a, b, again, tab.patch_clip(13, 105, 30)] {
        tab.put(clip);
    }
    tab.select(&[10, 11, 12, 13]);
    tab.send(egui::Event::Copy);
    // In its own project a patch is pasted with the rest.
    tab.seek(4.5);
    tab.paste();
    assert_eq!(tab.timeline().clips().count(), 8);
    assert!(tab.h.state_mut().undo());

    // The other has a picture called `a.png` that is not this one, and has `b.png`.
    tab.another_project(away.0.join("two"));
    let app = tab.h.state_mut();
    std::fs::copy(away.0.join("b.png"), away.0.join("a.png")).unwrap();
    let other = app.import_asset(&away.0.join("a.png")).unwrap();
    assert_eq!(other, "assets/a.png");
    let undo = app.undo_len();
    tab.seek(1.0);
    tab.paste();
    tab.until("pasted", |tab| tab.timeline().clips().next().is_some());
    let clips: Vec<_> = tab.timeline().clips().cloned().collect();
    let on: Vec<_> = clips.iter().map(|c| (c.start, c.length)).collect();
    assert_eq!(on, [(30, 45), (75, 30), (105, 30)]);
    let files: Vec<_> = clips.iter().map(|c| c.source.asset().unwrap()).collect();
    assert_eq!(files[0], files[2]);
    assert_eq!(files[1], "assets/a.png", "the file that is here already");
    assert_ne!(files[0], "assets/a.png", "another picture of that name");
    let project = tab.h.state().project();
    let same = |file: &str, was: &str| {
        let was = away.0.join("one").join(was);
        std::fs::read(project.resolve(file)).unwrap() == std::fs::read(was).unwrap()
    };
    assert!(same(files[0], "assets/a.png") && same(files[1], "assets/b.png"));
    let said = tab.h.state().file_status().to_owned();
    assert!(said.contains("pasted with 2 files into assets/"), "{said}");
    assert!(said.contains("1 patch left out"), "{said}");
    // What is shown through a patch comes, and shows as it is.
    assert!(clips.iter().all(|c| c.through.is_none()));
    assert!(said.contains("1 clip is without the patch"), "{said}");
    // One step, and the playhead after them, where the next goes.
    assert_eq!(tab.h.state().undo_len(), undo + 1);
    let node = tab.node;
    let chosen = tab.h.state_mut().desk_mut(node).selected.clone();
    assert_eq!(chosen, clips.iter().map(|c| c.id).collect());
    tab.paste();
    tab.until("pasted again", |tab| tab.timeline().clips().count() == 6);
    let starts: Vec<_> = tab.timeline().clips().map(|c| c.start).collect();
    assert_eq!(starts[3..], [135, 180, 210]);
}

/// Nothing but patches is nothing to paste, and a file that is gone is a clip that is not
/// pasted: both are said.
#[test]
fn what_does_not_come_to_another_project_is_said() {
    let away = Away::new("paste-not");
    let mut tab = chosen();
    tab.send(egui::Event::Copy);
    tab.another_project(away.0.join("two"));
    tab.paste();
    let said = tab.h.state().file_status().to_owned();
    assert!(said.contains("1 patch left out"), "{said}");
    assert!(tab.sources().is_empty());

    let app = tab.h.state_mut();
    let file = app.import_asset(&away.0.join("a.png")).unwrap();
    let words = Source::Text(Words::new("Hello"));
    tab.put(Clip::new(ClipId(10), Source::Picture(file), 0, 30));
    tab.put(Clip::new(ClipId(11), words.clone(), 30, 30));
    tab.select(&[10, 11]);
    tab.send(egui::Event::Copy);
    std::fs::remove_file(away.0.join("two/assets/a.png")).unwrap();
    tab.another_project(away.0.join("three"));
    tab.paste();
    tab.until("pasted", |tab| !tab.sources().is_empty());
    assert_eq!(tab.sources(), [words]);
    let said = tab.h.state().file_status().to_owned();
    assert!(said.contains("could not find assets/a.png"), "{said}");
}

/// **Save as goes on with the same project**, so what was copied in it is still of it, its
/// patches too.
#[test]
fn clips_are_pasted_whole_after_save_as() {
    let away = Away::new("paste-as");
    let mut tab = chosen();
    tab.send(egui::Event::Copy);
    tab.h.state_mut().save_project_as(away.0.join("as"));
    tab.seek(3.0);
    tab.paste();
    assert_eq!(tab.sources(), vec![Source::Output(tab.patch); 2]);
}

/// **A copy follows its file's new name**, as the clip it is of does.
#[test]
fn a_copied_clip_follows_its_files_new_name() {
    let away = Away::new("paste-name");
    let mut tab = Tab::new();
    tab.another_project(away.0.join("one"));
    let app = tab.h.state_mut();
    let file = app.import_asset(&away.0.join("a.png")).unwrap();
    tab.put(Clip::new(ClipId(10), Source::Picture(file), 0, 30));
    tab.select(&[10]);
    tab.send(egui::Event::Copy);
    tab.h.state_mut().rename_file("assets/a.png", "red");
    tab.seek(1.0);
    tab.paste();
    assert_eq!(
        tab.sources(),
        vec![Source::Picture("assets/red.png".into()); 2]
    );

    // Of another project's file by that name it is no copy.
    tab.another_project(away.0.join("two"));
    let app = tab.h.state_mut();
    app.import_asset(&away.0.join("b.png")).unwrap();
    app.rename_file("assets/b.png", "red");
    app.rename_file("assets/red.png", "blue");
    tab.paste();
    tab.until("pasted", |tab| !tab.sources().is_empty());
    assert_eq!(tab.sources(), [Source::Picture("assets/red.png".into())]);
}

/// A video and its own sound: the picture's rows and the sound's volume in one panel.
#[test]
fn a_video_and_its_sound_are_set_together() {
    let mut tab = Tab::new();
    tab.tall();
    let mut picture = Clip::new(ClipId(10), Source::Video("assets/a.mp4".into()), 0, 60);
    let mut sound = Clip::new(ClipId(11), Source::Sound("assets/a.mp4".into()), 0, 60);
    (picture.link, sound.link) = (Some(3), Some(3));
    tab.edit(vec![
        Change::Put {
            row: ROW,
            clip: picture,
        },
        Change::Put {
            row: SOUNDS,
            clip: sound,
        },
    ]);
    let middle = tab.frame().center();
    tab.click(middle);
    assert!(tab.h.query_by_label("a.mp4 Video and sound").is_some());
    type_into(&mut tab, "clip volume ", "0.5");
    near(tab.knob(11, Knob::Volume), 0.5);
    type_into(&mut tab, "clip scale ", "0.5");
    near(tab.knob(10, Knob::Scale), 0.5);
    // Twice as fast is half as long, both of them.
    tab.pick("speed 2x");
    assert_eq!((tab.clip(10).length, tab.clip(11).length), (30, 30));
    assert_eq!((tab.clip(10).speed, tab.clip(11).speed), (2.0, 2.0));
    // The pitch is the sound's, whichever of the two is chosen.
    tab.select(&[10]);
    tab.pick("keep pitch");
    assert_eq!((tab.clip(10).tape, tab.clip(11).tape), (false, true));
    tab.select(&[11]);
    // A sound comes and goes by fading alone.
    assert!(tab.h.query_by_label_contains("choose how it").is_none());
    tab.pick("keep pitch");
    assert!(!tab.clip(11).tape);
    tab.select(&[10, 11]);
    tab.pick("plays Reverse");
    assert_eq!(tab.clip(10).speed, -2.0);
    tab.pick("plays Hold");
    assert_eq!(tab.clip(10).speed, 0.0);
    // How the picture comes in and goes is nothing to its sound.
    for section in ["section Place", "section Look"] {
        tab.pick(section);
    }
    pick(&mut tab, "choose how it comes", "Slide left");
    assert_eq!((tab.clip(10).fade, tab.clip(11).fade), ((15, 0), (0, 0)));
    pick(&mut tab, "choose how it goes", "Slide left");
    assert_eq!((tab.clip(10).fade, tab.clip(11).fade), ((15, 15), (0, 0)));
}

/// The diamond puts a key at the playhead, a number turned elsewhere puts another, the arrows go
/// between them, and the last one taken away leaves the number still.
#[test]
fn a_number_is_given_keys() {
    let mut tab = chosen();
    let size = |tab: &Tab<'_>| tab.h.get_by_label_contains("clip opacity ").rect();
    let was = size(&tab);
    assert!(tab.h.query_by_label("opacity key before").is_none());
    let diamond = tab.rect("opacity key").center();
    tab.click(diamond);
    let keys = |tab: &Tab<'_>| -> Vec<(i64, f32)> {
        let curve = tab.clip(10).curves.get(&Knob::Opacity);
        curve.map_or(Vec::new(), |c| {
            let hundredth = |v: f32| (v * 100.0).round() / 100.0;
            let keys = c.keys().iter();
            keys.map(|k| (k.at, hundredth(k.value))).collect()
        })
    };
    assert_eq!(keys(&tab), [(0, 1.0)]);

    // A second on, frame 30.
    tab.seek(1.0);
    type_into(&mut tab, "clip opacity ", "0.2");
    assert_eq!(keys(&tab), [(0, 1.0), (30, 0.2)]);
    assert_eq!(size(&tab), was, "the row is where it was");

    let before = tab.rect("opacity key before").center();
    tab.click(before);
    tab.h.run_steps(2);
    assert!(tab.h.query_by_label_contains("clip opacity 1.00").is_some());
    assert!(tab.h.query_by_label("opacity key before").is_none());

    // How it leaves this one.
    let diamond = tab.h.get_by_label("opacity key");
    diamond.click_secondary();
    tab.h.run_steps(3);
    tab.h.get_by_label("Straight").click();
    tab.h.run_steps(2);
    let eases = tab.clip(10).curves[&Knob::Opacity].keys();
    assert_eq!(eases[0].ease, Ease::Straight);

    let diamond = tab.rect("opacity key").center();
    tab.click(diamond);
    assert_eq!(keys(&tab), [(30, 0.2)]);
    let after = tab.rect("opacity key after").center();
    tab.click(after);
    tab.h.run_steps(2);
    let diamond = tab.rect("opacity key").center();
    tab.click(diamond);
    assert_eq!(keys(&tab), []);
    near(tab.knob(10, Knob::Opacity), 0.2);
}

/// The speed has the diamond every other number has. Turned at a key, the clip and its sound are
/// as long as that takes, the key stays on its picture, and the playhead on the key.
#[test]
fn the_speed_is_given_keys() {
    let mut tab = Tab::new();
    tab.tall();
    let mut picture = Clip::new(ClipId(10), Source::Video("assets/a.mp4".into()), 0, 60);
    let mut sound = Clip::new(ClipId(11), Source::Sound("assets/a.mp4".into()), 0, 60);
    (picture.link, sound.link) = (Some(3), Some(3));
    let puts = [(ROW, picture), (SOUNDS, sound)];
    let puts = puts.map(|(row, clip)| Change::Put { row, clip });
    tab.edit(puts.to_vec());
    tab.select(&[10]);
    let now = |tab: &Tab<'_>| -> (i64, Vec<(i64, f32)>) {
        let clip = tab.clip(10);
        let ramp = tab.clip(11).ramp();
        assert_eq!((clip.length, clip.ramp()), (tab.clip(11).length, ramp));
        let keys = clip.ramp().into_iter().flat_map(Curve::keys);
        (clip.length, keys.map(|k| (k.at, k.value)).collect())
    };
    let diamond = tab.rect("speed key").center();
    tab.click(diamond);
    assert_eq!(now(&tab), (60, vec![(0, 1.0)]));

    // Half way, a second on. From 1 to 2 the 30 frames of the source are 20, and the 30 after
    // it 15.
    tab.seek(1.0);
    type_into(&mut tab, "clip speed ", "2");
    assert_eq!(now(&tab), (35, vec![(0, 1.0), (20, 2.0)]));
    let on_it = tab.h.get_by_label("speed key").accesskit_node().toggled();
    assert_eq!(on_it, Some(egui::accesskit::Toggled::True));
    assert!(tab.h.query_by_label_contains("clip speed 2.00").is_some());
    assert_eq!(tab.clip(10).second_at(20, tab.timeline().fps), 1.0);
    tab.snapshot("timeline_panel_ramp");
    // The one step takes it back.
    tab.h.state_mut().undo();
    tab.h.run_steps(2);
    assert_eq!(now(&tab), (60, vec![(0, 1.0)]));

    // One of the plain speeds is all of it at that.
    tab.h.get_by_label("speed 0.5x").click();
    tab.h.run_steps(2);
    assert_eq!((now(&tab), tab.clip(10).speed), ((120, vec![]), 0.5));
    // One that is held has nowhere to put one.
    tab.h.get_by_label("plays Hold").click();
    tab.h.run_steps(2);
    assert!(tab.h.query_by_label("speed key").is_none());
}

/// **The speed turned at every pass is the one key's**: the key goes on to another frame each
/// time and the playhead comes after it, later than the next turn.
#[test]
fn the_speed_is_turned_at_every_pass() {
    use egui::{Key, Modifiers};
    let mut tab = Tab::new();
    tab.tall();
    let mut clip = Clip::new(ClipId(10), Source::Video("assets/a.mp4".into()), 0, 60);
    for at in [0, 30] {
        clip.key(Knob::Speed, at);
    }
    tab.put(clip);
    tab.select(&[10]);
    tab.seek(1.0);
    let keyed = |tab: &Tab<'_>| {
        let clip = tab.clip(10);
        let keys = clip.curves[&Knob::Speed].keys();
        assert_eq!(keys.len(), 2, "{keys:?}");
        let seen = clip.second_at(keys[1].at, tab.timeline().fps);
        // As near as the frames of the timeline are, each this much of the source.
        let frame = f64::from(keys[1].value) / 30.0;
        assert!((seen - 1.0).abs() < 0.51 * frame, "{seen}: {keys:?}");
        keys[1].value
    };
    let number = tab.h.get_by_label_contains("clip speed ").rect().center();
    tab.move_to(number);
    tab.h.step();
    // Each is one of the 240 steps from a sixteenth to 16.
    for turn in 1..=40 {
        tab.h.key_press_modifiers(Modifiers::NONE, Key::ArrowUp);
        tab.h.step();
        near(keyed(&tab), 256_f32.powf(turn as f32 / 240.0));
    }
    // By a hand, and further each time.
    let mut last = keyed(&tab);
    tab.button(number, true);
    tab.h.step();
    for by in 1..=20 {
        tab.move_to(number + vec2(12.0 * by as f32, 0.0));
        tab.h.step();
        let now = keyed(&tab);
        assert!(now > last || by == 1, "{by}: {last} and then {now}");
        last = now;
    }
    tab.button(number, false);
    tab.h.run_steps(3);
    assert!(keyed(&tab) == last && last > 2.0, "{last}");
    let on_it = tab.h.get_by_label("speed key").accesskit_node().toggled();
    assert_eq!(on_it, Some(egui::accesskit::Toggled::True));

    // With the playhead on another, it is that one's.
    tab.seek(0.0);
    tab.h.key_press_modifiers(Modifiers::NONE, Key::ArrowUp);
    tab.h.run_steps(3);
    assert_eq!(keyed(&tab), last);
    assert!(tab.clip(10).knob(Knob::Speed, 0) > 1.01);
}

/// **A speed turned a little at a time comes to the length it would be at once**: no step of
/// these is half a frame of the clip.
#[test]
fn a_speed_turned_by_steps_is_as_long_as_at_once() {
    use egui::{Key, Modifiers};
    let mut tab = Tab::new();
    tab.tall();
    let clip = |id, start| {
        let source = Source::Video("assets/a.mp4".into());
        Clip::new(ClipId(id), source, start, 10)
    };
    tab.put(clip(10, 0));
    tab.put(clip(11, 20));
    for id in [10, 11] {
        tab.select(&[id]);
        let number = tab.h.get_by_label_contains("clip speed ").rect().center();
        tab.move_to(number);
        tab.h.step();
        // 30 of the 240 steps from a sixteenth to 16 are from 1 to 2.
        for _ in 0..30 {
            tab.h.key_press_modifiers(Modifiers::NONE, Key::ArrowUp);
            tab.h.step();
        }
        let clip = tab.clip(id);
        near(clip.speed as f32, 2.0);
        assert_eq!((clip.start, clip.length), (20 * i64::from(id - 10), 5));
    }
    // What is clicked next goes on from there.
    tab.h.get_by_label("plays Reverse").scroll_to_me();
    tab.h.run_steps(8);
    tab.h.get_by_label("plays Reverse").click();
    tab.h.run_steps(2);
    near(tab.clip(11).speed as f32, -2.0);
    assert_eq!((tab.clip(10).length, tab.clip(11).length), (5, 5));
}

/// **A tick cleans the voice of every sound chosen**, by half at first, and a number beside it says
/// by how much.
#[test]
fn a_voice_is_cleaned_by_a_tick() {
    let mut tab = Tab::new();
    let picture = Clip::new(ClipId(10), Source::Video("assets/a.mp4".into()), 0, 100);
    let sound = |id, at| Clip::new(ClipId(id), Source::Sound("assets/a.mp4".into()), at, 100);
    let puts = [
        (ROW, picture),
        (SOUNDS, sound(11, 0)),
        (SOUNDS, sound(12, 100)),
    ];
    let puts = puts.map(|(row, clip)| Change::Put { row, clip });
    tab.edit(puts.to_vec());
    tab.select(&[10]);
    assert!(tab.h.query_by_label("clean voice").is_none());

    tab.select(&[10, 11]);
    let steps = tab.h.state().undo_len();
    assert!(tab.h.query_by_label("clean voice amount 0.50").is_none());
    let before = tab.h.get_by_label("section Time").rect();
    tab.h.get_by_label("clean voice").click();
    tab.h.run_steps(2);
    let clean = |tab: &Tab<'_>| [10, 11, 12].map(|id| tab.clip(id).clean);
    assert_eq!(clean(&tab), [None, Some(0.5), None]);
    let name = tab.h.state().undo_name();
    assert_eq!(
        (name.as_deref(), tab.h.state().undo_len()),
        (Some("Clean voice"), steps + 1)
    );
    assert_eq!(
        tab.h.get_by_label("section Time").rect(),
        before,
        "nothing moves"
    );
    type_into(&mut tab, "clean voice amount ", "0.75");
    assert_eq!(clean(&tab), [None, Some(0.75), None]);
    tab.snapshot("timeline_panel_clean");

    // With one that is not, all of them are, each by what it was.
    tab.select(&[11, 12]);
    tab.h.get_by_label("clean voice").click();
    tab.h.run_steps(2);
    assert_eq!(clean(&tab), [None, Some(0.75), Some(0.5)]);
    tab.h.get_by_label("clean voice").click();
    tab.h.run_steps(2);
    assert_eq!(clean(&tab), [None; 3]);
}

/// **A ramp is chosen by its picture**, for the clip and the sound that is linked to it, in one
/// step.
#[test]
fn a_ramp_is_chosen_by_its_picture() {
    let mut tab = Tab::new();
    tab.tall();
    let mut picture = Clip::new(ClipId(10), Source::Video("assets/a.mp4".into()), 0, 100);
    let mut sound = Clip::new(ClipId(11), Source::Sound("assets/a.mp4".into()), 0, 100);
    (picture.link, sound.link) = (Some(3), Some(3));
    let puts = [(ROW, picture), (SOUNDS, sound)];
    let puts = puts.map(|(row, clip)| Change::Put { row, clip });
    tab.edit(puts.to_vec());
    tab.select(&[10]);
    assert!(tab.h.query_by_label("choose ramp Even").is_some());
    let steps = tab.h.state().undo_len();
    pick(&mut tab, "choose ramp", "ramp Slow down");
    let values = |tab: &Tab<'_>, id| -> Vec<f32> {
        let keys = tab.clip(id).ramp().into_iter().flat_map(Curve::keys);
        keys.map(|key| key.value).collect()
    };
    // From 2 to a half over 100 frames is 124.25, and the clip plays 100 as it did.
    for id in [10, 11] {
        assert_eq!(tab.clip(id).length, 100);
        let [fast, slow] = values(&tab, id)[..] else {
            panic!("two keys");
        };
        near(fast, 200.0 / 124.25);
        near(slow, 50.0 / 124.25);
    }
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    let name = tab.h.state().undo_name();
    assert_eq!(name.as_deref(), Some("Change ramp"));
    assert!(tab.h.query_by_label("choose ramp Slow down").is_some());

    // Another is over the same frames, and none is the speed there was.
    let row = tab.h.get_by_label_contains("choose ramp").rect();
    tab.click(row.center());
    tab.snapshot("timeline_panel_ramps");
    tab.h.get_by_label("ramp Slow in the middle").click();
    tab.h.run_steps(2);
    assert_eq!((values(&tab, 10).len(), tab.clip(10).length), (4, 100));
    type_into(&mut tab, "clip length ", "2");
    assert!(tab.h.query_by_label("choose ramp Keys").is_some());
    tab.h.state_mut().undo();
    tab.h.run_steps(2);
    pick(&mut tab, "choose ramp", "ramp Even");
    for id in [10, 11] {
        let clip = tab.clip(id);
        assert_eq!((clip.ramp(), clip.speed, clip.length), (None, 1.0, 100));
    }
    assert!(tab.h.query_by_label("choose ramp Even").is_some());
}

/// **While the timeline ripples what is after a clip goes along with its speed**, live, and all of
/// a drag is one step.
#[test]
fn what_is_after_goes_along_with_the_speed_while_it_ripples() {
    let mut tab = Tab::new();
    tab.tall();
    let node = tab.node;
    tab.h.state_mut().desk_mut(node).ripple(true);
    let clip = |id: u32| {
        let source = Source::Video("assets/a.mp4".into());
        Clip::new(ClipId(id), source, i64::from(id - 10) * 30, 30)
    };
    for id in [10, 11, 12] {
        tab.put(clip(id));
    }
    let places = |tab: &Tab<'_>| {
        let places = [10, 11, 12]
            .map(|id| tab.clip(id))
            .map(|c| (c.start, c.end()));
        assert_eq!([places[0].1, places[1].1], [places[1].0, places[2].0]);
        places.map(|(start, end)| end - start)
    };
    tab.select(&[10, 11]);
    tab.h.get_by_label("speed 0.5x").click();
    tab.h.run_steps(2);
    assert_eq!(places(&tab), [60, 60, 30]);

    let steps = tab.h.state().undo_len();
    let number = tab.h.get_by_label_contains("clip speed ").rect().center();
    let far = number + vec2(400.0, 0.0);
    tab.drag(number, &[number.lerp(far, 0.3), number.lerp(far, 0.7), far]);
    let [first, second, third] = places(&tab);
    assert!(first < 30 && first == second && third == 30, "{first}");
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    assert!(tab.h.state_mut().undo());
    tab.h.run_steps(2);
    assert_eq!(places(&tab), [60, 60, 30]);

    // A key in each where the playhead is in it, or at its end nearest that.
    tab.seek(2.5);
    tab.click(tab.rect("speed key").center());
    let keys = |id| {
        let clip = tab.clip(id);
        clip.ramp().map(|ramp| ramp.keys()[0].at)
    };
    assert_eq!([10, 11, 12].map(keys), [Some(59), Some(15), None]);
}

/// A handle dragged with the playhead on a number that moves puts a key there, and leaves the
/// ones that do not move as they were.
#[test]
fn a_drag_puts_a_key_at_the_playhead() {
    let mut tab = chosen();
    let mut clip = tab.clip(10).clone();
    clip.key(Knob::X, 0);
    tab.put(clip);
    tab.seek(2.0);
    let unit = tab.frame().height() / 2.0;
    let from = tab.frame().center() + vec2(30.0, 20.0);
    tab.shift(true);
    let to = from + vec2(unit * 0.5, unit * 0.5);
    tab.drag(from, &[from + vec2(20.0, 20.0), to]);
    tab.shift(false);
    let clip = tab.clip(10);
    near(clip.knob(Knob::X, 0), 0.0);
    near(clip.knob(Knob::X, 60), 0.5);
    assert_eq!(clip.curves[&Knob::X].keys().len(), 2);
    assert!(!clip.curves.contains_key(&Knob::Y));
    near(clip.knob(Knob::Y, 0), -0.5);
}

/// A right-click on a number offers its default, which takes its keys with it.
#[test]
fn a_number_goes_back_to_its_default() {
    let mut tab = chosen();
    let mut clip = tab.clip(10).clone();
    clip.set(Knob::Scale, 0.5);
    clip.key(Knob::Scale, 0);
    tab.put(clip);
    let number = tab.h.get_by_label_contains("clip scale ").rect().center();
    tab.secondary(number);
    tab.h.get_by_label("Default").click();
    tab.h.run_steps(2);
    near(tab.knob(10, Knob::Scale), 1.0);
    assert!(tab.clip(10).curves.is_empty());
    assert!(tab.h.query_by_label("Default").is_none());
}

/// **A key pressed while a list or a menu of the panel's is up is not the clips'**, and `Escape`
/// shuts it.
#[test]
fn keys_are_not_the_clips_while_a_list_is_up() {
    let mut tab = chosen();
    tab.seek(1.0);
    let before = Arc::clone(tab.timeline());
    let kept = |tab: &mut Tab<'_>, what: &str| {
        for key in [egui::Key::S, egui::Key::Delete, egui::Key::OpenBracket] {
            tab.key(key);
            assert_eq!(tab.timeline(), &before, "{key:?} with {what} up");
        }
        tab.key(egui::Key::Escape);
        tab.h.run_steps(2);
    };
    let of_clip = |tab: &Tab<'_>| tab.h.query_by_label_contains("clip scale ").is_some();

    tab.h.get_by_label_contains("choose fit").click();
    tab.h.run_steps(2);
    kept(&mut tab, "a list");
    assert!(tab.h.query_by_label(Fit::Own.label()).is_none(), "shut");
    assert!(of_clip(&tab), "the clip is still chosen");

    let number = tab.h.get_by_label_contains("clip scale ").rect().center();
    tab.secondary(number);
    assert!(tab.h.query_by_label("Default").is_some());
    tab.move_to(pos2(2.0, 2.0));
    kept(&mut tab, "a number's menu");
    assert!(tab.h.query_by_label("Default").is_none(), "shut");
    assert!(of_clip(&tab), "the clip is still chosen");

    tab.select(&[]);
    tab.h.get_by_label_contains("timeline size").click();
    tab.h.run_steps(2);
    kept(&mut tab, "the sizes");

    tab.key(egui::Key::S);
    assert_eq!(tab.timeline().clips().count(), 2, "with none up, it cuts");
}

/// With the pointer on a number the keys that play still do. Those that edit wait, and its own are
/// its own.
#[test]
fn a_timeline_plays_with_the_pointer_on_a_number() {
    use egui::Key;
    let mut tab = chosen();
    tab.seek(1.0);
    let before = Arc::clone(tab.timeline());
    let number = tab.h.get_by_label_contains("clip scale ").rect().center();
    tab.move_to(number);
    tab.h.run_steps(2);
    let goes = |tab: &Tab<'_>| tab.h.query_by_label("Pause").is_some();
    for (key, playing) in [
        (Key::Space, true),
        (Key::Space, false),
        (Key::L, true),
        (Key::K, false),
        (Key::J, true),
        (Key::K, false),
    ] {
        tab.key(key);
        assert_eq!(goes(&tab), playing, "{key:?}");
    }
    for key in [Key::S, Key::Delete, Key::T, Key::M] {
        tab.key(key);
        assert_eq!(tab.timeline(), &before, "{key:?}");
    }
    tab.key(Key::ArrowUp);
    assert!(
        tab.knob(10, Knob::Scale) > before.clip(ClipId(10)).unwrap().knob(Knob::Scale, 0),
        "an arrow is the number's"
    );
    tab.move_to(pos2(2.0, 2.0));
    tab.key(Key::S);
    assert_eq!(tab.timeline().clips().count(), 2);
}

/// A picture as it is, a dot of it to a dot of the frame: 640×360 in 1920×1080 is a third of it.
#[test]
fn a_picture_at_its_own_size_has_its_handles_there() {
    let mut tab = chosen();
    tab.size_patch(640, 360);
    tab.h.get_by_label_contains("choose fit").click();
    tab.h.run_steps(3);
    tab.h.get_by_label(Fit::Own.label()).click();
    tab.h.run_steps(2);
    assert_eq!(tab.clip(10).fit, Fit::Own);
    let frame = tab.frame();
    let corner = frame.center() + frame.size() / 6.0;
    at(tab.rect("scale bottom right").center(), corner);
}

/// The one text clip there is, once its words have been drawn.
fn lettered(tab: &mut Tab<'_>) -> Rect {
    let by = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while tab.h.query_by_label("scale top left").is_none() {
        assert!(std::time::Instant::now() < by, "the words were never drawn");
        std::thread::sleep(std::time::Duration::from_millis(5));
        tab.h.step();
    }
    let corner = |name: &str| tab.rect(name).center();
    Rect::from_min_max(corner("scale top left"), corner("scale bottom right"))
}

fn said(tab: &Tab<'_>) -> String {
    let mut clips = tab.timeline().clips();
    let clip = clips.find_map(|c| match &c.source {
        Source::Text(words) => Some(words.text.clone()),
        _ => None,
    });
    clip.expect("a text clip")
}

#[test]
fn words_are_typed_as_they_are_added_and_their_handles_go_round_them() {
    let mut tab = Tab::new();
    tab.key(egui::Key::T);
    tab.h.run_steps(2);
    assert_eq!(said(&tab), "Text");
    // All of it is selected, so the first letter takes its place.
    for letter in ["H", "i"] {
        let typed = egui::Event::Text(letter.to_owned());
        tab.h.input_mut().events.push(typed);
        tab.h.run_steps(2);
    }
    assert_eq!(said(&tab), "Hi");
    // `Escape` leaves the box, and the clip stays chosen until the next.
    let chosen = |tab: &mut Tab<'_>| {
        let node = tab.node;
        tab.h.state_mut().desk_mut(node).selected.len()
    };
    tab.key(egui::Key::Escape);
    tab.h.run_steps(2);
    assert_eq!(chosen(&mut tab), 1);

    let frame = tab.frame();
    let small = lettered(&mut tab);
    at(small.center(), frame.center());
    assert!(small.width() < frame.width() * 0.2, "{small} in {frame}");
    assert!(small.height() < frame.height() * 0.2, "{small} in {frame}");
    tab.key(egui::Key::Escape);
    tab.h.run_steps(2);
    assert_eq!(chosen(&mut tab), 0);
}

/// The click that takes words up is not a click away from their box: what is typed after it takes
/// their place, from the picture, from the rows and from the button that adds them.
#[test]
fn a_double_click_on_words_types_over_them() {
    let mut tab = Tab::new();
    let button = tab.rect("Text at the playhead").center();
    tab.click(button);
    let letter = |tab: &mut Tab<'_>, letter: &str| {
        let typed = egui::Event::Text(letter.to_owned());
        tab.h.input_mut().events.push(typed);
        tab.h.run_steps(2);
    };
    let twice = |tab: &mut Tab<'_>, at: Pos2| {
        tab.move_to(at);
        tab.h.step();
        for pressed in [true, false, true, false] {
            tab.button(at, pressed);
        }
        tab.h.run_steps(3);
    };
    letter(&mut tab, "A");
    assert_eq!(said(&tab), "A");
    tab.key(egui::Key::Escape);
    let over = lettered(&mut tab).center();
    twice(&mut tab, over);
    letter(&mut tab, "B");
    assert_eq!(said(&tab), "B");
    tab.key(egui::Key::Escape);
    let clip = tab.h.get_by_label_contains("B, Picture").rect().center();
    twice(&mut tab, clip);
    letter(&mut tab, "C");
    assert_eq!(said(&tab), "C");
}

/// A patch draws words on the whole frame, so that is what the handles of words shown through one
/// go round.
#[test]
fn words_through_a_patch_have_the_handles_of_the_frame() {
    let mut tab = Tab::new();
    let words = Source::Text(Words::new("Hello"));
    tab.put(Clip::new(ClipId(10), words, 0, 90));
    tab.select(&[10]);
    let frame = tab.frame();
    let bare = lettered(&mut tab);
    assert!(bare.width() < frame.width() * 0.5);
    let (node, on) = (tab.node, tab.h.state().active_workspace().unwrap());
    tab.h.state_mut().make_patch_of(node, ClipId(10));
    tab.h.state_mut().open_workspace(on);
    tab.h.run_steps(3);
    let whole = lettered(&mut tab);
    at(whole.left_top(), frame.left_top());
    at(whole.right_bottom(), frame.right_bottom());
}

/// Words shown larger are drawn larger, and the handles are round what is shown.
#[test]
fn the_handles_go_round_words_of_any_scale() {
    let mut tab = Tab::new();
    let words = Source::Text(Words::new("Gorse"));
    let mut clip = Clip::new(ClipId(10), words, 0, 150);
    tab.put(clip.clone());
    tab.select(&[10]);
    let small = lettered(&mut tab);
    clip.set(Knob::Scale, 2.5);
    tab.put(clip);
    let fine = |tab: &Tab<'_>| {
        let layers = &tab.h.state().snapshot().layers.get(&tab.node)?.layers;
        Some(layers.first()?.shot.fine)
    };
    tab.until("drew them larger", |tab| fine(tab) == Some(2.5));
    let large = lettered(&mut tab);
    at(large.center(), small.center());
    let off = large.size() / small.size() - egui::vec2(2.5, 2.5);
    assert!(off.length() < 0.1, "{small} to {large}");
}

/// The picture has the marks every picture has: its window is the timeline's own.
#[test]
fn the_picture_pops_out() {
    let mut tab = Tab::new();
    let middle = tab.frame().center();
    tab.move_to(middle);
    tab.h.run_steps(2);
    let name = format!("pop out timeline{}", tab.node);
    let mark = tab.rect(&name).center();
    assert!(tab.frame().contains(mark));
    tab.click(mark);
    let popped = tab.h.state().popped_out();
    assert_eq!(popped.len(), 1);
    assert!(popped[0].picture.is(tab.node, None));
}

/// A patch that reads the mouse can only answer now: the mark beside Export says so, as an
/// Output's does, and its popup names what it is.
#[test]
fn export_warns_of_what_a_render_cannot_step() {
    let mut tab = Tab::new();
    let clip = tab.patch_clip(10, 0, 60);
    tab.put(clip);
    tab.export();
    let mark = format!("timeline{}.live", tab.node);
    assert!(tab.h.query_by_label(&mark).is_none());
    let first = tab.h.state().graph().default_workspace();
    let app = tab.h.state_mut();
    let mouse = common::add_on(app, "mouseinput", first);
    let board = app
        .graph()
        .iter()
        .find(|(_, n)| n.def.slug == "checkerboard");
    let board = board.expect("the patch's own").0;
    common::connect(app, (mouse, "x"), (board, "frequency"));
    tab.h.run_steps(2);
    let at = tab.rect(&mark).center();
    tab.click(at);
    assert!(tab.h.query_by_label_contains("Mouse").is_some());
}

/// Open a list and choose from it.
fn pick(tab: &mut Tab<'_>, list: &str, choice: &str) {
    tab.h.get_by_label_contains(list).click();
    tab.h.run_steps(3);
    tab.h.get_by_label(choice).click();
    tab.h.run_steps(2);
}

/// Open a swatch and type a color into its picker.
fn paint(tab: &mut Tab<'_>, swatch: &str, typed_in: &str) {
    let swatch = tab.h.get_by_label_contains(swatch).rect().center();
    tab.click(swatch);
    let fields = tab.h.query_all_by_role(egui::accesskit::Role::TextInput);
    let mut fields = fields.collect::<Vec<_>>().into_iter();
    let hex = |n: &egui_kittest::Node<'_>| n.value().is_some_and(|v| v.starts_with('#'));
    fields.find(hex).expect("the picker's field").focus();
    drop(fields);
    tab.h.step();
    tab.h
        .key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    tab.h.step();
    let typed = egui::Event::Text(typed_in.to_owned());
    tab.h.input_mut().events.push(typed);
    tab.h.step();
    tab.key(egui::Key::Enter);
    tab.click(swatch);
}

/// **A color clip has its color first**, and becomes a gradient and a plain one again.
#[test]
fn a_color_is_set_in_the_panel() {
    use supersilvia::timeline::paint::Paint;
    let mut tab = Tab::new();
    let color = Source::Color(Paint::default());
    tab.put(Clip::new(ClipId(10), color.clone(), 0, 60));
    tab.put(Clip::new(ClipId(11), color, 60, 60));
    tab.select(&[10]);
    let of = |tab: &Tab<'_>, id| match &tab.clip(id).source {
        Source::Color(paint) => paint.clone(),
        other => panic!("{other:?}"),
    };
    let first = tab.rect("section Color").min.y;
    assert!(first < tab.rect("section Place").min.y);
    // It fills the frame, so there is no Fit to choose.
    assert!(tab.h.query_by_label_contains("choose fit").is_none());
    let frame = tab.frame();
    at(tab.rect("scale top left").center(), frame.left_top());

    paint(&mut tab, "clip color", "ff8000ff");
    let orange = Ink([255, 128, 0, 255]);
    assert_eq!(of(&tab, 10).color, orange);
    assert!(tab.h.query_by_label_contains("second color").is_none());
    // A gradient goes to black until it is told, from the top to the foot.
    tab.h.get_by_label("fill Gradient").click();
    tab.h.run_steps(2);
    let black = Ink([0, 0, 0, 255]);
    let is = Paint {
        color: orange,
        to: Some(black),
        turn: 750,
    };
    assert_eq!(of(&tab, 10), is);
    paint(&mut tab, "clip second color", "0000ff80");
    assert_eq!(of(&tab, 10).to, Some(Ink([0, 0, 255, 128])));
    type_into(&mut tab, "gradient direction ", "0.125");
    assert_eq!(of(&tab, 10).turn, 125);

    tab.snapshot("timeline_color");
    // With both chosen each keeps what was not asked of it.
    tab.select(&[10, 11]);
    paint(&mut tab, "clip color", "ffffffff");
    assert_eq!((of(&tab, 10).turn, of(&tab, 11).to), (125, None));
    assert_eq!(
        (of(&tab, 10).color, of(&tab, 11).color),
        (Ink([255; 4]), Ink([255; 4]))
    );
    tab.h.get_by_label("fill Plain").click();
    tab.h.run_steps(2);
    assert_eq!((of(&tab, 10).to, of(&tab, 10).turn), (None, 125));
}

/// How a picture comes in is beside how long it takes, and one given to a clip with no fade is
/// given half a second to be seen in.
#[test]
fn a_picture_comes_in_and_goes_its_own_way() {
    let mut tab = chosen();
    assert!(tab.h.query_by_label("keep pitch").is_none(), "a patch");
    pick(&mut tab, "choose how it comes", "Slide left");
    pick(&mut tab, "choose how it goes", "Pop");
    let clip = tab.clip(10);
    assert_eq!((clip.comes, clip.goes), (Way::SlideLeft, Way::Pop));
    assert_eq!(clip.fade, (15, 15));
    type_into(&mut tab, "clip fade in ", "0.2");
    pick(&mut tab, "choose how it comes", "Rise");
    assert_eq!(tab.clip(10).fade, (6, 15), "one with a length keeps it");
    // The handles stay on where it rests, in the middle of its coming in.
    tab.seek(0.0);
    let corner = tab.frame().left_top();
    at(tab.rect("scale top left").center(), corner);
}

#[test]
fn a_transition_is_chosen_where_two_clips_meet() {
    let mut tab = Tab::new();
    let clips = [(10, 0, 60), (11, 60, 60), (12, 150, 60)];
    let clips = clips.map(|(id, start, length)| Change::Put {
        row: ROW,
        clip: tab.patch_clip(id, start, length),
    });
    tab.edit(clips.to_vec());
    let place = |tab: &Tab<'_>, id| (tab.clip(id).start, tab.clip(id).end());
    let choose = |tab: &mut Tab<'_>, way: &str| {
        tab.h.get_by_label_contains("choose method").click();
        tab.h.run_steps(3);
        tab.h.get_by_label(way).click();
        tab.h.run_steps(2);
    };
    let middle = tab.frame().center();
    // Neither the first nor one with a gap before it meets another.
    for second in [0.5, 6.0] {
        tab.seek(second);
        tab.click(middle);
        assert!(tab.h.query_by_label("section Transition").is_none());
    }
    tab.seek(3.0);
    tab.click(middle);
    assert!(tab.h.query_by_label("choose method Cut").is_some());
    // Half a second about the cut, and as much from there on as is asked.
    choose(&mut tab, "Radial wipe");
    assert_eq!(tab.clip(11).enter, Enter::Mixed(Method::RadialWipe));
    assert_eq!((place(&tab, 10), place(&tab, 11)), ((0, 68), (53, 120)));
    type_into(&mut tab, "transition lasts", "1");
    assert_eq!((place(&tab, 10), place(&tab, 11)), ((0, 75), (45, 120)));
    choose(&mut tab, "Push left");
    assert_eq!(tab.clip(11).enter, Enter::Moved(Crossing::PushLeft));
    assert_eq!(place(&tab, 11), (45, 120), "as long as it was");
    choose(&mut tab, "Cut");
    assert_eq!((place(&tab, 10), place(&tab, 11)), ((0, 60), (60, 120)));
}

#[test]
fn the_timeline_is_set_with_nothing_selected() {
    let mut tab = Tab::new();
    let clip = tab.patch_clip(10, 0, 60);
    tab.put(clip);
    assert!(tab.h.query_by_label("Length 0:02 (60 frames)").is_some());
    tab.h.get_by_label("loop On").click();
    tab.h.run_steps(2);
    assert!(tab.timeline().looping);
    tab.h
        .get_by_label_contains("choose frames a second")
        .click();
    tab.h.run_steps(3);
    tab.h.get_by_label("25").click();
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().fps, Fps::whole(25));
    assert_eq!(tab.clip(10).length, 50, "two seconds still");
    let size = tab.h.get_by_label_contains("timeline size").rect();
    tab.click(size.center());
    tab.h.run_steps(2);
    tab.h.get_by_label("timeline size Square").click();
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().frame, (1080, 1080));
    // The Output's own rows are the ones a node has, less Render, which is Export's.
    let own = |key: &str| format!("timeline{}.{key}", tab.node);
    for key in ["show_a", "show_b", "snap", "recording", "send"] {
        assert!(tab.h.query_by_label(&own(key)).is_some(), "{key}");
    }
    assert!(tab.h.query_by_label(&own("offline")).is_none());
}

#[test]
fn a_preset_fills_in_the_rest_and_can_be_put_back() {
    let mut tab = Tab::new();
    let clip = tab.patch_clip(10, 0, 60);
    tab.put(clip);
    tab.export();
    let writer = |tab: &Tab<'_>| {
        let node = tab.h.state().graph().get(tab.node).unwrap();
        node.option("writer").to_owned()
    };
    let steps = tab.h.state().undo_len();
    tab.h.get_by_label("export upright video").click();
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().frame, (1080, 1920));
    assert_eq!(writer(&tab), "video");
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    assert!(tab.h.query_by_label("The timeline was 1920×1080").is_some());

    // From the timeline's own frame, not from the last preset's: 640 along its longest side.
    tab.h.get_by_label("export gif").click();
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().frame, (640, 360));
    assert_eq!(writer(&tab), "gif");
    // All of it still to be changed by hand below: here, what it is saved as.
    let select = format!("timeline{}.writer", tab.node);
    tab.h.get_by_label_contains(&select).click();
    tab.h.run_steps(2);
    tab.h.get_by_label("PNG sequence").click();
    tab.h.run_steps(2);
    assert_eq!(writer(&tab), "png");
    tab.h.get_by_label("export transparent").click();
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().frame, (1920, 1080));
    assert_eq!(writer(&tab), "png");
    tab.h.get_by_label("export upright video").click();
    tab.h.run_steps(2);
    tab.h.get_by_label("put the frame back").click();
    tab.h.run_steps(2);
    assert_eq!(tab.timeline().frame, (1920, 1080));

    // A clip chosen is what the panel is for.
    let middle = tab.frame().center();
    tab.click(middle);
    assert!(tab.h.query_by_label("export gif").is_none());
}

/// The button starts a render of the timeline and then stops it, and the row under it says how it
/// ended. No GPU draws here, so it is stopped at its first frame.
#[test]
fn export_starts_a_render_and_says_how_it_ended() {
    let mut tab = Tab::new();
    tab.export();
    let said = |tab: &Tab<'_>, words: &str| tab.h.query_by_label(words).is_some();
    assert!(said(&tab, "exported Nothing is on the timeline yet"));
    let clip = tab.patch_clip(10, 0, 60);
    tab.put(clip);
    assert!(tab.h.query_by_label_contains("exported").is_none());
    // Named by the tab it is on.
    let file = tab.h.state().render_settings_of(tab.node).unwrap();
    let file = file.destination.file_name().unwrap().to_owned();
    assert_eq!(file.to_string_lossy(), "Timeline 1-001.mp4");
    let button = tab.rect(&format!("timeline{}.render", tab.node)).center();
    tab.click(button);
    assert!(tab.h.state().rendering());
    // Nothing on the picture is taken hold of while it is being drawn into a file.
    tab.select(&[10]);
    assert!(tab.h.query_by_label("turn").is_none());
    tab.select(&[]);
    tab.export();
    tab.click(button);
    for _ in 0..200 {
        tab.h.step();
        if !tab.h.state().rendering() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    tab.h.step();
    assert!(said(&tab, "exported Canceled"));
}

#[test]
fn a_timeline_folds_the_mixer_and_a_patch_keeps_its_own() {
    let mut tab = Tab::new();
    assert!(tab.h.query_by_label("Show Main Mixer").is_some());
    let first = tab.h.state().graph().default_workspace();
    let on = tab.h.state().active_workspace().unwrap();
    let front = |tab: &mut Tab<'_>, on| {
        let active = supersilvia::project::Active::Workspace(on);
        tab.h.state_mut().activate(active);
        tab.h.run_steps(2);
    };
    front(&mut tab, first);
    assert!(tab.h.query_by_label("Hide Main Mixer").is_some());
    front(&mut tab, on);
    tab.h.get_by_label("Show Main Mixer").click();
    tab.h.run_steps(2);
    assert!(tab.h.query_by_label("Hide Main Mixer").is_some());
    front(&mut tab, first);
    tab.h.get_by_label("Hide Main Mixer").click();
    tab.h.run_steps(2);
    front(&mut tab, on);
    assert!(tab.h.query_by_label("Hide Main Mixer").is_some());
}

/// The Main Input is open beside a new timeline, for its Media, and folded beside a patch.
#[test]
fn the_media_is_open_beside_a_timeline() {
    let mut h = Harness::builder()
        .with_size(vec2(1400.0, 900.0))
        .build_eframe(|cc| App::new(cc, supersilvia::preferences::Store::in_memory()));
    h.step();
    assert!(h.query_by_label("Show Main Input").is_some());
    h.state_mut().add_workspace(WorkspaceKind::Timeline);
    h.run_steps(2);
    assert!(h.query_by_label("Hide Main Input").is_some());
    assert!(h.query_by_label("search media").is_some());
    let first = h.state().graph().default_workspace();
    let active = supersilvia::project::Active::Workspace(first);
    h.state_mut().activate(active);
    h.run_steps(2);
    assert!(h.query_by_label("Show Main Input").is_some());
}

#[test]
fn the_line_under_the_picture_is_dragged_and_put_back() {
    let mut tab = Tab::new();
    let picture = |tab: &Tab<'_>| tab.rect("timeline picture");
    let was = picture(&tab);
    let line = tab.rect("picture height").center();
    near(line.y, was.max.y);
    tab.drag(line, &[line - vec2(0.0, 40.0), line - vec2(0.0, 100.0)]);
    assert!((picture(&tab).height() - (was.height() - 100.0)).abs() < 1.0);
    // To the top puts the picture away, and what is left of the line brings it out.
    let line = tab.rect("picture height").center();
    let top = pos2(line.x, was.min.y + 5.0);
    tab.drag(line, &[line - vec2(0.0, 40.0), top]);
    assert!(tab.h.query_by_label("timeline picture").is_none());
    let line = tab.rect("picture height").center();
    tab.move_to(line);
    for pressed in [true, false, true, false] {
        tab.button(line, pressed);
    }
    tab.h.run_steps(2);
    assert_eq!(picture(&tab), was);
}

/// The tab in both looks: a clip chosen, one of two that overlap, with a number that moves;
/// nothing chosen; and Export.
fn looks(name: &str, theme: Option<Theme>) {
    let mut tab = Tab::in_theme(theme);
    let first = tab.patch_clip(9, 0, 60);
    let mut clip = tab.patch_clip(10, 45, 90);
    clip.set(Knob::Scale, 0.62);
    clip.set(Knob::X, 0.18);
    clip.set(Knob::Turn, 0.03);
    clip.key(Knob::Opacity, 60);
    clip.fade = (0, 15);
    clip.goes = Way::SlideDown;
    tab.edit(vec![
        Change::Put {
            row: ROW,
            clip: first,
        },
        Change::Put { row: ROW, clip },
    ]);
    tab.seek(2.0);
    tab.select(&[10]);
    tab.snapshot(&format!("timeline_clip{name}"));
    tab.select(&[]);
    tab.snapshot(&format!("timeline_panel{name}"));
    tab.export();
    tab.snapshot(&format!("timeline_export{name}"));
}

#[test]
fn the_tab_looks_right() {
    looks("", None);
}

#[test]
fn the_tab_looks_right_in_a_light_look() {
    let polar = supersilvia::ui::theme::PRESETS;
    let polar = polar.iter().find(|p| p.key == "polar").expect("a preset");
    looks("_polar", Some(polar.theme));
}

/// The lines over the frame are for its shape, off until they are asked for, and only drawn here.
#[test]
fn what_to_keep_clear_is_shown_over_the_frame() {
    let mut tab = Tab::new();
    let clip = tab.patch_clip(10, 0, 90);
    tab.edit(vec![Change::Put { row: ROW, clip }]);
    let on = |tab: &Tab<'_>| {
        let switch = tab.h.get_by_label("Safe areas");
        let toggled = switch.accesskit_node().toggled();
        toggled == Some(egui::accesskit::Toggled::True)
    };
    let tip = |tab: &mut Tab<'_>, says: &str| {
        tab.h.get_by_label("Safe areas").hover();
        tab.h.run_steps(20);
        assert!(tab.h.query_by_label(says).is_some(), "{says}");
        tab.h.hover_at(pos2(2.0, 2.0));
        tab.h.run_steps(3);
    };
    let steps = tab.h.state().undo_len();
    assert!(!on(&tab));
    tip(&mut tab, "Show the action and title frames");
    tab.h.get_by_label("Safe areas").click();
    tab.h.run_steps(2);
    assert!(on(&tab));
    assert_eq!(tab.h.state().undo_len(), steps);
    tab.snapshot("timeline_safe_wide");

    // The same button, which is still on.
    tab.edit(vec![Change::Frame(1080, 1920)]);
    tab.h.run_steps(2);
    assert!(on(&tab));
    let (frame, button) = (tab.frame(), tab.rect("Safe areas"));
    assert!(button.min.y > frame.max.y && button.min.x > frame.min.x + 40.0);
    tip(&mut tab, "Hide where phones put their buttons");
    tab.snapshot("timeline_safe_upright");
    tab.h.get_by_label("Safe areas").click();
    tab.h.run_steps(2);
    assert!(!on(&tab));
}

/// The scopes are shown when they are asked for, beside the frame or over its foot, and the frame is
/// where it was. What is under them is not in the hand.
#[test]
fn the_levels_are_shown_beside_the_frame_or_over_its_foot() {
    const ALL: [&str; 4] = ["Waveform", "Parade", "Vectorscope", "Histogram"];
    let mut tab = Tab::new();
    let clip = tab.patch_clip(10, 0, 90);
    tab.edit(vec![Change::Put { row: ROW, clip }]);
    tab.select(&[10]);
    let shown = |tab: &Tab<'_>| ALL.map(|name| tab.h.query_by_label(name).is_some());
    let steps = tab.h.state().undo_len();
    assert_eq!(shown(&tab), [false; 4]);
    assert!(tab.h.query_by_label("levels of the picture").is_none());
    let marked = |tab: &Tab<'_>| tab.h.get_by_label_contains("fullscreen ").rect();
    let mark = marked(&tab);
    tab.h.get_by_label("Scopes").click();
    tab.h.run_steps(2);

    // There is too little beside a wide frame here.
    assert_eq!(shown(&tab), [true; 4]);
    let (frame, plate) = (tab.frame(), tab.rect("levels of the picture"));
    assert!(frame.expand(1.0).contains_rect(plate), "{plate} in {frame}");
    assert!(plate.height() < frame.height() * 0.4, "{plate} in {frame}");
    assert_eq!(marked(&tab), mark);
    for name in ALL {
        assert!(plate.contains_rect(tab.rect(name)), "{name}");
    }
    tab.snapshot("timeline_scopes_wide");
    let place = |tab: &Tab<'_>| [Knob::X, Knob::Y].map(|knob| tab.clip(10).knob(knob, 0));
    let was = place(&tab);
    let on = plate.center();
    tab.drag(on, &[on - vec2(30.0, 60.0), on - vec2(60.0, 120.0)]);
    assert_eq!(place(&tab), was);

    // One alone, and all of them again.
    tab.h.get_by_label("Parade").click();
    tab.h.run_steps(2);
    assert_eq!(shown(&tab), [false, true, false, false]);
    assert!(tab.rect("levels of the picture").width() < frame.width() * 0.5);
    tab.h.get_by_label("Parade").click();
    tab.h.run_steps(2);
    assert_eq!(shown(&tab), [true; 4]);

    tab.edit(vec![Change::Frame(1080, 1920)]);
    tab.h.run_steps(2);
    let (frame, plate) = (tab.frame(), tab.rect("levels of the picture"));
    assert!(plate.min.x > frame.max.x && plate.height() <= frame.height() + 1.0);
    tab.snapshot("timeline_scopes_upright");

    tab.h.get_by_label("Scopes").click();
    tab.h.run_steps(2);
    assert_eq!(shown(&tab), [false; 4]);
    // The change of the frame's shape is the only step.
    assert_eq!(tab.h.state().undo_len(), steps + 1);
}

/// **A picture is set moving from a row of pictures**, by keys like any others, and one step takes
/// them off.
#[test]
fn a_motion_is_chosen_from_tiles() {
    let mut tab = Tab::new();
    let clips = [(10, 0, 90), (11, 90, 60)].map(|(id, start, long)| {
        let clip = tab.patch_clip(id, start, long);
        Change::Put { row: ROW, clip }
    });
    tab.edit(clips.to_vec());
    tab.select(&[10, 11]);
    let says = |tab: &Tab<'_>| {
        let button = tab.h.get_by_label_contains("choose motion");
        let name = button.accesskit_node().label().unwrap_or_default();
        name.trim_start_matches("choose motion ").to_owned()
    };
    let choose = |tab: &mut Tab<'_>, name: &str| {
        pick(tab, "choose motion", &format!("motion {name}"));
        let left = tab.h.query_by_label("motion Zoom out");
        assert!(left.is_none(), "a choice puts the tiles away");
    };
    let keys = |tab: &Tab<'_>, id: u32, knob: Knob| {
        let curve = tab.clip(id).curves.get(&knob);
        let keys = curve.map_or(&[][..], |curve| curve.keys());
        let keys = keys
            .iter()
            .map(|k| (k.at, (k.value * 100.0).round() / 100.0));
        keys.collect::<Vec<_>>()
    };
    assert_eq!(says(&tab), "None");
    let steps = tab.h.state().undo_len();
    choose(&mut tab, "Zoom in");
    // Each over its own length.
    assert_eq!(keys(&tab, 10, Knob::Scale), [(0, 1.0), (89, 1.2)]);
    assert_eq!(keys(&tab, 11, Knob::Scale), [(0, 1.0), (59, 1.2)]);
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    assert_eq!(says(&tab), "Zoom in");

    // Another takes its place. The patch is the frame's shape, so it comes nearer to go along.
    choose(&mut tab, "Pan left");
    assert_eq!(keys(&tab, 10, Knob::X), [(0, -0.32), (89, 0.32)]);
    assert_eq!(keys(&tab, 10, Knob::Scale), [(0, 1.2), (89, 1.2)]);

    // A key changed by hand makes it no motion there is.
    let mut clip = tab.clip(10).clone();
    clip.turn(Knob::X, 0, 0.0);
    tab.put(clip);
    assert_eq!(says(&tab), "—", "the two differ");
    tab.select(&[10]);
    assert_eq!(says(&tab), "Keys");
    tab.select(&[11]);
    assert_eq!(says(&tab), "Pan left");
    choose(&mut tab, "None");
    assert!(tab.clip(11).curves.is_empty() && tab.clip(11).knobs.is_empty());
    assert_eq!(says(&tab), "None");
}

/// **Clips that are on together share the frame out between them** from a row of pictures, in one
/// step, and the row says how. One alone has a part of the frame to itself.
#[test]
fn a_layout_is_chosen_from_tiles() {
    let mut tab = Tab::new();
    let mut row = tab.timeline().rows[0].clone();
    (row.id, row.clips) = (RowId(50), Vec::new());
    let front = tab.patch_clip(11, 30, 90);
    let behind = tab.patch_clip(10, 0, 90);
    tab.edit(vec![
        Change::Frame(1080, 1920),
        Change::AddRow { row, at: 0 },
        Change::Put {
            row: ROW,
            clip: behind,
        },
        Change::Put {
            row: RowId(50),
            clip: front,
        },
    ]);
    let says = |tab: &Tab<'_>, what: &str| {
        let button = tab.h.query_by_label_contains(what)?;
        let name = button.accesskit_node().label().unwrap_or_default();
        Some(name.trim_start_matches(what).trim().to_owned())
    };
    let layout = |tab: &Tab<'_>| says(tab, "choose layout").expect("the row");
    tab.select(&[10, 11]);
    assert_eq!(layout(&tab), "Full");
    assert_eq!(
        says(&tab, "layout gap"),
        None,
        "there is nothing to put one between"
    );
    let steps = tab.h.state().undo_len();
    pick(&mut tab, "choose layout", "layout Top and bottom");
    assert!(
        tab.h.query_by_label("layout Side by side").is_none(),
        "put away"
    );
    assert_eq!(tab.h.state().undo_len(), steps + 1);
    assert_eq!(layout(&tab), "Top and bottom");
    // The front row's is on top. A wide patch across a tall frame is 0.6328 of it, and the half
    // twice 0.5 of the frame's height: 1.58 times as large.
    let places =
        |tab: &Tab<'_>| [10, 11].map(|id| (tab.knob(id, Knob::Y), tab.knob(id, Knob::Scale)));
    let [behind, front] = places(&tab);
    near(front.0, 0.5);
    near(behind.0, -0.5);
    near(front.1, 1.5802);
    near(behind.1, 1.5802);

    // Forty pixels between the two is twenty off each: 1/48 of half the frame's 960, and half of
    // that for its middle.
    type_into(&mut tab, "layout gap ", "40");
    assert_eq!(says(&tab, "layout gap").as_deref(), Some("40 px"));
    assert_eq!(layout(&tab), "Top and bottom");
    let [behind, front] = places(&tab);
    near(front.0, 0.5 + 1.0 / 96.0);
    near(behind.0, -0.5 - 1.0 / 96.0);
    assert_eq!(tab.h.state().undo_len(), steps + 2);

    // One alone has its own part, and all the places there are.
    tab.select(&[11]);
    assert_eq!(layout(&tab), "Top half");
    pick(&mut tab, "choose layout", "layout Small bottom right");
    assert_eq!(layout(&tab), "Small bottom right");
    assert_eq!(says(&tab, "layout gap"), None);
    tab.select(&[10, 11]);
    assert_eq!(layout(&tab), "Custom");
    pick(&mut tab, "choose layout", "layout Full");
    assert!([10, 11].iter().all(|id| tab.clip(*id).knobs.is_empty()));
}

/// Words fill no part of a frame. They have no layout, and one given to a picture under them
/// leaves them where they are.
#[test]
fn words_are_in_no_layout() {
    let mut tab = Tab::new();
    let mut row = tab.timeline().rows[0].clone();
    (row.id, row.clips) = (RowId(50), Vec::new());
    let picture = tab.patch_clip(10, 0, 90);
    let words = Clip::new(ClipId(11), Source::Text(Words::new("over")), 0, 90);
    tab.edit(vec![
        Change::AddRow { row, at: 0 },
        Change::Put {
            row: ROW,
            clip: picture,
        },
        Change::Put {
            row: RowId(50),
            clip: words,
        },
    ]);
    tab.select(&[11]);
    assert!(tab.h.query_by_label_contains("choose layout").is_none());
    tab.select(&[10, 11]);
    tab.h.get_by_label_contains("choose layout").scroll_to_me();
    tab.h.run_steps(8);
    pick(&mut tab, "choose layout", "layout Left third");
    near(tab.knob(10, Knob::X), -1.1852);
    assert!(tab.clip(11).knobs.is_empty());
}
