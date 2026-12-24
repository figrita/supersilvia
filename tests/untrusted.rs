// SPDX-License-Identifier: AGPL-3.0-or-later

//! Projects and workspace files written by somebody else.
//!
//! Each test writes a file a person might be sent, inside a temporary folder of its own, with
//! every file it must not reach beside it in that folder.

use emath::Pos2;
use std::path::{Path, PathBuf};
use supersilvia::compile::Diagnostic::TooLong;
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
        let (project, _, report, _) = project::import(&file, &d.join("projects")).unwrap();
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
    let (project, graph, report, _) = project::import(&file, &d.join("projects")).unwrap();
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
    app.turn_on_devices();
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
            short_side: 240,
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

/// A project another process has open opens with a warning and is only read: that one's save going
/// on is not moved aside, and its autosave is neither offered, written nor deleted. The process
/// is stood in for by a lock taken as one takes it.
#[test]
fn a_project_open_elsewhere_is_said_and_left_alone() {
    let d = dir("open-elsewhere");
    let root = d.join("friday");
    saved(&root);
    let (theirs, _, _) = Project::open(root.clone()).unwrap();
    let mut graph = Graph::new();
    nodes::add_to_graph(&mut graph, "circle", Pos2::ZERO).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    theirs.autosave(&graph, &mut None).unwrap();
    let staged = root.join("workspaces/Workspace 1.ssw.2.tmp");
    std::fs::write(&staged, "theirs, half written").unwrap();
    let lock = std::fs::File::create(root.join(".lock")).unwrap();
    lock.try_lock().unwrap();
    let before = files(&root);

    let mut app = App::headless();
    app.open_project(root.clone());
    assert_eq!(app.project().root(), root, "it opens");
    let said = "friday is open in another supersilvia too";
    assert!(app.toast().unwrap().contains(said), "{:?}", app.toast());
    assert!(app.recovery_offered().is_none());
    assert_eq!(files(&root), before);

    let workspace = app.graph().default_workspace();
    let edit = |app: &mut App| {
        app.apply(supersilvia::command::Command::AddNode {
            slug: "circle",
            at: Pos2::ZERO,
            workspace,
        })
        .unwrap();
    };
    edit(&mut app);
    app.autosave_tick(0.0);
    app.wait_for_autosave();
    assert_eq!(files(&root), before, "no autosave over theirs");
    app.save_project().unwrap();
    assert!(root.join(project::AUTOSAVE).is_dir(), "nor is it deleted");

    // The lock goes with the process: the file left behind is no lock.
    drop(lock);
    assert!(root.join(".lock").exists());
    let mut after = App::headless();
    after.open_project(root.clone());
    assert!(after.problems().is_empty(), "{:?}", after.problems());

    // Held by this one from there on, and let go of with the project.
    let lock = std::fs::File::open(root.join(".lock")).unwrap();
    assert!(lock.try_lock().is_err());
    after.new_project(d.join("saturday"));
    assert!(lock.try_lock().is_ok());
    assert!(!root.join("saturday/.lock").exists());
}

/// A save whose files something else moved away while it was written is not committed.
#[test]
fn a_save_missing_a_file_it_wrote_fails() {
    let d = dir("save-robbed");
    let root = d.join("project");
    saved(&root);
    let (mut project, graph, _) = Project::open(root.clone()).unwrap();
    let before = std::fs::read(root.join(project::MANIFEST)).unwrap();
    let rob = || {
        for file in files(&root).iter().filter(|f| f.ends_with(".2.tmp")) {
            std::fs::remove_file(root.join(file))?;
        }
        Ok(())
    };
    let failed = project.save_with(&graph, &mut { rob }).unwrap_err();
    assert!(failed.to_string().contains("another program"), "{failed}");
    assert_eq!(std::fs::read(root.join(project::MANIFEST)).unwrap(), before);
    Project::open(root).unwrap();
}

/// Links and pipes are made as a Unix archive holds them.
#[cfg(unix)]
mod links {
    use super::*;
    use std::os::unix::fs::symlink;

    /// Puts something at the first path, which may lead to the second.
    type Plant = fn(&Path, &Path);

    fn pipe(path: &Path) {
        let made = std::process::Command::new("mkfifo").arg(path).status();
        assert!(made.unwrap().success());
    }

    /// What `work` answers, which must not wait on a pipe or read without end.
    fn promptly<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(work()));
        rx.recv_timeout(std::time::Duration::from_secs(20))
            .expect("it waits on something that is not a file")
    }

    /// A project whose folder, or a folder above it, is a link opens and saves as any other.
    #[test]
    fn a_project_reached_through_a_link_opens_and_saves() {
        let d = dir("linked-root");
        std::fs::create_dir_all(d.join("drive")).unwrap();
        symlink(d.join("drive"), d.join("sets")).unwrap();
        saved(&d.join("drive/tonight"));
        std::fs::create_dir_all(d.join("drive/tonight/assets")).unwrap();
        std::fs::write(d.join("drive/tonight/assets/a.png"), "a").unwrap();
        symlink(d.join("drive/tonight"), d.join("tonight")).unwrap();
        for root in [d.join("sets/tonight"), d.join("tonight")] {
            let (mut project, graph, warnings) = Project::open(root).unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(graph.iter().count(), 1);
            assert!(project.resolve("assets/a.png").is_file());
            project.save(&graph).unwrap();
        }
    }

    /// The project file or a workspace file that is a pipe, a device without end, or a link to
    /// a file elsewhere is not read.
    #[test]
    fn only_ordinary_files_of_the_project_are_read() {
        let d = dir("not-files");
        let private = d.join("private.ssw");
        std::fs::write(&private, picture_workspace("private")).unwrap();
        let plants: [(&str, Plant); 3] = [
            ("pipe", |at, _| pipe(at)),
            ("endless", |at, _| symlink("/dev/zero", at).unwrap()),
            ("linked", |at, private| symlink(private, at).unwrap()),
        ];
        for (name, plant) in plants {
            let root = d.join(name);
            saved(&root);
            let file = only_workspace(&root);
            std::fs::remove_file(&file).unwrap();
            plant(&file, &private);
            // One the project file does not list, too.
            plant(&root.join("workspaces/stray.ssw"), &private);
            let (_, graph, warnings) = promptly({
                let root = root.clone();
                move || Project::open(root).unwrap()
            });
            assert_eq!(graph.iter().count(), 0, "{name}");
            let said: Vec<String> = warnings.iter().map(ToString::to_string).collect();
            assert_eq!(said.len(), 2, "{name}: {said:?}");

            std::fs::remove_file(root.join(project::MANIFEST)).unwrap();
            plant(&root.join(project::MANIFEST), &private);
            assert!(promptly(move || Project::open(root).is_err()), "{name}");
        }
        let loose = d.join("loose.ssw");
        pipe(&loose);
        let into = d.join("into");
        assert!(promptly(move || project::import(&loose, &into).is_err()));
    }

    /// A file far larger than any project's is refused before it is read.
    #[test]
    fn a_file_too_large_to_be_a_workspace_is_not_read() {
        let d = dir("huge");
        let root = d.join("project");
        saved(&root);
        let file = std::fs::File::create(only_workspace(&root)).unwrap();
        file.set_len(1 << 40).unwrap();
        let (_, graph, warnings) = promptly(move || Project::open(root).unwrap());
        assert_eq!(graph.iter().count(), 0);
        assert!(
            warnings[0].to_string().contains("larger than"),
            "{warnings:?}"
        );
    }

    /// Links lying where a save writes are not written through.
    #[test]
    fn a_save_writes_through_no_link() {
        let d = dir("save-links");
        let root = d.join("project");
        let manifest = saved(&root);
        let victim = d.join("victim.txt");
        std::fs::write(&victim, "precious").unwrap();
        let file = only_workspace(&root);
        let staged = format!(
            "{}.{}.tmp",
            file.file_name().unwrap().to_string_lossy(),
            manifest["save"].as_u64().unwrap() + 1
        );
        let (mut project, graph, _) = Project::open(root.clone()).unwrap();
        symlink(&victim, root.join("project.ssp.tmp")).unwrap();
        symlink(&victim, root.join("workspaces").join(staged)).unwrap();
        project.save(&graph).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "precious");
        assert!(!file.is_symlink());
        assert!(!root.join(project::MANIFEST).is_symlink());
        Project::open(root).unwrap();
    }

    /// A project whose own folders are links to folders elsewhere writes nothing in those.
    #[test]
    fn a_projects_folders_are_its_own() {
        for name in [project::WORKSPACES, project::ASSETS, project::AUTOSAVE] {
            let d = dir(&format!("folder-{name}"));
            let root = d.join("project");
            saved(&root);
            let elsewhere = d.join("elsewhere");
            std::fs::create_dir_all(&elsewhere).unwrap();
            std::fs::write(elsewhere.join("precious.txt"), "precious").unwrap();
            let own = root.join(name);
            if own.exists() {
                for entry in std::fs::read_dir(&own).unwrap().flatten() {
                    std::fs::copy(entry.path(), elsewhere.join(entry.file_name())).unwrap();
                }
                std::fs::remove_dir_all(&own).unwrap();
            }
            symlink(&elsewhere, &own).unwrap();
            let before = files(&elsewhere);
            let loose = d.join("loose.png");
            std::fs::write(&loose, "loose").unwrap();
            if let Ok((mut project, graph, _)) = Project::open(root.clone()) {
                assert_ne!(name, project::WORKSPACES, "its workspaces are not its own");
                let refused = project.import_asset(&loose).is_err();
                assert_eq!(refused, name == project::ASSETS);
                project.autosave(&graph, &mut None).unwrap();
                project.save(&graph).unwrap();
            }
            assert_eq!(files(&elsewhere), before, "{name}");
        }
    }

    /// A picture on a node, saved with the project: `reference` in its file option.
    fn naming(root: &Path, reference: &str) -> (Project, supersilvia::graph::Graph) {
        saved(root);
        let file = only_workspace(root);
        std::fs::write(&file, picture_workspace(reference)).unwrap();
        let (project, graph, _) = Project::open(root.to_path_buf()).unwrap();
        (project, graph)
    }

    /// Media kept on another drive plays through a link to it or to its folder, and is listed; a
    /// pipe or a device in `assets/` is never opened, and the project says so.
    #[test]
    fn media_on_another_drive_is_read_through_a_link() {
        let d = dir("linked-media");
        let root = d.join("project");
        saved(&root);
        let assets = root.join("assets");
        std::fs::create_dir_all(assets.join("more")).unwrap();
        std::fs::create_dir_all(d.join("drive")).unwrap();
        std::fs::write(d.join("drive/big.png"), "a big one").unwrap();
        std::fs::write(assets.join("own.png"), "own").unwrap();
        symlink("own.png", assets.join("alias.png")).unwrap();
        symlink(d.join("drive/big.png"), assets.join("big.png")).unwrap();
        symlink(d.join("drive/big.png"), assets.join("more/out.png")).unwrap();
        symlink(d.join("drive"), assets.join("folder")).unwrap();
        symlink("..", assets.join("more/round")).unwrap();
        symlink("nowhere", assets.join("dead.png")).unwrap();
        symlink("/dev/zero", assets.join("endless.png")).unwrap();
        pipe(&assets.join("pipe.png"));
        let (project, _, warnings) = Project::open(root.clone()).unwrap();
        let paths = project.asset_paths();
        for name in ["pipe.png", "endless.png", "dead.png"] {
            let reference = format!("assets/{name}");
            assert!(!project.resolve(&reference).exists(), "{name}");
            assert!(!paths.resolve(&reference).exists(), "{name}");
        }
        for name in ["alias.png", "big.png", "more/out.png", "folder/big.png"] {
            assert!(paths.resolve(&format!("assets/{name}")).is_file(), "{name}");
        }
        let said: Vec<String> = warnings.iter().map(ToString::to_string).collect();
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said.iter().all(|s| s.contains("not an ordinary file")));
        let listed: Vec<(String, u64)> = project
            .assets()
            .into_iter()
            .map(|a| (a.name, a.size))
            .collect();
        assert_eq!(
            listed,
            [
                ("alias.png".to_string(), 3),
                ("big.png".to_string(), 9),
                ("own.png".to_string(), 3)
            ]
        );
    }

    /// `assets/` itself may be a link to a folder on another drive, whose media is listed and
    /// plays; nothing is written in it, or removed from it.
    #[test]
    fn a_linked_assets_folder_is_read_and_never_written() {
        let d = dir("linked-assets");
        let root = d.join("project");
        std::fs::create_dir_all(d.join("drive")).unwrap();
        std::fs::write(d.join("drive/big.png"), "a big one").unwrap();
        naming(&root, "assets/big.png");
        symlink(d.join("drive"), root.join("assets")).unwrap();
        let (mut project, graph, warnings) = Project::open(root).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(project.resolve("assets/big.png").is_file());
        assert_eq!(project.assets().len(), 1);
        project.save(&graph).unwrap();
        let loose = d.join("loose.png");
        std::fs::write(&loose, "loose").unwrap();
        let refused = project.import_asset(&loose).unwrap_err().to_string();
        assert!(refused.contains("nothing is written there"), "{refused}");
        let unused = supersilvia::graph::Graph::new();
        assert!(project.remove_asset(&unused, "assets/big.png").is_err());
        assert_eq!(files(&d.join("drive")), ["big.png"]);
    }

    /// What a link leads to leaves with no copy nobody picked it for: not with Save as, an
    /// export, an import or a paste. Removing the asset removes the link.
    #[test]
    fn a_links_target_is_never_copied_or_deleted() {
        let d = dir("linked-copies");
        let private = d.join("private.png");
        std::fs::write(&private, "private").unwrap();
        let root = d.join("project");
        naming(&root, "assets/out.png");
        std::fs::create_dir_all(root.join("assets")).unwrap();
        symlink(&private, root.join("assets/out.png")).unwrap();
        let (project, graph, _) = Project::open(root.clone()).unwrap();
        assert_eq!(project.linked_out(&graph), ["assets/out.png"]);

        let id = graph.workspaces()[0].id;
        let report = project.export_workspace(&graph, id, &d.join("out"));
        assert_eq!(report.unwrap().missing, ["assets/out.png"]);
        assert!(!d.join("out/assets").exists());

        // A loose workspace with the same link beside it.
        let beside = d.join("beside");
        std::fs::create_dir_all(beside.join("assets")).unwrap();
        std::fs::write(beside.join("a.ssw"), picture_workspace("assets/out.png")).unwrap();
        symlink(&private, beside.join("assets/out.png")).unwrap();
        let (into, _, report, _) = project::import(&beside.join("a.ssw"), &d.join("into")).unwrap();
        assert_eq!(report.missing, ["assets/out.png"]);
        assert!(into.assets().is_empty());

        let mut app = App::headless();
        app.open_project(root.clone());
        let nodes = app.graph().iter().map(|(id, _)| id).collect();
        app.clipboard_action(supersilvia::ui::ClipAction::Copy(nodes));
        app.new_project(d.join("other"));
        app.clipboard_action(supersilvia::ui::ClipAction::Paste { at: None });
        assert_eq!(app.graph().iter().count(), 1);
        assert!(app.project().assets().is_empty(), "a paste copied it");
        assert!(
            app.file_status().contains("not copied, a link"),
            "{}",
            app.file_status()
        );

        app.open_project(root);
        app.save_project_as(d.join("copy"));
        assert!(files(&d.join("copy/assets")).is_empty());
        assert!(
            app.file_status().contains("saved without assets/out.png"),
            "{}",
            app.file_status()
        );

        // Picked by hand it is a file like any other, and the link is not taken for its copy.
        let picked = project.import_asset(&private).unwrap();
        assert_eq!(picked, "assets/private.png");
        assert!(!project.resolve(&picked).is_symlink());

        let unused = supersilvia::graph::Graph::new();
        project.remove_asset(&unused, "assets/out.png").unwrap();
        assert!(private.is_file());
        assert_eq!(files(&d.join("project/assets")), ["private.png"]);
    }

    /// A painting is a picture the next save writes out, so one that is a link to a picture
    /// elsewhere is not read, unless its name says it is that picture.
    #[test]
    fn a_painting_is_not_somebodys_picture() {
        let d = dir("linked-painting");
        let picture = |shade: u8| supersilvia::graph::Painting::new(2, 2, vec![shade; 16], 0);
        let named = |reference: &str| {
            let mut file: serde_json::Value = serde_json::from_str(&picture_workspace("")).unwrap();
            file["nodes"][0]["slug"] = "drawingcanvas".into();
            file["nodes"][0]["options"] = serde_json::json!({});
            file["nodes"][0]["values"] =
                serde_json::json!({ "painting": { "Painting": { "file": reference } } });
            file.to_string()
        };
        let png = |path: &Path| {
            let image = supersilvia::video::png::Image {
                width: 2,
                height: 2,
                rgba: vec![255; 16],
            };
            supersilvia::video::png::write(path, &image).unwrap();
        };
        let private = d.join("private.png");
        png(&private);
        let own = picture(255).file().to_string();
        for (reference, read) in [
            ("assets/painting-0123456789abcdef.png", false),
            (&own, true),
        ] {
            let root = d.join(if read { "own" } else { "theirs" });
            saved(&root);
            std::fs::write(only_workspace(&root), named(reference)).unwrap();
            std::fs::create_dir_all(root.join("assets")).unwrap();
            symlink(&private, root.join(reference)).unwrap();
            let (_, graph, warnings) = Project::open(root).unwrap();
            let is_read = graph
                .iter()
                .flat_map(|(_, n)| n.values.values())
                .filter_map(supersilvia::graph::Value::painting)
                .map(supersilvia::graph::Painting::is_read)
                .collect::<Vec<_>>();
            assert_eq!(is_read, [read], "{warnings:?}");
            assert_eq!(warnings.is_empty(), read, "{warnings:?}");
        }
    }

    /// An import writes over no link planted at the name it copies under.
    #[test]
    fn an_import_is_copied_through_no_link() {
        let d = dir("linked-part");
        let root = d.join("project");
        let (project, _) = naming(&root, "");
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(d.join("precious.txt"), "precious").unwrap();
        symlink(d.join("precious.txt"), root.join("assets/.a.mov.part")).unwrap();
        std::fs::write(d.join("a.mov"), "a clip").unwrap();
        project.import_asset(&d.join("a.mov")).unwrap();
        assert_eq!(files(&root.join("assets")), ["a.mov"]);
        assert!(!root.join("assets/a.mov").is_symlink());
        let precious = std::fs::read_to_string(d.join("precious.txt")).unwrap();
        assert_eq!(precious, "precious");
    }

    /// An option may name any path, and one that is a pipe holds up nothing that reads media.
    #[test]
    fn media_that_is_a_pipe_is_refused() {
        let d = dir("media-pipe");
        let path = d.join("pipe.png");
        pipe(&path);
        let cache = d.join("cache");
        promptly(move || {
            assert!(supersilvia::video::clip::discover(&path).is_err());
            assert!(supersilvia::audio::Track::decode(&path, &cache).is_err());
            assert!(supersilvia::video::clip::write_poster(&path, &cache.join("p.png")).is_err());
            let (project, _, _) = {
                let root = cache.parent().unwrap().join("project");
                saved(&root);
                Project::open(root).unwrap()
            };
            assert!(project.import_asset(&path).is_err());
        });
    }

    /// The launch brings in what this user's own scratch folders hold, and follows no link in a
    /// temp folder every user can write to: neither a scratch folder that is one, nor a file in
    /// one.
    #[test]
    fn the_launch_recovers_only_this_users_own_folders() {
        let d = dir("launch-links");
        let (into, temp) = (d.join("projects"), d.join("temp"));
        let theirs = d.join("theirs/workspaces");
        for folder in [&into, &temp, &theirs] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(theirs.join("Planted.ssw.1.tmp"), picture_workspace("")).unwrap();
        symlink(d.join("theirs"), temp.join("supersilvia-scratch-1-0")).unwrap();
        let found = |into: &Path, temp: &Path| {
            let (into, temp) = (into.to_path_buf(), temp.to_path_buf());
            promptly(move || project::UnfinishedSave::at_launch(&into, &temp))
        };
        assert!(found(&into, &temp).is_empty(), "a linked folder");

        let own = temp.join("supersilvia-scratch-2-0/workspaces");
        std::fs::create_dir_all(&own).unwrap();
        symlink(
            theirs.join("Planted.ssw.1.tmp"),
            own.join("Linked.ssw.1.tmp"),
        )
        .unwrap();
        pipe(&own.join("Pipe.ssw.1.tmp"));
        assert!(found(&into, &temp).is_empty(), "a linked file and a pipe");

        std::fs::write(own.join("Mine.ssw.1.tmp"), picture_workspace("")).unwrap();
        assert_eq!(found(&into, &temp).len(), 1);
    }

    /// A link in `cache/` is not a file the program derived, so it is gone before anything
    /// plays or writes it.
    #[test]
    fn cache_holds_no_links() {
        let d = dir("cache-links");
        let root = d.join("project");
        saved(&root);
        std::fs::create_dir_all(root.join("cache")).unwrap();
        std::fs::write(d.join("private.mp4"), "private").unwrap();
        symlink(d.join("private.mp4"), root.join("cache/a.mp4")).unwrap();
        symlink(d.join("private.mp4"), root.join("cache/a.part")).unwrap();
        pipe(&root.join("cache/b.mp4"));
        std::fs::write(root.join("cache/c.mp4"), "own").unwrap();
        Project::open(root.clone()).unwrap();
        assert_eq!(files(&root.join("cache")), ["c.mp4"]);
        assert!(d.join("private.mp4").exists());
    }
}

/// A node, the output that feeds it and the input it is fed at.
type Link = (&'static str, &'static str, &'static str);

/// A chain far longer than anyone patches, which a file may still hold, runs: pictures, and
/// solids, whose bounds are followed up the chain too.
#[test]
fn a_very_long_chain_does_not_end_the_program() {
    let node = |id: usize, slug: &str| {
        serde_json::json!({
            "id": id, "slug": slug, "pos": {"x": 0.0, "y": 0.0}, "controls": {}, "options": {},
        })
    };
    let cable = |from: usize, out: &str, key: &str| {
        serde_json::json!({
            "from": {"node": from, "key": out}, "to": {"node": from + 1, "key": key},
        })
    };
    let long = 3000;
    // What each chain starts with, repeats and ends in.
    let chains: [(&str, Link, &[Link]); 2] = [
        (
            "checkerboard",
            ("zoom", "output", "input"),
            &[("output", "output", "input")],
        ),
        (
            "sphere",
            ("union", "solid", "a"),
            &[
                ("solidrender", "solid", "solid"),
                ("output", "output", "input"),
            ],
        ),
    ];
    for (name, middle, last) in chains {
        let root = dir(&format!("chain-{name}")).join("project");
        saved(&root);
        let mut nodes = vec![node(1, name)];
        let mut connections = Vec::new();
        for (slug, out, key) in std::iter::repeat_n(&middle, long).chain(last) {
            connections.push(cable(nodes.len(), out, key));
            nodes.push(node(nodes.len() + 1, slug));
        }
        let (count, cables) = (nodes.len(), connections.len());
        let text = serde_json::json!({
            "format": "supersilvia-workspace", "version": 1, "name": "Chain", "kind": "video",
            "layout": "linear", "nodes": nodes, "connections": connections,
        });
        std::fs::write(only_workspace(&root), text.to_string()).unwrap();
        let mut app = App::headless();
        app.open_project(root);
        assert_eq!(app.graph().iter().count(), count, "{name}");
        assert_eq!(app.graph().connections().len(), cables, "{name}");
        app.publish_plan();
        app.tick(0.016);
        let output = supersilvia::graph::NodeId(count as u32);
        let shader = supersilvia::compile::wgsl::build(app.graph(), output).unwrap();
        assert!(
            shader.diagnostics.iter().any(|d| matches!(d, TooLong(_))),
            "and the Output says it is cut short: {:?}",
            shader.diagnostics
        );
    }
}

/// Ids and counters at the largest a file can hold leave every id its own: a node or a
/// workspace added takes one nothing has, and the project saves and opens.
#[test]
fn ids_at_their_largest_are_never_given_twice() {
    use supersilvia::graph::{NodeId, WorkspaceId, WorkspaceKind};
    let d = dir("largest-ids");
    let root = d.join("project");
    let mut manifest = saved(&root);
    let file = only_workspace(&root);
    for (node, workspace, counter) in [
        (u32::MAX, u32::MAX, u32::MAX),
        (u32::MAX, u32::MAX, 1),
        (1, 1, u32::MAX),
    ] {
        let text = std::fs::read_to_string(&file).unwrap();
        let mut read: serde_json::Value = serde_json::from_str(&text).unwrap();
        read["nodes"][0]["id"] = node.into();
        std::fs::write(&file, read.to_string()).unwrap();
        manifest["workspaces"][0]["id"] = workspace.into();
        manifest["open"] = serde_json::json!([workspace]);
        manifest["active"] = serde_json::json!({"workspace": workspace});
        manifest["next_node_id"] = counter.into();
        manifest["next_workspace_id"] = counter.into();
        manifest["save"] = u64::MAX.into();
        // Another file in the folder, whose nodes and workspace are given ids as it arrives.
        std::fs::write(
            root.join("workspaces/stray.ssw"),
            picture_workspace("assets/a.png"),
        )
        .unwrap();
        put(&root, &manifest);

        let (mut project, mut graph, _) = Project::open(root.clone()).unwrap();
        assert!(graph.get(NodeId(node)).is_some());
        assert!(graph.has_workspace(WorkspaceId(workspace)));
        for _ in 0..3 {
            nodes::add_to_graph(&mut graph, "circle", Pos2::ZERO).unwrap();
            graph.add_workspace("More".to_owned(), WorkspaceKind::Video);
        }
        assert_eq!(graph.iter().count(), 5, "each node has an id of its own");
        let ids: std::collections::BTreeSet<_> = graph.workspaces().iter().map(|w| w.id).collect();
        assert_eq!(ids.len(), 5, "and each workspace");
        project.save(&graph).unwrap();
        let (_, again, warnings) = Project::open(root.clone()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(again.iter().count(), 5);
        assert_eq!(again.workspaces().len(), 5);

        // As it was, for the next of them.
        std::fs::remove_dir_all(&root).unwrap();
        manifest = saved(&root);
    }

    // One nobody can read keeps its id from the empty one the project then opens on.
    std::fs::write(&file, "not a workspace").unwrap();
    manifest["workspaces"][0]["id"] = u32::MAX.into();
    put(&root, &manifest);
    let (_, graph, _) = Project::open(root).unwrap();
    assert!(!graph.has_workspace(WorkspaceId(u32::MAX)));
}
