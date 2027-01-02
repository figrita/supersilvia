// SPDX-License-Identifier: AGPL-3.0-or-later

//! The timeline tab: the picture at the playhead and what is selected above, the rows of clips
//! below.
//!
//! Like the canvas it draws and returns. What a gesture does to the clips is worked out by
//! [`crate::timeline::edit`] and comes back as one [`Command::EditTimeline`] in the same
//! [`Effects`] the canvas returns, so an Output's rows, its render and its pop-out are the
//! canvas's own here. What it remembers between frames and is no part of the document, the
//! selection and where the rows are scrolled to, is a [`Desk`].

mod crossings;
mod rows;
mod side;
mod speeds;
mod viewer;

use crate::command::Command;
use crate::graph::{Graph, Node, NodeId, PortRef, WorkspaceId};
use crate::timeline::edit::{Edit, Lifted};
use crate::timeline::notes::Note;
use crate::timeline::tag::Of;
use crate::timeline::wave::{Loud, Wave};
use crate::timeline::{Clip, ClipId, Frames, Head, Row, RowId, RowKind, Shape, Source, Timeline};
use crate::ui::canvas::{NodeLayout, Transform};
use crate::ui::context::NodeCtx;
use crate::ui::held::HeldCable;
use crate::ui::maininput::Carried;
use crate::ui::theme::Theme;
use crate::ui::{CanvasFrame, Effects, OutputReadout, RenderView};
use eframe::egui::{self, Pos2, Rect, TextureId, Ui, Vec2, vec2};
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// What the tab is drawn from.
pub struct View<'a> {
    pub graph: &'a Graph,
    /// The timeline's node: what an edit names, and the Output it is.
    pub node: NodeId,
    pub timeline: &'a Arc<Timeline>,
    pub head: Head,
    /// How loud it is.
    pub loud: Loud,
    pub media: &'a dyn Media,
    /// How large the picture of each text clip on the frame is, and how many of its pixels are one
    /// of the frame's at a Scale of 1.
    pub lettered: &'a HashMap<ClipId, ((u32, u32), f32)>,
    pub theme: &'a Theme,
    pub lock_cursor: bool,
    /// What the Output says about itself: its decks, its render, its recording.
    pub readout: &'a OutputReadout,
    /// The render running, this one's or another's. The playhead is the render's while it does.
    pub render: Option<RenderView>,
    /// The pictures in windows of their own.
    pub popped: &'a [crate::render::picture::Popped],
    /// What an Output's own rows are drawn from, so the panel's are those rows.
    pub frame: &'a CanvasFrame<'a>,
    /// How the last render of this timeline ended, until another starts.
    pub ended: Option<Ended<'a>>,
    /// The clips last copied.
    pub clipboard: Clipboard<'a>,
    /// The cable in the hand.
    pub held: Option<&'a HeldCable>,
    /// The tag, or the row that is a node, that a link was followed to, and how brightly it says so.
    pub throb: Option<(NodeId, f32)>,
    /// The rows that are armed, and what is being recorded.
    pub takes: Takes,
}

impl View<'_> {
    /// Whether a clip is an Output that reads a tag, and has a picture of its own only while the
    /// playhead is on it.
    fn reads_a_tag(&self, clip: &Clip) -> bool {
        let own = clip.source.output();
        own.is_some_and(|output| !self.graph.tags_into(output).is_empty())
    }

    /// What of this timeline goes into patches.
    fn tags(&self) -> Vec<&Of> {
        self.graph.tags_of(self.node).map(|(_, of)| of).collect()
    }

    /// Whether a row is off and none of it goes into a patch, so no film has any of it.
    fn is_out(&self, row: &Row) -> bool {
        row.off && row.filmed(&self.tags()).next().is_none()
    }

    /// Whether an Output reads a tag of this timeline.
    fn reads_a_tag_here(&self, output: NodeId) -> bool {
        let read = self.graph.tags_into(output);
        let mut tags = self.graph.tags_of(self.node);
        tags.any(|(id, _)| read.contains(&id))
    }

    /// Whether `timeline`, as a hand would leave this one, is of lanes alone.
    fn is_bare(&self, timeline: &Timeline) -> bool {
        let mut lanes = self.graph.node_rows(self.node);
        timeline.clips().next().is_none() && lanes.next().is_some()
    }

    /// What is drawn as its range, with an end at each side to take hold of: the one it was given, or
    /// how long one of lanes alone is, which nothing on it says.
    fn band(&self, timeline: &Timeline) -> Option<(Frames, Frames)> {
        let bare = || self.is_bare(timeline).then(|| timeline.plays());
        timeline.range.or_else(bare)
    }

    /// Where it ends, as it is said to.
    fn long(&self) -> Frames {
        if self.is_bare(self.timeline) {
            self.timeline.plays().1
        } else {
            self.timeline.end()
        }
    }

    /// What is known of a source: nothing where it has not been looked at.
    fn shape(&self, source: &Source) -> Shape {
        self.media.shape(source).unwrap_or_default()
    }

    /// Whether the timeline may change: not while a render is reading it.
    fn open(&self) -> bool {
        self.render.is_none()
    }
}

/// The icon of the node a patch called `name` is named after, with a number or without, and the one
/// made first where it is none of them.
fn icon_of(graph: &Graph, output: NodeId, name: &str) -> &'static str {
    let on = graph.patch_of(output).into_iter();
    let on = on.flat_map(|patch| graph.on_workspace(patch));
    let between = on.filter(|(_, node)| !node.def.is_output);
    let named = |label: &str| {
        let rest = name.strip_prefix(label)?;
        (rest.is_empty() || rest.starts_with(' ')).then_some(label.len())
    };
    between
        .min_by_key(|(id, node)| (Reverse(named(node.def.label)), *id))
        .map_or(crate::nodes::output::DEF.icon, |(_, node)| node.def.icon)
}

/// The clips last copied, as this project can paste them.
#[derive(Debug, Clone, Copy, Default)]
pub enum Clipboard<'a> {
    #[default]
    Empty,
    Here(&'a Lifted),
    /// Notes, which are of no project, in beats.
    Notes(&'a [Note]),
    /// They are of another project, whose files come first ([`Drawn::paste`]).
    Elsewhere,
}

/// How a render ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ended<'a> {
    /// The file it made, or the folder of a sequence, and the files of the timeline that are not
    /// in it.
    Made(&'a std::path::Path, &'a [String]),
    Canceled,
    Failed(&'a str),
}

/// What a film goes without, where it does: `without a.mp4 and 3 more`.
pub fn without(names: &[String]) -> Option<String> {
    let first = names.first()?;
    Some(match names.len() - 1 {
        0 => format!("without {first}"),
        more => format!("without {first} and {more} more"),
    })
}

/// What the rows know of what is on them and cannot read from the clips.
pub trait Media {
    /// What a clip of it is called.
    fn name(&self, source: &Source) -> String;
    /// How long, how large and at what rate it is, once it has been looked at.
    fn shape(&self, source: &Source) -> Option<Shape>;
    fn state(&self, source: &Source) -> State;
    /// Its pictures along its length, where it is a video or a picture and they have been made.
    fn film(&self, source: &Source) -> Option<Film>;
    /// How loud it is along its length, where it has sound and has been listened to.
    fn wave(&self, source: &Source) -> Option<Arc<Wave>>;
    /// Whether a clip of a patch that reads its timeline has had a picture, which it has from then
    /// on.
    fn pictured(&self, timeline: NodeId, clip: ClipId) -> bool;
}

/// Whether a clip's source can be shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Ready,
    /// Being converted, this far through where that is known. It can be cut meanwhile.
    Preparing(Option<f32>),
    /// The file or the patch is not in the project.
    Missing,
    /// The file is there and nothing can be made of it.
    Unreadable,
}

impl State {
    /// Whether a film goes without it.
    pub fn is_lost(self) -> bool {
        matches!(self, Self::Missing | Self::Unreadable)
    }
}

/// A source's pictures, evenly spaced along it, as tiles of one texture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Film {
    pub texture: TextureId,
    /// Tiles across and down the texture, filled row by row.
    pub grid: (u32, u32),
    /// How many tiles are pictures.
    pub count: u32,
    /// Seconds from one tile's picture to the next, the first being the source's first.
    pub every: f64,
    /// Width over height of the picture in a tile.
    pub aspect: f32,
}

impl Film {
    /// Where in the texture the picture of this second is.
    pub fn at(&self, second: f64) -> Rect {
        let last = f64::from(self.count.saturating_sub(1));
        let tile = (second / self.every.max(1e-6)).round().clamp(0.0, last) as u32;
        let size = vec2(1.0 / self.grid.0 as f32, 1.0 / self.grid.1 as f32);
        let at = vec2((tile % self.grid.0) as f32, (tile / self.grid.0) as f32);
        Rect::from_min_size((at * size).to_pos2(), size)
    }
}

/// How one timeline is being looked at. Session state: no part of a save or an undo.
#[derive(Debug, Clone)]
pub struct Desk {
    pub selected: BTreeSet<ClipId>,
    /// The frame at the rows' left edge.
    pub first: f64,
    /// Points to a frame. `None` until the rows have been drawn once, which fits the whole of
    /// the timeline in.
    pub scale: Option<f32>,
    /// How far down the rows are scrolled.
    pub down: f32,
    /// The picture's share of the tab's height.
    pub split: f32,
    /// Whether the picture is shown at all, or the rows have the tab.
    pub picture: bool,
    /// Whether an edge being dragged catches on others.
    pub catching: bool,
    /// Whether the panel is making a file: Export….
    pub exporting: bool,
    /// The text clip whose words are to be typed over, once its box is drawn.
    typing: Option<ClipId>,
    rows: rows::Rows,
    viewer: viewer::Viewer,
    side: side::Side,
}

impl Default for Desk {
    fn default() -> Self {
        Self {
            selected: BTreeSet::new(),
            first: 0.0,
            scale: None,
            down: 0.0,
            split: 0.55,
            picture: true,
            catching: true,
            exporting: false,
            typing: None,
            rows: rows::Rows::default(),
            viewer: viewer::Viewer::default(),
            side: side::Side::default(),
        }
    }
}

/// Take the keyboard from a field in the panel at `side` once something beside the panel is pressed.
/// A click would by itself, and a drag, which chooses the clip it moves, would not: the field would
/// go on with the words of the last one and put them on the next.
fn settle(ui: &Ui, side: Rect) {
    let ctx = ui.ctx();
    let pressed = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()));
    if pressed.flatten().is_none_or(|at| side.contains(at)) {
        return;
    }
    let focused = ctx.memory(eframe::egui::Memory::focused);
    let typed = focused.and_then(|id| ctx.read_response(id));
    if let Some(field) = typed.filter(|field| side.contains(field.rect.center())) {
        field.surrender_focus();
    }
}

impl Desk {
    /// Choose a text clip and take up its words, so what is typed replaces them.
    fn retype(&mut self, clip: ClipId) {
        self.selected = BTreeSet::from([clip]);
        self.exporting = false;
        self.typing = Some(clip);
        self.side.unfold(side::TEXT);
    }

    /// The playhead, at `was` seconds, has been asked to go to this frame: it is in sight there.
    pub(crate) fn head_to(&mut self, was: f64, frame: Frames) {
        self.rows.ask(was, frame);
        self.rows.reveal = true;
    }

    /// Bring what this tag or automation row is of in sight, and choose its clips where it is of
    /// some. False where it is of a row, which is not chosen.
    pub(crate) fn choose_tagged(&mut self, graph: &Graph, node: NodeId) -> bool {
        self.rows.sought = Some(node);
        let Some(Of::Clips(clips)) = graph.get(node).and_then(Node::tag) else {
            return false;
        };
        self.selected.clone_from(clips);
        self.exporting = false;
        true
    }

    /// Drop from the selection what an undo or another edit took away, and have the picture where
    /// there are rows for one.
    fn keep(&mut self, timeline: &Timeline) {
        self.selected.retain(|id| timeline.clip(*id).is_some());
        let mut rows = timeline.rows.iter();
        let pictures = rows.any(|row| row.kind == RowKind::Picture);
        if self.rows.pictures.replace(pictures).unwrap_or(true) != pictures {
            self.picture = pictures;
        }
    }

    /// The clip the panel and the handles are for: the only one selected, or the picture of a
    /// linked pair.
    fn subject<'t>(&self, timeline: &'t Timeline) -> Option<&'t Clip> {
        let mut clips = self.selected.iter().filter_map(|id| timeline.clip(*id));
        let first = clips.next()?;
        let Some(second) = clips.next() else {
            return Some(first);
        };
        let pair = clips.next().is_none() && first.link.is_some() && first.link == second.link;
        let is_picture = |c: &&Clip| c.source.kind() == RowKind::Picture;
        pair.then(|| [first, second].into_iter().find(is_picture))?
    }
}

/// What the tab asked for.
#[derive(Default)]
pub struct Drawn {
    /// The canvas's own: edits, pictures to fill in, pop-outs, renders, recordings.
    pub effects: Effects,
    /// Play, pause and where to, for this timeline's playhead.
    pub transport: Vec<crate::transport::Command>,
    /// Files let go of over the rows from outside, and where.
    pub dropped: Vec<(Vec<std::path::PathBuf>, LetGo)>,
    /// What was let go of over the picture, or over the rows before it was measured, and where.
    pub landed: Option<(Vec<Source>, LetGo)>,
    /// Where the rows are, which show what is in the hand themselves.
    pub rows: Option<Rect>,
    /// A line to be said.
    pub said: Option<String>,
    /// A file to show in the file manager.
    pub reveal: Option<std::path::PathBuf>,
    /// A file of captions to be asked for.
    pub captions: Option<CaptionFile>,
    /// The patch of a clip to open, where it was left.
    pub open: Option<WorkspaceId>,
    /// A frame, on a row or on a new one in front, to lay a patch of the layers under from.
    pub cover: Option<(Option<RowId>, Frames)>,
    /// The clip of a patch that is to play a copy of its own.
    pub duplicate: Option<ClipId>,
    /// A clip to find something in, for a row of events.
    pub find: Option<(ClipId, Find)>,
    /// Clips to keep on the clipboard.
    pub copied: Option<Lifted>,
    /// A frame to paste the clips of another project at.
    pub paste: Option<Frames>,
    /// Record was pressed, or stop.
    pub record: bool,
    /// What is asked of the inputs of rows, after the edits.
    pub asked: Vec<RowAsk>,
    /// A cable that has just been taken up at a row's dot.
    pub cable: Option<HeldCable>,
    /// The one in the hand has landed here.
    pub plugged: bool,
    /// Where the one in the hand comes out of a dot here.
    wire: Option<Pos2>,
}

/// Where files were let go of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LetGo {
    /// On a frame, and a row counted from the middle ([`crate::timeline::edit::placing`]).
    At(Frames, usize),
    /// Nowhere on them: from the playhead's frame on ([`crate::timeline::edit::clear_from`]).
    Next(Frames),
    /// On a clip, for it to play this instead ([`crate::timeline::edit::replacing`]).
    On(ClipId),
}

/// What is found in a clip, for a row of events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Find {
    Beats,
    Bars,
    Chords,
    Pauses,
    /// Where the picture of a video changes to another.
    Shots,
}

impl Find {
    pub const ALL: [Self; 5] = [
        Self::Beats,
        Self::Bars,
        Self::Chords,
        Self::Pauses,
        Self::Shots,
    ];

    /// What its entry says, and its row.
    pub fn label(self) -> &'static str {
        match self {
            Self::Beats => "Beats",
            Self::Bars => "Bars",
            Self::Chords => "Chords",
            Self::Pauses => "Pauses",
            Self::Shots => "Shots",
        }
    }

    pub fn many(self) -> &'static str {
        match self {
            Self::Beats => "beats",
            Self::Bars => "bars",
            Self::Chords => "chords",
            Self::Pauses => "pauses",
            Self::Shots => "shots",
        }
    }

    pub fn one(self) -> &'static str {
        let many = self.many();
        &many[..many.len() - 1]
    }
}

/// What a file of captions is asked for to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionFile {
    /// Be read onto a row of its own.
    Read,
    /// Hold what this row says.
    Write(RowId),
}

impl Drawn {
    /// Edit this timeline. An edit that changes nothing is not sent.
    fn edit(&mut self, node: NodeId, edit: Edit) {
        if !edit.changes.is_empty() {
            let edit = Command::EditTimeline { node, edit };
            self.effects.commands.push(edit);
        }
    }

    /// Put the playhead at the start of a frame.
    fn seek(&mut self, timeline: &Timeline, frame: Frames) {
        let at = timeline.fps.seconds(frame.max(0));
        self.transport.push(crate::transport::Command::Seek(at));
    }
}

/// A patch in the hand, as [`Carried`] is a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedPatch(pub Source);

/// What is in the hand, as what clips would play. `None` where none of it is anything one can.
fn in_hand(ctx: &egui::Context, media: &dyn Media) -> Option<Vec<Source>> {
    if let Some(patch) = egui::DragAndDrop::payload::<CarriedPatch>(ctx) {
        return Some(vec![patch.0.clone()]);
    }
    let files = egui::DragAndDrop::payload::<Carried>(ctx)?;
    let sources = files.0.iter().filter_map(|file| source_of(file));
    let there = sources.filter(|s| media.state(s) != State::Missing);
    let there: Vec<Source> = there.collect();
    (!there.is_empty()).then_some(there)
}

/// Nothing is in the hand: what was is put down, so nothing else it passed over has it too.
fn put_down(ctx: &egui::Context) {
    egui::DragAndDrop::take_payload::<Carried>(ctx);
    egui::DragAndDrop::take_payload::<CarriedPatch>(ctx);
}

/// What is in the hand over the rows, as the clips it would be, and what is known of each once it
/// has been measured.
fn carried(ctx: &egui::Context, media: &dyn Media) -> Option<Vec<(Source, Option<Shape>)>> {
    let clips = in_hand(ctx, media)?.into_iter();
    let clips = clips.map(|source| match media.shape(&source) {
        Some(shape) => (source.measured(shape), Some(shape)),
        None => (source, None),
    });
    Some(clips.collect())
}

/// A file as a clip's source, by what its name says it is. `None` where no row holds one.
pub fn source_of(reference: &str) -> Option<Source> {
    use crate::video::look::Kind;
    let file = reference.to_owned();
    match Kind::of(reference) {
        Kind::Clip => Some(Source::Video(file)),
        Kind::Picture => Some(Source::Picture(file)),
        Kind::Sound => Some(Source::Sound(file)),
        Kind::Model | Kind::Other => None,
    }
}

pub(crate) use rows::keys;
pub use rows::{Clips, Reach, Roll, RowAsk, Takes, Verb};

/// The least height the picture has while it is shown, and the least the rows keep.
const LEAST: (f32, f32) = (140.0, 120.0);

/// The width of the panel at the right of the picture.
const SIDE: f32 = 300.0;

/// How tall the line between the picture and the rows is to a hand.
const SEAM: f32 = 8.0;

/// Draw the tab in the whole of `ui`.
pub fn show(ui: &mut Ui, desk: &mut Desk, view: &View<'_>) -> Drawn {
    let mut out = Drawn::default();
    desk.keep(view.timeline);
    desk.follow();
    // What makes a file is beside the picture.
    desk.picture |= desk.exporting;
    let whole = ui.available_rect_before_wrap();
    let (top, bottom) = whole.split_top_bottom_at_y(whole.min.y + desk.above(whole.height()));
    if desk.picture {
        let (left, right) = top.split_left_right_at_x((top.max.x - SIDE).max(top.center().x));
        // First, so what was typed there is of the clips it was typed for: a press beside it may
        // choose others.
        settle(ui, right);
        part(ui, right, |ui| side::show(ui, desk, view, &mut out));
        part(ui, left, |ui| viewer::show(ui, desk, view, &mut out));
    }
    part(ui, bottom, |ui| rows::show(ui, desk, view, &mut out));
    seam(ui, desk, whole, bottom.min.y, view.theme);
    if let Some(held) = view.held {
        rows::dots::wire(ui, held, out.wire, view.frame.prefs.cable_droop);
    }
    let ctx = ui.ctx();
    desk.rows.keyboard_elsewhere = ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx);
    out.rows = Some(bottom);
    ui.advance_cursor_after_rect(whole);
    out
}

impl Desk {
    /// How much of a tab `room` tall the picture has.
    fn above(&self, room: f32) -> f32 {
        let least = LEAST.0.min(room);
        if self.picture {
            (room * self.split).clamp(least, (room - LEAST.1).max(least))
        } else {
            0.0
        }
    }
}

/// The line between the picture and the rows, at `y`: a drag moves it, one to the top puts the
/// picture away and one back down brings it out, and a double-click puts it where it began.
/// Drawn after both, so the hand on it is its own.
fn seam(ui: &mut Ui, desk: &mut Desk, whole: Rect, y: f32, theme: &Theme) {
    // With the picture away the line is the tab's own top edge, and the hand has all of it under
    // that.
    let middle = y.max(whole.min.y + SEAM * 0.5);
    let strip = Rect::from_x_y_ranges(whole.x_range(), middle - SEAM * 0.5..=middle + SEAM * 0.5);
    let seam = ui.interact(strip, ui.id().with("seam"), egui::Sense::click_and_drag());
    crate::ui::accessible(&seam, egui::WidgetType::Slider, "picture height");
    crate::ui::cursor(&seam, egui::CursorIcon::ResizeVertical);
    let held = seam.hovered() || seam.dragged();
    let ink = if held {
        theme.border_strong()
    } else {
        theme.edge()
    };
    let line = egui::Stroke::new(if held { 2.0 } else { 1.0 }, ink);
    ui.painter().hline(whole.x_range(), y, line);
    if crate::ui::clicked_twice(&seam) {
        let new = Desk::default();
        (desk.split, desk.picture) = (new.split, new.picture);
    } else if let Some(at) = seam.interact_pointer_pos().filter(|_| seam.dragged()) {
        let above = at.y - whole.min.y;
        desk.picture = above > LEAST.0 * 0.5;
        if desk.picture {
            desk.split = above / whole.height().max(1.0);
        } else {
            desk.exporting = false;
        }
    }
}

/// A node as its own rows are drawn from on a canvas, its body `layout` with its corner at
/// `origin`.
fn node_ctx<'a>(
    view: &View<'a>,
    layout: NodeLayout<'a>,
    (origin, zoom): (egui::Pos2, f32),
    fires: &'a HashMap<PortRef, f32>,
) -> Option<NodeCtx<'a>> {
    Some(NodeCtx {
        frame: view.frame,
        id: layout.id,
        node: view.graph.get(layout.id)?,
        layout,
        t: Transform {
            zoom,
            ..Transform::default()
        },
        origin,
        selected: false,
        fires,
        offers: None,
    })
}

/// The frame of `clip` nearest the playhead: what its numbers are read at and set on.
fn nearest(clip: &Clip, view: &View<'_>) -> Frames {
    let head = view.timeline.fps.frame(view.head.at);
    head.clamp(clip.start, clip.end() - 1)
}

/// Draw one part of the tab in its own rect, and nothing of it outside.
fn part(ui: &mut Ui, rect: Rect, draw: impl FnOnce(&mut Ui)) {
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    draw(&mut ui);
}

/// The largest rect of this shape inside `within`, in its middle.
fn letterbox(within: Rect, aspect: f32) -> Rect {
    let size = within.size();
    let wide = (size.y * aspect).min(size.x);
    Rect::from_center_size(within.center(), Vec2::new(wide, wide / aspect.max(1e-6)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::{add_to_graph, find};
    use emath::Pos2;

    /// A patch's icon is that of the node it has the name of, however many there are.
    #[test]
    fn a_patch_has_the_icon_of_the_node_that_names_it() {
        let mut graph = Graph::new();
        let output = add_to_graph(&mut graph, "output", Pos2::ZERO).unwrap();
        let icon = |slug| find(slug).unwrap().icon;
        assert_eq!(icon_of(&graph, output, "Patch"), icon("output"));
        for slug in ["invert", "blur", "mask"] {
            add_to_graph(&mut graph, slug, Pos2::ZERO).unwrap();
        }
        for (name, slug) in [
            ("Invert", "invert"),
            ("Blur", "blur"),
            ("Blur 2", "blur"),
            ("Mask", "mask"),
            ("Blurred", "invert"),
            ("Haze", "invert"),
        ] {
            assert_eq!(icon_of(&graph, output, name), icon(slug), "{name}");
        }
    }
}
