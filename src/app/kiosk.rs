// SPDX-License-Identifier: AGPL-3.0-or-later

//! The show of an installation: the ordinary app with the editor put away, started by the keeper
//! (`crate::kiosk`).
//!
//! The window is the mix and nothing else, whole, with bars where its shape is not the screen's.
//! There is no menu, no cursor, no toast and no question. What the editor would ask has one
//! answer each, and what it would say goes into the log: a last run that closed unexpectedly is
//! noted, edits that were never saved are left in the project's autosave and not shown, the
//! project's devices are on, since whoever started an installation chose its project, and a close
//! closes.
//!
//! **Nothing is saved.** No autosave is written, and neither the project nor the preferences. A
//! control moved over MIDI or OSC stays where it was put until the show is started again.

mod remote;

use super::App;
use crate::kiosk::Pulse;
use crate::mixer::Channel;
use crate::project;
use eframe::egui;
use std::path::Path;

/// How long `Escape` is held to leave, in seconds: longer than a cat or a cleaning cloth.
pub const LEAVE_S: f64 = 3.0;

/// The show's own state, while the app is one.
pub(super) struct Kiosk {
    pulse: Pulse,
    /// When `Escape` went down, on the frame's clock, while it is held.
    leaving: Option<f64>,
    /// Where the project lets a show controller ask things of the show.
    remote: Option<remote::Remote>,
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
        let beats = pulse.clone();
        self.link.host().live().watch(move || beats.drew());
        let remote = self.project.installation().remote;
        self.kiosk = Some(Kiosk {
            remote: remote.then(|| remote::Remote::new(&pulse)),
            pulse,
            leaving: None,
        });
        Ok(())
    }

    /// Say in the log which timelines on the mix will stand still, since nobody is there to press
    /// play. They are left as they were saved: one may be waiting for a sensor.
    fn warn_of_still_timelines(&self) {
        let graph = self.doc.graph();
        for channel in [Channel::A, Channel::B] {
            let on = self.project.mixer().on(channel);
            let Some(timeline) = on.and_then(|id| graph.get(id)?.timeline()) else {
                continue;
            };
            if !timeline.on_open {
                log::warn!("the timeline on {channel:?} does not play by itself: see Play on open");
            } else if !timeline.looping {
                log::warn!("the timeline on {channel:?} plays once and stops: see Loop");
            }
        }
    }

    /// Whether the app is an installation's show.
    pub fn is_kiosk(&self) -> bool {
        self.kiosk.is_some()
    }

    /// The show's frame, in place of the editor's: after the tick has been read, and all of what
    /// is painted.
    pub(super) fn kiosk_frame(&mut self, ui: &mut egui::Ui) {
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
        // The mix is this window's size wherever it goes by the canvas's or the display's.
        let rect = ui.ctx().content_rect();
        let size = rect.size() * ui.ctx().pixels_per_point();
        let pixels = (size.x.round() as u32, size.y.round() as u32);
        if pixels.0 > 0 && pixels.1 > 0 {
            self.mix_viewport = pixels;
            self.mix_display = Some(pixels);
        }
        self.publish_plan();
        self.set_pointer(crate::pointer::Surface::Preview, None);
        self.set_pointer(crate::pointer::Surface::Canvas, None);
        ui.painter().rect_filled(rect, 0.0, egui::Color32::BLACK);
        if let Some(callback) = self.mix_whole(rect) {
            ui.painter().add(callback);
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        self.send_out();
        self.leave_on_escape(ui);
        if let Some(kiosk) = &self.kiosk {
            kiosk.pulse.painted();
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
