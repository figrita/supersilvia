// SPDX-License-Identifier: AGPL-3.0-or-later

//! Words into a picture, through the same GStreamer that already decodes the clips.
//!
//! `nodes/` may take no graphical dependency and a font rasterizer is one, so the letters are
//! drawn by the **pango** plugin that is in the box for subtitles: `textoverlay` composites a
//! string onto a frame of the size the node asked for, with a font description, a horizontal
//! and a vertical alignment. That is the whole of the drawing, and no font crate is taken on
//! to get it.
//!
//! **It is `textoverlay` rather than `textrender`.** The two are one plugin and one
//! rasterizer; what differs is the canvas. `textrender` sizes its output to the text it was
//! given, which would make the Size control a resolution rather than a size — a word would
//! fill the frame whatever it said. `textoverlay` draws into a frame of a stated size, which
//! is silvia's own canvas with `fillText` on it, so Size, Align and Baseline mean there what
//! they mean there.
//!
//! **One frame per string.** The pipeline carries `num-buffers=1`: it renders once and is taken
//! down. The whole of its life is a worker thread's, because building a pipeline and stopping
//! one each take milliseconds a tick does not have.
//! Nothing republishes while nothing changes — the node holds the `Arc` and hands the same one
//! out every tick, which the renderer skips having seen it — and a keystroke builds a new
//! pipeline rather than a new shader.
//!
//! **The words are literal.** `textoverlay` hands its `text` to pango as markup and has no
//! property that says otherwise, so the string is escaped on its way in.
//!
//! **Fit draws, looks and draws again.** `textoverlay` says how large the words came out once
//! they are drawn, so words set to fit are drawn at the size that was asked for and, where that
//! is too large for the frame, at smaller ones closing in on the largest that is not. Words that
//! fit as they are cost the one drawing.
//!
//! The picture is white on black, which is silvia's: only the coverage is used, and the two
//! colors are the patch's, mixed over it in WGSL.

use super::{Delivery, faces, propose_video_meta, sink_chain};
use crate::nodes::{Frame, Pixels};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation as _;

/// Everything a rendering depends on. A tick builds one and compares it with the last, so a
/// frame is drawn when something changed and never otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub text: String,
    /// A font family as the machine's font list names it. A face that is not installed falls
    /// back, which is what a browser did for silvia.
    pub family: String,
    /// The pango weight keyword: `Light`, `Normal`, `Bold` or `Heavy`.
    pub weight: &'static str,
    /// Pixels, not points — the size is a size on this canvas, as silvia's `64px` is.
    pub size: u32,
    /// `left`, `center` or `right`.
    pub align: &'static str,
    /// `top`, `center` or `bottom`, which is `textoverlay`'s spelling of silvia's baseline.
    pub baseline: &'static str,
    pub width: u32,
    pub height: u32,
    /// Draw smaller than `size` where the words would not all be in the frame at it.
    pub fit: bool,
    /// The words in colors of their own, on nothing. White on black where there is none.
    pub ink: Option<Inks>,
}

/// What words are drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inks {
    pub words: [u8; 3],
    /// One of them in another color, counted between spaces.
    pub lit: Option<(usize, [u8; 3])>,
}

impl Spec {
    /// The pango font description the size, the family and the weight come to.
    ///
    /// The comma ends the family. Without it pango reads a family's last word as a style
    /// where it is one — `Times New Roman` as `Times New` in roman, `DIN Condensed` as `DIN`
    /// condensed — and draws the fallback.
    fn font_desc(&self) -> String {
        format!("{}, {} {}px", self.family, self.weight, self.size)
    }
}

/// The words as markup, one of them in this ink.
fn marked(text: &str, lit: usize, [r, g, b]: [u8; 3]) -> String {
    let mut out = String::new();
    let mut word = 0;
    for piece in text.split_inclusive(char::is_whitespace) {
        let said = piece.trim_end();
        if said.is_empty() {
            out.push_str(&literal(piece));
            continue;
        }
        let gap = &piece[said.len()..];
        if word == lit {
            let _ = write!(
                out,
                "<span foreground=\"#{r:02x}{g:02x}{b:02x}\">{}</span>",
                literal(said)
            );
        } else {
            out.push_str(&literal(said));
        }
        out.push_str(&literal(gap));
        word += 1;
    }
    out
}

/// A person's words as pango markup that draws exactly them. A nul, which would end the string
/// early, is dropped.
fn literal(text: &str) -> gst::glib::GString {
    gst::glib::markup_escape_text(&text.replace('\0', ""))
}

/// How long a pipeline may go without a picture before it is given up on. The first one on a
/// machine may wait for fontconfig to read every font there is.
const LIMIT: Duration = Duration::from_secs(60);

/// One string being drawn, on a thread of its own.
pub struct Words {
    drawn: mpsc::Receiver<Result<Arc<Frame>, String>>,
}

impl Words {
    /// Start drawing a string. Returns at once; [`Words::poll`] says when it has been.
    pub fn render(spec: &Spec) -> Self {
        let spec = spec.clone();
        Self::drawing(move || {
            if spec.fit {
                fitted(&spec)
            } else {
                as_set(&spec)
            }
        })
    }

    /// Draw on a thread of its own.
    pub(super) fn drawing(
        draw: impl FnOnce() -> Result<Frame, String> + std::marker::Send + 'static,
    ) -> Self {
        let (tx, drawn) = mpsc::channel();
        // A thread that cannot be made drops the sender, which `poll` reads as a failure.
        let _ = std::thread::Builder::new()
            .name("text".to_string())
            .spawn(move || {
                // The node may be gone by then, and a send to nobody is not an error.
                let _ = tx.send(draw().map(Arc::new));
            });
        Self { drawn }
    }

    /// The frame once it has been drawn, or why there will be none. `None` until one or the
    /// other, and never waits. Said once.
    pub fn poll(&mut self) -> Option<Result<Arc<Frame>, String>> {
        match self.drawn.try_recv() {
            Ok(landed) => Some(landed),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("text: the drawing stopped".to_string()))
            }
        }
    }
}

/// The tallest sheet words are drawn on.
const TALLEST: u32 = 16_384;

/// The words of `spec` at its size, cut off where they are taller than the frame.
///
/// `textoverlay` places words taller than what it draws on outside of it, at every alignment but
/// the top, and nothing of them is seen. Those are drawn on a taller sheet, three times over until
/// they are all on it, and the frame is the part of the sheet that `baseline` keeps.
///
/// It centers words without the space their first line has over its letters, so they stand that
/// much too high, and higher the shorter the letters. The top alignment has that space in it, so
/// the words are drawn there at the same time to read it, and the frame is taken that much higher.
fn as_set(spec: &Spec) -> Result<Frame, String> {
    let at_top = match spec.baseline {
        "center" => Some(Pipeline::play(
            &Spec {
                baseline: "top",
                ..spec.clone()
            },
            (PADDING, PADDING),
        )?),
        _ => None,
    };
    let mut sheet = spec.clone();
    let frame = loop {
        let pipeline = Pipeline::play(&sheet, (PADDING, PADDING))?;
        let frame = pipeline.frame()?;
        let over = pipeline.extent().1 + PADDING >= sheet.height;
        if !over || spec.baseline == "top" || sheet.height * 3 > TALLEST {
            break frame;
        }
        sheet.height *= 3;
    };
    let over_letters = match at_top {
        Some(at_top) => {
            rows_lit(&at_top.frame()?).map_or(0, |(first, _)| first.saturating_sub(PADDING))
        }
        None => 0,
    };
    let above = match spec.baseline {
        "top" => 0,
        "bottom" => sheet.height - spec.height,
        _ => (sheet.height - spec.height) / 2,
    };
    if above == over_letters && sheet.height == spec.height {
        return Ok(frame);
    }
    let row = spec.width as usize * 4;
    let bytes = frame.bytes().ok_or("text: no picture")?;
    let mut cut = Frame::solid(spec.width, spec.height, [0, 0, 0, 255]);
    if let Pixels::Bytes(into) = &mut cut.pixels {
        let from = above.saturating_sub(over_letters) as usize;
        let down = over_letters.saturating_sub(above) as usize;
        for (line, into) in bytes
            .chunks_exact(row)
            .skip(from)
            .zip(into.chunks_exact_mut(row).skip(down))
        {
            into.copy_from_slice(line);
        }
    }
    Ok(cut)
}

/// `textoverlay`'s own padding, from the frame's edge to the words.
const PADDING: u32 = 25;

/// The room kept clear on every side of words set to fit: `textoverlay`'s own padding, so words
/// that fit already stand where they would have, and a sixth of a frame too small for that.
fn margin(length: u32) -> u32 {
    PADDING.min(length / 6)
}

/// The words of `spec` at its size, or at the largest under it that keeps them all in the frame.
/// A line may break between words and never inside one.
///
/// Words inside the margins as `textoverlay` places them are left there. Others are drawn at the
/// top of a sheet as wide as the room and taller, and laid into the room by their own ink:
/// the space a font keeps over and under its letters would cut words that fill the frame.
fn fitted(spec: &Spec) -> Result<Frame, String> {
    let (left, top) = (margin(spec.width), margin(spec.height));
    let room = (spec.width - 2 * left, spec.height - 2 * top);
    let as_placed = as_set(spec)?;
    let inside = |(from, to): (u32, u32)| from >= top && to <= top + room.1;
    if rows_lit(&as_placed).is_none_or(inside) && columns_inside(&as_placed, left) {
        return Ok(as_placed);
    }
    let words = largest(spec.size, room, |size| {
        let pipeline = Pipeline::play(
            &Spec {
                size,
                width: room.0,
                height: room.1 * 3,
                baseline: "top",
                ..spec.clone()
            },
            (0, 0),
        )?;
        let frame = pipeline.frame()?;
        Ok((frame, pipeline.extent()))
    })?;
    let mut whole = Frame::solid(spec.width, spec.height, [0, 0, 0, 255]);
    let (Some((from, to)), Some(sheet)) = (rows_lit(&words), words.bytes()) else {
        return Ok(whole);
    };
    let tall = (to - from).min(room.1);
    let down = match spec.baseline {
        "top" => 0,
        "bottom" => room.1 - tall,
        _ => (room.1 - tall) / 2,
    };
    if let Pixels::Bytes(bytes) = &mut whole.pixels {
        let row = |width: u32| width as usize * 4;
        for (line, into) in sheet
            .chunks_exact(row(room.0))
            .skip(from as usize)
            .take(tall as usize)
            .zip(
                bytes
                    .chunks_exact_mut(row(spec.width))
                    .skip((top + down) as usize),
            )
        {
            into[row(left)..row(left) + line.len()].copy_from_slice(line);
        }
    }
    Ok(whole)
}

/// The first row of a frame with anything in it and the one after the last. `None` where there is
/// nothing.
fn rows_lit(frame: &Frame) -> Option<(u32, u32)> {
    let mut lit = frame
        .bytes()?
        .chunks_exact(frame.width as usize * 4)
        .zip(0..)
        .filter(|(row, _)| row.as_chunks::<4>().0.iter().any(|pixel| pixel[0] > 0))
        .map(|(_, y)| y);
    let first = lit.next()?;
    Some((first, lit.last().unwrap_or(first) + 1))
}

/// Whether nothing in a frame is within `margin` of its left or right edge.
fn columns_inside(frame: &Frame, margin: u32) -> bool {
    let margin = margin as usize;
    frame.bytes().is_some_and(|bytes| {
        bytes.chunks_exact(frame.width as usize * 4).all(|row| {
            let row = row.as_chunks::<4>().0;
            let edges = row[..margin].iter().chain(&row[row.len() - margin..]);
            edges.into_iter().all(|pixel| pixel[0] == 0)
        })
    })
}

/// What `draw` makes at the largest size up to `size` whose extent is within `room`, or at the
/// smallest there is where none is. It stops within a twentieth of the largest.
///
/// The sizes are halved between, and quicker by a width: that is the longest word's or typed
/// line's, which goes as the size does.
fn largest<T>(
    size: u32,
    room: (u32, u32),
    mut draw: impl FnMut(u32) -> Result<(T, (u32, u32)), String>,
) -> Result<T, String> {
    let (mut fits, mut over, mut best) = (0, size + 1, None);
    let mut next = size;
    loop {
        let (drawn, (width, height)) = draw(next)?;
        let mut guess = u32::MAX;
        if width <= room.0 && height <= room.1 {
            (fits, best) = (next, Some(drawn));
        } else if next == 1 {
            return Ok(drawn);
        } else {
            over = next;
            if width > room.0 {
                guess = (f64::from(next) * f64::from(room.0) / f64::from(width)) as u32;
            }
        }
        if let Some(best) = best.take_if(|_| over - fits <= 1.max(fits / 20)) {
            return Ok(best);
        }
        // A width's guess only where it is under the half: a word's width is not the whole of
        // what is wrong with words that are too tall as well.
        next = guess
            .min(u32::midpoint(fits, over))
            .clamp(fits + 1, over - 1);
    }
}

/// Words on a sheet tall enough for all of them, and where they are set on it.
pub(super) struct Sheet {
    pub frame: Frame,
    /// Every letter of them that has a place of its own, in the order they are read. Two that are
    /// drawn as one shape are there as one of them.
    pub letters: Vec<Letter>,
}

/// One letter of some words: what a reader takes for one, with its accents.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Letter {
    /// Which of the words it is in, counted between spaces.
    pub word: usize,
    /// The space over and under it with it: a font's own height, whichever letter it is, and the
    /// tallest one's of its line where there are several.
    pub place: Place,
}

/// The columns and the rows of a part of a sheet.
pub(super) type Place = [Range<u32>; 2];

/// Where each line is that these letters are on.
pub(super) fn lines<'a>(letters: impl Iterator<Item = &'a Letter>) -> Vec<Place> {
    let mut lines: Vec<Place> = Vec::new();
    for Letter {
        place: [columns, rows],
        ..
    } in letters
    {
        match lines.last_mut() {
            Some([across, down]) if down.contains(&u32::midpoint(rows.start, rows.end)) => {
                *across = across.start.min(columns.start)..across.end.max(columns.end);
                *down = down.start.min(rows.start)..down.end.max(rows.end);
            }
            _ => lines.push([columns.clone(), rows.clone()]),
        }
    }
    lines
}

/// The words of `spec` on a sheet, `down` from its top.
///
/// `textoverlay` says where the lowest letter ends and no more. So where each letter is is drawn
/// too, beside the words: the same words unseen, each letter on a ground of its own color as pango
/// sets one, which moves none of them. That is cut where the highest letter begins and where the
/// lowest ends, so it has a line more over the words and one under them.
///
/// An emoji is in its own colors there as here, so nothing is read where one is.
pub(super) fn sheet(spec: &Spec, down: u32) -> Result<Sheet, String> {
    let mut sheet = Spec {
        baseline: "top",
        ..spec.clone()
    };
    let letters = letters(&spec.text);
    let grounds = on_grounds(&spec.text, &letters);
    loop {
        let pipeline = Pipeline::play(&sheet, (0, down))?;
        let taller = Spec {
            height: sheet.height + 2 * spec.size,
            ..sheet.clone()
        };
        let set = Pipeline::start(&taller, &grounds, (0, down))?;
        let frame = pipeline.frame()?;
        if pipeline.extent().1 + 2 * down < sheet.height || sheet.height * 3 > TALLEST {
            let set = set.frame()?;
            let bytes = set.bytes().ok_or("text: no picture")?;
            let texels = bytes.as_chunks::<4>().0;
            let wide = set.width as usize;
            // The words stand as much lower there as the mark over them ends lower than theirs do.
            let is_mark = |t: &[u8; 4]| ground_of(*t) == Some(MARK);
            let first = texels.iter().position(is_mark).unwrap_or(0);
            let below = texels[first..].iter().step_by(wide);
            let end = first / wide + below.take_while(|t| is_mark(t)).count();
            let over = (end as u32).saturating_sub(down);
            let texels = &texels[(over as usize * wide).min(texels.len())..];
            let places = places(texels, &emoji(&frame, spec.ink), wide);
            let of = |(n, (word, _)): (usize, &(usize, Range<usize>))| {
                let place = places.get(n)?.clone()?;
                Some(Letter { word: *word, place })
            };
            return Ok(Sheet {
                letters: letters.iter().enumerate().filter_map(of).collect(),
                frame,
            });
        }
        sheet.height *= 3;
    }
}

/// The letters of a text, each with the word it is in and where in the text it is.
fn letters(text: &str) -> Vec<(usize, Range<usize>)> {
    let words = text.split_whitespace().enumerate();
    let of = words.flat_map(|(n, word)| {
        let from = word.as_ptr() as usize - text.as_ptr() as usize;
        let letters = word.grapheme_indices(true);
        letters.map(move |(at, letter)| (n, from + at..from + at + letter.len()))
    });
    of.collect()
}

/// How many letters are told apart. The rest are one with the last of them.
const LETTERS: usize = 4095;

/// The ground of the line over the words.
const MARK: usize = LETTERS;

/// The ground a letter is found by. Each color has sixteen steps, so it is known whatever the
/// drawing rounds.
fn ground(letter: usize) -> [u8; 3] {
    [letter, letter / 16, letter / 256].map(|n| (n % 16 * 16 + 8) as u8)
}

/// Which letter has this ground.
fn ground_of([r, g, b, a]: [u8; 4]) -> Option<usize> {
    let known = a == 255 && [r, g, b].iter().all(|c| (6..=10).contains(&(c % 16)));
    let [r, g, b] = [r, g, b].map(|c| usize::from(c / 16));
    known.then_some(r + g * 16 + b * 256)
}

/// A text as markup, unseen and with each of its `letters` on its ground, under a line of a mark
/// and over one of nothing.
fn on_grounds(text: &str, letters: &[(usize, Range<usize>)]) -> String {
    let span = |out: &mut String, n: usize, said: &str| {
        let [r, g, b] = ground(n);
        let said = literal(said);
        let _ = write!(
            out,
            "<span background=\"#{r:02x}{g:02x}{b:02x}\">{said}</span>"
        );
    };
    let (mut out, mut at) = ("<span fgalpha=\"1\">".to_owned(), 0);
    span(&mut out, MARK, ".");
    out.push('\n');
    for (n, (_, letter)) in letters.iter().enumerate() {
        out.push_str(&literal(&text[at..letter.start]));
        span(&mut out, n.min(LETTERS - 1), &text[letter.clone()]);
        at = letter.end;
    }
    out.push_str(&literal(&text[at..]));
    out.push_str("\n.</span>");
    out
}

/// Which pixels of these words are in no color they are drawn in, nearly clear ones aside: an
/// emoji's.
fn emoji(words: &Frame, inks: Option<Inks>) -> Vec<bool> {
    let inks = inks.map(|inks| [inks.words, inks.lit.map_or(inks.words, |(_, ink)| ink)]);
    let inks = inks.unwrap_or([[255; 3]; 2]);
    let texels = words.bytes().unwrap_or_default().as_chunks::<4>().0;
    let is = |[r, g, b, a]: &[u8; 4]| {
        // What is nearly clear has its color no better than this.
        let near = 255 / u32::from((*a).max(1)) + 2;
        let differs = |ink: &[u8; 3]| {
            let mut off = [r, g, b].into_iter().zip(ink);
            off.any(|(c, ink)| u32::from(c.abs_diff(*ink)) > near)
        };
        *a > 0 && inks.iter().all(differs)
    };
    texels.iter().map(is).collect()
}

/// Where each letter's ground is on a sheet this wide, but for what the pixels that are `hidden`
/// have over it.
fn places(texels: &[[u8; 4]], hidden: &[bool], wide: usize) -> Vec<Option<Place>> {
    let mut places: Vec<Option<Place>> = Vec::new();
    for (i, (texel, hidden)) in texels.iter().zip(hidden).enumerate() {
        let Some(letter) = ground_of(*texel).filter(|n| !hidden && *n != MARK) else {
            continue;
        };
        let (x, y) = ((i % wide) as u32, (i / wide) as u32);
        if places.len() <= letter {
            places.resize(letter + 1, None);
        }
        let [columns, rows] = places[letter].get_or_insert([x..x + 1, y..y + 1]);
        *columns = columns.start.min(x)..columns.end.max(x + 1);
        rows.end = y + 1;
    }
    places
}

/// The pipeline that draws one string, stopped when dropped.
struct Pipeline {
    running: gst::Pipeline,
    sink: gst_app::AppSink,
    words: gst::Element,
}

impl Pipeline {
    /// Start drawing `spec`, its words `padding` in from the edges they are against, across and
    /// down.
    fn play(spec: &Spec, padding: (u32, u32)) -> Result<Self, String> {
        let markup = match spec.ink.and_then(|ink| ink.lit) {
            Some((word, ink)) => marked(&spec.text, word, ink),
            None => literal(&spec.text).into(),
        };
        Self::start(spec, &markup, padding)
    }

    /// Start drawing this markup in place of the words of `spec`.
    fn start(spec: &Spec, markup: &str, padding: (u32, u32)) -> Result<Self, String> {
        faces::add();
        gst::init().map_err(|e| format!("gstreamer: {e}"))?;

        // A black frame of the asked-for size, the string composited onto it, and the sink
        // chain every other source here ends in. The string itself is set as a property
        // rather than spliced into this, because a newline and a quotation mark are both
        // things a person types and neither survives `parse::launch`.
        let description = format!(
            "videotestsrc {} num-buffers=1 \
             ! video/x-raw,format=RGBA,width={},height={},framerate=1/1 \
             ! textoverlay name=words ! {}",
            if spec.ink.is_some() {
                "pattern=solid-color foreground-color=0"
            } else {
                "pattern=black"
            },
            spec.width,
            spec.height,
            sink_chain(Delivery::Rgba).ok_or("no sink chain")?,
        );
        let pipeline = gst::parse::launch(&description)
            .map_err(|e| format!("{description}: {e}"))?
            .downcast::<gst::Pipeline>()
            .map_err(|_| "not a pipeline".to_string())?;

        let words = pipeline.by_name("words").ok_or("no textoverlay")?;
        words.set_property("text", markup);
        words.set_property("font-desc", spec.font_desc());
        // The size is in the font description and must stay there: `auto-resize` would scale
        // it by the frame's own height against a 640x480 reference, so the same Size would
        // mean a different picture at each Texture Size.
        words.set_property("auto-resize", false);
        // silvia draws the glyphs and nothing else. An outline and a shadow are both ink in
        // the mask, so both would end up mixed as if they were letters.
        words.set_property("draw-outline", false);
        words.set_property("draw-shadow", false);
        words.set_property("shaded-background", false);
        // White where only the coverage is read, and the colors are the patch's.
        let [r, g, b] = spec.ink.map_or([255; 3], |ink| ink.words);
        words.set_property("color", u32::from_be_bytes([255, r, g, b]));
        words.set_property_from_str("halignment", spec.align);
        // silvia's one Align governs both where the block sits and how its lines sit against
        // each other, because a canvas `textAlign` does both.
        words.set_property_from_str("line-alignment", spec.align);
        words.set_property_from_str("valignment", spec.baseline);
        words.set_property("xpad", padding.0 as i32);
        words.set_property("ypad", padding.1 as i32);
        if spec.fit {
            // A word too long for a line is a size too large, rather than one to break.
            words.set_property_from_str("wrap-mode", "word");
        }

        let sink = pipeline
            .by_name("sink")
            .ok_or("no appsink")?
            .downcast::<gst_app::AppSink>()
            .map_err(|_| "sink is not an appsink".to_string())?;
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .propose_allocation(propose_video_meta)
                .build(),
        );

        let playing = Self {
            running: pipeline,
            sink,
            words,
        };
        playing
            .running
            .set_state(gst::State::Playing)
            .map_err(|e| format!("{description}: {e}"))?;
        Ok(playing)
    }

    /// How wide and how tall the words came out, once their frame is drawn.
    fn extent(&self) -> (u32, u32) {
        (
            self.words.property("text-width"),
            self.words.property("text-height"),
        )
    }

    /// Wait for the one frame, or for why there is none.
    fn frame(&self) -> Result<Frame, String> {
        let deadline = Instant::now() + LIMIT;
        while Instant::now() < deadline {
            let pulled = self.sink.try_pull_sample(gst::ClockTime::from_mseconds(50));
            if let Some(sample) = pulled {
                return super::clip::frame_from(&sample, Delivery::Rgba);
            }
            if let Some(bus) = self.running.bus()
                && let Some(msg) = bus.pop_filtered(&[gst::MessageType::Error])
                && let gst::MessageView::Error(e) = msg.view()
            {
                return Err(format!("text: {}", e.error()));
            }
            if self.sink.is_eos() {
                break;
            }
        }
        Err("text: nothing was drawn".to_string())
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.running.set_state(gst::State::Null);
    }
}

/// The families this machine can draw, as a Font menu: the ones that come with the app first,
/// then pango's three generic names, then every other installed family by its first name, in order.
///
/// Asked of the machine — fontconfig on Linux, AppKit's font collection on macOS — once and
/// kept, leaked, for the life of the process: the menu is `'static` like every other
/// option's, and a font installed while the app runs appears on the next launch. One of the app's
/// own is there where the machine says it has it. A face's other names (`Cantarell Light`,
/// `CaskaydiaMono NFM`) are left off: the Weight row asks for the light or bold of a family,
/// and pango resolves the rest.
///
/// Empty where the machine cannot be asked, and the menu then falls back to the node's
/// declared choices.
pub fn families() -> &'static [(&'static str, &'static str)] {
    static FAMILIES: std::sync::OnceLock<Vec<(&'static str, &'static str)>> =
        std::sync::OnceLock::new();
    FAMILIES.get_or_init(|| {
        faces::add();
        let Some(installed) = crate::platform::fonts::installed() else {
            return Vec::new();
        };
        let (ours, others): (Vec<_>, Vec<_>) = (installed.into_iter())
            .map(|f| &*Box::leak(f.into_boxed_str()))
            .partition(|f| faces::FAMILIES.contains(f));
        let ours = (faces::FAMILIES.into_iter()).filter(|f| ours.contains(f));
        ours.chain(["Sans", "Serif", "Monospace"])
            .chain(others)
            .map(|f| (f, f))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The menu leads with the faces that come with the app, then the generic names, which draw on
    /// any machine, and lists each family once.
    #[test]
    fn the_font_menu_is_the_machines_families() {
        let menu = families();
        assert!(
            menu.len() > 3,
            "this machine lists no families of its own: {menu:?}"
        );
        let names: Vec<&str> = menu.iter().map(|(f, _)| *f).collect();
        let ours = names.iter().take_while(|f| faces::FAMILIES.contains(f));
        let ours = ours.count();
        // On Windows they are there where somebody has installed them.
        if !cfg!(target_os = "windows") {
            assert_eq!(names[..ours], faces::FAMILIES);
        }
        assert_eq!(names[ours..ours + 3], ["Sans", "Serif", "Monospace"]);
        let mut seen = std::collections::HashSet::new();
        assert!(
            menu.iter().all(|(f, _)| seen.insert(*f)),
            "a family listed twice"
        );
    }

    fn spec(text: &str) -> Spec {
        Spec {
            text: text.to_string(),
            family: "Sans".to_string(),
            weight: "Bold",
            size: 64,
            align: "center",
            baseline: "center",
            width: 320,
            height: 180,
            fit: false,
            ink: None,
        }
    }

    /// **Every letter has its place, whatever is beside it**: an emoji is in colors of its own over
    /// the ground it is found by, green and red and white among them.
    #[test]
    fn every_letter_has_its_place_beside_emoji() {
        let white = Inks {
            words: [255; 3],
            lit: None,
        };
        let spec = Spec {
            size: 40,
            ink: Some(white),
            ..spec("So 🎉 i\n❤️👻🥦 ok")
        };
        let letters = sheet(&spec, spec.size).expect("drawn").letters;
        let words: Vec<_> = letters.iter().map(|l| l.word).collect();
        assert_eq!(words, [0, 0, 1, 2, 3, 3, 3, 4, 4]);
        for line in [&letters[..4], &letters[4..]] {
            let mut last = 0;
            for Letter { place, .. } in line {
                let [columns, rows] = place;
                assert_eq!(*rows, line[0].place[1], "as tall as its line");
                assert!((last..last + 40).contains(&columns.start) || last == 0);
                last = columns.end;
            }
        }
        let [first, second] = &lines(letters.iter())[..] else {
            panic!("two lines");
        };
        assert!(first[1].end <= second[1].start);
        assert_eq!(first[0], letters[0].place[0].start..letters[3].place[0].end);
    }

    #[test]
    fn a_letter_is_what_a_reader_takes_for_one() {
        let of = |text: &str| -> Vec<(usize, String)> {
            let letters = letters(text).into_iter();
            letters.map(|(word, at)| (word, text[at].into())).collect()
        };
        let is = |n: usize, letter: &str| (n, letter.to_owned());
        assert_eq!(
            of("To\n be"),
            [is(0, "T"), is(0, "o"), is(1, "b"), is(1, "e")]
        );
        let odd = [is(0, "e\u{301}"), is(0, "👨‍👩‍👧"), is(0, "🇫🇮")];
        assert_eq!(of("e\u{301}👨‍👩‍👧🇫🇮"), odd);
        for n in [0, 1, 40, 255, 4000, LETTERS - 1, MARK] {
            let [r, g, b] = ground(n);
            assert_eq!(ground_of([r + 2, g - 2, b, 255]), Some(n));
        }
    }

    /// A string is drawn as white ink on black, in a frame of the size that was asked for.
    #[test]
    fn a_string_is_drawn_as_ink_on_black() {
        let mut words = Words::render(&spec("HI"));
        let frame = drawn(&mut words);
        assert_eq!((frame.width, frame.height), (320, 180));
        let bytes = frame.bytes().expect("bytes were asked for");
        let ink = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 200)
            .count();
        assert!(ink > 100, "two capitals are more ink than {ink} pixels");
        assert!(
            ink < 320 * 180 / 2,
            "and less than half the frame: {ink} pixels"
        );
    }

    /// A family on the menu is the face that draws: a monospace family sets the words
    /// differently from a name no machine has, which pango answers with its fallback.
    #[test]
    fn a_family_on_the_menu_draws_as_itself() {
        const MONOSPACE: [&str; 3] = ["Menlo", "DejaVu Sans Mono", "Liberation Mono"];
        let Some(&(family, _)) = families().iter().find(|(f, _)| MONOSPACE.contains(f)) else {
            eprintln!("none of {MONOSPACE:?} is on this machine's menu; skipping");
            return;
        };
        let draw = |family: &str| {
            let spec = Spec {
                family: family.to_string(),
                weight: "Normal",
                ..spec("Wil Wil")
            };
            drawn(&mut Words::render(&spec))
                .bytes()
                .expect("bytes were asked for")
                .to_vec()
        };
        let listed = draw(family);
        let fallback = draw("No Such Family Anywhere");
        assert_ne!(listed, fallback, "{family} drew as the fallback does");
    }

    /// The app's own faces are there, in every weight they come in, whatever is installed: one that
    /// is not would be drawn in the machine's, as the others that are not.
    #[test]
    fn the_faces_that_come_with_it_are_drawn() {
        if cfg!(target_os = "windows") {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let mut draw = |family: &str, weight| {
            let spec = Spec {
                family: family.to_string(),
                weight,
                ..spec("Wagon")
            };
            let frame = drawn(&mut Words::render(&spec));
            let new = seen.insert(frame.bytes().expect("bytes were asked for").to_vec());
            assert!(new, "{family} {weight} is as one before it");
        };
        for weight in ["Light", "Normal", "Bold", "Heavy"] {
            draw("Red Hat Display", weight);
        }
        draw("Noto Sans Condensed Black", "Heavy");
        draw("Noto Serif", "Normal");
        draw("Noto Serif", "Bold");
        draw("Hack", "Normal");
    }

    /// The frame a rendering produces, within ten seconds.
    fn drawn(words: &mut Words) -> Arc<Frame> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Some(landed) = words.poll() {
                return landed.expect("a picture");
            }
            assert!(std::time::Instant::now() < deadline, "nothing was drawn");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The share of a frame that is lit, and how many lines of words are in it: the runs of rows
    /// with something in them, those cut by the edge of the margin among them.
    fn lit(frame: &Frame) -> (f32, usize) {
        let bytes = frame.bytes().expect("bytes were asked for");
        let rows: Vec<usize> = bytes
            .chunks_exact(frame.width as usize * 4)
            .map(|row| row.as_chunks::<4>().0.iter().filter(|p| p[0] > 60).count())
            .collect();
        let lines = std::iter::once(&0)
            .chain(&rows)
            .zip(&rows)
            .filter(|(before, row)| **before == 0 && **row > 0)
            .count();
        let share = rows.iter().sum::<usize>() as f32 / (frame.width * frame.height) as f32;
        (share, lines)
    }

    /// Words too large for the frame are all in it set to fit, inside its margins, in letters
    /// still large enough to fill a good part of it.
    #[test]
    fn words_set_to_fit_are_all_in_the_frame() {
        for text in [
            "A Very Long Title That Goes On And On, Featuring Somebody Else Entirely",
            "Donaudampfschifffahrtsgesellschaft",
            "one\ntwo\nthree\nfour\nfive",
        ] {
            for align in ["left", "center", "right"] {
                let large = Spec {
                    size: 72,
                    align,
                    ..spec(text)
                };
                let whole = drawn(&mut Words::render(&Spec {
                    fit: true,
                    ..large.clone()
                }));
                assert_eq!((whole.width, whole.height), (320, 180));
                let (ink, lines) = lit(&whole);
                assert!(ink > 0.02, "{align} {text:?} is {ink} ink");
                if text.contains('\n') {
                    assert_eq!(lines, 5, "{align} {text:?}");
                }
                let (large, _) = lit(&drawn(&mut Words::render(&large)));
                assert!(
                    large > ink,
                    "{align} {text:?} was no smaller, {large} to {ink}"
                );
            }
        }
    }

    /// Words taller than the frame are cut off at its edge and stand where Baseline says: the
    /// first line at the top of it, the last at the bottom, the middle one in the middle.
    #[test]
    fn words_taller_than_the_frame_are_cut_off_rather_than_lost() {
        let nine = ["-", "-", "-", "-", "M", "-", "-", "-", "-"];
        let edge = |at: usize| {
            let mut lines = ["-"; 9];
            lines[at] = "M";
            lines.join("\n")
        };
        for (baseline, text) in [
            ("top", edge(0)),
            ("center", nine.join("\n")),
            ("bottom", edge(8)),
        ] {
            for (align, size) in [("left", 60), ("center", 60), ("right", 150)] {
                let frame = drawn(&mut Words::render(&Spec {
                    size,
                    align,
                    baseline,
                    ..spec(&text)
                }));
                assert_eq!((frame.width, frame.height), (320, 180));
                let (ink, _) = lit(&frame);
                // The letter, where a dash alone is well under this.
                assert!(ink > 0.02, "{align} {baseline} {size} is {ink} ink");
            }
        }
    }

    /// Words shrunk to fit stand where Baseline says, by their letters: as far from the top as from
    /// the bottom in the middle, and at the margin at either end.
    #[test]
    fn words_shrunk_to_fit_stand_where_baseline_says() {
        for text in [
            "one\ntwo\nthree\nfour\nfive",
            "And The Whole Street Leaning In To Look",
        ] {
            for baseline in ["top", "center", "bottom"] {
                let (from, to) = rows_lit(&drawn(&mut Words::render(&Spec {
                    size: 150,
                    baseline,
                    fit: true,
                    ..spec(text)
                })))
                .expect("letters");
                let (above, below) = (from, 180 - to);
                assert!(
                    above >= 25 && below >= 25,
                    "{text:?} {baseline}: {above} {below}"
                );
                match baseline {
                    "top" => assert_eq!(above, 25),
                    "bottom" => assert_eq!(below, 25),
                    _ => assert!(above.abs_diff(below) <= 1, "{above} above, {below} below"),
                }
            }
        }
    }

    /// Words in the middle are there by their font's line, a capital as far from the top as from the
    /// bottom, and words that change stay on one line whatever letters they have.
    #[test]
    fn the_middle_is_the_middle_and_changing_words_do_not_bob() {
        let at = |text: &str, size: u32| {
            let frame = drawn(&mut Words::render(&Spec { size, ..spec(text) }));
            rows_lit(&frame).expect("letters")
        };
        for size in [32, 100] {
            let (above, end) = at("H", size);
            let below = 180 - end;
            assert!(
                above.abs_diff(below) <= size / 8,
                "{size}: {above} above, {below} below"
            );
            // Neither has a letter under the line, and only one has a tall one.
            let (low, tall) = (at("nnn", size), at("nHn", size));
            assert!(low.1.abs_diff(tall.1) <= 1, "{size}: {low:?} and {tall:?}");
            assert!(tall.0 < low.0);
        }
    }

    /// Words that fit as they are are the same picture either way.
    #[test]
    fn words_that_fit_already_are_drawn_as_they_were() {
        for (align, baseline) in [("center", "center"), ("left", "top"), ("right", "bottom")] {
            let plain = Spec {
                size: 32,
                align,
                baseline,
                ..spec("short")
            };
            let fitted = Spec {
                fit: true,
                ..plain.clone()
            };
            let [plain, fitted] = [plain, fitted].map(|spec| {
                let frame = drawn(&mut Words::render(&spec));
                frame.bytes().expect("bytes were asked for").to_vec()
            });
            assert!(plain == fitted, "{align} {baseline} moved");
        }
    }

    /// The search ends in few drawings on the largest size that fits, to a twentieth, for words
    /// too wide and for words too tall.
    #[test]
    fn the_largest_size_that_fits_takes_few_drawings() {
        for wide in [true, false] {
            for wanted in [1, 2, 7, 40, 100, 511] {
                let mut drawings = 0;
                let got = largest(512, (1000, 1000), |size| {
                    drawings += 1;
                    let by = f64::from(size) / (f64::from(wanted) + 0.5) * 1000.0;
                    let extent = if wide {
                        (by.ceil() as u32, 10)
                    } else {
                        (10, by.ceil() as u32)
                    };
                    Ok((size, extent))
                })
                .unwrap();
                assert!(got <= wanted, "{got} of {wanted}");
                assert!(wanted - got <= 1.max(got / 20), "{got} of {wanted}");
                assert!(drawings <= 10, "{drawings} drawings for {wanted}");
            }
        }
        let never = largest(64, (10, 10), |size| Ok((size, (11, 11))));
        assert_eq!(never, Ok(1), "nothing fits, and the smallest is drawn");
    }

    /// An empty string is a black frame rather than a failure.
    #[test]
    fn an_empty_string_draws_nothing_and_fails_at_nothing() {
        let mut words = Words::render(&spec(""));
        let frame = drawn(&mut words);
        let bytes = frame.bytes().expect("bytes were asked for");
        assert!(
            bytes.as_chunks::<4>().0.iter().all(|p| p[0] < 16),
            "no ink anywhere"
        );
    }

    /// The size is in pixels of this frame, which is what keeps Size meaning a size, and the
    /// family is closed by a comma, which keeps a last word like `Roman` in its name.
    #[test]
    fn the_font_description_asks_for_pixels() {
        assert_eq!(spec("x").font_desc(), "Sans, Bold 64px");
    }

    /// The words are the author's own characters: pango's markup is escaped, so an ampersand
    /// and an angle bracket draw as themselves, and a tag draws as its letters.
    #[test]
    fn markup_in_the_words_is_drawn_as_typed() {
        let draw = |text: &str| {
            drawn(&mut Words::render(&spec(text)))
                .bytes()
                .expect("bytes were asked for")
                .to_vec()
        };
        let ink = |bytes: &[u8]| {
            let lit = bytes.as_chunks::<4>().0.iter().filter(|p| p[0] > 200);
            lit.count()
        };
        let (and, less) = (draw("A & B"), draw("A < B"));
        assert!(ink(&and) > 100, "A & B drew {} pixels", ink(&and));
        assert!(ink(&less) > 100, "A < B drew {} pixels", ink(&less));
        assert_ne!(and, less);
        assert_ne!(draw("<b>A</b>"), draw("A"), "a tag is letters");
        assert_ne!(draw("&amp;"), draw("&"), "and so is an entity");
        assert_eq!(draw("A\0B"), draw("AB"), "a nul ends nothing");
        assert!(
            ink(&draw("A\u{1}")) > 100,
            "and a control character fails nothing"
        );
    }
}
