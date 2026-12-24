// SPDX-License-Identifier: AGPL-3.0-or-later

//! The handles on a clip's mask: the shape a node of its patch cuts the picture with
//! ([`NodeDef::outline`](crate::nodes::NodeDef::outline)), laid over the picture as the clip is.
//!
//! What they turn is the node's own numbers, so a drag here is a drag of its rows. A number with a
//! cable in it is not a hand's to turn: the shape is drawn where the cable has it, and has no handle
//! for that. An effect after the mask that moves the picture is not followed.

use super::{
    Guide, HANDLE, HIT, Lying, STALK, TURN_REACH, answered, caught, line, lit, pointer, reachable,
    ruled, size_of, square, tidy,
};
use crate::command::Command;
use crate::graph::{ControlValue, NodeId, PortRef};
use crate::nodes::{Lines, Outline};
use crate::timeline::Clip;
use crate::ui::theme::Theme;
use crate::ui::timeline::{Desk, Drawn, View};
use eframe::egui::{Color32, Id, Key, Modifiers, Pos2, Rect, Shape, Stroke, Ui, Vec2, vec2};
use std::collections::{HashSet, VecDeque};
use std::f32::consts::TAU;

/// How far from a shape's edge the handle of its feather stands, past the feather itself.
const STAND: f32 = 20.0;

/// What a hand has hold of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Grip {
    Middle,
    /// Its width and its height, by the same share.
    Corner,
    /// One of them, and which way out the side is.
    Side(usize, f32),
    Turn,
    /// Out from the edge, or in where there is no room outside, which is -1.
    Feather(f32),
}

/// A clip's mask as it lies on screen.
#[derive(Debug, Clone)]
pub(super) struct Cut {
    node: NodeId,
    outline: &'static Outline,
    lying: Lying,
    /// Points on screen to one of the picture's own coordinates, along its sides: less than 0
    /// across one that is mirrored.
    unit: Vec2,
    /// Right of the picture's middle, and up from it.
    at: Vec2,
    size: [f32; 2],
    turn: f32,
    feather: f32,
    sized: [bool; 2],
    lines: Lines,
    /// The inputs of it that a cable turns.
    cabled: Vec<&'static str>,
}

/// The node in this clip's patch that cuts a shape out of the picture, the last on the way to its
/// Output.
fn cutting(view: &View<'_>, clip: &Clip) -> Option<(NodeId, &'static Outline)> {
    let (mut on, mut seen) = (VecDeque::from([clip.patch()?]), HashSet::new());
    while let Some(id) = on.pop_front() {
        if let Some(outline) = view.graph.get(id)?.def.outline {
            return Some((id, outline));
        }
        let from = view
            .graph
            .cables_into(id)
            .iter()
            .map(|cable| cable.from.node);
        on.extend(from.filter(|id| seen.insert(*id)));
    }
    None
}

/// Whether this clip has a mask with handles to it: one that is not moved by a field, which is no
/// one shape.
pub(super) fn is_on(view: &View<'_>, clip: &Clip) -> bool {
    let varies = |id, key| {
        let from = view.graph.source_of(PortRef::new(id, key));
        let port = from.and_then(|from| view.graph.get(from.node)?.output(from.key));
        port.is_some_and(|port| port.ty.is_varying())
    };
    cutting(view, clip).is_some_and(|(id, outline)| {
        let keys = outline.place.into_iter().chain(outline.size);
        let mut keys = keys.chain([outline.turn, outline.feather]);
        !keys.any(|key| varies(id, key))
    })
}

impl Cut {
    /// The mask of `clip`, whose picture is `lying` there. `None` where it has none that
    /// [`is_on`], or a cable into it has said nothing yet.
    pub(super) fn of(view: &View<'_>, clip: &Clip, lying: Lying) -> Option<Self> {
        let (id, outline) = cutting(view, clip).filter(|_| is_on(view, clip))?;
        let node = view.graph.get(id)?;
        let source = |key| view.graph.source_of(PortRef::new(id, key));
        let read = |key: &'static str| match (source(key), node.controls.get(key)) {
            (Some(from), _) => view.frame.uniforms.get(from).map(|v| v as f32),
            (None, Some(ControlValue::Float(v))) => Some(*v),
            _ => None,
        };
        let ((w, h), _) = size_of(clip, view)?;
        let across = lying.half.x / (w as f32 / h.max(1) as f32);
        let [right, up] = outline.place;
        let inputs = node.inputs.iter().map(|port| port.key);
        Some(Self {
            node: id,
            outline,
            lying,
            unit: vec2(if lying.mirror { -across } else { across }, lying.half.y),
            at: vec2(read(right)?, read(up)?),
            size: [read(outline.size[0])?, read(outline.size[1])?],
            turn: read(outline.turn)?,
            feather: read(outline.feather)?.max(0.0),
            sized: (outline.sized)(node),
            lines: (outline.lines)(node, &|key| read(key).unwrap_or(0.0)),
            cabled: inputs.filter(|key| source(key).is_some()).collect(),
        })
    }

    /// A place about the shape's own middle, before its turn, on screen.
    fn seen(&self, [x, y]: [f32; 2]) -> Pos2 {
        let (sin, cos) = (self.turn * TAU).sin_cos();
        let (right, up) = (x * cos + y * sin, y * cos - x * sin);
        let at = (self.at + vec2(right, up)) * vec2(self.unit.x, -self.unit.y);
        self.lying.seen(at.to_pos2())
    }

    /// A way across the screen in the picture's coordinates: right, and up.
    fn within(&self, way: Vec2) -> Vec2 {
        self.lying.along(way) / vec2(self.unit.x, -self.unit.y)
    }

    /// A way across the screen along the shape's own sides.
    fn along(&self, way: Vec2) -> [f32; 2] {
        let (sin, cos) = (self.turn * TAU).sin_cos();
        let Vec2 { x, y } = self.within(way);
        [x * cos - y * sin, x * sin + y * cos]
    }

    fn free(&self, keys: &[&'static str]) -> bool {
        !keys.iter().any(|key| self.cabled.contains(key))
    }

    /// Half of its width and of its height, where it has them.
    fn half(&self) -> [f32; 2] {
        [0, 1].map(|i| {
            if self.sized[i] {
                self.size[i] * 0.5
            } else {
                0.0
            }
        })
    }

    /// What a hand has of it that takes the picture anywhere.
    pub(super) fn middle(&self) -> Option<Grip> {
        self.free(&self.outline.place).then_some(Grip::Middle)
    }

    /// The shape and its handles, drawn and answered: the one just pressed, and where.
    pub(super) fn show(&self, ui: &Ui, id: Id, area: Rect, theme: &Theme) -> Option<(Grip, Pos2)> {
        let painter = ui.painter();
        let inside = painter.with_clip_rect(self.lying.bounds().intersect(area));
        let whole = Stroke::new(1.0, theme.text_muted());
        painter.add(Shape::closed_line(self.lying.corners().to_vec(), whole));
        let [w, h] = self.half();
        if self.sized == [true; 2] {
            let round = [[-w, h], [w, h], [w, -h], [-w, -h]].map(|at| self.seen(at));
            inside.add(Shape::closed_line(round.to_vec(), whole));
        }
        for points in &self.lines {
            let points: Vec<Pos2> = points.iter().map(|at| self.seen(*at)).collect();
            let under = Stroke::new(3.0, Color32::from_black_alpha(110));
            inside.add(Shape::line(points.clone(), under));
            inside.add(Shape::line(points, Stroke::new(1.0, theme.text_primary())));
        }

        let mut taken = None;
        let mut take = |grip: Grip, name: &str, at: Pos2, way: Option<Vec2>| {
            let (handle, pressed) = answered(ui, id, &format!("mask {name}"), at, way);
            taken = pressed.map(|from| (grip, from)).or(taken);
            lit(&handle)
        };
        let middle = self.seen([0.0; 2]);
        // The sides it has are never so near its middle that one handle is in the way of the next.
        let room = [self.unit.x.abs(), self.unit.y].map(|unit| HIT / unit.max(1.0));
        let w = if self.sized[0] { w.max(room[0]) } else { w };
        let h = if self.sized[1] { h.max(room[1]) } else { h };
        let up = (self.seen([0.0, 1.0]) - middle).normalized();
        // Out from an edge, or in where there is no room outside.
        let stands = |at: Pos2, way: Vec2| {
            let out = area.shrink(HANDLE).contains(at + way);
            if out {
                (at + way, 1.0)
            } else {
                (at - way, -1.0)
            }
        };
        let ink = |on: bool| {
            if on {
                theme.primary()
            } else {
                theme.text_primary()
            }
        };
        let edge = Stroke::new(1.0, theme.edge());

        if self.middle().is_some() {
            let on = take(Grip::Middle, "middle", middle, Some(Vec2::ZERO));
            painter.circle(middle, HANDLE * 0.4, ink(on), edge);
        }
        if self.free(&[self.outline.turn]) {
            let top = reachable(self.seen([0.0, h]), middle, area);
            let (knob, _) = stands(top, up * STALK);
            line(painter, [top, knob], theme);
            let on = take(Grip::Turn, "turn", knob, None);
            painter.circle(knob, HANDLE * 0.6, ink(on), edge);
        }
        if self.free(&[self.outline.feather]) {
            // As far out as the feather goes, so it follows the hand that has it.
            let foot = reachable(self.seen([0.0, -h]), middle, area);
            let out = self.feather * 0.5 * self.unit.y + STAND;
            let (knob, side) = stands(foot, -up * out);
            line(painter, [foot, knob], theme);
            let on = take(Grip::Feather(side), "feather", knob, Some(up));
            painter.circle(knob, HANDLE * 0.6, theme.edge(), Stroke::new(2.0, ink(on)));
        }
        for (axis, name, out) in [
            (0, "left", -1.0),
            (0, "right", 1.0),
            (1, "bottom", -1.0),
            (1, "top", 1.0),
        ] {
            if self.sized[axis] && self.free(&[self.outline.size[axis]]) {
                let at = if axis == 0 {
                    [w * out, 0.0]
                } else {
                    [0.0, h * out]
                };
                let at = reachable(self.seen(at), middle, area);
                let on = take(Grip::Side(axis, out), name, at, Some(at - middle));
                square(painter, at, on, theme);
            }
        }
        if self.sized == [true; 2] && self.free(&self.outline.size) {
            for (name, x, y) in [
                ("top left", -w, h),
                ("top right", w, h),
                ("bottom right", w, -h),
                ("bottom left", -w, -h),
            ] {
                let at = reachable(self.seen([x, y]), middle, area);
                let on = take(Grip::Corner, name, at, Some(at - middle));
                square(painter, at, on, theme);
            }
        }
        taken
    }
}

/// A drag of a mask, worked out from the mask as it was under the press.
#[derive(Debug, Clone)]
pub(super) struct Hold {
    grip: Grip,
    cut: Cut,
    from: Pos2,
    last: Pos2,
    /// How far the pointer has gone round since the press, in turns.
    turned: f32,
}

impl Hold {
    pub(super) fn new(grip: Grip, cut: Cut, from: Pos2) -> Self {
        Self {
            grip,
            cut,
            from,
            last: from,
            turned: 0.0,
        }
    }

    /// The inputs the drag sets, and what they come to with the pointer at `at`. The same inputs
    /// from the press to the release, so all of it is one step.
    fn to(&mut self, at: Pos2, catching: bool) -> (Vec<(&'static str, f32)>, Vec<Guide>) {
        let Self { cut, from, .. } = self;
        let by = at - *from;
        let outline = cut.outline;
        let lines: &[f32] = if catching { &[0.0] } else { &[] };
        match self.grip {
            Grip::Middle => {
                // On the picture's own middle, up and across.
                let place = cut.at * cut.unit;
                let went = cut.within(by) * cut.unit;
                let (x, upright) = caught(&[place.x], went.x, lines);
                let (y, level) = caught(&[place.y], went.y, lines);
                let to = [
                    tidy((place.x + x) / cut.unit.x, upright.is_some()),
                    tidy((place.y + y) / cut.unit.y, level.is_some()),
                ];
                let middle = cut.lying.middle;
                let upright = upright.map(|_| Guide::Upright(middle.x));
                let level = level.map(|_| Guide::Level(middle.y));
                let guides = upright.into_iter().chain(level);
                let guides = guides.filter(|_| cut.lying.turn == 0.0).collect();
                (outline.place.into_iter().zip(to).collect(), guides)
            }
            Grip::Corner => {
                let middle = cut.seen([0.0; 2]);
                let arm = *from - middle;
                let part = (at - middle).dot(arm) / arm.length_sq().max(1.0);
                let to = cut.size.map(|side| tidy(side * part.max(0.0), false));
                (outline.size.into_iter().zip(to).collect(), Vec::new())
            }
            Grip::Side(axis, out) => {
                // Both sides of it go, since it is about its middle. It catches where it is as wide
                // as it is high.
                let unit = [cut.unit.x.abs(), cut.unit.y][axis].max(1.0);
                let (half, other) = (cut.size[axis] * 0.5, cut.size[1 - axis] * 0.5);
                let even = catching && cut.sized[1 - axis];
                let lines: &[f32] = if even { &[other * unit] } else { &[] };
                let (went, line) = caught(&[half * unit], cut.along(by)[axis] * out * unit, lines);
                let to = tidy(((half + went / unit) * 2.0).max(0.0), line.is_some());
                (vec![(outline.size[axis], to)], Vec::new())
            }
            Grip::Turn => {
                let middle = cut.seen([0.0; 2]);
                let angle = |at: Pos2| (at - middle).angle() / TAU;
                let more = angle(at) - angle(self.last);
                self.turned += more - more.round();
                self.last = at;
                // The screen's angles go with the clock, as a node's do, but in a picture mirrored.
                let turned = if cut.lying.mirror {
                    -self.turned
                } else {
                    self.turned
                };
                let to = cut.turn + turned;
                let eighth = (to * 8.0).round() / 8.0;
                let near = catching && (to - eighth).abs() <= TURN_REACH;
                (
                    vec![(outline.turn, tidy(if near { eighth } else { to }, false))],
                    Vec::new(),
                )
            }
            Grip::Feather(out) => {
                let to = cut.feather - cut.along(by)[1] * out * 2.0;
                (
                    vec![(outline.feather, tidy(to.max(0.0), false))],
                    Vec::new(),
                )
            }
        }
    }
}

/// Go on with the drag there is.
pub(super) fn drag(ui: &Ui, desk: &mut Desk, view: &View<'_>, on: Rect, out: &mut Drawn) {
    let (Some(mut hold), Some((at, down, free))) = (desk.viewer.cutting.take(), pointer(ui)) else {
        return;
    };
    let node = hold.cut.node;
    let was = |key| match view.graph.get(node)?.controls.get(key)? {
        ControlValue::Float(v) => Some(*v),
        ControlValue::Color(_) => None,
    };
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        let (values, _) = Hold::new(hold.grip, hold.cut.clone(), hold.from).to(hold.from, false);
        out.effects.cancel_control = values.first().map(|(key, began)| (node, *key, *began));
        return;
    }
    if let Some(at) = at {
        let (values, guides) = hold.to(at, desk.catching && !free);
        if down {
            ruled(ui.painter(), on, &guides, view.theme);
        }
        if values.iter().any(|(key, to)| was(key) != Some(*to)) {
            let values = values.into_iter();
            let values = values
                .map(|(key, to)| (key, ControlValue::Float(to)))
                .collect();
            let set = Command::SetControls { node, values };
            out.effects.commands.push(set);
        }
    }
    if down {
        desk.viewer.cutting = Some(hold);
    }
}
