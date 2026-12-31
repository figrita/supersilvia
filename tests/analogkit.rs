// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layers 1 and 2: when an Analog Kit's pattern plays, and its face. What each drum sounds like is
//! tested beside it, in `src/nodes/sound/analogkit/tests.rs`.

#[path = "common/mod.rs"]
mod common;
#[path = "common/window.rs"]
mod window;

use common::{add_on, connect};
use eframe::egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use std::sync::{Mutex, MutexGuard, PoisonError};
use supersilvia::audio::Monitor;
use supersilvia::audio::monitor::Listening;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value};
use supersilvia::nodes::sound::analogkit::{ACCENT, KEYS, LANES, LEVEL, PATTERN, STEPS, patterns};
use supersilvia::{App, Command};

/// Whatever plays is heard by every file that listens, so one test at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A tick that is a whole number of samples to the bit, 750, so that the clock is on one at each.
const FRAME: f64 = 1.0 / 64.0;

struct Show {
    app: App,
    node: NodeId,
    tape: Listening,
    now: f64,
}

/// When, in samples, what, and whether it goes down.
type Heard = (i64, &'static str, bool);

impl Show {
    /// One on the speakers with these lanes lit, the first the accents and the next the bass drum.
    fn of(lanes: &[&str]) -> Self {
        let mut app = App::headless();
        let on = app.graph().default_workspace();
        let (node, end) = (
            add_on(&mut app, "analogkit", on),
            add_on(&mut app, "soundout", on),
        );
        connect(&mut app, (node, "sound"), (end, "left"));
        let lit = |lane: usize, step: usize| {
            lanes
                .get(lane)
                .is_some_and(|l| l.as_bytes().get(step) == Some(&b'x'))
        };
        let value = Value::grid(LANES, STEPS, lit);
        let key = PATTERN;
        app.apply(Command::SetValue { node, key, value }).unwrap();
        let tape = Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0));
        let now = 0.0;
        Self {
            app,
            node,
            tape,
            now,
        }
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        self.app
            .apply(Command::SetControl { node, key, value })
            .unwrap();
    }

    /// Everything the node's own inputs were played over the next ticks, and the left side.
    fn play(&mut self, ticks: u32) -> (Vec<Heard>, Vec<f32>) {
        let mut heard = Vec::new();
        let keys: Vec<_> = [ACCENT]
            .into_iter()
            .chain(KEYS.iter().map(|k| k.play))
            .collect();
        for _ in 0..ticks {
            self.app.tick(FRAME as f32);
            for key in &keys {
                for event in self.app.edges(PortRef::new(self.node, key)) {
                    let at = (self.now + f64::from(event.at)) * 48_000.0;
                    heard.push((at.floor() as i64, *key, event.is_down()));
                }
            }
            self.now += FRAME;
        }
        let sound = self.tape.take(self.now);
        (heard, sound.iter().map(|s| s[0]).collect())
    }
}

/// The step a clock begins on is found by its second tick, as a Step Sequencer finds it. A render, which
/// stands on it first, has it on its first sample.
const FIRST: i64 = 750;

fn downs(heard: &[Heard], key: &str) -> Vec<i64> {
    let its = heard.iter().filter(|(_, k, down)| *k == key && *down);
    its.map(|(at, ..)| *at).collect()
}

/// The samples at which something begins after silence.
fn begins(sound: &[f32]) -> Vec<i64> {
    let quiet = |i: usize| sound[i.saturating_sub(200)..i].iter().all(|v| *v == 0.0);
    let all = (0..sound.len()).filter(|i| sound[*i] != 0.0 && quiet(*i));
    all.map(|i| i as i64).collect()
}

/// A new one plays, as its first pattern has it, round and round from its first beat.
#[test]
fn a_new_one_plays() {
    let _alone = alone();
    let mut app = App::headless();
    let on = app.graph().default_workspace();
    let node = add_on(&mut app, "analogkit", on);
    let cells = app.graph().get(node).unwrap().values.get(PATTERN);
    assert_eq!(patterns::named(cells), Some(0));
    let end = add_on(&mut app, "soundout", on);
    connect(&mut app, (node, "sound"), (end, "left"));
    let tape = Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0));
    let mut show = Show {
        app,
        node,
        tape,
        now: 0.0,
    };
    let (heard, sound) = show.play(255);
    let beats = (1..8).map(|i| i * 24_000);
    let beats: Vec<i64> = [FIRST].into_iter().chain(beats).collect();
    assert_eq!(downs(&heard, "bass"), beats);
    assert_eq!(downs(&heard, "clap"), [24_000, 72_000, 120_000, 168_000]);
    let top = sound.iter().fold(0f32, |top, v| top.max(v.abs()));
    assert!((0.15..1.0).contains(&top), "{top}");
}

/// Every step is heard from its own sample, a sixteenth of two seconds after the one before, though no
/// tick begins on it.
#[test]
fn a_step_is_on_its_sample() {
    let _alone = alone();
    // One is over before the next of them.
    let mut lanes = [""; LANES];
    lanes[1 + 8] = "x..xx..x.x..x..x";
    let mut show = Show::of(&lanes);
    let steps = [0, 3, 4, 7, 9, 12, 15, 16, 19, 20];
    let want: Vec<i64> = steps.iter().map(|step| (step * 6000).max(FIRST)).collect();
    let (heard, sound) = show.play(165);
    assert_eq!(downs(&heard, "rim"), want);
    assert_eq!(begins(&sound), want);
}

/// Swing puts every second step later, and Speed all of them.
#[test]
fn swing_and_speed() {
    let _alone = alone();
    let mut lanes = [""; LANES];
    lanes[1 + 9] = "xxxx............";
    let mut show = Show::of(&lanes);
    let node = show.node;
    show.set(node, "swing", 60.0);
    let (heard, _) = show.play(64);
    assert_eq!(downs(&heard, "claves"), [FIRST, 7200, 12_000, 19_200]);
    let mut show = Show::of(&lanes);
    let node = show.node;
    show.set(node, "speed", 2.0);
    let (heard, _) = show.play(80);
    let want = [FIRST, 3000, 6000, 9000, 48_000, 51_000, 54_000, 57_000];
    assert_eq!(downs(&heard, "claves"), want);
}

/// It plays with a Step Sequencer on the same clock, to the sample, and sounds as one that is
/// played by it.
#[test]
fn it_is_with_a_step_sequencer() {
    let _alone = alone();
    let mut own = Show::of(&["", "x..x...x..x.x..."]);
    let (_, by_itself) = own.play(138);
    drop(own);
    let mut show = Show::of(&[]);
    let on = show.app.graph().default_workspace();
    let steps = add_on(&mut show.app, "stepsequencer", on);
    let value = Value::Cells(["x..x...x..x.x...", "", "", ""].map(str::to_owned).to_vec());
    let set = Command::SetValue {
        node: steps,
        key: "pattern",
        value,
    };
    show.app.apply(set).unwrap();
    show.set(steps, "speed", 1.0);
    let node = show.node;
    connect(&mut show.app, (steps, "lane1"), (node, "bass"));
    let (_, played) = show.play(138);
    let most = |sound: &[f32]| sound.iter().fold(0f32, |top, v| top.max(v.abs()));
    assert!(most(&played) > 0.1);
    let apart: Vec<f32> = played.iter().zip(&by_itself).map(|(a, b)| a - b).collect();
    // The Step Sequencer's own moments may be a sample early.
    assert!(most(&apart) < 0.1 * most(&played), "{}", most(&apart));
}

/// On a clock that runs back the steps are played as they are come to, last first.
#[test]
fn it_plays_backwards() {
    let _alone = alone();
    let mut show = Show::of(&["", "x...x..........."]);
    show.play(70);
    let node = show.node;
    show.set(node, "speed", -1.0);
    let (heard, _) = show.play(128);
    // Two steps that are four apart are a beat apart, the later one first.
    let when = downs(&heard, "bass");
    assert_eq!(when.len(), 2, "{when:?}");
    assert!((when[1] - when[0]).abs_diff(24_000) <= 1, "{when:?}");
}

/// A lit accent is on its own step alone: Accent goes down with it and is let go of at the next,
/// unless a hand has it. And what is hit with it is louder.
#[test]
fn an_accent_is_on_its_step() {
    let _alone = alone();
    let mut show = Show::of(&["x.......", "x.......x......."]);
    let (heard, sound) = show.play(127);
    let accents: Vec<_> = heard.iter().filter(|(_, key, _)| *key == ACCENT).collect();
    assert_eq!(
        accents,
        [&(FIRST, ACCENT, true), &(6000, ACCENT, false)],
        "{accents:?}"
    );
    let top = |part: &[f32]| part.iter().fold(0f32, |top, v| top.max(v.abs()));
    let (hard, plain) = (top(&sound[..40_000]), top(&sound[48_000..88_000]));
    // Half of the way from 3.5 volts to 10.
    assert!((hard / plain - 1.93).abs() < 0.1, "{hard} {plain}");
    let node = show.node;
    show.app.press(PortRef::new(node, ACCENT), true);
    let (heard, sound) = show.play(128);
    assert!(heard.iter().all(|(_, key, down)| *key != ACCENT || *down));
    let (hard, held) = (top(&sound[..40_000]), top(&sound[48_000..88_000]));
    assert!((hard / held - 1.0).abs() < 0.1, "{hard} {held}");
}

/// Its pattern turned off, only what is cabled in and a hand plays it.
#[test]
fn off_it_waits_for_a_cable() {
    let _alone = alone();
    let mut show = Show::of(&["", "xxxxxxxxxxxxxxxx"]);
    let set = Command::SetOption {
        node: show.node,
        key: "plays",
        value: "off".to_owned(),
    };
    show.app.apply(set).unwrap();
    let (heard, sound) = show.play(60);
    assert!(heard.is_empty() && sound.iter().all(|v| *v == 0.0));
    let snare = PortRef::new(show.node, "snare");
    show.app.press(snare, true);
    assert!(show.play(5).1.iter().any(|v| v.abs() > 0.05));
    assert!(show.app.snapshot().pads[&show.node][1].lit > 0.3);
}

fn face<'a>() -> (Harness<'a, App>, NodeId) {
    let mut h = window::open(vec2(1500.0, 860.0));
    let on = h.state().graph().default_workspace();
    let app = h.state_mut();
    app.apply(Command::AddNode {
        slug: "analogkit",
        at: Pos2::new(40.0, 30.0),
        workspace: on,
    })
    .unwrap();
    app.end_gesture();
    let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
    h.run_steps(3);
    (h, node)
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
    h.step();
}

fn pattern(h: &Harness<'_, App>, node: NodeId) -> Value {
    let node = h.state().graph().get(node).unwrap();
    node.values.get(PATTERN).unwrap().clone()
}

/// A cell is turned over by a click, one step of undo; a pattern is picked from the list and by the
/// arrows; and Clear puts all of it out.
#[test]
fn a_hand_writes_the_pattern() {
    let _alone = alone();
    let (mut h, node) = face();
    let name = |part: &str| format!("analogkit{node}.{part}");
    let steps = h.state().undo_len();
    assert!(!pattern(&h, node).lit(2, 6));
    click(&mut h, &name("snare.step7"));
    assert!(pattern(&h, node).lit(2, 6));
    assert_eq!(patterns::named(Some(&pattern(&h, node))), None);
    assert_eq!(h.state().undo_len(), steps + 1);
    h.state_mut().undo();
    h.run_steps(2);
    assert_eq!(patterns::named(Some(&pattern(&h, node))), Some(0));
    click(&mut h, &name("accent.step3"));
    assert!(pattern(&h, node).lit(0, 2));

    click(&mut h, &name("preset"));
    assert!(h.query_by_label_contains(&name("snare.step7")).is_none());
    click(&mut h, &name("preset.congas"));
    h.run_steps(2);
    assert_eq!(patterns::named(Some(&pattern(&h, node))), Some(4));
    click(&mut h, &name("nextPreset"));
    assert_eq!(patterns::named(Some(&pattern(&h, node))), Some(5));
    click(&mut h, &name("clear"));
    let empty = pattern(&h, node);
    assert!((0..LANES).all(|lane| (0..STEPS).all(|step| !empty.lit(lane, step))));
}

/// A press on a drum's name picks it, whose own numbers are then under the steps, in a node that is as
/// tall for all of them.
#[test]
fn a_name_picks_its_drum() {
    let _alone = alone();
    let (mut h, node) = face();
    let body = |h: &Harness<'_, App>| h.get_by_label(&format!("analogkit{node} body")).rect();
    let was = body(&h);
    for keys in &KEYS {
        click(&mut h, &format!("analogkit{node}.{} pad", keys.play));
        let own = keys.numbers.iter().chain(&keys.tone).chain(&keys.snappy);
        for key in own {
            let name = format!("analogkit{node}.{key}");
            let shown = h.query_by_label_contains(&name);
            assert!(shown.is_some(), "{key}");
        }
        let node = h.state().graph().get(node).unwrap();
        assert!(node.number(keys.numbers[LEVEL]) > 0.0);
        assert_eq!(body(&h), was);
    }
}
