// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Slicer: its face under a hand, and when its steps are heard. What a step is like is measured
//! beside the node.

mod common;
#[path = "common/window.rs"]
mod window;

use common::{add_on, connect};
use eframe::egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use std::sync::{Mutex, MutexGuard, PoisonError};
use supersilvia::audio::Monitor;
use supersilvia::audio::monitor::Listening;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId};
use supersilvia::nodes::sound::slicer::{
    DEF, FILTERS, LEVELS, LONG, PITCHES, PRESETS, STEPS, TIES, preset_of,
};
use supersilvia::{App, Command};

fn face<'a>() -> (Harness<'a, App>, NodeId) {
    let mut h = window::open(vec2(1000.0, 1100.0));
    let workspace = h.state().graph().default_workspace();
    let app = h.state_mut();
    app.apply(Command::AddNode {
        slug: DEF.slug,
        at: Pos2::new(40.0, 30.0),
        workspace,
    })
    .unwrap();
    app.end_gesture();
    let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
    h.run_steps(3);
    (h, node)
}

fn numbers(h: &Harness<'_, App>, node: NodeId, keys: &[&str; STEPS]) -> [f32; STEPS] {
    let node = h.state().graph().get(node).unwrap();
    keys.map(|key| node.number(key))
}

fn button(h: &mut Harness<'_, App>, pos: Pos2, pressed: bool) {
    h.input_mut().events.push(Event::PointerMoved(pos));
    h.input_mut().events.push(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    h.step();
}

fn click(h: &mut Harness<'_, App>, name: &str) {
    let at = h.get_by_label(name).rect().center();
    button(h, at, true);
    button(h, at, false);
    h.run_steps(2);
}

/// One stroke over the steps is a straight line through them all, and one step of undo.
#[test]
fn a_stroke_draws_the_steps() {
    let (mut h, node) = face();
    let was = numbers(&h, node, &LEVELS);
    let steps = h.state().undo_len();
    let lane = |h: &Harness<'_, App>, i: usize| {
        let name = format!("slicer{node}.fader.{}", LEVELS[i]);
        h.get_by_label(&name).rect()
    };
    let (first, last) = (lane(&h, 0), lane(&h, STEPS - 1));
    let from = pos2(first.center().x, first.max.y - 1.0);
    let to = pos2(last.center().x, last.min.y + 1.0);
    button(&mut h, from, true);
    h.input_mut().events.push(Event::PointerMoved(to));
    h.step();
    button(&mut h, to, false);
    h.run_steps(2);
    let got = numbers(&h, node, &LEVELS);
    assert_eq!((got[0], got[STEPS - 1]), (0.0, 1.0));
    assert!(got.is_sorted(), "{got:?}");
    assert_eq!(h.state().undo_len(), steps + 1);
    h.state_mut().undo();
    assert_eq!(numbers(&h, node, &LEVELS), was);
}

/// A stroke over the pitches writes whole semitones, and leaves the steps and the filters as they are.
#[test]
fn a_stroke_draws_the_pitches() {
    let (mut h, node) = face();
    let was = (numbers(&h, node, &LEVELS), numbers(&h, node, &FILTERS));
    let steps = h.state().undo_len();
    let lane = |h: &Harness<'_, App>, i: usize| {
        let name = format!("slicer{node}.fader.{}", PITCHES[i]);
        h.get_by_label(&name).rect()
    };
    let (first, last) = (lane(&h, 0), lane(&h, STEPS - 1));
    button(&mut h, pos2(first.center().x, first.max.y - 1.0), true);
    let to = pos2(last.center().x, last.min.y + 1.0);
    h.input_mut().events.push(Event::PointerMoved(to));
    h.step();
    button(&mut h, to, false);
    h.run_steps(2);
    let got = numbers(&h, node, &PITCHES);
    assert_eq!((got[0], got[STEPS - 1]), (-12.0, 12.0));
    assert!(
        got.iter().all(|v| v.fract() == 0.0) && got.is_sorted(),
        "{got:?}"
    );
    assert_eq!(
        (numbers(&h, node, &LEVELS), numbers(&h, node, &FILTERS)),
        was
    );
    assert_eq!(h.state().undo_len(), steps + 1);
}

/// A tie, a preset and a roll are each one step of undo.
#[test]
fn its_buttons_are_each_one_step_of_undo() {
    let (mut h, node) = face();
    let steps = h.state().undo_len();
    click(&mut h, &format!("slicer{node}.{}", TIES[2]));
    assert_eq!(numbers(&h, node, &TIES)[2], 1.0);
    click(&mut h, &format!("slicer{node}.nextPreset"));
    let preset = |h: &Harness<'_, App>| preset_of(h.state().graph().get(node).unwrap());
    assert_eq!(preset(&h), Some(0));
    assert_eq!(numbers(&h, node, &TIES), [0.0; STEPS]);
    let was = numbers(&h, node, &LEVELS);
    click(&mut h, &format!("slicer{node}.roll"));
    assert_ne!(numbers(&h, node, &LEVELS), was);
    assert_eq!(h.state().undo_len(), steps + 3);
}

/// A steady 1 through one into a Sound Out, with what is heard of it.
struct Show {
    app: App,
    tape: Listening,
    now: f64,
    slicer: NodeId,
    _alone: MutexGuard<'static, ()>,
}

impl Show {
    fn new(out: &'static str) -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut app = App::headless();
        let on = app.graph().default_workspace();
        let slicer = add_on(&mut app, DEF.slug, on);
        let end = add_on(&mut app, "soundout", on);
        connect(&mut app, (slicer, out), (end, "left"));
        let mut show = Self {
            app,
            tape: Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0)),
            now: 0.0,
            slicer,
            _alone: alone,
        };
        // Eighths of a bar, every second of them open.
        show.set(LONG, 4.0);
        for (i, key) in LEVELS.into_iter().enumerate() {
            show.set(key, f32::from(u8::from(i % 4 == 2)));
        }
        show
    }

    fn set(&mut self, key: &'static str, value: f32) {
        let (node, value) = (self.slicer, ControlValue::Float(value));
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).unwrap();
    }

    fn hear(&mut self, seconds: f64) -> Vec<f32> {
        for _ in 0..(seconds * 60.0).round() as usize {
            self.app.push_inputs();
            self.app.publish_plan();
            self.app.tick(1.0 / 60.0);
            self.now += 1.0 / 60.0;
        }
        self.tape.take(self.now).iter().map(|s| s[0]).collect()
    }
}

/// Where it opens, in samples.
fn opens(sound: &[f32], most: f32) -> Vec<usize> {
    let up = |w: &[f32]| w[0] < most / 2.0 && w[1] >= most / 2.0;
    let found = sound.windows(2).enumerate().filter(|(_, w)| up(w));
    found.map(|(i, _)| i).collect()
}

/// **A step opens on its own sample**, and not on a frame's, whatever the ticks.
#[test]
fn its_steps_are_heard_on_time() {
    let mut show = Show::new("envelope");
    let sound = show.hear(4.0);
    let most = sound.iter().copied().fold(0.0, f32::max);
    assert!(most > 0.1, "{most}");
    let is = opens(&sound, most);
    // Every half second from a quarter of one, later by half the edge.
    let want: Vec<usize> = (0..8).map(|i| 12_000 + i * 24_000).collect();
    assert_eq!(is.len(), want.len(), "{is:?}");
    for (is, want) in is.iter().zip(&want) {
        assert!(
            (0..150).contains(&(*is as i64 - *want as i64)),
            "{is} for {want}"
        );
    }
}

/// The same twice, to the sample, as a render needs.
#[test]
fn it_plays_the_same_every_time() {
    let play = || Show::new("envelope").hear(2.0);
    assert_eq!(play(), play());
}

/// A Speed of 0 stands still and leaves it as open as it is, and nothing comes of no sound.
#[test]
fn it_stands_where_it_is() {
    let mut show = Show::new("envelope");
    show.hear(0.3);
    show.set("speed", 0.0);
    show.hear(0.1);
    let sound = show.hear(0.5);
    assert!(sound.iter().all(|v| (v - sound[0]).abs() < 1e-6));
    drop(show);
    let silent = Show::new("sound").hear(0.5);
    assert!(silent.iter().all(|v| *v == 0.0));
}

/// Every preset has a name of its own.
#[test]
fn the_presets_differ() {
    for (i, (key, name)) in PRESETS.iter().enumerate() {
        let others = PRESETS[..i].iter();
        assert!(others.clone().all(|(k, n)| k != key && n != name));
    }
}
