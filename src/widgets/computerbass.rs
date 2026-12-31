// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Computer Bass' face: the synth over the line it plays, and under that the dice that write one.
//!
//! **The line is edited where it is drawn.** A column is a step. A press or a drag in the field of
//! notes puts the steps it goes over on that note, and each row under it is one switch of a step. All of it
//! is one value of the node, so a drag is one step of undo and so is a roll.

use super::polymini::{at, fill, ground, handle, round, title};
use super::synth::{self, CONTROL, labelled, segments, switch};
use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::PortType;
use crate::nodes::sound::computerbass::diode::loudness;
use crate::nodes::sound::computerbass::line::{Kind, LOWEST, Line, NOTES, STEPS, Step};
use crate::nodes::sound::computerbass::{
    self as bass, ACCENT, ACCENTS, CUTOFF, DECAY, DRIVE, ENV_MOD, LENGTH, LINE, MANY, NUMBERS,
    OCTAVES, RESONANCE, SLIDES, TUNE, VOLUME, fed_back, presets,
};
use crate::timeline::notes::called;
use crate::ui::{number, theme};
use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    WidgetInfo, WidgetType, pos2, vec2,
};

pub const COMPUTER_BASS: RegionDef = RegionDef {
    size: |_, _| TOP + HIGH + SIDE,
    show,
    claims_pointer: true,
    width: Some(2.0 * SIDE + WIDE),
    takes: None,
};

const SIDE: f32 = 10.0;
const TOP: f32 = 6.0;
const GAP: f32 = 4.0;
const SPACE: f32 = 8.0;

/// The words before a row of the line, and a step of it.
const WORDS: f32 = 48.0;
const STEP: f32 = 39.0;
const WIDE: f32 = WORDS + STEPS as f32 * STEP;

/// The filter's picture, beside two lines of numbers.
const PICTURE: f32 = 2.0 * CONTROL + 8.0;
const FILTER: f32 = 236.0;
const CELL: f32 = (WIDE - FILTER - SPACE - 3.0 * GAP) / 4.0;

/// A note of the field, and a row of switches with what is between two.
const NOTE: f32 = 7.0;
const FIELD: f32 = NOTE * NOTES as f32;
const ROW: f32 = 17.0;
const SWITCH: f32 = 14.0;

const SYNTH: f32 = synth::BAR + SPACE;
const NOTES_AT: f32 = SYNTH + PICTURE + SPACE + 2.0;
const ROWS_AT: f32 = NOTES_AT + FIELD + 5.0;
const DICE: f32 = ROWS_AT + ROWS.len() as f32 * ROW + 6.0;
const HIGH: f32 = DICE + 2.0 * CONTROL + 6.0;

/// The switches of a step, from the top: their words, and what each is called for a test and a
/// screen reader.
const ROWS: [(&str, &str, Row); 5] = [
    ("Gate", "gate", Row::Gate),
    ("Up", "up", Row::Up),
    ("Down", "down", Row::Down),
    ("Accent", "accent", Row::Accent),
    ("Slide", "slide", Row::Slide),
];

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Gate,
    Up,
    Down,
    Accent,
    Slide,
}

impl Row {
    fn is_on(self, step: Step) -> bool {
        match self {
            Self::Gate => step.kind != Kind::Rest,
            Self::Up => step.octave > 0,
            Self::Down => step.octave < 0,
            Self::Accent => step.accent,
            Self::Slide => step.slide,
        }
    }

    /// Turn it over. With `Shift` a gate is tied to the step before.
    fn turn(self, step: &mut Step, shift: bool) {
        match self {
            Self::Gate => {
                step.kind = match (step.kind, shift) {
                    (Kind::Rest, false) | (Kind::Tie, true) => Kind::Note,
                    (_, true) => Kind::Tie,
                    (_, false) => Kind::Rest,
                }
            }
            Self::Up => step.octave = i8::from(step.octave <= 0),
            Self::Down => step.octave = -i8::from(step.octave >= 0),
            Self::Accent => step.accent = !step.accent,
            Self::Slide => step.slide = !step.slide,
        }
    }
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let z = r.zoom;
    let from = r.rect.min + vec2(SIDE, TOP) * z;
    let now = r.node.option("preset").to_owned();
    let mut out = Vec::new();
    let wave = 120.0;
    let bar = at(0.0, 0.0, WIDE - wave - SPACE, synth::BAR, z, from);
    let mut picked = synth::bar(r, bar, presets::NAMES, &now);
    let slot = at(WIDE - wave, 0.0, wave, synth::BAR, z, from);
    out.extend(segments(r, slot, "waveform"));
    if synth::is_browsing(r) {
        let list = at(0.0, SYNTH, WIDE, HIGH - SYNTH, z, from);
        picked = synth::presets(r, list, 2, presets::NAMES, &now).or(picked);
    } else {
        let under = from + vec2(0.0, SYNTH) * z;
        out.extend(filter(r, under));
        out.extend(numbers(r, under + vec2(FILTER + SPACE, 0.0) * z));
        out.extend(line(r, from));
        out.extend(dice(r, from + vec2(0.0, DICE) * z));
    }
    if let Some(preset) = picked {
        out.push(RegionEvent::Settings(presets::settings(preset)));
    }
    out
}

/// The knobs, in two lines.
fn numbers(r: &mut RegionUi<'_>, from: Pos2) -> Vec<RegionEvent> {
    let mut out = Vec::new();
    let all = [
        [
            (CUTOFF, "Cutoff"),
            (RESONANCE, "Resonance"),
            (ENV_MOD, "Env Mod"),
            (DECAY, "Decay"),
        ],
        [
            (ACCENT, "Accent"),
            (DRIVE, "Drive"),
            (TUNE, "Tuning"),
            (VOLUME, "Volume"),
        ],
    ];
    for (row, line) in all.into_iter().enumerate() {
        for (column, (place, words)) in line.into_iter().enumerate() {
            let x = column as f32 * (CELL + GAP);
            let y = row as f32 * (CONTROL + 8.0);
            let cell = at(x, y, CELL, CONTROL, r.zoom, from);
            out.extend(labelled(r, cell, NUMBERS[place].key, words));
        }
    }
    out
}

/// The filter's lowest and highest Hz across its picture, and dB up it.
const HERTZ: [f32; 2] = [20.0, 20_000.0];
const DB: [f32; 2] = [-54.0, 9.0];

/// The curve of the filter with nothing moving it. Its handle is Cutoff across and Resonance up.
fn filter(r: &mut RegionUi<'_>, from: Pos2) -> Option<RegionEvent> {
    let z = r.zoom;
    let picture = at(0.0, 0.0, FILTER, PICTURE, z, from);
    ground(r, picture);
    let [cutoff, resonance] = [CUTOFF, RESONANCE].map(|i| NUMBERS[i].key);
    let (tuned, loud) = (r.node.number(cutoff), r.node.number(resonance));
    let octaves = (HERTZ[1] / HERTZ[0]).log2();
    let across = |hertz: f32| picture.min.x + picture.width() * (hertz / HERTZ[0]).log2() / octaves;
    let up = |db: f32| {
        let part = (db - DB[0]) / (DB[1] - DB[0]);
        picture.max.y - picture.height() * part.clamp(0.0, 1.0)
    };
    let painter =
        r.ui.painter()
            .with_clip_rect(picture.intersect(r.ui.clip_rect()));
    let grid = Stroke::new(z.max(1.0), r.theme.border_subtle());
    for hertz in [100.0, 1000.0, 10_000.0] {
        painter.vline(across(hertz), picture.y_range(), grid);
    }
    painter.hline(picture.x_range(), up(0.0), grid);
    let ink = r.theme.port(PortType::SoundNumber);
    let steps = (picture.width() / 1.5).ceil().max(24.0) as usize;
    let back = fed_back(f64::from(loud));
    let curve: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let part = i as f32 / steps as f32;
            let hertz = HERTZ[0] * (part * octaves).exp2();
            let db = 20.0 * loudness(f64::from(hertz), f64::from(tuned), back).log10();
            pos2(picture.min.x + part * picture.width(), up(db as f32))
        })
        .collect();
    fill(&painter, &curve, picture.max.y, ink.gamma_multiply(0.16));
    painter.add(Shape::line(curve, Stroke::new(1.5 * z, ink)));
    let place = synth::level(r, bass::PLACE);
    if place > 0.0 {
        let x = picture.min.x + picture.width() * place;
        let stroke = Stroke::new(1.5 * z, r.theme.accent());
        painter.vline(x, picture.y_range(), stroke);
    }
    title(r, picture, "Filter", ink, Align2::RIGHT_TOP);
    // Resonance has the height of the picture between its margins, as its curve is hard to follow.
    let inside = picture.shrink(7.0 * z);
    let spot = pos2(across(tuned), inside.max.y - inside.height() * loud);
    handle(
        r,
        "filter",
        (spot, round(spot, z)),
        inside,
        ink,
        &[cutoff, resonance],
        |to| {
            let part = (to.x - picture.min.x) / picture.width();
            let hertz = HERTZ[0] * (part * octaves).exp2();
            let loud = (inside.max.y - to.y) / inside.height();
            vec![r.node.fitted(cutoff, hertz), r.node.fitted(resonance, loud)]
        },
    )
}

/// The step and the note the pointer is on, in the field of notes.
fn place(field: Rect, to: Pos2) -> (usize, u8) {
    let x = (to.x - field.min.x) / field.width() * STEPS as f32;
    let y = (field.max.y - to.y) / field.height() * f32::from(NOTES);
    let step = (x.max(0.0) as usize).min(STEPS - 1);
    (step, (y.max(0.0) as u8).min(NOTES - 1))
}

/// Where a drag over the notes was, and that there is one.
#[derive(Clone, Copy)]
struct Drag(Pos2);

/// What a hand did to the notes. Each step it went over is on the note it had there.
fn hand(r: &RegionUi<'_>, field: Rect, line: &mut Line) -> bool {
    let name = r.name("notes");
    let id = r.ui.id().with(("bass line", &name));
    let response = r.ui.interact(field, id, Sense::click_and_drag());
    crate::ui::cursor(&response, CursorIcon::PointingHand);
    crate::ui::accessible(&response, WidgetType::Other, &name);
    let memory = id.with("drag");
    if r.puts_back::<Drag>(memory) {
        return true;
    }
    let is_down = response.is_pointer_button_down_on() || response.clicked();
    let Some(to) = response.interact_pointer_pos().filter(|_| is_down) else {
        r.ui.data_mut(|d| d.remove::<Drag>(memory));
        return false;
    };
    let was = r.ui.data(|d| d.get_temp::<Drag>(memory));
    let begins = response.drag_started() || was.is_none();
    // One that `Escape` put back goes on being held, and writes nothing more.
    if begins && !r.ui.input(|i| i.pointer.primary_pressed()) && !response.clicked() {
        return false;
    }
    r.ui.data_mut(|d| d.insert_temp(memory, Drag(to)));
    let from = was.map_or(to, |drag| drag.0);
    let (a, b) = (place(field, from).0, place(field, to).0);
    for step in a.min(b)..=a.max(b) {
        let part = if a == b {
            1.0
        } else {
            (step as f32 - a as f32) / (b as f32 - a as f32)
        };
        let (_, note) = place(field, from + (to - from) * part);
        let step = &mut line.steps[step];
        step.note = note;
        if step.kind == Kind::Rest {
            step.kind = Kind::Note;
        }
    }
    false
}

/// The line: its notes over a row for each switch of a step.
fn line(r: &mut RegionUi<'_>, from: Pos2) -> Vec<RegionEvent> {
    let z = r.zoom;
    let was = Line::read(r.node.values.get(LINE));
    let long = bass::long(r.node);
    let mut line = was;
    let mut is_step = false;
    let field = at(WORDS, NOTES_AT, WIDE - WORDS, FIELD, z, from);
    let is_back = hand(r, field, &mut line);

    let playhead = r.live.playhead.map(|p| p as usize);
    draw(r, field, &line, long, playhead);
    for (i, (words, part, row)) in ROWS.into_iter().enumerate() {
        let y = ROWS_AT + i as f32 * ROW;
        let head = at(0.0, y, WORDS, SWITCH, z, from);
        let ink = r.theme.text_secondary();
        r.caption(head.left_center(), Align2::LEFT_CENTER, words, ink);
        for step in 0..STEPS {
            let cell = at(
                WORDS + step as f32 * STEP + 1.5,
                y,
                STEP - 3.0,
                SWITCH,
                z,
                from,
            );
            let name = r.name(&format!("step{}.{part}", step + 1));
            let id = r.ui.id().with(("bass step", &name));
            let w = r.ui.interact(cell, id, Sense::click());
            let is_on = row.is_on(line.steps[step]);
            w.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, is_on, &name));
            crate::ui::cursor(&w, CursorIcon::PointingHand);
            if w.clicked() {
                let shift = r.ui.input(|i| i.modifiers.shift);
                row.turn(&mut line.steps[step], shift);
                is_step = true;
            }
            let is_tied = row == Row::Gate && line.steps[step].kind == Kind::Tie;
            let state = Cell {
                is_on,
                is_tied,
                is_hot: w.hovered(),
                is_silent: step >= long || (row != Row::Gate && !Row::Gate.is_on(line.steps[step])),
                is_now: playhead == Some(step),
                is_beat: step.is_multiple_of(4),
            };
            state.paint(r, cell, row);
        }
    }
    if is_back {
        return vec![RegionEvent::PutBack];
    }
    if line == was {
        return Vec::new();
    }
    let value = line.written();
    let write = RegionEvent::Value { key: LINE, value };
    if is_step {
        vec![RegionEvent::Alone, write]
    } else {
        vec![write]
    }
}

/// The color of a switch that is on: an accent is the one that stands out.
fn ink(r: &RegionUi<'_>, row: Row) -> Color32 {
    match row {
        Row::Accent => r.theme.accent(),
        Row::Slide => r.theme.port(PortType::SoundNumber),
        _ => r.theme.port(PortType::Action),
    }
}

/// One switch of a step, as it is drawn.
#[allow(clippy::struct_excessive_bools)]
struct Cell {
    is_on: bool,
    is_tied: bool,
    is_hot: bool,
    /// The step is past the end, or the switch is of a rest.
    is_silent: bool,
    is_now: bool,
    is_beat: bool,
}

impl Cell {
    fn paint(&self, r: &RegionUi<'_>, cell: Rect, row: Row) {
        let z = r.zoom;
        let radius = CornerRadius::same((2.0 * z).round() as u8);
        let on = ink(r, row);
        let ground = match (self.is_on, self.is_hot || self.is_beat) {
            (true, _) if self.is_silent => on.gamma_multiply(0.35),
            (true, _) => on,
            (_, true) => r.theme.bg_hover(),
            _ => r.theme.bg_interactive(),
        };
        let edge = if self.is_now {
            r.theme.text_primary()
        } else {
            r.theme.border_normal()
        };
        let stroke = Stroke::new(z.max(1.0), edge);
        let painter = r.ui.painter();
        painter.rect(cell, radius, ground, stroke, StrokeKind::Inside);
        if self.is_tied {
            // Over the gap to the step it goes on from.
            let bar = Rect::from_x_y_ranges(
                cell.min.x - 5.0 * z..=cell.min.x + 4.0 * z,
                cell.min.y + 3.5 * z..=cell.max.y - 3.5 * z,
            );
            painter.rect_filled(bar, CornerRadius::ZERO, ground);
        }
    }
}

/// The notes of the line: a bar for each as long as its gate, and a line on to the one it slides to.
fn draw(r: &RegionUi<'_>, field: Rect, line: &Line, long: usize, playhead: Option<usize>) {
    let z = r.zoom;
    ground(r, field);
    let painter =
        r.ui.painter()
            .with_clip_rect(field.intersect(r.ui.clip_rect()));
    let (wide, high) = (
        field.width() / STEPS as f32,
        field.height() / f32::from(NOTES),
    );
    let left = |step: usize| field.min.x + step as f32 * wide;
    let middle = |note: u8| field.max.y - (f32::from(note) + 0.5) * high;
    // The black keys, as a piano roll has them.
    for note in [1, 3, 6, 8, 10] {
        let band = Rect::from_center_size(
            pos2(field.center().x, middle(note)),
            vec2(field.width(), high),
        );
        painter.rect_filled(
            band,
            CornerRadius::ZERO,
            r.theme.bg_primary().gamma_multiply(0.5),
        );
    }
    if let Some(step) = playhead {
        let column = Rect::from_x_y_ranges(left(step)..=left(step + 1), field.y_range());
        painter.rect_filled(column, CornerRadius::ZERO, r.theme.bg_hover());
    }
    for step in 1..STEPS {
        let ink = if step.is_multiple_of(4) {
            r.theme.border_normal()
        } else {
            r.theme.border_subtle()
        };
        painter.vline(left(step), field.y_range(), Stroke::new(z.max(1.0), ink));
    }
    let round = line.round(long);
    for i in 0..STEPS {
        let step = &line.steps[i];
        let is_heard = i < long;
        if step.kind == Kind::Rest {
            // Where its note is, for when it is one again.
            let y = middle(step.note);
            let dash = Rect::from_center_size(pos2(left(i) + wide * 0.3, y), vec2(wide * 0.3, z));
            painter.rect_filled(
                dash,
                CornerRadius::ZERO,
                r.theme.text_muted().gamma_multiply(0.4),
            );
            continue;
        }
        // A tied step sounds as the one it goes on from.
        let head = is_heard.then(|| round.head(i as i64)).flatten();
        let head = head.map_or(i, |head| head.rem_euclid(long as i64) as usize);
        let of = &line.steps[head];
        let joins = is_heard && i + 1 < long && round.joins(i as i64 + 1);
        let y = middle(of.note);
        let ink = ink(r, if of.accent { Row::Accent } else { Row::Gate });
        let ink = if is_heard {
            ink
        } else {
            ink.gamma_multiply(0.3)
        };
        let end = left(i) + wide * if joins { 1.0 } else { bass::line::GATE as f32 };
        let start = left(i) + if i == head { z } else { 0.0 };
        let bar = Rect::from_x_y_ranges(start..=end, y - high * 0.45..=y + high * 0.45);
        painter.rect_filled(bar, CornerRadius::same(z.round() as u8), ink);
        if joins && round.head(i as i64 + 1) == Some(i as i64 + 1) {
            let to = pos2(left(i + 1) + wide * 0.25, middle(line.steps[i + 1].note));
            let stroke = Stroke::new(1.5 * z, self::ink(r, Row::Slide));
            painter.line_segment([pos2(end, y), to], stroke);
        }
        if i == head {
            let words = called(of.key());
            // Over the bar, or under it where there is no room.
            let is_high = of.note > NOTES - 3;
            let (at, align) = if is_high {
                (pos2(left(i) + 2.0 * z, y + high * 0.5), Align2::LEFT_TOP)
            } else {
                (pos2(left(i) + 2.0 * z, y - high * 0.5), Align2::LEFT_BOTTOM)
            };
            painter.text(
                at,
                align,
                words,
                eframe::egui::FontId::proportional(theme::font_size(theme::FONT_TINY, z)),
                if is_heard {
                    r.theme.text_secondary()
                } else {
                    r.theme.text_muted()
                },
            );
        }
    }
    let foot = called(LOWEST);
    let head = called(LOWEST + NOTES - 1);
    let words = r.theme.text_muted();
    let edge = field.min.x - 6.0 * z;
    r.caption(pos2(edge, field.max.y), Align2::RIGHT_BOTTOM, &foot, words);
    r.caption(pos2(edge, field.min.y), Align2::RIGHT_TOP, &head, words);
}

/// What the dice keep to, and the button that throws them.
fn dice(r: &mut RegionUi<'_>, from: Pos2) -> Vec<RegionEvent> {
    let z = r.zoom;
    let mut out = Vec::new();
    let button = 96.0;
    let wide = (WIDE - button - 5.0 * GAP) / 5.0;
    for (i, (place, words)) in [
        (MANY, "Notes"),
        (ACCENTS, "Accents"),
        (SLIDES, "Slides"),
        (OCTAVES, "Octaves"),
        (LENGTH, "Steps"),
    ]
    .into_iter()
    .enumerate()
    {
        let x = button + GAP + i as f32 * (wide + GAP);
        let cell = at(x, 0.0, wide, CONTROL, z, from);
        out.extend(labelled(r, cell, NUMBERS[place].key, words));
    }
    let y = CONTROL + 6.0;
    let root = 274.0;
    let cell = at(0.0, y, root, CONTROL, z, from);
    out.extend(switch(r, cell, "root", "Root"));
    let cell = at(root + SPACE, y, WIDE - root - SPACE, CONTROL, z, from);
    out.extend(switch(r, cell, "scale", "Scale"));

    let rect = at(0.0, synth::CAPTION, button, number::HEIGHT, z, from);
    if super::button(r, rect, "Roll", "roll") {
        let value = bass::rolled(r.node, u64::from(super::buttons::seed(r)));
        out.push(RegionEvent::Alone);
        out.push(RegionEvent::Value { key: LINE, value });
    }
    out
}
