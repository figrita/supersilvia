// SPDX-License-Identifier: AGPL-3.0-or-later

//! The show of an installation: the ordinary app with the editor put away, started by the keeper
//! (`crate::kiosk`).
//!
//! The window is the mix and nothing else, whole, with bars where its shape is not the screen's.
//! Where the project says which display shows what, this window is on one of them and each of the
//! others has a picture window (`render::picture`, `Ask::Screens`). There is no menu, no cursor, no toast and no question. What the editor would ask has one
//! answer each, and what it would say goes into the log: a last run that closed unexpectedly is
//! noted, edits that were never saved are left in the project's autosave and not shown, the
//! project's devices are on, since whoever started an installation chose its project, the Main
//! Input's among them ([`crate::maininput::MainInput::in_a_show`]), and a close closes.
//!
//! **Nothing is saved.** No autosave is written, and neither the project nor the preferences. A
//! control moved over MIDI or OSC stays where it was put until the show is started again.

mod remote;

use super::App;
use crate::graph::NodeId;
use crate::installation::Shows;
pub use crate::kiosk::LEAVE_S;
use crate::kiosk::{Beat, Pulse};
use crate::project;
use crate::render::picture::{Ask, OnDisplay, Shown};
use eframe::egui;
use std::collections::BTreeSet;
use std::path::Path;

/// The show's own state, while the app is one.
pub(super) struct Kiosk {
    pulse: Pulse,
    /// The app's own window, as its keeper watches it.
    beat: Beat,
    /// When `Escape` went down, on the frame's clock, while it is held.
    leaving: Option<f64>,
    screens: Screens,
    /// Where the project lets a show controller ask things of the show.
    remote: Option<remote::Remote>,
}

/// Which window is on which display.
#[derive(Default)]
struct Screens {
    /// What each screen of the project shows, by its place in the project's list. Only those that
    /// show something: with none, the show is the mix on the display it opens on.
    shown: Vec<(usize, Shown)>,
    /// The displays as last told of, by [`super::show::Show::displays_told`].
    told: u64,
    /// The screen the app's own window is.
    own: Option<usize>,
    /// The display the app's own window has yet to be moved to.
    going: Option<crate::installation::Display>,
    /// The picture windows.
    others: Vec<OnDisplay>,
    /// The screens whose display is not there, as the log has it.
    missing: BTreeSet<usize>,
}

impl Screens {
    /// What the app's own window shows: its screen, or the first there is where no display of
    /// the project's is there. `None` is black, until the displays are known.
    fn own(&self) -> Option<Shown> {
        let (_, first) = self.shown.first().copied().unwrap_or((0, Shown::Mix));
        if self.shown.is_empty() {
            return Some(first);
        }
        let own = self.shown.iter().find(|(i, _)| Some(*i) == self.own);
        own.map(|(_, shown)| *shown)
            .or((self.told > 0).then_some(first))
    }
}

impl App {
    /// Be the show of the project at `path`, and tell `pulse` of every picture and frame.
    ///
    /// # Errors
    /// The project could not be opened, in words for the log.
    pub fn show_as_kiosk(&mut self, path: &Path, pulse: Pulse) -> Result<(), String> {
        if let Some(last) = crate::app::crashlog::last_run() {
            let why = last.why.as_deref().unwrap_or("it wrote no reason");
            log::warn!("the last run closed unexpectedly: {why}");
        }
        let root = project::enclosing(path)
            .ok_or_else(|| format!("{} is not a project", path.display()))?;
        self.open_project(root.clone());
        if !self.project.is_at(&root) {
            return Err(self.media.status().to_owned());
        }
        if self.recovery.take().is_some() {
            log::warn!("edits that were never saved are in the project's autosave, and not shown");
        }
        self.warn_of_still_timelines();
        self.devices = super::devices::Devices::default();
        self.project.show_main_input();
        let beats = pulse.clone();
        self.link.host().live().watch(move || beats.drew());
        let remote = self.project.installation().remote;
        let screens = Screens {
            shown: self.shown_screens(),
            ..Screens::default()
        };
        self.kiosk = Some(Kiosk {
            beat: pulse.window(),
            remote: remote.then(|| remote::Remote::new(&pulse)),
            pulse,
            leaving: None,
            screens,
        });
        Ok(())
    }

    /// What each screen of the project shows, where it shows anything there is.
    fn shown_screens(&self) -> Vec<(usize, Shown)> {
        let screens = self.project.installation().screens.iter().enumerate();
        screens
            .filter_map(|(i, screen)| match screen.shows {
                Shows::Nothing => None,
                Shows::Mix => Some((i, Shown::Mix)),
                Shows::Output(node) => {
                    let there = self.doc.graph().get(node).is_some_and(|n| n.def.is_output);
                    if !there {
                        let display = screen.display.label();
                        log::warn!("{display} shows an Output that is not in the project");
                    }
                    there.then_some((i, Shown::Node { node, port: None }))
                }
            })
            .collect()
    }

    /// Every Output an installation shows on a display of its own.
    pub(super) fn kiosk_outputs(&self) -> BTreeSet<NodeId> {
        let shown = self.kiosk.iter().flat_map(|k| &k.screens.shown);
        shown.filter_map(|(_, shown)| shown.node()).collect()
    }

    /// What an installation's windows show: the app's own, and each picture window beside it.
    pub fn kiosk_windows(&self) -> (Option<Shown>, &[OnDisplay]) {
        (self.kiosk.as_ref()).map_or((None, &[]), |k| (k.screens.own(), &k.screens.others))
    }

    /// Put each screen of the project on its display, whenever the displays change.
    ///
    /// The app's own window keeps the screen it has while its display is there, and else takes the
    /// first that is, since it is the one window that cannot close. The rest are picture windows.
    fn lay_out(&mut self) {
        let told = self.show.displays_told;
        let Some(kiosk) = &mut self.kiosk else {
            return;
        };
        let screens = &mut kiosk.screens;
        if screens.shown.is_empty() || screens.told == told {
            return;
        }
        screens.told = told;
        let displays = &self.show.displays;
        let installation = self.project.installation();
        let matched = installation.matched(displays);
        let there = |i: usize| matched.get(i).copied().flatten().map(|d| &displays[d]);
        for &(i, _) in &screens.shown {
            let name = installation.screens[i].display.label();
            if there(i).is_some() {
                if screens.missing.remove(&i) {
                    log::info!("{name} is there again");
                }
            } else if screens.missing.insert(i) {
                log::warn!("{name} is not connected: its picture waits for it");
            }
        }
        let present = |own: &usize| there(*own).is_some();
        screens.own = (screens.own.filter(present))
            .or_else(|| screens.shown.iter().map(|(i, _)| *i).find(present));
        // Asked again whenever the displays change, since a desktop moves the windows of a
        // display that goes, and may not bring them back.
        screens.going = screens.own.and_then(there).cloned();
        screens.others = (screens.shown.iter())
            .filter(|(i, _)| Some(*i) != screens.own)
            .filter_map(|&(i, picture)| {
                let display = there(i)?.clone();
                Some(OnDisplay { display, picture })
            })
            .collect();
        self.pictures.send(Ask::Screens {
            screens: screens.others.clone(),
            pulse: kiosk.pulse.clone(),
        });
    }

    /// Where no display can be told of there are no picture windows either: one screen, on the
    /// display the app opened on.
    fn one_screen(&mut self) {
        let Some(why) = self.pictures.why_not() else {
            return;
        };
        if let Some(kiosk) = &mut self.kiosk
            && !kiosk.screens.shown.is_empty()
            && kiosk.screens.told == 0
        {
            log::warn!("only the first of the project's screens is shown: {why}");
            kiosk.screens.told = 1;
            self.show.displays_told = 1;
        }
    }

    /// Move the app's own window to its display, once winit has heard of it.
    fn go_to_display(&mut self, ui: &egui::Ui, frame: &eframe::Frame) {
        let Some(kiosk) = &mut self.kiosk else {
            return;
        };
        let monitor = (kiosk.screens.going.as_ref())
            .and_then(|display| crate::render::picture::monitor(frame, display));
        if let Some(monitor) = monitor {
            kiosk.screens.going = None;
            ui.send_viewport_cmd(egui::ViewportCommand::SetMonitor(monitor));
        }
    }

    /// Say in the log which timelines on a screen will stand still, since nobody is there to press
    /// play. They are left as they were saved: one may be waiting for a sensor.
    fn warn_of_still_timelines(&self) {
        let names = self.output_names();
        for (id, still) in self.still_timelines() {
            let name = names.iter().find(|(output, _)| *output == id);
            let name = name.map_or("", |(_, name)| name);
            log::warn!("the timeline {name} {}", still.will());
        }
    }

    /// Whether the app is an installation's show.
    pub fn is_kiosk(&self) -> bool {
        self.kiosk.is_some()
    }

    /// The show's frame, in place of the editor's: after the tick has been read, and all of what
    /// is painted.
    pub(super) fn kiosk_frame(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        // Nothing brings the synth's thread back in the same run: see `app::stopped`.
        if self.synth_stopped() {
            log::error!("the synth thread has stopped");
            std::process::exit(1);
        }
        for text in self.media.take_unheard() {
            log::warn!("{text}");
        }
        self.obey_remote();
        self.poll_pictures();
        self.one_screen();
        self.lay_out();
        self.go_to_display(ui, frame);
        let (own, others) = self.kiosk_windows();
        // The mix is the size of the window it is in wherever it goes by the canvas's or the
        // display's.
        let rect = ui.ctx().content_rect();
        let size = rect.size() * ui.ctx().pixels_per_point();
        let elsewhere = others.iter().find(|o| o.picture == Shown::Mix);
        let pixels = match elsewhere.filter(|_| own != Some(Shown::Mix)) {
            Some(other) => other.display.size,
            None => (size.x.round() as u32, size.y.round() as u32),
        };
        if pixels.0 > 0 && pixels.1 > 0 {
            self.mix_viewport = pixels;
            self.mix_display = Some(pixels);
        }
        self.publish_plan();
        self.set_pointer(crate::pointer::Surface::Preview, None);
        self.set_pointer(crate::pointer::Surface::Canvas, None);
        ui.painter().rect_filled(rect, 0.0, egui::Color32::BLACK);
        if let Some(callback) = own.and_then(|own| self.whole(own, rect)) {
            ui.painter().add(callback);
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        self.send_out();
        self.leave_on_escape(ui);
        if let Some(kiosk) = &self.kiosk {
            kiosk.beat.painted();
        }
    }

    fn leave_on_escape(&mut self, ui: &egui::Ui) {
        let (held, now) = ui.input(|i| (i.key_down(egui::Key::Escape), i.time));
        let Some(kiosk) = &mut self.kiosk else {
            return;
        };
        if !held {
            kiosk.leaving = None;
            return;
        }
        let since = *kiosk.leaving.get_or_insert(now);
        if now - since >= LEAVE_S && !self.closing {
            log::info!("Escape was held: leaving");
            self.closing = true;
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Device;
    use crate::audio::steady::{bench, stopped_says};
    use crate::graph::{NodeId, PortRef};
    use crate::maininput::AudioSource;
    use crate::ui::maininput::MainInputAction;
    use std::time::{Duration, Instant};

    const USB: &str = "usb-interface";

    /// Tick a machine that is heard wherever it is plugged in, until `done`.
    fn until(app: &mut App, bench: &bench::Bench, what: &str, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(app) {
            assert!(Instant::now() < deadline, "{what}");
            bench.sound();
            app.publish_plan();
            let started = Instant::now();
            app.tick(1.0 / 60.0);
            assert!(started.elapsed() < Duration::from_millis(500), "it waited");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A project that hears the Main Input and an Audio In node, saved.
    fn saved(name: &str) -> (std::path::PathBuf, NodeId) {
        let dir = std::env::temp_dir().join(format!("ssv-sound-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("friday");
        let mut app = App::headless();
        app.new_project(root.clone());
        let workspace = app.graph().default_workspace();
        app.apply(crate::Command::AddNode {
            slug: "audioin",
            at: emath::Pos2::ZERO,
            workspace,
        })
        .unwrap();
        let node = app.graph().iter().map(|(id, _)| id).max().unwrap();
        let device = Device::Pulse { name: USB.into() };
        app.handle_main_input(MainInputAction::SetAudio(AudioSource::Live { device }));
        app.save_project().unwrap();
        (root, node)
    }

    /// **A show that starts before its sound inputs are there hears them once they are, and again
    /// after a cable was out**: the Main Input's and an Audio In's both. None chosen by a hand stays
    /// off, though the device is there.
    #[test]
    fn a_shows_sound_inputs_come_back() {
        let bench = bench::install();
        let (root, node) = saved("back");
        let mut app = App::headless();
        app.show_as_kiosk(&root, Pulse::default()).unwrap();
        let level = move |app: &App| {
            let level = app.snapshot().uniforms.get(&PortRef::new(node, "level"));
            level.copied().unwrap_or_default()
        };
        let main = |app: &App| app.snapshot().main_input.analysis.rms;
        let missing = |app: &App| {
            app.snapshot().main_input.error.is_some() && app.snapshot().faults.contains_key(&node)
        };
        until(&mut app, &bench, "said to be missing", missing);
        assert_eq!((level(&app), main(&app)), (0.0, 0.0));

        let heard = |app: &App| level(app) > 0.1 && main(app) > 0.1 && !missing(app);
        for round in ["appeared", "plugged in again"] {
            bench.plug(USB);
            bench.plug("default");
            until(&mut app, &bench, round, heard);
            bench.unplug(USB);
            bench.unplug("default");
            until(&mut app, &bench, "pulled out", missing);
            let error = app.snapshot().main_input.error.clone();
            assert_eq!(error.as_deref(), Some(&*stopped_says(USB)));
            assert_eq!((level(&app), main(&app)), (0.0, 0.0));
        }

        app.handle_main_input(MainInputAction::SetAudio(AudioSource::None));
        bench.plug(USB);
        bench.plug("default");
        let asked = |name: &str| bench.asked().iter().filter(|n| *n == name).count();
        until(&mut app, &bench, "the node's alone", |app| level(app) > 0.1);
        let before = asked(USB);
        let since = Instant::now();
        until(&mut app, &bench, "a try's time", |_| {
            since.elapsed() > crate::audio::steady::AGAIN + Duration::from_millis(300)
        });
        assert_eq!(asked(USB), before, "None is not opened");
        assert_eq!(main(&app), 0.0);
        std::fs::remove_dir_all(root.parent().unwrap()).ok();
    }
}
