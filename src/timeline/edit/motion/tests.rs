// SPDX-License-Identifier: AGPL-3.0-or-later

use super::super::tests::{set, ten, with};
use super::*;
use crate::timeline::edit::{Lifted, cutting, dressing, keying, replacing, stretching, trimming};
use crate::timeline::{End, Fit, Fps, Shape, Source};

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
        motion_of(self.clip(), self.timeline.frame)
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

/// Every file a minute long.
fn minute(_: &Source) -> Shape {
    Shape {
        seconds: Some(60.0),
        ..Shape::default()
    }
}

impl Still {
    fn after(&self, changes: &[Change]) -> Self {
        Self {
            timeline: self.timeline.apply(changes).unwrap(),
            size: self.size,
        }
    }

    /// One end of the first clip drawn to a frame.
    fn drawn(&self, end: End, to: Frames) -> Self {
        let id = self.clip().id;
        self.after(&trimming(&self.timeline, id, end, to, minute))
    }
}

/// **A clip made longer or shorter moves the same way over what it is then.**
#[test]
fn a_motion_goes_with_the_ends_of_its_clip() {
    let moved = still(WIDE, |_| {}).give(Motion::ZoomIn);
    let longer = moved.drawn(End::Finish, 150);
    assert_eq!(longer.keys(Knob::Scale), [(0, 1.0), (149, 1.2)]);
    let later = longer.drawn(End::Start, 20);
    assert_eq!(later.keys(Knob::Scale), [(0, 1.0), (129, 1.2)]);
    // Down to its one frame, and out again.
    let one = later.drawn(End::Finish, 0);
    assert_eq!(one.clip().length, 1);
    assert_eq!(one.keys(Knob::Scale), [(0, 1.0), (1, 1.2)]);
    let again = one.drawn(End::Finish, 80);
    assert_eq!(again.keys(Knob::Scale), [(0, 1.0), (59, 1.2)]);

    // Any of them, of any picture, and what it is made from is still known.
    for (i, picture) in filling().iter().enumerate() {
        for motion in Motion::ALL {
            let said = motion.label();
            let then = picture.give(motion).drawn(End::Finish, 47);
            assert_eq!(then.has(), Some(motion), "{i}, {said}");
            let ends = then.clip().curves.values().map(|c| c.keys()[1].at);
            assert!(ends.into_iter().all(|at| at == 46), "{i}, {said}");
            let plain = picture.drawn(End::Finish, 47);
            assert_eq!(then.give(Motion::Still).clip(), plain.clip(), "{i}, {said}");
        }
    }
}

/// Other keys on the clip stay where they are on the timeline, as all do that a hand has made or
/// changed, and those on both sides of a cut.
#[test]
fn keys_that_are_no_motions_stay_where_they_are() {
    let moved = still(WIDE, |c| {
        c.key(Knob::Opacity, 30);
        c.turn(Knob::Opacity, 60, 0.5);
    });
    let moved = moved.give(Motion::PanLeft);
    let later = moved.drawn(End::Start, 20);
    assert_eq!(later.keys(Knob::Opacity), [(10, 1.0), (40, 0.5)]);
    assert_eq!(later.keys(Knob::X), [(0, -0.32), (79, 0.32)]);

    let ids = set(&[moved.clip().id.0]);
    let nearer = setting(&moved.timeline, &ids, |c| c.turn(Knob::Scale, 99, 1.4));
    let nearer = moved.after(&nearer);
    assert_eq!(nearer.has(), None);
    let longer = nearer.drawn(End::Finish, 150);
    assert_eq!(longer.keys(Knob::X), [(0, -0.32), (99, 0.32)]);

    let halves = moved.after(&cutting(&moved.timeline, &ids, 40));
    let right = halves.timeline.clips().nth(1).unwrap();
    assert_eq!((halves.has(), right.start), (None, 40));
    let at = |clip: &Clip| {
        let keys = clip.curves[&Knob::X].keys();
        [keys[0].at, keys[1].at]
    };
    assert_eq!((at(halves.clip()), at(right)), ([0, 99], [-40, 59]));
    assert_eq!(at(halves.drawn(End::Finish, 30).clip()), [0, 99]);
}

/// The length of a clip is another in more ways than by its ends.
#[test]
fn a_motion_is_over_all_of_a_clip_however_long_it_has_come_to_be() {
    let moved = still(WIDE, |_| {}).give(Motion::ZoomIn);
    let id = moved.clip().id;
    // Twice as many frames to the second.
    let faster = moved.after(&[Change::Fps(Fps::whole(60))]);
    assert_eq!(faster.clip().length, 200);
    assert_eq!(faster.keys(Knob::Scale), [(0, 1.0), (199, 1.2)]);
    // Played faster or slower by the hand.
    for to in [17, 50, 200, 333] {
        let changes = stretching(&moved.timeline, id, End::Finish, to, minute);
        let keys = [(0, 1.0), (to - 1, 1.2)];
        assert_eq!(moved.after(&changes).keys(Knob::Scale), keys, "{to}");
    }
    // Another file, which has a second and a half.
    let file = Source::Video("assets/b.mp4".into());
    let short = minute(&file).cut_to(Some((0.0, 1.5)));
    let other = moved.after(&replacing(&moved.timeline, id, &file, short));
    assert_eq!(other.keys(Knob::Scale), [(0, 1.0), (44, 1.2)]);
    // The look of one given to another.
    let (timeline, ids) = with(&[(0, 100), (100, 30)]);
    let first = set(&[ids[0].0]);
    let changes = animating(&timeline, &first, Motion::ZoomIn, |_| Some(WIDE));
    let timeline = timeline.apply(&changes).unwrap();
    let like = Lifted::of(&timeline, &first);
    let then = timeline.apply(&dressing(&timeline, &set(&[ids[1].0]), &like));
    let then = then.unwrap();
    let given = then.clip(ids[1]).unwrap();
    assert_eq!(given.curves[&Knob::Scale].keys()[1].at, 29);
}

/// At another speed, whichever way it goes and however that moves, and stretched by a hand. Keys
/// that are no motion's stay on their pictures.
#[test]
fn a_motion_is_over_all_of_a_clip_at_another_speed() {
    let (timeline, ids) = with(&[(0, 100)]);
    let id = ids[0];
    let changes = animating(&timeline, &set(&[id.0]), Motion::ZoomIn, |_| Some(WIDE));
    let zoomed = timeline.apply(&changes).unwrap();
    let zoomed = zoomed.apply(&setting(&zoomed, &set(&[id.0]), |c| {
        c.key(Knob::Opacity, 40);
    }));
    let zoomed = zoomed.unwrap();
    let paced = |to: &dyn Fn(&mut Clip)| keying(&zoomed, id, None, ten, to);
    // Thirty frames at 1 and then 70 at 2.
    let ramp = |c: &mut Clip| {
        c.key(Knob::Speed, 0);
        c.turn(Knob::Speed, 30, 2.0);
        c.curves.get_mut(&Knob::Speed).unwrap().ease(0, Ease::Hold);
    };
    for (changes, long, other) in [
        (paced(&|c| c.speed = 2.0), 50, 20),
        (paced(&|c| c.speed = 0.5), 200, 80),
        (paced(&|c| c.speed = -0.5), 199, 80),
        (paced(&ramp), 65, 35),
        (stretching(&zoomed, id, End::Finish, 150, ten), 150, 60),
    ] {
        let then = zoomed.apply(&changes).unwrap();
        let clip = then.clip(id).unwrap();
        assert_eq!(clip.length, long);
        assert_eq!(motion_of(clip, then.frame), Some(Motion::ZoomIn), "{long}");
        assert_eq!(clip.curves[&Knob::Scale].keys()[1].at, long - 1);
        assert_eq!(clip.curves[&Knob::Opacity].keys()[0].at, other);
    }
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
fn words_are_neared_where_they_are() {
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
}
