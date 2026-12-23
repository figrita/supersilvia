// SPDX-License-Identifier: AGPL-3.0-or-later

//! A formula on its node: the box it is typed in, the foot under it, and the card of what it
//! can use.
//!
//! **The box** is [`text::edit`]'s, and hands over what is typed when the typing rests.
//!
//! **The foot** is two lines that are there whether or not they have anything to say, so
//! nothing moves. The first helps with what is at the caret, a word to finish with Tab or what
//! a function takes, and the second says what is wrong; either one alone has both lines.
//!
//! **The card** puts what is clicked in at the caret. It hangs in a popup with no way to the
//! box's draft, so it leaves the words in egui's memory ([`Insert`]) for the box to take on the
//! next frame.

use crate::formula::words::{self, Entry, Recipe};
use crate::formula::{Dialect, Hint, hint, spans};
use crate::graph::NodeId;
use crate::ui::context::NodeCtx;
use crate::ui::node_widget::{hover_with, tiny};
use crate::ui::text::{self, Field};
use crate::ui::theme::{self, Theme};
use crate::ui::{Effects, OpenControl, canvas};
use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, EventFilter, FontId, Id, Key, Modifiers, Pos2,
    Rangef, Rect, Response, Sense, Ui, Vec2, WidgetType,
    text::{CCursor, CCursorRange, LayoutJob, TextFormat},
    text_edit::TextEditState,
    vec2,
};
use std::ops::Range;

/// Between a formula's box and its foot, and between what the foot says and its button.
const GAP: f32 = 4.0;
/// The Functions button's width.
const FUNCTIONS_WIDTH: f32 = 60.0;

/// How long typing has to rest before a formula is handed over, in seconds: under it nobody has
/// stopped, and a shader linked for half a word is linked for nothing.
pub const PAUSE: f64 = 0.35;

/// Which formula.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Place {
    pub node: NodeId,
    pub key: &'static str,
}

/// What the card gives a formula's box.
#[derive(Debug, Clone)]
enum Insert {
    /// At the caret, with these bytes of it selected after.
    Here { text: String, select: Range<usize> },
    /// In place of all there is.
    Whole(&'static str),
}

impl Place {
    fn inbox(self) -> Id {
        Id::new(("formula-insert", self))
    }
}

/// A formula's row: its box, and the foot under it.
pub fn row(
    ui: &mut Ui,
    cx: &NodeCtx<'_>,
    fx: &mut Effects,
    open: &mut Option<OpenControl>,
    band: Rect,
    key: &'static str,
    rows: u8,
) {
    let (theme, zoom) = (cx.theme(), cx.zoom());
    let Some((formula, dialect)) = cx
        .node
        .values
        .get(key)
        .and_then(crate::graph::Value::formula)
        .zip(
            cx.node
                .def
                .value(key)
                .and_then(crate::nodes::ValueDef::dialect),
        )
    else {
        return;
    };
    let fault = formula.fault();
    let (box_rect, foot) = band.split_top_bottom_at_y(band.max.y - canvas::FORMULA_FOOT * zoom);
    let field = Field {
        value: formula.text(),
        placeholder: "",
        valid: fault.is_none(),
        rows,
        formula: Some(dialect),
        read_only: false,
        wrong: fault.map(|f| (f.start, f.end)).filter(|_| !formula.waits()),
    };
    let place = Place { node: cx.id, key };
    let typed = code(ui, box_rect, place, cx.control(key), field, theme, zoom);
    if let Some(text) = typed.text {
        fx.commands.push(crate::command::Command::SetFormula {
            node: cx.id,
            key,
            text,
        });
    }

    let foot = foot.with_min_y(foot.min.y + GAP * zoom);
    let (says, button) = foot.split_left_right_at_x(foot.max.x - FUNCTIONS_WIDTH * zoom);
    let button = button.with_max_y(button.min.y + canvas::SELECT_HEIGHT * zoom);
    let is_open = matches!(*open, Some(OpenControl::Functions { node, .. }) if node == cx.id);
    if functions_button(ui, cx, button, key, is_open).clicked() {
        *open = (!is_open).then(|| OpenControl::Functions {
            node: cx.id,
            key,
            at: cx.world(button.left_bottom()),
        });
    }

    let says = says.with_max_x(says.max.x - GAP * zoom);
    // While a word is being finished, that nothing is called by its beginning is no news.
    let finishing = matches!(&typed.hint, Some(Hint::Finish { start, .. })
        if fault.is_some_and(|f| f.start == *start));
    let fault = fault.filter(|_| !finishing).map(|fault| {
        if formula.text().trim().contains('\n') && !formula.waits() {
            format!("Line {}: {}", fault.line, fault.says)
        } else {
            fault.says.clone()
        }
    });
    let lines = if typed.hint.is_some() && fault.is_some() {
        let (top, bottom) = says.split_top_bottom_at_y(says.center().y);
        (top, bottom, 1)
    } else {
        (says, says, 2)
    };
    let (help, wrong, rows) = lines;
    if let Some(hint) = &typed.hint {
        let (job, plain) = help_job(hint, &tiny(zoom), rows, theme);
        let name = format!("{} hint {plain}", cx.control(key));
        say(ui, help, ("formula-hint", cx.id), job, rows, &name, plain);
    }
    if let Some(line) = fault {
        let job = LayoutJob::simple(line.clone(), tiny(zoom), theme.danger(), wrong.width());
        let name = format!("{} says {line}", cx.control(key));
        say(ui, wrong, ("formula-says", cx.id), job, rows, &name, line);
    }
}

fn functions_button(
    ui: &mut Ui,
    cx: &NodeCtx<'_>,
    rect: Rect,
    key: &'static str,
    is_open: bool,
) -> Response {
    let theme = cx.theme();
    let response = ui.interact(rect, ui.id().with(("functions", cx.id)), Sense::click());
    crate::ui::cursor(&response, CursorIcon::PointingHand);
    crate::ui::accessible(
        &response,
        WidgetType::Button,
        format_args!("{} functions", cx.control(key)),
    );
    crate::ui::field(
        ui.painter(),
        rect,
        if response.hovered() || is_open {
            theme.bg_hover()
        } else {
            theme.bg_interactive()
        },
        None,
        theme.edge(),
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "Functions",
        tiny(cx.zoom()),
        theme.text_primary(),
    );
    hover_with(response, || "Everything a formula can use".to_string())
}

/// Write `job` in `rect`, cut short past `rows` lines and whole on hover.
fn say(
    ui: &mut Ui,
    rect: Rect,
    id: (&'static str, NodeId),
    mut job: LayoutJob,
    rows: usize,
    name: &str,
    whole: String,
) {
    job.wrap.max_width = rect.width();
    job.wrap.max_rows = rows;
    let galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(rect.min, galley, Color32::PLACEHOLDER);
    let response = ui.interact(rect, ui.id().with(id), Sense::hover());
    crate::ui::accessible(&response, WidgetType::Label, name);
    hover_with(response, || whole);
}

/// The words that help at the caret, laid out for the foot and plain.
fn help_job(hint: &Hint, font: &FontId, rows: usize, theme: &Theme) -> (LayoutJob, String) {
    let mono = FontId::monospace(font.size);
    let mut job = LayoutJob::default();
    let mut add = |text: &str, font: &FontId, ink: Color32| {
        job.append(text, 0.0, TextFormat::simple(font.clone(), ink));
    };
    match hint {
        Hint::Finish { names, .. } => {
            add("Tab  ", font, theme.text_muted());
            for (i, name) in names.iter().enumerate() {
                let ink = if i == 0 {
                    theme.text_primary()
                } else {
                    theme.text_muted()
                };
                add(name, &mono, ink);
                add("  ", &mono, ink);
            }
        }
        Hint::Takes { usage, part, about } => {
            let parts = words::parts(usage);
            let lit = part.map(|p| parts[p.min(parts.len() - 1)].clone());
            let lit = lit.unwrap_or(0..usage.len());
            add(&usage[..lit.start], &mono, theme.text_muted());
            add(&usage[lit.clone()], &mono, theme.text_primary());
            add(&usage[lit.end..], &mono, theme.text_muted());
            add(if rows > 1 { "\n" } else { "  " }, font, theme.text_muted());
            add(about, font, theme.text_muted());
        }
    }
    let plain = job.text.trim().replace('\n', "  ");
    (job, plain)
}

/// What a formula's box reports.
struct Typed {
    /// What it holds, on the frame that is handed over.
    text: Option<String>,
    /// What would help at the caret, while the box has the keyboard.
    hint: Option<Hint>,
}

/// The box, and what it holds once the typing pauses, the box is left, or a shortcut is about
/// to act on the document.
///
/// Until then the box holds a draft nothing else has heard of, so a formula half typed is
/// neither a mistake nor a shader.
fn code(
    ui: &mut Ui,
    rect: Rect,
    place: Place,
    name: impl crate::ui::Name,
    field: Field<'_>,
    theme: &Theme,
    zoom: f32,
) -> Typed {
    let id = ui.id().with(("code", &name));
    let field_id = text::field_id(ui, &name);
    let now = ui.input(|i| i.time);
    let dialect = field.formula.unwrap_or(Dialect::Number);
    let mut edited = put_in(ui, field_id, place, field.value, dialect);
    if let Some(typed) = text::edit(ui, rect, name, field, theme, zoom).text {
        edited = Some(typed);
    }
    if let Some(typed) = edited {
        ui.data_mut(|d| d.insert_temp(id, (typed, now)));
    }

    let focused = ui.memory(|m| m.has_focus(field_id));
    let hint = focused
        .then(|| at_caret(ui, field_id, field.value, dialect))
        .flatten();
    if matches!(hint, Some(Hint::Finish { .. })) {
        // Tab is the box's while there is a word to finish, and goes to the next control
        // otherwise.
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: false,
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(field_id, filter));
    }

    let Some((typed, since)) = ui.data(|d| d.get_temp::<(String, f64)>(id)) else {
        return Typed { text: None, hint };
    };
    let left = since + PAUSE - now;
    let shortcut = ui.input(|i| {
        i.modifiers.command
            && i.events
                .iter()
                .any(|e| matches!(e, eframe::egui::Event::Key { pressed: true, .. }))
    });
    if left > 0.0 && !shortcut && focused {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(left));
        return Typed { text: None, hint };
    }
    ui.data_mut(|d| d.remove::<(String, f64)>(id));
    Typed {
        text: Some(typed),
        hint,
    }
}

/// What the box holds and the bytes of it that are selected, or where its caret is.
fn draft(ui: &Ui, id: Id, value: &str) -> (String, Range<usize>) {
    let draft = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| value.to_string());
    let byte = |c: usize| {
        draft
            .char_indices()
            .nth(c)
            .map_or(draft.len(), |(at, _)| at)
    };
    let at = TextEditState::load(ui.ctx(), id)
        .and_then(|state| state.cursor.char_range())
        .map_or(draft.len()..draft.len(), |range| {
            let [from, to] = range.sorted_cursors();
            byte(from.index.0)..byte(to.index.0)
        });
    (draft, at)
}

fn at_caret(ui: &Ui, id: Id, value: &str, dialect: Dialect) -> Option<Hint> {
    let (draft, at) = draft(ui, id, value);
    hint(&draft, at.end, dialect)
}

/// Put in what the card gave, or the word Tab finishes, before the box draws. What the box then
/// holds, if anything was.
fn put_in(ui: &mut Ui, id: Id, place: Place, value: &str, dialect: Dialect) -> Option<String> {
    let insert = ui.data_mut(|d| {
        let insert = d.get_temp::<Insert>(place.inbox());
        d.remove::<Insert>(place.inbox());
        insert
    });
    let tab = || {
        ui.memory(|m| m.has_focus(id))
            && ui.input(|i| i.key_pressed(Key::Tab) && !i.modifiers.any())
    };
    let (draft, selected) = if let Some(insert) = insert {
        let (draft, at) = draft(ui, id, value);
        placed(&draft, at, &insert)
    } else if tab() {
        let (mut draft, at) = draft(ui, id, value);
        let Some(Hint::Finish { start, end, names }) = hint(&draft, at.end, dialect) else {
            return None;
        };
        ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab));
        let mut name = names.into_iter().next()?;
        if words::entries(dialect).any(|e| e.is_function() && e.names.contains(&name.as_str())) {
            name.push('(');
        }
        draft.replace_range(start..end, &name);
        let caret = start + name.len();
        (draft, caret..caret)
    } else {
        return None;
    };
    let chars = |byte: usize| CCursor::new(draft[..byte].chars().count());
    let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(
        chars(selected.start),
        chars(selected.end),
    )));
    state.store(ui.ctx(), id);
    ui.memory_mut(|m| m.request_focus(id));
    ui.data_mut(|d| d.insert_temp(id, draft.clone()));
    Some(draft)
}

/// `draft` with `insert` where `at` is, and what is selected after. After a value with nothing
/// between, it is added to it: two values side by side are a mistake nobody asked for.
fn placed(draft: &str, at: Range<usize>, insert: &Insert) -> (String, Range<usize>) {
    match insert {
        Insert::Whole(text) => (text.to_string(), text.len()..text.len()),
        Insert::Here { text, select } => {
            let before = &draft[..at.start];
            let line = before.rsplit('\n').next().unwrap_or(before).trim_end();
            let ends_a_value = line.ends_with(|c: char| c.is_ascii_alphanumeric() || c == ')');
            let link = match ends_a_value && at.is_empty() {
                true if before.ends_with(' ') => "+ ",
                true => " + ",
                false => "",
            };
            let start = at.start + link.len();
            let whole = format!("{before}{link}{text}{}", &draft[at.end..]);
            (whole, start + select.start..start + select.end)
        }
    }
}

/// A line of the card, and the widest a column of them is.
const LINE: f32 = 17.0;
const COLUMN: f32 = 190.0;
/// Between two columns, and over a heading that is not a column's first.
const GUTTER: f32 = 10.0;
/// The most lines in a column, headings counted.
const LINES: usize = 18;

/// The card a formula's Functions button opens: every name and function its node has, all on
/// it at once, and formulas to start from. A click puts one in at the caret. The strip along
/// the bottom says what the one under the pointer does. True once a click landed away from it.
///
/// `at` is the button's corner and `node` how far across the screen the node goes: the card
/// hangs from the one where there is room, and stands beside the other where there is not, so
/// the box it writes in is never under it.
pub fn card(
    ui: &mut Ui,
    at: Pos2,
    node: Rangef,
    to: Place,
    dialect: Dialect,
    theme: &Theme,
) -> bool {
    let mut columns: Vec<Vec<(&str, Vec<&'static Entry>)>> = vec![Vec::new()];
    let mut lines = 0;
    for group in words::GROUPS {
        let entries: Vec<_> = group.entries.iter().filter(|e| e.is_for(dialect)).collect();
        if entries.is_empty() {
            continue;
        }
        if lines + 1 + entries.len() > LINES {
            columns.push(Vec::new());
            lines = 0;
        }
        lines += 1 + entries.len();
        columns
            .last_mut()
            .expect("there is always one")
            .push((group.title, entries));
    }

    let width = columns.len() as f32 * (COLUMN + GUTTER);
    let at = beside(at, node, vec2(width, HEIGHT), ui.ctx().content_rect());
    let shown =
        crate::ui::popup::Popup::new(ui.id().with("functions"), at).show(ui.ctx(), theme, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.spacing_mut().interact_size.y = LINE;
            let mut chosen = None;
            let mut about = None;
            ui.horizontal_top(|ui| {
                for (i, column) in columns.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(GUTTER);
                    }
                    ui.vertical(|ui| {
                        ui.set_width(COLUMN);
                        for (i, (title, entries)) in column.iter().enumerate() {
                            if i > 0 {
                                ui.add_space(GUTTER);
                            }
                            heading(ui, title, theme);
                            for entry in entries {
                                entry_line(ui, entry, dialect, theme, &mut chosen, &mut about);
                            }
                        }
                    });
                }
            });
            ui.add_space(GUTTER);
            heading(ui, "Start from one of these", theme);
            ui.horizontal(|ui| {
                ui.add_space(PAD);
                for recipe in words::RECIPES.iter().filter(|r| r.dialect == dialect) {
                    recipe_button(ui, recipe, theme, &mut chosen, &mut about);
                }
            });
            ui.add_space(GUTTER * 0.5);
            strip(ui, about.as_deref(), theme);
            chosen
        });
    if let Some(insert) = shown.inner {
        ui.data_mut(|d| d.insert_temp(to.inbox(), insert));
        ui.ctx().request_repaint();
    }
    shown.clicked_away
}

/// How tall the card is, near enough to know whether it fits.
const HEIGHT: f32 = LINES as f32 * LINE + 110.0;

/// Where a card of `size` goes: at `at`, or beside `node` where it would not fit under it.
fn beside(at: Pos2, node: Rangef, size: Vec2, screen: Rect) -> Pos2 {
    if at.y + size.y <= screen.max.y {
        return at;
    }
    let y = (screen.max.y - size.y).max(screen.min.y);
    if node.max + GUTTER + size.x <= screen.max.x {
        Pos2::new(node.max + GUTTER, y)
    } else if node.min - GUTTER - size.x >= screen.min.x {
        Pos2::new(node.min - GUTTER - size.x, y)
    } else {
        at
    }
}

fn heading(ui: &mut Ui, title: &str, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(COLUMN, LINE), Sense::hover());
    ui.painter().text(
        rect.left_center() + vec2(PAD, 0.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(theme::FONT_TINY),
        theme.text_muted(),
    );
}

/// The room at each side of a word on the card.
const PAD: f32 = 4.0;

/// One thing on the card that can be clicked: `text` in its inks.
fn word(ui: &mut Ui, text: &str, width: f32, dialect: Dialect, theme: &Theme) -> Response {
    let font = FontId::monospace(theme::FONT_TINY);
    let mut job = LayoutJob::default();
    for span in spans(text, dialect) {
        let ink = theme.formula(span.ink);
        job.append(
            &text[span.start..span.end],
            0.0,
            TextFormat::simple(font.clone(), ink),
        );
    }
    let galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
    let width = if width > 0.0 {
        width
    } else {
        galley.size().x + 2.0 * PAD
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, LINE), Sense::click());
    crate::ui::cursor(&response, CursorIcon::PointingHand);
    if response.hovered() || response.has_focus() {
        let round = CornerRadius::same(theme::RADIUS_SM);
        ui.painter().rect_filled(rect, round, theme.bg_hover());
    }
    let at = rect.left_center() + vec2(PAD, -galley.size().y * 0.5);
    ui.painter().galley(at, galley, theme.text_primary());
    response
}

/// An entry's line: a function as it is used, and names that hold something side by side.
fn entry_line(
    ui: &mut Ui,
    entry: &'static Entry,
    dialect: Dialect,
    theme: &Theme,
    chosen: &mut Option<Insert>,
    about: &mut Option<String>,
) {
    let mut one = |ui: &mut Ui, text: String, width: f32, select: Range<usize>| {
        let response = word(ui, &text, width, dialect, theme);
        crate::ui::accessible(&response, WidgetType::Button, &text);
        if response.hovered() || response.has_focus() {
            *about = Some(entry.about.to_string());
        }
        if response.clicked() {
            *chosen = Some(Insert::Here { text, select });
        }
    };
    if entry.is_function() {
        let text = entry.call(entry.names[0]);
        // The first part is what changes most, so it is selected: type over it, or click
        // another function to put that inside.
        let select = words::parts(&text)
            .into_iter()
            .next()
            .unwrap_or(text.len()..text.len());
        one(ui, text, COLUMN, select);
    } else {
        ui.horizontal(|ui| {
            for name in entry.names {
                one(ui, (*name).to_string(), 0.0, name.len()..name.len());
            }
        });
    }
}

fn recipe_button(
    ui: &mut Ui,
    recipe: &'static Recipe,
    theme: &Theme,
    chosen: &mut Option<Insert>,
    about: &mut Option<String>,
) {
    let font = FontId::proportional(theme::FONT_TINY);
    let galley = ui
        .painter()
        .layout_no_wrap(recipe.name.to_string(), font, theme.text_primary());
    let size = vec2(galley.size().x + 4.0 * PAD, canvas::SELECT_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    ui.add_space(PAD);
    crate::ui::cursor(&response, CursorIcon::PointingHand);
    crate::ui::accessible(
        &response,
        WidgetType::Button,
        format_args!("start from {}", recipe.name),
    );
    let lit = response.hovered() || response.has_focus();
    let ground = if lit {
        theme.bg_hover()
    } else {
        theme.bg_interactive()
    };
    crate::ui::field(ui.painter(), rect, ground, None, theme.edge());
    let at = rect.center() - galley.size() * 0.5;
    ui.painter().galley(at, galley, theme.text_primary());
    if lit {
        *about = Some(format!(
            "{}. Takes the place of what is there; Undo brings it back.",
            recipe.about
        ));
    }
    if response.clicked() {
        *chosen = Some(Insert::Whole(recipe.text));
    }
}

/// The strip along the bottom: what the thing under the pointer does, or how a formula is
/// written while there is none.
fn strip(ui: &mut Ui, about: Option<&str>, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.min_rect().width(), LINE * 2.0), Sense::hover());
    let font = FontId::proportional(theme::FONT_TINY);
    let at = rect.left_top() + vec2(PAD, 2.0);
    let how = "r = length(x, y) names a value for the lines after it. The last line is the \
               result.\n+ - * / ^ %   < > == and or not   // a remark";
    let (text, ink) = match about {
        Some(about) => (about, theme.text_primary()),
        None => (how, theme.text_muted()),
    };
    ui.painter().text(at, Align2::LEFT_TOP, text, font, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here(text: &str) -> Insert {
        let select = words::parts(text).into_iter().next().unwrap_or(0..0);
        Insert::Here {
            text: text.to_string(),
            select,
        }
    }

    #[test]
    fn the_card_never_covers_its_box_where_there_is_room_beside_it() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 900.0));
        let size = vec2(800.0, 400.0);
        let put = |x, y, from, to| beside(Pos2::new(x, y), Rangef::new(from, to), size, screen);
        assert_eq!(put(500.0, 300.0, 300.0, 560.0), Pos2::new(500.0, 300.0));
        assert_eq!(put(500.0, 700.0, 300.0, 560.0), Pos2::new(570.0, 500.0));
        assert_eq!(put(1200.0, 700.0, 1000.0, 1260.0), Pos2::new(190.0, 500.0));
    }

    /// What is put in leaves a formula that works, and its first part ready to type over.
    #[test]
    fn a_function_goes_in_at_the_caret() {
        let put = |draft: &str, at: Range<usize>, text: &str| {
            let (whole, selected) = placed(draft, at, &here(text));
            let part = whole[selected].to_string();
            (whole, part)
        };
        let is = |whole: &str, part: &str| (whole.to_string(), part.to_string());
        assert_eq!(put("", 0..0, "abs(a)"), is("abs(a)", "a"));
        assert_eq!(put("a + b", 5..5, "abs(a)"), is("a + b + abs(a)", "a"));
        assert_eq!(put("a * ", 4..4, "abs(a)"), is("a * abs(a)", "a"));
        assert_eq!(put("a\n", 2..2, "abs(a)"), is("a\nabs(a)", "a"));
        assert_eq!(
            put("sin(a * tau)", 4..11, "abs(a)"),
            is("sin(abs(a))", "a"),
            "one inside another"
        );
        let (whole, _) = placed("a + b", 0..0, &Insert::Whole("x"));
        assert_eq!(whole, "x");
    }
}
