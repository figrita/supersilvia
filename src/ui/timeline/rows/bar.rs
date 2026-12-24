// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bar over the ruler: play, where it is, what a cut and a catch do, how closely the rows
//! are looked at, and Export. The time is also where one is typed.
//!
//! **Nothing on it moves.** The time, the length and the rate are laid out for the widest they come
//! to. A bar too narrow for all of it leaves out the meter first, then the length, then the buttons
//! that add something, those with a key of their own before a color and an effect, and with the last
//! of them the zooms, which `Ctrl` and the wheel do as well. The voice's goes last: a recording is
//! stopped there.

use super::super::voice;
use super::acts::Acts;
use super::lay::{BAR, Lay};
use super::{Named, Rename, keys, rename_field, time};
use crate::timeline::layer::Beneath;
use crate::ui::icon::{self, Icon};
use crate::ui::menu::{self, said};
use crate::ui::surface::{self, RaisedButton};
use crate::ui::theme;
use eframe::egui::{
    Align, Atom, Button, CursorIcon, Id, Key, KeyboardShortcut, Layout, Rect, Response, Sense,
    Stroke, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, vec2,
};

/// The width of the bar under which the meter goes, first of all.
const METERED: f32 = 1080.0;

/// The width of the bar under which the length, the captions, the words, the color, the effect with
/// the zoom, and the voice are left out.
const NARROW: f32 = 960.0;
const CAPTIONED: f32 = 880.0;
const WORDED: f32 = 800.0;
const COLORED: f32 = 740.0;
const LEAST: f32 = 675.0;
const VOICED: f32 = 480.0;

pub(super) fn show(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>) {
    let theme = acts.view.theme;
    ui.painter().rect_filled(lay.bar, 0.0, theme.bg_primary());
    ui.painter().hline(
        lay.bar.x_range(),
        lay.bar.max.y - 0.5,
        Stroke::new(1.0, theme.edge()),
    );
    let inner = lay
        .bar
        .shrink2(vec2(8.0, 0.0))
        .with_max_y(lay.bar.max.y - 1.0);
    let wide = lay.bar.width();
    let mut left = child(ui, inner, Layout::left_to_right(Align::Center));
    if acts.view.render.is_some() {
        left.disable();
    }
    transport(&mut left, acts, wide);
    left.add_space(4.0);
    editing(&mut left, acts, wide);
    let mut right = child(ui, inner, Layout::right_to_left(Align::Center));
    export(&mut right, acts);
    right.add_space(6.0);
    let shown = acts.desk.picture;
    let does = if shown {
        "Hide the picture"
    } else {
        "Show the picture"
    };
    if switch(&mut right, Icon::Above, (does, does), shown).clicked() {
        acts.desk.picture = !shown;
        // What makes a file is beside the picture, and goes with it.
        acts.desk.exporting &= !shown;
    }
    if wide >= LEAST {
        right.add_space(8.0);
        zoom(&mut right, acts);
    }
    if wide >= METERED {
        right.add_space(10.0);
        meter(&mut right, acts);
    }
}

/// How wide the meter is, and how thick each side of it.
const METER: Vec2 = vec2(110.0, 5.0);

/// The least a meter shows and the most, in decibels of full.
const DECIBELS: (f32, f32) = (-48.0, 6.0);

/// How loud the mix is, the left over the right: along the wave's color up to full, and red past
/// it. It has its place whether or not there is a sound.
fn meter(ui: &mut Ui, acts: &Acts<'_, '_>) {
    let (theme, loud) = (acts.view.theme, acts.view.loud);
    let height = ui.spacing().interact_size.y;
    let (rect, response) = ui.allocate_exact_size(vec2(METER.x, height), Sense::hover());
    let along = |level: f32| {
        let (least, most) = DECIBELS;
        let decibels = 20.0 * level.max(1e-6).log10();
        rect.min.x + ((decibels - least) / (most - least)).clamp(0.0, 1.0) * rect.width()
    };
    let (full, ink) = (along(1.0).round(), super::clips::wave_ink(theme));
    let painter = ui.painter();
    for (level, y) in loud.sides.iter().zip([-1.0 - METER.y, 1.0]) {
        let y = rect.center().y + y;
        let bar = Rect::from_x_y_ranges(rect.x_range(), y..=y + METER.y);
        painter.rect_filled(bar, 0.0, theme.well());
        let to = along(*level);
        painter.rect_filled(bar.with_max_x(to.min(full)), 0.0, ink);
        if to > full {
            let past = bar.with_min_x(full).with_max_x(to);
            painter.rect_filled(past, 0.0, theme.danger());
        }
    }
    let past = loud.is_over();
    let stroke = if past {
        Stroke::new(2.0, theme.danger())
    } else {
        Stroke::new(1.0, theme.text_muted())
    };
    painter.vline(full, rect.center().y - 8.0..=rect.center().y + 8.0, stroke);
    response.widget_info(|| {
        let said = if past { "Level, too loud" } else { "Level" };
        WidgetInfo::labeled(WidgetType::ProgressIndicator, true, said)
    });
    response.on_hover_text("How loud it is. Past the line it is turned down to fit.");
    // It falls after the last of the sound, with nothing else on the tab moving.
    if loud.sides != [0.0; 2] || past {
        ui.ctx().request_repaint();
    }
}

fn child(ui: &mut Ui, rect: Rect, layout: Layout) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing.x = 4.0;
    child.spacing_mut().interact_size.y = BAR - 10.0;
    child
}

fn transport(ui: &mut Ui, acts: &mut Acts<'_, '_>, wide: f32) {
    let ctx = ui.ctx().clone();
    let start = format!("Go to the start ({})", said(&ctx, &keys::TO_START));
    let to_start = |ui: &mut Ui| button(ui, Icon::ToStart, "Go to the start", &start);
    if while_open(ui, acts, to_start).clicked() {
        acts.seek(0);
    }
    let (icon, does) = if acts.goes() {
        (Icon::Pause, "Pause")
    } else {
        (Icon::TriangleRight, "Play")
    };
    let tip = format!("{does} ({})", said(&ctx, &keys::PLAY));
    if button(ui, icon, does, &tip).clicked() {
        acts.play_pause();
    }
    let looping = acts.view.timeline.looping;
    let round = |ui: &mut Ui| switch(ui, Icon::Repeat, ("Loop", "Loop"), looping);
    if while_open(ui, acts, round).clicked() {
        acts.loop_on();
    }
    ui.add_space(6.0);
    readout(ui, acts, wide);
}

/// Where the playhead is, and how long it all is. A click on where it is types where it goes.
fn readout(ui: &mut Ui, acts: &mut Acts<'_, '_>, wide: f32) {
    let theme = acts.view.theme;
    let timeline = acts.view.timeline;
    let now = time::stamp(acts.head(), timeline.fps);
    let long = time::stamp(timeline.end(), timeline.fps);
    let font = theme::ui_font(theme::FONT_BASE + 1.0);
    let small = theme::ui_font(theme::FONT_BASE - 1.0);
    // As wide as the longer of the two with any digits, so neither moves the other or what is
    // after them.
    let ctx = ui.ctx().clone();
    let widest = |text: &str, font: &eframe::egui::FontId| {
        let nought = ctx.fonts_mut(|f| f.glyph_width(font, '0'));
        nought * text.len() as f32
    };
    let room = now.len().max(long.len());
    let first = widest(&"0".repeat(room), &font);
    let height = ui.spacing().interact_size.y;
    let (rect, response) = ui.allocate_exact_size(vec2(first, height), Sense::click());
    if acts.desk.rows.is_renaming(Named::Time) {
        // The field has a margin, so the time in it is where it was. Nothing after it moves.
        let field = rect.expand2(vec2(4.0, 0.0));
        let mut over = ui.new_child(UiBuilder::new().max_rect(field));
        let typed = rename_field(&mut over, field, acts.desk);
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let typed = typed.filter(|_| enter);
        if let Some(to) = typed.and_then(|text| time::read(&text, timeline.fps)) {
            acts.seek(to);
        }
    } else {
        response.widget_info(|| {
            let said = format!("Time {now} of {long}");
            WidgetInfo::labeled(WidgetType::Button, acts.open(), said)
        });
        let left = eframe::egui::Align2::LEFT_CENTER;
        let ink = theme.text_primary();
        ui.painter().text(rect.left_center(), left, &now, font, ink);
        if acts.open() {
            crate::ui::cursor(&response, CursorIcon::Text);
            if response.clicked() {
                acts.desk.rows.rename = Some(Rename::over(Named::Time, now));
            }
        }
    }
    if wide >= NARROW {
        let of = format!("/ {long}");
        let (_, rect) = ui.allocate_space(vec2(widest(&of, &small), height));
        ui.painter().text(
            rect.left_center(),
            eframe::egui::Align2::LEFT_CENTER,
            &of,
            small.clone(),
            theme.text_muted(),
        );
    }
    // Where it says how fast it goes, which is here and empty where it goes at once.
    let size = vec2(widest("-8x", &small), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let rate = acts.rate();
    if !matches!(rate, 0 | 1) {
        let said = format!("{rate}x");
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &said));
        let ink = theme.text_primary();
        let at = eframe::egui::Align2::LEFT_CENTER;
        ui.painter().text(rect.left_center(), at, &said, small, ink);
    }
}

/// A button that does nothing while the timeline may not change. Play and the voice's own stop what
/// is being recorded.
fn while_open<R>(ui: &mut Ui, acts: &Acts<'_, '_>, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_enabled_ui(acts.open(), add).inner
}

fn editing(ui: &mut Ui, acts: &mut Acts<'_, '_>, wide: f32) {
    let (open, recording) = (acts.open(), acts.view.voice.now.is_some());
    // A recording can be stopped here on a bar of any width, in the others' place where there is no
    // room for it: they do nothing meanwhile.
    if wide >= VOICED || !recording {
        ui.add_enabled_ui(open, |ui| tools(ui, acts, wide));
    }
    if wide >= VOICED || recording {
        voice::button(ui, acts.view, acts.out);
    }
}

fn tools(ui: &mut Ui, acts: &mut Acts<'_, '_>, wide: f32) {
    let ctx = ui.ctx().clone();
    let edges = "Catch on edges";
    let tip = format!("{edges} ({})", said(&ctx, &keys::CATCH));
    let magnet = switch(ui, Icon::Magnet, (edges, &tip), acts.desk.catching);
    let magnet = magnet.on_hover_text("Hold Shift in a drag to pass them by");
    if magnet.clicked() {
        acts.catch();
    }
    let rippling = acts.desk.rippling();
    let tip = format!(
        "Ripple: what comes after an edit moves with it ({})",
        said(&ctx, &keys::RIPPLE)
    );
    if switch(ui, Icon::Ripple, ("Ripple", &tip), rippling).clicked() {
        acts.ripple();
    }
    let tip = format!("Cut at the playhead ({})", said(&ctx, &keys::CUT));
    if button(ui, Icon::Cut, "Cut at the playhead", &tip).clicked() {
        acts.cut();
    }
    let add = |ui: &mut Ui, name: &str, does: &str, key: Option<&KeyboardShortcut>| {
        let add = |ui: &mut Ui| icon::labeled(ui, Icon::Plus, name, None, true);
        let button = surface::on_raised(ui, add, |r| r);
        crate::ui::pointing(&button);
        // The panel has a fold of the same word, so it is named by what it does.
        let enabled = ui.is_enabled();
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, does));
        let tip = key.map_or(does.to_owned(), |key| {
            format!("{does} ({})", said(&ctx, key))
        });
        button.on_hover_text(tip).clicked()
    };
    if wide >= WORDED && add(ui, "Text", "Text at the playhead", Some(&keys::TEXT)) {
        acts.add_text();
    }
    let line = "A line of captions at the playhead";
    if wide >= CAPTIONED && add(ui, "Captions", line, Some(&keys::LINE)) {
        acts.add_line();
    }
    // These have no key, so they are the last of them to go.
    if wide >= COLORED && add(ui, "Color", "A color at the playhead", None) {
        acts.add_color();
    }
    let effect = "An effect over what is at the playhead";
    if wide >= LEAST && add(ui, "Effect", effect, None) {
        let over = Beneath {
            clicked: None,
            at: acts.head(),
        };
        acts.desk.add_effect(ui.ctx(), over);
    }
}

/// From the right: fit, in, out.
fn zoom(ui: &mut Ui, acts: &mut Acts<'_, '_>) {
    let ctx = ui.ctx().clone();
    for (icon, name, key, step) in [
        (
            Icon::Fit,
            "Fit the whole timeline",
            keys::FIT,
            menu::Zoom::Actual,
        ),
        (Icon::Plus, "Zoom in", keys::CLOSER, menu::Zoom::In),
        (Icon::Minus, "Zoom out", keys::WIDER, menu::Zoom::Out),
    ] {
        let tip = format!("{name} ({})", said(&ctx, &key));
        if button(ui, icon, name, &tip).clicked() {
            acts.desk.zoom(step);
        }
    }
}

fn export(ui: &mut Ui, acts: &mut Acts<'_, '_>) {
    // Not of a timeline a voice is being recorded onto, which has no end yet.
    let ready = acts.view.timeline.end() > 0 && acts.view.voice.now.is_none();
    let export = ui.raised_main(ready, Button::new("Export…"));
    crate::ui::pointing(&export);
    if export.clicked() {
        acts.desk.exporting = true;
    }
}

fn button(ui: &mut Ui, icon: Icon, name: &str, tip: &str) -> Response {
    let response = icon::button(ui, icon, name);
    crate::ui::pointing(&response);
    response.on_hover_text(tip)
}

/// A button that is on or off, lit while it is on: what it is called, and what its tooltip says.
fn switch(ui: &mut Ui, icon: Icon, (name, tip): (&str, &str), on: bool) -> Response {
    let high = ui.spacing().interact_size.y;
    let pad = ui.spacing().button_padding;
    let atom = vec2((high - 2.0 * pad.x).max(0.0), (high - 2.0 * pad.y).max(0.0));
    let button = Button::new(Atom::custom(Id::new("icon"), atom)).min_size(vec2(high, high));
    let response = if on {
        ui.raised_main(true, button)
    } else {
        ui.raised_enabled(true, button)
    };
    let theme = theme::of(ui.ctx());
    let ink = if on || response.hovered() {
        theme.text_primary()
    } else {
        theme.text_muted()
    };
    let side = Vec2::splat(response.rect.height() - 2.0 * pad.y);
    let at = Rect::from_center_size(response.rect.center(), side);
    icon::paint(ui.painter(), at, icon, ink);
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, enabled, on, name));
    crate::ui::pointing(&response);
    response.on_hover_text(tip)
}
