// SPDX-License-Identifier: AGPL-3.0-or-later

//! The whole app in a window of a layer 2 test: what draws its snapshots, how it is opened, and a
//! hand on it. A file takes it with `#[path = "common/window.rs"] mod window;`.
//!
//! **Every harness of a process shares one wgpu device**, because kittest's own default does not.
//! `WgpuTestRenderer::new` builds an instance, an adapter and a device per `Harness`, and
//! libtest runs these tests on as many threads as the box has cores: two of them reaching
//! their first snapshot together put one thread inside `vkCreateInstance` while the other
//! walks the Vulkan loader's handle tables from `vkSetDebugUtilsObjectNameEXT`, reading the
//! tables the creation is writing. `loader_get_icd_and_device` faults and the process dies
//! with `SIGSEGV` after a different passing test each time. One `WgpuSetup::Existing` for
//! the process means `vkCreateInstance` happens once, with no other thread in the loader,
//! and nothing destroys it either. Sharing one instance is also why that instance offers the
//! app's own backends, `adapter::BACKENDS` — Vulkan on Linux, Metal on macOS — and never GL:
//! every harness's renderer enumerates its adapters, a GL adapter's `AdapterContext` clones
//! share one EGL context, and an EGL context made current on two threads at once is the
//! `BadAccess` `wgpu_hal::gles::egl` unwraps. [`SETUP`] keeps that enumeration — the only work
//! left that reaches into the shared instance — to one thread at a time. See
//! [docs/testing.md](../../docs/testing.md).

// Each test file is a crate of its own, and none uses all of this.
#![allow(dead_code)]

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use gstreamer as gst;
use gstreamer::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::graph::{NodeId, WorkspaceId, WorkspaceKind};
use supersilvia::preferences::Store;
use supersilvia::render::adapter;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::{ClipId, Timeline};
use supersilvia::transport;
use supersilvia::ui::timeline::Desk;
use supersilvia::{App, Command};

/// The one wgpu instance, adapter and device this process renders through, over Vulkan or
/// Metal, on the integrated GPU: `render::adapter::choose` with `Asked::integrated`, a test's
/// choice rather than the app's default of the strongest GPU, so a snapshot is never drawn on
/// a discrete GPU or on llvmpipe, where kittest's own selector prefers a software adapter and
/// then a discrete one. Created on the first snapshot and held for the run.
pub fn shared_gpu() -> egui_wgpu::WgpuSetup {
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

/// Held for as long as one harness is building its renderer over `shared_gpu`.
static SETUP: Mutex<()> = Mutex::new(());

/// A renderer over `shared_gpu`, still lazy: a test that takes no snapshot reaches no GPU,
/// and `cc.wgpu_render_state` stays `None` as `LazyRenderer`'s default leaves it.
pub fn renderer() -> egui_kittest::LazyRenderer {
    egui_kittest::LazyRenderer::new(|| {
        let _held = SETUP.lock().unwrap_or_else(PoisonError::into_inner);
        egui_kittest::wgpu::WgpuTestRenderer::from_setup(shared_gpu())
    })
}

/// The app under test on these preferences.
///
/// **What the machine offers is pinned to what a Linux machine without the NDI® runtime
/// offers**, so a snapshot is the same on every machine: NDI reads as not installed and
/// Syphon as absent (`video::ndi::pretend_missing`, `platform::syphon::pretend_unavailable`),
/// and a hardware video encoder as there and working (`video::hardware::pretend`),
/// on the test's own thread, which the editor and its inline synth both run on. An Output's
/// NDI row says *runtime not installed*, and there is no Syphon or Spout row, mark or node, on a
/// box with the runtime, on a Mac and on Windows alike.
pub fn app_on(cc: &mut eframe::CreationContext<'_>, preferences: Store) -> App {
    supersilvia::video::ndi::pretend_missing(true);
    supersilvia::platform::syphon::pretend_unavailable(true);
    supersilvia::video::hardware::pretend(Some(supersilvia::video::hardware::StandIn::Works));
    App::new(cc, preferences)
}

/// The same, on preferences that live for the test only: `Store::in_memory` is what keeps a test
/// off the real `preferences.json`.
pub fn app(cc: &mut eframe::CreationContext<'_>) -> App {
    app_on(cc, Store::in_memory())
}

/// A file let go of over the window, as the window system hands one over. egui's own
/// implementation belongs to egui-winit and is private.
#[derive(Debug)]
pub struct DroppedPath(pub PathBuf);

impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// Run a GStreamer pipeline to its end, as one that writes a file is.
pub fn make(pipeline: &str) {
    gst::init().unwrap();
    let pipeline = gst::parse::launch(pipeline).unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let ends = [gst::MessageType::Eos, gst::MessageType::Error];
    let bus = pipeline.bus().unwrap();
    let end = bus.timed_pop_filtered(gst::ClockTime::from_seconds(120), &ends);
    pipeline.set_state(gst::State::Null).unwrap();
    let end = end.expect("made in time");
    assert!(matches!(end.view(), gst::MessageView::Eos(_)), "{end:?}");
}

/// The app with a timeline in front, and a hand on it.
pub struct Window<'a> {
    pub h: Harness<'a, App>,
    pub node: NodeId,
    /// The timeline's own workspace.
    pub on: WorkspaceId,
}

/// The app in a window this large.
pub fn open<'a>(size: Vec2) -> Harness<'a, App> {
    let mut h = Harness::builder()
        .with_size(size)
        .renderer(renderer())
        .build_eframe(app);
    h.step();
    h
}

impl<'a> Window<'a> {
    /// A new timeline in the project this has open.
    pub fn new(mut h: Harness<'a, App>) -> Self {
        let (node, on) = add_timeline(h.state_mut());
        h.run_steps(3);
        Self { h, node, on }
    }
}

/// A new timeline and the workspace it is on, in front, with that step ended.
pub fn add_timeline(app: &mut App) -> (NodeId, WorkspaceId) {
    app.add_workspace(WorkspaceKind::Timeline);
    let on = app.active_workspace().expect("a new tab shows");
    let (node, _) = app.graph().timeline_on(on).expect("born holding one");
    app.end_gesture();
    (node, on)
}

impl Window<'_> {
    pub fn timeline(&self) -> &Arc<Timeline> {
        let node = self.h.state().graph().get(self.node).unwrap();
        node.timeline().expect("a timeline")
    }

    pub fn desk(&mut self) -> &mut Desk {
        let node = self.node;
        self.h.state_mut().desk_mut(node)
    }

    /// Change the timeline with no hand.
    pub fn edit(&mut self, changes: Vec<Change>) {
        let (node, edit) = (self.node, Edit::new("Set up", changes));
        let app = self.h.state_mut();
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.end_gesture();
        self.h.run_steps(3);
    }

    pub fn select(&mut self, clips: &[u32]) {
        self.desk().selected = clips.iter().map(|id| ClipId(*id)).collect();
        self.h.run_steps(2);
    }

    /// The playhead, a stopped one, at this many seconds.
    pub fn seek(&mut self, seconds: f64) {
        let (node, to) = (self.node, transport::Command::Seek(seconds));
        self.h.state_mut().timeline_transport(node, to);
        self.h.run_steps(3);
    }

    /// Draw frames until this is so: files are measured and the playhead moved on threads of
    /// their own.
    pub fn until(&mut self, what: &str, so: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !so(self) {
            let said = self.h.state().file_status();
            assert!(Instant::now() < deadline, "never {what}: {said}");
            self.h.step();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn there(&self, label: &str) -> bool {
        self.h.query_by_label(label).is_some()
    }

    /// The middle of what is called this.
    pub fn at(&self, label: &str) -> Pos2 {
        self.h.get_by_label(label).rect().center()
    }

    /// Where a frame is across the rows, at the height of this one.
    pub fn place(&mut self, row: &str, frame: i64) -> Pos2 {
        let desk = self.desk();
        let (first, scale) = (desk.first, desk.scale.expect("the rows were drawn"));
        let rows = self.h.get_by_label("Rows").rect();
        let across = rows.min.x + (frame as f64 - first) as f32 * scale;
        Pos2::new(across, self.at(&format!("Row {row}")).y)
    }

    pub fn send(&mut self, event: Event) {
        self.h.input_mut().events.push(event);
        self.h.run_steps(3);
    }

    pub fn typed(&mut self, text: &str) {
        self.send(Event::Text(text.to_owned()));
    }

    pub fn key(&mut self, held: Modifiers, key: Key) {
        self.h.key_press_modifiers(held, key);
        self.h.run_steps(3);
    }

    pub fn press(&mut self, key: Key) {
        self.key(Modifiers::NONE, key);
    }

    pub fn point(&mut self, at: Pos2) {
        self.h.hover_at(at);
        self.h.step();
    }

    /// A button pressed or let go of, with what is held.
    pub fn button(&mut self, at: Pos2, button: PointerButton, pressed: bool) {
        let modifiers = self.h.ctx.input(|i| i.modifiers);
        self.h.input_mut().events.push(Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers,
        });
        self.h.step();
    }

    pub fn let_go(&mut self, at: Pos2) {
        self.button(at, PointerButton::Primary, false);
        self.h.run_steps(2);
    }

    pub fn click(&mut self, at: Pos2) {
        self.click_with(PointerButton::Primary, at);
    }

    pub fn click_with(&mut self, button: PointerButton, at: Pos2) {
        self.point(at);
        self.button(at, button, true);
        self.button(at, button, false);
        self.h.run_steps(2);
    }

    /// Click what is called this.
    pub fn click_on(&mut self, label: &str) {
        let at = self.at(label);
        self.click(at);
    }

    /// Both clicks in one frame, which are then no time apart.
    pub fn double_click(&mut self, at: Pos2) {
        self.point(at);
        for pressed in [true, false, true, false] {
            let event = Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.h.input_mut().events.push(event);
        }
        self.h.run_steps(3);
    }

    /// Take hold at `from` and go by way of each of `to`.
    pub fn hold(&mut self, from: Pos2, to: &[Pos2]) {
        self.point(from);
        self.button(from, PointerButton::Primary, true);
        for at in to {
            self.point(*at);
        }
    }

    /// The same, and let go there.
    pub fn drag(&mut self, from: Pos2, to: &[Pos2]) {
        self.hold(from, to);
        self.let_go(*to.last().unwrap());
    }

    /// Let go of these files over the window, where the pointer is.
    pub fn drop_files(&mut self, files: impl IntoIterator<Item = PathBuf>) {
        let files = files
            .into_iter()
            .map(|file| Arc::new(DroppedPath(file)) as _);
        self.h.input_mut().dropped_files = files.collect();
        self.h.step();
    }
}
