// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which audio input a capture opens, and what there is to choose from.
//!
//! Two backends, because one of them cannot do the thing that matters most here: hear what is
//! already going to the speakers. cpal opens the default input on every machine, and cannot
//! open a loopback on any of them. A **named source** — a microphone by name, or a monitor of
//! what is playing — goes through GStreamer, by whatever element and whatever names
//! [`crate::platform::audio`] says the machine has: PulseAudio's, which PipeWire answers, on
//! Linux. See that module for why it is not cpal there.
//!
//! cpal stays the default path for a microphone. It is the shorter route to the same samples,
//! it is what the audio thread was written against, and nothing about a microphone needs a
//! name.
//!
//! **A capture that is asked for one channel gets every channel the device has**, and picks. On
//! Linux cpal is never handed more than two, so there the default input goes through GStreamer too
//! where it has more ([`crate::platform::audio::default_channels`]).
//!
//! **The names in a saved file are PulseAudio's**, because that is what this was written
//! against: [`Device::Pulse`] and [`DEFAULT_MONITOR`] are the file's words for a named source
//! and for the loopback, and another machine's backend reads them as that.

use crate::nodes::Choices;
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

/// What the name of an output's monitor ends in.
const MONITOR: &str = ".monitor";

/// The PulseAudio name that resolves to the default output's monitor.
///
/// Resolved by the server when the stream connects rather than by us when the list is built,
/// which is what makes it follow the default output instead of pinning the one that happened
/// to be default when the panel was drawn.
pub const DEFAULT_MONITOR: &str = "@DEFAULT_MONITOR@";

/// The default input's word in a node's Device option.
pub const DEFAULT: &str = "default";

/// What a menu calls the default input and what this computer plays.
pub const DEFAULT_SAYS: &str = "Microphone or line in";
pub const SYSTEM_SAYS: &str = "System audio (what you hear)";

/// Where a [`super::Capture`]'s samples come from.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Device {
    /// The default input device, through cpal. A microphone, in practice.
    #[default]
    Default,
    /// A named source, through GStreamer. Any source has a name, but the ones worth naming
    /// are the monitors: a sink's monitor is what that sink is playing.
    Pulse { name: String },
}

impl Device {
    /// The loopback: whatever is playing on the default output.
    pub fn system() -> Self {
        Self::Pulse {
            name: DEFAULT_MONITOR.to_string(),
        }
    }

    /// The device a node's option holds: a word for the default input, or a source's name, which the
    /// loopback's word is one of.
    pub fn of_option(value: &str) -> Self {
        match value {
            "" | DEFAULT => Self::Default,
            name => Self::Pulse {
                name: name.to_string(),
            },
        }
    }

    /// Whether it is what this computer plays, on whichever output, and not what somebody says.
    pub fn is_played(&self) -> bool {
        matches!(self, Self::Pulse { name } if name == DEFAULT_MONITOR || name.ends_with(MONITOR))
    }

    /// What a sentence calls it.
    pub fn called(&self) -> String {
        match self {
            Self::Default => "the default sound input".to_string(),
            system if system.is_system() => "the system audio".to_string(),
            Self::Pulse { name } => called(name),
        }
    }

    /// Is this the loopback, however it was spelled?
    pub fn is_system(&self) -> bool {
        matches!(self, Self::Pulse { name } if name == DEFAULT_MONITOR)
    }
}

/// One thing that can be listened to, as the panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub device: Device,
    /// What the panel shows. The server's own description, which is the name the desktop's
    /// volume control uses for the same thing.
    pub label: String,
    /// True for a sink's monitor: what is being played rather than what is being said.
    pub monitor: bool,
    /// How many channels of it a capture can have, where the machine says.
    pub channels: Option<u16>,
}

/// What the Audio In node's menus are drawn from, which is every frame: the last listing, whoever
/// asked for it, and what the default input had when it was last opened.
struct Known {
    listed: Vec<Listed>,
    /// There has been a listing, so one not in it is not here.
    asked: bool,
    /// What each source ever listed is called, since one that has gone is still spoken of.
    names: BTreeMap<String, String>,
    menu: Choices,
    /// The same with one more at the end, for a node whose device is not here.
    missing: BTreeMap<String, Choices>,
    default: u16,
}

static KNOWN: Mutex<Known> = Mutex::new(Known {
    listed: Vec::new(),
    asked: false,
    names: BTreeMap::new(),
    menu: STANDING,
    missing: BTreeMap::new(),
    default: 2,
});

/// The two that are standing instructions rather than devices.
pub const STANDING: Choices = &[(DEFAULT, DEFAULT_SAYS), (DEFAULT_MONITOR, SYSTEM_SAYS)];

/// How many channels a menu goes to.
const MOST: u16 = 128;

fn known() -> MutexGuard<'static, Known> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every device the last listing found by name, under the default input and the system audio, and
/// `device` too where it is not here, which says so.
pub fn menu(device: &Device) -> Choices {
    let mut known = known();
    let Device::Pulse { name } = device else {
        return known.menu;
    };
    if !known.asked || known.menu.iter().any(|(value, _)| value == name) {
        return known.menu;
    }
    if let Some(menu) = known.missing.get(name) {
        return menu;
    }
    // Leaked once a listing for each that is missing from it.
    let says = format!("{} (not here)", known.names.get(name).unwrap_or(name));
    let last = (&*name.clone().leak(), &*says.leak());
    let menu: Vec<_> = known.menu.iter().copied().chain([last]).collect();
    let menu = &*menu.leak();
    known.missing.insert(name.clone(), menu);
    menu
}

/// *All*, and each channel `device` has by its number. One that is not here has none to offer.
pub fn channel_menu(device: &Device) -> Choices {
    static MENU: LazyLock<Vec<(&str, &str)>> = LazyLock::new(|| {
        let number = |n: u16| &*n.to_string().leak();
        let numbers = (1..=MOST).map(number).map(|n| (n, n));
        std::iter::once(ALL).chain(numbers).collect()
    });
    let known = known();
    let listed = || known.listed.iter().find(|l| l.device == *device);
    let has = match device {
        Device::Default => known.default,
        system if system.is_system() => 2,
        Device::Pulse { .. } => listed().map_or(0, |l| l.channels.unwrap_or(2)),
    };
    &MENU[..=usize::from(has.min(MOST))]
}

/// The mix of every channel, as the Channel option holds it and as it reads.
pub const ALL: (&str, &str) = ("all", "All");

/// The label of the source called `name`, or the name where it has never been listed.
pub(super) fn called(name: &str) -> String {
    let known = known();
    known
        .names
        .get(name)
        .map_or(name, |label| label)
        .to_string()
}

pub(super) fn default_has(channels: u16) {
    known().default = channels;
}

/// Have the menus offer `listed`.
fn remember(listed: &[Listed]) {
    let mut known = known();
    if known.asked && known.listed == listed {
        return;
    }
    known.asked = true;
    known.listed = listed.to_vec();
    known.missing.clear();
    for l in listed {
        if let Device::Pulse { name } = &l.device {
            known.names.insert(name.clone(), l.label.clone());
        }
    }
    // Leaked once a listing that differs, which is something plugged in or pulled out.
    let leak = |s: &str| &*s.to_owned().leak();
    let named = listed.iter().filter_map(|l| match &l.device {
        // Some systems give what an output plays the output's own name.
        Device::Pulse { name } if l.monitor && !l.label.contains("Monitor") => {
            Some((leak(name), leak(&format!("Monitor of {}", l.label))))
        }
        Device::Pulse { name } if !l.device.is_system() => Some((leak(name), leak(&l.label))),
        _ => None,
    });
    known.menu = STANDING
        .iter()
        .copied()
        .chain(named)
        .collect::<Vec<_>>()
        .leak();
}

/// **For tests.** Have the menus offer `listed`, as a listing that found it does.
#[doc(hidden)]
pub fn pretend_listed(listed: &[Listed]) {
    remember(listed);
}

/// Every named audio source the machine can see, microphones and monitors together, in the
/// order it lists them.
///
/// The two entries a person actually wants — the default microphone and the default output's
/// monitor — are not in here: they are not devices but standing instructions, and the panel
/// offers them above this list so that neither one pins a device that may be unplugged.
///
/// Empty where there is nothing to ask, which is not an error: the panel still offers the
/// default input and the loopback, and the loopback is the one that will then fail with
/// something a person can read.
pub fn list() -> Vec<Listed> {
    let listed: Vec<Listed> = crate::platform::audio::sources()
        .into_iter()
        .map(|source| Listed {
            device: Device::Pulse { name: source.name },
            label: source.label,
            monitor: source.monitor,
            channels: source.channels,
        })
        .collect();
    remember(&listed);
    listed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The menus follow the last listing: each device by its name, and as many channels as it has.
    #[test]
    fn the_menus_are_of_the_last_listing() {
        let named = |name: &str| Device::Pulse {
            name: name.to_string(),
        };
        let listed = |name: &str, label: &str, monitor, channels| Listed {
            device: named(name),
            label: label.to_string(),
            monitor,
            channels,
        };
        pretend_listed(&[
            listed("menu.desk", "Desk", false, Some(20)),
            listed("menu.tv.monitor", "TV", true, Some(2)),
            listed("menu.old", "Old", false, None),
        ]);
        let menu = super::menu(&Device::Default);
        assert_eq!(menu[..2], *STANDING);
        assert_eq!(super::menu(&named("menu.desk")), menu);
        let gone = super::menu(&named("menu.gone"));
        assert_eq!(gone[..5], *menu);
        assert_eq!(gone[5], ("menu.gone", "menu.gone (not here)"));
        assert_eq!(menu[2], ("menu.desk", "Desk"));
        assert_eq!(menu[3], ("menu.tv.monitor", "Monitor of TV"));
        let count = |device: &Device| channel_menu(device).len() - 1;
        assert_eq!(count(&named("menu.desk")), 20);
        assert_eq!(channel_menu(&named("menu.desk"))[20], ("20", "20"));
        assert_eq!(count(&named("menu.old")), 2);
        assert_eq!(count(&Device::system()), 2);
        assert_eq!(channel_menu(&named("menu.gone")), [ALL]);
        assert_eq!(named("menu.desk").called(), "Desk");
        assert_eq!(named("menu.gone").called(), "menu.gone");
        // Pulled out, it keeps its name.
        pretend_listed(&[]);
        let desk = super::menu(&named("menu.desk"));
        assert_eq!(desk.last(), Some(&("menu.desk", "Desk (not here)")));
        assert_eq!(named("menu.desk").called(), "Desk");
        assert_eq!(channel_menu(&named("menu.desk")), [ALL]);
    }
}
