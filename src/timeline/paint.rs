// SPDX-License-Identifier: AGPL-3.0-or-later

//! Color that fills the frame: one all over, or a gradient from one to another.

use super::words::Ink;
use serde::{Deserialize, Serialize};

/// What a color clip is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Paint {
    pub color: Ink,
    /// What it becomes on the way across the frame, where it is a gradient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Ink>,
    /// Which way that is, in thousandths of a turn, counter-clockwise from the right.
    #[serde(default = "down")]
    pub turn: u32,
}

/// From the top to the foot.
fn down() -> u32 {
    Paint::DOWN
}

impl Default for Paint {
    fn default() -> Self {
        Self {
            color: Ink([48, 96, 192, 255]),
            to: None,
            turn: Self::DOWN,
        }
    }
}

impl Paint {
    /// All the way round.
    pub const ROUND: u32 = 1000;
    pub const DOWN: u32 = 750;

    /// What a clip of it is called.
    pub fn name(&self) -> &'static str {
        if self.to.is_some() {
            "Gradient"
        } else {
            "Color"
        }
    }

    pub(super) fn settle(&mut self) {
        self.turn = self.turn.min(Self::ROUND);
    }

    /// It over a frame of this shape: a gradient goes from corner to corner, whatever its way.
    pub fn over(&self, (wide, high): (u32, u32)) -> Spread {
        let turn = f64::from(self.turn) / f64::from(Self::ROUND);
        let (sin, cos) = (turn * std::f64::consts::TAU).sin_cos();
        let (x, y) = (cos * f64::from(wide.max(1)), sin * f64::from(high.max(1)));
        let long = x.abs() + y.abs();
        Spread {
            from: premultiplied(self.color),
            to: premultiplied(self.to.unwrap_or(self.color)),
            way: [x / long, y / long],
        }
    }
}

/// `ink` with its color as much as there is of it, each part from nought to one.
fn premultiplied(Ink(ink): Ink) -> [f64; 4] {
    let [r, g, b, a] = ink.map(|v| f64::from(v) / 255.0);
    [r * a, g * a, b * a, a]
}

/// A [`Paint`] over a frame.
#[derive(Debug, Clone, Copy)]
pub struct Spread {
    from: [f64; 4],
    to: [f64; 4],
    /// How much further along it is for all the way to the right, and all the way up.
    way: [f64; 2],
}

impl Spread {
    /// The color this far across the frame and down it, from nought to one, premultiplied. The
    /// two are mixed so, and one that fades to nothing keeps its hue on the way.
    pub fn at(&self, across: f64, down: f64) -> [u8; 4] {
        let along = 0.5 + self.way[0] * (across - 0.5) + self.way[1] * (0.5 - down);
        let along = along.clamp(0.0, 1.0);
        let mix = |i: usize| self.from[i] + (self.to[i] - self.from[i]) * along;
        [0, 1, 2, 3].map(|i| (mix(i) * 255.0).round() as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Ink = Ink([255, 0, 0, 255]);
    const BLUE: Ink = Ink([0, 0, 255, 255]);

    fn corners(turn: u32, to: Option<Ink>) -> [[u8; 4]; 4] {
        let paint = Paint {
            color: RED,
            to,
            turn,
        };
        let spread = paint.over((1920, 1080));
        [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, y)| spread.at(x, y))
    }

    #[test]
    fn a_gradient_goes_from_corner_to_corner() {
        let (red, blue) = (RED.0, BLUE.0);
        let to = Some(BLUE);
        assert_eq!(corners(0, to), [red, blue, red, blue], "to the right");
        assert_eq!(corners(1000, to), corners(0, to));
        assert_eq!(corners(250, to), [blue, blue, red, red], "up");
        assert_eq!(corners(Paint::DOWN, to), [red, red, blue, blue]);
        // Askew it is one color in one corner and the other in the one across from it.
        let askew = corners(125, to);
        assert_eq!((askew[2], askew[1]), (red, blue), "up to the right");
        assert_eq!(corners(300, None), [red; 4]);
        let paint = Paint {
            color: RED,
            to,
            turn: 77,
        };
        assert_eq!(paint.over((90, 160)).at(0.5, 0.5), [128, 0, 128, 255]);
    }

    /// Half of the way to nothing is half of the color, and not half as bright besides.
    #[test]
    fn a_gradient_to_nothing_keeps_its_hue() {
        let paint = Paint {
            color: RED,
            to: Some(Ink([0, 0, 0, 0])),
            turn: 0,
        };
        assert_eq!(paint.over((16, 9)).at(0.5, 0.5), [128, 0, 0, 128]);
        let half = Paint {
            color: Ink([255, 255, 0, 102]),
            ..Paint::default()
        };
        assert_eq!(half.over((16, 9)).at(0.2, 0.9), [102, 102, 0, 102]);
    }

    #[test]
    fn it_is_saved_as_what_it_says() {
        let plain = serde_json::to_string(&Paint::default()).unwrap();
        assert_eq!(plain, r##"{"color":"#3060c0ff","turn":750}"##);
        let read: Paint = serde_json::from_str(r##"{"color":"#ff0000ff"}"##).unwrap();
        let is = Paint {
            color: RED,
            ..Paint::default()
        };
        assert_eq!(read, is);
    }
}
