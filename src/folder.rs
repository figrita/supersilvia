// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a project folder may name and hold, since somebody else may have written it.
//!
//! A project and a workspace file name other files as text, and a folder out of an archive
//! can hold anything a folder can. **A name out of a file is a name and never a path**: it is
//! joined onto a folder only where [`names_one_in`] says so, by one rule on every machine, so
//! a project refused on Windows is refused on the machine that would have sent it there.
//! **A file is the project's only where it is in the project's folder** once every link on the
//! way is followed ([`is_held`]): the folder itself may be reached through a link.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf, Prefix};

/// Is this one file's name on every machine: no folder, no drive, no stream of another file
/// (`a.ssw:b`), no device Windows keeps (`NUL`), and no ending Windows drops?
pub fn is_plain(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(|c: char| c.is_control() || matches!(c, '/' | '\\' | ':'))
        && !name.ends_with(['.', ' '])
        && !is_reserved(name)
}

/// Is this a file name Windows keeps for a device — `CON`, `nul.txt`, `COM1.a.b`? It reads the
/// part before the first dot, in any case, and `¹`, `²` and `³` as digits.
pub fn is_reserved(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or_default().trim_end();
    let base = base.to_uppercase();
    let port = |rest: &str| {
        let mut digits = rest.chars();
        matches!(digits.next(), Some('1'..='9' | '¹' | '²' | '³')) && digits.next().is_none()
    };
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || base.strip_prefix("COM").is_some_and(port)
        || base.strip_prefix("LPT").is_some_and(port)
}

/// Does `name` name something directly in `dir`: a [plain](is_plain) name, or one the folder's
/// own listing holds, which is how a file called `a: b.png` on Linux is still that file?
pub fn names_one_in(dir: &Path, name: &str) -> bool {
    is_plain(name) || names_in(dir).contains(name)
}

/// Every name in a folder; none where it cannot be read.
pub fn names_in(dir: &Path) -> HashSet<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// Is `path` an ordinary file under `root`, both with every link followed?
pub fn is_held(root: &Path, path: &Path) -> bool {
    path.is_file()
        && match (root.canonicalize(), path.canonicalize()) {
            (Ok(root), Ok(path)) => path.starts_with(root),
            _ => false,
        }
}

/// The file called `name` directly in `dir`, [held](is_held) by the folder `dir` is in.
pub fn held_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let around = match dir.parent()? {
        here if here.as_os_str().is_empty() => Path::new("."),
        around => around,
    };
    let path = dir.join(name);
    (names_one_in(dir, name) && is_held(around, &path)).then_some(path)
}

/// Does joining `part` onto a folder stay in it: no `..`, no root and no drive?
pub fn stays(part: &str) -> bool {
    Path::new(part)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
}

/// Is this a path to another machine or to a device, as Windows writes one? Never elsewhere.
/// Opening `\\server\share` signs in to that server.
pub fn is_remote(path: &Path) -> bool {
    matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(
        p.kind(),
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) | Prefix::DeviceNS(_) | Prefix::Verbatim(_)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_name_is_one_on_every_machine() {
        for name in [
            "Tunnel.ssw",
            "Σ tunnel-2.ssw",
            ".hidden",
            "a..b.png",
            "com10.ssw",
            "é.png",
        ] {
            assert!(is_plain(name), "{name:?}");
        }
        for name in [
            "",
            ".",
            "..",
            "../a",
            "a/b",
            "/a",
            "a\\b",
            "..\\a",
            "\\\\server\\share",
            "C:a",
            "C:\\a",
            "a.ssw:stream",
            "a.ssw::$DATA",
            "NUL",
            "nul.ssw",
            "Com1.ssw",
            "LPT².x",
            "CON .ssw",
            "a.",
            "a ",
            ".. ",
            "a\0b",
            "a\nb",
        ] {
            assert!(!is_plain(name), "{name:?}");
        }
    }
}
