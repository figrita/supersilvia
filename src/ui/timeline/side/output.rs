// SPDX-License-Identifier: AGPL-3.0-or-later

//! The timeline itself: its frame, its rate, and the Output it is, whose own rows are drawn here
//! by what draws them on a node. And **Export**, the same render with the choices most made at its
//! head.

use super::super::rows::time::stamp;
use super::super::{Desk, Drawn, Ended, State, View, node_ctx, without};
use super::clip::plain;
use super::{LEFT, RIGHT, Reframed, Rows, Side, ZOOM, mark, scrolled, title};
use crate::command::Command;
use crate::graph::ControlRange;
use crate::graph::Node;
use crate::nodes::output::{self as settings, GIF, PNG, RENDER_SETTINGS, SOUND, VIDEO};
use crate::timeline::edit::{Change, Edit};
use crate::timeline::words::framing;
use crate::timeline::{Fps, Frames, LATEST};
use crate::ui::canvas::{self, NodeLayout, OPTION_ROW_PITCH, Row, RowBox, SELECT_HEIGHT};
use crate::ui::context::NodeCtx;
use crate::ui::icon::{self, Icon};
use crate::ui::number::{NumberAction, NumberSpec};
use crate::ui::press::Face;
use crate::ui::project::size_of;
use crate::ui::resolution::{self, Entry, Shown};
use crate::ui::{Effects, OpenControl, Over, cursor, node_widget, popups, theme};
use eframe::egui::{
    Align2, Color32, CursorIcon, Pos2, Rect, Response, Sense, Ui, UiBuilder, WidgetInfo,
    WidgetType, pos2, vec2,
};
use std::collections::HashMap;

/// The frames most asked for, ahead of the picker's own.
const FRAMES: [((u32, u32), &str); 4] = [
    ((1920, 1080), "Wide, 1920×1080"),
    ((1080, 1920), "Upright, 1080×1920"),
    ((1080, 1080), "Square, 1080×1080"),
    ((3840, 2160), "4K, 3840×2160"),
];

/// The frame Upright makes, and the longest side GIF does.
const UPRIGHT: (u32, u32) = (1080, 1920);
const GIF_SIDE: u32 = 640;

fn rows<'a>(view: &'a View<'_>) -> Rows<'a> {
    Rows { view, end: 0.0 }
}

/// The panel with nothing selected.
pub(super) fn timeline(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, out: &mut Drawn) {
    let name = view.graph.workspace(view.frame.workspace);
    let name = name.map_or("Timeline", |w| w.name.as_str());
    title(ui, name, "Timeline", view.theme);
    scrolled(ui, "timeline panel", |ui| {
        let side = &mut desk.side;
        ui.add_space(4.0);
        shape(ui, side, view, out);
        let end = view.long();
        let long = settings::clock(view.timeline.fps.seconds(end));
        rows(view).words(ui, "Length", &format!("{long} ({end} frames)"));
        let looping = usize::from(view.timeline.looping);
        if let Some(i) = rows(view).segments(ui, "Loop", "loop", &["Off", "On"], Some(looping)) {
            change(view, out, "Loop", Change::Looping(i == 1));
        }
        let opens = usize::from(view.timeline.on_open);
        let words = ("Play on open", "play on open");
        if let Some(i) = rows(view).segments(ui, words.0, words.1, &["Off", "On"], Some(opens)) {
            change(view, out, "Play on open", Change::OnOpen(i == 1));
        }
        late(ui, side, view, out);
        ui.add_space(4.0);
        // The Output's own, less what a timeline has no use for: a cable to say it has, and its
        // Render section, which is what Export is.
        let Some(node) = view.graph.get(view.node) else {
            return;
        };
        let (own, tall) = stack(canvas::rows(node).filter(|(row, _)| {
            !matches!(
                row,
                Row::Output(_)
                    | Row::Option(_)
                    | Row::Readout
                    | Row::RenderHeading
                    | Row::Render(_)
            )
        }));
        let fx = &mut out.effects;
        node_rows(ui, side, view, (&own, tall), fx, node_widget::controls);
    });
}

/// How much earlier what is played live goes than it came.
fn late(ui: &mut Ui, side: &mut Side, view: &View<'_>, out: &mut Drawn) {
    let range = ControlRange {
        min: -LATEST,
        max: LATEST,
        step: 1.0,
    };
    let spec = NumberSpec {
        unit: "ms",
        ..plain("Recording delay", (view.timeline.late, false), 0.0, range)
    };
    let (action, band, slot) = rows(view).number(ui, side, "recording delay", &spec, out);
    let words = ui.interact(
        band.with_max_x(slot.min.x),
        ui.id().with("recording delay"),
        Sense::hover(),
    );
    words.on_hover_text(
        "For a microphone or an instrument recorded into a row. If the take sounds late against \
         the other rows, turn this up; if it sounds early, turn it down. It is for the next take. \
         The delay that the computer knows of is taken off already.",
    );
    let to = match action {
        Some(NumberAction::Set(ms)) => ms,
        Some(NumberAction::ResetAll) => 0.0,
        _ => return,
    };
    let edit = Edit::live("Change recording delay", vec![Change::Late(to)]);
    out.edit(view.node, edit);
}

/// One change to the timeline, as a step of its own.
fn change(view: &View<'_>, out: &mut Drawn, name: &'static str, change: Change) {
    out.edit(view.node, Edit::new(name, vec![change]));
}

/// Another frame.
fn reframe(view: &View<'_>, out: &mut Drawn, to: (u32, u32)) {
    let changes = framing(view.timeline, to);
    out.edit(view.node, Edit::new("Change frame size", changes));
}

/// The frame's size and the rate.
fn shape(ui: &mut Ui, side: &mut Side, view: &View<'_>, out: &mut Drawn) {
    let rows = rows(view);
    let frame = view.timeline.frame;
    let band = Rows::band(ui, OPTION_ROW_PITCH);
    rows.label(ui, band, "Size");
    let shown = Shown::Size(frame.0, frame.1);
    let wide = resolution::closed_width(ui.ctx(), shown, ZOOM);
    let tall = SELECT_HEIGHT * ZOOM;
    let at = pos2(band.max.x - RIGHT - wide, band.center().y - tall * 0.5);
    let rect = Rect::from_min_size(at, vec2(wide, tall));
    let name = "timeline size";
    let button = resolution::closed(ui, rect, name, shown, side.sizing, view.theme, ZOOM);
    if button.clicked() {
        side.sizing = !side.sizing;
    }
    if side.sizing {
        let entries = FRAMES.map(|(size, label)| Entry {
            key: label.split(',').next().unwrap_or(label),
            label,
            on: size == frame,
            size: Some(size),
            note: "",
        });
        let at = rect.left_bottom();
        let popped = resolution::popover(ui, at, name, Some(frame), &entries, view.theme);
        let picked = popped.picked.map(|pick| match pick {
            resolution::Pick::Entry(i) => FRAMES[i].0,
            resolution::Pick::Size(w, h) => (w, h),
        });
        if let Some((w, h)) = picked.filter(|size| *size != frame) {
            reframe(view, out, (w, h));
        }
        if popped.dismissed && !button.clicked() {
            side.sizing = false;
        }
    }

    let labels = Fps::ALL.map(Fps::label);
    let labels = labels.each_ref().map(String::as_str);
    let at = Fps::ALL.iter().position(|fps| *fps == view.timeline.fps);
    if let Some(i) = rows.select(ui, "Frames a second", side, &labels, at) {
        change(view, out, "Change frame rate", Change::Fps(Fps::ALL[i]));
    }
}

/// Rows of the timeline's node, one under another, and how far down they reach.
fn stack(rows: impl Iterator<Item = (Row, f32)>) -> (Vec<RowBox>, f32) {
    let mut tall = 0.0;
    let rows = rows.map(|(row, height)| {
        let top = tall;
        tall += height;
        RowBox { row, top, height }
    });
    (rows.collect(), tall)
}

/// These rows of the timeline's node across the panel, in a block `tall`, for `draw` to draw as
/// a node does, and the popup one of them has up. One block of them to a panel: the popup is
/// drawn here, and there is one.
fn node_rows(
    ui: &mut Ui,
    side: &mut Side,
    view: &View<'_>,
    (rows, tall): (&[RowBox], f32),
    fx: &mut Effects,
    draw: impl FnOnce(&mut Ui, &NodeCtx<'_>, &mut Effects, &mut Option<OpenControl>),
) {
    let body = Rows::band(ui, tall);
    let layout = NodeLayout {
        id: view.node,
        rect: Rect::from_min_size(Pos2::ZERO, body.size() / ZOOM),
        height: tall,
        rows,
        regions: &[],
        ports: &[],
    };
    let fires = HashMap::new();
    let Some(cx) = node_ctx(view, layout, (body.min, ZOOM), &fires) else {
        return;
    };
    let previously = side.open;
    let mut open = side.open;
    draw(ui, &cx, fx, &mut open);
    let over = Over {
        frame: view.frame,
        t: cx.t,
        origin: cx.origin,
    };
    popups(ui, &mut side.open, over, previously, open, fx);
}

/// What Export makes at a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Preset {
    Video,
    Upright,
    Gif,
    Transparent,
}

impl Preset {
    const ALL: [Self; 4] = [Self::Video, Self::Upright, Self::Gif, Self::Transparent];

    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Video => ("Video", "MP4"),
            Self::Upright => ("Upright video", "MP4, 1080×1920"),
            Self::Gif => ("GIF", "640 at the longest"),
            Self::Transparent => ("Transparent", "PNG sequence"),
        }
    }

    /// The one the settings come to as they are.
    fn of(writer: &str, (w, h): (u32, u32)) -> Self {
        match writer {
            GIF => Self::Gif,
            PNG => Self::Transparent,
            _ if h > w => Self::Upright,
            _ => Self::Video,
        }
    }

    fn writer(self) -> &'static str {
        match self {
            Self::Video | Self::Upright => VIDEO,
            Self::Gif => GIF,
            Self::Transparent => PNG,
        }
    }

    /// The frame it makes of the timeline's own.
    fn frame(self, (w, h): (u32, u32)) -> (u32, u32) {
        match self {
            Self::Upright if h <= w => UPRIGHT,
            Self::Gif if w.max(h) > GIF_SIDE => {
                let part = f64::from(GIF_SIDE) / f64::from(w.max(h));
                let side = |side: u32| resolution::even(f64::from(side) * part);
                (side(w), side(h))
            }
            _ => (w, h),
        }
    }
}

/// How tall a row is that says what is wrong with what will be made.
const NOTE: f32 = OPTION_ROW_PITCH * 0.8;

/// The panel while a file is being made: what to make, how, what will come of it, and where it
/// went.
pub(super) fn export(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, out: &mut Drawn) {
    let theme = view.theme;
    let bar = title(ui, "Export", "", theme);
    let close = pos2(bar.max.x - RIGHT - 6.0, bar.center().y);
    let close = Rect::from_center_size(close, vec2(14.0, 14.0));
    if mark(ui, close, Icon::Close, "close export", "Close", theme) {
        desk.exporting = false;
    }
    let Some(node) = view.graph.get(view.node) else {
        return;
    };
    scrolled(ui, "export panel", |ui| {
        let side = &mut desk.side;
        ui.add_space(8.0);
        // Undone or chosen by hand since, there is nothing to put back.
        side.reframed = side.reframed.filter(|r| r.made == view.timeline.frame);
        presets(ui, side, view, node.option("writer"), out);
        put_back(ui, side, view, out);
        ui.add_space(4.0);
        shape(ui, side, view, out);

        // Its settings and its button, with room between the two for what will come of them.
        let has = |key: &str| node.def.input(key).is_some() || node.def.option(key).is_some();
        let set = (0..canvas::RENDER_BUTTON).filter(|i| has(RENDER_SETTINGS[*i]));
        let set = set.map(Row::Render);
        let (mut own, tall) = stack(set.map(|row| (row, canvas::row_height(node, row))));
        let (words, room) = (tall + 4.0, OPTION_ROW_PITCH * 3.0 + NOTE * 2.0);
        let button = RowBox {
            row: Row::Render(canvas::RENDER_BUTTON),
            top: words + room + 4.0,
            height: OPTION_ROW_PITCH + 4.0,
        };
        own.push(button);
        let top = ui.cursor().min;
        let tall = button.top + button.height;
        let fx = &mut out.effects;
        node_rows(ui, side, view, (&own, tall), fx, |ui, cx, fx, open| {
            node_widget::render_section(ui, cx, fx, open, ("Export", Face::Main));
        });
        let (from, to) = view.timeline.span();
        let frames = u64::try_from(to - from).unwrap_or(0);
        let size = vec2(ui.available_width(), room * ZOOM);
        let between = Rect::from_min_size(top + vec2(0.0, words * ZOOM), size);
        let mut between = ui.new_child(UiBuilder::new().max_rect(between));
        let to = made(&mut between, view, node, frames);
        ended(ui, view, frames, out);
        if let Some(to) = to.filter(|_| view.render.is_none()) {
            desk.head_to(view.head.at, to);
            out.seek(view.timeline, to);
        }
    });
}

/// What will come of it: how long, about how large and where it goes. Then what there is to know
/// before it is made, on two rows that are there with nothing to say: the files it goes without,
/// and where its pictures end before its sound. The frame a click on that goes to.
fn made(ui: &mut Ui, view: &View<'_>, node: &Node, frames: u64) -> Option<Frames> {
    let rows = rows(view);
    let seconds = frames as f64 / view.timeline.fps.rate();
    let heard = settings::sound_of(view.node, node, SOUND).is_some();
    let sound = if heard { seconds } else { 0.0 };
    let bytes = settings::rough_bytes(node, view.timeline.frame, frames, sound);
    let long = settings::clock(seconds);
    rows.words(ui, "Length", &format!("{long} ({frames} frames)"));
    rows.words(ui, "File size", &rough(bytes));
    rows.words(ui, "Goes to", "Media, under Renders");
    let (names, says) = lost(view);
    if let Some(words) = without(&names) {
        let band = Rows::band(ui, NOTE);
        let line = warned(ui, view, band.with_max_x(band.max.x - RIGHT), &names);
        crate::ui::accessible(&line, WidgetType::Label, format_args!("export {words}"));
        line.on_hover_text(says.join("\n"));
    }
    let from = view.timeline.unseen_from()?;
    let band = Rows::band(ui, NOTE);
    let line = ui.interact(band, ui.id().with("no picture"), Sense::click());
    cursor(&line, CursorIcon::PointingHand);
    let theme = view.theme;
    let words = format!("No picture after {}", stamp(from, view.timeline.fps));
    let ink = if line.hovered() {
        theme.link()
    } else {
        theme.text_primary()
    };
    let at = triangle(ui, band, theme.accent());
    let font = node_widget::tiny(ZOOM);
    let painter = ui.painter();
    painter.text(at, Align2::LEFT_CENTER, &words, font, ink);
    crate::ui::accessible(&line, WidgetType::Link, words);
    let says = "The sound goes on after the last picture. Go there";
    line.on_hover_text(says).clicked().then_some(from)
}

/// The triangle at the start of a row that says something is wrong, and where its words begin.
fn triangle(ui: &Ui, band: Rect, ink: Color32) -> Pos2 {
    let side = 11.0 * ZOOM;
    let at = pos2(band.min.x + LEFT + side * 0.5, band.center().y);
    let mark = Rect::from_center_size(at, vec2(side, side));
    icon::paint(ui.painter(), mark, Icon::Warning, ink);
    pos2(mark.max.x + 4.0, band.center().y)
}

/// The files and patches a film would go without, in the order they are on it, and what is wrong
/// with each.
fn lost(view: &View<'_>) -> (Vec<String>, Vec<String>) {
    let (mut names, mut says) = (Vec::new(), Vec::new());
    for clip in view.timeline.filmed(&view.tags()) {
        let state = view.media.state(&clip.source);
        let name = view.media.name(&clip.source);
        // A video and its own sound are one file.
        if !state.is_lost() || names.contains(&name) {
            continue;
        }
        says.push(match state {
            State::Unreadable => format!("{name} cannot be read"),
            _ => format!("{name} is missing"),
        });
        names.push(name);
    }
    (names, says)
}

/// What a film goes without in a row, as what has gone wrong is said. A long name is cut short
/// rather than the count after it.
fn warned(ui: &Ui, view: &View<'_>, band: Rect, names: &[String]) -> Response {
    let (ink, font) = (view.theme.danger(), node_widget::tiny(ZOOM));
    let mut at = triangle(ui, band, ink);
    let more = match names.len() {
        0 | 1 => String::new(),
        all => format!(" and {} more", all - 1),
    };
    let after = ui.painter().layout_no_wrap(more, font.clone(), ink);
    let painter = ui.painter();
    let said = painter.text(at, Align2::LEFT_CENTER, "Without ", font.clone(), ink);
    at.x = said.max.x;
    let name = names.first().map_or("", String::as_str);
    let room = band.max.x - at.x - after.size().x;
    let keep = node_widget::Keep::Start;
    let (name, _) = node_widget::fit_text(ui.ctx(), &font, name, room, keep);
    at.x = (painter.text(at, Align2::LEFT_CENTER, name, font, ink).max).x;
    painter.galley(at - vec2(0.0, after.size().y * 0.5), after, ink);
    ui.interact(
        band,
        ui.id().with(("warned", band.min.y as i32)),
        Sense::hover(),
    )
}

/// `bytes` to two figures, which is as much as a guess is worth.
fn rough(bytes: u64) -> String {
    if bytes == 0 {
        return "nothing yet".to_owned();
    }
    let ten = 10_u64.pow(bytes.ilog10().saturating_sub(1));
    let text = size_of((bytes + ten / 2) / ten * ten);
    format!("about {}", text.replace(".0 ", " "))
}

/// The four, two by two. One that needs another frame changes the timeline's: a step to undo.
fn presets(ui: &mut Ui, side: &mut Side, view: &View<'_>, writer: &str, out: &mut Drawn) {
    const GAP: f32 = 6.0;
    let frame = view.timeline.frame;
    let on = Preset::of(writer, frame);
    let tall = 36.0;
    let (area, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), tall * 2.0 + GAP), Sense::hover());
    let area = area.shrink2(vec2(RIGHT, 0.0));
    let wide = (area.width() - GAP) * 0.5;
    for (i, preset) in Preset::ALL.into_iter().enumerate() {
        let (across, down) = ((i % 2) as f32, (i / 2) as f32);
        let at = area.min + vec2(across * (wide + GAP), down * (tall + GAP));
        let rect = Rect::from_min_size(at, vec2(wide, tall));
        if !card(ui, rect, preset, preset == on, view) {
            continue;
        }
        if writer != preset.writer() {
            out.effects.commands.push(Command::SetOption {
                node: view.node,
                key: "writer",
                value: preset.writer().to_owned(),
            });
        }
        // From the timeline's own frame, whatever the last preset made of it.
        let was = side.reframed.map_or(frame, |r| r.was);
        let to = preset.frame(was);
        side.reframed = (to != was).then_some(Reframed { was, made: to });
        if to != frame {
            reframe(view, out, to);
            let said = format!("The timeline is {}×{} now. Undo puts it back", to.0, to.1);
            out.said = Some(said);
        }
    }
}

/// One preset: what it makes over what that is.
fn card(ui: &Ui, rect: Rect, preset: Preset, on: bool, view: &View<'_>) -> bool {
    let theme = view.theme;
    let (name, what) = preset.label();
    let button = ui.interact(rect, ui.id().with(("preset", name)), Sense::click());
    button.widget_info(|| {
        let called = format!("export {}", name.to_lowercase());
        WidgetInfo::selected(WidgetType::RadioButton, true, on, called)
    });
    cursor(&button, CursorIcon::PointingHand);
    let (ground, edge) = match (on, button.hovered()) {
        (true, _) => (theme.bg_active(), theme.border_strong()),
        (_, true) => (theme.bg_hover(), theme.edge()),
        _ => (theme.bg_interactive(), theme.edge()),
    };
    crate::ui::field(ui.painter(), rect, ground, None, edge);
    let x = rect.min.x + 9.0;
    let ink = if on {
        theme.text_primary()
    } else {
        theme.text_secondary()
    };
    let lines = [
        (rect.center().y - 7.0, name, theme::FONT_BASE, ink),
        (
            rect.center().y + 8.0,
            what,
            theme::FONT_TINY,
            theme.text_muted(),
        ),
    ];
    for (y, text, size, ink) in lines {
        let font = theme::ui_font(size);
        ui.painter()
            .text(pos2(x, y), Align2::LEFT_CENTER, text, font, ink);
    }
    button.clicked() && view.open()
}

/// What a preset did to the timeline's frame, and the way back. Before one has, what one would.
fn put_back(ui: &mut Ui, side: &mut Side, view: &View<'_>, out: &mut Drawn) {
    let band = Rows::band(ui, OPTION_ROW_PITCH + 4.0);
    let words = side.reframed.map_or_else(
        || "Upright and GIF change the timeline's frame".to_owned(),
        |Reframed { was: (w, h), .. }| format!("The timeline was {w}×{h}"),
    );
    ui.painter().text(
        pos2(band.min.x + LEFT, band.center().y),
        Align2::LEFT_CENTER,
        &words,
        node_widget::tiny(ZOOM),
        view.theme.text_muted(),
    );
    let line = ui.interact(band, ui.id().with("frame note"), Sense::hover());
    crate::ui::accessible(&line, WidgetType::Label, words);
    if let Some(Reframed { was, .. }) = side.reframed
        && rows(view).button(ui, band, "Put it back", "put the frame back")
    {
        side.reframed = None;
        reframe(view, out, was);
    }
}

/// How the last one ended, on a row that is there before one has.
fn ended(ui: &mut Ui, view: &View<'_>, frames: u64, out: &mut Drawn) {
    let theme = view.theme;
    let band = Rows::band(ui, OPTION_ROW_PITCH + 4.0);
    let running = view.render.is_some();
    let file_name = |file: &std::path::Path| {
        let name = file.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    let (words, ink) = match view.ended.filter(|_| !running) {
        Some(Ended::Made(file, _)) => (file_name(file), theme.text_primary()),
        Some(Ended::Canceled) => ("Canceled".to_owned(), theme.text_muted()),
        Some(Ended::Failed(why)) => (why.to_owned(), theme.danger()),
        None if frames == 0 => {
            let none = "Nothing is on the timeline yet".to_owned();
            (none, theme.text_muted())
        }
        None => return,
    };
    let (made, missed) = match view.ended {
        Some(Ended::Made(file, missed)) => (Some(file), missed),
        _ => (None, &[][..]),
    };
    let right = RIGHT + if made.is_some() { 118.0 } else { 0.0 };
    let room = band.with_max_x(band.max.x - right);
    if let Some(what) = without(missed).filter(|_| !running) {
        // The file has its button beside it, and what is not in it is what there is to know.
        let line = warned(ui, view, room, missed);
        let said = format!("exported {words} {what}");
        crate::ui::accessible(&line, WidgetType::Label, said);
        line.on_hover_text(format!("{words} was made without {}", missed.join(", ")));
    } else {
        let font = node_widget::tiny(ZOOM);
        let keep = node_widget::Keep::Start;
        let wide = room.width() - LEFT;
        let (shown, _) = node_widget::fit_text(ui.ctx(), &font, &words, wide, keep);
        let at = pos2(band.min.x + LEFT, band.center().y);
        ui.painter().text(at, Align2::LEFT_CENTER, shown, font, ink);
        let line = ui.interact(band, ui.id().with("export ended"), Sense::hover());
        crate::ui::accessible(&line, WidgetType::Label, format_args!("exported {words}"));
    }
    if let Some(file) = made
        && rows(view).button(ui, band, "Show in folder", "show the export")
    {
        out.reveal = Some(file.to_path_buf());
    }
}
