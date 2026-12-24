// SPDX-License-Identifier: AGPL-3.0-or-later

//! A free-text option row: an ordinary field, open the whole time it is on screen — there is
//! nothing to pick, so there is nothing to click through to reach it. Ported from silvia's own
//! `<input type=text>` on Lyapunov's `sequence`, the one option in the library typed rather
//! than chosen.
//!
//! Live-validated, not live-enforced: the border reads invalid the moment what is typed would
//! silently fall back to the option's default, and [`edit`] hands the caller every keystroke
//! so it can decide what to do with it — Lyapunov's row sends every one straight to
//! `SetOption` regardless, because `parse_sequence` never refuses to emit *something* and the
//! color is what says which something that will be.
//!
//! [`number`] is the same field holding a number: a plain box with none of the s-number's
//! hands — no scrub, no steppers, no fill — for a number that is typed rather than performed,
//! such as the Text node's size and the ends in the range editor. It admits only what a number
//! is written with, and commits once, on Enter or when the field is left, clamped into its
//! bounds; Escape puts back what was there. One commit rather than one a keystroke, because
//! the digits on the way to 128 are sizes nobody asked for.
//!
//! A box of lines — the note's, the Text node's — breaks its text into the same lines at every
//! zoom, through [`wrapped`]: the lines are broken once, at zoom 1's size, and each is laid out
//! alone at the zoom's. Wrapping at the box's own width at each zoom moves words between lines
//! while the zoom moves, both because the font steps on its ladder while the box scales
//! smoothly ([`theme::font_scale`]) and because egui places each glyph on a whole pixel. The
//! `TextEdit` lays its text out the same way, so typing and reading break alike and the caret
//! sits on the rows drawn.
//!
//! A formula's box is the same one in the monospace face, each word in the color of what it is
//! and a line under the part that is wrong: [`crate::ui::formula`].

use crate::ui::theme::{self, Theme};

/// What a field reports back: what was typed, if anything.
pub struct Edited {
    /// `Some` on the frame a keystroke changed it.
    pub text: Option<String>,
}

/// The gap between the text and the field's own border, left and right.
const PAD_X: f32 = 10.0;
/// The same above and below, on a field of more than one line. A one-line field centers its
/// single row instead, so it has no use for this.
const PAD_Y: f32 = 8.0;
use eframe::egui::{
    Color32, Context, FontFamily, FontId, Frame, Galley, Id, Margin, Rect, TextEdit, Ui,
    text::{ByteIndex, LayoutJob, LayoutSection, TextFormat},
};
use std::sync::Arc;

/// A `Margin` counts in whole points and holds them in an `i8`, so a zoomed-out padding
/// rounds to the nearest point and a zoomed-in one stops growing at 127.
fn points(v: f32) -> i8 {
    i8::try_from(v.round().clamp(0.0, 127.0) as i32).unwrap_or(i8::MAX)
}

/// A field's padding left and right, on screen: [`PAD_X`] rounded down to a whole point, so
/// the room inside a box of lines is never narrower than the padding at its exact size leaves.
fn pad_x(zoom: f32) -> i8 {
    points((PAD_X * zoom).floor())
}

/// The text of a box of lines `width` points wide, each stretch of it ending and colored as
/// `inks` says: [`wrapped`] inside its padding, as
/// `TextEdit`'s own layouter lays out a multi-line field, with trailing spaces kept and each
/// row a row of the font plus `spacing` tall. The box's width in world units is rounded down
/// to a whole unit past a float's error, so a width that comes back from the screen a little
/// apart at two zooms breaks its lines in the same places.
fn box_galley(
    ctx: &Context,
    text: &str,
    family: &FontFamily,
    width: f32,
    zoom: f32,
    inks: &[(usize, Color32)],
    spacing: f32,
) -> Arc<Galley> {
    let world = (width / zoom + 1e-3).floor() - 2.0 * PAD_X;
    wrapped(
        ctx,
        text,
        FontId::new(theme::FONT_TINY, family.clone()),
        world,
        zoom,
        |text, from, font, wrap| {
            let line_height = ctx.fonts_mut(|f| f.row_height(&font)) + spacing;
            let mut job = LayoutJob::simple(text.to_owned(), font.clone(), Color32::WHITE, wrap);
            if !text.is_empty() {
                job.sections = inked(inks, from..from + text.len(), &font);
            }
            job.keep_trailing_whitespace = true;
            for section in &mut job.sections {
                section.format.line_height = Some(line_height);
            }
            job
        },
    )
}

/// The sections of the bytes `line` of a text whose stretches end and are colored as `inks`
/// says.
fn inked(
    inks: &[(usize, Color32)],
    line: std::ops::Range<usize>,
    font: &FontId,
) -> Vec<LayoutSection> {
    let mut start = line.start;
    let mut sections = Vec::new();
    for &(end, ink) in inks {
        let end = end.min(line.end);
        if end > start {
            sections.push(LayoutSection {
                leading_space: 0.0,
                byte_range: ByteIndex(start - line.start)..ByteIndex(end - line.start),
                format: TextFormat::simple(font.clone(), ink),
            });
            start = end;
        }
    }
    sections
}

/// How much narrower than its room [`wrapped`] breaks a text's lines at zoom 1, in world units,
/// beyond the half step [`theme::font_scale`] can enlarge it by: room for egui snapping each
/// glyph to its pixel grid, at zoom 1 and again at the zoom's own size.
const SNAP_SLACK: f32 = 1.0;

/// Canvas text in the face and size of `base` at `zoom`, in a room `world` units wide, broken into the same
/// lines at every zoom: the lines it breaks into at zoom 1, each laid out alone at this zoom's
/// size. `job` lays out a part of the text, given the byte it starts at, in a font at a wrap
/// width.
///
/// The lines break at the room over half a step of the font ladder, less [`SNAP_SLACK`], in
/// whole units since egui rounds a wrap width to one; so at any zoom no line is wider than
/// `world * zoom`.
pub fn wrapped(
    ctx: &Context,
    text: &str,
    base: FontId,
    world: f32,
    zoom: f32,
    job: impl Fn(&str, usize, FontId, f32) -> LayoutJob,
) -> Arc<Galley> {
    let layout = |job: LayoutJob| ctx.fonts_mut(|f| f.layout_job(job));
    let half_step = (0.5 / theme::FONT_STEPS).exp2();
    let wrap = (world / half_step - SNAP_SLACK).floor().max(0.0);
    let lines = layout(job(text, 0, base.clone(), wrap));
    let scale = theme::font_scale(zoom);
    if scale == 1.0 {
        return lines;
    }
    let font = FontId::new(base.size * scale, base.family);
    let mut chars = text.chars();
    let mut at = 0;
    let rows: Vec<Arc<Galley>> = lines
        .rows
        .iter()
        .map(|row| {
            let line: String = chars.by_ref().take(row.row.glyphs.len()).collect();
            let from = at;
            at += line.len();
            if row.ends_with_newline {
                chars.next();
                at += 1;
            }
            layout(job(&line, from, font.clone(), f32::INFINITY))
        })
        .collect();
    // `concat` joins galleys as paragraphs, so it ends each one's last row with a newline; a
    // line here ends with one only where the text has one.
    let mut galley = Galley::concat(
        Arc::new(job(text, 0, font, wrap * scale)),
        &rows,
        ctx.pixels_per_point(),
    );
    for (row, line) in galley.rows.iter_mut().zip(&lines.rows) {
        row.ends_with_newline = line.ends_with_newline;
    }
    Arc::new(galley)
}

/// What a field holds and how it is asked to hold it: everything about one field that is not
/// where it is or what it is called.
#[derive(Clone, Copy)]
pub struct Field<'a> {
    pub value: &'a str,
    /// What an empty field says.
    pub placeholder: &'a str,
    /// What is typed would be used as it stands; the border says so when it would not.
    pub valid: bool,
    /// The floor under an empty box, in lines.
    pub rows: u8,
    /// The words are a formula for this node: monospace, and colored by what each one is.
    pub formula: Option<crate::formula::Dialect>,
    /// The words are somebody else's: shown dimmed, scrolled, and never typed into.
    pub read_only: bool,
    /// The bytes of `value` that are wrong, underlined while the field holds that very text.
    pub wrong: Option<(usize, usize)>,
}

/// The box called `name`, which its focus, its caret and what is typed in it are kept under.
pub fn field_id(ui: &Ui, name: &impl crate::ui::Name) -> Id {
    ui.id().with(("text", name))
}

/// Give the box called `name` the keyboard, with all of its `value` selected, so what is typed
/// replaces it. Asked for before the box is drawn.
pub fn take_up(ui: &Ui, name: &impl crate::ui::Name, value: &str) {
    use eframe::egui::text::{CCursor, CCursorRange};
    let id = field_id(ui, name);
    let mut state = eframe::egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
    let all = CCursorRange::two(CCursor::new(0), CCursor::new(value.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ui.ctx(), id);
    ui.data_mut(|d| d.remove::<String>(id));
    ui.memory_mut(|m| m.request_focus(id));
}

/// Draw the field and return what it holds on the frame a keystroke changes it.
///
/// `name` is the row's own accessible name, matching every other control's `{slug}{id}.{key}`
/// so the field is findable the same way a number or a select is.
pub fn edit(
    ui: &mut Ui,
    rect: Rect,
    name: impl crate::ui::Name,
    field: Field<'_>,
    theme: &Theme,
    zoom: f32,
) -> Edited {
    let Field {
        value,
        placeholder,
        valid,
        rows,
        formula,
        read_only,
        wrong,
    } = field;
    // A box that turns read-only is another box, so the one being typed into loses the keyboard
    // and its draft goes with it.
    let id = if read_only {
        ui.id().with(("arriving", &name))
    } else {
        field_id(ui, &name)
    };
    // While focused the field owns its own draft, so a keystroke this frame is never
    // overwritten by the value last frame's command bus wrote back before this one lands.
    // Unfocused, it always shows the node's own value, which is what lets an external change
    // — undo, another view of the same node — reach it.
    let focused = ui.memory(|m| m.has_focus(id));
    let mut draft = if focused {
        ui.data_mut(|d| d.get_temp::<String>(id))
            .unwrap_or_else(|| value.to_string())
    } else {
        // The draft of a box that went while it was typed in, of something else since.
        ui.data_mut(|d| d.remove::<String>(id));
        value.to_string()
    };

    let border = if valid {
        theme.border_normal()
    } else {
        theme.danger()
    };
    crate::ui::surface::recessed(ui.painter(), rect, theme::RADIUS_SM, theme.well(), border);

    let family = if formula.is_some() {
        FontFamily::Monospace
    } else {
        FontFamily::Proportional
    };
    let font = FontId::new(theme::font_size(theme::FONT_TINY, zoom), family.clone());
    let row = ui.ctx().fonts_mut(|f| f.row_height(&font));
    // A single-line field centers its one row in whatever height the row was given. A
    // multi-line one starts at the top and fills downwards, because its height is the rows
    // it asked for and centring would only push the first line off the middle.
    let lines = rows.max(1);
    let pad_y = if lines > 1 {
        PAD_Y * zoom
    } else {
        (rect.height() - row) * 0.5
    };
    // The padding goes on the frame, not in `TextEdit::margin`. `margin` is only read when a
    // field draws egui's own frame; hand it one of your own — which this does, because the
    // background and border above are painted by hand — and the margin is dropped on the
    // floor. It silently did nothing here until a note made the gap worth looking at.
    let pad = Margin::symmetric(pad_x(zoom), points(pad_y.max(0.0)));
    // A box of lines lays its text out as `box_galley` does rather than at the width
    // `TextEdit` offers, and the caret and a selection are placed on that same galley.
    let color = if read_only {
        theme.text_muted()
    } else {
        theme.text_primary()
    };
    let spacing = ui.spacing().extra_text_line_spacing;
    let width = rect.width();
    let hint = font.clone();
    let mut layouter = |ui: &Ui, text: &dyn eframe::egui::TextBuffer, _offered: f32| {
        let inks: Vec<(usize, Color32)> = match formula {
            Some(dialect) => crate::formula::spans(text.as_str(), dialect)
                .into_iter()
                .map(|span| (span.end, theme.formula(span.ink)))
                .collect(),
            None => vec![(usize::MAX, color)],
        };
        box_galley(
            ui.ctx(),
            text.as_str(),
            &family,
            width,
            zoom,
            &inks,
            spacing,
        )
    };
    let out = ui
        .scope_builder(eframe::egui::UiBuilder::new().max_rect(rect), |ui| {
            // Nothing draws outside the box. The node is sized from what this field
            // reported *last* frame, so the frame a paste lands on has text taller than
            // the node holding it — and without this, that frame puts the overflow on
            // the canvas below.
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            // One line is a single-line field: Enter commits it rather than opening a second
            // line, which is what a one-line row means.
            let field = if lines == 1 {
                TextEdit::singleline(&mut draft)
            } else {
                TextEdit::multiline(&mut draft)
            };
            let field = field
                .id(id)
                .frame(Frame::NONE.inner_margin(pad))
                .font(font)
                .hint_text(eframe::egui::RichText::new(placeholder).font(hint))
                .text_color(color)
                // The frame's own margin is taken out of this, so the text wraps inside the
                // padding rather than up against the border.
                .desired_width(rect.width())
                .desired_rows(lines as usize)
                .interactive(!read_only)
                .clip_text(lines == 1);
            if lines == 1 {
                return field.show(ui);
            }
            // A box of lines keeps the height the layout gave it, and what is typed past it
            // scrolls: the box is never sized from its text. See `canvas::value_height`.
            let field = field.layouter(&mut layouter);
            eframe::egui::ScrollArea::vertical()
                .id_salt(id)
                .max_height(rect.height())
                .auto_shrink(false)
                .show(ui, |ui| field.min_size(rect.size()).show(ui))
                .inner
        })
        .inner;
    if let Some(span) = wrong.filter(|_| draft == value) {
        let stroke = eframe::egui::Stroke::new((1.5 * zoom).max(1.0), theme.danger());
        underline(ui, rect, &out.galley, out.galley_pos, value, span, stroke);
    }
    let response = out.response;

    // The row names itself, the way every other control does. It had not, since the typed
    // option landed: a `TextEdit` inside a `scope_builder` carries whatever egui gives it,
    // which is no name at all, so Lyapunov's `sequence` and every field after it were
    // reachable by a pointer and invisible to the tree. A hand-painted thing a hand can use
    // and the accessibility tree cannot see is a bug by this project's own rule.
    crate::ui::accessible(
        &response,
        eframe::egui::WidgetType::TextEdit,
        format_args!("{name} {draft}"),
    );

    let changed = response.changed();
    if changed {
        ui.data_mut(|d| d.insert_temp(id, draft.clone()));
    }
    if response.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    Edited {
        text: changed.then_some(draft),
    }
}

/// A line under the bytes `span` of `text`, as it lies in `galley` at `at`: one a row, and at
/// least a letter wide where the span is a place rather than a part.
fn underline(
    ui: &Ui,
    clip: Rect,
    galley: &Galley,
    at: eframe::egui::Pos2,
    text: &str,
    span: (usize, usize),
    stroke: eframe::egui::Stroke,
) {
    use eframe::egui::{Pos2, text::CharIndex};
    let chars = |byte: usize| text.get(..byte).map_or(0, |t| t.chars().count());
    let (first, last) = (chars(span.0), chars(span.1));
    let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
    let mut begin = 0;
    for row in &galley.rows {
        let length = row.row.glyphs.len();
        let (from, to) = (first.max(begin), last.min(begin + length));
        if from < to || (first == last && (begin..=begin + length).contains(&first)) {
            let left = at.x + row.pos.x + row.x_offset(CharIndex(from - begin));
            let right = if from < to {
                at.x + row.pos.x + row.x_offset(CharIndex(to - begin))
            } else {
                left + 4.0 * stroke.width
            };
            let y = at.y + row.max_y();
            painter.line_segment([Pos2::new(left, y), Pos2::new(right, y)], stroke);
            if first == last {
                return;
            }
        }
        begin += length + usize::from(row.ends_with_newline);
    }
}

/// The gap between a number field's text and its border, left and right, on a row: a
/// select's.
const ROW_PAD_X: f32 = 6.0;
/// The gap between a number and its unit.
const UNIT_GAP: f32 = 4.0;

/// How a number field is framed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Chrome {
    /// A row's field, flat, as the free-text row is.
    Row,
    /// Recessed in the s-number's own bevel, with the number centered: the range editor,
    /// whose fields edit the control's numbers and read as the same family.
    Inset,
}

/// Draw a plain number field holding `value`, and return the number on the frame it is
/// committed.
///
/// `value` is the text shown while nobody is typing, which is the caller's to format; a value
/// the field would not commit as it stands wears the invalid border, as a draft does.
#[allow(clippy::too_many_arguments)]
pub fn number(
    ui: &mut Ui,
    rect: Rect,
    name: impl crate::ui::Name,
    value: &str,
    bounds: crate::nodes::NumberField,
    chrome: Chrome,
    theme: &Theme,
    zoom: f32,
) -> Option<f32> {
    use eframe::egui::{Align, Align2, Event, Pos2};

    let id = ui.id().with(("number", &name));
    let focused = ui.memory(|m| m.has_focus(id));
    let stored = ui.data_mut(|d| d.get_temp::<String>(id));
    let mut draft = match (&stored, focused) {
        (Some(s), true) => s.clone(),
        _ => value.to_string(),
    };

    // What cannot be part of a number never reaches the field: typed and pasted text is
    // filtered before the `TextEdit` reads it, so a letter is not shown for a frame and then
    // taken away.
    if focused {
        ui.input_mut(|i| {
            for event in &mut i.events {
                if let Event::Text(t) | Event::Paste(t) = event {
                    t.retain(|c| bounds.admits(c));
                }
            }
        });
    }

    let radius = eframe::egui::CornerRadius::same(theme::RADIUS_SM);
    ui.painter().rect_filled(rect, radius, theme.well());
    crate::ui::surface::inner_shade(ui.painter(), rect, radius);

    // A row's size on a row, and the popup's own on an inset field, so its number reads the
    // same size as the default printed beside it.
    let size = match chrome {
        Chrome::Row => theme::FONT_TINY,
        Chrome::Inset => theme::FONT_BASE,
    };
    let font = FontId::proportional(theme::font_size(size, zoom));
    let row = ui.ctx().fonts_mut(|f| f.row_height(&font));
    let pad_x = match chrome {
        Chrome::Row => ROW_PAD_X * zoom,
        Chrome::Inset => 2.0 * zoom,
    };
    // The unit sits inside the field's right edge, muted, and the text is laid out in what
    // is left of it, against it: `64 px`, with the number's own digits ending at the gap.
    let mut text_rect = rect;
    if !bounds.unit.is_empty() {
        let unit = ui.painter().text(
            Pos2::new(rect.max.x - pad_x, rect.center().y),
            Align2::RIGHT_CENTER,
            bounds.unit,
            font.clone(),
            theme.text_muted(),
        );
        text_rect.max.x = unit.min.x - UNIT_GAP * zoom + pad_x;
    }
    let pad = Margin::symmetric(points(pad_x), points((rect.height() - row) * 0.5));
    let response = ui
        .scope_builder(eframe::egui::UiBuilder::new().max_rect(text_rect), |ui| {
            ui.set_clip_rect(text_rect.intersect(ui.clip_rect()));
            TextEdit::singleline(&mut draft)
                .id(id)
                .frame(Frame::NONE.inner_margin(pad))
                .font(font)
                .horizontal_align(match chrome {
                    Chrome::Row => Align::Max,
                    Chrome::Inset => Align::Center,
                })
                .text_color(theme.text_primary())
                .desired_width(text_rect.width())
                .show(ui)
        })
        .inner
        .response;

    // The border last, from the state the field ended the frame in: a select's three —
    // `border_normal` at rest, `primary_muted` under the pointer, `primary` while it has the
    // keyboard — and the danger color over all of them while the draft would not commit
    // as it stands. The inset field keeps its bevel at rest.
    let border = if !bounds.holds(&draft) {
        Some(theme.danger())
    } else if response.has_focus() {
        Some(theme.primary())
    } else if response.hovered() {
        Some(theme.primary_muted())
    } else if chrome == Chrome::Row {
        Some(theme.border_normal())
    } else {
        None
    };
    if chrome == Chrome::Inset {
        crate::ui::number::bevel_border(ui.painter(), rect, zoom, theme);
    }
    if let Some(border) = border {
        ui.painter().rect_stroke(
            rect,
            radius,
            eframe::egui::Stroke::new(1.0, border),
            eframe::egui::StrokeKind::Inside,
        );
    }
    crate::ui::accessible(
        &response,
        eframe::egui::WidgetType::TextEdit,
        format_args!("{name} {draft}"),
    );

    ended(ui, id, &response, focused, stored, draft).and_then(|text| bounds.read(&text))
}

/// Draw a one-line text field holding `value`, and return what it holds on the frame it is
/// committed — Enter, or the field left — never on a keystroke. Escape puts back what was
/// there. The text scrolls inside the field rather than wrapping, so the row never grows.
///
/// A row's field, framed as [`number`]'s is on a row: `border_normal` at rest, `primary_muted`
/// under the pointer, `primary` while it has the keyboard. `hint` is what the field says while
/// what is typed is empty. A name a sender goes out under, which restarts the sender on every
/// commit.
#[allow(clippy::too_many_arguments)]
pub fn line(
    ui: &mut Ui,
    rect: Rect,
    name: impl crate::ui::Name,
    value: &str,
    hint: &str,
    hover: &str,
    theme: &Theme,
    zoom: f32,
) -> Option<String> {
    let id = ui.id().with(("line", &name));
    let focused = ui.memory(|m| m.has_focus(id));
    let stored = ui.data_mut(|d| d.get_temp::<String>(id));
    let mut draft = match (&stored, focused) {
        (Some(s), true) => s.clone(),
        _ => value.to_string(),
    };

    let radius = eframe::egui::CornerRadius::same(theme::RADIUS_SM);
    ui.painter().rect_filled(rect, radius, theme.well());
    crate::ui::surface::inner_shade(ui.painter(), rect, radius);
    let font = FontId::proportional(theme::font_size(theme::FONT_TINY, zoom));
    let row = ui.ctx().fonts_mut(|f| f.row_height(&font));
    let pad = Margin::symmetric(
        points(ROW_PAD_X * zoom),
        points((rect.height() - row) * 0.5),
    );
    let response = ui
        .scope_builder(eframe::egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            TextEdit::singleline(&mut draft)
                .id(id)
                .frame(Frame::NONE.inner_margin(pad))
                .font(font)
                .hint_text(hint)
                .text_color(theme.text_primary())
                .desired_width(rect.width())
                .clip_text(true)
                .show(ui)
        })
        .inner
        .response
        .response;

    let border = if response.has_focus() {
        theme.primary()
    } else if response.hovered() {
        theme.primary_muted()
    } else {
        theme.border_normal()
    };
    ui.painter().rect_stroke(
        rect,
        radius,
        eframe::egui::Stroke::new(1.0, border),
        eframe::egui::StrokeKind::Inside,
    );
    crate::ui::accessible(
        &response,
        eframe::egui::WidgetType::TextEdit,
        format_args!("{name} {draft}"),
    );
    let response = if response.has_focus() {
        response
    } else {
        response.on_hover_text(hover)
    };

    ended(ui, id, &response, focused, stored, draft)
}

/// What a one-line field holds on the frame it is committed: Enter, or the field left. Escape
/// drops what was typed. Until then the draft is kept for the next frame.
fn ended(
    ui: &Ui,
    id: eframe::egui::Id,
    response: &eframe::egui::Response,
    focused: bool,
    stored: Option<String>,
    draft: String,
) -> Option<String> {
    // What was being typed, if anything: this frame's draft while the field had the
    // keyboard, or the one it kept when the keyboard left between frames — a Tab away.
    let pending = if focused { Some(draft.clone()) } else { stored };
    if ui.input(|i| i.key_pressed(eframe::egui::Key::Escape)) {
        ui.data_mut(|d| d.remove::<String>(id));
        return None;
    }
    // A click anywhere else commits on the frame it lands, rather than on the next one where
    // egui reports the focus lost: the popup this field sits in may close on that same
    // click, and a field that is not drawn again is never told.
    let clicked_away =
        response.has_focus() && ui.input(|i| i.pointer.any_click()) && !response.contains_pointer();
    if (response.lost_focus() || clicked_away) && pending.is_some() {
        response.surrender_focus();
        ui.data_mut(|d| d.remove::<String>(id));
        return pending;
    }
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, draft));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::canvas;
    use eframe::egui::{Pos2, vec2};

    const PARAGRAPH: &str = "A note is a box of text on the canvas. It connects to nothing and \
        changes nothing, and it is sized by hand: a label beside one node, or a paragraph \
        across the top of a canvas that says what the patch does, where the camera goes in \
        and which fader to reach for when the chorus lands.\n\nZooming in or out must never \
        move a word from one line to the next.";

    /// The width of a value box at zoom 1 on a fresh node of `slug`, as the canvas lays it out.
    fn box_width(slug: &str) -> f32 {
        let mut g = crate::graph::Graph::new();
        let id = crate::nodes::add_to_graph(&mut g, slug, Pos2::ZERO).expect("a registry slug");
        let body = Rect::from_min_size(
            Pos2::ZERO,
            vec2(canvas::node_width(g.get(id).expect("the node")), 200.0),
        );
        canvas::row_block(body, canvas::Row::Value(0), 0.0, 100.0).width()
    }

    /// The room inside a box of lines' padding, on screen, for a box `width` points wide.
    fn box_room(width: f32, zoom: f32) -> f32 {
        (width - 2.0 * f32::from(pad_x(zoom))).max(0.0)
    }

    /// Each row's length in characters, newline included, which is where the lines break,
    /// and how wide the widest row is.
    fn breaks(ctx: &Context, width: f32, zoom: f32) -> (Vec<usize>, f32) {
        let galley = box_galley(
            ctx,
            PARAGRAPH,
            &FontFamily::Proportional,
            width * zoom,
            zoom,
            &[(usize::MAX, Color32::WHITE)],
            0.0,
        );
        let rows: Vec<usize> = galley
            .rows
            .iter()
            .map(|r| r.char_count_including_newline().0)
            .collect();
        assert_eq!(
            rows.iter().sum::<usize>(),
            PARAGRAPH.chars().count(),
            "the rows at zoom {zoom} hold every character once, so a caret maps onto them",
        );
        (rows, galley.size().x)
    }

    /// A box of lines breaks its text in the same places at every zoom of the canvas, and the
    /// text is never wider than the room inside the box's padding.
    #[test]
    fn a_box_of_lines_breaks_in_the_same_places_at_every_zoom() {
        let ctx = Context::default();
        // The fonts `apply` sets are the ones the frame after it lays text out in.
        for _ in 0..2 {
            let mut output = ctx.run_ui(eframe::egui::RawInput::default(), |ctx| {
                theme::apply(ctx, &Theme::default());
            });
            output.textures_delta.clear();
        }

        // The note's own box, the Text node's, and notes dragged to other widths.
        let widths = [box_width("note"), box_width("text")];
        for width in widths
            .into_iter()
            .chain((0..30).map(|i| 150.0 + i as f32 * 11.7))
        {
            let (at_one, _) = breaks(&ctx, width, 1.0);
            assert!(at_one.len() > 3, "the paragraph wraps in a {width} box");
            let mut zoom = canvas::MIN_ZOOM;
            while zoom <= canvas::MAX_ZOOM {
                let (rows, painted) = breaks(&ctx, width, zoom);
                let room = box_room(width * zoom, zoom);
                // A galley's size is rounded up to egui's own rounding of a point.
                assert!(
                    painted <= room + eframe::emath::GUI_ROUNDING,
                    "at zoom {zoom} a {width} box's text is {painted} wide in {room} of room",
                );
                assert_eq!(
                    rows, at_one,
                    "a {width} box breaks elsewhere at zoom {zoom}"
                );
                zoom += 0.0025;
            }
        }
    }

    /// The bundled examples' notes, and the first project's, show their whole text: each box is
    /// tall enough for its lines, which `scripts/examples/lib.py` counts without the font, and
    /// not so tall that the count is wrong the other way.
    #[test]
    fn every_bundled_note_shows_all_of_its_text() {
        let ctx = Context::default();
        for _ in 0..2 {
            let mut output = ctx.run_ui(eframe::egui::RawInput::default(), |ctx| {
                theme::apply(ctx, &Theme::default());
            });
            output.textures_delta.clear();
        }
        let spacing = ctx.global_style().spacing.extra_text_line_spacing;
        let mut wrong = Vec::new();
        let mut notes = 0;
        let files = crate::examples::EXAMPLES
            .iter()
            .map(|e| (e.title, e.file))
            .chain([("the first project", crate::examples::FIRST_PROJECT)]);
        for (title, json) in files {
            let file: serde_json::Value = serde_json::from_str(json).expect("a bundled file");
            let patches = file["patches"].as_array().into_iter().flatten();
            let all = std::iter::once(&file).chain(patches);
            for node in all.flat_map(|f| f["nodes"].as_array().expect("its nodes")) {
                if node["slug"] != "note" {
                    continue;
                }
                notes += 1;
                let mut g = crate::graph::Graph::new();
                let id = crate::nodes::add_to_graph(&mut g, "note", Pos2::ZERO).expect("a note");
                let note = g.get_mut(id).expect("the note");
                note.dragged_width = node["width"].as_f64().map(|w| w as f32);
                note.dragged_height = node["height"].as_f64().map(|h| h as f32);
                let text = node["values"]["text"]["Text"].as_str().expect("its text");
                let body = Rect::from_min_size(Pos2::ZERO, vec2(canvas::node_width(note), 4000.0));
                let width = canvas::row_block(body, canvas::Row::Value(0), 0.0, 100.0).width();
                let room = canvas::value_height(note, 0) - 2.0 * PAD_Y;
                let galley = box_galley(
                    &ctx,
                    text,
                    &FontFamily::Proportional,
                    width,
                    1.0,
                    &[(usize::MAX, Color32::WHITE)],
                    spacing,
                );
                let needs = galley.size().y;
                let line = needs / galley.rows.len() as f32;
                if needs > room || room - needs > 3.0 * line {
                    wrong.push(format!(
                        "{width} {} {title}: {needs} of text in {room}, a line {line}",
                        galley.rows.len()
                    ));
                }
            }
        }
        assert!(notes > 100, "{notes} notes");
        assert!(
            wrong.is_empty(),
            "{} of {notes}:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }
}
