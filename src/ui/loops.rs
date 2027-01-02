// SPDX-License-Identifier: AGPL-3.0-or-later

//! Find Loops: what a Tape's sound is, and the stretches of it that go round.
//!
//! An `egui::Window` of one size whatever is found. The chosen loop is the Tape's own Start and End, so
//! there is nothing in it to apply: a click on a row moves them, and the Tape is heard. It draws and
//! returns; `app/loops.rs` acts.

use super::press::{self, Face};
use super::theme::{self, Theme};
use super::wave;
use crate::audio::song::{
    Asked, LENGTHS, Loop, Song, Tempo, bars::METERS, harmony::Root, loops::MOST,
};
use crate::graph::PortType;
use crate::timeline::wave::Wave;
use eframe::egui::{
    self, Align2, Context, FontId, Rect, Sense, Stroke, Ui, WidgetType, Window, pos2, vec2,
};

/// What there is to show so far.
pub enum Shown<'a> {
    /// Nothing yet, and why.
    Waiting(&'a str),
    /// There is no beat in it, or it can't be read.
    Nothing(&'a str),
    Found(Found<'a>),
}

#[derive(Clone, Copy)]
pub struct Found<'a> {
    pub song: &'a Song,
    /// Those of the length that is looked at.
    pub loops: &'a [Loop],
    pub wave: &'a Wave,
    pub samples: &'a [f32],
}

pub struct View<'a> {
    pub file: &'a str,
    pub shown: Shown<'a>,
    pub asked: Asked,
    /// Which of [`LENGTHS`].
    pub length: usize,
    /// The one the Tape plays.
    pub chosen: Option<usize>,
    /// Where in the file the Tape is, 0 to 1.
    pub playhead: Option<f32>,
    /// It is heard by this window or a click on its wave.
    pub is_heard: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoopsAction {
    Ask(Asked),
    Length(usize),
    /// Have the Tape play this one, and hear it.
    Choose(usize),
    /// Hear the Tape, or stop.
    Hear,
    /// Write the chosen one as a file of its own.
    Save(usize),
    Close,
}

const SIZE: [f32; 2] = [700.0, 500.0];
const ROW: f32 = 20.0;
const GAP: f32 = 8.0;
const WHOLE: f32 = 64.0;
const NEAR: f32 = 96.0;
/// The line of chords over the near wave.
const CHORDS: f32 = 16.0;

pub fn show(
    ctx: &Context,
    view: &View<'_>,
    theme: &Theme,
    saved: &crate::preferences::Placements,
) -> Vec<LoopsAction> {
    let mut out = Vec::new();
    let mut open = true;
    let window = Window::new(super::placed::LOOPS)
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .fixed_size(vec2(SIZE[0], SIZE[1]) + ctx.global_style().spacing.window_margin.sum())
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center());
    super::placed::place(ctx, window, super::placed::LOOPS, saved).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(SIZE.into(), Sense::hover());
        let mut left = rect;
        head(ui, take(&mut left, ROW), view, theme);
        asks(ui, take(&mut left, ROW), view, theme, &mut out);
        let (whole, near) = (take(&mut left, WHOLE), take(&mut left, CHORDS + NEAR));
        let found = match &view.shown {
            Shown::Found(found) => *found,
            Shown::Waiting(why) | Shown::Nothing(why) => {
                let both = whole.union(near);
                ui.painter().rect_filled(both, 0.0, theme.well());
                text(
                    ui,
                    both.center(),
                    Align2::CENTER_CENTER,
                    why,
                    theme.text_secondary(),
                );
                return;
            }
        };
        overview(ui, whole, view, found, theme, &mut out);
        closer(ui, near, view, found, theme);
        lengths(ui, take(&mut left, ROW), view, theme, &mut out);
        rows(ui, left, view, found, theme, &mut out);
    });
    if !open {
        out.push(LoopsAction::Close);
    }
    out
}

/// The next `tall` of what is left, and the air under it gone with it.
fn take(left: &mut Rect, tall: f32) -> Rect {
    let it = left.with_max_y(left.min.y + tall);
    left.min.y += tall + GAP;
    it
}

fn text(ui: &Ui, at: egui::Pos2, align: Align2, words: &str, ink: egui::Color32) -> Rect {
    let font = FontId::proportional(theme::font_size(theme::FONT_TINY, 1.0));
    ui.painter().text(at, align, words, font, ink)
}

/// A minute and seconds.
fn clock(seconds: f64) -> String {
    let tenths = (seconds * 10.0).round() as u64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

fn head(ui: &Ui, rect: Rect, view: &View<'_>, theme: &Theme) {
    let ink = theme.text_primary();
    let clip = ui
        .painter()
        .with_clip_rect(rect.with_max_x(rect.center().x - GAP));
    let font = FontId::proportional(theme::font_size(theme::FONT_BASE, 1.0));
    clip.text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        view.file,
        font.clone(),
        ink,
    );
    let Shown::Found(found) = &view.shown else {
        return;
    };
    let song = found.song;
    let mut said = Vec::new();
    said.extend(song.tempo().map(|t| format!("{t:.1} BPM")));
    said.push(format!("{} beats to a bar", song.meter));
    said.extend(song.key.map(Root::key));
    said.push(clock(song.seconds));
    let said = said.join("   ");
    ui.painter()
        .text(rect.right_center(), Align2::RIGHT_CENTER, said, font, ink);
}

/// What a person knows better: three things in a row.
fn asks(ui: &mut Ui, rect: Rect, view: &View<'_>, theme: &Theme, out: &mut Vec<LoopsAction>) {
    let muted = theme.text_secondary();
    let mut x = rect.min.x;
    let label = |ui: &Ui, words: &str, x: &mut f32| {
        let drawn = text(
            ui,
            pos2(*x, rect.center().y),
            Align2::LEFT_CENTER,
            words,
            muted,
        );
        *x = drawn.max.x + GAP;
    };
    let field = |x: f32, wide: f32| Rect::from_min_size(pos2(x, rect.min.y), vec2(wide, ROW));
    let asked = view.asked;

    label(ui, "Tempo", &mut x);
    let (captions, tempos) = (
        ["Half", "As Heard", "Double"],
        [Tempo::Half, Tempo::Heard, Tempo::Double],
    );
    let wide = press::choice_width(ui.ctx(), &captions, 1.0);
    let chosen = tempos.iter().position(|t| *t == asked.tempo).unwrap_or(1);
    if let Some(i) = press::choice(
        ui,
        field(x, wide),
        &captions,
        chosen,
        "loops.tempo",
        theme,
        1.0,
    ) {
        out.push(LoopsAction::Ask(Asked {
            tempo: tempos[i],
            ..asked
        }));
    }
    x += wide + 2.0 * GAP;

    label(ui, "Beats to a Bar", &mut x);
    let captions = ["As Heard", "3", "4", "5", "6", "7"];
    let wide = press::choice_width(ui.ctx(), &captions, 1.0);
    let first = *METERS.start();
    let chosen = asked.meter.map_or(0, |m| m + 1 - first);
    if let Some(i) = press::choice(
        ui,
        field(x, wide),
        &captions,
        chosen,
        "loops.meter",
        theme,
        1.0,
    ) {
        out.push(LoopsAction::Ask(Asked {
            meter: (i > 0).then(|| i - 1 + first),
            one: 0,
            ..asked
        }));
    }
    x += wide + 2.0 * GAP;

    label(ui, "Bar Begins", &mut x);
    let button = field(x, rect.max.x - x);
    let face = Face::Plain;
    let pressed = press::click_response(ui, button, "A Beat Later", "loops.one", theme, 1.0, face);
    if pressed
        .on_hover_text("Where the bars are a beat or two off, press until they are right")
        .clicked()
    {
        out.push(LoopsAction::Ask(Asked {
            one: asked.one + 1,
            ..asked
        }));
    }
}

/// The whole file, with every loop of this length.
fn overview(
    ui: &Ui,
    rect: Rect,
    view: &View<'_>,
    found: Found<'_>,
    theme: &Theme,
    out: &mut Vec<LoopsAction>,
) {
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, theme.well());
    let rate = f64::from(crate::audio::track::RATE);
    let seconds = found.song.seconds.max(1e-9);
    let across = |at: f64| rect.min.x + rect.width() * (at / seconds) as f32;
    let place = |it: &Loop| {
        let (from, to) = (across(it.from as f64 / rate), across(it.to as f64 / rate));
        Rect::from_x_y_ranges(from..=to.max(from + 2.0), rect.y_range())
    };
    for (i, it) in found.loops.iter().enumerate() {
        let fill = if view.chosen == Some(i) {
            theme.bg_active()
        } else {
            theme.bg_interactive()
        };
        painter.rect_filled(place(it), 0.0, fill);
    }
    let ink = theme.port(PortType::SoundNumber);
    let wide = f64::from(rect.width()).max(1.0);
    let of = |point: i64| {
        let at = point as f64 / wide * seconds;
        (found.wave.between(at, at + seconds / wide), ink)
    };
    painter.add(wave::strip(
        rect.shrink2(vec2(0.0, 4.0)),
        0..=wide as i64,
        of,
    ));
    for (i, it) in found.loops.iter().enumerate() {
        let chosen = view.chosen == Some(i);
        let ink = if chosen {
            theme.accent()
        } else {
            theme.border_strong()
        };
        painter.rect_stroke(
            place(it),
            0.0,
            Stroke::new(1.0, ink),
            egui::StrokeKind::Inside,
        );
    }
    if let Some(at) = view.playhead {
        let x = rect.min.x + rect.width() * at;
        painter.vline(x, rect.y_range(), Stroke::new(1.5, theme.accent()));
    }
    let response = ui.interact(rect, ui.id().with("loops.whole"), Sense::click());
    super::accessible(&response, WidgetType::Button, "loops.whole");
    let under = |at: egui::Pos2| found.loops.iter().position(|it| place(it).contains(at));
    if response.hover_pos().and_then(under).is_some() {
        super::cursor(&response, egui::CursorIcon::PointingHand);
    }
    let clicked = response
        .clicked()
        .then(|| response.interact_pointer_pos())
        .flatten();
    out.extend(clicked.and_then(under).map(LoopsAction::Choose));
}

/// The chosen loop, or the best, with its beats, bars and chords and a little of what is round it.
fn closer(ui: &Ui, rect: Rect, view: &View<'_>, found: Found<'_>, theme: &Theme) {
    let (chords, rect) = rect.split_top_bottom_at_y(rect.min.y + CHORDS);
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, theme.well());
    let Some(it) = found.loops.get(view.chosen.unwrap_or(0)) else {
        return;
    };
    let rate = f64::from(crate::audio::track::RATE);
    let (start, end) = (it.from as f64 / rate, it.to as f64 / rate);
    let side = (end - start) * 0.06;
    let (from, span) = (start - side, end - start + 2.0 * side);
    let across = |at: f64| rect.min.x + rect.width() * ((at - from) / span) as f32;
    let inside = Rect::from_x_y_ranges(across(start)..=across(end), rect.y_range());
    painter.rect_filled(inside, 0.0, theme.bg_primary());

    let wide = f64::from(rect.width()).max(1.0);
    let ink = theme.port(PortType::SoundNumber);
    let dim = ink.gamma_multiply(0.3);
    let step = span / wide;
    // The drawn shape has a few hundred points to a second, which is too few for a bar or two.
    let is_fine = span < 6.0;
    let of = |point: i64| {
        let at = from + point as f64 * step;
        let peak = if is_fine {
            let edge = |at: f64| ((at * rate).max(0.0) as usize).min(found.samples.len());
            let here = &found.samples[edge(at)..edge(at + step)];
            (here.iter()).fold((0.0_f32, 0.0_f32), |(low, high), v| {
                (low.min(*v), high.max(*v))
            })
        } else if at < 0.0 {
            (0.0, 0.0)
        } else {
            found.wave.between(at, at + step)
        };
        (peak, if (start..end).contains(&at) { ink } else { dim })
    };
    painter.add(wave::strip(
        rect.shrink2(vec2(0.0, 6.0)),
        0..=wide as i64,
        of,
    ));

    for (at, place) in &found.song.beats {
        if (from..from + span).contains(at) {
            let strong = *place == 0;
            let ink = if strong {
                theme.text_secondary()
            } else {
                theme.border_strong()
            };
            let y = if strong {
                rect.y_range()
            } else {
                (rect.max.y - 12.0..=rect.max.y).into()
            };
            painter.vline(across(*at), y, Stroke::new(1.0, ink));
        }
    }
    for x in [inside.min.x, inside.max.x] {
        painter.vline(x, rect.y_range(), Stroke::new(1.5, theme.accent()));
    }
    for bar in found.song.bars.iter().skip(it.bar).take(it.bars) {
        let Some((at, _)) = found.song.beats.get(bar.beat) else {
            continue;
        };
        for (i, chord) in bar.chords.iter().enumerate() {
            let at = at + it.bar_seconds() * i as f64 / bar.chords.len() as f64;
            let at = pos2(across(at) + 2.0, chords.center().y);
            text(
                ui,
                at,
                Align2::LEFT_CENTER,
                &chord.chord(),
                theme.text_secondary(),
            );
        }
    }
    if let Some(at) = view.playhead {
        let x = across(f64::from(at) * found.song.seconds);
        painter.vline(x, rect.y_range(), Stroke::new(1.5, theme.text_primary()));
    }
}

/// How long a loop is looked for, and what is done with the chosen one.
fn lengths(ui: &mut Ui, rect: Rect, view: &View<'_>, theme: &Theme, out: &mut Vec<LoopsAction>) {
    let captions = LENGTHS.map(|n| {
        if n == 1 {
            "1 Bar".to_owned()
        } else {
            format!("{n} Bars")
        }
    });
    let captions: Vec<&str> = captions.iter().map(String::as_str).collect();
    let field = rect.with_max_x(rect.min.x + 260.0);
    let picked = press::choice(
        ui,
        field,
        &captions,
        view.length,
        "loops.length",
        theme,
        1.0,
    );
    out.extend(picked.map(LoopsAction::Length));
    let save = rect.with_min_x(rect.max.x - 120.0);
    let hear = Rect::from_x_y_ranges(save.min.x - GAP - 90.0..=save.min.x - GAP, rect.y_range());
    let caption = if view.is_heard { "Stop" } else { "Play" };
    if press::click_response(ui, hear, caption, "loops.hear", theme, 1.0, Face::Main).clicked() {
        out.push(match (view.chosen, view.is_heard) {
            (None, false) => LoopsAction::Choose(0),
            _ => LoopsAction::Hear,
        });
    }
    let saves = press::click_response(
        ui,
        save,
        "Save as a File",
        "loops.save",
        theme,
        1.0,
        Face::Plain,
    );
    let saves = saves.on_hover_text("Cut it out as a file of its own, in this project's media");
    if saves.clicked() {
        // The one that is drawn.
        out.push(LoopsAction::Save(view.chosen.unwrap_or(0)));
    }
}

/// A line to a loop: where it is, its chords, how long its bar is and how well it goes round.
fn rows(
    ui: &Ui,
    rect: Rect,
    view: &View<'_>,
    found: Found<'_>,
    theme: &Theme,
    out: &mut Vec<LoopsAction>,
) {
    if found.loops.is_empty() {
        let none = "There are not as many whole bars in a row";
        text(
            ui,
            rect.center_top() + vec2(0.0, ROW),
            Align2::CENTER_CENTER,
            none,
            theme.text_muted(),
        );
        return;
    }
    let tall = rect.height() / MOST as f32;
    for (i, it) in found.loops.iter().enumerate() {
        let top = rect.min.y + tall * i as f32;
        let line = Rect::from_min_size(pos2(rect.min.x, top), vec2(rect.width(), tall - 2.0));
        let id = ui.id().with(("loops.row", i));
        let response = ui.interact(line, id, Sense::click());
        super::cursor(&response, egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            let chosen = view.chosen == Some(i);
            egui::WidgetInfo::selected(
                WidgetType::Button,
                true,
                chosen,
                format!("loops.row{}", i + 1),
            )
        });
        let chosen = view.chosen == Some(i);
        let fill = match (chosen, response.hovered()) {
            (true, _) => theme.bg_active(),
            (_, true) => theme.bg_hover(),
            _ => theme.bg_tertiary(),
        };
        ui.painter()
            .rect_filled(line, f32::from(theme::RADIUS_SM), fill);
        let ink = if chosen {
            theme.text_primary()
        } else {
            theme.text_secondary()
        };
        let at = |x: f32| pos2(line.min.x + x, line.center().y);
        let begins = clock(it.from as f64 / f64::from(crate::audio::track::RATE));
        text(ui, at(10.0), Align2::LEFT_CENTER, &begins, ink);
        let first = format!("bar {}", it.bar + 1);
        text(
            ui,
            at(70.0),
            Align2::LEFT_CENTER,
            &first,
            theme.text_muted(),
        );
        let bars = found.song.bars.iter().skip(it.bar).take(it.bars);
        let chords = bars.map(|bar| {
            let chords: Vec<String> = bar.chords.iter().map(|c| c.chord()).collect();
            if chords.is_empty() {
                "–".to_owned()
            } else {
                chords.join("/")
            }
        });
        let chords = chords.collect::<Vec<_>>().join("   ");
        let clip = line
            .with_min_x(line.min.x + 130.0)
            .with_max_x(line.max.x - 220.0);
        let font = FontId::proportional(theme::font_size(theme::FONT_TINY, 1.0));
        let painter = ui.painter().with_clip_rect(clip);
        painter.text(clip.left_center(), Align2::LEFT_CENTER, chords, font, ink);
        let bar = format!("{:.3} s a bar", it.bar_seconds());
        text(
            ui,
            at(line.width() - 120.0),
            Align2::RIGHT_CENTER,
            &bar,
            theme.text_muted(),
        );
        let fits = format!("{:.0}% match", it.fits * 100.0);
        text(
            ui,
            at(line.width() - 10.0),
            Align2::RIGHT_CENTER,
            &fits,
            ink,
        );
        let response = response.on_hover_text(
            "How much what comes after its end sounds like what comes after its start",
        );
        if response.clicked() {
            out.push(LoopsAction::Choose(i));
        }
    }
}
