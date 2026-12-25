// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a project somebody else made may use of this computer: nothing, until a person says so.
//!
//! **A project opens with its devices off** — every camera, microphone and screen capture, and
//! everything taken or sent over NDI, Syphon and Spout — unless its folder is one
//! [`Preferences::devices_allowed`](crate::preferences::Preferences::devices_allowed) lists,
//! which is every one made or saved here and every one whose devices were turned on here. The
//! list is this computer's own: nothing about it is in a project. One strip under the menu bar
//! names what is off and has the one button, *Turn on*, and the rest of the project runs.
//!
//! **What comes into a project is held the same way**, whoever's that is: the nodes of an
//! imported workspace, and those pasted from a project whose own devices are not allowed. What
//! runs already goes on. A device a hand adds, or a send a hand switches on, is on at once.
//!
//! **There is one gate, here.** What is off is kept from three things and nothing else asks: the
//! nodes the synth ticks ([`SynthLink::live`](super::link::SynthLink::live)), where a device is
//! opened on a node's first tick; the Main Input's source as it is handed over
//! ([`App::push_inputs`]); and what the publisher is told to send ([`App::sent_of`]). A render
//! draws from the same three.

use super::App;
use crate::command::Command;
use crate::graph::{Graph, Node, NodeId};
use crate::nodes::device::{self, Device};
use crate::nodes::output::Sent;
use std::collections::BTreeSet;
use std::path::Path;

/// What each node asks for, and of which.
pub type Asked = BTreeSet<(NodeId, Device)>;

/// What the project on screen brought and nobody has turned on.
///
/// Kept while a node is out of the graph or asks for nothing, so an undo that brings it back
/// finds it off: see [`App::devices_off`].
#[derive(Debug, Default)]
pub(super) struct Devices {
    nodes: Asked,
    /// The source the Main Input came with.
    main_input: bool,
}

/// Everything the nodes of `graph` ask for.
fn asked(graph: &Graph) -> Asked {
    graph
        .iter()
        .flat_map(|(id, node)| device::asked(node).map(move |device| (id, device)))
        .collect()
}

impl App {
    /// The nodes' devices that are off, of those they ask for now.
    pub fn devices_off(&self) -> Asked {
        if self.devices.nodes.is_empty() {
            return Asked::new();
        }
        let asked = asked(self.doc.graph());
        self.devices.nodes.intersection(&asked).copied().collect()
    }

    /// Whether the Main Input's source is off.
    pub fn main_input_off(&self) -> bool {
        self.devices.main_input
    }

    /// What the strip names: every device that is off, once each. Empty where there is no strip.
    pub fn devices_waiting(&self) -> BTreeSet<Device> {
        let nodes = self.devices_off().into_iter().map(|(_, device)| device);
        let source = self.project.main_input().video.taken().map(|(d, _)| d);
        nodes
            .chain(source.filter(|_| self.devices.main_input))
            .collect()
    }

    /// The strip's *Turn on*: everything that was off is on, and this project does not ask again
    /// on this computer.
    pub fn turn_on_devices(&mut self) {
        self.devices = Devices::default();
        self.allow_devices();
    }

    /// This project is one of this computer's own.
    pub(super) fn allow_devices(&mut self) {
        self.prefs.set_devices_allowed(self.project.root(), true);
    }

    /// A project was saved. One saved with devices still off has not been answered, and asks
    /// the next time it opens.
    pub(super) fn saved_with_devices(&mut self) {
        if self.devices_waiting().is_empty() {
            self.allow_devices();
        }
    }

    fn devices_allowed(&self, root: &Path) -> bool {
        self.prefs.get().devices_allowed_in(root)
    }

    /// Another project is on screen.
    pub(super) fn devices_of_project(&mut self) {
        self.devices = if self.devices_allowed(self.project.root()) {
            Devices::default()
        } else {
            Devices {
                nodes: asked(self.doc.graph()),
                main_input: self.project.main_input().video.taken().is_some(),
            }
        };
    }

    /// Whether what `cmd` plants came from somewhere else, or is a copy of what is off here.
    fn plants_from_outside(&self, cmd: &Command) -> bool {
        match cmd {
            Command::ImportWorkspace { .. } | Command::AddExample { .. } => true,
            Command::Paste { clip, .. } => match &clip.from {
                Some(root) if !self.project.is_at(root) => !self.devices_allowed(root),
                _ => !self.devices_off().is_empty(),
            },
            Command::Duplicate { .. }
            | Command::DuplicateWorkspace { .. }
            | Command::DuplicatePatch { .. } => !self.devices_off().is_empty(),
            _ => false,
        }
    }

    /// What `cmd` is about to change, for [`Self::devices_after`]: what the nodes ask for before
    /// it, and whether what it plants is from outside. `None` where nothing is off and nothing
    /// will be.
    pub(super) fn devices_before(&self, cmd: &Command) -> Option<(Asked, bool)> {
        let outside = self.plants_from_outside(cmd);
        (outside || !self.devices.nodes.is_empty()).then(|| (asked(self.doc.graph()), outside))
    }

    /// A command was applied. What it made a node ask for is on where a hand did it, and off
    /// where it came from outside — and then this project is no longer one that opens unasked.
    pub(super) fn devices_after(&mut self, (before, outside): (Asked, bool)) {
        let mut new = asked(self.doc.graph());
        new.retain(|asked| !before.contains(asked));
        if new.is_empty() {
            return;
        }
        if outside {
            self.devices.nodes.append(&mut new);
            self.prefs.set_devices_allowed(self.project.root(), false);
        } else {
            self.devices.nodes.retain(|asked| !new.contains(asked));
        }
    }

    /// A hand chose what the Main Input shows: another source than the one that came is on.
    pub(super) fn chose_main_input(&mut self, was: &crate::maininput::VideoSource) {
        self.devices.main_input &= was.taken() == self.project.main_input().video.taken();
    }

    /// The Main Input as the synth is handed it: with no picture while its source is off.
    pub(super) fn main_input_let_in(&self) -> crate::maininput::MainInput {
        let mut input = self.project.main_input().clone();
        if self.devices.main_input {
            input.video = crate::maininput::VideoSource::None;
        }
        input
    }

    /// How an Output is sent out: as its options say, less what is off.
    pub(super) fn sent_of(&self, id: NodeId, node: &Node) -> Sent {
        use crate::nodes::output::Way;
        let off = |way: Way| self.devices.nodes.contains(&(id, way.device()));
        let sent = crate::nodes::output::sent_of(node);
        Sent {
            ndi: sent.ndi && !off(Way::Ndi),
            syphon: sent.syphon && !off(Way::Syphon),
            ..sent
        }
    }
}
