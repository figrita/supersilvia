// SPDX-License-Identifier: AGPL-3.0-or-later

//! A look on a picture, one that comes with supersilvia and a `.cube` file's, through the whole app
//! and a real GPU.

#[path = "common/gpu.rs"]
mod gpu;

use eframe::egui;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use supersilvia::graph::{ControlValue, NodeId, PortRef};
use supersilvia::video::cube::Table;
use supersilvia::video::looks::READY;
use supersilvia::{App, Command};

struct Scene {
    app: App,
    gpu: supersilvia::render::Gpu,
    look: NodeId,
    /// What shows the picture as it is, and what shows it through the look.
    before: NodeId,
    after: NodeId,
    files: Vec<PathBuf>,
}

impl Drop for Scene {
    fn drop(&mut self) {
        for file in &self.files {
            std::fs::remove_file(file).ok();
        }
    }
}

impl Scene {
    /// A picture with red across it, past both ends of 0 to 1, and green up it, half clear.
    fn new() -> Self {
        let mut app = App::headless();
        let gpu = gpu::gpu();
        app.attach_gpu_on(gpu.clone());
        let mut add = |slug| {
            let workspace = app.graph().default_workspace();
            let at = egui::Pos2::ZERO;
            app.apply(Command::AddNode {
                slug,
                at,
                workspace,
            })
            .unwrap();
            app.graph().iter().map(|(id, _)| id).max().unwrap()
        };
        let [place, color, look] = ["worldcoordinates", "rgba", "lut"].map(&mut add);
        let [before, after] = ["output", "output"].map(&mut add);
        let mut scene = Self {
            app,
            gpu,
            look,
            before,
            after,
            files: Vec::new(),
        };
        for (from, to) in [
            ((place, "x"), (color, "r")),
            ((place, "y"), (color, "g")),
            ((color, "output"), (look, "input")),
            ((color, "output"), (before, "input")),
            ((look, "output"), (after, "input")),
        ] {
            let (from, to) = (PortRef::new(from.0, from.1), PortRef::new(to.0, to.1));
            scene.app.apply(Command::Connect { from, to }).unwrap();
        }
        scene.set(color, "b", 0.3);
        scene.set(color, "a", 0.5);
        scene
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).unwrap();
    }

    /// Choose a file that holds this.
    fn choose(&mut self, text: &str) {
        let name = format!("ssv-look-{}-{}.cube", std::process::id(), self.look.0);
        let path = std::env::temp_dir().join(format!("{}-{name}", self.files.len()));
        std::fs::write(&path, text).unwrap();
        let value = path.to_str().unwrap().to_owned();
        self.files.push(path);
        self.option(value);
    }

    fn option(&mut self, value: String) {
        self.pick("file", value);
    }

    fn pick(&mut self, key: &'static str, value: String) {
        let node = self.look;
        self.app
            .apply(Command::SetOption { node, key, value })
            .unwrap();
    }

    /// Both pictures, once the look has been read and drawn with.
    fn drawn(&mut self) -> [Vec<[f32; 4]>; 2] {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut settled = 0;
        while settled < 8 {
            assert!(Instant::now() < deadline, "never drawn");
            self.app.publish_plan();
            self.app.tick(1.0 / 60.0);
            let seen = self.app.ticked().is_some_and(|s| {
                let outputs = &s.published().outputs;
                [self.before, self.after]
                    .iter()
                    .all(|id| outputs.contains_key(id))
            });
            let busy = self.app.node_status(self.look).is_some();
            settled = if seen && !busy { settled + 1 } else { 0 };
            std::thread::sleep(Duration::from_millis(1));
        }
        [self.before, self.after].map(|id| {
            let outputs = &self.app.ticked().unwrap().published().outputs;
            let texture = outputs[&id].texture.texture();
            let floats = gpu::floats_of(&self.gpu, texture);
            floats.as_chunks::<4>().0.to_vec()
        })
    }

    /// Hold what is drawn to what `of` makes of each color, straight, at `amount`.
    fn is(&mut self, amount: f32, of: impl Fn([f32; 3]) -> [f32; 3]) {
        let [before, after] = self.drawn();
        assert_eq!(before.len(), after.len());
        for (from, to) in before.iter().zip(&after).step_by(97) {
            let [r, g, b, a] = *from;
            let look = of([r / a, g / a, b / a]);
            let want: [f32; 4] = std::array::from_fn(|c| {
                let whole = look.get(c).map_or(a, |v| v * a);
                from[c] + (whole - from[c]) * amount
            });
            let off = (0..4).map(|c| (to[c] - want[c]).abs()).fold(0.0, f32::max);
            assert!(off < 0.006, "{from:?} is {to:?} and not {want:?}");
        }
    }
}

/// A table of numbers with no pattern in it, so an entry read from another's place shows.
fn noisy(head: &str, count: usize) -> String {
    let number = |i: usize| (i * i * 31 % 997) as f32 / 996.0;
    let row = |i| [0, 1, 2].map(|c| number(i * 3 + c).to_string()).join(" ");
    let rows: Vec<String> = (0..count).map(row).collect();
    format!("{head}{}\n", rows.join("\n"))
}

/// A cube and curves look on the GPU as `Table::look` says, on a picture that is half clear and
/// goes past both ends of the table's range.
#[test]
fn a_look_is_drawn_as_its_table_says() {
    let mut scene = Scene::new();
    for text in [
        noisy("LUT_3D_SIZE 5\n", 125),
        noisy(
            "LUT_3D_SIZE 2\nDOMAIN_MIN -1 0 0.1\nDOMAIN_MAX 1.5 0.5 0.4\n",
            8,
        ),
        noisy("LUT_1D_SIZE 6\n", 6),
    ] {
        let table = Table::parse(&text).unwrap();
        scene.choose(&text);
        scene.is(1.0, |color| table.look(color));
    }
    // Curves longer than one row of the sheet.
    let gentle: Vec<String> = (0..3000)
        .map(|i| i as f32 / 2999.0)
        .map(|v| format!("{} {} {}", v * v, 1.0 - v, v))
        .collect();
    let text = format!("LUT_1D_SIZE 3000\n{}", gentle.join("\n"));
    let table = Table::parse(&text).unwrap();
    scene.choose(&text);
    scene.is(1.0, |color| table.look(color));

    let look = scene.look;
    scene.set(look, "amount", 0.25);
    scene.is(0.25, |color| table.look(color));
    scene.set(look, "amount", 0.0);
    let [before, after] = scene.drawn();
    let same = before == after;
    assert!(same, "none of it is the picture as it was");
}

/// Each look that comes with supersilvia is drawn as it says it is, and a node starts with the
/// first of them.
#[test]
fn a_look_of_ours_is_drawn_as_it_says() {
    let mut scene = Scene::new();
    scene.is(1.0, |color| READY[0].color(color));
    for look in READY {
        scene.pick("look", look.key.to_owned());
        scene.is(1.0, |color| look.color(color));
    }
    // A file is the look once it is chosen, whatever the look was, and stays by one that is chosen
    // after it.
    scene.choose("LUT_1D_SIZE 2\n1 1 1\n0 0 0\n");
    scene.is(1.0, |color| color.map(|v| 1.0 - v.clamp(0.0, 1.0)));
    scene.pick("look", "cool".to_owned());
    scene.is(1.0, |color| READY[1].color(color));
    let file = scene.files[0].to_str().unwrap().to_owned();
    scene.option(file);
    scene.is(1.0, |color| color.map(|v| 1.0 - v.clamp(0.0, 1.0)));
}

/// With no file, and with one that is no look, the picture is as it was, and the second is said.
#[test]
fn without_a_look_the_picture_is_as_it_was() {
    let mut scene = Scene::new();
    let untouched = |scene: &mut Scene, why: &str| {
        let [before, after] = scene.drawn();
        let same = before == after;
        assert!(same, "{why}");
    };
    scene.pick("look", "file".to_owned());
    untouched(&mut scene, "no file");
    scene.choose("LUT_1D_SIZE 2\n1 1 1\n0 0 0\n");
    scene.is(1.0, |color| color.map(|v| 1.0 - v.clamp(0.0, 1.0)));

    scene.choose("LUT_1D_SIZE 2\n1 1 1\n0 0\n");
    untouched(&mut scene, "a bad file");
    let said = scene.app.problems();
    let of_it = said.iter().find(|p| p.go == Some(scene.look));
    let text = &of_it.expect("it says so").text;
    assert!(text.contains("line 3: 2 numbers"), "{text}");

    scene.option(String::new());
    untouched(&mut scene, "the file taken away");
    assert!(scene.app.problems().is_empty());
    scene.option("assets/gone.cube".to_owned());
    untouched(&mut scene, "a file that is not there");
    assert!(!scene.app.problems().is_empty());
}
