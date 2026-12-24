// SPDX-License-Identifier: AGPL-3.0-or-later

//! The two handles that shape the edge of a clip's picture: how wide it fades and how round its
//! corners are, with a line where the fade is over.
//!
//! Each stands a little way in from the edge and is pulled further in, along the picture's own
//! sides, for more. A small picture has them outside it by as much as they can be pulled, so its
//! corners and its middle are free. **Neither is on a corner or on the handle that turns it**, and
//! where the side one stands on is off the tab it stands on another.

use super::{HANDLE, HIT, Lying, REACH, View, line, lit, reachable, tidy};
use crate::timeline::{Clip, Knob, Source};
use crate::ui::theme::Theme;
use eframe::egui::{Color32, Painter, Pos2, Rect, Response, Shape, Stroke, Vec2, vec2};
use std::f32::consts::TAU;

/// How far in from the edge a handle stands while there is nothing of what it is for.
const STAND: f32 = 18.0;

/// The shorter side of a picture that has the handles inside it, in points: one with less has no
/// room between its corners for a hand to go on moving it.
const SMALL: f32 = 5.0 * STAND;

/// The parts a round corner is drawn in.
const STEPS: u8 = 12;

/// What a hand has hold of, and which way is in from there along the picture's own sides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Pull {
    Feather(Vec2),
    Round(Vec2),
}

/// Whether a clip has these handles though nothing is being cut: one that changes what is beneath
/// it, which is seen by its box alone.
pub(super) fn is_effect(view: &View<'_>, clip: &Clip) -> bool {
    let chain = view
        .chains
        .home(clip)
        .and_then(|home| view.chains.get(home));
    chain.is_some_and(|chain| chain.beneath) && has_edge(clip)
}

/// Words have no edge to shape.
pub(super) fn has_edge(clip: &Clip) -> bool {
    !matches!(clip.source, Source::Text(_))
}

/// The edge of what is left of a picture, in points along its own sides, about its middle.
#[derive(Debug, Clone, Copy)]
pub(super) struct Edge {
    left: Rect,
    shorter: f32,
    /// As the clip has them.
    round: f32,
    feather: f32,
}

impl Edge {
    pub(super) fn of(lying: &Lying) -> Self {
        let left = lying.left();
        let [round, feather] = lying.edge;
        Self {
            left,
            shorter: left.width().min(left.height()).max(0.0),
            round,
            feather,
        }
    }

    /// How far a handle goes from nothing of what it is for to the whole of it. Inside the picture
    /// that is half of the shorter side, which is as far in as a fade or a corner can reach.
    fn travel(&self) -> f32 {
        0.5 * self.shorter.max(SMALL)
    }

    /// How far in from the edge a handle stands that has been pulled by this much.
    fn stands(&self, pulled: f32) -> f32 {
        if self.shorter < SMALL {
            pulled - self.travel() - STAND
        } else {
            pulled + STAND
        }
    }

    /// A handle that has been pulled `part` of the way, on the first of these sides or corners it
    /// has room on: where that is, where it stands and which way is in from there.
    fn stood(&self, ways: &[Vec2], part: f32, lying: &Lying, area: Rect) -> (Pos2, Pos2, Vec2) {
        let foot = |way: Vec2| self.left.center() - way * 0.5 * self.left.size();
        let room = area.shrink(STAND + 0.5 * HIT);
        let there = |way: &&Vec2| room.contains(lying.seen(foot(**way) + **way * self.stands(0.0)));
        let way = ways.iter().find(there).copied().unwrap_or(ways[0]);
        let stands = self.stands(part * self.travel());
        (foot(way), foot(way) + way * stands, way)
    }

    /// Its line this much further in than its sides, round where its corners are.
    fn line(&self, inset: f32) -> Vec<Pos2> {
        let fade = self.feather * self.shorter;
        let radius = (self.round * 0.5 * self.shorter).max(fade) - inset;
        let inside = self.left.shrink(inset + radius);
        let corners = [
            (inside.right_bottom(), 0.0),
            (inside.left_bottom(), 0.25),
            (inside.left_top(), 0.5),
            (inside.right_top(), 0.75),
        ];
        let arc = |(middle, from): (Pos2, f32)| {
            (0..=STEPS).map(move |i| {
                let angle = from + 0.25 * f32::from(i) / f32::from(STEPS);
                middle + radius * Vec2::angled(angle * TAU)
            })
        };
        let mut line: Vec<Pos2> = corners.into_iter().flat_map(arc).collect();
        line.extend(line.first().copied());
        line
    }

    /// The shape its corners give it, and where its fade is over.
    pub(super) fn draw(&self, painter: &Painter, lying: &Lying, theme: &Theme) {
        let seen = |line: &[Pos2]| line.iter().map(|at| lying.seen(*at)).collect();
        let under = Stroke::new(3.0, Color32::from_black_alpha(80));
        if self.round > 0.0 {
            // The sides between its corners are the picture's own, drawn already.
            for corner in self.line(0.0).chunks_exact(usize::from(STEPS) + 1) {
                let line: Vec<Pos2> = seen(corner);
                painter.add(Shape::line(line.clone(), under));
                painter.add(Shape::line(line, Stroke::new(1.0, theme.text_muted())));
            }
        }
        if self.feather > 0.0 {
            let line: Vec<Pos2> = seen(&self.line(self.feather * self.shorter));
            painter.add(Shape::line(line.clone(), under));
            let ink = Stroke::new(1.0, theme.text_primary());
            painter.extend(Shape::dashed_line(&line, ink, 5.0, 4.0));
        }
    }

    /// The handles, each answered by `take`.
    pub(super) fn grips(
        &self,
        painter: &Painter,
        lying: &Lying,
        area: Rect,
        theme: &Theme,
        mut take: impl FnMut(Pull, &str, Pos2, Vec2) -> Response,
    ) {
        const RIGHT: Vec2 = vec2(-1.0, 0.0);
        const LEFT: Vec2 = vec2(1.0, 0.0);
        const BOTTOM: Vec2 = vec2(0.0, -1.0);
        // The longer way in first. The top is where it is turned by.
        let sides = if self.left.width() < self.left.height() {
            [BOTTOM, RIGHT, LEFT]
        } else {
            [RIGHT, LEFT, BOTTOM]
        };
        let corners = [
            vec2(1.0, 1.0),
            vec2(-1.0, -1.0),
            vec2(-1.0, 1.0),
            vec2(1.0, -1.0),
        ];
        let feather = self.stood(&sides, self.feather / 0.5, lying, area);
        let round = self.stood(&corners, self.round, lying, area);
        for (pull, name, (foot, at, way)) in [
            (Pull::Feather(feather.2), "feather", feather),
            (Pull::Round(round.2), "round", round),
        ] {
            // With no room on any side they wait further in than the corners do.
            let place = reachable(lying.seen(at), lying.middle, area.shrink(STAND));
            if self.shorter < SMALL {
                line(painter, [lying.seen(foot), place], theme);
            }
            let way = lying.seen(way.to_pos2()) - lying.middle;
            let handle = take(pull, name, place, way);
            let ink = if lit(&handle) {
                theme.primary()
            } else {
                theme.text_primary()
            };
            // Hollow, where the ones that move the picture are full.
            let ring = Stroke::new(2.0, ink);
            painter.circle(place, HANDLE * 0.6, theme.edge(), ring);
        }
    }

    /// What a drag `by` this much along the picture's own sides makes of it. It catches on nothing
    /// at all.
    pub(super) fn pulled(&self, pull: Pull, by: Vec2, catching: bool) -> (Knob, f32) {
        let (knob, was, most, way) = match pull {
            Pull::Feather(way) => (Knob::Feather, self.feather, 0.5, way),
            Pull::Round(way) => (Knob::Round, self.round, 1.0, way),
        };
        let along = by.dot(way) / way.length_sq();
        let part = (was / most + along / self.travel()).clamp(0.0, 1.0);
        // A small picture keeps most of the way for what is not nothing.
        let catches = catching && part < (REACH / self.travel()).min(0.1);
        (
            knob,
            if catches {
                0.0
            } else {
                tidy(part * most, false)
            },
        )
    }
}

const _: () = assert!(REACH < STAND);
