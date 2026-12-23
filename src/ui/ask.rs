// SPDX-License-Identifier: AGPL-3.0-or-later

//! A question in front of the canvas: what is asked, what it is about, and its answers.
//!
//! Every modal in the editor is one of these, so each reads the same way and answers the same
//! keys. The title asks. The answers are along the foot: the one that is usually meant at the
//! right, in the main color and holding the keyboard, so Enter takes it; the others beside it;
//! and an answer that loses something, or leads somewhere else, apart at the left, where a hand
//! going for the first does not land on it. Escape and a click outside are the answer that
//! changes nothing, where the question has one.
//!
//! An `egui::Modal`, because the start menu and the browser are `Order::Foreground` areas: a
//! question at any lesser order could be covered by a list of nodes. It is drawn inside the
//! frame, so it stops no picture.

use super::surface::RaisedButton as _;
use eframe::egui::{Align, Button, Context, Frame, Id, Layout, Modal, RichText, Ui, vec2};

/// The width of what is inside, one for every question.
pub const WIDTH: f32 = 440.0;

/// Where an answer stands, and how it is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// At the right end, in the main color: what Enter takes.
    Main,
    /// Beside it.
    Beside,
    /// At the left, away from both.
    Apart,
}

/// One answer: its button, and what [`Ask::show`] returns for it.
pub struct Answer<T> {
    label: String,
    value: T,
    place: Place,
    enabled: bool,
    hint: Option<String>,
}

impl<T> Answer<T> {
    fn new(label: impl Into<String>, value: T, place: Place) -> Self {
        Self {
            label: label.into(),
            value,
            place,
            enabled: true,
            hint: None,
        }
    }

    /// The answer usually meant. A question has one.
    pub fn main(label: impl Into<String>, value: T) -> Self {
        Self::new(label, value, Place::Main)
    }

    pub fn beside(label: impl Into<String>, value: T) -> Self {
        Self::new(label, value, Place::Beside)
    }

    pub fn apart(label: impl Into<String>, value: T) -> Self {
        Self::new(label, value, Place::Apart)
    }

    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// What it does, on its hover.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

/// A question, for as long as it is shown each frame.
pub struct Ask<T> {
    id: &'static str,
    title: String,
    answers: Vec<Answer<T>>,
    dismissed: Option<T>,
    /// Whether the main answer takes the keyboard when the question goes up.
    keyboard: bool,
}

impl<T> Ask<T> {
    /// The answers in the order they are read, left to right.
    pub fn new(id: &'static str, title: impl Into<String>, answers: Vec<Answer<T>>) -> Self {
        Self {
            id,
            title: title.into(),
            answers,
            dismissed: None,
            keyboard: true,
        }
    }

    /// What Escape and a click outside answer. Without one, only a button does.
    #[must_use]
    pub fn dismissed(mut self, value: T) -> Self {
        self.dismissed = Some(value);
        self
    }

    /// The body has a field of its own that takes the keyboard.
    #[must_use]
    pub fn with_a_field(mut self) -> Self {
        self.keyboard = false;
        self
    }

    /// Draw it, with `body` between the title and the answers. Returns the answer given this
    /// frame.
    pub fn show(self, ctx: &Context, body: impl FnOnce(&mut Ui)) -> Option<T> {
        let id = Id::new(self.id);
        let focus = just_opened(ctx, id) && self.keyboard;
        let mut answered = None;
        let frame = Frame::popup(&ctx.global_style()).inner_margin(16);
        let modal = Modal::new(id).frame(frame).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.heading(self.title);
            ui.add_space(6.0);
            body(ui);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let (apart, rest): (Vec<_>, Vec<_>) = self
                    .answers
                    .into_iter()
                    .partition(|a| a.place == Place::Apart);
                for answer in apart {
                    button(ui, answer, false, &mut answered);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for answer in rest.into_iter().rev() {
                        button(ui, answer, focus, &mut answered);
                    }
                });
            });
        });
        // Asked even where nothing answers it, so an Escape goes no further than the question.
        let closed = modal.should_close();
        answered.or(self.dismissed.filter(|_| closed))
    }
}

fn button<T>(ui: &mut Ui, answer: Answer<T>, focus: bool, answered: &mut Option<T>) {
    let main = answer.place == Place::Main;
    let button = Button::new(RichText::new(answer.label)).min_size(vec2(76.0, 26.0));
    let mut response = if main {
        ui.raised_main(answer.enabled, button)
    } else {
        ui.raised_enabled(answer.enabled, button)
    };
    if let Some(hint) = answer.hint {
        response = response.on_hover_text(hint);
    }
    if main && focus {
        response.request_focus();
    }
    if response.clicked() {
        *answered = Some(answer.value);
    }
}

/// Whether a question was not on screen the frame before this one.
fn just_opened(ctx: &Context, id: Id) -> bool {
    let now = ctx.cumulative_frame_nr();
    let last = ctx.data_mut(|d| d.get_temp_mut_or_default::<Option<u64>>(id).replace(now));
    last.is_none_or(|last| last + 1 < now)
}
