// SPDX-License-Identifier: AGPL-3.0-or-later

//! The eyedropper: a color read off a texture as it lies, and the whole app picking one, run
//! headless the way eframe runs it, on a device of its own.

#[path = "common/gpu.rs"]
mod gpu;

use eframe::App as _;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use supersilvia::compile::wgsl::Sampler;
use supersilvia::graph::{ControlValue, NodeId, PortRef, WorkspaceKind};
use supersilvia::mixer::Channel;
use supersilvia::render::eyedropper::Color;
use supersilvia::render::{Gpu, Picture, Texture, Viewer};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::{Clip, ClipId, Knob, Row, RowId, RowKind, Source};
use supersilvia::{App, Command};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A picture `size` wide and high of these texels, rows as they are given.
fn picture(
    gpu: &Gpu,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    texels: &[u8],
    flip: bool,
) -> Picture {
    let texture = wgpu::util::DeviceExt::create_texture_with_data(
        gpu.device(),
        gpu.queue(),
        &wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        texels,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Picture {
        texture: Texture::new(texture, view),
        width: size.0,
        height: size.1,
        flip,
        sampler: Sampler::ALL[0],
        drawn_tick: None,
    }
}

/// The color of `picture` at a share of it from its top left.
fn read(viewer: &Viewer, picture: &Picture, at: [f32; 2]) -> Color {
    let mut reading = viewer
        .read_color(picture, at)
        .expect("a texture that is read");
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        match reading.color(viewer) {
            Color::Pending => assert!(Instant::now() < until, "no color came"),
            come => return come,
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn near(color: Color, wanted: [f32; 3]) {
    let Color::Read(got) = color else {
        panic!("{wanted:?} was there, not {color:?}");
    };
    let far = got.iter().zip(wanted).map(|(a, b)| (a - b).abs());
    assert!(far.fold(0.0, f32::max) < 1.5 / 255.0, "{got:?}, {wanted:?}");
}

/// A color is the average of five by five texels about the point, fewer at an edge, from the top
/// left whichever way the rows lie.
#[test]
fn a_color_is_a_few_texels_averaged() {
    let gpu = gpu::gpu();
    let viewer = Viewer::new(&gpu, FORMAT).unwrap();
    // Red goes up by 10 a column and green by 20 a row.
    let (wide, high) = (20_u8, 10_u8);
    let rows = (0..high).flat_map(|y| (0..wide).map(move |x| [x * 10, y * 20, 40, 255]));
    let texels: Vec<u8> = rows.flatten().collect();
    let size = (u32::from(wide), u32::from(high));
    let of = |r: f32, g: f32| [r / 255.0, g / 255.0, 40.0 / 255.0];
    let top = picture(&gpu, size, FORMAT, &texels, true);
    let at = |x: f32, y: f32| [(x + 0.5) / 20.0, (y + 0.5) / 10.0];
    near(read(&viewer, &top, at(8.0, 4.0)), of(80.0, 80.0));
    // Three columns and three rows are left of the five in a corner.
    near(read(&viewer, &top, [0.0, 0.0]), of(10.0, 20.0));
    near(read(&viewer, &top, [1.0, 1.0]), of(180.0, 160.0));
    // The same rows with the bottom one first.
    let foot = picture(&gpu, size, FORMAT, &texels, false);
    near(read(&viewer, &foot, at(8.0, 3.0)), of(80.0, 120.0));
    let swapped = picture(&gpu, size, wgpu::TextureFormat::Bgra8Unorm, &texels, true);
    let blue_first = [40.0, 80.0, 80.0].map(|v| v / 255.0);
    near(read(&viewer, &swapped, at(8.0, 4.0)), blue_first);
}

/// The average is of what is there: a clear texel weighs nothing, a picture that is clear all
/// about the point has no color, and one brighter than a control goes is held to it.
#[test]
fn a_clear_texel_has_no_part_in_a_color() {
    let gpu = gpu::gpu();
    let viewer = Viewer::new(&gpu, FORMAT).unwrap();
    let half_red: Vec<u8> = (0..100)
        .flat_map(|i| if i % 2 == 0 { [100, 0, 0, 128] } else { [0; 4] })
        .collect();
    let speckled = picture(&gpu, (10, 10), FORMAT, &half_red, true);
    near(
        read(&viewer, &speckled, [0.5; 2]),
        [100.0 / 128.0, 0.0, 0.0],
    );
    let clear = picture(&gpu, (10, 10), FORMAT, &[0; 400], true);
    assert_eq!(read(&viewer, &clear, [0.5; 2]), Color::Nothing);
    // 4, 0.5, not a number and 1, as half floats.
    let bright = [0x4400_u16, 0x3800, 0x7e00, 0x3c00].map(u16::to_ne_bytes);
    let bright: Vec<u8> = (0..100).flat_map(|_| bright).flatten().collect();
    let float = wgpu::TextureFormat::Rgba16Float;
    let bright = picture(&gpu, (10, 10), float, &bright, false);
    near(read(&viewer, &bright, [0.5; 2]), [1.0, 0.5, 0.0]);
}

/// The app in a window of its own, drawn by nothing.
struct Window {
    app: App,
    ctx: egui::Context,
    frame: eframe::Frame,
    frames: u32,
    /// What the last frame says is where.
    seen: Vec<(String, Rect)>,
    root: PathBuf,
}

const SIZE: egui::Vec2 = vec2(1600.0, 1000.0);

impl Window {
    fn new() -> Self {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!("supersilvia-eyedropper-{}-{number}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let theme = supersilvia::ui::theme::Theme::default();
        supersilvia::ui::theme::apply_cleared(&ctx, &theme);
        let mut app = App::headless();
        app.set_cleared(true);
        let gpu = gpu::gpu();
        app.attach_gpu_on(gpu.clone());
        app.attach_viewer_on(&gpu, FORMAT);
        app.new_project(root.clone());
        std::fs::create_dir_all(root.join("assets")).unwrap();
        app.fold_main_input(true);
        Self {
            app,
            ctx,
            frame: eframe::Frame::_new_kittest(),
            frames: 0,
            seen: Vec::new(),
            root,
        }
    }

    fn step(&mut self, events: Vec<Event>) {
        self.frames += 1;
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            time: Some(f64::from(self.frames) * 0.02),
            focused: true,
            events,
            ..egui::RawInput::default()
        };
        let viewport = raw.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.native_pixels_per_point = Some(1.0);
        viewport.focused = Some(true);
        viewport.inner_rect = raw.screen_rect;
        let (app, frame) = (&mut self.app, &mut self.frame);
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui, frame));
        out.textures_delta.clear();
        let Some(update) = out.platform_output.accesskit_update else {
            return;
        };
        let nodes = update.nodes.iter().filter_map(|(_, n)| {
            let (says, b) = (n.label().or(n.value())?, n.bounds()?);
            let corner = |x: f64, y: f64| pos2(x as f32, y as f32);
            let rect = Rect::from_min_max(corner(b.x0, b.y0), corner(b.x1, b.y1));
            Some((says.to_owned(), rect))
        });
        self.seen = nodes.collect();
        std::thread::sleep(Duration::from_millis(1));
    }

    fn steps(&mut self, count: usize) {
        for _ in 0..count {
            self.step(Vec::new());
        }
    }

    /// Frames until this holds.
    fn until(&mut self, what: &str, holds: impl Fn(&App) -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !holds(&self.app) {
            assert!(Instant::now() < end, "{what} never came");
            self.steps(1);
        }
        self.steps(3);
    }

    fn click_with(&mut self, button: PointerButton, pos: Pos2) {
        let press = |pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.step(vec![Event::PointerMoved(pos)]);
        self.step(vec![press(true)]);
        self.step(vec![press(false)]);
    }

    fn click(&mut self, pos: Pos2) {
        self.click_with(PointerButton::Primary, pos);
        self.steps(1);
    }

    /// Where what is called this is.
    fn find(&self, name: &str) -> Option<Rect> {
        let mut called = self.seen.iter().filter(|(says, _)| says == name);
        called.next().map(|(_, rect)| *rect)
    }

    fn at(&self, name: &str) -> Rect {
        let all = || self.seen.iter().map(|(says, _)| says).collect::<Vec<_>>();
        self.find(name)
            .unwrap_or_else(|| panic!("no {name} among {:?}", all()))
    }

    /// Open the popup of the swatch whose name starts so, and take the eyedropper from it.
    fn arm(&mut self, swatch: &str) {
        let mut named = self
            .seen
            .iter()
            .filter(|(says, _)| says.starts_with(swatch));
        let at = named.next().expect("the swatch is drawn").1;
        self.click(at.center());
        self.click(self.at(PICK).center());
        assert!(self.find(PICK).is_none(), "the popup is out of the way");
    }

    fn color(&self, node: NodeId, key: &str) -> [f32; 4] {
        match self.app.graph().get(node).unwrap().controls.get(key) {
            Some(ControlValue::Color(color)) => *color,
            other => panic!("{key} is {other:?}"),
        }
    }

    fn add(&mut self, slug: &'static str, pos: Pos2) -> NodeId {
        let workspace = self.app.active_workspace().unwrap();
        self.app
            .apply(Command::AddNode {
                slug,
                at: pos,
                workspace,
            })
            .unwrap();
        self.app.graph().iter().map(|(id, _)| id).max().unwrap()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const PICK: &str = "color from a picture";
const GREEN: [f32; 4] = [0.18, 0.5, 0.28, 1.0];
const KEPT: [f32; 4] = [0.8, 0.2, 0.1, 0.5];

fn close(got: [f32; 4], wanted: [f32; 4]) {
    let far = got.iter().zip(wanted).map(|(a, b)| (a - b).abs());
    assert!(far.fold(0.0, f32::max) < 1.5 / 255.0, "{got:?}, {wanted:?}");
}

/// A green Output, and a Chroma Key whose Background's popup is up and armed.
fn armed() -> (Window, NodeId, Pos2) {
    let mut w = Window::new();
    let color = w.add("color", pos2(40.0, 40.0));
    let out = w.add("output", pos2(340.0, 40.0));
    let key = w.add("chromakey", pos2(740.0, 40.0));
    let set = |node, key, color| Command::SetControl {
        node,
        key,
        value: ControlValue::Color(color),
    };
    w.app.apply(set(color, "color", GREEN)).unwrap();
    w.app.apply(set(key, "background", KEPT)).unwrap();
    w.app
        .apply(Command::Connect {
            from: PortRef::new(color, "output"),
            to: PortRef::new(out, "input"),
        })
        .unwrap();
    w.steps(20);
    let body = w.at("output2 body");
    // The picture is near the foot of its node.
    let picture = body.center_bottom() - vec2(0.0, 120.0);
    w.arm("chromakey3.background #");
    (w, key, picture)
}

/// Armed, the next click on an Output's picture is the color, as solid as the one it replaces,
/// and one step to undo. The popup is up again after it, and what is dragged there next is a step
/// of its own.
#[test]
fn a_click_on_a_picture_is_the_color() {
    let (mut w, key, picture) = armed();
    let steps = w.app.undo_len();
    w.click(picture);
    w.steps(10);
    let picked = [GREEN[0], GREEN[1], GREEN[2], KEPT[3]];
    close(w.color(key, "background"), picked);
    assert_eq!(w.app.undo_len(), steps + 1);
    assert!(w.find(PICK).is_some(), "the popup is back");
    let hue = w.at("hue");
    w.click(hue.center());
    assert_eq!(w.app.undo_len(), steps + 2);
    w.app.undo();
    close(w.color(key, "background"), picked);
    w.app.undo();
    close(w.color(key, "background"), KEPT);
}

/// The mix is a picture as any other.
#[test]
fn the_mix_is_a_picture_to_click() {
    let (mut w, key, _) = armed();
    let picked = [GREEN[0], GREEN[1], GREEN[2], KEPT[3]];
    let out = w
        .app
        .graph()
        .iter()
        .find(|(_, n)| n.def.is_output)
        .unwrap()
        .0;
    w.app.show_on(Channel::A, out);
    w.until("the mix", |app| app.snapshot().published.mixer.is_some());
    // Under the head of its panel, at the window's right.
    let panel = w.at("Hide Main Mixer");
    w.click(pos2(panel.center().x, panel.max.y + 110.0));
    w.steps(10);
    close(w.color(key, "background"), picked);
}

/// A click on nothing waits for another, and reaches nothing under it.
#[test]
fn a_click_off_every_picture_does_nothing() {
    let (mut w, key, picture) = armed();
    let steps = w.app.undo_len();
    w.click(w.at("close color1").center());
    w.click(pos2(600.0, 900.0));
    w.steps(5);
    assert_eq!(w.app.undo_len(), steps, "the node is still there");
    assert!(w.find(PICK).is_none(), "it is still armed");
    w.click(picture);
    w.steps(10);
    close(
        w.color(key, "background"),
        [GREEN[0], GREEN[1], GREEN[2], KEPT[3]],
    );
    assert_eq!(w.app.undo_len(), steps + 1);
}

/// Escape and a right click give it up: the color is what it was and the popup is back. It goes
/// with its popup when another tab comes to the front.
#[test]
fn it_is_given_up() {
    for way in 0..3 {
        let (mut w, key, picture) = armed();
        let steps = w.app.undo_len();
        match way {
            0 => {
                let escape = |pressed| Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                };
                w.step(vec![escape(true)]);
                w.step(vec![escape(false)]);
            }
            1 => w.click_with(PointerButton::Secondary, picture),
            _ => {
                w.app.add_workspace(WorkspaceKind::Video);
            }
        }
        w.steps(5);
        assert_eq!(w.find(PICK).is_some(), way < 2, "way {way}");
        let made = w.app.undo_len();
        w.click(picture);
        w.steps(10);
        assert_eq!(w.color(key, "background"), KEPT, "way {way}");
        assert_eq!(w.app.undo_len(), made);
        assert!(way == 2 || made == steps);
    }
}

/// On a timeline a click for an effect's color reads the clip as it was before its effects,
/// where it lies: turned, mirrored and off the middle, on a place the key has cut away. A click
/// beside the clip reads what is on the frame.
#[test]
fn a_clip_is_read_as_it_was_before_its_effects() {
    let mut w = Window::new();
    // A green picture with a red quarter at its top left.
    let image = image::RgbaImage::from_fn(320, 180, |x, y| {
        image::Rgba(if x < 160 && y < 90 {
            [200, 40, 30, 255]
        } else {
            [72, 168, 84, 255]
        })
    });
    image.save(w.root.join("assets/screen.png")).unwrap();
    let under = image::RgbaImage::from_pixel(320, 180, image::Rgba([40, 60, 180, 255]));
    under.save(w.root.join("assets/under.png")).unwrap();
    w.app.add_workspace(WorkspaceKind::Timeline);
    let on = w.app.active_workspace().unwrap();
    let (node, timeline) = w.app.graph().timeline_on(on).unwrap();
    let mut rows = timeline.rows.iter();
    let at = rows.position(|r| r.kind == RowKind::Picture).unwrap();
    let (row, front) = (timeline.rows[at].id, RowId(77));
    let of = |name: &str| Source::Picture(format!("assets/{name}.png"));
    let mut clip = Clip::new(ClipId(50), of("screen"), 0, 240);
    clip.mirror = true;
    for (knob, value) in [(Knob::Scale, 0.5), (Knob::X, 0.5), (Knob::Turn, 0.25)] {
        clip.set(knob, value);
    }
    let edit = Edit::new(
        "Put",
        vec![
            Change::AddRow {
                at,
                row: Row::new(front, RowKind::Picture),
            },
            Change::Put {
                row,
                clip: Clip::new(ClipId(51), of("under"), 0, 240),
            },
            Change::Put { row: front, clip },
        ],
    );
    w.app.apply(Command::EditTimeline { node, edit }).unwrap();
    w.app.desk_mut(node).selected = [ClipId(50)].into();
    let shown = |app: &App| app.snapshot().published.sources.len();
    w.until("both pictures", |app| shown(app) == 2);
    w.click(w.at("add an effect").center());
    w.step(vec![Event::Text("green screen".to_owned())]);
    w.steps(2);
    let enter = |pressed| Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    w.step(vec![enter(true)]);
    w.step(vec![enter(false)]);
    let fed = |app: &App| app.snapshot().layers[&node].feeds.len();
    w.until("the picture of the patch", |app| fed(app) == 1);
    // The panel moves to the effect that was put on.
    w.steps(40);
    let is_key =
        |(id, n): (NodeId, &supersilvia::graph::Node)| (n.def.slug == "chromakey").then_some(id);
    let key = w.app.graph().iter().find_map(is_key).unwrap();
    // A quarter turn stands it up and brings what the mirror put at the top right to the top left.
    let corner = |name| w.at(name).center();
    let (from, to) = (corner("scale top right"), corner("scale bottom left"));
    let on = |across: f32, down: f32| from + vec2(across, down) * (to - from);
    let (red, green, beside) = (on(0.25, 0.25), on(0.75, 0.25), from + vec2(-90.0, 200.0));
    for (at, [r, g, b]) in [
        (green, [72_u8, 168, 84]),
        (red, [200, 40, 30]),
        (green, [72, 168, 84]),
        (beside, [40, 60, 180]),
    ] {
        w.arm("chromakey4.keyColor #");
        w.click(at);
        w.steps(10);
        let wanted = [r, g, b, 255].map(|v| f32::from(v) / 255.0);
        close(w.color(key, "keyColor"), wanted);
        // The popup is over the rows, and Escape is not what puts it away.
        w.click(w.at("section Time").center());
        w.steps(20);
    }
}
