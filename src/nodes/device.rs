// SPDX-License-Identifier: AGPL-3.0-or-later

//! What of this computer and its network a node uses: a camera, a microphone, the screen, and a
//! picture taken from another app or handed to one.
//!
//! Only the naming is here. A kind lists its own in [`NodeDef::devices`](super::NodeDef), each
//! with whether a node asks for it as its options stand, and `app::devices` keeps the ones a
//! project brought with it off until a person turns them on.

use super::output::{Way, sent_of};
use crate::graph::Node;

/// One of them, in the order a sentence names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Device {
    Camera,
    Microphone,
    /// What this computer plays.
    SystemAudio,
    Screen,
    /// A picture taken from the network.
    FromNdi,
    /// A picture taken from another app, over Syphon or Spout.
    FromSyphon,
    ToNdi,
    ToSyphon,
}

impl Device {
    /// Whether it is an Output's picture going out, rather than something coming in.
    pub fn sends(self) -> bool {
        matches!(self, Self::ToNdi | Self::ToSyphon)
    }
}

/// A device a kind of node uses, and whether a node of it asks for it now.
pub type Uses = (Device, fn(&Node) -> bool);

/// The ways out, of every kind that is an Output.
pub const SENDS: &[Uses] = &[
    (Way::Ndi.device(), |node| sent_of(node).ndi),
    (Way::Syphon.device(), |node| sent_of(node).syphon),
];

/// What `node` asks for now.
pub fn asked(node: &Node) -> impl Iterator<Item = Device> + '_ {
    let uses = node.def.devices.iter();
    uses.filter(|(_, asks)| asks(node))
        .map(|(device, _)| *device)
}

/// What somebody has to have plugged in, or to send, for a node to have something to give: a
/// device that comes in, and beside those a controller and OSC, which are never off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need<'a> {
    /// Whichever camera is found first.
    AnyCamera,
    /// The one with this ID.
    Camera(&'a str),
    /// A sound input, and the channel of it, or all of them.
    Sound(crate::audio::Device, u16),
    Screen,
    /// An NDI source, by its name.
    Ndi(&'a str),
    /// A Syphon or Spout server, by its label.
    Syphon(&'a str),
    /// Which controller, as the node's own menu says it.
    Gamepad(&'static str),
    Osc,
}

/// What `node` needs, as its options stand.
pub fn needs(node: &Node) -> Option<Need<'_>> {
    match node.def.slug {
        "gamepad" => {
            let which = node.option("device");
            let device = node.def.options.iter().find(|o| o.key == "device")?;
            let choice = device.choices.iter().find(|(value, _)| *value == which);
            return choice.map(|(_, label)| Need::Gamepad(label));
        }
        "oscin" => return Some(Need::Osc),
        _ => {}
    }
    asked(node).find_map(|device| {
        Some(match device {
            Device::Camera => match node.option("device") {
                "auto" | "" => Need::AnyCamera,
                id => Need::Camera(id),
            },
            Device::Microphone | Device::SystemAudio => {
                let channel = super::audioin::channel_of(node.option("channel"));
                Need::Sound(super::audioin::device_of(node), channel)
            }
            Device::Screen => Need::Screen,
            Device::FromNdi => Need::Ndi(node.option("source")),
            Device::FromSyphon => Need::Syphon(node.option("server")),
            Device::ToNdi | Device::ToSyphon => return None,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Graph;

    fn node(slug: &str, options: &[(&'static str, &str)]) -> Vec<Device> {
        let mut graph = Graph::new();
        let id = crate::nodes::add_to_graph(&mut graph, slug, emath::Pos2::ZERO).unwrap();
        let node = graph.get_mut(id).unwrap();
        for (key, value) in options {
            node.options.insert(key, (*value).to_string());
        }
        asked(node).collect()
    }

    /// A node asks for a device as its options stand: a test pattern is no camera, and a
    /// source nobody chose is nothing to take.
    #[test]
    fn a_node_asks_for_what_its_options_name() {
        assert_eq!(node("camera", &[]), [Device::Camera]);
        assert_eq!(node("camera", &[("device", "test")]), []);
        assert_eq!(node("audioin", &[]), [Device::Microphone]);
        for (value, asks) in [
            ("usb-interface", Device::Microphone),
            ("@DEFAULT_MONITOR@", Device::SystemAudio),
            ("alsa_output.pci.monitor", Device::SystemAudio),
        ] {
            assert_eq!(node("audioin", &[("device", value)]), [asks], "{value}");
        }
        assert_eq!(node("screencapture", &[]), [Device::Screen]);
        assert_eq!(node("ndi", &[]), []);
        assert_eq!(
            node("ndi", &[("source", "STUDIO (One)")]),
            [Device::FromNdi]
        );
        assert_eq!(node("output", &[]), []);
        assert_eq!(node("output", &[("ndi", "on")]), [Device::ToNdi]);
        assert_eq!(node("timeline", &[("ndi", "on")]), [Device::ToNdi]);
        assert_eq!(node("oscin", &[]), []);
    }

    /// Syphon and Spout are asked for only where there is one of them.
    #[test]
    fn syphon_is_asked_for_where_it_is() {
        let here = crate::platform::syphon::available();
        let taken = node("syphon", &[("server", "App – Server")]);
        assert_eq!(taken.contains(&Device::FromSyphon), here);
        let sent = node("output", &[("syphon", "on")]);
        assert_eq!(sent.contains(&Device::ToSyphon), here);
    }

    /// **Every kind that can only answer now names its device**, less these: the time of day, a
    /// hand on a controller, a keyboard or a mouse, OSC, which is heard from this computer alone
    /// unless its own preference says otherwise, and the Main Input, whose source is its panel's.
    /// And every Output names the ways out.
    #[test]
    fn every_live_source_names_its_device() {
        const NAME_NONE: &[&str] = &[
            "clock",
            "gamepad",
            "mouseinput",
            "notes",
            "oscin",
            "maininput",
            "beattracker",
        ];
        for def in crate::nodes::REGISTRY {
            let live = def.cpu.as_ref().is_some_and(|c| c.live);
            let names = !def.devices.is_empty();
            let should = def.is_output || (live && !NAME_NONE.contains(&def.slug));
            assert_eq!(names, should, "{}", def.slug);
            for (device, _) in def.devices {
                assert_eq!(device.sends(), def.is_output, "{}", def.slug);
            }
        }
    }
}
