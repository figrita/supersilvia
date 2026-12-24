// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows' keys: what each does while a timeline is in front and nothing else has the
//! keyboard. The ones a canvas has as well, for the same thing, are in
//! [`crate::ui::menu::keys`].

use super::acts::Acts;
use crate::timeline::{End, Frames};
use crate::ui::menu::{self, keys as shared};
use crate::ui::{number, popup};
use eframe::egui::{Event, Key, KeyboardShortcut, Modifiers, Ui};

const fn bare(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::NONE, key)
}

/// Play or pause this timeline. The show's own pause stays on a key no hand brushes; here a
/// timeline in front is what is being played.
pub const PLAY: KeyboardShortcut = bare(Key::Space);
/// The playhead back, held, and on: twice as fast with each press that goes the way it does.
pub const REVERSE: KeyboardShortcut = bare(Key::J);
pub const STOP: KeyboardShortcut = bare(Key::K);
pub const FORWARD: KeyboardShortcut = bare(Key::L);
pub const CUT: KeyboardShortcut = bare(Key::S);
/// The start of what is under the playhead to it, and the end.
pub const TRIM_START: KeyboardShortcut = bare(Key::OpenBracket);
pub const TRIM_END: KeyboardShortcut = bare(Key::CloseBracket);
/// The selection neither seen nor heard, or on again.
pub const OFF: KeyboardShortcut = bare(Key::E);
/// What is dragged catches on the edges near by, or passes them.
pub const CATCH: KeyboardShortcut = bare(Key::N);
/// What comes after an edit moves with it, or not.
pub const RIPPLE: KeyboardShortcut = bare(Key::B);
/// A cut into a cross-fade, and back.
pub const CROSS: KeyboardShortcut = bare(Key::X);
pub const TEXT: KeyboardShortcut = bare(Key::T);
pub const LINE: KeyboardShortcut = bare(Key::C);
pub const MARK: KeyboardShortcut = bare(Key::M);
pub const FROM: KeyboardShortcut = bare(Key::I);
pub const TO: KeyboardShortcut = bare(Key::O);
/// A frame back and on, ten with Shift.
pub const BACK: KeyboardShortcut = bare(Key::ArrowLeft);
pub const ON: KeyboardShortcut = bare(Key::ArrowRight);
/// The cut or the mark before, and the one after.
pub const CUT_BEFORE: KeyboardShortcut = bare(Key::ArrowUp);
pub const CUT_AFTER: KeyboardShortcut = bare(Key::ArrowDown);
pub const TO_START: KeyboardShortcut = bare(Key::Home);
pub const TO_END: KeyboardShortcut = bare(Key::End);
/// The selection a frame back and on, ten with Shift.
pub const NUDGE_BACK: KeyboardShortcut = bare(Key::Comma);
pub const NUDGE_ON: KeyboardShortcut = bare(Key::Period);
/// The same beside the playhead's own.
pub const NUDGE_BACK_ALT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft);
pub const NUDGE_ON_ALT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowRight);
/// Delete the other way round, which closes the gap, or leaves it where what is after goes along:
/// with the key a laptop has too.
pub const DELETE_OTHER: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::Delete);
pub const DELETE_OTHER_BACK: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::SHIFT, Key::Backspace);
/// The look and the sound of what was copied, on the selection. It arrives as a paste.
pub const DRESS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::V);
pub const CLOSER: KeyboardShortcut = bare(Key::Plus);
/// The plus of a keyboard that has it over the equals.
pub const CLOSER_ALT: KeyboardShortcut = bare(Key::Equals);
pub const WIDER: KeyboardShortcut = bare(Key::Minus);
pub const FIT: KeyboardShortcut = bare(Key::Backslash);

/// What one key asks for.
#[derive(Debug, Clone, Copy)]
enum Ask {
    Play,
    Faster(bool),
    Stop,
    Cut,
    Trim(End),
    Off,
    Catch,
    Ripple,
    Cross,
    Text,
    Line,
    Mark,
    From,
    To,
    Step(Frames),
    Along(bool),
    Start,
    Last,
    Nudge(Frames),
    Zoom(menu::Zoom),
    Delete,
    DeleteOther,
    Duplicate,
    All,
    Clear,
}

/// A key with Shift or Alt before the same without, which matches a press of either.
const ASKS: [(KeyboardShortcut, Ask); 37] = [
    (PLAY, Ask::Play),
    (REVERSE, Ask::Faster(false)),
    (STOP, Ask::Stop),
    (FORWARD, Ask::Faster(true)),
    (CUT, Ask::Cut),
    (TRIM_START, Ask::Trim(End::Start)),
    (TRIM_END, Ask::Trim(End::Finish)),
    (OFF, Ask::Off),
    (CATCH, Ask::Catch),
    (RIPPLE, Ask::Ripple),
    (CROSS, Ask::Cross),
    (TEXT, Ask::Text),
    (LINE, Ask::Line),
    (MARK, Ask::Mark),
    (FROM, Ask::From),
    (TO, Ask::To),
    (NUDGE_BACK_ALT, Ask::Nudge(-1)),
    (NUDGE_ON_ALT, Ask::Nudge(1)),
    (BACK, Ask::Step(-1)),
    (ON, Ask::Step(1)),
    (CUT_BEFORE, Ask::Along(false)),
    (CUT_AFTER, Ask::Along(true)),
    (TO_START, Ask::Start),
    (TO_END, Ask::Last),
    (NUDGE_BACK, Ask::Nudge(-1)),
    (NUDGE_ON, Ask::Nudge(1)),
    (CLOSER, Ask::Zoom(menu::Zoom::In)),
    (CLOSER_ALT, Ask::Zoom(menu::Zoom::In)),
    (WIDER, Ask::Zoom(menu::Zoom::Out)),
    (FIT, Ask::Zoom(menu::Zoom::Actual)),
    (DELETE_OTHER, Ask::DeleteOther),
    (DELETE_OTHER_BACK, Ask::DeleteOther),
    (shared::DELETE, Ask::Delete),
    (shared::DELETE_BACK, Ask::Delete),
    (shared::DUPLICATE, Ask::Duplicate),
    (shared::SELECT_ALL, Ask::All),
    (shared::CANCEL, Ask::Clear),
];

/// The clipboard's own, which arrive as events and not as keys, the first of them first where two
/// come in one pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Clipboard {
    Cut,
    Copy,
    Dress,
    Paste,
}

/// Whether the rows may answer a key: on the canvas's own terms, not while a field, a popup, a
/// question or another window has the keyboard, or had it when the last pass ended, and not with
/// something in the hand.
fn free(ui: &Ui, acts: &Acts<'_, '_>) -> bool {
    let ctx = ui.ctx();
    ui.input(|i| i.viewport().focused.unwrap_or(true))
        && !acts.desk.rows.keyboard_elsewhere
        && !ctx.egui_wants_keyboard_input()
        && !eframe::egui::Popup::is_any_open(ctx)
        && !popup::is_open(ctx)
        && ctx.memory(|m| m.is_above_modal_layer(ui.layer_id()))
        && acts.desk.rows.hand.is_none()
        && acts.desk.rows.rename.is_none()
}

/// Whether a key is the rows' with a number under the pointer. A number has keys of its own then,
/// and a key that edits may be meant for it, but none of those that play is.
fn plays(ask: Ask) -> bool {
    matches!(ask, Ask::Play | Ask::Faster(_) | Ask::Stop)
}

/// Take the rows' keys and do what each asks. Taken, so nothing drawn after answers one again.
pub(super) fn answer(ui: &Ui, acts: &mut Acts<'_, '_>) {
    if !free(ui, acts) {
        return;
    }
    let window_open = open_window(ui);
    let on_number = number::hovered_this_pass(ui.ctx());
    let (asked, clipboard) = ui.input_mut(|i| {
        let mut asked = Vec::new();
        // Held down, a key is one press of these: the next is twice as fast.
        i.events.retain(|event| match event {
            Event::Key { key, repeat, .. } => !repeat || !matches!(key, Key::J | Key::L),
            _ => true,
        });
        for (key, ask) in ASKS {
            if on_number && !plays(ask) {
                continue;
            }
            // `Escape` is a window's before it is the selection's.
            if matches!(ask, Ask::Clear) && window_open {
                continue;
            }
            // With Shift first: a key alone also matches one with it held.
            let ten = match ask {
                Ask::Step(by) => Some(Ask::Step(by * 10)),
                Ask::Nudge(by) => Some(Ask::Nudge(by * 10)),
                _ => None,
            };
            if let Some(ten) = ten {
                let many =
                    i.count_and_consume_key(key.modifiers | Modifiers::SHIFT, key.logical_key);
                asked.extend(std::iter::repeat_n(ten, many));
            }
            let many = i.count_and_consume_key(key.modifiers, key.logical_key);
            asked.extend(std::iter::repeat_n(ask, many));
        }
        if on_number {
            return (asked, None);
        }
        let (shift, command) = (i.modifiers.shift, i.modifiers.command);
        let mut clipboard = None;
        i.events.retain(|event| {
            let is = match event {
                Event::Copy => Clipboard::Copy,
                Event::Cut => Clipboard::Cut,
                Event::Paste(_) if shift && command => Clipboard::Dress,
                Event::Paste(_) => Clipboard::Paste,
                _ => return true,
            };
            clipboard = Some(clipboard.map_or(is, |was: Clipboard| was.min(is)));
            false
        });
        // Windows has that for a cut too, and it comes as one.
        if clipboard == Some(Clipboard::Cut) && shift && !command {
            clipboard = None;
            asked.push(Ask::DeleteOther);
        }
        (asked, clipboard)
    });
    let ctx = ui.ctx();
    match clipboard {
        Some(Clipboard::Cut) => acts.cut_out(ctx),
        Some(Clipboard::Copy) => {
            acts.copy(ctx);
        }
        Some(Clipboard::Dress) => acts.dress(),
        Some(Clipboard::Paste) => acts.paste(acts.head()),
        None => {}
    }
    for ask in asked {
        one(acts, ask);
    }
}

fn one(acts: &mut Acts<'_, '_>, ask: Ask) {
    match ask {
        Ask::Play => acts.play_pause(),
        Ask::Faster(on) => acts.faster(on),
        Ask::Stop => acts.stop(),
        Ask::Cut => acts.cut(),
        Ask::Trim(end) => acts.trim(end),
        Ask::Off => acts.turn_off(),
        Ask::Catch => acts.catch(),
        Ask::Ripple => acts.ripple(),
        Ask::Cross => acts.cross(),
        Ask::Text => acts.add_text(),
        Ask::Line => acts.add_line(),
        Ask::Mark => acts.mark(acts.head()),
        Ask::From => acts.range_from(acts.head()),
        Ask::To => acts.range_to(acts.head()),
        Ask::Step(by) => acts.step(by),
        Ask::Along(forward) => acts.seek_cut(forward),
        Ask::Start => acts.seek(0),
        Ask::Last => acts.seek(acts.view.timeline.end()),
        Ask::Nudge(by) => acts.nudge(by),
        Ask::Zoom(step) => acts.desk.zoom(step),
        Ask::Delete => acts.delete(),
        Ask::DeleteOther => acts.delete_other(),
        Ask::Duplicate => acts.duplicate(),
        Ask::All => acts.select_all(),
        Ask::Clear => acts.desk.selected.clear(),
    }
}

/// Whether a window of the editor's is up over the tab, whose `Escape` closes it.
fn open_window(ui: &Ui) -> bool {
    ui.ctx().memory(|m| {
        let mut layers = m.areas().visible_layer_ids().into_iter();
        layers.any(|layer| layer.order == eframe::egui::Order::Middle)
    })
}
