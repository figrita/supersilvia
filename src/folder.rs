// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a project folder may name and hold, since somebody else may have written it.
//!
//! A project and a workspace file name other files as text, and a folder out of an archive
//! can hold anything a folder can. **A name out of a file is a name and never a path**: it is
//! joined onto a folder only where [`names_one_in`] says so, by one rule on every machine, so
//! a project refused on Windows is refused on the machine that would have sent it there.
//! **A file is the project's only where it is in the project's folder** once every link on the
//! way is followed ([`is_held`]): the folder itself may be reached through a link.
//! **Nothing is opened before it is known to be a file** ([`check`]): opening a pipe waits for
//! whoever writes it, and a device can be read without end.

use std::collections::{BTreeSet, HashSet};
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
    path.is_file() && is_inside(root, path)
}

/// Is what `path` names under `root`, both with every link followed?
fn is_inside(root: &Path, path: &Path) -> bool {
    // With no link below the root there is nothing to follow, and some drives cannot say
    // where a path really is.
    if let Ok(below) = path.strip_prefix(root)
        && below
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && !below
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
            .any(|p| root.join(p).is_symlink())
    {
        return true;
    }
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    match (root.canonicalize(), path.canonicalize()) {
        (Ok(root), Ok(path)) => path.starts_with(root),
        _ => false,
    }
}

/// The file called `name` directly in `dir`, [held](is_held) by the folder `dir` is in.
pub fn held_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = dir.join(name);
    (names_one_in(dir, name) && is_held(dir.parent()?, &path)).then_some(path)
}

/// A folder a project keeps things in is in the project, or is not there yet: never a link to
/// a folder elsewhere.
///
/// # Errors
/// It is one.
pub fn own(dir: &Path) -> std::io::Result<()> {
    if !dir.is_symlink() || dir.parent().is_some_and(|root| is_inside(root, dir)) {
        return Ok(());
    }
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    Err(std::io::Error::other(format!(
        "its {name} folder is a link to a folder outside the project"
    )))
}

/// An ordinary file, once links are followed: not a folder, a pipe or a device. To be asked
/// before the file is opened.
///
/// # Errors
/// It is not there, or is something else.
pub fn check(path: &Path) -> std::io::Result<()> {
    if std::fs::metadata(path)?.is_file() {
        Ok(())
    } else {
        Err(std::io::Error::other("it is not an ordinary file"))
    }
}

/// The largest project or workspace file that is read. A workspace of a thousand nodes is
/// under a megabyte.
pub const MOST_TEXT: u64 = 64 << 20;

/// Read a project or workspace file.
///
/// # Errors
/// It is not there, is not an [ordinary file](check), is over [`MOST_TEXT`] or is not text.
pub fn read(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    check(path)?;
    let file = std::fs::File::open(path)?;
    let mut text = String::new();
    let too_large = || {
        let most = MOST_TEXT >> 20;
        std::io::Error::other(format!("it is larger than {most} MB"))
    };
    if file.metadata()?.len() > MOST_TEXT {
        return Err(too_large());
    }
    if file.take(MOST_TEXT + 1).read_to_string(&mut text)? as u64 > MOST_TEXT {
        return Err(too_large());
    }
    Ok(text)
}

/// [`read`], of a file of the project at `root`.
///
/// # Errors
/// As [`read`], or it is a link to a file outside the project.
pub fn read_held(root: &Path, path: &Path) -> std::io::Result<String> {
    check(path)?;
    if !is_inside(root, path) {
        return Err(std::io::Error::other(
            "it is a link to a file outside the project",
        ));
    }
    read(path)
}

/// Open a file to write it whole, in place of anything of that name: a link there is removed
/// rather than followed.
///
/// # Errors
/// What is there cannot be removed, or the file cannot be made.
pub fn create(path: &Path) -> std::io::Result<std::fs::File> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(path)
}

/// Remove a link, a pipe or a device lying where a file is about to be written by its path.
pub fn clear_the_way(path: &Path) {
    if std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
        let _ = std::fs::remove_file(path);
    }
}

/// What lies in the folder `dir` of the project at `root` that is not one of its files or
/// folders: a pipe, a device, and every link but one to a file of the project, each by its path
/// from `dir` with forward slashes. The whole folder is `""`.
pub fn strangers(root: &Path, dir: &Path) -> BTreeSet<String> {
    if own(dir).is_err() {
        return BTreeSet::from([String::new()]);
    }
    let mut found = BTreeSet::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(dir.join(&folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let name = if folder.is_empty() {
                name
            } else {
                format!("{folder}/{name}")
            };
            if kind.is_dir() {
                folders.push(name);
            } else if !kind.is_file() && !is_held(root, &entry.path()) {
                found.insert(name);
            }
        }
    }
    found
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
