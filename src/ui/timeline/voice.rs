// SPDX-License-Identifier: AGPL-3.0-or-later

//! Recording a voice, as the bar and the menu of an empty place on a row of sounds offer it: what
//! from, and the button that starts it, which is where it is stopped.
//!
//! **Opening the menu listens to nothing**, and neither does choosing an input in it.

use super::{Drawn, View};
use crate::ui::icon::{self, Icon};
use crate::ui::menu;
use crate::ui::surface;
use eframe::egui::{
    Align2, Button, Popup, PopupCloseBehavior, RadioButton, Rect, RichText, Ui, Vec2, WidgetInfo,
    WidgetType, pos2, vec2,
};

/// What a voice is recorded from, and the one being recorded.
#[derive(Debug, Clone, Copy, Default)]
pub struct Voice<'a> {
    /// The inputs there are, each by the name the machine has for it and the one a person does.
    pub inputs: &'a [(String, String)],
    /// Which is recorded from, by its first name.
    pub chosen: Option<&'a str>,
    /// How many seconds there are of the voice being recorded, where one is: 0 until its input is
    /// open and the timeline plays.
    pub now: Option<f64>,
}

/// What was asked for of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceAsk {
    /// Record from the input of this name from now on.
    Use(String),
    /// List the machine's inputs again.
    Look,
    /// Record from the playhead on.
    Record,
    /// End it, and put it down.
    Stop,
    /// End it, and throw it away.
    Discard,
}

/// What the bar's button does, as the others beside it say it.
const OFFER: &str = "A voice from the playhead";

/// The width the inputs' names have, which a long one is cut to.
const WIDE: f32 = 260.0;

/// The menu: the inputs with the chosen one marked, and Record under them. It stays up while one
/// is chosen.
pub(super) fn menu(ui: &mut Ui, view: &View<'_>, out: &mut Drawn) {
    ui.set_min_width(WIDE);
    ui.set_max_width(WIDE);
    let voice = view.voice;
    for (name, label) in voice.inputs {
        let on = voice.chosen == Some(name);
        let row = RadioButton::new(on, label);
        let row = ui.scope(|ui| {
            ui.style_mut().wrap_mode = Some(eframe::egui::TextWrapMode::Truncate);
            ui.add(row)
        });
        crate::ui::pointing(&row.inner);
        if row.inner.clicked() {
            out.voice = Some(VoiceAsk::Use(name.clone()));
        }
    }
    if voice.inputs.is_empty() {
        ui.label(RichText::new("No input is connected").color(view.theme.text_muted()));
    }
    if menu::row(ui, "Look for devices again", None, true).clicked() {
        out.voice = Some(VoiceAsk::Look);
    }
    ui.separator();
    let ready = view.open() && voice.chosen.is_some();
    if menu::row(ui, "Record from the playhead", None, ready).clicked() {
        out.voice = Some(VoiceAsk::Record);
        ui.close();
    }
}

/// The bar's button: the menu's, and while a voice is recorded how long it is and the way to stop
/// it. It is as wide either way.
pub(super) fn button(ui: &mut Ui, view: &View<'_>, out: &mut Drawn) {
    let theme = view.theme;
    let font = eframe::egui::TextStyle::Button.resolve(ui.style());
    let measure = |text: &str| {
        let ink = theme.text_primary();
        let laid = ui
            .painter()
            .layout_no_wrap(text.to_owned(), font.clone(), ink);
        laid.size().x
    };
    let (side, gap, pad) = (
        ui.text_style_height(&eframe::egui::TextStyle::Button),
        ui.spacing().icon_spacing,
        ui.spacing().button_padding.x,
    );
    let (word, time) = (measure("Voice"), measure("00:00"));
    let wide = 2.0 * pad + side + gap + word.max(time);
    let size = vec2(wide, ui.spacing().interact_size.y);
    let add = |ui: &mut Ui| ui.add(Button::new("").min_size(size));
    let button = surface::on_raised(ui, add, |r| r);
    crate::ui::pointing(&button);
    let (icon, words, room, ink) = match view.voice.now {
        None => (Icon::Plus, "Voice".to_owned(), word, None),
        // A ring until there is something of it. Past an hour it goes on counting minutes, which
        // take no more room.
        Some(now) => {
            let icon = if now > 0.0 { Icon::Dot } else { Icon::Ring };
            let whole = now.max(0.0) as u64;
            let words = format!("{}:{:02}", whole / 60, whole % 60);
            (icon, words, time, Some(theme.danger()))
        }
    };
    let text = if !button.enabled() {
        theme.text_disabled()
    } else if button.hovered() || ink.is_some() {
        theme.text_primary()
    } else {
        ui.visuals().widgets.inactive.text_color()
    };
    let (left, middle) = (
        button.rect.center().x - 0.5 * (side + gap + room),
        button.rect.center().y,
    );
    let at = Rect::from_center_size(pos2(left + 0.5 * side, middle), Vec2::splat(side));
    icon::paint(ui.painter(), at, icon, ink.unwrap_or(text));
    let from = pos2(left + side + gap, middle);
    (ui.painter()).text(from, Align2::LEFT_CENTER, words, font, text);
    let recording = view.voice.now.is_some();
    let (name, tip) = if recording {
        let tip = format!(
            "Stop and keep it ({}). {} throws it away.",
            menu::said(ui.ctx(), &super::rows::keys::PLAY),
            menu::said(ui.ctx(), &menu::keys::CANCEL)
        );
        ("Stop recording the voice", tip)
    } else {
        (OFFER, OFFER.to_owned())
    };
    let enabled = ui.is_enabled();
    button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
    if recording {
        if button.on_hover_text(tip).clicked() {
            out.voice = Some(VoiceAsk::Stop);
        }
        return;
    }
    let button = button.on_hover_text(tip);
    Popup::menu(&button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| menu(ui, view, out));
}
