// SPDX-License-Identifier: AGPL-3.0-or-later

//! A 3D model turning on a table, as a picture.
//!
//! It draws the file's own triangles, so every edge is as sharp as it was modelled and a
//! million of them turn at full rate. What it is not is a solid: nothing can be carved from it
//! or melted into it, which is the Model node's ([`super::solids::model`]).
//!
//! **The camera, the globe and the light are Render 3D's** ([`super::solids::render`]), under
//! the same names, so a hand that flies one flies the other. **Time turns the table**, a turn a
//! cycle, and Offset is where the model faces.
//!
//! The renderer draws the model alone, clear round it, and the shader lays that over
//! Background: a color, or any picture cabled in, which goes on past the frame the model is
//! drawn in. Model is that picture by itself, clear where the model is not.

use crate::graph::NodeId;
use crate::graph::PortType::{UniformColor, UniformNumber, VaryingColor, VaryingNumber};
use crate::mesh::Mesh;
use crate::mesh::corners::Corners;
use crate::nodes::cpu::{ModelShading, ModelView};
use crate::nodes::solids::render::{AIM, CAMERA_HEADING, GLOBE, LIGHT_HEADING, LOOK_HEADING};
use crate::nodes::solids::{num, num_log, turn, uniform};
use crate::nodes::{
    Accepts, Category, Control, CpuDef, CpuNode, Dial, Frame, FrameOf, InputDef, NodeDef,
    OptionDef, OptionKind, OutputDef, OutputKind, Part, Pixels, Region, Section, TURNS,
    TickContext, Timing,
};
use std::f64::consts::TAU;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

/// A turn a cycle, one every ten seconds.
const TIMING: Timing = Timing::periodic(0.1);

/// The output that is the model's own picture, which the others are drawn from.
const PICTURE: &str = "picture";

static CAMERA: Section = Section {
    heading: &CAMERA_HEADING,
    parts: &[Part::Beside(
        Dial::Globe(&GLOBE),
        &[
            Part::Choice {
                key: "camera",
                caption: "Camera",
            },
            Part::Choice {
                key: "projection",
                caption: "Lens Type",
            },
            Part::Number {
                key: "lens",
                caption: "Lens",
            },
            Part::Popout(&AIM),
        ],
    )],
};

static LIGHT: Section = Section {
    heading: &LIGHT_HEADING,
    parts: &[Part::Beside(
        Dial::Sun {
            name: "sun",
            azimuth: "light",
            height: "lightHeight",
            camera: &GLOBE,
            follows: None,
        },
        &[Part::Number {
            key: "lightHeight",
            caption: "Height",
        }],
    )],
};

static LOOK: Section = Section {
    heading: &LOOK_HEADING,
    parts: &[
        Part::Choice {
            key: "shading",
            caption: "Shading",
        },
        Part::Choice {
            key: "size",
            caption: "Size",
        },
    ],
};

/// The model's picture at `uv`, clear past its frame.
fn sampled(node: NodeId, ctx: &mut crate::compile::CompileContext) -> String {
    let tex = ctx.texture_uniform(node, PICTURE);
    let sampler = crate::compile::wgsl::Sampler::MirrorLinear.name();
    format!(
        "{}
    let inside = all(t >= vec2f(0.0)) && all(t <= vec2f(1.0));
    let model = select(vec4f(0.0), textureSampleLevel({tex}, {sampler}, t, 0.0), inside);",
        crate::nodes::onto_picture(&tex, "let")
    )
}

pub static DEF: NodeDef = NodeDef {
    slug: "turntable",
    category: Category::Source,
    icon: "🎠",
    label: "Turntable",
    tooltip: "A 3D model, an STL or an OBJ file, turning on a table: Speed is how fast, or a \
              gear cabled into Time turns it. Drag the globe to move the camera and the sun to \
              move the light. Background is a color or any picture. To carve, twist or combine \
              a model, use the Model solid.",
    timing: Some(TIMING),
    inputs: crate::nodes::timing::inputs![TIMING;
        uniform(turn("orbit", "Orbit", 0.08, -1.0, 1.0, 0.001)),
        uniform(num("tilt", "Tilt", 0.06, -0.24, 0.24, 0.001, TURNS)),
        uniform(num_log("distance", "Distance", 5.0, 0.5, 80.0, 0.01, "⬓")),
        uniform(turn("light", "Light", 0.12, -1.0, 1.0, 0.001)),
        InputDef {
            key: "color",
            label: "Color",
            ty: UniformColor,
            control: Control::color("#c9c2b4ff"),
        },
        InputDef {
            key: "background",
            label: "Background",
            ty: VaryingColor,
            control: Control::color("#141019ff"),
        },
    ],
    hidden: &[
        uniform(num("targetX", "Target X", 0.0, -20.0, 20.0, 0.01, "⬓")),
        uniform(num("targetY", "Target Y", 0.0, -20.0, 20.0, 0.01, "⬓")),
        uniform(num("targetZ", "Target Z", 0.0, -20.0, 20.0, 0.01, "⬓")),
        uniform(num("fromX", "From X", 2.24, -40.0, 40.0, 0.01, "⬓")),
        uniform(num("fromY", "From Y", 1.84, -40.0, 40.0, 0.01, "⬓")),
        uniform(num("fromZ", "From Z", 4.07, -40.0, 40.0, 0.01, "⬓")),
        uniform(num("lens", "Lens", 2.4, 0.3, 6.0, 0.01, "x")),
        uniform(num(
            "lightHeight",
            "Light Height",
            0.12,
            0.0,
            0.25,
            0.001,
            TURNS,
        )),
    ],
    outputs: &[
        OutputDef {
            key: "output",
            label: "Output",
            ty: VaryingColor,
            kind: OutputKind::Shader,
            frame: Some(FrameOf::Texture(PICTURE)),
            wgsl: |node, ctx, _| {
                let ground = ctx.input(node, "background", "uv");
                format!(
                    "{}\n    return model + {ground} * (1.0 - model.a);",
                    sampled(node, ctx)
                )
            },
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "mask",
            label: "Mask",
            ty: VaryingNumber,
            kind: OutputKind::Shader,
            frame: Some(FrameOf::Texture(PICTURE)),
            range: Some("[0, 1]"),
            wgsl: |node, ctx, _| format!("{}\n    return model.a;", sampled(node, ctx)),
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: PICTURE,
            label: "Model",
            ty: VaryingColor,
            kind: OutputKind::Texture,
            frame: Some(FrameOf::Texture(PICTURE)),
            wgsl: |node, ctx, _| format!("{}\n    return model;", sampled(node, ctx)),
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "turn",
            label: "Turn",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
    ],
    options: crate::nodes::timing::options![
        OptionDef {
            key: "file",
            label: "File",
            default: "",
            choices: &[],
            kind: OptionKind::Asset,
            accepts: Accepts::MODEL,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "camera",
            label: "Camera",
            default: "orbit",
            choices: &[("orbit", "Orbit"), ("lookat", "Look at")],
            kind: OptionKind::Runtime,
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "projection",
            label: "Lens Type",
            default: "perspective",
            choices: &[("perspective", "Persp"), ("orthographic", "Ortho")],
            kind: OptionKind::Runtime,
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "shading",
            label: "Shading",
            default: "smooth",
            choices: &[
                ("smooth", "Smooth"),
                ("faceted", "Facets"),
                ("flat", "Flat"),
                ("normals", "Normals"),
            ],
            kind: OptionKind::Runtime,
            in_region: true,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "size",
            label: "Size",
            default: "1080",
            choices: &[("720", "720p"), ("1080", "1080p"), ("2160", "4K")],
            kind: OptionKind::Runtime,
            in_region: true,
            ..OptionDef::EMPTY
        },
        CAMERA_HEADING,
        LIGHT_HEADING,
        LOOK_HEADING,
    ],
    row_headings: crate::nodes::timing::ROW_HEADINGS,
    regions: &[
        Region::Section(&CAMERA),
        Region::Section(&LIGHT),
        Region::Section(&LOOK),
    ],
    cpu: Some(CpuDef {
        create: || Box::new(Turntable::new()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

enum Load {
    Nothing,
    Reading(mpsc::Receiver<Result<Corners, String>>),
    Read(Arc<Corners>),
    Failed(String),
}

struct Turntable {
    /// The file `load` is of.
    wanted: Option<PathBuf>,
    load: Load,
    /// The picture last asked for, handed over again while nothing about it has changed, so
    /// nothing is drawn again.
    shown: Arc<Frame>,
    clear: Arc<Frame>,
}

impl Turntable {
    fn new() -> Self {
        let clear = Arc::new(Frame::solid(2, 2, [0; 4]));
        Self {
            wanted: None,
            load: Load::Nothing,
            shown: Arc::clone(&clear),
            clear,
        }
    }

    fn follow(&mut self, file: Option<PathBuf>) {
        if self.wanted != file {
            self.load = file.clone().map_or(Load::Nothing, |path| {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(Mesh::open(&path).map(|mesh| Corners::of(&mesh)));
                });
                Load::Reading(rx)
            });
            self.wanted = file;
        }
        if let Load::Reading(rx) = &self.load {
            self.load = match rx.try_recv() {
                Ok(Ok(corners)) => Load::Read(Arc::new(corners)),
                Ok(Err(e)) => Load::Failed(e),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Load::Failed("no answer from the reader".to_owned())
                }
                Err(mpsc::TryRecvError::Empty) => return,
            };
        }
    }
}

fn minus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length(v: [f32; 3]) -> f32 {
    v.iter().map(|c| c * c).sum::<f32>().sqrt()
}

/// `v` one long, or `other` where it is no direction.
fn unit(v: [f32; 3], other: [f32; 3]) -> [f32; 3] {
    let long = length(v);
    if long > 1.0e-5 {
        v.map(|c| c / long)
    } else {
        other
    }
}

/// The direction `azimuth` round and `height` up, in turns, as Render 3D's camera and light
/// both read theirs.
fn toward(azimuth: f64, height: f64) -> [f32; 3] {
    let ((so, co), (st, ct)) = ((azimuth * TAU).sin_cos(), (height * TAU).sin_cos());
    [(ct * so) as f32, st as f32, (ct * co) as f32]
}

/// How `id` looks at `corners` this tick, spun `turn` of the way round.
fn view(id: NodeId, ctx: &TickContext<'_>, corners: Arc<Corners>, turn: f64) -> ModelView {
    let number = |key| ctx.input(id, key);
    let three = |keys: [&'static str; 3]| keys.map(|key| number(key) as f32);
    let target = three(GLOBE.target);
    let eye = if ctx.option(id, GLOBE.mode) == GLOBE.look_at {
        three(GLOBE.from)
    } else {
        let (away, distance) = (
            toward(number(GLOBE.orbit), number(GLOBE.tilt)),
            number(GLOBE.distance) as f32,
        );
        std::array::from_fn(|i| target[i] + distance * away[i])
    };
    let ahead = unit(minus(target, eye), [0.0, 0.0, -1.0]);
    let right = unit(cross(ahead, [0.0, 1.0, 0.0]), [1.0, 0.0, 0.0]);
    let orthographic = ctx.option(id, "projection") == "orthographic";
    let lens = number("lens") as f32;
    let [r, g, b, _] = ctx.color(id, "color");
    ModelView {
        corners,
        spin: (turn.rem_euclid(1.0) * TAU) as f32,
        eye,
        ahead,
        right,
        up: cross(right, ahead),
        lens: if orthographic {
            lens / length(minus(target, eye)).max(1.0e-3)
        } else {
            lens
        },
        orthographic,
        light: toward(number("light"), number("lightHeight")),
        color: [r, g, b],
        shading: match ctx.option(id, "shading") {
            "faceted" => ModelShading::Faceted,
            "flat" => ModelShading::Flat,
            "normals" => ModelShading::Normals,
            _ => ModelShading::Smooth,
        },
    }
}

impl CpuNode for Turntable {
    fn reset_in_place(&self) -> bool {
        true
    }

    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.follow(ctx.path(id, "file"));
        let turn = ctx.cycle(id);
        ctx.publish(id, "turn", turn.rem_euclid(1.0));
        if let Load::Read(corners) = &self.load {
            let height = ctx.option(id, "size").parse().unwrap_or(1080);
            let frame = Frame {
                width: height * 16 / 9,
                height,
                pixels: Pixels::Model(view(id, ctx, Arc::clone(corners), turn)),
            };
            if *self.shown != frame {
                self.shown = Arc::new(frame);
            }
        } else {
            self.shown = Arc::clone(&self.clear);
        }
        ctx.publish_frame(id, PICTURE, Arc::clone(&self.shown));
    }

    fn waiting(&self) -> bool {
        matches!(self.load, Load::Reading(_))
    }

    fn error(&self) -> Option<String> {
        match &self.load {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        }
    }

    fn status(&self) -> Option<String> {
        self.waiting().then(|| "reading the model".to_owned())
    }

    fn debug(&self) -> Option<String> {
        match &self.load {
            Load::Read(corners) => Some(format!("turntable {} triangles", corners.count / 3)),
            _ => None,
        }
    }
}
