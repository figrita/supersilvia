// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a timeline in its project, when something goes wrong around it: a save cut off, a
//! file that cannot be read, a project file that is gone, media in another project.

mod common;

use common::picture_on;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use supersilvia::graph::{ControlValue, NodeId, WorkspaceId, WorkspaceKind};
use supersilvia::nodes::effects::Chain;
use supersilvia::project;
use supersilvia::timeline::edit::{
    Edit, cutting, fading, moving, placing, removing, setting, trimming,
};
use supersilvia::timeline::paint::Paint;
use supersilvia::timeline::words::Ink;
use supersilvia::timeline::{Clip, End, Shape, Source, Timeline};
use supersilvia::ui::timeline::On;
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
    app.save_project().unwrap();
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
    let (mut app, _, _, node) = cut_in(&base);
    let gradient = Paint {
        to: Some(Ink([0, 0, 0, 0])),
        ..Paint::default()
    };
    place(&mut app, node, &[Source::Color(gradient)]);
    app.save_project().unwrap();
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
    let color = |timeline: &Timeline| {
        let mut all = sources(timeline).into_iter();
        all.find(|s| matches!(s, Source::Color(_))).cloned()
    };
    assert!(color(back).is_some());
    assert_eq!(color(back), color(&was));
}

/// **A patch made later is never one a clip already names**: here the one it was on is in a file
/// that is gone, and the project file counts fewer ids than were given.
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
    drop(app);
    let manifest = friday.join(project::MANIFEST);
    let text = std::fs::read_to_string(&manifest).unwrap();
    let mut counts: serde_json::Value = serde_json::from_str(&text).unwrap();
    counts["next_node_id"] = 0.into();
    std::fs::write(&manifest, counts.to_string()).unwrap();
    let mut app = App::headless();
    app.open_project(friday);
    let named: Vec<NodeId> = only_timeline(&app)
        .clips()
        .filter_map(Clip::patch)
        .collect();
    assert_eq!(named, [patch]);
    app.add_workspace(WorkspaceKind::Video);
    let first = app.active_workspace().unwrap();
    for _ in 0..8 {
        assert_ne!(picture_on(&mut app, first), patch);
    }
}

/// **A timeline put in the folder out of another project shows nothing of this one's**, whose
/// patches have the same numbers and are other pictures.
#[test]
fn a_timeline_out_of_another_project_names_no_patch_here() {
    let base = dir("another");
    let (app, patch, _, _) = cut_in(&base);
    drop(app);
    let other = base.join("other");
    let mut app = App::headless();
    app.new_project(other.clone());
    let first = app.graph().default_workspace();
    while picture_on(&mut app, first) < patch {}
    app.save_project().unwrap();
    let at = |root: &Path| root.join(project::WORKSPACES).join("Timeline 1.ssw");
    std::fs::copy(at(&base.join("friday")), at(&other)).unwrap();
    app.open_project(other);
    let named: Vec<NodeId> = (only_timeline(&app).clips())
        .filter_map(Clip::patch)
        .collect();
    let [named] = named[..] else {
        panic!("{named:?}")
    };
    assert!(app.graph().get(patch).is_some(), "one of this project's");
    assert!(app.graph().get(named).is_none(), "{named:?} is here");
    let first = app.graph().default_workspace();
    for _ in 0..8 {
        assert_ne!(picture_on(&mut app, first), named);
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
    app.save_project().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged);
    // Mended, it is all there.
    std::fs::write(&path, text).unwrap();
    app.open_project(friday);
    assert_eq!(sources(only_timeline(&app)).len(), 3);
}

/// **Every step undone is exactly what was there**, and redone what came of it, with two
/// timelines edited in turn, drags among the edits, and one of the drags on each put back.
#[test]
fn undo_goes_back_through_two_timelines_step_by_step() {
    let base = dir("steps");
    let (mut app, patch, _, one) = cut_in(&base);
    app.add_workspace(WorkspaceKind::Timeline);
    let on = app.active_workspace().unwrap();
    let (two, _) = app.graph().timeline_on(on).unwrap();
    let pictures = vec![
        Source::Output(patch),
        Source::Picture("assets/logo.png".into()),
    ];
    place(&mut app, two, &pictures);
    let both = |app: &App| [one, two].map(|node| Arc::clone(timeline(app, node)));
    let mut seen = vec![both(&app)];
    let began = app.undo_len();
    for step in 0..60_i64 {
        let node = [one, two][usize::from(step % 3 == 0)];
        let began = Arc::clone(timeline(&app, node));
        let ids: Vec<_> = began.clips().map(|c| c.id).collect();
        let Some(id) = ids.get(step as usize % ids.len().max(1)).copied() else {
            place(&mut app, node, &pictures);
            seen.push(both(&app));
            continue;
        };
        let some = [id].into();
        let mut send = |edit: Edit| app.apply(Command::EditTimeline { node, edit }).unwrap();
        match step % 5 {
            0 => send(Edit::new("Cut", cutting(&began, &[].into(), step * 7))),
            1 => {
                for by in 1..9 {
                    send(Edit::live("Move", moving(&began, &some, id, by * step, 0)));
                }
            }
            2 => {
                let ten = |_: &Source| Shape {
                    seconds: Some(10.0),
                    ..Shape::default()
                };
                let to = began.clip(id).unwrap().end() + 30;
                send(Edit::new(
                    "Trim",
                    trimming(&began, id, End::Finish, to, ten),
                ));
            }
            3 => send(Edit::live("Fade", fading(&began, id, End::Start, step))),
            _ => send(Edit::new("Take out", removing(&began, &some))),
        }
        // One of the drags is let go of nowhere.
        if step == 31 || step == 21 {
            assert!(app.cancel_timeline_drag(node));
            assert_eq!(timeline(&app, node), &began);
        }
        app.end_gesture();
        if *seen.last().unwrap() != both(&app) {
            seen.push(both(&app));
        }
    }
    assert_eq!(app.undo_len() - began + 1, seen.len());
    for then in seen.iter().rev().skip(1) {
        assert!(app.undo());
        assert_eq!(&both(&app), then);
    }
    for then in seen.iter().skip(1) {
        assert!(app.redo());
        assert_eq!(&both(&app), then);
    }
    // Saved and opened, it is the same again.
    app.save_project().unwrap();
    let mut again = App::headless();
    again.open_project(base.join("friday"));
    let last = seen.last().unwrap();
    for (node, then) in [one, two].into_iter().zip(last) {
        assert_eq!(timeline(&again, node).rows, then.rows);
    }
}

/// A patch taken away, with its workspace or alone, leaves the clips that show it and the ones
/// that go through it as they were, in the file as well. Nothing made later is shown in its
/// place, and undo brings it back onto them.
#[test]
fn a_patch_taken_away_leaves_its_clips_waiting_for_it() {
    let base = dir("gone");
    let (mut app, patch, _, node) = cut_in(&base);
    let logo = timeline(&app, node).clips().next().unwrap().id;
    let through = setting(timeline(&app, node), &[logo].into(), |c| {
        c.through = Some(patch);
    });
    let edit = Edit::new("Through", through);
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    let was = Arc::clone(timeline(&app, node));
    let first = app.graph().default_workspace();
    let home = app.graph().get(patch).unwrap().workspaces.clone();
    assert!(home.contains(&first));
    for gone in [
        Command::RemoveWorkspace(first),
        Command::RemoveNodes(vec![patch]),
    ] {
        app.apply(gone).unwrap();
        assert!(app.graph().get(patch).is_none());
        assert_eq!(timeline(&app, node), &was);
        let other = app.graph().default_workspace();
        let other = if app.graph().workspace(other).unwrap().kind.is_canvas() {
            other
        } else {
            app.add_workspace(WorkspaceKind::Video);
            app.active_workspace().unwrap()
        };
        assert_ne!(picture_on(&mut app, other), patch);
        app.save_project().unwrap();
        let mut again = App::headless();
        again.open_project(base.join("friday"));
        assert_eq!(timeline(&again, node).rows, was.rows);
        assert_ne!(picture_on(&mut again, other), patch);
        while app.graph().get(patch).is_none() {
            assert!(app.undo());
        }
        assert_eq!(timeline(&app, node), &was);
    }
}

/// The kinds of the effects on a clip, in picture order.
fn effects(app: &App, clip: &Clip) -> Vec<(NodeId, &'static str)> {
    let graph = app.graph();
    let effects = Chain::of(graph, clip.through.expect("a patch")).effects;
    let kind = |id| (id, graph.get(id).unwrap().def.slug);
    effects.into_iter().map(kind).collect()
}

/// A project with a blur turned to 7 and a vignette on its picture, saved, and its folder.
fn with_effects(name: &str) -> PathBuf {
    let base = dir(name);
    let (mut app, _, _, node) = cut_in(&base);
    let logo = timeline(&app, node).clips().next().unwrap().id;
    for slug in ["blur", "vignette"] {
        app.add_effect(node, slug, On::Clips([logo].into()));
    }
    let clip = timeline(&app, node).clip(logo).unwrap().clone();
    let (blur, _) = effects(&app, &clip)[0];
    let turned = Command::SetControl {
        node: blur,
        key: "blurX",
        value: ControlValue::Float(7.0),
    };
    app.apply(turned).unwrap();
    app.save_project().unwrap();
    base.join("friday")
}

/// The first clip of the one timeline in a project.
fn first_clip(app: &App) -> Clip {
    only_timeline(app).clips().next().unwrap().clone()
}

#[test]
fn a_clip_comes_back_with_its_effects() {
    let folder = with_effects("effects");
    let mut app = App::headless();
    app.open_project(folder);
    let on = effects(&app, &first_clip(&app));
    assert_eq!(
        on.iter().map(|e| e.1).collect::<Vec<_>>(),
        ["blur", "vignette"]
    );
    let blur = app.graph().get(on[0].0).unwrap();
    assert_eq!(blur.controls.get("blurX"), Some(&ControlValue::Float(7.0)));
}

/// **A kind of node this build has not leaves the clip and the rest of its effects**, and the
/// next one put on joins its picture up again.
#[test]
fn an_effect_nobody_knows_does_not_take_its_clip() {
    let folder = with_effects("unknown");
    for file in std::fs::read_dir(folder.join(project::WORKSPACES)).unwrap() {
        let path = file.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("\"vignette\"", "\"vignettes\"")).unwrap();
    }
    let mut app = App::headless();
    app.open_project(folder);
    let clip = first_clip(&app);
    assert_eq!(clip.source, Source::Picture("assets/logo.png".into()));
    assert!(effects(&app, &clip).is_empty(), "its cable went with it");
    let (node, _) = (app.graph().iter())
        .find(|(_, n)| n.timeline().is_some())
        .unwrap();
    app.add_effect(node, "invert", On::Clips([clip.id].into()));
    let on = effects(&app, &clip);
    assert_eq!(on.iter().map(|e| e.1).collect::<Vec<_>>(), ["invert"]);
}
