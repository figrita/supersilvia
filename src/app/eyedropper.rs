// SPDX-License-Identifier: AGPL-3.0-or-later

//! The eyedropper's app half: which picture the pointer is on, and the color read off it.
//!
//! Every picture the editor shows is offered as it is drawn ([`App::offer`]), and the last one
//! under the pointer is in front. The color is asked for at the frame's end and looked for at the
//! start of the ones after, and nothing waits for it. While a picture is being chosen one read
//! follows another, and there are none at any other time.

use super::App;
use crate::render::eyedropper::{Color, Reading};
use crate::render::{Fit, Picture, Published};
use crate::ui::eyedropper;
use eframe::egui;
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct Dropper {
    /// The picture under the pointer, and where on it, as shares from its top left.
    under: RefCell<Option<(Picture, [f32; 2])>>,
    reading: Option<Reading>,
    /// The color clicked was handed over in this frame.
    given: bool,
}

impl App {
    /// First in a frame: hand over the color that has come, and take the pointer while a picture
    /// is being chosen.
    pub(super) fn open_eyedropper(&mut self, ctx: &egui::Context) {
        if let (Some(reading), Some(viewer)) = (&mut self.dropper.reading, &self.viewer) {
            match reading.color(viewer) {
                Color::Pending => ctx.request_repaint(),
                come => {
                    let color = match come {
                        Color::Read(color) => Some(color),
                        Color::Pending | Color::Nothing => None,
                    };
                    self.dropper.given = eyedropper::give(ctx, color);
                    self.dropper.reading = None;
                }
            }
        }
        eyedropper::show(ctx, &self.theme);
    }

    /// A picture was drawn in `rect`, as far as `ui` shows it. It is only asked for while there is
    /// a pointer to look under.
    pub(super) fn offer(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        fit: Fit,
        picture: impl FnOnce(&Published) -> Option<Picture>,
    ) {
        if let Some(at) = eyedropper::pointed(ui.ctx())
            && ui.clip_rect().contains(at)
            && let Some(picture) = picture(self.link.published())
            && let size = (picture.width, picture.height)
            && let Some(on) = crate::render::viewer::under(rect, at, size, fit)
        {
            self.dropper.under.replace(Some((picture, on)));
        }
    }

    /// Last in a frame: ask for the color under the pointer, or under a click before anything else
    /// that is on its way. A color handed over in it is an undo step of its own.
    pub(super) fn close_eyedropper(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.dropper.given) {
            self.end_gesture();
        }
        let under = self.dropper.under.take();
        let pressed = eyedropper::pressed(ctx);
        if eyedropper::pointed(ctx).is_none() || (self.dropper.reading.is_some() && !pressed) {
            return;
        }
        let viewer = self.viewer.as_ref();
        self.dropper.reading = under
            .zip(viewer)
            .and_then(|((picture, at), viewer)| viewer.read_color(&picture, at));
        let reading = self.dropper.reading.is_some();
        if !reading {
            eyedropper::give(ctx, None);
        }
        eyedropper::answered(ctx, reading);
        // The next frame is what looks for it.
        ctx.request_repaint();
    }
}
