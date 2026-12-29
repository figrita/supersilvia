// SPDX-License-Identifier: AGPL-3.0-or-later

//! `--kiosk`: the keeper against children that crash, go quiet and are left, and the show's
//! window, which asks nothing, says nothing and writes nothing (`kiosk`, `app::kiosk`).

mod common;
#[path = "common/window.rs"]
mod window;

use common::add_on;
use eframe::egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use supersilvia::App;
use supersilvia::app::kiosk::LEAVE_S;
use supersilvia::kiosk::Pulse;

/// How long a frame of the show is here, in seconds.
const STEP: f64 = 0.25;

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ssv-kiosk-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The keeper, with a shell in place of the show.
#[cfg(unix)]
mod keeper {
    use super::dir;
    use jiff::civil::{DateTime, date, time};
    use std::cell::RefCell;
    use std::path::Path;
    use std::process::Command;
    use std::time::{Duration, Instant};
    use supersilvia::kiosk::{Timing, keep};

    fn quick() -> Timing {
        let ms = Duration::from_millis;
        Timing {
            silent: ms(400),
            starting: ms(1500),
            ending: ms(600),
            waits: vec![ms(0), ms(20)],
            settled: ms(60_000),
            look: ms(5),
            tries: None,
        }
    }

    /// Keep running `scripts` in turn, the last one again and again, and answer what was said.
    fn run(
        scripts: &[&str],
        daily: Option<jiff::civil::Time>,
        now: &dyn Fn() -> DateTime,
    ) -> Vec<String> {
        run_with(&quick(), scripts, daily, now)
    }

    fn run_with(
        timing: &Timing,
        scripts: &[&str],
        daily: Option<jiff::civil::Time>,
        now: &dyn Fn() -> DateTime,
    ) -> Vec<String> {
        let mut starts = 0;
        let mut show = || {
            let script = scripts[starts.min(scripts.len() - 1)];
            starts += 1;
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            command
        };
        let said = RefCell::new(Vec::new());
        keep(&mut show, timing, daily, now, &mut |line| {
            said.borrow_mut().push(line.to_owned());
        });
        said.into_inner()
    }

    fn noon() -> DateTime {
        date(2026, 12, 25).at(12, 0, 0, 0)
    }

    fn count(said: &[String], what: &str) -> usize {
        said.iter().filter(|l| l.contains(what)).count()
    }

    #[test]
    fn a_show_that_crashes_is_started_again_until_a_hand_leaves_it() {
        let said = run(&["exit 1", "kill -SEGV $$", "exit 0"], None, &noon);
        assert_eq!(count(&said, "the show has started"), 3, "{said:?}");
        assert_eq!(count(&said, "the show ended"), 2, "{said:?}");
        assert_eq!(said.last().unwrap(), "the show was left");
    }

    /// A try from the editor gives up on a show that does not run, so that the editor comes back.
    #[test]
    fn a_try_ends_with_a_show_that_does_not_run() {
        let timing = Timing {
            tries: Some(3),
            ..quick()
        };
        let said = run_with(&timing, &["exit 1"], None, &noon);
        assert_eq!(count(&said, "the show has started"), 3, "{said:?}");
        assert!(said.last().unwrap().contains("not tried again"));
    }

    /// One that said it was well and stopped saying so is stopped, though it still runs, and so
    /// is one that never said so; a chatty one is no trouble.
    #[test]
    fn a_show_that_goes_quiet_is_stopped() {
        let quiet = "echo alive; exec sleep 30";
        let never = "echo something else; exec sleep 30";
        let well = "for i in 1 2 3 4 5 6 7 8; do echo alive; echo noise; sleep 0.1; done";
        let started = Instant::now();
        let said = run(&[quiet, never, well], None, &noon);
        assert_eq!(count(&said, "stopped answering"), 2, "{said:?}");
        assert_eq!(said.last().unwrap(), "the show was left");
        assert!(started.elapsed() < Duration::from_secs(15));
    }

    /// The daily restart asks first, by closing the pipe, and a show that ends well for it is not
    /// taken for one that was left. One that does not answer is stopped.
    #[test]
    fn the_daily_restart_asks_the_show_to_end() {
        let dir = dir("daily");
        let mark = dir.join("asked");
        let polite = format!("echo alive; cat; touch {}; exit 0", mark.display());
        let deaf = "echo alive; exec sleep 30 < /dev/null";
        for first in [polite.as_str(), deaf] {
            let started = Instant::now();
            let now = move || {
                let since = started.elapsed() > Duration::from_millis(150);
                date(2026, 12, 25).at(if since { 4 } else { 3 }, 59, 0, 0)
            };
            let said = run(&[first, "exit 0"], Some(time(4, 0, 0, 0)), &now);
            assert_eq!(count(&said, "the daily restart"), 1, "{said:?}");
            assert_eq!(count(&said, "the show ended"), 0, "{said:?}");
        }
        assert!(
            Path::new(&mark).exists(),
            "it was asked, and ended by itself"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A show that asks to be started afresh is, at once: its end is not taken for a hand's, nor
    /// for a crash, and the wait after a crash is not longer for it.
    #[test]
    fn a_show_that_asks_for_a_restart_is_started_again() {
        let polite = "echo alive; echo restart; cat; exit 0";
        let deaf = "echo restart; exec sleep 30 < /dev/null";
        let said = run(&["exit 1", polite, deaf, "exit 0"], None, &noon);
        assert_eq!(count(&said, "a restart was asked for"), 2, "{said:?}");
        assert_eq!(count(&said, "the show ended"), 1, "{said:?}");
        assert_eq!(count(&said, "stopped answering"), 0, "{said:?}");
        assert_eq!(count(&said, "the show has started"), 4, "{said:?}");
        assert_eq!(said.last().unwrap(), "the show was left");
    }

    #[test]
    fn a_show_that_cannot_be_started_is_tried_again() {
        let mut starts = 0;
        let mut show = || {
            starts += 1;
            Command::new(if starts < 4 {
                "/nowhere/supersilvia"
            } else {
                "true"
            })
        };
        let mut said = Vec::new();
        keep(&mut show, &quick(), None, &noon, &mut |l| {
            said.push(l.to_owned());
        });
        assert_eq!(count(&said, "could not be started"), 3, "{said:?}");
    }
}

/// Every file under `root` but the lock, and what is in it.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(root).unwrap().map(Result::unwrap) {
        let path = entry.path();
        if path.is_dir() {
            found.append(&mut files(&path));
        } else if entry.file_name() != supersilvia::hold::LOCK {
            found.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    found
}

/// A saved project, with edits after the save in its autosave.
fn project(name: &str) -> PathBuf {
    let root = dir(name).join("friday");
    let mut app = App::headless();
    app.new_project(root.clone());
    let on = app.active_workspace().unwrap();
    add_on(&mut app, "checkerboard", on);
    app.save_project().unwrap();
    add_on(&mut app, "perlin", on);
    app.autosave_tick(0.0);
    app.autosave_tick(100.0);
    for _ in 0..200 {
        app.autosave_tick(100.0);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(root.join(supersilvia::project::AUTOSAVE).exists());
    root
}

fn show(root: &Path) -> Harness<'static, App> {
    let root = root.to_path_buf();
    let mut h = Harness::builder()
        .with_size(vec2(800.0, 450.0))
        .with_step_dt(STEP as f32)
        .renderer(window::renderer())
        .build_eframe(move |cc| {
            let mut app = window::app(cc);
            app.show_as_kiosk(&root, Pulse::default()).unwrap();
            app
        });
    h.run_steps(3);
    h
}

/// The show opens the project as it was saved, puts nothing on screen but the picture, and
/// leaves every file as it found it, the edits it did not show among them.
#[test]
fn the_show_asks_nothing_and_writes_nothing() {
    let root = project("quiet");
    let before = files(&root);
    let mut h = show(&root);
    assert!(h.state().is_kiosk());
    assert!(h.state().recovery_offered().is_none(), "no question");
    assert_eq!(h.state().graph().len(), before_nodes(&root), "as saved");
    let on = h.state().active_workspace().unwrap();
    add_on(h.state_mut(), "perlin", on);
    for key in [Key::H, Key::F, Key::N, Key::Slash, Key::F8] {
        h.key_press(key);
    }
    for _ in 0..40 {
        h.step();
    }
    let labels: Vec<String> = h
        .root()
        .children_recursive()
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    assert!(labels.is_empty(), "{labels:?}");
    assert!(h.query_by_label("Project").is_none());
    drop(h);
    assert_eq!(files(&root), before);
    std::fs::remove_dir_all(root.parent().unwrap()).ok();
}

fn before_nodes(root: &Path) -> usize {
    let (_, graph, _) = supersilvia::project::Project::open(root.to_path_buf()).unwrap();
    graph.len()
}

/// `Escape` leaves when it has been held for three seconds, and a tap of it does nothing.
#[test]
fn escape_held_leaves() {
    let root = project("escape");
    let mut h = show(&root);
    let closing = |h: &Harness<'_, App>| {
        let output = h.output();
        let out = &output.viewport_output;
        out.values()
            .flat_map(|v| &v.commands)
            .any(|c| matches!(c, eframe::egui::ViewportCommand::Close))
    };
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!closing(&h));
    h.key_down(Key::Escape);
    let mut held = 0.0;
    while !closing(&h) {
        h.step();
        held += STEP;
        assert!(held < LEAVE_S + 1.0, "never left");
    }
    assert!(held >= LEAVE_S, "left after {held} s");
    std::fs::remove_dir_all(root.parent().unwrap()).ok();
}

#[test]
fn a_folder_that_is_no_project_is_said() {
    let dir = dir("none");
    let mut app = App::headless();
    let why = app.show_as_kiosk(&dir, Pulse::default()).unwrap_err();
    assert!(why.ends_with("is not a project"), "{why}");
    std::fs::remove_dir_all(&dir).ok();
}

/// The show has the Main Input's camera and live sound as they were saved, where the editor opens
/// without them, and does not put live sound through the speakers. It is never ticked here, so
/// neither is opened.
#[test]
fn the_show_has_the_main_inputs_devices() {
    use supersilvia::maininput::{AudioSource, VideoSource};
    use supersilvia::ui::maininput::MainInputAction as A;
    let root = dir("main-input").join("friday");
    let camera = VideoSource::Camera {
        device: "/dev/hall".to_string(),
    };
    let mut app = App::headless();
    app.new_project(root.clone());
    app.handle_main_input(A::SetVideo(camera.clone()));
    app.handle_main_input(A::SetAudio(AudioSource::system()));
    app.handle_main_input(A::SetMonitor(0.5));
    app.save_project().unwrap();

    let mut editor = App::headless();
    editor.open_project(root.clone());
    assert!(editor.project().main_input().is_unset());

    let mut show = App::headless();
    show.show_as_kiosk(&root, Pulse::default()).unwrap();
    let input = show.project().main_input();
    assert_eq!(input.video, camera);
    assert_eq!(input.audio, AudioSource::system());
    assert_eq!(input.monitor, 0.0, "it could howl");
    std::fs::remove_dir_all(root.parent().unwrap()).ok();
}
