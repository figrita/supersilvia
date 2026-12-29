// SPDX-License-Identifier: AGPL-3.0-or-later

//! The words each system keeps for a program it starts when a person signs in, made and read
//! back here on every system, so all three are tested on any of them. Where the words are kept
//! is each backend's `autostart.rs`.
//!
//! Every entry starts `<executable> --kiosk <project>`, both paths whole. **An entry is read as
//! it was written, and one a desktop's own settings have switched off is none.**
//!
//! - [`desktop_entry`]: a `.desktop` file, by the freedesktop Desktop Entry and autostart
//!   specifications. Its `Exec` is escaped twice, once as an argument and once as a string.
//! - [`launch_agent`]: a property list for launchd. It has no `KeepAlive`, since the keeper
//!   (`crate::kiosk`) starts the show again itself, and a show that was left stays left.
//! - [`command_line`]: what a value of Windows' `Run` key holds. [`run_value`] finds it in what
//!   `reg export` writes.

use std::io::Write as _;
use std::path::{Path, PathBuf};

/// The flag between the executable and the project.
const FLAG: &str = crate::kiosk::FLAG;

/// `path` as text an entry can hold.
///
/// # Errors
/// It is not Unicode, or holds a control character, which no kind of entry can.
pub fn text(path: &Path) -> Result<&str, String> {
    path.to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or_else(|| {
            format!(
                "{} has a character in its name that a startup entry cannot hold",
                path.display()
            )
        })
}

/// The `.desktop` file that shows `project`.
pub fn desktop_entry(executable: &str, project: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=supersilvia installation\n\
         Comment=Shows a project when this computer starts\n\
         Icon=supersilvia\n\
         Exec={} {FLAG} {}\n\
         Terminal=false\n\
         StartupNotify=false\n",
        exec_argument(executable),
        exec_argument(project)
    )
}

/// One argument of an `Exec` line: quoted, with `%` doubled so it is no field code, and then
/// each backslash doubled again, as in every string of the file.
fn exec_argument(argument: &str) -> String {
    let mut quoted = String::from('"');
    for c in argument.chars() {
        match c {
            '"' | '`' | '$' => quoted.extend(["\\\\", c.encode_utf8(&mut [0; 4])]),
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// The project a `.desktop` file shows. `None` where it is not one of ours, or is switched off.
pub fn desktop_entry_project(entry: &str) -> Option<PathBuf> {
    let value = |key: &str| {
        entry.lines().find_map(|line| {
            let (k, v) = line.split_once('=')?;
            (k.trim() == key).then(|| v.trim())
        })
    };
    if value("Hidden") == Some("true") || value("X-GNOME-Autostart-enabled") == Some("false") {
        return None;
    }
    after_flag(exec_arguments(value("Exec")?))
}

/// The arguments of an `Exec` line.
fn exec_arguments(exec: &str) -> Vec<String> {
    // The string's own escapes first, then the arguments'.
    let mut line = String::new();
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('s') => line.push(' '),
                Some('\\') | None => line.push('\\'),
                Some(other) => line.extend(['\\', other]),
            },
            c => line.push(c),
        }
    }
    let (mut arguments, mut argument, mut quoted) = (Vec::new(), None::<String>, false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                argument.get_or_insert_default();
            }
            ' ' if !quoted => arguments.extend(argument.take()),
            '\\' if quoted => argument.get_or_insert_default().extend(chars.next()),
            '%' => {
                // A field code but for `%%` stands for something this never writes.
                chars.next_if_eq(&'%');
                argument.get_or_insert_default().push('%');
            }
            c => argument.get_or_insert_default().push(c),
        }
    }
    arguments.extend(argument);
    arguments
}

/// The property list that shows `project`, for a launch agent called `label`.
pub fn launch_agent(label: &str, executable: &str, project: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{}</string>
		<string>{FLAG}</string>
		<string>{}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>ProcessType</key>
	<string>Interactive</string>
</dict>
</plist>
"#,
        xml(label),
        xml(executable),
        xml(project)
    )
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The project a launch agent of [`launch_agent`]'s shows.
pub fn launch_agent_project(plist: &str) -> Option<PathBuf> {
    let (_, rest) = plist.split_once("<key>ProgramArguments</key>")?;
    let (array, _) = rest.split_once("</array>")?;
    let arguments = array.split("<string>").skip(1).filter_map(|s| {
        let (text, _) = s.split_once("</string>")?;
        Some(
            text.replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&"),
        )
    });
    after_flag(arguments)
}

/// The command line that shows `project` on Windows. No path there holds a quote, and a
/// backslash before the closing one is doubled, or it would be read as part of the name.
pub fn command_line(executable: &str, project: &str) -> String {
    let slashes = project.len() - project.trim_end_matches('\\').len();
    format!(
        r#""{executable}" {FLAG} "{project}{}""#,
        "\\".repeat(slashes)
    )
}

/// The project a command line of [`command_line`]'s shows.
pub fn command_line_project(command: &str) -> Option<PathBuf> {
    let (_, project) = command.split_once(&format!("\" {FLAG} \""))?;
    let project = project.trim_end().strip_suffix('"')?;
    let slashes = project.len() - project.trim_end_matches('\\').len();
    Some(PathBuf::from(&project[..project.len() - slashes / 2]))
}

/// The text called `name` in what `reg export` wrote of a key: UTF-16 with its mark, a line to a
/// value, `"name"="text"`, with a backslash before each backslash and quote.
pub fn run_value(export: &[u8], name: &str) -> Option<String> {
    let units: Vec<u16> = export
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let text = String::from_utf16(&units).ok()?;
    let start = format!("\"{name}\"=\"");
    let line = text.lines().find_map(|l| l.strip_prefix(&start))?;
    let mut value = String::new();
    let mut chars = line.chars();
    loop {
        match chars.next()? {
            '"' => return Some(value),
            '\\' => value.push(chars.next()?),
            c => value.push(c),
        }
    }
}

/// What comes after [`FLAG`].
fn after_flag(arguments: impl IntoIterator<Item = String>) -> Option<PathBuf> {
    let mut arguments = arguments.into_iter().skip_while(|a| a != FLAG).skip(1);
    arguments.next().map(PathBuf::from)
}

/// Put `entry` at `path`, whole or not at all, in a folder made if it is not there.
///
/// # Errors
/// The folder or the file could not be written.
pub fn write(path: &Path, entry: &str) -> Result<(), String> {
    let part = path.with_extension("part");
    let written = (|| {
        let folder = path.parent().unwrap_or(path);
        std::fs::create_dir_all(folder)?;
        let mut file = std::fs::File::create(&part)?;
        file.write_all(entry.as_bytes())?;
        file.sync_all()?;
        drop(file);
        crate::platform::dirs::replace(&part, path)?;
        crate::platform::dirs::sync(folder)
    })();
    written.map_err(|e| {
        std::fs::remove_file(&part).ok();
        format!("{} could not be written: {e}", path.display())
    })
}

/// Take the entry at `path` away. One that is not there is away already.
///
/// # Errors
/// It is there and could not be removed.
pub fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{} could not be removed: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AWKWARD: [&str; 9] = [
        "/home/ana/friday",
        "/home/ana/two words/a  b ",
        r#"/home/ana/"quoted" 'and' `ticked`"#,
        "/home/ana/100% %f %% $HOME",
        r"/home/ana/back\slash\\and \s \n",
        "/home/ana/Überraschung/日本語/🎥",
        "/home/ana/<b>&amp;</b> & ]]>",
        "/home/ana/--kiosk/;#=!~*?()|",
        "/",
    ];

    #[test]
    fn a_desktop_entry_gives_back_the_project_it_was_made_for() {
        for project in AWKWARD {
            for executable in AWKWARD {
                let entry = desktop_entry(executable, project);
                assert_eq!(
                    desktop_entry_project(&entry),
                    Some(PathBuf::from(project)),
                    "{entry}"
                );
            }
        }
    }

    /// The specification's own example of a literal dollar sign, and a backslash's four.
    #[test]
    fn an_exec_line_is_escaped_twice() {
        assert_eq!(exec_argument("a$b"), r#""a\\$b""#);
        assert_eq!(exec_argument(r"a\b"), r#""a\\\\b""#);
        assert_eq!(exec_argument(r#"a"b"#), r#""a\\"b""#);
        assert_eq!(exec_argument("50%"), r#""50%%""#);
    }

    #[test]
    fn a_desktop_entry_that_is_switched_off_shows_nothing() {
        let entry = desktop_entry("/usr/bin/supersilvia", "/home/ana/friday");
        for off in ["Hidden=true\n", "X-GNOME-Autostart-enabled=false\n"] {
            assert_eq!(desktop_entry_project(&format!("{entry}{off}")), None);
        }
        assert_eq!(desktop_entry_project("[Desktop Entry]\nExec=other\n"), None);
        assert_eq!(desktop_entry_project(""), None);
    }

    /// As a desktop's own settings write it, with no quotes where none are needed.
    #[test]
    fn a_desktop_entry_is_read_without_quotes() {
        let entry = "[Desktop Entry]\nExec=/usr/bin/supersilvia --kiosk /home/ana/friday\n";
        assert_eq!(
            desktop_entry_project(entry),
            Some(PathBuf::from("/home/ana/friday"))
        );
    }

    #[test]
    fn a_launch_agent_gives_back_the_project_it_was_made_for() {
        for project in AWKWARD {
            for executable in AWKWARD {
                let plist = launch_agent("org.example.show", executable, project);
                assert_eq!(
                    launch_agent_project(&plist),
                    Some(PathBuf::from(project)),
                    "{plist}"
                );
                assert!(!plist.contains("KeepAlive"));
            }
        }
        assert_eq!(launch_agent_project("<plist/>"), None);
    }

    #[test]
    fn a_command_line_gives_back_the_project_it_was_made_for() {
        for project in [
            r"C:\Users\Ana\Documents\supersilvia\friday",
            r"D:\",
            r"D:\two words & more ^ (1)\100% %PATH%",
            r"\\server\share\Überraschung 日本語 🎥\",
        ] {
            let line = command_line(r"C:\Program Files\supersilvia\supersilvia.exe", project);
            assert_eq!(
                command_line_project(&line),
                Some(PathBuf::from(project)),
                "{line}"
            );
            // And through the registry's own text.
            let escaped = line.replace('\\', r"\\").replace('"', r#"\""#);
            let export = format!(
                "\u{feff}Windows Registry Editor Version 5.00\r\n\r\n\
                 [HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run]\r\n\
                 \"Other\"=\"C:\\\\other.exe\"\r\n\"Show\"=\"{escaped}\"\r\n\r\n"
            );
            let bytes: Vec<u8> = export.encode_utf16().flat_map(u16::to_le_bytes).collect();
            assert_eq!(run_value(&bytes, "Show"), Some(line));
            assert_eq!(run_value(&bytes, "None"), None);
        }
        assert_eq!(
            command_line(r"C:\s.exe", r"D:\"),
            r#""C:\s.exe" --kiosk "D:\\""#
        );
    }

    #[test]
    fn a_name_no_entry_can_hold_is_refused() {
        assert!(text(Path::new("/home/ana/two\nlines")).is_err());
        assert!(text(Path::new("/home/ana/Überraschung")).is_ok());
    }

    #[test]
    fn an_entry_is_written_over_and_removed_and_leaves_nothing_beside_it() {
        let dir = std::env::temp_dir().join(format!("ssw-startup-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let path = dir.join("autostart").join("show.desktop");
        remove(&path).unwrap();
        for entry in ["first", "second"] {
            write(&path, entry).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), entry);
            let files = std::fs::read_dir(path.parent().unwrap()).unwrap();
            assert_eq!(files.count(), 1);
        }
        remove(&path).unwrap();
        assert!(!path.exists());
        remove(&path).unwrap();
        // A folder that cannot be made is said, with its name.
        std::fs::write(dir.join("file"), "").unwrap();
        let refused = write(&dir.join("file").join("show.desktop"), "x").unwrap_err();
        assert!(refused.contains("show.desktop"), "{refused}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
