// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Computer Bass: its face, and what is heard of the line on it. What it sounds like is measured
//! beside the node.

mod common;
#[path = "common/window.rs"]
mod window;

use common::{add_on, connect};
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use std::sync::{Mutex, MutexGuard, PoisonError};
use supersilvia::audio::Monitor;
use supersilvia::audio::monitor::Listening;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value};
use supersilvia::nodes::noterow::{GATE, PITCH};
use supersilvia::nodes::sound::computerbass::line::{Kind, Line, STEPS};
use supersilvia::nodes::sound::computerbass::{DEF, LINE};
use supersilvia::nodes::sound::pitchsnap::SCALES;
use supersilvia::{App, Command};

fn face<'a>() -> (Harness<'a, App>, NodeId) {
    let mut h = window::open(vec2(1100.0, 900.0));
    let on = h.state().graph().default_workspace();
    let app = h.state_mut();
    app.apply(Command::AddNode {
        slug: DEF.slug,
        at: Pos2::new(40.0, 30.0),
        workspace: on,
    })
    .unwrap();
    app.end_gesture();
    let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
    h.run_steps(3);
    (h, node)
}

fn line(h: &Harness<'_, App>, node: NodeId) -> Line {
    Line::read(h.state().graph().get(node).unwrap().values.get(LINE))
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

/// A roll writes another line in the scale that is chosen, as one step of undo, and nothing of the synth.
#[test]
fn a_roll_is_one_step_of_undo() {
    let (mut h, node) = face();
    let was = h.state().graph().get(node).unwrap().clone();
    let steps = h.state().undo_len();
    let mut before = line(&h, node);
    let minor = SCALES.iter().find(|(name, _)| *name == "minor").unwrap().1;
    for i in 1..=3 {
        click(&mut h, &format!("computerbass{node}.roll"));
        h.run_steps(7);
        let now = line(&h, node);
        assert_ne!(now, before, "{i}");
        assert_eq!(h.state().undo_len(), steps + i);
        for step in now.steps {
            // Its Root is C.
            assert!(minor.contains(&(step.key() % 12)), "{step:?}");
        }
        before = now;
    }
    let is = h.state().graph().get(node).unwrap();
    assert_eq!((&is.controls, &is.options), (&was.controls, &was.options));
    for _ in 0..3 {
        h.state_mut().undo();
    }
    h.run_steps(2);
    assert_eq!(h.state().graph().get(node).unwrap().values, was.values);
}

/// Each switch of a step turns over at a click, one step of undo each; Shift ties a gate.
#[test]
fn a_step_is_switched() {
    let (mut h, node) = face();
    let name = |part: &str| format!("computerbass{node}.step3.{part}");
    let steps = h.state().undo_len();
    let step = |h: &Harness<'_, App>| line(h, node).steps[2];
    assert_eq!(step(&h).kind, Kind::Rest);
    click(&mut h, &name("gate"));
    assert_eq!(step(&h).kind, Kind::Note);
    click(&mut h, &name("up"));
    assert_eq!(step(&h).octave, 1);
    click(&mut h, &name("down"));
    assert_eq!(step(&h).octave, -1);
    click(&mut h, &name("down"));
    assert_eq!(step(&h).octave, 0);
    click(&mut h, &name("accent"));
    click(&mut h, &name("slide"));
    assert!(step(&h).accent && step(&h).slide);
    assert_eq!(h.state().undo_len(), steps + 6);
    h.input_mut()
        .events
        .push(Event::ModifiersChanged(Modifiers::SHIFT));
    click(&mut h, &name("gate"));
    assert_eq!(step(&h).kind, Kind::Tie);
}

/// A drag over the notes puts each step it goes over on the note it had there. It is one step of undo,
/// and `Escape` puts all of it back.
#[test]
fn a_drag_draws_the_notes() {
    let (mut h, node) = face();
    let was = line(&h, node);
    let steps = h.state().undo_len();
    let field = h.get_by_label(&format!("computerbass{node}.notes")).rect();
    let at = |step: usize, note: u8| {
        let x = (step as f32 + 0.5) / STEPS as f32;
        let y = 1.0 - (f32::from(note) + 0.5) / 13.0;
        field.min + field.size() * vec2(x, y)
    };
    button(&mut h, at(1, 0), true);
    // Quicker than a step a frame.
    for (step, note) in [(3, 2), (4, 3), (8, 7)] {
        h.input_mut()
            .events
            .push(Event::PointerMoved(at(step, note)));
        h.step();
    }
    button(&mut h, at(8, 7), false);
    h.run_steps(2);
    let now = line(&h, node);
    for (i, step) in now.steps.iter().enumerate() {
        if (1..=8).contains(&i) {
            assert_eq!((step.note, step.kind), (i as u8 - 1, Kind::Note), "{i}");
        } else {
            assert_eq!(*step, was.steps[i], "{i}");
        }
    }
    assert_eq!(h.state().undo_len(), steps + 1);
    h.state_mut().undo();
    h.run_steps(2);
    assert_eq!(line(&h, node), was);

    button(&mut h, at(1, 12), true);
    h.input_mut().events.push(Event::PointerMoved(at(5, 12)));
    h.step();
    assert_ne!(line(&h, node), was);
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert_eq!(line(&h, node), was);
    h.input_mut().events.push(Event::PointerMoved(at(9, 12)));
    h.step();
    button(&mut h, at(9, 12), false);
    h.run_steps(2);
    assert_eq!(line(&h, node), was, "the rest of the press writes nothing");
}

/// A preset sets the synth and leaves the line, and the node is as tall with its list open.
#[test]
fn a_preset_leaves_the_line() {
    let (mut h, node) = face();
    let name = |part: &str| format!("computerbass{node}.{part}");
    let body = |h: &Harness<'_, App>| h.get_by_label(&name("body").replace('.', " ")).rect();
    let (was, shape, steps) = (line(&h, node), body(&h), h.state().undo_len());
    click(&mut h, &name("preset"));
    assert!(h.query_by_label(&name("roll")).is_none());
    assert_eq!(body(&h), shape);
    click(&mut h, &name("preset.bubble"));
    h.run_steps(2);
    let is = h.state().graph().get(node).unwrap();
    assert_eq!(
        (is.option("preset"), is.option("waveform")),
        ("bubble", "square")
    );
    assert_eq!(h.state().undo_len(), steps + 1);
    assert_eq!((line(&h, node), body(&h)), (was, shape));
}

/// The widest value of every number is clear of the two buttons at its ends.
#[test]
fn every_number_has_room() {
    use egui_kittest::kittest::NodeT as _;
    use supersilvia::nodes::{declared_range, sound::computerbass::NUMBERS};
    use supersilvia::ui::{number::BUTTON_WIDTH, theme};
    let (mut h, node) = face();
    let mut tight = Vec::new();
    for of in NUMBERS {
        for part in [0.0, 0.52, 0.999, 1.0] {
            let range = declared_range(h.state().graph().get(node).unwrap().def, of.key).unwrap();
            let value = ControlValue::Float(range.min + (range.max - range.min) * part);
            let key = of.key;
            let set = Command::SetControl { node, key, value };
            h.state_mut().apply(set).unwrap();
            h.step();
            let name = format!("computerbass{node}.{} ", of.key);
            let cell = h.get_by_label_contains(&name);
            let words = cell.accesskit_node().label().unwrap();
            let shown = words[name.len()..].to_owned();
            let room = cell.rect().width() - 2.0 * BUTTON_WIDTH;
            let font = theme::ui_font(theme::FONT_BASE * 0.9);
            let wide = h.ctx.fonts_mut(|fonts| {
                let words = fonts.layout_no_wrap(shown.clone(), font, eframe::egui::Color32::WHITE);
                words.size().x
            });
            if wide > room {
                tight.push(format!("{}: {shown} is {wide} in {room}", of.key));
            }
        }
    }
    assert!(tight.is_empty(), "{tight:#?}");
}

const RATE: f64 = 48_000.0;
/// A sixteenth of a bar of two seconds, which Speed 1 is.
const STEP: f64 = 0.125;

/// One into a Sound Out, with what is heard of it.
struct Show {
    app: App,
    tape: Listening,
    now: f64,
    bass: NodeId,
    _alone: MutexGuard<'static, ()>,
}

impl Show {
    fn new(rows: [&str; 5]) -> Self {
        static ONE: Mutex<()> = Mutex::new(());
        let alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut app = App::headless();
        let on = app.graph().default_workspace();
        let bass = add_on(&mut app, DEF.slug, on);
        let end = add_on(&mut app, "soundout", on);
        connect(&mut app, (bass, "sound"), (end, "left"));
        let mut show = Self {
            app,
            tape: Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0)),
            now: 0.0,
            bass,
            _alone: alone,
        };
        show.write(rows);
        show
    }

    fn write(&mut self, rows: [&str; 5]) {
        let value = Value::Cells(rows.map(str::to_owned).to_vec());
        let (node, key) = (self.bass, LINE);
        let set = Command::SetValue { node, key, value };
        self.app.apply(set).unwrap();
    }

    fn set(&mut self, key: &'static str, value: f32) {
        let (node, value) = (self.bass, ControlValue::Float(value));
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).unwrap();
    }

    fn tick(&mut self) {
        self.app.push_inputs();
        self.app.publish_plan();
        self.app.tick(1.0 / 60.0);
        self.now += 1.0 / 60.0;
    }

    fn hear(&mut self, seconds: f64) -> Vec<f32> {
        for _ in 0..(seconds * 60.0).round() as usize {
            self.tick();
        }
        self.tape.take(self.now).iter().map(|s| s[0]).collect()
    }

    fn down(&self) -> usize {
        let gates = &self.app.snapshot().lists[&PortRef::new(self.bass, GATE)];
        gates.iter().filter(|down| **down > 0.0).count()
    }
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().map(|v| v.abs()).fold(0.0, f32::max)
}

/// The seconds that something is heard at after a silence of 20 ms.
fn starts(sound: &[f32]) -> Vec<f64> {
    let (mut starts, mut quiet) = (Vec::new(), 960);
    for (i, v) in sound.iter().enumerate() {
        if v.abs() > 2e-4 {
            if quiet >= 960 {
                starts.push(i as f64 / RATE);
            }
            quiet = 0;
        } else {
            quiet += 1;
        }
    }
    starts
}

/// **It plays by itself, each step on its sample**, whatever the ticks: the line of a new node is heard as
/// soon as it is cabled to the speakers.
#[test]
fn its_line_is_heard_on_the_step() {
    let mut show = Show::new(["x.x..x....x..x..", "0000000000000000", "", "", ""]);
    // A quick end, so that there is a silence between two.
    show.set("resonance", 0.0);
    let sound = show.hear(4.0);
    let is = starts(&sound);
    let want: Vec<f64> = [0, 2, 5, 10, 13, 16, 18, 21, 26, 29]
        .map(|step| f64::from(step) * STEP)
        .to_vec();
    assert_eq!(is.len(), want.len(), "{is:?}");
    // Late by the attack, and by where in its turn the wave is. The first is a step that the clock was put
    // in, and has the tick after.
    for (is, want) in is.iter().zip(&want).skip(1) {
        assert!((0.0..0.0015).contains(&(is - want)), "{is} for {want}");
    }
}

/// The same twice, to the sample, as a render needs.
#[test]
fn it_plays_the_same_every_time() {
    let play = || {
        Show::new([
            "xxxxxxxxxxxxxxxx",
            "0370a00370c07a30",
            "",
            ".x..x..x",
            "..x..x..x",
        ])
        .hear(3.0)
    };
    let one = play();
    assert!(peak(&one) > 0.05);
    assert_eq!(one, play());
}

/// A cable into Notes is instead of the line, which rests, and with the cable out again it goes on.
#[test]
fn a_cable_of_notes_is_instead_of_the_line() {
    let mut show = Show::new(["xxxxxxxxxxxxxxxx", "0000000000000000", "", "", ""]);
    let bass = show.bass;
    let own = |show: &Show| show.app.graph().source_of(PortRef::new(bass, PITCH));
    assert_eq!(own(&show), Some(PortRef::new(bass, PITCH)));
    assert!(peak(&show.hear(1.0)) > 0.05);
    let on = show.app.graph().default_workspace();
    let notes = add_on(&mut show.app, "notes", on);
    connect(&mut show.app, (notes, "notes"), (bass, "notes"));
    assert_eq!(own(&show), Some(PortRef::new(notes, PITCH)));
    show.hear(0.6);
    assert_eq!(peak(&show.hear(0.5)), 0.0);
    assert_eq!(show.down(), 0);
    let to = PortRef::new(bass, "notes");
    show.app.apply(Command::Disconnect { to }).unwrap();
    assert!(peak(&show.hear(1.0)) > 0.05);
}

/// Its Notes play another synth, which hears a slide as two notes at once.
#[test]
fn its_notes_play_another_synth() {
    let mut show = Show::new([
        "xx..x...........",
        "0700000000000000",
        "",
        "",
        "x...............",
    ]);
    let on = show.app.graph().default_workspace();
    let synth = add_on(&mut show.app, "polymini", on);
    let end = add_on(&mut show.app, "soundout", on);
    connect(&mut show.app, (show.bass, "played"), (synth, "notes"));
    connect(&mut show.app, (synth, "sound"), (end, "left"));
    show.set("level", 0.0);
    let sound = show.hear(1.0);
    assert!(peak(&sound[4800..40_000]) > 0.02);
}

/// The show's pause lets go of what is down, and so does a line that is cleared.
#[test]
fn nothing_hangs() {
    let held = ["x---------------", "0000000000000000", "", "", ""];
    let mut show = Show::new(held);
    show.hear(0.5);
    assert_eq!(show.down(), 1);
    show.write(["................", "", "", "", ""]);
    show.hear(0.5);
    assert_eq!(show.down(), 0);
    show.write(held);
    show.hear(2.0);
    assert_eq!(show.down(), 1);
    show.app
        .apply(Command::RemoveNodes(vec![show.bass]))
        .unwrap();
    show.hear(0.2);
    assert_eq!(peak(&show.hear(0.5)[4800..]), 0.0);
}
