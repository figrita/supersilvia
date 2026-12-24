// SPDX-License-Identifier: AGPL-3.0-or-later

//! The menu bar.
//!
//! Like [`crate::ui::show`], this draws and returns what the interaction asked for; it never
//! mutates. That matters more here than it looks: the menu's entries span graph edits, file
//! operations, undo and view state, and inlining it in `App::ui` meant that one closure
//! reached into fourteen different fields. As a list of `MenuAction`s, what the menu can ask
//! for is enumerable, and `App` has one place that answers.
//!
//! The menus themselves are data, [`model`], which [`show`] draws with egui — the bar on
//! Linux, and on any build that has no native one — and which `platform::menu` hands to
//! AppKit on macOS. Why Linux's is not native is in `docs/decisions.md`.

use crate::Command;
use crate::graph::{LayoutMode, NodeId, WorkspaceKind};
use crate::ui::ClipAction;
use crate::ui::tabs;
use crate::ui::timeline::{Clips, Verb};
use eframe::egui::{self, KeyboardShortcut, Ui};
use std::path::{Path, PathBuf};

/// What the menu asked for. `App::handle_menu` is the only thing that answers.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuAction {
    /// Ask for a new project's name, and make it in the projects folder.
    NewProject,
    /// Open a project folder.
    OpenProject,
    /// Open a project from the Recent list.
    OpenRecent(PathBuf),
    Save,
    SaveAs,
    /// Open the project's folder in the desktop's file manager.
    ShowProjectFolder,
    Quit,
    Undo,
    Redo,
    /// A command the Edit menu built against the selection it is already displaying —
    /// duplicate, collapse, reset, disconnect, delete. One variant rather than five, because
    /// the menu knows the exact command and `App` has nothing to add to any of them; the
    /// entries that *do* need `App` to fill something in, like `AutoArrange`'s height, stay
    /// variants of their own.
    Nodes(Command),
    /// Copy, cut or paste. Not a `Nodes(Command)`, because two of the three are not commands
    /// at all: the clipboard is session state, and only the paste reaches the bus.
    Clip(ClipAction),
    /// The same and the rest of the Edit menu's verbs, on the clips of the timeline in front.
    Rows(Verb),
    /// The time readout beside the frame-rate meter. A preference, like the cost strip.
    SetTime(bool),
    /// A hand on the transport from the time readout: pause, play or back to zero. Never an
    /// edit.
    Transport(crate::transport::Command),
    /// The problems badge beside the time readout: its list opens, or closes.
    Problems,
    /// The cost strip under every node. A preference, like the time readout.
    SetCosts(bool),
    /// The minimap under a Linear workspace. A preference, like the time readout.
    SetMinimap(bool),
    ResetView,
    /// Canvas or Linear for the active workspace. A graph edit, so `App` sends it to the
    /// bus; which workspace is `App`'s to fill in, as the arrange's height is.
    SetLayout(LayoutMode),
    /// Rank the active workspace into columns. The height comes from the canvas, which the
    /// menu does not measure, so `App` fills it in.
    AutoArrange,
    /// Start renaming the active workspace. The tab bar holds the editor, so the menu asks
    /// for it rather than putting up a dialog of its own.
    RenameWorkspace,
    /// Close the active workspace: it keeps its nodes and loses its tab.
    CloseWorkspace,
    /// Write the active workspace out on its own. Where it goes is a folder dialog's
    /// answer, and `App` opens that, because `ui/` never blocks a frame.
    ExportWorkspace,
    /// Open the Preferences window. App state: a window is not an edit, and the window
    /// closes by its own ✕ rather than by a second trip through the menu.
    OpenPreferences,
    /// The MIDI window: devices, the map, and a monitor. Its own window rather than a page
    /// of Preferences — a binding is project data and a preference is about the person.
    OpenMidi,
    /// A new workspace of a kind, open and showing: Workspace ▸ New, and for a video one
    /// `Ctrl+T`. The tab bar's `+` offers the same.
    NewWorkspace(WorkspaceKind),
    /// The tab at this position in `TabBar::order`, the project tab first. `Ctrl+1` to
    /// `Ctrl+9`, which no entry carries: the tabs are their entries.
    GoToTab(usize),
    /// Help ▸ Example Library ▸ a category ▸ an example: the example at this index of
    /// [`crate::examples::EXAMPLES`], added to the project as a tab of its own and shown.
    AddExample(usize),
    /// Help ▸ About supersilvia: the name, the version, the licence and the source.
    OpenAbout,
    /// Help ▸ Licences…: supersilvia's licence and every third-party notice.
    OpenLicences,
    /// Help ▸ Report a problem…: the form a bug report is written and copied from.
    ReportProblem,
    /// Help ▸ Keyboard shortcuts…: every key there is, from [`crate::ui::shortcuts::TABLE`].
    OpenShortcuts,
    /// Edit ▸ Undo History…: the ring's steps by name.
    OpenUndoHistory,
    /// View ▸ Pause or Play, and `F8`. Never an edit, and refused while a render owns the
    /// playhead.
    PlayPause,
    /// View ▸ Hide editor, and `H`: the canvas gives way to the mix.
    HideEditor,
    /// View ▸ Fullscreen, and `F`: the editor's window.
    Fullscreen,
    /// View ▸ Zoom in, Zoom out and Actual size: the canvas's zoom, about its middle.
    Zoom(Zoom),
}

/// How far one Zoom in moves the canvas's zoom; Zoom out is its reciprocal, so the two undo
/// each other exactly.
pub const ZOOM_STEP: f32 = 1.25;

/// A step of the canvas's zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
    /// Back to 1, a world unit to a point. A timeline has no such size, and is all in sight.
    Actual,
}

/// The read-only slice of app state the menu needs to draw itself: what to enable, what to
/// tick, and what Delete would act on.
// A flat read-only slice of app state, not a configuration object: each bool is one
// independent question the menu asks, and grouping them would only add indirection.
#[allow(clippy::struct_excessive_bools)]
pub struct MenuState<'a> {
    /// What an undo would take back, by name, or `None` with nothing to undo.
    pub undo: Option<String>,
    /// What a redo would put back, by name, or `None` with nothing to redo.
    pub redo: Option<String>,
    /// A file dialog is already open. Opening a second behind it helps nobody.
    pub file_busy: bool,
    /// The show is playing rather than paused, which is what View's Pause or Play says.
    pub playing: bool,
    /// A render owns the playhead, so a hand cannot pause it.
    pub rendering: bool,
    /// `H` is in force: the canvas has given way to the mix.
    pub editor_hidden: bool,
    /// The editor's window is fullscreen.
    pub fullscreen: bool,
    /// The canvas's zoom, which Zoom in and out stop at the ends of.
    pub zoom: f32,
    /// Those ends: Preferences ▸ Editing's least and greatest zoom.
    pub zoom_range: (f32, f32),
    /// The time readout's reading, or `None` while View ▸ Time is off.
    pub time: Option<Time>,
    pub show_costs: bool,
    pub show_minimap: bool,
    /// The frame-rate meter's two figures, or `None` while the preference is off.
    pub fps: Option<Fps>,
    /// What the problems badge counts. Drawn whatever the preferences say.
    pub problems: crate::ui::problems::Count,
    /// What the verbs in the Edit menu act on.
    pub edits: Edits,
    /// The active workspace's name and layout mode, or `None` while the project tab is
    /// showing. The Workspace menu exists only when this does: on the project tab there is
    /// nothing for it to act on.
    pub workspace: Option<(&'a str, Option<LayoutMode>)>,
    /// Project folders opened or saved, most recent first. A borrow rather than a clone:
    /// it is read to draw a submenu and nothing here owns it.
    pub recent: &'a [PathBuf],
}

/// What the Edit menu's verbs act on: what is selected on the tab in front, which is nodes on a
/// canvas and clips on a timeline. `App::edits` is what says which.
#[derive(Debug, Clone, PartialEq)]
pub enum Edits {
    Nodes {
        /// The selection on the active workspace. Empty disables every verb but Paste: a verb
        /// with no object is disabled, not one that guesses an object.
        selection: Vec<NodeId>,
        /// Whether the clipboard holds anything. Paste's enable, and the one thing here that
        /// is not of the selection: a paste wants a workspace, not an object.
        clipboard: bool,
        /// Whether any of `selection` is expanded, which decides whether the entry reads
        /// Collapse or Expand.
        any_expanded: bool,
    },
    Clips(Clips),
}

/// What the menu bar's frame-rate meter reads, in frames a second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fps {
    /// The synth's ticks, which is the picture's rate and the figure shown.
    pub synth: f32,
    /// The editor's redraws, which is only how often the canvas is painted: the hover text.
    pub editor: f32,
    /// The synth is five per cent short of the rate it is asked for, by the Status box's
    /// own rule: the figure is in the accent.
    pub short: bool,
}

/// What the time readout draws: the transport as the last tick left it, and whether a hand
/// may move it — not while a render owns the playhead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Time {
    pub report: crate::transport::Report,
    pub enabled: bool,
}

/// Keyboard shortcuts, shown in the menu and consumed by `App`.
///
/// **Consume the most specific first.** egui's `Modifiers::matches_logically` rejects a
/// shortcut only when the *pattern* needs a modifier that is not held; extra modifiers that
/// are held do not disqualify it. So `Ctrl+Z` matches a `Ctrl+Shift+Z` press, and `Ctrl+S` a
/// `Ctrl+Shift+S` one.
///
/// **Every constant here is a row of [`crate::ui::shortcuts::TABLE`]**, the Keyboard shortcuts
/// window, and a test there fails naming any that is not.
pub mod keys {
    use eframe::egui::{Key, KeyboardShortcut, Modifiers, gui_zoom::kb_shortcuts};

    /// `F8`: pause or play, the key a Mac's keyboard prints ⏯ on. Not `Space`, which a hand
    /// brushes and which would stop the whole show. A bare key, read under the guard `H` and
    /// `F` share.
    pub const PLAY_PAUSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F8);
    /// `H`: hide the editor, leaving the mix.
    pub const HIDE_EDITOR: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::H);
    /// `F`: the editor's window fullscreen.
    pub const FULLSCREEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F);
    /// `F1`: the Keyboard shortcuts window.
    pub const SHORTCUTS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F1);
    /// `Ctrl+/`, the same window: `?` is the node browser's.
    pub const SHORTCUTS_ALT: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Slash);
    /// egui's own zoom keys, consumed by [`super::shortcuts`] as the canvas's zoom; egui's
    /// `zoom_with_keyboard` is off, so they never scale the whole editor.
    pub const ZOOM_IN: KeyboardShortcut = kb_shortcuts::ZOOM_IN;
    pub const ZOOM_IN_ALT: KeyboardShortcut = kb_shortcuts::ZOOM_IN_SECONDARY;
    pub const ZOOM_OUT: KeyboardShortcut = kb_shortcuts::ZOOM_OUT;
    pub const ZOOM_ACTUAL: KeyboardShortcut = kb_shortcuts::ZOOM_RESET;
    /// `N`: the Nodes menu, read by `ui::start`.
    pub const NODES: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::N);
    /// `/`: the node browser at the top of the canvas. `` ` `` and `?` open it too.
    pub const BROWSER: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Slash);

    pub const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
    pub const REDO: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
    /// The other convention, for people who learned it in a different decade.
    pub const REDO_ALT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
    pub const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
    pub const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
    pub const SAVE_AS: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
    /// The clipboard three. Consumed in `App` under a guard the other shortcuts do not need
    /// — see `app::frame`.
    pub const COPY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::C);
    pub const CUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::X);
    pub const PASTE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::V);
    /// A new video workspace, open and showing.
    pub const NEW_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::T);

    /// `Ctrl+1` to `Ctrl+9`: the tab in that position, the project tab first.
    pub const TAB: [KeyboardShortcut; 9] = [
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num2),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num3),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num4),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num5),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num6),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num7),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num8),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num9),
    ];
    /// `Ctrl+Tab`: the next tab along the bar, read by `App::switch_tabs_by_key`. `Ctrl` on a
    /// Mac too, as every browser and editor binds it.
    pub const NEXT_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::CTRL, Key::Tab);
    /// `Ctrl+Shift+Tab`: the one before.
    pub const PREVIOUS_TAB: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::CTRL.plus(Modifiers::SHIFT), Key::Tab);

    // The canvas's own keys, read by `ui::show` after every control on it has had its turn,
    // and never while a field, a popup, the Nodes menu or a hovered number control has the
    // keyboard.

    /// Delete the selection on this workspace, one undo step.
    pub const DELETE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Delete);
    /// Delete the selection, as `DELETE` does: the key a laptop has.
    pub const DELETE_BACK: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::NONE, Key::Backspace);
    /// Duplicate the selection beside itself; the copies become the selection.
    pub const DUPLICATE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::D);
    /// Select every node on this workspace.
    pub const SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);
    /// Put back a node drag, or drop a held cable; with nothing in hand, clear the selection.
    pub const CANCEL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Escape);
    /// Glide the view to fit everything on this workspace, or to a long strip's Output.
    pub const FRAME_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Home);
    /// Glide the view to fit the selection.
    pub const FRAME_SELECTED: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::NONE, Key::Period);
}

/// The keyboard's shortcuts this frame, as the menu actions they stand for, consumed so no
/// widget below also reads one as a keystroke.
///
/// **Redo before undo and Save as before Save**, and the order is load-bearing: see [`keys`].
/// Consuming undo first made redo step backwards. The clipboard three are not here: `App`
/// takes those as events under a guard of their own, see `app::frame`.
pub fn shortcuts(input: &mut egui::InputState) -> Vec<MenuAction> {
    let mut actions = Vec::new();
    if input.consume_shortcut(&keys::REDO) || input.consume_shortcut(&keys::REDO_ALT) {
        actions.push(MenuAction::Redo);
    }
    if input.consume_shortcut(&keys::UNDO) {
        actions.push(MenuAction::Undo);
    }
    if input.consume_shortcut(&keys::OPEN) {
        actions.push(MenuAction::OpenProject);
    }
    let save_as = input.consume_shortcut(&keys::SAVE_AS);
    if input.consume_shortcut(&keys::SAVE) && !save_as {
        actions.push(MenuAction::Save);
    }
    if save_as {
        actions.push(MenuAction::SaveAs);
    }
    if input.consume_shortcut(&keys::NEW_TAB) {
        actions.push(MenuAction::NewWorkspace(WorkspaceKind::Video));
    }
    if let Some(index) = keys::TAB.iter().position(|s| input.consume_shortcut(s)) {
        actions.push(MenuAction::GoToTab(index));
    }
    if input.consume_shortcut(&keys::SHORTCUTS) || input.consume_shortcut(&keys::SHORTCUTS_ALT) {
        actions.push(MenuAction::OpenShortcuts);
    }
    if input.consume_shortcut(&keys::ZOOM_ACTUAL) {
        actions.push(MenuAction::Zoom(Zoom::Actual));
    }
    if input.consume_shortcut(&keys::ZOOM_IN) || input.consume_shortcut(&keys::ZOOM_IN_ALT) {
        actions.push(MenuAction::Zoom(Zoom::In));
    }
    if input.consume_shortcut(&keys::ZOOM_OUT) {
        actions.push(MenuAction::Zoom(Zoom::Out));
    }
    actions
}

/// A key as a person reads it: `Ctrl++`, `Ctrl+−`, `/`, `[`, `↑` — the key's own symbol where
/// it has one. egui spells a key out by name on Linux, which prints `Ctrl+Plus` and `Slash`;
/// its modifiers are kept as egui says them, `Ctrl` here and `⌘` on a Mac.
pub fn said(ctx: &egui::Context, shortcut: &KeyboardShortcut) -> String {
    use egui::Key;
    let symbol = match shortcut.logical_key {
        Key::ArrowUp => "↑",
        Key::ArrowDown => "↓",
        Key::ArrowLeft => "←",
        Key::ArrowRight => "→",
        key => key.symbol_or_name(),
    };
    let full = ctx.format_shortcut(shortcut);
    match full.strip_suffix(shortcut.logical_key.name()) {
        Some(held) => format!("{held}{symbol}"),
        None => full,
    }
}

/// The editor's bare keys this frame — `F8`, `H` and `F` — as the View entries they stand
/// for, consumed.
///
/// Apart from [`shortcuts`] because two of them are letters: `App` reads them only while no field
/// has the keyboard and the editor's own window has the focus, since `H` in a search box is a
/// letter and `F` in a picture window is that picture's fullscreen. A bare pattern rejects a
/// press with `Ctrl` held, so none of them is also some shortcut's key.
pub fn bare_keys(input: &mut egui::InputState) -> Vec<MenuAction> {
    [
        (keys::PLAY_PAUSE, MenuAction::PlayPause),
        (keys::HIDE_EDITOR, MenuAction::HideEditor),
        (keys::FULLSCREEN, MenuAction::Fullscreen),
    ]
    .into_iter()
    .filter_map(|(key, action)| input.consume_shortcut(&key).then_some(action))
    .collect()
}

/// One menu on the bar: its title, and what is in it.
///
/// **The menus are data, and each bar draws them.** [`show`] draws them with egui, which is
/// the bar on Linux and any build without a native one; on macOS `platform::menu` hands the
/// same list to AppKit. So an entry, its enable, its tick, its shortcut and the action it
/// sends are decided once, in [`model`], and neither bar can offer what the other does not.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub title: &'static str,
    /// Hover text on the title itself. The Workspace menu's is the workspace's name.
    pub hint: Option<String>,
    pub items: Vec<Item>,
}

/// One row of a menu.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Entry(Entry),
    Submenu {
        title: &'static str,
        items: Vec<Item>,
    },
    Separator,
}

/// An entry: a row that sends one action when it is chosen.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub label: String,
    pub enabled: bool,
    pub shortcut: Option<KeyboardShortcut>,
    pub mark: Mark,
    pub hint: Option<String>,
    /// Why it is greyed out, said on its hover in place of the hint while it is. A disabled
    /// entry with no reason says nothing new by hovering.
    pub why: Option<&'static str>,
    /// What choosing it asks for. `None` only for a row that is there to say something, like
    /// an empty Recent list's "Nothing yet", and is never enabled.
    pub action: Option<MenuAction>,
}

/// What an entry wears beside its label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    None,
    /// A preference that is on or off. The entry's action is the other state.
    Check(bool),
    /// One of a set, of which exactly one is ticked.
    Radio(bool),
}

impl Entry {
    fn new(label: impl Into<String>, action: MenuAction) -> Self {
        Self {
            label: label.into(),
            enabled: true,
            shortcut: None,
            mark: Mark::None,
            hint: None,
            why: None,
            action: Some(action),
        }
    }

    /// A row that only says something, and so is never enabled and sends nothing.
    fn note(label: &str) -> Self {
        Self {
            enabled: false,
            action: None,
            ..Self::new(label, MenuAction::Quit)
        }
    }

    fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Enabled where `enabled` is, and greyed out otherwise with `why` on its hover.
    fn unless(mut self, enabled: bool, why: &'static str) -> Self {
        self.enabled = enabled;
        self.why = Some(why);
        self
    }

    /// What its hover says: the reason while it is greyed out, where it has one, and its
    /// hint otherwise.
    pub fn hover(&self) -> Option<&str> {
        if self.enabled {
            self.hint.as_deref()
        } else {
            self.why.or(self.hint.as_deref())
        }
    }

    fn shortcut(mut self, shortcut: KeyboardShortcut) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    fn mark(mut self, mark: Mark) -> Self {
        self.mark = mark;
        self
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl From<Entry> for Item {
    fn from(entry: Entry) -> Self {
        Self::Entry(entry)
    }
}

/// The tab bar's `+`, with the key of the one that has one. `Ctrl+1` to `Ctrl+9` have no entry:
/// the tabs are their entries, and the shortcuts window lists them.
fn new_menu() -> Item {
    let kinds = WorkspaceKind::ALL.iter().map(|kind| {
        let entry = Entry::new(tabs::label_of(*kind), MenuAction::NewWorkspace(*kind));
        match kind {
            WorkspaceKind::Video => entry.shortcut(keys::NEW_TAB),
            _ => entry,
        }
    });
    Item::Submenu {
        title: "New",
        items: kinds.map(Item::from).collect(),
    }
}

/// The Layout submenu: which of the two modes this workspace's canvas is.
///
/// Under Workspace rather than View because a layout mode is that workspace's data, saved in
/// its file — View was only ever holding it because there was one workspace.
fn layout_menu(layout: LayoutMode) -> Item {
    Item::Submenu {
        title: "Layout",
        items: [
            (
                LayoutMode::Canvas,
                "Canvas",
                "An unbounded plane. The wheel zooms.",
            ),
            (
                LayoutMode::Linear,
                "Linear",
                "A strip at one scale. The wheel scrolls along the graph.",
            ),
        ]
        .into_iter()
        .map(|(mode, label, hint)| {
            Entry::new(label, MenuAction::SetLayout(mode))
                .mark(Mark::Radio(layout == mode))
                .hint(hint)
                .into()
        })
        .collect(),
    }
}

/// One project in the Recent list: its folder name, with the whole path as hover text.
///
/// A folder that is no longer there is shown disabled rather than dropped. The list is what
/// was opened, and a missing entry says so more usefully than an absence does.
fn recent_entry(path: &Path) -> Item {
    let label = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let whole = path.display().to_string();
    let exists = path.is_dir();
    Entry::new(label, MenuAction::OpenRecent(path.to_path_buf()))
        .enabled(exists)
        .hint(if exists {
            whole
        } else {
            format!("{whole} — not there any more")
        })
        .into()
}

/// Help ▸ Example Library: a submenu per category, and in each an entry per example, in the
/// order `build.rs` listed them.
fn example_library() -> Item {
    let mut start = 0;
    let items = crate::examples::categories()
        .map(|(category, run)| {
            let items = (start..start + run.len())
                .zip(run)
                .map(|(index, example)| {
                    Entry::new(example.title, MenuAction::AddExample(index)).into()
                })
                .collect();
            start += run.len();
            Item::Submenu {
                title: category,
                items,
            }
        })
        .collect::<Vec<_>>();
    Item::Submenu {
        title: "Example Library",
        items: if items.is_empty() {
            vec![Entry::note("Nothing yet").into()]
        } else {
            items
        },
    }
}

/// Why a greyed-out entry is greyed out, in the words its hover says it in.
pub mod why {
    pub const FILE_DIALOG: &str = "A file dialog is open.";
    pub const NO_SELECTION: &str = "Select a node on this workspace first.";
    pub const EMPTY_CLIPBOARD: &str = "Copy or cut a node first.";
    pub const NO_CLIP_SELECTED: &str = "Select a clip first.";
    pub const NO_CLIP_COPIED: &str = "Copy or cut a clip first.";
    pub const NO_CLIPS: &str = "There is no clip on this timeline.";
    pub const NOTHING_TO_UNDO: &str = "Nothing to undo.";
    pub const NOTHING_TO_REDO: &str = "Nothing to redo.";
    pub const RENDERING: &str = "A render owns the playhead until it is done.";
    pub const LARGEST: &str = "The canvas is zoomed in as far as it goes.";
    pub const SMALLEST: &str = "The canvas is zoomed out as far as it goes.";
    pub const NO_MINIMAP: &str =
        "Only a workspace in the Linear layout has one: Workspace ▸ Layout.";
    pub const ACTUAL: &str = "The canvas is at its actual size.";
    pub const CLOSEST: &str = "The timeline is as large as it goes.";
    pub const WIDEST: &str = "The timeline is as small as it goes.";
    pub const FITS: &str = "All of the timeline is in sight.";
    /// The node menu's Workspaces ▸ box that would leave a node on none.
    pub const LAST_WORKSPACE: &str = "A node has to stay on at least one workspace.";
    /// The Delete of a project's one workspace.
    pub const ONLY_WORKSPACE: &str = "A project has to have at least one workspace.";
}

/// The Edit menu's verbs on nodes: the node context menu's, here as well, for the hand that looks
/// in a menu bar before it thinks to right-click. Same commands, same undo steps; this is a
/// second door, not a second implementation.
fn node_edits(nodes: &[NodeId], clipboard: bool, any_expanded: bool) -> Vec<Item> {
    let any = !nodes.is_empty();
    let mut edit: Vec<Item> = vec![
        // Copy and Cut act on the selection, so they are disabled without one. Paste does
        // not: it needs something on the clipboard and a workspace to put it on, and a paste
        // from here lands the clip back where it was in the window.
        Entry::new("Copy", MenuAction::Clip(ClipAction::Copy(nodes.to_vec())))
            .unless(any, why::NO_SELECTION)
            .shortcut(keys::COPY)
            .into(),
        Entry::new("Cut", MenuAction::Clip(ClipAction::Cut(nodes.to_vec())))
            .unless(any, why::NO_SELECTION)
            .shortcut(keys::CUT)
            .into(),
        Entry::new("Paste", MenuAction::Clip(ClipAction::Paste { at: None }))
            .unless(clipboard, why::EMPTY_CLIPBOARD)
            .shortcut(keys::PASTE)
            .into(),
        Item::Separator,
    ];
    edit.extend(
        crate::ui::node_verbs(nodes, any_expanded)
            .into_iter()
            // On a Mac the bar takes `⌘D` before the window sees it, so the entry is that key.
            .map(|(label, key, command)| {
                let entry =
                    Entry::new(label, MenuAction::Nodes(command)).unless(any, why::NO_SELECTION);
                match key {
                    Some(key) => entry.shortcut(key),
                    None => entry,
                }
                .into()
            }),
    );
    let delete = if nodes.len() > 1 {
        "Delete nodes"
    } else {
        "Delete node"
    };
    let remove = Command::RemoveNodes(nodes.to_vec());
    edit.extend([
        Item::Separator,
        Entry::new(delete, MenuAction::Nodes(remove))
            .unless(any, why::NO_SELECTION)
            .shortcut(keys::DELETE)
            .into(),
    ]);
    edit
}

/// What takes a clip out the way Delete does not, here and in the clip's own menu.
pub(crate) fn delete_other(rippling: bool) -> &'static str {
    if rippling {
        "Delete and leave the gap"
    } else {
        "Delete and close the gap"
    }
}

/// What gives a clip the look and the sound of the one copied, in both as well.
pub(crate) const DRESS: &str = "Paste attributes";

/// The same on clips, each as the rows' own key does it. A copy and a selection are not edits,
/// so a render does not grey them.
fn clip_edits(clips: Clips, rendering: bool) -> Vec<Item> {
    let entry = |label: &str, verb: Verb, there: bool, why: &'static str| {
        let changes = !matches!(verb, Verb::Copy | Verb::SelectAll);
        let entry = Entry::new(label, MenuAction::Rows(verb));
        let entry = if rendering && changes {
            entry.unless(false, why::RENDERING)
        } else {
            entry.unless(there, why)
        };
        Item::from(entry.shortcut(match verb {
            Verb::Copy => keys::COPY,
            Verb::Cut => keys::CUT,
            Verb::Paste => keys::PASTE,
            Verb::Dress => crate::ui::timeline::keys::DRESS,
            Verb::Duplicate => keys::DUPLICATE,
            Verb::SelectAll => keys::SELECT_ALL,
            Verb::Delete => keys::DELETE,
            Verb::DeleteOther => crate::ui::timeline::keys::DELETE_OTHER,
        }))
    };
    let delete = if clips.selected > 1 {
        "Delete clips"
    } else {
        "Delete clip"
    };
    let (selected, none) = (clips.selected > 0, why::NO_CLIP_SELECTED);
    vec![
        entry("Copy", Verb::Copy, selected, none),
        entry("Cut", Verb::Cut, selected, none),
        entry("Paste", Verb::Paste, clips.copied, why::NO_CLIP_COPIED),
        if clips.copied {
            entry(DRESS, Verb::Dress, selected, none)
        } else {
            entry(DRESS, Verb::Dress, false, why::NO_CLIP_COPIED)
        },
        Item::Separator,
        entry("Duplicate", Verb::Duplicate, selected, none),
        entry("Select all", Verb::SelectAll, clips.any, why::NO_CLIPS),
        Item::Separator,
        entry(delete, Verb::Delete, selected, none),
        entry(
            delete_other(clips.rippling),
            Verb::DeleteOther,
            selected,
            none,
        ),
    ]
}

/// The menus, as data. Every bar draws exactly this.
pub fn model(state: &MenuState<'_>) -> Vec<Menu> {
    let free = !state.file_busy;
    let mut menus = Vec::new();

    let recent = if state.recent.is_empty() {
        vec![Entry::note("Nothing yet").into()]
    } else {
        state.recent.iter().map(|p| recent_entry(p)).collect()
    };
    menus.push(Menu {
        title: "Project",
        hint: None,
        items: vec![
            Entry::new("New project…", MenuAction::NewProject)
                .unless(free, why::FILE_DIALOG)
                .into(),
            Entry::new("Open project…", MenuAction::OpenProject)
                .unless(free, why::FILE_DIALOG)
                .shortcut(keys::OPEN)
                .into(),
            Item::Submenu {
                title: "Recent",
                items: recent,
            },
            Entry::new("Save", MenuAction::Save)
                .unless(free, why::FILE_DIALOG)
                .shortcut(keys::SAVE)
                .into(),
            Entry::new("Save as…", MenuAction::SaveAs)
                .unless(free, why::FILE_DIALOG)
                .shortcut(keys::SAVE_AS)
                .into(),
            Entry::new("Show project folder", MenuAction::ShowProjectFolder)
                .hint(format!(
                    "This project's folder, in {}",
                    crate::platform::files::MANAGER
                ))
                .into(),
            Item::Separator,
            // A binding names a control on a node and is saved in the project manifest, so
            // it belongs to the project the way its nodes do rather than to the editor.
            // Below the file entries, because it is the project's *contents* and they are
            // what is done to the file.
            Entry::new("MIDI…", MenuAction::OpenMidi).into(),
            Item::Separator,
            Entry::new("Quit", MenuAction::Quit).into(),
        ],
    });

    if let Some((name, layout)) = state.workspace {
        let mut items = vec![
            new_menu(),
            Item::Separator,
            Entry::new("Rename…", MenuAction::RenameWorkspace).into(),
            Entry::new("Close", MenuAction::CloseWorkspace).into(),
            // Export leaves from the thing, and the thing is the active workspace.
            Entry::new("Export…", MenuAction::ExportWorkspace)
                .unless(free, why::FILE_DIALOG)
                .into(),
        ];
        // How nodes lie, which a timeline has none of.
        if let Some(layout) = layout {
            items.extend([
                Item::Separator,
                layout_menu(layout),
                Entry::new("Auto-arrange", MenuAction::AutoArrange).into(),
            ]);
        }
        menus.push(Menu {
            title: "Workspace",
            hint: Some(name.to_owned()),
            items,
        });
    }

    // Undo and Redo say what they would do, so the step is never a surprise.
    let named = |verb: &str, name: &Option<String>| match name {
        Some(name) => format!("{verb} {name}"),
        None => verb.to_owned(),
    };
    let mut edit: Vec<Item> = vec![
        Entry::new(named("Undo", &state.undo), MenuAction::Undo)
            .unless(state.undo.is_some(), why::NOTHING_TO_UNDO)
            .shortcut(keys::UNDO)
            .into(),
        Entry::new(named("Redo", &state.redo), MenuAction::Redo)
            .unless(state.redo.is_some(), why::NOTHING_TO_REDO)
            .shortcut(keys::REDO)
            .into(),
        Entry::new("Undo History…", MenuAction::OpenUndoHistory)
            .hint("Every step undo can go back to, by name. A click goes to that step.")
            .into(),
        Item::Separator,
    ];
    edit.extend(match &state.edits {
        Edits::Nodes {
            selection,
            clipboard,
            any_expanded,
        } => node_edits(selection, *clipboard, *any_expanded),
        Edits::Clips(clips) => clip_edits(*clips, state.rendering),
    });
    edit.extend([
        Item::Separator,
        // Last, under a rule, where every desktop editor keeps it. The one dialog left in
        // Edit, and the only app-wide thing here: a preference outlives every project, where
        // a MIDI binding is saved with one.
        Entry::new("Preferences…", MenuAction::OpenPreferences).into(),
    ]);
    menus.push(Menu {
        title: "Edit",
        hint: None,
        items: edit,
    });

    // What is in front has a zoom of its own: the canvas's is about its middle, and a timeline's
    // about its playhead. The whole editor's size is the interface size's, in Preferences.
    let (least, most) = state.zoom_range;
    let [closer, wider, whole] = match &state.edits {
        Edits::Nodes { .. } => [
            ("Zoom in", state.zoom < most, why::LARGEST),
            ("Zoom out", state.zoom > least, why::SMALLEST),
            (
                "Actual size",
                (state.zoom - 1.0).abs() > f32::EPSILON,
                why::ACTUAL,
            ),
        ],
        Edits::Clips(Clips { zoom, .. }) => [
            ("Zoom in", !zoom.closest, why::CLOSEST),
            ("Zoom out", !zoom.smallest, why::WIDEST),
            ("Fit", !zoom.fits, why::FITS),
        ],
    };
    let zoom = |step, key, (label, can, why)| -> Item {
        let entry = Entry::new(label, MenuAction::Zoom(step));
        entry.unless(can, why).shortcut(key).into()
    };
    // The canvas has a pan to put back too. On a timeline Fit is all there is to put back.
    let reset = matches!(state.edits, Edits::Nodes { .. }).then(|| {
        let reset = Entry::new("Reset view", MenuAction::ResetView)
            .hint("The canvas back to where it starts: no pan, no zoom.");
        [Item::Separator, reset.into()]
    });
    menus.push(Menu {
        title: "View",
        hint: None,
        items: vec![
            Entry::new("Time", MenuAction::SetTime(state.time.is_none()))
                .mark(Mark::Check(state.time.is_some()))
                .hint("The playhead beside the frame rate, with pause and back to zero.")
                .into(),
            Entry::new("Costs", MenuAction::SetCosts(!state.show_costs))
                .mark(Mark::Check(state.show_costs))
                .hint(
                    "A strip under every node: how many times it runs per pixel, and on an \
                     Output the GPU time its frame takes.",
                )
                .into(),
            Entry::new("Minimap", MenuAction::SetMinimap(!state.show_minimap))
                .mark(Mark::Check(state.show_minimap))
                .unless(
                    matches!(state.workspace, Some((_, Some(LayoutMode::Linear)))),
                    why::NO_MINIMAP,
                )
                .hint("A map of the whole workspace along the bottom. Click it to go there.")
                .into(),
            Item::Separator,
            // What the press would do, as the time readout's own button says it.
            Entry::new(
                if state.playing { "Pause" } else { "Play" },
                MenuAction::PlayPause,
            )
            .unless(!state.rendering, why::RENDERING)
            .shortcut(keys::PLAY_PAUSE)
            .into(),
            Item::Separator,
            Entry::new(
                if state.editor_hidden {
                    "Show editor"
                } else {
                    "Hide editor"
                },
                MenuAction::HideEditor,
            )
            .shortcut(keys::HIDE_EDITOR)
            .hint("The canvas gives way to the mix; the side panels stay.")
            .into(),
            Entry::new(
                if state.fullscreen {
                    "Leave fullscreen"
                } else {
                    "Fullscreen"
                },
                MenuAction::Fullscreen,
            )
            .shortcut(keys::FULLSCREEN)
            .into(),
            Item::Separator,
            zoom(Zoom::In, keys::ZOOM_IN, closer),
            zoom(Zoom::Out, keys::ZOOM_OUT, wider),
            zoom(Zoom::Actual, keys::ZOOM_ACTUAL, whole),
        ]
        .into_iter()
        .chain(reset.into_iter().flatten())
        .collect(),
    });

    // Last on the bar, where every desktop keeps it. A Mac answers About and Licences with the
    // About panel its application menu already has, and its Help menu holds the rest.
    menus.push(Menu {
        title: "Help",
        hint: None,
        items: vec![
            example_library(),
            Item::Separator,
            Entry::new("Keyboard shortcuts…", MenuAction::OpenShortcuts)
                .shortcut(keys::SHORTCUTS)
                .hint("Every key supersilvia answers, and where")
                .into(),
            Item::Separator,
            Entry::new("About supersilvia", MenuAction::OpenAbout).into(),
            Entry::new("Licences…", MenuAction::OpenLicences)
                .hint("supersilvia's licence, and every crate, font and library in it")
                .into(),
            Item::Separator,
            Entry::new("Report a problem…", MenuAction::ReportProblem)
                .hint(
                    "A short form, and one block to paste into the Discord's bug channel or a \
                     GitHub issue",
                )
                .into(),
        ],
    });

    menus
}

/// Draw one menu's rows with egui, pushing whatever was chosen.
fn draw_items(ui: &mut Ui, items: &[Item], actions: &mut Vec<MenuAction>) {
    for item in items {
        match item {
            Item::Separator => {
                ui.separator();
            }
            Item::Submenu { title, items } => {
                crate::ui::icon::submenu_button(ui, title, |ui| draw_items(ui, items, actions));
            }
            Item::Entry(entry) => {
                if draw_entry(ui, entry) {
                    actions.extend(entry.action.clone());
                }
            }
        }
    }
}

/// A plain row of a menu, the bar's or a right-click's: what it does, and at the right the
/// keys or the gesture that do the same.
pub fn row(ui: &mut Ui, label: &str, same: Option<String>, enabled: bool) -> egui::Response {
    let mut button = egui::Button::new(label);
    if let Some(same) = same {
        button = button.shortcut_text(same);
    }
    let response = ui.add_enabled(enabled, button);
    crate::ui::pointing(&response);
    response
}

/// One entry with egui. Returns true when it was chosen. A checkbox leaves its menu open, so
/// a second preference can be flipped beside the first; everything else closes it.
fn draw_entry(ui: &mut Ui, entry: &Entry) -> bool {
    let (response, close) = match entry.mark {
        Mark::Check(on) => {
            let mut on = on;
            let response = ui.add_enabled(
                entry.enabled,
                egui::Checkbox::new(&mut on, entry.label.as_str()),
            );
            (response, false)
        }
        Mark::Radio(on) => (
            ui.add_enabled(
                entry.enabled,
                egui::RadioButton::new(on, entry.label.as_str()),
            ),
            true,
        ),
        Mark::None => {
            let keys = entry.shortcut.map(|s| said(ui.ctx(), &s));
            (row(ui, &entry.label, keys, entry.enabled), true)
        }
    };
    let response = match entry.hover() {
        Some(said) if entry.enabled => response.on_hover_text(said),
        Some(said) => response.on_disabled_hover_text(said),
        None => response,
    };
    crate::ui::pointing(&response);
    let chosen = response.clicked();
    if chosen && close {
        ui.close();
    }
    chosen
}

/// The frame-rate meter. Padded to three digits with figure spaces, which are a digit wide
/// in the tabular face, so the figure changing does not move it. On the egui bar it is at the far right; where the bar is the operating
/// system's, `App` puts it on the Main Mixer's header instead. In the accent while the synth
/// is short of its rate.
pub fn meter(ui: &mut Ui, fps: Fps, theme: &crate::ui::theme::Theme) {
    let digits = format!("{:.0}", fps.synth);
    let pad = "\u{2007}".repeat(3usize.saturating_sub(digits.len()));
    let mut figure = egui::RichText::new(format!("{pad}{digits} fps"));
    if fps.short {
        figure = figure.color(theme.accent());
    }
    ui.label(figure).on_hover_text(format!(
        "The synth is making {:.0} frames a second{}. The editor is redrawing {:.0} times a \
         second, which is only how often this window is painted.",
        fps.synth,
        if fps.short {
            ", short of the rate it is asked for"
        } else {
            ""
        },
        fps.editor,
    ));
}

/// Draw the menu bar with egui. Returns every action the user asked for this frame.
pub fn show(
    ui: &mut Ui,
    state: &MenuState<'_>,
    theme: &crate::ui::theme::Theme,
) -> Vec<MenuAction> {
    let mut actions = Vec::new();
    let menus = model(state);

    egui::MenuBar::new().ui(ui, |ui| {
        for menu in &menus {
            let response = ui
                .menu_button(menu.title, |ui| draw_items(ui, &menu.items, &mut actions))
                .response;
            if let Some(hint) = &menu.hint {
                response.on_hover_text(hint);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(fps) = state.fps {
                meter(ui, fps, theme);
                ui.add_space(8.0);
            }
            // Immediately left of the meter, or at the far right without it.
            if let Some(time) = state.time
                && let Some(asked) = crate::ui::timecode::show(ui, time.report, time.enabled, theme)
            {
                actions.push(MenuAction::Transport(asked));
            }
            // Left of both, whatever is showing: a slot of fixed width, empty while there is
            // nothing to count, so nothing beside it moves when a count arrives.
            ui.add_space(8.0);
            if crate::ui::problems::badge(ui, state.problems, theme) {
                actions.push(MenuAction::Problems);
            }
        });
    });

    actions
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ui::timeline::Reach;
    use eframe::egui::{Event, InputState, Key, Modifiers};

    /// What a frame holding these key presses asks for.
    fn asked(presses: &[(Modifiers, Key)]) -> Vec<MenuAction> {
        let mut input = InputState::default();
        for (modifiers, key) in presses {
            input.events.push(Event::Key {
                key: *key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: *modifiers,
            });
        }
        shortcuts(&mut input)
    }

    /// The plainest state a menu is drawn from: nothing to undo, nothing selected, no
    /// workspace showing.
    pub(crate) fn quiet() -> MenuState<'static> {
        MenuState {
            undo: None,
            redo: None,
            file_busy: false,
            playing: true,
            rendering: false,
            editor_hidden: false,
            fullscreen: false,
            zoom: 1.0,
            zoom_range: (crate::ui::canvas::MIN_ZOOM, crate::ui::canvas::MAX_ZOOM),
            time: None,
            show_costs: false,
            show_minimap: true,
            fps: None,
            problems: crate::ui::problems::Count::default(),
            edits: Edits::Nodes {
                selection: Vec::new(),
                clipboard: false,
                any_expanded: false,
            },
            workspace: None,
            recent: &[],
        }
    }

    /// Every entry of one menu, its submenus' included.
    pub(crate) fn entries(menus: &[Menu], title: &str) -> Vec<Entry> {
        fn walk(items: &[Item], out: &mut Vec<Entry>) {
            for item in items {
                match item {
                    Item::Entry(e) => out.push(e.clone()),
                    Item::Submenu { items, .. } => walk(items, out),
                    Item::Separator => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(
            &menus
                .iter()
                .find(|m| m.title == title)
                .expect("the menu")
                .items,
            &mut out,
        );
        out
    }

    /// The Project menu shows the project's folder, and the View menu no longer holds the
    /// Status box, which is Preferences'.
    #[test]
    fn the_project_menu_shows_the_folder_and_view_has_no_status_box() {
        let menus = model(&quiet());
        let entries = |title: &str| entries(&menus, title);
        assert!(
            entries("Project")
                .iter()
                .any(|e| e.action == Some(MenuAction::ShowProjectFolder)
                    && e.label == "Show project folder")
        );
        assert!(entries("View").iter().all(|e| !e.label.contains("Status")));
    }

    /// Help ends on Report a problem…, under a rule of its own.
    #[test]
    fn help_ends_on_report_a_problem() {
        let state = quiet();
        let menus = model(&state);
        let help = menus.iter().find(|m| m.title == "Help").expect("Help");
        let [.., Item::Separator, Item::Entry(last)] = help.items.as_slice() else {
            panic!("Help ends on an entry under a rule: {:?}", help.items);
        };
        assert_eq!(last.label, "Report a problem…");
        assert_eq!(last.action, Some(MenuAction::ReportProblem));
        assert!(last.enabled);
    }

    /// Help opens on the Example Library: a submenu per category in the list's order, and in
    /// each an entry per example that adds that one.
    #[test]
    fn help_opens_on_the_example_library() {
        let menus = model(&quiet());
        let help = menus.iter().find(|m| m.title == "Help").expect("Help");
        let [Item::Submenu { title, items }, Item::Separator, ..] = help.items.as_slice() else {
            panic!("Help opens on a submenu under a rule: {:?}", help.items);
        };
        assert_eq!(*title, "Example Library");
        let mut listed = Vec::new();
        for item in items {
            let Item::Submenu { title, items } = item else {
                panic!("a category is a submenu: {item:?}");
            };
            for item in items {
                let Item::Entry(entry) = item else {
                    panic!("an example is an entry: {item:?}");
                };
                let Some(MenuAction::AddExample(index)) = entry.action else {
                    panic!("{} adds an example", entry.label);
                };
                let example = crate::examples::EXAMPLES[index];
                assert_eq!((example.category, example.title), (*title, &*entry.label));
                listed.push(index);
            }
        }
        assert_eq!(
            listed,
            (0..crate::examples::EXAMPLES.len()).collect::<Vec<_>>(),
            "every example, in order"
        );
    }

    /// Every shortcut is the entry it stands for, and the one with Shift held is never also
    /// the one without.
    #[test]
    fn every_shortcut_is_its_menu_action() {
        let ctrl = Modifiers::COMMAND;
        let shift = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        for (press, want) in [
            ((ctrl, Key::S), MenuAction::Save),
            ((shift, Key::S), MenuAction::SaveAs),
            ((ctrl, Key::O), MenuAction::OpenProject),
            ((ctrl, Key::Z), MenuAction::Undo),
            ((shift, Key::Z), MenuAction::Redo),
            ((ctrl, Key::Y), MenuAction::Redo),
            (
                (ctrl, Key::T),
                MenuAction::NewWorkspace(WorkspaceKind::Video),
            ),
            ((ctrl, Key::Num1), MenuAction::GoToTab(0)),
            ((ctrl, Key::Num9), MenuAction::GoToTab(8)),
        ] {
            assert_eq!(asked(&[press]), vec![want], "{press:?}");
        }
        assert!(
            asked(&[(Modifiers::NONE, Key::S)]).is_empty(),
            "a bare S is a letter"
        );
    }

    /// `F1` and `Ctrl+/` open the shortcuts window, wherever the keyboard is; a bare `/` is
    /// the browser's and is left for it.
    #[test]
    fn f1_and_ctrl_slash_open_the_shortcuts_window() {
        assert_eq!(
            asked(&[(Modifiers::NONE, Key::F1)]),
            vec![MenuAction::OpenShortcuts]
        );
        assert_eq!(
            asked(&[(Modifiers::COMMAND, Key::Slash)]),
            vec![MenuAction::OpenShortcuts]
        );
        assert!(asked(&[(Modifiers::NONE, Key::Slash)]).is_empty());
    }

    /// `F8`, `H` and `F` are the View entries they are printed beside, and with `Ctrl`
    /// held none of them is.
    #[test]
    fn the_bare_keys_are_the_view_entries() {
        for (key, want) in [
            (Key::F8, MenuAction::PlayPause),
            (Key::H, MenuAction::HideEditor),
            (Key::F, MenuAction::Fullscreen),
        ] {
            for (modifiers, expect) in [
                (Modifiers::NONE, vec![want.clone()]),
                (Modifiers::COMMAND, vec![]),
            ] {
                let mut input = InputState::default();
                input.events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                });
                assert_eq!(bare_keys(&mut input), expect, "{key:?} {modifiers:?}");
            }
        }
        let view = entries(&model(&quiet()), "View");
        for (action, key) in [
            (MenuAction::PlayPause, keys::PLAY_PAUSE),
            (MenuAction::HideEditor, keys::HIDE_EDITOR),
            (MenuAction::Fullscreen, keys::FULLSCREEN),
            (MenuAction::Zoom(Zoom::In), keys::ZOOM_IN),
            (MenuAction::Zoom(Zoom::Out), keys::ZOOM_OUT),
            (MenuAction::Zoom(Zoom::Actual), keys::ZOOM_ACTUAL),
        ] {
            let entry = view
                .iter()
                .find(|e| e.action == Some(action.clone()))
                .unwrap_or_else(|| panic!("View has {action:?}"));
            assert_eq!(entry.shortcut, Some(key), "{}", entry.label);
        }
    }

    /// Undo and Redo say what they would do, and say why when there is nothing to.
    #[test]
    fn undo_and_redo_say_what_they_would_do() {
        let edit = entries(&model(&quiet()), "Edit");
        let undo = edit
            .iter()
            .find(|e| e.action == Some(MenuAction::Undo))
            .expect("Edit ▸ Undo");
        assert_eq!(undo.label, "Undo");
        assert!(!undo.enabled);
        assert_eq!(undo.hover(), Some(why::NOTHING_TO_UNDO));

        let state = MenuState {
            undo: Some("Delete 3 nodes".to_owned()),
            redo: Some("Move Checkerboard".to_owned()),
            ..quiet()
        };
        let edit = entries(&model(&state), "Edit");
        let label = |action: &MenuAction| {
            edit.iter()
                .find(|e| e.action.as_ref() == Some(action))
                .map(|e| (e.label.clone(), e.enabled))
        };
        assert_eq!(
            label(&MenuAction::Undo),
            Some(("Undo Delete 3 nodes".to_owned(), true))
        );
        assert_eq!(
            label(&MenuAction::Redo),
            Some(("Redo Move Checkerboard".to_owned(), true))
        );
    }

    /// A greyed-out entry says why on its hover: a file dialog up, nothing selected, nothing
    /// to paste, a render holding the playhead, the zoom at an end.
    #[test]
    fn a_greyed_entry_says_why() {
        let state = MenuState {
            file_busy: true,
            rendering: true,
            zoom: crate::ui::canvas::MAX_ZOOM,
            workspace: Some(("Main", Some(LayoutMode::Canvas))),
            ..quiet()
        };
        let menus = model(&state);
        for (title, label, want) in [
            ("Project", "Open project…", why::FILE_DIALOG),
            ("Project", "Save", why::FILE_DIALOG),
            ("Workspace", "Export…", why::FILE_DIALOG),
            ("Edit", "Copy", why::NO_SELECTION),
            ("Edit", "Delete node", why::NO_SELECTION),
            ("Edit", "Paste", why::EMPTY_CLIPBOARD),
            ("View", "Pause", why::RENDERING),
            ("View", "Zoom in", why::LARGEST),
        ] {
            let entry = entries(&menus, title)
                .into_iter()
                .find(|e| e.label == label)
                .unwrap_or_else(|| panic!("{title} has {label}"));
            assert!(!entry.enabled, "{label} is greyed out");
            assert_eq!(entry.hover(), Some(want), "{label}");
        }
        // Enabled, an entry's hover is its hint and never the reason.
        let view = entries(&model(&quiet()), "View");
        let zoom_in = view
            .iter()
            .find(|e| e.label == "Zoom in")
            .expect("View ▸ Zoom in");
        assert!(zoom_in.enabled);
        assert_eq!(zoom_in.hover(), None);
        // At the display's own scale there is no actual size to go back to.
        let actual = view
            .iter()
            .find(|e| e.label == "Actual size")
            .expect("View ▸ Actual size");
        assert!(!actual.enabled);
        assert_eq!(actual.hover(), Some(why::ACTUAL));
    }

    /// On a timeline View's zoom is its own, whatever the canvas's is, and the last of the three is
    /// what the key does there.
    #[test]
    fn the_zoom_is_what_is_in_fronts() {
        let zoom = |reach: Reach| {
            let state = MenuState {
                zoom: crate::ui::canvas::MAX_ZOOM,
                edits: Edits::Clips(Clips {
                    zoom: reach,
                    ..Clips::default()
                }),
                ..quiet()
            };
            let view = entries(&model(&state), "View").into_iter();
            let zoom = view.filter(|e| matches!(e.action, Some(MenuAction::Zoom(_))));
            zoom.map(|e| (e.label.clone(), e.hover().map(str::to_owned)))
                .collect::<Vec<_>>()
        };
        let all = |whys: [Option<&str>; 3]| {
            let whys = whys.map(|why| why.map(str::to_owned));
            let labels = ["Zoom in", "Zoom out", "Fit"].map(str::to_owned);
            labels.into_iter().zip(whys).collect::<Vec<_>>()
        };
        assert_eq!(zoom(Reach::default()), all([None; 3]));
        let ends = Reach {
            closest: true,
            smallest: true,
            fits: true,
        };
        let whys = [why::CLOSEST, why::WIDEST, why::FITS].map(Some);
        assert_eq!(zoom(ends), all(whys));
    }

    /// Reset view is about the canvas, so it is not there while a timeline is in front.
    #[test]
    fn reset_view_is_the_canvass() {
        let resets = |edits: Edits| {
            let state = MenuState { edits, ..quiet() };
            let view = entries(&model(&state), "View");
            let reset = |e: &Entry| matches!(e.action, Some(MenuAction::ResetView));
            view.iter().any(reset)
        };
        assert!(resets(quiet().edits));
        assert!(!resets(Edits::Clips(Clips::default())));
    }

    /// On a timeline every verb is on its clips and none on a node, greyed by what there is of
    /// them, and all but the two that change nothing while a render reads it.
    #[test]
    fn on_a_timeline_the_edit_menu_is_the_clips() {
        let edit = |clips: Clips, rendering: bool| {
            let state = MenuState {
                edits: Edits::Clips(clips),
                rendering,
                ..quiet()
            };
            let edit = entries(&model(&state), "Edit").into_iter();
            let edit = edit.filter(|e| matches!(e.action, Some(MenuAction::Rows(_))));
            let said = edit.map(|e| (e.label.clone(), e.hover().unwrap_or("").to_owned()));
            let nodes = |e: &Entry| {
                let action = e.action.as_ref();
                matches!(action, Some(MenuAction::Nodes(_) | MenuAction::Clip(_)))
            };
            assert!(!entries(&model(&state), "Edit").iter().any(nodes));
            said.collect::<Vec<_>>()
        };
        let list = |delete: &str, why: [&str; 8]| {
            let first = ["Copy", "Cut", "Paste", DRESS, "Duplicate", "Select all"];
            let labels = first
                .into_iter()
                .chain([delete, "Delete and close the gap"]);
            let both = labels.zip(why);
            both.map(|(a, b)| (a.to_owned(), b.to_owned()))
                .collect::<Vec<_>>()
        };
        let (none, empty) = (why::NO_CLIP_SELECTED, why::NO_CLIP_COPIED);
        assert_eq!(
            edit(Clips::default(), false),
            list(
                "Delete clip",
                [none, none, empty, empty, none, why::NO_CLIPS, none, none]
            )
        );
        let all = Clips {
            any: true,
            selected: 2,
            copied: true,
            rippling: false,
            zoom: Reach::default(),
        };
        assert_eq!(edit(all, false), list("Delete clips", [""; 8]));
        let busy = why::RENDERING;
        assert_eq!(
            edit(all, true),
            list("Delete clips", ["", busy, busy, busy, busy, "", busy, busy])
        );
        let rippling = Clips {
            rippling: true,
            ..all
        };
        let last = edit(rippling, false).pop().unwrap().0;
        assert_eq!(last, "Delete and leave the gap");
    }

    /// Workspace ▸ New is the tab bar's `+`, with `Ctrl+T` beside the kind it makes, and there is
    /// no layout of nodes to choose on a timeline.
    #[test]
    fn workspace_new_is_of_any_kind() {
        let on = |layout| {
            let workspace = Some(("Main", layout));
            entries(
                &model(&MenuState {
                    workspace,
                    ..quiet()
                }),
                "Workspace",
            )
        };
        let entries = on(Some(LayoutMode::Canvas));
        for kind in WorkspaceKind::ALL {
            let new = (entries.iter())
                .find(|e| e.action == Some(MenuAction::NewWorkspace(*kind)))
                .expect("Workspace ▸ New");
            assert_eq!(new.label, tabs::label_of(*kind));
            let key = (*kind == WorkspaceKind::Video).then_some(keys::NEW_TAB);
            assert_eq!(new.shortcut, key);
        }
        let arranges = |entries: &[Entry]| {
            let arrange = |e: &Entry| e.action == Some(MenuAction::AutoArrange);
            entries.iter().any(arrange)
        };
        assert!(arranges(&entries));
        assert!(!arranges(&on(None)));
    }
}
