// SPDX-License-Identifier: AGPL-3.0-or-later

//! The picture at the playhead, and the handles on the clip selected.
//!
//! The handles are laid by [`Timeline::shot`] and [`Shot::half`](crate::timeline::Shot::half),
//! which the picture itself is drawn by, so they are on its edges whatever its fit, its shape and
//! its turn. **A drag answers from where it began**: each frame of one is worked out from the
//! timeline as it was under the press and from where the pointer is, never from the frame before.

mod landing;
mod mask;
mod safe;
mod scopes;

use super::{Desk, Drawn, View, letterbox, node_ctx};
use crate::render::Fit;
use crate::timeline::edit::{Edit, setting};
use crate::timeline::{Clip, ClipId, Frames, Knob, Picture, RowKind, Source, Timeline};
use crate::ui::theme::{self, Theme};
use crate::ui::{Thumbnail, accessible, canvas, cursor, node_widget};
use eframe::egui::{
    Align2, Color32, CursorIcon, Id, Key, Modifiers, Painter, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, WidgetType, pos2, vec2,
};
use std::collections::{BTreeSet, HashMap};
use std::f32::consts::TAU;
use std::sync::Arc;

/// What the handles do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Handles {
    #[default]
    Move,
    /// They cut the picture's sides instead of scaling it.
    Crop,
    /// They cut one that is cut already, and move any other. This is how a layout leaves them:
    /// what is over in a cell is slid there, and words put over it are still moved and scaled.
    Follow,
    /// They lay the shape a mask cuts the picture with, and move one that has none.
    Mask,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Viewer {
    pub(super) handles: Handles,
    /// What to keep clear of the frame's edges is drawn over it.
    safe: bool,
    scopes: scopes::Scopes,
    hold: Option<Hold>,
    cutting: Option<mask::Hold>,
}

impl Viewer {
    /// Whether a clip is in the hand, or its mask.
    pub(super) fn holds(&self) -> bool {
        self.hold.is_some() || self.cutting.is_some()
    }

    /// Whether the handles cut this clip, with the playhead on `now`.
    pub(super) fn crops(&self, clip: &Clip, now: Frames) -> bool {
        match self.handles {
            Handles::Move | Handles::Mask => false,
            Handles::Crop => true,
            Handles::Follow => is_cut(clip, now),
        }
    }

    /// Whether the handles lay this clip's mask. `None` where it has none.
    pub(super) fn masks(&self, view: &View<'_>, clip: &Clip) -> Option<bool> {
        mask::is_on(view, clip).then_some(self.handles == Handles::Mask)
    }

    /// What a hand has of a clip that it takes by its middle. One with nothing cut from it has
    /// nothing to slide.
    fn middle(&self, clip: &Clip, now: Frames) -> Grip {
        if self.crops(clip, now) && is_cut(clip, now) {
            Grip::Slide
        } else {
            Grip::Middle
        }
    }
}

/// Whether anything is cut from a clip's picture on the frame of it nearest to `now`.
fn is_cut(clip: &Clip, now: Frames) -> bool {
    let at = now.clamp(clip.start, clip.end() - 1);
    let cuts = [Knob::Left, Knob::Right, Knob::Top, Knob::Bottom];
    cuts.iter().any(|knob| clip.knob(*knob, at) > 0.0)
}

/// The space round the frame, and the strip under it for its size.
const MARGIN: f32 = 12.0;
const FOOT: f32 = 20.0;
/// A handle's side as it is drawn, and as a hand has it.
const HANDLE: f32 = 7.0;
const HIT: f32 = 16.0;
/// How far from the picture's edge the turning handle stands.
const STALK: f32 = 22.0;
/// How near an edge comes to a line before it catches on it, in points.
const REACH: f32 = 6.0;
/// How near an eighth of a turn catches, in turns.
const TURN_REACH: f32 = 0.008;
/// The least of a picture a cut leaves, as a share of it.
const LEFT: f32 = 0.01;

/// What a hand has hold of.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Grip {
    Middle,
    /// The picture under its cut, which stays where it is.
    Slide,
    Corner,
    Turn,
    /// These sides of it: the left or the right, and the top or the bottom.
    Sides(Option<Side>, Option<Side>),
}

/// The one a side of the picture is as it is seen, lower on its axis or higher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Low,
    High,
}

impl Side {
    fn of<T>(self, low: T, high: T) -> T {
        match self {
            Self::Low => low,
            Self::High => high,
        }
    }
}

#[derive(Debug, Clone)]
struct Hold {
    grip: Grip,
    id: ClipId,
    began: Arc<Timeline>,
    /// Where the press was.
    from: Pos2,
    /// Where the pointer was last, and how far it has gone round since the press, in turns: a
    /// hand may go round more than once.
    last: Pos2,
    turned: f32,
}

/// A clip's picture as it lies on screen, in points.
#[derive(Debug, Clone, Copy)]
struct Lying {
    middle: Pos2,
    /// Half of the whole picture, before anything is cut from it.
    half: Vec2,
    /// Counter-clockwise, in turns.
    turn: f32,
    /// Cut from the left, the right, the top and the bottom as they are seen.
    cut: [f32; 4],
    mirror: bool,
}

impl Lying {
    /// `clip` on `now`, in a frame drawn at `on`. `None` for words that have not been drawn.
    fn of(clip: &Clip, now: Frames, view: &View<'_>, on: Rect) -> Option<Self> {
        // Which texture it is has no part in where it goes.
        let mut shot = Timeline::shot(clip, now, Picture::Output(view.node));
        let unit = on.height() * 0.5;
        let (size, fine) = size_of(clip, view)?;
        shot.fine = fine;
        let half = shot.half(size, view.timeline.frame);
        let [left, right, top, bottom] = shot.crop;
        Some(Self {
            middle: on.center() + vec2(shot.at[0], -shot.at[1]) * unit,
            half: Vec2::from(half) * unit,
            turn: shot.turn,
            cut: if shot.mirror {
                [right, left, top, bottom]
            } else {
                [left, right, top, bottom]
            },
            mirror: shot.mirror,
        })
    }

    /// What is left of it, about its middle and before its turn.
    fn left(&self) -> Rect {
        let [left, right, top, bottom] = self.cut;
        let from = -self.half + vec2(left, top) * self.half * 2.0;
        let to = self.half - vec2(right, bottom) * self.half * 2.0;
        Rect::from_min_max(from.to_pos2(), to.to_pos2())
    }

    /// A place about its middle, on screen.
    fn seen(&self, at: Pos2) -> Pos2 {
        let (sin, cos) = (self.turn * TAU).sin_cos();
        self.middle + vec2(at.x * cos + at.y * sin, at.y * cos - at.x * sin)
    }

    /// A way across the screen, along its own sides.
    fn along(&self, way: Vec2) -> Vec2 {
        let (sin, cos) = (self.turn * TAU).sin_cos();
        vec2(way.x * cos - way.y * sin, way.x * sin + way.y * cos)
    }

    fn holds(&self, at: Pos2) -> bool {
        self.left().contains(self.along(at - self.middle).to_pos2())
    }

    /// The four corners of what is left, from the top left and round with the clock.
    fn corners(&self) -> [Pos2; 4] {
        let left = self.left();
        [
            left.left_top(),
            left.right_top(),
            left.right_bottom(),
            left.left_bottom(),
        ]
        .map(|at| self.seen(at))
    }

    /// The upright box round what is left.
    fn bounds(&self) -> Rect {
        Rect::from_points(&self.corners())
    }

    /// Whether its sides are upright.
    fn upright(&self) -> bool {
        (self.turn * 4.0 - (self.turn * 4.0).round()).abs() < 1e-4
    }
}

/// How large a clip's picture is: the Output's that draws it, where one does, or else its source's,
/// and the frame's own size until that is known. Words are as large as they were drawn. Beside it
/// is how much larger that is than the clip's own size ([`Shot::fine`](crate::timeline::Shot)).
pub(super) fn size_of(clip: &Clip, view: &View<'_>) -> Option<((u32, u32), f32)> {
    if let Some(patch) = clip.patch().and_then(|output| view.graph.get(output)) {
        return Some((crate::nodes::output::resolution_of(patch), 1.0));
    }
    if matches!(clip.source, Source::Text(_)) {
        return view.lettered.get(&clip.id).copied();
    }
    let known = view.media.shape(&clip.source).and_then(|s| s.size);
    Some((known.unwrap_or(view.timeline.frame), 1.0))
}

pub(super) fn show(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, out: &mut Drawn) {
    let theme = view.theme;
    let area = ui.max_rect();
    ui.painter().rect_filled(area, 0.0, theme.canvas());
    let (w, h) = view.timeline.frame;
    let room = area.shrink(MARGIN).with_max_y(area.max.y - FOOT);
    let on = letterbox(room, w as f32 / h as f32);
    let first = out.effects.thumbnails.len();
    picture(ui, view, on, out);
    out.color_of = before_effects(ui, view, on);
    let upright = h > w;
    if desk.viewer.safe {
        safe::show(ui.painter(), on, upright);
    }
    let foot = area.max.y - FOOT * 0.5 - 1.0;
    let size = ui.painter().text(
        pos2(on.min.x, foot),
        Align2::LEFT_CENTER,
        format!("{w}×{h}"),
        theme::ui_font(theme::FONT_TINY),
        theme.text_muted(),
    );

    // The document is closed while a render runs, and the timeline while a voice is recorded. A
    // choice that is tried is seen by itself.
    if view.open() && !view.trying {
        handles(ui, desk, view, on, out);
    } else {
        (desk.viewer.hold, desk.viewer.cutting) = (None, None);
    }

    // At the frame's right end, or clear of its size where it is as narrow as that.
    let right = on.max.x.max(size.max.x + 24.0);
    let safe = &mut desk.viewer.safe;
    safe::switch(ui, safe, upright, (right, foot), theme);
    let scopes = &mut desk.viewer.scopes;
    scopes::switch(ui, &mut scopes.on, (right - 24.0, foot), theme);
    // Over the handles, which are out of reach under them.
    if scopes.on {
        out.levels = Some(scopes::show(ui, scopes, on, room));
    }

    // Last, so a mark in the corner is under the hand before a handle there.
    let layout = canvas::NodeLayout {
        id: view.node,
        rect: Rect::from_min_size(Pos2::ZERO, on.size()),
        height: on.height(),
        rows: &[],
        regions: &[],
        ports: &[],
        end: None,
    };
    let fires = HashMap::new();
    if let Some(cx) = node_ctx(view, layout, (on.min, 1.0), &fires) {
        node_widget::picture_marks(ui, &cx, &mut out.effects, first);
    }
    landing::show(ui, view, area, on, out);
}

/// The frame's black, its picture's slot and its edge.
fn picture(ui: &Ui, view: &View<'_>, on: Rect, out: &mut Drawn) {
    let painter = ui.painter();
    painter.rect_filled(on, 0.0, Color32::BLACK);
    out.effects.thumbnails.push(Thumbnail {
        node: view.node,
        port: None,
        rect: on,
        slot: painter.add(Shape::Noop),
        fit: Fit::Letterbox,
        corners: crate::render::viewer::Corners::default(),
    });
    let edge = Stroke::new(1.0, view.theme.edge());
    painter.rect_stroke(on, 0.0, edge, StrokeKind::Outside);
}

/// Everything a hand does on the picture: choosing a clip, and moving, scaling, turning and
/// cutting the one chosen, and sliding it under what is cut from it.
fn handles(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, on: Rect, out: &mut Drawn) {
    let now = view.timeline.fps.frame(view.head.at);
    let id = ui.id().with("viewer");
    let area = ui.max_rect();
    let ground = ui.interact(area, id, Sense::click_and_drag());
    accessible(&ground, WidgetType::Other, "timeline picture");

    let subject = desk
        .subject(view.timeline)
        .filter(|c| c.source.kind() == RowKind::Picture && c.holds(now))
        .and_then(|c| Some((c.id, Lying::of(c, now, view, on)?)));
    let of = |id: ClipId| view.timeline.clip(id);
    // One on a locked row can be chosen, and has no handles.
    let fixed = |id: ClipId| view.timeline.is_locked(id);
    let cut = subject.filter(|(id, _)| desk.viewer.handles == Handles::Mask && !fixed(*id));
    let cut = cut.and_then(|(clip, lying)| mask::Cut::of(view, of(clip)?, lying));
    if let Some((clip, lying)) = &subject
        && !fixed(*clip)
        && ground.hover_pos().is_some_and(|at| lying.holds(at))
    {
        let grip = of(*clip).map(|clip| desk.viewer.middle(clip, now));
        let icon = match grip {
            Some(Grip::Slide) if ground.dragged() => CursorIcon::Grabbing,
            Some(Grip::Slide) => CursorIcon::Grab,
            _ => CursorIcon::Move,
        };
        cursor(&ground, icon);
    }
    if let Some(cut) = &cut {
        if let Some((grip, from)) = cut.show(ui, id, area, view.theme) {
            desk.viewer.cutting = Some(mask::Hold::new(grip, cut.clone(), from));
        }
    } else if let Some((clip, lying)) = &subject {
        let crop = of(*clip).is_some_and(|clip| desk.viewer.crops(clip, now));
        outline(ui.painter(), lying, crop, view.theme);
        let taken = (!fixed(*clip)).then(|| grips(ui, id, lying, crop, area, view.theme));
        if let Some((grip, from)) = taken.flatten() {
            desk.viewer.hold = Some(Hold::new(grip, *clip, view.timeline, from));
        }
    }

    if ground.clicked()
        && let Some(at) = ground.interact_pointer_pos()
    {
        let more = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        let clip = under(view, now, on, at);
        choose(desk, view.timeline, clip, more);
        let says = |clip: &Clip| matches!(clip.source, Source::Text(_));
        let words = clip.filter(|id| !fixed(*id) && of(*id).is_some_and(says));
        if let Some(words) = words.filter(|_| crate::ui::clicked_twice(&ground)) {
            desk.retype(words);
        }
    }
    // A press inside what is chosen takes it though something is in front of it; anywhere else it
    // takes what is there.
    if ground.drag_started()
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
    {
        let inside = subject.filter(|(_, lying)| lying.holds(from));
        let clip = inside
            .map(|(clip, _)| clip)
            .or_else(|| under(view, now, on, from));
        if let Some(cut) = cut.filter(|_| inside.is_some()) {
            let grip = cut.middle();
            desk.viewer.cutting = grip.map(|grip| mask::Hold::new(grip, cut, from));
        } else if let Some(clip) = clip {
            if inside.is_none() {
                choose(desk, view.timeline, Some(clip), false);
            }
            if let Some(it) = of(clip).filter(|_| !fixed(clip)) {
                let grip = desk.viewer.middle(it, now);
                desk.viewer.hold = Some(Hold::new(grip, clip, view.timeline, from));
            }
        }
    }
    drag(ui, desk, view, (now, on), out);
    mask::drag(ui, desk, view, on, out);
}

/// Choose the clip under a click with what is linked to it, or add it to what is chosen or take
/// it from there.
fn choose(desk: &mut Desk, timeline: &Timeline, clip: Option<ClipId>, more: bool) {
    let clips = clip.map(|c| timeline.linked(c)).unwrap_or_default();
    if !more {
        desk.selected = clips;
    } else if clips.iter().all(|c| desk.selected.contains(c)) {
        desk.selected.retain(|c| !clips.contains(c));
    } else {
        desk.selected.extend(clips);
    }
}

/// The clip whose own picture an [eyedropper](crate::ui::eyedropper) is to read, and where on it:
/// one that has the color's node among its effects and is under the pointer.
///
/// What is on screen there is what the patch made. A key's screen is gone from that, and it is the
/// screen's color that is wanted.
fn before_effects(ui: &Ui, view: &View<'_>, on: Rect) -> Option<(ClipId, [f32; 2])> {
    let (at, node) = crate::ui::eyedropper::pointed(ui.ctx())?;
    let node = node?;
    let now = view.timeline.fps.frame(view.head.at);
    let place = |id: ClipId| {
        let clip = view.timeline.clip(id)?;
        let chain = view.chains.get(view.chains.home(clip)?)?;
        let lying = Lying::of(clip, now, view, on)?;
        let from = lying.along(at - lying.middle) / lying.half.y;
        let across = if lying.mirror { -from.x } else { from.x };
        let there = chain.effects.contains(&node) && on.contains(at) && lying.holds(at);
        there.then_some((id, [across, -from.y]))
    };
    let layers = view
        .timeline
        .layers(now, |_| Some(Picture::Output(view.node)));
    let clips = layers.iter().rev().flat_map(|layer| {
        let over = layer.over.as_ref().map(|over| over.clip);
        over.into_iter().chain([layer.clip])
    });
    clips.into_iter().find_map(place)
}

/// The frontmost clip whose picture is under a point.
fn under(view: &View<'_>, now: Frames, on: Rect, at: Pos2) -> Option<ClipId> {
    if !on.contains(at) {
        return None;
    }
    let clip_at = |id: ClipId| {
        let clip = view.timeline.clip(id)?;
        Lying::of(clip, now, view, on)?.holds(at).then_some(id)
    };
    let layers = view
        .timeline
        .layers(now, |_| Some(Picture::Output(view.node)));
    layers.iter().rev().find_map(|layer| {
        let over = layer.over.as_ref().map(|o| (o.clip, o.shot.opacity));
        let both = over.into_iter().chain([(layer.clip, layer.shot.opacity)]);
        both.filter(|(_, opacity)| *opacity > 0.0)
            .find_map(|(id, _)| clip_at(id))
    })
}

impl Hold {
    fn new(grip: Grip, id: ClipId, timeline: &Arc<Timeline>, from: Pos2) -> Self {
        Self {
            grip,
            id,
            began: Arc::clone(timeline),
            from,
            last: from,
            turned: 0.0,
        }
    }
}

/// `at`, or where the way from it to `lying`'s middle comes inside `area`: a handle on a corner
/// that is off the tab is still one a hand can take.
fn reachable(at: Pos2, middle: Pos2, area: Rect) -> Pos2 {
    let area = area.shrink(HIT * 0.5);
    if area.contains(at) || !area.contains(middle) {
        return at;
    }
    let way = at - middle;
    let part = |way: f32, low: f32, high: f32| {
        if way > 0.0 {
            high / way
        } else if way < 0.0 {
            low / way
        } else {
            1.0
        }
    };
    let (low, high) = (area.min - middle, area.max - middle);
    let x = part(way.x, low.x, high.x);
    middle + way * x.min(part(way.y, low.y, high.y)).min(1.0)
}

/// One handle, answered: and where it was pressed, if that was just now. It is dragged along `way`,
/// which is 0 for one that goes anywhere, and round where there is none.
fn answered(ui: &Ui, id: Id, name: &str, at: Pos2, way: Option<Vec2>) -> (Response, Option<Pos2>) {
    let hit = Rect::from_center_size(at, Vec2::splat(HIT));
    let handle = ui.interact(hit, id.with(name), Sense::drag());
    accessible(&handle, WidgetType::Other, name);
    let icon = match way {
        None if handle.dragged() => CursorIcon::Grabbing,
        None => CursorIcon::Grab,
        Some(way) if way == Vec2::ZERO => CursorIcon::Move,
        Some(way) => resizing(way),
    };
    cursor(&handle, icon);
    let press = || ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
    let pressed = handle.drag_started().then(press);
    (handle, pressed)
}

/// The handles, drawn and answered: the one just pressed, and where.
fn grips(
    ui: &Ui,
    id: Id,
    lying: &Lying,
    crop: bool,
    area: Rect,
    theme: &Theme,
) -> Option<(Grip, Pos2)> {
    let mut taken = None;
    let mut take = |grip: Grip, name: &str, at: Pos2, way: Option<Vec2>| -> Response {
        let (handle, pressed) = answered(ui, id, name, at, way);
        taken = pressed.map(|from| (grip, from)).or(taken);
        handle
    };
    let painter = ui.painter();
    let left = lying.left();
    let to_screen = |at: Pos2| reachable(lying.seen(at), lying.middle, area);
    let corners = [
        ("top left", left.left_top(), Side::Low, Side::Low),
        ("top right", left.right_top(), Side::High, Side::Low),
        ("bottom right", left.right_bottom(), Side::High, Side::High),
        ("bottom left", left.left_bottom(), Side::Low, Side::High),
    ];
    if crop {
        let sides = [
            ("left", left.left_center(), Some(Side::Low), None),
            ("right", left.right_center(), Some(Side::High), None),
            ("top", left.center_top(), None, Some(Side::Low)),
            ("bottom", left.center_bottom(), None, Some(Side::High)),
        ];
        let corners = corners.map(|(name, at, x, y)| (name, at, Some(x), Some(y)));
        for (name, at, x, y) in sides.into_iter().chain(corners) {
            let place = to_screen(at);
            let way = place - lying.middle;
            // A side is cut across itself, however wide the picture is.
            let way = match (x, y) {
                (Some(_), Some(_)) => way,
                (Some(_), None) => lying.seen(pos2(1.0, 0.0)) - lying.middle,
                _ => lying.seen(pos2(0.0, 1.0)) - lying.middle,
            };
            let handle = take(Grip::Sides(x, y), &format!("crop {name}"), place, Some(way));
            bracket(painter, lying, place, (x, y), lit(&handle), theme);
        }
        return taken;
    }
    for (name, at, ..) in corners {
        let place = to_screen(at);
        let way = place - lying.middle;
        let handle = take(Grip::Corner, &format!("scale {name}"), place, Some(way));
        square(painter, place, lit(&handle), theme);
    }
    // Out from the top edge, or in where there is no room outside.
    let top = lying.seen(left.center_top());
    let up = lying.seen(left.center_top() - vec2(0.0, STALK));
    let inward = lying.seen(left.center_top() + vec2(0.0, STALK));
    let inside = area.shrink(HANDLE);
    let knob = if inside.contains(up) { up } else { inward };
    line(painter, [top, knob], theme);
    let handle = take(Grip::Turn, "turn", knob, None);
    let ink = if lit(&handle) {
        theme.primary()
    } else {
        theme.text_primary()
    };
    painter.circle(knob, HANDLE * 0.6, ink, Stroke::new(1.0, theme.edge()));
    taken
}

fn lit(handle: &Response) -> bool {
    handle.hovered() || handle.dragged()
}

/// The arrows for a drag along `way`.
fn resizing(way: Vec2) -> CursorIcon {
    // Eighths of a turn from the right, down first as the screen is.
    let eighth = (way.angle() / TAU * 8.0).round() as i32;
    match eighth.rem_euclid(4) {
        0 => CursorIcon::ResizeHorizontal,
        1 => CursorIcon::ResizeNwSe,
        2 => CursorIcon::ResizeVertical,
        _ => CursorIcon::ResizeNeSw,
    }
}

/// A line that is seen on any picture: light, on dark.
fn line(painter: &Painter, ends: [Pos2; 2], theme: &Theme) {
    painter.line_segment(ends, Stroke::new(3.0, Color32::from_black_alpha(110)));
    painter.line_segment(ends, Stroke::new(1.0, theme.text_primary()));
}

/// The box round what is left of the picture, and while it is being cut, round all of it.
fn outline(painter: &Painter, lying: &Lying, crop: bool, theme: &Theme) {
    let round = |corners: [Pos2; 4], stroke: Stroke| {
        painter.add(Shape::closed_line(corners.to_vec(), stroke));
    };
    if crop {
        let whole = Lying {
            cut: [0.0; 4],
            ..*lying
        };
        round(whole.corners(), Stroke::new(1.0, theme.text_muted()));
    }
    round(
        lying.corners(),
        Stroke::new(3.0, Color32::from_black_alpha(110)),
    );
    round(lying.corners(), Stroke::new(1.0, theme.text_primary()));
}

fn square(painter: &Painter, at: Pos2, lit: bool, theme: &Theme) {
    let ink = if lit {
        theme.primary()
    } else {
        theme.text_primary()
    };
    painter.rect(
        Rect::from_center_size(at, Vec2::splat(HANDLE)),
        1.0,
        ink,
        Stroke::new(1.0, theme.edge()),
        StrokeKind::Outside,
    );
}

/// A cutting handle: a bar along a side, or two that meet at a corner.
fn bracket(
    painter: &Painter,
    lying: &Lying,
    at: Pos2,
    (x, y): (Option<Side>, Option<Side>),
    lit: bool,
    theme: &Theme,
) {
    const ARM: f32 = 11.0;
    let ink = if lit {
        theme.primary()
    } else {
        theme.text_primary()
    };
    let across = lying.seen(pos2(1.0, 0.0)) - lying.middle;
    let down = lying.seen(pos2(0.0, 1.0)) - lying.middle;
    let sign = |side: Side| if side == Side::Low { 1.0 } else { -1.0 };
    let arms = match (x, y) {
        (Some(x), Some(y)) => vec![at + across * sign(x) * ARM, at, at + down * sign(y) * ARM],
        (Some(_), None) => vec![at - down * ARM * 0.7, at + down * ARM * 0.7],
        _ => vec![at - across * ARM * 0.7, at + across * ARM * 0.7],
    };
    painter.line(
        arms.clone(),
        Stroke::new(5.0, Color32::from_black_alpha(140)),
    );
    painter.line(arms, Stroke::new(3.0, ink));
}

/// A line an edge has caught on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Guide {
    Upright(f32),
    Level(f32),
}

/// `by`, or the least more or less than it that puts one of `edges` on one of `lines`, and the
/// line, where one is within [`REACH`].
fn caught(edges: &[f32], by: f32, lines: &[f32]) -> (f32, Option<f32>) {
    let near = edges
        .iter()
        .flat_map(|edge| lines.iter().map(move |line| (line - edge - by, *line)))
        .filter(|(off, _)| off.abs() <= REACH)
        .min_by(|(a, _), (b, _)| a.abs().total_cmp(&b.abs()));
    match near {
        Some((off, line)) => (by + off, Some(line)),
        None => (by, None),
    }
}

/// A number to a thousandth, or as near as makes no difference where it was `caught`, so an edge
/// stays on its line.
fn tidy(value: f32, caught: bool) -> f32 {
    let parts = if caught { 100_000.0 } else { 1000.0 };
    (value * parts).round() / parts
}

/// One side of a picture cut `by` more points toward the far end of its axis: the share of it
/// that is gone from there, and the line its `edge` caught on. `whole` is the picture's own length
/// and `cuts` what is gone from its low side and its high one.
fn cut(
    side: Side,
    by: f32,
    whole: f32,
    cuts: [f32; 2],
    edge: f32,
    lines: &[f32],
) -> (f32, Option<f32>) {
    let (by, line) = caught(&[edge], by, lines);
    let share = by / whole.max(1.0);
    let (own, other, share) = match side {
        Side::Low => (cuts[0], cuts[1], share),
        Side::High => (cuts[1], cuts[0], -share),
    };
    let most = (1.0 - other - LEFT).max(0.0);
    (tidy((own + share).clamp(0.0, most), line.is_some()), line)
}

/// A picture slid `by` this much of the screen under its cut, as far as there is more of it on the
/// side that comes in: what is added to each of its numbers, and the lines its middle caught on,
/// which is that of what is seen of it. `unit` is half the frame's height.
fn slid(lying: &Lying, by: Vec2, unit: f32, catching: bool) -> (Vec<(Knob, f32)>, Vec<Guide>) {
    let by = lying.along(by);
    let [left, right, top, bottom] = lying.cut;
    // The share of the picture it goes, and where the line is from its middle.
    let along = |by: f32, whole: f32, [low, high]: [f32; 2]| {
        let line = (low - high) * 0.5 * whole;
        let lines: &[f32] = if catching && low + high > 0.0 {
            &[line]
        } else {
            &[]
        };
        let (by, line) = caught(&[0.0], by, lines);
        ((by / whole.max(1.0)).clamp(-high, low), line)
    };
    let whole = lying.half * 2.0;
    let (x, upright) = along(by.x, whole.x, [left, right]);
    let (y, level) = along(by.y, whole.y, [top, bottom]);

    let went = lying.seen((vec2(x, y) * whole).to_pos2()) - lying.middle;
    let (low, high) = if lying.mirror {
        (Knob::Right, Knob::Left)
    } else {
        (Knob::Left, Knob::Right)
    };
    let mut numbers = vec![(Knob::X, went.x / unit), (Knob::Y, -went.y / unit)];
    numbers.extend([(low, -x), (high, x), (Knob::Top, -y), (Knob::Bottom, y)]);
    // One it has nothing to do with gets no key.
    numbers.retain(|(_, by)| by.abs() > 1e-6);
    let mut guides = Vec::new();
    if lying.turn == 0.0 {
        guides.extend(upright.map(|x| Guide::Upright(lying.middle.x + x)));
        guides.extend(level.map(|y| Guide::Level(lying.middle.y + y)));
    }
    (numbers, guides)
}

/// The lines a drag has caught on, across the frame.
fn ruled(painter: &Painter, on: Rect, guides: &[Guide], theme: &Theme) {
    let line = Stroke::new(1.0, theme.primary());
    for guide in guides {
        match *guide {
            Guide::Upright(x) => painter.vline(x, on.y_range(), line),
            Guide::Level(y) => painter.hline(on.x_range(), y, line),
        };
    }
}

/// The hand on a drag: where it is, whether it still holds, and whether Shift frees it from what it
/// would catch on. `None` where it let go while this was not on screen, as on another tab.
fn pointer(ui: &Ui) -> Option<(Option<Pos2>, bool, bool)> {
    ui.input(|i| {
        let (at, down) = (i.pointer.latest_pos(), i.pointer.primary_down());
        let there = down || i.pointer.primary_released();
        there.then_some((at, down, i.modifiers.shift))
    })
}

/// Go on with the drag there is.
fn drag(ui: &Ui, desk: &mut Desk, view: &View<'_>, (now, on): (Frames, Rect), out: &mut Drawn) {
    let (Some(mut hold), Some((at, down, free))) = (desk.viewer.hold.take(), pointer(ui)) else {
        return;
    };
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        out.effects.cancel_timeline = Some(view.node);
        return;
    }
    let began = Arc::clone(&hold.began);
    let clip = began.clip(hold.id).filter(|c| c.holds(now));
    let clip = clip.and_then(|c| Some((c, Lying::of(c, now, view, on)?)));
    if let (Some(at), Some((clip, lying))) = (at, clip) {
        let catching = desk.catching && !free;
        let (name, numbers, guides) = hold.to(at, &lying, (clip, now), on, catching);
        if down {
            ruled(ui.painter(), on, &guides, view.theme);
        }
        let mut moved = clip.clone();
        for (knob, value) in numbers {
            moved.turn(knob, now, value);
        }
        // Against what the clip is, not what it was: a drag back to where it began is a change.
        let one = BTreeSet::from([hold.id]);
        let changes = setting(view.timeline, &one, |c| *c = moved.clone());
        out.edit(view.node, Edit::live(name, changes));
    }
    if down {
        desk.viewer.hold = Some(hold);
    }
}

impl Hold {
    /// What the drag comes to with the pointer at `at`: its name, the numbers it sets, and what it
    /// caught on. `lying` and `clip` are as they were when it began.
    fn to(
        &mut self,
        at: Pos2,
        lying: &Lying,
        (clip, now): (&Clip, Frames),
        on: Rect,
        catching: bool,
    ) -> (&'static str, Vec<(Knob, f32)>, Vec<Guide>) {
        let was = |knob| clip.knob(knob, now);
        let xs = [on.min.x, on.center().x, on.max.x];
        let ys = [on.min.y, on.center().y, on.max.y];
        let lines = |lines: [f32; 3]| if catching { lines.to_vec() } else { Vec::new() };
        let by = at - self.from;
        match self.grip {
            Grip::Middle => {
                let unit = on.height() * 0.5;
                let bounds = lying.bounds();
                let across = [bounds.min.x, bounds.center().x, bounds.max.x];
                let down = [bounds.min.y, bounds.center().y, bounds.max.y];
                let (x, upright) = caught(&across, by.x, &lines(xs));
                let (y, level) = caught(&down, by.y, &lines(ys));
                let numbers = vec![
                    (Knob::X, tidy(was(Knob::X) + x / unit, upright.is_some())),
                    (Knob::Y, tidy(was(Knob::Y) - y / unit, level.is_some())),
                ];
                let upright = upright.map(Guide::Upright);
                let guides = upright.into_iter().chain(level.map(Guide::Level));
                ("Move picture", numbers, guides.collect())
            }
            Grip::Slide => {
                let (numbers, guides) = slid(lying, by, on.height() * 0.5, catching);
                let numbers = numbers.into_iter().map(|(knob, by)| (knob, was(knob) + by));
                ("Slide picture", numbers.collect(), guides)
            }
            Grip::Corner => {
                let arm = self.from - lying.middle;
                let reach = arm.length().max(1.0);
                let part = (at - lying.middle).dot(arm) / (reach * reach);
                let scale = was(Knob::Scale);
                let mut to = scale * part.max(0.0);
                let mut guides = Vec::new();
                if catching {
                    // The scales that put a side on the frame's, and the picture's own.
                    let bounds = lying.bounds().translate(-lying.middle.to_vec2());
                    let own = std::iter::once((1.0, None));
                    let ends = |lines: [f32; 3], edges: [f32; 2], middle: f32| {
                        [(lines[0], edges[0]), (lines[2], edges[1])]
                            .map(|(line, edge)| (line, scale * (line - middle) / edge))
                    };
                    let across = ends(xs, [bounds.min.x, bounds.max.x], lying.middle.x)
                        .map(|(line, s)| (s, Some(Guide::Upright(line))));
                    let down = ends(ys, [bounds.min.y, bounds.max.y], lying.middle.y)
                        .map(|(line, s)| (s, Some(Guide::Level(line))));
                    let sides = across.into_iter().chain(down);
                    let sides = sides.filter(|_| lying.upright());
                    let near = own
                        .chain(sides)
                        .filter(|(s, _)| s.is_finite() && *s > 0.0)
                        .map(|(s, guide)| ((s - to).abs() * reach / scale, s, guide))
                        .filter(|(off, ..)| *off <= REACH)
                        .min_by(|(a, ..), (b, ..)| a.total_cmp(b));
                    if let Some((_, s, guide)) = near {
                        to = s;
                        guides.extend(guide);
                    }
                }
                let to = tidy(to, !guides.is_empty());
                ("Scale picture", vec![(Knob::Scale, to)], guides)
            }
            Grip::Turn => {
                let angle = |at: Pos2| (at - lying.middle).angle() / TAU;
                // The screen's angles go with the clock, and a turn goes against it.
                let more = angle(self.last) - angle(at);
                self.turned += more - more.round();
                self.last = at;
                let to = was(Knob::Turn) + self.turned;
                let eighth = (to * 8.0).round() / 8.0;
                let near = catching && (to - eighth).abs() <= TURN_REACH;
                let to = if near { eighth } else { to };
                (
                    "Turn picture",
                    vec![(Knob::Turn, tidy(to, false))],
                    Vec::new(),
                )
            }
            Grip::Sides(x, y) => {
                let by = lying.along(by);
                let (left, whole) = (lying.left(), lying.half * 2.0);
                // Only a picture that is not turned has sides that run with the frame's.
                let on = |lines_of: [f32; 3]| {
                    if lying.turn == 0.0 {
                        lines(lines_of)
                    } else {
                        Vec::new()
                    }
                };
                let [gone_left, gone_right, gone_top, gone_bottom] = lying.cut;
                let mut numbers = Vec::new();
                let mut guides = Vec::new();
                if let Some(side) = x {
                    let edge = lying.middle.x + side.of(left.min.x, left.max.x);
                    let cuts = [gone_left, gone_right];
                    let (to, line) = cut(side, by.x, whole.x, cuts, edge, &on(xs));
                    let knob = match (side, lying.mirror) {
                        (Side::Low, false) | (Side::High, true) => Knob::Left,
                        _ => Knob::Right,
                    };
                    numbers.push((knob, to));
                    guides.extend(line.map(Guide::Upright));
                }
                if let Some(side) = y {
                    let edge = lying.middle.y + side.of(left.min.y, left.max.y);
                    let cuts = [gone_top, gone_bottom];
                    let (to, line) = cut(side, by.y, whole.y, cuts, edge, &on(ys));
                    let knob = side.of(Knob::Top, Knob::Bottom);
                    numbers.push((knob, to));
                    guides.extend(line.map(Guide::Level));
                }
                ("Crop picture", numbers, guides)
            }
        }
    }
}
