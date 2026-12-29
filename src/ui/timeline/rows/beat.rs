// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tempo and the grid of the action and note rows, in the corner beside the ruler: where there is
//! such a row, and nothing where there is none.

use super::acts::Acts;
use super::lay::Lay;
use crate::graph::ControlRange;
use crate::timeline::edit::{Change, Edit};
use crate::timeline::grid::{Grid, Step, TEMPOS};
use crate::ui::canvas::SELECT_HEIGHT;
use crate::ui::node_widget::{self, Keep, Select, SelectState};
use crate::ui::number::{self, NumberAction};
use crate::ui::timeline::side::plain;
use eframe::egui::{Rect, Ui, pos2, vec2};

/// Which of the two is open: the tempo's menu, or the list of the grid's steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Open {
    Tempo,
    Grid,
}

/// How far they are from the corner's edges and from each other.
const MARGIN: f32 = 6.0;
/// How wide the grid's is.
const GRID: f32 = 50.0;

pub(super) fn show(ui: &mut Ui, lay: &Lay, acts: &mut Acts<'_, '_>) {
    let (graph, node) = (acts.view.graph, acts.view.node);
    if graph.hits_of(node).next().is_none() && graph.notes_of(node).next().is_none() {
        acts.desk.rows.beat = None;
        return;
    }
    let corner = Rect::from_x_y_ranges(lay.heads.x_range(), lay.ruler.y_range());
    let corner = corner.shrink2(vec2(MARGIN, 0.0));
    let (tempo, grid) = corner.split_left_right_at_x(corner.max.x - GRID);
    let line = |rect: Rect, tall: f32| {
        let y = rect.center().y;
        Rect::from_x_y_ranges(rect.x_range(), y - tall * 0.5..=y + tall * 0.5)
    };
    let tempo = tempo.with_max_x(tempo.max.x - MARGIN);
    self::tempo(ui, line(tempo, number::HEIGHT), acts);
    step(ui, line(grid, SELECT_HEIGHT), acts);
}

fn tempo(ui: &mut Ui, rect: Rect, acts: &mut Acts<'_, '_>) {
    let (view, grid) = (acts.view, acts.view.timeline.grid);
    let default = Grid::default().tempo;
    let range = ControlRange {
        min: TEMPOS.0,
        max: TEMPOS.1,
        step: 0.1,
    };
    let spec = plain(
        "Tempo, in beats a minute",
        (grid.tempo, false),
        default,
        range,
    );
    let (theme, lock, open) = (view.theme, view.lock_cursor, acts.open());
    let action = number::scrub(ui, rect, "tempo", &spec, theme, open, lock, 1.0);
    let mut to = match action {
        Some(NumberAction::Set(to)) => Some(to),
        Some(NumberAction::ResetAll) => Some(default),
        Some(NumberAction::Cancel(_)) => {
            acts.out.effects.cancel_timeline = Some(view.node);
            None
        }
        Some(NumberAction::OpenRange) => {
            acts.desk.rows.beat = Some(Open::Tempo);
            None
        }
        _ => None,
    };
    if acts.desk.rows.beat == Some(Open::Tempo) {
        let shown = number::default_menu(ui, rect.left_bottom(), theme);
        if shown.inner || shown.clicked_away {
            acts.desk.rows.beat = None;
        }
        to = shown.inner.then_some(default).or(to);
    }
    if let Some(tempo) = to.filter(|to| *to != grid.tempo) {
        let changes = vec![Change::Grid(Grid { tempo, ..grid })];
        let mut edit = Edit::live("Change tempo", changes);
        // One that was typed is done with.
        edit.live = !number::typed_this_pass(ui.ctx());
        acts.edit(edit);
    }
}

fn step(ui: &mut Ui, rect: Rect, acts: &mut Acts<'_, '_>) {
    let (theme, grid) = (acts.view.theme, acts.view.timeline.grid);
    let open = acts.desk.rows.beat == Some(Open::Grid);
    let select = Select {
        value: grid.step.label(),
        keep: Keep::Start,
        state: if open {
            SelectState::Open
        } else {
            SelectState::Idle
        },
        fill: None,
    };
    let button = node_widget::select_box(ui, rect, "choose grid", &select, theme, 1.0);
    if button.clicked() && acts.open() {
        acts.desk.rows.beat = (!open).then_some(Open::Grid);
    }
    let button = button.on_hover_text("What hits and notes are put down on");
    if acts.desk.rows.beat != Some(Open::Grid) {
        return;
    }
    let steps = Step::ALL.map(|step| (step.label(), step.label()));
    let at = pos2(rect.min.x, rect.max.y);
    let picked = node_widget::select_popup(ui, at, rect.width(), select.value, &steps, None, theme);
    if picked.dismissed && !button.clicked() {
        acts.desk.rows.beat = None;
    }
    let chosen = picked.chosen.as_deref();
    let chosen = Step::ALL
        .into_iter()
        .find(|step| Some(step.label()) == chosen);
    if let Some(step) = chosen {
        acts.desk.rows.beat = None;
        acts.edit(Edit::new(
            "Change grid",
            vec![Change::Grid(Grid { step, ..grid })],
        ));
    }
}
