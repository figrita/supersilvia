// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows and what is on them, drawn.
//!
//! **Only what is on screen is drawn**, down to the pictures of a strip and the columns of a
//! wave, so what a pass costs is the window's size and not the timeline's. A strip is one mesh
//! and a wave another.

use super::super::{Film, State, View, speeds};
use super::lay::{Lane, Lay};
use super::time;
use crate::graph::NodeId;
use crate::render::viewer::{Corners, Fit};
use crate::timeline::curve::Curve;
use crate::timeline::paint::Spread;
use crate::timeline::wave::Wave;
use crate::timeline::{Clip, ClipId, End, Fps, Frames, Knob, Row, RowKind, Source, Timeline};
use crate::ui::Thumbnail;
use crate::ui::icon::{self, Icon};
use crate::ui::theme::{self, Hsl, Theme};
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{
    Color32, CornerRadius, Galley, Mesh, Painter, Pos2, Rangef, Rect, Shape, Stroke, StrokeKind,
    Ui, WidgetInfo, WidgetType, epaint::Vertex, pos2, vec2,
};
use std::collections::BTreeSet;
use std::sync::Arc;

/// How tall a clip's name is over its picture or its wave.
const NAME: f32 = 14.0;

/// The size the names are set in, and the words of a text clip.
const SMALL: f32 = 10.5;

/// The least width a clip's keys are shown at, and how far they are from its foot.
const KEYED: f32 = 40.0;
const KEY_UP: f32 = 7.0;

/// The least room under a name for a picture or a wave to be drawn there.
const DEEP: f32 = 8.0;

/// How far from the middle of a fade's handle a name keeps.
const GRIP: f32 = 7.0;

/// How far up a wave its Volume line is where it is as loud as its file: over the middle of the
/// wave and under the middle of the clip, which are there to move it by.
const FULL: f32 = 2.0 / 3.0;

/// How far apart the lines over a locked row are.
const HATCH: f32 = 8.0;

/// How near a Volume line is taken hold of.
const LINE: f32 = 3.0;

/// A place on a clip a hand can take, or the clip's middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spot {
    Body(ClipId),
    End(ClipId, End),
    Fade(ClipId, End),
    /// The line at a sound's Volume.
    Volume(ClipId),
    /// Every number's key on this frame of the clip.
    Key(ClipId, Frames),
}

impl Spot {
    pub fn clip(self) -> ClipId {
        match self {
            Self::Body(id)
            | Self::End(id, _)
            | Self::Fade(id, _)
            | Self::Volume(id)
            | Self::Key(id, _) => id,
        }
    }
}

/// The frames of a clip any of its numbers has a key on, counted from its start. The ones
/// outside it are kept and not shown.
pub(super) fn keyed(clip: &Clip) -> BTreeSet<Frames> {
    let keys = clip.curves.values().flat_map(Curve::keys);
    let inside = 0..clip.length;
    keys.map(|k| k.at)
        .filter(|at| inside.contains(at))
        .collect()
}

/// Whether a clip this large shows its fades' handles.
fn has_fades(rect: Rect) -> bool {
    rect.width() >= 36.0 && rect.height() >= 30.0
}

/// Where the handle of a fade is: at the end of its slope, or a little in from the corner where
/// there is none.
fn fade_handle(lay: &Lay, clip: &Clip, rect: Rect, end: End) -> Pos2 {
    let x = match end {
        End::Start => lay
            .x((clip.start + clip.fade.0) as f64)
            .max(rect.min.x + 6.0),
        End::Finish => lay
            .x((clip.end() - clip.fade.1) as f64)
            .min(rect.max.x - 6.0),
    };
    pos2(x, rect.min.y + 6.0)
}

fn key_place(lay: &Lay, clip: &Clip, rect: Rect, at: Frames) -> Pos2 {
    pos2(lay.x((clip.start + at) as f64), rect.max.y - KEY_UP)
}

/// Where a sound's Volume line goes up and down, on a clip large enough for one.
fn volume_room(clip: &Clip, rect: Rect) -> Option<Rect> {
    let shown = clip.source.kind() == RowKind::Sound && has_fades(rect);
    shown.then(|| line_room(rect))
}

/// The room for a line under a clip's name.
fn line_room(rect: Rect) -> Rect {
    let (top, foot) = (rect.min.y + NAME + 2.0, rect.max.y - 3.0);
    Rect::from_x_y_ranges(rect.x_range(), top..=foot)
}

/// Where the line of a picture's speed goes up and down, on one that is large enough and whose
/// speed moves.
fn speed_room(clip: &Clip, rect: Rect) -> Option<(Rect, &Curve)> {
    let ramp = (clip.ramp()).filter(|_| clip.source.kind() == RowKind::Picture)?;
    has_fades(rect).then(|| (line_room(rect), ramp))
}

/// How far up its room a line at `volume` is, from nothing to one: evenly up to as loud as the
/// file, and as far again for each doubling over that.
fn line_up(volume: f32) -> f32 {
    let most = Knob::Volume.fitted(f32::INFINITY);
    if volume <= 1.0 {
        volume.max(0.0) * FULL
    } else {
        FULL + (1.0 - FULL) * volume.log(most)
    }
}

/// The Volume of a line this far up its room.
fn volume_at(up: f32) -> f32 {
    let most = Knob::Volume.fitted(f32::INFINITY);
    if up <= FULL {
        up.max(0.0) / FULL
    } else {
        most.powf((up - FULL) / (1.0 - FULL))
    }
}

/// The points of a line whose height is `at` across `seen`, with keys at these places on it: as
/// few as look as round as it is, and one at every key, so its corners are sharp.
fn along(seen: Rangef, keys: impl Iterator<Item = f32>, at: impl Fn(f32) -> f32) -> Vec<Pos2> {
    let mut last = pos2(seen.min, at(seen.min));
    let mut points = vec![last];
    // How high the last key was, on a point of the line or too near one for its own.
    let mut key = last.y;
    let keys = keys.skip_while(|x| *x <= seen.min);
    for x in keys.take_while(|x| *x < seen.max).chain([seen.max]) {
        let wide = x - last.x;
        if wide < 2.0 && x < seen.max {
            key = at(x);
            continue;
        }
        // Just before it, since one that is held is only there on it.
        let before = pos2(x, at(x - 0.01));
        // A way eased over this height is within a quarter of a point of so many straight ones.
        let pieces = (3.0 * (before.y - key).abs()).sqrt().ceil();
        let pieces = pieces.min(wide / 2.0).max(1.0) as usize;
        points.extend((1..pieces).map(|i| {
            let x = last.x + wide * i as f32 / pieces as f32;
            pos2(x, at(x))
        }));
        points.push(before);
        last = pos2(x, at(x));
        if (last.y - before.y).abs() > 0.5 {
            points.push(last);
        }
        key = last.y;
    }
    points
}

/// What a clip's Volume on `frame` is with its line `up` points higher there, in the steps the
/// panel's number has. `catching`, it stays where the sound is as loud as its file for a little.
pub(super) fn louder(
    lay: &Lay,
    timeline: &Timeline,
    (id, frame): (ClipId, Frames),
    up: f32,
    catching: bool,
) -> Option<f32> {
    let (row, clip) = timeline.find(id)?;
    let lane = lay.rows.iter().find(|l| l.id == row.id)?;
    let tall = volume_room(clip, lay.clip(lane, clip))?.height();
    let to = line_up(clip.knob(Knob::Volume, frame)) + up / tall;
    let volume = if catching && (to - FULL).abs() * tall <= 1.5 {
        1.0
    } else {
        (volume_at(to) * 100.0).round() / 100.0
    };
    Some(Knob::Volume.fitted(volume))
}

/// What is under `at`. A clip on a locked row has nothing to be changed by.
pub(super) fn spot(
    lay: &Lay,
    timeline: &Timeline,
    selected: &BTreeSet<ClipId>,
    at: Pos2,
) -> Option<Spot> {
    let clip = lay.clip_at(timeline, at)?;
    if timeline.is_locked(clip.id) {
        return Some(Spot::Body(clip.id));
    }
    let rect = lay.clip(lay.lane_at(at.y)?, clip);
    let near = |to: Pos2, reach: f32| (at - to).abs().max_elem() <= reach;
    if selected.contains(&clip.id) && rect.width() >= KEYED {
        let keys = keyed(clip).into_iter();
        let key = keys.map(|k| (k, key_place(lay, clip, rect, k)));
        let key = key.filter(|(_, p)| near(*p, 6.0));
        let nearest = key.min_by_key(|(_, p)| ((p.x - at.x).abs() * 16.0) as i64);
        if let Some((key, _)) = nearest {
            return Some(Spot::Key(clip.id, key));
        }
    }
    if has_fades(rect) {
        let fades = [End::Start, End::Finish];
        let fade = fades.map(|end| (end, fade_handle(lay, clip, rect, end)));
        if let Some((end, _)) = fade.into_iter().find(|(_, p)| near(*p, 6.5)) {
            return Some(Spot::Fade(clip.id, end));
        }
    }
    // An end is eight points in, and less on a clip whose middle needs them to be moved by.
    let inside = ((rect.width() - 6.0) * 0.5).clamp(0.0, 8.0);
    let middle = rect.center().x;
    let body = (rect.width() - 2.0 * inside).max(6.0) * 0.5;
    if (at.x - middle).abs() <= body {
        let into = lay.frame(at.x) - clip.start as f64;
        let line = volume_room(clip, rect)
            .map(|room| room.max.y - line_up(clip.knob_at(Knob::Volume, into)) * room.height());
        let on = line.is_some_and(|y| (at.y - y).abs() <= LINE);
        Some(if on {
            Spot::Volume(clip.id)
        } else {
            Spot::Body(clip.id)
        })
    } else if at.x < middle {
        Some(Spot::End(clip.id, End::Start))
    } else {
        Some(Spot::End(clip.id, End::Finish))
    }
}

/// The colors of one kind of clip.
struct Look {
    /// What is written on it.
    ink: Color32,
    body: Color32,
    name: Color32,
    edge: Color32,
    wave: Color32,
}

/// Dark enough for a picture to be the brightest thing on a row, and each kind's hue its own:
/// a file's picture, a patch, words, a sound.
fn look(theme: &Theme, source: &Source) -> Look {
    let of = |hue: Hsl, s: f32| {
        let at = |s: f32, l: f32| hue.with((hue.s * s).min(0.7), l).color();
        Look {
            ink: theme.text_primary(),
            body: at(s * 0.8, 0.2),
            name: at(s, 0.32),
            edge: at(s, 0.42),
            wave: at(s * 1.1, 0.56),
        }
    };
    match source {
        Source::Video(_) | Source::Picture(_) => of(theme.main, 0.5),
        Source::Output(_) => of(theme.number, 0.5),
        Source::Text(_) => of(theme.event, 0.5),
        Source::Sound(_) => of(theme.solid, 0.42),
        // Its own color, whatever it is, on what would be there without it.
        Source::Color(paint) => {
            let body = seen_through(theme, paint.over((1, 1)).at(0.5, 0.5));
            let ink = theme::reading(body);
            Look {
                ink,
                body,
                name: body,
                edge: body.lerp_to_gamma(ink, 0.35),
                wave: body,
            }
        }
    }
}

/// What a wave is drawn in.
pub(super) fn wave_ink(theme: &Theme) -> Color32 {
    look(theme, &Source::Sound(String::new())).wave
}

/// A premultiplied color as it is over an empty row.
fn seen_through(theme: &Theme, [r, g, b, a]: [u8; 4]) -> Color32 {
    let row = theme.bg_sunken();
    row.blend(Color32::from_rgba_premultiplied(r, g, b, a))
}

/// A gradient over a clip, squeezed to its shape as the frame would be: between the corners of a
/// quad two colors are mixed as they are on the frame.
fn gradient(theme: &Theme, spread: &Spread, rect: Rect) -> Shape {
    let mut mesh = Mesh::default();
    for (across, down) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        mesh.vertices.push(Vertex {
            pos: rect.lerp_inside(vec2(across, down)),
            uv: eframe::egui::epaint::WHITE_UV,
            color: seen_through(theme, spread.at(across.into(), down.into())),
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    Shape::mesh(mesh)
}

/// What the rows are drawn from.
pub(super) struct Drawing<'a, 'v> {
    pub view: &'a View<'v>,
    pub lay: &'a Lay,
    /// The timeline as it is, or as a hand on it would leave it.
    pub timeline: &'a Timeline,
    pub selected: &'a BTreeSet<ClipId>,
    /// What a hand is over or has hold of.
    pub hot: Option<Spot>,
    /// Clips that are not there until they are let go of.
    pub ghosts: &'a BTreeSet<ClipId>,
}

impl Drawing<'_, '_> {
    /// Draw every row, and say how many clips that took.
    pub fn show(&self, ui: &mut Ui, thumbnails: &mut Vec<Thumbnail>) -> usize {
        let painter = ui.painter().with_clip_rect(self.lay.lanes);
        let theme = self.view.theme;
        painter.rect_filled(self.lay.lanes, 0.0, theme.canvas());
        let mut drawn = 0;
        for lane in &self.lay.rows {
            if !lane.rect.intersects(self.lay.lanes) {
                continue;
            }
            painter.rect_filled(lane.rect, 0.0, theme.bg_sunken());
            painter.hline(
                lane.rect.x_range(),
                lane.rect.max.y - 0.5,
                Stroke::new(1.0, theme.edge()),
            );
            if let Some(row) = self.timeline.row(lane.id) {
                drawn += self.row(ui, &painter, lane, row, thumbnails);
            }
        }
        drawn
    }

    fn row(
        &self,
        ui: &mut Ui,
        painter: &Painter,
        lane: &Lane,
        row: &Row,
        thumbnails: &mut Vec<Thumbnail>,
    ) -> usize {
        let lay = self.lay;
        let from = lay.frame(lay.lanes.min.x).floor() as Frames;
        let to = lay.frame(lay.lanes.max.x).ceil() as Frames;
        let first = row.clips.partition_point(|c| c.end() < from);
        let on = row.clips.iter().enumerate().skip(first);
        let on: Vec<_> = on.take_while(|(_, c)| c.start <= to).collect();
        for (i, clip) in &on {
            let before = i.checked_sub(1).map_or(0, |i| row.clips[i].end());
            let rect = lay.clip(lane, clip);
            // Where neither the clip before nor the left edge is over it.
            let clear = lay.x(before.max(clip.start) as f64);
            let clear = clear.max(lay.lanes.min.x);
            thumbnails.extend(self.clip(painter, clip, rect, clear));
            self.name_it(ui, clip, rect, row);
        }
        for (i, clip) in &on {
            let next = row.clips.get(i + 1).filter(|n| n.start < clip.end());
            if let Some(next) = next {
                self.transition(painter, lay.clip(lane, clip), lay.clip(lane, next));
            }
        }
        // Drawn faint: the row, or only the clips of it that are off.
        let ground = self.view.theme.bg_sunken().gamma_multiply(0.7);
        if row.off {
            painter.rect_filled(lane.rect, 0.0, ground);
        } else {
            for (_, clip) in on.iter().filter(|(_, clip)| clip.off) {
                painter.rect_filled(lay.clip(lane, clip), 0.0, ground);
            }
        }
        if row.locked {
            self.hatch(painter, lane.rect);
        }
        for (_, clip) in &on {
            self.handles(painter, clip, lay.clip(lane, clip));
        }
        on.len()
    }

    /// Slanted lines over a row that is locked, which go with it as it is scrolled by.
    fn hatch(&self, painter: &Painter, row: Rect) {
        let seen = row.intersect(self.lay.lanes);
        let painter = painter.with_clip_rect(seen);
        let line = Stroke::new(1.0, self.view.theme.text_primary().gamma_multiply(0.1));
        let up = row.height();
        let mut x = seen.min.x - up;
        x += (self.lay.x(0.0) - x).rem_euclid(HATCH);
        while x < seen.max.x {
            painter.line_segment([pos2(x, row.max.y), pos2(x + up, row.min.y)], line);
            x += HATCH;
        }
    }

    /// One clip, and the picture on it that is drawn elsewhere.
    fn clip(&self, painter: &Painter, clip: &Clip, rect: Rect, clear: f32) -> Option<Thumbnail> {
        let (theme, media) = (self.view.theme, self.view.media);
        let state = media.state(&clip.source);
        let mut look = look(theme, &clip.source);
        let grips = self.grips(clip, rect);
        // A hair of the row between two that meet.
        let whole = rect;
        let rect = rect.with_max_x((rect.max.x - 1.0).max(rect.min.x + 1.0));
        let seen = rect.intersect(self.lay.lanes);
        if !seen.is_positive() {
            return None;
        }
        let missing = state.is_lost();
        let radius = CornerRadius::same(if rect.width() > 6.0 {
            theme::RADIUS_SM
        } else {
            0
        });
        let words = matches!(clip.source, Source::Text(_));
        let (body, strip) = match (missing, words) {
            (true, _) => (theme.danger_ground(), theme.danger_ground()),
            (false, true) => (look.name, look.name),
            (false, false) => (look.body, look.name),
        };
        painter.rect_filled(rect, radius, body);
        let (name, below) = rect.split_top_bottom_at_y(rect.min.y + NAME);
        let mut thumbnail = None;
        if let Source::Color(paint) = &clip.source
            && paint.to.is_some()
        {
            let spread = paint.over(self.timeline.frame);
            painter.add(gradient(theme, &spread, rect.shrink(1.0)));
            // Its name is on one part of it.
            let at = rect.min.x.max(clear) + 20.0;
            let at = ((at - rect.min.x) / rect.width()).clamp(0.0, 1.0);
            let down = (NAME * 0.5 / rect.height()).min(1.0);
            let under = spread.at(at.into(), down.into());
            look.ink = theme::reading(seen_through(theme, under));
        } else if !words && !missing {
            let top = CornerRadius {
                sw: 0,
                se: 0,
                ..radius
            };
            painter.rect_filled(name, top, strip);
            let inner = below.with_max_y(rect.max.y - 1.0);
            let deep = inner.height() >= DEEP;
            if let Some(film) = media.film(&clip.source).filter(|_| deep) {
                let inner = inner.shrink2(vec2(1.0, 0.0));
                painter.add(film_strip(self.lay, clip, &film, inner, self.timeline.fps));
            }
            if clip.source.kind() == RowKind::Sound
                && deep
                && let Some(wave) = media.wave(&clip.source)
            {
                let inner = inner.shrink2(vec2(0.0, 2.0));
                let fps = self.timeline.fps;
                painter.add(wave_strip(self.lay, clip, &wave, inner, fps, look.wave));
                self.beats(painter, clip, &wave, inner);
            }
            if let Source::Output(node) = clip.source {
                thumbnail = self.patch(painter, below, node);
            }
            self.volume(painter, clip, whole);
        }
        self.fades(painter, clip, rect);
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, if missing { theme.danger() } else { look.edge }),
            StrokeKind::Inside,
        );
        if let State::Preparing(done) = state {
            preparing(painter, rect, done, theme);
        }
        // Off its own box, so a word starts a little in and the last ends before the edge.
        let room = Rect::from_min_max(
            pos2(rect.min.x.max(clear) + 5.0, name.min.y),
            pos2(
                seen.max.x - 5.0,
                if words || missing {
                    rect.max.y
                } else {
                    name.max.y
                },
            ),
        );
        self.says(painter, clip, (room, look.ink), state, grips);
        thumbnail
    }

    /// Where the handles of a clip's two fades are, while a hand is on it.
    fn grips(&self, clip: &Clip, rect: Rect) -> Option<[Pos2; 2]> {
        let hot = self.hot.is_some_and(|spot| spot.clip() == clip.id);
        let shown = hot && has_fades(rect);
        shown.then(|| [End::Start, End::Finish].map(|end| fade_handle(self.lay, clip, rect, end)))
    }

    /// The clip's name, what it is linked to and how fast it goes, in `room` or cut off by it,
    /// and none of it under one of `grips`.
    fn says(
        &self,
        painter: &Painter,
        clip: &Clip,
        (mut room, ink): (Rect, Color32),
        state: State,
        grips: Option<[Pos2; 2]>,
    ) {
        let theme = self.view.theme;
        let small = theme::ui_font(SMALL);
        let size = if matches!(clip.source, Source::Text(_)) {
            theme::FONT_BASE
        } else {
            SMALL
        };
        let name = match state {
            State::Missing => format!("{} is missing", self.view.media.name(&clip.source)),
            State::Unreadable => {
                format!("{} cannot be read", self.view.media.name(&clip.source))
            }
            _ => called(self.view, clip),
        };
        let speed = speed_said(clip);
        let speed = speed.map(|speed| painter.layout_no_wrap(speed, small, ink));
        // The words of a text clip are in its middle, and lower than the handles on a tall row.
        let over = |grip: &Pos2| (room.center().y - grip.y).abs() < size * 0.5 + GRIP;
        if let Some([start, finish]) = grips.filter(|[start, _]| over(start)) {
            let long = painter.layout_no_wrap(name.clone(), theme::ui_font(size), ink);
            // Two icons before it at the most.
            let long = room.min.x + long.size().x + 28.0;
            if start.x - GRIP < long {
                room.min.x = room.min.x.max(start.x + GRIP);
            }
            let short = speed.as_ref().map_or(0.0, |speed| speed.size().x);
            if finish.x - GRIP < long || (short > 0.0 && finish.x + GRIP > room.max.x - short) {
                room.max.x = room.max.x.min(finish.x - GRIP);
            }
        }
        if room.width() < 10.0 {
            return;
        }
        let mut lead = |icon: Icon, side: f32, color: Color32| {
            if room.width() > side + 14.0 {
                let at = pos2(room.min.x + side * 0.5, room.center().y);
                let at = Rect::from_center_size(at, vec2(side, side));
                icon::paint(painter, at, icon, color);
                room.min.x += side + 3.0;
            }
        };
        if state.is_lost() {
            lead(Icon::Warning, 12.0, theme.danger());
        } else {
            if clip.patch().is_some() {
                lead(Icon::Patch, 10.0, ink);
            }
            if clip.link.is_some() {
                lead(Icon::Link, 11.0, ink.gamma_multiply(0.8));
            }
        }
        if let Some(text) = speed
            && room.width() > text.size().x + 24.0
        {
            let at = pos2(room.max.x - text.size().x, room.center().y);
            let at = at - vec2(0.0, text.size().y * 0.5);
            room.max.x = at.x - 6.0;
            painter.galley(at, text, ink);
        }
        let name = cut_off(painter, name, theme::ui_font(size), ink, room.width());
        let at = pos2(room.min.x, room.center().y - name.size().y * 0.5);
        painter.galley(at, name, ink);
    }

    /// The patch's own picture as it is now, at the start of what is seen of its clip.
    fn patch(&self, painter: &Painter, below: Rect, node: NodeId) -> Option<Thumbnail> {
        let (w, h) = self.timeline.frame;
        let below = below.shrink2(vec2(2.0, 1.5));
        let wide = below.height() * w as f32 / h.max(1) as f32;
        if below.height() < 12.0 || below.width() < wide * 0.6 {
            return None;
        }
        let rect = below.with_max_x(below.max.x.min(below.min.x + wide));
        if !rect.intersects(self.lay.lanes) {
            return None;
        }
        painter.rect_filled(rect, 2.0, self.view.theme.screen_off());
        let slot = painter.add(Shape::Noop);
        Some(Thumbnail {
            node,
            port: None,
            rect,
            slot,
            fit: Fit::Cover,
            corners: Corners::all(2.0),
        })
    }

    /// The beats of music, as short lines down from the top of its wave.
    fn beats(&self, painter: &Painter, clip: &Clip, wave: &Wave, rect: Rect) {
        let ink = self.view.theme.text_primary().gamma_multiply(0.6);
        for beat in super::beats::apart(self.lay, clip, wave, self.timeline.fps) {
            let x = self.lay.x(beat as f64);
            if self.lay.lanes.x_range().contains(x) {
                let down = rect.min.y..=rect.min.y + 4.0;
                painter.vline(x, down, Stroke::new(1.0, ink));
            }
        }
    }

    /// A sound's Volume as a line over its wave, level where it does not move.
    fn volume(&self, painter: &Painter, clip: &Clip, rect: Rect) {
        let Some(room) = volume_room(clip, rect) else {
            return;
        };
        let seen = room.with_max_x(room.max.x - 1.0);
        let seen = seen.intersect(self.lay.lanes).x_range();
        let start = clip.start as f64;
        let down = |volume: f32| room.max.y - line_up(volume) * room.height();
        let ink = self.view.theme.text_primary();
        let stroke = if self.hot == Some(Spot::Volume(clip.id)) {
            Stroke::new(2.0, ink)
        } else {
            Stroke::new(1.0, ink.gamma_multiply(0.75))
        };
        if let Some(curve) = clip.curves.get(&Knob::Volume) {
            let keys = curve.keys().iter();
            let keys = keys.map(|key| self.lay.x((clip.start + key.at) as f64));
            let at = |x: f32| down(curve.at(self.lay.frame(x) - start));
            painter.add(Shape::line(along(seen, keys, at), stroke));
        } else {
            painter.hline(seen, down(clip.knob_at(Knob::Volume, 0.0)), stroke);
        }
    }

    /// How fast a clip goes as a line over its picture, half way up at 1.
    fn speed(&self, painter: &Painter, clip: &Clip, rect: Rect) {
        let lost = self.view.media.state(&clip.source).is_lost();
        let Some((room, ramp)) = speed_room(clip, rect).filter(|_| !lost) else {
            return;
        };
        let seen = room.with_max_x(room.max.x - 1.0);
        let seen = seen.intersect(self.lay.lanes).x_range();
        // Four times as fast is at the top and a quarter at the foot, or as far as its keys go.
        let far = (ramp.keys().iter()).fold(2.0, |far: f32, key| far.max(key.value.log2().abs()));
        let start = clip.start as f64;
        let at = |x: f32| {
            let speed = ramp.at(self.lay.frame(x) - start);
            room.center().y - speed.log2() / far * 0.5 * room.height()
        };
        let keys = ramp.keys().iter();
        let keys = keys.map(|key| self.lay.x((clip.start + key.at) as f64));
        let points = along(seen, keys, at);
        let theme = self.view.theme;
        // It is over a picture, which may be as bright as it is.
        let under = Stroke::new(3.0, theme.bg_primary().gamma_multiply(0.75));
        painter.add(Shape::line(points.clone(), under));
        painter.add(Shape::line(points, Stroke::new(1.0, theme.text_primary())));
    }

    /// A fade as the slope it is: what it takes away is dark.
    fn fades(&self, painter: &Painter, clip: &Clip, rect: Rect) {
        let ink = self.view.theme.text_primary().gamma_multiply(0.75);
        let slope = |from: Pos2, to: Pos2, corner: Pos2| {
            painter.add(Shape::convex_polygon(
                vec![from, corner, to],
                Color32::from_black_alpha(120),
                Stroke::NONE,
            ));
            painter.line_segment([from, to], Stroke::new(1.25, ink));
        };
        if clip.fade.0 > 0 {
            let x = self.lay.x((clip.start + clip.fade.0) as f64);
            slope(rect.left_bottom(), pos2(x, rect.min.y), rect.left_top());
        }
        if clip.fade.1 > 0 {
            let x = self.lay.x((clip.end() - clip.fade.1) as f64);
            slope(rect.right_bottom(), pos2(x, rect.min.y), rect.right_top());
        }
    }

    /// Where two overlap, one going as the other comes.
    fn transition(&self, painter: &Painter, first: Rect, second: Rect) {
        let theme = self.view.theme;
        let over = first.intersect(second);
        painter.rect_filled(over, 0.0, theme.bg_header().gamma_multiply(0.72));
        let ink = theme.text_secondary();
        if over.width() > 5.0 {
            let line = Stroke::new(1.0, ink);
            painter.line_segment([over.left_bottom(), over.right_top()], line);
        }
        painter.rect_stroke(over, 0.0, Stroke::new(1.0, ink), StrokeKind::Inside);
    }

    /// What is over a clip's picture: that it is selected, that it is not there yet, its keys,
    /// and the end or the corner a hand is on.
    fn handles(&self, painter: &Painter, clip: &Clip, rect: Rect) {
        let theme = self.view.theme;
        let selected = self.selected.contains(&clip.id);
        let ghost = self.ghosts.contains(&clip.id);
        let hot = self.hot.filter(|spot| spot.clip() == clip.id);
        let ink = theme.text_primary();
        let outline = if ghost {
            Some(Stroke::new(1.5, theme.primary()))
        } else if selected {
            Some(Stroke::new(2.0, ink))
        } else if hot.is_some() {
            Some(Stroke::new(1.0, ink.gamma_multiply(0.6)))
        } else {
            None
        };
        let shown = rect.with_max_x((rect.max.x - 1.0).max(rect.min.x + 2.0));
        if let Some(stroke) = outline {
            painter.rect_stroke(shown, theme::RADIUS_SM, stroke, StrokeKind::Inside);
            // On a color as light as the outline there is a dark line inside it.
            if matches!(clip.source, Source::Color(_)) {
                let line = Stroke::new(1.0, theme.edge());
                let inner = shown.shrink(stroke.width);
                painter.rect_stroke(inner, theme::RADIUS_SHARP, line, StrokeKind::Inside);
            }
        }
        if let Some(Spot::End(_, end)) = hot {
            let wide = 3.0_f32.min(shown.width());
            let bar = match end {
                End::Start => shown.with_max_x(shown.min.x + wide),
                End::Finish => shown.with_min_x(shown.max.x - wide),
            };
            painter.rect_filled(bar, theme::RADIUS_SM, ink);
        }
        if let Some(grips) = self.grips(clip, rect) {
            for (end, at) in [End::Start, End::Finish].into_iter().zip(grips) {
                let on = hot == Some(Spot::Fade(clip.id, end));
                painter.circle(
                    at,
                    if on { 4.5 } else { 3.5 },
                    if on { theme.primary() } else { ink },
                    Stroke::new(1.0, theme.edge()),
                );
            }
        }
        if selected {
            self.speed(painter, clip, rect);
        }
        if selected && rect.width() >= KEYED {
            for key in keyed(clip) {
                let on = hot == Some(Spot::Key(clip.id, key));
                let at = key_place(self.lay, clip, rect, key);
                let r = if on { 5.0 } else { 4.0 };
                painter.add(Shape::convex_polygon(
                    vec![
                        at - vec2(0.0, r),
                        at + vec2(r, 0.0),
                        at + vec2(0.0, r),
                        at - vec2(r, 0.0),
                    ],
                    if on { theme.primary() } else { ink },
                    Stroke::new(1.0, theme.edge()),
                ));
            }
        }
    }

    /// The clip in the accessibility tree: what it is called, the row it is on and where it starts,
    /// which no other clip there has.
    fn name_it(&self, ui: &mut Ui, clip: &Clip, rect: Rect, row: &Row) {
        let seen = rect.intersect(self.lay.lanes);
        let id = ui.id().with(("clip", clip.id));
        let named = ui.interact(seen, id, eframe::egui::Sense::hover());
        named.widget_info(|| {
            let name = called(self.view, clip);
            let row = self.timeline.row_name(row.id);
            let at = time::stamp(clip.start, self.timeline.fps);
            let off = if clip.off { ", off" } else { "" };
            WidgetInfo::selected(
                WidgetType::SelectableLabel,
                self.view.open(),
                self.selected.contains(&clip.id),
                format!("{name}, {row}, {at}{off}"),
            )
        });
    }
}

/// How fast a clip goes, where that is not as it came.
fn speed_said(clip: &Clip) -> Option<String> {
    let speed = clip.speed;
    if speed == 0.0 {
        return Some("held".to_owned());
    }
    if clip.ramp().is_some() {
        return Some(if speed < 0.0 { "-ramp" } else { "ramp" }.to_owned());
    }
    ((speed - 1.0).abs() > 0.005).then(|| speeds::times(speed))
}

/// `text` on one line, no wider than `room`.
pub(super) fn cut_off(
    painter: &Painter,
    text: String,
    font: eframe::egui::FontId,
    ink: Color32,
    room: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text, font, ink);
    job.wrap = TextWrapping {
        break_anywhere: true,
        ..TextWrapping::truncate_at_width(room)
    };
    painter.layout_job(job)
}

/// Being converted: how far along the foot of the clip it has come.
fn preparing(painter: &Painter, rect: Rect, done: Option<f32>, theme: &Theme) {
    let track = Rect::from_min_max(pos2(rect.min.x + 1.0, rect.max.y - 5.0), rect.max);
    let track = track
        .with_max_x(rect.max.x - 1.0)
        .with_max_y(rect.max.y - 1.0);
    painter.rect_filled(track, 0.0, theme.well());
    // Not known how far: a dim one the whole way, that says it is going on.
    let (done, ink) = match done {
        Some(done) => (done.clamp(0.0, 1.0), theme.primary()),
        None => (1.0, theme.primary_muted().gamma_multiply(0.5)),
    };
    let filled = track.with_max_x(track.min.x + track.width() * done);
    painter.rect_filled(filled, 0.0, ink);
}

/// A clip's pictures side by side in `rect`, each the one its left edge shows. They are laid
/// from the clip's start, so they stay with it as it is scrolled by.
fn film_strip(lay: &Lay, clip: &Clip, film: &Film, rect: Rect, fps: Fps) -> Shape {
    let wide = (rect.height() * film.aspect).max(4.0);
    let seen = rect.intersect(lay.lanes);
    if !seen.is_positive() {
        return Shape::Noop;
    }
    let mut mesh = Mesh::with_texture(film.texture);
    let first = ((seen.min.x - rect.min.x) / wide).floor() as i64;
    let last = ((seen.max.x - rect.min.x) / wide).ceil() as i64;
    for tile in first..last {
        let at = tile as f32 * wide;
        let into = (f64::from(at) / f64::from(lay.scale)).floor() as Frames;
        let mut uv = film.at(clip.second_at(clip.start + into, fps));
        let mut to = Rect::from_min_size(rect.min + vec2(at, 0.0), vec2(wide, rect.height()));
        if to.max.x > rect.max.x {
            uv.max.x = uv.min.x + uv.width() * (rect.max.x - to.min.x) / wide;
            to.max.x = rect.max.x;
        }
        mesh.add_rect_with_uv(to, uv, Color32::WHITE);
    }
    Shape::mesh(mesh)
}

/// How far from the middle of a wave a sample is drawn, as a part of half its height. A quiet one is
/// drawn taller than it is, so that a voice at the level voices are recorded at has words with
/// pauses between them; a loud one is still taller than a quiet one, and full is full.
fn tall(sample: f32) -> f32 {
    sample.abs().min(1.0).powf(0.55).copysign(sample)
}

/// A sound's loudness along its clip, each column as loud as what it stands for and as the
/// clip's Volume makes it.
fn wave_strip(lay: &Lay, clip: &Clip, wave: &Wave, rect: Rect, fps: Fps, ink: Color32) -> Shape {
    const COLUMN: f64 = 1.0;
    let seen = rect.intersect(lay.lanes);
    if !seen.is_positive() || clip.speed == 0.0 {
        return Shape::Noop;
    }
    let frames = COLUMN / f64::from(lay.scale);
    // Seconds of its source to a frame of the timeline.
    let rate = clip.speed * fps.seconds(1);
    let first = (f64::from(seen.min.x - rect.min.x) / COLUMN).floor() as i64;
    let last = (f64::from(seen.max.x - rect.min.x) / COLUMN).ceil() as i64;
    let mut mesh = Mesh::default();
    mesh.vertices
        .reserve((last - first + 1).max(0) as usize * 2);
    let (middle, half) = (rect.center().y, rect.height() * 0.5);
    for column in first..=last {
        let into = column as f64 * frames;
        let [a, b] = if clip.ramp().is_some() {
            [into, into + frames].map(|into| clip.second_in(into, fps))
        } else {
            let a = clip.from + into * rate;
            [a, a + frames * rate]
        };
        let (low, high) = wave.between(a.min(b), a.max(b));
        let loud = clip.knob_at(Knob::Volume, into);
        let reach = |v: f32| tall(v * loud) * half;
        let x = (rect.min.x + (column as f64 * COLUMN) as f32).min(rect.max.x);
        // Silence is a line, not nothing.
        let (top, foot) = (middle - reach(high).max(0.5), middle - reach(low).min(-0.5));
        let at = mesh.vertices.len() as u32;
        for y in [top, foot] {
            mesh.vertices.push(Vertex {
                pos: pos2(x, y),
                uv: eframe::egui::epaint::WHITE_UV,
                color: ink,
            });
        }
        if column > first {
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at, at + 1);
        }
    }
    Shape::mesh(mesh)
}

/// What a clip is called: `sea.mp4 · Night`, with the patch it goes through where that has a name
/// of its own. One made of the clip is called what the clip is.
fn called(view: &View<'_>, clip: &Clip) -> String {
    let own = view.media.name(&clip.source);
    let through = clip.through.filter(|id| view.graph.get(*id).is_some());
    let patch = through.map(|id| view.media.name(&Source::Output(id)));
    let stem = own.rsplit_once('.').map_or(&*own, |(stem, _)| stem);
    match patch {
        Some(patch) if !patch.starts_with(stem) => format!("{own} · {patch}"),
        _ => own,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::curve::{Ease, Key};

    /// The line of a curve over a thousand points, a hundred high.
    fn line(keys: &[(Frames, f32, Ease)]) -> (Vec<Pos2>, impl Fn(f32) -> f32) {
        let mut keys = keys
            .iter()
            .map(|&(at, value, ease)| Key { at, value, ease });
        let mut curve = Curve::new(keys.next().unwrap());
        for key in keys {
            curve.put(key.at, key.value);
            curve.ease(key.at, key.ease);
        }
        let places: Vec<f32> = curve.keys().iter().map(|key| key.at as f32).collect();
        let at = move |x: f32| 100.0 * curve.at(x.into());
        (along(Rangef::new(0.0, 1000.0), places.into_iter(), &at), at)
    }

    #[test]
    fn a_line_has_few_points_and_is_where_its_curve_is() {
        let keys = [
            (100, 1.0, Ease::Smooth),
            (200, 0.2, Ease::Straight),
            (500, 0.9, Ease::In),
            (540, 0.1, Ease::Hold),
            (700, 0.8, Ease::Out),
            (1400, 0.0, Ease::Smooth),
        ];
        let (points, at) = line(&keys);
        assert!(points.len() < 90, "{}", points.len());
        for pair in points.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            assert!(from.x <= to.x);
            for part in [0.25, 0.5, 0.75] {
                let on = from + (to - from) * part;
                // Up a held key's step it is on its way between the two.
                let off = if from.x < to.x { on.y - at(on.x) } else { 0.0 };
                assert!(off.abs() < 0.3, "{off} at {}", on.x);
            }
        }
        // The step is straight up, on its key.
        let step = points.windows(2).find(|p| p[0].x == p[1].x);
        assert_eq!(
            step.map(|p| (p[0].x, p[0].y, p[1].y)),
            Some((700.0, 10.0, 80.0))
        );
    }

    /// However many keys there are, there are no more points than the window has room for.
    #[test]
    fn a_line_with_a_key_on_every_frame_is_as_long_as_the_window() {
        let ends = [0.0, 1.0];
        let every = (0..1000).map(|at| (at, ends[at as usize % 2], Ease::Smooth));
        let (points, _) = line(&every.collect::<Vec<_>>());
        assert!(points.len() <= 1002, "{}", points.len());
        // A key too near the last point to have its own is still what the line leaves from.
        let (points, _) = line(&[
            (0, 1.0, Ease::Smooth),
            (1, 0.0, Ease::Smooth),
            (900, 1.0, Ease::Smooth),
        ]);
        assert!(points[1].y < 20.0, "{:?}", points[1]);
    }
}
