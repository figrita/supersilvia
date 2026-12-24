// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 2: a hand on a timeline's rows. Every gesture goes in as pointer and key events and is
//! checked by the frames it leaves, worked out by hand, and by the one step it is to undo.
//!
//! Most of it is the tab alone on a [`Stage`]: a document, a desk, media that are made up here,
//! and a playhead that goes where it is told. Four points are a frame there and the first frame is
//! forty points in, so ten frames are forty points. The last few drive the whole app, for what is
//! read before the rows are: the keys, the clipboard, the zoom and what is dropped.

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::graph::{Graph, NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::render::adapter;
use supersilvia::timeline::curve::Ease;
use supersilvia::timeline::edit::{self, Change, Edit, Lifted};
use supersilvia::timeline::paint::Paint;
use supersilvia::timeline::wave::{Loud, Wave};
use supersilvia::timeline::ways::{Crossing, Enter};
use supersilvia::timeline::words::{Ink, Style, Words};
use supersilvia::timeline::{
    Clip, ClipId, Frames, Head, Knob, Mark, Row, RowId, RowKind, Shape, Source, Timeline,
};
use supersilvia::transport;
use supersilvia::ui::maininput::Carried;
use supersilvia::ui::theme::{self, Theme};
use supersilvia::ui::timeline::{
    CaptionFile, CarriedPatch, Clipboard, Desk, Ended, Film, LetGo, Media, Picked, State, View,
    Voice,
};
use supersilvia::ui::{CanvasFrame, CanvasPrefs, OutputReadout, Uniforms};
use supersilvia::{App, Command};

const A: &str = "assets/a.mp4";
const B: &str = "assets/b.mp4";
const SONG: &str = "assets/song.wav";

/// The one device this process draws its snapshots on: `tests/ui.rs` says why there is one, and
/// why it is the integrated GPU's.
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

/// Media that are not files: every video is ten seconds of the one strip of pictures, and every
/// sound a minute of the one wave.
#[derive(Default)]
struct Made {
    film: Option<egui::TextureHandle>,
    wave: Arc<Wave>,
}

/// A strip of eight by four pictures: a sun going down over hills.
fn sunset() -> egui::ColorImage {
    const TILE: (usize, usize) = (64, 36);
    let size = [TILE.0 * 8, TILE.1 * 4];
    let at = |x: usize, y: usize| {
        let tile = (y / TILE.1) * 8 + x / TILE.0;
        let (x, y) = ((x % TILE.0) as f32, (y % TILE.1) as f32);
        let t = tile as f32 / 31.0;
        let sun = pos2(14.0 + 36.0 * t, 8.0 + 16.0 * t);
        let near = 24.0 + 4.0 * (x * 0.11).sin();
        let far = 19.0 + 5.0 * (x * 0.07 + 2.0).sin();
        let part = |a: f32, b: f32, t: f32| ((a + (b - a) * t) * 255.0) as u8;
        if y > near {
            egui::Color32::from_rgb(part(0.11, 0.05, t), part(0.2, 0.07, t), part(0.17, 0.1, t))
        } else if y > far {
            egui::Color32::from_rgb(part(0.25, 0.15, t), part(0.4, 0.14, t), part(0.4, 0.24, t))
        } else if pos2(x, y).distance(sun) < 5.0 {
            egui::Color32::from_rgb(255, part(0.95, 0.6, t), part(0.7, 0.3, t))
        } else {
            let down = y / 36.0;
            egui::Color32::from_rgb(
                part(0.4, 0.8, t * (0.5 + down)),
                part(0.66, 0.36, t),
                part(0.85, 0.42, t),
            )
        }
    };
    let all = (0..size[1]).flat_map(|y| (0..size[0]).map(move |x| (x, y)));
    egui::ColorImage::new(size, all.map(|(x, y)| at(x, y)).collect())
}

/// A minute of a drum, two beats a second, over a bed that swells.
fn drum() -> Wave {
    let peaks = (0..6000).map(|i| {
        let t = f64::from(i) / 100.0;
        let beat = (-(t * 2.0).fract() * 6.0).exp();
        let bed = 0.24 + 0.16 * (t * 0.35).sin();
        let grain = 0.55 + 0.45 * (f64::from(i) * 12.9898).sin();
        let loud = ((beat * 0.75 + bed) * grain).min(1.0) * 127.0;
        (-(loud * 0.86) as i8, loud as i8)
    });
    Wave {
        rate: 100.0,
        peaks: peaks.collect(),
    }
}

impl Media for Made {
    fn name(&self, source: &Source) -> String {
        match source {
            Source::Text(words) => words.name(),
            Source::Color(paint) => paint.name().to_owned(),
            Source::Output(_) => "Tunnel".to_owned(),
            _ => {
                let file = source.asset().unwrap_or_default();
                file.rsplit('/').next().unwrap_or(file).to_owned()
            }
        }
    }

    fn shape(&self, source: &Source) -> Option<Shape> {
        let seconds = match source {
            Source::Video(_) => 10.0,
            Source::Sound(file) if file != SONG => 10.0,
            Source::Sound(_) => 60.0,
            _ => return Some(Shape::default()),
        };
        if source.asset().is_some_and(|file| file.contains("new")) {
            return None;
        }
        Some(Shape {
            seconds: Some(seconds),
            size: Some((1920, 1080)),
            fps: Some(30.0),
            sound: true,
            ..Shape::default()
        })
    }

    fn state(&self, source: &Source) -> State {
        match source.asset() {
            Some(file) if file.contains("gone") => State::Missing,
            Some(file) if file.contains("broken") => State::Unreadable,
            Some(file) if file.contains("later") => State::Preparing(Some(0.4)),
            _ => State::Ready,
        }
    }

    fn patches(&self) -> Vec<(NodeId, String)> {
        Vec::new()
    }

    fn film(&self, source: &Source) -> Option<Film> {
        let film = self.film.as_ref()?;
        let state = self.state(source);
        let shown = matches!(source, Source::Video(_) | Source::Picture(_));
        (shown && state == State::Ready).then(|| Film {
            texture: film.id(),
            grid: (8, 4),
            count: 32,
            every: 10.0 / 31.0,
            aspect: 16.0 / 9.0,
        })
    }

    fn wave(&self, source: &Source) -> Option<Arc<Wave>> {
        matches!(source, Source::Sound(_)).then(|| Arc::clone(&self.wave))
    }
}

/// The tab on its own.
struct Stage {
    app: App,
    node: NodeId,
    /// An Output of a patch on another workspace.
    patch: NodeId,
    desk: Desk,
    media: Made,
    head: Head,
    loud: Loud,
    theme: Theme,
    /// What the tab asked for that is no edit.
    navigate: Option<(WorkspaceId, NodeId)>,
    dropped: Vec<(Vec<std::path::PathBuf>, LetGo)>,
    landed: Vec<(Vec<Picked>, LetGo)>,
    make_patch: Option<ClipId>,
    copied: Option<Lifted>,
    captions: Option<CaptionFile>,
    /// What it had the status line say.
    said: Option<String>,
    /// The film last made of it, and what it went without.
    made: Option<(std::path::PathBuf, Vec<String>)>,
    /// How long the last pass of it was.
    took: Duration,
    /// A payload to put in the hand on the next pass.
    carry: Option<Source>,
    /// The playhead does not answer: what it is asked waits here.
    slow: bool,
    waiting: Vec<transport::Command>,
    /// Steps there were to undo when it was first shown.
    set_up: usize,
    dressed: bool,
}

impl Stage {
    fn new() -> Self {
        let mut app = App::headless();
        let first = app.graph().default_workspace();
        let add = Command::AddNode {
            slug: "output",
            at: Pos2::ZERO,
            workspace: first,
        };
        app.apply(add).unwrap();
        let patch = app.graph().iter().map(|(id, _)| id).last().unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let (node, _) = app.graph().timeline_on(on).unwrap();
        let mut desk = Desk::default();
        desk.picture = false;
        Self {
            app,
            node,
            patch,
            desk,
            media: Made::default(),
            head: Head::default(),
            loud: Loud::default(),
            theme: Theme::default(),
            navigate: None,
            dropped: Vec::new(),
            landed: Vec::new(),
            make_patch: None,
            copied: None,
            captions: None,
            said: None,
            made: None,
            took: Duration::ZERO,
            carry: None,
            slow: false,
            waiting: Vec::new(),
            set_up: 0,
            dressed: false,
        }
    }

    fn timeline(&self) -> &Arc<Timeline> {
        let node = self.app.graph().get(self.node).unwrap();
        node.timeline().unwrap()
    }

    fn edit(&mut self, changes: Vec<Change>) {
        let edit = Edit::new("Set up", changes);
        let node = self.node;
        let edit = Command::EditTimeline { node, edit };
        self.app.apply(edit).unwrap();
    }

    /// The same, for one clip's Volume.
    fn edit_volume(&mut self, id: u32, volume: f32) {
        let ids = BTreeSet::from([ClipId(id)]);
        let turn = |clip: &mut Clip| clip.set(Knob::Volume, volume);
        let changes = edit::setting(self.timeline(), &ids, turn);
        self.edit(changes);
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        if !std::mem::replace(&mut self.dressed, true) {
            ui.ctx().set_fonts(theme::fonts());
            theme::apply(ui.ctx(), &self.theme);
            let film = sunset();
            let options = egui::TextureOptions::LINEAR;
            self.media.film = Some(ui.ctx().load_texture("film", film, options));
            self.media.wave = Arc::new(drum());
            self.set_up = self.app.undo_len();
            return;
        }
        match self.carry.take() {
            Some(Source::Output(node)) => {
                egui::DragAndDrop::set_payload(ui.ctx(), CarriedPatch(node));
            }
            Some(source) => {
                let file = source.asset().unwrap().to_owned();
                egui::DragAndDrop::set_payload(ui.ctx(), Carried(vec![(file, None)]));
            }
            None => {}
        }
        let timeline = Arc::clone(self.timeline());
        let view = View {
            graph: self.app.graph(),
            node: self.node,
            timeline: &timeline,
            head: self.head,
            loud: self.loud,
            media: &self.media,
            lettered: &HashMap::new(),
            theme: &self.theme,
            lock_cursor: false,
            readout: &OutputReadout::default(),
            render: None,
            popped: &[],
            frame: &unread(self.app.graph(), &self.theme),
            ended: (self.made.as_ref()).map(|(file, without)| Ended::Made(file, without)),
            clipboard: (self.copied.as_ref()).map_or(Clipboard::Empty, Clipboard::Here),
            voice: Voice::default(),
        };
        let from = Instant::now();
        let out = supersilvia::ui::timeline::show(ui, &mut self.desk, &view);
        self.took = from.elapsed();
        self.waiting.extend(out.transport);
        if !self.slow {
            for command in std::mem::take(&mut self.waiting) {
                match command {
                    transport::Command::Play => self.head.playing = true,
                    transport::Command::Pause => self.head.playing = false,
                    transport::Command::Seek(at) => self.head.at = at,
                }
            }
        }
        for command in out.effects.commands {
            self.app.apply(command).unwrap();
        }
        if let Some(node) = out.effects.cancel_timeline {
            assert!(self.app.cancel_timeline_drag(node), "a drag to put back");
        }
        self.navigate = out.effects.navigate.or(self.navigate);
        self.dropped.extend(out.dropped);
        self.landed.extend(out.landed);
        self.make_patch = out.patch.or(self.make_patch);
        self.copied = out.copied.or(self.copied.take());
        self.captions = out.captions.or(self.captions);
        self.said = out.said.or(self.said.take());
        if ui.ctx().input(|i| i.pointer.any_released()) {
            self.app.end_gesture();
        }
    }
}

/// What the panel beside the picture is drawn from, with nothing in it: no picture and no panel
/// is up here.
fn unread<'a>(graph: &'a Graph, theme: &'a Theme) -> CanvasFrame<'a> {
    fn none<T: Default>() -> &'static T {
        Box::leak(Box::default())
    }
    CanvasFrame {
        graph,
        workspace: graph.default_workspace(),
        notes: none(),
        scopes: none(),
        playheads: none(),
        traces: none(),
        captions: none(),
        curves: none(),
        pucks: none(),
        gears: none(),
        gear_captions: none(),
        uniforms: Uniforms::of(none()),
        thumbs: none(),
        tabs: none(),
        assets: &[],
        posters: none(),
        theme,
        project_background: false,
        cleared: false,
        costs: none(),
        readouts: none(),
        bindings: none(),
        learning: None,
        ghosts: &[],
        sampling: none(),
        faults: none(),
        live: none(),
        popped: &[],
        render: None,
        clipboard: false,
        window_open: false,
        main_input_unset: false,
        mixer: None,
        nodes_menu_open: false,
        prefs: CanvasPrefs {
            lock_cursor: false,
            scroll_x_inverted: false,
            port_hover_highlight: false,
            cable_droop: false,
            phi_cables: false,
            node_shadow: false,
            minimap: false,
            zoom: (1.0, 1.0),
        },
    }
}

type Tab<'a> = Harness<'a, Stage>;

/// The tab with `set` done to its timeline, four points to a frame.
fn tab<'a>(set: impl FnOnce(&mut Stage)) -> Tab<'a> {
    let mut stage = Stage::new();
    set(&mut stage);
    stage.desk.scale = Some(4.0);
    stage.desk.first = -10.0;
    // Catching is asked for by the tests of it, so a frame in the others is where it was put.
    stage.desk.catching = false;
    let size = vec2(1016.0, 416.0);
    let mut h = Harness::builder()
        .with_size(size)
        .renderer(renderer())
        .build_ui_state(|ui, stage: &mut Stage| stage.show(ui), stage);
    h.run_steps(3);
    h
}

/// Room for a menu down to its last entry.
fn taller(h: &mut Tab<'_>) {
    h.set_size(vec2(1016.0, 600.0));
    h.run_steps(2);
}

fn clip(id: u32, source: Source, start: Frames, length: Frames) -> Clip {
    Clip::new(ClipId(id), source, start, length)
}

fn video(file: &str) -> Source {
    Source::Video(file.into())
}

/// Clips on the first row of their kind.
fn put(stage: &mut Stage, clips: Vec<Clip>) {
    let row = |stage: &Stage, kind| stage.timeline().outward(kind)[0].id;
    let changes = clips.into_iter().map(|clip| Change::Put {
        row: row(stage, clip.source.kind()),
        clip,
    });
    let changes = changes.collect();
    stage.edit(changes);
}

/// `A` on frames 10 to 70 and `B` on 100 to 160.
fn two<'a>() -> Tab<'a> {
    tab(|stage| {
        put(
            stage,
            vec![clip(10, video(A), 10, 60), clip(11, video(B), 100, 60)],
        );
    })
}

/// `A` on 10 to 70 with its own sound under it, linked.
fn pair(stage: &mut Stage) {
    let mut picture = clip(10, video(A), 10, 60);
    let mut sound = clip(11, Source::Sound(A.into()), 10, 60);
    (picture.link, sound.link) = (Some(12), Some(12));
    put(stage, vec![picture, sound]);
}

fn lanes(h: &Tab<'_>) -> Rect {
    h.get_by_label("Rows").rect()
}

/// Where a frame is across the rows.
fn x(h: &Tab<'_>, frame: f32) -> f32 {
    let desk = &h.state().desk;
    lanes(h).min.x + (f64::from(frame) - desk.first) as f32 * desk.scale.unwrap()
}

/// The middle of the row of this name.
fn y(h: &Tab<'_>, row: &str) -> f32 {
    h.get_by_label(&format!("Row {row}")).rect().center().y
}

fn at(h: &Tab<'_>, frame: f32, row: &str) -> Pos2 {
    pos2(x(h, frame), y(h, row))
}

/// Every clip's row, first frame and frame after its last.
fn places(h: &Tab<'_>) -> Vec<(String, Frames, Frames)> {
    let timeline = h.state().timeline();
    let rows = timeline.rows.iter();
    let clips = rows.flat_map(|r| r.clips.iter().map(move |c| (r.id, c)));
    clips
        .map(|(row, c)| (timeline.row_name(row), c.start, c.end()))
        .collect()
}

fn place(row: &str, from: Frames, to: Frames) -> (String, Frames, Frames) {
    (row.to_owned(), from, to)
}

fn button(h: &mut Tab<'_>, at: Pos2, which: PointerButton, pressed: bool, held: Modifiers) {
    let events = &mut h.input_mut().events;
    events.push(Event::PointerButton {
        pos: at,
        button: which,
        pressed,
        modifiers: held,
    });
}

/// What is held from now on, as a window tells it.
fn hold(h: &mut Tab<'_>, held: Modifiers) {
    h.input_mut().events.push(Event::ModifiersChanged(held));
}

fn press(h: &mut Tab<'_>, at: Pos2, held: Modifiers) {
    hold(h, held);
    h.hover_at(at);
    h.step();
    button(h, at, PointerButton::Primary, true, held);
    h.step();
}

fn go(h: &mut Tab<'_>, to: Pos2) {
    h.hover_at(to);
    h.step();
}

fn let_go(h: &mut Tab<'_>, at: Pos2) {
    let held = h.ctx.input(|i| i.modifiers);
    button(h, at, PointerButton::Primary, false, held);
    h.step();
    hold(h, Modifiers::NONE);
    h.step();
}

/// Press, go there in three moves, and let go.
fn drag_with(h: &mut Tab<'_>, from: Pos2, to: Pos2, held: Modifiers) {
    press(h, from, held);
    for part in [0.3, 0.7, 1.0] {
        go(h, from + (to - from) * part);
    }
    let_go(h, to);
}

fn drag(h: &mut Tab<'_>, from: Pos2, to: Pos2) {
    drag_with(h, from, to, Modifiers::NONE);
}

fn click_with(h: &mut Tab<'_>, at: Pos2, held: Modifiers) {
    press(h, at, held);
    let_go(h, at);
}

fn click(h: &mut Tab<'_>, at: Pos2) {
    click_with(h, at, Modifiers::NONE);
}

fn right_click(h: &mut Tab<'_>, at: Pos2) {
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        button(h, at, PointerButton::Secondary, pressed, Modifiers::NONE);
    }
    // The menu's first pass measures it.
    h.run_steps(3);
}

/// Both clicks in one pass, which is what is quick enough on the harness's clock.
fn double_click(h: &mut Tab<'_>, at: Pos2) {
    h.hover_at(at);
    h.step();
    for pressed in [true, false, true, false] {
        button(h, at, PointerButton::Primary, pressed, Modifiers::NONE);
    }
    h.run_steps(2);
}

fn choose(h: &mut Tab<'_>, entry: &str) {
    h.get_by_label(entry).click();
    h.run_steps(2);
}

fn key(h: &mut Tab<'_>, held: Modifiers, key: Key) {
    h.key_press_modifiers(held, key);
    h.run_steps(2);
}

fn bare(h: &mut Tab<'_>, which: Key) {
    key(h, Modifiers::NONE, which);
}

fn selected(h: &Tab<'_>) -> Vec<u32> {
    h.state().desk.selected.iter().map(|id| id.0).collect()
}

/// How many steps there are to undo, over what setting up took.
fn steps(h: &Tab<'_>) -> usize {
    let names = h.state().app.undo_len();
    names - h.state().set_up
}

/// Undo the one step and check it was named so.
fn undo(h: &mut Tab<'_>, name: &str) {
    assert_eq!(steps(h), 1, "one step");
    assert_eq!(h.state().app.undo_name().as_deref(), Some(name));
    h.state_mut().app.undo();
    h.run_steps(2);
}

fn head(h: &Tab<'_>) -> Frames {
    h.state().timeline().fps.frame(h.state().head.at)
}

#[test]
fn a_drag_moves_a_clip_and_is_one_step() {
    let mut h = two();
    let from = at(&h, 40.0, "Picture 1");
    press(&mut h, from, Modifiers::NONE);
    go(&mut h, from + vec2(40.0, 0.0));
    let moved = [place("Picture 1", 20, 80), place("Picture 1", 100, 160)];
    assert_eq!(places(&h), moved, "live, as it goes");
    go(&mut h, from + vec2(61.0, 0.0));
    let_go(&mut h, from + vec2(61.0, 0.0));
    let moved = [place("Picture 1", 25, 85), place("Picture 1", 100, 160)];
    assert_eq!(places(&h), moved, "fifteen frames and a bit");
    undo(&mut h, "Move clip");
    let was = [place("Picture 1", 10, 70), place("Picture 1", 100, 160)];
    assert_eq!(places(&h), was);
}

#[test]
fn a_press_that_does_not_go_is_a_click_and_moves_nothing() {
    let mut h = two();
    let from = at(&h, 40.0, "Picture 1");
    drag(&mut h, from, from + vec2(3.0, 0.0));
    assert_eq!((steps(&h), selected(&h)), (0, vec![10]));
}

#[test]
fn an_edge_catches_and_shift_passes_it_by() {
    let mut h = two();
    h.state_mut().desk.catching = true;
    let from = at(&h, 40.0, "Picture 1");
    // Its end would be on 99, a frame short of the next clip.
    let to = from + vec2(29.0 * 4.0, 0.0);
    drag(&mut h, from, to);
    assert_eq!(places(&h)[0], place("Picture 1", 40, 100));
    undo(&mut h, "Move clip");
    drag_with(&mut h, from, to, Modifiers::SHIFT);
    // Pressed with Shift it is added to the selection, and dragged all the same.
    assert_eq!(places(&h)[0], place("Picture 1", 39, 99));
}

#[test]
fn a_clip_goes_to_a_row_out_and_makes_one_where_there_is_none() {
    let mut h = two();
    let from = at(&h, 40.0, "Picture 1");
    drag(&mut h, from, from - vec2(0.0, 56.0));
    let moved = [place("Picture 2", 10, 70), place("Picture 1", 100, 160)];
    assert_eq!(places(&h), moved);
    undo(&mut h, "Move clip");
    assert_eq!(h.state().timeline().rows.len(), 2, "the row went with it");
    // Pulled down among the sounds it stays where pictures go.
    drag(&mut h, from, from + vec2(40.0, 90.0));
    assert_eq!(places(&h)[0], place("Picture 1", 20, 80));
}

#[test]
fn only_words_are_dragged_onto_the_captions() {
    let mut h = tab(|stage| {
        let mut row = Row::new(RowId(40), RowKind::Picture);
        row.captions = Some(Style::captions());
        stage.edit(vec![Change::AddRow { row, at: 0 }]);
        put(stage, vec![clip(10, video(A), 10, 60)]);
        let text = clip(11, Source::Text(Words::new("Hello")), 100, 60);
        put(stage, vec![text]);
    });
    // The row in front is the captions, the one over Picture 1.
    let up = |h: &Tab<'_>| vec2(0.0, y(h, "Picture 2") - y(h, "Picture 1"));
    let (from, by) = (at(&h, 40.0, "Picture 1"), up(&h));
    press(&mut h, from, Modifiers::NONE);
    go(&mut h, from + by);
    assert_eq!(places(&h)[0], place("Picture 1", 10, 70), "it stays behind");
    let_go(&mut h, from + by);
    assert_eq!(steps(&h), 0);

    let (from, by) = (at(&h, 130.0, "Picture 1"), up(&h));
    drag(&mut h, from, from + by);
    assert_eq!(places(&h)[0], place("Picture 2", 100, 160));
    undo(&mut h, "Move clip");

    // One carried there is shown and put down behind them as well.
    let to = at(&h, 200.0, "Picture 2");
    h.hover_at(to);
    h.step();
    button(&mut h, to, PointerButton::Primary, true, Modifiers::NONE);
    h.state_mut().carry = Some(Source::Picture("assets/still.png".into()));
    h.run_steps(2);
    let_go(&mut h, to);
    assert!(places(&h).contains(&place("Picture 1", 200, 350)));
}

#[test]
fn escape_puts_a_drag_back_and_the_rest_of_it_does_nothing() {
    let mut h = two();
    let from = at(&h, 40.0, "Picture 1");
    press(&mut h, from, Modifiers::NONE);
    go(&mut h, from + vec2(80.0, -60.0));
    assert_eq!(places(&h)[0], place("Picture 2", 30, 90));
    bare(&mut h, Key::Escape);
    let was = [place("Picture 1", 10, 70), place("Picture 1", 100, 160)];
    assert_eq!((places(&h), steps(&h)), (was.to_vec(), 0));
    assert_eq!(h.state().timeline().rows.len(), 2);
    go(&mut h, from + vec2(20.0, 0.0));
    let_go(&mut h, from + vec2(20.0, 0.0));
    assert_eq!((places(&h), steps(&h)), (was.to_vec(), 0));
    assert_eq!(selected(&h), [10], "and it is still selected");
}

#[test]
fn a_drag_with_alt_takes_a_copy_and_leaves_the_clip() {
    let mut h = two();
    let from = at(&h, 40.0, "Picture 1");
    let was = [place("Picture 1", 10, 70), place("Picture 1", 100, 160)];
    press(&mut h, from, Modifiers::ALT);
    go(&mut h, from + vec2(0.0, -60.0));
    let copied = [&[place("Picture 2", 10, 70)][..], &was].concat();
    assert_eq!(places(&h), copied, "live, as it goes");
    // Back on its row it is over the second of them, and goes after that.
    go(&mut h, from + vec2(400.0, 0.0));
    let_go(&mut h, from + vec2(400.0, 0.0));
    hold(&mut h, Modifiers::NONE);
    let copied = [&was[..], &[place("Picture 1", 160, 220)]].concat();
    assert_eq!(places(&h), copied);
    assert_eq!(h.state().timeline().rows.len(), 2, "with no row left over");
    let copy = selected(&h);
    assert!(copy.len() == 1 && copy != [10], "{copy:?}");
    undo(&mut h, "Copy clip");
    assert_eq!(places(&h), was);

    // Put back, there is none and what it was of is still selected.
    drag(&mut h, from, from);
    press(&mut h, from, Modifiers::ALT);
    go(&mut h, from + vec2(400.0, 0.0));
    bare(&mut h, Key::Escape);
    let_go(&mut h, from + vec2(400.0, 0.0));
    hold(&mut h, Modifiers::NONE);
    assert_eq!((places(&h), steps(&h)), (was.to_vec(), 0));
    assert_eq!(selected(&h), [10]);
    // And a click is a click.
    drag_with(&mut h, from, from, Modifiers::ALT);
    assert_eq!((steps(&h), selected(&h)), (0, vec![10]));
}

#[test]
fn a_drag_back_to_where_it_began_leaves_no_step() {
    let mut h = two();
    let from = at(&h, 40.0, "Picture 1");
    press(&mut h, from, Modifiers::NONE);
    go(&mut h, from + vec2(80.0, 0.0));
    assert_eq!(steps(&h), 1);
    go(&mut h, from);
    let_go(&mut h, from);
    assert_eq!((steps(&h), places(&h)[0].1), (0, 10));
}

#[test]
fn an_end_trims_as_far_as_there_is_something_to_play() {
    let mut h = two();
    // Two points in from its end, where a hand has the end and not the clip.
    let end = at(&h, 70.0, "Picture 1") - vec2(2.0, 0.0);
    drag(&mut h, end, end - vec2(80.0, 0.0));
    assert_eq!(places(&h)[0], place("Picture 1", 10, 50));
    undo(&mut h, "Trim clip");
    let start = at(&h, 10.0, "Picture 1") + vec2(2.0, 0.0);
    drag(&mut h, start, start + vec2(60.0, 0.0));
    assert_eq!(places(&h)[0], place("Picture 1", 25, 70));
    let from = h.state().timeline().clip(ClipId(10)).unwrap().from;
    assert!((from - 0.5).abs() < 1e-9, "fifteen frames in: {from}");
    undo(&mut h, "Trim clip");
    // It begins at its file's beginning, so there is nothing before to draw out.
    drag(&mut h, start, start - vec2(30.0, 0.0));
    assert_eq!((steps(&h), places(&h)[0].1), (0, 10));
}

#[test]
fn an_end_with_alt_plays_the_same_part_over_another_length() {
    let mut h = two();
    let end = at(&h, 70.0, "Picture 1") - vec2(2.0, 0.0);
    drag_with(&mut h, end, end - vec2(120.0, 0.0), Modifiers::ALT);
    assert_eq!(places(&h)[0], place("Picture 1", 10, 40));
    let speed = h.state().timeline().clip(ClipId(10)).unwrap().speed;
    assert!((speed - 2.0).abs() < 1e-9, "{speed}");
    undo(&mut h, "Stretch clip");
}

/// Two shots with their sounds, a second into their files, one right after the other.
fn shots(stage: &mut Stage) {
    let shot = |id, source, start, link| Clip {
        link: Some(link),
        from: 1.0,
        ..clip(id, source, start, 60)
    };
    let sound = || Source::Sound(A.into());
    let first = [shot(10, video(A), 10, 12), shot(11, sound(), 10, 12)];
    let second = [shot(20, video(A), 70, 22), shot(21, sound(), 70, 22)];
    put(stage, [first, second].concat());
}

/// Ctrl moves the cut, and Alt with it leaves what is linked: the picture's cut goes and the
/// sounds stay, or the other way round. With nothing right beside the clip it is its end alone.
#[test]
fn a_cut_with_ctrl_and_alt_leaves_what_is_linked() {
    let mut h = tab(shots);
    let at_ends = |h: &Tab<'_>| {
        let ends = |row: &str| {
            let all = places(h).into_iter().filter(|p| p.0 == row);
            all.map(|(_, from, to)| (from, to)).collect::<Vec<_>>()
        };
        (ends("Picture 1"), ends("Sound 1"))
    };
    let was = vec![(10, 70), (70, 130)];
    let alone = Modifiers::COMMAND | Modifiers::ALT;
    for ripple in [false, true] {
        if h.state().desk.rippling() != ripple {
            bare(&mut h, Key::B);
        }
        let cut = at(&h, 70.0, "Picture 1") - vec2(2.0, 0.0);
        drag_with(&mut h, cut, cut + vec2(60.0, 0.0), alone);
        let rolled = vec![(10, 85), (85, 130)];
        assert_eq!(at_ends(&h), (rolled.clone(), was.clone()));
        undo(&mut h, "Roll cut");
        // From the other side of it, on the sounds.
        let cut = at(&h, 70.0, "Sound 1") + vec2(2.0, 0.0);
        drag_with(&mut h, cut, cut - vec2(60.0, 0.0), alone);
        assert_eq!(at_ends(&h), (was.clone(), vec![(10, 55), (55, 130)]));
        undo(&mut h, "Roll cut");
        drag_with(&mut h, cut, cut + vec2(60.0, 0.0), Modifiers::COMMAND);
        assert_eq!(at_ends(&h), (rolled.clone(), rolled), "both without Alt");
        undo(&mut h, "Roll cut");

        let end = at(&h, 130.0, "Sound 1") - vec2(2.0, 0.0);
        drag_with(&mut h, end, end + vec2(40.0, 0.0), alone);
        assert_eq!(at_ends(&h), (was.clone(), vec![(10, 70), (70, 140)]));
        undo(&mut h, "Trim clip");
    }
}

#[test]
fn ctrl_slides_what_a_clip_plays_under_it() {
    let mut h = tab(|stage| {
        pair(stage);
        let still = Source::Picture("assets/still.png".into());
        let mut shifted = Vec::new();
        for clip in stage.timeline().rows.iter().flat_map(|r| r.clips.clone()) {
            shifted.push(Clip { from: 1.0, ..clip });
        }
        put(stage, shifted);
        put(stage, vec![clip(20, still, 100, 60)]);
    });
    let from = |h: &Tab<'_>| {
        let timeline = h.state().timeline();
        [10, 11].map(|id| (timeline.clip(ClipId(id)).unwrap().from * 30.0).round())
    };
    let was = places(&h);
    let body = at(&h, 40.0, "Picture 1");
    // Twelve frames to the right: it begins twelve frames earlier in its file, and its sound.
    press(&mut h, body, Modifiers::COMMAND);
    go(&mut h, body + vec2(48.0, 0.0));
    assert!(h.state().timeline().clip(ClipId(10)).unwrap().from < 1.0);
    let_go(&mut h, body + vec2(48.0, 0.0));
    hold(&mut h, Modifiers::NONE);
    assert_eq!((from(&h), places(&h)), ([18.0; 2], was.clone()));
    undo(&mut h, "Slip clip");
    // To where the file begins and no further, and as far as it goes.
    drag_with(&mut h, body, body + vec2(300.0, 0.0), Modifiers::COMMAND);
    assert_eq!(from(&h), [0.0; 2]);
    undo(&mut h, "Slip clip");
    // Its last frame is the file's: ten seconds of it, and sixty frames of those here.
    drag_with(&mut h, body, body - vec2(1600.0, 0.0), Modifiers::COMMAND);
    assert_eq!(from(&h), [240.0; 2]);
    undo(&mut h, "Slip clip");
    // A still has one picture, and a click is still a click.
    let still = at(&h, 130.0, "Picture 1");
    drag_with(&mut h, still, still + vec2(48.0, 0.0), Modifiers::COMMAND);
    assert_eq!((places(&h), steps(&h)), (was, 0));
}

#[test]
fn ctrl_moves_a_cut_and_both_its_edges() {
    let mut h = tab(|stage| {
        put(
            stage,
            vec![clip(10, video(A), 10, 60), {
                let mut next = clip(11, video(B), 70, 60);
                next.from = 1.0;
                next
            }],
        );
    });
    // From either side of it.
    for side in [-3.0, 3.0] {
        let cut = at(&h, 70.0, "Picture 1") + vec2(side, 0.0);
        drag_with(&mut h, cut, cut + vec2(-40.0, 0.0), Modifiers::COMMAND);
        let rolled = [place("Picture 1", 10, 60), place("Picture 1", 60, 130)];
        assert_eq!(places(&h), rolled);
        undo(&mut h, "Roll cut");
        // A second is all there is of the next before where it begins.
        drag_with(&mut h, cut, cut + vec2(-200.0, 0.0), Modifiers::COMMAND);
        assert_eq!(places(&h)[0], place("Picture 1", 10, 40));
        undo(&mut h, "Roll cut");
    }
    // An end with nothing beside it is trimmed.
    let end = at(&h, 130.0, "Picture 1") - vec2(3.0, 0.0);
    drag_with(&mut h, end, end - vec2(40.0, 0.0), Modifiers::COMMAND);
    assert_eq!(places(&h)[1], place("Picture 1", 70, 120));
    undo(&mut h, "Trim clip");
}

#[test]
fn a_corner_fades() {
    let mut h = two();
    let row = h.get_by_label("Row Picture 1").rect();
    let corner = pos2(x(&h, 10.0) + 6.0, row.min.y + 8.0);
    drag(&mut h, corner, corner + vec2(48.0, 0.0));
    let fade = |h: &Tab<'_>| h.state().timeline().clip(ClipId(10)).unwrap().fade;
    assert_eq!(fade(&h), (12, 0));
    assert_eq!(steps(&h), 1);
    // And from where it is now, back and beyond.
    let corner = pos2(x(&h, 22.0), row.min.y + 8.0);
    drag(&mut h, corner, corner - vec2(200.0, 0.0));
    assert_eq!((fade(&h), steps(&h)), ((0, 0), 2));
    let corner = pos2(x(&h, 70.0) - 6.0, row.min.y + 8.0);
    drag(&mut h, corner, corner - vec2(40.0, 0.0));
    assert_eq!(fade(&h), (0, 10));
}

#[test]
fn a_short_clip_has_both_ends_and_a_middle() {
    // Two frames are eight points.
    let mut h = tab(|stage| put(stage, vec![clip(10, video(A), 100, 2)]));
    let middle = at(&h, 101.0, "Picture 1");
    drag(&mut h, middle, middle + vec2(40.0, 0.0));
    assert_eq!(places(&h)[0], place("Picture 1", 110, 112));
    undo(&mut h, "Move clip");
    let end = middle + vec2(7.0, 0.0);
    drag(&mut h, end, end + vec2(40.0, 0.0));
    assert_eq!(places(&h)[0], place("Picture 1", 100, 112));
    undo(&mut h, "Trim clip");
}

/// The transition between two is the second's to set, so a click on it chooses that one, and the
/// first keeps its end.
#[test]
fn a_crossing_is_the_clips_that_comes_in() {
    let mut h = tab(|stage| {
        put(
            stage,
            vec![clip(10, video(A), 0, 100), clip(11, video(B), 60, 100)],
        );
    });
    for frame in [62.0, 70.0, 90.0] {
        let there = at(&h, frame, "Picture 1");
        click(&mut h, there);
        assert_eq!(selected(&h), [11], "at {frame}");
    }
    let end = at(&h, 100.0, "Picture 1") - vec2(4.0, 0.0);
    click(&mut h, end);
    assert_eq!(selected(&h), [10]);
}

#[test]
fn a_click_selects_a_pair_and_ctrl_and_shift_add() {
    let mut h = tab(|stage| {
        pair(stage);
        put(stage, vec![clip(20, video(B), 100, 60)]);
    });
    let (first, other) = (at(&h, 40.0, "Picture 1"), at(&h, 130.0, "Picture 1"));
    click(&mut h, first);
    assert_eq!(selected(&h), [10, 11], "a picture and its sound");
    click_with(&mut h, other, Modifiers::COMMAND);
    assert_eq!(selected(&h), [10, 11, 20]);
    click_with(&mut h, first, Modifiers::SHIFT);
    assert_eq!(selected(&h), [20], "and take out");
    click_with(&mut h, first, Modifiers::SHIFT);
    click(&mut h, other);
    assert_eq!(selected(&h), [20], "alone, of several");
    let empty = at(&h, 85.0, "Picture 1");
    click(&mut h, empty);
    assert!(selected(&h).is_empty());
    assert_eq!(steps(&h), 0);
}

#[test]
fn a_drag_moves_all_that_is_selected_and_a_pair_as_one() {
    let mut h = tab(pair);
    let sound = at(&h, 40.0, "Sound 1");
    drag(&mut h, sound, sound + vec2(40.0, 0.0));
    let moved = [place("Picture 1", 20, 80), place("Sound 1", 20, 80)];
    assert_eq!(places(&h), moved);
    undo(&mut h, "Move clip");
    let mut h = two();
    key(&mut h, Modifiers::COMMAND, Key::A);
    let first = at(&h, 40.0, "Picture 1");
    drag(&mut h, first, first + vec2(40.0, 0.0));
    let moved = [place("Picture 1", 20, 80), place("Picture 1", 110, 170)];
    assert_eq!(places(&h), moved);
}

#[test]
fn a_box_selects_what_it_touches() {
    let mut h = two();
    let from = at(&h, 80.0, "Picture 1");
    press(&mut h, from, Modifiers::NONE);
    let to = at(&h, 65.0, "Picture 1") + vec2(0.0, 10.0);
    go(&mut h, to);
    assert_eq!(selected(&h), [10], "as it goes");
    let to = at(&h, 110.0, "Picture 1") + vec2(0.0, 10.0);
    go(&mut h, to);
    assert_eq!(selected(&h), [11]);
    let_go(&mut h, to);
    assert_eq!((selected(&h), steps(&h)), (vec![11], 0));
    // With Shift, beside what was.
    let to = at(&h, 60.0, "Picture 1") + vec2(0.0, 10.0);
    drag_with(&mut h, from, to, Modifiers::SHIFT);
    assert_eq!(selected(&h), [10, 11]);
}

#[test]
fn the_cursor_says_what_would_happen() {
    use egui::CursorIcon as C;
    let mut h = two();
    let on = |h: &mut Tab<'_>, to: Pos2| {
        go(h, to);
        h.output().platform_output.cursor_icon
    };
    let middle = at(&h, 40.0, "Picture 1");
    let start = at(&h, 10.0, "Picture 1") + vec2(2.0, 0.0);
    let end = at(&h, 70.0, "Picture 1") - vec2(2.0, 0.0);
    assert_eq!(on(&mut h, middle), C::Grab);
    assert_eq!(on(&mut h, start), C::ResizeWest);
    assert_eq!(on(&mut h, end), C::ResizeEast);
    let empty = at(&h, 85.0, "Picture 1");
    assert_eq!(on(&mut h, empty), C::Default);
    hold(&mut h, Modifiers::COMMAND);
    assert_eq!(on(&mut h, middle), C::ResizeHorizontal, "it would slip");
    assert_eq!(on(&mut h, end), C::ResizeEast, "there is no cut to roll");
    hold(&mut h, Modifiers::NONE);
    press(&mut h, middle, Modifiers::NONE);
    assert_eq!(on(&mut h, middle + vec2(20.0, 0.0)), C::Grabbing);
}

#[test]
fn a_hand_at_the_edge_scrolls() {
    let mut h = two();
    let from = at(&h, 40.0, "Picture 1");
    press(&mut h, from, Modifiers::NONE);
    let edge = pos2(lanes(&h).max.x - 4.0, from.y);
    go(&mut h, edge);
    let first = h.state().desk.first;
    h.run_steps(20);
    assert!(h.state().desk.first > first + 20.0, "the rows go by");
    let moved = places(&h)[1].1;
    h.run_steps(20);
    assert!(places(&h)[1].1 > moved, "and the clip stays in the hand");
    bare(&mut h, Key::Escape);
    assert_eq!(steps(&h), 0);
}

#[test]
fn a_press_on_the_ruler_takes_the_playhead_along() {
    let mut h = two();
    let ruler = h.get_by_label("Ruler").rect();
    let on = |h: &Tab<'_>, frame| pos2(x(h, frame), ruler.min.y + 8.0);
    let to = on(&h, 50.0);
    press(&mut h, to, Modifiers::NONE);
    assert_eq!(head(&h), 50, "at once");
    let to = on(&h, 73.0);
    go(&mut h, to);
    assert_eq!(head(&h), 73, "and live");
    let_go(&mut h, to);
    assert_eq!(steps(&h), 0);

    // Playing, it is held under the hand and goes on from there.
    h.state_mut().head.playing = true;
    let to = on(&h, 20.0);
    press(&mut h, to, Modifiers::NONE);
    assert!(!h.state().head.playing);
    let_go(&mut h, to);
    assert_eq!((head(&h), h.state().head.playing), (20, true));
}

#[test]
fn the_keys_move_the_playhead() {
    let mut h = two();
    for (press, held, want) in [
        (Key::ArrowRight, Modifiers::NONE, 1),
        (Key::ArrowRight, Modifiers::SHIFT, 11),
        (Key::ArrowLeft, Modifiers::NONE, 10),
        (Key::ArrowDown, Modifiers::NONE, 70),
        (Key::ArrowDown, Modifiers::NONE, 100),
        (Key::ArrowUp, Modifiers::NONE, 70),
        (Key::End, Modifiers::NONE, 160),
        (Key::Home, Modifiers::NONE, 0),
        (Key::ArrowLeft, Modifiers::NONE, 0),
    ] {
        key(&mut h, held, press);
        assert_eq!(head(&h), want, "{press:?}");
    }
    bare(&mut h, Key::Space);
    assert!(h.state().head.playing);
    bare(&mut h, Key::Space);
    assert!(!h.state().head.playing);
    assert_eq!(steps(&h), 0);
}

/// How fast the bar says it goes.
fn rate(h: &Tab<'_>) -> Option<String> {
    let rates = [-8, -4, -2, -1, 1, 2, 4, 8].map(|rate| format!("{rate}x"));
    rates.into_iter().find(|r| h.query_by_label(r).is_some())
}

/// Press a key, and let go of it, in one pass.
fn tap(h: &mut Tab<'_>, key: Key) {
    for pressed in [true, false] {
        h.input_mut().events.push(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
    }
    h.step();
}

/// Stopped, with the playhead on this frame.
fn stand(h: &mut Tab<'_>, frame: Frames) {
    tap(h, Key::K);
    h.run_steps(2);
    let at = h.state().timeline().fps.seconds(frame);
    h.state_mut().head = Head { at, playing: false };
    h.step();
}

/// A quarter of a second goes with every pass here: at 30 a second, seven and a half frames.
#[test]
fn j_k_and_l_wind_the_playhead() {
    let mut h = two();
    let playing = |h: &Tab<'_>| h.state().head.playing;
    let place = |h: &Tab<'_>| h.get_by_label("Catch on edges").rect();
    let was = place(&h);
    stand(&mut h, 30);

    // At once it is played.
    tap(&mut h, Key::L);
    assert_eq!((playing(&h), head(&h), rate(&h)), (true, 30, None));
    // Faster, it is moved, silent, by the time that goes.
    tap(&mut h, Key::L);
    assert!(!playing(&h));
    assert_eq!((head(&h), rate(&h).as_deref()), (30, Some("2x")));
    h.step();
    assert_eq!(head(&h), 45);
    assert!(h.query_by_label("Pause").is_some() && h.query_by_label("Play").is_none());
    tap(&mut h, Key::L);
    h.step();
    assert_eq!((head(&h), rate(&h).as_deref()), (90, Some("4x")));
    // The other way is a step slower, down to playing it, and then back.
    tap(&mut h, Key::J);
    assert_eq!((head(&h), rate(&h).as_deref()), (120, Some("2x")));
    h.step();
    assert_eq!(head(&h), 135);
    tap(&mut h, Key::J);
    assert_eq!((playing(&h), head(&h), rate(&h)), (true, 150, None));
    for want in ["-1x", "-2x", "-4x"] {
        tap(&mut h, Key::J);
        assert_eq!(rate(&h).as_deref(), Some(want));
    }
    // Seven and a half back at once, fifteen at twice, and thirty each at four times.
    assert_eq!(head(&h), 127);
    h.step();
    assert_eq!(head(&h), 97);
    tap(&mut h, Key::L);
    assert_eq!((head(&h), rate(&h).as_deref()), (67, Some("-2x")));
    tap(&mut h, Key::K);
    assert_eq!(head(&h), 52);
    h.run_steps(3);
    assert_eq!((head(&h), rate(&h), playing(&h)), (52, None, false));
    assert!(h.query_by_label("Play").is_some());
    assert_eq!(place(&h), was, "nothing in the bar has moved");

    // From going back at once, on is played.
    tap(&mut h, Key::J);
    tap(&mut h, Key::L);
    assert_eq!((playing(&h), rate(&h)), (true, None));
    // Held down it is one press.
    for _ in 0..3 {
        h.input_mut().events.push(Event::Key {
            key: Key::L,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    assert_eq!(rate(&h).as_deref(), Some("2x"));
    assert_eq!(steps(&h), 0);
}

#[test]
fn winding_stops_at_the_ends_or_goes_round() {
    let mut h = two();
    // Twice as fast from here, and where it is after this many quarters of a second.
    let wind = |h: &mut Tab<'_>, from: Frames, key: Key, passes: usize| {
        stand(h, from);
        tap(h, key);
        tap(h, key);
        h.run_steps(passes);
        (head(h), rate(h).is_some())
    };
    assert_eq!(wind(&mut h, 100, Key::L, 3), (145, true));
    assert_eq!(wind(&mut h, 100, Key::L, 6), (159, false), "its last frame");
    // The first of the two presses goes back at once for a pass.
    assert_eq!(wind(&mut h, 40, Key::J, 1), (17, true));
    assert_eq!(wind(&mut h, 40, Key::J, 6), (0, false));
    // The range, from inside it and from past it.
    let range = vec![Change::Range(Some((20, 80)))];
    h.state_mut().edit(range);
    assert_eq!(wind(&mut h, 50, Key::L, 6), (79, false));
    assert_eq!(wind(&mut h, 50, Key::J, 6), (20, false));
    assert_eq!(wind(&mut h, 90, Key::L, 9), (159, false));
    assert_eq!(wind(&mut h, 15, Key::J, 9), (0, false));
    h.state_mut().edit(vec![Change::Looping(true)]);
    assert_eq!(wind(&mut h, 50, Key::L, 3), (35, true));
    assert_eq!(wind(&mut h, 50, Key::J, 3), (57, true));
}

/// What moves the playhead otherwise, plays it or stops it has it from then on, and so does a
/// hand that drags something.
#[test]
fn winding_ends_with_anything_else() {
    let mut h = two();
    let start = |h: &mut Tab<'_>| {
        stand(h, 150);
        tap(h, Key::J);
        h.run_steps(2);
        assert_eq!((rate(h).as_deref(), head(h)), (Some("-1x"), 135));
    };
    start(&mut h);
    tap(&mut h, Key::Space);
    h.run_steps(2);
    assert_eq!((rate(&h), h.state().head.playing), (None, false));
    start(&mut h);
    tap(&mut h, Key::ArrowRight);
    h.run_steps(2);
    assert_eq!((rate(&h), head(&h)), (None, 128));
    start(&mut h);
    h.state_mut().head.at = 1.0;
    h.run_steps(2);
    assert_eq!((rate(&h), head(&h)), (None, 30));
    start(&mut h);
    h.state_mut().head.playing = true;
    h.step();
    assert!(rate(&h).is_none() && h.state().head.playing);
    start(&mut h);
    let on = pos2(x(&h, 90.0), h.get_by_label("Ruler").rect().min.y + 6.0);
    click(&mut h, on);
    assert_eq!((rate(&h), head(&h)), (None, 90));
    // A press that goes nowhere is no drag.
    start(&mut h);
    let grab = at(&h, 40.0, "Picture 1");
    click(&mut h, grab);
    assert!(rate(&h).is_some());
    drag(&mut h, grab, grab + vec2(40.0, 0.0));
    assert!(rate(&h).is_none());
}

/// The bar answers before the playhead does.
#[test]
fn presses_of_l_count_before_it_is_known_to_play() {
    let mut h = two();
    h.state_mut().slow = true;
    for want in [None, Some("2x"), Some("4x")] {
        tap(&mut h, Key::L);
        assert_eq!(rate(&h).as_deref(), want);
        assert!(h.query_by_label("Pause").is_some());
    }
}

#[test]
fn keys_pressed_faster_than_the_playhead_answers_all_count() {
    let mut h = two();
    h.state_mut().slow = true;
    for _ in 0..3 {
        h.key_press(Key::ArrowRight);
        h.step();
    }
    h.state_mut().slow = false;
    h.step();
    assert_eq!(head(&h), 3);
}

#[test]
fn up_and_down_stop_at_the_marks_and_pass_a_row_that_is_off() {
    let mut h = tab(|stage| {
        let mut off = Row::new(RowId(40), RowKind::Picture);
        off.off = true;
        stage.edit(vec![Change::AddRow { row: off, at: 0 }]);
        put(stage, vec![clip(10, video(A), 10, 60)]);
        let clip = clip(11, video(B), 40, 60);
        stage.edit(vec![Change::Put {
            row: RowId(40),
            clip,
        }]);
        let marks = vec![Mark {
            at: 55,
            name: String::new(),
        }];
        stage.edit(vec![Change::Marks(marks)]);
    });
    for (press, want) in [
        (Key::ArrowDown, 10),
        (Key::ArrowDown, 55),
        (Key::ArrowDown, 70),
        (Key::ArrowDown, 70),
        (Key::ArrowUp, 55),
        (Key::ArrowUp, 10),
        (Key::ArrowUp, 0),
    ] {
        bare(&mut h, press);
        assert_eq!(head(&h), want, "{press:?}");
    }
}

#[test]
fn the_brackets_trim_to_the_playhead() {
    let mut h = tab(|stage| {
        pair(stage);
        put(stage, vec![clip(13, video(B), 100, 60)]);
    });
    h.state_mut().head.at = 1.0;
    bare(&mut h, Key::OpenBracket);
    assert_eq!(places(&h)[0], place("Picture 1", 30, 70));
    assert_eq!(places(&h)[2], place("Sound 1", 30, 70));
    undo(&mut h, "Trim to playhead");
    bare(&mut h, Key::CloseBracket);
    assert_eq!(places(&h)[0], place("Picture 1", 10, 30));
    assert_eq!(places(&h)[2], place("Sound 1", 10, 30));
    undo(&mut h, "Trim to playhead");
    // The menu has both, grey where nothing is under the playhead.
    let first = at(&h, 40.0, "Picture 1");
    right_click(&mut h, first);
    choose(&mut h, "Trim end to playhead ]");
    assert_eq!(places(&h)[0], place("Picture 1", 10, 30));
    undo(&mut h, "Trim to playhead");
    h.state_mut().head.at = 85.0 / 30.0;
    h.step();
    right_click(&mut h, first);
    assert!(is_off(&h, "Trim start to playhead ["));
    assert!(is_off(&h, "Trim end to playhead ]"));
}

#[test]
fn a_nudge_stops_at_the_clip_beside_it() {
    let mut h = two();
    let second = at(&h, 130.0, "Picture 1");
    click(&mut h, second);
    key(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(places(&h)[1], place("Picture 1", 99, 159));
    assert_eq!(head(&h), 0, "the playhead stays");
    for _ in 0..4 {
        key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowLeft);
    }
    assert_eq!(places(&h)[1], place("Picture 1", 70, 130));
    key(&mut h, Modifiers::ALT, Key::ArrowRight);
    assert_eq!(places(&h)[1], place("Picture 1", 71, 131));
    // All of it one step, as a drag is.
    undo(&mut h, "Nudge clips");
}

#[test]
fn the_keys_edit() {
    let mut h = two();
    h.state_mut().head.at = 1.0;
    bare(&mut h, Key::S);
    let cut = [
        place("Picture 1", 10, 30),
        place("Picture 1", 30, 70),
        place("Picture 1", 100, 160),
    ];
    assert_eq!(places(&h), cut);
    undo(&mut h, "Cut at playhead");

    let first = at(&h, 40.0, "Picture 1");
    click(&mut h, first);
    bare(&mut h, Key::Period);
    key(&mut h, Modifiers::SHIFT, Key::Period);
    bare(&mut h, Key::Comma);
    assert_eq!(places(&h)[0], place("Picture 1", 20, 80));
    undo(&mut h, "Nudge clips");

    key(&mut h, Modifiers::COMMAND, Key::D);
    // The clip after it is in the way of its end, and a new clip crosses none.
    let copy = [
        place("Picture 2", 70, 130),
        place("Picture 1", 10, 70),
        place("Picture 1", 100, 160),
    ];
    assert_eq!(places(&h), copy);
    assert_eq!(selected(&h).len(), 1);
    assert_ne!(selected(&h), [10], "the copy is what is selected");
    undo(&mut h, "Duplicate clips");

    let first = at(&h, 40.0, "Picture 1");
    click(&mut h, first);
    bare(&mut h, Key::Delete);
    assert_eq!(places(&h), [place("Picture 1", 100, 160)]);
    undo(&mut h, "Delete clip");
    bare(&mut h, Key::Escape);
    assert!(selected(&h).is_empty());
}

#[test]
fn a_button_pressed_in_the_bar_leaves_the_keys_to_the_rows() {
    let mut h = two();
    let magnet = h.get_by_label("Catch on edges").rect().center();
    click(&mut h, magnet);
    assert!(h.state().desk.catching);
    bare(&mut h, Key::Space);
    assert!(h.state().head.playing);
    assert!(
        h.state().desk.catching,
        "and the button is not pressed again"
    );
    bare(&mut h, Key::N);
    assert!(!h.state().desk.catching, "but by its own key");
}

#[test]
fn copy_cut_and_paste_are_for_clips() {
    let mut h = two();
    let first = at(&h, 40.0, "Picture 1");
    click(&mut h, first);
    let send = |h: &mut Tab<'_>, event: Event| {
        h.input_mut().events.push(event);
        h.run_steps(2);
    };
    h.input_mut().events.push(Event::Copy);
    h.step();
    let commands = &h.output().platform_output.commands;
    let text = commands
        .iter()
        .any(|c| matches!(c, egui::OutputCommand::CopyText(text) if text == "a.mp4"));
    assert!(text, "so there is something to paste: {commands:?}");
    h.state_mut().head.at = 6.0;
    send(&mut h, Event::Paste("a.mp4".into()));
    assert_eq!(places(&h)[2], place("Picture 1", 180, 240));
    assert_eq!(head(&h), 240, "after it, for the next");
    undo(&mut h, "Paste clips");
    // The view went along with the playhead, and comes back with it.
    bare(&mut h, Key::Home);
    let first = at(&h, 40.0, "Picture 1");
    click(&mut h, first);
    send(&mut h, Event::Cut);
    assert_eq!(places(&h), [place("Picture 1", 100, 160)]);
    undo(&mut h, "Cut out clips");
}

#[test]
fn marks_and_the_range_are_put_moved_and_taken() {
    let mut h = two();
    h.state_mut().head.at = 1.0;
    bare(&mut h, Key::M);
    let marks = |h: &Tab<'_>| -> Vec<(Frames, String)> {
        let marks = h.state().timeline().marks.iter();
        marks.map(|m| (m.at, m.name.clone())).collect()
    };
    assert_eq!(marks(&h), [(30, String::new())]);
    let flag = h.get_by_label("Mark, 00:01:00").rect().center();
    drag(&mut h, flag, flag + vec2(80.0, 0.0));
    assert_eq!((marks(&h)[0].0, steps(&h)), (50, 2));

    let flag = h.get_by_label("Mark, 00:01:20").rect().center();
    double_click(&mut h, flag);
    h.input_mut().events.push(Event::Text("Drop".into()));
    h.step();
    bare(&mut h, Key::Enter);
    assert_eq!(marks(&h), [(50, "Drop".to_owned())]);
    assert_eq!(steps(&h), 3);
    let flag = h.get_by_label("Mark Drop, 00:01:20").rect().center();
    click(&mut h, flag);
    assert_eq!(head(&h), 50, "a click goes there");
    right_click(&mut h, flag);
    choose(&mut h, "Delete");
    assert!(marks(&h).is_empty());

    let range = |h: &Tab<'_>| h.state().timeline().range;
    h.state_mut().head.at = 1.0;
    bare(&mut h, Key::I);
    assert_eq!(range(&h), Some((30, 160)));
    h.state_mut().head.at = 3.0;
    h.step();
    bare(&mut h, Key::O);
    assert_eq!(range(&h), Some((30, 91)), "with the frame it is on");
    let was = steps(&h);
    let end = h.get_by_label("Range end, 00:03:01").rect().center();
    drag(&mut h, end, end + vec2(36.0, 0.0));
    assert_eq!((range(&h), steps(&h)), (Some((30, 100)), was + 1));
    let start = h.get_by_label("Range start, 00:01:00").rect().center();
    drag(&mut h, start, start + vec2(600.0, 0.0));
    assert_eq!(range(&h), Some((99, 100)), "never past the other");
}

/// **A name being typed is said when its field goes out of sight**, as by a click elsewhere, and
/// one of a row that is gone is let go: either way the keys are the rows' again.
#[test]
fn a_name_whose_field_is_gone_leaves_the_keys_to_the_rows() {
    let mut h = two();
    h.state_mut().head.at = 1.0;
    bare(&mut h, Key::M);
    let flag = h.get_by_label("Mark, 00:01:00").rect().center();
    double_click(&mut h, flag);
    h.input_mut().events.push(Event::Text("Drop".into()));
    h.step();
    h.state_mut().desk.first = 5000.0;
    h.run_steps(3);
    assert!(h.query_by_label("Name").is_none());
    assert_eq!(h.state().timeline().marks[0].name, "Drop");
    let clips = places(&h).len();
    bare(&mut h, Key::S);
    assert_eq!(places(&h).len(), clips + 1, "the keys are the rows' again");

    h.state_mut().desk.first = 0.0;
    h.step();
    let (from, row) = (at(&h, 120.0, "Picture 1"), 40.0);
    drag(&mut h, from, from - vec2(0.0, row));
    let head = h.get_by_label("Row Picture 2").rect();
    double_click(&mut h, pos2(head.min.x + 30.0, head.center().y));
    h.input_mut().events.push(Event::Text("Over".into()));
    h.step();
    assert!(h.query_by_label("Name").is_some());
    assert!(h.state_mut().app.undo());
    h.run_steps(3);
    assert!(h.query_by_label("Row Picture 2").is_none());
    let clips = places(&h).len();
    bare(&mut h, Key::ArrowRight);
    bare(&mut h, Key::S);
    assert_eq!(places(&h).len(), clips + 1);
}

/// The time in the bar takes one that is typed. The rest of the bar stays where it is meanwhile,
/// and the keys are the field's.
#[test]
fn a_time_that_is_typed_is_where_the_playhead_goes() {
    let mut h = two();
    h.state_mut().head.at = 1.0;
    h.run_steps(2);
    let play = |h: &Tab<'_>| h.get_by_label("Play").rect();
    let cut = |h: &Tab<'_>| h.get_by_label("Cut at the playhead").rect();
    let was = (play(&h), cut(&h));
    let types = |h: &mut Tab<'_>, text: &str, key: Key| {
        let time = h.get_by_label_contains("Time 00:0").rect().center();
        click(h, time);
        h.run_steps(2);
        assert!(h.query_by_label("Go to").is_some());
        h.input_mut().events.push(Event::Text(text.into()));
        h.step();
        assert_eq!((play(h), cut(h)), was);
        bare(h, key);
        h.run_steps(2);
        assert!(h.query_by_label("Go to").is_none());
        head(h)
    };
    assert_eq!(types(&mut h, "2.5", Key::Enter), 75);
    assert_eq!(types(&mut h, "00:03:10", Key::Enter), 100);
    assert_eq!(types(&mut h, "4", Key::Escape), 100);
    assert_eq!(types(&mut h, "no", Key::Enter), 100);
    // Left for something else it is not where the playhead goes.
    let time = h.get_by_label_contains("Time 00:0").rect().center();
    click(&mut h, time);
    h.input_mut().events.push(Event::Text("1".into()));
    h.step();
    let clip = at(&h, 40.0, "Picture 1");
    click(&mut h, clip);
    h.run_steps(2);
    assert_eq!((head(&h), steps(&h)), (100, 0));
    bare(&mut h, Key::ArrowRight);
    assert_eq!(head(&h), 101, "the keys are the rows' again");
}

#[test]
fn the_wheel_scrolls_and_zooms_about_the_pointer() {
    let mut h = two();
    let wheel = |h: &mut Tab<'_>, delta: Vec2, held: Modifiers| {
        hold(h, held);
        h.input_mut().events.push(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            modifiers: held,
        });
        h.run_steps(12);
        hold(h, Modifiers::NONE);
        h.step();
    };
    let over = at(&h, 40.0, "Picture 1");
    go(&mut h, over);
    let before = h.state().desk.first;
    wheel(&mut h, vec2(0.0, -200.0), Modifiers::SHIFT);
    let first = h.state().desk.first;
    // No further than half the room past the last clip's end.
    assert!(first > before, "{first}");
    assert!(first <= 160.0);
    wheel(&mut h, vec2(4000.0, 0.0), Modifiers::NONE);
    let lead = h.state().desk.first;
    assert!((-3.0..0.0).contains(&lead), "to the start: {lead}");

    let under = |h: &Tab<'_>| {
        let desk = &h.state().desk;
        desk.first + f64::from((over.x - lanes(h).min.x) / desk.scale.unwrap())
    };
    let frame = under(&h);
    wheel(&mut h, vec2(0.0, 120.0), Modifiers::COMMAND);
    assert!(h.state().desk.scale.unwrap() > 4.2);
    assert!((under(&h) - frame).abs() < 0.01, "what is under it stays");
    let down = h.state().desk.down;
    wheel(&mut h, vec2(0.0, -200.0), Modifiers::NONE);
    assert_eq!(h.state().desk.down, down, "every row is in sight");
}

#[test]
fn rows_that_do_not_fit_scroll() {
    let mut h = tab(|stage| {
        let row = |id| Row::new(RowId(id), RowKind::Picture);
        let rows = (30..38).map(|id| Change::AddRow {
            row: row(id),
            at: 0,
        });
        stage.edit(rows.collect());
    });
    let down = h.state().desk.down;
    let over = lanes(&h).center();
    go(&mut h, over);
    h.input_mut().events.push(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -120.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(20);
    let went = h.state().desk.down - down;
    assert!((went - 120.0).abs() < 1.0, "{went}");
}

#[test]
fn playing_the_view_turns_a_page() {
    let mut h = two();
    h.state_mut().head = Head {
        at: 6.0,
        playing: true,
    };
    h.run_steps(2);
    let first = h.state().desk.first;
    h.state_mut().head.at = 6.5;
    h.step();
    assert_eq!(h.state().desk.first, first, "still in sight");
    // 868 points are 217 frames.
    h.state_mut().head.at = 7.0;
    h.run_steps(2);
    let turned = h.state().desk.first;
    assert!((turned - 207.5).abs() < 0.01, "{turned}");
}

#[test]
fn the_first_look_fits_all_of_it() {
    let mut stage = Stage::new();
    put(
        &mut stage,
        vec![clip(10, video(A), 0, 300), clip(11, video(B), 900, 300)],
    );
    let mut h = Harness::builder()
        .with_size(vec2(1016.0, 416.0))
        .renderer(renderer())
        .build_ui_state(|ui, stage: &mut Stage| stage.show(ui), stage);
    h.run_steps(3);
    let rows = lanes(&h);
    let last = h.get_by_label("b.mp4, Picture 1, 00:30:00").rect();
    assert!(rows.contains_rect(last), "{last} in {rows}");
    assert!(last.max.x > rows.max.x - 80.0, "and no smaller");
}

/// **A file that is not measured yet waits for that**, whole and where it was let go of, so it is
/// neither five seconds long nor without its sound.
#[test]
fn a_file_not_measured_yet_is_let_go_of_to_wait_for_it() {
    let mut h = two();
    let to = at(&h, 171.0, "Picture 1");
    h.hover_at(to);
    h.step();
    button(&mut h, to, PointerButton::Primary, true, Modifiers::NONE);
    h.state_mut().carry = Some(video("assets/new.mp4"));
    h.run_steps(2);
    let_go(&mut h, to);
    assert_eq!((places(&h).len(), steps(&h)), (2, 0), "not a guess of it");
    let landed = std::mem::take(&mut h.state_mut().landed);
    let new = vec![(video("assets/new.mp4"), None)];
    assert_eq!(landed, [(new.clone(), LetGo::At(171, 0))]);

    // On a clip, to be what it plays.
    let to = at(&h, 40.0, "Picture 1");
    h.hover_at(to);
    hold(&mut h, Modifiers::ALT);
    button(&mut h, to, PointerButton::Primary, true, Modifiers::ALT);
    h.state_mut().carry = Some(video("assets/new.mp4"));
    h.run_steps(2);
    button(&mut h, to, PointerButton::Primary, false, Modifiers::ALT);
    h.run_steps(2);
    let landed = std::mem::take(&mut h.state_mut().landed);
    assert_eq!(landed, [(new, LetGo::On(ClipId(10)))]);
    assert_eq!(steps(&h), 0);
}

/// Something in the hand is drawn as what it would be, and is only there once it is let go of.
#[test]
fn a_file_let_go_of_over_the_rows_is_a_clip_there() {
    let mut h = two();
    h.state_mut().desk.catching = true;
    let to = at(&h, 171.0, "Picture 1");
    h.hover_at(to);
    h.step();
    button(&mut h, to, PointerButton::Primary, true, Modifiers::NONE);
    h.state_mut().carry = Some(video(A));
    h.run_steps(2);
    let ghost = h.query_by_label("a.mp4, Picture 1, 00:05:21");
    assert!(ghost.is_some(), "shown where it would go");
    assert_eq!((places(&h).len(), steps(&h)), (2, 0));
    // A frame off the end of the clip before it.
    let to = at(&h, 161.0, "Picture 1");
    go(&mut h, to);
    let_go(&mut h, to);
    let all = places(&h);
    assert!(all.contains(&place("Picture 1", 160, 460)), "{all:?}");
    assert!(all.contains(&place("Sound 1", 160, 460)), "with its sound");
    assert_eq!(selected(&h).len(), 2);
    undo(&mut h, "Add clip");
}

/// **A file let go of over a clip goes after it**, and is drawn there while it is held. Near an
/// edge it catches on that.
#[test]
fn a_file_let_go_of_over_a_clip_goes_after_it() {
    let mut h = tab(|stage| {
        let clips = [clip(10, video(A), 10, 60), clip(11, video(B), 400, 60)];
        put(stage, clips.to_vec());
    });
    h.state_mut().desk.catching = true;
    let was = places(&h);
    let still = Source::Picture("assets/still.png".into());
    // Five seconds at thirty frames a second, which there is room for between the two.
    for (frame, row, from) in [
        (40.0, "Picture 1", 70),
        (69.0, "Picture 1", 70),
        (11.0, "Picture 2", 10),
        (76.0, "Picture 1", 76),
    ] {
        let to = at(&h, frame, "Picture 1");
        carry(&mut h, still.clone(), to);
        let ghost = format!("still.png, {row}, 00:0{}:{:02}", from / 30, from % 30);
        assert!(h.query_by_label(&ghost).is_some(), "{ghost}");
        let_go(&mut h, to);
        let put = place(row, from, from + 150);
        assert!(places(&h).contains(&put), "{frame}: {:?}", places(&h));
        undo(&mut h, "Add clip");
        assert_eq!(places(&h), was);
    }
}

#[test]
fn a_patch_is_carried_too_and_opens_from_its_clip() {
    let mut h = two();
    let patch = h.state().patch;
    let to = at(&h, 20.0, "Picture 1") - vec2(0.0, 56.0);
    h.hover_at(to);
    h.step();
    button(&mut h, to, PointerButton::Primary, true, Modifiers::NONE);
    h.state_mut().carry = Some(Source::Output(patch));
    h.run_steps(2);
    let_go(&mut h, to);
    assert!(places(&h).contains(&place("Picture 2", 20, 170)));
    let clip = at(&h, 60.0, "Picture 2");
    double_click(&mut h, clip);
    let first = h.state().app.graph().default_workspace();
    assert_eq!(h.state().navigate, Some((first, patch)));
}

/// **The playhead's line is taken from the ruler alone**: on the rows a hand has what is under it.
#[test]
fn a_clip_is_taken_and_opened_where_the_playhead_is_on_it() {
    let mut h = tab(|stage| {
        let tunnel = clip(10, Source::Output(stage.patch), 30, 60);
        put(stage, vec![tunnel]);
    });
    let patch = h.state().patch;
    let first = h.state().app.graph().default_workspace();
    // At its beginning, where what is added at the playhead begins, and in the middle of it.
    for frame in [30, 60] {
        h.state_mut().head.at = f64::from(frame) / 30.0;
        h.run_steps(2);
        for off in [0.5, 3.0, 6.0] {
            let on = at(&h, frame as f32, "Picture 1") + vec2(off, 0.0);
            double_click(&mut h, on);
            let went = h.state_mut().navigate.take();
            assert_eq!(went, Some((first, patch)), "{frame} {off}");
            assert_eq!(head(&h), Frames::from(frame));
        }
    }
    let on = at(&h, 60.0, "Picture 1");
    drag(&mut h, on, on + vec2(40.0, 0.0));
    assert_eq!(places(&h), [place("Picture 1", 40, 100)]);
    assert_eq!(head(&h), 60);
}

/// The first clips on an empty timeline have half of the rows' width, and there is an empty row
/// beside them for the next.
#[test]
fn the_first_clip_leaves_room_for_the_next() {
    let mut h = tab(|_| {});
    h.state_mut().desk.scale = None;
    h.run_steps(2);
    let to = at(&h, 0.0, "Picture 1");
    carry(&mut h, video(A), to);
    let_go(&mut h, to);
    h.run_steps(2);
    let (rows, end) = (lanes(&h), x(&h, 300.0));
    let part = (end - rows.min.x) / rows.width();
    assert!((0.45..0.55).contains(&part), "{part}");
    // `Fit` is still all of it, up to the edge.
    bare(&mut h, Key::Backslash);
    h.run_steps(2);
    assert!(x(&h, 300.0) > rows.min.x + rows.width() * 0.9);
}

/// The first thing on a timeline is what it begins with, wherever along the empty rows it is let
/// go: the words there that ask for it are half a minute in.
#[test]
fn the_first_drop_on_a_timeline_begins_it() {
    for (source, row) in [
        (video(A), "Picture 1"),
        (Source::Sound(A.into()), "Sound 1"),
    ] {
        let mut h = tab(|_| {});
        let to = at(&h, 200.0, row);
        carry(&mut h, source.clone(), to);
        let_go(&mut h, to);
        assert_eq!(places(&h)[0].1, 0, "{row}");
        // The next goes where it is let go.
        let to = at(&h, 400.0, row);
        carry(&mut h, source, to);
        let_go(&mut h, to);
        assert!(
            places(&h).iter().any(|p| p.1 >= 390),
            "{row}: {:?}",
            places(&h)
        );
    }
    let mut h = tab(|_| {});
    let to = at(&h, 200.0, "Picture 1");
    h.hover_at(to);
    h.step();
    let file: std::path::PathBuf = "/elsewhere/still.png".into();
    h.input_mut().dropped_files = vec![Arc::new(Fell(file.clone()))];
    h.step();
    h.input_mut().dropped_files.clear();
    assert_eq!(h.state().dropped, [(vec![file], LetGo::At(0, 0))]);
}

/// Every clip's id and the Output it is shown through.
fn through(h: &Tab<'_>) -> Vec<(u32, Option<NodeId>)> {
    let clips = h.state().timeline().clips();
    let mut all: Vec<_> = clips.map(|c| (c.id.0, c.through)).collect();
    all.sort_by_key(|(id, _)| *id);
    all
}

/// Three clips, on 10 to 70, 100 to 160 and 170 to 230, the first two shown through the patch.
fn patched<'a>() -> Tab<'a> {
    tab(|stage| {
        let mut one = clip(10, video(A), 10, 60);
        let mut two = clip(11, video(B), 100, 60);
        (one.through, two.through) = (Some(stage.patch), Some(stage.patch));
        put(stage, vec![one, two, clip(12, video(A), 170, 60)]);
    })
}

#[test]
fn a_clip_says_the_patch_it_is_shown_through() {
    let mut h = patched();
    let patch = h.state().patch;
    let workspace = h.state().app.graph().default_workspace();
    for name in ["a.mp4 · Tunnel, Picture 1", "b.mp4 · Tunnel, Picture 1"] {
        assert!(h.query_by_label_contains(name).is_some(), "{name}");
    }
    let clip = at(&h, 40.0, "Picture 1");
    right_click(&mut h, clip);
    assert!(h.query_by_label("Make a patch of it").is_none());
    choose(&mut h, "Open its patch");
    assert_eq!(h.state_mut().navigate.take(), Some((workspace, patch)));
    double_click(&mut h, clip);
    assert_eq!(h.state().navigate, Some((workspace, patch)));
}

#[test]
fn a_patch_is_taken_off_a_clip() {
    let mut h = patched();
    taller(&mut h);
    let patch = Some(h.state().patch);
    let was = places(&h);
    let clip = at(&h, 40.0, "Picture 1");
    right_click(&mut h, clip);
    choose(&mut h, "Take its patch off");
    assert_eq!(through(&h), [(10, None), (11, patch), (12, None)]);
    assert_eq!(places(&h), was);
    undo(&mut h, "Take patch off");
    // Every clip that is selected, as the menu's other entries do.
    key(&mut h, Modifiers::COMMAND, Key::A);
    right_click(&mut h, clip);
    choose(&mut h, "Take their patches off");
    assert_eq!(through(&h), [(10, None), (11, None), (12, None)]);
    undo(&mut h, "Take patch off");
}

#[test]
fn a_patch_is_made_of_a_clip_with_a_picture_of_its_own() {
    let mut h = tab(|stage| {
        pair(stage);
        let tunnel = clip(20, Source::Output(stage.patch), 100, 60);
        put(stage, vec![tunnel]);
    });
    taller(&mut h);
    let clip = at(&h, 40.0, "Picture 1");
    right_click(&mut h, clip);
    choose(&mut h, "Make a patch of it");
    assert_eq!(h.state().make_patch, Some(ClipId(10)));
    assert_eq!(steps(&h), 0, "the app makes it");
    for (frame, row) in [(40.0, "Sound 1"), (130.0, "Picture 1")] {
        let clip = at(&h, frame, row);
        right_click(&mut h, clip);
        assert!(h.query_by_label("Make a patch of it").is_none(), "{row}");
        bare(&mut h, Key::Escape);
    }
}

/// Take a file or a patch in the hand and hold it at `to`.
fn carry(h: &mut Tab<'_>, source: Source, to: Pos2) {
    h.hover_at(to);
    h.step();
    let held = h.ctx.input(|i| i.modifiers);
    button(h, to, PointerButton::Primary, true, held);
    h.state_mut().carry = Some(source);
    h.run_steps(2);
}

#[test]
fn a_patch_with_no_clip_in_it_is_a_clip_of_its_own() {
    let mut h = two();
    let patch = h.state().patch;
    let to = at(&h, 40.0, "Picture 1");
    carry(&mut h, Source::Output(patch), to);
    let_go(&mut h, to);
    assert_eq!(through(&h).len(), 3);
    assert!(through(&h).iter().all(|(_, through)| through.is_none()));
    undo(&mut h, "Add clip");
}

#[test]
fn a_patch_with_a_clip_in_it_goes_on_the_clip_it_is_let_go_of_over() {
    let mut h = tab(|stage| {
        let add = Command::AddNode {
            slug: "clip",
            at: Pos2::ZERO,
            workspace: stage.app.graph().default_workspace(),
        };
        stage.app.apply(add).unwrap();
        let clips = [clip(10, video(A), 10, 60), clip(11, video(B), 100, 60)];
        put(stage, clips.to_vec());
        put(stage, vec![clip(12, Source::Sound(A.into()), 10, 60)]);
    });
    let patch = h.state().patch;
    let was = places(&h);
    let to = at(&h, 40.0, "Picture 1");
    carry(&mut h, Source::Output(patch), to);
    // Shown as it will be, with nothing done yet.
    assert!(h.query_by_label_contains("a.mp4 · Tunnel").is_some());
    assert_eq!(steps(&h), 0);
    let_go(&mut h, to);
    assert_eq!(through(&h), [(10, Some(patch)), (11, None), (12, None)]);
    assert_eq!(places(&h), was, "nothing is placed");
    assert_eq!(selected(&h), [10]);
    undo(&mut h, "Put patch on clip");
    // At an end it is a clip beside that one, and over a sound it is one too.
    let count = was.len();
    for (frame, row) in [(69.0, "Picture 1"), (40.0, "Sound 1")] {
        let to = at(&h, frame, row);
        carry(&mut h, Source::Output(patch), to);
        let_go(&mut h, to);
        assert_eq!(places(&h).len(), count + 1, "{row}");
        undo(&mut h, "Add clip");
    }
}

/// **With `Alt` held a file is for the clip it is over**: that plays it from its beginning, and
/// nothing else about it is another.
#[test]
fn a_file_held_with_alt_takes_a_clips_place() {
    let mut h = tab(|stage| {
        let mut one = clip(10, video(A), 10, 60);
        (one.from, one.fade, one.through) = (2.0, (5, 6), Some(stage.patch));
        one.knobs.insert(Knob::Opacity, 0.5);
        put(stage, vec![one, clip(11, video(B), 100, 60)]);
    });
    let was = h.state().timeline().clip(ClipId(10)).unwrap().clone();
    let to = at(&h, 40.0, "Picture 1");
    hold(&mut h, Modifiers::ALT);
    carry(&mut h, video(B), to);
    let shown = h.query_by_label_contains("b.mp4 · Tunnel, Picture 1, 00:00:10");
    assert!(shown.is_some(), "drawn as it will be");
    assert_eq!(steps(&h), 0);
    h.snapshot("timeline_rows_replace");
    let_go(&mut h, to);
    let now = Clip {
        source: video(B),
        from: 0.0,
        ..was
    };
    assert_eq!(h.state().timeline().clip(ClipId(10)), Some(&now));
    assert_eq!(selected(&h), [10]);
    undo(&mut h, "Replace clip");

    // A sound over a picture, and any file with no `Alt`, is a clip of its own.
    let sound = Source::Sound("assets/rain.wav".into());
    for (held, source) in [(Modifiers::ALT, sound), (Modifiers::NONE, video(B))] {
        hold(&mut h, held);
        carry(&mut h, source, to);
        let_go(&mut h, to);
        assert!(places(&h).len() > 2);
        undo(&mut h, "Add clip");
    }
}

#[test]
fn files_from_outside_are_told_where_they_fell() {
    let mut h = two();
    let to = at(&h, 90.0, "Sound 1");
    h.hover_at(to);
    h.step();
    let file: std::path::PathBuf = "/elsewhere/rain.wav".into();
    let hovered = egui::HoveredFile {
        path: Some(file.clone()),
        ..Default::default()
    };
    h.input_mut().hovered_files = vec![hovered];
    h.step();
    h.input_mut().hovered_files.clear();
    h.input_mut().dropped_files = vec![Arc::new(Fell(file.clone()))];
    h.step();
    h.input_mut().dropped_files.clear();
    assert_eq!(h.state().dropped, [(vec![file], LetGo::At(90, 0))]);
    assert_eq!(steps(&h), 0);

    // With `Alt` held one is for the clip under it, and more than one never are.
    let still: std::path::PathBuf = "/elsewhere/still.png".into();
    let to = at(&h, 40.0, "Picture 1");
    hold(&mut h, Modifiers::ALT);
    h.hover_at(to);
    h.step();
    for (files, onto) in [
        (vec![still.clone()], LetGo::On(ClipId(10))),
        (vec![still.clone(), still], LetGo::At(40, 0)),
    ] {
        h.state_mut().dropped.clear();
        let fell = files.iter().cloned().map(|file| Arc::new(Fell(file)) as _);
        h.input_mut().dropped_files = fell.collect();
        h.step();
        h.input_mut().dropped_files.clear();
        assert_eq!(h.state().dropped, [(files, onto)]);
    }
}

#[derive(Debug)]
struct Fell(std::path::PathBuf);

impl egui::DroppedFile for Fell {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("it is not read here".into())
    }
}

/// What was drawn in the last pass: every line of text that begins so and where it is, and every
/// circle's place among the clips.
fn seen(h: &Tab<'_>, texts: &[&str]) -> (Vec<Rect>, Vec<Rect>) {
    let (mut said, mut round) = (Vec::new(), Vec::new());
    for shape in &h.output().shapes {
        match &shape.shape {
            egui::Shape::Text(text) => {
                let words = text.galley.text();
                if texts.iter().any(|t| words.starts_with(t)) {
                    said.push(text.visual_bounding_rect());
                }
            }
            egui::Shape::Circle(circle) if lanes(h).contains(circle.center) => {
                round.push(circle.visual_bounding_rect());
            }
            _ => {}
        }
    }
    (said, round)
}

#[test]
fn a_name_keeps_clear_of_the_fades_handles() {
    // From none to one past the name, at either end of a clip with a speed on it, and on a short
    // one whose name goes all along it.
    for fade in [0, 2, 5, 12, 24] {
        for length in [60, 16] {
            let mut h = tab(|stage| {
                let mut one = clip(10, video(A), 10, length);
                one.speed = 2.0;
                one.fade = (fade.min(length / 2), fade.min(length / 2));
                put(stage, vec![one]);
            });
            let rest = seen(&h, &["a.mp4", "2x"]);
            assert_eq!(rest.1, [], "no handles");
            let on = at(&h, 10.0 + length as f32 * 0.5, "Picture 1");
            h.hover_at(on + vec2(0.0, 8.0));
            h.run_steps(2);
            let (said, handles) = seen(&h, &["a.mp4", "2x", "a"]);
            assert_eq!(handles.len(), 2, "{fade} of {length}");
            for name in &said {
                let under = handles.iter().find(|h| h.intersects(*name));
                assert_eq!(under, None, "{name} with fades of {fade} in {length}");
            }
            assert!(length < 60 || said.len() == 2, "{fade}: {said:?}");
            // And back where it was, with nothing on it.
            h.hover_at(pos2(0.0, 0.0));
            h.run_steps(2);
            assert_eq!(seen(&h, &["a.mp4", "2x"]), rest);
        }
    }
}

#[test]
fn only_what_is_on_screen_is_drawn() {
    let mut h = tab(|stage| {
        let mut changes = Vec::new();
        for r in 0..10 {
            let mut row = Row::new(RowId(100 + r), RowKind::Picture);
            row.clips = (0..100)
                .map(|i| clip(1000 + r * 100 + i, video(A), i64::from(i) * 50, 40))
                .collect();
            changes.push(Change::AddRow { row, at: 0 });
        }
        stage.edit(changes);
    });
    // Seven rows in sight at the most, and 217 frames of each: five clips.
    let drawn = h.state().desk.drawn();
    assert!((20..=35).contains(&drawn), "{drawn}");
    h.state_mut().desk.zoom(supersilvia::ui::menu::Zoom::Actual);
    h.run_steps(2);
    assert!(h.state().desk.drawn() > 500);
}

/// What the tab takes of a pass, and turning what it drew into triangles, with every clip in sight
/// and a hand moving over them. Run it in release, by its name and with `--nocapture`.
#[test]
#[ignore = "prints a measurement"]
fn what_a_pass_costs() {
    // Ten rows, with so many of pictures and so many clips on each: the last is two hundred sounds.
    for (pictures, count, moving) in [
        (5, 0, false),
        (5, 10, false),
        (5, 100, false),
        (0, 20, false),
        (0, 20, true),
    ] {
        let mut h = tab(|stage| {
            let mut changes = Vec::new();
            for r in 0..10 {
                let sound = r >= pictures;
                let kind = [RowKind::Picture, RowKind::Sound][usize::from(sound)];
                let source = if sound {
                    Source::Sound(SONG.into())
                } else {
                    video(A)
                };
                let mut row = Row::new(RowId(100 + r), kind);
                row.clips = (0..count)
                    .map(|i| {
                        let start = i64::from(i) * 50;
                        let mut clip = clip(1000 + r * 100 + i, source.clone(), start, 46);
                        if moving {
                            clip.key(Knob::Volume, start);
                            clip.turn(Knob::Volume, start + 40, 0.5);
                        }
                        clip
                    })
                    .collect();
                let at = r as usize + usize::from(sound);
                changes.push(Change::AddRow { row, at });
            }
            stage.edit(changes);
        });
        h.set_size(vec2(1600.0, 800.0));
        h.run_steps(4);
        h.state_mut().desk.zoom(supersilvia::ui::menu::Zoom::Actual);
        h.run_steps(4);
        let (mut shown, mut turned) = (Vec::new(), Vec::new());
        for pass in 0..300_u16 {
            h.hover_at(pos2(200.0 + f32::from(pass) * 4.0, 300.0));
            h.step();
            shown.push(h.state().took);
            let shapes = h.output().shapes.clone();
            let from = Instant::now();
            std::hint::black_box(h.ctx.tessellate(shapes, 1.0));
            turned.push(from.elapsed());
        }
        let middle = |all: &mut Vec<Duration>| {
            all.sort();
            all[all.len() / 2].as_secs_f64() * 1000.0
        };
        let (shown, turned) = (middle(&mut shown), middle(&mut turned));
        let drawn = h.state().desk.drawn();
        let what = match (pictures, moving) {
            (0, false) => "sounds",
            (0, true) => "sounds with a Volume that moves",
            _ => "clips",
        };
        println!("{drawn} {what} in sight: {shown:.3} ms, and {turned:.3} ms to triangles");
    }
}

/// Five hundred videos on five rows, or on this many, and the sound of each linked to it.
fn thousand(stage: &mut Stage, rows: u32) {
    let each = 500 / rows;
    let mut changes = Vec::new();
    for r in 0..rows * 2 {
        let kind = [RowKind::Sound, RowKind::Picture][usize::from(r < rows)];
        let mut row = Row::new(RowId(100 + r), kind);
        row.clips = (0..each)
            .map(|i| {
                let source = match kind {
                    RowKind::Picture => video(A),
                    RowKind::Sound => Source::Sound(SONG.into()),
                };
                let id = 1000 + r * each + i;
                let mut clip = clip(id, source, i64::from(i) * 50, 46);
                clip.link = Some(5000 + r % rows * each + i);
                clip
            })
            .collect();
        // The pictures among the pictures.
        let at = if r < rows { 0 } else { usize::MAX };
        changes.push(Change::AddRow { row, at });
    }
    stage.edit(changes);
}

/// **What the menus ask of a selection each frame is little**, however many clips it is of: a
/// clip and its sound are one, and each is not looked for among all the others.
#[test]
fn the_menus_count_a_long_selection_at_once() {
    let mut h = tab(|stage| thousand(stage, 5));
    let timeline = Arc::clone(h.state().timeline());
    let desk = &mut h.state_mut().desk;
    desk.selected = timeline.clips().map(|c| c.id).collect();
    let took = (0..5).map(|_| {
        let from = Instant::now();
        assert_eq!(desk.clips(&timeline, false).selected, 500);
        from.elapsed()
    });
    let took = took.min().unwrap();
    assert!(took < Duration::from_millis(8), "{took:?}");
}

/// What the panel takes with a thousand lines of captions selected, or as many texts of a style
/// each. Run it in release, by its name and with `--nocapture`.
#[test]
#[ignore = "prints a measurement"]
fn what_selected_words_cost() {
    for captions in [true, false] {
        let mut h = tab(|stage| {
            let mut row = Row::new(RowId(100), RowKind::Picture);
            row.captions = captions.then(Style::default);
            row.clips = (0..1000)
                .map(|i| {
                    let mut words = Words::new("As it was");
                    words.style.size = if captions { 90 } else { 80 + i % 20 };
                    clip(1000 + i, Source::Text(words), i64::from(i) * 50, 46)
                })
                .collect();
            stage.edit(vec![Change::AddRow { row, at: 0 }]);
        });
        h.state_mut().desk.picture = true;
        h.set_size(vec2(1600.0, 1600.0));
        h.run_steps(4);
        for many in [1, 1000] {
            let timeline = Arc::clone(h.state().timeline());
            let ids = timeline.clips().map(|c| c.id).take(many);
            h.state_mut().desk.selected = ids.collect();
            h.run_steps(3);
            let mut took: Vec<Duration> = (0..60)
                .map(|_| {
                    h.step();
                    h.state().took
                })
                .collect();
            took.sort();
            let took = took[30].as_secs_f64() * 1000.0;
            println!("captions {captions}, {many} selected: {took:.3} ms");
        }
    }
}

/// What a pass takes with a thousand clips selected and in sight, resting and in the hand, and
/// what the menus ask of them each frame. Run it in release, by its name and with `--nocapture`.
#[test]
#[ignore = "prints a measurement"]
fn what_a_selection_costs() {
    let middle = |mut all: Vec<Duration>| {
        all.sort();
        all[all.len() / 2].as_secs_f64() * 1000.0
    };
    for (rows, rippling) in [(5, false), (1, false), (1, true)] {
        let mut h = tab(|stage| thousand(stage, rows));
        h.set_size(vec2(1600.0, 800.0));
        h.run_steps(4);
        h.state_mut().desk.ripple(rippling);
        let costs = |h: &mut Tab<'_>, what: &str, all: bool, held: bool| {
            let timeline = Arc::clone(h.state().timeline());
            let ids = timeline.clips().map(|c| c.id).filter(|_| all);
            let desk = &mut h.state_mut().desk;
            desk.selected = ids.collect();
            // All in sight, and room beside them for the hand to go to.
            (desk.first, desk.scale) = (0.0, Some(1000.0 / timeline.end() as f32));
            desk.catching = true;
            h.run_steps(2);
            // The last of its row has room to go on, and the first has all it may trade with.
            let clip = if rippling { 0 } else { 500 / rows - 1 };
            let from = at(h, (clip * 50 + 23) as f32, "Picture 2");
            h.hover_at(from);
            h.step();
            if held {
                button(h, from, PointerButton::Primary, true, Modifiers::NONE);
                h.step();
            }
            let (mut shown, mut whole, mut asked) = (Vec::new(), Vec::new(), Vec::new());
            for pass in 0..60_u16 {
                h.hover_at(from + vec2(10.0 + f32::from(pass) * 2.0, 0.0));
                let start = Instant::now();
                h.step();
                whole.push(start.elapsed());
                shown.push(h.state().took);
                let start = Instant::now();
                std::hint::black_box(h.state().desk.clips(&timeline, false));
                asked.push(start.elapsed());
            }
            if held {
                assert_ne!(h.state().timeline(), &timeline, "it goes along");
                bare(h, Key::Escape);
                button(h, from, PointerButton::Primary, false, Modifiers::NONE);
                h.run_steps(3);
            }
            let (shown, whole, asked) = (middle(shown), middle(whole), middle(asked));
            println!("{what}: {shown:.3} ms, {whole:.3} with its edit, {asked:.3} for the menus");
        };
        println!("{rows} rows of pictures, rippling {rippling}");
        costs(&mut h, "none selected", false, false);
        costs(&mut h, "all selected", true, false);
        costs(&mut h, "one in the hand", false, true);
        costs(&mut h, "all in the hand", true, true);
        h.state_mut().desk.picture = true;
        h.set_size(vec2(1600.0, 1600.0));
        h.run_steps(4);
        for many in [2, 1000] {
            let timeline = Arc::clone(h.state().timeline());
            let mut ids: Vec<ClipId> = timeline.clips().map(|c| c.id).collect();
            ids.sort_by_key(|id| timeline.clip(*id).and_then(|c| c.link));
            ids.truncate(many);
            h.state_mut().desk.selected = ids.into_iter().collect();
            h.run_steps(3);
            let took = (0..60).map(|_| {
                h.step();
                h.state().took
            });
            let took = middle(took.collect());
            println!("with the panel of {many} selected: {took:.3} ms");
        }
    }
}

#[test]
fn a_row_is_named_turned_off_and_moved() {
    let mut h = tab(|stage| {
        let row = Row::new(RowId(40), RowKind::Picture);
        stage.edit(vec![Change::AddRow { row, at: 0 }]);
        put(stage, vec![clip(10, video(A), 10, 60)]);
    });
    let name = h.get_by_label("Row Picture 2").rect();
    double_click(&mut h, name.left_center() + vec2(30.0, 0.0));
    key(&mut h, Modifiers::COMMAND, Key::A);
    h.input_mut().events.push(Event::Text("Titles".into()));
    h.step();
    bare(&mut h, Key::Enter);
    undo(&mut h, "Rename row");

    h.get_by_label("Hide Picture 1").click();
    h.run_steps(2);
    let off = |h: &Tab<'_>| h.state().timeline().row(RowId(1)).unwrap().off;
    assert!(off(&h));
    undo(&mut h, "Turn row off");

    // The back one in front of the other.
    let back = h.get_by_label("Row Picture 1").rect().left_center() + vec2(30.0, 0.0);
    drag(&mut h, back, back - vec2(0.0, 60.0));
    let order =
        |h: &Tab<'_>| -> Vec<u32> { h.state().timeline().rows.iter().map(|r| r.id.0).collect() };
    assert_eq!(order(&h), [1, 40, 2]);
    undo(&mut h, "Move row");
    // Not among the sounds.
    drag(&mut h, back, back + vec2(0.0, 120.0));
    assert_eq!((order(&h), steps(&h)), (vec![40, 1, 2], 0));

    let name = h.get_by_label("Row Sound 1").rect().left_center() + vec2(30.0, 0.0);
    right_click(&mut h, name);
    choose(&mut h, "Add row below");
    assert_eq!(h.state().timeline().rows.len(), 4);
    assert_eq!(h.state().timeline().rows[3].kind, RowKind::Sound);
    undo(&mut h, "Add row");
}

#[test]
fn a_clip_is_turned_off_and_on_by_its_key_and_its_menu() {
    let mut h = tab(shots);
    let off = |h: &Tab<'_>| -> Vec<u32> {
        let clips = h.state().timeline().clips().filter(|c| c.off);
        clips.map(|c| c.id.0).collect()
    };
    bare(&mut h, Key::E);
    assert_eq!(steps(&h), 0, "nothing is selected");
    let first = at(&h, 40.0, "Picture 1");
    click(&mut h, first);
    bare(&mut h, Key::E);
    assert_eq!(off(&h), [10, 11], "with its sound");
    assert!(
        h.query_by_label("a.mp4, Picture 1, 00:00:10, off")
            .is_some()
    );
    undo(&mut h, "Turn clips off");
    bare(&mut h, Key::E);
    // Both of them with one off already, and then both on.
    key(&mut h, Modifiers::COMMAND, Key::A);
    bare(&mut h, Key::E);
    assert_eq!(off(&h), [10, 20, 11, 21]);
    right_click(&mut h, first);
    choose(&mut h, "Turn on E");
    assert!(off(&h).is_empty());
    right_click(&mut h, first);
    choose(&mut h, "Turn off E");
    assert_eq!(off(&h).len(), 4);
}

/// Lock a row by the switch in its head, or let it be changed again.
fn turn_lock(h: &mut Tab<'_>, switch: &str) {
    h.get_by_label(switch).click();
    h.run_steps(2);
}

#[test]
fn what_is_on_a_locked_row_is_chosen_and_not_changed() {
    let mut h = tab(shots);
    turn_lock(&mut h, "Lock Picture 1");
    undo(&mut h, "Lock row");
    turn_lock(&mut h, "Lock Picture 1");
    let was = places(&h);
    let rows = |h: &Tab<'_>| h.state().timeline().rows.clone();
    let before = rows(&h);
    // Its body, its end and the corner that fades it.
    let body = at(&h, 40.0, "Picture 1");
    let end = pos2(x(&h, before[0].clips[0].end() as f32) - 2.0, body.y);
    for from in [body, end] {
        go(&mut h, from);
        assert_eq!(
            h.output().platform_output.cursor_icon,
            egui::CursorIcon::Default
        );
        for held in [Modifiers::NONE, Modifiers::COMMAND, Modifiers::SHIFT] {
            drag_with(&mut h, from, from + vec2(60.0, 0.0), held);
            assert_eq!((rows(&h), steps(&h)), (before.clone(), 1));
        }
    }
    // A click chooses it, and its sound with it, which is on a row of its own.
    let other = at(&h, 85.0, "Picture 1");
    click(&mut h, other);
    assert_eq!(selected(&h), [20, 21]);
    click(&mut h, body);
    assert_eq!(selected(&h), [10, 11]);
    bare(&mut h, Key::Delete);
    let left = places(&h);
    assert_eq!(left.len(), was.len() - 1, "its sound is gone");
    assert_eq!(rows(&h)[0], before[0]);
    h.state_mut().app.undo();
    h.run_steps(2);

    // With that locked too there is nothing to do, and the status line says why.
    turn_lock(&mut h, "Lock Sound 1");
    click(&mut h, body);
    let done = steps(&h);
    for which in [Key::Delete, Key::E] {
        h.state_mut().said = None;
        bare(&mut h, which);
        let said = h.state().said.clone();
        assert_eq!(
            said.as_deref(),
            Some("What is selected is on a locked row.")
        );
    }
    assert_eq!((places(&h), steps(&h)), (was.clone(), done));

    // Its menu has what leaves it as it is.
    taller(&mut h);
    let body = at(&h, 40.0, "Picture 1");
    right_click(&mut h, body);
    for entry in ["Turn off E", "Reverse", "Unlink", "Make a patch of it"] {
        assert!(is_off(&h, entry), "{entry}");
    }
    assert!(!is_off(&h, "Select from here on"));
    bare(&mut h, Key::Escape);

    // Open again it goes where it is put.
    turn_lock(&mut h, "Unlock Picture 1");
    turn_lock(&mut h, "Unlock Sound 1");
    let done = steps(&h);
    bare(&mut h, Key::Delete);
    assert_eq!(steps(&h), done + 1);
}

/// A copy of a clip on a locked row, a file from the project and words all go on another row.
#[test]
fn nothing_new_lands_on_a_locked_row() {
    let mut h = tab(|stage| {
        put(stage, vec![clip(10, video(A), 10, 60)]);
    });
    turn_lock(&mut h, "Lock Picture 1");
    let was = place("Picture 1", 10, 70);
    let body = at(&h, 40.0, "Picture 1");
    hold(&mut h, Modifiers::ALT);
    go(&mut h, body);
    let copies = h.output().platform_output.cursor_icon;
    assert_eq!(copies, egui::CursorIcon::Copy);
    drag_with(&mut h, body, body + vec2(400.0, 0.0), Modifiers::ALT);
    let copied = place("Picture 2", 110, 170);
    assert_eq!(places(&h), [copied, was.clone()]);
    h.state_mut().app.undo();
    h.run_steps(2);

    let to = at(&h, 100.0, "Picture 1");
    carry(&mut h, Source::Picture("assets/still.png".into()), to);
    let_go(&mut h, to);
    let now = places(&h);
    assert_eq!((now.len(), now[1].clone()), (2, was.clone()));
    assert_eq!((now[0].0.as_str(), now[0].1), ("Picture 2", 100));
    h.state_mut().app.undo();
    h.run_steps(2);

    h.state_mut().head.at = 5.0;
    bare(&mut h, Key::T);
    let now = places(&h);
    assert_eq!((now.len(), now[1].clone()), (2, was));
    assert_eq!((now[0].0.as_str(), now[0].1), ("Picture 2", 150));
}

/// The row stays while it is locked, and a new line goes on captions of its own.
#[test]
fn a_locked_row_is_not_removed_and_takes_no_line() {
    let mut h = tab(|stage| {
        let row = Row::new(RowId(40), RowKind::Picture);
        stage.edit(vec![Change::AddRow { row, at: 0 }]);
        put(stage, vec![clip(10, video(A), 10, 60)]);
    });
    turn_lock(&mut h, "Lock Picture 2");
    let name = h.get_by_label("Row Picture 2").rect().left_center() + vec2(30.0, 0.0);
    right_click(&mut h, name);
    assert!(is_off(&h, "Remove row") && !is_off(&h, "Rename"));
    bare(&mut h, Key::Escape);

    bare(&mut h, Key::C);
    let captions = |h: &Tab<'_>| {
        let rows = h.state().timeline().rows.iter();
        let rows = rows.filter(|r| r.captions.is_some());
        rows.map(|r| r.clips.len()).collect::<Vec<_>>()
    };
    assert_eq!(captions(&h), [1]);
    turn_lock(&mut h, "Lock Captions");
    // Where there is a line on the locked ones as well.
    bare(&mut h, Key::C);
    assert_eq!(captions(&h), [1, 1]);
}

#[test]
fn alt_on_a_rows_switch_is_only_that_row() {
    let mut h = tab(|stage| {
        for id in [40, 41] {
            let row = Row::new(RowId(id), RowKind::Picture);
            stage.edit(vec![Change::AddRow { row, at: 0 }]);
        }
        let name = String::new();
        let off = true;
        stage.edit(vec![Change::SetRow {
            id: RowId(40),
            name,
            off,
        }]);
    });
    // The rows that are off, in front first.
    let off = |h: &Tab<'_>| -> Vec<u32> {
        let rows = h.state().timeline().rows.iter();
        rows.filter(|r| r.off).map(|r| r.id.0).collect()
    };
    let alt = |h: &mut Tab<'_>, switch: &str| {
        let at = h.get_by_label(switch).rect().center();
        click_with(h, at, Modifiers::ALT);
        h.run_steps(2);
    };
    assert_eq!(off(&h), [40]);
    alt(&mut h, "Hide Picture 1");
    assert_eq!(off(&h), [41, 40], "and the sound is as it was");
    undo(&mut h, "Turn other rows off");
    alt(&mut h, "Hide Picture 1");
    // Another is then the only one, and by it all are back to before the first.
    alt(&mut h, "Show Picture 2");
    assert_eq!(off(&h), [41, 1]);
    alt(&mut h, "Hide Picture 2");
    assert_eq!(off(&h), [40]);
    assert_eq!(
        (steps(&h), h.state().app.undo_name()),
        (3, Some("Put other rows back".into()))
    );
    // One that was made the only one a row at a time has all of them back.
    h.get_by_label("Hide Picture 3").click();
    h.run_steps(2);
    assert_eq!(off(&h), [41, 40]);
    h.get_by_label("Hide Picture 1").hover();
    h.run_steps(20);
    h.get_by_label_contains("Alt+click: the others back");
    // The only one of its kind has no others.
    h.get_by_label("Mute Sound 1").hover();
    h.run_steps(20);
    assert!(h.query_by_label_contains("Alt+click").is_none());
    alt(&mut h, "Mute Sound 1");
    assert_eq!(off(&h), [41, 40]);
}

#[test]
fn a_row_is_made_taller_and_shorter_by_the_line_under_its_name() {
    let mut h = tab(|stage| {
        let row = Row::new(RowId(40), RowKind::Picture);
        stage.edit(vec![Change::AddRow { row, at: 0 }]);
        pair(stage);
    });
    let row = |h: &Tab<'_>, name: &str| h.get_by_label(&format!("Row {name}")).rect();
    let foot = |h: &Tab<'_>, name: &str| {
        let grip = h.get_by_label(&format!("Height of {name}")).rect();
        grip.center()
    };
    let rows = |h: &Tab<'_>| ["Picture 2", "Picture 1", "Sound 1"].map(|name| row(h, name));
    let down = |by: f32| vec2(0.0, by);

    // Its top stays, and what is under it makes room.
    let was = rows(&h);
    let grip = foot(&h, "Picture 1");
    h.hover_at(grip);
    h.run_steps(2);
    assert_eq!(
        h.output().platform_output.cursor_icon,
        egui::CursorIcon::ResizeVertical
    );
    drag(&mut h, grip, grip + down(40.0));
    let now = rows(&h);
    assert_eq!(now[0], was[0]);
    assert_eq!(
        (now[1].min, now[1].max),
        (was[1].min, was[1].max + down(40.0))
    );
    assert_eq!(now[2], was[2].translate(down(40.0)));
    // The rows beside the names are there too: a hand at the foot of it has its clip.
    let low = pos2(x(&h, 30.0), now[1].max.y - 6.0);
    click(&mut h, low);
    assert_eq!(selected(&h), [10, 11]);

    // A sound is as tall as a hand makes it, and `Escape` puts it back.
    let grip = foot(&h, "Sound 1");
    press(&mut h, grip, Modifiers::NONE);
    go(&mut h, grip + down(30.0));
    assert_eq!(row(&h, "Sound 1").height(), was[2].height() + 30.0);
    bare(&mut h, Key::Escape);
    assert_eq!(rows(&h), now);
    go(&mut h, grip + down(50.0));
    let_go(&mut h, grip + down(50.0));
    assert_eq!(rows(&h), now);

    // As short as its clip's name, which is still there, and no shorter.
    let grip = foot(&h, "Picture 1");
    drag(&mut h, grip, grip - down(150.0));
    let short = row(&h, "Picture 1");
    assert_eq!((short.min, short.height()), (was[1].min, 20.0));
    let (names, _) = seen(&h, &["a.mp4"]);
    assert!(
        names
            .iter()
            .any(|name| short.y_range().contains(name.center().y))
    );

    // A double click puts it back as it came, and none of it is a step.
    let grip = foot(&h, "Picture 1");
    double_click(&mut h, grip);
    assert_eq!(rows(&h), was);
    assert_eq!(steps(&h), 0);
}

#[test]
fn a_clips_menu_does_what_it_says() {
    let mut h = tab(pair);
    let picture = at(&h, 30.0, "Picture 1");
    let of = |h: &Tab<'_>, id| h.state().timeline().clip(ClipId(id)).unwrap().clone();

    right_click(&mut h, picture);
    assert_eq!(selected(&h), [10, 11], "it is for what it was opened on");
    h.get_by_label("Speed").hover();
    h.run_steps(4);
    choose(&mut h, "2x");
    assert_eq!((of(&h, 10).speed, of(&h, 10).length), (2.0, 30));
    assert_eq!((of(&h, 11).speed, of(&h, 11).length), (2.0, 30));
    undo(&mut h, "Change speed");

    right_click(&mut h, picture);
    choose(&mut h, "Reverse");
    assert_eq!((of(&h, 10).speed, of(&h, 11).speed), (-1.0, -1.0));
    undo(&mut h, "Reverse");

    right_click(&mut h, picture);
    choose(&mut h, "Unlink");
    assert_eq!((of(&h, 10).link, of(&h, 11).link), (None, None));
    undo(&mut h, "Unlink clips");
}

#[test]
fn an_empty_place_has_a_menu_of_its_own() {
    let mut h = two();
    let empty = at(&h, 85.0, "Picture 1");
    right_click(&mut h, empty);
    choose(&mut h, "Add row");
    assert_eq!(h.state().timeline().rows.len(), 3);
    undo(&mut h, "Add row");
    right_click(&mut h, empty);
    choose(&mut h, "Captions from a file…");
    assert_eq!(h.state().captions, Some(CaptionFile::Read));
}

/// `A` with its sound, 30 frames of nothing, and `B` with its own.
fn gapped<'a>() -> Tab<'a> {
    tab(|stage| {
        pair(stage);
        let mut picture = clip(20, video(B), 100, 60);
        let mut sound = clip(21, Source::Sound(B.into()), 100, 60);
        (picture.link, sound.link) = (Some(22), Some(22));
        put(stage, vec![picture, sound]);
    })
}

fn is_off(h: &Tab<'_>, entry: &str) -> bool {
    h.get_by_label(entry).accesskit_node().is_disabled()
}

#[test]
fn a_gap_is_closed_from_its_menu() {
    let mut h = gapped();
    let gap = at(&h, 85.0, "Picture 1");
    right_click(&mut h, gap);
    choose(&mut h, "Close this gap");
    let closed = [
        place("Picture 1", 10, 70),
        place("Picture 1", 70, 130),
        place("Sound 1", 10, 70),
        place("Sound 1", 70, 130),
    ];
    assert_eq!(places(&h), closed);
    undo(&mut h, "Close gap");
    // Before the first one too.
    let before = at(&h, 4.0, "Sound 1");
    right_click(&mut h, before);
    choose(&mut h, "Close this gap");
    assert_eq!(places(&h)[0], place("Picture 1", 0, 60));
    assert_eq!(places(&h)[1], place("Picture 1", 90, 150));
    undo(&mut h, "Close gap");
    // After the last there is none, and off the rows there is no row.
    for (frame, down) in [(200.0, 0.0), (85.0, 60.0)] {
        let place = at(&h, frame, "Sound 1") + vec2(0.0, down);
        right_click(&mut h, place);
        assert!(is_off(&h, "Close this gap"));
        bare(&mut h, Key::Escape);
    }
}

#[test]
fn a_frame_is_frozen_from_a_videos_menu() {
    let mut h = gapped();
    let first = at(&h, 40.0, "Picture 1");
    // The playhead is not on it.
    right_click(&mut h, first);
    assert!(is_off(&h, "Freeze frame"));
    bare(&mut h, Key::Escape);
    h.state_mut().head.at = 1.0;
    h.step();
    right_click(&mut h, first);
    choose(&mut h, "Freeze frame");
    let pictures = [(10, 30), (30, 90), (90, 130), (160, 220)];
    let sounds = [(10, 30), (90, 130), (160, 220)];
    let pictures = pictures.map(|(from, to)| place("Picture 1", from, to));
    let sounds = sounds.map(|(from, to)| place("Sound 1", from, to));
    assert_eq!(places(&h), [&pictures[..], &sounds[..]].concat());
    let still = selected(&h);
    let clip = h.state().timeline().clip(ClipId(still[0])).unwrap();
    assert_eq!((still.len(), clip.start, clip.speed), (1, 30, 0.0));
    undo(&mut h, "Freeze frame");
    // A sound has no frame.
    let sound = at(&h, 40.0, "Sound 1");
    right_click(&mut h, sound);
    assert!(is_off(&h, "Freeze frame"));
}

/// Point at a submenu's entry, and choose one in it.
fn choose_in(h: &mut Tab<'_>, menu: &str, entry: &str) {
    h.get_by_label(menu).hover();
    h.run_steps(4);
    choose(h, entry);
}

/// A video from frame 10 and music under all of it, on the row below its own sound.
fn scored<'a>() -> Tab<'a> {
    tab(|stage| {
        pair(stage);
        let row = Row::new(RowId(90), RowKind::Sound);
        let song = clip(50, Source::Sound(SONG.into()), 0, 300);
        let at = usize::MAX;
        let (add, row) = (Change::AddRow { row, at }, RowId(90));
        stage.edit(vec![add, Change::Put { row, clip: song }]);
    })
}

#[test]
fn a_clip_is_given_the_look_of_the_one_copied() {
    let mut h = two();
    let of = |h: &Tab<'_>, id| h.state().timeline().clip(ClipId(id)).unwrap().clone();
    let ids: Vec<u32> = h.state().timeline().clips().map(|c| c.id.0).collect();
    let mut first = of(&h, ids[0]);
    first.set(Knob::Scale, 0.5);
    first.fade = (12, 0);
    let row = h.state().timeline().outward(RowKind::Picture)[0].id;
    h.state_mut().edit(vec![Change::Put { row, clip: first }]);
    h.state_mut().set_up += 1;
    h.step();
    let (one, two) = (at(&h, 40.0, "Picture 1"), at(&h, 130.0, "Picture 1"));
    right_click(&mut h, two);
    assert!(
        is_off(&h, "Paste attributes Ctrl+Shift+V"),
        "nothing is copied"
    );
    bare(&mut h, Key::Escape);
    click(&mut h, one);
    h.input_mut().events.push(Event::Copy);
    h.step();
    click(&mut h, two);
    let was = of(&h, ids[1]);
    let both = Modifiers::COMMAND | Modifiers::SHIFT;
    h.event_modifiers(Event::Paste("a.mp4".into()), both);
    h.run_steps(2);
    let now = of(&h, ids[1]);
    assert_eq!((now.knob(Knob::Scale, 110), now.fade), (0.5, (12, 0)));
    assert_eq!(
        (now.start, now.length, &now.source),
        (was.start, was.length, &was.source)
    );
    assert_eq!(places(&h).len(), 2, "and no clip more");
    undo(&mut h, "Paste attributes");
    right_click(&mut h, two);
    choose(&mut h, "Paste attributes Ctrl+Shift+V");
    assert_eq!(of(&h, ids[1]).fade, (12, 0));
}

#[test]
fn a_cut_becomes_a_transition_from_the_menu() {
    let mut h = tab(|stage| {
        let clips = [(20, 10, 60), (21, 70, 60), (22, 130, 60), (23, 200, 60)];
        let clips = clips.map(|(id, at, long)| clip(id, video(A), at, long));
        put(
            stage,
            clips.into_iter().map(|c| Clip { from: 2.0, ..c }).collect(),
        );
    });
    let enter = |h: &Tab<'_>, id| h.state().timeline().clip(ClipId(id)).unwrap().enter;
    let ticked = |h: &mut Tab<'_>, entry| {
        h.get_by_label("Transition").hover();
        h.run_steps(4);
        let toggled = h.get_by_label(entry).accesskit_node().toggled();
        toggled == Some(egui::accesskit::Toggled::True)
    };
    let [first, second, last] = [40.0, 100.0, 205.0].map(|at_| at(&h, at_, "Picture 1"));
    // Half a second about the cut, and nothing else moves.
    right_click(&mut h, second);
    assert!(ticked(&mut h, "Cut"));
    choose(&mut h, "Push left");
    let crossed = [
        place("Picture 1", 10, 78),
        place("Picture 1", 63, 130),
        place("Picture 1", 130, 190),
        place("Picture 1", 200, 260),
    ];
    assert_eq!(places(&h), crossed);
    assert_eq!(enter(&h, 21), Enter::Moved(Crossing::PushLeft));
    // Another way takes as long.
    right_click(&mut h, second);
    assert!(ticked(&mut h, "Push left"));
    choose(&mut h, "Cross-fade");
    assert_eq!(places(&h), crossed);
    assert_eq!(enter(&h, 21), Enter::default());
    h.state_mut().app.undo();
    undo(&mut h, "Change transition");

    // The first meets nothing before it, and neither does the last.
    for alone in [first, last] {
        right_click(&mut h, alone);
        assert!(is_off(&h, "Transition"));
        bare(&mut h, Key::Escape);
    }
    // With all of them it is every cut there is.
    key(&mut h, Modifiers::COMMAND, Key::A);
    right_click(&mut h, first);
    choose_in(&mut h, "Transition", "Dark fade first");
    let starts: Vec<Frames> = places(&h).iter().map(|(_, from, _)| *from).collect();
    assert_eq!(starts, [10, 63, 123, 200]);
    right_click(&mut h, first);
    assert!(ticked(&mut h, "Dark fade first"));
    choose(&mut h, "Cut");
    let ends: Vec<Frames> = places(&h).iter().map(|(.., to)| *to).collect();
    assert_eq!(ends, [70, 130, 190, 260]);
}

#[test]
fn a_key_crosses_a_cut_and_cuts_it_again() {
    let mut h = tab(|stage| {
        let clips = [(20, 10, 60), (21, 70, 60), (22, 130, 60), (23, 200, 60)];
        let clips = clips.map(|(id, at, long)| clip(id, video(A), at, long));
        put(
            stage,
            clips.into_iter().map(|c| Clip { from: 2.0, ..c }).collect(),
        );
    });
    let starts = |h: &Tab<'_>| -> Vec<Frames> {
        let places = places(h);
        places.iter().map(|(_, from, _)| *from).collect()
    };
    let cut = [10, 70, 130, 200];
    // The cut nearest the playhead, whether it is before it or after.
    for (at, crossed) in [(0, [10, 63, 130, 200]), (110, [10, 70, 123, 200])] {
        h.state_mut().head.at = f64::from(at) / 30.0;
        h.run_steps(2);
        bare(&mut h, Key::X);
        assert_eq!(starts(&h), crossed, "{at}");
        bare(&mut h, Key::X);
        assert_eq!(starts(&h), cut, "{at}");
    }
    // The selected one, wherever the playhead is. One that meets nothing is as none.
    let [second, last] = [100.0, 205.0].map(|at_| at(&h, at_, "Picture 1"));
    click(&mut h, second);
    bare(&mut h, Key::X);
    assert_eq!(starts(&h), [10, 63, 130, 200]);
    bare(&mut h, Key::X);
    click(&mut h, last);
    bare(&mut h, Key::X);
    assert_eq!(starts(&h), [10, 70, 123, 200]);
    // Those that are cuts still, before any is a cut again.
    key(&mut h, Modifiers::COMMAND, Key::A);
    bare(&mut h, Key::X);
    assert_eq!(starts(&h), [10, 63, 123, 200]);
    bare(&mut h, Key::X);
    assert_eq!(starts(&h), cut);
    // Another way there is a cross-fade first.
    right_click(&mut h, second);
    choose_in(&mut h, "Transition", "Push left");
    bare(&mut h, Key::X);
    let second = h.state().timeline().clip(ClipId(21)).unwrap().clone();
    assert_eq!((second.start, second.enter), (63, Enter::default()));
}

#[test]
fn everything_from_a_place_on_is_selected_and_moves() {
    let mut h = gapped();
    let gap = at(&h, 85.0, "Picture 1");
    right_click(&mut h, gap);
    choose(&mut h, "Select from here on");
    assert_eq!(selected(&h), [20, 21]);
    let second = at(&h, 130.0, "Picture 1");
    drag(&mut h, second, second + vec2(80.0, 0.0));
    assert_eq!(places(&h)[1], place("Picture 1", 120, 180));
    assert_eq!(places(&h)[3], place("Sound 1", 120, 180));
    undo(&mut h, "Move clip");
    let first = at(&h, 40.0, "Sound 1");
    right_click(&mut h, first);
    choose(&mut h, "Select from here on");
    assert_eq!(selected(&h), [10, 11, 20, 21]);
    let end = at(&h, 200.0, "Picture 1");
    right_click(&mut h, end);
    assert!(is_off(&h, "Select from here on"));
}

/// Three shots of 60 frames from the start, each with its own sound, a line of captions on each of
/// the last two and one on both, and a mark on the last cut. The switch is on.
fn rippling<'a>() -> Tab<'a> {
    let mut h = tab(|stage| {
        let mut clips = Vec::new();
        for (n, file) in [(0, A), (1, B), (2, A)] {
            let start = Frames::from(n) * 60;
            let mut picture = clip(10 + n, video(file), start, 60);
            let mut sound = clip(20 + n, Source::Sound(file.into()), start, 60);
            for clip in [&mut picture, &mut sound] {
                (clip.link, clip.from) = (Some(30 + n), 1.0);
            }
            clips.extend([picture, sound]);
        }
        put(stage, clips);
        let mut row = Row::new(RowId(stage.timeline().next()), RowKind::Picture);
        row.captions = Some(Style::captions());
        let line = |(id, from, to)| {
            let words = Source::Text(Words::new("Said"));
            clip(id, words, from, to - from)
        };
        row.clips = [(40, 70, 80), (41, 90, 130), (42, 150, 170)]
            .map(line)
            .to_vec();
        let mark = Mark {
            at: 120,
            name: String::new(),
        };
        stage.edit(vec![
            Change::AddRow { row, at: 0 },
            Change::Marks(vec![mark]),
        ]);
    });
    assert!(!h.state().desk.rippling(), "it is off to begin with");
    h.get_by_label("Ripple").click();
    h.run_steps(2);
    assert!(h.state().desk.rippling());
    h
}

/// The film, its sounds and the captions, and the marks.
fn film(h: &Tab<'_>) -> ([Vec<(Frames, Frames)>; 3], Vec<Frames>) {
    let timeline = h.state().timeline();
    let on = |is: &dyn Fn(&Row) -> bool| {
        let row = timeline.rows.iter().find(|row| is(row));
        let clips = row.unwrap().clips.iter();
        clips.map(|c| (c.start, c.end())).collect()
    };
    let named = |name: &str| on(&|row| timeline.row_name(row.id) == name);
    let words = on(&|row| row.captions.is_some());
    let rows = [named("Picture 1"), named("Sound 1"), words];
    (rows, timeline.marks.iter().map(|m| m.at).collect())
}

#[test]
fn a_rippled_trim_is_live_and_one_step() {
    let mut h = rippling();
    let began = film(&h);
    let from = at(&h, 119.0, "Picture 1");
    press(&mut h, from, Modifiers::NONE);
    // Over the second line's start and back, so it goes and comes, and further than that.
    for (by, last, lines) in [
        (-10, (110, 170), vec![(70, 80), (90, 130), (140, 160)]),
        (-40, (80, 140), vec![(70, 80), (80, 90), (110, 130)]),
        (-55, (65, 125), vec![(65, 75), (95, 115)]),
        (20, (140, 200), vec![(70, 80), (90, 130), (170, 190)]),
    ] {
        go(&mut h, from + vec2(by as f32 * 4.0, 0.0));
        let ([pictures, sounds, said], marks) = film(&h);
        assert_eq!(pictures, [(0, 60), (60, last.0), last], "{by}");
        assert_eq!(sounds, pictures, "{by}");
        assert_eq!(said, lines, "{by}");
        assert_eq!(marks, [last.0], "{by}");
    }
    let_go(&mut h, from + vec2(80.0, 0.0));
    undo(&mut h, "Trim clip");
    assert_eq!(film(&h), began);

    // Its start: the clip stays, and what is after it comes up.
    let from = at(&h, 61.0, "Picture 1");
    press(&mut h, from, Modifiers::NONE);
    go(&mut h, from + vec2(80.0, 0.0));
    let ([pictures, ..], _) = film(&h);
    assert_eq!(pictures, [(0, 60), (60, 100), (100, 160)]);
    let from_there = h.state().timeline().clip(ClipId(11)).unwrap().from;
    assert!((from_there - 1.0 - 20.0 / 30.0).abs() < 1e-9);
    bare(&mut h, Key::Escape);
    assert_eq!((film(&h), steps(&h)), (began, 0), "put back");
}

/// Another speed, one that is turned round and a key of it that is dragged: the shot is as long as
/// it takes, and the next begins there.
#[test]
fn a_shot_that_plays_faster_brings_the_next_up_while_it_ripples() {
    let mut h = rippling();
    let began = film(&h);
    let shot = at(&h, 100.0, "Picture 1");
    right_click(&mut h, shot);
    h.get_by_label("Speed").hover();
    h.run_steps(4);
    choose(&mut h, "2x");
    let ([pictures, sounds, said], marks) = film(&h);
    assert_eq!(pictures, [(0, 60), (60, 90), (90, 150)]);
    assert_eq!((&sounds, marks), (&pictures, vec![90]));
    // The second goes on over the third, and is as long as it was.
    assert_eq!(said, [(65, 70), (75, 115), (120, 140)]);
    undo(&mut h, "Change speed");
    assert_eq!(film(&h), began);

    // 30 frames at 2 and 30 at 1, which are 90 of its file.
    let timeline = h.state().timeline();
    let mut keyed = [11, 21].map(|id| timeline.clip(ClipId(id)).unwrap().clone());
    for clip in &mut keyed {
        for (at, value) in [(60, 2.0), (90, 1.0)] {
            clip.key(Knob::Speed, at);
            clip.turn(Knob::Speed, at, value);
        }
        let ramp = clip.curves.get_mut(&Knob::Speed).unwrap();
        ramp.ease(0, Ease::Hold);
    }
    put(h.state_mut(), keyed.to_vec());
    h.run_steps(2);
    let began = film(&h);
    let shot = at(&h, 100.0, "Picture 1");
    click(&mut h, shot);
    let row = h.get_by_label("Row Picture 1").rect();
    let on = |h: &Tab<'_>, frame| pos2(x(h, frame), row.max.y - 9.0);
    let [from, to] = [90.0, 100.0].map(|frame| on(&h, frame));
    press(&mut h, from, Modifiers::NONE);
    // It is one step however many moments the drag has.
    for by in [0.2, 0.6, 1.0] {
        go(&mut h, from.lerp(to, by));
    }
    let_go(&mut h, to);
    let ([pictures, sounds, _], marks) = film(&h);
    assert_eq!(pictures, [(0, 60), (60, 110), (110, 170)]);
    assert_eq!((sounds, marks), (pictures, vec![110]));
    // The other step is the keys.
    assert_eq!(steps(&h), 2);
    assert!(h.state_mut().app.undo());
    h.run_steps(2);
    assert_eq!(film(&h), began);
}

/// What goes along with an end is no place for it to stop, and what stays is.
#[test]
fn a_rippled_end_catches_on_what_stays() {
    let mut h = rippling();
    h.state_mut().desk.catching = true;
    let from = at(&h, 119.0, "Picture 1");
    // A frame short of the last line's start, which is on its way.
    let to = from + vec2(29.0 * 4.0, 0.0);
    drag(&mut h, from, to);
    assert_eq!(film(&h).0[0][1], (60, 149));
    undo(&mut h, "Trim clip");
    h.state_mut().head.at = 5.0;
    h.run_steps(2);
    drag(&mut h, from, to);
    assert_eq!(film(&h).0[0][1], (60, 150), "the playhead");
}

#[test]
fn delete_and_the_playhead_s_trims_close_up_while_it_ripples() {
    let mut h = rippling();
    let (began, middle) = (film(&h), at(&h, 80.0, "Picture 1"));
    click(&mut h, middle);
    bare(&mut h, Key::Delete);
    let closed = (
        [vec![(0, 60), (60, 120)], vec![(0, 60), (60, 120)]],
        vec![(60, 70), (90, 110)],
    );
    let ([pictures, sounds, said], marks) = film(&h);
    assert_eq!(([pictures, sounds], said), closed);
    assert_eq!(marks, [60]);
    let told = h.state_mut().said.take();
    assert_eq!(told.unwrap(), "1 clip of words went with its picture.");
    undo(&mut h, "Delete clip");
    assert_eq!(film(&h), began);

    // The other way round, by its key and in its menu.
    click(&mut h, middle);
    key(&mut h, Modifiers::SHIFT, Key::Delete);
    assert_eq!(film(&h).0[0], [(0, 60), (120, 180)]);
    assert_eq!(film(&h).0[2], began.0[2], "and the words stay");
    assert_eq!(h.state().said, None);
    undo(&mut h, "Delete and leave gap");
    right_click(&mut h, middle);
    choose(&mut h, "Delete and leave the gap Shift+Delete");
    undo(&mut h, "Delete and leave gap");

    // The film alone is trimmed, and the playhead stays on its picture.
    bare(&mut h, Key::Escape);
    h.state_mut().head.at = 3.0;
    h.run_steps(2);
    bare(&mut h, Key::OpenBracket);
    assert_eq!(film(&h).0[0], [(0, 60), (60, 90), (90, 150)]);
    assert_eq!(head(&h), 60);
    undo(&mut h, "Trim to playhead");
    h.state_mut().head.at = 3.01;
    h.run_steps(2);
    bare(&mut h, Key::CloseBracket);
    assert_eq!(film(&h).0[0], [(0, 60), (60, 90), (90, 150)]);
    assert_eq!(film(&h).0[2], [(70, 80), (90, 100), (120, 140)]);
    assert_eq!(head(&h), 90);

    // Its key turns it off again, and then a gap is left.
    bare(&mut h, Key::B);
    assert!(!h.state().desk.rippling());
    let first = at(&h, 30.0, "Picture 1");
    click(&mut h, first);
    bare(&mut h, Key::Delete);
    assert_eq!(film(&h).0[0], [(60, 90), (90, 150)]);
}

/// What is let go of between two clips is drawn there with the rest on its way, and is one step
/// with it. So are a paste and a duplicate.
#[test]
fn what_is_put_between_clips_makes_its_room_while_it_ripples() {
    let mut h = rippling();
    let began = film(&h);
    let after = |long: Frames, words: Vec<(Frames, Frames)>| {
        let film = vec![
            (0, 60),
            (60, 60 + long),
            (60 + long, 120 + long),
            (120 + long, 180 + long),
        ];
        (film, words, vec![120 + long])
    };
    let seen = |h: &Tab<'_>| {
        let ([pictures, _, said], marks) = film(h);
        (pictures, said, marks)
    };
    h.state_mut().desk.scale = Some(2.0);
    h.run_steps(2);
    // Nearer to the start of the second shot than to its end.
    let to = at(&h, 80.0, "Picture 1");
    carry(&mut h, Source::Picture("assets/still.png".into()), to);
    assert!(h.query_by_label("still.png, Picture 1, 00:02:00").is_some());
    assert!(h.query_by_label("b.mp4, Picture 1, 00:07:00").is_some());
    assert_eq!((film(&h), steps(&h)), (began.clone(), 0));
    let_go(&mut h, to);
    assert_eq!(
        seen(&h),
        after(150, vec![(220, 230), (240, 280), (300, 320)])
    );
    assert_eq!(selected(&h).len(), 1);
    undo(&mut h, "Add clip");

    let first = at(&h, 30.0, "Picture 1");
    click(&mut h, first);
    h.input_mut().events.push(Event::Copy);
    h.run_steps(2);
    h.state_mut().head.at = 2.0;
    h.run_steps(2);
    h.input_mut().events.push(Event::Paste("a.mp4".into()));
    h.run_steps(2);
    let words = vec![(130, 140), (150, 190), (210, 230)];
    assert_eq!(seen(&h), after(60, words.clone()));
    assert_eq!(film(&h).0[1], film(&h).0[0]);
    assert_eq!(head(&h), 120, "after it, for the next");
    undo(&mut h, "Paste clips");
    click(&mut h, first);
    key(&mut h, Modifiers::COMMAND, Key::D);
    assert_eq!(seen(&h), after(60, words));
    undo(&mut h, "Duplicate clips");
    assert_eq!(film(&h), began);
}

/// **A shot that is dragged trades places with those it passes**, live, with what is over each on
/// it all the way, and it is one step. `Escape` puts it back.
#[test]
fn a_shot_trades_places_with_its_neighbor_while_it_ripples() {
    let mut h = rippling();
    let began = film(&h);
    let from = at(&h, 90.0, "Picture 1");
    press(&mut h, from, Modifiers::NONE);
    let places = |h: &Tab<'_>| {
        let timeline = h.state().timeline();
        [10, 11, 12].map(|id| timeline.clip(ClipId(id)).unwrap().start)
    };
    let swapped = vec![(90, 110), (130, 140), (150, 190)];
    for (by, order) in [
        (20, [0, 60, 120]),
        (40, [0, 120, 60]),
        (-40, [60, 0, 120]),
        (40, [0, 120, 60]),
    ] {
        go(&mut h, from + vec2(by as f32 * 4.0, 0.0));
        assert_eq!(places(&h), order, "{by}");
        let ([pictures, sounds, said], _) = film(&h);
        assert_eq!(pictures, began.0[0], "{by}");
        assert_eq!(sounds, pictures, "{by}");
        if by == 40 {
            assert_eq!(said, swapped);
        }
    }
    let_go(&mut h, from + vec2(160.0, 0.0));
    assert_eq!(places(&h), [0, 120, 60]);
    undo(&mut h, "Move clip");
    assert_eq!(film(&h), began);

    press(&mut h, from, Modifiers::NONE);
    go(&mut h, from + vec2(160.0, 0.0));
    bare(&mut h, Key::Escape);
    assert_eq!((film(&h), steps(&h)), (began.clone(), 0));
    let_go(&mut h, from + vec2(160.0, 0.0));

    // Stretched, what is after it goes with its end.
    let end = at(&h, 119.0, "Picture 1");
    drag_with(&mut h, end, end + vec2(-120.0, 0.0), Modifiers::ALT);
    assert_eq!(film(&h).0[0], [(0, 60), (60, 90), (90, 150)]);
    undo(&mut h, "Stretch clip");
}

/// A file from outside is told where it fell, and shown at the cut it will be put in at.
#[test]
fn a_file_from_outside_is_shown_at_its_cut_while_it_ripples() {
    let mut h = rippling();
    let to = at(&h, 75.0, "Picture 1");
    h.hover_at(to);
    h.step();
    let file: std::path::PathBuf = "/elsewhere/still.png".into();
    let hovered = egui::HoveredFile {
        path: Some(file.clone()),
        ..Default::default()
    };
    h.input_mut().hovered_files = vec![hovered];
    h.run_steps(2);
    let shapes = h.output().shapes.clone();
    let (cut, row) = (x(&h, 60.0), h.get_by_label("Row Picture 1").rect());
    let line = shapes.iter().any(|clipped| match &clipped.shape {
        egui::Shape::LineSegment { points, stroke } => {
            let down = points[0].x == points[1].x && (points[0].x - cut).abs() < 1.0;
            down && stroke.width == 2.0 && row.y_range().contains(points[0].y)
        }
        _ => false,
    });
    assert!(line, "at the cut before it");
}

#[test]
fn delete_with_shift_closes_the_gap() {
    let mut h = gapped();
    let moved = [place("Picture 1", 0, 60), place("Sound 1", 0, 60)];
    let first = at(&h, 40.0, "Picture 1");
    for which in [Key::Delete, Key::Backspace] {
        click(&mut h, first);
        key(&mut h, Modifiers::SHIFT, which);
        assert_eq!(places(&h), moved);
        undo(&mut h, "Delete and close gap");
    }
    // Without, it is left.
    click(&mut h, first);
    bare(&mut h, Key::Delete);
    assert_eq!(places(&h)[0], place("Picture 1", 100, 160));
    undo(&mut h, "Delete clip");
    right_click(&mut h, first);
    choose(&mut h, "Delete and close the gap Shift+Delete");
    assert_eq!(places(&h), moved);
    undo(&mut h, "Delete and close gap");
    // Where the key is one for a cut as well, it comes as that.
    click(&mut h, first);
    hold(&mut h, Modifiers::SHIFT);
    h.input_mut().events.push(Event::Cut);
    h.run_steps(2);
    assert_eq!(places(&h), moved);
}

#[test]
fn a_key_is_dragged_clicked_and_deleted() {
    let mut h = tab(|stage| {
        let mut clip = clip(10, video(A), 10, 60);
        for (knob, at, value) in [
            (Knob::Opacity, 20, 0.0),
            (Knob::Scale, 20, 1.0),
            (Knob::Scale, 50, 2.0),
        ] {
            clip.key(knob, at);
            clip.turn(knob, at, value);
        }
        put(stage, vec![clip]);
    });
    let keys = |h: &Tab<'_>| -> Vec<(Knob, Vec<Frames>)> {
        let clip = h.state().timeline().clip(ClipId(10)).unwrap();
        let curves = clip.curves.iter();
        curves
            .map(|(k, c)| (*k, c.keys().iter().map(|k| k.at).collect()))
            .collect()
    };
    let row = h.get_by_label("Row Picture 1").rect();
    let on = |h: &Tab<'_>, frame| pos2(x(h, frame), row.max.y - 9.0);
    let clip = at(&h, 35.0, "Picture 1");
    click(&mut h, clip);
    let from = on(&h, 20.0);
    drag(&mut h, from, from + vec2(40.0, 0.0));
    let moved = [(Knob::Scale, vec![20, 40]), (Knob::Opacity, vec![20])];
    assert_eq!(keys(&h), moved, "every number's on that frame");
    undo(&mut h, "Move key");
    click(&mut h, clip);
    let key = on(&h, 50.0);
    click(&mut h, key);
    assert_eq!(head(&h), 50);
    right_click(&mut h, key);
    choose(&mut h, "Straight");
    let ease = |h: &Tab<'_>| {
        let clip = h.state().timeline().clip(ClipId(10)).unwrap();
        clip.curves[&Knob::Scale].key(40).map(|k| k.ease)
    };
    assert_eq!(ease(&h), Some(Ease::Straight));
    undo(&mut h, "Change ease");
    right_click(&mut h, key);
    choose(&mut h, "Delete key");
    let left = [(Knob::Scale, vec![10]), (Knob::Opacity, vec![10])];
    assert_eq!(keys(&h), left);
}

/// A video and its own sound on 10 to 130, from 1 to twice as fast in the first second and down
/// to a half in the next. 45 of its frames go by to the first key, and 37.5 to the last.
fn ramp<'a>() -> Tab<'a> {
    tab(|stage| {
        let mut both = [
            clip(10, video(A), 10, 120),
            clip(11, Source::Sound(A.into()), 10, 120),
        ];
        for clip in &mut both {
            clip.link = Some(12);
            for (at, value) in [(10, 1.0), (40, 2.0), (70, 0.5)] {
                clip.key(Knob::Speed, at);
                clip.turn(Knob::Speed, at, value);
            }
            for curve in clip.curves.values_mut() {
                curve.ease(0, Ease::Straight);
                curve.ease(30, Ease::Straight);
            }
        }
        put(stage, both.to_vec());
    })
}

/// Its pictures and its wave are where they are seen and heard.
#[test]
fn a_ramp_is_drawn_as_it_plays() {
    let mut h = ramp();
    let clip = at(&h, 35.0, "Picture 1");
    click(&mut h, clip);
    h.snapshot("timeline_ramp");
}

#[test]
fn a_key_of_the_speed_is_dragged_and_the_clip_is_as_long_as_that_takes() {
    let mut h = ramp();
    let now = |h: &Tab<'_>, id| -> (Frames, Vec<Frames>) {
        let clip = h.state().timeline().clip(ClipId(id)).unwrap();
        let keys = clip.ramp().unwrap().keys().iter();
        (clip.length, keys.map(|key| key.at).collect())
    };
    let clip = at(&h, 35.0, "Picture 1");
    click(&mut h, clip);
    let row = h.get_by_label("Row Picture 1").rect();
    let on = |h: &Tab<'_>, frame| pos2(x(h, frame), row.max.y - 9.0);
    let from = on(&h, 40.0);
    let to = on(&h, 50.0);
    drag(&mut h, from, to);
    // 60 to it. What is left to the last, 22.5, goes by at 1.25 and is 18 frames, and the 30 at
    // the end are 60.
    assert_eq!(now(&h, 10), (118, vec![0, 40, 58]));
    assert_eq!(now(&h, 11), now(&h, 10));
    undo(&mut h, "Move key");
    assert_eq!(now(&h, 10), (120, vec![0, 30, 60]));
    // The more it is faster the sooner it is over: past where it would end before the key the key
    // stays, for a hand to find.
    let from = on(&h, 40.0);
    press(&mut h, from, Modifiers::NONE);
    for frame in (41..125).step_by(3) {
        let to = on(&h, f64::from(frame) as f32);
        go(&mut h, to);
    }
    let to = on(&h, 124.0);
    let_go(&mut h, to);
    let (length, keys) = now(&h, 10);
    assert!(keys[1] > 65 && keys[1] < length, "{keys:?} of {length}");
    undo(&mut h, "Move key");

    let key = on(&h, 40.0);
    right_click(&mut h, key);
    choose(&mut h, "Delete key");
    // Straight down from 1 to a half, 82.5 are 110 frames.
    assert_eq!(now(&h, 10), (170, vec![0, 110]));
    assert_eq!(now(&h, 11), now(&h, 10));
}

#[test]
fn words_go_in_front_of_all_but_the_captions() {
    let mut h = tab(|stage| {
        let mut row = Row::new(RowId(40), RowKind::Picture);
        row.captions = Some(Style::captions());
        stage.edit(vec![Change::AddRow { row, at: 0 }]);
        put(stage, vec![clip(10, video(A), 10, 60)]);
    });
    h.state_mut().head.at = 1.0;
    bare(&mut h, Key::T);
    let all = places(&h);
    assert_eq!(all[0], place("Picture 2", 30, 180), "{all:?}");
    undo(&mut h, "Add text");
    // Where the row has room there is no need of another.
    h.state_mut().head.at = 5.0;
    h.get_by_label("Text at the playhead").click();
    h.run_steps(2);
    assert_eq!(places(&h)[1], place("Picture 1", 150, 300));
}

#[test]
fn a_line_of_captions_goes_at_the_playhead() {
    let mut h = tab(|stage| {
        put(stage, vec![clip(10, video(A), 10, 60)]);
    });
    let said = |h: &Tab<'_>| {
        let rows = &h.state().timeline().rows;
        let row = rows.iter().find(|r| r.captions.is_some());
        let clips = row.map(|r| r.clips.iter());
        let text = |c: &Clip| match &c.source {
            Source::Text(words) => (words.text.clone(), c.start),
            _ => panic!("only words"),
        };
        clips.map(|clips| clips.map(text).collect::<Vec<_>>())
    };
    let line = |at| ("New line".to_owned(), at);
    // The row and its first line are one step.
    h.state_mut().head.at = 1.0;
    bare(&mut h, Key::C);
    assert_eq!(said(&h), Some(vec![line(30)]));
    let first = selected(&h);
    assert_eq!(first.len(), 1, "the new line is selected");
    undo(&mut h, "Add caption");
    assert_eq!(said(&h), None);
    bare(&mut h, Key::C);
    // The next is on the same row.
    h.state_mut().head.at = 10.0;
    h.get_by_label("A line of captions at the playhead").click();
    h.run_steps(2);
    assert_eq!(said(&h), Some(vec![line(30), line(300)]));
    let second = selected(&h);
    assert_ne!(first, second);
    // Where there is one it is selected, and nothing is edited.
    h.state_mut().head.at = 1.5;
    let before = steps(&h);
    bare(&mut h, Key::C);
    assert_eq!(steps(&h), before);
    assert_eq!(selected(&h).len(), 1);
    assert_ne!(selected(&h), second);
}

/// Five seconds at the playhead, on the first row out with the room for all of it, and what the
/// panel is of then.
#[test]
fn a_color_goes_at_the_playhead() {
    let mut h = two();
    h.state_mut().head.at = 200.0 / 30.0;
    h.step();
    h.get_by_label("A color at the playhead").click();
    h.run_steps(2);
    assert_eq!(places(&h)[2], place("Picture 1", 200, 350));
    let made = selected(&h);
    let source = |h: &Tab<'_>, id: u32| {
        h.state()
            .timeline()
            .clip(ClipId(id))
            .unwrap()
            .source
            .clone()
    };
    assert_eq!(source(&h, made[0]), Source::Color(Paint::default()));
    undo(&mut h, "Add color");
    // There is a clip a second on, so it goes in front of it, and the next in front of both.
    h.state_mut().head.at = 80.0 / 30.0;
    let empty = at(&h, 85.0, "Picture 1");
    for row in ["Picture 2", "Picture 3"] {
        right_click(&mut h, empty);
        choose(&mut h, "Add color");
        assert_eq!(places(&h)[0], place(row, 80, 230));
    }
    // Room on the first row again, which is where the next one is.
    h.state_mut().head.at = 20.0;
    h.step();
    h.get_by_label("A color at the playhead").click();
    h.run_steps(2);
    assert!(places(&h).contains(&place("Picture 1", 600, 750)));
}

/// What is in the bar, from the left: everything there with a name.
fn in_the_bar(h: &Tab<'_>) -> Vec<(String, Rect)> {
    use egui::accesskit::Role;
    let bar = h.get_by_label("Ruler").rect().min.y;
    let mut parts: Vec<(String, Rect)> = [Role::Button, Role::Label, Role::ProgressIndicator]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .filter(|part| part.rect().max.y < bar)
        .map(|part| (format!("{:?}", part.accesskit_node().label()), part.rect()))
        .collect();
    parts.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
    parts
}

/// As it gets narrower things go one after another, and at every width what is left has room, on
/// a timeline over an hour long, being wound, as well.
#[test]
fn a_narrow_bar_leaves_things_out_and_none_lies_on_another() {
    for (long, all) in [(60, 18), (30 * 3700, 19)] {
        let mut h = tab(|stage| {
            let still = Source::Picture("assets/still.png".into());
            put(
                stage,
                vec![clip(10, video(A), 10, 60), clip(11, still, 80, long)],
            );
        });
        if long > 60 {
            stand(&mut h, 30 * 3600);
            tap(&mut h, Key::J);
        }
        let mut most = usize::MAX;
        for wide in (22..70_u8).rev().map(|n| f32::from(n) * 20.0) {
            h.set_size(vec2(wide, 416.0));
            h.run_steps(2);
            let parts = in_the_bar(&h);
            for pair in parts.windows(2) {
                let ((left, a), (right, b)) = (&pair[0], &pair[1]);
                assert!(
                    a.max.x < b.min.x,
                    "{wide}: {left} at {a} and {right} at {b}"
                );
            }
            let end = parts.last().unwrap().1.max.x;
            assert!(end < wide, "{wide}: {end}");
            if most == usize::MAX {
                assert_eq!(parts.len(), all, "{parts:?}");
            }
            assert!(parts.len() <= most, "{wide}: more in less room");
            most = parts.len();
        }
        assert!(most < all - 5, "{most}");
    }
}

/// A timeline with one of everything on it.
fn rich(stage: &mut Stage) {
    let patch = stage.patch;
    let id = {
        let mut next = 100;
        move || {
            next += 1;
            next
        }
    };
    let mut id = id;
    let row = |id: u32, kind, clips| {
        let mut row = Row::new(RowId(id), kind);
        row.clips = clips;
        row
    };
    let words = |text: &str| Source::Text(Words::new(text));
    let mut captions = row(
        10,
        RowKind::Picture,
        vec![
            clip(id(), words("The light went first"), 60, 130),
            clip(id(), words("and then the birds"), 200, 110),
            clip(id(), words("Nobody said a word"), 420, 160),
        ],
    );
    captions.captions = Some(Style::captions());
    "Captions".clone_into(&mut captions.name);
    let mut title = clip(id(), words("Gorse Hill"), 30, 150);
    title.fade = (20, 20);
    let mut tunnel = clip(id(), Source::Output(patch), 430, 260);
    tunnel.fade.0 = 30;
    let gone = clip(id(), video("assets/gone.mp4"), 740, 130);
    let color = |color, to| {
        let turn = 0;
        Source::Color(Paint { color, to, turn })
    };
    let light = color(Ink([244, 206, 120, 255]), None);
    let mut light = clip(id(), light, 200, 90);
    light.fade.0 = 20;
    let dark = color(Ink([24, 26, 60, 255]), Some(Ink([226, 120, 84, 255])));
    let dark = clip(id(), dark, 300, 120);
    let front = row(11, RowKind::Picture, vec![title, light, dark, tunnel, gone]);
    let mut first = clip(1000, video("assets/dusk-over-the-ridge.mp4"), 0, 240);
    first.link = Some(2000);
    let mut second = clip(1001, video("assets/hillside.mp4"), 210, 250);
    second.from = 2.0;
    second.key(Knob::Scale, 240);
    second.turn(Knob::Scale, 330, 1.4);
    second.turn(Knob::Scale, 420, 1.0);
    let mut third = clip(1002, video("assets/drive.mp4"), 460, 150);
    third.speed = 2.0;
    let later = clip(id(), video("assets/later.mov"), 640, 200);
    let mut back = row(1, RowKind::Picture, vec![first, second, third, later]);
    back.name.clear();
    let mut own = clip(
        1003,
        Source::Sound("assets/dusk-over-the-ridge.mp4".into()),
        0,
        240,
    );
    own.link = Some(2000);
    own.fade.1 = 40;
    let mut voice = clip(id(), Source::Sound("assets/voice.wav".into()), 300, 330);
    voice.set(Knob::Volume, 0.7);
    let own_row = row(2, RowKind::Sound, vec![own, voice]);
    let mut song = clip(id(), Source::Sound(SONG.into()), 0, 870);
    song.key(Knob::Volume, 0);
    for (at, value) in [(200, 1.0), (300, 0.35), (620, 0.35), (700, 1.0), (869, 0.0)] {
        song.turn(Knob::Volume, at, value);
    }
    let mut music = row(12, RowKind::Sound, vec![song]);
    "Music".clone_into(&mut music.name);
    let empty = stage
        .timeline()
        .rows
        .iter()
        .map(|r| Change::RemoveRow(r.id));
    let mut changes: Vec<Change> = empty.collect();
    let rows = [captions, front, back, own_row, music];
    let rows = rows.into_iter().enumerate();
    changes.extend(rows.map(|(at, row)| Change::AddRow { row, at }));
    let mark = |at, name: &str| Mark {
        at,
        name: name.to_owned(),
    };
    changes.push(Change::Marks(vec![
        mark(210, "Cut to hill"),
        mark(460, ""),
        mark(640, "Drop"),
    ]));
    changes.push(Change::Range(Some((30, 840))));
    changes.push(Change::Looping(true));
    stage.edit(changes);
    stage.head.at = 11.4;
    stage.desk.selected = BTreeSet::from([ClipId(1001)]);
}

/// Where the Volume line of a sound on `Sound 1` is at this Volume: two thirds up its wave at 1,
/// which is over the middle of the wave and under the middle of the clip.
fn line(h: &Tab<'_>, frame: f32, volume: f32) -> Pos2 {
    let up = if volume <= 1.0 {
        volume * 2.0 / 3.0
    } else {
        2.0 / 3.0 + volume.log2() / 6.0
    };
    let row = h.get_by_label("Row Sound 1").rect();
    pos2(x(h, frame), row.max.y - 5.0 - up * 19.0)
}

fn volume(h: &Tab<'_>, id: u32, frame: Frames) -> f32 {
    let clip = h.state().timeline().clip(ClipId(id)).unwrap();
    clip.knob(Knob::Volume, frame)
}

/// **A sound's line is its Volume**, the number in the panel, and the rest of the clip is still
/// what it is moved by.
#[test]
fn a_sound_is_turned_up_and_down_by_its_line() {
    let mut h = tab(pair);
    let was = places(&h);
    let from = line(&h, 40.0, 1.0);
    for (to, is) in [(0.5, 0.5), (0.0, 0.0), (2.0, 2.0), (4.0, 4.0)] {
        let to = line(&h, 40.0, to);
        drag(&mut h, from, to);
        let now = volume(&h, 11, 40);
        assert!((now - is).abs() < 0.02, "{now} {is}");
        assert_eq!(places(&h), was);
        undo(&mut h, "Change volume");
    }
    // Past the foot is silence and past the top the most there is.
    drag(&mut h, from, from + vec2(0.0, 60.0));
    assert_eq!(volume(&h, 11, 40), 0.0);
    undo(&mut h, "Change volume");

    // It catches where a sound is as loud as its file, unless `Shift` is held.
    h.state_mut().edit_volume(11, 0.5);
    let (from, near) = (line(&h, 40.0, 0.5), line(&h, 40.0, 1.0) + vec2(0.0, 1.0));
    drag(&mut h, from, near);
    assert_eq!(volume(&h, 11, 40), 1.0);

    // Pressed there and taken along, or pressed anywhere else, it is the clip that moves.
    let on = line(&h, 40.0, 1.0);
    let row = h.get_by_label("Row Sound 1").rect();
    for y in [on.y, row.center().y, row.max.y - 14.5, row.min.y + 8.0] {
        let from = pos2(on.x, y);
        let steps = h.state().app.undo_len();
        drag(&mut h, from, from + vec2(40.0, 3.0));
        assert_eq!(
            h.state().app.undo_name().as_deref(),
            Some("Move clip"),
            "{y}"
        );
        assert_eq!(h.state().app.undo_len(), steps + 1);
        assert_eq!(volume(&h, 11, 40), 1.0);
        h.state_mut().app.undo();
        h.run_steps(2);
    }
}

/// A Volume that moves gets a key at the playhead, as its number in the panel gives it one, and
/// `Escape` puts it back.
#[test]
fn a_line_that_moves_is_turned_at_the_playhead() {
    let mut h = tab(|stage| {
        let mut sound = clip(11, Source::Sound(A.into()), 10, 60);
        sound.key(Knob::Volume, 10);
        sound.turn(Knob::Volume, 50, 0.5);
        put(stage, vec![sound]);
        stage.head.at = 1.0;
    });
    // The curve is at 0.5 from its last key on, and the playhead is on frame 30.
    let from = line(&h, 60.0, 0.5);
    let at_head = volume(&h, 11, 30);
    press(&mut h, from, Modifiers::NONE);
    go(&mut h, from + vec2(0.0, 6.0));
    let turned = volume(&h, 11, 30);
    assert!(turned < at_head - 0.3, "{turned} {at_head}");
    assert_eq!(volume(&h, 11, 60), 0.5);
    bare(&mut h, Key::Escape);
    assert_eq!(volume(&h, 11, 30), at_head);
    let_go(&mut h, from);
    assert_eq!(steps(&h), 0);

    drag(&mut h, from, from + vec2(0.0, 6.0));
    let clip = h.state().timeline().clip(ClipId(11)).unwrap();
    let keys = clip.curves[&Knob::Volume].keys().iter().map(|k| k.at);
    assert_eq!(keys.collect::<Vec<_>>(), [0, 20, 40]);
    undo(&mut h, "Change volume");
}

/// The number `key` of a new node of this kind beside the patch, moved by a new row from frame 10
/// on. Its row's node, and the number.
fn automated(stage: &mut Stage, slug: &'static str, key: &'static str) -> (NodeId, PortRef) {
    let app = &mut stage.app;
    let workspace = app.graph().default_workspace();
    let at = Pos2::ZERO;
    let add = Command::AddNode {
        slug,
        at,
        workspace,
    };
    app.apply(add).unwrap();
    let last = |app: &App| app.graph().iter().map(|(id, _)| id).max().unwrap();
    let (to, timeline) = (PortRef::new(last(app), key), stage.node);
    let row = Command::Automate {
        to,
        timeline,
        at: 10,
    };
    app.apply(row).unwrap();
    app.end_gesture();
    (last(app), to)
}

/// A row for a mosaic's Cell Freq, which goes from 2 to 50 and stands at 10, and the row's node.
fn moved_by_keys<'a>() -> (Tab<'a>, NodeId) {
    let mut row = NodeId(0);
    let mut h = tab(|stage| row = automated(stage, "mosaic", "cellSize").0);
    taller(&mut h);
    (h, row)
}

/// The keys of an automation row.
fn row_keys(h: &Tab<'_>, row: NodeId) -> Vec<(Frames, f32)> {
    let row = h.state().app.graph().get(row).unwrap();
    let keys = row.automation().unwrap().keys.keys().iter();
    keys.map(|k| (k.at, k.value)).collect()
}

/// Where the row for Cell Freq has this frame at this value: 44 points from 2 to 50.
fn on_row(h: &Tab<'_>, frame: f32, value: f32) -> Pos2 {
    let row = h.get_by_label_contains("Row Cell Freq").rect();
    let up = (value - 2.0) / 48.0 * (row.height() - 12.0);
    pos2(x(h, frame), row.max.y - 6.0 - up)
}

/// **A row's keys are put, dragged and turned as a sound's are**: two clicks put one, a drag takes
/// it both ways, the line goes up and down at the playhead, and `Escape` puts all of it back.
#[test]
fn a_rows_keys_are_moved_by_hand() {
    let (mut h, row) = moved_by_keys();
    assert_eq!(row_keys(&h, row), [(10, 10.0)]);
    let to = on_row(&h, 40.0, 10.0);
    double_click(&mut h, to);
    assert_eq!(row_keys(&h, row), [(10, 10.0), (40, 10.0)]);
    undo(&mut h, "Edit Automation Row");
    double_click(&mut h, to);

    let before = row_keys(&h, row);
    let up = on_row(&h, 50.0, 26.0);
    press(&mut h, to, Modifiers::NONE);
    go(&mut h, up);
    assert_ne!(row_keys(&h, row), before, "it is seen as it goes");
    bare(&mut h, Key::Escape);
    assert_eq!(row_keys(&h, row), before);
    go(&mut h, to);
    let_go(&mut h, to);
    assert_eq!((row_keys(&h, row), steps(&h)), (before, 1));

    drag(&mut h, to, up);
    let keys = row_keys(&h, row);
    assert_eq!((keys.len(), keys[1].0), (2, 50));
    assert!((keys[1].1 - 26.0).abs() < 0.6, "{keys:?}");
    assert_eq!(steps(&h), 2);

    // The line, taken past its last key, where it stands level.
    stand(&mut h, 30);
    let line = on_row(&h, 80.0, keys[1].1);
    let was = h.state().app.graph().get(row).unwrap().automation();
    let was = was.unwrap().at(30.0);
    drag(&mut h, line, line - vec2(0.0, 11.0));
    let keys = row_keys(&h, row);
    assert_eq!((keys.len(), keys[1].0), (3, 30));
    assert!((keys[1].1 - was - 12.0).abs() < 0.6, "{keys:?} {was}");
    assert_eq!(steps(&h), 3);

    let first = on_row(&h, 10.0, 10.0);
    click(&mut h, first);
    assert_eq!((head(&h), steps(&h)), (10, 3), "a click goes to it");
}

/// A key catches on the end of a clip while catching is on, and not with `Shift`.
#[test]
fn a_rows_key_catches_on_a_cut() {
    let (mut h, row) = moved_by_keys();
    put(h.state_mut(), vec![clip(10, video(A), 20, 40)]);
    h.state_mut().desk.catching = true;
    h.run_steps(2);
    let (from, to) = (on_row(&h, 10.0, 10.0), on_row(&h, 21.0, 10.0));
    drag_with(&mut h, from, to, Modifiers::SHIFT);
    assert_eq!(row_keys(&h, row)[0].0, 21);
    h.state_mut().app.undo();
    h.run_steps(2);
    drag(&mut h, from, to);
    assert_eq!(row_keys(&h, row), [(20, 10.0)]);
}

#[test]
fn a_rows_menus_ease_and_delete_a_key_and_remove_it() {
    let (mut h, row) = moved_by_keys();
    let (first, second) = (on_row(&h, 10.0, 10.0), on_row(&h, 40.0, 10.0));
    double_click(&mut h, second);
    right_click(&mut h, first);
    choose(&mut h, "Hold");
    let node = h.state().app.graph().get(row).unwrap();
    let ease = node.automation().unwrap().keys.key(10).map(|k| k.ease);
    assert_eq!(ease, Some(Ease::Hold));
    right_click(&mut h, second);
    choose(&mut h, "Delete key");
    assert_eq!(row_keys(&h, row), [(10, 10.0)]);
    assert_eq!(steps(&h), 3);
    right_click(&mut h, first);
    // A row with no key would be no number.
    let last = h.query_by_label("Delete key");
    assert!(last.is_none_or(|entry| entry.accesskit_node().is_disabled()));
    bare(&mut h, Key::Escape);
    right_click(&mut h, second);
    choose(&mut h, "Remove row");
    assert!(h.state().app.graph().get(row).is_none());
    assert!(h.query_by_label_contains("Row Cell Freq").is_none());
}

/// A row says the first node it goes into, by a tag that goes there, and how many more.
#[test]
fn a_row_says_what_it_goes_into() {
    let (mut h, row) = moved_by_keys();
    let app = &mut h.state_mut().app;
    let on = app.graph().default_workspace();
    let from = PortRef::new(row, supersilvia::nodes::automationrow::VALUE);
    for slug in ["zoom", "perlin"] {
        let (at, workspace) = (Pos2::ZERO, on);
        let add = Command::AddNode {
            slug,
            at,
            workspace,
        };
        app.apply(add).unwrap();
        let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
        let key = if slug == "zoom" { "zoom" } else { "scale" };
        let to = PortRef::new(node, key);
        app.apply(Command::Connect { from, to }).unwrap();
    }
    h.run_steps(2);
    let more = "+2: Zoom on Workspace 1\nPerlin Noise on Workspace 1";
    let more = h.get_by(|n| n.value().is_some_and(|v| v == more)).rect();
    let tag = h.get_by_label_contains("tag to mosaic");
    let head = h.get_by_label_contains("Row Cell Freq").rect();
    assert!(head.contains_rect(tag.rect()) && head.contains_rect(more));
    assert!(tag.rect().max.x <= more.min.x);
    tag.click();
    h.run_steps(2);
    assert_eq!(h.state().navigate.map(|(workspace, _)| workspace), Some(on));
}

/// The preset of this name.
fn preset(key: &str) -> Theme {
    let presets = theme::PRESETS.iter();
    let preset = presets.into_iter().find(|p| p.key == key);
    preset.expect("a preset").theme
}

fn picture<'a>(size: Vec2, theme: Theme, set: impl FnOnce(&mut Stage)) -> Tab<'a> {
    let mut stage = Stage::new();
    stage.theme = theme;
    set(&mut stage);
    let mut h = Harness::builder()
        .with_size(size)
        .renderer(renderer())
        .build_ui_state(|ui, stage: &mut Stage| stage.show(ui), stage);
    h.run_steps(4);
    h
}

#[test]
fn a_timeline_looks_like_this() {
    let mut h = picture(vec2(1280.0, 420.0), Theme::default(), |stage| {
        rich(stage);
        stage.loud.hear(&[[0.62, 0.35]], 0.0);
    });
    h.snapshot("timeline_rows");
}

/// What is on a locked row is seen as it is, chosen or not, under faint lines.
#[test]
fn a_timeline_with_two_rows_locked() {
    let mut h = picture(vec2(1280.0, 420.0), Theme::default(), |stage| {
        rich(stage);
        stage.edit(vec![
            Change::Lock(RowId(1), true),
            Change::Lock(RowId(12), true),
        ]);
    });
    h.snapshot("timeline_rows_locked");
}

/// The meter has its place with nothing to hear, and says where it is too loud.
#[test]
fn a_meter_says_that_it_is_too_loud() {
    let mut h = tab(pair);
    h.set_size(vec2(1280.0, 420.0));
    h.run_steps(3);
    let place = h.get_by_label("Level").rect();
    h.state_mut().loud.hear(&[[0.9, 1.3]], 0.0);
    h.step();
    assert_eq!(h.get_by_label("Level, too loud").rect(), place);
    h.state_mut().loud.hear(&[], 5.0);
    h.step();
    h.get_by_label("Level");
}

/// Rows that move a number: one that goes by ratio into three nodes of a patch with a long name,
/// and one with a cable that was taken off.
#[test]
fn a_timeline_with_automation_rows() {
    let mut h = picture(vec2(1280.0, 420.0), Theme::default(), |stage| {
        put(stage, vec![clip(10, video(A), 0, 120)]);
        let id = stage.app.graph().default_workspace();
        let name = "Night over the harbor".to_owned();
        let named = Command::RenameWorkspace { id, name };
        stage.app.apply(named).unwrap();
        let (row, _) = automated(stage, "perlin", "scale");
        let from = PortRef::new(row, supersilvia::nodes::automationrow::VALUE);
        for (slug, key) in [("zoom", "zoom"), ("mosaic", "randomness")] {
            let (other, to) = automated(stage, slug, key);
            let app = &mut stage.app;
            app.apply(Command::RemoveNodes(vec![other])).unwrap();
            app.apply(Command::Connect { from, to }).unwrap();
        }
        let (other, to) = automated(stage, "mosaic", "cellSize");
        stage.app.apply(Command::Disconnect { to }).unwrap();
        for (node, keys) in [
            (row, [(10, 0.2), (60, 90.0), (110, 2.0)]),
            (other, [(10, 30.0), (50, 5.0), (90, 45.0)]),
        ] {
            let held = stage.app.graph().get(node).unwrap().automation();
            let mut held = held.unwrap().clone();
            for (at, value) in keys {
                held.keys.put(at, value);
            }
            held.keys.ease(50, Ease::Hold);
            let key = supersilvia::nodes::automationrow::KEYS;
            let value = supersilvia::graph::Value::Automation(held);
            let set = Command::SetValue { node, key, value };
            stage.app.apply(set).unwrap();
        }
        stage.head.at = 1.0;
    });
    h.snapshot("timeline_automation");
}

#[test]
fn a_timeline_in_a_light_look() {
    let mut h = picture(vec2(1280.0, 420.0), preset("polar"), rich);
    h.snapshot("timeline_rows_polar");
}

#[test]
fn a_timeline_close_by() {
    let mut h = picture(vec2(1100.0, 420.0), Theme::default(), |stage| {
        rich(stage);
        stage.desk.scale = Some(9.0);
        stage.desk.first = 196.0;
    });
    let to = pos2(h.get_by_label("Rows").rect().min.x + 200.0, 250.0);
    h.hover_at(to);
    h.run_steps(2);
    h.snapshot("timeline_rows_close");
}

#[test]
fn a_timeline_with_a_tall_row_and_two_short_ones() {
    let mut h = picture(vec2(1280.0, 420.0), Theme::default(), rich);
    for (row, by) in [
        ("Picture 2", -60.0),
        ("Picture 1", 50.0),
        ("Sound 1", -60.0),
    ] {
        let grip = h.get_by_label(&format!("Height of {row}")).rect().center();
        drag(&mut h, grip, grip + vec2(0.0, by));
    }
    h.snapshot("timeline_rows_heights");
}

#[test]
fn a_narrow_timeline() {
    let mut h = picture(vec2(520.0, 360.0), Theme::default(), rich);
    h.snapshot("timeline_rows_narrow");
}

/// The whole app with a timeline in front: what is read before the rows are, and answered by
/// them all the same.
struct Whole<'a> {
    h: Harness<'a, App>,
    node: NodeId,
    root: std::path::PathBuf,
}

impl Whole<'_> {
    /// Words over frames 10 to 40, and a project of its own in a folder of this name.
    fn new(name: &str) -> Self {
        let name = format!("supersilvia-timeline-ui-{}-{name}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut h = Harness::builder()
            .with_size(vec2(1400.0, 900.0))
            .renderer(renderer())
            .build_eframe(|cc| {
                supersilvia::video::ndi::pretend_missing(true);
                supersilvia::platform::syphon::pretend_unavailable(true);
                App::new(cc, supersilvia::preferences::Store::in_memory())
            });
        h.step();
        let app = h.state_mut();
        app.new_project(root.join("project"));
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let (node, _) = app.graph().timeline_on(on).unwrap();
        let words = Source::Text(Words::new("Gorse Hill"));
        let row = RowId(1);
        let clip = clip(10, words, 10, 30);
        let edit = Edit::new("Set up", vec![Change::Put { row, clip }]);
        app.apply(Command::EditTimeline { node, edit }).unwrap();
        app.end_gesture();
        app.fold_main_input(true);
        h.run_steps(3);
        Self { h, node, root }
    }

    fn clips(&self) -> Vec<(Frames, Frames)> {
        let node = self.h.state().graph().get(self.node).unwrap();
        let clips = node.timeline().unwrap().clips();
        clips.map(|c| (c.start, c.end())).collect()
    }

    fn desk(&mut self) -> &mut Desk {
        let node = self.node;
        self.h.state_mut().desk_mut(node)
    }

    fn event(&mut self, event: Event) {
        self.h.input_mut().events.push(event);
        self.h.run_steps(3);
    }

    fn key(&mut self, held: Modifiers, key: Key) {
        self.h.key_press_modifiers(held, key);
        self.h.run_steps(3);
    }

    fn there(&self, label: &str) -> bool {
        self.h.query_by_label(label).is_some()
    }

    /// Draw until this is there: the playhead is moved by the synth's own thread, in its time.
    fn until(&mut self, label: &str) {
        for _ in 0..2000 {
            if self.there(label) {
                return;
            }
            self.h.step();
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("never {label}");
    }

    /// Where a frame of this row is.
    fn at(&mut self, frame: f64, row: &str) -> Pos2 {
        let lanes = self.h.get_by_label("Rows").rect();
        let y = self.h.get_by_label(&format!("Row {row}")).rect().center().y;
        let (first, scale) = (self.desk().first, self.desk().scale.unwrap());
        pos2(lanes.min.x + (frame - first) as f32 * scale, y)
    }
}

impl Drop for Whole<'_> {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

#[test]
fn a_timeline_in_front_has_the_keys() {
    let mut w = Whole::new("keys");
    let nodes = w.h.state().graph().iter().count();
    w.key(Modifiers::NONE, Key::Space);
    w.until("Pause");
    w.key(Modifiers::NONE, Key::Space);
    w.until("Play");
    w.key(Modifiers::NONE, Key::Home);

    w.key(Modifiers::COMMAND, Key::A);
    assert_eq!(w.desk().selected, BTreeSet::from([ClipId(10)]));
    assert!(w.h.state().canvas_selection().is_empty());
    w.event(Event::Copy);
    w.key(Modifiers::NONE, Key::End);
    w.event(Event::Paste("Gorse Hill".into()));
    assert_eq!(w.clips(), [(10, 40), (40, 70)]);
    w.key(Modifiers::COMMAND, Key::D);
    assert_eq!(w.clips(), [(10, 40), (40, 70), (70, 100)]);
    w.event(Event::Cut);
    w.key(Modifiers::COMMAND, Key::A);
    w.key(Modifiers::NONE, Key::Delete);
    assert!(w.clips().is_empty());
    assert_eq!(w.h.state().graph().iter().count(), nodes, "no node went");
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(w.clips(), [(10, 40), (40, 70)]);
}

/// Wound, the show's own playhead goes where it is asked, stopped, and stays where `K` leaves it.
#[test]
fn a_timeline_is_wound_in_the_app() {
    let mut w = Whole::new("wound");
    let node = w.node;
    let edit = Edit::new("Loop", vec![Change::Looping(true)]);
    let edit = Command::EditTimeline { node, edit };
    w.h.state_mut().apply(edit).unwrap();
    w.key(Modifiers::NONE, Key::L);
    w.key(Modifiers::NONE, Key::L);
    w.until("2x");
    let mut places = BTreeSet::new();
    for _ in 0..200 {
        w.h.step();
        std::thread::sleep(Duration::from_millis(1));
        let now = w.h.state().transport_state();
        places.insert((now.playhead * 1000.0) as i64);
    }
    assert!(places.len() > 3, "{places:?}");
    assert!(
        places.iter().all(|at| (0..=1333).contains(at)),
        "{places:?}"
    );
    assert!(w.there("2x") && w.there("Pause"));
    w.key(Modifiers::NONE, Key::K);
    w.until("Play");
    w.h.run_steps(20);
    let at = w.h.state().transport_state();
    std::thread::sleep(Duration::from_millis(20));
    w.h.run_steps(20);
    assert_eq!(w.h.state().transport_state(), at);
    assert!(!w.there("2x") && !at.playing);
}

/// Space plays the timeline from a patch made of one of its clips, and is no key of any other.
#[test]
fn space_plays_a_timeline_from_its_patch() {
    let mut w = Whole::new("patch");
    let plays = |w: &mut Whole<'_>, want: bool| {
        for _ in 0..2000 {
            if w.h.state().transport_state().playing == want {
                return;
            }
            w.h.step();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("never playing {want}");
    };
    let (node, first) = (w.node, w.h.state().graph().default_workspace());
    plays(&mut w, false);
    w.h.state_mut().make_patch_of(node, ClipId(10));
    w.h.run_steps(3);
    w.key(Modifiers::NONE, Key::Space);
    plays(&mut w, true);
    w.key(Modifiers::NONE, Key::Space);
    plays(&mut w, false);

    // The show's own was playing all along, and Space is not its key.
    w.h.state_mut().open_workspace(first);
    w.h.run_steps(3);
    plays(&mut w, true);
    w.key(Modifiers::NONE, Key::Space);
    w.h.run_steps(20);
    assert!(w.h.state().transport_state().playing);
}

/// The Edit menu's own entries, each on the clips.
#[test]
fn the_edit_menu_is_the_clips() {
    let mut w = Whole::new("menu");
    let nodes = w.h.state().graph().iter().count();
    // A node is selected on the workspace behind: no entry is about it.
    let node = w.h.state().graph().iter().map(|(id, _)| id).next().unwrap();
    w.h.state_mut().select_only(&[node]);
    let off = |w: &Whole<'_>, label: &str| w.h.get_by_label(label).accesskit_node().is_disabled();
    let open = |w: &mut Whole<'_>| {
        w.h.get_by_label("Edit").click();
        w.h.run_steps(2);
    };
    let choose = |w: &mut Whole<'_>, label: &str| {
        open(w);
        w.h.get_by_label(label).click();
        w.h.run_steps(3);
    };
    open(&mut w);
    for label in [
        "Copy Ctrl+C",
        "Cut Ctrl+X",
        "Paste Ctrl+V",
        "Duplicate Ctrl+D",
    ] {
        assert!(off(&w, label), "{label} with no clip selected or copied");
    }
    assert!(off(&w, "Delete clip Delete"));
    assert!(off(&w, "Delete and close the gap Shift+Delete"));
    assert!(!w.there("Collapse") && !w.there("Disconnect all"));
    open(&mut w);

    choose(&mut w, "Select all Ctrl+A");
    assert_eq!(w.desk().selected, BTreeSet::from([ClipId(10)]));
    choose(&mut w, "Copy Ctrl+C");
    w.key(Modifiers::NONE, Key::End);
    choose(&mut w, "Paste Ctrl+V");
    assert_eq!(w.clips(), [(10, 40), (40, 70)]);
    choose(&mut w, "Duplicate Ctrl+D");
    assert_eq!(w.clips(), [(10, 40), (40, 70), (70, 100)]);
    choose(&mut w, "Cut Ctrl+X");
    assert_eq!(w.clips(), [(10, 40), (40, 70)]);
    choose(&mut w, "Select all Ctrl+A");
    choose(&mut w, "Delete clips Delete");
    assert!(w.clips().is_empty());
    assert_eq!(w.h.state().graph().iter().count(), nodes, "no node went");
    choose(&mut w, "Undo Delete clips Ctrl+Z");
    assert_eq!(w.clips().len(), 2);
    w.h.state_mut().undo();
    assert_eq!(w.clips(), [(10, 40), (40, 70), (70, 100)]);
    w.desk().selected = BTreeSet::from([ClipId(10)]);
    choose(&mut w, "Delete and close the gap Shift+Delete");
    assert_eq!(w.clips(), [(0, 30), (30, 60)]);
}

#[test]
fn the_views_zoom_is_the_timelines() {
    let mut w = Whole::new("zoom");
    let (was, canvas) = (w.desk().scale.unwrap(), w.h.state().canvas_transform().zoom);
    w.key(Modifiers::COMMAND, Key::Minus);
    let wide = w.desk().scale.unwrap();
    assert!(wide < was, "{wide} {was}");
    w.key(Modifiers::COMMAND, Key::Num0);
    assert!((w.desk().scale.unwrap() - was).abs() < 0.01, "all of it");
    let now = w.h.state().canvas_transform().zoom;
    assert!((now - canvas).abs() < f32::EPSILON);

    // The View menu's is greyed by how the rows are looked at.
    let grey = |w: &mut Whole<'_>| {
        w.h.get_by_label("View").click();
        w.h.run_steps(2);
        let labels = ["Zoom in Ctrl++", "Zoom out Ctrl+−", "Fit Ctrl+0"];
        let grey = labels.map(|label| w.h.get_by_label(label).accesskit_node().is_disabled());
        w.h.get_by_label("View").click();
        w.h.run_steps(2);
        grey
    };
    assert_eq!(grey(&mut w), [false, false, true], "all of it in sight");
    for (key, there) in [
        (Key::Minus, [false, true, false]),
        (Key::Equals, [true, false, false]),
    ] {
        for _ in 0..40 {
            w.key(Modifiers::COMMAND, key);
        }
        assert_eq!(grey(&mut w), there);
    }
}

#[test]
fn a_drag_is_put_back_in_the_app() {
    let mut w = Whole::new("back");
    let steps = w.h.state().undo_len();
    let from = w.at(25.0, "Picture 1");
    let press = |at: Pos2, pressed: bool| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    w.event(Event::PointerMoved(from));
    w.event(press(from, true));
    let scale = w.desk().scale.unwrap();
    let to = from + vec2(20.0 * scale, 0.0);
    w.key(Modifiers::SHIFT, Key::F20);
    w.event(Event::PointerMoved(to));
    assert_ne!(w.clips(), [(10, 40)]);
    w.key(Modifiers::NONE, Key::Escape);
    assert_eq!(w.clips(), [(10, 40)]);
    w.event(press(to, false));
    assert_eq!((w.clips()[0], w.h.state().undo_len()), ((10, 40), steps));
}

#[test]
fn a_file_dropped_on_the_rows_goes_where_it_fell() {
    let mut w = Whole::new("drop");
    let file = w.root.join("still.png");
    image::RgbaImage::from_pixel(80, 40, image::Rgba([200, 30, 30, 255]))
        .save(&file)
        .unwrap();
    // Far enough from every edge that it catches on none.
    let at = w.at(24.0, "Picture 1");
    w.event(Event::PointerMoved(at));
    w.desk().catching = false;
    w.h.input_mut().dropped_files = vec![Arc::new(Fell(file))];
    w.h.step();
    w.h.input_mut().dropped_files.clear();
    for _ in 0..2000 {
        if w.clips().len() > 1 {
            break;
        }
        w.h.step();
        std::thread::sleep(Duration::from_millis(1));
    }
    // Five seconds of a still, after the words it was let go of over.
    assert_eq!(w.clips(), [(10, 40), (40, 190)]);
}

/// **Export says what a film goes without**, over its button before it is made and under it after:
/// the first file and how many more, each once, of what is exported and on. The rows of the panel
/// are where they are with nothing missing.
#[test]
fn export_says_what_a_film_goes_without() {
    let export = |clips: Vec<Clip>| {
        let mut h = tab(|stage| {
            (stage.desk.picture, stage.desk.exporting) = (true, true);
            put(stage, clips);
        });
        h.set_size(vec2(1016.0, 1000.0));
        h.run_steps(3);
        h
    };
    let said = |h: &Tab<'_>, words: &str| {
        let line = h.query_by_label_contains(words);
        line.and_then(|line| line.accesskit_node().value())
    };
    let mut h = export(vec![clip(10, video(A), 0, 60)]);
    assert_eq!(said(&h, "ithout"), None);
    let button = h.get_by_label_contains(".render").rect();

    let sound = Source::Sound("assets/gone.mp4".into());
    h = export(vec![
        clip(10, video("assets/broken.mp4"), 30, 30),
        clip(11, video("assets/gone.mp4"), 0, 30),
        clip(12, sound, 0, 30),
        clip(13, video(A), 60, 30),
        clip(14, video("assets/gone too.mp4"), 90, 30),
    ]);
    let before = "export without gone.mp4 and 2 more";
    assert_eq!(said(&h, "ithout").as_deref(), Some(before));
    assert_eq!(h.get_by_label_contains(".render").rect(), button);
    h.snapshot("timeline_export_without");
    // Only what is exported.
    h.state_mut().edit(vec![Change::Range(Some((0, 40)))]);
    h.run_steps(2);
    let before = "export without gone.mp4 and 1 more";
    assert_eq!(said(&h, "ithout").as_deref(), Some(before));
    h.get_by_label(before).hover();
    h.run_steps(30);
    let each = "gone.mp4 is missing\nbroken.mp4 cannot be read";
    assert!(h.query_by_label_contains(each).is_some());
    // And only what is on.
    let timeline = h.state().timeline();
    let changes = [RowKind::Picture, RowKind::Sound].map(|kind| Change::SetRow {
        id: timeline.outward(kind)[0].id,
        name: String::new(),
        off: true,
    });
    h.state_mut().edit(changes.into());
    h.run_steps(2);
    assert_eq!(said(&h, "ithout"), None);

    // A film says it too, and one with everything in it does not.
    let film = std::path::PathBuf::from("renders/Film-001.mp4");
    let long = "The interview, second take, from the camera by the window.mov";
    h.state_mut().made = Some((film.clone(), vec![long.into(), "broken.mp4".into()]));
    h.run_steps(2);
    let after = format!("exported Film-001.mp4 without {long} and 1 more");
    assert_eq!(said(&h, "exported"), Some(after));
    h.snapshot("timeline_export_made_without");
    h.state_mut().made = Some((film, Vec::new()));
    h.run_steps(2);
    assert_eq!(
        said(&h, "exported").as_deref(),
        Some("exported Film-001.mp4")
    );
}

/// **A film whose sound goes on after its pictures says so before it is made**, and a click goes
/// to where they end. The song's menu ends it with them, in one step.
#[test]
fn a_song_longer_than_its_pictures_is_said_and_ended_with_them() {
    let mut h = scored();
    // A on 10 to 70, and the song on 0 to 300.
    let panel = |h: &mut Tab<'_>, on| {
        let desk = &mut h.state_mut().desk;
        (desk.picture, desk.exporting) = (on, on);
        h.set_size(vec2(1016.0, if on { 1000.0 } else { 600.0 }));
        h.run_steps(3);
    };
    panel(&mut h, true);
    let button = h.get_by_label_contains(".render").rect();
    let line = h.get_by_label("No picture after 00:02:10").rect();
    assert!(line.max.y <= button.min.y);
    h.snapshot("timeline_export_unseen");
    click(&mut h, line.center());
    assert!((h.state().head.at - 70.0 / 30.0).abs() < 1e-6);

    // With room for a menu down to its last entry.
    panel(&mut h, false);
    let song = at(&h, 200.0, "Sound 2");
    right_click(&mut h, song);
    choose(&mut h, "End with the pictures");
    let song_now = h.state().timeline().clip(ClipId(50)).unwrap().clone();
    assert_eq!((song_now.start, song_now.end()), (0, 70));
    assert_eq!(song_now.fade, (0, 30));
    let song = at(&h, 30.0, "Sound 2");
    right_click(&mut h, song);
    assert!(h.query_by_label("End with the pictures").is_none());
    bare(&mut h, Key::Escape);
    panel(&mut h, true);
    assert!(h.query_by_label_contains("No picture").is_none());
    assert_eq!(h.get_by_label_contains(".render").rect(), button);
    undo(&mut h, "End with the pictures");
    let song = h.state().timeline().clip(ClipId(50)).unwrap();
    assert_eq!((song.end(), song.fade), (300, (0, 0)));
}

#[test]
fn export_is_asked_for_in_the_bar() {
    let mut w = Whole::new("export");
    assert!(!w.desk().exporting);
    w.h.get_by_label("Hide the picture").click();
    w.h.run_steps(2);
    assert!(!w.there("timeline picture"));
    w.h.get_by_label("Export…").click();
    w.h.run_steps(2);
    assert!(w.desk().exporting);
    assert!(w.there("timeline picture"), "the panel is beside it");
}
