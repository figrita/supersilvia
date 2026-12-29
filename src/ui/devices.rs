// SPDX-License-Identifier: AGPL-3.0-or-later

//! The strip under the menu bar of a project that came from somewhere else: what it uses of this
//! computer, all of it off, and the one button that turns it on.
//!
//! It is there from the moment a project opens, or a workspace arrives, until the button is
//! pressed, so nothing that happens by itself moves the editor. What is off and why is
//! [`crate::app::devices`]'s; nothing here mutates.

use crate::nodes::device::Device;
use crate::nodes::output::Way;
use crate::ui::panel;
use crate::ui::surface::RaisedButton as _;
use crate::ui::theme::Theme;
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Button, Frame, Label, Margin, Panel, TextStyle, Ui};
use std::collections::BTreeSet;

/// The button, and what everything that is off is waiting for.
pub const TURN_ON: &str = "Turn on";

/// What a node and the Main Input say of themselves while they are off.
pub const OFF: &str = "off until you press Turn on";

/// What a Send row says, in the room it has.
pub const OFF_SEND: &str = "not turned on";

/// Under the pointer on any of them.
pub const OFF_HOVER: &str =
    "This came with the project, so it is off until you press Turn on, under the menu bar.";

/// The room the button takes, with the space ahead of it.
const BUTTON: f32 = 84.0;

/// Draw the strip and return whether its button was pressed. `enabled` is false while a render
/// reads the project.
pub fn show(ui: &mut Ui, waiting: &BTreeSet<Device>, enabled: bool, theme: &Theme) -> bool {
    let bar = Frame::side_top_panel(ui.style())
        .fill(theme.bg_tertiary())
        .inner_margin(Margin::symmetric(panel::MARGIN as i8, 4));
    let strip = Panel::top("devices-strip").show_separator_line(false);
    let shown = strip.frame(bar).show(ui, |ui| {
        ui.horizontal(|ui| {
            let font = TextStyle::Body.resolve(ui.style());
            let mut words = LayoutJob::default();
            for (text, color) in [
                (sentence(waiting), theme.text_primary()),
                ("  Off until you turn it on.".into(), theme.text_secondary()),
            ] {
                words.append(&text, 0.0, TextFormat::simple(font.clone(), color));
            }
            let room = ui.available_width() - BUTTON;
            ui.scope(|ui| {
                ui.set_max_width(room);
                ui.add(Label::new(words).truncate());
            });
            ui.raised_main(enabled, Button::new(TURN_ON)).clicked()
        })
        .inner
    });
    shown.inner
}

/// What a project uses, in one sentence: "This project uses your camera and sends over NDI®."
pub fn sentence(waiting: &BTreeSet<Device>) -> String {
    let part = |says: &str, named: &[(Device, &str)]| {
        let named: Vec<&str> = named
            .iter()
            .filter(|(device, _)| waiting.contains(device))
            .map(|(_, name)| *name)
            .collect();
        (!named.is_empty()).then(|| format!("{says}{}", named.join(" and ")))
    };
    let (ndi, syphon) = (Way::Ndi.label(), Way::Syphon.label());
    let parts: Vec<String> = [
        part(
            "uses your ",
            &[
                (Device::Camera, "camera"),
                (Device::Microphone, "microphone"),
            ],
        ),
        part(
            "listens to what ",
            &[(Device::SystemAudio, "this computer plays")],
        ),
        part("captures your ", &[(Device::Screen, "screen")]),
        part(
            "receives over ",
            &[(Device::FromNdi, ndi), (Device::FromSyphon, syphon)],
        ),
        part(
            "sends over ",
            &[(Device::ToNdi, ndi), (Device::ToSyphon, syphon)],
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    let said = match parts.as_slice() {
        [] => return String::new(),
        [one] => one.clone(),
        // The comma keeps apart what an "and" is in already.
        [first, last] if !first.contains(" and ") => format!("{first} and {last}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    };
    format!("This project {said}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sentence_names_everything_once() {
        use Device::*;
        let says = |devices: &[Device]| sentence(&devices.iter().copied().collect());
        assert_eq!(says(&[Camera]), "This project uses your camera.");
        assert_eq!(
            says(&[Camera, ToNdi]),
            "This project uses your camera and sends over NDI®."
        );
        assert_eq!(
            says(&[Camera, Microphone, ToNdi]),
            "This project uses your camera and microphone, and sends over NDI®."
        );
        assert_eq!(
            says(&[Microphone, Screen, FromNdi, ToNdi]),
            "This project uses your microphone, captures your screen, receives over NDI®, and \
             sends over NDI®."
        );
        assert_eq!(
            says(&[Microphone, SystemAudio]),
            "This project uses your microphone and listens to what this computer plays."
        );
        assert_eq!(says(&[]), "");
    }
}
