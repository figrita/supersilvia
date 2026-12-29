// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model file on its way into a Model node: looked at and adjusted in a window first.
//!
//! **What the window shows is what the node will draw.** The draft is a graph of its own, a
//! Model into a Render 3D into an Output, over a synth of its own on the editor's device: the
//! same nodes, compiler and renderer the show runs on, and nothing of the show's. A slider
//! writes the draft; the node hears of it once, as one undo step, on Import.

use super::App;
use super::link::{Session, SynthLink};
use crate::command::Command;
use crate::graph::{ControlValue, Graph, NodeId, PortRef, WorkspaceId};
use crate::maininput::MainInput;
use crate::mixer::Mixer;
use crate::nodes::solids::TRANSFORM_ROWS;
use crate::nodes::solids::model::{DETAIL, FILE, HOLES, MODEL, SIZE, SMOOTHING, THICKNESS};
use crate::render::Gpu;
use crate::render::viewer::{Fit, Viewer};
use crate::synth::{Beat, Host};
use crate::ui::model::{ModelAction, PICTURE, View};
use eframe::egui;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

/// Of a turn, a drag across the whole picture and one from its foot to its head.
const ORBIT: f32 = 0.5;
const TILT: f32 = 0.25;
/// How far off the camera starts, for a model two units along its longest side.
const DISTANCE: f32 = 2.8;
/// How fast the wheel moves the camera: a ratio per point of scroll.
const WHEEL: f32 = 0.004;

/// The window while it is up.
pub(super) struct Importing {
    /// The node it is for.
    node: NodeId,
    graph: Arc<Graph>,
    model: NodeId,
    render: NodeId,
    output: NodeId,
    link: SynthLink,
    mixer: Mixer,
    open: BTreeSet<WorkspaceId>,
}

/// Every number the window sets.
fn numbers() -> impl Iterator<Item = &'static str> {
    [DETAIL, THICKNESS, SMOOTHING]
        .into_iter()
        .chain(TRANSFORM_ROWS.iter().map(|row| row.key))
}

impl Importing {
    /// A draft of `node` as it stands in `from`, with `file` in it.
    fn new(from: &Graph, node: NodeId, file: String, gpu: Option<&Gpu>) -> Option<Self> {
        let was = from.get(node)?;
        let mut graph = Graph::new();
        let mut add = |slug| crate::nodes::add_to_graph(&mut graph, slug, egui::Pos2::ZERO);
        let (model, render, output) = (add(MODEL.slug)?, add("solidrender")?, add("output")?);
        let draft = graph.get_mut(model)?;
        draft.options.insert(FILE, file);
        draft.options.insert(HOLES, was.option(HOLES).to_owned());
        for key in numbers().chain(["color"]) {
            if let Some(value) = was.controls.get(key) {
                draft.controls.insert(key, *value);
            }
        }
        // Near enough to fill the picture, and over no floor, which hides the model from below.
        let view = graph.get_mut(render)?;
        view.controls
            .insert("distance", ControlValue::Float(DISTANCE));
        view.options.insert("floor", "none".to_owned());
        // Two pixels to a point: sharp on a dense screen, and small enough to follow a hand.
        let size = PICTURE * 2.0;
        let size = format!("{}x{}", size.x.round(), size.y.round());
        graph.get_mut(output)?.options.insert("resolution", size);
        for (from, to) in [
            ((model, "solid"), (render, "solid")),
            ((render, "output"), (output, "input")),
        ] {
            graph
                .connect(PortRef::new(from.0, from.1), PortRef::new(to.0, to.1))
                .ok()?;
        }
        let open = BTreeSet::from([graph.default_workspace()]);
        let host = gpu.map_or_else(Host::inline, |gpu| Host::spawn(Some(gpu.for_synth())));
        let mut new = Self {
            node,
            graph: Arc::new(graph),
            model,
            render,
            output,
            link: SynthLink::new(host),
            mixer: Mixer::default(),
            open,
        };
        new.link.publish_graph(&new.graph);
        new.link.mark_stale([output]);
        Some(new)
    }

    /// Change one of the draft's nodes, and tell its synth.
    fn write(&mut self, node: NodeId, change: impl FnOnce(&mut crate::graph::Node)) {
        if let Some(node) = Arc::make_mut(&mut self.graph).get_mut(node) {
            change(node);
            self.link.publish_graph(&self.graph);
        }
    }

    fn set(&mut self, node: NodeId, key: &'static str, value: f32) {
        self.write(node, |n| {
            let range = crate::nodes::control_range(n.def, n, key);
            let value = ControlValue::Float(value);
            if let Some((key, value)) = crate::nodes::coerce_control(n.def, key, value, range) {
                n.controls.insert(key, value);
            }
        });
    }

    fn camera(&self, key: &str) -> f32 {
        self.graph.get(self.render).map_or(0.0, |n| n.number(key))
    }

    /// Send what changed and take what has been drawn since.
    fn follow(&mut self, assets: crate::project::AssetPaths, dt: f32) {
        let session = Session {
            graph: &self.graph,
            // No node or cable of it ever changes.
            shape: 1,
            open: &self.open,
            active: None,
            mixer: &self.mixer,
            mix_viewport: (16, 16),
            mix_display: None,
            report: true,
            status: false,
            preview: false,
            // As if its Output had a window, which is what it has.
            windows: BTreeSet::from([self.output]),
            sent: BTreeSet::new(),
            screens: BTreeSet::new(),
            off: BTreeSet::new(),
            capture: None,
            timeline: None,
            armed: BTreeSet::new(),
        };
        self.link
            .push_inputs(&session, assets, MainInput::default());
        self.link.publish_plan(&session);
        self.link.host_mut().step(Beat::Delta(dt));
        self.link.take();
        self.link.latch_published();
    }

    /// The edit that makes the node what the draft is.
    fn edit(&self) -> Option<Command> {
        let draft = self.graph.get(self.model)?;
        Some(Command::SetSettings {
            node: self.node,
            options: [FILE, HOLES]
                .map(|key| (key, draft.option(key).to_owned()))
                .into(),
            controls: numbers()
                .filter_map(|key| Some((key, *draft.controls.get(key)?)))
                .collect(),
        })
    }
}

impl App {
    /// Set a node's option as a hand on the canvas chose it. A model file going into a Model
    /// node is looked at first, unless one is being looked at already.
    pub(super) fn choose_option(&mut self, node: NodeId, key: &'static str, value: String) {
        let is_model = (self.doc.graph().get(node)).is_some_and(|n| n.def.slug == MODEL.slug);
        if is_model && key == FILE && !value.is_empty() && self.importing.is_none() {
            self.open_model(node, value);
        } else if let Err(err) = self.apply(Command::SetOption { node, key, value }) {
            log::debug!("command refused: {err}");
        }
    }

    /// A Model node's **Adjust…**: the window again, over the file it has, or the file dialog
    /// where it has none.
    pub(super) fn adjust_model(&mut self, node: NodeId) {
        let file = (self.doc.graph().get(node)).map_or("", |n| n.option(FILE));
        if file.is_empty() {
            self.ask_for_file(super::files::FileAsk::Option {
                node,
                key: FILE,
                accepts: crate::nodes::Accepts::MODEL,
            });
        } else {
            let file = file.to_owned();
            self.open_model(node, file);
        }
    }

    fn open_model(&mut self, node: NodeId, file: String) {
        let gpu = self.viewer.as_deref().map(Viewer::gpu);
        self.importing = Importing::new(self.doc.graph(), node, file, gpu);
    }

    pub(super) fn importing_window(&mut self, ctx: &egui::Context) {
        let Some(mut importing) = self.importing.take() else {
            return;
        };
        // Undone or deleted from under it.
        if self.doc.graph().get(importing.node).is_none() {
            return;
        }
        importing.follow(self.project.asset_paths(), ctx.input(|i| i.stable_dt));
        let Some(draft) = importing.graph.get(importing.model) else {
            return;
        };
        let snapshot = importing.link.snapshot();
        let published = importing.link.published();
        let working = snapshot.notes.contains_key(&importing.model);
        let points = SIZE.map(|key| {
            let at = PortRef::new(importing.model, key);
            snapshot.uniform(at).unwrap_or(0.0)
        });
        // Two bytes a point, and none before there is a grid.
        let memory = Some(points.iter().product::<f64>() * 2.0).filter(|b| *b > 0.0);
        let viewer = self.viewer.as_ref().filter(|_| memory.is_some());
        let picture = viewer.map(|viewer| {
            let corners = f32::from(crate::ui::theme::RADIUS_SM);
            let node = importing.output;
            move |rect| viewer.node_callback(published, rect, node, None, Fit::Cover, corners)
        });
        let actions = crate::ui::model::show(
            ctx,
            &View {
                name: &super::files::name_of(Path::new(draft.option(FILE))),
                model: draft,
                picture: picture.as_ref().map(|p| p as _),
                working,
                memory,
                error: snapshot.faults.get(&importing.model).map(String::as_str),
                lock_cursor: self.prefs.get().lock_cursor_while_scrubbing,
            },
            &self.theme,
        );
        ctx.request_repaint();
        let (model, render) = (importing.model, importing.render);
        for action in actions {
            match action {
                ModelAction::Set(key, value) => importing.set(model, key, value),
                ModelAction::Choose(key, value) => importing.write(model, |n| {
                    n.options.insert(key, value.to_owned());
                }),
                ModelAction::Turn(by) => {
                    // The model goes the way the hand does, so the camera goes the other.
                    let orbit = importing.camera("orbit") - by.x * ORBIT;
                    let orbit = orbit - orbit.round();
                    importing.set(render, "orbit", orbit);
                    let tilt = importing.camera("tilt") + by.y * TILT;
                    importing.set(render, "tilt", tilt);
                }
                ModelAction::Nearer(by) => {
                    let distance = importing.camera("distance") * (-by * WHEEL).exp();
                    importing.set(render, "distance", distance);
                }
                ModelAction::Cancel => {
                    // A node added for this file goes with it, unless there is work on top.
                    if self.placed == Some((importing.node, self.doc.edit())) {
                        self.undo();
                    }
                    return;
                }
                ModelAction::Import => {
                    if let Some(edit) = importing.edit()
                        && let Err(err) = self.apply(edit)
                    {
                        log::debug!("command refused: {err}");
                    }
                    return;
                }
            }
        }
        self.importing = Some(importing);
    }
}
