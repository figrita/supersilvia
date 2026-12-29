// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tab bar: one tab per open workspace, and the pinned project tab at the far left.
//!
//! Like [`crate::ui::show`] and [`crate::ui::menu::show`], this draws and returns what the
//! interaction asked for; it never mutates. Opening, closing and switching are not commands —
//! they are session state, saved in the project file and never in the undo history — so what
//! `App` does with a [`TabAction`] is set a field rather than push an undo step.
//!
//! **Every tab is a real `Response` with `widget_info`**, named `tab project` and
//! `tab {workspace name}`, so `Ctrl+2` and a click on a tab are the same gesture to a test
//! and to the agent-driven layer.
//!
//! **The bar never runs off the window.** The tabs that fit are drawn in project order, the
//! one showing always among them, and a chevron past the add button appears only once some
//! open tab does not fit, listing exactly those — never the ones already on the bar — so a
//! tab that did not fit is one click away. The chevron's own width joins the room the tabs
//! are measured against only once it is needed, decided fresh from the available width every
//! frame, so it never flickers in and out at the boundary.

use crate::graph::{Workspace, WorkspaceId, WorkspaceKind};
use crate::project::Active;
use crate::ui::icon::{self, Icon};
use crate::ui::theme::{self, Theme};
use eframe::egui::{Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::collections::BTreeSet;

/// How tall a tab is, and therefore how tall the bar is: a panel's header, which it stands
/// between two of.
pub const TAB_HEIGHT: f32 = crate::ui::panel::HEADER;
/// Padding either side of a tab's label.
const TAB_PAD: f32 = 8.0;
/// Space between two tabs, so the strip reads as tabs rather than as one bar.
const TAB_GAP: f32 = 2.0;
/// The widest a tab gets, however long the name is. A long name is elided on one line, never
/// wrapped: a wrapped name makes its tab two lines in a bar one line tall.
const TAB_MAX: f32 = 180.0;
/// How wide the inline rename editor is.
const RENAME_WIDTH: f32 = 140.0;

/// What the tab bar asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabAction {
    /// Show this tab.
    Activate(Active),
    /// Add a workspace of this kind, open it and show it.
    Add(WorkspaceKind),
    /// Close a workspace: it keeps its nodes and loses its tab.
    Close(WorkspaceId),
    /// Copy a workspace whole, beside it, as one undo step.
    Duplicate(WorkspaceId),
    /// The one entry here that *is* an edit, so `App` sends it to the bus.
    Rename { id: WorkspaceId, name: String },
    /// A node drag or a cable is over this tab. A report rather than a request: the canvas is
    /// what knows what is in the hand and when it is let go, so `App` joins the two and emits
    /// `ShowOn`, or brings the tab to the front with the cable still in the hand. The project tab
    /// never reports one, because it shows no node and has no port.
    DropTarget(WorkspaceId),
}

/// The rename in progress, which is the tab bar's own state.
///
/// Session state the way `CanvasState` is: it is not in any file, it is not undoable, and it
/// is why `ui/` may write it directly where it may not write the graph.
#[derive(Debug, Default)]
pub struct TabState {
    /// The workspace whose name is being edited inline, if one is.
    renaming: Option<Renaming>,
}

/// A rename in progress: which workspace, the text so far, and whether the editor has been
/// given the keyboard yet. Focus is asked for once — asking every frame would take it back
/// from whatever the user clicked on to end the rename.
#[derive(Debug)]
struct Renaming {
    id: WorkspaceId,
    text: String,
    focused: bool,
}

impl TabState {
    /// Start renaming a workspace inline. The Workspace menu's Rename… asks for this rather
    /// than putting up a dialog, so there is one rename gesture and it is on the tab.
    pub fn rename(&mut self, id: WorkspaceId, from: &str) {
        self.renaming = Some(Renaming {
            id,
            text: from.to_string(),
            focused: false,
        });
    }

    /// Which workspace is being renamed, if any.
    pub fn renaming(&self) -> Option<WorkspaceId> {
        self.renaming.as_ref().map(|r| r.id)
    }
}

/// Everything the bar needs to draw itself, read-only.
pub struct TabBar<'a> {
    /// Every workspace in the project, in project order. The bar draws the open ones.
    pub workspaces: &'a [Workspace],
    pub open: &'a BTreeSet<WorkspaceId>,
    pub active: Active,
    /// Nodes are in the hand, as was reported last frame. The tab of a canvas under the pointer lights
    /// up while they are, because it takes them.
    pub nodes: bool,
    /// A cable is, or a clip, which turns into one over a tab. Any tab lights up and comes to the
    /// front for it.
    pub cable: bool,
    /// The project holds edits no save has written: the project tab wears a dot.
    pub unsaved: bool,
    /// Width the caller keeps free at the bar's right end, for what it draws there.
    pub reserve: f32,
}

impl TabBar<'_> {
    /// The tabs in order: the project tab, then one per open workspace in project order.
    ///
    /// `Ctrl+1..9` indexes exactly this, which is what makes the shortcut and the click the
    /// same gesture.
    pub fn order(&self) -> Vec<Active> {
        std::iter::once(Active::Project)
            .chain(
                self.workspaces
                    .iter()
                    .filter(|w| self.open.contains(&w.id))
                    .map(|w| Active::Workspace(w.id)),
            )
            .collect()
    }
}

/// Draw one tab and report what it was asked to do.
///
/// Hand-painted rather than an `egui::Button`, for the same reason every control on the
/// canvas is: the widget carries the name the tree sees, which is the tab's identity, not
/// whatever text happens to fit in it. `tail` is room kept after the name.
fn tab(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    tail: f32,
    name: &str,
    active: bool,
    dragging: bool,
) -> eframe::egui::Response {
    let theme = theme::of(ui.ctx());
    let galley = tab_galley(ui, label, &theme);
    let lead = icon.map_or(0.0, |_| TAB_ICON + TAB_ICON_GAP);
    let content = lead + galley.size().x + tail;
    let width = (content + TAB_PAD * 2.0).min(TAB_MAX);
    let (rect, response) = ui.allocate_exact_size(vec2(width, TAB_HEIGHT), Sense::click());
    crate::ui::cursor(&response, eframe::egui::CursorIcon::PointingHand);
    let owned = name.to_string();
    response.widget_info(|| {
        eframe::egui::WidgetInfo::selected(eframe::egui::WidgetType::Button, true, active, &owned)
    });
    // A name cut short is whole under the pointer.
    let response = if galley.elided {
        response.on_hover_text(label)
    } else {
        response
    };

    // `contains_pointer`, not `hovered`: egui takes hover away from every other widget while
    // something is being dragged, and a node drag over a tab is exactly that case.
    let offered = dragging && response.contains_pointer();
    let hovered = response.hovered();
    let fill = if offered {
        Some(theme.bg_active())
    } else if active {
        Some(theme.canvas())
    } else {
        hovered.then(|| theme.bg_hover())
    };
    // One radius for the fill and the border both: a tab is round at the top and square
    // where it meets the canvas, and a border rounded on a corner the fill left square
    // leaves the fill outside the line.
    let corner = eframe::egui::CornerRadius {
        nw: theme::RADIUS_SM,
        ne: theme::RADIUS_SM,
        sw: 0,
        se: 0,
    };
    let painter = ui.painter();
    // The one showing is the canvas come up through the bar, over the seam the bar ends in. The
    // others are their names on the bar, and stop short of the seam.
    if let Some(fill) = fill {
        let foot = if active { 0.0 } else { 1.0 };
        painter.rect_filled(rect.with_max_y(rect.max.y - foot), corner, fill);
    }
    // A lit top edge says "this one" without a second color: the tab's own shape, seen only
    // along its top, so it runs from side to side and rounds with the corners.
    if active {
        painter
            .with_clip_rect(rect.with_max_y(rect.min.y + LIT))
            .rect_filled(rect, corner, theme.primary());
    }
    if offered {
        painter.rect_stroke(
            rect,
            corner,
            Stroke::new(2.0, theme.primary()),
            StrokeKind::Inside,
        );
    }
    let ink = if active {
        theme.text_primary()
    } else {
        theme.text_secondary()
    };
    let left = rect.center().x - content * 0.5;
    if let Some(icon) = icon {
        icon::paint(
            painter,
            eframe::egui::Rect::from_min_size(
                pos2(left, rect.center().y - TAB_ICON * 0.5),
                vec2(TAB_ICON, TAB_ICON),
            ),
            icon,
            ink,
        );
    }
    painter.galley(
        pos2(left + lead, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    response
}

/// What the unsaved mark says, under the pointer and in the tree.
pub const UNSAVED: &str = "Unsaved changes";

/// The dot that says the project holds edits no save has written. It stands after the tab's
/// name, in room the tab keeps with it or without it, so a save moves nothing on the bar.
fn unsaved_mark(ui: &Ui, tab: eframe::egui::Rect, theme: &Theme) {
    let center = pos2(tab.max.x - TAB_PAD - UNSAVED_RADIUS, tab.center().y);
    ui.painter()
        .circle_filled(center, UNSAVED_RADIUS, theme.accent());
    let hit = eframe::egui::Rect::from_center_size(center, vec2(TAB_PAD, TAB_HEIGHT));
    let mark = ui.interact(hit, ui.id().with("unsaved"), Sense::hover());
    mark.widget_info(|| {
        eframe::egui::WidgetInfo::labeled(eframe::egui::WidgetType::Label, true, UNSAVED)
    });
    mark.on_hover_text(UNSAVED);
}

/// The unsaved mark's radius, and the room it and the space before it take after the name.
const UNSAVED_RADIUS: f32 = 2.5;
const UNSAVED_ROOM: f32 = 5.0 + UNSAVED_RADIUS * 2.0;

/// How thick the lit top edge of the tab showing is.
const LIT: f32 = 2.0;

/// The square a tab's icon is painted in, and the space between it and the tab's name.
const TAB_ICON: f32 = 12.0;
const TAB_ICON_GAP: f32 = 4.0;

/// A tab's label, laid out as the tab draws it: one line, ending in `…` where it does not fit.
fn tab_galley(ui: &Ui, label: &str, theme: &Theme) -> std::sync::Arc<eframe::egui::Galley> {
    let mut job = eframe::egui::text::LayoutJob::simple_singleline(
        label.to_string(),
        theme::ui_font(theme::FONT_BASE),
        theme.text_primary(),
    );
    job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(TAB_MAX - TAB_PAD * 2.0);
    ui.painter().layout_job(job)
}

/// How wide a tab is drawn, as [`tab`] draws it.
fn tab_width(ui: &Ui, icon: Option<Icon>, label: &str, theme: &Theme) -> f32 {
    let lead = icon.map_or(0.0, |_| TAB_ICON + TAB_ICON_GAP);
    (lead + tab_galley(ui, label, theme).size().x + TAB_PAD * 2.0).min(TAB_MAX)
}

/// Which of the open tabs fit in `room`, in project order, `active` always among them.
///
/// Every tab that fits from the front, and where the one showing is not among those, the
/// tail is given up until it fits after them. A tab that is not drawn is in the overflow
/// list, so nothing is out of reach; the one showing must be on the bar, because the lit tab
/// is what says which canvas this is.
pub fn fitting(
    widths: &[(WorkspaceId, f32)],
    room: f32,
    active: Option<WorkspaceId>,
) -> Vec<WorkspaceId> {
    let cost = |id: WorkspaceId| {
        widths
            .iter()
            .find(|(w, _)| *w == id)
            .map_or(0.0, |(_, width)| width + TAB_GAP)
    };
    let mut used = 0.0;
    let mut shown = Vec::new();
    for (id, width) in widths {
        if used + width > room {
            break;
        }
        used += width + TAB_GAP;
        shown.push(*id);
    }
    let Some(active) = active.filter(|a| !shown.contains(a) && cost(*a) > 0.0) else {
        return shown;
    };
    while used + cost(active) - TAB_GAP > room
        && let Some(last) = shown.pop()
    {
        used -= cost(last);
    }
    shown.push(active);
    shown
}

/// The inline rename editor, wherever it is drawn.
///
/// Enter and clicking away both commit — egui's single-line editor drops focus on Enter, so
/// one test covers both — and Escape drops it. A rename that vanished because the pointer
/// moved would be the worst of the three.
fn rename_editor(ui: &mut Ui, state: &mut TabState, width: f32) -> Option<TabAction> {
    let renaming = state.renaming.as_mut()?;
    let editor = ui.add(
        eframe::egui::TextEdit::singleline(&mut renaming.text)
            .desired_width(width)
            .id(ui.id().with(("rename tab", renaming.id))),
    );
    if !renaming.focused {
        editor.request_focus();
        renaming.focused = true;
    }
    if ui.input(|i| i.key_pressed(eframe::egui::Key::Escape)) {
        state.renaming = None;
        return None;
    }
    if !editor.lost_focus() {
        return None;
    }
    let done = state.renaming.take()?;
    let name = done.text.trim();
    (!name.is_empty()).then(|| TabAction::Rename {
        id: done.id,
        name: name.to_string(),
    })
}

/// Draw the bar and return every action the interaction asked for.
pub fn show(ui: &mut Ui, state: &mut TabState, bar: &TabBar<'_>, theme: &Theme) -> Vec<TabAction> {
    let mut actions = Vec::new();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = TAB_GAP;

        // Which tabs fit, worked out before any is drawn, so the one showing is never the one
        // pushed off the end. The room is measured past the project tab and the add button,
        // which are always drawn; the chevron's own square joins the reserve only once the
        // tabs do not fit without it, decided once here rather than carried from last frame,
        // so there is nothing for the two states to disagree about at the boundary.
        let project_label = "Project";
        // Both buttons are the same square, so one measurement answers for either.
        let button_room = ui.spacing().interact_size.y + TAB_GAP;
        let room = ui.available_width()
            - bar.reserve
            - button_room
            - tab_width(ui, Some(Icon::Project), project_label, theme)
            - UNSAVED_ROOM
            - TAB_GAP;
        let widths: Vec<(WorkspaceId, f32)> = bar
            .workspaces
            .iter()
            .filter(|w| bar.open.contains(&w.id))
            .map(|w| {
                let width = if state.renaming() == Some(w.id) {
                    RENAME_WIDTH
                } else {
                    tab_width(ui, icon_of(w.kind), &w.name, theme)
                };
                (w.id, width)
            })
            .collect();
        let active = match bar.active {
            Active::Workspace(id) => Some(id),
            Active::Project => None,
        };
        let all_fit = widths.iter().map(|(_, w)| w + TAB_GAP).sum::<f32>() <= room;
        let shown = if all_fit {
            widths.iter().map(|(id, _)| *id).collect()
        } else {
            fitting(&widths, room - button_room, active)
        };
        let hidden: Vec<WorkspaceId> = widths
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| !shown.contains(id))
            .collect();

        // Pinned, leftmost, and the one tab that is not a workspace and cannot be closed.
        // It shows no node and has no port, so it never lights up for what is in the hand.
        let project = tab(
            ui,
            Some(Icon::Project),
            project_label,
            UNSAVED_ROOM,
            "tab project",
            bar.active == Active::Project,
            false,
        );
        if bar.unsaved {
            unsaved_mark(ui, project.rect, theme);
        }
        if project.clicked() {
            actions.push(TabAction::Activate(Active::Project));
        }

        for id in shown {
            let Some(workspace) = bar.workspaces.iter().find(|w| w.id == id) else {
                continue;
            };
            if state.renaming() == Some(id) {
                if let Some(action) = rename_editor(ui, state, RENAME_WIDTH) {
                    actions.push(action);
                }
                continue;
            }

            let dragging = bar.cable || bar.nodes && workspace.kind.is_canvas();
            let response = tab(
                ui,
                icon_of(workspace.kind),
                &workspace.name,
                0.0,
                &format!("tab {}", workspace.name),
                bar.active == Active::Workspace(id),
                dragging,
            );
            if dragging && response.contains_pointer() {
                actions.push(TabAction::DropTarget(id));
            }
            if response.clicked() {
                actions.push(TabAction::Activate(Active::Workspace(id)));
            }
            if crate::ui::clicked_twice(&response) {
                state.rename(id, &workspace.name);
            }
            response.context_menu(|ui| {
                if ui.button("Rename").clicked() {
                    state.rename(id, &workspace.name);
                    ui.close();
                }
                if ui.button("Duplicate").clicked() {
                    actions.push(TabAction::Duplicate(id));
                    ui.close();
                }
                if ui.button("Close").clicked() {
                    actions.push(TabAction::Close(id));
                    ui.close();
                }
            });
        }

        // One entry per kind.
        icon::menu_button(ui, Icon::Plus, "add workspace", |ui| {
            for kind in WorkspaceKind::ALL.iter().copied() {
                if ui.button(label_of(kind)).clicked() {
                    actions.push(TabAction::Add(kind));
                    ui.close();
                }
            }
        });

        // A real overflow, not a second way to the whole project: only the tabs that did not
        // fit, never one already on the bar, and absent outright once everything fits.
        if !hidden.is_empty() {
            icon::menu_button(ui, Icon::ChevronDown, "all workspaces", |ui| {
                for id in &hidden {
                    let Some(workspace) = bar.workspaces.iter().find(|w| w.id == *id) else {
                        continue;
                    };
                    let row =
                        ui.selectable_label(bar.active == Active::Workspace(*id), &workspace.name);
                    crate::ui::accessible(
                        &row,
                        eframe::egui::WidgetType::Button,
                        format_args!("show {}", workspace.name),
                    );
                    if row.clicked() {
                        actions.push(TabAction::Activate(Active::Workspace(*id)));
                        ui.close();
                    }
                }
            });
        }
    });
    actions
}

/// What a kind is called in the menus. One arm per `WorkspaceKind`, so a new kind is a
/// compile error here rather than a tab with no name.
pub fn label_of(kind: WorkspaceKind) -> &'static str {
    match kind {
        WorkspaceKind::Video => "Video",
        WorkspaceKind::Solids => "Solids",
        WorkspaceKind::Sound => "Sound",
        WorkspaceKind::Timeline => "Timeline",
    }
}

/// The mark a kind's tab wears before its name. A video tab wears none, since most are.
pub fn icon_of(kind: WorkspaceKind) -> Option<Icon> {
    match kind {
        WorkspaceKind::Video => None,
        WorkspaceKind::Solids => Some(Icon::Cube),
        WorkspaceKind::Sound => Some(Icon::Sound),
        WorkspaceKind::Timeline => Some(Icon::Rows),
    }
}

/// The glyph a kind's card in the project tab wears beside the kind's name, as the menu's
/// category wears it: the Solids category's cube. A video card wears none.
pub fn glyph_of(kind: WorkspaceKind) -> Option<&'static str> {
    match kind {
        WorkspaceKind::Video => None,
        WorkspaceKind::Solids => Some(crate::nodes::Category::Solid.icon()),
        WorkspaceKind::Sound => Some(crate::nodes::Category::Sound.icon()),
        WorkspaceKind::Timeline => Some(crate::nodes::timeline::DEF.icon),
    }
}

#[cfg(test)]
mod tests {
    use super::{TAB_GAP, fitting};
    use crate::graph::WorkspaceId;

    /// Five tabs of 100 with room for three: the first three, and where the one showing is
    /// further along, it takes the last place.
    #[test]
    fn the_tabs_that_fit_keep_the_one_showing() {
        let widths: Vec<(WorkspaceId, f32)> = (1..=5).map(|i| (WorkspaceId(i), 100.0)).collect();
        let room = 3.0 * 100.0 + 2.0 * TAB_GAP;
        let ids = |v: Vec<WorkspaceId>| v.into_iter().map(|w| w.0).collect::<Vec<_>>();
        assert_eq!(ids(fitting(&widths, room, None)), [1, 2, 3]);
        assert_eq!(ids(fitting(&widths, room, Some(WorkspaceId(2)))), [1, 2, 3]);
        assert_eq!(ids(fitting(&widths, room, Some(WorkspaceId(5)))), [1, 2, 5]);
        assert_eq!(
            ids(fitting(&widths, 50.0, Some(WorkspaceId(4)))),
            [4],
            "the one showing, even with room for none"
        );
        assert_eq!(
            ids(fitting(&widths, 1000.0, Some(WorkspaceId(4)))),
            [1, 2, 3, 4, 5]
        );
    }
}
