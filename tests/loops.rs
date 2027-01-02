// SPDX-License-Identifier: AGPL-3.0-or-later

//! Find Loops, the window over a Tape. What it hears is measured beside `audio::song`.

mod common;
#[path = "common/window.rs"]
mod window;

use eframe::egui::{Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use std::time::Duration;
use supersilvia::graph::NodeId;
use supersilvia::nodes::sound::tape::{DEF, END, FILE, MODE, START};
use supersilvia::{App, Command};

/// Sixteen bars of a bass drum and a click, two seconds to a bar, as a file.
fn drums(name: &str) -> std::path::PathBuf {
    let samples: Vec<f32> = (0..48_000 * 32)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            let (n, on) = ((t * 2.0) as usize, t % 0.5);
            // The first of each bar is deeper.
            let hz = [45.0, 90.0, 60.0, 90.0][n % 4];
            0.8 * (std::f32::consts::TAU * hz * on).sin() * (-10.0 * on).exp()
        })
        .collect();
    let path = std::env::temp_dir().join(format!("{name}-{}.wav", std::process::id()));
    supersilvia::audio::taking::write_all(&path, &samples).unwrap();
    path
}

fn tape<'a>(file: &str) -> (Harness<'a, App>, NodeId) {
    let mut h = window::open(vec2(1400.0, 900.0));
    let workspace = h.state().graph().default_workspace();
    let app = h.state_mut();
    app.apply(Command::AddNode {
        slug: DEF.slug,
        at: Pos2::new(20.0, 20.0),
        workspace,
    })
    .unwrap();
    let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
    app.apply(Command::SetOption {
        node,
        key: FILE,
        value: file.to_owned(),
    })
    .unwrap();
    app.end_gesture();
    h.run_steps(3);
    (h, node)
}

/// Frames until there is a widget of this name.
fn wait(h: &mut Harness<'_, App>, name: &str) {
    for _ in 0..600 {
        h.step();
        if h.query_by_label(name).is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("no {name}");
}

fn click(h: &mut Harness<'_, App>, name: &str) {
    h.get_by_label(name).click();
    h.run_steps(3);
}

/// A row is the Tape's own two ends, one step of undo, and is marked for as long as the Tape plays it.
#[test]
fn a_loop_is_the_tapes_own_ends() {
    let file = drums("supersilvia-loops");
    let (mut h, node) = tape(&file.to_string_lossy());
    let button = format!("tape{node}.loops");
    wait(&mut h, &button);
    click(&mut h, &button);
    wait(&mut h, "loops.row1");
    let now = |h: &Harness<'_, App>| {
        let node = h.state().graph().get(node).unwrap();
        let ends = [node.number(START), node.number(END)];
        (ends, node.option(MODE).to_owned())
    };
    let (was, steps) = (now(&h), h.state().undo_len());
    assert_eq!(was, ([0.0, 1.0], "once".to_owned()));
    click(&mut h, "loops.row1");
    let (ends, mode) = now(&h);
    // Four bars of the sixteen.
    assert!((ends[1] - ends[0] - 0.25).abs() < 1e-4, "{ends:?}");
    assert_eq!((mode.as_str(), h.state().undo_len()), ("loop", steps + 1));

    click(&mut h, "loops.length 2 Bars");
    click(&mut h, "loops.row2");
    let ends = now(&h).0;
    assert!((ends[1] - ends[0] - 0.125).abs() < 1e-4, "{ends:?}");
    h.state_mut().undo();
    h.state_mut().undo();
    h.run_steps(2);
    assert_eq!(now(&h), was);

    // It goes with its node.
    h.state_mut()
        .apply(Command::RemoveNodes(vec![node]))
        .unwrap();
    h.run_steps(2);
    assert!(h.query_by_label("loops.length 2 Bars").is_none());
    std::fs::remove_file(file).unwrap();
}
