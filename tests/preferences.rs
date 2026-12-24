// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: the preferences file.
//!
//! Every test writes under its own directory in the system temp, and the store under test is
//! given that path explicitly, so nothing here can touch a real `preferences.json`.

use std::path::PathBuf;
use supersilvia::preferences::{
    InterfaceSize, Placement, Preferences, StatusFolds, Store, WindowGeometry,
};
use supersilvia::timeline::words::{Look, Style};

/// A directory of this test's own, named so two tests running at once cannot collide.
fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ssw-prefs-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_defaults_are_what_the_app_did_before_there_was_a_file() {
    let prefs = Preferences::default();
    assert!(!prefs.show_status_box, "the readout is off");
    assert_eq!(prefs.window, WindowGeometry::default());
    assert_eq!(
        prefs.window.size,
        [1280.0, 720.0],
        "the size main.rs used to hardcode"
    );
    assert_eq!(prefs.window.position, None, "the window manager decides");
    assert!(!prefs.window.maximized);
    assert!(prefs.recent.is_empty());
}

#[test]
fn a_file_round_trips() {
    let path = dir("round-trip").join("preferences.json");

    let mut written = Preferences {
        show_status_box: true,
        show_fps: true,
        // Every field that is not a default, so a new one added without a thought for the
        // file shows up here rather than on somebody's disk.
        port_hover_highlight: false,
        cable_droop: false,
        phi_cables: true,
        node_shadow: false,
        scroll_x_inverted: true,
        default_layout: supersilvia::graph::LayoutMode::Linear,
        status_folds: StatusFolds {
            gpu: true,
            editor: false,
            all_outputs: true,
            ..StatusFolds::default()
        },
        window: WindowGeometry {
            size: [900.0, 600.0],
            position: Some([12.0, 34.0]),
            maximized: true,
        },
        interface_size: InterfaceSize::Percent150,
        projects_dir: Some(PathBuf::from("/media/shows")),
        windows: [
            (
                "Status box".to_string(),
                Placement {
                    pos: [40.0, 80.0],
                    size: Some([500.0, 700.0]),
                },
            ),
            (
                "Preferences".to_string(),
                Placement {
                    pos: [300.0, 20.0],
                    size: None,
                },
            ),
        ]
        .into(),
        looks: vec![Look {
            name: "Sunday".into(),
            style: Style::captions(),
        }],
        ..Preferences::default()
    };
    written.push_recent(PathBuf::from("/projects/one"));
    written.save(&path);

    assert_eq!(Preferences::load(&path), written);
}

/// Looks somebody keeps are there in the next run. Each has a name of its own, whatever the file
/// says, and is in lengths there are.
#[test]
fn looks_are_kept_by_names_of_their_own() {
    let path = dir("looks").join("preferences.json");
    let named = |name: &str| Look {
        name: name.into(),
        style: Style::plain(),
    };
    let names = |store: &Store| -> Vec<String> {
        let looks = store.get().looks.iter();
        looks.map(|look| look.name.clone()).collect()
    };
    let mut store = Store::load(Some(path.clone()));
    for name in ["Mine", "Clean", "Mine"] {
        store.keep_look(named(name));
    }
    assert_eq!(names(&store), ["Mine", "Clean 2", "Mine 2"]);
    store.rename_look("Mine", "Mine 2");
    assert_eq!(names(&store), ["Mine 2 2", "Clean 2", "Mine 2"]);
    store.rename_look("Mine 2 2", "Sunday");
    store.rename_look("Nobody", "Somebody");
    store.remove_look("Mine 2");
    store.flush();
    assert_eq!(
        names(&Store::load(Some(path.clone()))),
        ["Sunday", "Clean 2"]
    );

    let mut wild = named("Mine");
    wild.style.size = 1_000_000;
    let looks = vec![wild.clone(), wild];
    let prefs = Preferences {
        looks,
        ..Preferences::default()
    };
    prefs.save(&path);
    let store = Store::load(Some(path));
    assert_eq!(names(&store), ["Mine", "Mine 2"]);
    assert!(store.get().looks.iter().all(|look| look.style.size < 5000));
}

/// The interface size is written as it is picked and read back by the next run, and it is
/// egui's zoom factor.
#[test]
fn the_interface_size_is_kept() {
    let path = dir("interface-size").join("preferences.json");
    let mut store = Store::load(Some(path.clone()));
    assert_eq!(store.get().interface_size, InterfaceSize::Percent100);
    assert_eq!(
        store.get().scale(),
        1.0,
        "the default is the display's own scale"
    );

    store.set_interface_size(InterfaceSize::Percent125);
    store.flush();
    let back = Store::load(Some(path)).get().clone();
    assert_eq!(
        back.interface_size,
        InterfaceSize::Percent125,
        "the next run reads it back"
    );
    assert_eq!(back.scale(), 1.25);
    assert!(
        InterfaceSize::ALL
            .windows(2)
            .all(|pair| pair[0].0.factor() < pair[1].0.factor()),
        "each size is larger than the one before"
    );
}

/// The projects folder is the default until one is chosen, and choosing the default's own
/// path stores no choice, so the file keeps following the documents folder.
#[test]
fn the_projects_folder_is_the_default_until_another_is_chosen() {
    let default = supersilvia::project::default_projects_dir();
    assert_eq!(Preferences::default().projects_dir(), default);

    let mut store = Store::in_memory();
    store.set_projects_dir(PathBuf::from("/media/shows"));
    assert_eq!(
        store.get().projects_dir(),
        Some(PathBuf::from("/media/shows"))
    );
    if let Some(default) = default {
        store.set_projects_dir(default.clone());
        assert_eq!(store.get().projects_dir, None, "the default is no choice");
        assert_eq!(store.get().projects_dir(), Some(default));
    }
}

#[test]
fn a_missing_file_is_the_defaults() {
    let path = dir("missing").join("nothing-here.json");
    assert_eq!(Preferences::load(&path), Preferences::default());
}

#[test]
fn a_truncated_file_is_the_defaults() {
    let path = dir("truncated").join("preferences.json");
    std::fs::write(&path, r#"{"show_status_box": tr"#).unwrap();
    assert_eq!(Preferences::load(&path), Preferences::default());
}

#[test]
fn a_file_from_a_newer_build_is_the_defaults() {
    let path = dir("newer").join("preferences.json");
    std::fs::write(&path, r#"{"version": 99, "show_status_box": true}"#).unwrap();
    assert_eq!(
        Preferences::load(&path),
        Preferences::default(),
        "a version this build cannot read is not half-applied"
    );
}

#[test]
fn a_field_this_build_does_not_know_is_ignored() {
    let path = dir("unknown-field").join("preferences.json");
    // `theme` used to stand in for the unknown field here and is now a real one, so the
    // example has to be something this build genuinely has never heard of. That is the
    // point of the test: a file written by a later supersilvia still opens in this one.
    std::fs::write(
        &path,
        r#"{"show_status_box": true, "a_field_from_a_later_build": {"nested": [1, 2]}}"#,
    )
    .unwrap();
    let prefs = Preferences::load(&path);
    assert!(prefs.show_status_box, "the fields it knows still load");
    assert_eq!(prefs.window, WindowGeometry::default());
}

#[test]
fn a_file_with_one_field_defaults_the_rest() {
    let path = dir("one-field").join("preferences.json");
    std::fs::write(&path, r#"{"show_status_box": true}"#).unwrap();
    let prefs = Preferences::load(&path);
    assert!(prefs.show_status_box);
    assert_eq!(prefs.window, Preferences::default().window);
    assert!(prefs.recent.is_empty());
}

#[test]
fn a_geometry_with_one_field_defaults_the_rest() {
    let path = dir("part-geometry").join("preferences.json");
    std::fs::write(&path, r#"{"window": {"maximized": true}}"#).unwrap();
    let prefs = Preferences::load(&path);
    assert!(prefs.window.maximized);
    assert_eq!(prefs.window.size, [1280.0, 720.0]);
}

#[test]
fn push_recent_moves_a_repeat_to_the_front_rather_than_repeating_it() {
    let mut prefs = Preferences::default();
    for name in ["a", "b", "c"] {
        prefs.push_recent(PathBuf::from(format!("/projects/{name}")));
    }
    assert_eq!(
        prefs.recent,
        ["/projects/c", "/projects/b", "/projects/a"].map(PathBuf::from),
        "most recent first"
    );

    prefs.push_recent(PathBuf::from("/projects/a"));
    assert_eq!(
        prefs.recent,
        ["/projects/a", "/projects/c", "/projects/b"].map(PathBuf::from),
        "reopening a project moves it up and does not list it twice"
    );
}

#[test]
fn recent_is_capped_at_ten() {
    let mut prefs = Preferences::default();
    for n in 0..25 {
        prefs.push_recent(PathBuf::from(format!("/projects/{n}")));
    }
    assert_eq!(prefs.recent.len(), 10);
    assert_eq!(prefs.recent[0], PathBuf::from("/projects/24"));
    assert_eq!(prefs.recent[9], PathBuf::from("/projects/15"));
}

#[test]
fn a_store_writes_what_changed_and_only_when_something_did() {
    let path = dir("store").join("preferences.json");

    let mut store = Store::load(Some(path.clone()));
    store.flush();
    assert!(!path.exists(), "an untouched store writes nothing");

    store.set_show_status_box(false);
    store.flush();
    assert!(
        !path.exists(),
        "setting a value to what it already is is not a change"
    );

    store.set_show_status_box(true);
    store.flush();
    assert!(Store::load(Some(path.clone())).get().show_status_box);

    store.set_window(WindowGeometry {
        size: [640.0, 480.0],
        position: Some([1.0, 2.0]),
        maximized: false,
    });
    store.flush();
    let back = Store::load(Some(path)).get().clone();
    assert_eq!(back.window.size, [640.0, 480.0]);
    assert!(back.show_status_box, "the earlier change is still there");
}

/// What the Status box has folded survives a relaunch: the store that folded it writes it,
/// and the next run's store reads it back.
#[test]
fn the_status_boxs_folds_survive_a_relaunch() {
    let path = dir("folds").join("preferences.json");
    let defaults = StatusFolds::default();
    assert!(
        !defaults.gpu && !defaults.cpu && !defaults.outputs,
        "what is read first is open"
    );
    assert!(
        defaults.editor && defaults.nodes && defaults.project,
        "and the rest folded"
    );

    let mut store = Store::load(Some(path.clone()));
    let folds = StatusFolds {
        cpu: true,
        nodes: false,
        all_outputs: true,
        ..defaults
    };
    store.set_status_folds(folds);
    store.flush();
    assert_eq!(Store::load(Some(path)).get().status_folds, folds);
}

/// **A hand edit gone wrong is kept, not overwritten.** A file that is there and cannot be
/// read loads as the defaults and stays as it is until something changes; the first write
/// renames it `preferences.json.bad` and writes the new file beside it.
#[test]
fn an_unreadable_file_is_kept_aside_before_the_first_write() {
    let path = dir("bad").join("preferences.json");
    let edited = "{\"show_status_box\": tru, \"cable_droop\": false}";
    std::fs::write(&path, edited).unwrap();

    let mut store = Store::load(Some(path.clone()));
    assert_eq!(
        store.get(),
        &Preferences::default(),
        "the defaults, with a warning"
    );
    store.flush();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        edited,
        "nothing changed, so nothing is written over it"
    );

    store.set_show_costs(true);
    store.flush();
    let bad = supersilvia::preferences::bad_path(&path);
    assert_eq!(bad.file_name().unwrap(), "preferences.json.bad");
    assert_eq!(
        std::fs::read_to_string(&bad).unwrap(),
        edited,
        "the edit is kept"
    );
    assert!(
        Preferences::load(&path).show_costs,
        "and the new file is written"
    );

    // Once kept, it is not kept again over the next write.
    std::fs::write(&bad, "older").unwrap();
    store.set_show_costs(false);
    store.flush();
    assert_eq!(std::fs::read_to_string(&bad).unwrap(), "older");
}

/// The file can be opened in an editor before anything has changed: asking for it writes the
/// defaults where there was nothing, and leaves a file that is there alone.
#[test]
fn a_missing_file_is_written_when_it_is_asked_for() {
    let path = dir("write-if-missing").join("preferences.json");
    let mut store = Store::load(Some(path.clone()));
    store.write_if_missing();
    assert_eq!(Preferences::load(&path), Preferences::default());

    std::fs::write(&path, "{\"show_costs\": true}").unwrap();
    store.write_if_missing();
    assert!(
        Preferences::load(&path).show_costs,
        "a file that is there is not rewritten"
    );
}

#[test]
fn a_store_with_nowhere_to_write_keeps_the_preferences_in_memory() {
    let mut store = Store::in_memory();
    store.set_show_status_box(true);
    store.flush();
    assert!(store.get().show_status_box, "the run keeps going");
}

/// A preference is not an edit: it goes nowhere near the command bus, so it is not in the
/// history and there is nothing to undo.
#[test]
fn saving_and_opening_record_a_recent_project_without_touching_the_undo_history() {
    use emath::Pos2;
    use supersilvia::{App, Command};

    let root = dir("through-app").join("friday");

    let mut app = App::headless();
    app.new_project(root.clone());
    app.apply(Command::AddNode {
        slug: "output",
        at: Pos2::ZERO,
        workspace: app.graph().default_workspace(),
    })
    .unwrap();
    let commands = app.history().len();

    app.save_project().unwrap();
    assert_eq!(
        app.preferences().recent,
        std::slice::from_ref(&root),
        "saving remembers the folder"
    );
    assert_eq!(app.history().len(), commands, "and issues no command");

    // Undo goes back past the node that was added, and no further: saving left no step.
    assert!(app.undo());
    assert!(!app.can_undo());

    let mut other = App::headless();
    other.open_project(root.clone());
    assert_eq!(other.preferences().recent, std::slice::from_ref(&root));
    assert!(
        other.history().is_empty(),
        "opening a project is not a command either"
    );
}

/// One value of the wrong kind falls back by itself, and everything else in the file stands:
/// the projects folder and the recent list above all. The file is still kept aside before the
/// first write, which drops that value.
#[test]
fn one_bad_value_is_one_default() {
    let path = dir("one-bad").join("preferences.json");
    let edited = r#"{
        "projects_dir": "/sets", "recent": ["/sets/friday"], "cable_droop": "yes",
        "show_fps": true, "window": 5, "from_later": 3
    }"#;
    std::fs::write(&path, edited).unwrap();
    let mut store = Store::load(Some(path.clone()));
    let wanted = Preferences {
        projects_dir: Some("/sets".into()),
        recent: vec!["/sets/friday".into()],
        show_fps: true,
        ..Preferences::default()
    };
    assert_eq!(store.get(), &wanted);
    store.set_show_costs(true);
    store.flush();
    let bad = supersilvia::preferences::bad_path(&path);
    assert_eq!(std::fs::read_to_string(bad).unwrap(), edited);
    assert_eq!(Preferences::load(&path).projects_dir, wanted.projects_dir);
}

/// A write lands whole or not at all: it goes into a file of its own, which then takes the
/// name, and through a link to the file it names. Nothing is left beside it.
#[test]
fn a_write_replaces_the_file_whole() {
    let dir = dir("whole");
    let path = dir.join("preferences.json");
    Preferences::default().save(&path);
    // Another handle on the old file still reads the old file whole.
    let mut before = std::fs::File::open(&path).unwrap();
    let old = std::fs::read_to_string(&path).unwrap();
    let changed = Preferences {
        recent: vec!["/sets/friday".into()],
        ..Preferences::default()
    };
    changed.save(&path);
    let mut read = String::new();
    std::io::Read::read_to_string(&mut before, &mut read).unwrap();
    assert_eq!(read, old, "the old file was written over in place");
    assert_eq!(Preferences::load(&path), changed);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

    #[cfg(unix)]
    {
        let link = dir.join("linked.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        Preferences::default().save(&link);
        assert!(link.is_symlink(), "the link stays");
        assert_eq!(Preferences::load(&path), Preferences::default());
    }
}

/// Preferences wait out a program that has their file open for a moment, which Windows refuses
/// to replace or write over while it is held.
#[cfg(windows)]
#[test]
fn a_write_waits_for_a_program_that_holds_the_file_for_a_moment() {
    use std::os::windows::fs::OpenOptionsExt as _;
    const FILE_SHARE_READ: u32 = 1;
    let path = dir("held").join("preferences.json");
    Preferences::default().save(&path);
    let held = std::fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .unwrap();
    let holder = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(held);
    });
    let changed = Preferences {
        recent: vec!["/sets/friday".into()],
        ..Preferences::default()
    };
    changed.save(&path);
    holder.join().unwrap();
    assert_eq!(Preferences::load(&path), changed);
}
