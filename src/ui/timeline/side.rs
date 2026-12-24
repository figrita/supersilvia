// SPDX-License-Identifier: AGPL-3.0-or-later

//! The panel beside the picture: what the clips selected have to set, or with none selected the
//! timeline itself, or while a file is being made of it, how.
//!
//! Every row is a node's row, drawn by the same functions a little larger. Nothing in it moves
//! for what it reports: a row that has something to say later is there from the start.

mod clip;
mod length;
mod output;
mod patch;
mod speed;
mod words;

pub(super) use words::TEXT;

use super::viewer::Handles;
use super::{Desk, Drawn, View};
use crate::command::Command;
use crate::timeline::automation::Automations;
use crate::timeline::words::Ink;
use crate::timeline::{ClipId, Frames, Timeline};
use crate::ui::canvas::{CONTROL_ROW_PITCH, HEADING_HEIGHT, OPTION_ROW_PITCH, SELECT_HEIGHT};
use crate::ui::icon::{self, Icon};
use crate::ui::node_widget::{self, Keep, Select, SelectState};
use crate::ui::number::{self, NumberAction, NumberSpec};
use crate::ui::popup::Popup;
use crate::ui::theme::{self, Theme};
use crate::ui::{OpenControl, accessible, color, cursor, panel, press};
use eframe::egui::{
    Align2, CursorIcon, Key, Rect, ScrollArea, Sense, Stroke, Ui, WidgetType, pos2, vec2,
};
use std::collections::BTreeSet;
use std::sync::Arc;

/// The timeline's frame before a preset of Export changed it, and the one it made. Another frame
/// than that one is somebody's own.
#[derive(Debug, Clone, Copy)]
struct Reframed {
    was: (u32, u32),
    made: (u32, u32),
}

#[derive(Debug, Clone)]
pub(super) struct Side {
    /// The sections that are folded, by their names.
    folded: BTreeSet<&'static str>,
    /// The row whose list is down, or whose number has its menu up.
    list: Option<&'static str>,
    menu: Option<&'static str>,
    /// The popup of one of the Output's own rows, and whether the frame's size is being picked.
    open: Option<OpenControl>,
    sizing: bool,
    /// What was there under the press of the drag there is, for a number that is worked out from
    /// there.
    began: Option<Began>,
    /// The speed being turned, by a drag or by the wheel and the keys a little at a time.
    turning: Option<Turning>,
    /// The frame the playhead was on and those it has been sent to from here since, until it is
    /// on the last of them.
    sent: Vec<Frames>,
    /// What a preset of Export did to the frame.
    reframed: Option<Reframed>,
    /// What was selected the frame before.
    seen: BTreeSet<ClipId>,
}

impl Default for Side {
    fn default() -> Self {
        Self {
            folded: BTreeSet::from([clip::CROP]),
            list: None,
            menu: None,
            open: None,
            sizing: false,
            began: None,
            turning: None,
            sent: Vec::new(),
            reframed: None,
            seen: BTreeSet::new(),
        }
    }
}

/// A timeline before a change that is worked out from there, and the keys of its automation rows.
type Began = (Arc<Timeline>, Automations);

fn as_it_is(view: &View<'_>) -> Began {
    let keys = view.graph.automation_keys(view.node);
    (Arc::clone(view.timeline), keys)
}

/// A speed being turned. Every turn is worked out from where the first one was, for as long as
/// nothing else is done between them: a length rounded at each would come to another one.
#[derive(Debug, Clone)]
struct Turning {
    /// What was there and the playhead's frame before the first.
    from: Began,
    head: Frames,
    /// The same after the last.
    left: Option<(Began, Frames)>,
}

impl Side {
    /// Put away whatever list, menu or picker is up.
    fn shut(&mut self) {
        (self.list, self.menu, self.open, self.sizing) = (None, None, None, false);
    }
}

/// How much larger than a node at its own size the panel's rows are.
const ZOOM: f32 = 1.15;

/// A row's margin from the panel's sides, as a node's rows have it.
const LEFT: f32 = 12.0 * ZOOM;
const RIGHT: f32 = 8.0 * ZOOM;

impl Side {
    /// The speed being turned, which starts from here if none was.
    fn turning(&mut self, view: &View<'_>) -> &mut Turning {
        let head = self.head(view);
        self.turning.get_or_insert_with(|| Turning {
            from: as_it_is(view),
            head,
            left: None,
        })
    }

    /// Whether all is as the last turn of a speed left it.
    fn is_turning(&mut self, view: &View<'_>) -> bool {
        let head = self.head(view);
        let left = self.turning.as_ref().and_then(|t| t.left.as_ref());
        left.is_some_and(|(left, at)| *at == head && *left == as_it_is(view))
    }

    /// The frame the playhead is on, or is on its way to from here: it is there a pass or two
    /// after it was sent, and a number turned at every pass is not turned where it was.
    fn head(&mut self, view: &View<'_>) -> Frames {
        let now = view.timeline.fps.frame(view.head.at);
        match self.sent.iter().position(|at| *at == now) {
            Some(i) if self.sent.last() != Some(&now) => drop(self.sent.drain(..i)),
            _ => self.sent.clear(),
        }
        self.sent.last().copied().unwrap_or(now)
    }

    /// Send the playhead to this frame.
    fn send(&mut self, view: &View<'_>, to: Frames, out: &mut Drawn) {
        if self.head(view) == to {
            return;
        }
        if self.sent.is_empty() {
            self.sent.push(view.timeline.fps.frame(view.head.at));
        }
        self.sent.push(to);
        out.seek(view.timeline, to);
    }
}

impl Desk {
    /// Choose the clip of a new effect, with the handles that move it on the picture.
    pub(crate) fn choose_effect(&mut self, clip: ClipId) {
        self.selected = BTreeSet::from([clip]);
        self.viewer.handles = Handles::Move;
    }

    /// Choosing a clip leaves Export for what the clip has to set.
    pub(super) fn follow(&mut self) {
        if self.side.seen != self.selected {
            self.exporting &= self.selected.is_empty();
            self.side.seen.clone_from(&self.selected);
            self.side.turning = None;
        }
    }
}

pub(super) fn show(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, out: &mut Drawn) {
    let area = ui.max_rect();
    ui.painter().rect_filled(area, 0.0, view.theme.bg_primary());
    let edge = Stroke::new(1.0, view.theme.edge());
    ui.painter().vline(area.min.x + 0.5, area.y_range(), edge);
    if !ui.input(|i| i.pointer.any_down()) {
        desk.side.began = None;
        if !desk.side.is_turning(view) {
            desk.side.turning = None;
        }
    }
    // Not the one that a field in a popup was left with.
    if ui.input(|i| i.key_pressed(Key::Escape)) && !desk.rows.keyboard_elsewhere() {
        desk.side.shut();
    }
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let before = out.effects.commands.len();
    if desk.exporting {
        output::export(ui, desk, view, out);
    } else if desk.selected.is_empty() {
        output::timeline(ui, desk, view, out);
    } else {
        clip::show(ui, desk, view, out);
    }
    // A number that was typed is done with, so what turns it next is a step of its own.
    if number::typed_this_pass(ui.ctx()) {
        for command in &mut out.effects.commands[before..] {
            if let Command::EditTimeline { edit, .. } = command {
                edit.live = false;
            }
        }
    }
}

/// The panel's name in a bar as tall as the side panels' own, and what it is of at the far end.
fn title(ui: &mut Ui, name: &str, kind: &str, theme: &Theme) -> Rect {
    let size = vec2(ui.available_width(), panel::HEADER);
    let (bar, response) = ui.allocate_exact_size(size, Sense::hover());
    accessible(&response, WidgetType::Label, format_args!("{name} {kind}"));
    let painter = ui.painter();
    let small = node_widget::tiny(ZOOM);
    let end = pos2(bar.max.x - RIGHT, bar.center().y);
    let kind = painter.text(end, Align2::RIGHT_CENTER, kind, small, theme.text_muted());
    let font = theme::strong_font(theme::FONT_TITLE);
    let room = kind.min.x - 8.0 - bar.min.x - LEFT;
    let (name, _) = node_widget::fit_text(ui.ctx(), &font, name, room, Keep::Start);
    let at = pos2(bar.min.x + LEFT, bar.center().y);
    let ink = theme.text_primary();
    painter.text(at, Align2::LEFT_CENTER, name, font, ink);
    let seam = Stroke::new(1.0, theme.edge());
    painter.hline(bar.x_range(), bar.max.y - 0.5, seam);
    bar
}

/// What is under the title, which scrolls where it is taller than the panel.
fn scrolled(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .id_salt(name)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            add(ui);
            ui.add_space(8.0);
        });
}

impl Side {
    pub(super) fn unfold(&mut self, section: &'static str) {
        self.folded.remove(section);
    }
}

/// How a row of the panel is drawn.
#[derive(Clone, Copy)]
struct Rows<'a> {
    view: &'a View<'a>,
    /// Room kept at the end of every row, past its control.
    end: f32,
}

impl Rows<'_> {
    /// The next row's place, `tall` as a node measures it.
    fn band(ui: &mut Ui, tall: f32) -> Rect {
        let size = vec2(ui.available_width(), tall * ZOOM);
        ui.allocate_exact_size(size, Sense::hover()).0
    }

    /// The bar over a section, and whether what is under it is out.
    fn section(self, ui: &mut Ui, name: &'static str, side: &mut Side) -> bool {
        let strip = Self::band(ui, HEADING_HEIGHT);
        let open = !side.folded.contains(name);
        let called = format!("section {name}");
        let bar = crate::widgets::heading_bar(
            ui,
            strip,
            [0.0; 2],
            name,
            &called,
            open,
            ZOOM,
            self.view.theme,
        );
        if bar && open {
            side.folded.insert(name);
        } else if bar {
            side.folded.remove(name);
        }
        open
    }

    fn label(self, ui: &Ui, band: Rect, text: &str) {
        ui.painter().text(
            pos2(band.min.x + LEFT, band.center().y),
            Align2::LEFT_CENTER,
            text,
            node_widget::tiny(ZOOM),
            self.view.theme.text_secondary(),
        );
    }

    /// A color at the end of a row, by the row's name, and what it was changed to.
    fn swatch(
        self,
        ui: &mut Ui,
        side: &mut Side,
        band: Rect,
        (row, name): (&'static str, &str),
        Ink(ink): Ink,
    ) -> Option<Ink> {
        let size = vec2(number::WIDTH, number::HEIGHT) * ZOOM;
        let right = band.max.x - RIGHT - self.end;
        let slot = Rect::from_min_size(pos2(right - size.x, band.center().y - size.y * 0.5), size);
        let value = ink.map(|c| f32::from(c) / 255.0);
        let swatch = color::swatch(ui, slot, name, value, self.view.theme, true, false, ZOOM);
        cursor(&swatch, CursorIcon::PointingHand);
        if swatch.clicked() {
            side.list = (side.list != Some(row)).then_some(row);
        }
        if side.list != Some(row) {
            return None;
        }
        let at = slot.left_bottom();
        let (changed, away) = color::picker(ui, at, ("clip color", row), value, self.view.theme);
        if away && !swatch.clicked() {
            side.list = None;
        }
        changed.map(|v| Ink(v.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)))
    }

    /// A row that says something and has nothing to set, and its place.
    fn words(self, ui: &mut Ui, label: &str, words: &str) -> Rect {
        let band = Self::band(ui, OPTION_ROW_PITCH);
        self.label(ui, band, label);
        let response = ui.interact(band, ui.id().with(("words", label)), Sense::hover());
        accessible(
            &response,
            WidgetType::Label,
            format_args!("{label} {words}"),
        );
        let (font, room) = (node_widget::tiny(ZOOM), band.width() * 0.6);
        let (words, _) = node_widget::fit_text(ui.ctx(), &font, words, room, Keep::Start);
        ui.painter().text(
            pos2(band.max.x - RIGHT - self.end, band.center().y),
            Align2::RIGHT_CENTER,
            words,
            font,
            self.view.theme.text_primary(),
        );
        band
    }

    /// A number and what was done to it, and its row and its own place in it. A right-click opens
    /// its default, and a drag given up is put back.
    fn number(
        self,
        ui: &mut Ui,
        side: &mut Side,
        name: &str,
        spec: &NumberSpec,
        out: &mut Drawn,
    ) -> (Option<NumberAction>, Rect, Rect) {
        let band = Self::band(ui, CONTROL_ROW_PITCH);
        self.label(ui, band, spec.label);
        let size = vec2(number::WIDTH, number::HEIGHT) * ZOOM;
        let right = band.max.x - RIGHT - self.end;
        let slot = Rect::from_min_size(pos2(right - size.x, band.center().y - size.y * 0.5), size);
        let (theme, lock) = (self.view.theme, self.view.lock_cursor);
        let action = number::scrub(ui, slot, name, spec, theme, true, lock, ZOOM);
        let action = action.or_else(|| self.default_menu(ui, side, spec.label, slot));
        match action {
            Some(NumberAction::Cancel(_)) => out.effects.cancel_timeline = Some(self.view.node),
            Some(NumberAction::OpenRange) => side.menu = Some(spec.label),
            _ => {}
        }
        (action, band, slot)
    }

    /// What a right-click on a number opens: its default.
    fn default_menu(
        self,
        ui: &Ui,
        side: &mut Side,
        label: &'static str,
        slot: Rect,
    ) -> Option<NumberAction> {
        if side.menu != Some(label) {
            return None;
        }
        let menu = Popup::new(ui.id().with("number menu"), slot.left_bottom());
        let shown = menu.show(ui.ctx(), self.view.theme, |ui| {
            ui.selectable_label(false, "Default").clicked()
        });
        if shown.inner || shown.clicked_away {
            side.menu = None;
        }
        shown.inner.then_some(NumberAction::ResetAll)
    }

    /// One of a few, side by side. None is lit where the clips differ.
    fn segments(
        self,
        ui: &mut Ui,
        label: &str,
        name: &str,
        captions: &[&str],
        chosen: Option<usize>,
    ) -> Option<usize> {
        let band = Self::band(ui, OPTION_ROW_PITCH);
        self.label(ui, band, label);
        let wide = press::choice_width(ui.ctx(), captions, ZOOM);
        let tall = SELECT_HEIGHT * ZOOM;
        let right = band.max.x - RIGHT - self.end;
        let at = pos2(right - wide, band.center().y - tall * 0.5);
        let rect = Rect::from_min_size(at, vec2(wide, tall));
        let chosen = chosen.unwrap_or(usize::MAX);
        press::choice(ui, rect, captions, chosen, name, self.view.theme, ZOOM)
    }

    /// One of several, from a list. A dash where the clips differ.
    fn select(
        self,
        ui: &mut Ui,
        label: &'static str,
        side: &mut Side,
        choices: &[&str],
        chosen: Option<usize>,
    ) -> Option<usize> {
        let band = Self::band(ui, OPTION_ROW_PITCH);
        self.label(ui, band, label);
        let band = band.with_max_x(band.max.x - RIGHT - self.end);
        let room = band.width() * 0.6;
        self.list(ui, (band, room), label, side, choices, chosen)
    }

    /// The list of [`Self::select`], against the right of `band` and at most `room` wide.
    fn list(
        self,
        ui: &mut Ui,
        (band, room): (Rect, f32),
        label: &'static str,
        side: &mut Side,
        choices: &[&str],
        chosen: Option<usize>,
    ) -> Option<usize> {
        let shown = chosen.and_then(|i| choices.get(i).copied());
        let shown = shown.unwrap_or(number::MIXED);
        let open = side.list == Some(label);
        let select = Select {
            value: shown,
            keep: Keep::Start,
            state: if open {
                SelectState::Open
            } else {
                SelectState::Idle
            },
            fill: None,
        };
        // The button keeps a row's margin at its right.
        let band = band.with_max_x(band.max.x + RIGHT);
        let name = format!("choose {}", label.to_lowercase());
        let button =
            node_widget::select_button(ui, band, room, name, &select, self.view.theme, ZOOM);
        if button.clicked() {
            side.list = (!open).then_some(label);
        }
        if side.list != Some(label) {
            return None;
        }
        // By their places, since two can have one name.
        let places: Vec<String> = (0..choices.len()).map(|i| i.to_string()).collect();
        let places: Vec<&str> = places.iter().map(String::as_str).collect();
        let pairs = places.iter().copied().zip(choices.iter().copied());
        let pairs: Vec<(&str, &str)> = pairs.collect();
        let now = chosen.and_then(|i| places.get(i)).copied();
        let now = now.unwrap_or_default();
        let (at, wide) = (button.rect.left_bottom(), button.rect.width());
        let picked = node_widget::select_popup(ui, at, wide, now, &pairs, false, self.view.theme);
        if picked.dismissed && !button.clicked() {
            side.list = None;
        }
        picked.chosen?.parse().ok()
    }

    /// A button at the far end of a row, which does what the word says.
    fn button(self, ui: &mut Ui, band: Rect, word: &str, name: &str) -> bool {
        let wide = press::choice_width(ui.ctx(), &[word], ZOOM);
        let tall = SELECT_HEIGHT * ZOOM;
        let right = band.max.x - RIGHT - self.end;
        let at = pos2(right - wide, band.center().y - tall * 0.5);
        let rect = Rect::from_min_size(at, vec2(wide, tall));
        press::click(ui, rect, word, name, self.view.theme, ZOOM)
    }
}

/// What all of these are, or `None` where they differ.
fn same<T: PartialEq>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let first = all.next()?;
    all.all(|v| v == first).then_some(first)
}

/// A small mark that is a button, named and explained by what it does.
fn mark(ui: &Ui, rect: Rect, icon: Icon, name: &str, says: &str, theme: &Theme) -> bool {
    let button = ui.interact(rect, ui.id().with(("mark", name)), Sense::click());
    accessible(&button, WidgetType::Button, name);
    cursor(&button, CursorIcon::PointingHand);
    let ink = if button.hovered() {
        theme.text_primary()
    } else {
        theme.text_muted()
    };
    icon::paint(ui.painter(), rect, icon, ink);
    let clicked = button.clicked();
    button.on_hover_text(says);
    clicked
}
