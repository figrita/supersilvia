// SPDX-License-Identifier: AGPL-3.0-or-later

//! A choice pointed at and not made, on the real GPU: the whole app in a window of its own, with
//! its lists under a pointer and its pictures read back.

use eframe::egui::{Event, Key, Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use supersilvia::graph::{NodeId, WorkspaceKind};
use supersilvia::render::{Gpu, adapter};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::{Clip, ClipId, RowId, Source};
use supersilvia::ui::timeline::On;
use supersilvia::{App, Command};

/// The one device this process draws on: see `tests/ui.rs`.
fn device() -> &'static egui_wgpu::WgpuSetupExisting {
    static GPU: OnceLock<egui_wgpu::WgpuSetupExisting> = OnceLock::new();
    GPU.get_or_init(|| {
        let mut setup = egui_kittest::wgpu::default_wgpu_setup();
        if let egui_wgpu::WgpuSetup::CreateNew(new) = &mut setup {
            new.instance_descriptor.backends = adapter::BACKENDS;
            new.native_adapter_selector = Some(Arc::new(|adapters, _surface| {
                adapter::pick(adapters, &adapter::Asked::integrated())
            }));
            new.device_descriptor = Arc::new(|adapter| wgpu::DeviceDescriptor {
                label: Some("test"),
                required_features: adapter.features() & supersilvia::render::gpu::WANTED_FEATURES,
                required_limits: adapter.limits(),
                ..wgpu::DeviceDescriptor::default()
            });
        }
        let options = egui_wgpu::RendererOptions::PREDICTABLE;
        let state = egui_kittest::wgpu::create_render_state(setup, options);
        egui_wgpu::WgpuSetupExisting {
            instance: state.instance.clone(),
            adapter: state.adapter.clone(),
            device: state.device.clone(),
            queue: state.queue.clone(),
        }
    })
}

const FRAME: (u32, u32) = (320, 180);

/// The app with a timeline in front and one picture on it, which is chosen.
struct Tab<'a> {
    h: Harness<'a, App>,
    node: NodeId,
    root: PathBuf,
    _alone: MutexGuard<'static, ()>,
}

impl Drop for Tab<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Tab<'_> {
    fn new(name: &str) -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let had = device();
        let setup = egui_wgpu::WgpuSetup::Existing(had.clone());
        let mut h = Harness::builder()
            .renderer(egui_kittest::wgpu::WgpuTestRenderer::from_setup(setup))
            .with_size(vec2(1400.0, 1000.0))
            .with_step_dt(1.0 / 60.0)
            .build_eframe(move |cc| {
                supersilvia::video::ndi::pretend_missing(true);
                supersilvia::platform::syphon::pretend_unavailable(true);
                let works = supersilvia::video::hardware::StandIn::Works;
                supersilvia::video::hardware::pretend(Some(works));
                supersilvia::ui::theme::apply(
                    &cc.egui_ctx,
                    &supersilvia::ui::theme::Theme::default(),
                );
                App::headless()
            });
        let gpu = Gpu::from_parts(
            had.instance.clone(),
            had.adapter.clone(),
            had.device.clone(),
            had.queue.clone(),
        );
        let root = std::env::temp_dir().join(format!("supersilvia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let app = h.state_mut();
        app.attach_viewer_on(&gpu, wgpu::TextureFormat::Rgba8Unorm);
        app.attach_gpu_on(gpu);
        app.new_project(root.clone());
        std::fs::create_dir_all(root.join("assets")).unwrap();
        let ramp = image::RgbaImage::from_fn(FRAME.0, FRAME.1, |x, y| {
            image::Rgba([
                (x * 255 / FRAME.0) as u8,
                (y * 255 / FRAME.1) as u8,
                60,
                255,
            ])
        });
        ramp.save(root.join("assets/ramp.png")).unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().expect("a new tab shows");
        let (node, _) = app.graph().timeline_on(on).expect("born holding one");
        app.fold_main_input(true);
        let source = Source::Picture("assets/ramp.png".into());
        let clip = Clip::new(ClipId(10), source, 0, 90);
        let row = RowId(1);
        let changes = vec![Change::Frame(FRAME.0, FRAME.1), Change::Put { row, clip }];
        let edit = Edit::new("Add clips", changes);
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.end_gesture();
        app.desk_mut(node).selected = [ClipId(10)].into();
        let mut tab = Self {
            h,
            node,
            root,
            _alone: alone,
        };
        tab.settle();
        tab
    }

    /// Run until every program has linked and the picture has stopped changing.
    fn settle(&mut self) {
        let mut same = 0;
        let mut last = Vec::new();
        for _ in 0..4000 {
            self.h.step();
            let render = &self.h.state().snapshot().render;
            let is = if render.linking.is_empty() {
                self.picture()
            } else {
                Vec::new()
            };
            same = if !is.is_empty() && is == last {
                same + 1
            } else {
                0
            };
            if same == 12 {
                return;
            }
            last = is;
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the picture never stopped changing");
    }

    fn picture(&self) -> Vec<u8> {
        self.h
            .state()
            .read_output(self.node)
            .map_or_else(Vec::new, |read| read.2)
    }

    fn pointer(&mut self, at: Pos2) {
        self.h.input_mut().events.push(Event::PointerMoved(at));
    }

    fn click(&mut self, name: &str) {
        self.h.get_by_label(name).click();
        self.h.run_steps(3);
    }

    fn over(&mut self, name: &str) {
        let at = self.h.get_by_label(name).rect().center();
        self.pointer(at);
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(2);
    }

    /// Open the list of effects, with the pointer on none of them.
    fn list(&mut self) {
        self.click("add an effect");
        self.settle();
    }

    /// The pointer on this one until it is seen.
    fn try_on(&mut self, slug: &str) {
        self.over(&format!("add {slug}"));
        self.settle();
        assert!(self.trying(), "{slug} is not tried");
    }

    /// Type this in place of what was looked for before.
    fn look_for(&mut self, words: &str) {
        self.h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        let events = &mut self.h.input_mut().events;
        events.push(Event::Text(words.to_owned()));
        self.h.run_steps(2);
    }

    fn trying(&self) -> bool {
        self.h.state().is_trying()
    }

    fn run(&mut self, command: supersilvia::transport::Command) {
        let node = self.node;
        self.h.state_mut().timeline_transport(node, command);
    }

    /// From the start and paused, whatever it did before.
    fn rewind(&mut self) {
        self.run(supersilvia::transport::Command::Pause);
        self.run(supersilvia::transport::Command::Seek(0.0));
        self.h.run_steps(2);
    }

    fn lock(&mut self, locked: bool) {
        let (node, changes) = (self.node, vec![Change::Lock(RowId(1), locked)]);
        let edit = Edit::new("Lock row", changes);
        let app = self.h.state_mut();
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.end_gesture();
        self.settle();
    }

    /// The effects of the clip, in picture order.
    fn effects(&self) -> Vec<(&'static str, NodeId)> {
        let graph = self.h.state().graph();
        let timeline = graph.get(self.node).unwrap().timeline().unwrap();
        let Some(output) = timeline.clip(ClipId(10)).unwrap().through else {
            return Vec::new();
        };
        let effects = supersilvia::nodes::effects::Chain::of(graph, output).effects;
        let of = |id: NodeId| (graph.get(id).unwrap().def.slug, id);
        effects.into_iter().map(of).collect()
    }

    /// Every file of the project, and what is in it but for how many saves it has had.
    fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut all = BTreeMap::new();
        let mut left = vec![self.root.clone()];
        while let Some(folder) = left.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    left.push(path);
                } else {
                    let mut bytes = std::fs::read(&path).unwrap();
                    if let Ok(text) = std::str::from_utf8(&bytes) {
                        let lines = text.lines().filter(|l| !l.contains("\"save\":"));
                        bytes = lines.collect::<Vec<_>>().join("\n").into();
                    }
                    all.insert(path, bytes);
                }
            }
        }
        all
    }

    /// Save, and wait for the pictures of its workspaces.
    fn save(&mut self) {
        self.h.state_mut().save_project().unwrap();
        self.h.run_steps(30);
    }
}

/// How far apart two pictures are where they are the furthest, in 255ths.
fn apart(one: &[u8], other: &[u8]) -> u8 {
    assert_eq!(one.len(), other.len());
    let each = one.iter().zip(other).map(|(a, b)| a.abs_diff(*b));
    each.max().unwrap_or(0)
}

/// **The effect under the pointer is on the picture, and only there**: the graph, the undo history,
/// what is unsaved and every byte of a save are what they were. `Escape` puts the picture back.
#[test]
fn an_effect_pointed_at_is_seen_and_the_document_never_hears_of_it() {
    let mut tab = Tab::new("trying-seen");
    tab.save();
    let was = (tab.picture(), tab.files(), tab.h.state().graph().clone());
    let steps = tab.h.state().undo_len();
    assert!(!tab.h.state().dirty());

    tab.list();
    assert!(!tab.trying(), "the pointer is on none");
    tab.try_on("colorize");
    let seen = tab.picture();
    assert!(seen != was.0, "nothing is seen of it");
    tab.try_on("chromaticaberration");
    assert!(![&seen, &was.0].contains(&&tab.picture()));
    let app = tab.h.state();
    assert!(app.graph().same_document(&was.2) && !app.dirty());
    assert_eq!((app.undo_len(), tab.effects()), (steps, vec![]));
    tab.save();
    assert!(tab.files() == was.1, "a save has something of it");
    assert!(tab.trying(), "a save is no reason to stop");

    tab.key(Key::Escape);
    assert!(!tab.trying());
    tab.settle();
    assert!(tab.picture() == was.0, "it is not put back");
    assert!(tab.h.state().graph().same_document(&was.2));
}

/// **Leaving the list brings the picture back at once**, however many were tried: what drew it
/// before is not built again.
#[test]
fn the_picture_is_back_the_moment_the_list_is_left() {
    let mut tab = Tab::new("trying-back");
    let on = On::Clips([ClipId(10)].into());
    let node = tab.node;
    tab.h.state_mut().add_effect(node, "colorize", on);
    tab.settle();
    let was = tab.picture();
    tab.list();
    for slug in ["bloom", "blur", "camcordercrt", "chromakey", "colorshift"] {
        tab.try_on(slug);
    }
    assert!(tab.picture() != was, "nothing is seen");
    tab.pointer(Pos2::new(700.0, 20.0));
    // The graph goes back, it is compiled, and it is drawn.
    for _ in 0..3 {
        tab.h.step();
        assert!(!tab.trying());
        assert!(tab.h.state().snapshot().render.linking.is_empty());
    }
    assert!(tab.picture() == was, "it is not back");
}

/// Choosing what is seen changes nothing on the picture: the same nodes, and no shader built.
#[test]
fn what_is_seen_is_what_is_chosen() {
    let mut tab = Tab::new("trying-chosen");
    tab.list();
    tab.try_on("colorize");
    let (seen, built) = (tab.picture(), tab.h.state().sources_sent());
    let steps = tab.h.state().undo_len();
    tab.h.get_by_label("add colorize").click();
    for _ in 0..12 {
        tab.h.step();
        assert!(tab.picture() == seen, "it blinks");
    }
    assert!(!tab.trying());
    let app = tab.h.state();
    assert_eq!((app.sources_sent(), app.undo_len()), (built, steps + 1));
    assert_eq!(tab.effects().len(), 1);
    assert_eq!(tab.effects()[0].0, "colorize");
}

/// A pointer on its way down the list builds nothing, and the last thing seen stays until the next
/// one is.
#[test]
fn a_pointer_passing_over_the_list_tries_nothing() {
    let mut tab = Tab::new("trying-passing");
    tab.list();
    let built = tab.h.state().sources_sent();
    let all = [
        "coloradjust",
        "bloom",
        "blur",
        "camcordercrt",
        "chromakey",
        "colorshift",
    ];
    for slug in all {
        tab.over(&format!("add {slug}"));
        tab.h.run_steps(4);
        assert!(!tab.trying(), "{slug} is tried at once");
    }
    assert_eq!(tab.h.state().sources_sent(), built);
    tab.try_on("colorize");
    let seen = tab.picture();
    tab.over("add bloom");
    tab.h.run_steps(4);
    assert!(tab.trying() && tab.picture() == seen);
}

/// The keys try what they go to, and what is typed the first it finds, with the pointer lying on
/// another of them.
#[test]
fn the_keys_try_what_they_go_to() {
    let mut tab = Tab::new("trying-keys");
    tab.list();
    tab.try_on("colorize");
    let pointed = tab.picture();
    for _ in 0..3 {
        tab.key(Key::ArrowDown);
    }
    tab.settle();
    let keyed = tab.picture();
    assert!(keyed != pointed, "the pointer has the say");
    tab.try_on("bloom");
    assert!(tab.picture() == keyed, "the third one down is Bloom");
    tab.h
        .input_mut()
        .events
        .push(Event::Text("colorize".into()));
    tab.settle();
    assert!(tab.picture() == pointed, "it is not what was typed");
}

/// Nothing is tried on a clip that is on a locked row, which nothing chosen would change either.
#[test]
fn nothing_is_tried_on_a_locked_row() {
    let mut tab = Tab::new("trying-locked");
    tab.list();
    tab.lock(true);
    let was = tab.picture();
    tab.over("add colorize");
    tab.h.run_steps(30);
    assert!(!tab.trying());
    assert!(tab.picture() == was, "something is seen");
    tab.lock(false);
    tab.try_on("colorize");
}

/// Nothing is tried on a picture that goes anywhere but the editor.
#[test]
fn nothing_is_tried_on_a_picture_that_is_out() {
    let mut tab = Tab::new("trying-out");
    let was = tab.picture();
    tab.list();
    tab.try_on("colorize");
    tab.h.state_mut().set_ndi_mix(true);
    tab.h.run_steps(2);
    assert!(!tab.trying());
    tab.h.run_steps(30);
    assert!(!tab.trying());
    tab.settle();
    assert!(tab.picture() == was, "it is not back");
    tab.h.state_mut().set_ndi_mix(false);
    tab.settle();
    assert!(tab.trying(), "it is pointed at still");
}

/// **An id that was another kind of node's starts from nothing**: what a Fluid has flowed and an
/// Auto Exposure has got used to while they were tried is not in what is put on after them, though
/// all of them were one id.
#[test]
fn what_was_tried_leaves_nothing_in_what_is_chosen() {
    let mut tab = Tab::new("trying-kinds");
    let chosen = |tab: &mut Tab<'_>, tried: &[&str], slug: &str| {
        tab.list();
        tab.run(supersilvia::transport::Command::Play);
        for tried in tried {
            tab.look_for(tried);
            for _ in 0..60 {
                tab.h.step();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert!(tab.trying());
        }
        tab.rewind();
        let steps = tab.h.state().undo_len();
        tab.h.input_mut().events.push(Event::PointerGone);
        let (node, on) = (tab.node, On::Clips([ClipId(10)].into()));
        let slug = supersilvia::nodes::find(slug).unwrap().slug;
        tab.h.state_mut().add_effect(node, slug, on);
        assert_eq!(tab.effects()[0].0, slug);
        tab.key(Key::Escape);
        for _ in 0..200 {
            tab.h.step();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        tab.run(supersilvia::transport::Command::Play);
        tab.h.run_steps(20);
        tab.run(supersilvia::transport::Command::Pause);
        tab.h.run_steps(2);
        let seen = tab.picture();
        tab.rewind();
        assert_eq!(tab.h.state().undo_len(), steps + 1);
        assert!(tab.h.state_mut().undo());
        tab.settle();
        seen
    };
    // Each last one is under the id both were tried as.
    for (tried, slug) in [
        (["fluid", "autoexposure"], "fluid"),
        (["autoexposure", "fluid"], "autoexposure"),
        (["fluid", "rotozoom"], "shakycam"),
    ] {
        let alone = chosen(&mut tab, &[], slug);
        let after = chosen(&mut tab, &tried, slug);
        // A Fluid is a tick or two further on some days than on others, and half of white away
        // when it goes on from where another was.
        let by = apart(&alone, &after);
        assert!(by < 40, "{slug} after {tried:?}: {by}");
    }
}
