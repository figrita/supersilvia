// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is read out of a list of colors: Pick Color, one of them and its numbers, and Split Colors,
//! the numbers of them all.
//!
//! A single color is a list of one, so Pick Color is also how a color becomes numbers without a trip
//! to the GPU. The numbers are those that [`decompose`](crate::nodes::decompose) reads out of a
//! picture, and are the color's own whatever its alpha.

use super::{at, cpu, list_out, number_out};
use crate::graph::NodeId;
use crate::graph::PortType::{ListColor, UniformColor};
use crate::nodes::{
    Category, Control, CpuNode, InputDef, NodeDef, OutputDef, OutputKind, TickContext,
    decompose::hsl,
};

const COLORS: InputDef = InputDef {
    key: "colors",
    label: "Colors",
    ty: ListColor,
    control: Control::None,
};

/// The numbers of a color, in the order [`numbers`] gives them.
const KEYS: [&str; 8] = [
    "luminosity",
    "lightness",
    "hue",
    "saturation",
    "red",
    "green",
    "blue",
    "alpha",
];

fn numbers(color: [f32; 4]) -> [f64; 8] {
    let [r, g, b, a] = color;
    let [h, s, l] = hsl(color);
    // A red a hair short of a whole turn is a red.
    let h = if h > 1.0 - 1e-5 { 0.0 } else { h };
    let luminosity = r * 0.2126 + g * 0.7152 + b * 0.0722;
    [luminosity, l, h, s, r, g, b, a].map(f64::from)
}

pub static PICK_COLOR: NodeDef = NodeDef {
    slug: "pickcolor",
    category: Category::Color,
    icon: "🍬",
    label: "Pick Color",
    tooltip: "One color of a list, and the numbers in it: how bright it is, its hue, its red. Index 0 \
              is the first, and one past the last wraps round to it. A color by itself is a list of \
              one.",
    inputs: &[
        COLORS,
        super::number_in(
            "index",
            "Index",
            Control::num(0.0, 0.0, (super::CAP - 1) as f32, 1.0, ""),
        ),
    ],
    outputs: &[
        OutputDef {
            key: "color",
            label: "Color",
            ty: UniformColor,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        number_out(KEYS[0], "Luminosity"),
        number_out(KEYS[1], "Lightness"),
        number_out(KEYS[2], "Hue"),
        number_out(KEYS[3], "Saturation"),
        number_out(KEYS[4], "Red"),
        number_out(KEYS[5], "Green"),
        number_out(KEYS[6], "Blue"),
        number_out(KEYS[7], "Alpha"),
    ],
    cpu: Some(cpu(|| Box::new(PickColor))),
    ..NodeDef::EMPTY
};

struct PickColor;

impl CpuNode for PickColor {
    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let color = {
            let colors = ctx.color_list(id, "colors");
            at(colors.len(), ctx.input(id, "index")).map(|i| colors[i])
        };
        let Some(color) = color else {
            // No colors have none to pick.
            ctx.withdraw_color(id, "color");
            for key in KEYS {
                ctx.withdraw(id, key);
            }
            return;
        };
        ctx.publish_color(id, "color", color);
        for (key, number) in KEYS.into_iter().zip(numbers(color)) {
            ctx.publish(id, key, number);
        }
    }
}

pub static SPLIT_COLORS: NodeDef = NodeDef {
    slug: "splitcolors",
    category: Category::Color,
    icon: "🍡",
    label: "Split Colors",
    tooltip: "The numbers in a list of colors, each a list with an item for every color: how bright \
              they are, their hues, their reds.",
    inputs: &[COLORS],
    outputs: &[
        list_out(KEYS[0], "Luminosity"),
        list_out(KEYS[1], "Lightness"),
        list_out(KEYS[2], "Hue"),
        list_out(KEYS[3], "Saturation"),
        list_out(KEYS[4], "Red"),
        list_out(KEYS[5], "Green"),
        list_out(KEYS[6], "Blue"),
        list_out(KEYS[7], "Alpha"),
    ],
    cpu: Some(cpu(|| Box::new(SplitColors))),
    ..NodeDef::EMPTY
};

struct SplitColors;

impl CpuNode for SplitColors {
    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let colors = ctx.color_list(id, "colors");
        let split: Vec<[f64; 8]> = colors.iter().map(|color| numbers(*color)).collect();
        for (nth, key) in KEYS.into_iter().enumerate() {
            ctx.publish_list(id, key, split.iter().map(|numbers| numbers[nth]));
        }
    }
}
