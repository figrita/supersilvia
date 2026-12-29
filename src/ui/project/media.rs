// SPDX-License-Identifier: AGPL-3.0-or-later

//! The project tab's Media: every file the project holds, and one of them up close.
//!
//! A grid of tiles, found by name, by kind, by being unused, and by being something the project
//! made. Beside it are the details of the chosen one: it plays there, takes another name there,
//! and says which nodes play it. With none chosen the details are about all of them.
//!
//! Only the tiles in sight are drawn, so a project of a thousand files costs a screenful.

use super::{
    GAP, LINE, ProjectAction, ProjectPage, Typed, Typing, columns, icon_for, line_of, named,
    outline, paint_picture, placeholder, quiet, wide,
};
use crate::graph::{NodeId, WorkspaceId};
use crate::nodes::output::clock;
use crate::project::AssetInfo;
use crate::ui::icon::{self, Icon};
use crate::ui::surface::{RaisedButton as _, RaisedSelect as _};
use crate::ui::theme::{self, Theme};
use crate::ui::{panel, player, press};
use crate::video::look::Kind;
use eframe::egui::{
    Align, Align2, Button, Color32, ComboBox, CursorIcon, Layout, Rect, Response, ScrollArea,
    Sense, Stroke, TextEdit, TextureHandle, Ui, UiBuilder, WidgetInfo, WidgetType, pos2, vec2,
};

/// How wide a file's picture is until somebody slides it, and how far it slides.
pub const SIZE: f32 = 150.0;
pub const SIZES: (f32, f32) = (90.0, 320.0);

/// How wide the details are beside the grid, and the narrowest page they are beside it on: on a
/// narrower one a chosen file's take the grid's place.
const DETAILS: f32 = 320.0;
const BESIDE: f32 = 640.0;

/// How large the filter's captions are, of the size a node wears them at.
const FILTER: f32 = 1.2;

/// The size slider's track.
const SLIDER: f32 = 90.0;

/// Where a file is played.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// On a node, and which workspace clicking it goes to: the first open one the node is on.
    Node {
        node: NodeId,
        workspace: WorkspaceId,
    },
    MainInput,
}

/// One thing that plays a file, and where to go to see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetUser {
    pub place: Place,
    /// `video3.file on Tunnel`, which is what the tree and the link both say.
    pub label: String,
}

/// One of the project's files, as the page draws it.
pub struct AssetCard {
    pub info: AssetInfo,
    /// What plays it. Empty is what makes Remove possible.
    pub users: Vec<AssetUser>,
    /// A small picture of it, for the formats there is one for.
    pub thumbnail: Option<TextureHandle>,
    /// How long it plays, where that is known.
    pub seconds: Option<f64>,
    /// Why it cannot be read, or its picture cannot.
    pub trouble: Option<String>,
    /// A node painted it and names it itself, so it takes no other name.
    pub painted: bool,
    /// How long ago it came, in words.
    pub added: String,
}

impl AssetCard {
    /// Whether it is media nothing plays.
    fn unused(&self) -> bool {
        self.users.is_empty() && !self.info.is_made()
    }
}

/// Which files are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Filter {
    #[default]
    All,
    Images,
    Video,
    Audio,
    Unused,
    Renders,
}

impl Filter {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Images,
        Self::Video,
        Self::Audio,
        Self::Unused,
        Self::Renders,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Images => "Images",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Unused => "Unused",
            Self::Renders => "Renders",
        }
    }

    /// What the project made is not its media until it is brought in, so it is listed only
    /// under its own name.
    fn takes(self, file: &AssetCard) -> bool {
        file.info.is_made() == (self == Self::Renders)
            && match self {
                Self::All | Self::Renders => true,
                Self::Images => file.info.kind() == Kind::Picture,
                Self::Video => file.info.kind() == Kind::Clip,
                Self::Audio => file.info.kind() == Kind::Sound,
                Self::Unused => file.unused(),
            }
    }
}

/// What order they are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Sort {
    #[default]
    Name,
    Newest,
    Largest,
}

impl Sort {
    const ALL: [Self; 3] = [Self::Name, Self::Newest, Self::Largest];

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Newest => "Newest",
            Self::Largest => "Largest",
        }
    }

    fn apply(self, files: &mut [&AssetCard]) {
        match self {
            Self::Name => files.sort_by_cached_key(|f| f.info.name.to_lowercase()),
            Self::Newest => files.sort_by_key(|f| std::cmp::Reverse(f.info.modified)),
            Self::Largest => files.sort_by_key(|f| std::cmp::Reverse(f.info.size)),
        }
    }
}

/// What is listed and what is chosen.
#[derive(Debug, Default)]
pub(super) struct MediaState {
    search: String,
    filter: Filter,
    sort: Sort,
    pub(super) selected: Option<String>,
    /// The chosen file's name while it is being typed.
    naming: Option<Typing<String>>,
}

impl MediaState {
    pub(super) fn select(&mut self, reference: String) {
        self.search.clear();
        self.filter = if reference.starts_with(crate::project::ASSETS) {
            Filter::All
        } else {
            Filter::Renders
        };
        self.selected = Some(reference);
    }
}

pub(super) fn show(
    ui: &mut Ui,
    state: &mut MediaState,
    page: &ProjectPage<'_>,
    theme: &Theme,
    actions: &mut Vec<ProjectAction>,
) {
    let chosen = state
        .selected
        .as_ref()
        .and_then(|r| page.files.iter().find(|f| f.info.reference == *r));
    if chosen.is_none() {
        // It was removed, here or by somebody else.
        state.selected = None;
    }
    // A name being typed when another file was chosen is kept, as clicking away keeps one.
    if state.naming.as_ref().map(|t| &t.what) != state.selected.as_ref()
        && let Some(typing) = state.naming.take()
    {
        actions.extend(renamed(page, typing));
    }

    let area = ui.available_rect_before_wrap();
    let beside = area.width() >= BESIDE;
    let (files, details) = if beside {
        area.split_left_right_at_x(area.max.x - DETAILS)
    } else {
        (area, area)
    };
    if beside || chosen.is_none() {
        ui.scope_builder(UiBuilder::new().max_rect(files), |ui| {
            ui.set_clip_rect(files.intersect(ui.clip_rect()));
            bar(ui, state, page, theme, actions);
            tools(ui, state, page, theme);
            let search = state.search.trim().to_lowercase();
            let mut listed: Vec<&AssetCard> = (page.files.iter())
                .filter(|f| state.filter.takes(f) && f.info.name.to_lowercase().contains(&search))
                .collect();
            state.sort.apply(&mut listed);
            grid(ui, state, page, &listed, theme);
        });
    }
    if !beside && chosen.is_none() {
        return;
    }
    let inner = if beside {
        ui.painter().vline(
            details.min.x + GAP,
            details.y_range(),
            Stroke::new(1.0, theme.border_subtle()),
        );
        details.with_min_x(details.min.x + 2.0 * GAP)
    } else {
        details
    };
    ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
        if !beside {
            ui.horizontal(|ui| {
                if icon::button(ui, Icon::ChevronLeft, "back to all media").clicked() {
                    state.selected = None;
                }
                panel::heading(ui, "All media", theme);
            });
        }
        ScrollArea::vertical()
            .id_salt("file details")
            .auto_shrink([false, false])
            .show(ui, |ui| match chosen {
                Some(file) => one(ui, state, page, file, theme, actions),
                None => all(ui, state, page, theme, actions),
            });
    });
}

/// The rename a typed name asks for, where it is another name.
fn renamed(page: &ProjectPage<'_>, typing: Typing<String>) -> Option<ProjectAction> {
    let file = (page.files.iter()).find(|f| f.info.reference == typing.what)?;
    let stem = typing.text.trim().to_owned();
    (!stem.is_empty() && stem != stem_of(file).0).then_some(ProjectAction::RenameAsset {
        reference: typing.what,
        stem,
    })
}

/// A file's name, and the ending that says what it is. A folder of pictures has none.
fn stem_of(file: &AssetCard) -> (&str, &str) {
    match file.info.name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() && file.info.frames == 0 => (stem, ending),
        _ => (file.info.name.as_str(), ""),
    }
}

/// How many files, and how large together.
fn count_of<'a>(files: impl Iterator<Item = &'a AssetCard>) -> (usize, u64) {
    files.fold((0, 0), |(n, size), f| (n + 1, size + f.info.size))
}

fn files_of(n: usize) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

/// How much there is, what orders it, how large its pictures are, and what adds to it.
fn bar(
    ui: &mut Ui,
    state: &mut MediaState,
    page: &ProjectPage<'_>,
    theme: &Theme,
    actions: &mut Vec<ProjectAction>,
) {
    ui.horizontal(|ui| {
        panel::heading(ui, "Media", theme);
        let (n, size) = count_of(page.files.iter().filter(|f| !f.info.is_made()));
        if n > 0 {
            let said = format!("{}, {}", files_of(n), size_of(size));
            quiet(ui, &said, theme);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if named(ui.raised_button("Import…"), "import asset").clicked() {
                actions.push(ProjectAction::ImportAsset);
            }
            let sort = ComboBox::from_id_salt("media sort")
                .selected_text(state.sort.label())
                .width(80.0)
                .show_raised(ui, |ui| {
                    for sort in Sort::ALL {
                        ui.selectable_value(&mut state.sort, sort, sort.label());
                    }
                })
                .response;
            crate::ui::pointing(&sort);
            crate::ui::accessible(&sort, WidgetType::ComboBox, "sort media");
            let (rect, _) =
                ui.allocate_exact_size(vec2(SLIDER, ui.spacing().interact_size.y), Sense::hover());
            let (least, most) = SIZES;
            let at = (page.media_size - least) / (most - least);
            if let Some(to) = player::slider(ui, rect, at, "picture size", theme, 1.0) {
                actions.push(ProjectAction::SetMediaSize(least + to * (most - least)));
            }
        });
    });
}

/// What narrows the list.
fn tools(ui: &mut Ui, state: &mut MediaState, page: &ProjectPage<'_>, theme: &Theme) {
    let room = ui.available_width();
    ui.horizontal_wrapped(|ui| {
        let search = ui.add(
            TextEdit::singleline(&mut state.search)
                .hint_text("Search media")
                .desired_width(150.0),
        );
        crate::ui::accessible(&search, WidgetType::TextEdit, "search media");

        let captions = Filter::ALL.map(|filter| {
            let n = page.files.iter().filter(|f| filter.takes(f)).count();
            format!("{} {n}", filter.label())
        });
        let mut captions = captions.each_ref().map(String::as_str);
        let height = ui.spacing().interact_size.y;
        let mut width = press::choice_width(ui.ctx(), &captions, FILTER);
        if width > room {
            // The counts go before the names do.
            captions = Filter::ALL.map(Filter::label);
            width = press::choice_width(ui.ctx(), &captions, FILTER).min(room);
        }
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let on = Filter::ALL.iter().position(|f| *f == state.filter);
        if let Some(to) = press::choice(ui, rect, &captions, on.unwrap_or(0), "show", theme, FILTER)
        {
            state.filter = Filter::ALL[to];
        }
    });
    ui.add_space(4.0);
}

fn grid(
    ui: &mut Ui,
    state: &mut MediaState,
    page: &ProjectPage<'_>,
    files: &[&AssetCard],
    theme: &Theme,
) {
    if files.is_empty() {
        let media = page.files.iter().any(|f| !f.info.is_made());
        let why = match state.filter {
            Filter::Renders if state.search.is_empty() => {
                "No renders yet. An Output's Render, Record and Snap put them here."
            }
            Filter::All if !media => "No media yet. Drop files here, or press Import….",
            _ => "Nothing matches.",
        };
        quiet(ui, why, theme);
        return;
    }
    tiles(ui, "media", files, page.media_size, 2, |ui, file, rect| {
        let reference = &file.info.reference;
        let chosen = state.selected.as_ref() == Some(reference);
        let mut under = size_of(file.info.size);
        if file.trouble.is_some() {
            let heard = file.info.kind() == Kind::Sound;
            under.push_str(if heard {
                ", can't be read"
            } else {
                ", can't be shown"
            });
        } else if file.unused() {
            under.push_str(", unused");
        }
        let tile = Tile {
            info: &file.info,
            picture: file.thumbnail.as_ref(),
            seconds: file.seconds,
            chosen,
            under: Some(&under),
        };
        let w = tile.show(ui, rect, Sense::click(), theme);
        crate::ui::cursor(&w, CursorIcon::PointingHand);
        if w.clicked() {
            state.selected = (!chosen).then(|| reference.clone());
        }
    });
}

/// A scrolling grid of tiles at least `least` wide, each with `lines` lines under its picture.
/// Only the ones in sight are asked for.
pub(in crate::ui) fn tiles<T>(
    ui: &mut Ui,
    name: &str,
    files: &[T],
    least: f32,
    lines: usize,
    mut each: impl FnMut(&mut Ui, &T, Rect),
) {
    ScrollArea::vertical()
        .id_salt(name)
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, seen| {
            let (count, width) = columns(ui.available_width(), least);
            let size = wide(width) + vec2(0.0, lines as f32 * LINE + 2.0);
            let step = size.y + GAP;
            let rows = files.len().div_ceil(count);
            let whole = vec2(ui.available_width(), rows as f32 * step - GAP);
            let (all, _) = ui.allocate_exact_size(whole, Sense::hover());
            let first = (seen.min.y / step).max(0.0) as usize * count;
            let last = ((seen.max.y / step).max(0.0) as usize + 1) * count;
            for (i, file) in files.iter().enumerate().take(last).skip(first) {
                let at = vec2(
                    (i % count) as f32 * (size.x + GAP),
                    (i / count) as f32 * step,
                );
                each(ui, file, Rect::from_min_size(all.min + at, size));
            }
        });
}

/// One file in a grid: its picture, how long it plays, its name, and a line about it where the
/// grid has room for one.
pub(in crate::ui) struct Tile<'a> {
    pub info: &'a AssetInfo,
    pub picture: Option<&'a TextureHandle>,
    pub seconds: Option<f64>,
    pub chosen: bool,
    pub under: Option<&'a str>,
}

impl Tile<'_> {
    pub(in crate::ui) fn show(&self, ui: &Ui, rect: Rect, sense: Sense, theme: &Theme) -> Response {
        let info = self.info;
        let w = ui.interact(rect, ui.id().with(("file", &info.reference)), sense);
        let name = format!("asset card {}", info.name);
        w.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, self.chosen, name.clone()));

        let screen = Rect::from_min_size(rect.min, wide(rect.width()));
        face(ui, theme, info, self.picture, screen);
        let badge = if info.frames > 0 {
            Some(format!("{} frames", info.frames))
        } else {
            self.seconds.map(clock)
        };
        if let Some(said) = badge {
            badge_on(ui, screen, said);
        }
        outline(
            ui,
            screen,
            if self.chosen || w.has_focus() {
                theme.primary()
            } else if w.hovered() {
                theme.border_strong()
            } else {
                theme.border_subtle()
            },
        );

        let text = rect.with_min_y(screen.max.y + 2.0).shrink2(vec2(2.0, 0.0));
        let (title, under) = text.split_top_bottom_at_y(text.min.y + LINE);
        let small = theme::FONT_BASE - 1.0;
        let size = if self.under.is_some() {
            theme::FONT_BASE
        } else {
            small
        };
        line_of(ui, title, &info.name, size, theme.text_primary());
        if let Some(said) = self.under {
            line_of(ui, under, said, small, theme.text_muted());
        }
        w
    }
}

/// A word or two in the corner of a picture, over whatever it is of.
pub(crate) fn badge_on(ui: &Ui, picture: Rect, said: String) {
    let font = theme::ui_font(theme::FONT_TINY);
    let text = ui.painter().layout_no_wrap(said, font, Color32::WHITE);
    let corner = picture.max - vec2(4.0, 4.0);
    let at = Align2::RIGHT_BOTTOM.anchor_size(corner, text.size() + vec2(6.0, 2.0));
    ui.painter()
        .rect_filled(at, theme::RADIUS_SHARP, Color32::from_black_alpha(170));
    ui.painter()
        .galley(at.min + vec2(3.0, 1.0), text, Color32::WHITE);
}

/// One patch in a grid, drawn as a file's [`Tile`] is: its Output's picture as it was last saved,
/// a place over that for the picture it has now, and its name. Returns the tile, and where that
/// place is. One that is only heard wears its node's icon, and has no such place.
pub(in crate::ui) fn patch(
    ui: &Ui,
    rect: Rect,
    of: &crate::ui::maininput::Patch<'_>,
    theme: &Theme,
) -> (Response, Option<crate::ui::Thumbnail>) {
    let (node, name) = (of.node, &*of.name);
    let w = ui.interact(rect, ui.id().with(("patch", node)), Sense::click_and_drag());
    let heard = of.icon.map_or("", |_| ", its sound");
    crate::ui::accessible(
        &w,
        WidgetType::Button,
        format_args!("patch card {name}{heard}"),
    );
    let screen = Rect::from_min_size(rect.min, wide(rect.width()));
    paint_picture(ui, theme, of.picture, screen, Color32::WHITE);
    if let Some(icon) = of.icon {
        placeholder(ui, theme, screen, icon);
    }
    let slot = ui.painter().add(eframe::egui::Shape::Noop);
    let line = if w.has_focus() {
        theme.primary()
    } else if w.hovered() {
        theme.border_strong()
    } else {
        theme.border_subtle()
    };
    outline(ui, screen, line);
    let text = rect.with_min_y(screen.max.y + 2.0).shrink2(vec2(2.0, 0.0));
    let title = text.split_top_bottom_at_y(text.min.y + LINE).0;
    let size = theme::FONT_BASE - 1.0;
    line_of(ui, title, name, size, theme.text_primary());
    let live = crate::ui::Thumbnail {
        node,
        port: None,
        clip: None,
        rect: screen,
        slot,
        fit: crate::render::viewer::Fit::Letterbox,
        corners: crate::render::viewer::Corners::all(theme::RADIUS_SM.into()),
    };
    (w, of.icon.is_none().then_some(live))
}

/// A file's picture in `rect`: a sound's shape in the main color, anything else as it is.
pub(crate) fn face(
    ui: &Ui,
    theme: &Theme,
    file: &AssetInfo,
    texture: Option<&TextureHandle>,
    rect: Rect,
) {
    let tint = if file.kind() == Kind::Sound {
        theme.primary()
    } else {
        Color32::WHITE
    };
    paint_picture(ui, theme, texture, rect, tint);
    if texture.is_none() {
        placeholder(ui, theme, rect, icon_for(&file.name));
    }
}

/// The details with no file chosen: what there is altogether.
fn all(
    ui: &mut Ui,
    state: &mut MediaState,
    page: &ProjectPage<'_>,
    theme: &Theme,
    actions: &mut Vec<ProjectAction>,
) {
    panel::heading(ui, "All media", theme);
    ui.add_space(4.0);
    let total = |(n, size): (usize, u64)| match n {
        0 => "None".to_owned(),
        _ => format!("{}, {}", files_of(n), size_of(size)),
    };
    let unused = count_of(page.files.iter().filter(|f| f.unused()));
    let made = count_of(page.files.iter().filter(|f| f.info.is_made()));
    let media = count_of(page.files.iter().filter(|f| !f.info.is_made()));
    fact(ui, "Media", &total(media), theme);
    fact(ui, "Unused", &total(unused), theme);
    fact(ui, "Renders", &total(made), theme);
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if ui
            .raised_enabled(unused.0 > 0, Button::new("Show unused files"))
            .clicked()
        {
            state.search.clear();
            state.filter = Filter::Unused;
        }
        if ui.raised_button("Show media folder").clicked() {
            actions.push(ProjectAction::ShowMediaFolder);
        }
    });
    ui.add_space(6.0);
    ui.label(
        eframe::egui::RichText::new(
            "Select a file to preview it. Drop files anywhere on this page to add them.",
        )
        .color(theme.text_muted()),
    );
}

/// A line of the details: what it is about, and what it says.
fn fact(ui: &mut Ui, label: &str, said: &str, theme: &Theme) {
    panel::row(ui, label, theme, |ui| {
        ui.add(eframe::egui::Label::new(said).truncate());
    });
}

/// The details of one file.
fn one(
    ui: &mut Ui,
    state: &mut MediaState,
    page: &ProjectPage<'_>,
    file: &AssetCard,
    theme: &Theme,
    actions: &mut Vec<ProjectAction>,
) {
    let kind = file.info.kind();
    let (shown, live) = match &page.preview {
        Some((shown, picture)) => (Some(shown), picture.as_ref()),
        None => (None, None),
    };
    let (rect, _) = ui.allocate_exact_size(wide(ui.available_width()), Sense::hover());
    let plays = matches!(kind, Kind::Clip | Kind::Sound);
    let failed = shown.and_then(|s| s.error.as_deref());
    let why = failed.filter(|_| plays).or(file.trouble.as_deref());
    let picture = live.or(file.thumbnail.as_ref());
    face(
        ui,
        theme,
        &file.info,
        picture.filter(|_| why.is_none()),
        rect,
    );
    // Why there is no picture is where it would be, under the icon that is. Its place is taken
    // whether or not there is a reason: one that comes between a press and its release would give
    // every button below another id, and the click would be lost.
    let under = rect
        .with_min_y(rect.center().y + 32.0)
        .shrink2(vec2(8.0, 0.0));
    let within = UiBuilder::new()
        .max_rect(under)
        .layout(Layout::top_down(Align::Center));
    let mut under = ui.new_child(within);
    if let Some(why) = why {
        under.label(eframe::egui::RichText::new(why).color(theme.text_muted()));
    }
    outline(ui, rect, theme.border_subtle());
    ui.add_space(4.0);

    // The row is there for anything that could play, so opening one moves nothing.
    if plays {
        ui.horizontal(|ui| {
            let playing = shown.is_some_and(|s| s.playing);
            let length = shown.map_or(0.0, |s| s.length);
            let ready = failed.is_none() && length > 0.0;
            ui.add_enabled_ui(ready, |ui| {
                let (picture, name) = if playing {
                    (Icon::Pause, "pause preview")
                } else {
                    (Icon::TriangleRight, "play preview")
                };
                if icon::button(ui, picture, name).clicked() {
                    actions.push(ProjectAction::Play(!playing));
                }
            });
            let at = shown.map_or(0.0, |s| s.at);
            let length = if ready {
                length
            } else {
                file.seconds.unwrap_or(0.0)
            };
            let said = format!("{} / {}", clock(at), clock(length));
            let font = theme::ui_font(theme::FONT_BASE - 1.0);
            let color = theme.text_secondary();
            let text = ui.painter().layout_no_wrap(said, font, color);
            let height = ui.spacing().interact_size.y;
            let room = (ui.available_width() - text.size().x - GAP).max(20.0);
            let (rect, _) = ui.allocate_exact_size(vec2(room, height), Sense::hover());
            let through = if length > 0.0 { at / length } else { 0.0 };
            let to = player::slider(ui, rect, through as f32, "preview scrubber", theme, 1.0);
            if let Some(to) = to.filter(|_| ready) {
                actions.push(ProjectAction::Seek(f64::from(to) * length));
            }
            let (rect, _) = ui.allocate_exact_size(vec2(text.size().x, height), Sense::hover());
            let at = pos2(rect.min.x, rect.center().y - text.size().y * 0.5);
            ui.painter().galley(at, text, color);
        });
        ui.add_space(4.0);
    }

    name_row(ui, state, page, file, theme, actions);
    let read = shown.map(|s| format_of(s, kind)).unwrap_or_default();
    let format = if read.is_empty() && why.is_some() {
        "Unknown"
    } else {
        &read
    };
    let what = if file.info.frames > 0 {
        "PNG sequence".to_owned()
    } else {
        format!("{} ({})", kind.label(), stem_of(file).1.to_uppercase())
    };
    fact(ui, "Type", &what, theme);
    // Always a row, so the line arriving moves nothing.
    fact(ui, "Format", format, theme);
    fact(ui, "Size", &size_of(file.info.size), theme);
    let came = if file.info.is_made() { "Made" } else { "Added" };
    fact(ui, came, &file.added, theme);
    if !file.info.is_made() {
        users(ui, file, theme, actions);
    }
    ui.add_space(6.0);
    buttons(ui, file, theme, actions);
}

/// The file's name, typed over; its ending is not, since that is what says what it is.
fn name_row(
    ui: &mut Ui,
    state: &mut MediaState,
    page: &ProjectPage<'_>,
    file: &AssetCard,
    theme: &Theme,
    actions: &mut Vec<ProjectAction>,
) {
    if file.painted {
        fact(ui, "Name", &file.info.name, theme);
        return;
    }
    let (stem, ending) = stem_of(file);
    panel::row(ui, "Name", theme, |ui| {
        let ending = (!ending.is_empty()).then(|| format!(".{ending}"));
        let tail = ending.as_ref().map_or(0.0, |ending| {
            let font = theme::ui_font(theme::FONT_BASE);
            let text = ui
                .painter()
                .layout_no_wrap(ending.clone(), font, theme.text_muted());
            text.size().x + ui.spacing().item_spacing.x
        });
        let typing = state
            .naming
            .get_or_insert_with(|| Typing::shown(file.info.reference.clone(), stem));
        let size = vec2(
            (ui.available_width() - tail).max(20.0),
            ui.spacing().interact_size.y,
        );
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        match typing.show(ui, rect, "file name", "") {
            Typed::Still => {}
            Typed::Dropped => state.naming = None,
            Typed::Done(_) => {
                actions.extend(state.naming.take().and_then(|t| renamed(page, t)));
            }
        }
        if let Some(ending) = ending {
            quiet(ui, &ending, theme);
        }
    });
}

/// What the preview found in the file: its picture's size and rate, and its sound's.
fn format_of(shown: &crate::video::preview::Shown, kind: Kind) -> String {
    let mut said = Vec::new();
    if let Some((w, h)) = shown.size {
        said.push(format!("{w} x {h}"));
    }
    if let Some(fps) = shown.fps.filter(|_| kind == Kind::Clip) {
        let fps = format!("{fps:.2}");
        let fps = fps.trim_end_matches('0').trim_end_matches('.');
        said.push(format!("{fps} fps"));
    }
    if let Some((rate, channels)) = shown.sound {
        said.push(if kind == Kind::Sound {
            let channels = match channels {
                1 => "mono".to_owned(),
                2 => "stereo".to_owned(),
                n => format!("{n} channels"),
            };
            format!("{} kHz, {channels}", f64::from(rate) / 1000.0)
        } else {
            "sound".to_owned()
        });
    }
    said.join(", ")
}

/// What plays the file, each a way there.
fn users(ui: &mut Ui, file: &AssetCard, theme: &Theme, actions: &mut Vec<ProjectAction>) {
    if file.users.is_empty() {
        fact(ui, "Used by", "Nothing yet", theme);
        return;
    }
    for (i, user) in file.users.iter().enumerate() {
        let label = if i == 0 { "Used by" } else { "" };
        panel::row(ui, label, theme, |ui| {
            let link = eframe::egui::Link::new(user.label.as_str());
            if ui
                .add(link)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                actions.push(match user.place {
                    Place::Node { node, workspace } => ProjectAction::Navigate { workspace, node },
                    Place::MainInput => ProjectAction::ShowMainInput,
                });
            }
        });
    }
}

fn buttons(ui: &mut Ui, file: &AssetCard, theme: &Theme, actions: &mut Vec<ProjectAction>) {
    let (name, reference) = (&file.info.name, &file.info.reference);
    let single = file.info.frames == 0;
    let made = file.info.is_made();
    let mut chosen = None;
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.horizontal_wrapped(|ui| {
        if made && single {
            let bring = ui.raised_button("Use as media");
            if named(bring, &format!("use {name}")).clicked() {
                chosen = Some(ProjectAction::UseAsMedia(reference.clone()));
            }
        } else if !made && !file.painted {
            let replace = ui.raised_enabled(!file.users.is_empty(), Button::new("Replace…"));
            if named(replace, &format!("replace {name}")).clicked() {
                chosen = Some(ProjectAction::ReplaceAsset(reference.clone()));
            }
        }
        if single && named(ui.raised_button("Export…"), &format!("export {name}")).clicked() {
            chosen = Some(ProjectAction::ExportAsset(reference.clone()));
        }
        let show = ui.raised_button("Show in folder");
        if named(show, &format!("reveal {name}")).clicked() {
            chosen = Some(ProjectAction::RevealAsset(reference.clone()));
        }
        let remove = ui.raised_enabled(file.users.is_empty(), Button::new("Remove…"));
        let enabled = remove.enabled();
        remove.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, enabled, format!("remove {name}"))
        });
        if remove.clicked() {
            chosen = Some(ProjectAction::RemoveAsset(reference.clone()));
        }
    });
    if !file.users.is_empty() {
        quiet(ui, "Remove is available once nothing uses the file.", theme);
    }
    actions.extend(chosen);
}

/// A file's size in whichever unit reads as a number rather than a wall of digits.
pub fn size_of(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let n = bytes as f64;
    for (limit, unit) in [(1e9, "GB"), (1e6, "MB"), (1e3, "kB")] {
        if n >= limit {
            return format!("{:.1} {unit}", n / limit);
        }
    }
    format!("{bytes} B")
}
