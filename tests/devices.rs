// SPDX-License-Identifier: AGPL-3.0-or-later

//! A project somebody else made opens with its cameras, microphones, screens and sends off, and
//! one button turns them on: `app::devices`.
//!
//! **No device is opened here.** The camera of these projects names a file that is no camera, so
//! a Camera node that ticks says so in the problems list and one that is off says nothing. A
//! microphone and a screen are only ever off. NDI reads as not installed, so what would be sent
//! is what the publisher is asked for and nothing leaves.

mod common;
#[path = "common/window.rs"]
mod window;

use common::add_on;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use emath::vec2;
use std::path::{Path, PathBuf};
use supersilvia::graph::NodeId;
use supersilvia::maininput::VideoSource;
use supersilvia::nodes::device::Device;
use supersilvia::preferences::{Preferences, Store};
use supersilvia::project::MANIFEST;
use supersilvia::ui::ClipAction;
use supersilvia::ui::maininput::MainInputAction;
use supersilvia::{App, Command};

/// A camera's name that is a file and no camera.
const NO_CAMERA: &str = "/dev/null";

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ssv-devices-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// An app on another computer than any before it: its preferences are its own.
fn computer() -> App {
    supersilvia::video::ndi::pretend_missing(true);
    App::headless()
}

fn set(app: &mut App, node: NodeId, key: &'static str, value: &str) {
    let value = value.to_string();
    app.apply(Command::SetOption { node, key, value }).unwrap();
}

fn add(app: &mut App, slug: &'static str) -> NodeId {
    let on = app.active_workspace().unwrap();
    add_on(app, slug, on)
}

fn camera(app: &mut App) -> NodeId {
    let camera = add(app, "camera");
    set(app, camera, "device", NO_CAMERA);
    camera
}

/// A project made on another computer: a camera on an Output sent over NDI.
fn sent(dir: &Path) -> (PathBuf, NodeId, NodeId) {
    let root = dir.join("Sent");
    let mut app = computer();
    app.new_project(root.clone());
    let (camera, output) = (camera(&mut app), add(&mut app, "output"));
    common::connect(&mut app, (camera, "frame"), (output, "input"));
    set(&mut app, output, "ndi", "on");
    app.save_project().unwrap();
    assert!(waiting(&app).is_empty(), "it never asks where it was made");
    (root, camera, output)
}

/// The file of the one workspace of the project at `root`.
fn workspace_of(root: &Path) -> PathBuf {
    let files = std::fs::read_dir(root.join("workspaces")).unwrap();
    let mut paths = files.map(|entry| entry.unwrap().path());
    let is_one = |path: &PathBuf| path.extension().is_some_and(|e| e == "ssw");
    paths.find(is_one).unwrap()
}

fn opened(root: &Path) -> App {
    let mut app = computer();
    app.open_project(root.to_path_buf());
    app
}

fn waiting(app: &App) -> Vec<Device> {
    app.devices_waiting().into_iter().collect()
}

/// How many Camera nodes went to open their camera.
fn cameras_opened(app: &mut App) -> usize {
    for _ in 0..3 {
        app.publish_plan();
        app.tick(1.0 / 60.0);
    }
    let problems = app.problems();
    let opened = problems.iter().filter(|p| p.text.contains("not a camera"));
    opened.count()
}

#[test]
fn a_project_from_elsewhere_opens_with_its_devices_off() {
    let (root, camera, output) = sent(&dir("off"));
    let before = std::fs::read_to_string(root.join(MANIFEST)).unwrap();
    let mut app = opened(&root);
    assert_eq!(waiting(&app), [Device::Camera, Device::ToNdi]);
    assert_eq!(
        app.devices_off().into_iter().collect::<Vec<_>>(),
        [(camera, Device::Camera), (output, Device::ToNdi)]
    );
    assert_eq!(cameras_opened(&mut app), 0);
    assert!(app.sent_wanted().is_empty(), "nothing is sent");
    assert!(!app.dirty());

    app.turn_on_devices();
    assert!(waiting(&app).is_empty());
    assert_eq!(cameras_opened(&mut app), 1);
    assert_eq!(app.sent_wanted().len(), 1);
    assert!(!app.dirty(), "it is no edit of the project");
    let after = std::fs::read_to_string(root.join(MANIFEST)).unwrap();
    assert_eq!(before, after, "and nothing about it is in the file");

    app.new_project(root.with_file_name("Another"));
    app.open_project(root);
    assert!(waiting(&app).is_empty(), "it does not ask again");
    assert_eq!(cameras_opened(&mut app), 1);
}

#[test]
fn a_project_with_no_such_thing_says_nothing() {
    let root = dir("nothing").join("Plain");
    let mut app = computer();
    app.new_project(root.clone());
    add(&mut app, "output");
    let test = add(&mut app, "camera");
    set(&mut app, test, "device", "test");
    add(&mut app, "ndi");
    app.save_project().unwrap();
    let mut app = opened(&root);
    assert!(waiting(&app).is_empty());
    // And one added here is on at once.
    camera(&mut app);
    assert!(waiting(&app).is_empty());
    assert_eq!(cameras_opened(&mut app), 1);
}

#[test]
fn a_project_made_or_saved_here_never_asks() {
    let dir = dir("made");
    let (root, ..) = sent(&dir);
    let mut app = opened(&root);
    // Saved with the question still up, it is not answered: it asks the next time.
    app.save_project().unwrap();
    app.save_project_as(dir.join("Copied"));
    assert!(!waiting(&app).is_empty());
    for folder in [&root, &dir.join("Copied")] {
        app.open_project(folder.clone());
        assert!(!waiting(&app).is_empty(), "{}", folder.display());
    }
    // Turned on, neither it nor what it is saved as ever does.
    app.turn_on_devices();
    app.save_project_as(dir.join("Mine"));
    for folder in ["Copied", "Mine"] {
        app.open_project(dir.join(folder));
        assert!(waiting(&app).is_empty(), "{folder}");
    }

    // One that opened with nothing to ask about is allowed what it is saved with.
    let plain = dir.join("Plain");
    let mut there = computer();
    there.new_project(plain.clone());
    app.open_project(plain.clone());
    camera(&mut app);
    app.save_project().unwrap();
    app.open_project(plain);
    assert!(waiting(&app).is_empty());
}

/// A workspace brought into a project of one's own: what it asks for is off, and what ran goes
/// on running.
#[test]
fn an_imported_workspace_is_off_in_a_project_of_ones_own() {
    let dir = dir("import");
    let (root, ..) = sent(&dir);
    let file = workspace_of(&root);
    let mut app = computer();
    let own = dir.join("Own");
    app.new_project(own.clone());
    camera(&mut app);
    app.save_project().unwrap();
    app.import_workspace_file(&file);
    assert_eq!(waiting(&app), [Device::Camera, Device::ToNdi]);
    assert_eq!(cameras_opened(&mut app), 1, "one's own");
    assert!(app.sent_wanted().is_empty());

    // Undone it is gone, and redone it is off again.
    app.undo();
    assert!(waiting(&app).is_empty());
    app.redo();
    assert_eq!(waiting(&app), [Device::Camera, Device::ToNdi]);

    // Saved like this, the project is one with something in it nobody allowed.
    app.save_project().unwrap();
    app.open_project(own.clone());
    assert!(!waiting(&app).is_empty());
    app.turn_on_devices();
    let workspaces: Vec<_> = app.graph().workspaces().iter().map(|w| w.id).collect();
    for workspace in workspaces {
        app.open_workspace(workspace);
    }
    assert_eq!(cameras_opened(&mut app), 2);
    app.open_project(own);
    assert!(waiting(&app).is_empty());
}

/// A copy of a node that is off is off, here and in another project, and a hand that puts one
/// down by itself has it on.
#[test]
fn a_copy_of_what_is_off_is_off() {
    let dir = dir("copy");
    let (root, node, output) = sent(&dir);
    let mut app = opened(&root);
    app.apply(Command::Duplicate {
        nodes: vec![node],
        offset: vec2(40.0, 40.0),
    })
    .unwrap();
    assert_eq!(app.devices_off().len(), 3);
    app.clipboard_action(ClipAction::Copy(vec![node]));
    app.new_project(dir.join("Own"));
    app.clipboard_action(ClipAction::Paste { at: None });
    assert_eq!(waiting(&app), [Device::Camera]);
    assert_eq!(cameras_opened(&mut app), 0);
    camera(&mut app);
    assert_eq!(cameras_opened(&mut app), 1);

    // Copied from a project of one's own, it is on.
    app.turn_on_devices();
    app.clipboard_action(ClipAction::Copy(vec![node]));
    app.new_project(dir.join("Another"));
    app.clipboard_action(ClipAction::Paste { at: None });
    assert!(waiting(&app).is_empty());

    // A send stopped and pressed again was pressed here.
    let mut app = opened(&root);
    set(&mut app, output, "ndi", "off");
    assert_eq!(waiting(&app), [Device::Camera]);
    app.undo();
    assert_eq!(waiting(&app), [Device::Camera, Device::ToNdi]);
    set(&mut app, output, "ndi", "off");
    set(&mut app, output, "ndi", "on");
    assert_eq!(waiting(&app), [Device::Camera]);
    assert_eq!(app.sent_wanted().len(), 1);

    // Deleted and brought back, a node is as off as it was.
    app.apply(Command::RemoveNodes(vec![node])).unwrap();
    assert!(waiting(&app).is_empty());
    app.undo();
    assert_eq!(waiting(&app), [Device::Camera]);
}

/// What the Main Input came with is taken when it is turned on, or when a hand chooses another.
#[test]
fn the_main_inputs_source_is_off_too() {
    let source = |name: &str| VideoSource::Ndi {
        source: name.to_string(),
        transparent: false,
    };
    let root = dir("main").join("Sent");
    let mut app = computer();
    app.new_project(root.clone());
    app.handle_main_input(MainInputAction::SetVideo(source("STUDIO (One)")));
    assert!(!app.main_input_off());
    app.save_project().unwrap();

    let mut app = opened(&root);
    assert!(app.main_input_off());
    assert_eq!(waiting(&app), [Device::FromNdi]);
    // Its looks are not another source.
    app.handle_main_input(MainInputAction::SetVideo(VideoSource::Ndi {
        source: "STUDIO (One)".to_string(),
        transparent: true,
    }));
    assert!(app.main_input_off());
    app.handle_main_input(MainInputAction::SetVideo(source("STUDIO (Two)")));
    assert!(!app.main_input_off());
    assert!(waiting(&app).is_empty());
}

/// Unsaved work recovered into a project from elsewhere is no more allowed than the project.
#[test]
fn recovered_work_is_off_as_the_project_is() {
    let root = dir("recover").join("Sent");
    let mut app = computer();
    app.new_project(root.clone());
    app.save_project().unwrap();
    camera(&mut app);
    app.autosave_tick(0.0);
    app.wait_for_autosave();
    drop(app);

    let mut app = opened(&root);
    assert!(waiting(&app).is_empty());
    assert!(app.recovery_offered().is_some());
    app.recover();
    assert_eq!(waiting(&app), [Device::Camera]);
    assert_eq!(cameras_opened(&mut app), 0);
}

/// The app in a window, on a computer whose projects folder is `projects`.
fn window(projects: &Path) -> Harness<'static, App> {
    let preferences = Preferences {
        projects_dir: Some(projects.to_path_buf()),
        ..Preferences::default()
    };
    let mut h = Harness::builder()
        .with_size(vec2(1280.0, 720.0))
        .renderer(window::renderer())
        .build_eframe(move |cc| window::app_on(cc, Store::of(preferences)));
    h.step();
    h
}

/// An Audio In is off whichever input it names, and the strip tells a microphone from what the
/// computer plays. A hand that turns to the other kind has said yes to that one.
#[test]
fn an_audio_in_is_off_whatever_it_hears() {
    let root = dir("sound").join("Heard");
    let mut app = computer();
    app.new_project(root.clone());
    let nodes = ["default", "usb-interface", "@DEFAULT_MONITOR@"].map(|device| {
        let node = add(&mut app, "audioin");
        set(&mut app, node, "device", device);
        set(&mut app, node, "channel", "2");
        node
    });
    app.save_project().unwrap();
    let mut app = opened(&root);
    let node = app.graph().get(nodes[1]).unwrap();
    assert_eq!(node.option("device"), "usb-interface", "saved");
    assert_eq!(node.option("channel"), "2");
    let kinds = [Device::Microphone, Device::Microphone, Device::SystemAudio];
    let off: Vec<_> = app.devices_off().into_iter().collect();
    assert_eq!(off, nodes.into_iter().zip(kinds).collect::<Vec<_>>());

    set(&mut app, nodes[0], "device", "another-interface");
    set(&mut app, nodes[0], "channel", "1");
    assert_eq!(app.devices_off().len(), 3, "a microphone still");
    set(&mut app, nodes[2], "device", "default");
    assert_eq!(waiting(&app), [Device::Microphone]);
    assert_eq!(app.devices_off().len(), 2);
}

/// The strip says what is off, the nodes say it of themselves, and the button puts all of it
/// away.
#[test]
fn one_strip_says_what_is_off_and_one_button_turns_it_on() {
    let dir = dir("strip");
    let (root, ..) = sent(&dir);
    let mut h = window(&dir.join("projects"));
    h.state_mut().open_project(root);
    h.run_steps(3);
    let says = "This project uses your camera and sends over NDI®.";
    assert!(h.query_by_label_contains(says).is_some());
    assert!(h.query_by_label("camera1 Off").is_some());
    assert!(h.query_by_label("output2 Not sending").is_some());
    h.get_by_label("Turn on").click();
    h.run_steps(3);
    assert!(waiting(h.state()).is_empty());
    assert!(h.query_by_label_contains("This project").is_none());
    assert!(h.query_by_label("camera1 Off").is_none());
    assert!(h.query_by_label("output2 Not sending").is_none());
}

/// Opened by itself, a workspace is a project from elsewhere: it is put in a folder of its own,
/// and one that stood there before says nothing for it.
#[test]
fn a_loose_workspace_opens_with_its_devices_off() {
    let dir = dir("loose");
    let (root, ..) = sent(&dir);
    let (file, projects) = (workspace_of(&root), dir.join("projects"));
    let mut h = window(&projects);
    for _ in 0..2 {
        h.state_mut().open_loose_workspace(&file);
        let app = h.state_mut();
        assert_eq!(waiting(app), [Device::Camera, Device::ToNdi]);
        app.turn_on_devices();
        assert!(app.project().root().starts_with(&projects));
        std::fs::remove_dir_all(&projects).unwrap();
    }
}
