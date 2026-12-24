// SPDX-License-Identifier: AGPL-3.0-or-later

//! The search for an effect: the canvas's own, over the timeline, holding what can be one. What it
//! is for was settled when it was asked for, and what is chosen goes to the app, which has the
//! patches to make.

use super::{Choice, Desk, Drawn, On, View};
use crate::graph::WorkspaceKind;
use crate::ui::browse::{self, Browser, Cable};
use eframe::egui::{Context, Rect, Ui};

/// The search while it is up, and what the one chosen goes on.
#[derive(Debug, Clone)]
pub(super) struct Adding {
    browser: Browser,
    on: On,
}

impl Desk {
    /// Look for an effect to put on, where the pointer is.
    pub(super) fn add_effect(&mut self, ctx: &Context, on: On) {
        let at = ctx.input(|i| i.pointer.interact_pos());
        let at = at.unwrap_or_else(|| ctx.content_rect().center());
        let kinds = Cable::Effect(crate::nodes::effects::kinds());
        let browser = Browser::for_cable(at, at, kinds);
        self.adding = Some(Adding { browser, on });
    }
}

pub(super) fn show(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, within: Rect, out: &mut Drawn) {
    let Some(adding) = &mut desk.adding else {
        return;
    };
    let kind = WorkspaceKind::Video;
    let asked = browse::show(ui, &mut adding.browser, within, view.theme, false, kind);
    if asked.chosen.is_none() && !asked.dismissed {
        let on = || adding.on.clone();
        out.pointed = asked.pointed.map(|slug| Choice::Effect(slug, on()));
        return;
    }
    let on = desk.adding.take().map(|adding| adding.on);
    out.effect = asked.chosen.zip(on);
}
