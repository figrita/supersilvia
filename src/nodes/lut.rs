// SPDX-License-Identifier: AGPL-3.0-or-later

//! Color Look: a table of what each color turns into, applied to a picture: one of those that come
//! with supersilvia ([`looks`]) or a `.cube` file's.
//!
//! The table is made or read on a worker ([`crate::video::cube`]) and published as a sheet
//! of half floats under a port of the node's own, as [`super::solids::model`] publishes a
//! model's distances. So choosing another look binds another texture and rebuilds no shader.
//!
//! **The table is read entry by entry and blended here**, and not through a sampler. A cell of a
//! cube has eight corners, and the four of the tetrahedron the color is in are enough: they
//! cost half of the reads and keep a gray on the line of grays, which a blend of all eight does
//! not. The GPU's own filter also moves in steps of 1/256 of an entry, which in a small table is
//! a band. Nothing outside the table is ever asked for, so no wrap mode applies.
//!
//! **It works on the color's own channels**: a table is anything but linear in them, so the
//! picture goes in through the prelude's `unpremultiply` and comes back through `premultiply` at
//! its own alpha. See
//! [decisions.md](../../../docs/decisions.md#colors-in-the-graph-are-premultiplied).

use crate::graph::NodeId;
use crate::graph::PortType::{VaryingColor, VaryingNumber};
use crate::nodes::{
    Accepts, Category, Choices, Control, CpuDef, CpuNode, Frame, FrameOf, InputDef, NodeDef,
    OptionDef, OptionKind, OutputDef, OutputKind, Pixels, Region, TickContext,
};
use crate::video::cube::{ACROSS, Form, Look, Read};
use crate::video::looks::{self, READY};
use std::path::PathBuf;
use std::sync::Arc;

/// The option the look is chosen in: one of [`READY`]'s keys, or [`FROM_FILE`].
pub const LOOK: &str = "look";

/// The option the file is in, which is the look while [`LOOK`] is [`FROM_FILE`].
pub const FILE: &str = "file";
pub const FROM_FILE: &str = "file";

/// The looks to choose from, the file last.
pub const LOOKS: Choices = &{
    let mut all = [(FROM_FILE, "File"); READY.len() + 1];
    let mut i = 0;
    while i < READY.len() {
        all[i] = (READY[i].key, READY[i].name);
        i += 1;
    }
    all
};

/// The heading over the pictures of the looks.
pub const SHOW_LOOKS: OptionDef =
    OptionDef::heading("looks", "Look", true, OptionKind::Presentation);

/// The port the table's sheet is published under, which no output is.
const TABLE: &str = "table";

/// The numbers published beside it: the entries along a side, 0 while there is no table, whether
/// it is a cube, and the colors its first entry and its last are for.
const SIZE: &str = "size";
const CUBE: &str = "cube";
const LOW: [&str; 3] = ["lowR", "lowG", "lowB"];
const HIGH: [&str; 3] = ["highR", "highG", "highB"];

const READ: &str = "// The entry of a look's sheet at `at`: three texels beside each other.
fn look_entry(sheet: texture_2d<f32>, at: vec2i) -> vec3f {
    let x = at.x * 3;
    return vec3f(
        textureLoad(sheet, vec2i(x, at.y), 0).r,
        textureLoad(sheet, vec2i(x + 1, at.y), 0).r,
        textureLoad(sheet, vec2i(x + 2, at.y), 0).r,
    );
}
// What `at`, 0 to 1 along each side, is in a cube of `size` entries a side.
fn look_cube(sheet: texture_2d<f32>, size: f32, at: vec3f) -> vec3f {
    let along = at * (size - 1.0);
    let cell = min(floor(along), vec3f(size - 2.0));
    let f = along - cell;
    // From the cell's first corner to its last along its sides, the longest way first.
    let over = step(f.yzx, f.xyz);
    let under = 1.0 - over;
    let second = vec3i(cell + min(over, under.zxy));
    let third = vec3i(cell + max(over, under.zxy));
    let first = vec3i(cell);
    let last = first + 1;
    let most = max(f.x, max(f.y, f.z));
    let least = min(f.x, min(f.y, f.z));
    let middle = f.x + f.y + f.z - most - least;
    let n = i32(size);
    return look_entry(sheet, vec2i(first.x, first.y + n * first.z)) * (1.0 - most)
        + look_entry(sheet, vec2i(second.x, second.y + n * second.z)) * (most - middle)
        + look_entry(sheet, vec2i(third.x, third.y + n * third.z)) * (middle - least)
        + look_entry(sheet, vec2i(last.x, last.y + n * last.z)) * least;
}
// The same in a curve for each channel, laid out in rows of `across` entries.
fn look_curve(sheet: texture_2d<f32>, across: i32, size: f32, at: vec3f) -> vec3f {
    let along = at * (size - 1.0);
    let cell = min(floor(along), vec3f(size - 2.0));
    var out: vec3f;
    for (var c = 0; c < 3; c++) {
        let i = i32(cell[c]);
        let a = textureLoad(sheet, vec2i(i % across * 3 + c, i / across), 0).r;
        let b = textureLoad(sheet, vec2i((i + 1) % across * 3 + c, (i + 1) / across), 0).r;
        out[c] = mix(a, b, along[c] - cell[c]);
    }
    return out;
}";

pub static DEF: NodeDef = NodeDef {
    slug: "lut",
    category: Category::Color,
    icon: "🦎",
    label: "Color Look",
    tooltip: "A filter for a picture's colors: choose a look by its picture, or a .cube file of \
              your own, the kind camera makers and grading programs give away. Amount is how much \
              of it there is.",
    inputs: &[
        InputDef {
            key: "input",
            label: "Input",
            ty: VaryingColor,
            control: Control::None,
        },
        InputDef {
            key: "amount",
            label: "Amount",
            ty: VaryingNumber,
            control: Control::num(1.0, 0.0, 1.0, 0.01, ""),
        },
    ],
    outputs: &[OutputDef {
        key: "output",
        label: "Output",
        ty: VaryingColor,
        kind: OutputKind::Shader,
        frame: Some(FrameOf::Input("input")),
        wgsl: |node, ctx, _func| {
            let input = ctx.input(node, "input", "uv");
            let amount = ctx.input(node, "amount", "uv");
            let sheet = ctx.texture_uniform(node, TABLE);
            let size = ctx.own_uniform(node, SIZE);
            let cube = ctx.own_uniform(node, CUBE);
            let [lr, lg, lb] = LOW.map(|key| ctx.own_uniform(node, key));
            let [hr, hg, hb] = HIGH.map(|key| ctx.own_uniform(node, key));
            format!(
                "    let color = {input};
    let size = {size};
    // Without a look the picture is as it was.
    if (size < 2.0) {{ return color; }}
    let low = vec3f({lr}, {lg}, {lb});
    let high = vec3f({hr}, {hg}, {hb});
    let at = clamp((unpremultiply(color).rgb - low) / (high - low), vec3f(0.0), vec3f(1.0));
    var look: vec3f;
    if ({cube} > 0.5) {{
        look = look_cube({sheet}, size, at);
    }} else {{
        look = look_curve({sheet}, {ACROSS}, size, at);
    }}
    return mix(color, premultiply(vec4f(look, color.a)), clamp({amount}, 0.0, 1.0));"
            )
        },
        ..OutputDef::EMPTY
    }],
    wgsl_utils: &[READ],
    options: &[
        OptionDef {
            key: FILE,
            label: "File",
            default: "",
            choices: &[],
            kind: OptionKind::Asset,
            accepts: Accepts::LOOK,
            brings: Some((LOOK, FROM_FILE)),
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: LOOK,
            label: "Look",
            default: READY[0].key,
            choices: LOOKS,
            kind: OptionKind::Runtime,
            in_region: true,
            ..OptionDef::EMPTY
        },
        SHOW_LOOKS,
    ],
    regions: &[Region::Looks],
    cpu: Some(CpuDef {
        create: || Box::new(ColorLook::new()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// Where a look comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Wanted {
    /// Its place in [`READY`].
    Ready(usize),
    File(PathBuf),
}

struct ColorLook {
    /// What `coming` is, so a tick can tell whether it still is the one chosen.
    wanted: Option<Wanted>,
    coming: Option<Look>,
    /// The last look that was read, which stays until the next one has been.
    shown: Option<Read>,
    /// Published until there is one, so the shader always has a texture.
    nothing: Arc<Frame>,
}

impl ColorLook {
    fn new() -> Self {
        Self {
            wanted: None,
            coming: None,
            shown: None,
            nothing: Arc::new(Frame {
                width: 1,
                height: 1,
                pixels: Pixels::Half(vec![0; 2]),
            }),
        }
    }
}

impl CpuNode for ColorLook {
    fn reset_in_place(&self) -> bool {
        true
    }

    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let wanted = match ctx.option(id, LOOK) {
            FROM_FILE => ctx.path(id, FILE).map(Wanted::File),
            key => looks::find(key).map(Wanted::Ready),
        };
        if self.wanted != wanted {
            self.coming = wanted.clone().map(|wanted| match wanted {
                Wanted::Ready(at) => Look::ready(at),
                Wanted::File(path) => Look::open(path),
            });
            self.wanted = wanted;
        }
        if let Some(coming) = &mut self.coming {
            coming.poll();
        }
        match &self.coming {
            Some(look) if look.working() => {}
            Some(look) => self.shown = look.read().cloned(),
            None => self.shown = None,
        }

        let Some(look) = &self.shown else {
            ctx.publish_frame(id, TABLE, Arc::clone(&self.nothing));
            ctx.publish(id, SIZE, 0.0);
            return;
        };
        ctx.publish_frame(id, TABLE, Arc::clone(&look.frame));
        ctx.publish(id, SIZE, look.size as f64);
        ctx.publish(id, CUBE, f64::from(look.form == Form::Cube));
        for (keys, color) in [(LOW, look.low), (HIGH, look.high)] {
            for (key, value) in keys.into_iter().zip(color) {
                ctx.publish(id, key, f64::from(value));
            }
        }
    }

    /// A render holds for the look as it was asked for, and is never made without it.
    fn waiting(&self) -> bool {
        self.coming.as_ref().is_some_and(Look::working)
    }

    fn error(&self) -> Option<String> {
        self.coming.as_ref()?.error().map(str::to_owned)
    }

    fn status(&self) -> Option<String> {
        self.waiting().then(|| "reading".to_owned())
    }

    fn debug(&self) -> Option<String> {
        let look = self.shown.as_ref()?;
        let kind = match look.form {
            Form::Cube => "cube",
            Form::Curve => "curves",
        };
        Some(format!("lut {kind} of {}", look.size))
    }
}
