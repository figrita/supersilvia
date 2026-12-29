// SPDX-License-Identifier: AGPL-3.0-or-later

//! Audio capture by name, through PulseAudio — which PipeWire answers.
//!
//! cpal's Linux host is ALSA, and ALSA does not expose a PipeWire **monitor** — the stream of
//! what is already going to the speakers. Capturing that is the whole of silvia's
//! `loopback/` directory, which asks a person to run a script, load two PulseAudio modules,
//! and then re-point every application they wanted to hear at a null sink. It is also what
//! OBS calls Desktop Audio and gets for free, because OBS talks to PulseAudio directly.
//!
//! So does this. GStreamer is already a dependency for cameras and clips, `pulsesrc` is
//! built, and PipeWire answers the PulseAudio protocol, so a named source opens a monitor
//! with no modules, no scripts and nothing to undo afterwards. `@DEFAULT_MONITOR@` is
//! resolved by the server on connect, which means **the loopback follows the default
//! output**: change your output to the headset and what is captured changes with it.

use crate::platform::Head;
use crate::platform::audio::Source;
use gstreamer::prelude::*;

/// Every audio source PulseAudio can see, microphones and monitors together, in server
/// order.
///
/// Empty where there is no PulseAudio server to ask, which is not an error: the panel still
/// offers the default input and the loopback, and the loopback is the one that will then fail
/// with something a person can read.
pub fn sources() -> Vec<Source> {
    crate::platform::devices("Audio/Source", |d| {
        let props = d.properties()?;
        // `device.class` is PulseAudio's own word for it: `monitor` on a sink's monitor,
        // `sound` on a capture device. Falling back to the name's suffix covers a server
        // that does not set the property, which is how the name is written anyway.
        let mut name: String = props
            .get("device.name")
            .or_else(|_| props.get("node.name"))
            .ok()?;
        let class: String = props.get("device.class").unwrap_or_default();
        let monitor = class == "monitor" || name.ends_with(".monitor");
        // PipeWire gives a monitor its output's name, and asked for that it answers with a
        // microphone.
        if monitor && !name.ends_with(".monitor") {
            name.push_str(".monitor");
        }
        Some(Source {
            name,
            label: d.display_name().to_string(),
            monitor,
        })
    })
}

/// The source element for a named PulseAudio source, up to the conversion.
///
/// `provide-clock=false` and `do-timestamp=true`: the pipeline exists to hand blocks to an
/// analyzer as they arrive, and nothing downstream of the sink cares what time it is, so
/// there is no reason for the sound card to become the pipeline's clock.
pub fn element(name: &str) -> Result<Head, String> {
    Ok(Head::on(
        "pulsesrc name=device provide-clock=false do-timestamp=true",
        "device",
        name,
    ))
}
