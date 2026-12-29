// SPDX-License-Identifier: AGPL-3.0-or-later

//! Starting with the computer on macOS: a launch agent in `~/Library/LaunchAgents`, which launchd
//! starts as the person signs in. It is written and not loaded, so nothing starts before then.
//!
//! An app opened from where it was downloaded runs from a copy the system makes for that one run
//! (App Translocation), whose path is gone by the next, so there it is refused.

use crate::platform::{program, startup};
use std::path::{Path, PathBuf};

const LABEL: &str = "io.github.figrita.supersilvia.installation";

fn path() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let agents = home.join("Library").join("LaunchAgents");
    Some(agents.join(format!("{LABEL}.plist")))
}

pub fn project() -> Option<PathBuf> {
    startup::launch_agent_project(&std::fs::read_to_string(path()?).ok()?)
}

pub fn set(project: Option<&Path>) -> Result<(), String> {
    let path = path().ok_or("there is no folder for it: set HOME")?;
    let Some(project) = project else {
        return startup::remove(&path);
    };
    let executable = program::executable().map_err(|e| e.to_string())?;
    if executable
        .components()
        .any(|c| c.as_os_str() == "AppTranslocation")
    {
        return Err("move supersilvia to the Applications folder first, and open it there".into());
    }
    let project = std::path::absolute(project).map_err(|e| e.to_string())?;
    let agent = startup::launch_agent(LABEL, startup::text(&executable)?, startup::text(&project)?);
    startup::write(&path, &agent)
}
