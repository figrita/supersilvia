// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's half of Project ▸ Run as installation…: what its window is drawn from, and what a
//! hand on it does. The window is `ui/installation.rs`, and the show it sets up `app/kiosk.rs`.
//!
//! **What it sets is the project's and is saved with it, and changing it leaves the project
//! unsaved.** It is no undo step, as the mixer is none. But a deck is seen to be wrong the next time
//! the project opens, and a display that nobody saved is a dark projector on site, so this one says so
//! and is asked about. The autosave has it too.
//!
//! **Starting with the computer is the computer's**, and goes through [`Autostart`]; an app that was
//! not handed the machine's own, as every test's is not, keeps the answer to itself.
//!
//! **Trying it closes the editor.** The show needs the cameras, the GPU's memory, OSC's port and the
//! project's lock, and a process that has ended holds none of them on any system. So *Try it* is a
//! restart (`app::restart`) into [`crate::kiosk::try_out`], which runs the keeper as `--kiosk` does
//! and starts the editor on the same project once the show has been left. What it costs is the undo
//! history.

use super::App;
use super::leaving::Pending;
use crate::audio::Device;
use crate::graph::{Graph, NodeId};
use crate::installation::{Display, Installation, Screen, Shows};
use crate::mixer::Channel;
use crate::nodes::device::{Need, needs};
use crate::project::Project;
use crate::ui::installation::{
    Here, Input, InstallationAction, InstallationView, ScreenRow, Starts, StillRow, Which,
};
use eframe::egui;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// The time the daily restart is offered at.
const EARLY: &str = "04:00";

/// The project this computer shows when it starts.
pub trait Autostart {
    fn project(&self) -> Option<PathBuf>;

    /// # Errors
    /// Why it could not be set, in words for the window.
    fn set(&mut self, project: Option<&Path>) -> Result<(), String>;
}

/// The computer's own setting.
pub struct Real;

impl Autostart for Real {
    fn project(&self) -> Option<PathBuf> {
        crate::platform::autostart::project()
    }

    fn set(&mut self, project: Option<&Path>) -> Result<(), String> {
        crate::platform::autostart::set(project)
    }
}

/// One that lasts as long as the app and starts nothing.
#[derive(Default)]
struct Pretend(Option<PathBuf>);

impl Autostart for Pretend {
    fn project(&self) -> Option<PathBuf> {
        self.0.clone()
    }

    fn set(&mut self, project: Option<&Path>) -> Result<(), String> {
        self.0 = project.map(Path::to_path_buf);
        Ok(())
    }
}

/// What is plugged into this computer, as the last listings have it.
#[derive(Debug, Clone, Default)]
pub struct There {
    /// Each camera's ID and name.
    pub cameras: Vec<(String, String)>,
    /// The sound inputs, and what this computer plays.
    pub sounds: Vec<crate::audio::device::Listed>,
    /// The MIDI sources, by name.
    pub midi: Vec<String>,
    /// The Gamepad nodes that have a controller.
    pub pads: BTreeSet<NodeId>,
    pub ndi: Vec<String>,
    pub syphon: Vec<String>,
    /// Whether OSC's port would not open.
    pub deaf: bool,
}

/// The window's own state.
pub(super) struct Desk {
    window: bool,
    autostart: Box<dyn Autostart>,
    /// What that last said, read when the window opens and after a change.
    starts: Option<PathBuf>,
    starts_error: Option<String>,
    /// The time last set, for the switch to come back to, and what was typed in its place that is no
    /// time.
    time: String,
    wrong: Option<String>,
    /// Counts the changes to the project's installation, for the autosave.
    changes: u64,
    /// What a test says is here.
    displays: Option<Vec<Display>>,
    there: Option<There>,
}

impl Default for Desk {
    fn default() -> Self {
        Self {
            window: false,
            autostart: Box::new(Pretend::default()),
            starts: None,
            starts_error: None,
            time: EARLY.to_owned(),
            wrong: None,
            changes: 0,
            displays: None,
            there: None,
        }
    }
}

impl Desk {
    pub(super) fn window_open(&self) -> bool {
        self.window
    }

    pub(super) fn open(&mut self) {
        if !self.window {
            self.window = true;
            self.starts = self.autostart.project();
        }
    }

    pub(super) fn close(&mut self) {
        self.window = false;
        self.starts_error = None;
        self.wrong = None;
    }

    /// Another project is on screen.
    pub(super) fn another_project(&mut self) {
        EARLY.clone_into(&mut self.time);
        self.starts_error = None;
        self.wrong = None;
    }

    pub(super) fn changes(&self) -> u64 {
        self.changes
    }
}

/// A timeline that is shown and does not go on by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Still {
    /// *Play on open* is off.
    Stands,
    /// *Loop* is off.
    Ends,
}

impl Still {
    pub(super) fn will(self) -> &'static str {
        match self {
            Self::Stands => "stands still: Play on open is off",
            Self::Ends => "plays once and stops: Loop is off",
        }
    }
}

/// Whether a display present is the saved one, with how many left there have its name.
type Rule<'a> = &'a dyn Fn(&Display, &Display, usize) -> bool;

/// Which of the displays `present` each saved screen's is.
fn matched(installation: &Installation, present: &[Display]) -> Vec<Option<usize>> {
    let screens = &installation.screens;
    let mut found = vec![None; screens.len()];
    let same = |a: &str, b: &str| !a.is_empty() && a == b;
    let rules: [Rule<'_>; 3] = [
        &|a, b, _| {
            (&a.name, &a.socket) == (&b.name, &b.socket)
                && !(a.name.is_empty() && a.socket.is_empty())
        },
        &|a, b, alike| same(&a.name, &b.name) && alike == 1,
        &|a, b, _| same(&a.socket, &b.socket),
    ];
    for rule in rules {
        for (i, screen) in screens.iter().enumerate() {
            if found[i].is_some() {
                continue;
            }
            let free = |p: &usize| !found.contains(&Some(*p));
            let left = (0..present.len()).filter(free);
            let alike = left
                .clone()
                .filter(|p| same(&present[*p].name, &screen.display.name))
                .count();
            found[i] = left
                .into_iter()
                .find(|p| rule(&screen.display, &present[*p], alike));
        }
    }
    found
}

/// What a display is called, the one at `place` among several.
fn display_name(display: &Display, place: usize) -> String {
    [&display.name, &display.socket]
        .into_iter()
        .find(|name| !name.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("Display {}", place + 1))
}

/// Its socket, where that is not what it is called, and its size.
fn about(display: &Display) -> String {
    let (w, h) = display.size;
    if display.name.is_empty() || display.socket.is_empty() {
        format!("{w}×{h}")
    } else {
        format!("{} · {w}×{h}", display.socket)
    }
}

/// A row for each display present, and then one for each saved screen whose display is not.
fn screen_rows(installation: &Installation, present: &[Display]) -> Vec<ScreenRow> {
    let matched = matched(installation, present);
    let here = present.iter().enumerate().map(|(i, display)| {
        let saved = matched.iter().position(|m| *m == Some(i));
        ScreenRow {
            which: Which::Here(i),
            name: display_name(display, i),
            about: about(display),
            shows: saved.map_or(Shows::Nothing, |s| installation.screens[s].shows),
        }
    });
    let saved = installation.screens.iter().zip(&matched).enumerate();
    let away = saved
        .filter(|(_, (_, found))| found.is_none())
        .map(|(i, (screen, _))| ScreenRow {
            which: Which::Away(i),
            name: display_name(&screen.display, i),
            about: about(&screen.display),
            shows: screen.shows,
        });
    here.chain(away).collect()
}

/// The display at `place` shows this, whatever it showed. With nothing to show it is no
/// screen of the show's.
fn show_on(installation: &mut Installation, present: &[Display], place: usize, shows: Shows) {
    let Some(display) = present.get(place) else {
        return;
    };
    let saved = matched(installation, present)
        .iter()
        .position(|m| *m == Some(place));
    match (saved, shows) {
        (Some(i), Shows::Nothing) => drop(installation.screens.remove(i)),
        (None, Shows::Nothing) => {}
        (Some(i), shows) => {
            installation.screens[i] = Screen {
                display: display.clone(),
                shows,
            };
        }
        (None, shows) => installation.screens.push(Screen {
            display: display.clone(),
            shows,
        }),
    }
}

/// What the project uses of this computer, each once, and whether it is there.
fn inputs(
    project: &Project,
    graph: &Graph,
    there: &There,
    osc: crate::osc::Settings,
) -> Vec<Input> {
    use crate::maininput::{AudioSource, VideoSource};
    let named = |list: &[String], name: &str| Here::from(list.iter().any(|n| n == name));
    let camera = |device: &str| {
        let listed = there.cameras.iter().find(|(id, _)| id == device);
        let name = listed.map_or(device, |(_, name)| name).to_owned();
        (name, Here::from(listed.is_some()))
    };
    let any_camera = || ("Any camera".to_owned(), (!there.cameras.is_empty()).into());
    let default_sound = || {
        let here = there.sounds.iter().any(|s| !s.monitor);
        ("The default input".to_owned(), Here::from(here))
    };
    let mut found = BTreeSet::new();
    let mut add = |kind, name: String, here| {
        found.insert(Input { kind, name, here });
    };
    for (id, need) in graph.iter().filter_map(|(id, n)| Some((id, needs(n)?))) {
        match need {
            Need::AnyCamera => {
                let (name, here) = any_camera();
                add("Camera", name, here);
            }
            Need::Camera(device) => {
                let (name, here) = camera(device);
                add("Camera", name, here);
            }
            Need::Sound => {
                let (name, here) = default_sound();
                add("Sound", name, here);
            }
            Need::Screen => add(
                "Screen",
                "Screen Capture".to_owned(),
                Here::Never("asks which screen at every start"),
            ),
            Need::Ndi(name) => add("NDI", name.to_owned(), named(&there.ndi, name)),
            Need::Syphon(name) => {
                let kind = crate::platform::syphon::NAME;
                add(kind, name.to_owned(), named(&there.syphon, name));
            }
            Need::Gamepad(which) => {
                add("Gamepad", which.to_owned(), there.pads.contains(&id).into());
            }
            Need::Osc => {
                let from = if osc.network {
                    "from the network"
                } else {
                    "from this computer"
                };
                let name = format!("Port {}, {from}", osc.port);
                add("OSC", name, (!there.deaf).into());
            }
        }
    }
    // As it is saved: the editor opens with its camera and live sound off, and the show has them on.
    let main = project.main_input_saved();
    match &main.video {
        VideoSource::Camera { device } if device == "test" => {}
        VideoSource::Camera { device } => {
            let (name, here) = match device.as_str() {
                "" | "auto" => any_camera(),
                id => camera(id),
            };
            add("Camera", name, here);
        }
        VideoSource::Screen => add(
            "Screen",
            "Main Input".to_owned(),
            Here::Never("stays off in the show"),
        ),
        VideoSource::Ndi { source, .. } => {
            add("NDI", source.clone(), named(&there.ndi, source));
        }
        VideoSource::Syphon { server, .. } => {
            let kind = crate::platform::syphon::NAME;
            add(kind, server.clone(), named(&there.syphon, server));
        }
        VideoSource::None | VideoSource::File { .. } => {}
    }
    if let AudioSource::Live { device } = &main.audio {
        let (name, here) = match device {
            Device::Default => default_sound(),
            system if system.is_system() => {
                let here = there.sounds.iter().any(|s| s.monitor);
                ("What this computer plays".to_owned(), here.into())
            }
            Device::Pulse { name } => {
                let listed = there.sounds.iter().find(|s| s.device == *device);
                let name = listed.map_or(name, |s| &s.label).clone();
                (name, listed.is_some().into())
            }
        };
        add("Sound", name, here);
    }
    if project.midi().live(graph).next().is_some() {
        let name = if there.midi.is_empty() {
            "Any controller".to_owned()
        } else {
            there.midi.join(", ")
        };
        add("MIDI", name, (!there.midi.is_empty()).into());
    }
    found.into_iter().collect()
}

impl From<bool> for Here {
    fn from(here: bool) -> Self {
        if here { Self::Yes } else { Self::No }
    }
}

impl App {
    /// Let the window set what this computer starts, which `main` alone does.
    pub fn use_autostart(&mut self, autostart: Box<dyn Autostart>) {
        self.installation.autostart = autostart;
    }

    /// **For tests.** The displays and the devices the window is to find, in place of the machine's.
    #[doc(hidden)]
    pub fn pretend_computer(&mut self, displays: Vec<Display>, there: There) {
        self.installation.displays = Some(displays);
        self.installation.there = Some(there);
    }

    /// The project's installation, as it is set.
    pub fn installation(&self) -> &Installation {
        self.project.installation()
    }

    /// Every Output the show puts on a screen: the mix's, where a screen shows the mix or none is
    /// set, and each screen's own.
    fn shown_outputs(&self) -> Vec<NodeId> {
        let screens = &self.project.installation().screens;
        let mixed = screens.is_empty() || screens.iter().any(|s| s.shows == Shows::Mix);
        let decks = [Channel::A, Channel::B].map(|c| self.project.mixer().on(c));
        let own = screens.iter().map(|s| match s.shows {
            Shows::Output(id) => Some(id),
            Shows::Nothing | Shows::Mix => None,
        });
        let mut outputs = Vec::new();
        for id in decks.into_iter().filter(|_| mixed).chain(own).flatten() {
            if !outputs.contains(&id) {
                outputs.push(id);
            }
        }
        outputs
    }

    /// The timelines the show puts on a screen that will not go on by themselves. They are left as
    /// they are: one may be waiting for a sensor.
    pub(super) fn still_timelines(&self) -> Vec<(NodeId, Still)> {
        let still = |id: NodeId| {
            let timeline = self.doc.graph().get(id)?.timeline()?;
            if !timeline.on_open {
                Some((id, Still::Stands))
            } else if !timeline.looping {
                Some((id, Still::Ends))
            } else {
                None
            }
        };
        self.shown_outputs().into_iter().filter_map(still).collect()
    }

    /// Every Output by a name of its own: the one it is sent under where a hand gave it one, or its
    /// workspace's, and its number too where two would read the same.
    pub(super) fn output_names(&self) -> Vec<(NodeId, String)> {
        let graph = self.doc.graph();
        let open = self.open_workspaces();
        let outputs = graph.iter().filter(|(_, n)| n.def.is_output);
        let mut names: Vec<(NodeId, String)> = outputs
            .map(|(id, node)| {
                let sent = crate::nodes::output::send_name(id, node);
                if sent != crate::nodes::output::default_name(id) {
                    return (id, sent);
                }
                let home = graph.home_of(id, None, open);
                let name = home.and_then(|w| Some(graph.workspace(w)?.name.clone()));
                (id, name.unwrap_or(sent))
            })
            .collect();
        let mut uses: HashMap<String, usize> = HashMap::new();
        for (_, name) in &names {
            *uses.entry(name.clone()).or_default() += 1;
        }
        for (id, name) in &mut names {
            if uses[name.as_str()] > 1 {
                *name = format!("{name} · Output {id}");
            }
        }
        names
    }

    fn installation_displays(&self) -> Vec<Display> {
        let pretend = self.installation.displays.clone();
        pretend.unwrap_or_else(|| self.displays().to_vec())
    }

    /// What is plugged in, off the listings the editor has already: nothing is opened to find out.
    fn there(&self, graph: &Graph) -> There {
        if let Some(there) = &self.installation.there {
            return there.clone();
        }
        let snapshot = self.link.snapshot();
        let sources = self.midi.sources();
        let needs = |want: fn(&Need<'_>) -> bool| {
            graph
                .iter()
                .filter(move |(_, n)| needs(n).is_some_and(|need| want(&need)))
                .map(|(id, _)| id)
        };
        let has_pad = |id: &NodeId| {
            let status = snapshot.notes.get(id).map(|n| n.text.as_str());
            status.is_some_and(crate::gamepad::is_name)
        };
        There {
            cameras: snapshot.main_input.cameras.clone(),
            sounds: snapshot.main_input.devices.clone(),
            midi: sources
                .into_iter()
                .filter(|s| s.connected)
                .map(|s| s.name)
                .collect(),
            pads: needs(|n| matches!(n, Need::Gamepad(_)))
                .filter(has_pad)
                .collect(),
            // The first ask starts NDI's search of the network, so only a project that takes a
            // picture from it asks.
            ndi: if self.takes_ndi(graph) {
                crate::video::ndi::labels()
            } else {
                Vec::new()
            },
            syphon: crate::video::syphon::labels(),
            deaf: needs(|n| matches!(n, Need::Osc)).any(|id| snapshot.faults.contains_key(&id)),
        }
    }

    fn takes_ndi(&self, graph: &Graph) -> bool {
        let from = crate::maininput::VideoSource::taken;
        let main = from(&self.project.main_input().video).map(|(device, _)| device);
        main == Some(crate::nodes::device::Device::FromNdi)
            || graph
                .iter()
                .any(|(_, n)| matches!(needs(n), Some(Need::Ndi(_))))
    }

    fn installation_view(&self) -> InstallationView<'_> {
        let desk = &self.installation;
        let graph = self.doc.graph();
        let installation = self.project.installation();
        let outputs = self.output_names();
        let name_of = |id: NodeId| {
            let named = outputs.iter().find(|(output, _)| *output == id);
            named.map_or_else(String::new, |(_, name)| name.clone())
        };
        let stills = self.still_timelines().into_iter();
        let stills = stills
            .map(|(node, still)| StillRow {
                node,
                name: name_of(node),
                will: still.will(),
            })
            .collect();
        let starts = match &desk.starts {
            _ if self.home == super::Home::Scratch => Starts::Unsaved,
            None => Starts::Nothing,
            Some(root) if self.project.is_at(root) => Starts::This,
            Some(root) => Starts::Another(super::files::name_of(root)),
        };
        let time = installation.restart_at.as_ref().unwrap_or(&desk.time);
        InstallationView {
            screens: screen_rows(installation, &self.installation_displays()),
            inputs: inputs(
                &self.project,
                graph,
                &self.there(graph),
                self.prefs.get().osc(),
            ),
            stills,
            starts,
            starts_error: desk.starts_error.as_deref(),
            daily: installation.restart_at.is_some(),
            time: desk.wrong.as_ref().unwrap_or(time),
            time_wrong: desk.wrong.is_some(),
            remote: installation.remote,
            outputs,
        }
    }

    /// The window, while it is open.
    pub(super) fn show_installation(&mut self, ui: &egui::Ui) {
        if !self.installation.window {
            return;
        }
        let view = self.installation_view();
        let windows = &self.prefs.get().windows;
        let actions = crate::ui::installation::show(ui.ctx(), &view, &self.theme, windows);
        for action in actions {
            self.handle_installation(ui, action);
        }
    }

    fn handle_installation(&mut self, ui: &egui::Ui, action: InstallationAction) {
        use InstallationAction as A;
        match action {
            A::Show { display, shows } => {
                let present = self.installation_displays();
                self.set_installation(|i| show_on(i, &present, display, shows));
            }
            A::Give { screen, display } => {
                let present = self.installation_displays();
                self.set_installation(|i| {
                    if screen < i.screens.len() {
                        let shows = i.screens.remove(screen).shows;
                        show_on(i, &present, display, shows);
                    }
                });
            }
            A::Remove { screen } => self.set_installation(|i| {
                if screen < i.screens.len() {
                    i.screens.remove(screen);
                }
            }),
            A::LookAgain => {
                self.link.send(crate::synth::Msg::ForgetDevices);
                self.midi.rescan();
            }
            A::GoTo(node) => {
                if let Some(workspace) = self.home_of(node) {
                    self.navigate_to(workspace, node);
                }
            }
            A::StartWithComputer(on) => {
                let root = on.then(|| self.project.root().to_path_buf());
                let desk = &mut self.installation;
                desk.starts_error = desk.autostart.set(root.as_deref()).err();
                desk.starts = desk.autostart.project();
            }
            A::RestartDaily(on) => {
                self.installation.wrong = None;
                let time = on.then(|| self.installation.time.clone());
                self.set_installation(|i| i.restart_at = time);
            }
            A::RestartAt(typed) => {
                let typed = typed.trim();
                let Some(time) = crate::kiosk::time_of_day(typed) else {
                    self.installation.wrong = Some(typed.to_owned());
                    return;
                };
                let time = time.strftime("%H:%M").to_string();
                self.installation.wrong = None;
                self.installation.time.clone_from(&time);
                self.set_installation(|i| i.restart_at = Some(time));
            }
            A::Remote(on) => self.set_installation(|i| i.remote = on),
            A::TryIt => self.guarded(ui, Pending::TryIt),
            A::Close => self.installation.close(),
        }
    }

    /// Change how the project is run as an installation, which leaves it unsaved until it is saved.
    pub fn set_installation(&mut self, change: impl FnOnce(&mut Installation)) {
        let was = self.project.installation().clone();
        change(self.project.installation_mut());
        if *self.project.installation() != was {
            self.installation.changes += 1;
            // Edits given up before this did not have it among them.
            self.discarded = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(name: &str, socket: &str) -> Display {
        Display {
            name: name.to_owned(),
            socket: socket.to_owned(),
            size: (1920, 1080),
        }
    }

    fn installation(displays: &[Display]) -> Installation {
        let screens = displays.iter().map(|display| Screen {
            display: display.clone(),
            shows: Shows::Mix,
        });
        Installation {
            screens: screens.collect(),
            ..Installation::default()
        }
    }

    /// The same maker in the same socket, then the only one of its name, then the socket.
    #[test]
    fn a_saved_screen_finds_its_display() {
        let (epson, dell) = (display("Epson", "HDMI-1"), display("Dell", "DP-1"));
        let saved = installation(&[epson.clone(), dell.clone()]);
        assert_eq!(matched(&saved, &[dell, epson.clone()]), [Some(1), Some(0)]);
        let moved = display("Epson", "HDMI-2");
        assert_eq!(matched(&saved, &[moved]), [Some(0), None]);
        let other = display("Sony", "HDMI-1");
        assert_eq!(matched(&saved, &[other]), [Some(0), None]);
        // Two of one kind, neither in its socket: which it is cannot be said.
        let two = [display("Epson", "HDMI-2"), display("Epson", "HDMI-3")];
        assert_eq!(matched(&saved, &two), [None, None]);
        assert_eq!(matched(&saved, &[Display::default()]), [None, None]);
    }

    #[test]
    fn a_display_shows_one_thing_and_nothing_is_no_screen() {
        let here = [display("Epson", "HDMI-1"), display("Dell", "DP-1")];
        let mut set = Installation::default();
        show_on(&mut set, &here, 0, Shows::Mix);
        show_on(&mut set, &here, 0, Shows::Output(NodeId(3)));
        show_on(&mut set, &here, 1, Shows::Mix);
        show_on(&mut set, &here, 9, Shows::Mix);
        let shows: Vec<Shows> = set.screens.iter().map(|s| s.shows).collect();
        assert_eq!(shows, [Shows::Output(NodeId(3)), Shows::Mix]);
        show_on(&mut set, &here, 0, Shows::Nothing);
        show_on(&mut set, &here, 1, Shows::Nothing);
        assert!(set.is_unset());
    }
}
