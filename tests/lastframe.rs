// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: Last Frame, the number that was on its input one frame ago.
//!
//! What is held here is that it is one frame and never none or two, whatever order the nodes
//! were made in, inside a loop, outside one and where several cross; that a list goes through
//! it as a list and a loop's type settles whichever way its cables came and went; and that it
//! starts from nothing exactly where a render needs it to and stands still while the show does.

use emath::Pos2;
use supersilvia::clock::{Stepper, Warmup};
use supersilvia::graph::{
    ConnectError, ControlValue, Graph, NodeId, PortRef, PortType, WorkspaceId, WorkspaceKind,
};
use supersilvia::nodes::{self, chain};
use supersilvia::transport::Command as Transport;
use supersilvia::{App, Command};

const FRAME: f32 = 1.0 / 60.0;

fn add_on(app: &mut App, slug: &'static str, workspace: WorkspaceId) -> NodeId {
    app.apply(Command::AddNode {
        slug,
        at: Pos2::ZERO,
        workspace,
    })
    .unwrap();
    app.graph().iter().map(|(id, _)| id).max().unwrap()
}

fn add(app: &mut App, slug: &'static str) -> NodeId {
    let workspace = app.graph().default_workspace();
    add_on(app, slug, workspace)
}

fn set(app: &mut App, node: NodeId, key: &'static str, value: f32) {
    app.apply(Command::SetControl {
        node,
        key,
        value: ControlValue::Float(value),
    })
    .unwrap();
}

fn cable(app: &mut App, from: (NodeId, &'static str), to: (NodeId, &'static str)) {
    app.apply(Command::Connect {
        from: PortRef::new(from.0, from.1),
        to: PortRef::new(to.0, to.1),
    })
    .unwrap();
}

fn read(app: &App, node: NodeId) -> f64 {
    app.uniform(PortRef::new(node, "output"))
        .expect("an output")
}

fn list(app: &App, node: NodeId, key: &'static str) -> Option<Vec<f64>> {
    app.snapshot().lists.get(&PortRef::new(node, key)).cloned()
}

fn ty(graph: &Graph, node: NodeId) -> PortType {
    graph.get(node).unwrap().output("output").unwrap().ty
}

/// The order `n` nodes are made in, as the `turn`th of a few that put each of them first,
/// last and between the others.
fn made(n: usize, turn: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    order.rotate_left(turn % n);
    if turn >= n {
        order.reverse();
    }
    order
}

/// Nodes of `slugs`, made in the `turn`th order and returned in the order they are named.
fn nodes_made(app: &mut App, slugs: &[&'static str], turn: usize) -> Vec<NodeId> {
    let mut ids = vec![NodeId(0); slugs.len()];
    for i in made(slugs.len(), turn) {
        ids[i] = add(app, slugs[i]);
    }
    ids
}

// ---------------------------------------------------------------- one frame

/// Add into Last Frame into the same Add: legal, and it counts up by one a frame from the
/// frame it is made on.
#[test]
fn a_loop_through_it_counts_up_by_one_a_frame() {
    for turn in 0..4 {
        let mut app = App::headless();
        let ids = nodes_made(&mut app, &["add", "lastframe"], turn);
        let (sum, last) = (ids[0], ids[1]);
        set(&mut app, sum, "b", 1.0);
        cable(&mut app, (sum, "output"), (last, "input"));
        cable(&mut app, (last, "output"), (sum, "a"));
        for n in 1..=50 {
            app.tick(FRAME);
            assert_eq!(
                read(&app, last),
                f64::from(n - 1),
                "order {turn}, frame {n}"
            );
            assert_eq!(read(&app, sum), f64::from(n), "order {turn}, frame {n}");
        }
    }
}

/// Outside a loop it is the reading one frame ago to the last bit of its `f64`, and three in a
/// row are one, two and three frames, whichever of them was made first.
#[test]
fn a_row_of_them_is_a_frame_each_and_exact() {
    for turn in 0..8 {
        let mut app = App::headless();
        let ids = nodes_made(
            &mut app,
            &["time", "lastframe", "lastframe", "lastframe"],
            turn,
        );
        cable(&mut app, (ids[0], "seconds"), (ids[1], "input"));
        cable(&mut app, (ids[1], "output"), (ids[2], "input"));
        cable(&mut app, (ids[2], "output"), (ids[3], "input"));
        app.transport(Transport::Seek(123_456.789));
        app.tick(FRAME);
        let mut went_in = Vec::new();
        for n in 0..12 {
            // A third of a millisecond and more each frame: no two readings are alike.
            app.tick(FRAME + n as f32 * 0.000_37);
            went_in.push(app.uniform(PortRef::new(ids[0], "seconds")).unwrap());
            for (behind, id) in (1..).zip(&ids[1..]) {
                if n >= behind {
                    assert_eq!(
                        read(&app, *id),
                        went_in[n - behind],
                        "order {turn}, frame {n}"
                    );
                }
            }
        }
    }
}

/// Two loops that read one another: `p = p₋₁ + q₋₁` and `q = q₋₁ + 0.25 − p`, this frame's
/// `p`. Every order the seven nodes can be made in gives the numbers the arithmetic does.
#[test]
fn loops_that_cross_are_each_one_frame() {
    for turn in 0..14 {
        let mut app = App::headless();
        let ids = nodes_made(
            &mut app,
            &["lastframe", "add", "lastframe", "add", "subtract"],
            turn,
        );
        let [last_p, p, last_q, step, q] = ids[..] else {
            unreachable!()
        };
        set(&mut app, step, "b", 0.25);
        for (from, to) in [
            ((last_p, "output"), (p, "a")),
            ((last_q, "output"), (p, "b")),
            ((p, "output"), (last_p, "input")),
            ((last_q, "output"), (step, "a")),
            ((step, "output"), (q, "a")),
            ((p, "output"), (q, "b")),
            ((q, "output"), (last_q, "input")),
        ] {
            cable(&mut app, from, to);
        }
        let (mut want_p, mut want_q) = (0.0, 0.0);
        for n in 0..40 {
            want_p += want_q;
            want_q = want_q + 0.25 - want_p;
            app.tick(FRAME);
            assert_eq!(
                (read(&app, p), read(&app, q)),
                (want_p, want_q),
                "order {turn}, frame {n}"
            );
        }
    }
}

/// Two readers of one Last Frame, the one ahead of it in its loop and one after, read the same
/// number.
#[test]
fn everything_downstream_reads_one_number() {
    let mut app = App::headless();
    let sum = add(&mut app, "add");
    let last = add(&mut app, "lastframe");
    let after = add(&mut app, "multiply");
    set(&mut app, sum, "b", 1.0);
    set(&mut app, after, "b", 1.0);
    cable(&mut app, (sum, "output"), (last, "input"));
    cable(&mut app, (last, "output"), (sum, "a"));
    cable(&mut app, (last, "output"), (after, "a"));
    for _ in 0..5 {
        app.tick(FRAME);
        assert_eq!(read(&app, after), read(&app, sum) - 1.0);
    }
}

/// With nothing cabled in, its knob is what it holds over.
#[test]
fn its_knob_is_a_frame_late_too() {
    let mut app = App::headless();
    let last = add(&mut app, "lastframe");
    set(&mut app, last, "input", 3.0);
    app.tick(FRAME);
    assert_eq!(read(&app, last), 0.0);
    set(&mut app, last, "input", 5.0);
    app.tick(FRAME);
    assert_eq!(read(&app, last), 3.0);
    app.tick(FRAME);
    assert_eq!(read(&app, last), 5.0);
}

/// A loop that runs past the largest `f64` has an answer there is not, which is published as 0:
/// it starts again, and never carries a NaN or an infinity round.
#[test]
fn a_loop_that_overflows_starts_again_from_nothing() {
    let mut app = App::headless();
    let sum = add(&mut app, "add");
    let times = add(&mut app, "multiply");
    let last = add(&mut app, "lastframe");
    set(&mut app, sum, "b", 1.0);
    set(&mut app, times, "b", 100.0);
    cable(&mut app, (last, "output"), (sum, "a"));
    cable(&mut app, (sum, "output"), (times, "a"));
    cable(&mut app, (times, "output"), (last, "input"));
    let mut seen = Vec::new();
    for _ in 0..400 {
        app.tick(FRAME);
        assert!(read(&app, last).is_finite());
        seen.push(read(&app, last));
    }
    let top = seen.iter().copied().fold(0.0, f64::max);
    assert!(top > 1.0e300, "it got there: {top:e}");
    let again = seen.iter().skip(1).position(|v| *v == 0.0).unwrap() + 1;
    assert!(again > 100, "and started again at frame {again}");
    assert_eq!(seen[..50], seen[again..again + 50]);
}

// ---------------------------------------------------------------- where it starts

/// A counting loop: the Add and the Last Frame.
fn counting(app: &mut App) -> (NodeId, NodeId) {
    let sum = add(app, "add");
    let last = add(app, "lastframe");
    set(app, sum, "b", 1.0);
    cable(app, (sum, "output"), (last, "input"));
    cable(app, (last, "output"), (sum, "a"));
    (sum, last)
}

fn ticks(app: &mut App, n: usize) {
    for _ in 0..n {
        app.tick(FRAME);
    }
}

/// Paused, the frame it stopped on stands, and the next one is one more: no frame is lost and
/// none is counted twice. A knob turned meanwhile shows at once and is what is held over.
#[test]
fn a_paused_show_holds_the_loop() {
    let mut app = App::headless();
    let (sum, last) = counting(&mut app);
    ticks(&mut app, 10);
    app.transport(Transport::Pause);
    for _ in 0..5 {
        app.tick(FRAME);
        assert_eq!((read(&app, last), read(&app, sum)), (9.0, 10.0));
    }
    set(&mut app, sum, "b", 3.0);
    ticks(&mut app, 4);
    assert_eq!((read(&app, last), read(&app, sum)), (9.0, 12.0));
    app.transport(Transport::Play);
    app.tick(FRAME);
    assert_eq!((read(&app, last), read(&app, sum)), (12.0, 15.0));
}

#[test]
fn a_seek_and_a_reset_start_it_from_nothing() {
    let mut app = App::headless();
    let (sum, _) = counting(&mut app);
    ticks(&mut app, 10);
    app.transport(Transport::Seek(4.0));
    app.tick(FRAME);
    assert_eq!(read(&app, sum), 1.0, "a seek");
    ticks(&mut app, 9);
    assert_eq!(read(&app, sum), 10.0);
    app.reset_cpu();
    app.tick(FRAME);
    assert_eq!(read(&app, sum), 1.0, "a reset");

    // A seek while paused is the first frame of what plays next.
    ticks(&mut app, 9);
    app.transport(Transport::Pause);
    app.tick(FRAME);
    app.transport(Transport::Seek(0.0));
    ticks(&mut app, 3);
    assert_eq!(read(&app, sum), 1.0, "a seek while paused");
    app.transport(Transport::Play);
    app.tick(FRAME);
    assert_eq!(read(&app, sum), 2.0);
}

/// A closed tab holds the loop where it was, as a pause does; one that slept through a seek
/// starts again.
#[test]
fn a_closed_tab_holds_it_and_a_seek_meanwhile_starts_it_again() {
    let mut app = App::headless();
    app.apply(Command::AddWorkspace {
        name: "other".into(),
        layout: supersilvia::graph::LayoutMode::default(),
        kind: WorkspaceKind::Video,
        seed: supersilvia::command::Seed::Empty,
    })
    .unwrap();
    let other = app.graph().workspaces().last().unwrap().id;
    app.open_workspace(other);
    let sum = add_on(&mut app, "add", other);
    let last = add_on(&mut app, "lastframe", other);
    set(&mut app, sum, "b", 1.0);
    cable(&mut app, (sum, "output"), (last, "input"));
    cable(&mut app, (last, "output"), (sum, "a"));
    ticks(&mut app, 10);
    app.close_workspace(other);
    ticks(&mut app, 10);
    app.open_workspace(other);
    app.tick(FRAME);
    assert_eq!(read(&app, sum), 11.0);

    app.close_workspace(other);
    ticks(&mut app, 3);
    app.transport(Transport::Seek(0.0));
    ticks(&mut app, 3);
    app.open_workspace(other);
    app.tick(FRAME);
    assert_eq!(read(&app, sum), 1.0);
}

/// Driven a frame at a time as a render drives it, it is the same film twice, from 0 at the
/// first frame.
#[test]
fn a_render_of_it_is_the_same_twice() {
    let mut app = App::headless();
    let (sum, last) = counting(&mut app);
    let time = add(&mut app, "time");
    cable(&mut app, (time, "seconds"), (sum, "b"));
    let stepper = Stepper::new(30.0, 20, Warmup::Black);
    let film = |app: &mut App| -> Vec<f64> {
        app.reset_cpu();
        app.transport(Transport::Seek(stepper.time_of(0)));
        (0..stepper.len())
            .map(|i| {
                app.tick_at(stepper.time_of(i));
                read(app, last)
            })
            .collect()
    };
    let first = film(&mut app);
    ticks(&mut app, 37);
    assert_eq!(first[0], 0.0);
    assert!(first[19] > 1.0);
    assert_eq!(film(&mut app), first);
}

// ---------------------------------------------------------------- lists

/// A list in is last frame's list, one list; before there was one it is empty, and with the
/// list unplugged the node is a number again.
#[test]
fn a_list_goes_through_as_one_list() {
    let mut app = App::headless();
    let range = add(&mut app, "range");
    let last = add(&mut app, "lastframe");
    cable(&mut app, (range, "list"), (last, "input"));
    assert_eq!(ty(app.graph(), last), PortType::ListNumber);
    app.tick(FRAME);
    assert_eq!(list(&app, last, "output"), Some(vec![]));
    assert_eq!(app.uniform(PortRef::new(last, "output")), None);
    let first = list(&app, range, "list");
    set(&mut app, range, "count", 3.0);
    app.tick(FRAME);
    assert_eq!(list(&app, last, "output"), first);
    app.tick(FRAME);
    assert_eq!(list(&app, last, "output"), Some(vec![0.0, 0.5, 1.0]));

    app.apply(Command::Disconnect {
        to: PortRef::new(last, "input"),
    })
    .unwrap();
    app.tick(FRAME);
    assert_eq!(ty(app.graph(), last), PortType::UniformNumber);
    assert_eq!(read(&app, last), 0.0);
    assert_eq!(list(&app, last, "output"), None);
}

/// Join puts this frame's number ahead of last frame's list and Slice keeps the first four: a
/// shift register, growing from the empty list it starts as.
#[test]
fn a_loop_through_a_join_is_a_shift_register() {
    let mut app = App::headless();
    let (count, _) = counting(&mut app);
    let last = add(&mut app, "lastframe");
    let join = add(&mut app, "join");
    let slice = add(&mut app, "slice");
    set(&mut app, slice, "start", 0.0);
    set(&mut app, slice, "count", 4.0);
    cable(&mut app, (count, "output"), (join, "a"));
    cable(&mut app, (last, "output"), (join, "b"));
    cable(&mut app, (join, "output"), (slice, "list"));
    cable(&mut app, (slice, "output"), (last, "input"));
    for want in [
        vec![1.0],
        vec![2.0, 1.0],
        vec![3.0, 2.0, 1.0],
        vec![4.0, 3.0, 2.0, 1.0],
        vec![5.0, 4.0, 3.0, 2.0],
    ] {
        app.tick(FRAME);
        assert_eq!(list(&app, slice, "output"), Some(want));
    }
}

/// The maths gives an empty list wherever one comes in, so a loop of Math alone round a list
/// stays empty: it has no first item to add to.
#[test]
fn a_maths_loop_round_a_list_stays_empty() {
    let mut app = App::headless();
    let (sum, last) = counting(&mut app);
    let range = add(&mut app, "range");
    cable(&mut app, (range, "list"), (sum, "b"));
    ticks(&mut app, 5);
    assert_eq!(list(&app, last, "output"), Some(vec![]));
    assert_eq!(list(&app, sum, "output"), Some(vec![]));
}

/// A list cabled into a loop makes the whole of it a list, and taken out leaves the whole of it
/// a number: no list goes on going round with nowhere to come from. The same by gestures, in
/// either order of the loop's own cables, and out of a file.
#[test]
fn a_loops_type_follows_the_list_in_and_out() {
    for turn in 0..6 {
        let mut g = Graph::new();
        let mut ids = [NodeId(0); 4];
        let slugs = ["add", "lastframe", "multiply", "range"];
        for i in made(4, turn) {
            ids[i] = nodes::add_to_graph(&mut g, slugs[i], Pos2::ZERO).unwrap();
        }
        let [sum, last, times, range] = ids;
        let mut loops = vec![
            (PortRef::new(sum, "output"), PortRef::new(times, "a")),
            (PortRef::new(times, "output"), PortRef::new(last, "input")),
            (PortRef::new(last, "output"), PortRef::new(sum, "a")),
        ];
        loops.rotate_left(turn % 3);
        let feed = (PortRef::new(range, "list"), PortRef::new(sum, "b"));
        let around = |g: &Graph| [sum, last, times].map(|id| ty(g, id));

        // The list last.
        for (from, to) in &loops {
            g.connect(*from, *to).unwrap();
        }
        assert_eq!(around(&g), [PortType::UniformNumber; 3], "order {turn}");
        g.connect(feed.0, feed.1).unwrap();
        assert_eq!(around(&g), [PortType::ListNumber; 3], "order {turn}");
        let whole = g.clone();
        g.disconnect(feed.1);
        assert_eq!(around(&g), [PortType::UniformNumber; 3], "order {turn}");

        // The list first.
        for (_, to) in &loops {
            g.disconnect(*to);
        }
        g.connect(feed.0, feed.1).unwrap();
        for (from, to) in &loops {
            g.connect(*from, *to).unwrap();
        }
        assert_eq!(around(&g), [PortType::ListNumber; 3], "order {turn}");
        g.remove_node(range);
        assert_eq!(around(&g), [PortType::UniformNumber; 3], "order {turn}");

        // And settled whole, as a file is, from where the types stand.
        let mut loaded = whole;
        loaded.begin_bulk();
        assert_eq!(loaded.settle_effective_types(), [], "order {turn}");
        assert_eq!(around(&loaded), [PortType::ListNumber; 3], "order {turn}");
    }
}

/// A list is refused where the loop it would go round is read as one number.
#[test]
fn a_list_is_refused_where_the_loop_is_read_as_a_number() {
    let mut g = Graph::new();
    let sum = nodes::add_to_graph(&mut g, "add", Pos2::ZERO).unwrap();
    let last = nodes::add_to_graph(&mut g, "lastframe", Pos2::ZERO).unwrap();
    let gate = nodes::add_to_graph(&mut g, "adsr", Pos2::ZERO).unwrap();
    let range = nodes::add_to_graph(&mut g, "range", Pos2::ZERO).unwrap();
    g.connect(PortRef::new(sum, "output"), PortRef::new(last, "input"))
        .unwrap();
    g.connect(PortRef::new(last, "output"), PortRef::new(sum, "a"))
        .unwrap();
    g.connect(PortRef::new(last, "output"), PortRef::new(gate, "attack"))
        .unwrap();
    assert!(matches!(
        g.can_connect(PortRef::new(range, "list"), PortRef::new(sum, "b")),
        Err(ConnectError::TypeMismatch { .. })
    ));
}

// ---------------------------------------------------------------- what it refuses

/// No picture, no field, no solid and no event: only a number or a list. And what feeds it can
/// no longer be made a field, since the number it reads would go.
#[test]
fn only_a_number_or_a_list_goes_in() {
    let mut g = Graph::new();
    let last = nodes::add_to_graph(&mut g, "lastframe", Pos2::ZERO).unwrap();
    let sum = nodes::add_to_graph(&mut g, "add", Pos2::ZERO).unwrap();
    let into = PortRef::new(last, "input");
    let perlin = nodes::add_to_graph(&mut g, "perlin", Pos2::ZERO).unwrap();
    for (slug, key) in [
        ("perlin", "value"),
        ("checkerboard", "output"),
        ("sphere", "solid"),
        ("button", "trigger"),
    ] {
        let other = nodes::add_to_graph(&mut g, slug, Pos2::ZERO).unwrap();
        assert!(
            matches!(
                g.can_connect(PortRef::new(other, key), into),
                Err(ConnectError::TypeMismatch { .. } | ConnectError::ActionMismatch { .. })
            ),
            "{slug}"
        );
    }
    g.connect(PortRef::new(sum, "output"), into).unwrap();
    assert!(
        g.can_connect(PortRef::new(perlin, "value"), PortRef::new(sum, "a"))
            .is_err()
    );
    // Its number feeds a field for free, as any does.
    g.connect(PortRef::new(last, "output"), PortRef::new(perlin, "scale"))
        .unwrap();
}

/// A loop with memory in it cannot promise to close, so a Master Gear driving one says it
/// cannot tell, and names it.
#[test]
fn a_master_gear_cannot_tell_a_loop_with_memory_in_it() {
    let mut app = App::headless();
    let (sum, last) = counting(&mut app);
    let master = add(&mut app, "mastergear");
    let circle = add(&mut app, "circle");
    cable(&mut app, (master, "wrapped"), (circle, "centerX"));
    let l = chain::master_loop(app.graph(), master);
    assert_eq!((l.cycles, l.unsure), (1, vec![]));
    // Beside the gear in one picture.
    cable(&mut app, (sum, "output"), (circle, "centerY"));
    let l = chain::master_loop(app.graph(), master);
    assert!(!l.unsure.is_empty());
    assert_eq!(chain::master_length(app.graph(), master), None);
    // And with the gear going through it.
    cable(&mut app, (master, "wrapped"), (sum, "b"));
    let l = chain::master_loop(app.graph(), master);
    assert!(l.unsure.contains(&last) || l.unsure.contains(&sum), "{l:?}");
}
