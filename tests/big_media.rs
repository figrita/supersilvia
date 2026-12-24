// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a workspace whose media is big enters and leaves a project off the frame: it is there
//! before its media, an export is there once it is whole, and what is cut short leaves nothing.

mod common;

use common::add_on;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use supersilvia::graph::NodeId;
use supersilvia::nodes::Assets as _;
use supersilvia::preferences::{Preferences, Store};
use supersilvia::project::Project;
use supersilvia::project::copying::BIG;
use supersilvia::ui::ClipAction;
use supersilvia::{App, Command};

/// A folder of this test's own, empty.
fn dir(name: &str) -> PathBuf {
    let name = format!("ssv-big-media-{}-{name}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A big file that is this mark and nothing after it.
fn big(path: &Path, mark: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, mark).unwrap();
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_len(BIG + 1).unwrap();
}

fn mark(path: &Path) -> String {
    use std::io::Read as _;
    let mut start = String::new();
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(file.metadata().unwrap().len(), BIG + 1, "it is whole");
    file.take(3).read_to_string(&mut start).unwrap();
    start
}

/// Everything in a folder and the folders in it, but what a project keeps of its own.
fn within(dir: &Path) -> Vec<String> {
    let mut all = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else {
                let path = entry.path();
                all.push(path.strip_prefix(dir).unwrap().display().to_string());
            }
        }
    }
    all.sort();
    all
}

/// Files named here, in `project/assets/`, each played by a Video node of a workspace called
/// Reel.
fn reel(root: &Path, files: &[&str]) -> App {
    let mut app = App::headless();
    app.new_project(root.to_path_buf());
    let on = app.graph().default_workspace();
    let name = "Reel".to_owned();
    app.apply(Command::RenameWorkspace { id: on, name })
        .unwrap();
    for file in files {
        big(&root.join("assets").join(file), &file[..3]);
        play(&mut app, &format!("assets/{file}"));
    }
    app.save_project().unwrap();
    app
}

fn play(app: &mut App, file: &str) -> NodeId {
    let node = add_on(app, "video", app.graph().default_workspace());
    let (key, value) = ("file", file.to_owned());
    app.apply(Command::SetOption { node, key, value }).unwrap();
    node
}

/// The file of an export of that, in a folder beside the project.
fn exported(base: &Path, files: &[&str]) -> PathBuf {
    let app = reel(&base.join("first"), files);
    let out = base.join("out");
    let on = app.graph().default_workspace();
    let report = app.project().export_workspace(app.graph(), on, &out);
    report.unwrap().file
}

/// What frames do until the status line says this.
fn until(app: &mut App, says: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while app.file_status() != says {
        assert!(
            Instant::now() < deadline,
            "{} for {says}",
            app.file_status()
        );
        app.poll_files();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// What every Video node plays.
fn played(app: &App) -> Vec<String> {
    let videos = app.graph().iter().filter(|(_, n)| n.def.slug == "video");
    videos.map(|(_, n)| n.options["file"].clone()).collect()
}

/// **An imported workspace is there before its media**: its nodes name the files as they will be
/// called, the project says they are on their way, and nothing is listed before it is whole. It is
/// one step to undo, and the files stay through that.
#[test]
fn a_workspace_is_there_before_its_media() {
    let base = dir("ahead");
    let file = exported(&base, &["one.mkv", "two.mkv"]);
    let mut app = App::headless();
    app.new_project(base.join("second"));
    app.import_workspace_file(&file);

    let both = ["assets/one.mkv", "assets/two.mkv"];
    assert_eq!(app.file_status(), "importing one.mkv…");
    assert_eq!(app.graph().workspaces().len(), 2);
    assert_eq!(played(&app), both);
    let coming = |app: &App| both.map(|f| app.project().asset_paths().is_coming(f));
    assert_eq!(coming(&app), [true, true]);
    assert_eq!(app.project().assets().len(), 0);

    until(&mut app, "importing two.mkv…");
    assert_eq!(coming(&app), [false, true], "one at a time");
    until(&mut app, "imported Reel (2 nodes) with 2 asset(s)");
    assert_eq!(coming(&app), [false, false]);
    for (file, is) in both.iter().zip(["one", "two"]) {
        assert_eq!(mark(&app.project().resolve(file)), is);
    }
    assert_eq!(app.project().assets().len(), 2);

    app.undo();
    assert_eq!(app.graph().workspaces().len(), 1, "one step");
    app.redo();
    assert_eq!(played(&app), both);
    assert_eq!(mark(&app.project().resolve(both[0])), "one");
    std::fs::remove_dir_all(&base).ok();
}

/// **The same content is one file**, which is known once it has been read: whatever named the copy
/// names the one that was there, in the graph, behind an undo and in what was saved meanwhile.
#[test]
fn a_file_the_project_has_already_is_not_copied_again() {
    let base = dir("again");
    let file = exported(&base, &["one.mkv"]);
    let mut app = App::headless();
    app.new_project(base.join("second"));
    let mine = base.join("second/assets/mine.mkv");
    big(&mine, "one");
    app.import_workspace_file(&file);
    assert_eq!(played(&app), ["assets/one.mkv"]);
    app.save_project().unwrap();
    let node = play(&mut app, "assets/one.mkv");
    until(&mut app, "imported Reel (1 nodes) with 1 asset(s)");

    assert_eq!(played(&app), ["assets/mine.mkv"; 2]);
    app.apply(Command::RemoveNodes(vec![node])).unwrap();
    app.undo();
    assert_eq!(played(&app), ["assets/mine.mkv"; 2], "and behind an undo");
    let names: Vec<_> = app
        .project()
        .assets()
        .iter()
        .map(|a| a.name.clone())
        .collect();
    assert_eq!(names, ["mine.mkv"]);
    let (_, saved, _) = Project::open(base.join("second")).unwrap();
    let videos = saved.iter().filter(|(_, n)| n.def.slug == "video");
    let saved: Vec<_> = videos.map(|(_, n)| n.options["file"].clone()).collect();
    assert_eq!(saved, ["assets/mine.mkv"], "and in what was saved");
    std::fs::remove_dir_all(&base).ok();
}

/// **Nodes pasted from another project are there before their media** in the same way: what they
/// play is on its way under the name it will have, one file for two that play it, and what is said
/// of the paste is said again once all of it is here.
#[test]
fn pasted_nodes_are_there_before_their_media() {
    let base = dir("paste");
    let mut app = reel(&base.join("first"), &["one.mkv", "two.mkv"]);
    play(&mut app, "assets/one.mkv");
    let videos = app.graph().iter().map(|(id, _)| id).collect();
    app.clipboard_action(ClipAction::Copy(videos));
    app.new_project(base.join("second"));
    big(&base.join("second/assets/two.mkv"), "own");
    app.clipboard_action(ClipAction::Paste { at: None });

    let named = ["assets/one.mkv", "assets/two-2.mkv", "assets/one.mkv"];
    assert_eq!(app.file_status(), "importing one.mkv…");
    assert_eq!(played(&app), named);
    let coming = |app: &App| named.map(|f| app.project().asset_paths().is_coming(f));
    assert_eq!(coming(&app), [true; 3]);
    until(&mut app, "importing two.mkv…");
    until(&mut app, "pasted with 2 files into assets/");
    assert_eq!(coming(&app), [false; 3]);
    let marks = named.map(|file| mark(&app.project().resolve(file)));
    assert_eq!(marks, ["one", "two", "one"]);
    assert_eq!(
        within(&base.join("second/assets")),
        ["one.mkv", "two-2.mkv", "two.mkv"]
    );
    std::fs::remove_dir_all(&base).ok();
}

/// A file that is not there to be pasted is said at once, and the others still come.
#[test]
fn a_paste_says_what_it_lacks_and_brings_the_rest() {
    let base = dir("lacks");
    let mut app = reel(&base.join("first"), &["one.mkv", "two.mkv"]);
    let gone = base.join("first/assets/two.mkv");
    std::fs::remove_file(&gone).unwrap();
    let videos = app.graph().iter().map(|(id, _)| id).collect();
    app.clipboard_action(ClipAction::Copy(videos));
    app.new_project(base.join("second"));
    app.clipboard_action(ClipAction::Paste { at: None });
    let said = "pasted with assets/one.mkv; could not find assets/two.mkv";
    assert_eq!(app.file_status(), said);
    let named = ["assets/one.mkv".to_owned(), gone.display().to_string()];
    assert_eq!(played(&app), named);
    while app.poll_files() {
        std::thread::yield_now();
    }
    assert_eq!(app.file_status(), said);
    assert_eq!(within(&base.join("second/assets")), ["one.mkv"]);
    std::fs::remove_dir_all(&base).ok();
}

/// **A file that cannot be copied is said**, the last of them does not say that all is well, and
/// nothing of it is there.
#[test]
fn a_file_that_does_not_come_is_said() {
    let base = dir("lost");
    let file = exported(&base, &["one.mkv", "two.mkv"]);
    let mut app = App::headless();
    app.new_project(base.join("second"));
    app.import_workspace_file(&file);
    // It is not read before the first is here.
    std::fs::remove_file(base.join("out/assets/two.mkv")).unwrap();
    while app.poll_files() {
        std::thread::yield_now();
    }
    assert!(app.file_status().starts_with("could not import two.mkv: "));
    assert_eq!(within(&base.join("second/assets")), ["one.mkv"]);
    assert_eq!(played(&app).len(), 2, "the workspace stays");
    std::fs::remove_dir_all(&base).ok();
}

/// **A project left while its media is copied is left whole**: with the files its own save names,
/// and with nothing where it was never saved.
#[test]
fn a_project_left_meanwhile_is_left_whole() {
    let base = dir("left");
    let file = exported(&base, &["one.mkv", "two.mkv"]);
    for saved in [true, false] {
        let root = base.join(format!("second-{saved}"));
        let mut app = App::headless();
        app.new_project(root.clone());
        app.import_workspace_file(&file);
        if saved {
            app.save_project().unwrap();
        }
        app.new_project(base.join(format!("third-{saved}")));
        assert!(!app.project().asset_paths().is_coming("assets/one.mkv"));
        while app.poll_files() {
            std::thread::yield_now();
        }
        let all: &[&str] = if saved { &["one.mkv", "two.mkv"] } else { &[] };
        assert_eq!(within(&root.join("assets")), all, "saved: {saved}");
        assert_eq!(
            app.project().assets().len(),
            0,
            "and nothing is in the next"
        );
    }
    std::fs::remove_dir_all(&base).ok();
}

/// A loose file becomes a project that is saved at once, and is on screen before its media.
#[test]
fn a_loose_file_is_a_project_before_its_media() {
    let base = dir("loose");
    let file = exported(&base, &["one.mkv"]);
    let mut app = App::headless();
    let prefs = Preferences {
        projects_dir: Some(base.join("projects")),
        ..Default::default()
    };
    app.use_preferences(Store::of(prefs));
    app.open_loose_workspace(&file);
    assert_eq!(app.file_status(), "importing one.mkv…");
    assert_eq!(app.project().root(), base.join("projects/Reel"));
    until(
        &mut app,
        "imported Reel (1 nodes) with 1 asset(s) into Reel",
    );
    assert_eq!(mark(&app.project().resolve("assets/one.mkv")), "one");
    std::fs::remove_dir_all(&base).ok();
}

/// While a file is on its way the project is not copied, exported or rendered without it.
#[test]
fn nothing_leaves_without_a_file_on_its_way() {
    let base = dir("without");
    let file = exported(&base, &["one.mkv"]);
    let mut app = App::headless();
    app.new_project(base.join("second"));
    app.import_workspace_file(&file);
    let on = app.active_workspace().unwrap();
    app.export_workspace(on, &base.join("too-soon"));
    assert_eq!(
        app.file_status(),
        "export: one.mkv is still being copied in"
    );
    app.save_project_as(base.join("copy"));
    assert_eq!(
        app.file_status(),
        "not saved: one.mkv is still being copied in"
    );
    assert!(!base.join("too-soon").exists() && !base.join("copy").exists());

    until(&mut app, "imported Reel (1 nodes) with 1 asset(s)");
    app.save_project_as(base.join("copy"));
    assert_eq!(within(&base.join("copy/assets")), ["one.mkv"]);
    std::fs::remove_dir_all(&base).ok();
}

/// **An export is there once it is whole**, and says so. It goes on while another project is
/// opened, and what is changed after it was asked for is not in it.
#[test]
fn an_export_is_there_once_it_is_whole() {
    let base = dir("export");
    let mut app = reel(&base.join("first"), &["one.mkv", "two.mkv"]);
    let on = app.graph().default_workspace();
    let out = base.join("out");
    app.export_workspace(on, &out);
    assert_eq!(app.file_status(), "exporting Reel…");
    add_on(&mut app, "checkerboard", on);
    app.new_project(base.join("second"));
    let done = "exported Reel.ssw with 2 asset(s)";
    let deadline = Instant::now() + Duration::from_secs(60);
    while app.file_status() != done {
        assert!(Instant::now() < deadline, "{}", app.file_status());
        // Its own file is the last to have its name.
        if out.join("Reel.ssw").exists() {
            let there = within(&out);
            let whole = there.iter().filter(|name| !name.contains(".part"));
            assert_eq!(whole.count(), 3, "{there:?}");
        }
        app.poll_files();
    }
    assert_eq!(
        within(&out),
        ["Reel.ssw", "assets/one.mkv", "assets/two.mkv"]
    );
    assert_eq!(mark(&out.join("assets/two.mkv")), "two");
    let file = supersilvia::workspace::read(&out.join("Reel.ssw")).unwrap();
    assert_eq!(file.nodes.len(), 2);
    std::fs::remove_dir_all(&base).ok();
}
