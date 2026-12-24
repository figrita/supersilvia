// SPDX-License-Identifier: AGPL-3.0-or-later

//! `J`, `K` and `L`: the playhead back, held, and on, faster with each press.
//!
//! **The transport has no speed** ([`crate::transport`]), so only on at once is playing. At any
//! other rate the playhead is asked to be somewhere new each pass, by the time that has gone, as
//! a hand on the ruler asks: silent, and the pictures keep up as they do under a hand. Anything
//! else that moves it ends that.

use super::acts::Acts;
use super::{Desk, Drawn, View};
use crate::timeline::Frames;
use crate::transport::Command;
use crate::ui::timeline::VoiceAsk;
use eframe::egui::{DragAndDrop, Ui};

/// The rates there are, in order: a press of `L` is one up from where it is, and of `J` one down.
const RATES: [i32; 8] = [-8, -4, -2, -1, 1, 2, 4, 8];

/// How long what was asked of the transport stands for what it does, in seconds.
const HEARD: f64 = 0.4;

/// The playhead on its way at a rate that is not the transport's own.
#[derive(Debug, Clone)]
pub(super) struct Shuttle {
    /// Times as fast as it plays, back below nothing. At nothing it has been stopped, and is only
    /// here until the playhead is known to be where it left it.
    rate: i32,
    /// The frame it is on, with its part of one.
    at: f64,
    /// When that was.
    since: Now,
    /// Where the playhead has been asked to be and may not be yet, in seconds, oldest first.
    asked: Vec<f64>,
    /// It has been seen where it was asked to be.
    found: bool,
}

/// The pass being drawn: the time in seconds, and which frame of the window it is.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Now {
    time: f64,
    frame: u64,
}

/// What the transport was last asked to do, until it is known to.
#[derive(Debug, Clone, Copy)]
pub(super) struct Told {
    playing: bool,
    until: f64,
}

/// The rate one press on from `rate`, up or down. From rest that is once, either way.
fn next(rate: i32, up: bool) -> i32 {
    let last = RATES.len() - 1;
    let to = match RATES.iter().position(|r| *r == rate) {
        Some(at) if up => (at + 1).min(last),
        Some(at) => at.saturating_sub(1),
        None if up => 4,
        None => 3,
    };
    RATES[to]
}

impl Desk {
    /// How fast the playhead goes: once where it plays, and nothing where it stands.
    pub(super) fn rate(&self, view: &View<'_>) -> i32 {
        if let Some(shuttle) = &self.rows.shuttle {
            return shuttle.rate;
        }
        let told = self
            .rows
            .told
            .filter(|told| self.rows.now.time < told.until);
        i32::from(told.map_or(view.head.playing, |told| told.playing))
    }

    /// Whether something in the hand would be moved from under it.
    fn drags(&self, ui: &Ui) -> bool {
        let hand = self.rows.hand.as_ref().is_some_and(|hand| hand.moved);
        hand || self.viewer.holds() || DragAndDrop::has_any_payload(ui.ctx())
    }
}

/// Take the playhead on by the time since the last pass.
pub(super) fn go(ui: &Ui, desk: &mut Desk, view: &View<'_>, out: &mut Drawn) {
    let now = Now {
        time: ui.input(|i| i.time),
        frame: ui.ctx().cumulative_frame_nr(),
    };
    desk.rows.now = now;
    let drags = desk.drags(ui);
    let Some(mut shuttle) = desk.rows.shuttle.take() else {
        return;
    };
    if let Some(i) = shuttle.asked.iter().position(|at| *at == view.head.at) {
        shuttle.found |= !view.head.playing;
        shuttle.asked.drain(..i);
    } else if shuttle.found {
        return;
    }
    // Played by another hand, or this tab was away.
    let other = shuttle.found && view.head.playing || now.frame > shuttle.since.frame + 1;
    let there = shuttle.asked.is_empty() || shuttle.found && shuttle.asked.len() == 1;
    let stopped = shuttle.rate == 0 && there;
    if other || drags || stopped || !view.open() {
        return;
    }
    let fps = view.timeline.fps;
    if shuttle.rate != 0 {
        let by = (now.time - shuttle.since.time) * fps.rate() * f64::from(shuttle.rate);
        let (at, goes) = view.timeline.wound(shuttle.at, by);
        shuttle.at = at;
        if !goes {
            shuttle.rate = 0;
        }
    }
    shuttle.since = now;
    let to = fps.seconds(shuttle.frame());
    if shuttle.asked.last() != Some(&to) {
        shuttle.asked.push(to);
        out.transport.push(Command::Seek(to));
    }
    desk.rows.shuttle = Some(shuttle);
    ui.ctx().request_repaint();
}

impl Shuttle {
    pub fn frame(&self) -> Frames {
        (self.at + 1e-6).floor() as Frames
    }

    pub fn at(&self) -> f64 {
        self.at
    }
}

impl Acts<'_, '_> {
    pub fn rate(&self) -> i32 {
        self.desk.rate(self.view)
    }

    /// `L`, or `J`: on, or back, and faster where it goes that way already.
    pub fn faster(&mut self, on: bool) {
        if !self.open() {
            return;
        }
        match next(self.rate(), on) {
            1 => self.play(),
            rate => self.wind(rate),
        }
    }

    /// Whether there is something to stop: a playhead that goes at whatever rate, or a voice being
    /// recorded, which waits for its input before the playhead goes.
    pub fn goes(&self) -> bool {
        self.rate() != 0 || self.view.voice.now.is_some()
    }

    /// Play where it stands, and stop where it goes.
    pub fn play_pause(&mut self) {
        if self.goes() {
            self.stop();
        } else {
            self.play();
        }
    }

    pub fn play(&mut self) {
        if self.open() {
            self.desk.rows.shuttle = None;
            self.tell(true);
        }
    }

    /// Hold the playhead where it is. A voice that is being recorded ends with it, and is kept.
    pub fn stop(&mut self) {
        if self.view.voice.now.is_some() {
            self.out.voice = Some(VoiceAsk::Stop);
        } else if self.open() {
            match &mut self.desk.rows.shuttle {
                Some(shuttle) => shuttle.rate = 0,
                None => self.tell(false),
            }
        }
    }

    fn wind(&mut self, rate: i32) {
        if let Some(shuttle) = &mut self.desk.rows.shuttle {
            shuttle.rate = rate;
            return;
        }
        let at = self.desk.rows.place(self.view);
        self.tell(false);
        self.desk.rows.shuttle = Some(Shuttle {
            rate,
            at,
            since: self.desk.rows.now,
            asked: Vec::new(),
            found: false,
        });
    }

    fn tell(&mut self, playing: bool) {
        let until = self.desk.rows.now.time + HEARD;
        self.desk.rows.told = Some(Told { playing, until });
        self.out.transport.push(if playing {
            Command::Play
        } else {
            Command::Pause
        });
    }
}
