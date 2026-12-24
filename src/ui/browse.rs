// SPDX-License-Identifier: AGPL-3.0-or-later

//! The node browser: every node in the registry in one list, searched by name and by the words
//! a person would use for it ([`words`]).
//!
//! Two ways in and one list. A right-click on the canvas opens it at the pointer and the
//! node lands where the pointer was; `/`, `~` or `` ` `` opens it at the top of the canvas
//! and the node lands in the middle of the view. silvia's quick menu and its quake bar are
//! the same menu shown in two places, and they are one here too.
//!
//! A cable let go over empty canvas with `Ctrl` held opens it a third way: at the pointer,
//! holding only the kinds that can take the cable ([`Cable`]), and the kind chosen lands wired.
//! *Insert a node…* on a cable's menu opens it on the kinds that could go into that cable, and
//! *Add an effect…* on a timeline's clip on those that could go between the clip and its Output,
//! the ones most clips are given before the rest ([`effects::FIRST`]).
//!
//! **It searches the workspace's own library first.** On a video workspace the list is the
//! video nodes and those that serve either kind — Math, Control, Gears, the Output — and on a
//! solids workspace the solids, Render 3D and the same shared ones ([`library::belongs`]). A
//! checkbox to the right of the search field widens it to every node, and stays as it was left
//! for the rest of the session: it is the editor's memory, not the document's. Where nothing in
//! the workspace's own library answers a query and the other does, the list is the other's and
//! says so, box or no box: an empty list would read as *there is no such node*. A cable's list
//! is what fits it whatever the workspace, since the cable has already said what it wants.

use crate::command::Command;
use crate::graph::{Connection, PortRef, WorkspaceId, WorkspaceKind};
use crate::nodes::attach::{Carrier, Taker};
use crate::nodes::{NodeDef, REGISTRY};
use crate::nodes::{effects, library, words};
use crate::ui::emoji;
use crate::ui::popup;
use crate::ui::theme::{self, Theme};
use eframe::egui::{
    Align, Align2, FontId, Id, Key, Modifiers, Pos2, Rect, ScrollArea, Sense, TextEdit, Ui, Vec2,
    vec2,
};

/// Panel width: the longest label, and the search with its checkbox beside it.
pub const WIDTH: f32 = 260.0;
/// How much list is shown before it scrolls.
const LIST_HEIGHT: f32 = 300.0;
/// One row, here and in the Nodes menu and the conversion menu: an 18-point icon with a little
/// air over and under it.
pub const ROW_HEIGHT: f32 = 22.0;

/// Where a row's icon is centered and where its label starts, from the row's left edge. The
/// symbols are not one width, so they share a center line and the labels share an edge.
const ICON_CENTER: f32 = 17.0;
const LABEL_AT: f32 = 34.0;

/// The browser, open. `None` on `CanvasState` is closed.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // each is about the last frame, on its own
pub struct Browser {
    /// Top-left of the panel, in screen points.
    at: Pos2,
    /// Where the node lands, in **world** units.
    landing: Pos2,
    query: String,
    /// Index into the list as it is filtered and ordered *now*, which is why it is reset by
    /// every keystroke: the row under it is a different node once the order changed.
    selected: usize,
    /// The frame it opened on: the field takes focus, and the click that opened it is not
    /// also the click that dismisses it.
    fresh: bool,
    /// The selection moved by key, so the list scrolls to it. Not set by the mouse, which
    /// would fight the wheel.
    follow: bool,
    /// The keys were the last to say which row is meant, and not the pointer.
    keyed: bool,
    /// It opened, and the Nodes menu has not been told yet.
    just_opened: bool,
    /// The cable it was opened for, when one was let go in the open or its menu asked.
    cable: Option<Cable>,
}

/// The cable the browser was opened about, and the kinds that fit it: the list is these and
/// nothing else.
#[derive(Debug, Clone)]
pub enum Cable {
    /// Let go over empty canvas, waiting on a kind to land on.
    Loose {
        /// The port the cable was dragged out of.
        end: PortRef,
        /// Where it was let go, in **world** units: the loose end is drawn to here while the
        /// browser is up.
        at: Pos2,
        /// Each with the port it would land on: [`crate::nodes::attach::takers`].
        takers: Vec<Taker>,
    },
    /// Joined at both ends, waiting on a kind to go into it.
    Joined {
        cable: Connection,
        /// Each with the ports that would carry it: [`crate::nodes::attach::carriers`].
        carriers: Vec<Carrier>,
    },
    /// The one into the Output of a patch that may not be made yet, so the list says no ports:
    /// [`crate::nodes::effects::kinds`].
    Effect(Vec<&'static str>),
}

impl Cable {
    /// Whether a node of this kind fits the cable.
    fn fits(&self, slug: &str) -> bool {
        match self {
            Self::Loose { takers, .. } => takers.iter().any(|t| t.slug == slug),
            Self::Joined { carriers, .. } => carriers.iter().any(|c| c.slug == slug),
            Self::Effect(kinds) => kinds.contains(&slug),
        }
    }

    /// The one step that lands a node of this kind wired to the cable. None for an effect, which
    /// lands in a patch of its own.
    pub fn place(&self, slug: &str, at: Pos2, workspace: WorkspaceId) -> Option<Command> {
        Some(match self {
            Self::Loose { end, takers, .. } => {
                let taker = takers.iter().find(|t| t.slug == slug)?;
                Command::AddConnected {
                    slug: taker.slug,
                    at,
                    workspace,
                    end: *end,
                    key: taker.key,
                }
            }
            Self::Joined { cable, carriers } => {
                let carrier = carriers.iter().find(|c| c.slug == slug)?;
                Command::AddSpliced {
                    slug: carrier.slug,
                    at,
                    workspace,
                    from: cable.from,
                    to: cable.to,
                    input: carrier.input,
                    output: carrier.output,
                }
            }
            Self::Effect(_) => return None,
        })
    }

    /// What the empty search field says the list is.
    fn hint(&self) -> &'static str {
        match self {
            Self::Loose { .. } => "Search what takes this cable…",
            Self::Joined { .. } => "Search what fits on this cable…",
            Self::Effect(_) => "Search effects…",
        }
    }
}

impl Browser {
    pub fn new(at: Pos2, landing: Pos2) -> Self {
        Self {
            at,
            landing,
            query: String::new(),
            selected: 0,
            fresh: true,
            follow: false,
            keyed: false,
            just_opened: true,
            cable: None,
        }
    }

    /// The browser for a cable, at `at` on screen, holding only what fits it.
    pub fn for_cable(at: Pos2, landing: Pos2, cable: Cable) -> Self {
        Self {
            cable: Some(cable),
            ..Self::new(at, landing)
        }
    }

    /// The cable it was opened for, if it was.
    pub fn cable(&self) -> Option<&Cable> {
        self.cable.as_ref()
    }

    /// Where a node chosen now would land, in world units.
    pub fn landing(&self) -> Pos2 {
        self.landing
    }

    /// Did it open since this was last asked? `App` closes the Nodes menu on it, because two
    /// lists of the same nodes on screen at once is one too many.
    pub fn take_just_opened(&mut self) -> bool {
        std::mem::take(&mut self.just_opened)
    }
}

/// What the browser asked for this frame.
pub struct Outcome {
    /// A node kind to add, at the browser's landing point.
    pub chosen: Option<&'static str>,
    /// The kind the pointer is over or the keys went to, whichever was last: what would be chosen.
    pub pointed: Option<&'static str>,
    /// Escape, or a click outside it.
    pub dismissed: bool,
    /// The Paste row was clicked: the clip lands where a chosen node would have.
    pub paste: bool,
}

/// What the first letters of a name score: a label or a slug that starts with the query.
const NAME: u32 = 10_000;
/// What the first letters of any later word of a label score.
const LABEL_WORD: u32 = 8_000;
/// What one of the node's own words scores, typed whole. The first of them scores [`LABEL_WORD`].
const WORD: u32 = 6_000;
/// What the first letters of one of the node's own words score.
const WORD_START: u32 = 4_000;
/// What letters found together inside a name score.
const INSIDE: u32 = 2_000;
/// How much each word a node has ahead of the one that matched takes off, since a node's words
/// are the most telling first ([`crate::nodes::words`]).
const LATER: u32 = 10;

/// How well `query` describes a node of this label, slug and words, `0` for not at all.
///
/// What starts with the query comes first, then a label with a word that does or the node's most
/// telling word, then the rest of the words it is searched by, then the letters found together inside its name. Every word of a
/// query of several has to match, and the poorest match is what the query scores. The letters
/// merely in order are [`scattered`], which is asked only when nothing here answers.
pub fn score<'a>(
    query: &str,
    label: &str,
    slug: &str,
    words: &(impl Iterator<Item = &'a str> + Clone),
) -> u32 {
    let (query, label) = (query.trim().to_lowercase(), label.to_lowercase());
    if query.is_empty() {
        return 0;
    }
    if label.starts_with(&query) || slug.starts_with(&query) {
        return NAME;
    }
    query
        .split_whitespace()
        .map(|part| score_word(part, &label, slug, words))
        .min()
        .unwrap_or(0)
}

/// [`score`], for one word of a query that names no node by itself.
fn score_word<'a>(
    part: &str,
    label: &str,
    slug: &str,
    words: &(impl Iterator<Item = &'a str> + Clone),
) -> u32 {
    if label.split_whitespace().any(|word| word.starts_with(part)) {
        return LABEL_WORD;
    }
    let place = |hit: &dyn Fn(&str) -> bool| {
        let at = words.clone().position(hit)?;
        Some(LATER * at as u32)
    };
    if let Some(later) = place(&|word| word == part) {
        return if later == 0 { LABEL_WORD } else { WORD - later };
    }
    // One letter begins some word of most nodes, and two or three inside a name are a
    // coincidence sooner than a search.
    let letters = part.chars().count();
    if letters >= 2
        && let Some(later) = place(&|word| word.starts_with(part))
    {
        return WORD_START - later;
    }
    if letters >= 3 && (label.contains(part) || slug.contains(part)) {
        return INSIDE;
    }
    0
}

/// How well the letters of `query`, in order but anywhere, describe this node: `chkr` for a
/// Checkerboard. A run of consecutive letters scores by its length. It is asked only of a query
/// nothing answers to by a word, so a loose match never stands beside a real one.
fn scattered(query: &str, label: &str, slug: &str) -> u32 {
    subsequence(
        &query.trim().to_lowercase(),
        &format!("{} {slug}", label.to_lowercase()),
    )
}

/// Is `pattern` a subsequence of `text`, and how well does it sit in it?
///
/// Each matched character scores the length of the run it is in, so consecutive characters
/// are worth more than the same characters spread out. `0` means it is not a subsequence.
fn subsequence(pattern: &str, text: &str) -> u32 {
    let mut chars = text.chars();
    let mut score = 0;
    let mut run = 0;
    for want in pattern.chars() {
        loop {
            match chars.next() {
                Some(c) if c == want => {
                    run += 1;
                    score += run;
                    break;
                }
                Some(_) => run = 0,
                None => return 0,
            }
        }
    }
    score
}

/// What a query found.
pub struct Found {
    /// The nodes, best first.
    pub nodes: Vec<&'static NodeDef>,
    /// They are from the other kind's library: nothing in the one that was searched answers to
    /// the query and these do.
    pub other: bool,
}

/// Every node this query describes, best first; every node in label order when it is empty.
/// Only what this machine offers (`NodeDef::offered`).
pub fn matches(query: &str) -> Vec<&'static NodeDef> {
    find(query, None, None).nodes
}

/// [`matches`], narrowed to the kinds that fit `cable` where there is one, and to
/// the library of a workspace of `kind` where that is.
///
/// A query with no answer in that library is asked of the rest of the registry before its
/// letters are looked for in any order, so *cube* on a video workspace finds the solids it
/// means rather than a video node spelled with those letters.
pub fn find(query: &str, cable: Option<&Cable>, kind: Option<WorkspaceKind>) -> Found {
    let mut all: Vec<&'static NodeDef> = REGISTRY
        .iter()
        .copied()
        .filter(|d| (d.offered)())
        .filter(|d| cable.is_none_or(|c| c.fits(d.slug)))
        .collect();
    all.sort_by_key(|d| d.label);
    if matches!(cable, Some(Cable::Effect(_))) {
        all.sort_by_key(|d| {
            let place = effects::FIRST.iter().position(|slug| *slug == d.slug);
            place.unwrap_or(effects::FIRST.len())
        });
    }
    let (own, rest): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|d| kind.is_none_or(|k| library::belongs(d, k)));
    let found = |nodes, other| Found { nodes, other };
    if query.trim().is_empty() {
        return found(own, false);
    }
    let by_word = |d: &NodeDef| score(query, d.label, d.slug, &words::of(d.slug));
    let nodes = ranked(&own, by_word);
    if !nodes.is_empty() {
        return found(nodes, false);
    }
    let others = ranked(&rest, by_word);
    if !others.is_empty() {
        return found(others, true);
    }
    found(ranked(&own, |d| scattered(query, d.label, d.slug)), false)
}

/// The nodes that score, best first. The sort is stable, so of nodes in label order those that
/// score the same stay in it.
fn ranked(nodes: &[&'static NodeDef], score: impl Fn(&NodeDef) -> u32) -> Vec<&'static NodeDef> {
    let mut scored: Vec<(u32, &'static NodeDef)> = nodes
        .iter()
        .map(|d| (score(d), *d))
        .filter(|(s, _)| *s > 0)
        .collect();
    scored.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
    scored.into_iter().map(|(_, d)| d).collect()
}

/// Where the browser keeps whether it searches every node, in the editor's memory.
fn every_kind_id() -> Id {
    Id::new("node-browser-every-kind")
}

/// The accessible name of the checkbox that widens the search on a workspace of `kind`.
pub fn every_kind_name(kind: WorkspaceKind) -> String {
    format!("search {} nodes too", other(kind))
}

/// The kind whose nodes the checkbox adds, as the checkbox names it.
fn other(kind: WorkspaceKind) -> &'static str {
    match kind {
        WorkspaceKind::Video => "Solids",
        WorkspaceKind::Solids => "Video",
        WorkspaceKind::Timeline => "canvas",
    }
}

/// What the browser says over a list from the other kind's library, on a workspace of `kind`.
pub fn other_words(kind: WorkspaceKind) -> &'static str {
    match kind {
        WorkspaceKind::Video => "These are solids. A Render 3D shows one as a picture.",
        WorkspaceKind::Solids => "These are video nodes.",
        WorkspaceKind::Timeline => "These go on a canvas.",
    }
}

/// Draw the browser and return what it asked for. `within` is the canvas, which the panel
/// is kept inside, and `kind` the kind of the workspace it is open on.
pub fn show(
    ui: &mut Ui,
    browser: &mut Browser,
    within: Rect,
    theme: &Theme,
    // Whether the clipboard holds anything, which is the whole of what the Paste row needs.
    clipboard: bool,
    kind: WorkspaceKind,
) -> Outcome {
    let mut every = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(every_kind_id()))
        .unwrap_or(false);
    let Found { nodes: hits, other } = find(
        &browser.query,
        browser.cable.as_ref(),
        (browser.cable.is_none() && !every).then_some(kind),
    );
    // A cable asks for a node that fits it, and a paste is not one.
    let clipboard = clipboard && browser.cable.is_none();
    let mut out = Outcome {
        chosen: None,
        pointed: None,
        dismissed: false,
        paste: false,
    };

    // The keys first, so the search field never sees them: it is focused, and a single-line
    // field answers Enter by giving up focus, which would close the browser on the gesture
    // that is supposed to use it.
    ui.input_mut(|i| {
        if i.consume_key(Modifiers::NONE, Key::Escape) {
            out.dismissed = true;
        }
        browser.keyed &= i.pointer.delta() == Vec2::ZERO;
        if i.consume_key(Modifiers::NONE, Key::ArrowDown) && !hits.is_empty() {
            browser.selected = (browser.selected + 1).min(hits.len() - 1);
            (browser.follow, browser.keyed) = (true, true);
        }
        if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
            browser.selected = browser.selected.saturating_sub(1);
            (browser.follow, browser.keyed) = (true, true);
        }
        if i.consume_key(Modifiers::NONE, Key::Enter) {
            out.chosen = hits.get(browser.selected).map(|d| d.slug);
        }
    });

    // Kept inside the canvas: opened near the right edge or the bottom, a panel that ran off
    // is a list you cannot read and a search field you cannot see.
    let height = LIST_HEIGHT.min(within.height() - 24.0);
    let at = Pos2::new(
        browser.at.x.min(within.max.x - WIDTH).max(within.min.x),
        browser.at.y.min(within.max.y - height).max(within.min.y),
    );

    let shown = popup::Popup::new(Id::new("node-browser"), at)
        .edge(Theme::border_strong)
        .show(ui.ctx(), theme, |ui| {
            ui.set_width(WIDTH);
            // An `Area` hands its content last frame's size as the room it has, so a
            // list that shrank to a two-hit search opened two rows tall ever after:
            // the scroll area below could never be taller than the area it was
            // measured in. The room is the height this panel may be, every frame.
            ui.set_max_height(height);
            // Above the field rather than in the list: the list is the registry,
            // fuzzy-searched and walked with the arrows, and a row that is not a node
            // in it would be caught by a search for its letters and chosen by Enter.
            // A right-click on the canvas means *something here*, and what is on the
            // clipboard is one of the things it can be.
            if clipboard {
                if ui
                    .add(eframe::egui::Button::new("Paste").min_size(vec2(WIDTH, 0.0)))
                    .clicked()
                {
                    out.paste = true;
                }
                ui.add_space(4.0);
            }
            let cable = browser.cable.as_ref();
            let (field, widened) = ui
                .horizontal(|ui| {
                    let field = ui.add(
                        TextEdit::singleline(&mut browser.query)
                            .id(Id::new("node-browser-search"))
                            .hint_text(cable.map_or("Search nodes…", Cable::hint))
                            .font(FontId::proportional(theme::FONT_BASE))
                            .desired_width(if cable.is_some() {
                                f32::INFINITY
                            } else {
                                CHECK_ROOM
                            }),
                    );
                    // Beside the field, and only where the list is the library: a cable's
                    // list is what fits it on any workspace.
                    let widened = cable.is_none() && every_kind(ui, &mut every, kind);
                    (field, widened)
                })
                .inner;
            if browser.fresh || widened {
                field.request_focus();
            }
            // A keystroke changes the order, so the row the selection names is a
            // different node: back to the best match, which is what was wanted. Widening
            // the search changes the list the same way.
            if field.changed() || widened {
                browser.selected = 0;
                (browser.follow, browser.keyed) = (true, true);
            }
            if widened {
                ui.ctx().data_mut(|d| d.insert_temp(every_kind_id(), every));
            }
            ui.add_space(4.0);
            if hits.is_empty() {
                ui.label(
                    eframe::egui::RichText::new("No node matches that.")
                        .size(theme::FONT_TINY)
                        .color(theme.text_muted()),
                );
            }
            if other {
                ui.label(
                    eframe::egui::RichText::new(other_words(kind))
                        .size(theme::FONT_TINY)
                        .color(theme.text_muted()),
                );
            }
            // Shrinks vertically: two hits are a two-row panel, not a tall one with
            // a hole under it.
            ScrollArea::vertical()
                .max_height(height - if other { 66.0 } else { 48.0 })
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (index, def) in hits.iter().enumerate() {
                        let hit = row(ui, def, index == browser.selected, browser.follow, theme);
                        if hit.clicked {
                            out.chosen = Some(def.slug);
                        }
                        if hit.hovered && !browser.keyed {
                            out.pointed = Some(def.slug);
                        }
                    }
                });
        });

    if browser.keyed {
        out.pointed = hits.get(browser.selected).map(|d| d.slug);
    }

    // Clicked away, as every popup is. Not on the frame it opened: that click is the
    // right-click that asked for it.
    if !browser.fresh && shown.clicked_away {
        out.dismissed = true;
    }
    browser.fresh = false;
    browser.follow = false;
    out
}

/// How wide the search field is beside the checkbox.
const CHECK_ROOM: f32 = WIDTH - 84.0;

/// The checkbox that widens the search to the other kind's nodes, named for that kind. Returns
/// whether it was toggled.
fn every_kind(ui: &mut Ui, every: &mut bool, kind: WorkspaceKind) -> bool {
    let label = other(kind);
    let response = ui.checkbox(every, label).on_hover_text(format!(
        "Search the {label} nodes too, not only this workspace's own and those that drive \
             either kind."
    ));
    crate::ui::pointing(&response);
    let name = every_kind_name(kind);
    let on = *every;
    response.widget_info(|| {
        eframe::egui::WidgetInfo::selected(eframe::egui::WidgetType::Checkbox, true, on, &name)
    });
    response.changed()
}

/// What a row answered: the click, and where it was drawn. The Nodes menu decides what the
/// pointer is over from the rect rather than from a hover, because what moves its keyboard
/// selection is what the pointer *crossed*.
pub struct Row {
    pub clicked: bool,
    pub hovered: bool,
    pub rect: Rect,
}

/// One node in the list: its icon and its name, and what it is for under the pointer.
pub fn row(ui: &mut Ui, def: &NodeDef, selected: bool, follow: bool, theme: &Theme) -> Row {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    crate::ui::cursor(&response, eframe::egui::CursorIcon::PointingHand);
    if selected && follow {
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
    paint_row(
        ui,
        rect,
        selected,
        response.hovered(),
        def.icon,
        def.label,
        theme,
    );
    response.clone().on_hover_text(def.tooltip);
    let name = format!("add {}", def.slug);
    response.widget_info(|| {
        eframe::egui::WidgetInfo::labeled(eframe::egui::WidgetType::Button, true, &name)
    });
    Row {
        clicked: response.clicked(),
        hovered: response.hovered(),
        rect,
    }
}

/// Where a row's name ends, from the row's left edge.
pub fn name_end(ui: &Ui, label: &str) -> f32 {
    let font = FontId::proportional(theme::FONT_BASE);
    let name = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, eframe::egui::Color32::WHITE);
    LABEL_AT + name.size().x
}

/// A menu row's ground, icon and label. Two highlights, as silvia has: the keyboard's
/// selection, and `:hover` under the pointer — which is why a pointer resting on one row while
/// the keys walk another reads correctly. Every node row and the Nodes menu's categories draw
/// it, so the two lists are one list to the eye.
pub fn paint_row(
    ui: &Ui,
    rect: Rect,
    selected: bool,
    hovered: bool,
    icon: &str,
    label: &str,
    theme: &Theme,
) {
    let painter = ui.painter();
    if selected || hovered {
        painter.rect_filled(
            rect,
            eframe::egui::CornerRadius::same(theme::RADIUS_SM),
            if selected {
                theme.primary().gamma_multiply(0.25)
            } else {
                theme.bg_hover()
            },
        );
    }
    emoji::paint(
        painter,
        rect.left_center() + vec2(ICON_CENTER, 0.0),
        theme::ICON,
        icon,
        theme.text_primary(),
    );
    painter.text(
        rect.left_center() + vec2(LABEL_AT, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(theme::FONT_BASE),
        theme.text_primary(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tiers, in order: a name that starts with the query, a later word of the label or the
    /// node's most telling word whole, another of its words whole, one begun, and the letters
    /// inside a name.
    #[test]
    fn a_name_beats_a_word_beats_letters_inside_one() {
        let at =
            |label, slug, words: &'static str| score("che", label, slug, &words.split_whitespace());
        let tiers = [
            at("Checkerboard", "checkerboard", ""),
            at("Edge checker", "edgechecker", ""),
            at("Tiles", "tiles", "squares che"),
            at("Tiles", "tiles", "chess"),
            at("Psyche", "psyche", ""),
        ];
        assert!(tiers.windows(2).all(|w| w[0] > w[1]), "{tiers:?}");
        assert!(tiers[4] > 0);
        assert_eq!(at("Tiles", "tiles", "che squares"), tiers[1]);
        assert_eq!(at("Color hue edges", "colorhueedges", ""), 0);
    }

    /// Every word of a query of several has to match.
    #[test]
    fn a_query_of_two_words_needs_both() {
        let hits: Vec<_> = matches("green screen").iter().map(|d| d.slug).collect();
        assert_eq!(hits, ["chromakey"]);
    }

    /// The words a person making pictures types, and a node each has to bring up at the head
    /// of the list on a video workspace.
    #[test]
    fn the_ordinary_words_find_their_node() {
        for (query, wanted) in [
            ("webcam", "maininput"),
            ("music", "maininput"),
            ("cube", "box"),
            ("feedback", "output"),
            ("movie", "maininput"),
            ("vhs", "camcordercrt"),
            ("tempo", "mastergear"),
            ("beat", "mastergear"),
            ("3d", "solidrender"),
            ("loop", "mastergear"),
            ("mic", "maininput"),
            ("photo", "imagegif"),
            ("lfo", "oscillator"),
            ("strobe", "oscillator"),
            ("echo", "camcordercrt"),
            ("sound", "maininput"),
            ("glow", "bloom"),
            ("spin", "rotate"),
            ("copies", "tile"),
            ("preset", "slimemold"),
            ("last frame", "lastframe"),
            ("previous", "lastframe"),
            ("delay", "lastframe"),
            ("one frame", "lastframe"),
            ("feedback", "lastframe"),
            ("memory", "lastframe"),
            ("shift register", "lastframe"),
            ("unit delay", "lastframe"),
            ("z-1", "lastframe"),
            ("keying", "chromakey"),
            ("transparent", "chromakey"),
            ("cut out", "chromakey"),
            ("remove background", "chromakey"),
        ] {
            let hits: Vec<_> = find(query, None, Some(WorkspaceKind::Video))
                .nodes
                .iter()
                .map(|d| d.slug)
                .collect();
            let place = hits.iter().position(|s| *s == wanted);
            assert!(place.is_some_and(|i| i < 5), "{query}: {hits:?}");
        }
    }

    /// Letters in order but apart are a match only for a query nothing answers by a word.
    #[test]
    fn scattered_letters_are_the_last_resort() {
        let slugs = |query| -> Vec<&str> { matches(query).iter().map(|d| d.slug).collect() };
        assert!(slugs("chkr").contains(&"checkerboard"));
        assert!(scattered("spin", "Displace noise", "displacenoise") > 0);
        for slug in slugs("spin") {
            let def = crate::nodes::find(slug).unwrap();
            assert!(
                score("spin", def.label, def.slug, &words::of(slug)) > 0,
                "{slug} is only spelled with those letters"
            );
        }
    }

    #[test]
    fn a_run_beats_the_same_letters_spread_out() {
        let run = subsequence("abc", "xabc");
        let spread = subsequence("abc", "axbxc");
        assert!(run > spread, "{run} must beat {spread}");
    }

    #[test]
    fn what_is_not_a_subsequence_does_not_match() {
        assert_eq!(scattered("zzz", "Checkerboard", "checkerboard"), 0);
        assert_eq!(scattered("", "Checkerboard", "checkerboard"), 0);
    }

    #[test]
    fn the_slug_is_searched_as_well_as_the_label() {
        assert!(score("audioin", "Audio in", "audioin", &"".split_whitespace()) > 0);
    }

    #[test]
    fn an_empty_query_is_every_node_in_label_order() {
        let all = matches("");
        assert_eq!(all.len(), REGISTRY.iter().filter(|d| (d.offered)()).count());
        let labels: Vec<_> = all.iter().map(|d| d.label).collect();
        let mut sorted = labels.clone();
        sorted.sort_unstable();
        assert_eq!(labels, sorted);
    }

    /// A kind this machine cannot offer is never listed, however it is asked for: Syphon on
    /// Linux.
    #[test]
    fn what_the_machine_cannot_offer_is_not_listed() {
        let listed = matches(crate::platform::syphon::NAME)
            .iter()
            .any(|d| d.slug == "syphon");
        assert_eq!(listed, crate::platform::syphon::available());
        assert_eq!(
            matches("").iter().any(|d| d.slug == "syphon"),
            crate::platform::syphon::available()
        );
    }

    /// A cable let go in the open that these kinds take.
    fn loose(kinds: &[&'static str]) -> Cable {
        Cable::Loose {
            end: PortRef::new(crate::graph::NodeId(1), "output"),
            at: Pos2::ZERO,
            takers: kinds
                .iter()
                .map(|slug| Taker { slug, key: "input" })
                .collect(),
        }
    }

    /// A cable's browser lists its takers and nothing else, searched as the full list is.
    #[test]
    fn a_cables_list_is_its_takers() {
        let only = loose(&["output", "invert"]);
        let all: Vec<_> = find("", Some(&only), None)
            .nodes
            .iter()
            .map(|d| d.slug)
            .collect();
        assert_eq!(all, ["invert", "output"], "label order, and only these");
        let hits: Vec<_> = find("out", Some(&only), None)
            .nodes
            .iter()
            .map(|d| d.slug)
            .collect();
        assert_eq!(hits, ["output"]);
    }

    /// A workspace's own library and the shared one: a video node that answers leaves the
    /// solids out, a solid that answers leaves the video nodes out, and the Output is on both.
    #[test]
    fn a_kind_narrows_the_search_to_its_own_library() {
        let slugs = |query, kind| -> Vec<&str> {
            let found = find(query, None, Some(kind));
            assert!(!found.other, "{query}");
            found.nodes.iter().map(|d| d.slug).collect()
        };
        assert!(!slugs("checker", WorkspaceKind::Video).contains(&"checker3d"));
        assert!(slugs("sphere", WorkspaceKind::Solids).contains(&"sphere"));
        assert!(!slugs("checker", WorkspaceKind::Solids).contains(&"checkerboard"));
        assert!(slugs("checker", WorkspaceKind::Solids).contains(&"checker3d"));
        for kind in WorkspaceKind::CANVASES {
            assert!(slugs("output", *kind).contains(&"output"));
            assert!(slugs("master", *kind).contains(&"mastergear"));
        }
    }

    /// A word only the other library answers to finds it there, and says whose it is.
    #[test]
    fn what_only_the_other_library_has_is_found_in_it() {
        for query in ["cube", "sphere"] {
            let found = find(query, None, Some(WorkspaceKind::Video));
            assert!(found.other, "{query}");
            assert!(
                found
                    .nodes
                    .iter()
                    .all(|d| !library::belongs(d, WorkspaceKind::Video))
            );
        }
        let found = find("kuwahara", None, Some(WorkspaceKind::Solids));
        assert!(found.other && found.nodes.iter().any(|d| d.slug == "kuwahara"));
        // A cable's list is its takers whatever they are, so there is no other library.
        let only = loose(&["output"]);
        assert!(find("cube", Some(&only), None).nodes.is_empty());
    }

    #[test]
    fn a_query_puts_what_starts_with_it_first() {
        let hits = matches("out");
        assert_eq!(
            hits.first().map(|d| d.slug),
            Some("output"),
            "the node whose name starts with the query is not first"
        );
    }
}
