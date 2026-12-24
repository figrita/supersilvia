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

/// The frame that was typed: `12.5` seconds, `1:30` minutes and seconds as the ruler has them, or
/// `01:30:12` with frames as [`stamp`] does, and hours before that.
pub(super) fn read(text: &str, fps: Fps) -> Option<Frames> {
    /// A thousand hours in.
    const LAST: f64 = 3.6e6;
    let text = text.trim().replace(',', ".");
    let part = |part: &str| part.trim().parse().ok().filter(|v: &f64| *v >= 0.0);
    let mut parts = text.split(':').map(part).collect::<Option<Vec<f64>>>()?;
    let frames = if parts.len() > 2 { parts.pop()? } else { 0.0 };
    if parts.len() > 3 {
        return None;
    }
    let seconds = parts.iter().fold(0.0, |all, part| all * 60.0 + part);
    let frame = seconds * nominal(fps) as f64 + frames;
    (seconds.max(frames) <= LAST).then(|| frame.round() as Frames)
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
    fn a_time_is_typed_as_it_is_shown_or_in_seconds() {
        for fps in [Fps::whole(30), Fps::ntsc(30)] {
            let read = |text: &str| read(text, fps);
            for frame in [0, 7, 2498, 108_001] {
                assert_eq!(read(&stamp(frame, fps)), Some(frame));
            }
            assert_eq!(read("12.5"), Some(375));
            assert_eq!(read(" 12,5 "), Some(375));
            assert_eq!(read("1:30"), Some(2700), "as the ruler has it");
            assert_eq!(read("0:90"), Some(2700));
            assert_eq!(read("1:0:0:0"), Some(108_000));
            for text in ["", "x", "1:", ":", "-3", "nan", "inf", "1e300", "1:2:3:4:5"] {
                assert_eq!(read(text), None, "{text:?}");
            }
        }
    }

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
