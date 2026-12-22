// SPDX-License-Identifier: AGPL-3.0-or-later

//! Formula and Color Formula: arithmetic typed rather than wired.
//!
//! The language, its limits and what it does about a number with no answer are
//! [`crate::formula`]'s. What is here is the two nodes around it.
//!
//! **Formula** is a number node like any in the Math family: dual, so one value a frame from
//! one value a frame, one per item from a list, and one per pixel from a field or from a formula
//! that asks where the pixel is. **Color Formula** is a picture, always, and reads up to four
//! others wherever the formula says.

use crate::compile::CompileContext;
use crate::formula::{Dialect, Edge, Grain, NOISE_UTILS, Program, Shader, UTILS};
use crate::graph::{NodeId, PortType};
use crate::nodes::noise::{LATTICE_HASH_WGSL, PERLIN3D_WGSL};
use crate::nodes::{Category, Control, InputDef, NodeDef, OutputDef, ValueDef, ValueKind};

/// The value both nodes keep their formula under.
pub const FORMULA_KEY: &str = "formula";

const NUMBERS: [&str; 4] = ["a", "b", "c", "d"];
/// How wide a pixel is of a picture with none of its own: one of the lines every size
/// in pixels is measured against.
const NO_PIXELS: f32 = 2.0 / crate::nodes::REFERENCE_HEIGHT;

/// The middle of the pixel a place is in, of a frame of `size` pixels, `on` for the frame's own
/// and no further. A place on the line between two is the one above or to the right of it, a
/// hundredth of a pixel short of the line counted as on it, so that rounding picks no side.
const PIXEL_UTIL: &str = "fn formulaPixel(p: vec2f, size: vec2u, on: bool) -> vec2f {
    let n = vec2f(size);
    let one = 2.0 / n.y;
    let edge = vec2f(n.x / n.y, 1.0);
    let k = floor((p + edge) / one + 0.01);
    return (select(k, clamp(k, vec2f(0.0), n - 1.0), on) + 0.5) * one - edge;
}";

const PICTURES: [&str; 4] = ["pic1", "pic2", "pic3", "pic4"];

const fn number(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: PortType::VaryingNumber,
        control: Control::num(0.0, -100.0, 100.0, 0.01, ""),
    }
}

const fn picture(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: PortType::VaryingColor,
        // Nothing, rather than black: a picture nobody cabled adds nothing to a sum.
        control: Control::color("#00000000"),
    }
}

/// Output `K` of a Formula.
const fn out<const K: usize>(key: &'static str, label: &'static str) -> OutputDef {
    OutputDef {
        key,
        label,
        ty: PortType::VaryingNumber,
        wgsl: |node, ctx, _func| body(node, ctx, K, Dialect::Number),
        eval: Some(|node, ctx| ctx.formula(node, K, &NUMBERS)),
        ..OutputDef::EMPTY
    }
}

pub static FORMULA: NodeDef = NodeDef {
    slug: "formula",
    category: Category::Math,
    icon: "🧮",
    label: "Formula",
    tooltip: "A number from a formula you type, such as sin(a * tau) * b. A to D are the \
              inputs, x and y are the pixel's place. A line like r = length(x, y) names a value \
              for the lines after it, the last line is the output, and out2 = ... fills Out 2. \
              For movement, cable a gear's Phase into A.",
    inputs: &[
        number("a", "A"),
        number("b", "B"),
        number("c", "C"),
        number("d", "D"),
    ],
    outputs: &[
        out::<0>("output", "Output"),
        out::<1>("out2", "Out 2"),
        out::<2>("out3", "Out 3"),
        out::<3>("out4", "Out 4"),
    ],
    values: &[ValueDef {
        key: FORMULA_KEY,
        label: "Formula",
        kind: ValueKind::Formula {
            rows: 4,
            default: "a + b",
            dialect: Dialect::Number,
        },
    }],
    wgsl_utils: &[UTILS],
    width: Some(248.0),
    resizable: true,
    ..NodeDef::EMPTY
};

pub static COLOR: NodeDef = NodeDef {
    slug: "colorformula",
    category: Category::Effect,
    icon: "🎨",
    label: "Color Formula",
    tooltip: "A picture from a formula you type. pic1(x, y) is Picture 1's color at a place, so \
              pic1(x + 0.1 * sin(y * 5 + a), y) bends it, and rgb(r, g, b) makes a color. A line \
              like c = pic1(x, y) names a value for the lines after it, and the last line is the \
              picture. For movement, cable a gear's Phase into A.",
    inputs: &[
        picture("pic1", "Picture 1"),
        picture("pic2", "Picture 2"),
        picture("pic3", "Picture 3"),
        picture("pic4", "Picture 4"),
        number("a", "A"),
        number("b", "B"),
        number("c", "C"),
        number("d", "D"),
    ],
    outputs: &[OutputDef {
        key: "output",
        label: "Output",
        ty: PortType::VaryingColor,
        wgsl: |node, ctx, _func| body(node, ctx, 0, Dialect::Color),
        ..OutputDef::EMPTY
    }],
    values: &[ValueDef {
        key: FORMULA_KEY,
        label: "Formula",
        kind: ValueKind::Formula {
            rows: 6,
            default: "pic1(x + 0.1 * sin(y * 5 + a * tau), y)",
            dialect: Dialect::Color,
        },
    }],
    wgsl_utils: &[UTILS],
    width: Some(280.0),
    resizable: true,
    ..NodeDef::EMPTY
};

/// The function of output `out`, from the steps of the formula that runs.
fn body(id: NodeId, ctx: &mut CompileContext<'_>, out: usize, dialect: Dialect) -> String {
    let program = ctx.node(id).and_then(|n| n.formula()).map_or_else(
        || Program::nothing(String::new()).into(),
        |f| std::sync::Arc::clone(f.program()),
    );
    if program.makes_noise() {
        ctx.util(LATTICE_HASH_WGSL);
        ctx.util(PERLIN3D_WGSL);
        ctx.util(NOISE_UTILS);
    }
    let code = program.code();
    program.wgsl(out, dialect, &mut Node { id, ctx, code })
}

/// A formula's way to its node's inputs.
struct Node<'c, 'g> {
    id: NodeId,
    ctx: &'c mut CompileContext<'g>,
    code: u64,
}

impl Shader for Node<'_, '_> {
    fn constant(&mut self, index: usize) -> String {
        self.ctx.formula_uniform(self.id, self.code, index)
    }

    fn input(&mut self, index: usize) -> String {
        self.ctx.input(self.id, NUMBERS[index], "uv")
    }

    fn picture(&mut self, index: usize, x: &str, y: &str, edge: Edge, grain: Grain) -> String {
        let key = PICTURES[index];
        let at = match edge {
            Edge::Mirror => format!("vec2f({x}, {y})"),
            Edge::Wrap => {
                let wide = self.ctx.frame_aspect(self.id, key);
                format!("formulaTile(vec2f({x}, {y}), {wide})")
            }
            Edge::Clamp => {
                let wide = self.ctx.frame_aspect(self.id, key);
                format!("clamp(vec2f({x}, {y}), vec2f(-{wide}, -1.0), vec2f({wide}, 1.0))")
            }
        };
        let size = match grain {
            Grain::Smooth => None,
            Grain::Pixel => self.ctx.frame_size(self.id, key),
        };
        let Some(size) = size else {
            return self.ctx.input(self.id, key, &at);
        };
        self.ctx.util(PIXEL_UTIL);
        let on = edge != Edge::Mirror;
        self.ctx
            .input(self.id, key, &format!("formulaPixel({at}, {size}, {on})"))
    }

    fn pixel_size(&mut self, index: usize) -> String {
        match self.ctx.frame_size(self.id, PICTURES[index]) {
            Some(size) => format!("2.0 / f32({size}.y)"),
            None => format!("{NO_PIXELS:?}"),
        }
    }
}
