// SPDX-License-Identifier: AGPL-3.0-or-later

//! The words of a timeline as pictures: letters in their ink with a line round them, a shadow under
//! those and a panel behind, cut to their own size.
//!
//! The letters are drawn by [`super::text`], in color and on nothing, so what they cover is the
//! picture's own alpha and an emoji keeps its colors. The line round them is every point within
//! its width of what they cover, which is rounder than a stroke and never crosses itself. A shadow
//! is as dark as a point is near them, so it is even all round and costs no blur. A panel goes
//! round all of the lines or round each ([`panel`]), and a word may be lit by a box of its own. A
//! picture is as tall as its lines are set, whichever letters are in them, so words of one style
//! stand on one line from caption to caption. Words a patch is made of are in the middle of a
//! picture as large as the timeline's frame, whatever they say.
//!
//! **Words shown larger are drawn larger.** Every length of a style is a share of the size its
//! letters are drawn at, the line round them and the panel, and a line is broken where it was.

mod panel;

use super::text::{self, Inks, Place, Spec, Words};
use crate::nodes::{Frame, Pixels};
use crate::timeline::words::{Align, Ink, Style, Weight};
use panel::Band;
use std::ops::Range;

/// Everything a picture of words depends on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Lettering {
    pub text: String,
    pub style: Style,
    /// The timeline's frame: a line is broken where it would be wider than nine tenths of it, and
    /// sizes are against its shorter side.
    pub frame: (u32, u32),
    /// The picture is all of that frame, with the words in the middle of it.
    pub whole: bool,
    /// The word that is lit, counted between spaces.
    pub lit: Option<usize>,
    /// How tall the letters are drawn, in pixels.
    pub size: u32,
}

/// Room round what is drawn, so nothing at the edge of a letter is cut.
const MARGIN: u32 = 2;

/// The most times larger than the style says that words are drawn.
const LARGER: f64 = 4.0;

/// The widest and the tallest that words drawn larger are, in pixels, with what is round them:
/// every GPU here has a texture of 8192.
const LONGEST: f64 = 8000.0;

/// How far under what casts it a shadow is, against how far it reaches.
const DROP: f32 = 0.2;

/// How far a panel is past the words, beside them and over them, against their size.
const PANEL: (f32, f32) = (0.4, 0.18);

/// How far the box of a lit word is past it at its sides, against its size: less than the gap
/// between two words. It is as tall as the line, which is about as far over a capital.
const BOX: f32 = 0.18;

/// How round the corners of a panel and of a box are, against the size of the words.
const ROUND: f32 = 0.22;

/// The most pixels of the sheet they are drawn on.
const SHEET: f64 = (24 << 20) as f64;

/// How many times its letters' size a sheet begins at.
const LINES: u32 = 5;

impl Lettering {
    /// Words at the size their style says, in a frame of `frame`.
    pub fn new(text: String, style: Style, frame: (u32, u32)) -> Self {
        let mut this = Self {
            text,
            style,
            frame,
            whole: false,
            lit: None,
            size: 0,
        };
        this.size = this.said();
        this
    }

    /// They drawn for a clip that shows them this many times as large, and how many pixels of
    /// the picture are one of the frame's where they are as large as the style says. Never fewer
    /// than one, and not for more than [`LARGER`] or what is far wider or taller than a frame.
    pub fn larger(self, times: f64) -> (Self, f32) {
        let said = f64::from(self.said());
        let wide = f64::from(self.broken_at(self.said()));
        // No letter is much wider than it is tall, and a line is no taller than one and a half.
        let lines = self.text.lines().map(|line| {
            let long = line.chars().count() as f64 * said;
            (long / wide).ceil().max(1.0)
        });
        let tall = lines.sum::<f64>().max(1.0) * said * 1.5;
        let sheet = wide * said * f64::from(LINES);
        let (beside, over) = Self::around(&self.style);
        let round = |share: f32| 2.0 * f64::from(share) * said;
        let most = [
            LARGER,
            LONGEST / (wide + round(beside)),
            LONGEST / (tall + round(over)),
            (SHEET / sheet).sqrt(),
        ];
        let times = most.into_iter().fold(times, f64::min).max(1.0);
        let size = (said * times).round() as u32;
        (Self { size, ..self }, times as f32)
    }

    /// How tall the letters are as the style says it, in pixels of this frame.
    fn said(&self) -> u32 {
        (self.px(f64::from(self.style.size)).round() as u32).max(1)
    }

    /// How far what is round words in this style goes past them, beside them and over them,
    /// against their size.
    pub fn around(style: &Style) -> (f32, f32) {
        let share = |length: Option<(u32, Ink)>| length.map_or(0.0, |(n, _)| n as f32 / 100.0);
        let round = share(style.outline) + share(style.shadow) * (1.0 + DROP);
        let panel = style.ground.map_or((0.0, 0.0), |_| PANEL);
        let boxed = if style.boxed { BOX } else { 0.0 };
        (panel.0.max(round).max(boxed), panel.1.max(round))
    }

    /// Where a line is broken, with letters this tall.
    fn broken_at(&self, size: u32) -> u32 {
        let wide = self.frame.0 * 9 / 10;
        (f64::from(wide) * f64::from(size) / f64::from(self.said())).round() as u32
    }

    /// Start drawing it, on a thread of its own. The picture is premultiplied.
    pub fn render(&self) -> Words {
        let this = self.clone();
        Words::drawing(move || {
            let words = this.draw()?;
            Ok(if this.whole {
                middled(&words, this.frame)
            } else {
                words
            })
        })
    }

    /// A length of the style in pixels of this frame.
    fn px(&self, length: f64) -> f64 {
        length * f64::from(self.frame.0.min(self.frame.1)) / 1080.0
    }

    /// What the letters by themselves are drawn from.
    fn spec(&self) -> Spec {
        let style = &self.style;
        let size = self.size;
        let rgb = |ink: Ink| [ink.0[0], ink.0[1], ink.0[2]];
        // A word in a box is lit as well, in the color it has anyway: where it is is wanted.
        let lit = style
            .lit
            .map(|ink| if style.boxed { style.ink } else { ink });
        Spec {
            text: if style.capitals {
                self.text.to_uppercase()
            } else {
                self.text.clone()
            },
            family: style.font.clone(),
            weight: match style.weight {
                Weight::Light => "Light",
                Weight::Normal => "Normal",
                Weight::Bold => "Bold",
                Weight::Heavy => "Heavy",
            },
            size,
            align: match style.align {
                Align::Left => "left",
                Align::Center => "center",
                Align::Right => "right",
            },
            baseline: "top",
            width: self.broken_at(size),
            height: size * LINES,
            fit: false,
            ink: Some(Inks {
                words: rgb(style.ink),
                lit: self.lit.zip(lit).map(|(word, ink)| (word, rgb(ink))),
            }),
        }
    }

    /// Draw it, bare, for a thread that has nothing else to do meanwhile.
    pub fn draw(&self) -> Result<Frame, String> {
        let style = &self.style;
        let size = self.size;
        let text::Sheet {
            frame: sheet,
            letters: set,
        } = text::sheet(&self.spec(), size)?;
        let lines = text::lines(set.iter());
        let lit = text::lines(set.iter().filter(|letter| Some(letter.word) == self.lit));
        let bytes = sheet.bytes().ok_or("text: no picture")?;
        let Some([left, right, top, bottom]) = covered(bytes, sheet.width) else {
            return Ok(Frame::solid(1, 1, [0; 4]));
        };
        // As tall as the lines are set, and over that where a letter is.
        let last = lines.last().map_or(bottom, |[_, rows]| rows.end);
        let (top, bottom) = (top.min(size), bottom.max(last));

        let share = |hundredths: u32| size as f32 * hundredths as f32 / 100.0;
        let outline = style.outline.map(|(wide, ink)| (share(wide), ink));
        let shadow = style.shadow.map(|(far, ink)| (share(far), ink));
        let line = outline.map_or(0.0, |(wide, _)| wide);
        // What some of the letters stand on: its color, how far it is past them, and where they
        // are.
        let past = |share: f32| (size as f32 * share).max(line) as u32;
        let inked = |[columns, rows]: &Place| {
            let columns = inked(bytes, sheet.width, columns, rows)?;
            Some([columns, rows.clone()])
        };
        let mut grounds: Vec<(Ink, (u32, u32), Vec<Place>)> = Vec::new();
        if let Some(ink) = style.ground {
            let there = if style.hugs {
                let across = |[_, rows]: &Place| inked(&[0..sheet.width, rows.clone()]);
                lines.iter().filter_map(across).collect()
            } else {
                vec![[left..right, top..bottom]]
            };
            grounds.push((ink, (past(PANEL.0), past(PANEL.1)), there));
        }
        // With no word lit too, so the picture is as large whichever is.
        if let Some(ink) = style.lit.filter(|_| style.boxed) {
            grounds.push((ink, (past(BOX), 0), lit.iter().filter_map(inked).collect()));
        }
        // No nearer the edge than what is round the letters, and as far from it as those are.
        let round = shadow.map_or(line, |(far, _)| line + far * (1.0 + DROP));
        let round = round.ceil() as u32 + MARGIN;
        let (beside, over) = (grounds.iter()).fold((round, round), |most, (_, past, _)| {
            (most.0.max(past.0), most.1.max(past.1))
        });
        let (wide, high) = (right - left + 2 * beside, bottom - top + 2 * over);
        // A box is over the shadow of the letters in it, and a panel under all of them.
        let panels = usize::from(style.ground.is_some());
        let behind: Vec<(Ink, Vec<f32>)> = grounds
            .into_iter()
            .map(|(ink, past, there)| {
                let ends = |at: Range<u32>, first: u32, room: u32, past: u32| {
                    let from = room as f32 - first as f32;
                    [
                        at.start as f32 + from - past as f32,
                        at.end as f32 + from + past as f32,
                    ]
                };
                let bands = there.into_iter().map(|[columns, rows]| Band {
                    sides: ends(columns, left, beside, past.0),
                    rows: ends(rows, top, over, past.1),
                });
                let bands: Vec<_> = bands.collect();
                (
                    ink,
                    panel::joined(&bands, size as f32 * ROUND, (wide, high)),
                )
            })
            .collect();

        // The letters on the picture's own square, straight.
        let mut letters = vec![[0u8; 4]; (wide * high) as usize];
        for y in top..bottom {
            for x in left..right {
                let at = (y * sheet.width + x) as usize * 4;
                let into = (y - top + over) * wide + (x - left + beside);
                letters[into as usize].copy_from_slice(&bytes[at..at + 4]);
            }
        }
        let away = (outline.is_some() || shadow.is_some()).then(|| {
            let covers: Vec<f32> = letters.iter().map(|l| f32::from(l[3]) / 255.0).collect();
            distance(&covers, wide as usize)
        });
        let faint = f32::from(style.ink.0[3]) / 255.0;
        let mut out = Vec::with_capacity(letters.len() * 4);
        for (i, letter) in letters.iter().enumerate() {
            let mut under = [0f32; 4];
            for (ink, covers) in &behind[..panels] {
                under = over_all(ink.0, covers[i], under);
            }
            if let (Some((far, ink)), Some(away)) = (shadow, &away) {
                let above = i.checked_sub((far * DROP) as usize * wide as usize);
                let from = above.map_or(FAR, |above| away[above]) - line;
                let near = 1.0 - (from / far).clamp(0.0, 1.0);
                under = over_all(ink.0, near * near * (3.0 - 2.0 * near), under);
            }
            for (ink, covers) in &behind[panels..] {
                under = over_all(ink.0, covers[i], under);
            }
            if let (Some((width, ink)), Some(away)) = (outline, &away) {
                under = over_all(ink.0, (width + 0.5 - away[i]).clamp(0.0, 1.0), under);
            }
            let [r, g, b, covers] = *letter;
            under = over_all([r, g, b, 255], f32::from(covers) / 255.0 * faint, under);
            out.extend(under.map(|c| (c * 255.0).round() as u8));
        }
        Ok(Frame {
            width: wide,
            height: high,
            pixels: Pixels::Bytes(out),
        })
    }
}

/// The columns and the rows of a picture this wide that anything is in: the first of each and the
/// one past the last. `None` where it is all clear.
fn covered(bytes: &[u8], wide: u32) -> Option<[u32; 4]> {
    let rows = bytes.chunks_exact(wide as usize * 4).zip(0u32..);
    let lit = rows.filter_map(|(row, y)| {
        let texels = row.as_chunks::<4>().0;
        let first = texels.iter().position(|t| t[3] > 0)?;
        let last = texels.iter().rposition(|t| t[3] > 0)?;
        Some([first as u32, last as u32 + 1, y, y + 1])
    });
    lit.reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1]), a[2], b[3]])
}

/// The columns of a part of a picture this wide that anything is in, `None` where it is all clear.
fn inked(bytes: &[u8], wide: u32, columns: &Range<u32>, rows: &Range<u32>) -> Option<Range<u32>> {
    let row = |y: u32| {
        let at = |x: u32| (y * wide + x) as usize * 4;
        let texels = bytes[at(columns.start)..at(columns.end)].as_chunks::<4>().0;
        let first = texels.iter().position(|t| t[3] > 0)?;
        let last = texels.iter().rposition(|t| t[3] > 0)?;
        Some(columns.start + first as u32..columns.start + last as u32 + 1)
    };
    let rows = rows.clone().filter_map(row);
    rows.reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
}

/// `words` in the middle of a picture this large, on nothing. An odd side in an even one, and an
/// even one in an odd, is a pixel nearer the left and the bottom, where a timeline puts words that
/// are shown bare.
fn middled(words: &Frame, (wide, high): (u32, u32)) -> Frame {
    let mut out = Frame::solid(wide, high, [0; 4]);
    let (Pixels::Bytes(into), Some(from)) = (&mut out.pixels, words.bytes()) else {
        return out;
    };
    let spare = |whole: u32, part: u32| i64::from(whole) - i64::from(part);
    let left = spare(wide, words.width).div_euclid(2);
    let below = spare(high, words.height).div_euclid(2);
    let top = spare(high, words.height) - below;
    // What of a side of the words is on the picture.
    let on = |at: i64, part: u32, whole: u32| {
        let ends = [-at, i64::from(whole) - at].map(|end| end.clamp(0, i64::from(part)));
        ends[0] as usize..ends[1] as usize
    };
    let columns = on(left, words.width, wide);
    for y in on(top, words.height, high) {
        let start = y * words.width as usize;
        let row = &from[(start + columns.start) * 4..(start + columns.end) * 4];
        let y = (top + y as i64) as usize * wide as usize;
        let at = (y + (left + columns.start as i64) as usize) * 4;
        into[at..at + row.len()].copy_from_slice(row);
    }
    out
}

/// A straight color over a premultiplied one, as much of it as it covers.
fn over_all(color: [u8; 4], covers: f32, under: [f32; 4]) -> [f32; 4] {
    let [r, g, b, a] = color.map(|c| f32::from(c) / 255.0);
    let covers = covers * a;
    let over = [r * covers, g * covers, b * covers, covers];
    std::array::from_fn(|i| over[i] + under[i] * (1.0 - covers))
}

/// How far every pixel is from what is covered, in pixels: exact between pixels that are wholly
/// covered, and from the edge itself where a pixel is partly.
fn distance(covers: &[f32], wide: usize) -> Vec<f32> {
    let high = covers.len() / wide;
    // Squared, a pixel's own first: none inside, what is left of it at an edge, and no end outside.
    let mut grid: Vec<f32> = covers
        .iter()
        .map(|&c| {
            if c <= 0.0 {
                FAR
            } else {
                (0.5 - c).max(0.0).powi(2)
            }
        })
        .collect();
    let longest = wide.max(high);
    let mut line = vec![0.0; longest];
    let mut hull = Hull::new(longest);
    for x in 0..wide {
        for y in 0..high {
            line[y] = grid[y * wide + x];
        }
        hull.lower(&line[..high], |y, d| grid[y * wide + x] = d);
    }
    for row in grid.chunks_exact_mut(wide) {
        line[..wide].copy_from_slice(row);
        hull.lower(&line[..wide], |x, d| row[x] = d);
    }
    for d in &mut grid {
        *d = d.sqrt();
    }
    grid
}

/// Farther than any picture is wide, squared.
const FAR: f32 = 1e12;

/// The lowest of the parabolas standing on each point of a line, which is the squared distance
/// along it (Felzenszwalb and Huttenlocher).
struct Hull {
    /// Where each parabola that is lowest somewhere stands.
    stands: Vec<usize>,
    /// Where each begins to be the lowest.
    from: Vec<f32>,
}

impl Hull {
    fn new(longest: usize) -> Self {
        Self {
            stands: Vec::with_capacity(longest),
            from: Vec::with_capacity(longest),
        }
    }

    fn lower(&mut self, line: &[f32], mut out: impl FnMut(usize, f32)) {
        self.stands.clear();
        self.from.clear();
        for (q, &height) in line.iter().enumerate() {
            if height >= FAR {
                continue;
            }
            let crossing = |p: usize| {
                let (q, p_) = (q as f32, p as f32);
                ((height + q * q) - (line[p] + p_ * p_)) / (2.0 * (q - p_))
            };
            let mut from = f32::NEG_INFINITY;
            while let Some(&last) = self.stands.last() {
                from = crossing(last);
                if self.from.last().is_some_and(|&begins| from > begins) {
                    break;
                }
                self.stands.pop();
                self.from.pop();
                from = f32::NEG_INFINITY;
            }
            self.stands.push(q);
            self.from.push(from);
        }
        let mut k = 0;
        for x in 0..line.len() {
            if self.stands.is_empty() {
                out(x, FAR);
                continue;
            }
            while self
                .from
                .get(k + 1)
                .is_some_and(|&begins| begins < x as f32)
            {
                k += 1;
            }
            let p = self.stands[k];
            let away = x as f32 - p as f32;
            out(x, away * away + line[p]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn drawn(lettering: &Lettering) -> Frame {
        let mut words = lettering.render();
        let by = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(drawn) = words.poll() {
                return std::sync::Arc::into_inner(drawn.expect("drawn")).expect("one holder");
            }
            assert!(Instant::now() < by, "nothing was drawn");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn lettering(text: &str, style: Style) -> Lettering {
        Lettering::new(text.into(), style, (1920, 1080))
    }

    /// "ace" as it is on a frame of this size.
    fn ace_on(frame: (u32, u32)) -> Frame {
        drawn(&Lettering::new("ace".into(), Style::plain(), frame))
    }

    /// How many texels of a picture are close to this color.
    fn count(frame: &Frame, color: [u8; 4]) -> usize {
        let texels = frame.bytes().expect("bytes").as_chunks::<4>().0;
        texels
            .iter()
            .filter(|t| t.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 6))
            .count()
    }

    #[test]
    fn a_picture_is_as_tall_as_its_lines_are_set() {
        let of = |text: &str| drawn(&lettering(text, Style::plain()));
        let (low, tall, two) = (of("ace"), of("Ågjy"), of("ace\nace"));
        assert_eq!(low.height, tall.height, "whichever letters are in it");
        let line = low.height - 2 * MARGIN;
        assert!((96..170).contains(&line), "{line}");
        assert!((two.height - 2 * MARGIN).abs_diff(line * 2) <= 2);
        assert!(count(&low, [255; 4]) > 500);
        assert!(count(&low, [0; 4]) > 500, "nothing behind them");
    }

    /// Hold that the whole frame has every texel of the words with their top left one here, and
    /// nothing anywhere else.
    fn on_the_whole(words: &Frame, whole: &Frame, (left, top): (i64, i64)) {
        let read = |frame: &Frame, x: i64, y: i64| {
            let at = (y as usize * frame.width as usize + x as usize) * 4;
            <[u8; 4]>::try_from(&frame.bytes().expect("bytes")[at..at + 4]).expect("a texel")
        };
        let size = |f: &Frame| (i64::from(f.width), i64::from(f.height));
        let ((w, h), (wide, high)) = (size(words), size(whole));
        for (y, x) in (0..high).flat_map(|y| (0..wide).map(move |x| (y, x))) {
            let (from_x, from_y) = (x - left, y - top);
            let there = (0..w).contains(&from_x) && (0..h).contains(&from_y);
            let want = if there {
                read(words, from_x, from_y)
            } else {
                [0; 4]
            };
            assert_eq!(read(whole, x, y), want, "{x} {y}");
        }
    }

    #[test]
    fn words_on_the_whole_frame_are_in_the_middle_of_it() {
        for frame in [(320, 180), (321, 181)] {
            let bare = Lettering::new("Ågjy".into(), Style::plain(), frame);
            let words = drawn(&bare);
            assert!(words.width < frame.0 && words.height < frame.1);
            let whole = drawn(&Lettering {
                whole: true,
                ..bare
            });
            assert_eq!((whole.width, whole.height), frame);
            let spare = (frame.0 - words.width, frame.1 - words.height);
            let at = (spare.0 / 2, spare.1 - spare.1 / 2);
            on_the_whole(&words, &whole, (at.0.into(), at.1.into()));
        }
    }

    #[test]
    fn words_larger_than_the_frame_are_cut_at_its_edges() {
        let mut words = Frame::solid(7, 5, [0; 4]);
        let Pixels::Bytes(texels) = &mut words.pixels else {
            panic!("bytes");
        };
        for (i, byte) in (0u8..).zip(texels) {
            *byte = i;
        }
        on_the_whole(&words, &middled(&words, (4, 2)), (-2, -1));
        on_the_whole(&words, &middled(&words, (3, 9)), (-2, 2));
    }

    /// Letters of another script are from another font, whose lines may be taller. They have as
    /// much room under them in their picture as over them, on one line as on three.
    #[test]
    fn words_of_any_script_are_in_the_middle_of_their_lines() {
        for text in ["待って", "待って\n待って\n待って", "최고의 순간"] {
            let frame = drawn(&lettering(text, Style::plain()));
            let bytes = frame.bytes().expect("bytes");
            let [_, _, top, bottom] = covered(bytes, frame.width).expect("letters");
            let under = frame.height - bottom;
            assert!(
                top.abs_diff(under) < 96 / 6,
                "{text}: {top} over, {under} under"
            );
        }
    }

    #[test]
    fn a_vertical_video_sets_its_words_as_large_as_a_wide_one() {
        let (wide, vertical) = (ace_on((1920, 1080)), ace_on((1080, 1920)));
        assert_eq!((wide.width, wide.height), (vertical.width, vertical.height));
        let half = ace_on((960, 540));
        assert!(half.height.abs_diff(wide.height / 2) <= 3);
    }

    #[test]
    fn words_drawn_larger_are_the_same_words() {
        let style = |times: u32| Style {
            size: 40 * times,
            outline: Some((10, Ink([255, 0, 0, 255]))),
            ground: Some(Ink([0, 0, 0, 128])),
            ..Style::plain()
        };
        let (small, fine) = lettering("Gorse Hill", style(1)).larger(3.0);
        assert_eq!((small.size, fine), (120, 3.0));
        // Down to the last texel, in the style set three times as large.
        let (a, b) = (drawn(&small), drawn(&lettering("Gorse Hill", style(3))));
        assert_eq!((a.width, a.height), (b.width, b.height));
        let same = a.bytes() == b.bytes();
        assert!(same, "to the last byte");

        let text = "These are a great many words for one line of a video to hold at this size";
        let once = lettering(text, Style::plain());
        let (twice, _) = once.clone().larger(2.0);
        let (a, b) = (drawn(&once), drawn(&twice));
        let off = |a: u32, b: u32| (f64::from(b) / f64::from(a) - 2.0).abs();
        assert!(off(a.width, b.width) < 0.05, "broken where it was");
        assert!(off(a.height, b.height) < 0.1);
    }

    #[test]
    fn words_are_drawn_no_larger_than_is_of_use() {
        let words = lettering("Gorse", Style::plain());
        let of = |words: &Lettering, times| {
            let (larger, fine) = words.clone().larger(times);
            (larger.size, fine)
        };
        assert_eq!(of(&words, 0.0), (96, 1.0));
        assert_eq!(of(&words, 0.5), (96, 1.0), "never smaller");
        assert_eq!(of(&words, 1.25), (120, 1.25));
        assert_eq!(of(&words, 20.0), (384, 4.0));
        // Not wider or taller than a picture may be, whatever is said.
        let large = |frame, size, text: &str| {
            let style = Style {
                size,
                ..Style::plain()
            };
            Lettering::new(text.into(), style, frame)
        };
        for (frame, size, text) in [
            ((3840, 2160), 96, "Gorse".to_owned()),
            ((1920, 1080), 800, "Gorse".to_owned()),
            ((1080, 1920), 60, "Gorse Hill ".repeat(60)),
            ((1920, 1080), 60, "Gorse\n".repeat(40)),
        ] {
            let words = large(frame, size, &text);
            let (_, fine) = words.clone().larger(20.0);
            assert!((1.0..4.0).contains(&fine), "{frame:?} {size}: {fine}");
            let sheet = f64::from(words.broken_at(words.size)) * f64::from(fine);
            assert!(sheet < LONGEST + 1.0, "{frame:?} {size}: {sheet}");
        }
    }

    #[test]
    fn long_words_break_within_nine_tenths_of_the_frame() {
        let text = "These are a great many words for one line of a video to hold at this size";
        let frame = drawn(&lettering(text, Style::plain()));
        assert!(frame.width <= 1920 * 9 / 10 + 2 * MARGIN, "{}", frame.width);
        assert!(frame.width > 1000);
        assert!(frame.height > 200, "on several lines: {}", frame.height);
    }

    #[test]
    fn a_line_goes_round_the_letters_and_a_panel_behind_them() {
        let red = Ink([255, 0, 0, 255]);
        let plain = drawn(&lettering("ill", Style::plain()));
        let lined = drawn(&lettering(
            "ill",
            Style {
                // A hundredth of 96 is just under a pixel.
                outline: Some((8, red)),
                ..Style::plain()
            },
        ));
        assert_eq!(lined.width, plain.width + 16);
        assert!(count(&lined, red.0) > 1500, "{}", count(&lined, red.0));
        let (a, b) = (count(&lined, [255; 4]), count(&plain, [255; 4]));
        assert!(a.abs_diff(b) <= b / 20, "the letters are as they were");

        let half = drawn(&lettering(
            "ill",
            Style {
                ground: Some(Ink([255, 0, 0, 128])),
                ..Style::plain()
            },
        ));
        // Premultiplied, and round at the corners.
        assert!(count(&half, [128, 0, 0, 128]) > 5000);
        assert_eq!(half.bytes().expect("bytes")[..4], [0; 4]);
    }

    /// A shadow is under the letters, a fifth of its reach lower than they are, and fades away
    /// before the picture ends. What it falls from is the line round them, where there is one.
    #[test]
    fn a_shadow_is_soft_and_a_little_lower() {
        let red = Ink([255, 0, 0, 255]);
        // Its `I` has an edge that is straight up and one that is level.
        let plain = Style {
            font: "Red Hat Display".into(),
            size: 100,
            ..Style::plain()
        };
        let style = |outline| Style {
            outline,
            shadow: Some((30, red)),
            ..plain.clone()
        };
        let bare = drawn(&lettering("I", plain.clone()));
        let cast = drawn(&lettering("I", style(None)));
        // 30 past the letter and 6 down.
        assert_eq!((cast.width - bare.width) / 2, 36);
        assert_eq!(cast.height - bare.height, 72);
        let alpha = |f: &Frame, x: u32, y: u32| {
            f.bytes().expect("bytes")[(y * f.width + x) as usize * 4 + 3]
        };
        let [left, right, top, bottom] = covered(bare.bytes().unwrap(), bare.width).unwrap();
        let (left, right) = (left + 36, right + 36);
        let (top, bottom) = (top + 36, bottom + 36);
        let (x, y) = (u32::midpoint(left, right), u32::midpoint(top, bottom));
        // Half of it is halfway out, and it goes only down.
        let beside: Vec<u8> = (0..30).map(|far| alpha(&cast, left - 1 - far, y)).collect();
        assert!(beside.is_sorted_by(|a, b| a >= b), "{beside:?}");
        assert!(beside[0] > 240 && beside[29] < 4, "{beside:?}");
        assert!(beside[14].abs_diff(128) < 12, "{beside:?}");
        let other = alpha(&cast, right + 14, y);
        assert!(other.abs_diff(beside[14]) < 4, "the same on both sides");
        // 12 more of it under the letter than over it.
        let level = |from: u32, step: i64| {
            let at = |far: i64| (i64::from(from) + far * step) as u32;
            (0..45)
                .position(|far| alpha(&cast, x, at(far)) < 128)
                .unwrap()
        };
        let (over, under) = (level(top - 1, -1), level(bottom, 1));
        assert_eq!(under - over, 12, "{over} over, {under} under");
        let edge =
            (0..cast.width).map(|x| alpha(&cast, x, 0).max(alpha(&cast, x, cast.height - 1)));
        assert_eq!(edge.max(), Some(0), "none of it is cut");

        let lined = drawn(&lettering("I", style(Some((10, Ink([0, 0, 255, 255]))))));
        assert_eq!(lined.width, cast.width + 20);
        let past = alpha(&lined, left + 10 - 11 - 14, y + 10);
        assert!(past.abs_diff(beside[14]) < 4);
    }

    #[test]
    fn a_panel_is_as_large_with_a_shadow_as_without() {
        let green = [0, 255, 0, 255];
        let plain = Style {
            size: 100,
            ground: Some(Ink(green)),
            ..Style::plain()
        };
        let cast = Style {
            shadow: Some((60, Ink([255, 0, 0, 255]))),
            ..plain.clone()
        };
        let (with, without) = (drawn(&lettering("l", cast)), drawn(&lettering("l", plain)));
        assert!(with.width > without.width && with.height > without.height);
        // How far from the middle of the picture it begins.
        let begins = |f: &Frame| {
            let texels = f.bytes().expect("bytes").as_chunks::<4>().0;
            let row = &texels[(f.height / 2 * f.width) as usize..];
            let from = row.iter().position(|t| t[3] == 255).expect("a panel");
            f.width / 2 - from as u32
        };
        assert_eq!(begins(&with), begins(&without));
    }

    #[test]
    fn one_word_is_lit_and_nothing_moves() {
        let yellow = Ink([255, 214, 0, 255]);
        let style = Style {
            lit: Some(yellow),
            ..Style::plain()
        };
        let words = lettering("one two  three", style);
        let of = |lit| {
            drawn(&Lettering {
                lit,
                ..words.clone()
            })
        };
        let (none, two, three) = (of(None), of(Some(1)), of(Some(2)));
        assert_eq!((none.width, none.height), (two.width, two.height));
        assert_eq!((none.width, none.height), (three.width, three.height));
        assert_eq!(count(&none, yellow.0), 0);
        assert!(count(&two, yellow.0) > 300);
        assert!(count(&three, yellow.0) > count(&two, yellow.0));
        let alpha = |f: &Frame| -> Vec<u8> {
            let texels = f.bytes().expect("bytes").as_chunks::<4>().0;
            texels.iter().map(|t| t[3]).collect()
        };
        assert_eq!(alpha(&none), alpha(&two), "the same letters");
    }

    /// A panel that goes round every line is as wide as each. It is one piece, no darker where the
    /// parts of two lines are over one another, and in a picture as large as a whole one's.
    #[test]
    fn a_panel_goes_round_every_line() {
        let red = [128, 0, 0, 128];
        let style = |hugs| Style {
            ground: Some(Ink([255, 0, 0, 128])),
            hugs,
            ..Style::plain()
        };
        let of = |hugs| drawn(&lettering("ill\na much longer line", style(hugs)));
        let (whole, each) = (of(false), of(true));
        assert_eq!((whole.width, whole.height), (each.width, each.height));
        let bytes = |f: &Frame| f.bytes().expect("bytes").as_chunks::<4>().0.to_vec();
        let (all, texels) = (bytes(&whole), bytes(&each));
        let wide = each.width as usize;
        // Halfway down the first line, then the second, from the left edge to the letters.
        let begins = |row: usize| {
            let row = &texels[row * wide..][..wide];
            row.iter().position(|t| t[3] > 0).expect("a panel")
        };
        let high = each.height as usize;
        assert_eq!(all[high / 4 * wide], red, "a whole one begins at the edge");
        assert!(begins(high / 4) > wide / 4);
        assert_eq!(begins(high * 3 / 4), 0);
        // Between the lines, in the middle, there are no letters.
        let over: Vec<_> = (high * 2 / 5..high * 3 / 5)
            .map(|y| texels[y * wide + wide / 2])
            .collect();
        assert!(over.contains(&red));
        let dark = texels.iter().filter(|t| t[1] == 0).map(|t| t[3]).max();
        assert_eq!(dark, Some(128), "nowhere twice");

        // A blank line has no panel, and what is off the end of a sheet is not looked for.
        let apart = drawn(&lettering("ill\n\n\nill", style(true)));
        assert_eq!(count(&apart, red) % 2, 0);
        let middle =
            bytes(&apart)[(apart.height / 2 * apart.width) as usize..][..wide / 4].to_vec();
        assert!(middle.iter().all(|t| *t == [0; 4]));
        let long = drawn(&lettering(&"ill\n".repeat(200), style(true)));
        assert!(long.height > 12_000, "{}", long.height);

        let one = |hugs| drawn(&lettering("one line", style(hugs)));
        assert_eq!(
            bytes(&one(true)),
            bytes(&one(false)),
            "one line is one line"
        );
    }

    /// The box of a word is behind it on its own line, as tall whatever its letters are, and
    /// nothing else changes from word to word.
    #[test]
    fn a_word_is_lit_by_a_box() {
        let blue = [0, 0, 255, 255];
        let style = Style {
            size: 100,
            lit: Some(Ink(blue)),
            boxed: true,
            ..Style::plain()
        };
        let words = lettering("ace Ågj\nmmm", style);
        let of = |lit| {
            drawn(&Lettering {
                lit,
                ..words.clone()
            })
        };
        let none = of(None);
        assert_eq!(count(&none, blue), 0);
        // Where the box is: its first and last column, its first and last row.
        let boxed = |word: usize| {
            let frame = of(Some(word));
            assert_eq!((frame.width, frame.height), (none.width, none.height));
            let texels = frame.bytes().expect("bytes").as_chunks::<4>().0;
            let blue = |t: &[u8; 4]| if t[0] < 6 && t[2] > 249 { *t } else { [0; 4] };
            let only: Vec<[u8; 4]> = texels.iter().map(blue).collect();
            assert!(count(&frame, [255; 4]) > count(&none, [255; 4]) * 9 / 10);
            covered(only.as_flattened(), frame.width).expect("a box")
        };
        let [ace, tall, below] = [0, 1, 2].map(boxed);
        assert_eq!(ace[2..], tall[2..], "on one line, as tall");
        // Each is 18 wider than its letters on both sides, which leaves the next word alone.
        assert!(ace[1] < tall[0] + 18, "{ace:?} {tall:?}");
        assert!((100..170).contains(&(ace[3] - ace[2])));
        assert_eq!(below[2], ace[3], "a line lower");
        let letters = drawn(&lettering(
            "mmm",
            Style {
                size: 100,
                ..Style::plain()
            },
        ));
        assert_eq!(below[1] - below[0], letters.width - 2 * MARGIN + 36);
    }

    #[test]
    fn capitals_are_what_is_typed_in_capitals() {
        let style = |capitals| Style {
            capitals,
            ..Style::plain()
        };
        let (made, typed) = (
            drawn(&lettering("Straße, ça va", style(true))),
            drawn(&lettering("STRASSE, ÇA VA", style(false))),
        );
        let same = made.bytes() == typed.bytes();
        assert!(same, "to the last byte");
    }

    /// Emoji are of every color, and what is behind words is where it is without them.
    #[test]
    fn an_emoji_moves_nothing_that_is_behind_words() {
        let ground = Ink([10, 20, 200, 255]);
        let style = Style {
            size: 60,
            hugs: true,
            ground: Some(ground),
            ..Style::plain()
        };
        // Which columns of the row in the middle of a line have the panel.
        let panel = |text: &str, line: f64| {
            let frame = drawn(&lettering(text, style.clone()));
            let texels = frame.bytes().expect("bytes").as_chunks::<4>().0;
            let row = (f64::from(frame.height) * line) as usize * frame.width as usize;
            let row = &texels[row..row + frame.width as usize];
            let is = |t: &[u8; 4]| *t == ground.0;
            let [first, last] = [row.iter().position(is), row.iter().rposition(is)];
            (
                first.expect("a panel"),
                last.expect("a panel") + 1,
                row.len(),
            )
        };
        for text in ["wide 🎉🥦 line\nshort", "wide line ❤️🔥\nshort"] {
            let (first, last, wide) = panel(text, 0.25);
            assert_eq!((first, last), (0, wide), "{text}");
            let (first, last, wide) = panel(text, 0.75);
            assert!(first > wide / 5 && last < wide - wide / 5, "{text}");
        }
    }

    #[test]
    fn nothing_said_is_a_picture_of_nothing() {
        let frame = drawn(&lettering("  \n ", Style::plain()));
        assert_eq!((frame.width, frame.height), (1, 1));
        assert_eq!(count(&frame, [0; 4]), 1);
    }

    #[test]
    fn a_distance_is_to_the_nearest_of_what_is_covered() {
        let wide = 23;
        let mut covers = vec![0.0; wide * 17];
        for at in [40usize, 200, 203, 377] {
            covers[at] = 1.0;
        }
        let away = distance(&covers, wide);
        for (i, d) in away.iter().enumerate() {
            let nearest = [40usize, 200, 203, 377]
                .iter()
                .map(|at| {
                    let (dx, dy) = (
                        (i % wide).abs_diff(at % wide) as f32,
                        (i / wide).abs_diff(at / wide) as f32,
                    );
                    dx.hypot(dy)
                })
                .fold(f32::INFINITY, f32::min);
            assert!((d - nearest).abs() < 1e-3, "{i}: {d} for {nearest}");
        }
    }
}
