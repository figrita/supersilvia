// SPDX-License-Identifier: AGPL-3.0-or-later

//! The picture of a color clip.

use crate::nodes::Frame;
use crate::nodes::cpu::Pixels;
use crate::timeline::paint::Paint;

/// The least texels along its shorter side: enough for a gradient drawn over a frame many times
/// as large to be within one level of what it is.
const LEAST: u32 = 144;

/// `paint` over a frame of this size, on a small picture of the same shape for the renderer to
/// stretch. Its outer texels are the frame's edges, so a corner is the color it is meant to be.
pub fn painted(paint: &Paint, frame: (u32, u32)) -> Frame {
    let (wide, high) = shaped(frame);
    let spread = paint.over(frame);
    if paint.to.is_none() {
        return Frame::solid(wide, high, spread.at(0.5, 0.5));
    }
    let along = |i: u32, all: u32| f64::from(i) / f64::from((all - 1).max(1));
    let mut bytes = Vec::with_capacity(wide as usize * high as usize * 4);
    for down in 0..high {
        let down = along(down, high);
        for across in 0..wide {
            bytes.extend(spread.at(along(across, wide), down));
        }
    }
    Frame {
        width: wide,
        height: high,
        pixels: Pixels::Bytes(bytes),
    }
}

/// The smallest picture that comes to within half a pixel of `frame` when it is as tall.
fn shaped((wide, high): (u32, u32)) -> (u32, u32) {
    let (wide, high) = (wide.max(1), high.max(1));
    let least = (LEAST * high).div_ceil(wide.min(high)).min(high);
    let (across, tall) = (u64::from(wide), u64::from(high));
    let near = |rows: u32| {
        let rows = u64::from(rows);
        let columns = (rows * across + tall / 2) / tall;
        let off = (columns * tall).abs_diff(rows * across);
        (off * 2 <= rows).then_some(columns as u32)
    };
    (least..=high)
        .find_map(|rows| Some((near(rows)?.max(1), rows)))
        .unwrap_or((wide, high))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_small_and_has_the_frames_shape() {
        assert_eq!(shaped((1920, 1080)), (256, 144));
        assert_eq!(shaped((3840, 2160)), (256, 144));
        assert_eq!(shaped((1080, 1920)), (144, 256));
        assert_eq!(shaped((1080, 1080)), (144, 144));
        assert_eq!(shaped((64, 36)), (64, 36), "no larger than the frame");
        for frame in [
            (1366, 768),
            (854, 480),
            (1367, 769),
            (4096, 1716),
            (1, 8192),
        ] {
            let (wide, high) = shaped(frame);
            let comes_to = f64::from(wide) * f64::from(frame.1) / f64::from(high);
            assert!((comes_to - f64::from(frame.0)).abs() <= 0.5, "{frame:?}");
            assert!(
                wide.min(high) >= LEAST.min(frame.0.min(frame.1)),
                "{frame:?}"
            );
        }
    }
}
