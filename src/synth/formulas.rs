// SPDX-License-Identifier: AGPL-3.0-or-later

//! The numbers of every formula a shader may still be running.
//!
//! An edit that changes a formula's code links a new shader, and the old one draws until it is
//! ready. The graph holds only the new formula by then, whose numbers are not the old one's: the
//! third number of `sin(x * 3 + a) * 2` is not the third of `cos(x * 3) * 2`. So the last few
//! programs of each node stay here, by their print, and each shader reads its own.

use std::collections::HashMap;
use std::sync::Arc;

use crate::formula::Program;
use crate::graph::{Graph, NodeId};

/// Programs kept a node: more than one pause in typing can be linking at once.
const KEPT: usize = 8;

#[derive(Debug, Default)]
pub(super) struct Formulas {
    /// Newest first.
    programs: HashMap<NodeId, Vec<Arc<Program>>>,
}

impl Formulas {
    /// Take what `graph`'s formulas run, and let go of a node it no longer has.
    pub fn take(&mut self, graph: &Graph) {
        self.programs.retain(|id, _| graph.get(*id).is_some());
        for (id, node) in graph.iter() {
            let Some(program) = node.formula().map(crate::formula::Formula::program) else {
                continue;
            };
            let kept = self.programs.entry(id).or_default();
            kept.retain(|p| p.code() != program.code());
            kept.insert(0, Arc::clone(program));
            kept.truncate(KEPT);
        }
    }

    pub fn number(&self, node: NodeId, code: u64, index: usize) -> Option<f64> {
        self.programs
            .get(&node)?
            .iter()
            .find(|p| p.code() == code)?
            .constants()
            .get(index)
            .copied()
    }
}
