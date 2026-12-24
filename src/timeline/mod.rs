// SPDX-License-Identifier: AGPL-3.0-or-later

//! A timeline: clips on rows, cut together into one picture and one sound.
//!
//! Pure data and pure questions about it. What a hand does to one is [`edit`]; what plays it is
//! the node that holds it, `nodes::timeline`; what draws it is `render/composite.rs`. See
//! `proposals/timelines.md`.
//!
//! **Time is counted in frames** of the timeline's own rate, so a cut lies on a frame and two
//! clips that meet leave no gap of a rounding error. A place *inside a source* is in seconds,
//! since a source has a rate of its own.
//!
//! **A row holds one clip at a time, except where two neighbors overlap, and the overlap is the
//! transition.** What a row may hold is [`Row::check`], and every edit keeps it.

pub mod automation;
pub mod curve;
pub mod edit;
pub mod layer;
pub mod paint;
pub mod wave;
pub mod ways;
pub mod words;

use crate::graph::{NodeId, PortRef};
use crate::mixer::Method;
use crate::nodes::Control;
use curve::{Curve, Ease, Key};
use paint::Paint;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use ways::{Crossed, Enter, Way};
use words::{Style, Words};

/// A count of the timeline's frames.
pub type Frames = i64;

/// The furthest from the start anything is and the longest a clip is: over a year at 60 frames a
/// second.
pub const FURTHEST: Frames = 1 << 31;

/// Frames in a second, exactly: 30, or 30000/1001.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Fps {
    num: u32,
    den: u32,
}

impl Default for Fps {
    fn default() -> Self {
        Self { num: 30, den: 1 }
    }
}

impl Fps {
    /// The rates a timeline is offered, slowest first.
    pub const ALL: [Self; 8] = [
        Self::ntsc(24),
        Self::whole(24),
        Self::whole(25),
        Self::ntsc(30),
        Self::whole(30),
        Self::whole(50),
        Self::ntsc(60),
        Self::whole(60),
    ];

    /// A whole number of frames in a second, at least one and at most 240.
    pub const fn whole(num: u32) -> Self {
        let num = if num == 0 {
            1
        } else if num > 240 {
            240
        } else {
            num
        };
        Self { num, den: 1 }
    }

    /// Broadcast's rate near `num`: 23.976, 29.97, 59.94.
    pub const fn ntsc(num: u32) -> Self {
        Self {
            num: num * 1000,
            den: 1001,
        }
    }

    /// The offered rate nearest a source's own, where one is within a hundredth of it.
    pub fn near(rate: f64) -> Option<Self> {
        Self::ALL
            .into_iter()
            .min_by(|a, b| (a.rate() - rate).abs().total_cmp(&(b.rate() - rate).abs()))
            .filter(|f| (f.rate() - rate).abs() < 0.01)
    }

    /// Frames in a second.
    pub fn rate(self) -> f64 {
        f64::from(self.num) / f64::from(self.den)
    }

    /// How long `frames` last, in seconds.
    pub fn seconds(self, frames: Frames) -> f64 {
        self.lasts(frames as f64)
    }

    /// How long `frames` last, parts of one counted, in seconds.
    pub fn lasts(self, frames: f64) -> f64 {
        frames * f64::from(self.den) / f64::from(self.num)
    }

    /// The frame showing `seconds` in. A moment a rounding error short of a frame's own start
    /// is that frame's.
    pub fn frame(self, seconds: f64) -> Frames {
        (self.frames(seconds) + 1e-6).floor() as Frames
    }

    /// The frame whose start is nearest `seconds`.
    pub fn nearest(self, seconds: f64) -> Frames {
        self.frames(seconds).round() as Frames
    }

    /// `seconds` counted in frames, with its part of one.
    pub fn frames(self, seconds: f64) -> f64 {
        seconds * f64::from(self.num) / f64::from(self.den)
    }

    /// As it is read: `30`, `29.97`.
    pub fn label(self) -> String {
        let text = format!("{:.3}", self.rate());
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

impl From<Fps> for String {
    fn from(fps: Fps) -> Self {
        match fps.den {
            1 => fps.num.to_string(),
            den => format!("{}/{den}", fps.num),
        }
    }
}

impl TryFrom<String> for Fps {
    type Error = String;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        let (num, den) = text.split_once('/').unwrap_or((&text, "1"));
        let fps = match (num.parse(), den.parse()) {
            (Ok(num), Ok(den)) => Self { num, den },
            _ => Self { num: 0, den: 0 },
        };
        if fps.num > 0 && fps.den > 0 && (1.0..=240.0).contains(&fps.rate()) {
            Ok(fps)
        } else {
            Err(format!("{text:?} is not a frame rate"))
        }
    }
}

/// A clip's name for itself, one per timeline and never given twice.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
pub struct ClipId(pub u32);

/// A row's, on the same terms.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
pub struct RowId(pub u32);

/// What a row holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RowKind {
    Picture,
    Sound,
}

/// What a clip plays. A file is the reference the project's `assets/` holds it under, as a
/// node's is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// A video file's picture.
    Video(String),
    /// A still, or a GIF.
    Picture(String),
    /// A sound file, or a video file's own sound.
    Sound(String),
    /// A patch, live: its Output.
    Output(NodeId),
    /// Words.
    Text(Words),
    /// A plain color, or a gradient.
    Color(Paint),
}

impl Source {
    /// The file it names, where it names one.
    pub fn asset(&self) -> Option<&str> {
        match self {
            Self::Video(file) | Self::Picture(file) | Self::Sound(file) => Some(file),
            Self::Output(_) | Self::Text(_) | Self::Color(_) => None,
        }
    }

    pub fn asset_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Video(file) | Self::Picture(file) | Self::Sound(file) => Some(file),
            Self::Output(_) | Self::Text(_) | Self::Color(_) => None,
        }
    }

    /// The Output it is, where it is one.
    pub fn output(&self) -> Option<NodeId> {
        match self {
            Self::Output(node) => Some(*node),
            _ => None,
        }
    }

    /// The rows it goes on.
    pub fn kind(&self) -> RowKind {
        match self {
            Self::Sound(_) => RowKind::Sound,
            _ => RowKind::Picture,
        }
    }

    /// What it is once it has been measured: a video with no picture in it is the sound it has.
    #[must_use]
    pub fn measured(self, shape: Shape) -> Self {
        match self {
            Self::Video(file) if shape.size.is_none() => Self::Sound(file),
            source => source,
        }
    }

    /// Whether it has a length of its own, past which there is nothing to play. A still and a
    /// patch are as long as they are made.
    pub fn is_timed(&self) -> bool {
        matches!(self, Self::Video(_) | Self::Sound(_))
    }

    /// Whether a clip of it can be shown through a patch ([`Clip::through`]): it has a picture,
    /// and is not a patch's own.
    pub fn is_patchable(&self) -> bool {
        self.kind() == RowKind::Picture && self.output().is_none()
    }
}

/// How a picture fills the frame before its own Scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// All of it inside the frame.
    #[default]
    Inside,
    /// All of the frame covered.
    Fill,
    /// All of it inside the frame, and the frame filled behind it with the same picture, blurred
    /// and darker. The clip's place, Scale and Turn are the picture's in front.
    Blurred,
    /// A pixel of it to a pixel of the frame. What words are, being drawn for the frame.
    Own,
}

impl Fit {
    pub const ALL: [Self; 4] = [Self::Inside, Self::Fill, Self::Blurred, Self::Own];

    pub fn label(self) -> &'static str {
        match self {
            Self::Inside => "Fit inside",
            Self::Fill => "Fill the frame",
            Self::Blurred => "Blurred behind",
            Self::Own => "Its own size",
        }
    }

    /// How many of the frame's pixels a pixel of a picture covers, each way.
    pub fn times(self, picture: (u32, u32), frame: (u32, u32)) -> f64 {
        let across = f64::from(frame.0) / f64::from(picture.0.max(1));
        let down = f64::from(frame.1) / f64::from(picture.1.max(1));
        match self {
            Self::Inside | Self::Blurred => across.min(down),
            Self::Fill => across.max(down),
            Self::Own => 1.0,
        }
    }
}

/// How a picture goes onto what is beneath it: Layer Blend's nine, under its names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Blend {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
    Overlay,
    Soft,
    Hard,
    Difference,
    Exclusion,
}

impl Blend {
    pub const ALL: [Self; 9] = [
        Self::Normal,
        Self::Add,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::Soft,
        Self::Hard,
        Self::Difference,
        Self::Exclusion,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Add => "Add",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Overlay => "Overlay",
            Self::Soft => "Soft light",
            Self::Hard => "Hard light",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
        }
    }

    /// Its place in [`Blend::ALL`], which is what the shader is told.
    pub fn index(self) -> u32 {
        Self::ALL.iter().position(|b| *b == self).unwrap_or(0) as u32
    }
}

/// A number a clip has to set. The range, the step and the unit of each is [`Knob::control`],
/// so a clip's row is the number element every node has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Knob {
    /// Where the picture's middle is from the frame's, in the project's own coordinates: the
    /// frame is 2 tall, and up is more.
    X,
    Y,
    Scale,
    /// Counter-clockwise, in turns.
    Turn,
    Opacity,
    /// How much of the picture is cut away from each side, as a share of it.
    Left,
    Right,
    Top,
    Bottom,
    /// The radius of the corners of what the crop leaves, 1 being half its shorter side.
    Round,
    /// How wide its edge fades, inward, as a share of its shorter side: half is to the middle.
    Feather,
    /// How loud, 1 as it came.
    Volume,
    /// How fast it plays. [`Clip::speed`] is that while it does not move.
    Speed,
}

impl Knob {
    /// What a picture has, in the order they are drawn.
    pub const PICTURE: [Self; 11] = [
        Self::X,
        Self::Y,
        Self::Scale,
        Self::Turn,
        Self::Feather,
        Self::Round,
        Self::Left,
        Self::Right,
        Self::Top,
        Self::Bottom,
        Self::Opacity,
    ];
    /// What a sound has.
    pub const SOUND: [Self; 1] = [Self::Volume];

    pub fn label(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Scale => "Scale",
            Self::Turn => "Turn",
            Self::Opacity => "Opacity",
            Self::Left => "Crop left",
            Self::Right => "Crop right",
            Self::Top => "Crop top",
            Self::Bottom => "Crop bottom",
            Self::Round => "Round",
            Self::Feather => "Feather",
            Self::Volume => "Volume",
            Self::Speed => "Speed",
        }
    }

    pub fn control(self) -> Control {
        match self {
            Self::X | Self::Y => Control::num(0.0, -4.0, 4.0, 0.01, "⬓"),
            Self::Scale => Control::num_log(1.0, 0.01, 20.0, 0.01, "x"),
            Self::Turn => Control::num(0.0, -2.0, 2.0, 0.001, crate::nodes::TURNS),
            Self::Opacity => Control::num(1.0, 0.0, 1.0, 0.01, ""),
            Self::Left | Self::Right | Self::Top | Self::Bottom => {
                Control::num(0.0, 0.0, 1.0, 0.001, "")
            }
            Self::Round => Control::num(0.0, 0.0, 1.0, 0.01, ""),
            Self::Feather => Control::num(0.0, 0.0, 0.5, 0.01, ""),
            Self::Volume => Control::num(1.0, 0.0, 4.0, 0.01, "x"),
            Self::Speed => {
                let (slowest, fastest) = (SPEEDS.0 as f32, SPEEDS.1 as f32);
                Control::num_log(1.0, slowest, fastest, 0.01, "x")
            }
        }
    }

    /// What a new clip has it at.
    pub fn default(self) -> f32 {
        match self.control() {
            Control::Number { default, .. } => default,
            _ => 0.0,
        }
    }

    /// `value` inside its range.
    pub fn fitted(self, value: f32) -> f32 {
        match self.control() {
            Control::Number {
                default, min, max, ..
            } => {
                if value.is_nan() {
                    default
                } else {
                    value.clamp(min, max)
                }
            }
            _ => value,
        }
    }
}

/// One of a clip's two ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum End {
    Start,
    Finish,
}

/// The slowest and the fastest a clip plays, either way. Zero holds one frame.
pub const SPEEDS: (f64, f64) = (1.0 / 16.0, 16.0);

/// A piece of a source, on a row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub source: Source,
    /// The Output its picture is shown through: a patch that has the clip in it, given by the
    /// Clip node, and does something to it. What the clip plays, its trims and its speed stay
    /// its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<NodeId>,
    /// The first frame it is on.
    pub start: Frames,
    /// How many frames it is on. At least one.
    pub length: Frames,
    /// The second of its source its first frame shows.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub from: f64,
    /// Seconds of its source to a second of the timeline. Negative plays it backwards, and 0
    /// holds the one frame. Where its speed has keys they say how fast, and this is 1 or -1 for
    /// which way.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub speed: f64,
    /// Its sound goes up and down with its speed, as a tape's does. Otherwise it keeps its pitch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tape: bool,
    /// Neither seen nor heard. It keeps its place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// Its voice is cleaned, by how much from 0 to 1 ([`crate::audio::clean`]). For a sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clean: Option<f32>,
    /// How many frames it takes to come in and to go.
    #[serde(default, skip_serializing_if = "no_fade")]
    pub fade: (Frames, Frames),
    /// The clips that share one move, trim and cut together: a video and its own sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<u32>,
    /// How it comes in over the clip before it, where the two overlap.
    #[serde(default, skip_serializing_if = "is_default")]
    pub enter: Enter,
    /// How its picture comes in and goes over its fades. A sound only fades.
    #[serde(default, skip_serializing_if = "is_default")]
    pub comes: Way,
    #[serde(default, skip_serializing_if = "is_default")]
    pub goes: Way,
    #[serde(default, skip_serializing_if = "is_default")]
    pub fit: Fit,
    #[serde(default, skip_serializing_if = "is_default")]
    pub blend: Blend,
    /// Left for right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mirror: bool,
    /// What has been set away from its default, and nothing else.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub knobs: BTreeMap<Knob, f32>,
    /// What moves, and how. A number here is not in `knobs`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub curves: BTreeMap<Knob, Curve>,
}

// `serde` hands a predicate a reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_one(v: &f64) -> bool {
    (*v - 1.0).abs() < f64::EPSILON
}
fn one() -> f64 {
    1.0
}
fn no_fade(fade: &(Frames, Frames)) -> bool {
    *fade == (0, 0)
}
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

impl Clip {
    /// The Output that draws its picture, where one does.
    pub fn patch(&self) -> Option<NodeId> {
        self.source.output().or(self.through)
    }

    /// `length` frames of `source` from its beginning, at `start`.
    pub fn new(id: ClipId, source: Source, start: Frames, length: Frames) -> Self {
        Self {
            id,
            source,
            through: None,
            start,
            length: length.max(1),
            from: 0.0,
            speed: 1.0,
            tape: false,
            off: false,
            clean: None,
            fade: (0, 0),
            link: None,
            enter: Enter::default(),
            comes: Way::default(),
            goes: Way::default(),
            fit: Fit::default(),
            blend: Blend::default(),
            mirror: false,
            knobs: BTreeMap::new(),
            curves: BTreeMap::new(),
        }
    }

    /// The first frame it is no longer on.
    pub fn end(&self) -> Frames {
        self.start + self.length
    }

    /// Whether it is on `frame`.
    pub fn holds(&self, frame: Frames) -> bool {
        (self.start..self.end()).contains(&frame)
    }

    /// The second of its source that `frame` shows, at `fps`. Past its own ends too, where the
    /// source may have nothing.
    pub fn second_at(&self, frame: Frames, fps: Fps) -> f64 {
        self.second_in((frame - self.start) as f64, fps)
    }

    /// The same, `into` frames after its start, parts of one counted.
    pub fn second_in(&self, into: f64, fps: Fps) -> f64 {
        self.from + fps.lasts(self.gone(into)) * self.speed
    }

    /// The other way about: how many frames after its start it is at `second` of its source, in or
    /// out of its own ends. `None` for one that is held, which is at no other.
    pub fn into_at(&self, second: f64, fps: Fps) -> Option<f64> {
        (self.speed != 0.0).then(|| self.when(fps.frames((second - self.from) / self.speed)))
    }

    /// The keys of its speed, where that moves.
    pub fn ramp(&self) -> Option<&Curve> {
        self.curves.get(&Knob::Speed)
    }

    /// How many frames at its `speed` the first `into` of its own are.
    fn gone(&self, into: f64) -> f64 {
        self.ramp().map_or(into, |ramp| ramp.sum(into))
    }

    /// The other way about.
    fn when(&self, gone: f64) -> f64 {
        self.ramp().map_or(gone, |ramp| ramp.when(gone))
    }

    /// What `knob` is at on `frame` of the timeline.
    pub fn knob(&self, knob: Knob, frame: Frames) -> f32 {
        self.knob_at(knob, (frame - self.start) as f64)
    }

    /// What `knob` is at `into` frames after its start: a sound asks at each of its samples.
    pub fn knob_at(&self, knob: Knob, into: f64) -> f32 {
        match self.curves.get(&knob) {
            Some(curve) => curve.at(into),
            None if knob == Knob::Speed => self.speed.abs() as f32,
            None => self.knobs.get(&knob).copied().unwrap_or(knob.default()),
        }
    }

    /// The most `knob` is at while the clip is on. No [`Ease`] goes past the keys it is between.
    pub fn most(&self, knob: Knob) -> f32 {
        let last = (self.length - 1).max(0);
        let keys = self.curves.get(&knob).into_iter().flat_map(Curve::keys);
        let keys = keys.filter(|key| (0..=last).contains(&key.at));
        keys.map(|key| key.value)
            .chain([0, last].map(|at| self.knob_at(knob, at as f64)))
            .fold(f32::NEG_INFINITY, f32::max)
    }

    /// Put `knob` at `value` on `frame`, as turning it with the playhead there does: a key
    /// where it moves, and all through the clip where it does not.
    pub fn turn(&mut self, knob: Knob, frame: Frames, value: f32) {
        match self.curves.get_mut(&knob) {
            Some(curve) => curve.put(frame - self.start, knob.fitted(value)),
            None => self.set(knob, value),
        }
    }

    /// Give `knob` a key on `frame`, at what it is there. The speed of one that is held has none.
    pub fn key(&mut self, knob: Knob, frame: Frames) {
        let (at, value) = (frame - self.start, self.knob(knob, frame));
        if knob == Knob::Speed {
            if self.speed == 0.0 {
                return;
            }
            self.speed = self.speed.signum();
        }
        self.knobs.remove(&knob);
        let ease = Ease::default();
        let curve = self.curves.entry(knob);
        let curve = curve.or_insert_with(|| Curve::new(Key { at, value, ease }));
        curve.put(at, value);
    }

    /// Take `knob`'s key on `frame` away. Without its last it holds still, where that key had
    /// it.
    pub fn unkey(&mut self, knob: Knob, frame: Frames) {
        let at = frame - self.start;
        let Some(curve) = self.curves.get_mut(&knob) else {
            return;
        };
        if !curve.take(at)
            && let Some(last) = curve.key(at)
        {
            let value = last.value;
            self.set(knob, value);
        }
    }

    /// Every key at another place in the clip.
    fn retime_keys(&mut self, to: impl Fn(Frames) -> Frames) {
        for curve in self.curves.values_mut() {
            curve.retime(&to);
        }
    }

    /// Put `knob` at `value` all through the clip, inside its range. Its default is kept as
    /// nothing. The speed stays the way it goes.
    pub fn set(&mut self, knob: Knob, value: f32) {
        self.curves.remove(&knob);
        let value = knob.fitted(value);
        if knob == Knob::Speed {
            self.speed = f64::from(value).copysign(self.speed);
            return;
        }
        if (value - knob.default()).abs() < f32::EPSILON {
            self.knobs.remove(&knob);
        } else {
            self.knobs.insert(knob, value);
        }
    }

    /// How far in it has faded, `into` frames after its start, and how far it still is from
    /// having faded out: 1 between the two, and never above.
    ///
    /// `into` counts parts of a frame, so a picture asks at the middle of the frame it draws and
    /// a sound at each of its samples.
    pub fn faded(&self, into: f64) -> f64 {
        let (come, gone) = self.here(into);
        come.min(gone)
    }

    /// The two of those apart.
    pub fn here(&self, into: f64) -> (f64, f64) {
        let part = |done: f64, of: Frames| {
            if of <= 0 {
                1.0
            } else {
                (done / of as f64).clamp(0.0, 1.0)
            }
        };
        (
            part(into, self.fade.0),
            part(self.length as f64 - into, self.fade.1),
        )
    }

    /// Two fades that both have room, the one at `keep` first.
    pub fn fit_fades(&mut self, keep: End) {
        let (first, second) = match keep {
            End::Start => (&mut self.fade.0, &mut self.fade.1),
            End::Finish => (&mut self.fade.1, &mut self.fade.0),
        };
        let length = self.length.max(0);
        *first = (*first).clamp(0, length);
        *second = (*second).clamp(0, length - *first);
    }
}

/// Clips one after another, at one depth of the picture or one line of the sound.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub id: RowId,
    pub kind: RowKind,
    /// Empty for the name its place gives it, [`Timeline::row_name`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// In order, by their start.
    pub clips: Vec<Clip>,
    /// Not shown, or not heard.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// Nothing on it changes, and no clip is put on it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// The look of every text clip on it, where it is a row of captions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captions: Option<Style>,
}

/// What a row has on one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Showing<'a> {
    One(&'a Clip),
    /// Between two clips that overlap: how much of the way it has gone from the first to the
    /// second, more than 0 and less than 1.
    Between(&'a Clip, &'a Clip, f64),
}

impl Row {
    pub fn new(id: RowId, kind: RowKind) -> Self {
        Self {
            id,
            kind,
            name: String::new(),
            clips: Vec::new(),
            off: false,
            locked: false,
            captions: None,
        }
    }

    /// Whether a clip of this may be put on it.
    pub fn takes(&self, source: &Source) -> bool {
        !self.locked && self.may_have(source)
    }

    /// Whether a clip of this may be on it: one of its kind, and on a row of captions words and
    /// nothing else.
    fn may_have(&self, source: &Source) -> bool {
        let words = self.captions.is_none() || matches!(source, Source::Text(_));
        source.kind() == self.kind && words
    }

    /// What it holds in order, with every number in it one a row can have.
    fn settle(&mut self) {
        self.captions.iter_mut().for_each(Style::settle);
        self.clips.iter_mut().for_each(Clip::settle);
        self.clips.sort_by_key(|clip| clip.start);
    }

    /// Whether the clips it holds are ones a row may hold: ones it takes, at least a frame
    /// long, none before the timeline's start or past [`FURTHEST`], in order, none wholly over
    /// another, and never three at once.
    pub fn check(&self) -> Result<(), Fault> {
        for clip in &self.clips {
            if !self.may_have(&clip.source) {
                return Err(Fault::WrongRow(clip.id));
            }
            let far = clip.start.max(clip.length) > FURTHEST;
            if clip.length < 1 || clip.start < 0 || far {
                return Err(Fault::NoRoom(clip.id));
            }
        }
        for pair in self.clips.windows(2) {
            if pair[0].start >= pair[1].start || pair[0].end() >= pair[1].end() {
                return Err(Fault::NoRoom(pair[1].id));
            }
        }
        for three in self.clips.windows(3) {
            if three[0].end() > three[2].start {
                return Err(Fault::NoRoom(three[2].id));
            }
        }
        Ok(())
    }

    /// What it has on `frame`, on or off.
    pub fn showing(&self, frame: Frames) -> Option<Showing<'_>> {
        // The first clip that ends after the frame, since both ends and starts are in order.
        let at = self.clips.partition_point(|c| c.end() <= frame);
        let clip = self.clips.get(at).filter(|c| c.holds(frame))?;
        match self.clips.get(at + 1).filter(|c| c.holds(frame)) {
            None => Some(Showing::One(clip)),
            Some(next) => {
                let over = (clip.end() - next.start) as f64;
                let gone = ((frame - next.start) as f64 + 0.5) / over;
                Some(Showing::Between(clip, next, gone))
            }
        }
    }

    /// Its clips that are seen or heard, which are none where it is off itself.
    pub fn clips_on(&self) -> impl DoubleEndedIterator<Item = &Clip> {
        let clips = if self.off { &[][..] } else { &self.clips };
        clips.iter().filter(|clip| !clip.off)
    }

    /// The frame after its last clip's.
    pub fn end(&self) -> Frames {
        self.clips.last().map_or(0, Clip::end)
    }
}

/// A place on the timeline with a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub at: Frames,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// Why a timeline cannot be what an edit would make it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The row has no room for this clip there.
    NoRoom(ClipId),
    /// A picture on a sound row, a sound on a picture's, or anything but words on captions.
    WrongRow(ClipId),
    /// Two clips with one name.
    Twice(ClipId),
    NoSuchClip(ClipId),
    NoSuchRow(RowId),
    /// A change to what is on a row that is locked.
    Locked(RowId),
    /// A sound row above a picture row.
    RowOrder,
    /// A frame no picture can have.
    Size,
    /// No number is left to name another clip by.
    Full,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoRoom(_) => "there is no room for the clip there",
            Self::WrongRow(_) => "a picture goes on a picture row, and a sound on a sound row",
            Self::Twice(_) => "the clip is already on the timeline",
            Self::NoSuchClip(_) => "the clip is not on the timeline",
            Self::NoSuchRow(_) => "the row is not on the timeline",
            Self::Locked(_) => "the row is locked",
            Self::RowOrder => "sound rows go under the pictures",
            Self::Size => "the frame is too small or too large",
            Self::Full => "the timeline has no number left for another clip",
        })
    }
}

impl std::error::Error for Fault {}

/// Clips on rows, at a frame size and a rate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Saved")]
pub struct Timeline {
    /// The picture's size in pixels.
    pub frame: (u32, u32),
    pub fps: Fps,
    /// Front first, and the sounds under the pictures: the order they are drawn in down the
    /// tab.
    pub rows: Vec<Row>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    /// Plays round.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub looping: bool,
    /// The frames that play and are exported, first and one past the last; all of them where
    /// there are none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<(Frames, Frames)>,
    /// The highest number a clip, a row or a link has been given.
    used: u32,
}

impl Default for Timeline {
    /// 1920×1080 at 30, with one row for pictures and one for sounds.
    fn default() -> Self {
        Self {
            frame: (1920, 1080),
            fps: Fps::default(),
            rows: vec![
                Row::new(RowId(1), RowKind::Picture),
                Row::new(RowId(2), RowKind::Sound),
            ],
            marks: Vec::new(),
            looping: false,
            range: None,
            used: 2,
        }
    }
}

/// A timeline as a file says it is, before it is known to be one.
#[derive(Deserialize)]
struct Saved {
    frame: (u32, u32),
    fps: Fps,
    rows: Vec<Row>,
    #[serde(default)]
    marks: Vec<Mark>,
    #[serde(default)]
    looping: bool,
    #[serde(default)]
    range: Option<(Frames, Frames)>,
    #[serde(default)]
    used: u32,
}

impl TryFrom<Saved> for Timeline {
    type Error = Fault;

    fn try_from(saved: Saved) -> Result<Self, Fault> {
        let named = saved.rows.iter().flat_map(|row| {
            let clips = row.clips.iter();
            std::iter::once(row.id.0).chain(clips.flat_map(|c| [c.id.0, c.link.unwrap_or(0)]))
        });
        let used = named.chain([saved.used]).max().unwrap_or(0);
        let mut timeline = Self {
            frame: saved.frame,
            fps: saved.fps,
            rows: saved.rows,
            marks: saved.marks,
            looping: saved.looping,
            range: saved.range,
            used,
        };
        timeline.rows.iter_mut().for_each(Row::settle);
        timeline.settle();
        timeline.check()?;
        Ok(timeline)
    }
}

impl Clip {
    /// Every number in it one a clip can have.
    fn settle(&mut self) {
        let furthest = FURTHEST as f64;
        self.from = if self.from.is_finite() {
            self.from.clamp(-furthest, furthest)
        } else {
            0.0
        };
        self.speed = fitted_speed(self.speed);
        let sound = self.source.kind() == RowKind::Sound;
        let clean = self.clean.filter(|clean| sound && clean.is_finite());
        self.clean = clean.map(|clean| clean.clamp(0.0, 1.0));
        if !self.source.is_patchable() {
            self.through = None;
        }
        self.fit_fades(End::Start);
        match &mut self.source {
            Source::Text(words) => words.style.settle(),
            Source::Color(paint) => paint.settle(),
            _ => {}
        }
        self.knobs.retain(|knob, _| !self.curves.contains_key(knob));
        for (knob, value) in std::mem::take(&mut self.knobs) {
            self.set(knob, value);
        }
        for (knob, curve) in &mut self.curves {
            curve.fit(|value| knob.fitted(value));
        }
        if self.speed == 0.0 || !self.source.is_timed() {
            self.curves.remove(&Knob::Speed);
        } else if self.ramp().is_some() {
            self.speed = self.speed.signum();
        }
    }
}

/// `speed` as one a clip plays at: 0, or either way inside [`SPEEDS`].
pub fn fitted_speed(speed: f64) -> f64 {
    if speed == 0.0 {
        0.0
    } else if speed.is_finite() {
        speed.signum() * speed.abs().clamp(SPEEDS.0, SPEEDS.1)
    } else {
        1.0
    }
}

impl Timeline {
    /// The marks in order, and none of them and no range where there are no frames.
    fn settle(&mut self) {
        let is = 0..=FURTHEST;
        self.marks.retain(|mark| is.contains(&mark.at));
        self.marks.sort_by_key(|mark| mark.at);
        self.range = (self.range).filter(|(a, b)| a < b && is.contains(a) && is.contains(b));
    }

    /// Whether it is one a timeline may be: every row holds what a row may
    /// ([`Row::check`]), the pictures are over the sounds, no name is given twice, there are
    /// names left, and the frame is one a texture can be.
    pub fn check(&self) -> Result<(), Fault> {
        let sides = crate::nodes::output::MIN_SIDE..=crate::nodes::output::MAX_SIDE;
        if !sides.contains(&self.frame.0) || !sides.contains(&self.frame.1) {
            return Err(Fault::Size);
        }
        if self.used > u32::MAX / 2 {
            return Err(Fault::Full);
        }
        let mut seen = BTreeSet::new();
        let mut rows = BTreeSet::new();
        let mut sounds = false;
        for row in &self.rows {
            if !rows.insert(row.id) {
                return Err(Fault::NoSuchRow(row.id));
            }
            sounds |= row.kind == RowKind::Sound;
            if sounds && row.kind == RowKind::Picture {
                return Err(Fault::RowOrder);
            }
            row.check()?;
            for clip in &row.clips {
                if !seen.insert(clip.id) {
                    return Err(Fault::Twice(clip.id));
                }
            }
        }
        Ok(())
    }

    /// A number no clip, row or link has.
    pub fn next(&self) -> u32 {
        self.used + 1
    }

    /// Every clip, row by row.
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.rows.iter().flat_map(|row| &row.clips)
    }

    /// The clips a film of it has some of, in the order they begin: those in what is exported that
    /// are on, on rows that are.
    pub fn filmed(&self) -> Vec<&Clip> {
        let (from, to) = self.span();
        let mut clips: Vec<&Clip> = (self.rows.iter().flat_map(Row::clips_on))
            .filter(|clip| clip.start < to && clip.end() > from)
            .collect();
        clips.sort_by_key(|clip| clip.start);
        clips
    }

    /// The frame that a film of it has no picture from, where it goes on for more than half a
    /// second with nothing but sound. None for a film that is all sound.
    pub fn unseen_from(&self) -> Option<Frames> {
        let clips = self.filmed();
        let end = |kind| {
            let of = clips.iter().filter(|clip| clip.source.kind() == kind);
            of.map(|clip| clip.end()).max()
        };
        let seen = end(RowKind::Picture)?;
        let heard = end(RowKind::Sound)?.min(self.span().1);
        (self.fps.seconds(heard - seen) > 0.5).then_some(seen)
    }

    pub fn row(&self, id: RowId) -> Option<&Row> {
        self.rows.iter().find(|row| row.id == id)
    }

    /// The clip, and the row it is on.
    pub fn find(&self, id: ClipId) -> Option<(&Row, &Clip)> {
        self.rows
            .iter()
            .find_map(|row| Some((row, row.clips.iter().find(|c| c.id == id)?)))
    }

    pub fn clip(&self, id: ClipId) -> Option<&Clip> {
        self.find(id).map(|(_, clip)| clip)
    }

    /// Whether a clip is on a row that is locked.
    pub fn is_locked(&self, id: ClipId) -> bool {
        self.find(id).is_some_and(|(row, _)| row.locked)
    }

    /// Those of `ids` that are on no locked row, which are the ones an edit can change.
    pub fn free(&self, mut ids: BTreeSet<ClipId>) -> BTreeSet<ClipId> {
        for row in self.rows.iter().filter(|row| row.locked) {
            for clip in &row.clips {
                ids.remove(&clip.id);
            }
        }
        ids
    }

    /// The timeline as an edit has it: with nothing on the rows that are locked, so that none of
    /// what is there is changed, goes along or is in the way. [`Row::takes`] keeps clips off them.
    pub fn unlocked(&self) -> Cow<'_, Self> {
        let locked = |row: &Row| row.locked && !row.clips.is_empty();
        if !self.rows.iter().any(locked) {
            return Cow::Borrowed(self);
        }
        let mut open = self.clone();
        for row in open.rows.iter_mut().filter(|row| row.locked) {
            row.clips.clear();
        }
        Cow::Owned(open)
    }

    /// The clips linked to `id`, itself among them.
    pub fn linked(&self, id: ClipId) -> BTreeSet<ClipId> {
        let link = self.clip(id).and_then(|c| c.link);
        self.clips()
            .filter(|c| c.id == id || (link.is_some() && c.link == link))
            .map(|c| c.id)
            .collect()
    }

    /// `ids`, with every clip linked to one of them.
    pub fn with_links(&self, ids: &BTreeSet<ClipId>) -> BTreeSet<ClipId> {
        let links: BTreeSet<u32> = self
            .clips()
            .filter(|c| ids.contains(&c.id))
            .filter_map(|c| c.link)
            .collect();
        self.clips()
            .filter(|c| ids.contains(&c.id) || c.link.is_some_and(|l| links.contains(&l)))
            .map(|c| c.id)
            .collect()
    }

    /// The frame after the last clip's: how long it is.
    pub fn end(&self) -> Frames {
        self.rows.iter().map(Row::end).max().unwrap_or(0)
    }

    /// The frames that play and are exported: its range as far as there are clips, or the whole
    /// of it. None where the range has no clip in it, first and last being one.
    pub fn span(&self) -> (Frames, Frames) {
        let end = self.end();
        let (from, to) = self.range.unwrap_or((0, end));
        (from.clamp(0, end), to.clamp(0, end))
    }

    /// The frames that play: its span, or all of it where the range has no clip in it.
    pub fn plays(&self) -> (Frames, Frames) {
        let (from, to) = self.span();
        if from < to {
            (from, to)
        } else {
            (0, self.end())
        }
    }

    /// Where a playhead at `at` is `by` frames on, or back below nothing, and whether it goes on
    /// from there: round where the timeline loops, and stopped on the last frame or the first of
    /// what plays where it does not. From past an end of the range it goes to the end of
    /// everything, as playing does.
    pub fn wound(&self, at: f64, by: f64) -> (f64, bool) {
        let (first, last) = self.plays();
        let to = at + by;
        let inside = if by >= 0.0 {
            at < last as f64
        } else {
            at >= first as f64
        };
        let (first, last) = if inside {
            (first, last)
        } else {
            (0, self.end())
        };
        let (from, end) = (first as f64, last as f64);
        let round = self.looping && inside && end > from;
        if by >= 0.0 && to >= end {
            if round {
                return (from + (to - end) % (end - from), true);
            }
            return ((last - 1).max(first) as f64, false);
        }
        if by < 0.0 && to < from {
            if round {
                let to = end - (from - to) % (end - from);
                return (to.min(end - 1e-3), true);
            }
            return (from, false);
        }
        (to, true)
    }

    /// The rows of one kind, nearest the middle first: the picture at the back, or the first
    /// sound.
    pub fn outward(&self, kind: RowKind) -> Vec<&Row> {
        let rows = self.rows.iter().filter(|row| row.kind == kind);
        match kind {
            RowKind::Picture => rows.rev().collect(),
            RowKind::Sound => rows.collect(),
        }
    }

    /// What a row is called: its own name, or `Picture 1` and `Sound 1` counted from the
    /// middle.
    pub fn row_name(&self, id: RowId) -> String {
        let Some(row) = self.row(id) else {
            return String::new();
        };
        if !row.name.is_empty() {
            return row.name.clone();
        }
        let level = self.outward(row.kind).iter().position(|r| r.id == id);
        let word = match row.kind {
            RowKind::Picture => "Picture",
            RowKind::Sound => "Sound",
        };
        format!("{word} {}", level.unwrap_or(0) + 1)
    }

    /// Every Output on it, once each.
    pub fn outputs(&self) -> BTreeSet<NodeId> {
        self.clips().filter_map(Clip::patch).collect()
    }

    /// Every file on it, once each.
    pub fn assets(&self) -> BTreeSet<&str> {
        self.clips().filter_map(|c| c.source.asset()).collect()
    }

    /// Point every clip at the Output `to` says each it names is now, and say whether any
    /// changed.
    pub fn repatch(&mut self, to: impl Fn(NodeId) -> Option<NodeId>) -> bool {
        let mut changed = self.repoint(|source| Some(Source::Output(to(source.output()?)?)));
        for clip in self.rows.iter_mut().flat_map(|row| &mut row.clips) {
            if let Some(now) = clip.through.and_then(&to) {
                changed |= clip.through.replace(now) != Some(now);
            }
        }
        changed
    }

    /// Point every clip at what `to` says its source is now, and say whether any changed.
    pub fn repoint(&mut self, mut to: impl FnMut(&Source) -> Option<Source>) -> bool {
        let mut changed = false;
        for clip in self.rows.iter_mut().flat_map(|row| &mut row.clips) {
            // A picture stays a picture and a sound a sound, or its row could not hold it.
            if let Some(source) = to(&clip.source).filter(|s| s.kind() == clip.source.kind()) {
                changed |= source != clip.source;
                clip.source = source;
            }
        }
        changed
    }
}

/// Where a timeline is: what its ruler shows, and whether it plays.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Head {
    /// Seconds from its start.
    pub at: f64,
    pub playing: bool,
}

/// A picture a timeline gives a patch that is on it. A node's output says which it is
/// ([`crate::nodes::OutputDef::given`]), and which patch it is for is whatever Output it is
/// upstream of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Given {
    /// What is beneath the clip the Output is, drawn by the compositor just before the Output.
    Beneath,
    /// The picture of the clip that is shown through the Output.
    Clip,
}

/// The ports a patch is computed from that a timeline gives it, by what each is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Asks {
    pub beneath: Vec<PortRef>,
    pub clip: Vec<PortRef>,
    /// What is beneath its clip, changed, is all it is
    /// ([`lens::is_instead`](crate::nodes::lens::is_instead)).
    pub instead: bool,
}

impl Asks {
    pub fn is_empty(&self) -> bool {
        self.beneath.is_empty() && self.clip.is_empty()
    }

    /// Add `port`, which is `given`, where it is not there.
    pub fn add(&mut self, given: Given, port: PortRef) {
        let ports = match given {
            Given::Beneath => &mut self.beneath,
            Given::Clip => &mut self.clip,
        };
        if !ports.contains(&port) {
            ports.push(port);
        }
    }

    /// Every port, whatever it is.
    pub fn ports(&self) -> impl Iterator<Item = &PortRef> {
        self.beneath.iter().chain(&self.clip)
    }
}

/// The picture of a clip that is shown through an Output: what that patch is made of for it this
/// frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feed {
    pub output: NodeId,
    pub clip: ClipId,
    /// A frame the timeline's node published this tick.
    pub picture: PortRef,
    /// The Output is on the frame, or about to be. False for the clip nearest to it, which is
    /// for a patch that is looked at while its clip is elsewhere.
    pub on: bool,
}

/// One frame of a timeline, as the compositor draws it: what its node hands over each tick.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layers {
    /// Back first.
    pub layers: Vec<Layer>,
    /// Outputs that are not on the frame and are soon: drawn so that one that remembers its
    /// earlier frames has some.
    pub warming: Vec<NodeId>,
    /// One for each clip that is shown through an Output, where the timeline has its picture. Of
    /// those of one Output the first is in front: what the Output is to everything else.
    pub feeds: Vec<Feed>,
}

impl Layers {
    /// Every Output this frame needs drawn before it is.
    pub fn outputs(&self) -> impl Iterator<Item = NodeId> + '_ {
        let of = |shot: &Shot| match shot.picture {
            Picture::Output(node) => Some(node),
            Picture::Source(_) => None,
        };
        self.layers
            .iter()
            .flat_map(move |layer| {
                let second = layer.over.as_ref().and_then(|o| of(&o.shot));
                of(&layer.shot).into_iter().chain(second)
            })
            .chain(self.warming.iter().copied())
    }
}

/// One row's picture on one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub clip: ClipId,
    pub shot: Shot,
    pub blend: Blend,
    /// The clip coming in over it, where two overlap.
    pub over: Option<Over>,
}

/// The second clip of a transition.
#[derive(Debug, Clone, PartialEq)]
pub struct Over {
    pub clip: ClipId,
    pub shot: Shot,
    /// Its own, which need not be the first clip's: each is blended with what is beneath, and
    /// the way across is from one of those to the other.
    pub blend: Blend,
    pub across: Across,
    /// How much of the way across, more than 0 and less than 1.
    pub amount: f32,
}

/// How a transition is drawn, of the two clips each as it is placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Across {
    /// By one of the mixer's crossings.
    Mixed(Method),
    /// The second clip's whole frame moves over the first's, by the second's [`Moved::by`]: what
    /// is in it is the second clip or nothing, and the rest is the first.
    Slid,
}

/// A picture, and where in the frame it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub picture: Picture,
    /// How many pixels of the picture are one of its own size, each way: more than one where
    /// words are drawn larger than their style says, for a clip that shows them larger.
    pub fine: f32,
    pub fit: Fit,
    /// Its middle from the frame's, the frame being 2 tall and up more.
    pub at: [f32; 2],
    pub scale: f32,
    /// Counter-clockwise, in turns.
    pub turn: f32,
    /// Cut from the left, the right, the top and the bottom, each a share of the picture. The
    /// sides are the picture's own, and cutting them moves nothing that is left.
    pub crop: [f32; 4],
    /// The radius of the corners of what the cut leaves, 1 being half its shorter side.
    pub round: f32,
    /// How wide its edge fades, inward, as a share of its shorter side.
    pub feather: f32,
    /// Left for right, after the cut: what was cut from the left is gone from the right.
    pub mirror: bool,
    pub opacity: f32,
    /// How much of that is not the clip's own placing.
    pub moved: Moved,
}

/// What the way a clip comes in, goes or gives way to the next has added to its placing, for what
/// is moved with the clip's picture and is not placed as that is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moved {
    /// In [`Shot::at`]'s units. The frame the clip is seen in moves with it, so a picture larger
    /// than the frame has none of the rest of it come first.
    pub by: [f32; 2],
    /// Larger and round about the picture's own middle.
    pub times: f32,
    pub turn: f32,
    /// The picture larger inside its own sides, which stay where they are. A smaller one goes on
    /// to them as in a mirror.
    pub zoom: f32,
}

impl Default for Moved {
    fn default() -> Self {
        Self {
            by: [0.0; 2],
            times: 1.0,
            turn: 0.0,
            zoom: 1.0,
        }
    }
}

impl Shot {
    /// What fills the frame behind it, where its Fit has that: a picture of the frame's own shape
    /// and size, wherever the clip's own is put, that comes in and goes with the clip as one.
    pub fn behind(&self) -> Option<Self> {
        let Moved {
            by, times, turn, ..
        } = self.moved;
        // The frame's middle, about the picture's own.
        let own = [self.at[0] - by[0], self.at[1] - by[1]];
        let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
        let off = [
            times * (cos * own[0] - sin * own[1]),
            times * (sin * own[0] + cos * own[1]),
        ];
        (self.fit == Fit::Blurred).then(|| Self {
            fit: Fit::Fill,
            at: [self.at[0] - off[0], self.at[1] - off[1]],
            scale: times,
            turn,
            crop: [0.0; 4],
            round: 0.0,
            feather: 0.0,
            mirror: false,
            ..self.clone()
        })
    }

    /// Half its width and half its height in the frame, the frame being 2 tall: all of the
    /// picture, before its crop and its turn. What draws it and the handles round it both ask
    /// here, so they agree.
    ///
    /// A side fitted to within a pixel of the frame's is the frame's, so a picture a rounding
    /// away from the frame's shape leaves no thin line beside it: 854×480 in 1920×1080.
    pub fn half(&self, picture: (u32, u32), frame: (u32, u32)) -> [f32; 2] {
        // In doubles, so a picture that fills the frame comes to its edges exactly.
        let times = self.fit.times(picture, frame) / f64::from(self.fine);
        let half = |side: u32, whole: u32| {
            let (side, whole) = (f64::from(side) * times, f64::from(whole));
            let near = self.fit != Fit::Own && (side - whole).abs() < 1.0;
            let side = if near { whole } else { side };
            (side * f64::from(self.scale) / f64::from(frame.1.max(1))) as f32
        };
        [half(picture.0, frame.0), half(picture.1, frame.1)]
    }
}

/// Where a layer's texture is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    /// A frame the timeline's node published this tick, by the port it is under.
    Source(PortRef),
    /// An Output's picture, drawn this tick.
    Output(NodeId),
}

impl Timeline {
    /// `clip`'s picture as it is placed on `frame`, from `picture`: before what the way it comes
    /// in or goes adds to it.
    pub fn shot(clip: &Clip, frame: Frames, picture: Picture) -> Shot {
        let knob = |k| clip.knob(k, frame);
        // Words have no edge of their own to shape.
        let edge = |k| {
            let words = matches!(clip.source, Source::Text(_));
            if words { 0.0 } else { knob(k) }
        };
        Shot {
            picture,
            fine: 1.0,
            fit: match (&clip.source, picture, clip.through) {
                // A patch of words is a patch of the whole frame, with the words in it.
                (Source::Text(_), Picture::Output(_), Some(_)) => Fit::Inside,
                (Source::Text(_), ..) => Fit::Own,
                (Source::Color(_), ..) => Fit::Fill,
                _ => clip.fit,
            },
            at: [knob(Knob::X), knob(Knob::Y)],
            scale: knob(Knob::Scale),
            turn: knob(Knob::Turn),
            crop: [
                knob(Knob::Left),
                knob(Knob::Right),
                knob(Knob::Top),
                knob(Knob::Bottom),
            ],
            round: edge(Knob::Round),
            feather: edge(Knob::Feather),
            mirror: clip.mirror,
            opacity: knob(Knob::Opacity),
            moved: Moved::default(),
        }
    }

    /// The picture rows' layers on `frame`, back first, each clip's texture where `picture`
    /// says it is. A clip that is off or that `picture` has nothing for is left out: the other half
    /// of a transition is then shown whole.
    pub fn layers(
        &self,
        frame: Frames,
        mut picture: impl FnMut(&Clip) -> Option<Picture>,
    ) -> Vec<Layer> {
        let mut layers = Vec::new();
        let aspect = self.frame.0 as f32 / self.frame.1.max(1) as f32;
        for row in self.outward(RowKind::Picture) {
            if row.off {
                continue;
            }
            let mut one = |clip: &Clip| {
                if clip.off {
                    return None;
                }
                let mut shot = Self::shot(clip, frame, picture(clip)?);
                let into = (frame - clip.start) as f64 + 0.5;
                ways::come_and_go(clip, into, &mut shot, aspect);
                Some(Layer {
                    clip: clip.id,
                    shot,
                    blend: clip.blend,
                    over: None,
                })
            };
            let (first, second) = match row.showing(frame) {
                None => (None, None),
                Some(Showing::One(clip)) => (one(clip), None),
                Some(Showing::Between(first, second, amount)) => match (one(first), one(second)) {
                    (Some(mut a), Some(mut b)) => {
                        let crossed =
                            ways::cross(second.enter, &mut a.shot, &mut b.shot, amount, aspect);
                        match crossed {
                            Crossed::Both => (Some(a), Some(b)),
                            Crossed::Into(across) => {
                                a.over = Some(Over {
                                    clip: b.clip,
                                    shot: b.shot,
                                    blend: b.blend,
                                    across,
                                    amount: amount as f32,
                                });
                                (Some(a), None)
                            }
                        }
                    }
                    halves => halves,
                },
            };
            layers.extend(first.into_iter().chain(second));
        }
        layers
    }
}

/// What is known of a file or a patch a clip would play, for placing one: read by the editor
/// from the media it holds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Shape {
    /// The second of it a new clip begins at.
    pub from: f64,
    /// How long it is, where it has a length and it is known.
    pub seconds: Option<f64>,
    /// Its picture's size, where it has one and it is known.
    pub size: Option<(u32, u32)>,
    /// Its own rate, where it has one and it is known.
    pub fps: Option<f64>,
    /// Whether a video has sound in it.
    pub sound: bool,
}

/// The seconds of a file that are used, from one to the other.
pub type Part = (f64, f64);

impl Shape {
    /// The same, for a clip of this part of it alone.
    #[must_use]
    pub fn cut_to(self, part: Option<Part>) -> Self {
        part.map_or(self, |(from, to)| Self {
            from,
            seconds: Some(to),
            ..self
        })
    }
}
