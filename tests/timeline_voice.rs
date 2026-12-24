// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: recording a voice from the timeline's bar, its menu and its keys, onto its rows. The
//! inputs are made here, and none of the machine's is opened.

mod common;

use common::picture_on;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Event, Key, Modifiers, PointerButton, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::App;
use supersilvia::audio::voice::{Input, Opens};
use supersilvia::graph::{NodeId, WorkspaceKind};
use supersilvia::render::adapter;
use supersilvia::timeline::{Clip, RowKind, Timeline};

/// The one device every picture here is drawn by: see `tests/ui.rs`.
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

/// A timeline tab in front, with inputs of these names.
struct Tab<'a> {
    h: Harness<'a, App>,
    node: NodeId,
}

/// A frame of the harness, in seconds.
const FRAME: f32 = 1.0 / 60.0;

const BUTTON: &str = "A voice from the playhead";
const ENTRY: &str = "Record a voice";
const STOP: &str = "Stop recording the voice";
const RECORD: &str = "Record from the playhead";
const DESK: &str = "Desk microphone";
const CAMERA: &str = "Camera on the shelf over the desk, its own microphone, in stereo";

impl Tab<'_> {
    fn new(width: f32, opens: Opens) -> Self {
        let mut h = Harness::builder()
            .renderer(renderer())
            .with_size(vec2(width, 1000.0))
            .with_step_dt(FRAME)
            .build_eframe(move |cc| {
                supersilvia::video::ndi::pretend_missing(true);
                supersilvia::platform::syphon::pretend_unavailable(true);
                App::new(cc, supersilvia::preferences::Store::in_memory())
            });
        h.step();
        let app = h.state_mut();
        let input = |name: &str, label: &str| Input {
            name: name.to_owned(),
            label: label.to_owned(),
            opens,
        };
        app.set_voice_sources(vec![input("desk", DESK), input("camera", CAMERA)]);
        let first = app.graph().default_workspace();
        picture_on(app, first);
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().expect("a new tab shows");
        let (node, _) = app.graph().timeline_on(on).expect("born holding one");
        app.end_gesture();
        app.fold_main_input(true);
        h.run_steps(3);
        Self { h, node }
    }

    fn timeline(&self) -> &Arc<Timeline> {
        let node = self.h.state().graph().get(self.node).unwrap();
        node.timeline().expect("a timeline")
    }

    fn voices(&self) -> Vec<&Clip> {
        let rows = self.timeline().rows.iter();
        let sounds = rows.filter(|row| row.kind == RowKind::Sound);
        sounds.flat_map(|row| &row.clips).collect()
    }

    fn press(&mut self, name: &str) {
        self.h.get_by_label(name).click();
        self.h.run_steps(3);
    }

    fn is_there(&self, name: &str) -> bool {
        self.h.query_all_by_label(name).next().is_some()
    }

    fn is_open(&self, name: &str) -> bool {
        !self.h.get_by_label(name).accesskit_node().is_disabled()
    }

    fn rect(&self, name: &str) -> Rect {
        self.h.get_by_label(name).rect()
    }

    /// Frames in their own time, since a source plays in its own, until this is so.
    fn until(&mut self, what: &str, so: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !so(self) {
            assert!(Instant::now() < deadline, "never {what}");
            let from = Instant::now();
            self.h.step();
            let frame = Duration::from_secs_f32(FRAME);
            std::thread::sleep(frame.saturating_sub(from.elapsed()));
        }
    }

    /// The seconds the playhead is at.
    fn head(&self) -> f64 {
        self.h.state().snapshot().heads[&self.node].at
    }
}

/// Nothing is listened to until Record: not by the menu, and not by a choice in it, which stays
/// for the next time.
#[test]
fn the_menu_has_the_inputs_and_opens_none() {
    static OPENED: AtomicU32 = AtomicU32::new(0);
    let mut tab = Tab::new(1400.0, |_| {
        OPENED.fetch_add(1, Ordering::Relaxed);
        Err("it is in use".to_owned())
    });
    tab.press(BUTTON);
    let marked = |tab: &Tab<'_>, name: &str| {
        let row = tab.h.get_by_role_and_label(Role::RadioButton, name);
        row.accesskit_node().toggled() == Some(Toggled::True)
    };
    assert!(marked(&tab, DESK) && !marked(&tab, CAMERA));
    tab.press(CAMERA);
    assert!(marked(&tab, CAMERA) && !marked(&tab, DESK), "it stays up");
    assert!(tab.is_open(RECORD));
    tab.h.run_steps(20);
    assert_eq!(OPENED.load(Ordering::Relaxed), 0, "nothing is opened yet");
    tab.press(RECORD);
    assert!(!tab.is_there(RECORD), "the menu is put away");
    tab.until("over", |tab| tab.is_there(BUTTON));
    assert_eq!(OPENED.load(Ordering::Relaxed), 1);
    assert!(tab.voices().is_empty());
}

fn tone() -> Opens {
    |_| {
        let words = "audiotestsrc is-live=true wave=pink-noise volume=0.9 samplesperbuffer=480";
        Ok(words.to_owned().into())
    }
}

/// The bar has everything where it was while a voice is recorded, and only what stops it answers.
#[test]
fn a_voice_is_recorded_from_the_bar_and_stopped_with_space() {
    let mut tab = Tab::new(1400.0, tone());
    let kept = ["Go to the start", "Loop", "Text at the playhead", "Export…"];
    let before: Vec<Rect> = kept.iter().map(|name| tab.rect(name)).collect();
    let (button, play) = (tab.rect(BUTTON), tab.rect("Play"));
    tab.press(BUTTON);
    tab.press(RECORD);
    assert!(tab.is_there("Pause"), "from the first, before it plays");
    tab.until("said", |tab| tab.head() > 1.2);
    let now: Vec<Rect> = kept.iter().map(|name| tab.rect(name)).collect();
    assert_eq!(before, now);
    assert_eq!((tab.rect(STOP), tab.rect("Pause")), (button, play));
    assert!(tab.is_open(STOP) && tab.is_open("Pause"));
    for held in ["Text at the playhead", "Loop", "Export…"] {
        assert!(!tab.is_open(held), "{held}");
    }
    // Its clip is there to be seen and not in the project.
    assert!(tab.is_there("Row Voice") && tab.voices().is_empty());
    tab.h.key_press(Key::Space);
    tab.until("down", |tab| !tab.voices().is_empty());
    tab.h.run_steps(3);
    assert!(tab.is_there(BUTTON) && tab.is_there("Play"));
    let [voice] = tab.voices()[..] else {
        panic!("{:?}", tab.voices());
    };
    let (id, long) = (voice.id, tab.timeline().fps.seconds(voice.length));
    assert!(voice.start == 0 && long > 1.0, "{voice:?}");
    let node = tab.node;
    assert!(tab.h.state_mut().desk_mut(node).selected.contains(&id));
}

#[test]
fn escape_throws_a_voice_away() {
    let mut tab = Tab::new(1400.0, tone());
    tab.press(BUTTON);
    tab.press(RECORD);
    tab.until("said", |tab| tab.head() > 0.3);
    tab.h.key_press(Key::Escape);
    tab.until("over", |tab| tab.is_there(BUTTON));
    tab.h.run_steps(3);
    assert!(tab.voices().is_empty());
    assert_eq!(tab.head(), 0.0);
}

/// An empty place on a row of sounds has the same menu inside its own.
#[test]
fn an_empty_place_on_a_row_of_sounds_records_too() {
    let mut tab = Tab::new(1400.0, tone());
    let row = tab.rect("Row Sound 1");
    let at = row.center() + vec2(500.0, 0.0);
    tab.h.hover_at(at);
    tab.h.step();
    for pressed in [true, false] {
        tab.h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        tab.h.step();
    }
    tab.h.run_steps(3);
    tab.h.get_by_label(ENTRY).click();
    tab.h.run_steps(4);
    tab.press(CAMERA);
    assert!(tab.is_there(RECORD), "it stays up");
    tab.press(RECORD);
    tab.until("said", |tab| tab.head() > 0.2);
    assert!(tab.is_there(STOP));
}

/// The button is the last to go from a bar with no room, and while a voice is recorded it is on the
/// narrowest, since it is what stops it.
#[test]
fn a_narrow_bar_still_stops_a_voice() {
    let mut tab = Tab::new(560.0, tone());
    assert!(!tab.is_there("Text at the playhead"));
    let apart = |tab: &Tab<'_>, name: &str| {
        let (voice, export) = (tab.rect(name), tab.rect("Export…"));
        assert!(voice.max.x < export.min.x, "{voice:?} {export:?}");
    };
    apart(&tab, BUTTON);
    tab.press(BUTTON);
    tab.press(RECORD);
    tab.h.set_size(vec2(420.0, 600.0));
    tab.h.run_steps(3);
    apart(&tab, STOP);
    tab.press(STOP);
    tab.until("over", |tab| !tab.is_there(STOP));
    assert!(!tab.is_there(BUTTON) && tab.is_there("Cut at the playhead"));
}
