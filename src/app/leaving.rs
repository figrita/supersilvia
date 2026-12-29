// SPDX-License-Identifier: AGPL-3.0-or-later

//! Leaving the project on screen: Quit, Restart, Open and New, and the question in front of
//! them.
//!
//! **One question stands in front of all four**, while there are unsaved edits or something is
//! going out or being copied ([`super::onair`]). It is asked again where the save it was answered with fails,
//! and where the copy it was answered with is given up on, so the way out is never lost to
//! either.

use super::{App, FileAsk, Home, ago, restart};
use crate::project::Project;
use crate::ui::ask::{Answer, Ask};
use crate::ui::project_name::Purpose;
use eframe::egui;
use std::time::SystemTime;

/// What the question stands in front of.
#[derive(Debug, Clone)]
pub(super) enum Pending {
    Quit,
    /// Quit, then start again: Preferences ▸ Performance's Restart to apply.
    Restart,
    /// Quit, then show the project as an installation, and start again once that is left:
    /// *Try it* in Project ▸ Run as installation….
    TryIt,
    OpenDialog,
    NewDialog,
    /// A project from the Recent list, or the command line.
    Open(std::path::PathBuf),
}

impl Pending {
    /// It as something to do, as something being done inside a sentence, and as the button that
    /// goes on over a show, never mistaken for the menu entry that asked.
    fn words(&self) -> [&'static str; 3] {
        match self {
            Self::Quit => ["Quit", "quitting", "Quit anyway"],
            Self::Restart => ["Restart", "restarting", "Restart anyway"],
            Self::TryIt => ["Try it", "trying it", "Try it anyway"],
            Self::OpenDialog | Self::Open(_) => [
                "Open another project",
                "opening another project",
                "Open anyway",
            ],
            Self::NewDialog => [
                "Start a new project",
                "starting a new project",
                "New anyway",
            ],
        }
    }

    pub(super) fn verb(&self) -> &'static str {
        self.words()[0]
    }

    pub(super) fn doing(&self) -> &'static str {
        self.words()[1]
    }

    /// Whether the app ends with it.
    pub(super) fn stops(&self) -> bool {
        matches!(self, Self::Quit | Self::Restart | Self::TryIt)
    }
}

/// The question, while it is up.
#[derive(Debug, Clone)]
pub(super) struct Leaving {
    pending: Pending,
    /// When the project was last saved, where it has been.
    saved: Option<SystemTime>,
    /// Why the save it was answered with did not work.
    failed: Option<String>,
    /// The copy it was answered with is saved, so it is to go on.
    copied: bool,
}

/// The question's answers.
enum Leave {
    Save,
    SaveAs,
    Anyway,
    Stay,
}

impl App {
    /// Do it, or ask first where there are unsaved edits or the show is going out.
    pub(super) fn guarded(&mut self, ui: &egui::Ui, pending: Pending) {
        if self.after_take(&pending) {
            return;
        }
        if self.must_ask(&pending) {
            self.ask_to_leave(pending, None);
        } else {
            self.do_pending(ui, pending);
        }
    }

    /// Put the question up, over nothing else that is asking.
    pub(super) fn ask_to_leave(&mut self, pending: Pending, failed: Option<String>) {
        self.project_name_ask = None;
        self.waiting = None;
        self.leaving = Some(Leaving {
            pending,
            saved: self.project.saved_at(),
            failed,
            copied: false,
        });
    }

    /// **Test accessor.** Whether the question in front of a Quit, an Open or a New is up.
    #[doc(hidden)]
    pub fn asking_to_go_on(&self) -> bool {
        self.leaving.is_some()
    }

    /// Save, then do it. A save that fails asks, saying why; a project with no folder yet is
    /// saved under a name first.
    pub(super) fn save_then(&mut self, ui: &egui::Ui, pending: Pending) {
        if self.home == Home::Scratch {
            self.ask_to_leave(pending, None);
            self.ask_project_name(Purpose::SaveAs);
            return;
        }
        match self.save_project() {
            Ok(()) => {
                self.discarded = None;
                self.leaving = None;
                self.once_copied(ui, pending);
            }
            Err(why) => self.ask_to_leave(pending, Some(why)),
        }
    }

    /// A Save as… has ended. Where the question was answered with it, a copy saved goes on, and
    /// one that failed asks again with the reason. A copy that is saved with something missing
    /// takes the question down, so what is missing is read before anything closes.
    pub(super) fn copied(&mut self, how: Result<(), String>) {
        let dirty = self.dirty();
        let Some(leaving) = &mut self.leaving else {
            return;
        };
        match how {
            Ok(()) => leaving.copied = true,
            Err(_) if !dirty => self.leaving = None,
            Err(why) => leaving.failed = Some(why),
        }
    }

    /// What the confirm was standing in front of, once it is answered or was never needed.
    /// A render running is canceled first, and this waits for it to end.
    pub(super) fn do_pending(&mut self, ui: &egui::Ui, pending: Pending) {
        if self.rendering() {
            self.cancel_render();
            self.waiting = Some(pending);
            return;
        }
        if matches!(pending, Pending::Quit | Pending::Restart)
            && self.discarded == Some(self.doc.edit())
        {
            self.discard_edits();
        }
        match pending {
            Pending::Quit => {
                self.closing = true;
                ui.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Pending::Restart => {
                self.stopped.put_away();
                let root = self.project.root();
                let reopen =
                    (self.home == Home::Folder && Project::is_project(root)).then_some(root);
                self.restart.ask(restart::arguments(reopen));
                self.closing = true;
                ui.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Pending::TryIt => {
                // The show is what is on disk, and the decks and the Main Input are in no edit.
                if let Err(why) = self.save_project() {
                    self.ask_to_leave(pending, Some(why));
                    return;
                }
                self.restart
                    .ask(vec![crate::kiosk::TRY.into(), self.project.root().into()]);
                self.closing = true;
                ui.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Pending::OpenDialog => self.ask_for_file(FileAsk::OpenProject),
            Pending::NewDialog => self.ask_project_name(Purpose::New),
            Pending::Open(root) => self.open_project(root),
        }
    }

    /// Do it once the project is saved: at once, but for a Quit while something is being copied,
    /// since what was saved is not whole until its media is there.
    fn once_copied(&mut self, ui: &egui::Ui, pending: Pending) {
        if pending.stops() && self.imports.busy() {
            self.waiting = Some(pending);
        } else {
            self.do_pending(ui, pending);
        }
    }

    /// A Quit, an Open or a New held for a render to finish canceling, or a Quit for what is being
    /// copied, done once it has. It is asked about again where there have been edits meanwhile.
    pub(super) fn go_on(&mut self, ui: &eframe::egui::Ui) {
        let ends = self.waiting.as_ref().is_some_and(Pending::stops);
        if self.rendering() || ends && self.imports.busy() {
            return;
        }
        let Some(pending) = self.waiting.take() else {
            return;
        };
        if self.dirty() && self.discarded != Some(self.doc.edit()) {
            self.guarded(ui, pending);
        } else {
            self.do_pending(ui, pending);
        }
    }

    /// The question. It waits under Save as…'s window, which it is back from if that is
    /// canceled.
    pub(super) fn leaving_window(&mut self, ui: &egui::Ui) {
        if self.project_name_ask.is_some() {
            return;
        }
        let Some(leaving) = self.leaving.clone() else {
            return;
        };
        let pending = leaving.pending;
        if leaving.copied {
            self.discarded = None;
            self.leaving = None;
            self.once_copied(ui, pending);
            return;
        }
        let air = self.stopped_by(&pending);
        let dirty = self.unsaved_before(&pending);
        let trying = matches!(pending, Pending::TryIt);
        let scratch = self.home == Home::Scratch;
        let name = self.project.name();
        let (title, answers) = if dirty {
            let mut answers = vec![Answer::beside("Cancel", Leave::Stay)];
            // What is not saved is not in the show, so there is no going on without.
            if !trying {
                answers.insert(0, Answer::apart("Don't save", Leave::Anyway));
            }
            if scratch {
                answers.push(Answer::main("Save as…", Leave::SaveAs));
            } else {
                answers.push(Answer::beside("Save as…", Leave::SaveAs).hint(format!(
                    "Save these changes as a project of their own, and leave {name} as it was \
                     last saved"
                )));
                answers.push(Answer::main("Save", Leave::Save));
            }
            let what = if scratch {
                "this project".to_owned()
            } else {
                format!("changes to {name}")
            };
            (format!("Save {what} before {}?", pending.doing()), answers)
        } else {
            // With no unsaved edits, the show is the whole question, and keeping it on is what
            // Enter does.
            let answers = vec![
                Answer::apart(pending.words()[2], Leave::Anyway),
                Answer::main("Cancel", Leave::Stay),
            ];
            (air.question(&pending), answers)
        };
        let answered = Ask::new("unsaved-changes", title, answers)
            .dismissed(Leave::Stay)
            .show(ui.ctx(), |ui| {
                if dirty && trying {
                    ui.label("The show is the project as it is saved.");
                } else if dirty {
                    ui.label(match leaving.saved {
                        Some(at) => format!(
                            "It was last saved {}. Without a save, the changes are lost.",
                            ago(at.elapsed().unwrap_or_default())
                        ),
                        None => "It has never been saved. Without a save, it is lost.".to_owned(),
                    });
                }
                for line in air.lines() {
                    ui.label(line);
                }
                if dirty && air.copying.is_some() {
                    ui.label("Save waits for that. Without a save it stops.");
                }
                if dirty && let Some(going_on) = air.going_on(&pending) {
                    ui.label(going_on);
                }
                if let Some(failed) = &leaving.failed {
                    crate::ui::icon::failure(ui, failed, egui::TextWrapMode::Wrap, &self.theme);
                }
            });
        match answered {
            Some(Leave::Save) => self.save_then(ui, pending),
            Some(Leave::SaveAs) => self.ask_project_name(Purpose::SaveAs),
            Some(Leave::Anyway) => {
                self.discarded = dirty.then(|| self.doc.edit());
                self.leaving = None;
                self.do_pending(ui, pending);
            }
            Some(Leave::Stay) => self.leaving = None,
            None => {}
        }
    }
}
