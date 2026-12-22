// SPDX-License-Identifier: AGPL-3.0-or-later

//! A formula as a node holds it: the text as typed, and the last of it that worked.
//!
//! Both are the document's. A mistake is not a reason to lose a picture, so the program that
//! runs is the last one that parsed, and it has to be saved, undone and copied along with the
//! text that did not; otherwise a workspace saved halfway through a line opens black.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Dialect, Fault, Program, parse};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Saved", into = "Saved")]
pub struct Formula {
    text: String,
    runs: Arc<Program>,
    fault: Option<Fault>,
    /// The text read, where nothing is wrong with it but the cables around its node.
    waiting: Option<Arc<Program>>,
}

/// The saved form: the text alone, with the one that runs beside it only where they differ.
/// It does not say which node it is for, so what is read is [`Formula::settle`]d by its owner.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Saved {
    Fine(String),
    Broken { text: String, runs: String },
}

impl From<Formula> for Saved {
    fn from(f: Formula) -> Self {
        if f.fault.is_none() {
            Self::Fine(f.text)
        } else {
            Self::Broken {
                runs: f.runs.source().to_string(),
                text: f.text,
            }
        }
    }
}

impl From<Saved> for Formula {
    fn from(saved: Saved) -> Self {
        let (text, runs) = match saved {
            Saved::Fine(text) => (text.clone(), text),
            Saved::Broken { text, runs } => (text, runs),
        };
        Self {
            text,
            runs: Arc::new(Program::nothing(runs)),
            fault: None,
            waiting: None,
        }
    }
}

impl Formula {
    pub fn new(text: &str, dialect: Dialect) -> Self {
        let mut formula = Self::from(Saved::Fine(text.to_string()));
        formula.settle(dialect);
        formula
    }

    /// Read again as the formula of a node of `dialect`: what a file says, checked. A formula
    /// that never worked runs as nothing at all, and one saved beside another that ran goes on
    /// waiting until the graph around it is whole ([`crate::graph::Graph::settle_formulas`]).
    pub fn settle(&mut self, dialect: Dialect) {
        let runs = self.runs.source().to_string();
        let refused = (runs != self.text).then_some("Waiting for its cables");
        self.runs = Arc::new(parse(&runs, dialect).unwrap_or_else(|_| Program::nothing(runs)));
        let text = std::mem::take(&mut self.text);
        self.write(text, dialect, refused);
    }

    /// Take `text` as typed. It runs from now on if it is a formula; the last that was goes on
    /// running if not, or if it asks where the pixel is and the node cannot be a field, for the
    /// reason `refused`.
    pub fn write(&mut self, text: String, dialect: Dialect, refused: Option<&str>) {
        self.waiting = None;
        self.fault = None;
        self.text = text;
        match parse(&self.text, dialect) {
            Ok(program) if program.reads_point() => {
                self.waiting = Some(Arc::new(program));
                self.retry(refused);
            }
            Ok(program) => self.runs = Arc::new(program),
            Err(fault) => self.fault = Some(fault),
        }
    }

    /// Run the text that was waiting, or say why it still is.
    pub fn retry(&mut self, refused: Option<&str>) {
        let Some(program) = self.waiting.take() else {
            return;
        };
        self.fault = refused.map(|why| Fault {
            says: why.to_string(),
            line: 1,
            start: 0,
            end: 0,
        });
        if refused.is_some() {
            self.waiting = Some(program);
        } else {
            self.runs = program;
        }
    }

    /// Whether the text is a formula that only the cables around its node keep from running.
    pub fn waits(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// What runs.
    pub fn program(&self) -> &Arc<Program> {
        &self.runs
    }

    /// What is wrong with the text, when it is not what runs.
    pub fn fault(&self) -> Option<&Fault> {
        self.fault.as_ref()
    }
}
