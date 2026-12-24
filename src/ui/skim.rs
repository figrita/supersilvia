// SPDX-License-Identifier: AGPL-3.0-or-later

//! Looking along a file on its card in Media, and marking the part of it to use.
//!
//! The pointer's place across the card is a place in the file: a line stands there, the card says
//! the time, and a video's card shows the picture there. **That picture is one of those its clips
//! are drawn from** ([`crate::video::strip`]), so there is none until they have been made, and
//! nothing is read or decoded for a pointer that moves. The card's own picture is what is seen
//! until then, and again once the pointer has left.
//!
//! A mark is on the file and not on the card, so every card of it has it, and it is session state:
//! no part of a save or an undo. What a part is for is a clip on a timeline, which begins and ends
//! there and can be trimmed out past it, since it plays the same file.

use crate::nodes::output::clock;
use crate::timeline::Part;
use crate::ui::theme::{self, Theme};
use crate::ui::timeline::{Film, source_of};
use eframe::egui::{
    Color32, CornerRadius, Image, Key, KeyboardShortcut, Modifiers, Popup, Rect, Response, Stroke,
    Ui, load::SizedTexture, pos2, vec2,
};
use std::collections::HashMap;

/// Answered by the card under the pointer before what is in front has them.
pub mod keys {
    use super::{Key, KeyboardShortcut, Modifiers};

    pub const FROM: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::I);
    pub const TO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::O);
    pub const ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::X);
}

/// How tall the band along a card's foot is, and the line that keeps it from a sound's shape, which
/// is its color.
const BAND: f32 = 4.0;
const APART: f32 = 1.5;

/// Where the part of a file to use begins and ends, in seconds, where that is not at the file's own
/// ends.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Marks {
    from: Option<f64>,
    to: Option<f64>,
}

/// What is known of the file under the pointer, as it was a frame ago.
#[derive(Debug, Clone)]
struct Known {
    file: String,
    fps: Option<f64>,
    film: Option<Film>,
}

/// The parts that are marked, and the file under the pointer.
#[derive(Debug, Clone, Default)]
pub struct Skims {
    marks: HashMap<String, Marks>,
    over: Option<String>,
    known: Option<Known>,
}

impl Skims {
    /// The part of `file` to use, `seconds` long. `None` for all of it.
    pub fn part(&self, file: &str, seconds: Option<f64>) -> Option<Part> {
        let (marks, seconds) = (self.marks.get(file)?, seconds?);
        let (from, to) = (marks.from.unwrap_or(0.0), marks.to.unwrap_or(seconds));
        // A shorter file of the same name has less of it, or none.
        let to = to.min(seconds);
        (from < to && (from, to) != (0.0, seconds)).then_some((from, to))
    }

    /// Use all of it.
    pub fn whole(&mut self, file: &str) {
        self.marks.remove(file);
    }

    /// The file the pointer has been on since this was last asked.
    pub fn take_over(&mut self) -> Option<String> {
        self.over.take()
    }

    /// What is known of that file: its rate, and its pictures once they have been made.
    pub fn know(&mut self, file: Option<String>, fps: Option<f64>, film: Option<Film>) {
        let fps = fps.filter(|fps| *fps > 0.0);
        self.known = file.map(|file| Known { file, fps, film });
    }

    /// A file has another name.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(marks) = self.marks.remove(from) {
            self.marks.insert(to.to_owned(), marks);
        }
    }

    /// Mark where the part begins or, with `end`, ends, at the picture that is on at `at`, which is
    /// in it. The other mark goes where it would be on the wrong side of this one.
    fn mark(&mut self, file: &str, (at, seconds): (f64, f64), fps: Option<f64>, end: bool) {
        let marks = self.marks.entry(file.to_owned()).or_default();
        if end {
            // Where the picture after it begins.
            let to = begun(at, fps) + fps.map_or(0.0, f64::recip);
            marks.to = (to < seconds).then_some(to);
            marks.from = marks.from.filter(|from| *from < to);
        } else {
            let from = begun(at, fps);
            marks.from = (from > 0.0).then_some(from);
            marks.to = marks.to.filter(|to| from < *to);
        }
        if *marks == Marks::default() {
            self.marks.remove(file);
        }
    }

    /// Draw what is over a card's picture in `screen`, and answer its keys. What is returned is the
    /// time the pointer is at, for the card to say.
    pub(in crate::ui) fn show(
        &mut self,
        ui: &Ui,
        card: &Response,
        screen: Rect,
        (file, seconds): (&str, Option<f64>),
        theme: &Theme,
    ) -> Option<String> {
        let seconds = seconds.filter(|s| *s > 0.0)?;
        if !source_of(file).is_some_and(|source| source.is_timed()) {
            return None;
        }
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let pointer = pointer.filter(|_| card.hovered() && !card.dragged());
        let share = pointer.map(|at| ((at.x - screen.min.x) / screen.width()).clamp(0.0, 1.0));
        let mut said = None;
        if let Some(share) = share {
            self.over = Some(file.to_owned());
            let known = self.known.as_ref().filter(|known| known.file == file);
            let fps = known.and_then(|known| known.fps);
            // The last picture is on until the end.
            let last = seconds - fps.map_or(0.0, |fps| 0.5 / fps);
            let at = (f64::from(share) * seconds).min(last.max(0.0));
            if let Some(film) = known.and_then(|known| known.film) {
                picture(ui, screen, &film, begun(at, fps), theme);
            }
            self.answer(ui, file, (at, seconds), fps);
            let tenths = (at * 10.0 + 1e-6).floor() as u64;
            said = Some(format!("{}.{}", clock(at), tenths % 10));
        }

        let painter = ui.painter();
        if let Some((from, to)) = self.part(file, Some(seconds)) {
            // The picture's own corners, where it reaches them.
            let foot = |left: bool, right: bool| CornerRadius {
                sw: if left { theme::RADIUS_SM } else { 0 },
                se: if right { theme::RADIUS_SM } else { 0 },
                ..CornerRadius::ZERO
            };
            let track = screen.with_min_y(screen.max.y - BAND);
            let ground = track.with_min_y(track.min.y - APART);
            painter.rect_filled(ground, foot(true, true), Color32::from_black_alpha(210));
            let x = |second: f64| screen.min.x + screen.width() * (second / seconds) as f32;
            let part = Rect::from_x_y_ranges(x(from)..=x(to), track.y_range());
            let ends = foot(from <= 0.0, to >= seconds);
            painter.rect_filled(part, ends, theme.primary());
            ui.ctx().accesskit_node_builder(card.id, |node| {
                node.set_description(format!("Uses {from:.2} to {to:.2} seconds"));
            });
        }
        if let Some(share) = share {
            let x = screen.min.x + screen.width() * share;
            let line =
                Rect::from_center_size(pos2(x, screen.center().y), vec2(3.0, screen.height()));
            let line = line.intersect(screen);
            painter.rect_filled(line, 0.0, Color32::from_black_alpha(120));
            painter.vline(x, screen.y_range(), Stroke::new(1.0, Color32::WHITE));
        }
        said
    }

    /// The keys while the pointer is on the card. They are taken, so the rows and the canvas do not
    /// answer them as well.
    fn answer(&mut self, ui: &Ui, file: &str, at: (f64, f64), fps: Option<f64>) {
        let ctx = ui.ctx();
        let free = !ctx.egui_wants_keyboard_input()
            && !Popup::is_any_open(ctx)
            && ctx.memory(|m| m.is_above_modal_layer(ui.layer_id()));
        if !free {
            return;
        }
        let pressed = |key: &KeyboardShortcut| ui.input_mut(|i| i.consume_shortcut(key));
        if pressed(&keys::FROM) {
            self.mark(file, at, fps, false);
        }
        if pressed(&keys::TO) {
            self.mark(file, at, fps, true);
        }
        if pressed(&keys::ALL) {
            self.whole(file);
        }
    }
}

/// The second at which the picture that is on at `at` begins, in a file of this rate. A file with no
/// rate has no pictures, and begins one anywhere.
fn begun(at: f64, fps: Option<f64>) -> f64 {
    fps.map_or(at, |fps| (at * fps + 1e-6).floor() / fps)
}

/// The picture at this second in `screen`, where the card's own is.
fn picture(ui: &Ui, screen: Rect, film: &Film, at: f64, theme: &Theme) {
    ui.painter()
        .rect_filled(screen, theme::RADIUS_SM, theme.screen_off());
    let tall = screen.height().min(screen.width() / film.aspect.max(1e-3));
    let size = vec2(tall * film.aspect, tall);
    Image::from_texture(SizedTexture::new(film.texture, size))
        .uv(film.at(at))
        .corner_radius(theme::RADIUS_SM)
        .paint_at(ui, Rect::from_center_size(screen.center(), size));
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "assets/a.mp4";

    /// Ten seconds at 25 a second, with these marks put on in order.
    fn marked(marks: &[(f64, bool)]) -> Option<Part> {
        let mut skims = Skims::default();
        for (at, end) in marks {
            skims.mark(FILE, (*at, 10.0), Some(25.0), *end);
        }
        skims.part(FILE, Some(10.0))
    }

    #[test]
    fn a_part_is_from_one_picture_to_another_and_has_both() {
        // 2.05 is within picture 51, which is on from 2.04, and 5.99 within 149, on until 6.
        assert_eq!(marked(&[(2.05, false)]), Some((2.04, 10.0)));
        assert_eq!(marked(&[(5.99, true)]), Some((0.0, 6.0)));
        assert_eq!(marked(&[(2.05, false), (5.99, true)]), Some((2.04, 6.0)));
        // One picture is a part.
        assert_eq!(marked(&[(3.0, false), (3.0, true)]), Some((3.0, 3.04)));
    }

    #[test]
    fn a_mark_on_the_wrong_side_of_the_other_takes_its_place() {
        assert_eq!(marked(&[(5.0, true), (7.0, false)]), Some((7.0, 10.0)));
        assert_eq!(marked(&[(7.0, false), (5.0, true)]), Some((0.0, 5.04)));
    }

    #[test]
    fn all_of_a_file_is_no_part_of_it() {
        assert_eq!(marked(&[(0.01, false)]), None);
        assert_eq!(marked(&[(9.98, true)]), None);
        assert_eq!(marked(&[(2.0, false), (0.0, false)]), None);
    }

    #[test]
    fn marks_go_with_the_name_and_are_no_longer_than_the_file() {
        let mut skims = Skims::default();
        // A sound has no pictures, and is marked where the pointer is.
        skims.mark(FILE, (2.345, 10.0), None, false);
        skims.mark(FILE, (4.5, 10.0), None, true);
        skims.rename(FILE, "assets/b.wav");
        assert_eq!(skims.part(FILE, Some(10.0)), None);
        assert_eq!(skims.part("assets/b.wav", Some(10.0)), Some((2.345, 4.5)));
        assert_eq!(skims.part("assets/b.wav", Some(3.0)), Some((2.345, 3.0)));
        assert_eq!(skims.part("assets/b.wav", Some(2.0)), None);
        assert_eq!(skims.part("assets/b.wav", None), None, "not measured");
        skims.whole("assets/b.wav");
        assert_eq!(skims.part("assets/b.wav", Some(10.0)), None);
    }
}
