// SPDX-License-Identifier: AGPL-3.0-or-later

//! Moving between workspaces, making one from another and deleting one: `Ctrl+Tab`, the
//! duplicate, the question in front of a delete.
//!
//! Switching is session state and never an edit, as everywhere else on the bar; the
//! duplicate and the delete are the edits here, one `Command` each, and showing the copy
//! afterwards is session state again.

use super::App;
use crate::command::{Command, CommandError};
use crate::graph::{NodeId, WorkspaceId};
use crate::mixer::Channel;
use crate::timeline::ClipId;
use crate::ui::ask::{Answer, Ask};
use crate::ui::project::node_count;
use eframe::egui;

/// `<name> copy`, or `<name> copy 2` and up where that is taken: a tab's name is how a
/// person says which one they mean, so two never share one.
pub fn copy_name(name: &str, taken: &std::collections::HashSet<&str>) -> String {
    let first = format!("{name} copy");
    if !taken.contains(first.as_str()) {
        return first;
    }
    // One more candidate than there are names taken, so one of them is free.
    (2..=taken.len() + 2)
        .map(|n| format!("{name} copy {n}"))
        .find(|candidate| !taken.contains(candidate.as_str()))
        .unwrap_or(first)
}

impl App {
    /// `Ctrl+Tab` and `Ctrl+Shift+Tab`: the next tab along the bar and the one before,
    /// wrapping at the ends, over the project tab and every open workspace in the order
    /// `Ctrl+1..9` counts them.
    ///
    /// `Ctrl` rather than the platform's command key on a Mac too, as every browser and editor
    /// binds it. Never while another of our windows has the keyboard; a text field does not
    /// take `Ctrl+Tab`, so the editor's own focus is the whole of the guard. The longer chord is
    /// consumed first, because `Ctrl+Tab` matches a press with `Shift` held as well.
    pub(super) fn switch_tabs_by_key(&mut self, ui: &egui::Ui) {
        if !ui.input(|i| i.viewport().focused.unwrap_or(true)) {
            return;
        }
        let (back, forth) = ui.input_mut(|i| {
            (
                i.consume_shortcut(&crate::ui::menu::keys::PREVIOUS_TAB),
                i.consume_shortcut(&crate::ui::menu::keys::NEXT_TAB),
            )
        });
        if back {
            self.step_tab(false);
        } else if forth {
            self.step_tab(true);
        }
    }

    /// Show the tab after the one showing, or before it, wrapping round.
    pub fn step_tab(&mut self, forward: bool) {
        let order = self.tab_bar().order();
        let at = order.iter().position(|t| *t == self.active()).unwrap_or(0);
        let n = order.len();
        let to = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        self.activate(order[to]);
    }

    /// Copy a workspace whole, beside it, as one undo step; then open the copy and show it,
    /// looking where the original was left.
    pub fn duplicate_workspace(&mut self, id: WorkspaceId) {
        match self.duplicated(id, |name| Command::DuplicateWorkspace { id, name }) {
            Ok(copy) => self.open_workspace(copy),
            Err(err) => log::debug!("duplicate refused: {err}"),
        }
    }

    /// Have a clip of a patch play a copy of its own, which has a tab beside the original's. The
    /// timeline stays in front.
    pub fn duplicate_patch(&mut self, timeline: NodeId, clip: ClipId) {
        let graph = self.doc.graph();
        let held = graph.get(timeline).and_then(|n| n.timeline());
        let output = held.and_then(|held| held.clip(clip)?.source.output());
        let Some(id) = output.and_then(|output| graph.patch_of(output)) else {
            return;
        };
        let copy = |name| Command::DuplicatePatch {
            timeline,
            clip,
            name,
        };
        match self.duplicated(id, copy) {
            Ok(copy) => {
                self.project.session_mut().open.insert(copy);
            }
            Err(err) => self.fail(format!("the patch was not duplicated: {err}")),
        }
    }

    /// Apply the command that copies this workspace under the name it is handed, and answer the
    /// copy, which is looked at where the original was left.
    fn duplicated(
        &mut self,
        id: WorkspaceId,
        copy: impl FnOnce(String) -> Command,
    ) -> Result<WorkspaceId, CommandError> {
        let graph = self.doc.graph();
        let name = {
            let taken = graph.workspaces().iter().map(|w| w.name.as_str()).collect();
            let of = graph.workspace(id).map(|w| w.name.as_str());
            copy_name(of.unwrap_or_default(), &taken)
        };
        self.apply(copy(name))?;
        // The command puts the copy straight after the original.
        let after = self.doc.graph().workspaces().iter();
        let mut after = after.skip_while(|w| w.id != id);
        let copy = after.nth(1).map(|w| w.id);
        let copy = copy.ok_or(CommandError::NoSuchWorkspace(id))?;
        self.stash_view();
        if let Some(view) = self.project.session().views.get(&id).copied() {
            self.project.session_mut().views.insert(copy, view);
        }
        Ok(copy)
    }

    /// Delete a workspace, or ask first where nodes go with it. An empty one, and one whose
    /// every node is on another workspace too, take nothing with them.
    pub(super) fn ask_to_delete(&mut self, id: WorkspaceId) {
        if self.doc.graph().nodes_only_on(id).is_empty() {
            self.delete_workspace(id);
        } else {
            self.deleting = Some(id);
        }
    }

    fn delete_workspace(&mut self, id: WorkspaceId) {
        let Some(name) = self.doc.graph().workspace(id).map(|w| w.name.clone()) else {
            return;
        };
        match self.apply(Command::RemoveWorkspace(id)) {
            Ok(()) => self.say(format!("Deleted {name}")),
            Err(err) => self.fail(format!("{name} was not deleted: {err}")),
        }
    }

    /// The question in front of a delete that takes nodes with it: how many, how many stay
    /// because they are on another workspace too, and which channel of the mix goes black.
    pub(super) fn deleting_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.deleting else {
            return;
        };
        let graph = self.doc.graph();
        let Some(name) = graph.workspace(id).map(|w| w.name.as_str()) else {
            self.deleting = None;
            return;
        };
        let going = graph.nodes_only_on(id);
        let staying = graph.on_workspace(id).count() - going.len();
        let live = self.live_line(&going);
        let answers = vec![
            Answer::beside("Cancel", false),
            Answer::main("Delete", true),
        ];
        let answered = Ask::new("delete-workspace", format!("Delete {name}?"), answers)
            .dismissed(false)
            .show(ctx, |ui| {
                ui.label(going_line(going.len(), staying));
                if let Some(live) = live {
                    ui.label(live);
                }
                ui.label("Undo brings it back.");
            });
        if let Some(delete) = answered {
            self.deleting = None;
            if delete {
                self.delete_workspace(id);
            }
        }
    }

    /// What these nodes are showing in the mix, or `None` where it is nothing.
    fn live_line(&self, nodes: &[NodeId]) -> Option<String> {
        let mixer = self.project.mixer();
        let on = |channel| mixer.on(channel).is_some_and(|node| nodes.contains(&node));
        let channels = match (on(Channel::A), on(Channel::B)) {
            (true, true) => "channels A and B",
            (true, false) => "channel A",
            (false, true) => "channel B",
            (false, false) => return None,
        };
        Some(format!("It is on {channels} of the Main Mixer."))
    }
}

/// `12 nodes go with it. 3 more are on another workspace too, and stay there.`
fn going_line(going: usize, staying: usize) -> String {
    let goes = if going == 1 { "goes" } else { "go" };
    let stays = match staying {
        0 => String::new(),
        1 => " 1 more is on another workspace too, and stays there.".to_owned(),
        n => format!(" {n} more are on other workspaces too, and stay there."),
    };
    format!("{} {goes} with it.{stays}", node_count(going))
}

#[cfg(test)]
mod tests {
    use super::{copy_name, going_line};

    #[test]
    fn what_goes_with_a_workspace_is_said_in_plain_words() {
        assert_eq!(going_line(1, 0), "1 node goes with it.");
        assert_eq!(
            going_line(12, 1),
            "12 nodes go with it. 1 more is on another workspace too, and stays there."
        );
    }

    #[test]
    fn a_copy_counts_up_past_the_names_taken() {
        let taken = ["Tunnel", "Tunnel copy", "Tunnel copy 2"]
            .into_iter()
            .collect();
        assert_eq!(copy_name("Tunnel", &taken), "Tunnel copy 3");
        assert_eq!(copy_name("Feedback", &taken), "Feedback copy");
    }
}
