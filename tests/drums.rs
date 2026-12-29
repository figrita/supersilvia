// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layers 1 and 2: the Drum Sampler in a document and under a hand. What it plays is tested
//! beside it, in `src/nodes/sound/drumsampler/tests.rs`.

#[path = "common/mod.rs"]
mod common;
#[path = "common/media.rs"]
mod media;
#[path = "common/window.rs"]
mod window;

use common::{add_on, connect};
use eframe::egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::audio::Monitor;
use supersilvia::audio::monitor::Listening;
use supersilvia::audio::tape::{Takes, Tape};
use supersilvia::graph::{ControlValue, NodeId, PortRef};
use supersilvia::nodes::cpu::Touch;
use supersilvia::nodes::sound::drumsampler::{KEYS, PITCH, kit};
use supersilvia::{App, Command};
use window::DroppedPath;

/// Whatever plays is heard by every file that listens, so one test at a time.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A project with a node on a Sound Out, and three pads of it filled.
fn drums(app: &mut App) -> NodeId {
    let on = app.graph().default_workspace();
    let (node, end) = (add_on(app, "drumsampler", on), add_on(app, "soundout", on));
    connect(app, (node, "left"), (end, "left"));
    for (pad, keys) in KEYS.iter().enumerate().take(3) {
        let file = app.project().resolve(&format!("assets/{pad}.wav"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let hertz = 300.0 * (pad + 1) as f64;
        let samples = (0..media::RATE).map(|i| media::note(i, hertz, 0.8));
        media::wav(&file, samples);
        app.apply(Command::SetOption {
            node,
            key: keys.file,
            value: format!("assets/{pad}.wav"),
        })
        .unwrap();
    }
    node
}

fn is_ready(app: &App, node: NodeId, pads: usize) -> bool {
    app.snapshot().pads.get(&node).is_some_and(|all| {
        let sounds = all.iter().filter_map(|pad| pad.sample.as_ref());
        sounds.filter(|s| matches!(s.wave, Some(Ok(_)))).count() == pads
    })
}

fn wait(mut done: impl FnMut() -> bool, why: &str) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "{why}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// An app with a file listening to it.
struct Show {
    app: App,
    tape: Listening,
    now: f64,
}

impl Show {
    fn of(app: App) -> Self {
        let tape = Monitor::shared().listen(Tape::new(Takes::Heard, 0.0, 0.0));
        let now = 0.0;
        Self { app, tape, now }
    }

    fn play(&mut self, ticks: u32) -> Vec<f32> {
        for _ in 0..ticks {
            self.app.tick(1.0 / 60.0);
            self.now += 1.0 / 60.0;
        }
        self.tape.take(self.now).iter().map(|s| s[0]).collect()
    }

    fn until_ready(&mut self, node: NodeId, pads: usize) {
        wait(
            || {
                self.play(1);
                is_ready(&self.app, node, pads)
            },
            "the files are read",
        );
        self.play(3);
    }

    fn hit(&mut self, node: NodeId, pad: usize, ticks: u32) -> Vec<f32> {
        let port = PortRef::new(node, KEYS[pad].play);
        self.app.press(port, true);
        let mut sound = self.play(1);
        self.app.press(port, false);
        sound.extend(self.play(ticks - 1));
        sound
    }
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |top, v| top.max(v.abs()))
}

fn number(app: &App, node: NodeId, pad: usize, which: usize) -> f32 {
    let node = app.graph().get(node).unwrap();
    node.number(KEYS[pad].numbers[which])
}

/// A pad's own numbers reach what plays, are a step of undo and are saved; and a copy of the node is
/// a node that plays the same.
#[test]
fn a_kit_is_undone_copied_and_saved() {
    let _alone = alone();
    let root = std::env::temp_dir().join(format!("ssv-drums-{}", std::process::id()));
    std::fs::remove_dir_all(&root).ok();
    let mut app = App::headless();
    app.new_project(root.clone());
    let node = drums(&mut app);
    app.end_gesture();
    let mut show = Show::of(app);
    show.until_ready(node, 3);
    let flat = show.hit(node, 0, 80);
    assert!(peak(&flat) > 0.15, "{}", peak(&flat));
    assert!(peak(&show.play(5)) < 1e-6);

    let steps = show.app.undo_len();
    let key = KEYS[0].numbers[PITCH];
    let value = ControlValue::Float(12.0);
    show.app
        .apply(Command::SetControl { node, key, value })
        .unwrap();
    show.app.end_gesture();
    assert_eq!(show.app.undo_len(), steps + 1);
    let high = show.hit(node, 0, 80);
    let crossings = |sound: &[f32]| {
        let pairs = sound[..9600].windows(2);
        pairs.filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    };
    let (low, high) = (crossings(&flat), crossings(&high));
    assert!(high.abs_diff(low * 2) < 4, "{low} {high}");

    show.app.save_project().unwrap();
    let mut other = App::headless();
    other.open_project(root.clone());
    assert_eq!(number(&other, node, 0, PITCH), 12.0);
    show.app.undo();
    assert_eq!(number(&show.app, node, 0, PITCH), 0.0);

    let nodes = vec![node];
    let offset = emath::Vec2::new(0.0, 900.0);
    show.app
        .apply(Command::Duplicate { nodes, offset })
        .unwrap();
    let copy = show.app.graph().iter().map(|(id, _)| id).max().unwrap();
    assert_eq!(
        show.app.graph().get(copy).unwrap().options,
        show.app.graph().get(node).unwrap().options
    );
    std::fs::remove_dir_all(&root).ok();
}

/// A pad hit for the speakers alone is in no file, sounds each time and is where its line is drawn;
/// one that is cabled is drawn from what the show plays.
#[test]
fn a_pad_says_where_it_is() {
    let _alone = alone();
    let mut app = App::headless();
    let node = drums(&mut app);
    let mut show = Show::of(app);
    show.until_ready(node, 3);
    let place = |show: &Show, pad: usize| show.app.snapshot().pads[&node][pad].place;
    assert_eq!(place(&show, 1), None);
    for _ in 0..2 {
        show.app.touch(
            node,
            Touch::Hit {
                press: KEYS[1].play,
                left: "left",
                right: Some("right"),
            },
        );
        assert!(peak(&show.play(12)) < 1e-9);
        let at = place(&show, 1).expect("it is playing");
        assert!((0.1..0.25).contains(&at), "{at}");
        assert_eq!(place(&show, 0), None);
    }
    show.play(80);
    assert_eq!(place(&show, 1), None, "it ends by itself");
    assert!(peak(&show.hit(node, 2, 30)) > 0.1);
    let at = place(&show, 2).expect("the show plays it");
    assert!((0.4..0.55).contains(&at), "{at}");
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

fn window<'a>() -> (Harness<'a, App>, NodeId) {
    let mut h = window::open(vec2(1100.0, 1100.0));
    let on = h.state().graph().default_workspace();
    let app = h.state_mut();
    app.apply(Command::AddNode {
        slug: "drumsampler",
        at: Pos2::new(60.0, 40.0),
        workspace: on,
    })
    .unwrap();
    app.end_gesture();
    let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
    h.run_steps(3);
    (h, node)
}

/// **The starting kit is one step of undo**, pressing a pad plays it and picks it, the controls
/// under the pads are the picked one's, and the node is as tall whatever is picked.
#[test]
fn a_pad_is_played_and_picked() {
    let _alone = alone();
    let (mut h, node) = window();
    let name = |part: &str| format!("drumsampler{node}.{part}");
    let body = |h: &Harness<'_, App>| h.get_by_label(&format!("drumsampler{node} body")).rect();
    let height = body(&h).height();
    let steps = h.state().undo_len();
    click(&mut h, &name("startingKit"));
    assert_eq!(h.state().undo_len(), steps + 1);
    let files = |h: &Harness<'_, App>| {
        let node = h.state().graph().get(node).unwrap();
        KEYS.iter()
            .filter(|keys| !node.option(keys.file).is_empty())
            .count()
    };
    assert_eq!(files(&h), kit::SOUNDS.len());
    wait(
        || {
            h.step();
            is_ready(h.state(), node, kit::SOUNDS.len())
        },
        "the kit is read",
    );
    assert_eq!(body(&h).height(), height);

    let at = h.get_by_label(&name("pad6 pad")).rect().center();
    button(&mut h, at, true);
    h.step();
    let edges = h.state().is_held(PortRef::new(node, KEYS[5].play));
    assert!(edges, "a hand is on its input");
    button(&mut h, at, false);
    h.run_steps(2);
    assert!(!h.state().is_held(PortRef::new(node, KEYS[5].play)));
    assert!(h.query_by_label_contains(&name("pad6Pitch")).is_some());
    assert!(h.query_by_label_contains(&name("pad1Pitch")).is_none());
    assert_eq!(body(&h).height(), height);

    click(&mut h, &name("pad6Out.b"));
    let out = |h: &Harness<'_, App>| {
        let node = h.state().graph().get(node).unwrap();
        node.option(KEYS[5].out).to_owned()
    };
    assert_eq!(out(&h), "b");
    click(&mut h, &name("pad6Clear"));
    assert_eq!(files(&h), kit::SOUNDS.len() - 1);
    for _ in 0..3 {
        h.state_mut().undo();
    }
    h.run_steps(2);
    assert_eq!((out(&h), files(&h)), ("mix".to_owned(), 0));
}

/// Files let go of over a pad go on it and on those after it, and beside the pads on the empty
/// ones. None of them makes a node.
#[test]
fn files_are_dropped_on_pads() {
    let _alone = alone();
    let (mut h, node) = window();
    let dir = std::env::temp_dir().join(format!("ssv-drums-drop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let made = |name: &str, hertz: f64| -> PathBuf {
        let path = dir.join(name);
        media::wav(&path, (0..4800).map(|i| media::note(i, hertz, 0.4)));
        path
    };
    let files = [
        made("one.wav", 200.0),
        made("two.wav", 300.0),
        made("three.wav", 400.0),
    ];
    let nodes = h.state().graph().len();
    let on = |h: &Harness<'_, App>| {
        let node = h.state().graph().get(node).unwrap();
        KEYS.each_ref().map(|keys| {
            node.option(keys.file)
                .rsplit('/')
                .next()
                .unwrap()
                .to_owned()
        })
    };
    let drop_at = |h: &mut Harness<'_, App>, at: Pos2, files: &[PathBuf]| {
        h.input_mut().events.push(Event::PointerMoved(at));
        h.step();
        h.input_mut().dropped_files = files
            .iter()
            .map(|file| Arc::new(DroppedPath(file.clone())) as _)
            .collect();
        h.step();
        h.input_mut().dropped_files.clear();
        h.run_steps(3);
    };
    let pad = |h: &Harness<'_, App>, n: usize| {
        let name = format!("drumsampler{node}.pad{n} pad");
        h.get_by_label(&name).rect().center()
    };
    let at = pad(&h, 3);
    drop_at(&mut h, at, &files[..2]);
    let now = on(&h);
    assert_eq!(
        [&now[1], &now[2], &now[3], &now[4]],
        ["", "one.wav", "two.wav", ""]
    );
    let title = h
        .get_by_label(&format!("drumsampler{node} body"))
        .rect()
        .center_top();
    drop_at(&mut h, title + vec2(0.0, 12.0), &files);
    let now = on(&h);
    assert_eq!(&now[0], "one.wav");
    assert_eq!(&now[1], "two.wav");
    assert_eq!(&now[4], "three.wav");
    assert_eq!(h.state().graph().len(), nodes);
    std::fs::remove_dir_all(&dir).ok();
}
