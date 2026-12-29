// SPDX-License-Identifier: AGPL-3.0-or-later

//! The window Project ▸ Run as installation… opens: which display shows what, what the show needs
//! that is not here, when it starts, and a button that tries it.
//!
//! A window of its own, like the MIDI window and for the same reason: what it sets is the project's,
//! and a page of Preferences is the person's. The one switch that is the computer's, starting with it,
//! says so.
//!
//! **No row moves another.** A display, a camera and a controller come and go while the window is
//! open, so each list is a box of a fixed number of rows that scrolls, a row is one line cut to its
//! column, and what a switch has to say has a line of its own that is there while it says nothing.

use crate::graph::NodeId;
use crate::installation::Shows;
use crate::ui::icon::{self, Icon};
use crate::ui::surface::{RaisedButton as _, RaisedSelect as _};
use crate::ui::theme::{self, Theme};
use eframe::egui::{
    self, Align, Button, ComboBox, Context, Label, Layout, Rect, Response, RichText, ScrollArea,
    Sense, TextWrapMode, Ui, UiBuilder, Window, pos2, vec2,
};

/// What the window asks `App` to do. It mutates nothing itself, the shape every surface in `ui/`
/// has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallationAction {
    /// What the display at this place in the list of those present shows.
    Show { display: usize, shows: Shows },
    /// Give what the saved screen at this place shows to a display that is present.
    Give { screen: usize, display: usize },
    /// Forget the saved screen at this place.
    Remove { screen: usize },
    /// Look for cameras, sound inputs and MIDI devices again.
    LookAgain,
    /// Show a node on its workspace.
    GoTo(NodeId),
    /// Start this project with the computer, or nothing.
    StartWithComputer(bool),
    /// Whether the show is started afresh every day.
    RestartDaily(bool),
    /// What was typed as the time it is.
    RestartAt(String),
    /// Whether the show answers over OSC.
    Remote(bool),
    /// Start the show.
    TryIt,
    /// The window's close button.
    Close,
}

/// Which screen a row is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// A display that is present, by its place among them.
    Here(usize),
    /// A saved screen whose display is not present, by its place among the saved.
    Away(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenRow {
    pub which: Which,
    pub name: String,
    /// Its socket and its size.
    pub about: String,
    pub shows: Shows,
}

/// Something the project uses of this computer.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Input {
    /// `Camera`, `Sound`, `MIDI`.
    pub kind: &'static str,
    pub name: String,
    pub here: Here,
}

/// Whether it is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Here {
    Yes,
    No,
    /// The show does not open it, and what to do about that.
    Never(&'static str),
}

/// A timeline that is shown and does not go on by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StillRow {
    pub node: NodeId,
    pub name: String,
    pub will: &'static str,
}

/// Which project this computer shows when it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Starts {
    Nothing,
    This,
    /// Another, by its name.
    Another(String),
    /// This one has no folder to start.
    Unsaved,
}

/// What the window draws.
pub struct InstallationView<'a> {
    pub screens: Vec<ScreenRow>,
    /// The project's Outputs by name.
    pub outputs: Vec<(NodeId, String)>,
    pub inputs: Vec<Input>,
    pub stills: Vec<StillRow>,
    pub starts: Starts,
    /// Why the last change to that did not work.
    pub starts_error: Option<&'a str>,
    /// Whether it is started afresh every day, and the time as it stands in the field.
    pub daily: bool,
    pub time: &'a str,
    /// The time in the field is not one.
    pub time_wrong: bool,
    pub remote: bool,
}

const WIDTH: f32 = 600.0;
/// How many rows each list has room for.
const SCREENS: usize = 3;
const INPUTS: usize = 4;
const STILLS: usize = 2;
/// A row's height, and the room inside a list's edge.
const ROW: f32 = 26.0;
const PAD: f32 = 6.0;
/// The room a scroll bar has at a row's right end.
const BAR: f32 = 8.0;
const MARK: f32 = 20.0;
const SELECT: f32 = 190.0;

/// The accessible name of the field for the time.
pub const TIME: &str = "Restart time";
/// What the window says with no screen set.
pub const NO_SCREENS: &str = "With nothing chosen, the mix goes on the display it opens on.";
/// The label of the switch for starting with the computer.
pub const START_WITH: &str = "Start when this computer starts";
/// The label of the switch for the daily restart.
pub const DAILY: &str = "Restart every day at";
/// The label of the switch for the remote control.
pub const REMOTE: &str = "Let other programs control the show over OSC";

/// Draw the window.
pub fn show(
    ctx: &Context,
    view: &InstallationView<'_>,
    theme: &Theme,
    saved: &crate::preferences::Placements,
) -> Vec<InstallationAction> {
    let mut actions = Vec::new();
    let mut open = true;
    // What is over the rows and under them: the title bar and the foot.
    let room = (ctx.content_rect().height() - 140.0).max(200.0);
    let window = Window::new(super::placed::INSTALLATION)
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .default_size([WIDTH, room]);
    super::placed::place(ctx, window, super::placed::INSTALLATION, saved).show(ctx, |ui| {
        ui.set_width(WIDTH);
        ui.scope(|ui| {
            // On a low screen the rows make room for the bar, where one drawn over them would be on
            // the selects. A list's own row leaves it that room.
            let inside = ui.spacing().scroll;
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            ScrollArea::vertical()
                .max_height(room)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().scroll = inside;
                    body(ui, view, theme, &mut actions);
                });
        });
        foot(ui, theme, &mut actions);
    });
    if !open {
        actions.push(InstallationAction::Close);
    }
    actions
}

fn body(
    ui: &mut Ui,
    view: &InstallationView<'_>,
    theme: &Theme,
    actions: &mut Vec<InstallationAction>,
) {
    heading(ui, "Screens", "", None, theme);
    screens(ui, view, theme, actions);
    let set = view.screens.iter().any(|row| row.shows != Shows::Nothing);
    note(ui, if set { "" } else { NO_SCREENS }, theme);

    ui.add_space(8.0);
    let away = view.inputs.iter().filter(|i| i.here == Here::No).count();
    let away = if away == 0 {
        String::new()
    } else {
        format!("{away} not here")
    };
    if heading(ui, "Inputs", &away, Some("Look again"), theme) {
        actions.push(InstallationAction::LookAgain);
    }
    list(
        ui,
        "inputs",
        INPUTS,
        view.inputs.len(),
        "The project uses no camera, sound input or controller.",
        theme,
        |ui, i, rect| input(ui, rect, &view.inputs[i], theme),
    );

    ui.add_space(8.0);
    heading(ui, "Timelines that stop", "", None, theme);
    list(
        ui,
        "timelines",
        STILLS,
        view.stills.len(),
        "None. Every timeline in the show plays by itself and goes round.",
        theme,
        |ui, i, rect| still(ui, rect, &view.stills[i], theme, actions),
    );

    ui.add_space(8.0);
    heading(ui, "Starting", "", None, theme);
    starting(ui, view, theme, actions);

    ui.add_space(8.0);
    heading(ui, "Remote control", "", None, theme);
    let mut remote = view.remote;
    if checkbox(ui, true, &mut remote, REMOTE).changed() {
        actions.push(InstallationAction::Remote(remote));
    }
    note(
        ui,
        "They can send /supersilvia/blackout, /freeze, /workspace, /restart and /ping, and nothing \
         else. The port, and whether the network can send, are in Preferences ▸ Editing.",
        theme,
    );
}

/// How to leave the show, and the button that starts it.
fn foot(ui: &mut Ui, theme: &Theme, actions: &mut Vec<InstallationAction>) {
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = ui.raised_main(true, Button::new("Try it").min_size(vec2(84.0, 28.0)));
            crate::ui::pointing(&button);
            if button.clicked() {
                actions.push(InstallationAction::TryIt);
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.label("Hold Escape for three seconds to leave the show.");
                ui.label(
                    RichText::new("The editor closes while it runs, and comes back after it.")
                        .color(theme.text_muted()),
                );
            });
        });
    });
}

/// A section's name and what is amiss in it, and whether the button at its right end was pressed.
fn heading(ui: &mut Ui, text: &str, amiss: &str, button: Option<&str>, theme: &Theme) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).strong());
        if !amiss.is_empty() {
            ui.label(RichText::new(amiss).color(theme.accent()));
        }
        let Some(button) = button else {
            return false;
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.raised_button(button).clicked()
        })
        .inner
    })
    .inner
}

/// A quiet line, or more, under what it is about. Empty, it is one line all the same.
fn note(ui: &mut Ui, text: &str, theme: &Theme) {
    let text = if text.is_empty() { " " } else { text };
    ui.label(RichText::new(text).color(theme.text_muted()));
}

fn checkbox(ui: &mut Ui, enabled: bool, on: &mut bool, label: &str) -> Response {
    let entry = ui.add_enabled(enabled, egui::Checkbox::new(on, label));
    crate::ui::pointing(&entry);
    entry
}

/// A box with room for `room` rows whatever `count` is, which scrolls past them, and says `empty`
/// with none. `row` draws one in the rect it is given.
fn list(
    ui: &mut Ui,
    name: &str,
    room: usize,
    count: usize,
    empty: &str,
    theme: &Theme,
    mut row: impl FnMut(&mut Ui, usize, Rect),
) {
    let size = vec2(ui.available_width(), ROW * room as f32 + PAD);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let radius = theme::RADIUS_SM;
    crate::ui::surface::recessed(ui.painter(), rect, radius, theme.well(), theme.edge());
    let inner = rect.shrink2(vec2(PAD, PAD / 2.0));
    let mut ui = ui.new_child(UiBuilder::new().id_salt(name).max_rect(inner));
    if count == 0 {
        let line = Rect::from_min_size(inner.min, vec2(inner.width(), ROW));
        cell(
            &mut ui,
            line,
            RichText::new(empty).color(theme.text_muted()),
        );
        return;
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical()
        .id_salt(name)
        .auto_shrink([false, false])
        .max_height(inner.height())
        .show(&mut ui, |ui| {
            for i in 0..count {
                let size = vec2(ui.available_width(), ROW);
                let (mut rect, _) = ui.allocate_exact_size(size, Sense::hover());
                rect.max.x = rect.max.x.min(inner.max.x - BAR);
                ui.push_id(i, |ui| row(ui, i, rect));
            }
        });
}

/// One line of text in `rect`, cut to it, and whole on its hover.
fn cell(ui: &mut Ui, rect: Rect, text: RichText) -> Response {
    place(ui, rect, |ui| ui.add(Label::new(text).truncate()))
}

/// Draw in `rect`, from its left and about its middle.
fn place<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let layout = Layout::left_to_right(Align::Center);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    add(&mut child)
}

/// `rect` cut into columns this wide, and the first of them as wide as what is left.
fn columns<const N: usize>(rect: Rect, widths: [f32; N]) -> (Rect, [Rect; N]) {
    let mut right = rect.max.x;
    let mut cut = [rect; N];
    for (cell, width) in cut.iter_mut().zip(widths).rev() {
        *cell = Rect::from_min_max(pos2(right - width, rect.min.y), pos2(right, rect.max.y));
        right -= width + 8.0;
    }
    (rect.with_max_x(right), cut)
}

/// The mark at a row's left, and what is right of it.
fn marked(ui: &mut Ui, rect: Rect, here: bool, theme: &Theme) -> Rect {
    let (at, rest) = rect.split_left_right_at_x(rect.min.x + MARK);
    let (mark, ink, says) = if here {
        (Icon::Dot, theme.text_primary(), "here")
    } else {
        (Icon::Ring, theme.accent(), "not here")
    };
    place(ui, at, |ui| icon::label(ui, mark, ink, says));
    rest
}

fn screens(
    ui: &mut Ui,
    view: &InstallationView<'_>,
    theme: &Theme,
    actions: &mut Vec<InstallationAction>,
) {
    let empty = "No display is known here.";
    let rows = view.screens.len();
    list(ui, "screens", SCREENS, rows, empty, theme, |ui, i, rect| {
        let row = &view.screens[i];
        let here = matches!(row.which, Which::Here(_));
        let rect = marked(ui, rect, here, theme);
        let (name, [about, select]) = columns(rect, [150.0, SELECT]);
        let ink = if here {
            theme.text_primary()
        } else {
            theme.text_muted()
        };
        let label = cell(ui, name, RichText::new(&row.name).color(ink));
        let (says, ink) = if here {
            (row.about.as_str(), theme.text_muted())
        } else {
            ("Not here", theme.accent())
        };
        cell(ui, about, RichText::new(says).color(ink));
        place(ui, select, |ui| {
            let shown = shown(row.shows, &view.outputs);
            let entry = ComboBox::from_id_salt("shows")
                .selected_text(shown)
                .width(SELECT)
                .truncate()
                .show_raised(ui, |ui| match row.which {
                    Which::Here(display) => {
                        let outputs = view.outputs.iter().map(|(id, _)| Shows::Output(*id));
                        for shows in [Shows::Nothing, Shows::Mix].into_iter().chain(outputs) {
                            let text = self::shown(shows, &view.outputs);
                            if ui.selectable_label(shows == row.shows, text).clicked()
                                && shows != row.shows
                            {
                                actions.push(InstallationAction::Show { display, shows });
                            }
                        }
                    }
                    Which::Away(screen) => away(ui, screen, &view.screens, actions),
                })
                .response
                .labelled_by(label.id);
            crate::ui::pointing(&entry);
        });
    });
}

/// What can be done about a screen whose display is not here.
fn away(ui: &mut Ui, screen: usize, rows: &[ScreenRow], actions: &mut Vec<InstallationAction>) {
    for row in rows {
        let Which::Here(display) = row.which else {
            continue;
        };
        if ui
            .selectable_label(false, format!("Show it on {}", row.name))
            .on_hover_text(&row.about)
            .clicked()
        {
            actions.push(InstallationAction::Give { screen, display });
        }
    }
    if ui.selectable_label(false, "Forget this display").clicked() {
        actions.push(InstallationAction::Remove { screen });
    }
}

/// What a select says a display shows.
fn shown(shows: Shows, outputs: &[(NodeId, String)]) -> String {
    match shows {
        Shows::Nothing => "Nothing".to_owned(),
        Shows::Mix => "The mix".to_owned(),
        Shows::Output(id) => outputs
            .iter()
            .find(|(output, _)| *output == id)
            .map_or_else(|| "A deleted Output".to_owned(), |(_, name)| name.clone()),
    }
}

fn input(ui: &mut Ui, rect: Rect, input: &Input, theme: &Theme) {
    let here = input.here == Here::Yes;
    let rect = marked(ui, rect, here, theme);
    let (kind, rest) = rect.split_left_right_at_x(rect.min.x + 76.0);
    cell(
        ui,
        kind,
        RichText::new(input.kind).color(theme.text_muted()),
    );
    let (says, width) = match input.here {
        Here::Yes => ("Here", 60.0),
        Here::No => ("Not here", 60.0),
        Here::Never(why) => (why, 260.0),
    };
    let (name, [state]) = columns(rest, [width]);
    cell(ui, name, RichText::new(&input.name));
    let ink = if here {
        theme.text_muted()
    } else {
        theme.accent()
    };
    cell(ui, state, RichText::new(says).color(ink));
}

fn still(
    ui: &mut Ui,
    rect: Rect,
    row: &StillRow,
    theme: &Theme,
    actions: &mut Vec<InstallationAction>,
) {
    let (name, [will, go]) = columns(rect, [190.0, 44.0]);
    cell(ui, name, RichText::new(&row.name));
    cell(ui, will, RichText::new(row.will).color(theme.accent()));
    let button = place(ui, go, |ui| {
        icon::labeled(ui, Icon::TriangleRight, "go", Some(theme.link()), false)
    });
    crate::ui::pointing(&button);
    crate::ui::accessible(
        &button,
        egui::WidgetType::Button,
        format_args!("go to {}", row.name),
    );
    if button.on_hover_text("Show this timeline").clicked() {
        actions.push(InstallationAction::GoTo(row.node));
    }
}

fn starting(
    ui: &mut Ui,
    view: &InstallationView<'_>,
    theme: &Theme,
    actions: &mut Vec<InstallationAction>,
) {
    let mut on = view.starts == Starts::This;
    let can = view.starts != Starts::Unsaved;
    if checkbox(ui, can, &mut on, START_WITH).changed() {
        actions.push(InstallationAction::StartWithComputer(on));
    }
    if let Some(why) = view.starts_error {
        icon::failure(ui, why, TextWrapMode::Truncate, theme);
    } else {
        let another;
        let says = match &view.starts {
            Starts::Nothing | Starts::This => {
                "This is a setting of this computer. It is not saved with the project."
            }
            Starts::Another(name) => {
                another = format!("This computer starts {name} now. Turn this on to replace it.");
                &another
            }
            Starts::Unsaved => "Save the project first: it has no folder to start.",
        };
        ui.add(Label::new(RichText::new(says).color(theme.text_muted())).truncate());
    }

    ui.horizontal(|ui| {
        let mut daily = view.daily;
        if checkbox(ui, true, &mut daily, DAILY).changed() {
            actions.push(InstallationAction::RestartDaily(daily));
        }
        let size = vec2(64.0, ui.spacing().interact_size.y);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let typed = ui
            .add_enabled_ui(view.daily, |ui| {
                let mut child = ui.new_child(UiBuilder::new().id_salt(TIME).max_rect(rect));
                let hover = "By this computer's clock, from 00:00 to 23:59";
                super::text::line(
                    &mut child, rect, TIME, view.time, "04:00", hover, theme, 1.0,
                )
            })
            .inner;
        if let Some(typed) = typed {
            actions.push(InstallationAction::RestartAt(typed));
        }
        let (says, ink) = if view.time_wrong {
            ("Not a time. Type one such as 04:00.", theme.danger())
        } else {
            ("By this computer's clock.", theme.text_muted())
        };
        ui.add(Label::new(RichText::new(says).color(ink)).truncate());
    });
}
