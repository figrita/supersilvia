// SPDX-License-Identifier: AGPL-3.0-or-later

//! Color Adjust on a picture, through the whole app and a real GPU: what every one of its numbers
//! keeps to.

#[path = "common/gpu.rs"]
mod gpu;

use eframe::egui;
use std::time::{Duration, Instant};
use supersilvia::graph::{ControlValue, NodeId, PortRef};
use supersilvia::{App, Command};

const LIGHT: [&str; 5] = ["contrast", "highlights", "shadows", "whites", "blacks"];

struct Scene {
    app: App,
    gpu: supersilvia::render::Gpu,
    adjust: NodeId,
    before: NodeId,
    after: NodeId,
}

/// One pixel as it was and as it is, its own channels.
type Pixel = ([f32; 3], [f32; 3]);

impl Scene {
    /// A picture that goes across from under black to past white: in each of the channels named,
    /// and in none but `held` of the others.
    fn new(across: &[&'static str], up: &[&'static str], held: f32) -> Self {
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
        let [place, color, adjust] = ["worldcoordinates", "rgba", "coloradjust"].map(&mut add);
        let [before, after] = ["output", "output"].map(&mut add);
        let mut scene = Self {
            app,
            gpu,
            adjust,
            before,
            after,
        };
        for (from, channels) in [("x", across), ("y", up)] {
            for channel in channels {
                scene.wire((place, from), (color, channel));
            }
        }
        scene.wire((color, "output"), (before, "input"));
        scene.wire((color, "output"), (adjust, "input"));
        scene.wire((adjust, "output"), (after, "input"));
        for channel in ["r", "g", "b"] {
            scene.set(color, channel, held);
        }
        scene.set(color, "a", 0.5);
        for node in [before, after] {
            let (key, value) = ("resolution", "640x360".to_owned());
            let small = Command::SetOption { node, key, value };
            scene.app.apply(small).unwrap();
        }
        scene
    }

    fn wire(&mut self, from: (NodeId, &'static str), to: (NodeId, &'static str)) {
        let (from, to) = (PortRef::new(from.0, from.1), PortRef::new(to.0, to.1));
        self.app.apply(Command::Connect { from, to }).unwrap();
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).unwrap();
    }

    /// The picture with these set and all else at 0.
    fn at(&mut self, settings: &[(&'static str, f32)]) -> Vec<Vec<Pixel>> {
        let def = supersilvia::nodes::find("coloradjust").unwrap();
        for input in def.inputs.iter().skip(1) {
            let set = settings.iter().find(|(key, _)| *key == input.key);
            self.set(self.adjust, input.key, set.map_or(0.0, |s| s.1));
        }
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut settled = 0;
        while settled < 4 {
            assert!(Instant::now() < deadline, "never drawn");
            self.app.publish_plan();
            self.app.tick(1.0 / 60.0);
            let seen = self.app.ticked().is_some_and(|s| {
                let outputs = &s.published().outputs;
                let mut both = [self.before, self.after].into_iter();
                both.all(|id| outputs.contains_key(&id))
            });
            settled = if seen { settled + 1 } else { 0 };
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut wide = 0;
        let [before, after] = [self.before, self.after].map(|id| {
            let outputs = &self.app.ticked().unwrap().published().outputs;
            let texture = outputs[&id].texture.texture();
            wide = texture.width() as usize;
            let floats = gpu::floats_of(&self.gpu, texture);
            let own = floats.as_chunks::<4>().0.iter();
            own.map(|&[r, g, b, a]| {
                assert!((a - 0.5).abs() < 0.001, "alpha is {a}");
                [r / a, g / a, b / a]
            })
            .collect::<Vec<_>>()
        });
        let both: Vec<Pixel> = before.into_iter().zip(after).collect();
        both.chunks(wide).map(<[Pixel]>::to_vec).collect()
    }
}

/// Settings that push against each other, each number at both of its ends.
fn hard() -> Vec<Vec<(&'static str, f32)>> {
    let mut all = Vec::new();
    for key in LIGHT.into_iter().chain(["saturation", "vibrance"]) {
        all.extend([-1.0, 1.0].map(|v| vec![(key, v)]));
    }
    all.extend([-4.0, 1.0, 4.0].map(|v| vec![("exposure", v)]));
    for signs in 0..32 {
        let sign = |i: usize| if signs >> i & 1 == 0 { -1.0 } else { 1.0 };
        let mut set: Vec<_> = LIGHT
            .into_iter()
            .enumerate()
            .map(|(i, k)| (k, sign(i)))
            .collect();
        set.push(("exposure", sign(4) * 1.5));
        set.push(("vibrance", sign(2)));
        set.push(("saturation", sign(3) * 0.8));
        all.push(set);
    }
    all
}

fn in_range(color: &[f32; 3]) -> bool {
    color.iter().all(|v| (0.0..=1.0).contains(v))
}

/// A new one is the picture as it was, under black and past white too.
#[test]
fn a_new_one_changes_nothing() {
    let mut scene = Scene::new(&["r"], &["g"], 0.3);
    let rows = scene.at(&[]);
    let past = |p: &&Pixel| p.0.iter().any(|v| *v > 1.2);
    assert!(
        rows.iter().flatten().any(|p| past(&p)),
        "some is past white"
    );
    for (was, is) in rows.iter().flatten() {
        let off = (0..3).map(|c| (was[c] - is[c]).abs()).fold(0.0, f32::max);
        assert!(off < 0.002, "{was:?} is {is:?}");
    }
}

/// Whatever the numbers are, a gray ramp rises, stays gray, and stays in 0 to 1 where it was.
#[test]
fn a_gray_ramp_rises_whatever_is_set() {
    let mut scene = Scene::new(&["r", "g", "b"], &[], 0.0);
    for set in hard() {
        let rows = scene.at(&set);
        let row = &rows[rows.len() / 2];
        let mut last = 0.0;
        for (was, is) in row.iter().filter(|p| in_range(&p.0)) {
            let [r, g, b] = *is;
            assert!((r - g).abs().max((r - b).abs()) < 0.003, "{set:?}: {is:?}");
            assert!(r > last - 0.002, "{set:?}: {was:?} is {r} after {last}");
            assert!((-0.001..1.001).contains(&r), "{set:?}: {was:?} is {is:?}");
            last = r.max(last);
        }
    }
}

/// A color's place on the wheel, 0 to 6, and how far it is from gray.
fn hue([r, g, b]: [f32; 3]) -> (f32, f32) {
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let apart = most - least;
    let at = if most == r {
        (g - b) / apart
    } else if most == g {
        (b - r) / apart + 2.0
    } else {
        (r - g) / apart + 4.0
    };
    (at.rem_euclid(6.0), apart)
}

/// The tones, the contrast, the exposure and the color leave every hue where it is, and leave no
/// channel of a color that was in 0 to 1 out of it.
#[test]
fn no_hue_is_bent() {
    for (across, up, held) in [("r", "g", 0.35), ("g", "b", 0.8), ("b", "r", 0.1)] {
        let mut scene = Scene::new(&[across], &[up], held);
        for set in hard() {
            let rows = scene.at(&set);
            let some = rows.iter().step_by(7).flat_map(|r| r.iter().step_by(7));
            for (was, is) in some.filter(|p| in_range(&p.0)) {
                assert!(
                    is.iter().all(|v| (-0.002..1.002).contains(v)),
                    "{set:?}: {was:?} is {is:?}"
                );
                let ((from, much), (to, left)) = (hue(*was), hue(*is));
                let off = (to - from + 3.0).rem_euclid(6.0) - 3.0;
                // What is nearly gray has no hue to a half float.
                let sure = much.min(left) > 0.06;
                assert!(!sure || off.abs() < 0.05, "{set:?}: {was:?} is {is:?}");
            }
        }
    }
}

/// What each number does, in numbers.
#[test]
fn each_does_what_it_says() {
    let mut scene = Scene::new(&["r", "g", "b"], &[], 0.0);
    let mut gray = |set: &[(&'static str, f32)], at: f32| {
        let rows = scene.at(set);
        let row = rows[rows.len() / 2].iter();
        let near = row.min_by(|a, b| (a.0[0] - at).abs().total_cmp(&(b.0[0] - at).abs()));
        near.unwrap().1
    };
    let is = |got: f32, want: f32| assert!((got - want).abs() < 0.006, "{got} and not {want}");
    // A stop is twice the light, which is 2 to the 1/2.2 in the channel, up to where it bends.
    is(
        gray(&[("exposure", 1.0)], 0.3)[0],
        0.3 * 2f32.powf(1.0 / 2.2),
    );
    is(
        gray(&[("exposure", -1.0)], 0.8)[0],
        0.8 * 0.5f32.powf(1.0 / 2.2),
    );
    // White stays white, and what is under it is still apart from it.
    let up = [("exposure", 2.0)];
    is(gray(&up, 1.0)[0], 1.0);
    assert!(gray(&up, 0.9)[0] < 0.985);
    // Each of the tones is the most at its own end, and leaves the other end alone.
    for (key, near, far) in [("shadows", 0.15, 0.95), ("highlights", 0.8, 0.1)] {
        for v in [-1.0, 1.0] {
            let set = [(key, v)];
            assert!((gray(&set, near)[0] - near) * v > 0.03, "{key} {v}");
            is(gray(&set, far)[0], far);
        }
    }
    is(gray(&[("whites", -1.0)], 1.0)[0], 0.8);
    is(gray(&[("blacks", 1.0)], 0.0)[0], 0.13);
    is(gray(&[("blacks", -1.0)], 0.05)[0], 0.0);
    is(gray(&[("contrast", 1.0)], 0.5)[0], 0.5);
    assert!(gray(&[("contrast", 1.0)], 0.7)[0] > 0.73);
    // Warm is red over green over blue, a gray about as light as it was, and a tint is green the
    // other way from Magenta.
    let [r, g, b] = gray(&[("temperature", 1.0)], 0.5);
    assert!(r > g && g > b, "{r} {g} {b}");
    is(0.2126 * r + 0.7152 * g + 0.0722 * b, 0.5);
    let [r, g, b] = gray(&[("tint", 1.0)], 0.5);
    assert!(r > g && b > g, "{r} {g} {b}");
}

/// Vibrance and Saturation, on blues from none to full.
#[test]
fn the_dull_get_the_most_color() {
    // Vibrance gives the most to what has the least, and Saturation at its foot leaves none.
    let mut scene = Scene::new(&["b"], &[], 0.5);
    let mut apart = |set: &[(&'static str, f32)], blue: f32| {
        let rows = scene.at(set);
        let row = rows[rows.len() / 2].iter();
        let near = row.min_by(|a, b| (a.0[2] - blue).abs().total_cmp(&(b.0[2] - blue).abs()));
        hue(near.unwrap().1).1 / near.unwrap().1[2]
    };
    let more = |v: f32, was: f32| v / was;
    let vibrant = [("vibrance", 1.0)];
    let (dull, strong) = (apart(&[], 0.6), apart(&[], 1.0));
    let gains = [
        more(apart(&vibrant, 0.6), dull),
        more(apart(&vibrant, 1.0), strong),
    ];
    assert!(gains[0] > gains[1] + 0.2 && gains[1] > 1.2, "{gains:?}");
    assert!(apart(&[("saturation", -1.0)], 1.0) < 0.004);
}
