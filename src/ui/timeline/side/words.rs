// SPDX-License-Identifier: AGPL-3.0-or-later

//! What text clips have to set: what they say and how it is set, and for captions every line of
//! their row.
//!
//! A row of captions is set as one, so its style is changed on the row whichever of its clips is
//! chosen. That is under its lines, which are then in sight with the box one is typed in.

use super::super::rows::time::stamp;
use super::super::{CaptionFile, Desk, Drawn, View};
use super::clip::{Set, plain};
use super::{LEFT, RIGHT, Rows, Side, ZOOM, mark, same};
use crate::graph::ControlRange;
use crate::timeline::edit::{Change, Edit, removing, setting};
use crate::timeline::words::{
    Align, Ink, OUTLINE, SHADE, SHADOW, SIZES, Style, Weight, Words, saying,
};
use crate::timeline::{Clip, ClipId, Row, RowId, Source, Timeline};
use crate::ui::canvas::{CONTROL_ROW_PITCH, OPTION_ROW_PITCH, SELECT_HEIGHT};
use crate::ui::icon::Icon;
use crate::ui::number::{NumberAction, NumberSpec};
use crate::ui::{accessible, check, cursor, node_widget, press, text};
use eframe::egui::{Align2, CursorIcon, Rect, Sense, Ui, WidgetType, pos2, vec2};
use std::collections::{BTreeSet, HashMap};

pub(in crate::ui::timeline) const TEXT: &str = "Text";
const LINES: &str = "Captions";
/// How a row of captions is set.
const LETTERS: &str = "Letters";

/// The faces every machine draws, for one that cannot list its own.
const PLAIN: [&str; 3] = ["Sans", "Serif", "Monospace"];

/// The box of what one clip says.
const SAID: &str = "clip text";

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

pub(super) fn show(ui: &mut Ui, rows: Rows<'_>, desk: &mut Desk, texts: &Set<'_>, out: &mut Drawn) {
    if texts.is_empty() {
        return;
    }
    let view = rows.view;
    let on = rows_of(view.timeline, texts);
    let captions = (texts.clips.iter())
        .filter_map(|c| on.get(&c.id).copied())
        .find(|row| row.captions.is_some());
    let one = match texts.clips[..] {
        [clip] => Some(clip),
        _ => None,
    };
    let mut open = (one.is_some() || captions.is_none()) && rows.section(ui, TEXT, &mut desk.side);
    if let Some(clip) = one.filter(|_| open) {
        // Not on the frame of the click that asked: to the box that is a click away from it.
        let clicked = ui.input(|i| i.pointer.any_click());
        if clicked && desk.typing.is_some() {
            ui.ctx().request_repaint();
        }
        let taken = !clicked && desk.typing.take() == Some(clip.id);
        says(ui, view, (clip, taken), out);
    }
    if let Some(row) = captions {
        if rows.section(ui, LINES, &mut desk.side) {
            lines(ui, desk, view, row, out);
        }
        open = rows.section(ui, LETTERS, &mut desk.side);
    }
    if open {
        letters(ui, rows, &mut desk.side, texts, out);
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
fn letters(ui: &mut Ui, rows: Rows<'_>, side: &mut Side, texts: &Set<'_>, out: &mut Drawn) {
    let styles = styles_of(rows.view.timeline, texts);
    let Some(first) = styles.first().copied() else {
        return;
    };
    let look = Look {
        rows,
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
    if !faces.contains(&first.font.as_str()) {
        faces.insert(0, &first.font);
    }
    let chosen = look.same(|s| s.font.clone());
    let chosen = chosen.and_then(|f| faces.iter().position(|o| *o == f));
    if let Some(i) = rows.select(ui, "Font", side, &faces, chosen) {
        let to = |style: &mut Style| faces[i].clone_into(&mut style.font);
        look.set(out, "Change font", to);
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

    let size = Style::default().size;
    let part = (|s: &Style| s.size, |s: &mut Style, size| s.size = size);
    let names = ("Size", "Change text size");
    look.number(ui, side, names, part, ("px", size, SIZES), out);
    let band = Rows::band(ui, CONTROL_ROW_PITCH);
    rows.label(ui, band, "Color");
    if let Some(ink) = look.swatch(ui, side, band, "Color", first.ink) {
        look.turn(out, "Change text color", |style| style.ink = ink);
    }

    look.edge(ui, side, &OUTLINED, out);
    look.edge(ui, side, &SHADOWED, out);

    let panel = look.first(|s| s.ground).unwrap_or(Ink([0, 0, 0, 178]));
    let (on, ink) = look.optional(ui, side, "Panel", |s| s.ground, panel);
    if let Some(on) = on {
        look.set(out, "Change panel", |style| {
            style.ground = on.then(|| style.ground.unwrap_or(panel));
        });
    }
    if let Some(ink) = ink {
        let to = |style: &mut Style| style.ground = style.ground.map(|_| ink);
        look.turn(out, "Change panel color", to);
    }
}

/// What goes round words or lies under them: how large it is and its color.
struct Edge {
    label: &'static str,
    /// What its size is called.
    size: &'static str,
    /// What a change of it is called, and of its color.
    edits: (&'static str, &'static str),
    read: fn(&Style) -> Option<(u32, Ink)>,
    part: fn(&mut Style) -> &mut Option<(u32, Ink)>,
    /// As it is turned on.
    new: (u32, Ink),
    most: u32,
}

const OUTLINED: Edge = Edge {
    label: "Outline",
    size: "Outline width",
    edits: ("Change outline", "Change outline color"),
    read: |style| style.outline,
    part: |style| &mut style.outline,
    new: (10, Ink([0, 0, 0, 255])),
    most: OUTLINE,
};

const SHADOWED: Edge = Edge {
    label: "Shadow",
    size: "Shadow size",
    edits: ("Change shadow", "Change shadow color"),
    read: |style| style.shadow,
    part: |style| &mut style.shadow,
    new: (26, SHADE),
    most: SHADOW,
};

/// The styles of the clips chosen, and what their rows are drawn with.
struct Look<'a> {
    rows: Rows<'a>,
    texts: &'a Set<'a>,
    styles: Vec<&'a Style>,
}

impl Look<'_> {
    fn same<T: PartialEq>(&self, of: impl Fn(&Style) -> T) -> Option<T> {
        same(self.styles.iter().map(|s| of(s)))
    }

    /// What the first of them that has it has.
    fn first<T>(&self, of: impl Fn(&Style) -> Option<T>) -> Option<T> {
        self.styles.iter().find_map(|s| of(s))
    }

    fn set(&self, out: &mut Drawn, name: &'static str, to: impl Fn(&mut Style)) {
        let changes = restyle(self.rows.view, self.texts, to);
        out.edit(self.rows.view.node, Edit::new(name, changes));
    }

    /// The same, a little at a time.
    fn turn(&self, out: &mut Drawn, name: &'static str, to: impl Fn(&mut Style)) {
        let changes = restyle(self.rows.view, self.texts, to);
        out.edit(self.rows.view.node, Edit::live(name, changes));
    }

    /// An outline or a shadow: whether there is one, its color, and under it how large it is.
    fn edge(&self, ui: &mut Ui, side: &mut Side, edge: &Edge, out: &mut Drawn) {
        let Edge { read, part, .. } = *edge;
        let ink = |s: &Style| read(s).map(|(_, ink)| ink);
        let new = self.first(read).unwrap_or(edge.new);
        let (on, changed) = self.optional(ui, side, edge.label, ink, new.1);
        if let Some(on) = on {
            self.set(out, edge.edits.0, |style| {
                let edge = part(style);
                *edge = on.then(|| edge.unwrap_or(new));
            });
        }
        if let Some(ink) = changed {
            let to = |style: &mut Style| part(style).iter_mut().for_each(|edge| edge.1 = ink);
            self.turn(out, edge.edits.1, to);
        }
        if self.first(read).is_some() {
            let size = |s: &Style| read(s).map_or(0, |(size, _)| size);
            let put = |s: &mut Style, to| part(s).iter_mut().for_each(|edge| edge.0 = to);
            let names = (edge.size, edge.edits.0);
            let range = ("%", edge.new.0, (1, edge.most));
            self.number(ui, side, names, (size, put), range, out);
        }
    }

    fn number(
        &self,
        ui: &mut Ui,
        side: &mut Side,
        (label, edit): (&'static str, &'static str),
        (read, put): (impl Fn(&Style) -> u32, impl Fn(&mut Style, u32)),
        (unit, default, (least, most)): (&'static str, u32, (u32, u32)),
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
        match self.rows.number(ui, side, &name, &spec, out).0 {
            Some(NumberAction::Set(to)) => self.turn(out, edit, |s| put(s, to.round() as u32)),
            Some(NumberAction::ResetAll) => self.set(out, edit, |s| put(s, default)),
            _ => {}
        }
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
        let name = format!("text {}", label.to_lowercase());
        // The tick is centered in its slot, so the slot is as wide as it is.
        let wide = check::width(ui, label, ZOOM).ceil();
        let from = band.min.x + LEFT;
        let slot = Rect::from_x_y_ranges(from..=from + wide, band.y_range());
        let tick = check::tick(ui, slot, label, on, name, self.rows.view.theme, ZOOM);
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
