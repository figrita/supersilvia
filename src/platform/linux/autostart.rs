// SPDX-License-Identifier: AGPL-3.0-or-later

//! Starting with the computer on Linux: a `.desktop` file in `$XDG_CONFIG_HOME/autostart`, which
//! GNOME, KDE and any desktop that keeps the freedesktop autostart specification start as the
//! person signs in. `cage` and a bare compositor read no such folder.
//!
//! **A few names are refused**, though the entry itself could hold them. The program's path may have
//! no `=` by the specification. One with a `%` is found neither by GLib nor by systemd's
//! `systemd-xdg-autostart-generator`, which starts the entries on GNOME and KDE, and one with a
//! `\` is not found by the generator. It reads a project's `\` as an escape too, so the show would
//! wait for a folder that is not there.
//!
//! In a Flatpak that folder is the sandbox's own, which no desktop reads, so there it is refused.

use crate::platform::{dirs, program, startup};
use std::path::{Path, PathBuf};

const FILE: &str = "supersilvia-installation.desktop";

fn path() -> Option<PathBuf> {
    Some(dirs::config()?.join("autostart").join(FILE))
}

pub fn project() -> Option<PathBuf> {
    startup::desktop_entry_project(&std::fs::read_to_string(path()?).ok()?)
}

pub fn set(project: Option<&Path>) -> Result<(), String> {
    let path = path().ok_or("there is no folder for it: set HOME")?;
    let Some(project) = project else {
        return startup::remove(&path);
    };
    if Path::new("/.flatpak-info").exists() {
        return Err(
            "a Flatpak cannot start with the computer by itself: add it in the desktop's settings"
                .to_owned(),
        );
    }
    let executable = program::executable().map_err(|e| e.to_string())?;
    let executable = startup::text(&executable)?;
    let project = std::path::absolute(project).map_err(|e| e.to_string())?;
    let project = startup::text(&project)?;
    for (path, not) in [(executable, "=%\\"), (project, "\\")] {
        if let Some(c) = path.chars().find(|c| not.contains(*c)) {
            return Err(format!(
                "{path} has a {c} in it, which desktops misread: rename it, or move it"
            ));
        }
    }
    let entry = startup::desktop_entry(executable, project);
    startup::write(&path, &entry)
}
