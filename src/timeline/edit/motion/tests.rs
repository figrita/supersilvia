// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::tests::{set, with};
use super::*;
use crate::timeline::edit::trimming;
use crate::timeline::{End, Fit, Shape};

/// One picture of `size` on a wide frame, 100 frames long, as `to` leaves it.
fn still(size: (u32, u32), to: impl FnMut(&mut Clip)) -> Still {
    let (timeline, ids) = with(&[(0, 100)]);
    let mut timeline = Timeline {
        frame: (1920, 1080),
        ..timeline
    };
    timeline = timeline
        .apply(&setting(&timeline, &set(&[ids[0].0]), to))
        .unwrap();
    Still { timeline, size }
}

struct Still {
    timeline: Timeline,
    size: (u32, u32),
}

impl Still {
    fn clip(&self) -> &Clip {
        self.timeline.clips().next().unwrap()
    }

    fn give(&self, motion: Motion) -> Self {
        let ids = BTreeSet::from([self.clip().id]);
        let changes = animating(&self.timeline, &ids, motion, |_| Some(self.size));
        Self {
            timeline: self.timeline.apply(&changes).unwrap(),
            size: self.size,
        }
    }

    fn has(&self) -> Option<Motion> {
        motion_of(self.clip(), self.timeline.frame, Some(self.size))
    }

    /// A number's keys, to four places.
    fn keys(&self, knob: Knob) -> Vec<(Frames, f64)> {
        let curve = self.clip().curves.get(&knob);
        let keys = curve.into_iter().flat_map(Curve::keys);
        keys.map(|key| (key.at, (f64::from(key.value) * 1e4).round() / 1e4))
            .collect()
    }

    /// Whether all of the frame is on the picture at a frame of the clip: each corner of it,
    /// turned back into the picture's own square.
    fn fills(&self, at: Frames) -> bool {
        let clip = self.clip();
        let knob = |knob| f64::from(clip.knob(knob, at));
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let (across, down) = (1920.0 / w, 1080.0 / h);
        let times = match clip.fit {
            Fit::Fill => across.max(down),
            Fit::Own => 1.0,
            Fit::Inside | Fit::Blurred => across.min(down),
        };
        let half = [(w, 1920.0), (h, 1080.0)].map(|(side, whole)| {
            // One a part of a pixel short is drawn to the edge.
            let side = side * times;
            let side = if (side - whole).abs() < 1.0 {
                whole
            } else {
                side
            };
            side * knob(Knob::Scale) / 1080.0
        });
        let (sin, cos) = (knob(Knob::Turn) * std::f64::consts::TAU).sin_cos();
        let mut corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter();
        corners.all(|(x, y)| {
            let (x, y) = (x * 16.0 / 9.0 - knob(Knob::X), y - knob(Knob::Y));
            let (x, y) = (x * cos + y * sin, y * cos - x * sin);
            let from = [knob(Knob::Left), knob(Knob::Bottom)];
            let to = [knob(Knob::Right), knob(Knob::Top)];
            [(x, half[0], from[0], to[0]), (y, half[1], from[1], to[1])]
                .into_iter()
                .all(|(v, half, from, to)| {
                    let least = -half + 2.0 * half * from;
                    let most = half - 2.0 * half * to;
                    v >= least - 5e-4 && v <= most + 5e-4
                })
        })
    }
}

const WIDE: (u32, u32) = (1920, 1080);

#[test]
fn a_zoom_is_two_keys_on_the_scale_and_nothing_else() {
    let near = still(WIDE, |_| {}).give(Motion::ZoomIn);
    assert_eq!(near.keys(Knob::Scale), [(0, 1.0), (99, 1.2)]);
    assert_eq!(near.clip().curves.len(), 1);
    assert_eq!(
        near.clip().curves[&Knob::Scale].keys()[0].ease,
        Ease::Smooth
    );
    let away = near.give(Motion::ZoomOut);
    assert_eq!(away.keys(Knob::Scale), [(0, 1.2), (99, 1.0)]);
}

#[test]
fn a_pan_comes_nearer_only_where_the_picture_has_nothing_to_spare() {
    // A picture of the frame's shape is a fifth larger, and goes 0.18 of half the frame either way:
    // 0.18 x 16/9 = 0.32 across. The view goes right, so the picture goes left.
    let right = still(WIDE, |_| {}).give(Motion::PanRight);
    assert_eq!(right.keys(Knob::X), [(0, 0.32), (99, -0.32)]);
    assert_eq!(right.keys(Knob::Scale), [(0, 1.2), (99, 1.2)]);
    let up = right.give(Motion::PanUp);
    assert_eq!(up.keys(Knob::Y), [(0, 0.18), (99, -0.18)]);
    assert_eq!(up.keys(Knob::X), []);

    // A square one that fills the frame has 7/9 over at the top and nothing at the sides.
    let square = still((1000, 1000), |c| c.fit = Fit::Fill);
    let down = square.give(Motion::PanDown);
    assert_eq!(down.keys(Knob::Y), [(0, -0.18), (99, 0.18)]);
    assert_eq!(down.keys(Knob::Scale), []);
    let left = square.give(Motion::PanLeft);
    assert_eq!(left.keys(Knob::X), [(0, -0.32), (99, 0.32)]);
    assert_eq!(left.keys(Knob::Scale), [(0, 1.2), (99, 1.2)]);

    // 16:10 has a ninth over, which is enough to go that far and stay the size it is.
    let up = still((1600, 1000), |c| c.fit = Fit::Fill).give(Motion::PanUp);
    assert_eq!(up.keys(Knob::Y), [(0, 0.1111), (99, -0.1111)]);
    assert_eq!(up.keys(Knob::Scale), []);

    // A square one inside the frame shows both its sides already, and goes along between them.
    let inside = still((1000, 1000), |_| {}).give(Motion::PanLeft);
    assert_eq!(inside.keys(Knob::X), [(0, -0.32), (99, 0.32)]);
    assert_eq!(inside.keys(Knob::Scale), []);
}

/// Pictures that fill the frame, each another way.
fn filling() -> Vec<Still> {
    let at = |x: f32, y: f32, scale: f32| {
        move |c: &mut Clip| {
            c.fit = Fit::Fill;
            for (knob, v) in [(Knob::X, x), (Knob::Y, y), (Knob::Scale, scale)] {
                c.set(knob, v);
            }
        }
    };
    let turned = |c: &mut Clip| {
        at(0.05, -0.1, 1.9)(c);
        c.set(Knob::Turn, 0.06);
    };
    let cut = |c: &mut Clip| {
        at(-0.2, 0.0, 1.7)(c);
        c.set(Knob::Left, 0.1);
        c.set(Knob::Top, 0.2);
    };
    vec![
        still(WIDE, |_| {}),
        still((854, 480), |_| {}),
        still((3000, 4000), at(0.0, 0.0, 1.0)),
        still((3000, 4000), at(0.0, 1.0, 1.0)),
        still((4000, 3000), at(0.0, 0.3, 1.0)),
        still((6000, 1000), at(1.5, 0.0, 1.05)),
        still((1000, 1000), at(-0.1, 0.2, 1.1)),
        still(WIDE, turned),
        still((1000, 1000), cut),
    ]
}

#[test]
fn no_side_that_was_out_of_the_frame_comes_into_it() {
    for (i, picture) in filling().iter().enumerate() {
        assert!(picture.fills(0), "{i} fills the frame to begin with");
        for motion in Motion::ALL {
            let moved = picture.give(motion);
            let bare = (0..100).find(|at| !moved.fills(*at));
            assert_eq!(bare, None, "{i}, {}", motion.label());
        }
    }
}

#[test]
fn none_puts_every_number_back_and_another_takes_its_place() {
    let small = still(WIDE, |c| {
        c.set(Knob::X, 0.6);
        c.set(Knob::Y, -0.35);
        c.set(Knob::Scale, 0.4);
    });
    let all = filling().into_iter().chain([small]);
    for (i, picture) in all.enumerate() {
        for motion in Motion::ALL {
            let moved = picture.give(motion);
            assert_eq!(moved.has(), Some(motion), "{i}");
            let said = motion.label();
            assert_eq!(
                moved.give(Motion::Still).clip(),
                picture.clip(),
                "{i}, {said}"
            );
            for then in Motion::ALL {
                let after = moved.give(then);
                assert_eq!(after.clip(), picture.give(then).clip(), "{i}, {said}");
            }
        }
    }
}

#[test]
fn keys_of_a_hands_making_are_no_motion_and_leave_the_clip_where_its_middle_was() {
    let hand = still(WIDE, |c| {
        // Up to 1.5, level there past its middle, and down again.
        for (at, value) in [(0, 1.0), (40, 1.5), (60, 1.5), (99, 1.0)] {
            c.key(Knob::Scale, at);
            c.turn(Knob::Scale, at, value);
        }
    });
    assert_eq!(hand.has(), None);
    let still = hand.give(Motion::Still);
    assert!(still.clip().curves.is_empty());
    assert_eq!(still.clip().knob(Knob::Scale, 0), 1.5);
    assert_eq!(
        hand.give(Motion::ZoomIn).keys(Knob::Scale),
        [(0, 1.5), (99, 1.8)]
    );
}

#[test]
fn a_clip_trimmed_keeps_its_keys_and_is_given_the_motion_again_over_what_it_is_then() {
    let moved = still(WIDE, |_| {}).give(Motion::ZoomIn);
    let id = moved.clip().id;
    let trimmed = |end, to| {
        let changes = trimming(&moved.timeline, id, end, to, |_| Shape {
            seconds: Some(60.0),
            ..Shape::default()
        });
        Still {
            timeline: moved.timeline.apply(&changes).unwrap(),
            size: WIDE,
        }
    };
    let longer = trimmed(End::Finish, 150);
    assert_eq!(longer.keys(Knob::Scale), [(0, 1.0), (99, 1.2)]);
    assert_eq!(longer.has(), None);
    let again = longer.give(Motion::ZoomIn);
    assert_eq!(again.keys(Knob::Scale), [(0, 1.0), (149, 1.2)]);
    let shorter = trimmed(End::Start, 20);
    assert_eq!(shorter.keys(Knob::Scale), [(-20, 1.0), (79, 1.2)]);
    assert_eq!(
        shorter.give(Motion::ZoomOut).keys(Knob::Scale),
        [(0, 1.2), (79, 1.0)]
    );
    assert!(shorter.give(Motion::Still).clip().curves.is_empty());
}

#[test]
fn zoom_and_pan_goes_by_the_clips_place_on_its_row() {
    let (timeline, ids) = with(&[(0, 50), (50, 50), (100, 80), (180, 50), (230, 50)]);
    let timeline = Timeline {
        frame: WIDE,
        ..timeline
    };
    let give = |timeline: &Timeline| {
        let all = ids.iter().copied().collect();
        let changes = animating(timeline, &all, Motion::ZoomAndPan, |_| Some(WIDE));
        timeline.apply(&changes).unwrap()
    };
    let moved = give(&timeline);
    let ends = |id: ClipId| {
        let clip = moved.clip(id).unwrap();
        let of = |knob| {
            let keys = clip.curves[&knob].keys();
            [keys[0].value, keys[1].value].map(|v| (v * 100.0).round() / 100.0)
        };
        assert_eq!(
            clip.curves[&Knob::Scale].keys()[1].at,
            clip.length - 1,
            "over its own length"
        );
        [of(Knob::X), of(Knob::Y), of(Knob::Scale)]
    };
    // In to the top right, so the picture goes down and to the left, then out from the top left.
    assert_eq!(ends(ids[0]), [[0.0, -0.32], [0.0, -0.18], [1.0, 1.2]]);
    assert_eq!(ends(ids[1]), [[0.32, 0.0], [-0.18, 0.0], [1.2, 1.0]]);
    assert_eq!(ends(ids[2]), [[0.0, 0.32], [0.0, 0.18], [1.0, 1.2]]);
    assert_eq!(ends(ids[3]), [[-0.32, 0.0], [0.18, 0.0], [1.2, 1.0]]);
    assert_eq!(ends(ids[4]), ends(ids[0]));
    assert_eq!(give(&moved), moved, "the same twice");
}

#[test]
fn words_are_neared_where_they_are_and_one_frame_does_not_move() {
    let title = still(WIDE, |c| c.set(Knob::Y, -0.7));
    let ids = BTreeSet::from([title.clip().id]);
    let changes = animating(&title.timeline, &ids, Motion::ZoomIn, |_| None);
    let near = Still {
        timeline: title.timeline.apply(&changes).unwrap(),
        size: WIDE,
    };
    assert_eq!(near.keys(Knob::Scale), [(0, 1.0), (99, 1.2)]);
    assert_eq!(near.keys(Knob::Y), []);
    assert_eq!(near.clip().knob(Knob::Y, 50), -0.7);

    let one = still(WIDE, |c| c.length = 1);
    assert_eq!(one.give(Motion::PanLeft).clip(), one.clip());
}
