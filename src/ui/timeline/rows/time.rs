// SPDX-License-Identifier: AGPL-3.0-or-later

//! A frame as it is read: `01:23:08`, minutes, seconds and frames, with the hours in front once
//! there are any.

use crate::timeline::{Fps, Frames};

/// The whole number of frames counted to a second: 30 at 29.97, as every timecode counts.
pub(super) fn nominal(fps: Fps) -> Frames {
    (fps.rate().round() as Frames).max(1)
}

/// `frame` in full.
pub(in crate::ui::timeline) fn stamp(frame: Frames, fps: Fps) -> String {
    let second = nominal(fps);
    let sign = if frame < 0 { "-" } else { "" };
    let frame = frame.abs();
    format!("{sign}{}:{:02}", clock(frame / second), frame % second)
}

/// `frame` at the ruler, to the second where the ruler counts no less.
pub(super) fn tick(frame: Frames, step: Frames, fps: Fps) -> String {
    if step % nominal(fps) == 0 {
        clock(frame / nominal(fps))
    } else {
        stamp(frame, fps)
    }
}

/// How far a drag has gone: `+00:12`, seconds and frames.
pub(super) fn change(by: Frames, fps: Fps) -> String {
    let second = nominal(fps);
    let sign = if by < 0 { '-' } else { '+' };
    let by = by.abs();
    let (seconds, frames) = (by / second, by % second);
    if seconds < 60 {
        format!("{sign}{seconds:02}:{frames:02}")
    } else {
        format!("{sign}{}:{frames:02}", clock(seconds))
    }
}

fn clock(seconds: Frames) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_read_as_minutes_seconds_and_frames() {
        let fps = Fps::whole(30);
        assert_eq!(stamp(0, fps), "00:00:00");
        assert_eq!(stamp(2498, fps), "01:23:08");
        assert_eq!(stamp(108_001, fps), "1:00:00:01");
        assert_eq!(stamp(-31, fps), "-00:01:01");
        assert_eq!(stamp(30, Fps::ntsc(30)), "00:01:00");
        assert_eq!(tick(300, 150, fps), "00:10");
        assert_eq!(tick(310, 10, fps), "00:10:10");
        assert_eq!(change(-12, fps), "-00:12");
        assert_eq!(change(1810, fps), "+01:00:10");
    }
}
