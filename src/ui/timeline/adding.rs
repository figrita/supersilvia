// SPDX-License-Identifier: AGPL-3.0-or-later

//! The search for an effect: the canvas's own, over the timeline, holding what can be one. Where it
//! goes was settled when it was asked for, and what is chosen goes to the app, which has the patch
//! to make.

use super::{Desk, Drawn, View};
use crate::graph::WorkspaceKind;
use crate::timeline::layer::Beneath;
use crate::ui::browse::{self, Browser, Cable};
use eframe::egui::{Context, Rect, Ui};

/// The search while it is up, and where the one chosen goes.
#[derive(Debug, Clone)]
pub(super) struct Adding {
    browser: Browser,
    over: Beneath,
}

impl Desk {
    /// Look for an effect to put over what is there, at the pointer.
    pub(super) fn add_effect(&mut self, ctx: &Context, over: Beneath) {
        let at = ctx.input(|i| i.pointer.interact_pos());
        let at = at.unwrap_or_else(|| ctx.content_rect().center());
        let kinds = Cable::Effect(crate::nodes::attach::effects());
        let browser = Browser::for_cable(at, at, kinds);
        self.adding = Some(Adding { browser, over });
    }
}

pub(super) fn show(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, within: Rect, out: &mut Drawn) {
    let Some(adding) = &mut desk.adding else {
        return;
    };
    let kind = WorkspaceKind::Video;
    let asked = browse::show(ui, &mut adding.browser, within, view.theme, false, kind);
    let there = |slug| (slug, adding.over);
    if asked.chosen.is_none() && !asked.dismissed {
        out.pointed = asked.pointed.map(there);
        return;
    }
    out.effect = asked.chosen.map(there);
    desk.adding = None;
}
