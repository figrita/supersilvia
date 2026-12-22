// SPDX-License-Identifier: AGPL-3.0-or-later

//! A repeat's per-copy rows: where each copy sits, how it turns, how big it is on each axis,
//! and its color.
//!
//! **Copies vary on the repeat alone.** Whatever is upstream of a repeat is the same in every
//! copy; the repeat moves, turns, sizes and tints each copy by its own rows, under a **Per
//! copy** heading that folds. A copy number a node upstream could read was tried and lost: the
//! link that decided its value was drawn nowhere (docs/decisions.md, "Copies vary on the
//! repeat alone").
//!
//! **Each row is a list port with a knob.** A knob, or a single number cabled in, is a list of
//! one and reaches every copy alike. A list gives copy i an item of its own: on a repeat with a
//! count, item `floor(i · n / m)` for a list of n over m copies, so a list stretches across the
//! copies whatever its length; on an endless repeat, item `(x + y + z) mod n` of the cell's
//! coordinates, so the list cycles and each row starts one further along.
//!
//! **A picture's repeats take the same rows in two dimensions**: Offset X and Y, Turn, Scale X
//! and Y and Color, under the same keys and labels, so a row means the same thing on Tile as
//! on Repeat. A copy there reads its picture at its own uv moved, turned and divided
//! ([`PLACE_2D_WGSL`]), and what it reads is multiplied by the Color, a premultiplied color
//! whose alpha is the copy's opacity. A negative Scale flips the copy, which a solid's does
//! not: a list of 1 and −1 into Scale X mirrors every other copy.

use crate::compile::CompileContext;
use crate::graph::NodeId;
use crate::graph::PortType::{ListColor, ListNumber};
use crate::nodes::{Control, InputDef, OptionDef, OptionKind};

/// The heading the per-copy rows fold under: closed on a new node.
pub const HEADING: OptionDef =
    OptionDef::heading("perCopy", "Per copy", false, OptionKind::Presentation);

/// The row headings a repeat declares: the one [`HEADING`].
pub const ROW_HEADINGS: &[&str] = &[HEADING.key];

const fn row(key: &'static str, label: &'static str, control: Control) -> InputDef {
    InputDef {
        key,
        label,
        ty: ListNumber,
        control,
    }
}

pub const OFFSET_X: InputDef = row(
    "copyX",
    "Offset X",
    Control::num(0.0, -10.0, 10.0, 0.01, "⬓"),
);
pub const OFFSET_Y: InputDef = row(
    "copyY",
    "Offset Y",
    Control::num(0.0, -10.0, 10.0, 0.01, "⬓"),
);
pub const OFFSET_Z: InputDef = row(
    "copyZ",
    "Offset Z",
    Control::num(0.0, -10.0, 10.0, 0.01, "⬓"),
);
pub const TURN: InputDef = row("copyTurn", "Turn", Control::turn(0.0, -1.0, 1.0, 0.001));
pub const SCALE_X: InputDef = row(
    "copyScaleX",
    "Scale X",
    Control::num(1.0, 0.0, 4.0, 0.01, "x"),
);
pub const SCALE_Y: InputDef = row(
    "copyScaleY",
    "Scale Y",
    Control::num(1.0, 0.0, 4.0, 0.01, "x"),
);
pub const SCALE_Z: InputDef = row(
    "copyScaleZ",
    "Scale Z",
    Control::num(1.0, 0.0, 4.0, 0.01, "x"),
);
pub const COLOR: InputDef = InputDef {
    key: "copyColor",
    label: "Color",
    ty: ListColor,
    control: Control::color("#ffffffff"),
};

/// A solid repeat's rows, in the order the node draws them.
pub const ROWS_3D: [InputDef; 8] = [
    OFFSET_X, OFFSET_Y, OFFSET_Z, TURN, SCALE_X, SCALE_Y, SCALE_Z, COLOR,
];

/// A picture's repeat's rows, in the order the node draws them.
pub const ROWS_2D: [InputDef; 6] = [OFFSET_X, OFFSET_Y, TURN, SCALE_X, SCALE_Y, COLOR];

/// Whether an input folds under the Per copy heading: a row of either set.
pub fn is_row(key: &str) -> bool {
    ROWS_3D.iter().chain(&ROWS_2D).any(|r| r.key == key)
}

/// A count row: how many copies, a knob, or a list whose length is the count.
pub const fn count(key: &'static str, label: &'static str, default: f32, max: f32) -> InputDef {
    row(key, label, Control::num(default, 1.0, max, 1.0, ""))
}

/// A count row whose knob stops at `min` rather than at one.
pub const fn count_from(
    key: &'static str,
    label: &'static str,
    default: f32,
    min: f32,
    max: f32,
) -> InputDef {
    row(key, label, Control::num(default, min, max, 1.0, ""))
}

/// The count on a count row, as an `f32` expression: a list's length where one is cabled in,
/// and otherwise the knob or the number cabled in.
pub fn count_of(ctx: &mut CompileContext, node: NodeId, key: &'static str) -> String {
    match ctx.list_input(node, key) {
        Some(stem) => format!("{stem}_len()"),
        None => ctx.input(node, key, "p"),
    }
}

/// Which item of a list a copy reads.
#[derive(Clone, Copy)]
pub enum Item<'a> {
    /// Copy `index` of `count`, both `f32` expressions: the list stretched over the copies.
    Counted { index: &'a str, count: &'a str },
    /// A copy of an endless repeat, `sum` the `f32` sum of its cell's coordinates: the list
    /// cycled, each row one item further along than the last.
    Endless { sum: &'a str },
}

/// One copy's rows as WGSL expressions: `offset` and `scale` a `vec3f`, `turn` an `f32` in
/// turns, `color` the `vec3f` its color is multiplied by.
pub struct Copy {
    pub offset: String,
    pub turn: String,
    pub scale: String,
    pub color: String,
}

/// The most any copy's rows move, size and turn it, for how far a copy can reach: the largest
/// magnitude of each Offset and each Scale as `vec3f`s, and whether any copy is turned as a
/// `bool`, in WGSL. A list gives its largest item, a knob or a number its own.
pub fn extremes(ctx: &mut CompileContext, node: NodeId) -> (String, String, String) {
    let mut most = |key: &'static str| match ctx.list_input(node, key) {
        Some(stem) => format!("{stem}_most()"),
        None => format!("abs({})", ctx.input(node, key, "p")),
    };
    let offset = format!(
        "vec3f({}, {}, {})",
        most(OFFSET_X.key),
        most(OFFSET_Y.key),
        most(OFFSET_Z.key)
    );
    let scale = format!(
        "vec3f({}, {}, {})",
        most(SCALE_X.key),
        most(SCALE_Y.key),
        most(SCALE_Z.key)
    );
    let turned = format!("{} > 0.0", most(TURN.key));
    (offset, scale, turned)
}

/// One row's value for the copy `item` names, `fallback` where its list is empty.
fn value(
    ctx: &mut CompileContext,
    node: NodeId,
    key: &'static str,
    item: Item<'_>,
    fallback: &str,
) -> String {
    let Some(stem) = ctx.list_input(node, key) else {
        return ctx.input(node, key, "p");
    };
    format!("{stem}_at({}, {fallback})", at(ctx, &stem, item))
}

/// The item of a list `n` long that copy `i` of `m` reads: [`crate::nodes::list::stretch`] in
/// WGSL. In integers, where the quotient is exact: WGSL lets an `f32` division miss by 2.5 ULP,
/// and one that lands under a whole quotient reads the item before. A count a cable leaves
/// between two whole numbers is as many copies as it starts, a thousandth of a copy being none.
/// Past the count where the product still fits a `u32`, the division is an `f32`'s, as the
/// copy's own number is by then.
pub const STRETCH_WGSL: &str = "fn list_stretch(i: f32, m: f32, n: f32) -> f32 {
    let copies = u32(max(ceil(m - 1.0e-3), 1.0));
    if (copies > 4194303u) { return floor(i / m * n); }
    let copy = min(u32(max(i + 1.0e-3, 0.0)), copies);
    return f32(copy * u32(n) / copies);
}";

/// The item of a list `n` long that the cell numbered `sum` of an endless repeat reads: `sum`
/// round `n`, above zero. The quotient is at most one out while `sum` is within four million of
/// zero, where the product and the difference of two whole `f32`s are exact, so the remainder is
/// put right by one `n` either way. In `f32`s, since a fold runs this at every step of a march
/// and an integer's conversion there costs a quarter of the frame.
pub const CYCLE_WGSL: &str = "fn list_cycle(sum: f32, n: f32) -> f32 {
    let items = max(n, 1.0);
    let left = sum - items * floor(sum / items);
    return select(select(left, left - items, left >= items), left + items, left < 0.0);
}";

/// The index expression of the item `item` names, in a list whose stem is `stem`.
fn at(ctx: &mut CompileContext, stem: &str, item: Item<'_>) -> String {
    match item {
        Item::Counted { index, count } => {
            ctx.util(STRETCH_WGSL);
            format!("list_stretch({index}, {count}, {stem}_len())")
        }
        Item::Endless { sum } => {
            ctx.util(CYCLE_WGSL);
            format!("list_cycle({sum}, {stem}_len())")
        }
    }
}

/// Every row's value for one copy.
pub fn read(ctx: &mut CompileContext, node: NodeId, item: Item<'_>) -> Copy {
    let mut v = |key, fallback| value(ctx, node, key, item, fallback);
    let offset = format!(
        "vec3f({}, {}, {})",
        v(OFFSET_X.key, "0.0"),
        v(OFFSET_Y.key, "0.0"),
        v(OFFSET_Z.key, "0.0")
    );
    let turn = v(TURN.key, "0.0");
    let scale = format!(
        "max(vec3f({}, {}, {}), vec3f(1.0e-4))",
        v(SCALE_X.key, "1.0"),
        v(SCALE_Y.key, "1.0"),
        v(SCALE_Z.key, "1.0")
    );
    let color = match ctx.list_input(node, COLOR.key) {
        Some(stem) => format!("{stem}_at({}, vec4f(1.0)).rgb", at(ctx, &stem, item)),
        None => format!("{}.rgb", ctx.input(node, COLOR.key, "p")),
    };
    Copy {
        offset,
        turn,
        scale,
        color,
    }
}

/// The statements that measure one copy's input, the solid on `key`, from the copy's own point
/// `q`: the point moved by the offset and turned about y as `m`, the copy's scale as `sc`, the
/// input's distance and color as `r`, and the factor its distance is multiplied back by as `k`.
/// A shape that can take a scale exactly (`NodeDef::scaled`) is measured at the copy's size,
/// and `k` is one, so a copy squashed flat stays its own shape; any other input is measured at
/// the point divided by the scale, and `k` is the smallest scale, a bound — near a copy
/// squashed flat it says the surface is nearer than it is, so the march creeps up to the
/// copy's whole box. `frame` writes a vector of the copy's frame in the input's.
pub fn evaluate(
    ctx: &mut CompileContext,
    node: NodeId,
    copy: &Copy,
    key: &'static str,
    frame: impl Fn(&str) -> String,
) -> String {
    let lead = format!(
        "        let sc = {scale};
        var m = q - {offset};
        let mt = sd_rot2(m.xz, -({turn}) * 6.2831853);
",
        scale = copy.scale,
        offset = copy.offset,
        turn = copy.turn,
    );
    if let Some(scaled) = ctx.solid_scaled(node, key) {
        return format!(
            "{lead}        m = vec3f(mt.x, m.y, mt.y);
        let k = 1.0;
        let r = {scaled}({}, abs({}));
",
            frame("m"),
            frame("sc")
        );
    }
    let inner = ctx.input(node, key, &frame("m"));
    format!(
        "{lead}        m = vec3f(mt.x, m.y, mt.y) / sc;
        let k = min(sc.x, min(sc.y, sc.z));
        let r = {inner};
"
    )
}

/// The statements that measure a listed copy's input, the solid on `key`, from `w`, the point
/// in the copy's frame on the input's axes, and `sc`, the copy's scale on them: `r` and `k` as
/// [`evaluate`] writes them, a shape that takes a scale asked at the copy's size.
pub fn evaluate_listed(ctx: &mut CompileContext, node: NodeId, key: &'static str) -> String {
    if let Some(scaled) = ctx.solid_scaled(node, key) {
        return format!("            let r = {scaled}(w, sc);\n            let k = 1.0;\n");
    }
    let inner = ctx.input(node, key, "(w / sc)");
    format!("            let r = {inner};\n            let k = min(sc.x, min(sc.y, sc.z));\n")
}

/// One copy's rows in two dimensions as WGSL expressions: `offset` and `scale` a `vec2f`,
/// `turn` an `f32` in turns, `color` the premultiplied `vec4f` the copy's picture is
/// multiplied by.
pub struct Copy2 {
    pub offset: String,
    pub turn: String,
    pub scale: String,
    pub color: String,
}

/// Every row's value for one copy of a picture's repeat.
pub fn read_2d(ctx: &mut CompileContext, node: NodeId, item: Item<'_>) -> Copy2 {
    let mut v = |key, fallback| value(ctx, node, key, item, fallback);
    let offset = format!(
        "vec2f({}, {})",
        v(OFFSET_X.key, "0.0"),
        v(OFFSET_Y.key, "0.0")
    );
    let turn = v(TURN.key, "0.0");
    let scale = format!(
        "vec2f({}, {})",
        v(SCALE_X.key, "1.0"),
        v(SCALE_Y.key, "1.0")
    );
    let color = match ctx.list_input(node, COLOR.key) {
        Some(stem) => format!("{stem}_at({}, vec4f(1.0))", at(ctx, &stem, item)),
        None => ctx.input(node, COLOR.key, "uv"),
    };
    Copy2 {
        offset,
        turn,
        scale,
        color,
    }
}

/// The statements that bind one copy's rows, each read once, to `copyOffset`, `copyTurn`,
/// `copyScale` and `copyTint`, every line indented by `indent`.
pub fn bind_2d(copy: &Copy2, indent: &str) -> String {
    format!(
        "{indent}let copyOffset = {};
{indent}let copyTurn = {};
{indent}let copyScale = {};
{indent}let copyTint = {};
",
        copy.offset, copy.turn, copy.scale, copy.color
    )
}

/// Where a copy reads its picture: its own uv `q`, measured from the copy's center, moved by
/// the offset, turned by −Turn about that center and divided by the scale on each axis. A
/// scale nearer zero than 10⁻⁴ is held there with its sign, so a copy shrinks to a point
/// rather than dividing by zero, and a negative one flips the copy.
pub const PLACE_2D_WGSL: &str =
    "fn percopy_place2(q: vec2f, offset: vec2f, turn: f32, scale: vec2f) -> vec2f {
    let a = -turn * 6.2831853;
    let c = cos(a);
    let s = sin(a);
    let t = q - offset;
    let held = select(vec2f(1.0e-4), vec2f(-1.0e-4), scale < vec2f(0.0));
    let sc = select(held, scale, abs(scale) > vec2f(1.0e-4));
    return vec2f(c * t.x - s * t.y, s * t.x + c * t.y) / sc;
}";

/// The call that places a bound copy's own uv `q`: [`PLACE_2D_WGSL`] over the names
/// [`bind_2d`] gives.
pub fn place_2d(q: &str) -> String {
    format!("percopy_place2({q}, copyOffset, copyTurn, copyScale)")
}

/// Fill every `{key}` hole in `src` naming one of `node`'s number or color inputs, sampled at
/// the uv `at` names for it and at `uv` otherwise. A list row is never a hole: [`read_2d`]
/// reads it, since a list has no function a hole could call.
pub fn fill_2d(node: NodeId, ctx: &mut CompileContext, src: &str, at: &[(&str, &str)]) -> String {
    let Some(def) = ctx.node(node).map(|n| n.def) else {
        return src.to_string();
    };
    let mut out = src.to_string();
    for input in def.inputs {
        let hole = ["{", input.key, "}"].concat();
        if input.ty.is_list() || !out.contains(&hole) {
            continue;
        }
        let uv = at
            .iter()
            .find(|(key, _)| *key == input.key)
            .map_or("uv", |(_, uv)| *uv);
        let expr = ctx.input(node, input.key, uv);
        out = out.replace(&hole, &expr);
    }
    out
}
