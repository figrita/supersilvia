// SPDX-License-Identifier: AGPL-3.0-or-later

//! The on-air interlock: what Quit, Restart, Open and New stop, said before they stop it.
//!
//! **Unsaved edits are not the only thing a Quit loses.** A picture window on the projector,
//! the mix going out over NDI, Syphon or Spout, and a render halfway through all end on Quit,
//! and Open and New put another mix in its place. So the one confirm stands in front of those
//! too: with no unsaved edits it asks only whether to stop the show, and with them it says so
//! under the edits it names. Escape on a picture window is not guarded: it is the key for
//! closing one.
//!
//! A render is canceled rather than abandoned: going on asks the synth to stop it, and what
//! was asked for happens once the render has ended, so the frames written stay whole.

use super::{App, Pending};

/// What is going out of the app right now, which a Quit, an Open or a New would stop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnAir {
    /// The mix has a window of its own.
    pub mix_window: bool,
    /// How many other pictures have windows of their own.
    pub windows: usize,
    /// The mix is sent over NDI.
    pub ndi: bool,
    /// The mix is published over Syphon or Spout.
    pub syphon: bool,
    /// A render is running: frames written, and how many there will be.
    pub render: Option<(u32, u32)>,
    /// What is being copied into the project or out of it. Only a Quit stops that.
    pub copying: Option<String>,
}

impl OnAir {
    /// Nothing is going out, so there is nothing to ask about.
    pub fn is_quiet(&self) -> bool {
        !self.showing() && self.render.is_none() && self.copying.is_none()
    }

    /// The show is going out: a picture window, NDI, Syphon or Spout.
    fn showing(&self) -> bool {
        self.mix_window || self.windows > 0 || self.ndi || self.syphon
    }

    /// One sentence per thing going out, as the question says them.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.mix_window {
            lines.push("The mix is on a screen.".to_string());
        }
        match self.windows {
            0 => {}
            1 => lines.push("A picture is in a window of its own.".to_string()),
            n => lines.push(format!("{n} pictures are in windows of their own.")),
        }
        let name = crate::platform::syphon::NAME;
        match (self.ndi, self.syphon) {
            (true, true) => lines.push(format!("The mix is sent over NDI and {name}.")),
            (true, false) => lines.push("The mix is sent over NDI.".to_string()),
            (false, true) => lines.push(format!("The mix is published over {name}.")),
            (false, false) => {}
        }
        if let Some((written, frames)) = self.render {
            lines.push(format!("A render is running (frame {written} / {frames})."));
        }
        lines.extend(self.copying.clone());
        lines
    }

    /// What going on ends, each as `stop the show` and as `stops the show`.
    fn ends(&self) -> Vec<(&'static str, Option<&'static str>)> {
        let show = ("stop the show", Some("stops the show"));
        let render = ("cancel the render", Some("cancels the render"));
        [
            self.showing().then_some(show),
            self.render.is_some().then_some(render),
            (self.copying.is_some()).then_some(("stop the copying", None)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The question, where there are no unsaved edits: `Stop the show?`, `Quit and cancel
    /// the render?`.
    pub(super) fn question(&self, pending: &Pending) -> String {
        let ends: Vec<&str> = self.ends().iter().map(|(ask, _)| *ask).collect();
        let ends = listed(&ends);
        if ends.is_empty() {
            // It has all ended since the question was put.
            format!("{}?", pending.verb())
        } else if self.showing() {
            format!("{}?", super::capitalized(&ends))
        } else {
            format!("{} and {ends}?", pending.verb())
        }
    }

    /// What going on also does, where there are unsaved edits too: `Quitting stops the show.`
    /// What becomes of a copy depends on the answer, so it is not said here.
    pub(super) fn going_on(&self, pending: &Pending) -> Option<String> {
        let ends = self.ends();
        let ends = ends.iter().filter_map(|(_, says)| *says);
        let ends: Vec<&str> = ends.collect();
        (!ends.is_empty())
            .then(|| format!("{} {}.", super::capitalized(pending.doing()), listed(&ends)))
    }
}

/// `a`, `a and b`, `a, b and c`.
fn listed(all: &[&str]) -> String {
    match all {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

impl App {
    /// What a Quit would stop. See [`OnAir`].
    pub fn on_air(&self) -> OnAir {
        let open = self.wall.open();
        let mix_window = open.iter().any(|p| p.picture == crate::ui::PopOut::Mix);
        OnAir {
            mix_window,
            windows: open.len() - usize::from(mix_window),
            ndi: self.sending.mix.ndi,
            syphon: self.sending.mix.syphon,
            render: self.rendering().then(|| {
                self.render_progress()
                    .map_or((0, 0), |p| (p.written, p.frames))
            }),
            copying: self.imports.doing(),
        }
    }

    /// What of that this would stop: what is being copied goes on into the project it is for while
    /// another is open.
    pub(super) fn stopped_by(&self, pending: &Pending) -> OnAir {
        let mut air = self.on_air();
        air.copying = air.copying.filter(|_| pending.stops());
        air
    }

    /// Whether this has to ask first: unsaved edits, or the show going
    /// out. An installation never asks.
    pub(super) fn must_ask(&self, pending: &Pending) -> bool {
        !self.is_kiosk() && (self.unsaved_before(pending) || !self.stopped_by(pending).is_quiet())
    }

    /// Whether there is something to save first: edits, and for a try a project with no folder yet.
    pub(super) fn unsaved_before(&self, pending: &Pending) -> bool {
        let scratch = self.home == super::Home::Scratch;
        self.dirty() || scratch && matches!(pending, Pending::TryIt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_going_out_asks_nothing() {
        assert!(OnAir::default().is_quiet());
        assert!(OnAir::default().lines().is_empty());
        assert_eq!(OnAir::default().going_on(&Pending::Quit), None);
    }

    #[test]
    fn the_show_and_a_render_are_said_in_plain_words() {
        let air = OnAir {
            mix_window: true,
            windows: 2,
            ndi: true,
            syphon: false,
            render: Some((120, 300)),
            copying: None,
        };
        assert!(!air.is_quiet());
        assert_eq!(
            air.lines(),
            [
                "The mix is on a screen.",
                "2 pictures are in windows of their own.",
                "The mix is sent over NDI.",
                "A render is running (frame 120 / 300).",
            ]
        );
        assert_eq!(
            air.question(&Pending::Quit),
            "Stop the show and cancel the render?"
        );
    }

    /// Copying is said and asked about, and what is under unsaved edits leaves what becomes of it to
    /// the answers.
    #[test]
    fn a_copy_going_on_is_asked_about() {
        let mut air = OnAir {
            copying: Some("clip.mov is being imported.".to_owned()),
            ..OnAir::default()
        };
        assert_eq!(air.lines(), ["clip.mov is being imported."]);
        assert_eq!(air.question(&Pending::Quit), "Quit and stop the copying?");
        assert_eq!(air.going_on(&Pending::Quit), None);
        air.mix_window = true;
        air.render = Some((1, 2));
        assert_eq!(
            air.question(&Pending::Quit),
            "Stop the show, cancel the render and stop the copying?"
        );
        // It may have ended by the time the question is read.
        assert_eq!(OnAir::default().question(&Pending::Quit), "Quit?");
    }

    #[test]
    fn a_render_alone_asks_to_cancel_it() {
        let air = OnAir {
            render: Some((120, 300)),
            ..OnAir::default()
        };
        assert_eq!(air.question(&Pending::Quit), "Quit and cancel the render?");
        assert_eq!(
            air.question(&Pending::NewDialog),
            "Start a new project and cancel the render?"
        );
        assert_eq!(
            air.going_on(&Pending::Quit).as_deref(),
            Some("Quitting cancels the render.")
        );
    }
}
