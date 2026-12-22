// SPDX-License-Identifier: AGPL-3.0-or-later

//! The synth thread has stopped by itself, and the editor says so.
//!
//! The editor never waits on the synth, so without its thread everything still answers and no
//! picture ever changes. A panic there unwinds: a recording running is closed as Quit closes
//! it, and the reason is in the log. Nothing brings the thread back in the same run — what it
//! held is gone, and what broke it may be the project — so the notice asks for a restart, with
//! the save it needs first. The project is the editor's own and is whole.

use super::{App, Pending};
use crate::synth::Host;

/// The status line, the problems list, and why nothing can be rendered or recorded.
const STOPPED: &str = "the picture has stopped: restart supersilvia";

/// The notice, and whether it has been put up in this run.
#[derive(Debug, Default)]
pub(super) struct Stopped {
    said: bool,
    up: bool,
    /// Why the save the notice asked for did not work.
    failed: Option<String>,
}

impl Stopped {
    pub(super) fn notice_up(&self) -> bool {
        self.up
    }
}

impl App {
    /// Whether the synth's thread has stopped by itself, so nothing is drawn and nothing can be
    /// rendered or recorded.
    pub fn synth_stopped(&self) -> bool {
        self.link.host().stopped()
    }

    /// Why nothing can be rendered or recorded, where the synth has stopped.
    ///
    /// # Errors
    /// It has.
    pub(super) fn synth_runs(&self) -> Result<(), String> {
        if self.synth_stopped() {
            return Err(STOPPED.to_string());
        }
        Ok(())
    }

    /// Once a frame, after the snapshot is taken: put the notice up the first time the synth is
    /// found stopped, and let go of a render and the recordings its last snapshot says are
    /// running, which would keep the document closed for good.
    pub(super) fn watch_synth(&mut self) {
        if !self.synth_stopped() {
            return;
        }
        let snapshot = self.link.snapshot_mut();
        snapshot.offline.running = None;
        snapshot.recordings.clear();
        self.media.synth_stopped();
        if !std::mem::replace(&mut self.stopped.said, true) {
            log::error!("the synth thread has stopped");
            self.stopped.up = true;
            self.fail(STOPPED);
        }
    }

    /// The notice, while it is up: Save and restart, or carry on with the editor alone.
    pub(super) fn stopped_window(&mut self, ui: &egui::Ui) {
        if !self.stopped.up || self.confirm.is_some() {
            return;
        }
        let (mut restart, mut later) = (false, false);
        let dirty = self.dirty();
        egui::Modal::new(egui::Id::new("synth-stopped")).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            ui.label(egui::RichText::new("The picture has stopped").strong());
            ui.add_space(4.0);
            ui.label(
                "Something in supersilvia failed. Your project is safe, but nothing is drawn \
                 until supersilvia restarts.",
            );
            ui.label("Help ▸ Report a problem… puts its log in a bug report.");
            if let Some(failed) = &self.stopped.failed {
                ui.colored_label(ui.visuals().error_fg_color, failed);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = if dirty { "Save and restart" } else { "Restart" };
                restart = ui.button(label).clicked();
                later = ui.button("Not yet").clicked();
            });
        });
        if later {
            self.stopped.up = false;
        }
        if restart {
            match if dirty { self.save_project() } else { Ok(()) } {
                Ok(()) => {
                    self.stopped.up = false;
                    self.do_pending(ui, Pending::Restart);
                }
                Err(e) => self.stopped.failed = Some(e),
            }
        }
    }

    /// **Test hook.** The synth's thread stops as a panic stops it.
    #[doc(hidden)]
    pub fn stop_synth(&mut self) {
        *self.link.host_mut() = Host::stopped_by_itself();
    }
}
