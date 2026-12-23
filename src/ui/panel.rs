// SPDX-License-Identifier: AGPL-3.0-or-later

//! The two side panels' shared chrome: a header with a fold arrow, and the spine it folds to.
//!
//! The Main Input is on the left and the Main Mixer is on the right, and both of them are
//! things you want out of the way while you are working on the patch and back the moment you
//! are not. silvia folds both; this is the same gesture, drawn once so the two agree.
//!
//! Folded, a panel is a strip the width of [`SPINE`] with its name written up it, and the
//! whole strip is the button that unfolds it — so a folded panel is never a mystery and never
//! needs a menu item to find again.
//!
//! Open, the whole header bar is the button that folds it, which is the same gesture at the
//! same size: a strip to put away, a strip to bring back. The arrow says which way the panel
//! is going rather than being the one place the click lands.
//!
//! Inside, the two share a section heading, a labeled row, a 16:9 picture box and a labeled
//! number, drawn here once so a deck and the Main Input's picture are the same box.
//!
//! **Three levels of type and no more**: the panel's name in the strong face a step up on a
//! band, a section's heading in the strong face at the text size with a line after it, and
//! everything under it in the text face, its labels in the secondary ink. A label sits in a column [`LABEL_WIDTH`] wide, so
//! every control in a panel starts at the same x.

use crate::graph::{ControlRange, NodeId};
use crate::render::Fit;
use crate::render::viewer::Corners;
use crate::ui::Thumbnail;
use crate::ui::icon::{self, Icon};
use crate::ui::number::{self, NumberAction, NumberSpec};
use crate::ui::theme::{self, Theme};
use eframe::egui::layers::ShapeIdx;
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    Align, Align2, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, vec2,
};

/// How wide a folded panel is. Room for the arrow, and for the name written up it.
pub const SPINE: f32 = 20.0;

/// How tall an open panel's header bar is, and the width of the arrow's own box at its outer
/// end. The tab row between the two panels is as tall, so the three make one line.
pub const HEADER: f32 = 22.0;

/// The square the fold arrow is painted in, on the header and on the spine.
const ARROW: f32 = 14.0;

/// The label column of a [`row`]: wide enough for the longest label either panel has, so the
/// controls beside them line up.
pub const LABEL_WIDTH: f32 = 76.0;

/// How far a panel's contents stand in from its sides. Its bars run through it, edge to edge.
pub const MARGIN: f32 = 8.0;

/// The space above a section's heading.
pub const SECTION_GAP: f32 = 12.0;

/// The space between two rows of a section.
pub const ROW_GAP: f32 = 4.0;

/// Which edge a panel lives on, which is the only thing that differs between the two.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    /// The arrow that folds the panel away: it points at the edge the panel goes to.
    fn fold(self) -> Icon {
        match self {
            Self::Left => Icon::ChevronLeft,
            Self::Right => Icon::ChevronRight,
        }
    }

    /// The arrow that brings it back, which points the other way.
    fn unfold(self) -> Icon {
        match self {
            Self::Left => Icon::ChevronRight,
            Self::Right => Icon::ChevronLeft,
        }
    }
}

/// A panel's header: its name, and the arrow that folds it. True when it was clicked.
///
/// The whole bar is the button, as the whole spine is the one that brings the panel back —
/// a target the size of the thing it acts on, in both directions. The arrow is painted on
/// the outer edge, the side the panel folds towards, so it points where the panel is going.
///
/// A real `Response` **with a name**, like the spine: a painted rectangle a hand can click
/// and the accessibility tree cannot see is a bug, and it is also what a test and the
/// agent-driven layer find it by.
pub fn header(ui: &mut Ui, title: &str, side: Side, theme: &Theme) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEADER), Sense::click());
    crate::ui::cursor(&response, eframe::egui::CursorIcon::PointingHand);
    let name = format!("Hide {title}");
    crate::ui::accessible(&response, eframe::egui::WidgetType::Button, &name);
    let response = response.on_hover_text(format!("Hide {title}"));
    let gap = ui.spacing().item_spacing.x;
    let (arrow, name_at) = match side {
        Side::Left => (
            Pos2::new(rect.left() + HEADER * 0.5, rect.center().y),
            Pos2::new(rect.left() + HEADER + gap, rect.center().y),
        ),
        Side::Right => (
            // Its point on the line the panel's contents end at.
            Pos2::new(rect.right() - 3.0, rect.center().y),
            Pos2::new(rect.left() + gap, rect.center().y),
        ),
    };
    // Clipped clear of the arrow, so dragging the panel narrow runs the name under its own
    // edge rather than over the arrow.
    let room = match side {
        Side::Left => rect.with_min_x(name_at.x),
        Side::Right => rect.with_max_x(rect.right() - HEADER),
    };
    band(ui, &response, title, room, theme);
    icon::paint(
        ui.painter(),
        Rect::from_center_size(arrow, vec2(ARROW, ARROW)),
        side.fold(),
        theme.text_muted(),
    );
    response.clicked()
}

/// A second header under the first, for a part of the panel that is not the first one's: its
/// name on the same band. The band folds what is under it, and is true while that is open.
pub fn part(ui: &mut Ui, title: &str, folded: &mut bool, theme: &Theme) -> bool {
    let (response, open) = folding(ui, title, HEADER, folded);
    let rect = response.rect;
    let name_at = rect.left() + HEADER + ui.spacing().item_spacing.x;
    band(ui, &response, title, rect.with_min_x(name_at), theme);
    triangle(ui, rect.left() + HEADER * 0.5, rect, open, theme);
    if open {
        ui.add_space(ROW_GAP);
    }
    open
}

/// A header's band and the name on it, clipped to `room`. A band of its own, so the name reads
/// as the top of what is under it rather than as one more line in it, and it lights under the
/// pointer: without that a bar that is entirely a button looks like a heading that happens to
/// have an arrow on it.
fn band(ui: &Ui, bar: &Response, title: &str, room: Rect, theme: &Theme) {
    let fill = if bar.hovered() {
        theme.bg_hover()
    } else {
        theme.title_bar()
    };
    crate::ui::surface::bar(ui.painter(), across(bar.rect), 0, fill, theme);
    ui.painter().with_clip_rect(room).text(
        room.left_center(),
        Align2::LEFT_CENTER,
        title,
        theme::strong_font(theme::FONT_TITLE),
        theme.text_primary(),
    );
}

/// A strip across the panel that folds what is under it, by a click anywhere on it: its
/// response, and whether it is open.
fn folding(ui: &mut Ui, name: &str, height: f32, folded: &mut bool) -> (Response, bool) {
    let (_, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    crate::ui::cursor(&response, eframe::egui::CursorIcon::PointingHand);
    if response.clicked() {
        *folded = !*folded;
    }
    let open = !*folded;
    response.widget_info(|| {
        eframe::egui::WidgetInfo::selected(
            eframe::egui::WidgetType::CollapsingHeader,
            true,
            open,
            name,
        )
    });
    (response, open)
}

/// The triangle a folding strip has, centered on `x`.
fn triangle(ui: &Ui, x: f32, strip: Rect, open: bool, theme: &Theme) {
    let mark = if open {
        Icon::TriangleDown
    } else {
        Icon::TriangleRight
    };
    let at = Rect::from_center_size(Pos2::new(x, strip.center().y), vec2(10.0, 10.0));
    icon::paint(ui.painter(), at, mark, theme.text_muted());
}

/// `rect` out to the panel's own edges, over the margin its contents stand in from them.
fn across(rect: Rect) -> Rect {
    rect.expand2(vec2(MARGIN, 0.0))
}

/// A folded panel: its name up the spine, the whole strip clickable. True when clicked.
///
/// The strip is a real `Response` **with a name**, like every control here: a painted
/// rectangle a hand can click and the accessibility tree cannot see is a bug, and it is also
/// what a test and the agent-driven layer find it by.
pub fn spine(ui: &mut Ui, title: &str, side: Side, theme: &Theme) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), ui.available_height().max(SPINE)),
        Sense::click(),
    );
    let name = format!("Show {title}");
    crate::ui::cursor(&response, eframe::egui::CursorIcon::PointingHand);
    crate::ui::accessible(&response, eframe::egui::WidgetType::Button, &name);
    let response = response.on_hover_text(format!("Show {title}"));
    let ink = if response.hovered() {
        theme.text_primary()
    } else {
        theme.text_muted()
    };
    let galley = ui.painter().layout_no_wrap(
        title.to_string(),
        FontId::proportional(theme::FONT_BASE),
        ink,
    );
    // A quarter turn anticlockwise, so the name reads upwards — the way a book's spine does.
    // `TextShape`'s angle rotates about the position given, so the anchor is the text's
    // bottom-left once turned, which is the center of the strip plus half the line's length.
    let at = rect.center() + vec2(-theme::FONT_BASE * 0.5, galley.size().x * 0.5);
    ui.painter().add(Shape::Text(
        eframe::egui::epaint::TextShape::new(at, galley, ink)
            .with_angle(-std::f32::consts::FRAC_PI_2),
    ));
    // The arrow that brings it back, at the top of the strip: the same affordance the header
    // has, pointing the other way.
    icon::paint(
        ui.painter(),
        Rect::from_center_size(rect.center_top() + vec2(0.0, 10.0), vec2(ARROW, ARROW)),
        side.unfold(),
        ink,
    );
    response.clicked()
}

/// How tall a section's heading is.
const SECTION: f32 = 20.0;

/// The heading a section of a panel opens with: its name, and a line from it to the panel's
/// far side. No band, so it reads as inside the header above it.
pub fn section(ui: &mut Ui, text: &str, theme: &Theme) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), SECTION), Sense::hover());
    crate::ui::accessible(&response, eframe::egui::WidgetType::Label, text);
    ruled(ui, rect, text, theme.text_secondary(), theme);
    ui.add_space(ROW_GAP);
}

/// A [`section`] that folds: true while it is open. `folded` is turned over by a click anywhere
/// on the heading, and the name brightens under the pointer.
pub fn fold(ui: &mut Ui, text: &str, folded: &mut bool, theme: &Theme) -> bool {
    let (response, open) = folding(ui, text, SECTION, folded);
    let rect = response.rect;
    let ink = if response.hovered() {
        theme.text_primary()
    } else {
        theme.text_secondary()
    };
    ruled(ui, rect.with_min_x(rect.min.x + FOLD), text, ink, theme);
    triangle(ui, rect.min.x + 5.0, rect, open, theme);
    if open {
        ui.add_space(ROW_GAP);
    }
    open
}

/// The room a folding section's triangle has before its name.
const FOLD: f32 = 16.0;

/// A section's name at the left of `rect`, and the line after it.
fn ruled(ui: &Ui, rect: Rect, text: &str, ink: eframe::egui::Color32, theme: &Theme) {
    let name = ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        text,
        theme::strong_font(theme::FONT_BASE),
        ink,
    );
    ui.painter().hline(
        name.max.x + MARGIN..=rect.max.x,
        rect.center().y.round() + 0.5,
        Stroke::new(1.0, theme.border_normal()),
    );
}

/// A name over a picture inside a section: the strong face at the text size, in the primary ink.
pub fn heading(ui: &mut Ui, text: &str, theme: &Theme) -> Response {
    ui.label(
        eframe::egui::RichText::new(text)
            .font(theme::strong_font(theme::FONT_BASE))
            .color(theme.text_primary()),
    )
}

/// One labeled row: `label` in the label column, in the secondary ink, and whatever `add`
/// puts after it starting at the column's edge. An empty label leaves the column empty, so a
/// checkbox that names itself still lines up with the controls above it.
pub fn row<R>(ui: &mut Ui, label: &str, theme: &Theme, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        // Every row is a number's height, whatever is in it, so a select and a number in
        // one section keep one rhythm and a label centers on either.
        let height = ui.spacing().interact_size.y.max(number::HEIGHT);
        ui.allocate_ui_with_layout(
            vec2(LABEL_WIDTH, height),
            eframe::egui::Layout::left_to_right(eframe::egui::Align::Center),
            |ui| {
                ui.set_min_size(vec2(LABEL_WIDTH, height));
                if !label.is_empty() {
                    ui.add(
                        eframe::egui::Label::new(
                            eframe::egui::RichText::new(label)
                                .font(theme::ui_font(theme::FONT_BASE))
                                .color(theme.text_secondary()),
                        )
                        .truncate(),
                    );
                }
            },
        );
        add(ui)
    })
    .inner
}

/// A picture's box, 16:9 across the room there is: the screen's black ground, the slot `App`
/// fills with a paint callback, and the border over it. Rounded at [`PICTURE_RADIUS`], and the
/// picture with it.
///
/// The box is a fixed 16:9 and a source may be any shape, so the whole frame is shown with bars
/// rather than cropped to the box: whoever fills the slot asks for `Fit::Letterbox`.
pub fn screen(ui: &mut Ui, theme: &Theme) -> (Rect, ShapeIdx) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, width * 9.0 / 16.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, PICTURE_RADIUS, theme.screen_off());
    let slot = painter.add(Shape::Noop);
    painter.rect_stroke(
        rect,
        PICTURE_RADIUS,
        Stroke::new(1.0, theme.edge()),
        StrokeKind::Outside,
    );
    crate::ui::surface::lip(painter, rect.expand(1.0), theme);
    (rect, slot)
}

/// The radius of a panel's picture box.
const PICTURE_RADIUS: u8 = theme::RADIUS_MD;

/// What the renderer rounds a picture in a [`screen`] by: the box's own radius all round.
pub fn picture_corners() -> Corners {
    Corners::all(f32::from(PICTURE_RADIUS))
}

/// A node's picture in a [`screen`], and where `shown` names one, the slot `App` fills with a
/// paint callback blitting it.
///
/// With nothing to show it is the same black, so the panel's shape never changes, and `empty`
/// says why **inside** the box: a line of its own under it would be one more row saying what the
/// black already shows. The words wrap to the box, and are a step smaller where it is too small
/// for them. `empty` is the words drawn and the name the accessibility tree reads, which may say
/// more, since two boxes can be empty for the same reason.
pub fn picture(
    ui: &mut Ui,
    shown: Option<(NodeId, Option<&'static str>)>,
    empty: Option<(&str, &str)>,
    theme: &Theme,
) -> Option<Thumbnail> {
    let (rect, slot) = screen(ui, theme);
    let thumbnail = shown.map(|(node, port)| Thumbnail {
        port,
        node,
        rect,
        slot,
        fit: Fit::Letterbox,
        corners: picture_corners(),
    });
    if let (None, Some((words, name))) = (&thumbnail, empty) {
        let room = rect.shrink(4.0);
        let lay = |size: f32| {
            let mut job = LayoutJob::simple(
                words.to_string(),
                theme::ui_font(size),
                theme.text_muted(),
                room.width(),
            );
            job.halign = Align::Center;
            ui.painter().layout_job(job)
        };
        let mut galley = lay(theme::FONT_BASE);
        if galley.size().y > room.height() {
            galley = lay(theme::FONT_TINY);
        }
        let at = rect.center() - vec2(0.0, galley.size().y * 0.5);
        ui.painter()
            .with_clip_rect(rect.intersect(ui.clip_rect()))
            .galley(at, galley, theme.text_muted());
        let response = ui.interact(rect, ui.id().with(("empty-picture", name)), Sense::hover());
        crate::ui::accessible(&response, eframe::egui::WidgetType::Label, name);
    }
    thumbnail
}

/// What a hand did to a panel's number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scrubbed {
    /// A value, from a drag, a typed entry, a reset or an `Escape`: a panel's control is not
    /// an edit, so the value a drag began at is simply a value.
    Set(f32),
    /// `Alt` + click: bind it to the next MIDI message.
    Learn,
}

/// A panel's own number in `rect`: the `s-number` every control gets, with no range of its
/// own to edit and no step to change. `learning` is whether it is waiting for a MIDI
/// message, which draws the learning ring.
#[allow(clippy::too_many_arguments)]
pub fn number(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    value: f32,
    default: f32,
    range: ControlRange,
    theme: &Theme,
    lock_cursor: bool,
    learning: bool,
) -> Option<Scrubbed> {
    let spec = spec(value, default, range, learning);
    scrubbed(ui, rect, name, &spec, theme, lock_cursor)
}

/// [`number`] as a fader, [`number::FADER_HEIGHT`] tall, whose drag puts the cap under the
/// pointer: the Main Mixer's crossfade between the two decks named at its `ends`. It wears the ghost mark where a bound fader is out of soft takeover's pick-up.
#[allow(clippy::too_many_arguments)]
pub fn fader(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    ends: (&'static str, &'static str),
    (value, default): (f32, f32),
    range: ControlRange,
    theme: &Theme,
    lock_cursor: bool,
    learning: bool,
    ghost: Option<f32>,
) -> Option<Scrubbed> {
    let spec = NumberSpec {
        fader: Some(ends),
        ghost,
        ..spec(value, default, range, learning)
    };
    scrubbed(ui, rect, name, &spec, theme, lock_cursor)
}

/// A panel's number: no unit, no cable and no range of its own.
fn spec(value: f32, default: f32, range: ControlRange, learning: bool) -> NumberSpec {
    NumberSpec {
        label: "",
        fader: None,
        value,
        default,
        range,
        declared: range,
        unit: "",
        log: false,
        varying: false,
        list: None,
        picture: None,
        learning,
        ghost: None,
    }
}

/// Draw the control and read what was done to it as the panels do.
fn scrubbed(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    spec: &NumberSpec,
    theme: &Theme,
    lock_cursor: bool,
) -> Option<Scrubbed> {
    match number::scrub(ui, rect, name, spec, theme, true, lock_cursor, 1.0)? {
        NumberAction::Set(v) | NumberAction::Cancel(v) => Some(Scrubbed::Set(v)),
        NumberAction::ResetAll => Some(Scrubbed::Set(spec.default)),
        NumberAction::Learn => Some(Scrubbed::Learn),
        NumberAction::SetStep(_) | NumberAction::OpenRange => None,
    }
}
