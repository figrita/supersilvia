// SPDX-License-Identifier: AGPL-3.0-or-later

//! The renderer's simulations: every
//! `slimemold` kernel links on the real GPU, arrivals are counted exactly, the field keeps
//! every deposit less the decay, one seed and one clock make one world to the last bit, a
//! world that changes size keeps its pattern and never shows an empty picture, an Output
//! samples the picture the same tick drew, a tick whose kernels are still linking waits rather
//! than being skipped, and a closed project's world is born again rather than carried on. And
//! the fluid: a projection leaves little divergence, a wall holds the dye in and Wrap carries
//! it round, one clock makes one fluid, a layer survives a new size and a render's park, an
//! inlet reads the frame an Output drew this tick, a Fluid fed its own dye runs, and a Stroke's
//! capsule joins its positions and pushes along them.
//!
//! Here the worlds are published by hand, as the passes the node's CPU half would plan; the
//! app-level tests that tick that half through an `App` are `tests/gpu_app.rs`.

#[path = "common/gpu.rs"]
mod gpu;

use gpu::{drain, job, module, rgba_of, tick};
use std::sync::Arc;
use std::time::{Duration, Instant};
use supersilvia::compile::wgsl::Sampler;
use supersilvia::graph::{NodeId, PortRef};
use supersilvia::nodes::slimemold::{
    CLEAR, DIFFUSE, FADE, INIT, KERNELS, MOTOR, PARAMS, PEAK, PICTURE, SCALE, SENSE, SETTLE, THROW,
    layers,
};
use supersilvia::nodes::{Domain, Kernel, Pass, Simulation, TextureFilter, TextureWrap};
use supersilvia::render::{
    FrameJob, OutputJob, OutputMode, Renderer, SimJob, SimReadback, UniformValue,
};

/// How long a test waits for kernels to link beside six other lanes on one iGPU.
const LINK_WAIT: Duration = Duration::from_secs(30);

fn port() -> PortRef {
    PortRef::new(NodeId(1), "trail")
}

/// The numbers `slimemold`'s kernels read, at its defaults, with the decay and the jitter the
/// test asks for.
fn mold_params(decay: f32, jitter: f32) -> Vec<(&'static str, f32)> {
    let degrees = std::f32::consts::PI / 180.0;
    let values = [
        19.0 * degrees,
        151.8 * degrees,
        22.0,
        decay,
        jitter,
        0.0,
        0.2,
        0.3,
        0.02,
    ];
    PARAMS.into_iter().zip(values).collect()
}

fn world(size: u32, agents: u32, decay: f32, passes: Vec<Pass>) -> Simulation {
    Simulation {
        layers: layers((size, size)).to_vec(),
        ports: vec![("trail", "picture")],
        inlets: &[],
        rows_up: false,
        agents,
        params: mold_params(decay, 0.02),
        table: Vec::new(),
        passes,
        steps: 0,
    }
}

/// A world's first moment, as the node's CPU half plans it: a starting maximum, a clean field
/// and every agent thrown.
fn birth(agents: u32, seed: u32) -> Vec<Pass> {
    vec![
        Pass::of(&INIT).with_arg(20.0),
        Pass::of(&CLEAR),
        Pass::of(&THROW).over(0, agents, 1).seeded(seed),
    ]
}

/// `n` steps of the full rules, seeded from `seed` up.
fn steps(n: u32, seed: u32) -> Vec<Pass> {
    (0..n)
        .flat_map(|k| {
            [
                Pass::of(&MOTOR).seeded(seed + 2 * k),
                Pass::of(&SENSE).seeded(seed + 2 * k + 1),
                Pass::of(&DIFFUSE),
            ]
        })
        .collect()
}

/// What every tick of the node ends with: the peak, the running maximum, the picture.
fn drawn(mut passes: Vec<Pass>) -> Vec<Pass> {
    passes.extend([Pass::of(&PEAK), Pass::of(&SETTLE), Pass::of(&PICTURE)]);
    passes
}

fn sim_job(sim: Simulation) -> SimJob {
    SimJob {
        port: port(),
        sim,
        sampling: vec![("trail", TextureWrap::Repeat, TextureFilter::Linear)],
        inlets: Vec::new(),
    }
}

fn sims_only(sim: Simulation) -> FrameJob {
    FrameJob {
        sims: vec![sim_job(sim)],
        ..FrameJob::default()
    }
}

/// The same shape with nothing to do: a tick that changes nothing.
fn idle(sim: &Simulation) -> Simulation {
    Simulation {
        passes: Vec::new(),
        ..sim.clone()
    }
}

/// Draw until every tick the world was handed has run, drawing `then` meanwhile — its kernels
/// link off the thread, and a tick waits for them — and read it.
fn settle(renderer: &mut Renderer, then: &dyn Fn() -> FrameJob) -> SimReadback {
    settle_at(renderer, port(), then)
}

/// [`settle`] for the world published under `port`.
fn settle_at(renderer: &mut Renderer, port: PortRef, then: &dyn Fn() -> FrameJob) -> SimReadback {
    let deadline = Instant::now() + LINK_WAIT;
    loop {
        let read = renderer.read_simulation(port).expect("a world");
        if read.queued == 0 {
            return read;
        }
        assert!(
            Instant::now() < deadline,
            "the kernels never linked: {:?}",
            renderer.errors
        );
        std::thread::sleep(Duration::from_millis(1));
        renderer.draw(&then());
    }
}

/// Draw one tick holding one world, and go on drawing it with no new work until it has run.
fn step_world(renderer: &mut Renderer, sim: Simulation) -> SimReadback {
    let rest = idle(&sim);
    renderer.draw(&sims_only(sim));
    settle(renderer, &|| sims_only(rest.clone()))
}

fn renderer() -> Renderer {
    Renderer::new(gpu::gpu()).expect("renderer")
}

fn texels(picture: &[u8]) -> &[[u8; 4]] {
    picture.as_chunks::<4>().0
}

/// Every kernel `slimemold` steps its world with links as a compute pipeline after the
/// renderer's prelude, on the real GPU, and one tick naming them all runs with no error.
#[test]
fn every_simulation_kernel_links_on_the_gpu() {
    let mut renderer = renderer();
    let passes = KERNELS
        .iter()
        .map(|k| Pass::of(k).over(0, 16, 1).with_arg(1.0))
        .collect();
    step_world(&mut renderer, world(32, 64, 0.05, passes));
    assert_eq!(renderer.errors.get(&port().node), None);
}

/// **Arrivals are counted exactly.** A hundred agents standing on one spot and facing one way
/// all land on one cell in one step, and the count there is a hundred — an atomic that lost
/// one would say ninety-nine. The diffusion then spreads their deposit over the nine cells
/// around it, and with no decay the field holds all of it.
#[test]
fn every_agent_that_lands_on_one_cell_is_counted_and_its_scent_is_kept() {
    /// Every agent at (5.5, 7.5), facing along +x.
    static GATHER: Kernel = Kernel {
        name: "gather",
        over: Domain::Agents,
        layer: "field",
        wgsl_common: "",
        wgsl: "fn run_agent(i: i32) { agents[i] = vec4f(5.5, 7.5, 0.0, 0.0); }",
        flips: &[],
    };

    let mut renderer = renderer();
    let (size, agents) = (16u32, 100u32);
    let at = |passes| Simulation {
        params: mold_params(0.0, 0.0),
        ..world(size, agents, 0.0, passes)
    };

    let landed = step_world(
        &mut renderer,
        at(vec![
            Pass::of(&INIT).with_arg(20.0),
            Pass::of(&CLEAR),
            Pass::of(&GATHER),
            Pass::of(&MOTOR).seeded(1),
        ]),
    );
    let cell = |x: usize, y: usize| y * size as usize + x;
    assert_eq!(
        landed.counts("arrivals")[cell(6, 7)],
        agents,
        "one step east of (5.5, 7.5) is cell (6, 7), and every agent is counted there"
    );
    assert_eq!(
        landed.counts("arrivals").iter().sum::<u32>(),
        agents,
        "and nowhere else"
    );

    let spread = step_world(&mut renderer, at(vec![Pass::of(&DIFFUSE)]));
    let deposit = 5.0 * agents as f32;
    let spread_field = spread.floats("field");
    for (x, y) in (5..=7).flat_map(|x| (6..=8).map(move |y| (x, y))) {
        assert!(
            (spread_field[cell(x, y)] - deposit / 9.0).abs() < 1e-3,
            "({x}, {y}) holds {} of {deposit}",
            spread_field[cell(x, y)]
        );
    }
    let total: f32 = spread.floats("field").iter().sum();
    assert!((total - deposit).abs() < 1e-2, "{total} of {deposit}");
    assert_eq!(
        spread.counts("arrivals").iter().sum::<u32>(),
        0,
        "and the next step's counts start at nothing"
    );
    assert_eq!(
        spread.counts_next("arrivals")[cell(6, 7)],
        agents,
        "while this step's stay behind as where the agents stand"
    );
}

/// **The field keeps what is deposited in it, less the decay.** A world scattered at random
/// steps under the full rules; with no decay the field grows by exactly one deposit per agent
/// per step, and with a decay each step keeps `1 − decay` of what it held and what landed.
#[test]
fn a_step_deposits_one_scent_per_agent_and_the_decay_takes_its_share() {
    let mut renderer = renderer();
    let (size, agents) = (64u32, 819u32);

    let mut passes = birth(agents, 7);
    passes.extend(steps(10, 100));
    let kept = step_world(&mut renderer, world(size, agents, 0.0, passes));
    let total: f64 = kept.floats("field").iter().map(|v| f64::from(*v)).sum();
    let expected = 5.0 * f64::from(agents) * 10.0;
    assert!(
        (total - expected).abs() / expected < 1e-4,
        "ten steps of no decay hold {total}, not {expected}"
    );

    let decay = 0.05;
    let faded = step_world(&mut renderer, world(size, agents, decay, steps(10, 200)));
    let mut expected = total;
    for _ in 0..10 {
        expected = (expected + 5.0 * f64::from(agents)) * (1.0 - f64::from(decay));
    }
    let total: f64 = faded.floats("field").iter().map(|v| f64::from(*v)).sum();
    assert!(
        (total - expected).abs() / expected < 1e-4,
        "ten steps at a decay of {decay} hold {total}, not {expected}"
    );
}

/// Wait until every kernel `sim` names has linked, before a tick needs one.
fn linked(renderer: &mut Renderer, sim: &Simulation) {
    let deadline = Instant::now() + LINK_WAIT;
    while !renderer.link_simulations(std::iter::once(sim)) {
        assert!(Instant::now() < deadline, "the kernels never linked");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Silvia's default world: 192 on a side, a fifth of it alive, born and stepped over `ticks`
/// ticks of `per_tick` steps each, every tick drawn.
fn default_world(renderer: &mut Renderer, ticks: u32, per_tick: u32) -> SimReadback {
    let (size, agents) = (192u32, 7372u32);
    let every = world(size, agents, 0.05, {
        let mut passes = birth(agents, 11);
        passes.extend(steps(1, 0));
        drawn(passes)
    });
    linked(renderer, &every);
    let mut last = None;
    for t in 0..ticks {
        let mut passes = if t == 0 {
            birth(agents, 11)
        } else {
            Vec::new()
        };
        passes.extend(steps(per_tick, 1000 + 2 * per_tick * t));
        let sim = world(size, agents, 0.05, drawn(passes));
        renderer.draw(&sims_only(sim.clone()));
        last = Some(sim);
    }
    let rest = idle(&last.expect("a tick"));
    settle(renderer, &|| sims_only(rest.clone()))
}

/// **The same seed and the same clock make the same world.** Two renderers, each on a device
/// of its own, handed the same ticks hold the same agents, the same field, the same state and
/// the same picture to the last bit — which is what lets an offline render, stepping virtual
/// time at whatever speed the GPU manages, make the world live play made.
#[test]
fn a_slime_mold_is_the_same_world_twice_for_one_seed_and_one_clock() {
    let first = default_world(&mut renderer(), 12, 3);
    let second = default_world(&mut renderer(), 12, 3);

    assert_eq!(first.size("field"), (192, 192), "silvia's default grid");
    assert_eq!(first.agents.len(), 7372, "and a fifth of it alive");
    assert!(
        first.floats("field").iter().any(|v| *v > 0.0),
        "the agents left scent"
    );
    assert!(
        texels(&first.bytes("picture")).iter().any(|p| p[0] > 0),
        "and the picture shows it"
    );
    assert!(
        first.agents == second.agents,
        "the agents went somewhere else the second time"
    );
    assert!(
        first.floats("field") == second.floats("field"),
        "the field differs"
    );
    assert_eq!(first.state, second.state, "the running maximum differs");
    assert_eq!(
        first.bytes("picture"),
        second.bytes("picture"),
        "the picture differs"
    );
}

/// **A tick whose kernels are still linking waits; it is never skipped.** Ticks published one
/// after another from the very first draw, before anything can have linked, step the world
/// exactly as one tick holding all of their passes does. While a render runs, that is: a live
/// world lets a long wait's steps go, which [`a_live_worlds_backlog_is_a_few_ticks`] holds.
#[test]
fn ticks_published_while_the_kernels_link_all_run_in_order() {
    let (size, agents) = (64u32, 819u32);
    let mut early = renderer();
    early.park_live();
    let mut ticks = vec![birth(agents, 3)];
    ticks.extend((0..8).map(|t| drawn(steps(2, 50 + 4 * t))));
    for passes in &ticks {
        early.draw(&sims_only(world(size, agents, 0.05, passes.clone())));
    }
    let rest = world(size, agents, 0.05, Vec::new());
    let staggered = settle(&mut early, &|| sims_only(rest.clone()));

    let all: Vec<Pass> = ticks.concat();
    let whole = step_world(&mut renderer(), world(size, agents, 0.05, all));
    assert!(staggered.agents == whole.agents, "the agents differ");
    assert!(
        staggered.floats("field") == whole.floats("field"),
        "the field differs"
    );
    assert_eq!(
        staggered.bytes("picture"),
        whole.bytes("picture"),
        "the picture differs"
    );
}

/// **Clear is silvia's**: the scent and the stamp of where anyone stands go, the agents stay
/// where they are, and the picture says so on the tick it was pressed. Before it, the picture
/// is a fraction of the field's own maximum and never a saturated sheet.
#[test]
fn clear_empties_the_field_and_leaves_the_agents() {
    let mut renderer = renderer();
    let before = default_world(&mut renderer, 20, 3);
    let picture = before.bytes("picture");
    let pixels = texels(&picture);
    assert!(pixels.iter().any(|p| p[0] > 0), "the field never got wet");
    let full = pixels.iter().filter(|p| p[0] == 255).count();
    assert!(full < pixels.len() / 2, "{full} cells are saturated");
    assert!(
        pixels.iter().any(|p| p[3] > 0),
        "somebody is standing somewhere"
    );

    let after = step_world(
        &mut renderer,
        world(192, 7372, 0.05, drawn(vec![Pass::of(&CLEAR)])),
    );
    assert!(
        after.floats("field").iter().all(|v| *v == 0.0),
        "scent survived"
    );
    assert!(
        texels(&after.bytes("picture"))
            .iter()
            .all(|p| p[0] == 0 && p[3] == 0),
        "the picture still shows scent or somebody standing"
    );
    assert_eq!(after.agents, before.agents, "the agents went with it");
}

/// **Randomize knocks the scent back.** A fade by nine tenths leaves every cell nine tenths
/// of what it held, which is the first half of silvia's nudge.
#[test]
fn a_fade_keeps_its_share_of_every_cell() {
    let mut renderer = renderer();
    let mut passes = birth(819, 5);
    passes.extend(steps(6, 20));
    let before = step_world(&mut renderer, world(64, 819, 0.05, passes));
    let after = step_world(
        &mut renderer,
        world(64, 819, 0.05, vec![Pass::of(&FADE).with_arg(0.9)]),
    );
    for (a, b) in after.floats("field").iter().zip(&before.floats("field")) {
        assert!((a - b * 0.9).abs() <= b.abs() * 1e-6, "{b} faded to {a}");
    }
}

/// **A new grid reallocates the world and keeps its pattern, with no frame of nothing.** A
/// world of 64 halved to 32 is a new field resampled nearest from the old one — each new cell
/// the old cell its center falls in — counts that start at zero, and a new picture that is the
/// old one scaled in on the very tick, before any pass has drawn it; a smaller population keeps
/// the first of its agents where they stood, and the node's `scale` carries them onto the new
/// grid. The picture a viewer still holds is the old one, untouched. Grown back, each cell is
/// the one it came from.
#[test]
fn a_new_grid_reallocates_the_world_and_keeps_its_pattern() {
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let mut passes = birth(819, 9);
    passes.extend(steps(20, 300));
    let before = step_world(&mut renderer, world(64, 819, 0.05, drawn(passes)));
    let held = renderer.publish();
    let old = held.sources.get(&port()).expect("published").clone();
    assert!(
        texels(&before.bytes("picture")).iter().any(|p| p[0] > 0),
        "a picture to keep"
    );

    // The shape alone: nothing runs but the reallocation.
    let halved = step_world(&mut renderer, world(32, 204, 0.05, Vec::new()));
    assert_eq!(halved.size("field"), (32, 32));
    let (halved_field, before_field) = (halved.floats("field"), before.floats("field"));
    assert_eq!(halved_field.len(), 32 * 32);
    for (x, y) in (0..32usize).flat_map(|x| (0..32usize).map(move |y| (x, y))) {
        assert_eq!(
            halved_field[y * 32 + x],
            before_field[(2 * y + 1) * 64 + 2 * x + 1],
            "cell ({x}, {y}) is not the old cell its center fell in"
        );
    }
    assert!(
        halved
            .counts("arrivals")
            .iter()
            .chain(&halved.counts_next("arrivals"))
            .all(|a| *a == 0)
    );
    assert_eq!(halved.state, before.state, "the state is kept");
    assert_eq!(halved.agents[..], before.agents[..204], "the first of them");
    // A linear scale by one half samples between four texels: their mean, to within a unit.
    let old_picture = before.bytes("picture");
    let old_px = texels(&old_picture);
    let new_picture = halved.bytes("picture");
    let mut lit = 0;
    for (x, y) in (0..32usize).flat_map(|x| (0..32usize).map(move |y| (x, y))) {
        let got = texels(&new_picture)[y * 32 + x];
        for ch in 0..4 {
            let sum: u32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .iter()
                .map(|(dx, dy)| u32::from(old_px[(2 * y + dy) * 64 + 2 * x + dx][ch]))
                .sum();
            let mean = sum as f32 / 4.0;
            assert!(
                (f32::from(got[ch]) - mean).abs() <= 1.0,
                "({x}, {y}) channel {ch}: {} where the old picture's mean is {mean}",
                got[ch]
            );
        }
        lit += usize::from(got[0] > 0);
    }
    assert!(lit > 0, "the scaled picture is empty");
    assert_eq!(
        gpu::bytes_of(&gpu, old.texture.texture()),
        before.bytes("picture"),
        "a viewer holding the old picture still sees it whole"
    );
    assert_eq!((old.width, old.height), (64, 64));

    // The node's `scale` carries the agents onto the grid half the size.
    let scaled = step_world(
        &mut renderer,
        world(
            32,
            204,
            0.05,
            vec![Pass::of(&SCALE).over(0, 204, 1).with_arg(0.5)],
        ),
    );
    for (a, b) in scaled.agents.iter().zip(&before.agents) {
        assert_eq!(
            [a[0], a[1], a[2]],
            [b[0] * 0.5, b[1] * 0.5, b[2]],
            "an agent stayed where it stood on the old grid"
        );
    }

    let grown = step_world(&mut renderer, world(64, 204, 0.05, Vec::new()));
    let grown_field = grown.floats("field");
    for (x, y) in (0..64usize).flat_map(|x| (0..64usize).map(move |y| (x, y))) {
        assert_eq!(
            grown_field[y * 64 + x],
            halved_field[(y / 2) * 32 + x / 2],
            "grown cell ({x}, {y}) is not the cell it came from"
        );
    }
    let published = renderer.publish();
    let picture = published.sources.get(&port()).expect("published");
    assert_eq!((picture.width, picture.height), (64, 64));
}

/// **An Output samples the world the tick left.** An Output reading the simulation's picture
/// texel for texel, drawn in the same tick as passes that change it, holds exactly the picture
/// those passes drew — the simulation runs in the prelude, before any Output — and what the
/// renderer publishes for the port is that picture, rows top first, through the sampler its
/// output declared.
#[test]
fn an_output_samples_the_picture_the_simulation_drew() {
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let out = NodeId(2);
    let size = 64u32;
    let shader = module(
        &[],
        &[("t", port().node)],
        "
@fragment
fn fs_main(@builtin(position) frag_coord: vec4f) -> @location(0) vec4f {
    return textureSampleLevel(t, sampler_repeat_nearest, frag_coord.xy / u.u_resolution, 0.0);
}
",
    );
    let values = vec![(Arc::<str>::from("t"), UniformValue::NodeTexture(port()))];
    let output = |send: bool, mode| -> Vec<OutputJob> {
        vec![job(out, (size, size), &shader, send, mode, values.clone())]
    };
    let both = |mode: OutputMode, sim: Simulation| FrameJob {
        outputs: output(false, mode),
        sims: vec![sim_job(sim)],
        ..FrameJob::default()
    };
    let mut first = birth(819, 13);
    first.extend(steps(10, 400));
    let first = world(size, 819, 0.05, drawn(first));
    // Sent on a drawing tick, since a suspended Output takes no module.
    renderer.draw(&FrameJob {
        outputs: output(true, OutputMode::Draw),
        sims: vec![sim_job(first.clone())],
        ..FrameJob::default()
    });
    let rest = idle(&first);
    let before = settle(&mut renderer, &|| both(OutputMode::Suspended, rest.clone()));
    let deadline = Instant::now() + LINK_WAIT;
    while renderer.awaiting_shader(out) || renderer.is_linking(out) {
        assert!(Instant::now() < deadline, "the Output never linked");
        renderer.draw(&both(OutputMode::Suspended, rest.clone()));
    }

    renderer.draw(&both(
        OutputMode::Draw,
        world(size, 819, 0.05, drawn(steps(4, 500))),
    ));
    drain(&gpu);
    let now = renderer.read_simulation(port()).expect("a world");
    assert_eq!(
        now.queued, 0,
        "linked kernels run on the tick they are handed"
    );
    assert_ne!(
        now.bytes("picture"),
        before.bytes("picture"),
        "the tick moved the world"
    );
    let frame = rgba_of(&gpu, &renderer.texture_of(out).expect("drawn"));
    assert_eq!(
        frame,
        texels(&now.bytes("picture")).to_vec(),
        "the Output holds the picture this tick drew, row for row"
    );
    assert!(frame.iter().any(|p| p[0] > 0), "and it is not empty");

    let published = renderer.publish();
    let picture = published.sources.get(&port()).expect("the picture");
    assert!(picture.flip, "row zero of the world is the first row");
    assert_eq!(picture.sampler, Sampler::RepeatLinear);
    assert_eq!((picture.width, picture.height), (size, size));
    assert_eq!(
        gpu::bytes_of(&gpu, picture.texture.texture()),
        now.bytes("picture"),
        "what a viewer is shown"
    );
}

/// **A kernel that does not compile is its node's status line**, and the world's queue is
/// emptied rather than waiting for it forever; the other kernels are untouched.
#[test]
fn a_kernel_that_fails_to_link_is_its_nodes_error() {
    static BROKEN: Kernel = Kernel {
        name: "broken",
        over: Domain::Once,
        layer: "",
        wgsl_common: "",
        wgsl: "fn run_once() { this is not wgsl }",
        flips: &[],
    };
    let mut renderer = renderer();
    let sim = world(16, 16, 0.05, vec![Pass::of(&INIT), Pass::of(&BROKEN)]);
    renderer.draw(&sims_only(sim.clone()));
    let deadline = Instant::now() + LINK_WAIT;
    let error = loop {
        if let Some(error) = renderer.errors.get(&port().node) {
            break error.clone();
        }
        assert!(Instant::now() < deadline, "the failure never landed");
        std::thread::sleep(Duration::from_millis(1));
        renderer.draw(&sims_only(idle(&sim)));
    };
    assert!(error.contains("broken"), "{error}");
    assert_eq!(
        renderer.read_simulation(port()).expect("a world").queued,
        0,
        "nothing is left waiting for it"
    );
    step_world(&mut renderer, world(16, 16, 0.05, birth(16, 1)));
    assert_eq!(
        renderer.errors.get(&port().node),
        None,
        "and a tick that does not name it runs"
    );
}

/// **A closed project's world is not carried into the next.** After `forget_project` the
/// port has no world and no picture, and the same ticks handed to it again make exactly the
/// world a fresh renderer makes — born again, not carried on.
#[test]
fn a_forgotten_world_is_born_again() {
    let mut renderer = renderer();
    let mut passes = birth(819, 21);
    passes.extend(steps(8, 600));
    let sim = world(64, 819, 0.05, drawn(passes));
    step_world(&mut renderer, world(64, 819, 0.05, drawn(steps(5, 900))));
    renderer.forget_project();
    assert!(renderer.read_simulation(port()).is_none());
    assert!(renderer.texture_of(port().node).is_none());
    assert!(!renderer.publish().sources.contains_key(&port()));

    let reborn = step_world(&mut renderer, sim.clone());
    let fresh = step_world(&mut self::renderer(), sim);
    assert!(reborn.agents == fresh.agents, "the agents were carried on");
    assert!(
        reborn.floats("field") == fresh.floats("field"),
        "the field was carried on"
    );
    assert_eq!(
        reborn.bytes("picture"),
        fresh.bytes("picture"),
        "and so was the picture"
    );
}

/// A world is dropped with the job that named it: a tick without it frees it.
#[test]
fn a_world_no_job_names_is_let_go() {
    let mut renderer = renderer();
    step_world(&mut renderer, world(16, 16, 0.05, birth(16, 1)));
    assert!(renderer.texture_of(port().node).is_some());
    renderer.draw(&tick(0.0, Vec::new()));
    assert!(renderer.read_simulation(port()).is_none());
    assert!(!renderer.publish().sources.contains_key(&port()));
}

// ------------------------------------------------------------------------------- the fluid

use supersilvia::compile::{self, wgsl};
use supersilvia::graph::Graph;
use supersilvia::nodes::fluid::{self, Fluid, Reading};
use supersilvia::render::InletJob;

/// A dye disc of radius 0.1 of the frame's height, red, its center the pass's argument across
/// and halfway up.
static DISC: Kernel = Kernel {
    name: "disc",
    over: Domain::Cells,
    layer: "dye",
    wgsl_common: fluid::COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let aspect = f32(u.u_size) / f32(u.u_height);
    let d = (fluid_st(c) - vec2f(u.u_arg, 0.5)) * vec2f(aspect, 1.0);
    let a = select(0.0, 1.0, length(d) < 0.1);
    textureStore(dye_next, c, vec4f(a, 0.0, 0.0, a));
}
",
    flips: &["dye"],
};

/// A jet along X, the pass's argument at its fastest, a Gaussian half the frame's height
/// across centered where [`DISC`] is at 0.8.
static JET: Kernel = Kernel {
    name: "jet",
    over: Domain::Cells,
    layer: "motion",
    wgsl_common: fluid::COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let aspect = f32(u.u_size) / f32(u.u_height);
    let p = (fluid_st(c) - vec2f(0.8, 0.5)) * vec2f(2.0 * aspect, 2.0);
    textureStore(motion_next, c, vec4f(u.u_arg * exp(-dot(p, p) / 0.25), 0.0, 0.0, 1.0));
}
",
    flips: &["motion"],
};

/// The motion bursting outward from the middle: a Gaussian ring, the pass's argument at its
/// fastest.
static BURST: Kernel = Kernel {
    name: "burst",
    over: Domain::Cells,
    layer: "motion",
    wgsl_common: fluid::COMMON_WGSL,
    wgsl: "
fn run_cell(c: vec2i) {
    let aspect = f32(u.u_size) / f32(u.u_height);
    let p = (fluid_st(c) - 0.5) * vec2f(2.0 * aspect, 2.0);
    let v = u.u_arg * p / 0.2 * exp(-dot(p, p) / 0.04);
    textureStore(motion_next, c, vec4f(v, 0.0, 1.0));
}
",
    flips: &["motion"],
};

/// A small fluid: the node's tick with no time in it, its passes replaced by `passes`.
fn water(reading: Reading, passes: Vec<Pass>) -> Simulation {
    let mut sim = Fluid::new().plan(&Reading { dt: 0.0, ..reading });
    sim.passes = passes;
    sim
}

/// A 72 grid with 512 of dye, every fade and the swirl off.
fn still_water() -> Reading {
    Reading {
        grid: 72,
        detail: 512,
        swirl: 0.0,
        dye_fade: 0.0,
        motion_fade: 0.0,
        ..Reading::default()
    }
}

/// A graph holding one Fluid, and its id.
fn fluid_graph() -> (Graph, NodeId) {
    let mut g = Graph::new();
    let id = supersilvia::nodes::add_to_graph(&mut g, "fluid", emath::Pos2::ZERO).expect("fluid");
    (g, id)
}

/// The Fluid's inlets as the plan compiles them, their uniforms resolved as the synth would.
fn inlets_of(g: &Graph, id: NodeId) -> Vec<InletJob> {
    inlets_drawn(g, id, false)
}

/// [`inlets_of`], each drawn as one texel where `constant`.
fn inlets_drawn(g: &Graph, id: NodeId, constant: bool) -> Vec<InletJob> {
    fluid::INLETS
        .iter()
        .map(|inlet| {
            let shader = wgsl::build_inlet(g, id, inlet);
            assert!(shader.diagnostics.is_empty(), "{:?}", shader.diagnostics);
            InletJob {
                name: inlet.name,
                source: compile::source_hash(&shader.body),
                uniforms: gpu::resolved(g, &shader),
                shader: Arc::new(shader),
                constant,
            }
        })
        .collect()
}

fn water_job(id: NodeId, sim: Simulation, inlets: Vec<InletJob>) -> SimJob {
    SimJob {
        port: PortRef::new(id, "dye"),
        sim,
        sampling: Vec::new(),
        inlets,
    }
}

/// Draw one tick of the fluid alone and go on drawing it with nothing new until it has run.
fn step_water(renderer: &mut Renderer, g: &Graph, id: NodeId, sim: Simulation) -> SimReadback {
    step_water_drawn(renderer, g, id, sim, false)
}

/// [`step_water`], its inlets each drawn as one texel where `constant`.
fn step_water_drawn(
    renderer: &mut Renderer,
    g: &Graph,
    id: NodeId,
    sim: Simulation,
    constant: bool,
) -> SimReadback {
    let rest = Simulation {
        passes: Vec::new(),
        ..sim.clone()
    };
    renderer.draw(&FrameJob {
        sims: vec![water_job(id, sim, inlets_drawn(g, id, constant))],
        ..FrameJob::default()
    });
    settle_at(renderer, PortRef::new(id, "dye"), &|| FrameJob {
        sims: vec![water_job(id, rest.clone(), inlets_drawn(g, id, constant))],
        ..FrameJob::default()
    })
}

/// The root mean square of the divergence `scratch` holds, inside a border of `margin` cells.
fn divergence(read: &SimReadback, margin: usize) -> f64 {
    let (w, h) = read.size("scratch");
    let (w, h) = (w as usize, h as usize);
    let texels = read.halves("scratch");
    let mut sum = 0.0;
    let mut n = 0.0;
    for y in margin..h - margin {
        for x in margin..w - margin {
            sum += f64::from(texels[y * w + x][1]).powi(2);
            n += 1.0;
        }
    }
    (sum / n).sqrt()
}

/// **The projection takes the divergence out.** A burst flowing outward from the middle is
/// as divergent as motion gets; ten projections of the default Accuracy — what ten steps
/// with no carrying would run — leave under a fifth of it.
#[test]
fn a_projection_leaves_little_divergence() {
    let (g, id) = fluid_graph();
    let mut renderer = renderer();
    let before = step_water(
        &mut renderer,
        &g,
        id,
        water(
            still_water(),
            vec![
                Pass::of(&fluid::STILL),
                Pass::of(&fluid::CLEAN),
                Pass::of(&BURST).with_arg(3.0),
                Pass::of(&fluid::DIVERGE),
            ],
        ),
    );
    let mut passes = Vec::new();
    for _ in 0..10 {
        passes.push(Pass::of(&fluid::DIVERGE));
        for _ in 0..20 {
            passes.push(Pass::of(&fluid::JACOBI).with_arg(1.0));
        }
        passes.push(Pass::of(&fluid::GRADIENT));
    }
    passes.push(Pass::of(&fluid::DIVERGE));
    let after = step_water(&mut renderer, &g, id, water(still_water(), passes));
    let (was, is) = (divergence(&before, 2), divergence(&after, 2));
    eprintln!("divergence {was} before, {is} after");
    assert!(was > 0.01, "the burst diverges: {was}");
    assert!(is < 0.2 * was, "{is} left of {was}");
    assert_eq!(renderer.errors.get(&id), None);
}

/// Total dye density, and the part of it in the columns left of `across` of the way over.
fn dye_left_of(read: &SimReadback, across: f64) -> (f64, f64) {
    let (w, _) = read.size("dye");
    let mut total = 0.0;
    let mut left = 0.0;
    for (i, t) in read.halves("dye").iter().enumerate() {
        let a = f64::from(t[3]);
        total += a;
        if ((i % w as usize) as f64) < across * f64::from(w) {
            left += a;
        }
    }
    (total, left)
}

/// A disc of dye near the right edge after a jet blowing it right, a second on.
fn blown(wrap: bool) -> (SimReadback, SimReadback) {
    let (g, id) = fluid_graph();
    let mut renderer = renderer();
    let reading = Reading {
        wrap,
        ..still_water()
    };
    let start = step_water(
        &mut renderer,
        &g,
        id,
        water(
            reading,
            vec![
                Pass::of(&fluid::STILL),
                Pass::of(&fluid::CLEAN),
                Pass::of(&DISC).with_arg(0.8),
            ],
        ),
    );
    let mut fluid = Fluid::new();
    fluid.plan(&Reading { dt: 0.0, ..reading });
    let mut end = start.clone();
    for tick in 0..10 {
        let mut sim = fluid.plan(&Reading { dt: 0.1, ..reading });
        // A jet, once, before the first step.
        if tick == 0 {
            sim.passes.insert(0, Pass::of(&JET).with_arg(3.0));
        }
        end = step_water(&mut renderer, &g, id, sim);
    }
    assert_eq!(renderer.errors.get(&id), None);
    (start, end)
}

/// **A wall holds the dye in.** Blown against the right wall by a jet of 3 units a second, a
/// disc a fifth of the frame from it stays in the frame a second on, nearly all of it — what
/// the carrying smears away at the wall is the rest — and none of it comes round to the left.
#[test]
fn a_wall_holds_the_dye_in() {
    let (start, end) = blown(false);
    let (was, _) = dye_left_of(&start, 0.4);
    let (is, left) = dye_left_of(&end, 0.4);
    eprintln!("dye {was} then {is}, {left} on the left");
    assert!(was > 100.0, "a disc to blow: {was}");
    assert!(is > 0.85 * was, "{is} of {was} is left in the frame");
    assert!(left < 0.01 * is, "{left} came round to the left");
}

/// **Wrap tiles.** The same jet with the edges wrapping carries the disc off the right and in
/// on the left, and keeps nearly all of it.
#[test]
fn wrap_carries_the_dye_round() {
    let (start, end) = blown(true);
    let (was, _) = dye_left_of(&start, 0.4);
    let (is, left) = dye_left_of(&end, 0.4);
    eprintln!("dye {was} then {is}, {left} on the left");
    assert!(is > 0.9 * was, "{is} of {was} is kept");
    assert!(
        left > 0.3 * is,
        "only {left} of {is} came round to the left"
    );
}

/// A burst and a disc, stepped by the node's own plan through an uneven run of `dt`s.
fn churned() -> SimReadback {
    churned_on(&mut renderer()).0
}

/// [`churned`] on `renderer`, and its node.
fn churned_on(renderer: &mut Renderer) -> (SimReadback, NodeId) {
    churned_with(renderer, 0.0, false)
}

/// [`churned_on`] with a wind of `wind` on Push X's knob, its inlets each drawn as one texel
/// where `constant`.
fn churned_with(renderer: &mut Renderer, wind: f32, constant: bool) -> (SimReadback, NodeId) {
    let (mut g, id) = fluid_graph();
    g.get_mut(id)
        .expect("the fluid")
        .controls
        .insert("pushx", ControlValue::Float(wind));
    let reading = Reading {
        grid: 72,
        detail: 512,
        ..Reading::default()
    };
    let mut fluid = Fluid::new();
    let mut first = fluid.plan(&Reading { dt: 0.0, ..reading });
    first.passes.extend([
        Pass::of(&DISC).with_arg(0.5),
        Pass::of(&BURST).with_arg(3.0),
    ]);
    let mut read = step_water_drawn(renderer, &g, id, first, constant);
    for dt in [0.016, 0.017, 0.1, 0.0, 0.004, 0.033, 0.0167, 0.05] {
        let sim = fluid.plan(&Reading { dt, ..reading });
        read = step_water_drawn(renderer, &g, id, sim, constant);
    }
    (read, id)
}

/// **An inlet nothing is cabled into is one texel.** A wind on Push X's knob, with nothing
/// cabled, is the same at every point, so the inlet drawn as one texel makes the same fluid to
/// the bit as one drawn at the grid's size — and the wind moved it.
#[test]
fn an_inlet_with_nothing_cabled_is_one_texel_and_the_same_fluid() {
    let (whole, _) = churned_with(&mut renderer(), 0.5, false);
    let (texel, _) = churned_with(&mut renderer(), 0.5, true);
    let (still, _) = churned_with(&mut renderer(), 0.0, true);
    assert_eq!(
        texel.bytes("motion"),
        whole.bytes("motion"),
        "the motion differs"
    );
    assert_eq!(texel.bytes("dye"), whole.bytes("dye"), "the dye differs");
    assert_ne!(
        texel.bytes("motion"),
        still.bytes("motion"),
        "the wind did nothing"
    );
}

/// **A fluid timed pass by pass is the same fluid.** With every pass timed on its own — each
/// dispatch in a compute pass of its own — the world holds the same dye and motion to the bit
/// as untimed, and every kernel a step runs and both inlets have a time.
#[test]
fn a_fluid_timed_pass_by_pass_is_the_same_fluid() {
    let untimed = churned();
    let mut timed_renderer = renderer();
    timed_renderer.profile_passes(true);
    let (timed, id) = churned_on(&mut timed_renderer);
    assert_eq!(timed.bytes("dye"), untimed.bytes("dye"), "the dye differs");
    assert_eq!(timed.bytes("motion"), untimed.bytes("motion"));
    if !timed_renderer
        .gpu()
        .device()
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY)
    {
        return;
    }
    // Draws with nothing in them, until the ranges in flight have landed.
    let deadline = Instant::now() + LINK_WAIT;
    let wanted = [
        "curl",
        "force",
        "diverge",
        "jacobi",
        "gradient",
        "carry motion",
        "carry dye",
        "inlet push",
        "inlet dye",
    ];
    loop {
        timed_renderer.draw(&FrameJob::default());
        let times = timed_renderer.pass_times().expect("a pass timer");
        let timed_ones: Vec<&str> = times
            .totals
            .iter()
            .filter(|(label, (ms, count))| label.node == Some(id) && *count > 0 && *ms >= 0.0)
            .map(|(label, _)| label.what.as_str())
            .collect();
        if wanted.iter().all(|w| timed_ones.contains(w)) {
            break;
        }
        assert!(Instant::now() < deadline, "timed only {timed_ones:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// **The same clock makes the same fluid.** Two renderers, each on a device of its own, handed
/// the same ticks of the same pushes hold the same dye and the same motion to the last bit.
#[test]
fn a_fluid_is_the_same_twice_for_one_clock() {
    let (first, second) = (churned(), churned());
    assert!(
        first.halves("dye").iter().any(|t| t[3] > 0.0),
        "there is dye"
    );
    assert!(
        first.halves("motion").iter().any(|t| t[0] != 0.0),
        "and it moved"
    );
    assert_eq!(first.bytes("dye"), second.bytes("dye"), "the dye differs");
    assert_eq!(
        first.bytes("motion"),
        second.bytes("motion"),
        "the motion differs"
    );
}

/// **A layer survives a new size and a render's park.** The dye of a disc, its Detail raised,
/// is the same disc scaled — its mean density within a few hundredths — on the tick the size
/// changed; and a world parked for a render comes back to the bit.
#[test]
fn a_layer_survives_a_new_size_and_a_park() {
    let (g, id) = fluid_graph();
    let mut renderer = renderer();
    let small = still_water();
    let before = step_water(
        &mut renderer,
        &g,
        id,
        water(
            small,
            vec![
                Pass::of(&fluid::STILL),
                Pass::of(&fluid::CLEAN),
                Pass::of(&DISC).with_arg(0.5),
            ],
        ),
    );
    let bigger = Reading {
        detail: 720,
        ..small
    };
    let after = step_water(&mut renderer, &g, id, water(bigger, Vec::new()));
    assert_eq!(after.size("dye"), (1280, 720));
    let mean = |r: &SimReadback| {
        let (total, _) = dye_left_of(r, 1.0);
        let (w, h) = r.size("dye");
        total / f64::from(w * h)
    };
    let (was, is) = (mean(&before), mean(&after));
    assert!(
        was > 0.01 && (is - was).abs() < 0.03 * was,
        "{was} became {is}"
    );

    renderer.park_live();
    assert!(renderer.read_simulation(PortRef::new(id, "dye")).is_none());
    renderer.draw(&FrameJob::default());
    renderer.restore_live();
    let back = renderer
        .read_simulation(PortRef::new(id, "dye"))
        .expect("the world is back");
    assert_eq!(back.bytes("dye"), after.bytes("dye"));
}

/// **An inlet reads this tick's frame of an Output cabled in.** An Output drawing a color is
/// cabled into the Fluid's Dye through its `frame`: on the tick the color turns from green to
/// red, the step that tick runs adds red and no green, so the inlet was drawn after the Output
/// and before the world stepped.
#[test]
fn an_inlet_reads_the_frame_an_output_drew_this_tick() {
    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let (mut g, id) = fluid_graph();
    let color = supersilvia::nodes::add_to_graph(&mut g, "color", emath::Pos2::ZERO).unwrap();
    let out = supersilvia::nodes::add_to_graph(&mut g, "output", emath::Pos2::ZERO).unwrap();
    let key = g.get(color).unwrap().outputs[0].key;
    g.connect(PortRef::new(color, key), PortRef::new(out, "input"))
        .unwrap();
    g.connect(PortRef::new(out, "frame"), PortRef::new(id, "dyeIn"))
        .unwrap();
    let shader = Arc::new(wgsl::build(&g, out).expect("connected"));
    // The color node's one color, as its tick would publish it this tick.
    let painted = |rgba: [f32; 4]| -> Vec<(Arc<str>, UniformValue)> {
        shader
            .uniforms
            .iter()
            .filter(|(_, p)| p.ty() == compile::UniformType::Vec4)
            .map(|(name, _)| (Arc::clone(name), UniformValue::Vec4(rgba)))
            .collect()
    };
    assert_eq!(painted([0.0; 4]).len(), 1, "one color to paint");
    assert!(
        inlets_of(&g, id)[1]
            .uniforms
            .iter()
            .any(|(_, v)| *v == UniformValue::NodeTexture(PortRef::new(out, "frame"))),
        "the dye inlet samples the Output's frame"
    );
    let size = (64, 36);
    // Born with a step in it, so every kernel has linked before the tick that matters, and
    // cleaned after it.
    let mut born = Fluid::new().plan(&Reading {
        dt: 1.0 / 60.0,
        ..still_water()
    });
    born.passes.push(Pass::of(&fluid::CLEAN));
    let rest = Simulation {
        passes: Vec::new(),
        ..born.clone()
    };
    let green = [0.0, 1.0, 0.0, 1.0];
    let frame = |send: bool, rgba, sim: &Simulation| FrameJob {
        outputs: vec![job(
            out,
            size,
            &shader,
            send,
            OutputMode::Draw,
            painted(rgba),
        )],
        sims: vec![water_job(id, sim.clone(), inlets_of(&g, id))],
        ..FrameJob::default()
    };
    renderer.draw(&frame(true, green, &born));
    let deadline = Instant::now() + LINK_WAIT;
    while renderer.awaiting_shader(out) || renderer.is_linking(out) {
        assert!(Instant::now() < deadline, "the Output never linked");
        renderer.draw(&frame(false, green, &rest));
    }
    settle_at(&mut renderer, PortRef::new(id, "dye"), &|| {
        frame(false, green, &rest)
    });

    // One step, on the tick the Output turns red.
    let mut fluid = Fluid::new();
    fluid.plan(&Reading {
        dt: 0.0,
        ..still_water()
    });
    let step = fluid.plan(&Reading {
        dt: 1.0 / 60.0,
        ..still_water()
    });
    let carries = step
        .passes
        .iter()
        .filter(|p| std::ptr::eq(p.kernel, &raw const fluid::CARRY_DYE))
        .count();
    assert_eq!(carries, 1, "one step");
    renderer.draw(&frame(false, [1.0, 0.0, 0.0, 1.0], &step));
    drain(&gpu);
    let read = renderer.read_simulation(PortRef::new(id, "dye")).unwrap();
    assert_eq!(read.queued, 0, "the step ran on the tick it was handed");
    let (w, h) = read.size("dye");
    let mid = read.halves("dye")[(h / 2 * w + w / 2) as usize];
    let dt = 1.0 / 60.0;
    assert!(
        (mid[0] - dt).abs() < 1e-4,
        "red {} where {dt} was added",
        mid[0]
    );
    assert!(mid[1].abs() < 1e-6, "green {}: last tick's frame", mid[1]);
    assert_eq!(renderer.errors.get(&id), None);
}

/// The mean of the motion over the grid, across.
fn drift(read: &SimReadback) -> f64 {
    let texels = read.halves("motion");
    texels.iter().map(|t| f64::from(t[0])).sum::<f64>() / texels.len() as f64
}

/// **A push held for one tick is added whole, once.** A wind of `1 / dt` on Push X for a single
/// tick, wrapping round with no swirl and no fade, leaves the fluid moving at one unit a second,
/// whatever the tick's length and wherever the tick falls among the steps.
#[test]
fn a_push_of_one_tick_moves_the_fluid_by_all_of_it() {
    let reading = Reading {
        wrap: true,
        ..still_water()
    };
    let mut renderer = renderer();
    for hz in [24.0f32, 100.0, 144.0] {
        for phase in 0..3 {
            renderer.forget_project();
            let (mut g, id) = fluid_graph();
            let mut wind = |across: f32| {
                g.get_mut(id)
                    .expect("the fluid")
                    .controls
                    .insert("pushx", ControlValue::Float(across));
                g.clone()
            };
            let (calm, blowing) = (wind(0.0), wind(hz));
            let mut fluid = Fluid::new();
            let mut tick = |g: &Graph| {
                let sim = fluid.plan(&Reading {
                    dt: 1.0 / hz,
                    ..reading
                });
                step_water(&mut renderer, g, id, sim)
            };
            for _ in 0..phase {
                tick(&calm);
            }
            tick(&blowing);
            let moved = drift(&tick(&calm));
            assert!(
                (moved - 1.0).abs() < 0.01,
                "{moved} at {hz} Hz, phase {phase}"
            );
        }
    }
}

/// One on the sixteenth word of the state for every tick run, and one on the fifteenth for a
/// tick's kept pass.
static TICKED: Kernel = Kernel {
    name: "ticked",
    over: Domain::Once,
    layer: "motion",
    wgsl_common: "",
    wgsl: "fn run_once() { atomicAdd(&state[15], 1u); }",
    flips: &[],
};
static MADE: Kernel = Kernel {
    name: "made",
    over: Domain::Once,
    layer: "motion",
    wgsl_common: "",
    wgsl: "fn run_once() { atomicAdd(&state[14], 1u); }",
    flips: &[],
};

/// Fifty ticks of a world whose inlets are not there to step on, and then their inlets: how
/// many ran whole, and how many kept passes did.
fn backlog(rendering: bool) -> (u32, u32) {
    let (g, id) = fluid_graph();
    let mut renderer = renderer();
    if rendering {
        renderer.park_live();
    }
    let sim = water(
        still_water(),
        vec![Pass::of(&MADE).keep(), Pass::of(&TICKED)],
    );
    linked(&mut renderer, &sim);
    for _ in 0..50 {
        renderer.draw(&FrameJob {
            sims: vec![water_job(id, sim.clone(), Vec::new())],
            ..FrameJob::default()
        });
    }
    let rest = Simulation {
        passes: Vec::new(),
        ..sim
    };
    let read = settle_at(&mut renderer, PortRef::new(id, "dye"), &|| FrameJob {
        sims: vec![water_job(id, rest.clone(), inlets_of(&g, id))],
        ..FrameJob::default()
    });
    assert_eq!(renderer.errors.get(&id), None);
    (read.state[15], read.state[14])
}

/// **A live world's backlog is a few ticks.** Fifty ticks waiting for an inlet's program run
/// as the newest four when it lands, rather than all in one draw, and every pass that made the
/// world still runs; a render runs all fifty.
#[test]
fn a_live_worlds_backlog_is_a_few_ticks() {
    assert_eq!(backlog(false), (4, 50), "live");
    assert_eq!(backlog(true), (50, 50), "a render");
}

/// **An inlet that fails to link is its node's status line**, on every draw, while the world
/// steps on reading black there.
#[test]
fn an_inlet_that_fails_to_link_is_its_nodes_error() {
    let (g, id) = fluid_graph();
    let mut renderer = renderer();
    let broken = || {
        let mut inlets = inlets_of(&g, id);
        let mut shader = (*inlets[0].shader).clone();
        shader.body.push_str("\nthis is not wgsl");
        inlets[0].source = compile::source_hash(&shader.body);
        inlets[0].shader = Arc::new(shader);
        inlets
    };
    let mut fluid = Fluid::new();
    let mut tick = |renderer: &mut Renderer| {
        let sim = fluid.plan(&Reading {
            dt: 1.0 / 60.0,
            ..still_water()
        });
        renderer.draw(&FrameJob {
            sims: vec![water_job(id, sim, broken())],
            ..FrameJob::default()
        });
    };
    let deadline = Instant::now() + LINK_WAIT;
    loop {
        tick(&mut renderer);
        let read = renderer.read_simulation(PortRef::new(id, "dye")).unwrap();
        if read.queued == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "the world never stepped");
        std::thread::sleep(Duration::from_millis(1));
    }
    for draw in 0..10 {
        tick(&mut renderer);
        assert!(
            renderer.errors.contains_key(&id),
            "nothing said on draw {draw}"
        );
    }
}

/// **A world reads another as it stood when the tick began.** A first Fluid full of dye is
/// cleaned in the tick a second Fluid's Dye reads it, by one pass or by two: either way the
/// second takes the dye the first held before.
#[test]
fn a_world_reads_another_as_the_tick_found_it() {
    /// The whole layer full.
    static FULL: Kernel = Kernel {
        name: "full",
        over: Domain::Cells,
        layer: "dye",
        wgsl_common: "",
        wgsl: "fn run_cell(c: vec2i) { textureStore(dye_next, c, vec4f(1.0)); }",
        flips: &["dye"],
    };
    let taken = |cleans: usize| {
        let (mut g, first) = fluid_graph();
        let second = supersilvia::nodes::add_to_graph(&mut g, "fluid", emath::Pos2::ZERO).unwrap();
        g.connect(PortRef::new(first, "dye"), PortRef::new(second, "dyeIn"))
            .unwrap();
        let mut renderer = renderer();
        let mut fluid = Fluid::new();
        let birth = fluid.plan(&Reading {
            dt: 0.0,
            ..still_water()
        });
        let step = fluid.plan(&Reading {
            dt: 1.0 / 60.0,
            ..still_water()
        });
        linked(&mut renderer, &step);
        let job = |a: Simulation, b: Simulation| FrameJob {
            sims: vec![
                water_job(first, a, inlets_of(&g, first)),
                water_job(second, b, inlets_of(&g, second)),
            ],
            ..FrameJob::default()
        };
        let rest = water(still_water(), Vec::new());
        renderer.draw(&job(
            water(still_water(), vec![Pass::of(&FULL)]),
            birth.clone(),
        ));
        for id in [first, second] {
            settle_at(&mut renderer, PortRef::new(id, "dye"), &|| {
                job(rest.clone(), rest.clone())
            });
        }
        renderer.draw(&job(
            water(still_water(), vec![Pass::of(&fluid::CLEAN); cleans]),
            step,
        ));
        let read = renderer
            .read_simulation(PortRef::new(second, "dye"))
            .unwrap();
        assert_eq!(read.queued, 0, "the step ran on its own tick");
        let (w, h) = read.size("dye");
        read.halves("dye")[(h / 2 * w + w / 2) as usize][3]
    };
    let (one, two) = (taken(1), taken(2));
    assert!((one - 1.0 / 60.0).abs() < 1e-4, "after one pass: {one}");
    assert!((two - 1.0 / 60.0).abs() < 1e-4, "after two passes: {two}");
}

/// **A Fluid's Dye fed back into its own Dye compiles and runs.** The cable is legal — the
/// output is last tick's picture — the inlet samples the world's own dye, and a second of
/// steps leaves a finite, nonzero dye with no error.
#[test]
fn a_fluid_fed_its_own_dye_runs() {
    let (mut g, id) = fluid_graph();
    let gamma = supersilvia::nodes::add_to_graph(&mut g, "gamma", emath::Pos2::ZERO).unwrap();
    g.connect(PortRef::new(id, "dye"), PortRef::new(gamma, "input"))
        .unwrap();
    g.connect(PortRef::new(gamma, "output"), PortRef::new(id, "dyeIn"))
        .expect("a loop through a simulation's output is feedback, and legal");
    assert!(
        inlets_of(&g, id)[1]
            .uniforms
            .iter()
            .any(|(_, v)| *v == UniformValue::NodeTexture(PortRef::new(id, "dye"))),
        "the dye inlet samples the world's own dye"
    );
    let mut renderer = renderer();
    let reading = Reading {
        grid: 72,
        detail: 512,
        ..Reading::default()
    };
    let mut fluid = Fluid::new();
    let mut first = fluid.plan(&Reading { dt: 0.0, ..reading });
    first.passes.push(Pass::of(&DISC).with_arg(0.5));
    let mut read = step_water(&mut renderer, &g, id, first);
    for _ in 0..10 {
        read = step_water(
            &mut renderer,
            &g,
            id,
            fluid.plan(&Reading { dt: 0.1, ..reading }),
        );
    }
    assert_eq!(renderer.errors.get(&id), None);
    let dye = read.halves("dye");
    assert!(dye.iter().all(|t| t.iter().all(|c| c.is_finite())));
    assert!(dye.iter().any(|t| t[3] > 0.0));
}

/// **Stroke's capsule joins two positions, and its push carries the velocity.** A point that
/// went from (-0.5, 0) to (0.5, 0) this tick at 3 units a second draws a line the whole way
/// between them, Plume's Gaussian of the radius across it, and pushes along it at the stirring
/// rate times its speed and not across it.
#[test]
fn a_strokes_capsule_joins_its_positions_and_pushes_along() {
    use supersilvia::nodes::stroke;

    let gpu = gpu::gpu();
    let mut renderer = Renderer::new(gpu.clone()).expect("renderer");
    let mut g = Graph::new();
    let s = supersilvia::nodes::add_to_graph(&mut g, "stroke", emath::Pos2::ZERO).unwrap();
    let rgba = supersilvia::nodes::add_to_graph(&mut g, "rgba", emath::Pos2::ZERO).unwrap();
    let out = supersilvia::nodes::add_to_graph(&mut g, "output", emath::Pos2::ZERO).unwrap();
    for (from, to) in [("shape", "r"), ("pushx", "g"), ("pushy", "b")] {
        g.connect(PortRef::new(s, from), PortRef::new(rgba, to))
            .unwrap();
    }
    g.connect(PortRef::new(rgba, "output"), PortRef::new(out, "input"))
        .unwrap();
    let shader = Arc::new(wgsl::build(&g, out).expect("connected"));
    assert!(shader.diagnostics.is_empty(), "{:?}", shader.diagnostics);
    let segments: Vec<f32> = vec![-0.5, 0.0, 0.5, 0.0, 3.0, 0.0, 0.0, 0.0];
    let values: Vec<_> = gpu::resolved(&g, &shader)
        .into_iter()
        .map(|(name, v)| match v {
            UniformValue::List(_) => (name, UniformValue::List(segments.clone())),
            other => (name, other),
        })
        .collect();
    let size = (160, 90);
    let outputs = |send: bool, mode| vec![job(out, size, &shader, send, mode, values.clone())];
    gpu::link_all(&mut renderer, &outputs);
    renderer.draw(&tick(0.0, outputs(false, OutputMode::Draw)));
    drain(&gpu);
    let (w, h, bytes) = renderer.read_output(out).expect("drawn");
    let texels: Vec<[f32; 4]> = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|t| std::array::from_fn(|i| gpu::half(u16::from_le_bytes([t[2 * i], t[2 * i + 1]]))))
        .collect();
    // The texel under a point of the frame, rows bottom first. The rgba node premultiplied
    // its numbers by an alpha of one, so they are as the stroke made them.
    let at = |x: f32, y: f32| {
        let aspect = w as f32 / h as f32;
        let px = (((x / aspect) * 0.5 + 0.5) * w as f32) as usize;
        let py = ((y * 0.5 + 0.5) * h as f32) as usize;
        texels[py.min(h as usize - 1) * w as usize + px.min(w as usize - 1)]
    };
    let r = 0.125f32;
    for x in [-0.45f32, -0.2, 0.0, 0.3, 0.45] {
        let t = at(x, 0.0);
        assert!(t[0] > 0.9, "the line is whole at {x}: {}", t[0]);
        let along = stroke::STIR * 3.0 * t[0];
        assert!(
            (t[1] - along).abs() < 0.02 * along,
            "it pushes along at {x}: {} for {along}",
            t[1]
        );
        assert!(t[2].abs() < 1e-3, "and not across: {}", t[2]);
    }
    let off = at(0.0, 0.5);
    assert!(
        off[0] < (-(0.5f32 / r).powi(2)).exp() + 0.01,
        "far from it: {}",
        off[0]
    );
    assert!(at(0.9, 0.0)[0] < 0.05, "past its end");
}

// ------------------------------------------------------------------------------- motion

use supersilvia::graph::ControlValue;
use supersilvia::nodes::motion::{self, Motion};

/// A Motion fed by a Linear Gradient, a ramp of brightness 1 across a unit of X that a test
/// slides by its Center, and the shaders of the Motion's inlet built once.
struct Ramp {
    g: Graph,
    id: NodeId,
    gradient: NodeId,
    inlets: Vec<(compile::Shader, u64)>,
}

impl Ramp {
    fn new() -> Self {
        let mut g = Graph::new();
        let id = supersilvia::nodes::add_to_graph(&mut g, "motion", emath::Pos2::ZERO).unwrap();
        let ramp =
            supersilvia::nodes::add_to_graph(&mut g, "lineargradient", emath::Pos2::ZERO).unwrap();
        g.connect(PortRef::new(ramp, "output"), PortRef::new(id, "picture"))
            .unwrap();
        for (key, v) in [("angle", 0.0), ("frequency", 1.0), ("center", -0.9)] {
            g.get_mut(ramp)
                .unwrap()
                .controls
                .insert(key, ControlValue::Float(v));
        }
        let inlets = motion::INLETS
            .iter()
            .map(|inlet| {
                let shader = wgsl::build_inlet(&g, id, inlet);
                assert!(shader.diagnostics.is_empty(), "{:?}", shader.diagnostics);
                let source = compile::source_hash(&shader.body);
                (shader, source)
            })
            .collect();
        Self {
            g,
            id,
            gradient: ramp,
            inlets,
        }
    }

    /// The ramp's left end, in worldspace.
    fn slide_to(&mut self, x: f32) {
        self.g
            .get_mut(self.gradient)
            .unwrap()
            .controls
            .insert("center", ControlValue::Float(x));
    }

    fn job(&self, sim: Simulation) -> SimJob {
        SimJob {
            port: PortRef::new(self.id, "amount"),
            sim,
            sampling: Vec::new(),
            inlets: self
                .inlets
                .iter()
                .zip(motion::INLETS.iter())
                .map(|((shader, source), inlet)| InletJob {
                    name: inlet.name,
                    source: *source,
                    uniforms: gpu::resolved(&self.g, shader),
                    shader: Arc::new(shader.clone()),
                    constant: false,
                })
                .collect(),
        }
    }

    /// Draw one tick of the Motion and go on drawing it with nothing new until it has run.
    fn step(&self, renderer: &mut Renderer, sim: Simulation) -> SimReadback {
        let rest = Simulation {
            passes: Vec::new(),
            ..sim.clone()
        };
        renderer.draw(&FrameJob {
            sims: vec![self.job(sim)],
            ..FrameJob::default()
        });
        settle_at(renderer, PortRef::new(self.id, "amount"), &|| FrameJob {
            sims: vec![self.job(rest.clone())],
            ..FrameJob::default()
        })
    }

    /// `ticks` ticks of a hundredth of a second with the ramp sliding right at `speed` units a
    /// second, the Motion read as `reading` says, and the world after the last.
    fn run(
        &mut self,
        renderer: &mut Renderer,
        reading: motion::Reading,
        speed: f32,
        ticks: u32,
    ) -> SimReadback {
        let mut motion = Motion::default();
        let mut x = -0.9;
        let mut read = self.step(renderer, motion.plan(&reading));
        for _ in 0..ticks {
            x += speed * reading.dt;
            self.slide_to(x);
            read = self.step(renderer, motion.plan(&reading));
        }
        read
    }
}

/// The flow layer's texel at a point of the frame's middle row, `(flow x, flow y, amount)`.
fn flow_at(read: &SimReadback, x: f32) -> (f32, f32, f32) {
    let (w, h) = read.size("flow");
    let aspect = w as f32 / h as f32;
    let col = (((x / aspect) * 0.5 + 0.5) * w as f32) as usize;
    let t = read.halves("flow")[(h / 2) as usize * w as usize + col];
    (t[0], t[1], t[2])
}

/// **A still picture reads as none.** The ramp held for a second: Amount and both flows are
/// zero everywhere.
#[test]
fn motion_of_a_still_picture_is_zero() {
    let mut renderer = renderer();
    let mut ramp = Ramp::new();
    let read = ramp.run(&mut renderer, motion::Reading::default(), 0.0, 100);
    assert_eq!(renderer.errors.get(&ramp.id), None);
    let worst = read
        .halves("flow")
        .iter()
        .flat_map(|t| t[..3].iter().map(|c| c.abs()))
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-6, "{worst}");
}

/// **A ramp sliding right at a known speed reads that speed.** One unit a second, no
/// threshold: Flow X is positive and within a fifth of one across the middle of the ramp, Flow Y
/// is nothing, and Amount is the change a tick, a hundredth.
#[test]
fn motion_of_a_ramp_sliding_right_reads_its_speed() {
    let mut renderer = renderer();
    let mut ramp = Ramp::new();
    let reading = motion::Reading {
        cut: 0.0,
        ..motion::Reading::default()
    };
    let read = ramp.run(&mut renderer, reading, 1.0, 40);
    assert_eq!(renderer.errors.get(&ramp.id), None);
    // The ramp now runs from -0.5 to 0.5.
    for x in [-0.2f32, 0.0, 0.2] {
        let (fx, fy, amount) = flow_at(&read, x);
        assert!((fx - 1.0).abs() < 0.2, "Flow X {fx} at {x}");
        assert!(fy.abs() < 0.05, "Flow Y {fy} at {x}");
        assert!((amount - 0.01).abs() < 0.003, "Amount {amount} at {x}");
    }
    let (fx, _, _) = flow_at(&read, 1.5);
    assert!(
        fx.abs() < 1e-3,
        "nothing moves where the picture is flat: {fx}"
    );

    let mut back = Ramp::new();
    let read = back.run(&mut renderer, reading, -1.0, 20);
    let (fx, _, _) = flow_at(&read, -0.9);
    assert!(fx < -0.8, "the other way is negative: {fx}");
}

/// **Sensitivity scales it and Threshold silences what is under it.** The same slide at a
/// hundredth of brightness a tick: doubling the Sensitivity doubles the flow, a Threshold above
/// the change makes it none, and one under it leaves what is over.
#[test]
fn motion_sensitivity_scales_and_threshold_silences() {
    let mut renderer = renderer();
    let at = |gain: f32, cut: f32, renderer: &mut Renderer| {
        let reading = motion::Reading {
            gain,
            cut,
            ..motion::Reading::default()
        };
        let read = Ramp::new().run(renderer, reading, 1.0, 30);
        flow_at(&read, 0.0)
    };
    let one = at(1.0, 0.0, &mut renderer);
    let two = at(2.0, 0.0, &mut renderer);
    assert!(
        (two.0 / one.0 - 2.0).abs() < 0.05,
        "{} then {}",
        one.0,
        two.0
    );
    let silent = at(1.0, 0.03, &mut renderer);
    assert!(silent.0.abs() < 1e-6 && silent.2.abs() < 1e-6, "{silent:?}");
    let half = at(1.0, 0.005, &mut renderer);
    assert!(
        (half.2 - 0.005).abs() < 0.002,
        "what is over the threshold remains: {half:?}"
    );
}

/// **The same frames make the same fields to the last bit**, on two renderers.
#[test]
fn motion_is_the_same_twice_for_the_same_frames() {
    let run = || {
        let mut renderer = renderer();
        Ramp::new().run(&mut renderer, motion::Reading::default(), 1.5, 25)
    };
    let (a, b) = (run(), run());
    assert_eq!(a.halves("flow"), b.halves("flow"));
}

// ----------------------------------------------------------------------------- the datamosh

use supersilvia::nodes::datamosh::{self, Datamosh};

/// A Datamosh of a noise that a test pans over: far off in it is another shot.
struct Film {
    g: Graph,
    id: NodeId,
    pan: NodeId,
    inlet: (compile::Shader, u64),
    mosh: Datamosh,
    x: f32,
}

/// How far a frame pans, in cells of the picture, and how far that is.
const PAN: usize = 5;
const STEP: f32 = 2.0 * PAN as f32 / 368.0;
const FAR: f32 = 40.0;

impl Film {
    fn new() -> Self {
        let mut g = Graph::new();
        let mut add = |slug| {
            supersilvia::nodes::add_to_graph(&mut g, slug, emath::Pos2::ZERO).expect("a node")
        };
        let (id, pan, noise) = (add("datamosh"), add("translate"), add("worley"));
        for (from, to) in [
            ((noise, "color"), (pan, "input")),
            ((pan, "output"), (id, "input")),
        ] {
            g.connect(PortRef::new(from.0, from.1), PortRef::new(to.0, to.1))
                .unwrap();
        }
        let shader = wgsl::build_inlet(&g, id, &datamosh::INLETS[0]);
        assert!(shader.diagnostics.is_empty(), "{:?}", shader.diagnostics);
        let source = compile::source_hash(&shader.body);
        Self {
            g,
            id,
            pan,
            inlet: (shader, source),
            mosh: Datamosh::default(),
            x: 0.0,
        }
    }

    fn job(&self, sim: Simulation) -> FrameJob {
        FrameJob {
            sims: vec![SimJob {
                port: PortRef::new(self.id, "output"),
                sim,
                sampling: Vec::new(),
                inlets: vec![InletJob {
                    name: datamosh::INLETS[0].name,
                    source: self.inlet.1,
                    uniforms: gpu::resolved(&self.g, &self.inlet.0),
                    shader: Arc::new(self.inlet.0.clone()),
                    constant: false,
                }],
            }],
            ..FrameJob::default()
        }
    }

    /// A frame at `x`.
    fn frame(
        &mut self,
        renderer: &mut Renderer,
        x: f32,
        reading: datamosh::Reading,
    ) -> SimReadback {
        self.x = x;
        let pan = self.g.get_mut(self.pan).unwrap();
        pan.controls.insert("x", ControlValue::Float(x));
        let sim = self.mosh.plan(&reading);
        let rest = Simulation {
            passes: Vec::new(),
            ..sim.clone()
        };
        renderer.draw(&self.job(sim));
        settle_at(renderer, PortRef::new(self.id, "output"), &|| {
            self.job(rest.clone())
        })
    }

    /// `frames` more, each a [`STEP`] on.
    fn pan(
        &mut self,
        renderer: &mut Renderer,
        frames: usize,
        reading: datamosh::Reading,
    ) -> SimReadback {
        let mut last = None;
        for _ in 0..frames {
            last = Some(self.frame(renderer, self.x + STEP, reading));
        }
        last.expect("a frame")
    }
}

const SMALL: datamosh::Reading = datamosh::Reading {
    size: 360,
    block: 16,
    dt: 1.0 / 30.0,
    frames: 30.0,
    stretch: 1.0,
    residue: 1.0,
    breaks: false,
    glides: false,
    clean: false,
    shows: false,
};

/// How unlike two layers are away from their edges, where the second is read `by` cells to the left.
fn unlike(size: (u32, u32), a: &[[f32; 4]], b: &[[f32; 4]], by: usize) -> f32 {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let (mut sum, mut many) = (0.0, 0.0);
    for y in 64..h - 64 {
        for x in 96..w - 96 {
            let (a, b) = (a[y * w + x], b[y * w + x - by]);
            sum += (a[0] - b[0]).abs();
            many += 1.0;
        }
    }
    sum / many
}

/// **With nothing broken it is the picture**, to the last few bits, however long it moves.
#[test]
fn datamosh_of_an_unbroken_film_is_the_film() {
    let mut renderer = renderer();
    let mut film = Film::new();
    film.frame(&mut renderer, 0.0, SMALL);
    let read = film.pan(&mut renderer, 24, SMALL);
    assert_eq!(renderer.errors.get(&film.id), None);
    let (held, now) = (read.halves("held"), read.halves("prev"));
    let worst = held
        .iter()
        .zip(&now)
        .flat_map(|(a, b)| (0..4).map(|i| (a[i] - b[i]).abs()));
    assert!(worst.fold(0.0f32, f32::max) < 0.003);
    let moved = read.halves("vectors");
    let right = moved
        .iter()
        .filter(|v| v[2] == -(PAN as f32) && v[3] == 0.0);
    assert!(right.count() * 10 > moved.len() * 8, "it finds the pan");
}

/// **A cut leaves the shot before, which the next one drags by exactly as far as it moves itself.**
/// Where cuts are shown the next shot is there at once, and so it is once it is told to be clean.
#[test]
fn datamosh_drags_the_last_shot_through_a_cut() {
    let mut renderer = renderer();
    let mut film = Film::new();
    let only = datamosh::Reading {
        residue: 0.0,
        ..SMALL
    };
    let before = film.frame(&mut renderer, 0.0, only).halves("held");
    let read = film.frame(&mut renderer, FAR, only);
    let size = read.size("held");
    assert_eq!(
        unlike(size, &read.halves("held"), &before, 0),
        0.0,
        "it stands"
    );
    assert!(
        unlike(size, &read.halves("prev"), &before, 0) > 0.05,
        "another shot"
    );
    let read = film.pan(&mut renderer, 6, only);
    let held = read.halves("held");
    let there = unlike(size, &held, &before, 6 * PAN);
    let stood = unlike(size, &held, &before, 0);
    assert!(there < stood * 0.35, "{there} there, {stood} where it was");
    let clean = datamosh::Reading {
        clean: true,
        ..only
    };
    let read = film.frame(&mut renderer, film.x, clean);
    assert_eq!(read.halves("held"), read.halves("prev"));

    let mut film = Film::new();
    let shows = datamosh::Reading {
        shows: true,
        ..SMALL
    };
    film.frame(&mut renderer, 0.0, shows);
    let read = film.frame(&mut renderer, FAR, shows);
    assert_eq!(read.halves("held"), read.halves("prev"));
}

/// **Break holds the picture still, and what moves afterwards drags that one. Glide goes on with the
/// last motion though the film stands, and a Stretch goes further.**
#[test]
fn datamosh_breaks_and_glides() {
    let mut renderer = renderer();
    let size = |read: &SimReadback| read.size("held");
    let mut film = Film::new();
    let before = film.frame(&mut renderer, 0.0, SMALL).halves("held");
    let broken = datamosh::Reading {
        breaks: true,
        ..SMALL
    };
    let read = film.pan(&mut renderer, 12, broken);
    assert_eq!(read.halves("held"), before);
    let read = film.pan(&mut renderer, 1, SMALL);
    assert!(unlike(size(&read), &read.halves("held"), &read.halves("prev"), 0) > 0.02);

    let mut film = Film::new();
    film.frame(&mut renderer, 0.0, SMALL);
    let was = film.pan(&mut renderer, 2, SMALL).halves("held");
    let glides = datamosh::Reading {
        glides: true,
        residue: 0.0,
        ..SMALL
    };
    let mut far = |stretch: f32, frames: usize| {
        let mut read = None;
        for _ in 0..frames {
            let reading = datamosh::Reading { stretch, ..glides };
            read = Some(film.frame(&mut renderer, film.x, reading));
        }
        let read = read.unwrap();
        (size(&read), read.halves("held"))
    };
    let (of, held) = far(1.0, 4);
    let there = unlike(of, &held, &was, 4 * PAN);
    assert!(there < unlike(of, &held, &was, 0) * 0.35, "{there}");
    let (of, held) = far(3.0, 1);
    let there = unlike(of, &held, &was, 7 * PAN);
    assert!(there < unlike(of, &held, &was, 0) * 0.35, "{there}");
}

/// **The same film is the same picture to the last bit**, on two renderers.
#[test]
fn datamosh_is_the_same_twice() {
    let run = || {
        let mut renderer = renderer();
        let mut film = Film::new();
        film.frame(&mut renderer, 0.0, SMALL);
        film.frame(&mut renderer, FAR, SMALL);
        film.pan(&mut renderer, 5, SMALL).halves("held")
    };
    assert_eq!(run(), run());
}

// --------------------------------------------------------------------------- the particles

use supersilvia::nodes::particles::{self, Particles};

/// A graph holding one Particles with its knobs as `controls` set them, and its id.
fn particles_graph(controls: &[(&'static str, f32)]) -> (Graph, NodeId) {
    let mut g = Graph::new();
    let id = supersilvia::nodes::add_to_graph(&mut g, "particles", emath::Pos2::ZERO)
        .expect("particles");
    let node = g.get_mut(id).expect("the node");
    for (key, value) in controls {
        node.controls.insert(key, ControlValue::Float(*value));
    }
    (g, id)
}

/// The Particles' inlet as the plan compiles it, its uniforms resolved as the synth would.
fn points_inlets(g: &Graph, id: NodeId) -> Vec<InletJob> {
    particles::INLETS
        .iter()
        .map(|inlet| {
            let shader = wgsl::build_inlet(g, id, inlet);
            assert!(shader.diagnostics.is_empty(), "{:?}", shader.diagnostics);
            InletJob {
                name: inlet.name,
                source: compile::source_hash(&shader.body),
                uniforms: gpu::resolved(g, &shader),
                shader: Arc::new(shader),
                constant: false,
            }
        })
        .collect()
}

/// Draw one tick of the points alone and go on drawing it with nothing new until it has run.
fn step_points(renderer: &mut Renderer, g: &Graph, id: NodeId, sim: Simulation) -> SimReadback {
    let port = PortRef::new(id, "trail");
    let job = |sim: Simulation| FrameJob {
        sims: vec![SimJob {
            port,
            sim,
            sampling: Vec::new(),
            inlets: points_inlets(g, id),
        }],
        ..FrameJob::default()
    };
    let rest = Simulation {
        passes: Vec::new(),
        ..sim.clone()
    };
    renderer.draw(&job(sim));
    settle_at(renderer, port, &|| job(rest.clone()))
}

/// A small exposure of a thousand points that live forever, with no fade.
fn few_points() -> particles::Reading {
    particles::Reading {
        detail: 512,
        count: 1000,
        life: 0.0,
        trail: 0.0,
        ..particles::Reading::default()
    }
}

/// A fresh node's birth, with no time in it, and then `ticks` ticks of `dt`, on a renderer of
/// its own: the reads after the birth and after the last tick.
fn run_points(
    g: &Graph,
    id: NodeId,
    reading: &particles::Reading,
    ticks: usize,
    dt: f32,
) -> (SimReadback, SimReadback) {
    let mut renderer = renderer();
    let mut node = Particles::new();
    node.seed(id);
    let at = |dt| particles::Reading {
        dt,
        ..reading.clone()
    };
    let born = step_points(&mut renderer, g, id, node.plan(&at(0.0)));
    let mut read = born.clone();
    for _ in 0..ticks {
        read = step_points(&mut renderer, g, id, node.plan(&at(dt)));
    }
    assert_eq!(renderer.errors.get(&id), None);
    (born, read)
}

/// The trail's sum by channel.
fn trail_sum(read: &SimReadback) -> [f64; 4] {
    let mut sum = [0.0; 4];
    for t in read.halves("trail") {
        for (s, c) in sum.iter_mut().zip(t) {
            *s += f64::from(c);
        }
    }
    sum
}

/// **The same clock makes the same points.** Two renderers, each on a device of its own, handed
/// the same ticks of a node carried by World Coordinates' Y, wandering, twinkling and born only
/// where Spawn says, hold the same points and the same trail to the last bit.
#[test]
fn particles_are_the_same_twice_for_one_clock() {
    let (mut g, id) = particles_graph(&[]);
    let coords =
        supersilvia::nodes::add_to_graph(&mut g, "worldcoordinates", emath::Pos2::ZERO).unwrap();
    g.connect(PortRef::new(coords, "y"), PortRef::new(id, "flowx"))
        .unwrap();
    g.connect(PortRef::new(coords, "x"), PortRef::new(id, "spawn"))
        .unwrap();
    let reading = particles::Reading {
        detail: 512,
        count: 4000,
        wander: 0.1,
        twinkle: 0.5,
        ..particles::Reading::default()
    };
    let churn = || {
        let mut renderer = renderer();
        let mut node = Particles::new();
        node.seed(id);
        let mut read = None;
        for dt in [0.0, 0.016, 0.017, 0.1, 0.0, 0.004, 0.033, 0.0167, 0.05] {
            let sim = node.plan(&particles::Reading {
                dt,
                ..reading.clone()
            });
            read = Some(step_points(&mut renderer, &g, id, sim));
        }
        assert_eq!(renderer.errors.get(&id), None);
        read.unwrap()
    };
    let (first, second) = (churn(), churn());
    assert!(trail_sum(&first)[3] > 0.0, "the points drew");
    assert_eq!(first.agents, second.agents, "the points differ");
    assert_eq!(
        first.bytes("trail"),
        second.bytes("trail"),
        "the trail differs"
    );
}

/// **Points follow a constant flow at its speed, and Wrap brings them round.** A Flow X of 0.6
/// units a second at a Speed of 2 carries every point 1.2 units across in a second — a third of
/// the frame, which is 2 × 16/9 across — round the right edge and in on the left, its height
/// unchanged and its age a second older.
#[test]
fn points_follow_a_constant_flow_and_wrap_round() {
    let (g, id) = particles_graph(&[("flowx", 0.6)]);
    let reading = particles::Reading {
        speed: 2.0,
        wrap: true,
        ..few_points()
    };
    let (born, after) = run_points(&g, id, &reading, 10, 0.1);
    let (w, h) = after.size("trail");
    let across = 1.2 * 0.5 * h as f32 / w as f32;
    let mut wrapped = 0;
    for (a, b) in born.agents.iter().zip(&after.agents).take(1000) {
        assert!(a[2] >= 0.0, "every point was born: {a:?}");
        let moved = (b[0] - a[0]).rem_euclid(1.0);
        assert!((moved - across).abs() < 1e-3, "{a:?} to {b:?}");
        assert!((b[1] - a[1]).abs() < 1e-5, "{a:?} to {b:?}");
        assert!(
            (b[2] - a[2] - 1.0).abs() < 1e-3,
            "aged a second: {a:?} to {b:?}"
        );
        if b[0] < a[0] {
            wrapped += 1;
        }
    }
    assert!(wrapped > 100, "{wrapped} came round");
}

/// **Respawn births a point that leaves again.** Blown right at 3 units a second for a second,
/// most points leave and are born again — younger than the second — and every point is in the
/// frame.
#[test]
fn a_point_that_leaves_is_born_again() {
    let (g, id) = particles_graph(&[("flowx", 3.0)]);
    let (_, after) = run_points(&g, id, &few_points(), 10, 0.1);
    let points = &after.agents[..1000];
    let young = points.iter().filter(|a| a[2] >= 0.0 && a[2] < 0.99).count();
    assert!(young > 500, "{young} born again");
    for a in points {
        assert!(
            (0.0..=1.0).contains(&a[0]) && (0.0..=1.0).contains(&a[1]),
            "{a:?}"
        );
    }
}

/// **Spawn confines births to where it is bright.** Spawn of World Coordinates' X is no chance
/// left of the middle and a chance growing to one right of it: every point is born in the right
/// half, more of them in its brighter half. A Spawn of 0 is no point born, and none drawn.
#[test]
fn spawn_confines_births_to_where_it_is_bright() {
    let (mut g, id) = particles_graph(&[]);
    let coords =
        supersilvia::nodes::add_to_graph(&mut g, "worldcoordinates", emath::Pos2::ZERO).unwrap();
    g.connect(PortRef::new(coords, "x"), PortRef::new(id, "spawn"))
        .unwrap();
    let (born, _) = run_points(&g, id, &few_points(), 0, 0.0);
    let alive: Vec<_> = born.agents[..1000].iter().filter(|a| a[2] >= 0.0).collect();
    assert!(alive.len() > 900, "{} found a place", alive.len());
    assert!(alive.iter().all(|a| a[0] > 0.5), "born left of the middle");
    let brighter = alive.iter().filter(|a| a[0] > 0.75).count();
    assert!(
        brighter > alive.len() / 2,
        "{brighter} of {} in the brighter half",
        alive.len()
    );

    let (g, id) = particles_graph(&[("spawn", 0.0)]);
    let (born, after) = run_points(&g, id, &few_points(), 5, 0.1);
    assert!(born.agents[..1000].iter().all(|a| a[2] < 0.0), "none born");
    assert!(
        after.agents[..1000].iter().all(|a| a[2] < 0.0),
        "none born later"
    );
    assert_eq!(trail_sum(&after), [0.0; 4], "none drawn");
}

/// **A Count of 0 draws nothing**, and a thousand points draw a trail.
#[test]
fn a_count_of_zero_draws_nothing() {
    let (g, id) = particles_graph(&[]);
    let none = particles::Reading {
        count: 0,
        ..few_points()
    };
    let (_, after) = run_points(&g, id, &none, 5, 0.1);
    assert_eq!(trail_sum(&after), [0.0; 4]);
    let (_, after) = run_points(&g, id, &few_points(), 5, 0.1);
    assert!(trail_sum(&after)[3] > 0.0, "a thousand points drew");
}

/// **A color list reaches the points.** Points painted from a list of one green add green to
/// the trail and no red or blue; by Speed, a list from red to blue paints still points red.
#[test]
fn a_color_list_reaches_the_points() {
    let (g, id) = particles_graph(&[]);
    let green = particles::Reading {
        colors: vec![[0.0, 1.0, 0.0, 1.0]],
        ..few_points()
    };
    let (_, after) = run_points(&g, id, &green, 3, 0.1);
    let [r, gr, b, a] = trail_sum(&after);
    assert!(
        gr > 1.0 && (gr - a).abs() < 1e-2 * a,
        "green {gr}, alpha {a}"
    );
    assert_eq!((r, b), (0.0, 0.0));

    let by_speed = particles::Reading {
        colors: vec![[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]],
        color_by: particles::ColorBy::Speed,
        ..few_points()
    };
    let (_, after) = run_points(&g, id, &by_speed, 3, 0.1);
    let [r, _, b, _] = trail_sum(&after);
    assert!(r > 1.0 && b == 0.0, "red {r}, blue {b}");
}

/// **Clear fades the trail fast.** A trail that never fades, its points gone, keeps all of it
/// for 0.6 s; Clear then leaves under a twentieth of it in the next 0.6 s — Plume's fast fade,
/// not a cut.
#[test]
fn clear_fades_the_trail_fast() {
    let (g, id) = particles_graph(&[]);
    let mut renderer = renderer();
    let mut node = Particles::new();
    node.seed(id);
    let at = |dt, count, clear| particles::Reading {
        dt,
        count,
        clear,
        ..few_points()
    };
    step_points(&mut renderer, &g, id, node.plan(&at(0.0, 1000, false)));
    let lit = step_points(&mut renderer, &g, id, node.plan(&at(0.1, 1000, false)));
    let mut kept = lit.clone();
    for _ in 0..6 {
        kept = step_points(&mut renderer, &g, id, node.plan(&at(0.1, 0, false)));
    }
    let mut cleared = kept.clone();
    for tick in 0..6 {
        cleared = step_points(&mut renderer, &g, id, node.plan(&at(0.1, 0, tick == 0)));
    }
    assert_eq!(renderer.errors.get(&id), None);
    let (was, still, is) = (
        trail_sum(&lit)[3],
        trail_sum(&kept)[3],
        trail_sum(&cleared)[3],
    );
    assert!(was > 1.0, "a trail to clear: {was}");
    assert_eq!(still, was, "a Fade of 0 keeps it whole");
    assert!(is < 0.05 * was, "{is} of {was} left");
    assert!(is > 0.0, "a fade, not a cut");
}
