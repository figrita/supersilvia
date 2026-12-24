// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project tab: what the project holds, as a page rather than a modal.
//!
//! **Workspaces** across the top, a card to each in project order, open or not: a closed one
//! has no tab and would otherwise be invisible. **Media** under them, every file in `assets/`
//! and every one the project has made, with one file's details beside it: see [`media`].
//!
//! Like [`crate::ui::show`] and [`crate::ui::tabs::show`] it draws and returns
//! [`ProjectAction`]s; it never mutates, never opens a dialog and never touches a file.
//! Reading a picture off disk, playing one and copying a file out are `App`'s, which is why a
//! card is handed a texture rather than a path.
//!
//! **A thing enters a project at the list and leaves from the thing.** Import… is at the top
//! of each section, because that is the list it adds to; Export is on the card and in the
//! details, because it acts on that one thing.
//!
//! The page itself never scrolls: the workspaces, the files and the details each do, so the
//! search and the buttons stay where they are however much there is.

mod media;

pub use media::{AssetCard, AssetUser, Place, SIZE, SIZES, size_of};
pub(in crate::ui) use media::{Tile, patch, tiles};
pub(crate) use media::{badge_on, face};

use crate::graph::{NodeId, Workspace, WorkspaceId, WorkspaceKind};
use crate::timeline::Timeline;
use crate::ui::icon::{self, Icon};
use crate::ui::menu::why;
use crate::ui::skim::Skims;
use crate::ui::surface::RaisedButton as _;
use crate::ui::tabs;
use crate::ui::theme::{self, Theme};
use crate::video::look::Kind;
use crate::video::preview::Shown;
use eframe::egui::{
    Align, Align2, Button, Color32, CursorIcon, FontId, Id, Key, Layout, Rect, Response,
    ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextureHandle, Ui, UiBuilder, Vec2,
    WidgetInfo, WidgetType, pos2, vec2,
};
use std::collections::{BTreeSet, HashMap};

/// The icon a file shows where there is no picture of it.
pub fn icon_for(name: &str) -> &'static str {
    match Kind::of(name) {
        Kind::Clip => "🎬",
        Kind::Picture => "🖼",
        Kind::Sound => "🔊",
        Kind::Model => "🫖",
        Kind::Look => "🦎",
        Kind::Other => "📄",
    }
}

/// Between two cards, and between two parts of the page.
const GAP: f32 = 10.0;
/// The narrowest a workspace's card is. They share the row's width evenly.
const CARD: f32 = 180.0;
/// The two lines under a card's picture.
const LINE: f32 = 18.0;
const CAPTION: f32 = 2.0 * LINE + 4.0;
/// The most of the page's height the workspaces take before they scroll.
const WORKSPACES: f32 = 0.42;

/// What the project tab asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectAction {
    /// Give this workspace a tab and show it.
    Open(WorkspaceId),
    /// Take its tab away. Its nodes stay in the project.
    Close(WorkspaceId),
    /// Add a workspace of this kind, open it and show it.
    Add(WorkspaceKind),
    /// An edit, so `App` sends it to the bus.
    Rename { id: WorkspaceId, name: String },
    /// The same: a workspace's one line about itself.
    SetBlurb { id: WorkspaceId, blurb: String },
    /// An edit too, and it takes the nodes shown only here with it, so `App` asks first where
    /// there are any.
    Delete(WorkspaceId),
    /// Move a workspace to an index in project order, which is tab order.
    Move { id: WorkspaceId, to: usize },
    /// Copy it whole, beside it, as one undo step.
    Duplicate(WorkspaceId),
    /// Write this workspace out, with its assets, wherever the folder dialog says.
    Export(WorkspaceId),
    /// Take a `.ssw` into this project. The dialog is `App`'s to open.
    ImportWorkspace,
    /// Copy a file into `assets/`.
    ImportAsset,
    /// Copy one file back out to a folder.
    ExportAsset(String),
    /// Open the folder the file is in, in the desktop's file manager.
    RevealAsset(String),
    /// Delete the file, which `App` asks about first, since no undo brings it back.
    RemoveAsset(String),
    /// Call the file this, keeping its ending.
    RenameAsset { reference: String, stem: String },
    /// Point everything that plays this asset at another file.
    ReplaceAsset(String),
    /// Bring something the project made into its assets.
    UseAsMedia(String),
    /// Open the folder the media is in.
    ShowMediaFolder,
    /// Play the file in the details, or stop it.
    Play(bool),
    /// Take it to this many seconds in.
    Seek(f64),
    /// The size of a file's picture, a preference.
    SetMediaSize(f32),
    /// Show the workspace this node is on and center it. Session state, not an edit.
    Navigate {
        workspace: WorkspaceId,
        node: NodeId,
    },
    /// Unfold the Main Input panel.
    ShowMainInput,
}

/// A line of text being typed over what it names.
#[derive(Debug)]
struct Typing<T> {
    what: T,
    text: String,
    /// Whether the editor has been given the keyboard yet. Asked for once, not every frame.
    focused: bool,
}

/// What a [`Typing`] ended a frame with.
enum Typed {
    Still,
    Dropped,
    Done(String),
}

impl<T> Typing<T> {
    fn new(what: T, text: &str) -> Self {
        Self {
            what,
            text: text.to_owned(),
            focused: false,
        }
    }

    /// One that is always there, and takes the keyboard only when it is clicked.
    fn shown(what: T, text: &str) -> Self {
        Self {
            focused: true,
            ..Self::new(what, text)
        }
    }

    /// Draw the editor in `rect`. Enter and clicking away commit, Escape drops it: the same
    /// three answers the tab bar's editor gives.
    fn show(&mut self, ui: &mut Ui, rect: Rect, name: &str, hint: &str) -> Typed {
        let editor = ui.put(
            rect,
            TextEdit::singleline(&mut self.text)
                .id(Id::new(("project tab", name)))
                .hint_text(hint)
                .margin(vec2(4.0, 0.0)),
        );
        crate::ui::accessible(&editor, WidgetType::TextEdit, name);
        if !std::mem::replace(&mut self.focused, true) {
            editor.request_focus();
        }
        if editor.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            Typed::Dropped
        } else if editor.lost_focus() {
            Typed::Done(self.text.trim().to_owned())
        } else {
            Typed::Still
        }
    }
}

/// The page's own state: a name being typed, a card being dragged, which files are listed and
/// which one is chosen.
///
/// Session state the way `CanvasState` is — not in any file, not undoable.
#[derive(Debug, Default)]
pub struct ProjectState {
    renaming: Option<Typing<WorkspaceId>>,
    describing: Option<Typing<WorkspaceId>>,
    /// The card under the pointer during a reorder drag.
    dragging: Option<WorkspaceId>,
    /// The workspaces are folded away to their heading.
    folded: bool,
    media: media::MediaState,
}

impl ProjectState {
    /// The file the details are about.
    pub fn selected(&self) -> Option<&str> {
        self.media.selected.as_deref()
    }

    /// Choose a file, and list whatever shows it.
    pub fn select(&mut self, reference: impl Into<String>) {
        self.media.select(reference.into());
    }
}

/// What is on a workspace.
#[derive(Default)]
pub struct Holds<'a> {
    pub nodes: usize,
    /// Whether an Output is among them, which is what its picture is of.
    pub output: bool,
    /// The timeline it is, where it is one.
    pub timeline: Option<&'a Timeline>,
    /// What it does to a timeline's clip, where it is one line of effects on it.
    pub effects: Vec<&'static str>,
}

impl Holds<'_> {
    /// In words: how many nodes, or its effects by name for the patch of a clip, or how long a
    /// timeline is and of how many clips.
    fn said(&self) -> String {
        let Some(timeline) = self.timeline else {
            return match self.effects[..] {
                [] => node_count(self.nodes),
                _ => self.effects.join(", "),
            };
        };
        let clips = match timeline.clips().count() {
            0 => return "No clips yet".to_owned(),
            1 => "1 clip".to_owned(),
            n => format!("{n} clips"),
        };
        let seconds = timeline.fps.seconds(timeline.end());
        format!("{}, {clips}", crate::nodes::output::clock(seconds))
    }
}

/// Everything the page needs to draw itself, read-only.
pub struct ProjectPage<'a> {
    pub workspaces: &'a [Workspace],
    pub open: &'a BTreeSet<WorkspaceId>,
    /// What is on each workspace, for the line under its name.
    pub holds: &'a dyn Fn(WorkspaceId) -> Holds<'a>,
    /// Each workspace's picture, where one has been read off disk. A workspace with no
    /// entry, or a `None`, gets the placeholder.
    pub thumbnails: &'a HashMap<WorkspaceId, Option<TextureHandle>>,
    /// Every file in `assets/`, in name order, and then every one the project has made.
    pub files: &'a [AssetCard],
    /// How wide a file's picture is.
    pub media_size: f32,
    /// The chosen file as it plays, and its picture now.
    pub preview: Option<(Shown, Option<TextureHandle>)>,
}

/// Draw the page and return every action the interaction asked for.
pub fn show(
    ui: &mut Ui,
    (state, skims): (&mut ProjectState, &mut Skims),
    page: &ProjectPage<'_>,
    theme: &Theme,
) -> Vec<ProjectAction> {
    let mut actions = Vec::new();
    let height = ui.available_height();
    workspaces_bar(ui, state, page, theme, &mut actions);
    if state.folded {
        state.dragging = None;
    } else {
        ui.add_space(4.0);
        ScrollArea::vertical()
            .id_salt("workspaces")
            .max_height((height * WORKSPACES).max(CARD * 0.7))
            .auto_shrink([false, true])
            .show(ui, |ui| workspaces(ui, state, page, theme, &mut actions));
    }
    ui.add_space(GAP);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        line.x_range(),
        line.center().y,
        Stroke::new(1.0, theme.border_subtle()),
    );
    ui.add_space(GAP * 0.5);
    media::show(ui, (&mut state.media, skims), page, theme, &mut actions);
    actions
}

/// The heading that folds the workspaces, how many there are, and what adds one.
fn workspaces_bar(
    ui: &mut Ui,
    state: &mut ProjectState,
    page: &ProjectPage<'_>,
    theme: &Theme,
    actions: &mut Vec<ProjectAction>,
) {
    ui.horizontal(|ui| {
        let fold = if state.folded {
            Icon::TriangleRight
        } else {
            Icon::TriangleDown
        };
        let title = ui
            .scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
                let (at, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                icon::paint(ui.painter(), at, fold, theme.text_muted());
                crate::ui::panel::heading(ui, "Workspaces", theme);
                quiet(ui, &page.workspaces.len().to_string(), theme);
            })
            .response;
        crate::ui::cursor(&title, CursorIcon::PointingHand);
        crate::ui::accessible(
            &title,
            WidgetType::Button,
            if state.folded {
                "show workspaces"
            } else {
                "hide workspaces"
            },
        );
        if title.clicked() {
            state.folded = !state.folded;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let kinds = |ui: &mut Ui| {
                for kind in WorkspaceKind::ALL.iter().copied() {
                    if ui.button(tabs::label_of(kind)).clicked() {
                        actions.push(ProjectAction::Add(kind));
                        ui.close();
                    }
                }
            };
            crate::ui::surface::on_raised(
                ui,
                |ui| ui.menu_button("New workspace", kinds),
                |shown| &shown.response,
            );
            // A workspace enters the project at the list it joins, which is this one.
            if ui.raised_button("Import…").clicked() {
                actions.push(ProjectAction::ImportWorkspace);
            }
        });
    });
}

/// A line of the secondary kind: a count, a size.
fn quiet(ui: &mut Ui, text: &str, theme: &Theme) -> Response {
    ui.add(
        eframe::egui::Label::new(eframe::egui::RichText::new(text).color(theme.text_muted()))
            .truncate(),
    )
}

/// Cards of at least `least` side by side across `width`: how many, and how wide each is.
fn columns(width: f32, least: f32) -> (usize, f32) {
    let count = (((width + GAP) / (least + GAP)).floor() as usize).max(1);
    let each = (width - GAP * (count - 1) as f32) / count as f32;
    (count, each.floor())
}

/// A 16:9 picture `width` across.
fn wide(width: f32) -> Vec2 {
    vec2(width, (width * 9.0 / 16.0).round())
}

fn workspaces(
    ui: &mut Ui,
    state: &mut ProjectState,
    page: &ProjectPage<'_>,
    theme: &Theme,
    actions: &mut Vec<ProjectAction>,
) {
    let (count, width) = columns(ui.available_width(), CARD);
    let size = wide(width) + vec2(0.0, CAPTION);
    let rows = page.workspaces.len().div_ceil(count);
    let height = rows as f32 * (size.y + GAP) - GAP;
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    // Where each card is, so a dropped card knows which index it was dropped on.
    let place = |i: usize| {
        let at = vec2(
            (i % count) as f32 * (size.x + GAP),
            (i / count) as f32 * (size.y + GAP),
        );
        Rect::from_min_size(all.min + at, size)
    };
    for (i, workspace) in page.workspaces.iter().enumerate() {
        card(ui, state, page, workspace, place(i), theme, actions);
    }

    let Some(id) = state.dragging else {
        return;
    };
    let from = page.workspaces.iter().position(|w| w.id == id);
    let over = ui.ctx().pointer_latest_pos().and_then(|at| {
        (0..page.workspaces.len()).find(|i| place(*i).expand(GAP * 0.5).contains(at))
    });
    if let (Some(from), Some(to)) = (from, over)
        && from != to
    {
        // A line down the side it would land on.
        let rect = place(to);
        let x = if to < from {
            rect.min.x - GAP * 0.5
        } else {
            rect.max.x + GAP * 0.5
        };
        ui.painter()
            .vline(x, rect.y_range(), Stroke::new(2.0, theme.primary()));
        if ui.input(|i| i.pointer.any_released()) {
            actions.push(ProjectAction::Move { id, to });
        }
    }
    if !ui.input(|i| i.pointer.any_down()) {
        state.dragging = None;
    }
}

/// One workspace: its picture, which opens it and is what a drag moves, and under it its name
/// and what it says about itself.
fn card(
    ui: &mut Ui,
    state: &mut ProjectState,
    page: &ProjectPage<'_>,
    workspace: &Workspace,
    rect: Rect,
    theme: &Theme,
    actions: &mut Vec<ProjectAction>,
) {
    let id = workspace.id;
    let is_open = page.open.contains(&id);
    let holds = (page.holds)(id);
    let base = ui.id().with(("workspace", id));

    let screen = Rect::from_min_size(rect.min, wide(rect.width()));
    let picture = ui.interact(screen, base.with("picture"), Sense::click_and_drag());
    let texture = page.thumbnails.get(&id).and_then(Option::as_ref);
    paint_picture(ui, theme, texture, screen, Color32::WHITE);
    if texture.is_none() {
        let why = if holds.output {
            "No picture until it is saved"
        } else {
            "No Output yet"
        };
        ui.painter().text(
            screen.center(),
            Align2::CENTER_CENTER,
            why,
            theme::ui_font(theme::FONT_BASE),
            theme.text_muted(),
        );
    }
    let line = if state.dragging == Some(id) || picture.has_focus() {
        theme.primary()
    } else if picture.hovered() || is_open {
        theme.border_strong()
    } else {
        theme.border_subtle()
    };
    outline(ui, screen, line);
    crate::ui::cursor(
        &picture,
        if picture.dragged() {
            CursorIcon::Grabbing
        } else {
            CursorIcon::PointingHand
        },
    );
    let name = format!("workspace card {}", workspace.name);
    picture.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, is_open, name.clone()));
    if picture.clicked() {
        // Click opens and activates, whether or not it had a tab.
        actions.push(ProjectAction::Open(id));
    }
    if picture.drag_started() {
        state.dragging = Some(id);
    }

    // The two lines, clear of the button at their end.
    let button = ui.spacing().interact_size.y;
    let text = Rect::from_min_max(
        pos2(rect.min.x + 2.0, screen.max.y + 4.0),
        pos2(rect.max.x - button - 4.0, rect.max.y),
    );
    let (mut title, under) = text.split_top_bottom_at_y(text.min.y + LINE);
    let mut said = if workspace.blurb.is_empty() {
        holds.said()
    } else {
        workspace.blurb.clone()
    };
    if !is_open {
        said.push_str(", closed");
    }
    let caption = ui.interact(text, base.with("caption"), Sense::click());
    crate::ui::accessible(
        &caption,
        WidgetType::Label,
        format_args!(
            "{}: {}, {said}",
            workspace.name,
            tabs::label_of(workspace.kind)
        ),
    );
    if crate::ui::clicked_twice(&caption) {
        state.renaming = Some(Typing::new(id, &workspace.name));
    }

    // The mark its tab wears.
    if let Some(mark) = tabs::icon_of(workspace.kind) {
        let (at, rest) = title.split_left_right_at_x(title.min.x + LINE);
        let at = Rect::from_center_size(at.center() - vec2(2.0, 0.0), Vec2::splat(12.0));
        icon::paint(ui.painter(), at, mark, theme.text_secondary());
        title = rest;
    }

    if let Some(typing) = state.renaming.as_mut().filter(|t| t.what == id) {
        match typing.show(ui, title, "workspace name", "") {
            Typed::Still => {}
            Typed::Dropped => state.renaming = None,
            Typed::Done(name) => {
                state.renaming = None;
                if !name.is_empty() && name != workspace.name {
                    actions.push(ProjectAction::Rename { id, name });
                }
            }
        }
    } else {
        line_of(
            ui,
            title,
            &workspace.name,
            theme::FONT_BASE,
            theme.text_primary(),
        );
    }
    if let Some(typing) = state.describing.as_mut().filter(|t| t.what == id) {
        match typing.show(ui, under, "workspace description", "What it is for") {
            Typed::Still => {}
            Typed::Dropped => state.describing = None,
            Typed::Done(blurb) => {
                state.describing = None;
                if blurb != workspace.blurb {
                    actions.push(ProjectAction::SetBlurb { id, blurb });
                }
            }
        }
    } else {
        line_of(ui, under, &said, theme::FONT_BASE - 1.0, theme.text_muted());
    }

    let mut menu = |ui: &mut Ui| card_menu(ui, state, page, workspace, is_open, actions);
    picture.context_menu(&mut menu);
    caption.context_menu(&mut menu);
    let corner = Rect::from_min_size(
        pos2(rect.max.x - button, screen.max.y + 4.0),
        Vec2::splat(button),
    );
    ui.scope_builder(UiBuilder::new().max_rect(corner), |ui| {
        icon::menu_button(
            ui,
            Icon::More,
            &format!("more for {}", workspace.name),
            menu,
        );
    });
}

/// What can be done with a workspace, on its button and on a right click.
fn card_menu(
    ui: &mut Ui,
    state: &mut ProjectState,
    page: &ProjectPage<'_>,
    workspace: &Workspace,
    is_open: bool,
    actions: &mut Vec<ProjectAction>,
) {
    let id = workspace.id;
    let mut chosen = None;
    if is_open {
        if ui.button("Close tab").clicked() {
            chosen = Some(ProjectAction::Close(id));
        }
    } else if ui.button("Open tab").clicked() {
        chosen = Some(ProjectAction::Open(id));
    }
    if ui.button("Rename").clicked() {
        state.renaming = Some(Typing::new(id, &workspace.name));
        ui.close();
    }
    if ui.button("Edit description").clicked() {
        state.describing = Some(Typing::new(id, &workspace.blurb));
        ui.close();
    }
    if ui.button("Duplicate").clicked() {
        chosen = Some(ProjectAction::Duplicate(id));
    }
    // Export leaves from the thing, so it is on the card as well as on the Workspace menu.
    if ui.button("Export…").clicked() {
        chosen = Some(ProjectAction::Export(id));
    }
    ui.separator();
    let delete = ui
        .add_enabled(page.workspaces.len() > 1, Button::new("Delete…"))
        .on_disabled_hover_text(why::ONLY_WORKSPACE);
    if delete.clicked() {
        chosen = Some(ProjectAction::Delete(id));
    }
    if let Some(action) = chosen {
        actions.push(action);
        ui.close();
    }
}

/// One line of text in `rect`, cut in its middle where it is too long: a name's end is as often
/// what tells it from the next as its start is.
fn line_of(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    let font = theme::ui_font(size);
    let lay = |text: String| ui.painter().layout_no_wrap(text, font.clone(), color);
    let mut galley = lay(text.to_owned());
    let mut fits = text.chars().count();
    while galley.size().x > rect.width() && fits > 1 {
        let less = (fits as f32 * rect.width() / galley.size().x) as usize;
        fits = less.min(fits - 1);
        galley = lay(crate::ui::prefs::middle_cut(text, fits));
    }
    let at = pos2(rect.min.x, rect.center().y - galley.size().y * 0.5);
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(at, galley, color);
}

fn outline(ui: &Ui, rect: Rect, color: Color32) {
    ui.painter().rect_stroke(
        rect,
        theme::RADIUS_SM,
        Stroke::new(1.0, color),
        StrokeKind::Inside,
    );
}

/// The black a picture stands on, and the picture letterboxed in it where there is one.
fn paint_picture(
    ui: &Ui,
    theme: &Theme,
    texture: Option<&TextureHandle>,
    rect: Rect,
    tint: Color32,
) {
    ui.painter()
        .rect_filled(rect, theme::RADIUS_SM, theme.screen_off());
    if let Some(texture) = texture {
        let picture = texture.size_vec2();
        let scale = f32::min(rect.width() / picture.x, rect.height() / picture.y);
        eframe::egui::Image::new(texture)
            .corner_radius(theme::RADIUS_SM)
            .tint(tint)
            .paint_at(ui, Rect::from_center_size(rect.center(), picture * scale));
    }
}

/// A card's picture, letterboxed inside the space reserved for it — or the placeholder
/// rectangle and an icon where there is none, so the layout is the same either way.
pub fn picture(
    ui: &mut Ui,
    theme: &Theme,
    texture: Option<&TextureHandle>,
    size: Vec2,
    icon: &str,
) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    paint_picture(ui, theme, texture, rect, Color32::WHITE);
    if texture.is_none() {
        placeholder(ui, theme, rect, icon);
    }
    outline(ui, rect, theme.border_subtle());
}

/// A picture in `rect`, letterboxed on the black it stands on.
pub(crate) fn picture_in(ui: &Ui, theme: &Theme, texture: Option<&TextureHandle>, rect: Rect) {
    paint_picture(ui, theme, texture, rect, Color32::WHITE);
}

/// The icon in an empty picture.
fn placeholder(ui: &Ui, theme: &Theme, rect: Rect, icon: &str) {
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(rect.height().min(120.0) * 0.4),
        theme.text_muted(),
    );
}

/// Give a widget the name the accessibility tree sees, where the text on it is not unique.
///
/// **The widget carries the name; the geometry carries the click** — the same split cables and
/// tags are drawn under.
fn named(response: Response, name: &str) -> Response {
    crate::ui::accessible(&response, WidgetType::Button, name);
    response
}

/// "3 nodes", and "1 node".
pub fn node_count(n: usize) -> String {
    if n == 1 {
        "1 node".to_string()
    } else {
        format!("{n} nodes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::{Clip, ClipId, Row, RowId, RowKind, Source};

    /// A timeline is one node, which is nothing to say of it: it says how long it is instead.
    #[test]
    fn a_timeline_says_how_long_it_is_and_not_how_many_nodes() {
        let mut timeline = Timeline::default();
        let said = |timeline: &Timeline| {
            Holds {
                nodes: 1,
                output: true,
                timeline: Some(timeline),
                effects: Vec::new(),
            }
            .said()
        };
        timeline.rows.clear();
        assert_eq!(said(&timeline), "No clips yet");
        // 30 frames a second: 90 frames after the first 60 end at five seconds.
        let clip = |id, start, length| {
            Clip::new(
                ClipId(id),
                Source::Sound("assets/a.wav".into()),
                start,
                length,
            )
        };
        let mut row = Row::new(RowId(1), RowKind::Sound);
        row.clips = vec![clip(1, 0, 60)];
        timeline.rows.push(row);
        assert_eq!(said(&timeline), "0:02, 1 clip");
        timeline.rows[0].clips.push(clip(2, 60, 90));
        assert_eq!(said(&timeline), "0:05, 2 clips");
        let mut patch = Holds {
            nodes: 4,
            ..Holds::default()
        };
        assert_eq!(patch.said(), "4 nodes");
        patch.effects = vec!["Blur", "Vignette"];
        assert_eq!(
            patch.said(),
            "Blur, Vignette",
            "and a clip's says what is on it"
        );
    }
}
