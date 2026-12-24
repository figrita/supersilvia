// SPDX-License-Identifier: AGPL-3.0-or-later

//! A name being typed where it is: of a row, of a mark, of a look somebody keeps.

use crate::ui::accessible;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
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
        let id = ui.id().with("rename");
        if rename.over && !rename.focused {
            let mut state = TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let end = CCursor::new(rename.text.chars().count());
            let all = CCursorRange::two(CCursor::new(0), end);
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
            // Before the field is drawn, which forgets what is selected in one without it.
            ui.memory_mut(|m| m.request_focus(id));
        }
        let editor = ui.put(
            rect,
            TextEdit::singleline(&mut rename.text)
                .font(font)
                .margin(vec2(4.0, 2.0))
                .id(id),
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
