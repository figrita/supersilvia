// SPDX-License-Identifier: AGPL-3.0-or-later

//! Starting with the computer on Windows: a value of the person's own `Run` key, whose command
//! line Explorer starts as they sign in.
//!
//! The key is read and written by `reg.exe`, which every Windows has. It is read by
//! `reg export`, whose file is UTF-16, since what `reg query` prints loses each letter the
//! console's code page has not. A script in the Startup folder would leave its console window
//! open behind the show, which joins its parent's (`console.rs`).

use crate::platform::{program, startup};
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "supersilvia installation";
/// The longest command line the key takes, in UTF-16 units.
const LONGEST: usize = 260;
/// `CREATE_NO_WINDOW`: no console flashes up.
const NO_WINDOW: u32 = 0x0800_0000;

pub fn project() -> Option<PathBuf> {
    let file = std::env::temp_dir().join(format!("supersilvia-run-{}.reg", std::process::id()));
    let export = reg(&["export", KEY, file.to_str()?, "/y"])
        .and_then(|()| std::fs::read(&file).map_err(|e| e.to_string()));
    std::fs::remove_file(&file).ok();
    startup::command_line_project(&startup::run_value(&export.ok()?, VALUE)?)
}

pub fn set(project: Option<&Path>) -> Result<(), String> {
    let Some(project) = project else {
        // One that is not there is away already, which `reg delete` calls a failure.
        if reg(&["query", KEY, "/v", VALUE]).is_err() {
            return Ok(());
        }
        return reg(&["delete", KEY, "/v", VALUE, "/f"]);
    };
    let executable = program::executable().map_err(|e| e.to_string())?;
    let project = std::path::absolute(project).map_err(|e| e.to_string())?;
    let line = startup::command_line(startup::text(&executable)?, startup::text(&project)?);
    if line.encode_utf16().count() > LONGEST {
        return Err(
            "the paths of supersilvia and the project are too long together for Windows to start: \
             move one of them to a shorter path"
                .to_owned(),
        );
    }
    reg(&["add", KEY, "/v", VALUE, "/t", "REG_SZ", "/d", &line, "/f"])
}

fn reg(arguments: &[&str]) -> Result<(), String> {
    let ran = Command::new("reg")
        .args(arguments)
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("the registry could not be opened: {e}"))?;
    if ran.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&ran.stderr);
    Err(format!("the registry refused it: {}", why.trim()))
}
