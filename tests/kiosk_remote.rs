// SPDX-License-Identifier: AGPL-3.0-or-later

//! Remote control of an installation's show over OSC (`app::kiosk::remote`): what the show does for
//! each address, and that the editor and a show without it do nothing.
//!
//! Packets are handed to the listener as though they had arrived. It is the process's, so each test
//! holds [`one_at_a_time`]. What goes over a socket is `src/osc/mod.rs`'s own tests'.

mod common;
#[path = "common/gpu.rs"]
mod gpu;
#[path = "common/window.rs"]
mod window;

use common::{picture_on, two_tabs};
use eframe::egui;
use egui_kittest::Harness;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::graph::NodeId;
use supersilvia::installation::{Display, Screen, Shows};
use supersilvia::kiosk::Pulse;
use supersilvia::mixer::Channel;
use supersilvia::preferences::{Preferences, Store};
use supersilvia::project::Project;
use supersilvia::render::picture::Shown;
use supersilvia::{App, Command, osc};

fn one_at_a_time() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn padded(text: &str) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    out.resize((out.len() / 4 + 1) * 4, 0);
    out
}

fn number(address: &str, value: f32) {
    let sent = [padded(address), padded(",f"), value.to_be_bytes().to_vec()];
    osc::arrive(&sent.concat());
}

fn words(address: &str, text: &str) {
    osc::arrive(&[padded(address), padded(",s"), padded(text)].concat());
}

/// A project of two workspaces with a picture on each, named Doors and 2. The second's tab is
/// closed, and the first's Output is on both decks with the fade between them.
struct Saved {
    root: PathBuf,
    first: NodeId,
    second: NodeId,
}

fn saved(name: &str, remote: bool) -> Saved {
    let dir = std::env::temp_dir().join(format!("ssv-remote-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.join("friday");
    let (mut app, doors, two) = two_tabs();
    for (id, name) in [(doors, "Doors"), (two, "2")] {
        let name = name.to_string();
        app.apply(Command::RenameWorkspace { id, name }).unwrap();
    }
    let (first, second) = (picture_on(&mut app, doors), picture_on(&mut app, two));
    app.show_on(Channel::A, first);
    app.show_on(Channel::B, first);
    app.set_balance(0.25);
    app.close_workspace(two);
    app.save_project_as(root.clone());
    app.save_project().unwrap();
    // As Project ▸ Run as installation… writes it.
    let path = root.join("project.ssp");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    manifest["installation"] = serde_json::json!({ "remote": remote });
    std::fs::write(&path, manifest.to_string()).unwrap();
    Saved {
        root,
        first,
        second,
    }
}

impl Drop for Saved {
    fn drop(&mut self) {
        std::fs::remove_dir_all(self.root.parent().unwrap()).ok();
    }
}

/// Put the mix on one display, and the second Output, whose tab is closed, on another.
fn on_two_displays(saved: &Saved) -> [Display; 2] {
    let displays = ["HDMI-1", "HDMI-2"].map(|socket| Display {
        socket: socket.to_owned(),
        size: (800, 450),
        ..Display::default()
    });
    let (mut project, graph, _) = Project::open(saved.root.clone()).unwrap();
    let shows = [Shows::Mix, Shows::Output(saved.second)];
    project.installation_mut().screens = (displays.iter().cloned())
        .zip(shows)
        .map(|(display, shows)| Screen { display, shows })
        .collect();
    project.save(&graph).unwrap();
    displays
}

/// The defaults, but for the port, which is one the system says is free.
fn preferences() -> Store {
    let socket = std::net::UdpSocket::bind(("127.0.0.1", 0)).unwrap();
    Store::of(Preferences {
        osc_port: socket.local_addr().unwrap().port(),
        ..Preferences::default()
    })
}

fn show(saved: &Saved, on_gpu: bool) -> Harness<'static, App> {
    let root = saved.root.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(800.0, 450.0))
        .build_eframe(move |cc| {
            let mut app = window::app_on(cc, preferences());
            if on_gpu {
                app.attach_gpu_on(gpu::gpu());
            }
            app.show_as_kiosk(&root, Pulse::default()).unwrap();
            app
        });
    h.run_steps(3);
    h
}

fn holds(app: &App) -> (bool, bool) {
    (app.mixer().blackout, app.mixer().freeze)
}

/// What is on the decks, and the fade.
fn mix(app: &App) -> (Option<NodeId>, Option<NodeId>, f32) {
    let mixer = app.mixer();
    (mixer.a, mixer.b, mixer.balance)
}

#[test]
fn blackout_and_freeze_are_held_until_they_are_let_go() {
    let _one = one_at_a_time();
    let saved = saved("holds", true);
    let before = std::fs::read(saved.root.join("project.ssp")).unwrap();
    let mut h = show(&saved, false);
    assert_eq!(holds(h.state()), (false, false));
    osc::arrive(b"/supersilvia/blackout\0");
    h.step();
    assert_eq!(holds(h.state()), (true, false), "with nothing in it, on");
    number("/supersilvia/freeze", 1.0);
    number("/supersilvia/blackout", 0.0);
    h.step();
    assert_eq!(holds(h.state()), (false, true));
    h.run_steps(5);
    assert_eq!(holds(h.state()), (false, true), "held");
    number("/supersilvia/freeze", 0.0);
    h.step();
    assert_eq!(holds(h.state()), (false, false));
    drop(h);
    let after = std::fs::read(saved.root.join("project.ssp")).unwrap();
    assert_eq!(before, after, "nothing is saved");
}

#[test]
fn a_workspace_is_put_on_the_mix_by_its_name() {
    let _one = one_at_a_time();
    let saved = saved("workspace", true);
    let mut h = show(&saved, false);
    let (first, second) = (Some(saved.first), Some(saved.second));
    assert_eq!(mix(h.state()), (first, first, 0.25), "as saved");
    let long = "é".repeat(5000);
    for nobody in ["Windows", "doors", "", "../Doors", "Doors\n", long.as_str()] {
        words("/supersilvia/workspace", nobody);
        h.step();
        assert_eq!(mix(h.state()), (first, first, 0.25), "{nobody:?}");
    }
    // Named 2, and sent as the number.
    number("/supersilvia/workspace", 2.0);
    h.step();
    assert_eq!(mix(h.state()), (second, first, -1.0), "alone on the mix");
    words("/supersilvia/workspace", "Doors");
    h.step();
    assert_eq!(mix(h.state()), (first, first, -1.0));
}

/// The picture on the screen stays until the one asked for has been drawn, so a workspace whose
/// tab was closed is not a moment of black.
#[test]
fn a_workspace_waits_for_its_picture() {
    let _one = one_at_a_time();
    let saved = saved("cue", true);
    let mut h = show(&saved, true);
    let asked = Instant::now();
    words("/supersilvia/workspace", "2");
    h.step();
    assert_eq!(h.state().mixer().a, Some(saved.first), "not drawn yet");
    while h.state().mixer().a != Some(saved.second) {
        assert!(asked.elapsed() < Duration::from_secs(4), "never drawn");
        h.step();
    }
    let published = &h.state().snapshot().published;
    let picture = published.picture(saved.second, None).expect("a picture");
    assert!(picture.drawn_tick.is_some());
}

/// Garbage, a flood and a restart asked too soon leave the show as it is.
#[test]
fn a_flood_changes_nothing_that_was_not_asked() {
    let _one = one_at_a_time();
    let saved = saved("flood", true);
    let mut h = show(&saved, false);
    for n in 0..20_000_u32 {
        osc::arrive(&n.wrapping_mul(2_654_435_761).to_le_bytes());
        osc::arrive(b"/supersilvia/restart\0");
        osc::arrive(b"/supersilvia/quit\0");
        osc::arrive(b"/supersilvia/workspace\0\0,s\0\0Do");
    }
    h.run_steps(3);
    assert_eq!(holds(h.state()), (false, false));
    assert_eq!(h.state().mixer().a, Some(saved.first));
}

#[test]
fn a_show_without_it_and_the_editor_hear_nothing() {
    let _one = one_at_a_time();
    let ask = || {
        number("/supersilvia/blackout", 1.0);
        number("/supersilvia/freeze", 1.0);
        words("/supersilvia/workspace", "2");
    };
    let off = saved("off", false);
    let mut h = show(&off, false);
    ask();
    h.run_steps(3);
    assert_eq!(holds(h.state()), (false, false));
    assert_eq!(h.state().mixer().a, Some(off.first));
    drop(h);

    let on = saved("editor", true);
    let root = on.root.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(800.0, 450.0))
        .build_eframe(move |cc| {
            let mut app = window::app_on(cc, preferences());
            app.open_project(root.clone());
            app
        });
    h.run_steps(3);
    assert!(h.state().project().installation().remote);
    ask();
    h.run_steps(3);
    assert_eq!(holds(h.state()), (false, false));
    assert_eq!(h.state().mixer().a, Some(on.first));
}

/// A display that shows an Output goes black and is held with the mix, and shows its Output whatever
/// workspace is put on the mix.
#[test]
fn an_output_on_a_display_obeys_the_show() {
    let _one = one_at_a_time();
    let saved = saved("screens", true);
    let output = Shown::Node {
        node: saved.second,
        port: None,
    };
    let displays = on_two_displays(&saved);
    let mut h = show(&saved, true);
    h.state_mut().hear_displays(displays.to_vec());
    h.run_steps(2);
    let on_screens = |h: &Harness<'_, App>| {
        let (own, others) = h.state().kiosk_windows();
        (own, others.iter().map(|o| o.picture).collect::<Vec<_>>())
    };
    // The tick the display's picture was drawn on, and whether it is black.
    let picture = |h: &Harness<'_, App>| {
        let picture = (h.state().snapshot().published).picture(saved.second, None)?;
        Some((picture.drawn_tick?, picture.texture.texture().width() == 1))
    };
    let until = |h: &mut Harness<'_, App>, what: &str, is: &dyn Fn(Option<(u64, bool)>) -> bool| {
        let asked = Instant::now();
        while !is(picture(h)) {
            assert!(asked.elapsed() < Duration::from_secs(20), "never {what}");
            h.step();
        }
        picture(h).unwrap().0
    };
    until(&mut h, "drawn, on its closed tab", &|p| p.is_some());
    assert_eq!(on_screens(&h), (Some(Shown::Mix), vec![output]));

    number("/supersilvia/blackout", 1.0);
    let dark = until(&mut h, "black", &|p| p.is_some_and(|(_, black)| black));
    h.run_steps(5);
    assert_eq!(picture(&h), Some((dark, true)), "one black, for as long");
    number("/supersilvia/blackout", 0.0);
    let lit = until(&mut h, "lit", &|p| p.is_some_and(|(_, black)| !black));
    assert!(lit > dark);

    number("/supersilvia/freeze", 1.0);
    let asked = Instant::now();
    let mut held = picture(&h);
    let mut same = 0;
    while same < 20 {
        assert!(asked.elapsed() < Duration::from_secs(20), "never held");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
        let now = picture(&h);
        same = if now == held { same + 1 } else { 0 };
        held = now;
    }
    words("/supersilvia/workspace", "2");
    h.run_steps(5);
    assert_eq!(picture(&h), held, "held, whatever goes on the mix");
    assert_eq!(on_screens(&h), (Some(Shown::Mix), vec![output]));
    number("/supersilvia/freeze", 0.0);
    until(&mut h, "let go", &|p| p > held);
    words("/supersilvia/workspace", "Doors");
    h.run_steps(5);
    assert_eq!(on_screens(&h), (Some(Shown::Mix), vec![output]));
}
