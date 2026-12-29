// SPDX-License-Identifier: AGPL-3.0-or-later

//! Project ▸ Run as installation…: which display shows what, what is not here, the timelines that
//! stop, when the show starts, and trying it. The displays, the devices and what the computer starts
//! are the test's own, and Try it is read off the restart it asks for, so nothing is opened and no
//! process is started.
//!
//! **A project with a camera, a sound input or a screen in it is made by one app and opened by
//! another**, so it is a stranger's to the one the window is in and its devices are off
//! (`app::devices`). A Gamepad node takes the bench's pad.
//!
//! `step()` only, never `run()`, for the reason `tests/ui.rs` gives.

#[path = "common/window.rs"]
mod window;

use eframe::egui::{self, Key, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use emath::Pos2;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use supersilvia::app::installation::{Autostart, There};
use supersilvia::app::restart::Restart;
use supersilvia::audio::Device;
use supersilvia::audio::device::Listed;
use supersilvia::graph::{NodeId, WorkspaceKind};
use supersilvia::installation::{Display, Installation, Screen, Shows};
use supersilvia::maininput::{AudioSource, VideoSource};
use supersilvia::mixer::Channel;
use supersilvia::preferences::{Preferences, Store};
use supersilvia::project::Project;
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::ui::installation as names;
use supersilvia::ui::maininput::MainInputAction;
use supersilvia::{App, Command};

/// What the computer starts, and why it will not be told.
#[derive(Default)]
struct Computer {
    starts: Option<PathBuf>,
    refuses: Option<&'static str>,
}

#[derive(Clone, Default)]
struct Shared(Rc<RefCell<Computer>>);

impl Autostart for Shared {
    fn project(&self) -> Option<PathBuf> {
        self.0.borrow().starts.clone()
    }

    fn set(&mut self, project: Option<&Path>) -> Result<(), String> {
        let mut computer = self.0.borrow_mut();
        if let Some(why) = computer.refuses {
            return Err(why.to_owned());
        }
        computer.starts = project.map(Path::to_path_buf);
        Ok(())
    }
}

fn display(name: &str, socket: &str, size: (u32, u32)) -> Display {
    Display {
        name: name.to_owned(),
        socket: socket.to_owned(),
        size,
    }
}

fn epson() -> Display {
    display("Epson EB-L200", "HDMI-A-1", (1920, 1080))
}

fn dell() -> Display {
    display("Dell U2720Q", "DP-1", (3840, 2160))
}

fn add(app: &mut App, slug: &'static str) -> NodeId {
    let workspace = app.graph().default_workspace();
    app.apply(Command::AddNode {
        slug,
        at: Pos2::new(40.0, 40.0),
        workspace,
    })
    .unwrap();
    app.end_gesture();
    let nodes = app.graph().iter().map(|(id, _)| id);
    nodes.max().expect("one was just made")
}

fn camera(app: &mut App, device: &str) {
    let node = add(app, "camera");
    app.apply(Command::SetOption {
        node,
        key: "device",
        value: device.to_owned(),
    })
    .unwrap();
}

fn microphone() -> Listed {
    Listed {
        device: Device::Pulse {
            name: "usb-interface".to_owned(),
        },
        label: "USB interface".to_owned(),
        monitor: false,
        channels: Some(8),
    }
}

/// The app on a saved project of its own, with two displays and no device.
struct Desk<'a> {
    h: Harness<'a, App>,
    computer: Shared,
    restart: Restart,
    dir: PathBuf,
}

impl Drop for Desk<'_> {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

impl Desk<'_> {
    fn new(name: &str) -> Self {
        Self::on(name, Preferences::default(), |_| {})
    }

    /// The same on a project `build` puts nodes in, whose devices are off.
    fn on(name: &str, preferences: Preferences, build: impl FnOnce(&mut App)) -> Self {
        let dir = std::env::temp_dir().join(format!("ssv-show-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let root = dir.join("lobby");
        supersilvia::gamepad::bench();
        let mut elsewhere = App::headless();
        elsewhere.new_project(root.clone());
        build(&mut elsewhere);
        elsewhere.save_project().unwrap();
        drop(elsewhere);
        let (computer, restart) = (Shared::default(), Restart::default());
        let (theirs, asked) = (computer.clone(), restart.clone());
        let mut h = Harness::builder()
            .with_size(egui::vec2(1100.0, 860.0))
            .renderer(window::renderer())
            .build_eframe(move |cc| {
                let mut app = window::app_on(cc, Store::of(preferences.clone()));
                app.use_autostart(Box::new(theirs.clone()));
                app.use_restart(asked.clone());
                app
            });
        h.step();
        h.state_mut().open_project(root);
        h.state_mut()
            .pretend_computer(vec![epson(), dell()], There::default());
        h.run_steps(2);
        Self {
            h,
            computer,
            restart,
            dir,
        }
    }

    fn root(&self) -> PathBuf {
        self.dir.join("lobby")
    }

    fn open(&mut self) {
        self.h.get_by_label("Project").click();
        self.h.run_steps(2);
        self.h.get_by_label("Run as installation…").click();
        self.h.run_steps(3);
        assert!(self.there("Screens"), "the window is up");
    }

    fn there(&self, label: &str) -> bool {
        self.h.query_all_by_label(label).next().is_some()
    }

    fn says(&self, part: &str) -> bool {
        self.h.query_all_by_label_contains(part).next().is_some()
    }

    fn click(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.h.run_steps(3);
    }

    fn checked(&self, label: &str) -> bool {
        let node = self.h.get_by_label(label).accesskit_node();
        node.toggled() == Some(egui::accesskit::Toggled::True)
    }

    /// Choose `what` for the display with this name.
    fn choose(&mut self, display: &str, what: &str) {
        self.h
            .get_by_role_and_label(Role::ComboBox, display)
            .click();
        self.h.run_steps(3);
        self.h.get_by_role_and_label(Role::Button, what).click();
        self.h.run_steps(3);
    }

    fn type_time(&mut self, text: &str) {
        self.h.get_by_label_contains(names::TIME).click();
        self.h.run_steps(2);
        self.h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        self.h.step();
        let events = &mut self.h.input_mut().events;
        events.push(egui::Event::Text(text.to_owned()));
        self.h.step();
        self.h.key_press(Key::Enter);
        self.h.run_steps(3);
    }

    fn installation(&self) -> &Installation {
        self.h.state().installation()
    }

    fn shows(&self) -> Vec<(&str, Shows)> {
        let screens = self.installation().screens.iter();
        screens
            .map(|s| (s.display.name.as_str(), s.shows))
            .collect()
    }

    fn save(&mut self) {
        self.h.state_mut().save_project().unwrap();
        self.h.run_steps(2);
        assert!(!self.h.state().dirty());
    }

    fn timeline(&mut self, name: &str) -> NodeId {
        let app = self.h.state_mut();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().unwrap();
        let (node, _) = app.graph().timeline_on(on).unwrap();
        app.apply(Command::RenameWorkspace {
            id: on,
            name: name.to_owned(),
        })
        .unwrap();
        app.end_gesture();
        self.h.run_steps(2);
        node
    }

    fn change(&mut self, node: NodeId, change: Change) {
        let edit = Edit::new("test", vec![change]);
        let command = Command::EditTimeline { node, edit };
        self.h.state_mut().apply(command).unwrap();
        self.h.run_steps(2);
    }

    fn put(&mut self, channel: Channel, node: NodeId) {
        let key = match channel {
            Channel::A => "show_a",
            Channel::B => "show_b",
        };
        let port = supersilvia::graph::PortRef::new(node, key);
        for down in [true, false] {
            self.h.state_mut().press(port, down);
            self.h.run_steps(2);
        }
        assert_eq!(self.h.state().mixer().on(channel), Some(node));
    }

    fn picture(&mut self, name: &str) {
        let Some(dir) = std::env::var_os("SUPERSILVIA_TEST_PICTURES") else {
            return;
        };
        std::fs::create_dir_all(&dir).unwrap();
        self.h.run_steps(4);
        let image = self.h.render().unwrap();
        image.save(Path::new(&dir).join(name)).unwrap();
    }
}

/// The menu opens it, Escape and its close button put it away, and with nothing chosen it says where
/// the mix goes.
#[test]
fn the_menu_opens_it_and_escape_closes_it() {
    let mut d = Desk::new("menu");
    d.open();
    assert!(d.there(names::NO_SCREENS));
    assert!(d.there("Epson EB-L200") && d.there("Dell U2720Q"));
    assert!(d.says("The project uses no camera"));
    assert!(d.says("Hold Escape for three seconds"));
    d.h.key_press(Key::Escape);
    d.h.run_steps(3);
    assert!(!d.there("Screens"));
    assert!(!d.h.state().dirty(), "looking changes nothing");
}

/// A display is given the mix, then an Output by name, then nothing. Each leaves the project unsaved,
/// a save keeps it, and none is an undo step.
#[test]
fn a_display_is_given_something_to_show() {
    let mut d = Desk::new("choose");
    let out = add(d.h.state_mut(), "output");
    d.save();
    let steps = d.h.state().undo_len();
    d.open();
    d.choose("Epson EB-L200", "The mix");
    assert_eq!(d.shows(), [("Epson EB-L200", Shows::Mix)]);
    assert!(!d.there(names::NO_SCREENS));
    assert!(d.h.state().dirty(), "a screen nobody saved is not lost");
    assert_eq!(d.h.state().undo_len(), steps);

    let name = d.h.state().graph().workspaces()[0].name.clone();
    d.choose("Dell U2720Q", &name);
    assert_eq!(d.shows()[1], ("Dell U2720Q", Shows::Output(out)));
    d.save();
    let (saved, ..) = Project::open(d.root()).unwrap();
    assert_eq!(saved.installation(), d.installation());

    d.choose("Dell U2720Q", "Nothing");
    assert!(d.h.state().dirty());
    d.choose("Dell U2720Q", &name);
    assert!(!d.h.state().dirty(), "back as it was saved");
    d.choose("Dell U2720Q", "Nothing");
    d.choose("Epson EB-L200", "Nothing");
    assert!(d.installation().is_unset());
}

/// A change to the installation alone is asked about on the way out.
#[test]
fn quitting_asks_about_a_screen_nobody_saved() {
    let mut d = Desk::new("quit");
    d.open();
    d.choose("Epson EB-L200", "The mix");
    d.h.key_press(Key::Escape);
    d.h.run_steps(3);
    d.click("Project");
    d.click("Quit");
    assert!(d.there("Save changes to lobby before quitting?"));
}

/// A saved screen whose display is not here has a row that says so, and goes to one that is here or
/// is forgotten.
#[test]
fn a_display_that_is_not_here_keeps_its_row() {
    let mut d = Desk::new("away");
    let gone = display("Barco F80", "HDMI-A-3", (2560, 1600));
    let set = |shows| Screen {
        display: gone.clone(),
        shows,
    };
    d.h.state_mut()
        .set_installation(|i| i.screens = vec![set(Shows::Mix)]);
    d.open();
    assert!(d.there("Barco F80") && d.there("Not here"));
    d.choose("Barco F80", "Show it on Dell U2720Q");
    assert_eq!(d.shows(), [("Dell U2720Q", Shows::Mix)]);
    assert!(!d.there("Barco F80") && !d.there("Not here"));

    d.h.state_mut()
        .set_installation(|i| i.screens.push(set(Shows::Nothing)));
    d.h.run_steps(2);
    d.choose("Barco F80", "Forget this display");
    assert_eq!(d.shows(), [("Dell U2720Q", Shows::Mix)]);
}

/// Everything the project uses has a row, once, with whether it is here.
#[test]
fn the_devices_the_project_uses_are_listed() {
    let mut d = Desk::on("inputs", Preferences::default(), |app| {
        for path in ["/dev/desk", "/dev/desk", "/dev/hall"] {
            camera(app, path);
        }
        for slug in ["gamepad", "oscin", "audioin"] {
            add(app, slug);
        }
    });
    let nodes = d.h.state().graph().iter();
    let pads: Vec<NodeId> = nodes
        .filter(|(_, n)| n.def.slug == "gamepad")
        .map(|(id, _)| id)
        .collect();
    let mut there = There {
        cameras: vec![("/dev/desk".to_owned(), "Desk camera".to_owned())],
        ..There::default()
    };
    d.h.state_mut()
        .pretend_computer(vec![epson()], there.clone());
    d.open();
    assert!(d.there("Desk camera") && d.there("/dev/hall"));
    assert_eq!(d.h.query_all_by_label("Camera").count(), 2, "each once");
    let away = |d: &Desk<'_>| d.h.query_all_by_label("Not here").count();
    assert!(
        d.there("3 not here"),
        "the hall's camera, the pad and the sound"
    );
    d.picture("inputs.png");

    there
        .cameras
        .push(("/dev/hall".to_owned(), "Hall".to_owned()));
    there.sounds.push(microphone());
    there.pads.extend(pads);
    d.h.state_mut().pretend_computer(vec![epson()], there);
    d.h.run_steps(3);
    assert_eq!(away(&d), 0);
    assert!(!d.says("not here"));
}

/// An Audio In's input has a row by its name and its channel, and one without that channel is as good
/// as not here. What the computer plays is told from the default input.
#[test]
fn a_nodes_sound_input_is_listed_by_name() {
    let mut d = Desk::on("sound", Preferences::default(), |app| {
        for (device, channel) in [
            ("default", "all"),
            ("usb-interface", "all"),
            ("usb-interface", "8"),
            ("usb-interface", "9"),
            ("@DEFAULT_MONITOR@", "all"),
        ] {
            let node = add(app, "audioin");
            for (key, value) in [("device", device), ("channel", channel)] {
                let value = value.to_owned();
                app.apply(Command::SetOption { node, key, value }).unwrap();
            }
        }
    });
    d.open();
    assert!(d.there("The default input") && d.there("usb-interface, channel 8"));
    assert!(d.there("5 not here"));
    let there = There {
        sounds: vec![microphone()],
        ..There::default()
    };
    d.h.state_mut().pretend_computer(vec![epson()], there);
    d.h.run_steps(3);
    assert!(d.there("USB interface") && d.there("USB interface, channel 8"));
    assert!(d.there("USB interface, channel 9") && d.there("What this computer plays"));
    assert!(d.there("2 not here"), "channel 9, and nothing plays");
}

/// The Main Input's camera and live sound are rows as any other, though the editor opened with them
/// off, and go once a hand has chosen None in their place. Its screen is one the show cannot have.
#[test]
fn the_main_inputs_saved_devices_are_listed() {
    let mut d = Desk::on("main-input", Preferences::default(), |app| {
        let device = "/dev/hall".to_owned();
        app.handle_main_input(MainInputAction::SetVideo(VideoSource::Camera { device }));
        let device = microphone().device;
        app.handle_main_input(MainInputAction::SetAudio(AudioSource::Live { device }));
    });
    assert!(d.h.state().project().main_input().is_unset(), "all off");
    d.open();
    assert!(d.there("/dev/hall") && d.there("usb-interface") && d.there("2 not here"));
    let there = There {
        cameras: vec![("/dev/hall".to_owned(), "Hall camera".to_owned())],
        sounds: vec![microphone()],
        ..There::default()
    };
    d.h.state_mut().pretend_computer(vec![epson()], there);
    d.h.run_steps(3);
    assert!(d.there("Hall camera") && d.there("USB interface") && !d.says("not here"));
    d.picture("main-input.png");

    // By hand on the panel, where None is what it says already.
    d.h.key_press(Key::Escape);
    d.h.run_steps(3);
    d.click("Show Main Input");
    for select in 0..2 {
        let selects = d.h.get_all_by_role(Role::ComboBox);
        let on_panel = selects.filter(|n| n.rect().max.x < 320.0).nth(select);
        on_panel.expect("a select for each").click();
        d.h.run_steps(3);
        d.h.get_by_role_and_label(Role::Button, "None").click();
        d.h.run_steps(3);
    }
    d.open();
    assert!(d.says("The project uses no camera"));
}

/// A timeline on the mix that waits for a hand is named, with what it will do, and so is one on a
/// screen of its own. One that plays and loops is not, nor one no screen shows.
#[test]
fn a_timeline_that_will_stop_is_named() {
    let mut d = Desk::new("still");
    let intro = d.timeline("Intro");
    d.timeline("Side wall");
    d.put(Channel::A, intro);
    d.open();
    let still = "stands still: Play on open is off";
    let ends = "plays once and stops: Loop is off";
    assert!(d.there("go to Intro") && d.there(still));
    assert!(!d.there("go to Side wall"), "no screen shows it");

    d.change(intro, Change::OnOpen(true));
    assert!(d.there(ends) && !d.there(still));
    d.change(intro, Change::Looping(true));
    assert!(!d.there("go to Intro") && d.says("None. Every timeline"));

    d.choose("Dell U2720Q", "Side wall");
    assert!(d.there("go to Side wall"));
    let first = d.h.state().graph().workspaces()[0].id;
    d.h.state_mut().open_workspace(first);
    d.h.run_steps(2);
    d.click("go to Side wall");
    let on = d.h.state().active_workspace().unwrap();
    assert_eq!(d.h.state().graph().workspace(on).unwrap().name, "Side wall");
    // The mix is on no screen, so what it has is not the show's.
    d.change(intro, Change::Looping(false));
    assert!(!d.there("go to Intro"));
}

/// The daily restart is off until it is switched on, takes a time, and keeps the last one over a text
/// that is not one.
#[test]
fn a_time_that_is_not_one_is_refused_in_the_window() {
    let mut d = Desk::new("time");
    d.open();
    assert_eq!(d.installation().restart_at, None);
    d.click(names::DAILY);
    assert_eq!(d.installation().restart_at.as_deref(), Some("04:00"));
    d.type_time("5:30");
    assert_eq!(d.installation().restart_at.as_deref(), Some("05:30"));
    d.type_time("half past");
    assert!(d.says("Not a time."));
    assert!(d.says("half past"), "what was typed is still there");
    assert_eq!(d.installation().restart_at.as_deref(), Some("05:30"));
    d.click(names::DAILY);
    assert_eq!(d.installation().restart_at, None);
    assert!(!d.says("Not a time."));
    d.click(names::DAILY);
    assert_eq!(d.installation().restart_at.as_deref(), Some("05:30"));
}

#[test]
fn the_remote_control_is_off_until_it_is_let_in() {
    let mut d = Desk::new("remote");
    d.open();
    assert!(!d.checked(names::REMOTE));
    d.click(names::REMOTE);
    assert!(d.checked(names::REMOTE) && d.installation().remote);
}

/// Starting with the computer is the computer's: the project stays as it was saved, another project
/// that is set is named, and a refusal is shown with the switch still off.
#[test]
fn starting_with_the_computer_is_the_computers() {
    let mut d = Desk::new("autostart");
    d.computer.0.borrow_mut().starts = Some(PathBuf::from("/shows/foyer"));
    d.open();
    assert!(!d.checked(names::START_WITH));
    assert!(d.says("starts foyer now"));

    d.computer.0.borrow_mut().refuses = Some("the startup folder cannot be written");
    d.click(names::START_WITH);
    assert!(d.says("the startup folder cannot be written"));
    assert!(!d.checked(names::START_WITH));

    d.computer.0.borrow_mut().refuses = None;
    d.click(names::START_WITH);
    assert!(d.checked(names::START_WITH));
    assert!(!d.says("the startup folder"));
    let set = d.computer.0.borrow().starts.clone();
    assert_eq!(set, Some(d.root()));
    assert!(!d.h.state().dirty(), "nothing of the project's");
    d.click(names::START_WITH);
    assert_eq!(d.computer.0.borrow().starts, None);
}

fn closed(h: &Harness<'_, App>) -> bool {
    let mut windows = h.output().viewport_output.values();
    windows.any(|v| v.commands.contains(&egui::ViewportCommand::Close))
}

/// Try it asks about edits first, with no way on that leaves them out. Saved, the editor closes into
/// the show.
#[test]
fn try_it_saves_first_and_then_closes_into_the_show() {
    let mut d = Desk::new("try");
    add(d.h.state_mut(), "checkerboard");
    d.open();
    d.click("Try it");
    assert!(d.there("Save changes to lobby before trying it?"));
    assert!(!d.there("Don't save"), "the show is what is saved");
    d.picture("try-unsaved.png");
    d.click("Cancel");
    assert!(!d.restart.asked() && !closed(&d.h));

    d.click("Try it");
    d.h.get_by_label("Save").click();
    let shut = (0..4).any(|_| {
        d.h.step();
        closed(&d.h)
    });
    assert!(shut);
    let asked = format!("{:?}", d.restart);
    assert!(asked.contains(supersilvia::kiosk::TRY), "{asked}");
    assert!(asked.contains("lobby"), "{asked}");
    let (_, graph, _) = Project::open(d.root()).unwrap();
    assert_eq!(graph.len(), 1);
}

/// With nothing unsaved it goes, and takes the decks along, which no edit marks.
#[test]
fn try_it_on_a_saved_project_goes_at_once() {
    let mut d = Desk::new("try-saved");
    let out = add(d.h.state_mut(), "output");
    d.save();
    d.put(Channel::A, out);
    d.open();
    d.h.get_by_label("Try it").click();
    let shut = (0..4).any(|_| {
        d.h.step();
        closed(&d.h)
    });
    assert!(shut && d.restart.asked());
    let (saved, ..) = Project::open(d.root()).unwrap();
    assert_eq!(saved.mixer().on(Channel::A), Some(out));
}

/// A project with no folder yet is asked for one, edits or none.
#[test]
fn try_it_on_a_project_with_no_folder_asks_for_one() {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1100.0, 860.0))
        .build_eframe(window::app);
    h.step();
    assert!(!h.state().dirty() && h.state().save_asks_for_a_folder());
    h.get_by_label("Project").click();
    h.run_steps(2);
    h.get_by_label("Run as installation…").click();
    h.run_steps(3);
    let switch = h.get_by_label(names::START_WITH).accesskit_node();
    assert!(switch.is_disabled(), "there is no folder to start");
    h.get_by_label("Try it").click();
    h.run_steps(3);
    assert!(h.query_by_label("Cancel").is_some());
    assert!(!h.state().restart_asked() && !closed(&h));
}

/// Another theme is as readable. With `SUPERSILVIA_TEST_PICTURES` set to a folder, each is a picture
/// in it.
#[test]
fn the_window_full_and_empty_is_the_same_size() {
    for theme in supersilvia::ui::theme::PRESETS
        .iter()
        .filter(|p| ["vapor", "vanilla", "honey"].contains(&p.key))
    {
        let preferences = || Preferences {
            theme: theme.theme,
            ..Preferences::default()
        };
        let foot = |d: &Desk<'_>| d.h.get_by_label("Try it").rect();
        let mut d = Desk::on(theme.key, preferences(), |_| {});
        d.open();
        let empty = foot(&d);
        d.picture(&format!("{}-empty.png", theme.key));
        drop(d);

        let mut d = Desk::on(theme.key, preferences(), |app| {
            camera(app, "/dev/desk");
            camera(
                app,
                "/dev/v4l/by-id/usb-A_Camera_With_A_Very_Long_Path-index0",
            );
            for slug in ["gamepad", "oscin", "audioin", "screencapture"] {
                add(app, slug);
            }
        });
        let long = "An unreasonably long name for a timeline that goes on past its column";
        let intro = d.timeline(long);
        let side = d.timeline("Side wall");
        d.put(Channel::A, intro);
        d.change(side, Change::OnOpen(true));
        let there = There {
            cameras: vec![("/dev/desk".to_owned(), "Logitech C920".to_owned())],
            sounds: vec![microphone()],
            ..There::default()
        };
        d.h.state_mut()
            .pretend_computer(vec![epson(), dell()], there);
        let gone = display("Barco F80-4K12", "HDMI-A-3", (2560, 1600));
        d.h.state_mut().set_installation(|i| {
            i.screens = [
                (epson(), Shows::Mix),
                (dell(), Shows::Output(side)),
                (gone, Shows::Mix),
            ]
            .map(|(display, shows)| Screen { display, shows })
            .into();
        });
        d.computer.0.borrow_mut().refuses = Some("the startup folder cannot be written: denied");
        d.open();
        d.click(names::START_WITH);
        d.click(names::DAILY);
        d.type_time("half past");
        d.h.run_steps(2);
        assert_eq!(foot(&d), empty, "no row moves another");
        d.picture(&format!("{}-full.png", theme.key));
    }
}
