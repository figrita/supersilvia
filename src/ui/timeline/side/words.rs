// SPDX-License-Identifier: AGPL-3.0-or-later

//! What text clips have to set: what they say and how it is set, and for captions every line of
//! their row.
//!
//! A row of captions is set as one, so its style is changed on the row whichever of its clips is
//! chosen.
//!
//! **A look is a tile that shows it** ([`crate::ui::tiles`]), on a ground that goes from dark to
//! light, since words are seen over both. The tile of the look in use is marked, and a change by
//! hand to any of what a look sets marks none.

use super::super::rows::time::stamp;
use super::super::{CaptionFile, Desk, Drawn, View};
use super::clip::{Set, default_menu, plain};
use super::{LEFT, RIGHT, Rows, Side, ZOOM, mark};
use crate::graph::ControlRange;
use crate::timeline::edit::{Change, Edit, removing, setting};
use crate::timeline::words::{
    Align, Ink, Look as Ready, OUTLINE, SHADE, SHADOW, SIZES, Style, Weight, Words, saying,
};
use crate::timeline::{Clip, ClipId, Row, RowId, Source, Timeline};
use crate::ui::canvas::{CONTROL_ROW_PITCH, OPTION_ROW_PITCH, SELECT_HEIGHT};
use crate::ui::icon::Icon;
use crate::ui::number::{NumberAction, NumberSpec};
use crate::ui::{accessible, check, cursor, node_widget, press, surface, text, theme, tiles};
use eframe::egui::emath::GuiRounding as _;
use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, Painter, Rect, Sense, Ui, Vec2, WidgetType, pos2,
    vec2,
};
use std::collections::{BTreeSet, HashMap};

pub(in crate::ui::timeline) const TEXT: &str = "Text";
const LINES: &str = "Captions";

/// What a look sets, one thing at a time. It is folded until it is wanted, so the lines of a row
/// of captions are in sight under the looks.
pub(super) const LETTERS: &str = "Letters";

/// The faces every machine draws, for one that cannot list its own.
const PLAIN: [&str; 3] = ["Sans", "Serif", "Monospace"];

/// The box of what one clip says.
const SAID: &str = "clip text";

/// How many looks are side by side, and how tall the picture of one is, in points at a zoom of 1.
const ACROSS: usize = 4;
const LOOK: f32 = 32.0;

/// How large the letters on a tile may be, in points: a tile's picture and some air round it.
pub const LOOK_ROOM: Vec2 = vec2(56.0, 28.0);

/// Tall enough for three lines of what a clip says.
const SAYS: f32 = 52.0;

fn words(clip: &Clip) -> Option<&Words> {
    match &clip.source {
        Source::Text(words) => Some(words),
        _ => None,
    }
}

/// The row each of `texts` is on.
fn rows_of<'t>(timeline: &'t Timeline, texts: &Set<'_>) -> HashMap<ClipId, &'t Row> {
    let clips = |row: &'t Row| row.clips.iter().map(move |clip| (clip.id, row));
    let all = timeline.rows.iter().flat_map(clips);
    all.filter(|(id, _)| texts.ids.contains(id)).collect()
}

/// The styles `texts` are drawn in, in their order, one that several after each other have once:
/// a thousand lines of captions have their row's.
fn styles_of<'t>(timeline: &'t Timeline, texts: &Set<'t>) -> Vec<&'t Style> {
    let rows = rows_of(timeline, texts);
    let style = |clip: &&'t Clip| Some(Timeline::style_of(rows.get(&clip.id)?, words(clip)?));
    let mut styles: Vec<&Style> = texts.clips.iter().filter_map(style).collect();
    styles.dedup_by(|a, b| std::ptr::eq(*a, *b) || a == b);
    styles
}

pub(super) fn show(
    ui: &mut Ui,
    rows: Rows<'_>,
    desk: &mut Desk,
    view: &View<'_>,
    texts: &Set<'_>,
    out: &mut Drawn,
) {
    if texts.is_empty() {
        return;
    }
    if rows.section(ui, TEXT, &mut desk.side) {
        if let [clip] = texts.clips[..] {
            // Not on the frame of the click that asked: to the box that is a click away from it.
            let clicked = ui.input(|i| i.pointer.any_click());
            if clicked && desk.typing.is_some() {
                ui.ctx().request_repaint();
            }
            let taken = !clicked && desk.typing.take() == Some(clip.id);
            says(ui, view, (clip, taken), out);
        }
        looks(ui, view, texts, out);
    }
    if rows.section(ui, LETTERS, &mut desk.side) {
        letters(ui, rows, &mut desk.side, view, texts, out);
    }
    let on = rows_of(view.timeline, texts);
    let captions = (texts.clips.iter())
        .filter_map(|c| on.get(&c.id).copied())
        .find(|row| row.captions.is_some());
    if let Some(row) = captions
        && rows.section(ui, LINES, &mut desk.side)
    {
        lines(ui, desk, view, row, out);
    }
}

/// The box a clip's words are typed in, `taken` up whole where they are to be typed over.
fn says(ui: &mut Ui, view: &View<'_>, (clip, taken): (&Clip, bool), out: &mut Drawn) {
    let band = Rows::band(ui, SAYS + 8.0);
    let rect = Rect::from_x_y_ranges(
        band.min.x + LEFT..=band.max.x - RIGHT,
        band.y_range().shrink(4.0 * ZOOM),
    );
    let Some(words) = words(clip) else { return };
    if taken {
        text::take_up(ui, &SAID, &words.text);
    }
    typed(ui, rect, SAID, (clip.id, words), 3, view, out);
}

/// A clip's words in a box of `lines`, and the edit each letter typed is.
fn typed(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    (id, words): (ClipId, &Words),
    lines: u8,
    view: &View<'_>,
    out: &mut Drawn,
) {
    let field = text::Field {
        value: &words.text,
        placeholder: "Text",
        valid: true,
        rows: lines,
        formula: None,
        read_only: false,
        wrong: None,
    };
    if let Some(now) = text::edit(ui, rect, name, field, view.theme, ZOOM).text {
        let changes = setting(view.timeline, &BTreeSet::from([id]), |c| {
            if let Source::Text(words) = &mut c.source {
                words.text.clone_from(&now);
            }
        });
        out.edit(view.node, Edit::live("Type", changes));
    }
}

/// `to` done to the style of every one of these clips, on the row where a row has it.
fn restyle(view: &View<'_>, texts: &Set<'_>, to: impl Fn(&mut Style)) -> Vec<Change> {
    let (mut own, mut changes) = (BTreeSet::new(), Vec::new());
    let mut rows: BTreeSet<RowId> = BTreeSet::new();
    let on = rows_of(view.timeline, texts);
    for clip in &texts.clips {
        let Some(row) = on.get(&clip.id) else {
            continue;
        };
        if let Some(style) = &row.captions {
            if rows.insert(row.id) {
                let mut style = style.clone();
                to(&mut style);
                changes.push(Change::Captions(row.id, Some(style)));
            }
        } else {
            own.insert(clip.id);
        }
    }
    changes.extend(setting(view.timeline, &own, |c| {
        if let Source::Text(words) = &mut c.source {
            to(&mut words.style);
        }
    }));
    changes
}

/// How the words are set.
fn letters(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    texts: &Set<'_>,
    out: &mut Drawn,
) {
    let styles = styles_of(view.timeline, texts);
    let Some(first) = styles.first().copied() else {
        return;
    };
    let look = Look {
        rows,
        view,
        texts,
        styles,
    };

    let mut faces: Vec<&str> = (crate::video::text::families().iter())
        .map(|(family, _)| *family)
        .collect();
    if faces.is_empty() {
        faces.extend(PLAIN);
    }
    // One this machine does not have is still what it says it is.
    let font = first.font.clone();
    if !faces.contains(&font.as_str()) {
        faces.insert(0, &font);
    }
    let chosen = look.same(|s| s.font.clone());
    let chosen = chosen.and_then(|f| faces.iter().position(|o| *o == f));
    if let Some(i) = rows.select(ui, "Font", side, &faces, chosen) {
        let face = faces[i].to_owned();
        look.set(out, "Change font", |style| style.font.clone_from(&face));
    }
    let weights = Weight::ALL.map(Weight::label);
    let chosen = look.same(|s| s.weight);
    let chosen = chosen.and_then(|w| Weight::ALL.iter().position(|o| *o == w));
    if let Some(i) = rows.select(ui, "Weight", side, &weights, chosen) {
        look.set(out, "Change weight", |style| style.weight = Weight::ALL[i]);
    }
    let capitals = look.same(|s| s.capitals);
    if let (_, Some(on)) = look.tick(ui, "Capitals", capitals) {
        look.set(out, "Change capitals", |style| style.capitals = on);
    }
    let sides = Align::ALL.map(Align::label);
    let chosen = look.same(|s| s.align);
    let chosen = chosen.and_then(|a| Align::ALL.iter().position(|o| *o == a));
    if let Some(i) = rows.segments(ui, "Lines", "text align", &sides, chosen) {
        look.set(out, "Align text", |style| style.align = Align::ALL[i]);
    }

    let default = Style::default();
    let (least, most) = SIZES;
    look.number(
        ui,
        side,
        ("Size", "Change text size"),
        (|s| s.size, |s, size| s.size = size),
        ("px", (default.size, least, most)),
        out,
    );
    if let Some(ink) = look.ink(ui, side, "Color", first.ink) {
        out.edit(
            view.node,
            Edit::live(
                "Change text color",
                restyle(view, texts, |style| style.ink = ink),
            ),
        );
    }

    let line = (look.first(|s| s.outline)).unwrap_or((10, Ink([0, 0, 0, 255])));
    let outline = |s: &Style| s.outline.map(|(_, ink)| ink);
    let (on, ink) = look.optional(ui, side, "Outline", outline, line.1);
    if let Some(on) = on {
        look.set(out, "Change outline", |style| {
            style.outline = on.then(|| style.outline.unwrap_or(line));
        });
    }
    if let Some(ink) = ink {
        let to = |style: &mut Style| style.outline.iter_mut().for_each(|line| line.1 = ink);
        let changes = restyle(view, texts, to);
        out.edit(view.node, Edit::live("Change outline color", changes));
    }
    if look.first(outline).is_some() {
        look.number(
            ui,
            side,
            ("Outline width", "Change outline"),
            (
                |s| s.outline.map_or(0, |(wide, _)| wide),
                |s, wide| {
                    if let Some(line) = &mut s.outline {
                        line.0 = wide;
                    }
                },
            ),
            ("%", (10, 1, OUTLINE)),
            out,
        );
    }

    let cast = look.first(|s| s.shadow).unwrap_or((26, SHADE));
    let shadow = |s: &Style| s.shadow.map(|(_, ink)| ink);
    let (on, ink) = look.optional(ui, side, "Shadow", shadow, cast.1);
    if let Some(on) = on {
        look.set(out, "Change shadow", |style| {
            style.shadow = on.then(|| style.shadow.unwrap_or(cast));
        });
    }
    if let Some(ink) = ink {
        let to = |style: &mut Style| style.shadow.iter_mut().for_each(|cast| cast.1 = ink);
        let changes = restyle(view, texts, to);
        out.edit(view.node, Edit::live("Change shadow color", changes));
    }
    if look.first(shadow).is_some() {
        look.number(
            ui,
            side,
            ("Shadow size", "Change shadow"),
            (
                |s| s.shadow.map_or(0, |(far, _)| far),
                |s, far| {
                    if let Some(cast) = &mut s.shadow {
                        cast.0 = far;
                    }
                },
            ),
            ("%", (26, 1, SHADOW)),
            out,
        );
    }

    let panel = look.first(|s| s.ground).unwrap_or(Ink([0, 0, 0, 178]));
    let (on, ink) = look.optional(ui, side, "Panel", |s| s.ground, panel);
    if let Some(on) = on {
        look.set(out, "Change panel", |style| {
            style.ground = on.then(|| style.ground.unwrap_or(panel));
        });
    }
    if let Some(ink) = ink {
        let to = |style: &mut Style| style.ground = style.ground.map(|_| ink);
        let changes = restyle(view, texts, to);
        out.edit(view.node, Edit::live("Change panel color", changes));
    }
    if look.first(|s| s.ground).is_some() {
        let shapes = ["Whole", "Each line"];
        let chosen = look.same(|s| usize::from(s.hugs));
        if let Some(i) = rows.segments(ui, "Panel shape", "panel shape", &shapes, chosen) {
            look.set(out, "Change panel", |style| style.hugs = i == 1);
        }
    }

    let lit = look.first(|s| s.lit).unwrap_or(Ink([255, 214, 10, 255]));
    let (on, ink) = look.optional(ui, side, "Light each word", |s| s.lit, lit);
    if let Some(on) = on {
        look.set(out, "Light each word", |style| {
            style.lit = on.then(|| style.lit.unwrap_or(lit));
        });
    }
    if let Some(ink) = ink {
        let to = |style: &mut Style| style.lit = style.lit.map(|_| ink);
        let changes = restyle(view, texts, to);
        out.edit(view.node, Edit::live("Change the lit color", changes));
    }
    if look.first(|s| s.lit).is_some() {
        let ways = ["Color", "Box"];
        let chosen = look.same(|s| usize::from(s.boxed));
        if let Some(i) = rows.segments(ui, "Lit with", "lit with", &ways, chosen) {
            look.set(out, "Light each word", |style| style.boxed = i == 1);
        }
    }
}

/// The looks there are, the one these words have marked.
fn looks(ui: &mut Ui, view: &View<'_>, texts: &Set<'_>, out: &mut Drawn) {
    let ready = Ready::ready();
    let worn = |style: &Style| ready.iter().position(|r| r.on(style) == *style);
    let styles = styles_of(view.timeline, texts);
    let mut all = styles.into_iter().map(worn);
    let first = all.next().flatten();
    let names: Vec<&str> = ready.iter().map(|look| look.name.as_str()).collect();
    let grid = tiles::Grid {
        name: "look",
        tiles: &names,
        chosen: first.filter(|_| all.all(|look| look == first)),
        across: ACROSS,
        tall: LOOK,
    };
    let band = Rows::band(ui, grid.height(1.0) + 8.0);
    let rect = Rect::from_x_y_ranges(
        band.min.x + LEFT..=band.max.x - RIGHT,
        band.y_range().shrink(4.0 * ZOOM),
    );
    let fine = ui.ctx().pixels_per_point();
    let picked = grid.show(ui, rect, view.theme, ZOOM, |painter, place, i| {
        ground(painter, place);
        let Some(letters) = view.looks.get(&ready[i].style) else {
            return;
        };
        // Pixel for pixel, as they are on a frame.
        let size = letters.size_vec2() / fine;
        let at = (place.center() - size * 0.5).round_to_pixels(fine);
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(
            letters.id(),
            Rect::from_min_size(at, size),
            whole,
            Color32::WHITE,
        );
    });
    if let Some(i) = picked {
        let changes = restyle(view, texts, |style| *style = ready[i].on(style));
        out.edit(view.node, Edit::new("Change the look of text", changes));
    }
}

/// What the letters on a tile stand on: dark at its left and light at its right, and no color.
fn ground(painter: &Painter, rect: Rect) {
    let (dark, light) = (Color32::from_gray(38), Color32::from_gray(200));
    let round = CornerRadius::same(theme::RADIUS_SM);
    painter.add(surface::across(rect.shrink(0.5), round, dark, light));
}

/// The styles of the clips chosen, and what their rows are drawn with.
struct Look<'a> {
    rows: Rows<'a>,
    view: &'a View<'a>,
    texts: &'a Set<'a>,
    styles: Vec<&'a Style>,
}

/// How a whole number is read from a style and put in it.
type Part = (fn(&Style) -> u32, fn(&mut Style, u32));

impl Look<'_> {
    fn same<T: PartialEq>(&self, of: impl Fn(&Style) -> T) -> Option<T> {
        let mut all = self.styles.iter().map(|s| of(s));
        let first = all.next()?;
        all.all(|v| v == first).then_some(first)
    }

    /// What the first of them that has it has.
    fn first<T>(&self, of: impl Fn(&Style) -> Option<T>) -> Option<T> {
        self.styles.iter().find_map(|s| of(s))
    }

    fn set(&self, out: &mut Drawn, name: &'static str, to: impl Fn(&mut Style)) {
        let changes = restyle(self.view, self.texts, to);
        out.edit(self.view.node, Edit::new(name, changes));
    }

    fn number(
        &self,
        ui: &mut Ui,
        side: &mut Side,
        (label, edit): (&'static str, &'static str),
        (read, put): Part,
        (unit, (default, least, most)): (&'static str, (u32, u32, u32)),
        out: &mut Drawn,
    ) {
        let range = ControlRange {
            min: least as f32,
            max: most as f32,
            step: 1.0,
        };
        let value = self.styles.first().map_or(default, |s| read(s)) as f32;
        let mixed = self.same(read).is_none();
        let spec = NumberSpec {
            unit,
            log: true,
            ..plain(label, (value, mixed), default as f32, range)
        };
        let name = format!("text {}", label.to_lowercase());
        let (action, _, slot) = self.rows.number(ui, &name, &spec);
        let action = action.or_else(|| default_menu(ui, side, label, slot, self.view.theme));
        match action {
            Some(NumberAction::Set(to)) => {
                let changes = restyle(self.view, self.texts, |s| put(s, to.round() as u32));
                out.edit(self.view.node, Edit::live(edit, changes));
            }
            Some(NumberAction::ResetAll) => self.set(out, edit, |s| put(s, default)),
            Some(NumberAction::Cancel(_)) => {
                out.effects.cancel_timeline = Some(self.view.node);
            }
            Some(NumberAction::OpenRange) => side.menu = Some(label),
            Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => {}
        }
    }

    /// A color on a row, and what it was changed to.
    fn ink(&self, ui: &mut Ui, side: &mut Side, label: &'static str, ink: Ink) -> Option<Ink> {
        let band = Rows::band(ui, CONTROL_ROW_PITCH);
        self.rows.label(ui, band, label);
        self.swatch(ui, side, band, label, ink)
    }

    /// Something the words may have or not, and its color, `ink` where they have it: whether it
    /// was turned on or off, and what its color was changed to.
    fn optional(
        &self,
        ui: &mut Ui,
        side: &mut Side,
        label: &'static str,
        has: impl Fn(&Style) -> Option<Ink>,
        ink: Ink,
    ) -> (Option<bool>, Option<Ink>) {
        let on = self.same(|s| has(s).is_some());
        let (band, changed) = self.tick(ui, label, on);
        let ink = (on != Some(false)).then(|| self.swatch(ui, side, band, label, ink));
        (changed, ink.flatten())
    }

    /// A row that is on or off, and what it was turned to. What only some are is turned on.
    fn tick(&self, ui: &mut Ui, label: &str, on: Option<bool>) -> (Rect, Option<bool>) {
        let band = Rows::band(ui, CONTROL_ROW_PITCH);
        let (theme, name) = (self.view.theme, format!("text {}", label.to_lowercase()));
        // The tick is centered in its slot, so the slot is as wide as it is.
        let wide = check::width(ui, label, ZOOM).ceil();
        let from = band.min.x + LEFT;
        let slot = Rect::from_x_y_ranges(from..=from + wide, band.y_range());
        let tick = check::tick(ui, slot, label, on, name, theme, ZOOM);
        (band, tick.clicked().then_some(on != Some(true)))
    }

    fn swatch(
        &self,
        ui: &mut Ui,
        side: &mut Side,
        band: Rect,
        label: &'static str,
        ink: Ink,
    ) -> Option<Ink> {
        let name = format!("text color {}", label.to_lowercase());
        self.rows.swatch(ui, side, band, (label, &name), ink)
    }
}

/// Every line of a row of captions: when it comes, which goes there, and what it says.
fn lines(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, row: &Row, out: &mut Drawn) {
    let theme = view.theme;
    let now = view.timeline.fps.frame(view.head.at);
    let small = node_widget::tiny(ZOOM);
    for (i, clip) in row.clips.iter().enumerate() {
        let band = Rows::band(ui, OPTION_ROW_PITCH);
        // A film's worth of lines costs what is on screen.
        if !ui.is_rect_visible(band) {
            continue;
        }
        let Some(words) = words(clip) else { continue };
        let time = Rect::from_x_y_ranges(
            band.min.x + LEFT..=band.min.x + LEFT + 48.0 * ZOOM,
            band.y_range(),
        );
        let at = stamp(clip.start, view.timeline.fps);
        let id = ui.id().with(("caption", clip.id));
        let place = ui.interact(time, id, Sense::click());
        accessible(&place, WidgetType::Button, format_args!("caption at {at}"));
        cursor(&place, CursorIcon::PointingHand);
        let ink = if clip.holds(now) {
            theme.primary()
        } else if place.hovered() {
            theme.text_primary()
        } else {
            theme.text_muted()
        };
        let start = pos2(time.min.x, time.center().y);
        ui.painter()
            .text(start, Align2::LEFT_CENTER, &at, small.clone(), ink);
        if place.clicked() {
            out.seek(view.timeline, clip.start);
            desk.selected = BTreeSet::from([clip.id]);
        }
        let gone = Rect::from_center_size(
            pos2(band.max.x - RIGHT - 6.0 * ZOOM, band.center().y),
            vec2(12.0, 12.0) * ZOOM,
        );
        let field = Rect::from_x_y_ranges(
            time.max.x + 4.0..=gone.min.x - 6.0,
            band.y_range().shrink(1.5 * ZOOM),
        );
        let name = format!("caption {at}");
        typed(ui, field, &name, (clip.id, words), 1, view, out);
        let name = format!("take out caption {at}");
        if mark(ui, gone, Icon::Close, &name, "Take this line out", theme) {
            let changes = removing(view.timeline, &BTreeSet::from([clip.id]));
            out.edit(view.node, Edit::new("Take out caption", changes));
            // The list is of the row a chosen line is on, so the one beside it is chosen.
            if desk.selected.iter().all(|id| *id == clip.id) {
                let beside = row.clips.get(i + 1).or(row.clips.get(i.wrapping_sub(1)));
                desk.selected = beside.map(|c| c.id).into_iter().collect();
            }
        }
    }

    // One more, at the playhead or after the line that is said there.
    let band = Rows::band(ui, OPTION_ROW_PITCH + 4.0);
    let more = saying(view.timeline, row.id, now.max(0), "New line");
    let tall = SELECT_HEIGHT * ZOOM;
    let mut from = band.min.x + LEFT;
    let mut button = |word: &str, name: &str| {
        let wide = press::choice_width(ui.ctx(), &[word], ZOOM);
        let at = pos2(from, band.center().y - tall * 0.5);
        from += wide + 6.0;
        let place = Rect::from_min_size(at, vec2(wide, tall));
        press::click(ui, place, word, name, theme, ZOOM)
    };
    if button("Add line", "add caption")
        && let Some((put, line)) = more
    {
        out.edit(view.node, Edit::new("Add caption", vec![put]));
        desk.retype(line.id);
        // Seen as it is typed, and so where the next one follows. What plays goes on.
        if line.start != now && !view.head.playing {
            desk.head_to(view.head.at, line.start);
            out.seek(view.timeline, line.start);
        }
    }
    if button("Open…", "open captions") {
        out.captions = Some(CaptionFile::Read);
    }
    if button("Save…", "save captions") {
        out.captions = Some(CaptionFile::Write(row.id));
    }
}
