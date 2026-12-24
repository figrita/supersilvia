// SPDX-License-Identifier: AGPL-3.0-or-later

//! Words on the picture: what a text clip says and how it is set, and captions read from and
//! written to the files other programs keep them in.
//!
//! A text clip is drawn on a picture of the timeline's own shape, its words in the middle, and
//! placed by the same numbers as any picture. **Captions are text clips on one row that is set as
//! one**: [`Row::captions`](super::Row::captions) holds the style and the clips hold the words, so
//! changing the look of one line changes them all.

use super::edit::{Change, STILL};
use super::{Clip, ClipId, Frames, Knob, Row, RowId, RowKind, Source, Timeline};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::sync::OnceLock;

/// A color with its alpha, straight, 0 to 255. Saved as `#rrggbbaa`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Ink(pub [u8; 4]);

impl From<Ink> for String {
    fn from(ink: Ink) -> Self {
        let [r, g, b, a] = ink.0;
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

impl TryFrom<String> for Ink {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let bytes = text.strip_prefix('#').filter(|t| t.len() == 8);
        let value = bytes.and_then(|t| u32::from_str_radix(t, 16).ok());
        let value = value.ok_or_else(|| format!("{text:?} is not a color"))?;
        Ok(Self(value.to_be_bytes()))
    }
}

/// How heavy the letters are. A family with nothing that heavy is in the heaviest it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Weight {
    Light,
    Normal,
    #[default]
    Bold,
    Heavy,
}

impl Weight {
    pub const ALL: [Self; 4] = [Self::Light, Self::Normal, Self::Bold, Self::Heavy];

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Normal => "Normal",
            Self::Bold => "Bold",
            Self::Heavy => "Heavy",
        }
    }
}

/// Which side the lines are even on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

impl Align {
    pub const ALL: [Self; 3] = [Self::Left, Self::Center, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
        }
    }
}

/// How words are set.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Style {
    /// A family as the machine's font list names it. One that is not there falls back.
    pub font: String,
    #[serde(default)]
    pub weight: Weight,
    /// Every letter is a capital, however the words are typed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub capitals: bool,
    /// How tall the letters are set, in pixels of a frame 1080 along its shorter side, whatever
    /// the frame is.
    pub size: u32,
    #[serde(default)]
    pub align: Align,
    pub ink: Ink,
    /// A line round every letter, this wide in hundredths of the size, so it is as heavy on small
    /// letters as on large ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<(u32, Ink)>,
    /// A soft shadow under the letters and the line round them, a little lower than they are. It
    /// is gone this far from them, in hundredths of the size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<(u32, Ink)>,
    /// A panel behind the words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<Ink>,
    /// The panel goes round every line by itself, in one piece, and not round them all.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hugs: bool,
    /// What a word is lit in as its turn comes, each for its share of the clip by its length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lit: Option<Ink>,
    /// A lit word is in a box of that color, and its letters are as the others.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub boxed: bool,
}

/// The sizes words are set at.
pub const SIZES: (u32, u32) = (8, 800);

/// The widest an outline is, in hundredths of the size.
pub const OUTLINE: u32 = 40;

/// The farthest a shadow reaches, in hundredths of the size.
pub const SHADOW: u32 = 60;

const WHITE: Ink = Ink([255, 255, 255, 255]);
const BLACK: Ink = Ink([0, 0, 0, 255]);
/// What a shadow is where nothing else is asked for.
pub const SHADE: Ink = Ink([0, 0, 0, 176]);
const YELLOW: Ink = Ink([255, 214, 10, 255]);

/// What a new text is set in: the first of the looks, which is read over any picture.
impl Default for Style {
    fn default() -> Self {
        Self {
            shadow: Some((26, SHADE)),
            size: 104,
            ..Self::display(Weight::Heavy)
        }
    }
}

impl Style {
    /// White letters with nothing round them or behind them, in the machine's own face.
    pub fn plain() -> Self {
        Self {
            font: "Sans".into(),
            weight: Weight::Bold,
            capitals: false,
            size: 96,
            align: Align::Center,
            ink: WHITE,
            outline: None,
            shadow: None,
            ground: None,
            hugs: false,
            lit: None,
            boxed: false,
        }
    }

    /// The same in the face most of the looks are in.
    fn display(weight: Weight) -> Self {
        Self {
            font: "Red Hat Display".into(),
            weight,
            ..Self::plain()
        }
    }

    /// What a new row of captions is set in: the last of the looks.
    pub fn captions() -> Self {
        Self {
            size: 72,
            ..Self::subtitle()
        }
    }

    fn subtitle() -> Self {
        Self {
            outline: Some((8, BLACK)),
            shadow: Some((20, Ink([0, 0, 0, 128]))),
            ..Self::display(Weight::Bold)
        }
    }

    pub(super) fn settle(&mut self) {
        self.size = self.size.clamp(SIZES.0, SIZES.1);
        if let Some((wide, _)) = &mut self.outline {
            *wide = (*wide).clamp(1, OUTLINE);
        }
        if let Some((far, _)) = &mut self.shadow {
            *far = (*far).clamp(1, SHADOW);
        }
        // Styles that are drawn the same are the same.
        self.hugs &= self.ground.is_some();
        self.boxed &= self.lit.is_some();
    }
}

/// A style with a name, to be put on words in one go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub name: String,
    pub style: Style,
}

impl Look {
    /// The looks that come with it, in the order they are shown.
    pub fn ready() -> &'static [Self] {
        static READY: OnceLock<Vec<Look>> = OnceLock::new();
        READY.get_or_init(ready)
    }

    /// `style` with this look on. How large the words are and which side their lines are even on
    /// are the words' own.
    pub fn on(&self, style: &Style) -> Style {
        Style {
            align: style.align,
            size: style.size,
            ..self.style.clone()
        }
    }

    /// `name`, with a number after it where a look that comes with it or one of these has it.
    pub fn free_name(name: &str, kept: &[Self]) -> String {
        let taken = |name: &str| (Self::ready().iter().chain(kept)).any(|look| look.name == name);
        let counted = (2..).map(|n| format!("{name} {n}"));
        let mut names = std::iter::once(name.to_owned()).chain(counted);
        names.find(|name| !taken(name)).unwrap_or_default()
    }

    /// These looks as they can be shown: each in lengths there are, by a name of its own.
    pub fn sorted_out(looks: Vec<Self>) -> Vec<Self> {
        looks.into_iter().fold(Vec::new(), |mut kept, mut look| {
            look.style.settle();
            look.name = Self::free_name(&look.name, &kept);
            kept.push(look);
            kept
        })
    }
}

/// What [`Look::ready`] keeps.
fn ready() -> Vec<Look> {
    let of = |name: &str, style| Look {
        name: name.to_owned(),
        style,
    };
    let lined = |ink| Style {
        ink,
        outline: Some((10, BLACK)),
        ..Style::display(Weight::Heavy)
    };
    let label = |weight, ink, ground| Style {
        ink,
        ground: Some(ground),
        hugs: true,
        ..Style::display(weight)
    };
    let capitals = |style| Style {
        capitals: true,
        ..style
    };
    let dark = Ink([16, 16, 20, 255]);
    vec![
        of("Clean", Style::default()),
        of("Outline", lined(WHITE)),
        of("Yellow", capitals(lined(YELLOW))),
        of(
            "Word color",
            Style {
                lit: Some(YELLOW),
                ..capitals(lined(WHITE))
            },
        ),
        of(
            "Word box",
            Style {
                lit: Some(Ink([109, 59, 245, 255])),
                boxed: true,
                ..capitals(Style::default())
            },
        ),
        of(
            "Sticker",
            Style {
                outline: Some((13, WHITE)),
                shadow: Some((26, Ink([0, 0, 0, 144]))),
                ..lined(Ink([240, 36, 94, 255]))
            },
        ),
        of("Label", label(Weight::Bold, dark, WHITE)),
        of("Dark label", label(Weight::Bold, WHITE, dark)),
        of(
            "Red label",
            capitals(label(Weight::Heavy, WHITE, Ink([229, 38, 46, 255]))),
        ),
        of(
            "Poster",
            Style {
                font: "Noto Sans Condensed Black".into(),
                ..capitals(Style::default())
            },
        ),
        of(
            "Quote",
            Style {
                font: "Noto Serif".into(),
                ink: Ink([255, 246, 229, 255]),
                shadow: Some((26, Ink([0, 0, 0, 192]))),
                ..Style::plain()
            },
        ),
        of(
            "Typewriter",
            Style {
                font: "Hack".into(),
                ink: Ink([242, 242, 242, 255]),
                ground: Some(Ink([0, 0, 0, 200])),
                hugs: true,
                weight: Weight::Normal,
                ..Style::plain()
            },
        ),
        of("Subtitle", Style::subtitle()),
    ]
}

/// What a text clip is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Words {
    pub text: String,
    /// Its own look. On a row of captions the row's is used.
    #[serde(default)]
    pub style: Style,
}

impl Words {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: Style::default(),
        }
    }

    /// What it is called: its first words, on one line.
    pub fn name(&self) -> String {
        let words: Vec<&str> = self.text.split_whitespace().take(8).collect();
        if words.is_empty() {
            "Text".to_owned()
        } else {
            words.join(" ")
        }
    }

    /// Which of its words is lit this far through, 0 to 1: each has its turn, longer for a longer
    /// one. `None` where it has none.
    pub fn turn(&self, through: f64) -> Option<usize> {
        // A word takes the time of a letter more than it has, which is the gap after it.
        let long = |word: &str| word.chars().count() as f64 + 1.0;
        let all: f64 = self.text.split_whitespace().map(long).sum();
        let mut left = through.clamp(0.0, 1.0) * all;
        let mut last = None;
        for (i, word) in self.text.split_whitespace().enumerate() {
            last = Some(i);
            left -= long(word);
            if left < 0.0 {
                break;
            }
        }
        last
    }
}

/// A line of captions: when it comes and goes, in seconds, and what it says.
#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    pub from: f64,
    pub to: f64,
    pub text: String,
}

/// The files captions are read from.
pub const FILES: &[&str] = &["srt", "vtt"];

/// The text of a file that may be from anywhere: UTF-8, or UTF-16 that says it is, or what
/// Windows wrote before either.
pub fn decoded(bytes: &[u8]) -> String {
    let wide = |of: fn([u8; 2]) -> u16| {
        let pairs = bytes[2..].as_chunks::<2>().0.iter();
        String::from_utf16_lossy(&pairs.map(|pair| of(*pair)).collect::<Vec<u16>>())
    };
    match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => {
            let text = String::from_utf8_lossy(bytes);
            let spoiled = text.matches(char::REPLACEMENT_CHARACTER).count();
            let other = text.chars().filter(|c| !c.is_ascii()).count();
            // UTF-8 with a letter spoiled is still that, where most of what is not ASCII reads.
            if spoiled * 2 <= other {
                text.into_owned()
            } else {
                bytes.iter().copied().map(western).collect()
            }
        }
    }
}

/// What Windows' western letters have where Latin 1 has none, from 0x80. The five bytes that are
/// no letter there either are spaces.
const WESTERN: &str = "€ ‚ƒ„…†‡ˆ‰Š‹Œ Ž  ‘’“”•–—˜™š›œ žŸ";

/// A byte of Windows' western letters.
fn western(byte: u8) -> char {
    match byte {
        0x80..0xa0 => WESTERN.chars().nth(usize::from(byte) - 0x80).unwrap_or(' '),
        byte => char::from(byte),
    }
}

/// The captions in the text of a `.srt` or a `.vtt` file, in order. What is not a caption is
/// passed over, and so are the marks a player would draw as italics.
pub fn read(text: &str) -> Vec<Caption> {
    let text = text.trim_start_matches('\u{feff}');
    // Text saved as text twice has two returns to a line.
    let text = ["\r\r\n", "\r\n", "\r"]
        .iter()
        .fold(text.to_owned(), |text, end| text.replace(end, "\n"));
    let mut out = Vec::new();
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        let Some((from, to)) = times(line) else {
            continue;
        };
        let mut said = Vec::new();
        while let Some(line) = lines.next_if(|l| !l.trim().is_empty() && times(l).is_none()) {
            said.push(plain(line));
        }
        // With no blank line between them, the last line is the next caption's number.
        let next = lines.peek().is_some_and(|line| times(line).is_some());
        let number = |line: &String| line.bytes().all(|b| b.is_ascii_digit());
        if next && said.last().is_some_and(number) {
            said.pop();
        }
        let text = said.join("\n").trim().to_owned();
        if to > from && !text.is_empty() {
            out.push(Caption { from, to, text });
        }
    }
    out.sort_by(|a, b| a.from.total_cmp(&b.from));
    out
}

/// When a caption comes and goes, out of the line that says so.
fn times(line: &str) -> Option<(f64, f64)> {
    let (from, to) = line.split_once("-->")?;
    // A `.vtt` line may say where it goes after its end.
    Some((seconds(from)?, seconds(to.split_whitespace().next()?)?))
}

/// The last second a caption may come at: a thousand hours in.
const LAST: f64 = 3.6e6;

/// `01:02:03,450`, `02:03.45` or `3.4` in seconds.
fn seconds(text: &str) -> Option<f64> {
    let mut all = 0.0;
    for part in text.trim().replace(',', ".").split(':') {
        let part: f64 = part.trim().parse().ok()?;
        all = all * 60.0 + part;
    }
    (0.0..=LAST).contains(&all).then_some(all)
}

/// What a caption file spells out, being what its marks are made of or what cannot be seen.
const SPELLED: [(&str, &str); 6] = [
    ("&lt;", "<"),
    ("&gt;", ">"),
    ("&nbsp;", "\u{a0}"),
    ("&lrm;", "\u{200e}"),
    ("&rlm;", "\u{200f}"),
    // Last, or `&amp;lt;` would be one of the others.
    ("&amp;", "&"),
];

/// The most letters a time takes: `00:00:01.200` and room to spare.
const TIME: usize = 32;

/// A line without its `<i>`, `<00:01.200>` and `{\an8}`, and with what it spells out.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line.trim();
    // Where the last of each is, so that one no other closes is not looked for again.
    let (angle, brace) = (rest.rfind('>'), rest.rfind('}'));
    let whole = rest.len();
    while let Some(at) = rest.find(['<', '{']) {
        let after = &rest[at + 1..];
        let (close, last, tag) = if rest[at..].starts_with('<') {
            let named = |c: char| c.is_alphabetic() || c == '/';
            let timed = || {
                let time = after.bytes().take(TIME).position(|b| b == b'>');
                let time = time.map(|end| &after[..end]);
                time.is_some_and(|time| time.contains(':') && seconds(time).is_some())
            };
            ('>', angle, after.starts_with(named) || timed())
        } else {
            ('}', brace, after.starts_with('\\'))
        };
        let here = whole - rest.len() + at;
        let closed = tag && last.is_some_and(|last| last > here);
        let end = closed.then(|| rest[at..].find(close)).flatten();
        out.push_str(&rest[..at]);
        let next = end.map_or(at + 1, |end| at + end + 1);
        if end.is_none() {
            out.push_str(&rest[at..next]);
        }
        rest = &rest[next..];
    }
    out.push_str(rest);
    SPELLED
        .iter()
        .fold(out, |out, (spelled, is)| out.replace(spelled, is))
}

/// `captions` as a `.srt` file.
pub fn written(captions: &[Caption]) -> String {
    let time = |seconds: f64| {
        let ms = (seconds.max(0.0) * 1000.0).round() as u64;
        let (s, ms) = (ms / 1000, ms % 1000);
        format!("{:02}:{:02}:{:02},{ms:03}", s / 3600, s / 60 % 60, s % 60)
    };
    let mut out = String::new();
    for (i, caption) in captions.iter().enumerate() {
        // A blank line would end it early.
        let said = caption.text.lines().filter(|l| !l.trim().is_empty());
        let text = said.collect::<Vec<_>>().join("\n");
        let (from, to) = (time(caption.from), time(caption.to));
        let _ = write!(out, "{}\n{from} --> {to}\n{text}\n\n", i + 1);
    }
    out
}

impl Timeline {
    /// How the words of a clip are set: as its row's captions are, or as its own say.
    pub fn style_of<'a>(row: &'a Row, words: &'a Words) -> &'a Style {
        row.captions.as_ref().unwrap_or(&words.style)
    }

    /// What a row of captions says over what is exported, in seconds from where that starts, so a
    /// file of them goes beside a film of a part. Lines that are off are not said.
    pub fn captions(&self, row: RowId) -> Vec<Caption> {
        let clips = self.row(row).map_or(&[][..], |row| &row.clips[..]);
        let (first, last) = self.plays();
        clips
            .iter()
            .filter(|clip| !clip.off)
            .filter_map(|clip| {
                let Source::Text(words) = &clip.source else {
                    return None;
                };
                let (from, to) = (clip.start.max(first), clip.end().min(last));
                (from < to).then(|| Caption {
                    from: self.fps.seconds(from - first),
                    to: self.fps.seconds(to - first),
                    text: words.text.clone(),
                })
            })
            .collect()
    }
}

/// How far under the middle of a frame captions are, the frame being 2 tall. On an upright one it
/// is higher: the foot of it is where a phone's apps put what they have to say themselves.
fn low((wide, tall): (u32, u32)) -> f32 {
    if tall > wide { -0.16 } else { -0.76 }
}

/// The changes that make `frame` the timeline's, with the captions where they are on one of its
/// shape. A line that was put somewhere by a hand stays there, and so does one on a locked row.
pub fn framing(timeline: &Timeline, frame: (u32, u32)) -> Vec<Change> {
    let (from, to) = (low(timeline.frame), low(frame));
    let mut changes = vec![Change::Frame(frame.0, frame.1)];
    if from != to {
        let said = timeline.rows.iter();
        let said = said.filter(|row| row.captions.is_some() && !row.locked);
        let lines = said.flat_map(|row| row.clips.iter().map(|clip| (row.id, clip)));
        let there = lines.filter(|(_, clip)| clip.knobs.get(&Knob::Y) == Some(&from));
        changes.extend(there.map(|(row, clip)| {
            let mut clip = clip.clone();
            clip.set(Knob::Y, to);
            Change::Put { row, clip }
        }));
    }
    changes
}

/// A new row of captions in front of every other, set as captions are, and what it is called.
///
/// A line that begins before the one before it has ended cuts it short, since one row says one
/// thing at a time. Two that begin on one frame are said together, one under the other.
pub fn captioning(timeline: &Timeline, captions: &[Caption]) -> (Vec<Change>, RowId) {
    let mut next = timeline.next();
    let mut fresh = || {
        next += 1;
        next - 1
    };
    let mut row = Row::new(RowId(fresh()), RowKind::Picture);
    row.captions = Some(Style::captions());
    row.name = "Captions".into();
    let at = |seconds: f64| timeline.fps.nearest(seconds);
    for caption in captions {
        let start = at(caption.from);
        let length = (at(caption.to) - start).max(1);
        if let Some(last) = row.clips.last_mut() {
            if last.start >= start {
                if let Source::Text(words) = &mut last.source {
                    words.text.push('\n');
                    words.text.push_str(&caption.text);
                }
                last.length = last.length.max(length);
                continue;
            }
            last.length = last.length.min(start - last.start);
        }
        let words = Source::Text(Words::new(caption.text.clone()));
        let mut clip = Clip::new(ClipId(fresh()), words, start, length);
        clip.set(Knob::Y, low(timeline.frame));
        row.clips.push(clip);
    }
    let id = row.id;
    (vec![Change::AddRow { row, at: 0 }], id)
}

/// The least a line is made for, in seconds: a gap with less room is not one to put it in.
const LINE: f64 = 0.3;

/// One more line on a row of captions, as long as there is room for up to half a still's length,
/// and where the one before it is on the frame. It begins at `at`, or after the line that is said
/// there, so that lines added one by one follow one another. `None` on a locked row.
pub fn saying(timeline: &Timeline, row: RowId, at: Frames, text: &str) -> Option<(Change, Clip)> {
    let held = timeline.row(row).filter(|row| !row.locked)?;
    let least = timeline.fps.nearest(LINE).max(1);
    let (mut at, mut room) = (at, Frames::MAX);
    for clip in &held.clips {
        if clip.end() <= at {
            continue;
        }
        if clip.start - at >= least {
            room = clip.start - at;
            break;
        }
        at = clip.end();
    }
    let still = timeline.fps.nearest(STILL / 2.0);
    let id = ClipId(timeline.next());
    let words = Source::Text(Words::new(text));
    let mut clip = Clip::new(id, words, at, still.min(room));
    let before = held.clips.iter().rev().find(|c| c.start < at);
    match before.or(held.clips.first()) {
        Some(like) => clip.knobs.clone_from(&like.knobs),
        None => clip.set(Knob::Y, low(timeline.frame)),
    }
    let put = Change::Put {
        row,
        clip: clip.clone(),
    };
    Some((put, clip))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Hello</i> there\r\nyou\r\n\r\n\
                       2\r\n00:01:02,040 --> 00:01:04,000\r\n{\\an8}2 < 3 {really}\r\n\r\n";

    #[test]
    fn the_text_of_a_file_is_read_however_it_was_written() {
        assert_eq!(decoded("d’été".as_bytes()), "d’été");
        assert_eq!(decoded(b"d\x92\xe9t\xe9"), "d’été");
        assert_eq!(decoded(&[0xff, 0xfe, 0xe9, 0x00, 0x74, 0x00]), "ét");
        assert_eq!(decoded(&[0xfe, 0xff, 0x00, 0xe9, 0x00, 0x74]), "ét");
        assert_eq!(decoded(b""), "");
        // One letter cut in two does not make the rest another alphabet's.
        let mut spoiled = "d’été à la plage".as_bytes().to_vec();
        spoiled.remove(2);
        assert!(decoded(&spoiled).ends_with("été à la plage"));
    }

    #[test]
    fn a_file_of_captions_is_read_and_written_the_same() {
        let read_once = read(SRT);
        assert_eq!(
            read_once,
            [
                Caption {
                    from: 1.0,
                    to: 2.5,
                    text: "Hello there\nyou".into()
                },
                Caption {
                    from: 62.04,
                    to: 64.0,
                    text: "2 < 3 {really}".into()
                },
            ]
        );
        assert_eq!(read(&written(&read_once)), read_once);
        assert!(
            written(&read_once).starts_with(
                "1\n00:00:01,000 --> 00:00:02,500\nHello there\nyou\n\n2\n00:01:02,040"
            )
        );
    }

    /// A line of a million marks that nothing closes, and as many captions at one moment, take no
    /// longer than reading them does.
    #[test]
    fn a_file_made_to_be_slow_is_not() {
        let began = std::time::Instant::now();
        for mark in ["<", "<b", "<0:", "{\\", "{\\<"] {
            let line = mark.repeat(1_000_000 / mark.len());
            assert_eq!(plain(&line), line);
        }
        let same = |i: usize| Caption {
            from: 1.0,
            to: 2.0,
            text: i.to_string(),
        };
        let captions: Vec<_> = (0..200_000).map(same).collect();
        let (changes, _) = captioning(&Timeline::default(), &captions);
        let [Change::AddRow { row, .. }] = &changes[..] else {
            panic!("one row");
        };
        assert_eq!(row.clips.len(), 1);
        let took = began.elapsed();
        assert!(took.as_secs() < 5, "{took:?}");
    }

    /// A film of a part has a file of captions that begins where it does.
    #[test]
    fn a_part_has_its_own_captions() {
        let timeline = Timeline::default();
        let line = |from: f64, to: f64, text: &str| Caption {
            from,
            to,
            text: text.into(),
        };
        let all = [
            line(0.0, 1.0, "before"),
            line(1.0, 3.0, "into it"),
            line(3.0, 4.0, "in it"),
            line(4.0, 6.0, "out of it"),
            line(6.0, 7.0, "after"),
        ];
        let (changes, row) = captioning(&timeline, &all);
        let timeline = timeline.apply(&changes).unwrap();
        assert_eq!(timeline.captions(row), all);
        let part = [Change::Range(Some((60, 150)))];
        let part = timeline.apply(&part).unwrap();
        assert_eq!(
            part.captions(row),
            [
                line(0.0, 1.0, "into it"),
                line(1.0, 2.0, "in it"),
                line(2.0, 3.0, "out of it"),
            ]
        );
    }

    #[test]
    fn a_web_file_is_read_too_and_nonsense_is_not() {
        let text = "WEBVTT\n\nNOTE x\n\n00:03.500 --> 00:04.000 align:left\nyes\n\n\
                    00:09.000 --> 00:08.000\nbackwards\n\nabc --> def\nno\n";
        let said: Vec<_> = read(text).into_iter().map(|c| (c.from, c.text)).collect();
        assert_eq!(said, [(3.5, "yes".to_owned())]);
        assert!(read("").is_empty());
    }

    fn said(text: &str) -> Vec<(f64, String)> {
        let read = read(text).into_iter();
        read.map(|c| (c.from, c.text)).collect()
    }

    /// However its lines end, and with the blank line between two captions left out.
    #[test]
    fn a_file_out_of_another_program_is_read() {
        let two = [(1.0, "one\nmore".to_owned()), (3.0, "2".to_owned())];
        let text = "1\n00:00:01,000 --> 00:00:02,000\none\nmore\n\n\
                    2\n00:00:03,000 --> 00:00:04,000\n2\n";
        for end in ["\n", "\r\n", "\r", "\r\r\n"] {
            assert_eq!(said(&text.replace('\n', end)), two, "{end:?}");
        }
        assert_eq!(said(&text.replace("\n\n", "\n")), two);
        assert_eq!(decoded(b"\x84Ja\x93 \x8aim\x9e"), "„Ja“ Šimž");
    }

    /// Each word's own time is a tag, and what a web page cannot say plainly is spelled out.
    #[test]
    fn what_a_web_file_marks_is_not_said() {
        let text = "WEBVTT\n\n00:01.000 --> 00:02.000\nso<00:00:01.200><c> it</c> goes\n\
                    I <3 Q&amp;A &lt;live&gt;&nbsp;&amp;lt;\n";
        let line = "so it goes\nI <3 Q&A <live>\u{a0}&lt;".to_owned();
        assert_eq!(said(text), [(1.0, line)]);
    }

    /// Two who speak at once are both heard, a line shorter than a frame has one, and a time
    /// nobody could wait for is no caption.
    #[test]
    fn no_line_of_a_file_is_lost_or_stops_the_rest() {
        let text = "1\n00:00:01,000 --> 00:00:02,000\n- Who?\n\n\
                    2\n00:00:01,000 --> 00:00:03,000\n- Me.\n\n\
                    3\n00:00:04,000 --> 00:00:04,010\nshort\n\n\
                    4\n99999999999999:00:00,000 --> 99999999999999:00:01,000\nnever\n";
        let timeline = Timeline::default();
        let (changes, row) = captioning(&timeline, &read(text));
        let timeline = timeline.apply(&changes).unwrap();
        let says: Vec<_> = (timeline.captions(row).into_iter())
            .map(|c| (c.from, c.to, c.text))
            .collect();
        assert_eq!(
            says,
            [
                (1.0, 3.0, "- Who?\n- Me.".to_owned()),
                (4.0, 121.0 / 30.0, "short".to_owned())
            ]
        );
    }

    /// `to be or` is 3, 3 and 3 of 9 parts, and `a longest` 2 and 8 of 10.
    #[test]
    fn each_word_has_its_turn_by_its_length() {
        let words = Words::new("to be\nor");
        let turns = [0.0, 0.32, 0.34, 0.66, 0.67, 1.0].map(|t| words.turn(t));
        assert_eq!(
            turns,
            [Some(0), Some(0), Some(1), Some(1), Some(2), Some(2)]
        );
        let words = Words::new("a longest");
        assert_eq!([0.19, 0.21].map(|t| words.turn(t)), [Some(0), Some(1)]);
        assert_eq!(Words::new("  ").turn(0.5), None);
    }

    #[test]
    fn captions_become_a_row_set_as_one() {
        let timeline = Timeline::default();
        let line = |from, to, text: &str| Caption {
            from,
            to,
            text: text.into(),
        };
        let said = [
            line(1.0, 3.0, "one"),
            line(2.0, 4.0, "two"),
            line(6.0, 7.0, "three"),
        ];
        let (changes, row) = captioning(&timeline, &said);
        let timeline = timeline.apply(&changes).unwrap();
        assert_eq!(timeline.rows[0].id, row, "in front");
        let clips = &timeline.rows[0].clips;
        let at: Vec<_> = clips.iter().map(|c| (c.start, c.end())).collect();
        assert_eq!(at, [(30, 60), (60, 120), (180, 210)]);
        assert_eq!(timeline.captions(row)[1], line(2.0, 4.0, "two"));

        // Another line fits between, no longer than the gap.
        let (more, _) = saying(&timeline, row, 150, "between").unwrap();
        let with = timeline.apply(&[more]).unwrap();
        assert_eq!(
            (with.rows[0].clips[2].start, with.rows[0].clips[2].end()),
            (150, 180)
        );
        // Where one is said it follows that one, past a gap too short to be read in.
        let start = |timeline: &Timeline, at| saying(timeline, row, at, "next").unwrap().1.start;
        assert_eq!(start(&timeline, 61), 120);
        assert_eq!(start(&timeline, 175), 210);
        assert_eq!(start(&with, 160), 210);
        // The style is the row's.
        let Source::Text(words) = &clips[0].source else {
            panic!("words");
        };
        assert_eq!(
            Timeline::style_of(&timeline.rows[0], words),
            &Style::captions()
        );
    }

    #[test]
    fn captions_are_clear_of_a_phones_own_words() {
        let said = [Caption {
            from: 0.0,
            to: 1.0,
            text: "one".into(),
        }];
        let timeline = Timeline::default();
        let (changes, row) = captioning(&timeline, &said);
        let mut timeline = timeline.apply(&changes).unwrap();
        let (more, by_hand) = saying(&timeline, row, 60, "put higher").unwrap();
        timeline = timeline.apply(&[more]).unwrap();
        let mut higher = by_hand;
        higher.set(Knob::Y, 0.5);
        let put = Change::Put { row, clip: higher };
        timeline = timeline.apply(&[put]).unwrap();
        let heights = |timeline: &Timeline| {
            let clips = timeline.clips().map(|c| c.knob(Knob::Y, c.start));
            clips.collect::<Vec<_>>()
        };
        assert_eq!(heights(&timeline), [-0.76, 0.5]);
        let upright = timeline.apply(&framing(&timeline, (1080, 1920))).unwrap();
        assert_eq!(upright.frame, (1080, 1920));
        assert_eq!(heights(&upright), [-0.16, 0.5]);
        let square = timeline.apply(&framing(&timeline, (720, 720))).unwrap();
        assert_eq!(heights(&square), [-0.76, 0.5]);
        // Back again is as it was.
        let back = upright.apply(&framing(&upright, timeline.frame)).unwrap();
        assert_eq!(back, timeline);
    }

    #[test]
    fn a_look_leaves_the_size_and_the_side() {
        let looks = Look::ready();
        let mut names: Vec<_> = looks.iter().map(|look| &look.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), looks.len(), "each has a name of its own");
        let was = Style {
            align: Align::Right,
            size: 41,
            ..Style::default()
        };
        for look in looks {
            let on = look.on(&was);
            assert_eq!((on.align, on.size), (Align::Right, 41));
            let (align, size) = (look.style.align, look.style.size);
            assert_eq!(Style { size, align, ..on }, look.style);
        }
    }

    #[test]
    fn a_style_is_saved_as_a_person_would_write_it() {
        for Look { style, .. } in Look::ready() {
            let text = serde_json::to_string(style).unwrap();
            assert!(text.contains("\"ink\":\"#"), "{text}");
            assert_eq!(serde_json::from_str::<Style>(&text).unwrap(), *style);
        }
        assert!(Ink::try_from("#12".to_owned()).is_err());
    }
}
