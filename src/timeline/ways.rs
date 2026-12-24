// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a picture comes onto the frame and goes, and how one clip gives way to the next.
//!
//! Every one of these is the clip's own placing with something added to it, so what draws a
//! layer knows none of them: [`Timeline::layers`](super::Timeline::layers) hands over pictures
//! already moved.

use super::curve::Ease;
use super::{Across, Clip, Shot};
use crate::mixer::Method;
use serde::{Deserialize, Serialize};

/// How a clip comes in over the frames of its first fade, or goes over those of its last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    #[default]
    Fade,
    /// In from one side of the frame, or out over the other, going this way.
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    /// Up a little as it fades.
    Rise,
    /// Grown from nothing, a little past its size and back.
    Pop,
    /// Nearer and nearer: in from larger than it is, and out to it.
    Zoom,
    /// Half round as it grows.
    Spin,
}

impl Way {
    pub const ALL: [Self; 9] = [
        Self::Fade,
        Self::SlideLeft,
        Self::SlideRight,
        Self::SlideUp,
        Self::SlideDown,
        Self::Rise,
        Self::Pop,
        Self::Zoom,
        Self::Spin,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Fade => "Fade",
            Self::SlideLeft => "Slide left",
            Self::SlideRight => "Slide right",
            Self::SlideUp => "Slide up",
            Self::SlideDown => "Slide down",
            Self::Rise => "Rise",
            Self::Pop => "Pop",
            Self::Zoom => "Zoom",
            Self::Spin => "Spin",
        }
    }

    /// What it adds to a picture that is this much here, 0 to 1. `going` is away again.
    fn adds(self, here: f64, going: bool) -> Added {
        // Quick onto the frame and slow to its place, and the same the other way round.
        let near = Ease::Out.gone(here);
        let away = (1.0 - near) as f32 * if going { 1.0 } else { -1.0 };
        let still = Added::default();
        let slide = |x: f32, y: f32| Added {
            by: [x * away, y * away],
            ..still
        };
        let faint = here as f32;
        match self {
            Self::Fade => Added { faint, ..still },
            Self::SlideLeft => slide(-1.0, 0.0),
            Self::SlideRight => slide(1.0, 0.0),
            Self::SlideUp => slide(0.0, 1.0),
            Self::SlideDown => slide(0.0, -1.0),
            Self::Rise => Added {
                faint,
                ..slide(0.0, 0.08)
            },
            Self::Pop => Added {
                times: popped(here),
                ..still
            },
            Self::Zoom => Added {
                faint,
                times: 1.0 + 0.35 * (1.0 - near) as f32,
                ..still
            },
            Self::Spin => Added {
                faint: (here * 2.0).min(1.0) as f32,
                times: near as f32,
                turn: -0.5 * away,
                ..still
            },
        }
    }
}

/// How large a picture is that pops up, `here` of the way: a tenth past its size and back.
fn popped(here: f64) -> f32 {
    let left = 1.0 - here;
    let past = 1.7;
    (1.0 - left * left * ((past + 1.0) * left - past)) as f32
}

/// How one clip gives way to the next where the two overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Enter {
    /// By one of the mixer's crossings, each picture where it is.
    Mixed(Method),
    Moved(Crossing),
}

impl Default for Enter {
    fn default() -> Self {
        Self::Mixed(Method::default())
    }
}

/// A crossing that moves the two pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Crossing {
    /// The first is gone before the second is there.
    Dip,
    /// The second pushes the first off the frame, going this way.
    PushLeft,
    PushRight,
    PushUp,
    PushDown,
    /// The second clip's frame slides over the first.
    CoverLeft,
    CoverRight,
    CoverUp,
    CoverDown,
    /// Into the first and out of it in the second, each inside its own sides.
    Through,
}

impl Crossing {
    pub const ALL: [Self; 10] = [
        Self::Dip,
        Self::PushLeft,
        Self::PushRight,
        Self::PushUp,
        Self::PushDown,
        Self::CoverLeft,
        Self::CoverRight,
        Self::CoverUp,
        Self::CoverDown,
        Self::Through,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dip => "Out, then in",
            Self::PushLeft => "Push left",
            Self::PushRight => "Push right",
            Self::PushUp => "Push up",
            Self::PushDown => "Push down",
            Self::CoverLeft => "Cover left",
            Self::CoverRight => "Cover right",
            Self::CoverUp => "Cover up",
            Self::CoverDown => "Cover down",
            Self::Through => "Zoom through",
        }
    }
}

impl Enter {
    /// Every one, in the order of a menu.
    pub fn all() -> impl Iterator<Item = Self> {
        let mixed = Method::ALL.into_iter().map(Self::Mixed);
        mixed.chain(Crossing::ALL.into_iter().map(Self::Moved))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mixed(Method::Blend) => "Cross-fade",
            Self::Mixed(method) => method.label(),
            Self::Moved(crossing) => crossing.label(),
        }
    }
}

/// What the two pictures of a transition are drawn as.
pub(super) enum Crossed {
    /// One result crossing to the other.
    Into(Across),
    /// Both whole, the second over the first. Either may be at no opacity.
    Both,
}

/// Move the two pictures of a transition that is this much of the way across.
pub(super) fn cross(
    enter: Enter,
    first: &mut Shot,
    second: &mut Shot,
    amount: f64,
    aspect: f32,
) -> Crossed {
    let crossing = match enter {
        Enter::Mixed(method) => return Crossed::Into(Across::Mixed(method)),
        Enter::Moved(crossing) => crossing,
    };
    let gone = Ease::Smooth.gone(amount) as f32;
    let mut slide = |x: f32, y: f32, pushes: bool| {
        let by = |much: f32| Added {
            by: [x * much, y * much],
            ..Added::default()
        };
        if pushes {
            by(gone).to(first, aspect);
        }
        by(gone - 1.0).to(second, aspect);
        Crossed::Into(Across::Slid)
    };
    match crossing {
        Crossing::PushLeft => slide(-1.0, 0.0, true),
        Crossing::PushRight => slide(1.0, 0.0, true),
        Crossing::PushUp => slide(0.0, 1.0, true),
        Crossing::PushDown => slide(0.0, -1.0, true),
        Crossing::CoverLeft => slide(-1.0, 0.0, false),
        Crossing::CoverRight => slide(1.0, 0.0, false),
        Crossing::CoverUp => slide(0.0, 1.0, false),
        Crossing::CoverDown => slide(0.0, -1.0, false),
        Crossing::Dip => {
            first.opacity *= (1.0 - 2.0 * amount).max(0.0) as f32;
            second.opacity *= (2.0 * amount - 1.0).max(0.0) as f32;
            Crossed::Both
        }
        Crossing::Through => {
            first.moved.zoom *= 1.0 + 1.5 * gone;
            second.moved.zoom *= 0.6 + 0.4 * gone;
            Crossed::Into(Across::Mixed(Method::Blend))
        }
    }
}

/// `shot` with what the way its clip comes in and the way it goes add to it, `into` frames after
/// its start.
pub(super) fn come_and_go(clip: &Clip, into: f64, shot: &mut Shot, aspect: f32) {
    let (come, gone) = clip.here(into);
    if come < 1.0 {
        clip.comes.adds(come, false).to(shot, aspect);
    }
    if gone < 1.0 {
        clip.goes.adds(gone, true).to(shot, aspect);
    }
}

/// Something added to a clip's placing.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Added {
    /// Right and up, in widths and heights of the frame.
    by: [f32; 2],
    times: f32,
    turn: f32,
    faint: f32,
}

impl Default for Added {
    fn default() -> Self {
        Self {
            by: [0.0; 2],
            times: 1.0,
            turn: 0.0,
            faint: 1.0,
        }
    }
}

impl Added {
    fn to(self, shot: &mut Shot, aspect: f32) {
        // The frame is 2 tall.
        let by = [self.by[0] * 2.0 * aspect, self.by[1] * 2.0];
        for (i, by) in by.into_iter().enumerate() {
            shot.at[i] += by;
            shot.moved.by[i] += by;
        }
        shot.scale *= self.times;
        shot.moved.times *= self.times;
        shot.turn += self.turn;
        shot.moved.turn += self.turn;
        shot.opacity *= self.faint;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ClipId, Picture, Source, Timeline};
    use super::*;
    use crate::graph::NodeId;

    const WIDE: f32 = 16.0 / 9.0;

    /// A clip of a hundred frames that comes in over ten this way and goes over twenty that way.
    fn shot(comes: Way, goes: Way, into: f64) -> Shot {
        let mut clip = Clip::new(ClipId(1), Source::Output(NodeId(3)), 0, 100);
        (clip.comes, clip.goes, clip.fade) = (comes, goes, (10, 20));
        let mut shot = Timeline::shot(&clip, 0, Picture::Output(NodeId(3)));
        come_and_go(&clip, into, &mut shot, WIDE);
        shot
    }

    #[test]
    fn a_clip_that_is_here_is_where_it_was_put() {
        for way in Way::ALL {
            let still = shot(way, way, 40.0);
            assert_eq!(still.at, [0.0, 0.0]);
            assert_eq!((still.scale, still.turn, still.opacity), (1.0, 0.0, 1.0));
        }
    }

    #[test]
    fn a_slide_is_from_off_the_frame_and_on_the_same_way_off_it() {
        let coming = shot(Way::SlideLeft, Way::SlideLeft, 0.0);
        assert!(
            (coming.at[0] - 2.0 * WIDE).abs() < 1e-5,
            "in from the right"
        );
        let going = shot(Way::SlideLeft, Way::SlideLeft, 100.0);
        assert!((going.at[0] + 2.0 * WIDE).abs() < 1e-5, "out over the left");
        assert_eq!(coming.opacity, 1.0);
        let up = shot(Way::SlideUp, Way::Fade, 0.0);
        assert_eq!(up.at, [0.0, -2.0], "from under it");
        // Half its time gone, an eighth of its way left.
        let half = shot(Way::SlideLeft, Way::Fade, 5.0);
        assert!((half.at[0] - 0.25 * WIDE).abs() < 1e-5);
    }

    #[test]
    fn a_fade_is_straight_and_a_pop_goes_past_its_size() {
        assert!((shot(Way::Fade, Way::Fade, 2.5).opacity - 0.25).abs() < 1e-6);
        assert!((shot(Way::Fade, Way::Fade, 95.0).opacity - 0.25).abs() < 1e-6);
        assert!(shot(Way::Pop, Way::Fade, 0.0).scale.abs() < 1e-5);
        let largest = (0..=10).map(|i| shot(Way::Pop, Way::Fade, f64::from(i)).scale);
        let largest = largest.fold(0.0, f32::max);
        assert!((1.05..1.15).contains(&largest), "{largest}");
    }

    /// Two clips that overlap by ten frames, from frame 90, the second coming by `enter`.
    fn crossing(enter: Enter, frame: i64) -> Vec<super::super::Layer> {
        let mut timeline = Timeline::default();
        let one = |id, start| Clip::new(ClipId(id), Source::Output(NodeId(id)), start, 100);
        let (first, mut second) = (one(11, 0), one(12, 90));
        second.enter = enter;
        timeline.rows[0].clips = vec![first, second];
        timeline.layers(frame, |clip| Some(Picture::Output(NodeId(clip.id.0))))
    }

    /// The two pictures of the one layer a crossing is, and how it is drawn.
    fn both(enter: Enter, frame: i64) -> (Shot, Shot, Across) {
        let layers = crossing(enter, frame);
        let [layer] = &layers[..] else {
            panic!("{layers:?}");
        };
        let over = layer.over.as_ref().expect("the two overlap");
        (layer.shot.clone(), over.shot.clone(), over.across)
    }

    #[test]
    fn a_push_moves_both_and_a_cover_one() {
        // Halfway but for half a frame: 0.45 of the time is 0.42525 of the way.
        let (first, second, across) = both(Enter::Moved(Crossing::PushLeft), 94);
        assert_eq!(across, Across::Slid);
        assert!((first.at[0] + 0.425_25 * 2.0 * WIDE).abs() < 1e-4);
        let apart = second.at[0] - first.at[0];
        assert!((apart - 2.0 * WIDE).abs() < 1e-4, "edge to edge");
        assert_eq!((first.moved.by, second.moved.by), (first.at, second.at));
        let (still, covering, across) = both(Enter::Moved(Crossing::CoverLeft), 94);
        assert_eq!((still.at, across), ([0.0, 0.0], Across::Slid));
        assert_eq!(covering.at, second.at);
    }

    #[test]
    fn a_zoom_through_is_inside_each_pictures_own_sides() {
        let through = |frame| both(Enter::Moved(Crossing::Through), frame);
        let (first, second, across) = through(94);
        assert_eq!(across, Across::Mixed(Method::Blend));
        assert_eq!((first.scale, second.scale), (1.0, 1.0));
        assert!(first.moved.zoom > 1.0 && second.moved.zoom < 1.0);
        let (first, second, _) = through(99);
        assert!(first.moved.zoom > 2.4 && (0.99..1.0).contains(&second.moved.zoom));
    }

    #[test]
    fn a_dip_shows_one_and_then_the_other() {
        let shown = |frame| -> Vec<(u32, f32)> {
            let layers = crossing(Enter::Moved(Crossing::Dip), frame);
            let seen = layers.iter().filter(|l| l.shot.opacity > 0.0);
            seen.map(|l| (l.clip.0, l.shot.opacity)).collect()
        };
        let [(11, first)] = shown(91)[..] else {
            panic!("{:?}", shown(91));
        };
        assert!((first - 0.7).abs() < 1e-5);
        let [(12, second)] = shown(98)[..] else {
            panic!("{:?}", shown(98));
        };
        assert!((second - 0.7).abs() < 1e-5);
    }

    #[test]
    fn every_way_is_saved_by_a_name_of_its_own() {
        let mut names: Vec<String> = Enter::all()
            .map(|e| serde_json::to_string(&e).unwrap())
            .collect();
        for (enter, name) in Enter::all().zip(&names) {
            assert_eq!(serde_json::from_str::<Enter>(name).unwrap(), enter);
        }
        assert_eq!(names[1], "\"horizontal_wipe\"");
        names.sort();
        names.dedup();
        assert_eq!(names.len(), Enter::all().count());
    }
}
