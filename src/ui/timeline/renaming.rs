// SPDX-License-Identifier: AGPL-3.0-or-later

//! Something being typed where it is: the name of a row, of a mark or of a look somebody keeps, or a
//! time.

use crate::ui::{accessible, text};
use eframe::egui::{FontId, Key, Rect, TextEdit, Ui, WidgetType, vec2};

/// A name being typed, and what it is of.
#[derive(Debug, Clone)]
pub(super) struct Rename<T> {
    pub of: T,
    pub text: String,
    /// All of it is selected as its field is drawn first, so what is typed replaces it.
    over: bool,
    focused: bool,
    /// How many passes have gone by since its field was drawn.
    unseen: u8,
}

impl<T> Rename<T> {
    pub fn new(of: T, text: String) -> Self {
        Self {
            of,
            text,
            over: false,
            focused: false,
            unseen: 0,
        }
    }

    /// One that is typed over.
    pub fn over(of: T, text: String) -> Self {
        Self {
            over: true,
            ..Self::new(of, text)
        }
    }

    /// The field it is typed in. The name, once it is said: with Enter, or by going elsewhere.
    /// `Escape` leaves it as it was.
    pub fn field(
        typing: &mut Option<Self>,
        ui: &mut Ui,
        (rect, font): (Rect, FontId),
        name: &str,
    ) -> Option<Self> {
        let rename = typing.as_mut()?;
        rename.unseen = 0;
        if rename.over && !rename.focused {
            text::take_up(ui, &name, &rename.text);
        }
        let editor = ui.put(
            rect,
            TextEdit::singleline(&mut rename.text)
                .font(font)
                .margin(vec2(4.0, 2.0))
                .id(text::field_id(ui, &name)),
        );
        accessible(&editor, WidgetType::TextEdit, name);
        if !rename.focused {
            editor.request_focus();
            rename.focused = true;
            return None;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            *typing = None;
            return None;
        }
        if editor.has_focus() {
            return None;
        }
        typing.take()
    }

    /// The name whose field was not drawn: what it is of is out of sight, and with it whatever
    /// would have ended it. One just asked for has its field in the next pass.
    pub fn unseen(typing: &mut Option<Self>) -> Option<Self> {
        let rename = typing.as_mut()?;
        rename.unseen += 1;
        typing.take_if(|rename| rename.unseen >= 2)
    }
}
