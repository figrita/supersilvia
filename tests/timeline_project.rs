// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a timeline in its project, when something goes wrong around it: a save cut off, a
//! file that cannot be read, a project file that is gone, media in another project.

mod common;

use common::picture_on;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use supersilvia::graph::{NodeId, WorkspaceId, WorkspaceKind};
use supersilvia::project::{self, Project};
use supersilvia::timeline::edit::{Edit, placing};
use supersilvia::timeline::{Clip, Shape, Source, Timeline};
use supersilvia::workspace::LoadWarning;
use supersilvia::{App, Command};

/// A folder of this test's own, empty.
fn dir(name: &str) -> PathBuf {
    let name = format!("ssv-timeline-project-{}-{name}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn timeline(app: &App, node: NodeId) -> &Arc<Timeline> {
    app.graph().get(node).unwrap().timeline().unwrap()
}

/// A project in `base/friday`, saved: a patch, and a timeline with a picture, the patch, and a
/// sound under them.
fn cut_in(base: &Path) -> (App, NodeId, WorkspaceId, NodeId) {
    let mut app = App::headless();
    app.new_project(base.join("friday"));
    let first = app.graph().default_workspace();
    let patch = picture_on(&mut app, first);
    app.add_workspace(WorkspaceKind::Timeline);
    let on = app.active_workspace().unwrap();
    let (node, _) = app.graph().timeline_on(on).unwrap();
    let mut file = |name: &str| {
        std::fs::write(base.join(name), name).unwrap();
        app.import_asset(&base.join(name)).unwrap()
    };
    let sources = [
        Source::Picture(file("logo.png")),
        Source::Output(patch),
        Source::Sound(file("song.ogg")),
    ];
    place(&mut app, node, &sources);
    app.save_project();
    (app, patch, on, node)
}

fn place(app: &mut App, node: NodeId, sources: &[Source]) {
    let media: Vec<_> = sources
        .iter()
        .map(|s| (s.clone(), Shape::default()))
        .collect();
    let (changes, _) = placing(timeline(app, node), &media, 0, 0);
    let edit = Edit::new("Add clips", changes);
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    app.end_gesture();
}

/// The one timeline in a project.
fn only_timeline(app: &App) -> &Timeline {
    let mut all = app.graph().iter().filter_map(|(_, n)| n.timeline());
    let found = all.next().expect("a timeline");
    assert!(all.next().is_none());
    found
}

fn sources(timeline: &Timeline) -> Vec<&Source> {
    timeline.clips().map(|c| &c.source).collect()
}

/// **A save that never finished is brought back with its timelines**, each clip on the patch it
/// was on and with its files.
#[test]
fn an_unfinished_save_comes_back_with_its_timeline() {
    let base = dir("unfinished");
    let (app, _, _, node) = cut_in(&base);
    let was = Timeline::clone(timeline(&app, node));
    let friday = base.join("friday");
    // As a first save that never reached its project file leaves it.
    std::fs::remove_file(friday.join(project::MANIFEST)).unwrap();
    let files = friday.join(project::WORKSPACES);
    for file in std::fs::read_dir(&files).unwrap() {
        let path = file.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        std::fs::rename(&path, files.join(format!("{name}.3.tmp"))).unwrap();
    }
    drop(app);

    let mut app = App::headless();
    app.use_preferences(supersilvia::preferences::Store::of(
        supersilvia::preferences::Preferences {
            projects_dir: Some(base.join("projects")),
            ..Default::default()
        },
    ));
    app.open_project(friday);
    let said = app.file_status().to_owned();
    assert!(said.starts_with("recovered 2 workspaces"), "{said}");
    let (patch, _) = app
        .graph()
        .iter()
        .find(|(_, n)| n.def.slug == "output")
        .unwrap();
    let back = only_timeline(&app);
    assert_eq!(back.clips().count(), was.clips().count());
    let patches: Vec<NodeId> = back.clips().filter_map(Clip::patch).collect();
    assert_eq!(patches, [patch]);
    for file in back.assets() {
        assert!(app.project().resolve(file).is_file(), "{file}");
    }
    assert_eq!(back.assets(), was.assets());
}

/// **A patch made later is never one a clip already names**: here the one it was on is in a file
/// that is gone, and the project file that counted the ids with it.
#[test]
fn a_clip_whose_patch_is_gone_never_shows_another() {
    let base = dir("ids");
    let (app, patch, _, _) = cut_in(&base);
    let friday = base.join("friday");
    let files = friday.join(project::WORKSPACES);
    let one = std::fs::read_dir(&files)
        .unwrap()
        .map(|file| file.unwrap().path())
        .find(|path| path.extension().is_some_and(|e| e == "ssw") && !holds_timeline(path))
        .unwrap();
    std::fs::remove_file(one).unwrap();
    // The timeline's own file is a stray in a project that never counted any of this.
    let other = base.join("other");
    let mut app = {
        drop(app);
        let mut app = App::headless();
        app.new_project(other.clone());
        app.save_project();
        app
    };
    let stray = files.join("Timeline 1.ssw");
    let into = other.join(project::WORKSPACES).join("Timeline 1.ssw");
    std::fs::copy(stray, into).unwrap();
    app.open_project(other);
    let named: Vec<NodeId> = only_timeline(&app)
        .clips()
        .filter_map(Clip::patch)
        .collect();
    assert_eq!(named, [patch]);
    let first = app.graph().default_workspace();
    for _ in 0..8 {
        assert_ne!(picture_on(&mut app, first), patch);
    }
}

fn holds_timeline(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .unwrap()
        .contains("\"timeline\"")
}

/// A file a workspace nobody could read still names is not deleted as unused.
#[test]
fn a_file_only_a_damaged_timeline_plays_is_not_deleted() {
    let base = dir("damaged");
    let (app, ..) = cut_in(&base);
    drop(app);
    let friday = base.join("friday");
    let path = friday.join(project::WORKSPACES).join("Timeline 1.ssw");
    let text = std::fs::read_to_string(&path).unwrap();
    // The one number that matters, spoiled.
    let damaged = text.replacen("\"length\": ", "\"length\": -", 1);
    assert_ne!(damaged, text);
    std::fs::write(&path, &damaged).unwrap();

    let mut app = App::headless();
    app.open_project(friday.clone());
    let said = app
        .problems()
        .iter()
        .map(|p| p.text.clone())
        .collect::<Vec<_>>();
    assert!(
        said.iter().any(|t| t.contains("Timeline 1.ssw")),
        "{said:?}"
    );
    app.remove_file("assets/logo.png");
    assert!(
        friday.join("assets/logo.png").is_file(),
        "{}",
        app.file_status()
    );
    assert!(
        app.file_status().contains("Timeline 1.ssw"),
        "{}",
        app.file_status()
    );
    app.save_project();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
    // Mended, it is all there.
    std::fs::write(&path, text).unwrap();
    app.open_project(friday);
    assert_eq!(sources(only_timeline(&app)).len(), 3);
}
