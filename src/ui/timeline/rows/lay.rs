// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where everything is: which point a frame is at, which row a height is in, and back.
//!
//! **Rows are measured from the middle**, the line between the pictures and the sounds, as they
//! are counted. A row made in front of the others, or taken away, then moves none of the rows
//! that were there, and a row under the pointer stays under it while a drag makes one.

use super::rolls::{self, Rolls};
use super::time;
use super::verbs::Reach;
use crate::graph::{Graph, Node, NodeId};
use crate::timeline::{Clip, Fps, Frames, Row, RowId, RowKind, Timeline};
use crate::ui::canvas::{PORT_HIT_SCALE, PORT_RADIUS};
use eframe::egui::{Pos2, Rect};
use std::collections::HashMap;

/// The bar over the ruler, the ruler, and the strip under it the marks are in.
pub(super) const BAR: f32 = 32.0;
pub(super) const RULER: f32 = 20.0;
pub(super) const MARKS: f32 = 16.0;

/// How wide the rows' names are.
pub(super) const HEADS: f32 = 132.0;

/// How tall a row is: of pictures, of sounds, of captions, which are one line beside two dots.
const PICTURE: f32 = 56.0;
const SOUND: f32 = 42.0;
const CAPTIONS: f32 = 32.0;
/// And one that is a number.
const AUTOMATION: f32 = 56.0;
/// One of hits.
const ACTIONS: f32 = 42.0;

/// The line between the pictures and the sounds.
pub(super) const MIDDLE: f32 = 6.0;

/// Room over the first row and under the last, to let go of a clip in for a row of its own.
const AIR: f32 = 30.0;

/// Points before the first frame, so a clip that starts there has an edge to take hold of.
pub(super) const LEAD: f32 = 10.0;

/// The closest it is looked at, in points to a frame.
const CLOSEST: f32 = 80.0;

/// What an empty timeline shows, in seconds.
const EMPTY: f64 = 60.0;

/// The least one shows with the first clips on it, in seconds.
const BEGUN: f64 = 10.0;

/// The least a row is, which has the name of a clip on it, and the most.
const HEIGHTS: (f32, f32) = (20.0, 240.0);

/// How tall this row is until a hand says otherwise.
pub(super) fn height(row: &Row) -> f32 {
    match row.kind {
        RowKind::Picture if row.captions.is_some() => CAPTIONS,
        RowKind::Picture => PICTURE,
        RowKind::Sound => SOUND,
    }
}

/// How tall the rows are together.
#[derive(Debug, Clone, Default)]
pub(super) struct Heights {
    /// Those that a hand has made taller or shorter. Every other is as tall as its kind is.
    set: HashMap<RowId, f32>,
    /// The rows there are that are nodes, under the pictures.
    nodes: Vec<Seat>,
}

/// A row that is a node.
#[derive(Debug, Clone, Copy)]
struct Seat {
    id: NodeId,
    tall: f32,
    dots: Dots,
}

/// Where the ways out of a row that is a node are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dots {
    /// This many, one under another.
    Beside(usize),
    /// Those of notes whose row is open, each at the part it is of.
    Apart,
}

impl Heights {
    pub fn of(&self, row: &Row) -> f32 {
        self.set
            .get(&row.id)
            .copied()
            .unwrap_or_else(|| height(row))
    }

    pub fn set(&mut self, row: &Row, tall: f32) {
        let tall = tall.round().clamp(HEIGHTS.0, HEIGHTS.1);
        if (tall - height(row)).abs() < 0.5 {
            self.set.remove(&row.id);
        } else {
            self.set.insert(row.id, tall);
        }
    }

    /// The rows of the timeline `node` is that are nodes, as they are now.
    pub fn follow(&mut self, graph: &Graph, node: NodeId, rolls: &Rolls) {
        let seat = |(id, row): (NodeId, &Node)| {
            let (tall, dots) = if row.notes().is_some() {
                let dots = if rolls.is_open(id) {
                    Dots::Apart
                } else {
                    Dots::Beside(2)
                };
                (rolls.tall(id), dots)
            } else if row.hits().is_some() {
                (ACTIONS, Dots::Beside(1))
            } else {
                (AUTOMATION, Dots::Beside(1))
            };
            Seat { id, tall, dots }
        };
        self.nodes = graph.node_rows(node).map(seat).collect();
    }

    /// How tall those are together.
    fn middle(&self) -> f32 {
        self.nodes.iter().map(|seat| seat.tall).sum()
    }

    pub fn stack(&self, timeline: &Timeline) -> Stack {
        let tall = |kind| {
            let rows = timeline.rows.iter().filter(|r| r.kind == kind);
            rows.map(|row| self.of(row)).sum()
        };
        Stack {
            pictures: tall(RowKind::Picture),
            nodes: self.middle(),
            sounds: tall(RowKind::Sound),
        }
    }
}

/// How tall the rows of each kind are together.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stack {
    pictures: f32,
    nodes: f32,
    sounds: f32,
}

impl Stack {
    /// With the room round them.
    fn all(self) -> f32 {
        self.pictures + self.nodes + self.sounds + MIDDLE + 2.0 * AIR
    }
}

/// One row on screen.
#[derive(Debug, Clone, Copy)]
pub(super) struct Lane {
    pub id: RowId,
    pub kind: RowKind,
    /// Counted from the middle, nearest first.
    pub level: usize,
    pub rect: Rect,
    /// How many ways it has into the patches.
    pub ways: usize,
}

/// One pass's geometry.
#[derive(Debug, Clone)]
pub(super) struct Lay {
    pub bar: Rect,
    pub ruler: Rect,
    /// The rows' names, and beside them the rows.
    pub heads: Rect,
    pub lanes: Rect,
    /// The frame at the left edge, and points to a frame.
    pub first: f64,
    pub scale: f32,
    /// Where the pictures end.
    pub middle: f32,
    pub heights: Heights,
    /// Every row, down the screen.
    pub rows: Vec<Lane>,
}

impl Lay {
    /// The parts of `whole`, with nothing on them yet.
    pub fn new(whole: Rect) -> Self {
        let (bar, rest) = whole.split_top_bottom_at_y(whole.min.y + BAR);
        let (top, rows) = rest.split_top_bottom_at_y(rest.min.y + RULER + MARKS);
        let heads = HEADS.min(whole.width() * 0.4);
        let (heads, lanes) = rows.split_left_right_at_x(rows.min.x + heads);
        Self {
            bar,
            ruler: top.with_min_x(lanes.min.x),
            heads,
            lanes,
            first: 0.0,
            scale: 1.0,
            middle: lanes.min.y,
            heights: Heights::default(),
            rows: Vec::new(),
        }
    }

    /// Put every row of `timeline` at its place about the middle.
    pub fn seat(&mut self, timeline: &Timeline) {
        let count = |kind| timeline.rows.iter().filter(|r| r.kind == kind).count();
        let mut y = self.middle - self.heights.stack(timeline).pictures;
        let (mut pictures, mut sounds) = (count(RowKind::Picture), 0);
        self.rows.clear();
        for row in &timeline.rows {
            let level = match row.kind {
                RowKind::Picture => {
                    pictures -= 1;
                    pictures
                }
                RowKind::Sound => {
                    if sounds == 0 {
                        y = self.sounds();
                    }
                    sounds += 1;
                    sounds - 1
                }
            };
            let bottom = y + self.heights.of(row);
            self.rows.push(Lane {
                id: row.id,
                kind: row.kind,
                level,
                rect: Rect::from_x_y_ranges(self.lanes.x_range(), y..=bottom),
                ways: super::dots::ways(row).count(),
            });
            y = bottom;
        }
    }

    /// Where the sounds begin.
    pub fn sounds(&self) -> f32 {
        self.middle + self.heights.middle() + MIDDLE
    }

    /// Where each row that is a node is.
    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, Rect)> {
        let mut y = self.middle;
        self.heights.nodes.iter().map(move |seat| {
            let rect = Rect::from_x_y_ranges(self.lanes.x_range(), y..=y + seat.tall);
            y = rect.max.y;
            (seat.id, rect)
        })
    }

    /// Where the dots of each are taken hold of.
    pub fn node_dots(&self) -> impl Iterator<Item = (NodeId, Vec<Rect>)> {
        let seats = self.heights.nodes.iter().zip(self.nodes());
        seats.map(|(seat, (id, rect))| {
            let dots = match seat.dots {
                Dots::Beside(many) => self.dots(rect, many).collect(),
                Dots::Apart => {
                    let [head, _, foot] = rolls::parts(rect);
                    self.dots(head, 1).chain(self.dots(foot, 1)).collect()
                }
            };
            (id, dots)
        })
    }

    /// Where each of this many dots of the row at `rect` is taken hold of, half of it over the lanes,
    /// one under another as a node's outputs are.
    pub fn dots(&self, rect: Rect, many: usize) -> impl Iterator<Item = Rect> + use<> {
        let side = PORT_RADIUS * PORT_HIT_SCALE;
        // Clear of the line under a row, which is taken hold of as well.
        let tall = side.min((rect.height() - 6.0) / many as f32);
        let first = rect.center().y - tall * many.saturating_sub(1) as f32 * 0.5;
        let x = self.lanes.min.x;
        (0..many).map(move |nth| {
            let at = Pos2::new(x, first + tall * nth as f32);
            Rect::from_center_size(at, eframe::egui::vec2(side, tall))
        })
    }

    /// Whether this is on the dot of a row.
    pub fn on_dot(&self, at: Pos2) -> bool {
        let rows = self.rows.iter().map(|lane| (lane.rect, lane.ways));
        let mut dots = rows.flat_map(|(rect, many)| self.dots(rect, many));
        let mut nodes = self.node_dots().flat_map(|(_, dots)| dots);
        dots.any(|dot| dot.contains(at)) || nodes.any(|dot| dot.contains(at))
    }

    /// Where a frame is, or a part of one.
    pub fn x(&self, frame: f64) -> f32 {
        self.lanes.min.x + ((frame - self.first) * f64::from(self.scale)) as f32
    }

    /// The frame at `x`, with its part of one.
    pub fn frame(&self, x: f32) -> f64 {
        self.first + f64::from(x - self.lanes.min.x) / f64::from(self.scale)
    }

    /// The frame whose start is nearest `x`.
    pub fn nearest(&self, x: f32) -> Frames {
        (self.frame(x).round() as Frames).max(0)
    }

    /// How many whole frames `points` are.
    pub fn reach(&self, points: f32) -> Frames {
        (points / self.scale).floor() as Frames
    }

    /// Whether this frame is in sight.
    pub fn shows(&self, frame: f64) -> bool {
        self.lanes.x_range().contains(self.x(frame))
    }

    /// The row at this height.
    pub fn lane_at(&self, y: f32) -> Option<&Lane> {
        self.rows.iter().find(|l| l.rect.y_range().contains(y))
    }

    /// How far out from the middle this height is, for a clip of `kind`: a row there is, or the
    /// one past the last, which would be made.
    pub fn level(&self, kind: RowKind, y: f32) -> usize {
        let of = self.rows.iter().filter(|l| l.kind == kind);
        let past = |l: &&Lane| match kind {
            RowKind::Picture => y < l.rect.min.y,
            RowKind::Sound => y > l.rect.max.y,
        };
        of.filter(past).count()
    }

    /// Where `clip` is on `lane`.
    pub fn clip(&self, lane: &Lane, clip: &Clip) -> Rect {
        let x = self.x(clip.start as f64)..=self.x(clip.end() as f64);
        Rect::from_x_y_ranges(x, lane.rect.y_range()).shrink2(eframe::egui::vec2(0.0, 2.0))
    }

    /// The clip under `at`. Where two overlap it is the one coming in, whose the transition is,
    /// up to where a hand takes hold of the other's end.
    pub fn clip_at<'t>(&self, timeline: &'t Timeline, at: Pos2) -> Option<&'t Clip> {
        let lane = self.lane_at(at.y)?;
        let row = timeline.row(lane.id)?;
        // A clip shorter than a hand is wide is taken from a little to either side of it.
        let near = |clip: &&Clip| {
            let rect = self.clip(lane, clip);
            let slack = ((LEAST - rect.width()) * 0.5).max(0.0);
            rect.expand2(eframe::egui::vec2(slack, 2.0)).contains(at)
        };
        let from = |clip: &&Clip| {
            let rect = self.clip(lane, clip);
            let off = (at.x - rect.min.x).abs().min((at.x - rect.max.x).abs());
            (off * 16.0) as i64
        };
        let on = |clip: &&Clip| self.clip(lane, clip).x_range().contains(at.x);
        let mut both = row.clips.iter().filter(on);
        if let (Some(going), Some(coming)) = (both.next(), both.next()) {
            let (from, to) = (self.clip(lane, coming).min.x, self.clip(lane, going).max.x);
            let held = to - at.x <= HOLD.min((to - from) * 0.5);
            return Some(if held { going } else { coming });
        }
        row.clips.iter().filter(near).min_by_key(from)
    }
}

/// How far in from its end a clip is still held by it, its fade's handle with it.
const HOLD: f32 = 10.0;

/// The narrowest a hand can take hold of.
pub(super) const LEAST: f32 = 16.0;

/// What there is to look at along a timeline.
#[derive(Debug, Clone, Copy)]
pub(super) struct Extent {
    /// Where it ends: 0 on one that nothing has been put on.
    pub end: Frames,
    pub fps: Fps,
}

/// How the rows are scrolled and how closely they are looked at, held between passes in a
/// [`Desk`](super::super::Desk): what this reads from it and leaves in it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sight {
    pub first: f64,
    pub scale: f32,
    pub down: f32,
}

/// What the rows were when they were last drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Seen {
    /// How tall the pictures were together, and the room there was for the rows.
    pictures: f32,
    room: f32,
}

impl Seen {
    /// A row of pictures is `by` points taller, and it is what is under it that makes room.
    pub fn taller(&mut self, by: f32) {
        self.pictures += by;
    }
}

impl Sight {
    /// All of a timeline, from its start.
    pub fn whole(lanes: Rect, of: Extent) -> Self {
        let end = match of.end {
            0 => of.fps.frames(EMPTY),
            end => end as f64,
        };
        let scale = Self::fit(lanes, end);
        Self {
            first: -f64::from(LEAD / scale),
            scale,
            down: 0.0,
        }
    }

    /// The first of `timeline`, from its start: what is on it has half of the width, and the next
    /// the other.
    pub fn begun(lanes: Rect, timeline: &Timeline) -> Self {
        let least = timeline.fps.frames(BEGUN);
        let wide = (timeline.end() as f64 * 2.0).max(least);
        let room = f64::from((lanes.width() - LEAD).max(1.0));
        let scale = (room / wide).min(f64::from(CLOSEST)) as f32;
        Self {
            first: -f64::from(LEAD / scale),
            scale,
            down: 0.0,
        }
    }

    fn fit(lanes: Rect, frames: f64) -> f32 {
        // Room after the last clip, to add the next.
        let room = (lanes.width() - LEAD) * 0.94;
        (f64::from(room.max(1.0)) / frames.max(1.0)).min(f64::from(CLOSEST)) as f32
    }

    /// The least and the most a zoom comes to, in points to a frame.
    fn ends(lanes: Rect, of: Extent) -> (f32, f32) {
        let least = of.end.max(of.fps.nearest(EMPTY));
        let whole = Self::fit(lanes, least as f64);
        (whole * 0.25, CLOSEST.max(whole))
    }

    /// How far it is from there, and whether it is all of the timeline.
    pub fn reach(&self, lanes: Rect, of: Extent) -> Reach {
        let (least, most) = Self::ends(lanes, of);
        let whole = Self::whole(lanes, of);
        let near = |a: f32, b: f32| (a / b - 1.0).abs() < 1e-3;
        let first = (self.first - whole.first) * f64::from(self.scale);
        Reach {
            closest: self.scale >= most || near(self.scale, most),
            smallest: self.scale <= least || near(self.scale, least),
            fits: near(self.scale, whole.scale) && first.abs() < 1.0,
        }
    }

    /// `factor` times as close, with what is at `x` staying there.
    pub fn zoom(&mut self, lanes: Rect, of: Extent, x: f32, factor: f32) {
        let (least, most) = Self::ends(lanes, of);
        let scale = (self.scale * factor).clamp(least, most);
        let off = f64::from(x - lanes.min.x);
        self.first += off / f64::from(self.scale) - off / f64::from(scale);
        self.scale = scale;
        self.first = self.first.max(-f64::from(LEAD / scale));
    }

    /// `by` points along time, no further than where the last clip has half the room.
    pub fn slide(&mut self, lanes: Rect, of: Extent, by: f32) {
        let least = -f64::from(LEAD / self.scale);
        let half = f64::from(lanes.width() * 0.5 / self.scale);
        let most = (of.end as f64 - half).max(least).max(self.first);
        self.first = (self.first + f64::from(by / self.scale)).clamp(least, most);
    }

    /// `by` points down the rows, as far as there are any out of sight.
    pub fn scroll(&mut self, room: f32, stack: Stack, by: f32) {
        let over = (stack.all() - room).max(0.0);
        if over > 0.0 {
            self.down = (self.down + by).clamp(0.0, over);
        }
    }

    /// The same under a hand at an edge, which may be on its way to a row there is not yet.
    pub fn creep(&mut self, room: f32, stack: Stack, by: f32) {
        let over = stack.all() - room;
        let (least, most) = (over.min(0.0) - AIR, over.max(0.0) + AIR);
        let to = (self.down + by).clamp(least, most);
        // Never back the other way, where it is already further.
        if by * (to - self.down) > 0.0 {
            self.down = to;
        }
    }

    /// Bring a frame in sight, and some of what comes after it: well in from the edge that it was
    /// at or past.
    pub fn reveal(&mut self, lanes: Rect, frame: f64) {
        let wide = f64::from(lanes.width() / self.scale);
        let lead = f64::from(LEAD / self.scale);
        if frame < self.first || frame > self.first + wide - lead * 4.0 {
            self.first = (frame - wide * 0.2).max(-lead);
        }
    }

    /// Where the middle is, from the top of the rows' room.
    pub fn middle(&self, stack: Stack) -> f32 {
        AIR + stack.pictures - self.down
    }

    /// Keep the rows where they were through a row more or fewer, and in the middle of a room
    /// that has changed. Rows that fit float in it; ones that do not come to its ends and no
    /// further. `held` while a hand is on them, when nothing is pulled back.
    pub fn settle(&mut self, room: f32, stack: Stack, seen: &mut Option<Seen>, held: bool) {
        let (pictures, all) = (stack.pictures, stack.all());
        match seen {
            None => self.down = ((all - room) * 0.5).min(0.0),
            Some(seen) => {
                self.down += pictures - seen.pictures;
                if (seen.room - room).abs() > 0.01 && seen.room > 1.0 {
                    let middle = AIR + pictures - self.down;
                    self.down = AIR + pictures - middle * room / seen.room;
                }
            }
        }
        *seen = Some(Seen { pictures, room });
        if !held {
            // With no pictures to float over the middle, they begin at the top.
            let least = if pictures > 0.0 {
                (all - room).min(0.0)
            } else {
                0.0
            };
            self.down = self.down.clamp(least, (all - room).max(0.0));
        }
    }
}

/// The ruler's marks: every `small` frames a tick, and every `large` a longer one with its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Ticks {
    pub small: Frames,
    pub large: Frames,
}

impl Ticks {
    /// The ones that suit `scale`: a time every so often that it can be read, and as many ticks
    /// between as can be told apart. Frames close by, then seconds, then minutes, then hours.
    pub fn at(fps: Fps, scale: f32) -> Self {
        let second = time::nominal(fps);
        let parts = (1..second).filter(|n| second % n == 0);
        let whole = [
            1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 18000, 36000,
        ];
        let steps: Vec<Frames> = parts.chain(whole.map(|s| s * second)).collect();
        let last = steps[steps.len() - 1];
        let wide = |frames: Frames| frames as f32 * scale;
        let large = steps.iter().copied().find(|s| wide(*s) >= 84.0);
        let large = large.unwrap_or(last);
        let small = steps.iter().copied();
        let small = small.filter(|s| large % s == 0 && wide(*s) >= 7.0).min();
        Self {
            small: small.unwrap_or(large),
            large,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::{Clip, ClipId, Row, Source};
    use eframe::egui::{pos2, vec2};

    const NOTHING: Extent = Extent {
        end: 0,
        fps: Fps::whole(30),
    };

    fn room() -> Rect {
        Rect::from_min_size(
            pos2(0.0, 0.0),
            vec2(HEADS + 1000.0, BAR + RULER + MARKS + 300.0),
        )
    }

    #[test]
    fn a_frame_is_where_it_says_and_back() {
        let mut lay = Lay::new(room());
        (lay.first, lay.scale) = (100.0, 4.0);
        assert_eq!(lay.x(100.0), HEADS);
        assert_eq!(lay.x(110.0), HEADS + 40.0);
        assert_eq!(lay.nearest(HEADS + 41.0), 110);
        assert_eq!(lay.nearest(HEADS + 43.0), 111);
        assert_eq!(lay.reach(8.0), 2);
    }

    #[test]
    fn a_height_is_a_row_counted_from_the_middle() {
        let mut timeline = Timeline::default();
        timeline
            .rows
            .insert(0, Row::new(RowId(9), RowKind::Picture));
        let mut lay = Lay::new(room());
        lay.middle = lay.lanes.min.y + 150.0;
        lay.seat(&timeline);
        let level = |kind, y: f32| lay.level(kind, lay.middle + y);
        assert_eq!(level(RowKind::Picture, 50.0), 0, "under the pictures");
        assert_eq!(level(RowKind::Picture, -10.0), 0);
        assert_eq!(level(RowKind::Picture, -60.0), 1);
        assert_eq!(level(RowKind::Picture, -120.0), 2, "a row that is made");
        assert_eq!(level(RowKind::Sound, 10.0), 0);
        assert_eq!(level(RowKind::Sound, 60.0), 1, "and here");
        assert_eq!(lay.lane_at(lay.middle - 60.0).map(|l| l.id), Some(RowId(9)));
        assert!(lay.lane_at(lay.middle + 3.0).is_none(), "the line between");
    }

    #[test]
    fn a_row_more_moves_none_that_was_there() {
        let mut timeline = Timeline::default();
        let mut sight = Sight::whole(Lay::new(room()).lanes, NOTHING);
        let mut seen = None;
        let stack = |timeline: &Timeline| Heights::default().stack(timeline);
        sight.settle(300.0, stack(&timeline), &mut seen, false);
        let middle = sight.middle(stack(&timeline));
        // 30 + 56 + 6 + 42 + 30 is 164 of 300, so 68 is over them.
        assert_eq!(middle, 68.0 + 30.0 + 56.0);
        timeline
            .rows
            .insert(0, Row::new(RowId(9), RowKind::Picture));
        sight.settle(300.0, stack(&timeline), &mut seen, false);
        assert_eq!(sight.middle(stack(&timeline)), middle);
        sight.settle(600.0, stack(&timeline), &mut seen, false);
        assert_eq!(
            sight.middle(stack(&timeline)),
            middle * 2.0,
            "with its room"
        );
    }

    /// The first clips have half of the width, and a short one no more than its part of ten
    /// seconds. All of a timeline is another view, which is as wide as what is on it.
    #[test]
    fn the_first_clips_leave_room_for_the_next() {
        let lanes = Lay::new(room()).lanes;
        for (long, wide) in [(240, 480.0), (30, 300.0), (90_000, 180_000.0)] {
            let mut timeline = Timeline::default();
            let source = Source::Video("assets/a.mp4".into());
            let clip = Clip::new(ClipId(9), source, 0, long);
            timeline.rows[0].clips.push(clip);
            let sight = Sight::begun(lanes, &timeline);
            let shown = f64::from((lanes.width() - LEAD) / sight.scale);
            assert!((shown / wide - 1.0).abs() < 1e-3, "{long}: {shown}");
            assert!((sight.first * f64::from(sight.scale) + f64::from(LEAD)).abs() < 1e-3);
            let all = Extent {
                end: long,
                ..NOTHING
            };
            assert!(Sight::whole(lanes, all).scale > sight.scale * 1.8);
        }
    }

    #[test]
    fn a_zoom_keeps_what_is_under_the_pointer() {
        let mut lay = Lay::new(room());
        let mut sight = Sight::whole(lay.lanes, NOTHING);
        (sight.first, sight.scale) = (100.0, 2.0);
        (lay.first, lay.scale) = (sight.first, sight.scale);
        let under = lay.frame(500.0);
        sight.zoom(lay.lanes, NOTHING, 500.0, 3.0);
        (lay.first, lay.scale) = (sight.first, sight.scale);
        assert_eq!(lay.scale, 6.0);
        assert!((lay.frame(500.0) - under).abs() < 1e-3);
        sight.zoom(lay.lanes, NOTHING, 500.0, 1e9);
        assert_eq!(sight.scale, CLOSEST);
        sight.zoom(lay.lanes, NOTHING, 500.0, 1e-9);
        assert!(sight.scale > 0.0 && sight.first <= 0.0);
    }

    #[test]
    fn ticks_go_from_frames_to_minutes() {
        let at = |fps, scale| {
            let t = Ticks::at(fps, scale);
            (t.small, t.large)
        };
        let thirty = Fps::whole(30);
        assert_eq!(at(thirty, 80.0), (1, 2));
        assert_eq!(at(thirty, 10.0), (1, 10));
        assert_eq!(at(thirty, 3.0), (3, 30));
        assert_eq!(at(thirty, 0.3), (30, 300));
        assert_eq!(at(thirty, 0.02), (450, 9000));
        assert_eq!(at(Fps::whole(25), 10.0), (1, 25), "a rate with few parts");
        assert_eq!(at(Fps::ntsc(30), 3.0), (3, 30));
    }
}
