// SPDX-License-Identifier: AGPL-3.0-or-later

//! The show's half of remote control: what it does when a show controller asks (`osc::remote`),
//! where its project has *remote* on.
//!
//! Each is something the Main Mixer does, and is no edit: nothing here opens a file, changes the
//! patch or saves. **A restart is asked of the keeper** from the listener's own thread, so it works
//! while the projector is off and the window is not drawn.

use super::App;
use crate::graph::NodeId;
use crate::kiosk::Pulse;
use crate::mixer::{BALANCE, Channel};
use crate::osc::Asked;
use std::time::{Duration, Instant};

/// How long a show runs before a restart is taken: the most often a flood of them can have one.
const SETTLED: Duration = Duration::from_secs(10);

/// How long the picture on the screen waits for a workspace that has none to show.
const CUE: Duration = Duration::from_secs(5);

/// The most lines the log is given in [`SPELL`].
const LINES: u32 = 10;
const SPELL: Duration = Duration::from_secs(60);

/// The most of a name that is written in the log, in characters.
const NAME: usize = 64;

pub(super) struct Remote {
    heard: crate::osc::Remote,
    /// The Output to put on the mix once it has a picture, and when it was asked for.
    cue: Option<(NodeId, Instant)>,
    log: Lines,
}

impl Remote {
    pub fn new(pulse: &Pulse) -> Self {
        let (pulse, began) = (pulse.clone(), Instant::now());
        Self {
            heard: crate::osc::remote(move || {
                restart(&pulse, began.elapsed());
            }),
            cue: None,
            log: Lines::default(),
        }
    }
}

/// Ask the keeper to start the show afresh, where it has `run` for long enough.
fn restart(pulse: &Pulse, run: Duration) {
    if run >= SETTLED {
        pulse.restart();
    }
}

/// A log a stranger can write in, kept to so many lines a minute.
#[derive(Default)]
struct Lines {
    since: Option<Instant>,
    said: u32,
}

impl Lines {
    /// Whether one more line may be written.
    fn more(&mut self, now: Instant) -> bool {
        if self.since.is_none_or(|since| now - since >= SPELL) {
            (self.since, self.said) = (Some(now), 0);
        }
        self.said += 1;
        self.said <= LINES
    }
}

impl App {
    /// Do what has been asked since the last frame.
    pub(super) fn obey_remote(&mut self) {
        let Some(mut remote) = self.kiosk.as_mut().and_then(|k| k.remote.take()) else {
            return;
        };
        self.obey(remote.heard.take(), &mut remote);
        self.cut_to_cue(&mut remote.cue);
        if let Some(kiosk) = &mut self.kiosk {
            kiosk.remote = Some(remote);
        }
    }

    fn obey(&mut self, asked: Asked, remote: &mut Remote) {
        let now = Instant::now();
        let mut say = |line: String| {
            if remote.log.more(now) {
                log::info!("remote: {line}");
            }
        };
        let on_off = |on| if on { "on" } else { "off" };
        if let Some(on) = asked.blackout
            && on != self.mixer().blackout
        {
            self.set_blackout(on);
            say(format!("blackout {}", on_off(on)));
        }
        if let Some(on) = asked.freeze
            && on != self.mixer().freeze
        {
            self.set_freeze(on);
            say(format!("freeze {}", on_off(on)));
        }
        if let Some(name) = asked.workspace {
            let shown: String = name.chars().take(NAME).collect();
            let graph = self.doc.graph();
            let found = graph.workspaces().iter().find(|w| w.name == name);
            match found.map(|w| (w.id, graph.shown_output(w.id))) {
                None => say(format!("there is no workspace {shown:?}")),
                Some((_, None)) => say(format!("the workspace {shown:?} has no Output")),
                Some((id, Some(output))) => {
                    // Awake from here on, so an Output on a closed workspace gets a picture.
                    self.project.session_mut().open.insert(id);
                    remote.cue = Some((output, now));
                    say(format!("the workspace {shown:?}"));
                }
            }
        }
    }

    /// Put the Output that was asked for on the mix, alone, once it has a picture: until then the
    /// one on the screen stays.
    fn cut_to_cue(&mut self, cue: &mut Option<(NodeId, Instant)>) {
        let Some((output, since)) = *cue else {
            return;
        };
        let drawn = || {
            let picture = self.link.published().picture(output, None);
            picture.is_some_and(|p| p.drawn_tick.is_some())
        };
        if !self.has_gpu || drawn() || since.elapsed() >= CUE {
            self.show_on(Channel::A, output);
            self.set_balance(BALANCE.min);
            *cue = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LINES, Lines, Pulse, SETTLED, SPELL, restart};
    use std::time::{Duration, Instant};

    /// A flood of them begins as the show does, and has one restart when it has settled.
    #[test]
    fn a_restart_is_taken_from_a_show_that_has_settled() {
        let pulse = Pulse::default();
        restart(&pulse, Duration::ZERO);
        restart(&pulse, SETTLED / 2);
        assert!(!pulse.restart_asked());
        restart(&pulse, SETTLED);
        assert!(pulse.restart_asked());
    }

    #[test]
    fn a_flood_writes_a_few_lines_a_minute() {
        let start = Instant::now();
        let mut log = Lines::default();
        let written = |log: &mut Lines, at| (0..1000).filter(|_| log.more(at)).count();
        assert_eq!(written(&mut log, start), LINES as usize);
        assert_eq!(written(&mut log, start + SPELL / 2), 0);
        assert_eq!(written(&mut log, start + SPELL), LINES as usize);
    }
}
