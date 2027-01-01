// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a timeline leaves its project with the patches it plays, and enters another with
//! them, each a workspace of its own; and a file that is not what one writes is refused or warned
//! about.

mod common;

use common::{add_on, connect, picture_on};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use supersilvia::graph::{NodeId, PortRef, WorkspaceId, WorkspaceKind};
use supersilvia::project;
use supersilvia::timeline::edit::{Change, Edit, placing};
use supersilvia::timeline::tag::Of;
use supersilvia::timeline::{Clip, ClipId, Row, RowId, RowKind, Shape, Source, Timeline};
use supersilvia::workspace::{self, WorkspaceFile};
use supersilvia::{App, Command};

/// A folder of this test's own, empty.
fn dir(name: &str) -> PathBuf {
    let name = format!("ssv-timeline-export-{}-{name}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn tab(app: &mut App, name: &str, kind: WorkspaceKind) -> WorkspaceId {
    app.add_workspace(kind);
    let id = app.active_workspace().unwrap();
    let name = name.to_owned();
    app.apply(Command::RenameWorkspace { id, name }).unwrap();
    // A canvas begins with a few nodes, which are not of this test.
    let first = app.graph().on_workspace(id);
    let first = first.filter(|(_, n)| n.timeline().is_none());
    let first: Vec<NodeId> = first.map(|(id, _)| id).collect();
    if !first.is_empty() {
        app.apply(Command::RemoveNodes(first)).unwrap();
    }
    id
}

/// A film in `base/friday` and what it is made of.
struct Film {
    app: App,
    /// The timeline's workspace.
    on: WorkspaceId,
    node: NodeId,
}

/// Five tabs, in this order: *Unused*, which nothing plays and one cable leaves for *Lights*;
/// *Lights*, a picture two clips play; *Film*, the timeline; *Glass*, a clip over a still that goes
/// into it, with a node of *Lights* on it too and a cable from another of them.
fn film(base: &Path) -> Film {
    let mut app = App::headless();
    app.new_project(base.join("friday"));
    let unused = app.graph().default_workspace();
    picture_on(&mut app, unused);
    let far = add_on(&mut app, "checkerboard", unused);

    let lights = tab(&mut app, "Lights", WorkspaceKind::Video);
    let light = add_on(&mut app, "output", lights);
    let mix = add_on(&mut app, "zoom", lights);
    let board = add_on(&mut app, "checkerboard", lights);
    let shared = add_on(&mut app, "zoom", lights);
    let still = add_on(&mut app, "imagegif", lights);
    connect(&mut app, (board, "output"), (mix, "input"));
    connect(&mut app, (mix, "output"), (light, "input"));
    connect(&mut app, (far, "output"), (shared, "input"));

    let on = tab(&mut app, "Film", WorkspaceKind::Timeline);
    let (node, _) = app.graph().timeline_on(on).unwrap();

    let glass = tab(&mut app, "Glass", WorkspaceKind::Video);
    let pane = add_on(&mut app, "output", glass);
    let lens = add_on(&mut app, "zoom", glass);
    let other = add_on(&mut app, "zoom", glass);
    connect(&mut app, (lens, "output"), (pane, "input"));
    connect(&mut app, (board, "output"), (other, "input"));
    let nodes = vec![shared];
    let workspace = glass;
    app.apply(Command::ShowOn { nodes, workspace }).unwrap();

    let mut file = |name: &str| {
        std::fs::write(base.join(name), name).unwrap();
        app.import_asset(&base.join(name)).unwrap()
    };
    let (logo, song) = (file("logo.png"), file("song.ogg"));
    // The patch and the timeline name one file.
    app.apply(Command::SetOption {
        node: still,
        key: "file",
        value: logo.clone(),
    })
    .unwrap();
    let sources = [
        Source::Output(light),
        Source::Picture(logo),
        Source::Output(light),
        Source::Sound(song),
    ];
    let media: Vec<_> = sources.map(|s| (s, Shape::default())).into();
    let was = Timeline::clone(app.graph().get(node).unwrap().timeline().unwrap());
    let (changes, _) = placing(&was, &media, 0, 0);
    let edit = Edit::new("Add clips", changes);
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    let is = Arc::clone(app.graph().get(node).unwrap().timeline().unwrap());
    let still = |c: &&Clip| matches!(c.source, Source::Picture(_));
    let still = is.clips().find(still).unwrap();
    let logo = still.id;
    let mut row = Row::new(RowId(is.next()), RowKind::Picture);
    let mut over = still.clone();
    (over.id, over.source) = (ClipId(is.next() + 1), Source::Output(pane));
    row.clips.push(over);
    let edit = Edit::new("Over", vec![Change::AddRow { row, at: 0 }]);
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    let tag = Command::Tag {
        timeline: node,
        of: Of::clip(logo),
        to: PortRef::new(lens, "input"),
    };
    app.apply(tag).unwrap();
    app.end_gesture();
    app.save_project().unwrap();
    Film { app, on, node }
}

impl Film {
    /// The film written out into this folder: the file, and what the report says.
    fn out(&self, folder: &Path) -> (PathBuf, String) {
        std::fs::create_dir_all(folder).unwrap();
        let (project, graph) = (self.app.project(), self.app.graph());
        let report = project.export_workspace(graph, self.on, folder).unwrap();
        (report.file.clone(), report.to_string())
    }
}

/// The names of the tabs, in their order.
fn tabs(app: &App) -> Vec<&str> {
    let workspaces = app.graph().workspaces().iter();
    workspaces.map(|w| w.name.as_str()).collect()
}

fn timeline(app: &App, on: WorkspaceId) -> &Timeline {
    app.graph().timeline_on(on).expect("a timeline").1
}

/// The patch of each clip, in time, by the name of its tab.
fn played(app: &App, on: WorkspaceId) -> Vec<Option<String>> {
    let mut clips: Vec<&Clip> = timeline(app, on).clips().collect();
    clips.sort_by_key(|c| (matches!(c.source, Source::Sound(_)), c.start));
    let name = |c: &&Clip| {
        let on = app.graph().patch_of(c.source.output()?)?;
        Some(app.graph().workspace(on)?.name.clone())
    };
    clips.iter().map(name).collect()
}

/// A project in this folder with one empty tab.
fn another(base: &Path, name: &str) -> App {
    let mut app = App::headless();
    app.new_project(base.join(name));
    app
}

/// The cables with an end on this workspace.
fn cables(app: &App, on: WorkspaceId) -> usize {
    let here: BTreeSet<NodeId> = app.graph().on_workspace(on).map(|(id, _)| id).collect();
    let cables = app.graph().connections().iter();
    cables
        .filter(|c| here.contains(&c.from.node) || here.contains(&c.to.node))
        .count()
}

#[test]
fn a_timeline_leaves_with_the_patches_it_plays_and_arrives_with_them() {
    let base = dir("trip");
    let film = film(&base);
    let (file, said) = film.out(&base.join("out"));
    assert_eq!(
        said,
        "exported Film.ssw with 2 patches and 2 asset(s); left behind: 1 cable(s) elsewhere"
    );
    let written = workspace::read(&file).unwrap();
    let names = written.patches.iter().map(|p| p.name.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["Lights", "Glass"]);
    // Within Lights, two; within Glass, one; in the timeline's, the one from Lights to Glass and
    // the one of the still.
    let cables_in = |f: &WorkspaceFile| f.connections.len();
    let each: Vec<usize> = written.patches.iter().map(cables_in).collect();
    assert_eq!((each, cables_in(&written)), (vec![2, 1], 2));

    let mut app = another(&base, "saturday");
    app.import_workspace_file(&file);
    assert_eq!(tabs(&app), ["Workspace 1", "Lights", "Glass", "Film"]);
    let on = app.active_workspace().unwrap();
    assert_eq!(app.graph().workspace(on).unwrap().name, "Film");
    // Its patches are in the project, and have no tab until one is opened.
    let first = app.graph().default_workspace();
    assert_eq!(*app.open_workspaces(), BTreeSet::from([first, on]));
    let light = || Some("Lights".to_owned());
    assert_eq!(
        played(&app, on),
        [light(), Some("Glass".to_owned()), None, light(), None]
    );
    // The one node that was on both is one node on both.
    let shared = |w: &BTreeSet<WorkspaceId>| w.len() > 1;
    let nodes: Vec<_> = app.graph().iter().collect();
    assert_eq!(
        nodes.iter().filter(|(_, n)| shared(&n.workspaces)).count(),
        1
    );
    // As many as there were, less the tab that stayed.
    let there = film.app.graph();
    let unused = there.on_workspace(there.default_workspace()).count();
    assert_eq!(nodes.len(), there.len() - unused);
    let [lights, glass] = [1, 2].map(|i| app.graph().workspaces()[i].id);
    assert_eq!((cables(&app, lights), cables(&app, glass)), (3, 3));

    // Its files, each once, and the patch that names one of them names the same.
    assert_eq!(app.project().assets().len(), 2);
    for file in timeline(&app, on).assets() {
        assert!(app.project().resolve(file).is_file(), "{file}");
    }
    let still = nodes
        .iter()
        .find(|(_, n)| n.def.slug == "imagegif")
        .unwrap();
    assert_eq!(still.1.options["file"], "assets/logo.png");
    // The clips are those it had, but for the numbers of their patches.
    let mut was = Timeline::clone(timeline(&film.app, film.on));
    was.repatch(|_| Some(NodeId(0)));
    let mut is = timeline(&app, on).clone();
    is.repatch(|_| Some(NodeId(0)));
    assert_eq!(is, was);

    // Saved and opened again it is the same, and each patch is a file of its own.
    app.save_project().unwrap();
    let mut again = App::headless();
    again.open_project(base.join("saturday"));
    assert_eq!(tabs(&again), tabs(&app));
    assert_eq!(timeline(&again, on), timeline(&app, on));
    let files = std::fs::read_dir(base.join("saturday").join(project::WORKSPACES)).unwrap();
    let files = files.map(|f| f.unwrap().path());
    let files = files.filter(|p| p.extension().is_some_and(|e| e == "ssw"));
    let files: Vec<WorkspaceFile> = files.map(|p| workspace::read(&p).unwrap()).collect();
    assert_eq!(files.len(), 4);
    assert!(files.iter().all(|f| f.patches.is_empty()));
    std::fs::remove_dir_all(base).unwrap();
}

/// What is written of what arrived is what arrived.
#[test]
fn a_timeline_that_goes_on_is_the_same_file() {
    let base = dir("on");
    let film = film(&base);
    let mut file = film.out(&base.join("out")).0;
    let mut texts = Vec::new();
    for day in ["one", "two"] {
        let mut app = another(&base, day);
        app.import_workspace_file(&file);
        let on = app.active_workspace().unwrap();
        app.export_workspace(on, &base.join(format!("out {day}")));
        file = base.join(format!("out {day}")).join("Film.ssw");
        texts.push(std::fs::read_to_string(&file).unwrap());
    }
    assert_eq!(texts[0], texts[1]);
    std::fs::remove_dir_all(base).unwrap();
}

/// Twice into one project, and into the one it left, it plays the patches it came with each time,
/// and every step back takes one away whole.
#[test]
fn a_timeline_brought_in_twice_is_two_and_each_is_one_step() {
    let base = dir("twice");
    let mut film = film(&base);
    let file = film.out(&base.join("out")).0;
    let was = Timeline::clone(timeline(&film.app, film.on));
    let steps = film.app.undo_len();
    let files = film.app.project().assets().len();
    let mut each: Vec<BTreeSet<NodeId>> = vec![was.patches()];
    let first = tabs(&film.app).len();
    for times in 1..=2 {
        film.app.import_workspace_file(&file);
        assert_eq!(film.app.undo_len(), steps + times);
        assert_eq!(tabs(&film.app).len(), first + 3 * times);
        let on = film.app.active_workspace().unwrap();
        each.push(timeline(&film.app, on).patches());
        assert_eq!(played(&film.app, on), played(&film.app, film.on));
    }
    let all: BTreeSet<NodeId> = each.iter().flatten().copied().collect();
    assert_eq!(all.len(), 6, "{each:?}");
    assert_eq!(timeline(&film.app, film.on), &was);
    assert_eq!(film.app.project().assets().len(), files);

    let nodes = film.app.graph().len();
    for times in [1, 0] {
        assert!(film.app.undo());
        assert_eq!(tabs(&film.app).len(), first + 3 * times);
    }
    let there = film.app.graph();
    assert!(
        film.app
            .open_workspaces()
            .iter()
            .all(|w| there.has_workspace(*w))
    );
    assert!(film.app.redo() && film.app.redo());
    assert_eq!(film.app.graph().len(), nodes);
    assert_eq!(timeline(&film.app, film.on), &was);
    let _ = film.node;
    std::fs::remove_dir_all(base).unwrap();
}

/// Put into the folder of a project by an export, it is taken in with its patches when that is
/// opened; and on its own it is opened as a project of its own.
#[test]
fn a_timeline_in_a_folder_is_opened_with_its_patches() {
    let base = dir("folder");
    let film = film(&base);
    drop(another(&base, "sunday"));
    film.out(&base.join("sunday"));
    let mut app = App::headless();
    app.open_project(base.join("sunday"));
    assert_eq!(tabs(&app), ["Workspace 1", "Lights", "Glass", "Film"]);
    let on = app.graph().workspaces()[3].id;
    assert_eq!(played(&app, on), played(&film.app, film.on));
    let first = app.graph().default_workspace();
    assert_eq!(*app.open_workspaces(), BTreeSet::from([first, on]));
    app.save_project().unwrap();
    let mut again = App::headless();
    again.open_project(base.join("sunday"));
    assert_eq!(tabs(&again), tabs(&app));

    let file = film.out(&base.join("out")).0;
    let into = base.join("projects");
    let (project, graph, report, _) = project::import(&file, &into).unwrap();
    assert!(
        report.warnings.is_empty() && report.missing.is_empty(),
        "{report}"
    );
    assert_eq!(graph.workspaces().len(), 3);
    let last = graph.workspaces().last().unwrap();
    assert_eq!(
        (last.name.as_str(), last.kind),
        ("Film", WorkspaceKind::Timeline)
    );
    assert_eq!(project.session().open, BTreeSet::from([last.id]));
    std::fs::remove_dir_all(base).unwrap();
}

/// An Output on two tabs is the patch of the one that draws it, whichever is first, and comes once.
#[test]
fn an_output_on_two_tabs_leaves_with_what_it_shows() {
    let base = dir("two");
    let mut film = film(&base);
    let first = film.app.graph().default_workspace();
    let light = film.app.graph().workspaces()[1].id;
    let output = film.app.graph().shown_output(light).unwrap();
    let nodes = vec![output];
    let workspace = first;
    film.app
        .apply(Command::ShowOn { nodes, workspace })
        .unwrap();
    let written = workspace::read(&film.out(&base.join("out")).0).unwrap();
    let names = written.patches.iter().map(|p| p.name.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["Lights", "Glass"]);
    std::fs::remove_dir_all(base).unwrap();
}

type Spoil<'a> = Box<dyn Fn(&mut serde_json::Value) + 'a>;

/// A file from a stranger whose patches are not patches is refused, with nothing changed.
#[test]
fn a_file_whose_patches_are_none_is_refused() {
    let base = dir("refused");
    let film = film(&base);
    let file = film.out(&base.join("out")).0;
    let text = std::fs::read_to_string(&file).unwrap();
    let whole: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut deep = whole.clone();
    deep["patches"] = serde_json::json!([]);
    for _ in 0..40 {
        let mut around = whole.clone();
        around["patches"] = serde_json::json!([deep]);
        deep = around;
    }
    let spoiled: Vec<(&str, Spoil<'_>)> = vec![
        (
            "a timeline",
            Box::new(|v| v["patches"][0]["kind"] = "timeline".into()),
        ),
        (
            "with patches of its own",
            Box::new(|v| v["patches"][0]["patches"] = v["patches"].clone()),
        ),
        ("on a canvas", Box::new(|v| v["kind"] = "video".into())),
        (
            "not ours",
            Box::new(|v| v["patches"][1]["format"] = "else".into()),
        ),
        (
            "of tomorrow",
            Box::new(|v| v["patches"][1]["version"] = 99.into()),
        ),
        ("a number", Box::new(|v| v["patches"] = 5.into())),
        (
            "nothing",
            Box::new(|v| v["patches"] = serde_json::json!([null])),
        ),
        (
            "without nodes",
            Box::new(|v| {
                v["patches"][0].as_object_mut().unwrap().remove("nodes");
            }),
        ),
        ("very deep", Box::new(|v| *v = deep.clone())),
    ];
    for (what, spoil) in spoiled {
        let mut v = whole.clone();
        spoil(&mut v);
        std::fs::write(&file, v.to_string()).unwrap();
        let mut app = another(&base, what);
        let steps = app.undo_len();
        app.import_workspace_file(&file);
        assert_eq!(tabs(&app), ["Workspace 1"], "{what}");
        assert_eq!(app.undo_len(), steps, "{what}");
        let said = app.file_status();
        assert!(said.starts_with("import failed: "), "{what}: {said}");
    }
    std::fs::remove_dir_all(base).unwrap();
}

/// A clip whose patch is not in the file, or is no patch in it, shows nothing, and none of the
/// project it is brought into; it is said how many do.
#[test]
fn a_clip_whose_patch_did_not_come_shows_none_that_is_here() {
    let base = dir("missing");
    let film = film(&base);
    let file = film.out(&base.join("out")).0;
    let whole = workspace::read(&file).unwrap();
    let repatched = |to: NodeId| {
        let mut file = whole.clone();
        let values = file.nodes.iter_mut().flat_map(|n| n.values.values_mut());
        for value in values {
            if let supersilvia::graph::Value::Timeline(timeline) = value {
                Arc::make_mut(timeline).repatch(|_| Some(to));
            }
        }
        file
    };
    let mut none = whole.clone();
    none.patches.clear();
    let mut one = whole.clone();
    one.patches.remove(0);
    // The Output of Lights is of no kind there is here.
    let mut unknown = whole.clone();
    let lights = &mut unknown.patches[0].nodes;
    lights.iter_mut().find(|n| n.slug == "output").unwrap().slug = "of-tomorrow".into();
    let board = whole.patches[0]
        .nodes
        .iter()
        .find(|n| n.slug == "checkerboard");
    let cases = [
        ("no patches", none, 3),
        ("one of them", one, 2),
        ("of tomorrow", unknown, 2),
        ("not an Output", repatched(board.unwrap().id), 3),
        ("itself", repatched(film.node), 3),
        ("no number", repatched(NodeId(u32::MAX)), 3),
    ];
    for (what, spoiled, lost) in cases {
        workspace::write(&spoiled, &file).unwrap();
        // Every number the file could name is a node here, and an Output.
        let mut app = another(&base, what);
        let first = app.graph().default_workspace();
        for _ in 0..40 {
            add_on(&mut app, "output", first);
        }
        let here: BTreeSet<NodeId> = app.graph().iter().map(|(id, _)| id).collect();
        let project = app.project();
        let mut graph = app.graph().clone();
        let (on, report) = project.import_workspace(&file, &mut graph).unwrap();
        let missing = report.warnings.iter().find_map(|w| match w {
            workspace::LoadWarning::MissingPatch { clips, .. } => Some(*clips),
            _ => None,
        });
        assert_eq!(missing, Some(lost), "{what}: {:?}", report.warnings);
        let (node, timeline) = graph.timeline_on(on).unwrap();
        let named = timeline.patches();
        assert!(named.is_disjoint(&here) && !named.contains(&node), "{what}");
        let gone = |id: &&NodeId| graph.get(**id).is_none();
        assert!(named.iter().any(|id| gone(&id)), "{what}");
        // And no node made later is.
        let next = supersilvia::nodes::add_to_graph(&mut graph, "output", emath::Pos2::ZERO);
        assert!(!named.contains(&next.unwrap()), "{what}");
    }
    std::fs::remove_dir_all(base).unwrap();
}

/// One number for two nodes of two patches is two nodes, each with the cables of its own.
#[test]
fn one_number_in_two_patches_is_one_node_only_where_it_is_one_kind() {
    let base = dir("number");
    let mut film = film(&base);
    // What Glass shows is a picture of its own.
    let app = &mut film.app;
    let glass = app.graph().workspaces().last().unwrap().id;
    let pane = app.graph().shown_output(glass).unwrap();
    let noise = add_on(app, "color", glass);
    connect(app, (noise, "output"), (pane, "input"));
    let file = film.out(&base.join("out")).0;
    let mut whole = workspace::read(&file).unwrap();
    let of = |f: &WorkspaceFile, slug: &str| {
        let node = f.nodes.iter().find(|n| n.slug == slug);
        node.unwrap().id
    };
    let (board, noise) = (
        of(&whole.patches[0], "checkerboard"),
        of(&whole.patches[1], "color"),
    );
    let glass = &mut whole.patches[1];
    let nodes = glass.nodes.iter_mut().filter(|n| n.id == noise);
    nodes.for_each(|n| n.id = board);
    let cables = glass.connections.iter_mut();
    let from = cables.map(|c| &mut c.from.node).filter(|id| **id == noise);
    from.for_each(|id| *id = board);
    workspace::write(&whole, &file).unwrap();

    let mut app = another(&base, "saturday");
    app.import_workspace_file(&file);
    let on = app.active_workspace().unwrap();
    assert_eq!(played(&app, on), played(&film.app, film.on));
    let slug = |id: NodeId| app.graph().get(id).unwrap().def.slug;
    for (tab, way) in [(1, ["zoom", "checkerboard"].as_slice()), (2, &["color"])] {
        let tab = app.graph().workspaces()[tab].id;
        let output = app.graph().shown_output(tab).unwrap();
        let mut at = output;
        for kind in way {
            let mut cables = app.graph().connections().iter();
            at = cables.find(|c| c.to.node == at).unwrap().from.node;
            assert_eq!(slug(at), *kind);
        }
    }
    std::fs::remove_dir_all(base).unwrap();
}

/// A timeline leaves with the patches it hears too, each a Sound Out or a Tape, and a copy of
/// one of their workspaces is another patch, on no timeline.
#[test]
fn a_timeline_leaves_with_the_patches_it_hears() {
    let base = dir("heard");
    let mut app = App::headless();
    app.new_project(base.join("friday"));
    let drums = tab(&mut app, "Drums", WorkspaceKind::Sound);
    let out = add_on(&mut app, "soundout", drums);
    let one = tab(&mut app, "One shots", WorkspaceKind::Video);
    let file = add_on(&mut app, "tape", one);
    let on = tab(&mut app, "Film", WorkspaceKind::Timeline);
    let (node, is) = app.graph().timeline_on(on).unwrap();
    let row = is.rows.iter().find(|r| r.kind == RowKind::Sound).unwrap();
    let put = |(i, node): (u32, NodeId)| Change::Put {
        row: row.id,
        clip: Clip::new(ClipId(20 + i), Source::Heard(node), i64::from(i) * 30, 30),
    };
    let clips = [(0, out), (1, file)].map(put).to_vec();
    let edit = Edit::new("Add clips", clips);
    app.apply(Command::EditTimeline { node, edit }).unwrap();
    app.end_gesture();
    app.save_project().unwrap();
    let film = Film { app, on, node };
    let (file, said) = film.out(&base.join("out"));
    assert_eq!(said, "exported Film.ssw with 2 patches");

    let mut app = another(&base, "saturday");
    app.import_workspace_file(&file);
    assert_eq!(tabs(&app), ["Workspace 1", "Drums", "One shots", "Film"]);
    let on = app.active_workspace().unwrap();
    let heard = |app: &App| -> Vec<NodeId> {
        let clips = timeline(app, on).clips();
        clips.filter_map(|clip| clip.source.patch()).collect()
    };
    let nodes = heard(&app);
    let slugs = nodes.iter().map(|id| app.graph().get(*id).unwrap());
    let slugs: Vec<_> = slugs
        .map(|n| (n.def.slug, n.options.get("speakers").cloned()))
        .collect();
    let [off, on_too] = ["off", "on"].map(|is| Some(is.to_owned()));
    // A Tape's clip is not what the Tape itself plays, which is heard as before.
    assert_eq!(slugs, [("soundout", off), ("tape", on_too)]);
    app.save_project().unwrap();
    let mut again = App::headless();
    again.open_project(base.join("saturday"));
    assert_eq!(heard(&again), nodes);
    std::fs::remove_dir_all(base).unwrap();
}
