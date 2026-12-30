// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: what a Piano Roll plays, and when. Its face is `tests/pianoroll.rs`.

use emath::Pos2;
use supersilvia::graph::{ControlValue, NodeId, PortRef, Value};
use supersilvia::nodes::noterow::{GATE, PITCH, VELOCITY};
use supersilvia::nodes::sound::pianoroll::{
    DEF, HOLD, LENGTH, LOOP, MANY, MODE, ONCE, PLAY, SNIPPET,
};
use supersilvia::timeline::notes::{Note, NoteId, Notes};
use supersilvia::{App, Command, transport};

const FRAME: f32 = 1.0 / 60.0;

/// When, how long and which key, in beats.
type Is = (f64, f64, u8);

fn notes(of: &[Is]) -> Notes {
    let mut notes = Notes::new(String::new());
    let all = of.iter().map(|&(at, long, key)| Note {
        id: NoteId::default(),
        at,
        long,
        key,
        velocity: 0.5,
    });
    notes.put(all.collect());
    notes
}

/// A press or a release of a voice: when, which voice, whether it goes down and the key it is on.
type Heard = (f64, u8, bool, u8);

struct Show {
    app: App,
    now: f64,
}

impl Show {
    fn new() -> Self {
        Self {
            app: App::headless(),
            now: 0.0,
        }
    }

    fn add(&mut self, slug: &'static str) -> NodeId {
        let workspace = self.app.graph().default_workspace();
        self.app
            .apply(Command::AddNode {
                slug,
                at: Pos2::ZERO,
                workspace,
            })
            .unwrap();
        self.app.graph().iter().map(|(id, _)| id).max().unwrap()
    }

    /// A roll of these that is so many beats long.
    fn roll(&mut self, of: &[Is], long: f32, mode: &str) -> NodeId {
        let node = self.add(DEF.slug);
        self.write(node, notes(of));
        self.set(node, LENGTH, long);
        self.choose(node, MODE, mode);
        node
    }

    fn write(&mut self, node: NodeId, notes: Notes) {
        let set = Command::SetValue {
            node,
            key: SNIPPET,
            value: Value::Notes(notes),
        };
        self.app.apply(set).unwrap();
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        let value = ControlValue::Float(value);
        let set = Command::SetControl { node, key, value };
        self.app.apply(set).unwrap();
    }

    fn choose(&mut self, node: NodeId, key: &'static str, value: &str) {
        let value = value.to_owned();
        let set = Command::SetOption { node, key, value };
        self.app.apply(set).unwrap();
    }

    fn cable(&mut self, from: (NodeId, &'static str), to: (NodeId, &'static str)) {
        let (from, to) = (PortRef::new(from.0, from.1), PortRef::new(to.0, to.1));
        self.app.apply(Command::Connect { from, to }).unwrap();
    }

    fn press(&mut self, node: NodeId, down: bool) {
        self.app.press(PortRef::new(node, PLAY), down);
    }

    /// What this node's voices do over the next `seconds`.
    fn hear(&mut self, node: NodeId, seconds: f64) -> Vec<Heard> {
        let mut heard = Vec::new();
        for _ in 0..(seconds / f64::from(FRAME)).round() as usize {
            self.app.tick(FRAME);
            let keys = self.keys(node);
            for event in self.app.edges(PortRef::new(node, GATE)) {
                let voice = event.item.unwrap_or(0);
                let key = keys[usize::from(voice)];
                let at = self.now + f64::from(event.at);
                heard.push((at, voice, event.is_down(), key));
            }
            self.now += f64::from(FRAME);
        }
        heard
    }

    fn keys(&self, node: NodeId) -> Vec<u8> {
        let pitch = &self.app.snapshot().lists[&PortRef::new(node, PITCH)];
        let key = |hz: &f64| (69.0 + 12.0 * (hz / 440.0).log2()).round() as u8;
        pitch.iter().map(key).collect()
    }

    fn down(&self, node: NodeId) -> usize {
        let gates = &self.app.snapshot().lists[&PortRef::new(node, GATE)];
        gates.iter().filter(|gate| **gate > 0.5).count()
    }
}

/// When the presses are, and their keys.
fn downs(heard: &[Heard]) -> Vec<(f64, u8)> {
    let downs = heard.iter().filter(|heard| heard.2);
    downs.map(|(at, _, _, key)| (*at, *key)).collect()
}

fn ups(heard: &[Heard]) -> Vec<(f64, u8)> {
    let ups = heard.iter().filter(|heard| !heard.2);
    ups.map(|(at, _, _, key)| (*at, *key)).collect()
}

#[track_caller]
fn near(have: &[(f64, u8)], want: &[(f64, u8)]) {
    let same = have.len() == want.len();
    let at = |((a, x), (b, y)): (&(f64, u8), &(f64, u8))| (a - b).abs() < 1e-4 && x == y;
    assert!(
        same && have.iter().zip(want).all(at),
        "{have:?}\n is not\n{want:?}"
    );
}

/// **A loop goes round by itself, on its beats.** At a Speed of 1 a beat is half a second, and
/// what is held over its end is let go of there.
#[test]
fn a_loop_goes_round() {
    let mut show = Show::new();
    let node = show.roll(&[(0.0, 0.5, 60), (1.3, 5.0, 64)], 3.0, LOOP);
    let heard = show.hear(node, 3.3);
    let on: Vec<_> = (0..3)
        .flat_map(|lap| [(0.0, 60), (0.65, 64)].map(|(at, key)| (at + 1.5 * f64::from(lap), key)))
        .collect();
    let have = downs(&heard);
    // A clock is on its way by the first tick, and what it stands on is played on the next.
    assert!(have[0].0 <= f64::from(FRAME) + 1e-6 && have[0].1 == 60);
    near(&have[1..], &on[1..5]);
    near(
        &ups(&heard),
        &[(0.25, 60), (1.5, 64), (1.75, 60), (3.0, 64), (3.25, 60)],
    );
    let velocity = &show.app.snapshot().lists[&PortRef::new(node, VELOCITY)];
    assert_eq!(velocity[0], 0.5);
}

/// Rolls of any length and a Step Sequencer on one clock stay together, on a gear's Phase as on its
/// Cycles, and go back to their start with its Reset.
#[test]
fn rolls_and_a_sequencer_on_one_clock_stay_together() {
    for port in ["wrapped", "cycles"] {
        let mut show = Show::new();
        let clock = show.add("mastergear");
        show.set(clock, "length", 1.7);
        let four = show.roll(&[(0.0, 0.2, 60), (1.0, 0.2, 61)], 4.0, LOOP);
        let three = show.roll(&[(0.0, 0.2, 60)], 3.0, LOOP);
        let steps = show.add("stepsequencer");
        let cells = vec!["x...x...........".to_owned()];
        let set = Command::SetValue {
            node: steps,
            key: "pattern",
            value: Value::Cells(cells),
        };
        show.app.apply(set).unwrap();
        for node in [four, three, steps] {
            show.choose(node, "clockMode", "loop");
            show.cable((clock, port), (node, supersilvia::nodes::TIME));
        }
        show.app.transport(transport::Command::Seek(0.0));
        let mut at = [const { Vec::new() }; 3];
        for tick in 0..900 {
            if tick == 500 {
                show.app.press(PortRef::new(clock, "reset"), true);
            }
            show.app.tick(FRAME);
            let ports = [(four, GATE), (three, GATE), (steps, "lane1")];
            for (at, (node, key)) in at.iter_mut().zip(ports) {
                for event in show.app.edges(PortRef::new(node, key)) {
                    if event.is_down() {
                        at.push(f64::from(tick) * f64::from(FRAME) + f64::from(event.at));
                    }
                }
            }
        }
        let [four, three, steps] = at;
        assert!(steps.len() > 14, "{steps:?}");
        assert_eq!(four.len(), steps.len(), "{port}\n{four:?}\n{steps:?}");
        for (a, b) in four.iter().zip(&steps) {
            assert!((a - b).abs() < 1e-4, "{port}: {a} {b}");
        }
        // Three beats against four meet every twelve.
        let met = |at: &&f64| four.iter().any(|b| (*at - b).abs() < 1e-4);
        assert!(three.iter().filter(met).count() >= 4, "{port}: {three:?}");
    }
}

/// **Once plays it to its end from the moment of its trigger**, which is inside a tick, and again
/// from its start where the next comes before that.
#[test]
fn once_plays_from_its_trigger_to_its_end() {
    let mut show = Show::new();
    let node = show.roll(&[(0.0, 0.5, 60), (1.0, 9.0, 64)], 2.0, ONCE);
    assert!(
        show.hear(node, 1.0).is_empty(),
        "nothing until it is played"
    );
    // A beat every 1.37 seconds, which no tick is on.
    let clock = show.add("mastergear");
    show.set(clock, "length", 1.37);
    show.cable((clock, "trigger"), (node, PLAY));
    let mut beats = Vec::new();
    let mut heard = Vec::new();
    for _ in 0..300 {
        let began = show.now;
        heard.extend(show.hear(node, f64::from(FRAME)));
        let edges = show.app.edges(PortRef::new(clock, "trigger"));
        let edges = edges.iter().filter(|e| e.is_down());
        beats.extend(edges.map(|e| began + f64::from(e.at)));
    }
    assert!(beats.len() >= 3, "{beats:?}");
    let on: Vec<_> = beats
        .iter()
        .flat_map(|at| [(*at, 60), (at + 0.5, 64)])
        .collect();
    let have = downs(&heard);
    near(&have, &on[..have.len()]);
    assert!(have.len() + 1 >= on.len());
    let off = ups(&heard);
    near(&off[..2], &[(beats[0] + 0.25, 60), (beats[0] + 1.0, 64)]);

    // Struck again before its end.
    let mut show = Show::new();
    let node = show.roll(&[(0.0, 2.0, 60)], 2.0, ONCE);
    for _ in 0..2 {
        show.press(node, true);
        show.hear(node, 0.1);
        show.press(node, false);
        show.hear(node, 0.2);
        assert_eq!(show.down(node), 1, "letting go of Play leaves it playing");
    }
    assert_eq!(show.hear(node, 1.5).len(), 1);
    assert_eq!(show.down(node), 0);
}

/// Hold goes round while Play is down, by a hand or a cable, and lets go of everything with it.
#[test]
fn hold_plays_while_it_is_held() {
    let mut show = Show::new();
    let node = show.roll(&[(0.0, 1.0, 60), (0.5, 0.5, 67)], 1.0, HOLD);
    assert!(show.hear(node, 0.5).is_empty());
    show.press(node, true);
    let heard = show.hear(node, 1.4);
    assert_eq!(downs(&heard).len(), 6, "{heard:?}");
    assert_eq!(show.down(node), 2);
    show.press(node, false);
    show.hear(node, f64::from(FRAME));
    assert_eq!(show.down(node), 0);
    assert!(show.hear(node, 1.0).is_empty());

    let button = show.add("button");
    show.cable((button, "trigger"), (node, PLAY));
    show.app.press(PortRef::new(button, "press"), true);
    show.hear(node, 0.2);
    assert_eq!(show.down(node), 1);
    // The other hand on it: it goes on until both are off.
    show.press(node, true);
    show.app.press(PortRef::new(button, "press"), false);
    show.hear(node, 0.1);
    assert!(show.down(node) > 0);
    show.press(node, false);
    show.hear(node, 0.1);
    assert_eq!(show.down(node), 0);
    // The cable taken out from under it.
    show.app.press(PortRef::new(button, "press"), true);
    show.hear(node, 0.1);
    assert_eq!(show.down(node), 1);
    let to = PortRef::new(node, PLAY);
    show.app.apply(Command::Disconnect { to }).unwrap();
    show.hear(node, 0.1);
    assert_eq!(show.down(node), 0);

    // Two cables, of which one goes: it is held by the one that is down and not by the one that is up.
    let other = show.add("button");
    for from in [button, other] {
        show.cable((from, "trigger"), (node, PLAY));
    }
    for from in [button, other] {
        show.app.press(PortRef::new(from, "press"), false);
        show.hear(node, 0.1);
        show.app.press(PortRef::new(from, "press"), true);
        show.hear(node, 0.1);
    }
    let cut = |show: &mut Show, from: NodeId| {
        let gone = Command::RemoveNodes(vec![from]);
        show.app.apply(gone).unwrap();
        show.hear(node, 0.1);
    };
    cut(&mut show, button);
    assert!(show.down(node) > 0);
    let idle = show.add("button");
    show.cable((idle, "trigger"), (node, PLAY));
    cut(&mut show, other);
    assert_eq!(show.down(node), 0);
}

/// Play begins a loop again, and a beat that comes as it comes round is not heard twice.
#[test]
fn a_loop_is_begun_again() {
    let mut show = Show::new();
    let node = show.roll(&[(0.0, 0.5, 60)], 4.0, LOOP);
    show.hear(node, 0.7);
    show.press(node, true);
    let heard = show.hear(node, 2.2);
    let at = 42.0 * f64::from(FRAME);
    near(&downs(&heard), &[(at, 60), (at + 2.0, 60)]);

    let mut show = Show::new();
    let node = show.roll(&[(0.0, 0.5, 60)], 1.0, LOOP);
    let clock = show.add("mastergear");
    show.set(clock, "length", 0.5);
    show.choose(node, "clockMode", "loop");
    show.cable((clock, "trigger"), (node, PLAY));
    show.app.transport(transport::Command::Seek(0.0));
    let heard = downs(&show.hear(node, 6.0));
    for two in heard[1..].windows(2) {
        assert!((two[1].0 - two[0].0 - 0.5).abs() < 1e-3, "{heard:?}");
    }
}

/// On a clock that runs backwards each note is held as long, from its end to its start.
#[test]
fn it_plays_backwards() {
    let mut show = Show::new();
    let node = show.roll(&[(0.0, 1.0, 60), (2.0, 0.5, 64)], 4.0, LOOP);
    show.set(node, "speed", -1.0);
    let heard = show.hear(node, 2.2);
    let (on, off) = (downs(&heard), ups(&heard));
    // From the first tick that moves: the note at its start is held where the loop comes round.
    let at = |keys: &[(f64, u8)], key: u8| keys.iter().find(|k| k.1 == key).unwrap().0;
    assert!(
        (at(&off, 64) - at(&on, 64) - 0.25).abs() < 1e-4,
        "{heard:?}"
    );
    let long: Vec<_> = on.iter().filter(|(_, key)| *key == 60).collect();
    assert!((at(&on, 64) - 0.75).abs() < 0.02, "{on:?}");
    assert!(long.iter().any(|(at, _)| (at - 1.5).abs() < 0.02), "{on:?}");
}

/// **No note hangs, whatever is done to it**: a voice goes down and up by turns, and with no clock
/// nothing is held.
#[test]
fn nothing_hangs() {
    let of: Vec<Is> = (0..12)
        .map(|i| {
            (
                f64::from(i) * 0.6,
                0.3 + f64::from(i % 5),
                48 + (i % 7) as u8,
            )
        })
        .collect();
    let mut show = Show::new();
    let node = show.roll(&of, 7.0, LOOP);
    let mut seed = 7u32;
    let mut next = |of: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) % of
    };
    let mut held = [false; 16];
    for _ in 0..1500 {
        match next(24) {
            0 => show.choose(node, MODE, [LOOP, ONCE, HOLD][next(3) as usize]),
            1 => show.set(node, LENGTH, 1.0 + next(9) as f32),
            2 => show.set(node, "speed", next(9) as f32 - 4.0),
            3 => show.set(node, MANY, 1.0 + next(10) as f32),
            4 | 5 => show.press(node, true),
            6 | 7 => show.press(node, false),
            8 => show.write(node, notes(&of[next(12) as usize..])),
            9 => show
                .app
                .transport(transport::Command::Seek(f64::from(next(20)))),
            10 => show.app.transport(transport::Command::Pause),
            11 | 12 => show.app.transport(transport::Command::Play),
            _ => {}
        }
        for (_, voice, is_down, _) in show.hear(node, f64::from(FRAME)) {
            let held = &mut held[usize::from(voice)];
            assert_ne!(*held, is_down, "voice {voice} twice");
            *held = is_down;
        }
        let down = held.iter().filter(|held| **held).count();
        assert_eq!(down, show.down(node));
    }
    show.app.transport(transport::Command::Play);
    show.set(node, "speed", 0.0);
    show.hear(node, 0.2);
    assert_eq!(show.down(node), 0);
}

/// Loops say how long they are, by Length and nothing else; what is played by a trigger comes back
/// when that does.
#[test]
fn it_says_when_it_comes_back() {
    let mut show = Show::new();
    let node = show.roll(&[(0.0, 1.0, 60)], 6.0, LOOP);
    let is = |show: &Show| {
        let node = show.app.graph().get(node).unwrap();
        let timing = DEF.timing.unwrap();
        ((timing.period)(node), (timing.open)(node))
    };
    assert_eq!(is(&show), (Some(1.5), false));
    show.choose(node, MODE, ONCE);
    assert_eq!(is(&show), (None, true));
}

/// A new one has notes on it, all within its length, and is no row of a timeline.
#[test]
fn a_new_one_plays() {
    let mut show = Show::new();
    let node = show.add(DEF.slug);
    let is = show.app.graph().get(node).unwrap();
    let long = f64::from(is.number(LENGTH));
    let has = is.values[SNIPPET].notes().unwrap();
    assert!(has.notes().len() > 8);
    assert!(has.notes().iter().all(|note| note.end() <= long));
    assert_eq!(is.row_name(), None);
    assert!(show.hear(node, 0.5).len() > 2);
}
