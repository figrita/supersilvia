// SPDX-License-Identifier: AGPL-3.0-or-later

//! Projects and workspace files written by somebody else.
//!
//! Each test writes a file a person might be sent, inside a temporary folder of its own, with
//! every file it must not reach beside it in that folder.

use emath::Pos2;
use std::path::{Path, PathBuf};
use supersilvia::graph::Graph;
use supersilvia::nodes::Assets as _;
use supersilvia::project::{self, Project};
use supersilvia::{App, nodes};

/// A new, empty folder for one test.
fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ssv-untrusted-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A project of one workspace holding a checkerboard, and its manifest.
fn saved(root: &Path) -> serde_json::Value {
    let mut graph = Graph::new();
    nodes::add_to_graph(&mut graph, "checkerboard", Pos2::ZERO).unwrap();
    Project::new(root.to_path_buf()).save(&graph).unwrap();
    serde_json::from_str(&std::fs::read_to_string(root.join(project::MANIFEST)).unwrap()).unwrap()
}

fn put(root: &Path, manifest: &serde_json::Value) {
    let text = serde_json::to_string(manifest).unwrap();
    std::fs::write(root.join(project::MANIFEST), text).unwrap();
}

fn only_workspace(root: &Path) -> PathBuf {
    std::fs::read_dir(root.join(project::WORKSPACES))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "ssw"))
        .unwrap()
}

/// A workspace file holding one Image/GIF node on `file`.
fn picture_workspace(file: &str) -> String {
    serde_json::json!({
        "format": "supersilvia-workspace", "version": 1, "name": "Sent", "kind": "video",
        "layout": "linear", "connections": [],
        "nodes": [{
            "id": 1, "slug": "imagegif", "pos": {"x": 0.0, "y": 0.0}, "controls": {},
            "options": {"file": file},
        }],
    })
    .to_string()
}

/// Every file under a folder, by its path from there.
fn files(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else {
                let path = entry.path();
                found.push(path.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    found.sort();
    found
}

/// A project file that says a save removed files elsewhere deletes none of them, by a path up
/// and out or a whole one, and neither does an autosave's.
#[test]
fn a_project_file_deletes_nothing_outside_its_folder() {
    let d = dir("removed");
    let root = d.join("project");
    let mut manifest = saved(&root);
    let victims = ["victim.txt", "victim.png", "other.ssw", "other.png"].map(|n| d.join(n));
    let inside = root.join("notes.ssw");
    for victim in victims.iter().chain([&inside]) {
        std::fs::write(victim, "precious").unwrap();
    }
    manifest["removed"] = serde_json::json!([
        "../../victim.txt",
        "../../other.ssw",
        d.join("victim.txt"),
        d.join("other.ssw"),
        "../notes.ssw",
    ]);
    put(&root, &manifest);
    let (_, graph, _) = Project::open(root.clone()).expect("the rest of it opens");
    assert_eq!(graph.iter().count(), 1);

    let autosave = root.join(project::AUTOSAVE);
    let mut hidden = saved(&autosave);
    hidden["removed"] = serde_json::json!(["../../../victim.txt", "../../../other.ssw"]);
    put(&autosave, &hidden);
    let mut app = App::headless();
    app.open_project(root.clone());

    for victim in victims.iter().chain([&inside]) {
        assert!(victim.exists(), "{} was deleted", victim.display());
    }
}

/// A workspace the project file keeps outside its own `workspaces/` is not read, is said, and
/// is not written by the next save.
#[test]
fn a_project_file_names_workspaces_in_its_own_folder_alone() {
    let d = dir("elsewhere");
    let other = d.join("other");
    saved(&other);
    let theirs = only_workspace(&other);
    let before = std::fs::read(&theirs).unwrap();
    let name = theirs.file_name().unwrap().to_string_lossy().into_owned();
    for (n, file) in [
        format!("../../other/workspaces/{name}"),
        theirs.display().to_string(),
        format!("..\\..\\other\\workspaces\\{name}"),
        "C:\\Windows\\win.ssw".to_owned(),
        "C:win.ssw".to_owned(),
        "\\\\server\\share\\a.ssw".to_owned(),
        "//server/share/a.ssw".to_owned(),
        "a.ssw:stream".to_owned(),
        "NUL.ssw".to_owned(),
        "com1".to_owned(),
        "..".to_owned(),
        String::new(),
    ]
    .into_iter()
    .enumerate()
    {
        let root = d.join(format!("project{n}"));
        let mut manifest = saved(&root);
        std::fs::remove_file(only_workspace(&root)).unwrap();
        manifest["workspaces"][0]["file"] = serde_json::json!(file);
        put(&root, &manifest);
        let (mut project, mut graph, warnings) = Project::open(root.clone()).expect("it opens");
        assert_eq!(graph.iter().count(), 0, "{file:?} was read");
        assert!(
            warnings
                .iter()
                .any(|w| w.to_string().contains("not the name of a workspace file")),
            "{file:?}: {warnings:?}"
        );
        nodes::add_to_graph(&mut graph, "zoom", Pos2::ZERO).unwrap();
        project.save(&graph).unwrap();
        assert_eq!(std::fs::read(&theirs).unwrap(), before, "{file:?}");
        assert!(only_workspace(&root).starts_with(root.join(project::WORKSPACES)));
        let text = std::fs::read_to_string(root.join(project::MANIFEST)).unwrap();
        let listed: serde_json::Value = serde_json::from_str(&text).unwrap();
        for workspace in listed["workspaces"].as_array().unwrap() {
            assert_ne!(workspace["file"], file.as_str());
        }
    }
}

/// A workspace dropped into the folder under a name no other machine can hold is taken in, and
/// the next save gives it one every machine can and leaves no second copy.
#[cfg(unix)]
#[test]
fn a_dropped_in_workspace_with_an_odd_name_is_kept_once() {
    let root = dir("odd").join("project");
    saved(&root);
    let odd = root.join(project::WORKSPACES).join("a:b\\c.ssw");
    std::fs::write(&odd, picture_workspace("")).unwrap();
    let (mut project, graph, _) = Project::open(root.clone()).unwrap();
    assert_eq!(graph.workspaces().len(), 2);
    project.save(&graph).unwrap();
    assert!(!odd.exists());
    let (_, graph, warnings) = Project::open(root).unwrap();
    assert_eq!(graph.workspaces().len(), 2, "{warnings:?}");
    assert_eq!(warnings, []);
}

/// Importing a workspace copies the files in the `assets/` it came with, and no other: not a
/// whole path, not one that climbs out of there, and not through a link.
#[test]
fn an_import_takes_media_only_from_the_assets_it_came_with() {
    let d = dir("import");
    std::fs::write(d.join("id_rsa"), "PRIVATE KEY").unwrap();
    let sent = d.join("sent");
    std::fs::create_dir_all(sent.join("assets/deeper")).unwrap();
    std::fs::write(sent.join("beside.png"), "PRIVATE KEY").unwrap();
    std::fs::write(sent.join("assets/ours.png"), "a picture").unwrap();
    std::fs::write(sent.join("assets/deeper/two.png"), "a second picture").unwrap();
    #[allow(unused_mut)]
    let mut refused = vec![
        d.join("id_rsa").display().to_string(),
        "assets/../../id_rsa".to_owned(),
        "assets/../beside.png".to_owned(),
        "assets/./../beside.png".to_owned(),
        "../id_rsa".to_owned(),
        "assets/deeper/two.png".to_owned(),
        "assets//etc/hostname".to_owned(),
        "assets/..\\..\\id_rsa".to_owned(),
        "assets/C:\\id_rsa".to_owned(),
        "\\\\server\\share\\id_rsa".to_owned(),
        "//server/share/id_rsa".to_owned(),
        "assets/".to_owned(),
        "assets/..".to_owned(),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(d.join("id_rsa"), sent.join("assets/linked.png")).unwrap();
        refused.push("assets/linked.png".to_owned());
    }
    for (n, value) in refused.iter().enumerate() {
        let file = sent.join(format!("sent{n}.ssw"));
        std::fs::write(&file, picture_workspace(value)).unwrap();
        let (project, _, report) = project::import(&file, &d.join("projects")).unwrap();
        assert_eq!(report.assets, [""; 0], "{value}");
        assert_eq!(report.missing, [value.as_str()]);
        assert_eq!(
            files(&project.root().join(project::ASSETS)),
            [""; 0],
            "{value}"
        );
    }

    let file = sent.join("good.ssw");
    std::fs::write(&file, picture_workspace("assets/ours.png")).unwrap();
    let (project, graph, report) = project::import(&file, &d.join("projects")).unwrap();
    assert_eq!(report.assets, ["assets/ours.png"]);
    assert_eq!(files(&project.root().join(project::ASSETS)), ["ours.png"]);
    let (_, node) = graph.iter().next().unwrap();
    assert_eq!(node.options["file"], "assets/ours.png");
}

/// Exporting a workspace copies this project's assets and nothing a hand-written file named
/// elsewhere on the machine.
#[test]
fn an_export_copies_nothing_from_outside_the_project() {
    let d = dir("export");
    std::fs::write(d.join("id_rsa"), "PRIVATE KEY").unwrap();
    for (n, value) in [
        d.join("id_rsa").display().to_string(),
        "assets/../../id_rsa".to_owned(),
    ]
    .iter()
    .enumerate()
    {
        let root = d.join(format!("project{n}"));
        saved(&root);
        std::fs::write(only_workspace(&root), picture_workspace(value)).unwrap();
        let (project, graph, _) = Project::open(root).unwrap();
        let out = d.join(format!("out{n}"));
        let workspace = graph.workspaces()[0].id;
        let report = project.export_workspace(&graph, workspace, &out).unwrap();
        assert_eq!(report.missing, [value.as_str()]);
        assert_eq!(files(&out.join(project::ASSETS)), [""; 0], "{value}");
    }
}

/// A reference under `assets/` that climbs out of it names no file anywhere else.
#[test]
fn a_reference_never_climbs_out_of_assets() {
    let root = dir("resolve");
    let project = Project::new(root.clone());
    let assets = root.join(project::ASSETS);
    let paths = project.asset_paths();
    for value in [
        "assets/../../id_rsa",
        "assets/..",
        "assets/a/../../b",
        "assets/.",
    ] {
        for path in [project.resolve(value), paths.resolve(value)] {
            assert_eq!(
                path.parent(),
                Some(assets.as_path()),
                "{value}: {}",
                path.display()
            );
            assert_ne!(path.file_name(), None, "{value}");
        }
    }
    assert_eq!(project.resolve("assets/a.png"), assets.join("a.png"));
    assert_eq!(
        project.resolve("assets/a/b.png"),
        assets.join("a").join("b.png")
    );
    #[cfg(unix)]
    assert_eq!(
        project.resolve("assets/a: b\\c.png"),
        assets.join("a: b\\c.png")
    );
}

/// The Camera node's device is a device and never a piece of a pipeline.
#[cfg(target_os = "linux")]
#[test]
fn a_camera_device_carries_no_pipeline() {
    let d = dir("camera");
    std::fs::write(d.join("secret"), "SECRET").unwrap();
    let root = d.join("project");
    saved(&root);
    let planted = d.join("planted");
    let device = format!(
        "/dev/null ! fakesink filesrc location={} ! filesink location={} videotestsrc",
        d.join("secret").display(),
        planted.display()
    );
    let text = serde_json::json!({
        "format": "supersilvia-workspace", "version": 1, "name": "Sent", "kind": "video",
        "layout": "linear", "connections": [],
        "nodes": [{
            "id": 1, "slug": "camera", "pos": {"x": 0.0, "y": 0.0}, "controls": {},
            "options": {"device": device},
        }],
    });
    std::fs::write(only_workspace(&root), text.to_string()).unwrap();
    let mut app = App::headless();
    app.open_project(root);
    app.publish_plan();
    app.tick(1.0 / 60.0);
    let problems: Vec<String> = app.problems().into_iter().map(|p| p.text).collect();
    assert!(
        problems.iter().any(|p| p.contains("is not a camera")),
        "{problems:?}"
    );
    assert!(!planted.exists());
}

/// A clip whose name ends in a backslash, which would run a quoted path on into the text after
/// it, is a clip like any other: its name is never read as a pipeline.
#[cfg(unix)]
#[test]
fn a_clips_name_is_never_pipeline_text() {
    use supersilvia::video::clip::{Codec, Settings, Transcode};
    use supersilvia::video::encode::Encoder;
    let Some(codec) = Codec::probe() else {
        eprintln!("no hardware codec pair here; skipping");
        return;
    };
    let d = dir("clip");
    let made = d.join("made.mp4");
    let mut encoder = Encoder::start(&made, 320, 240, 30.0).unwrap();
    for shade in 0..10 {
        encoder.push(&vec![shade * 20; 320 * 240 * 4]).unwrap();
    }
    encoder.finish().unwrap();
    for name in [
        "ends\\",
        "a\" ! fakesink name=\"b.mp4",
        "a\\\" ! fakesink \\",
    ] {
        let source = d.join(name);
        std::fs::copy(&made, &source).unwrap();
        let settings = Settings {
            max_height: 240,
            codec,
        };
        let job = Transcode::start(source, d.join("cache").join("out.mp4"), settings);
        let started = std::time::Instant::now();
        let result = loop {
            if let Some(result) = job.result() {
                break result;
            }
            assert!(started.elapsed().as_secs() < 60, "{name:?} never finished");
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(result.is_ok(), "{name:?}: {result:?}");
    }
}
