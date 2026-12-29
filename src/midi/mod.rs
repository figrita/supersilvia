// SPDX-License-Identifier: AGPL-3.0-or-later

//! MIDI in: a device thread, and the three bytes it hands the frame.
//!
//! **Nothing here ever waits on a device**, which is the same rule the audio thread and every
//! `tick` keep. A reader thread — one blocking on the ALSA sequencer on Linux, CoreMIDI's own
//! on macOS — posts each message into a queue; the **synth** owns the receiving end and
//! empties it at the top of every tick, so a knob moves the world whether or not the editor
//! is painting. [`Midi`] itself is what is left over for the frame thread: which ports exist,
//! and wiring one in. Both are [`crate::platform::midi`]'s, and what is here is the
//! vocabulary they speak.
//!
//! **A queue, not a triple buffer.** The audio analysis hands over its newest reading and
//! drops the rest, because a reading that is one frame stale is a reading. A MIDI message is
//! an event: a note-off dropped is a gate that never closes, so every message is kept and
//! delivered in order.
//!
//! What a message *means* is not here. This module names the wire and nothing else: the map
//! from a message to a control lives in [`crate::project`], applying one is
//! [`crate::synth`], and learning one is `app/midi.rs`.

mod bind;
pub use crate::platform::midi::Midi;
pub use bind::{Binding, Bindings, Saved, SavedTarget, Target, Trigger};
use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

/// What the reader hands the synth: a message from a device, or word that a device went.
///
/// **A device that goes away lets go of what it held.** A note held on a controller that is
/// then unplugged would otherwise keep its action input held for the rest of the run, since
/// the note-off it owes can never arrive. So every message says which device sent it, and
/// the backend says when one is gone: the ALSA sequencer's own announcement on Linux, a
/// source no longer offered on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    /// With when it came, where that is known: a note is heard that long after the one before
    /// it, however the frames fell.
    Message(Device, Message, Option<Instant>),
    /// A bend wheel moved: -8192 to 8191, and 0 in the middle. **Not a [`Message`]**, since no
    /// control can be bound to one: it goes to the notes and is not in the monitor.
    Bend(Hand, i16),
    Gone(Device),
}

/// Which device a message came from, in the backend's own numbering and opaque past it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Device(pub u64);

impl Device {
    /// The editor's own seam into the queue — a test, an agent — which never goes away.
    pub const EDITOR: Self = Self(u64::MAX);
}

/// One MIDI message, already parsed into the two kinds this reads.
///
/// Everything else on the wire — aftertouch, clock, sysex — is dropped at the reader, but for a
/// bend wheel, which is a [`Wire::Bend`]. Each is a real thing a controller sends and none of them has an address in this
/// editor yet; a message with nowhere to go is noise in a monitor, so it is not carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Message {
    /// The MIDI channel, 0 to 15. Part of a binding's address: two controllers on different
    /// channels do not collide, which is the whole reason it is here.
    pub channel: u8,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A continuous controller: which one, and its 0–127 value.
    Control { cc: u8, value: u8 },
    /// A note going down or coming up. A note-on at velocity zero is a note-off, which is
    /// what half the hardware in the world sends, so it arrives here already turned into one.
    /// How hard it was struck is 1 to 127, and 0 as it comes up.
    Note { note: u8, on: bool, velocity: u8 },
}

impl Message {
    /// The address half of this message: what a binding is keyed by.
    pub fn trigger(self) -> Trigger {
        match self.kind {
            Kind::Control { cc, .. } => Trigger::Control {
                channel: self.channel,
                cc,
            },
            Kind::Note { note, .. } => Trigger::Note {
                channel: self.channel,
                note,
            },
        }
    }
}

/// One key of one keyboard: the device, the channel and the note's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub device: Device,
    pub channel: u8,
    pub note: u8,
}

/// One channel of one device: what a pedal and a bend wheel are of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hand {
    pub device: Device,
    pub channel: u8,
}

impl Key {
    pub fn hand(self) -> Hand {
        Hand {
            device: self.device,
            channel: self.channel,
        }
    }
}

/// What a key or a pedal did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Did {
    /// How hard it was struck is 1 to 127.
    Down { key: Key, velocity: u8 },
    /// `stays` where the sustain pedal was down, so its note goes on until [`Did::Lifted`].
    Up { key: Key, stays: bool },
    /// The sustain pedal came up.
    Lifted(Hand),
}

#[derive(Debug, Clone, Copy)]
pub struct Moved {
    pub did: Did,
    pub at: Option<Instant>,
}

/// The sustain pedal's controller, down from 64 up.
const SUSTAIN: u8 = 64;

/// The controller that says every key of its channel is up.
const ALL_NOTES_OFF: u8 = 123;

/// How far a bend wheel goes each way, in semitones.
const BEND: f64 = 2.0;

/// The keyboards as a tick finds them.
#[derive(Debug, Default)]
pub struct Keys {
    /// What happened since the tick before, in order.
    pub moved: Vec<Moved>,
    down: HashSet<Key>,
    pedals: HashSet<Hand>,
    /// Those that are not in the middle.
    bends: BTreeMap<Hand, i16>,
}

impl Keys {
    /// Take what `device` said. A key or a pedal that goes down is not heard while it is `quiet`.
    pub(crate) fn take(
        &mut self,
        device: Device,
        message: Message,
        at: Option<Instant>,
        quiet: bool,
    ) {
        let channel = message.channel;
        let hand = Hand { device, channel };
        match message.kind {
            Kind::Note { note, on, velocity } => {
                let key = Key {
                    device,
                    channel,
                    note,
                };
                if !on {
                    self.down.remove(&key);
                    let stays = self.pedals.contains(&hand);
                    self.did(Did::Up { key, stays }, at);
                } else if !quiet {
                    self.down.insert(key);
                    self.did(Did::Down { key, velocity }, at);
                }
            }
            Kind::Control { cc: SUSTAIN, value } => {
                if value < 64 {
                    self.lift(hand, at);
                } else if !quiet {
                    self.pedals.insert(hand);
                }
            }
            Kind::Control {
                cc: ALL_NOTES_OFF, ..
            } => {
                let of_hand = self.down.iter().filter(|key| key.hand() == hand);
                let mut up: Vec<Key> = of_hand.copied().collect();
                up.sort_unstable_by_key(|key| key.note);
                for key in up {
                    self.down.remove(&key);
                    self.did(Did::Up { key, stays: false }, at);
                }
                self.lift(hand, at);
            }
            Kind::Control { .. } => {}
        }
    }

    fn lift(&mut self, hand: Hand, at: Option<Instant>) {
        if self.pedals.remove(&hand) {
            self.did(Did::Lifted(hand), at);
        }
    }

    fn did(&mut self, did: Did, at: Option<Instant>) {
        self.moved.push(Moved { did, at });
    }

    /// A bend wheel is at `value` now.
    pub(crate) fn turn(&mut self, hand: Hand, value: i16) {
        if value == 0 {
            self.bends.remove(&hand);
        } else {
            self.bends.insert(hand, value);
        }
    }

    /// Nothing of `device` is down any more.
    pub(crate) fn gone(&mut self, device: Device) {
        self.down.retain(|key| key.device != device);
        self.pedals.retain(|hand| hand.device != device);
        self.bends.retain(|hand, _| hand.device != device);
    }

    /// Every key and pedal is let go of. A wheel stays where it is.
    pub(crate) fn release_all(&mut self) {
        self.down.clear();
        self.pedals.clear();
    }

    /// Whether a key or its pedal is down now. **What holds a note lets go of one that is not**, so
    /// a device that went away, Release all and the keys that came up while nobody listened are one
    /// case.
    pub fn holds(&self, key: Key) -> bool {
        self.down.contains(&key) || self.pedals.contains(&key.hand())
    }

    /// How far the wheels that `ours` picks bend, in semitones: together, and no further than one
    /// goes.
    pub fn bend(&self, ours: impl Fn(Hand) -> bool) -> f64 {
        let share = |value: i16| {
            let end = if value < 0 { 8192.0 } else { 8191.0 };
            f64::from(value) / end
        };
        let bends = self.bends.iter().filter(|(hand, _)| ours(**hand));
        let sum: f64 = bends.map(|(_, value)| share(*value)).sum();
        sum.clamp(-1.0, 1.0) * BEND
    }
}

/// One MIDI source the machine is offering, as a person is shown it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// What to show a person: the device's name and the port's, where they differ.
    pub name: String,
    /// Already wired into this editor's own port.
    pub connected: bool,
}
