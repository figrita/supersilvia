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
//!
//! **An input of more than two channels is read through PipeWire itself**, by `pipewiresrc`. The
//! PulseAudio protocol gives each channel of a stream a place in a room, and an interface's inputs
//! have none, so a server asked over it for eight mixes what it can place and leaves the rest
//! silent. `stream.dont-remix` and caps with no places deliver the inputs as they are, in their
//! order. A machine without PipeWire has two channels to offer.

use crate::audio::track::RATE;
use crate::platform::Head;
use crate::platform::audio::Source;
use gstreamer::prelude::*;
use std::path::Path;

/// Every audio source PulseAudio can see, microphones and monitors together, in server
/// order.
///
/// Empty where there is no PulseAudio server to ask, which is not an error: the panel still
/// offers the default input and the loopback, and the loopback is the one that will then fail
/// with something a person can read.
///
/// Where GStreamer has PipeWire's own provider beside PulseAudio's, both list the same devices, and
/// each is here once.
pub fn sources() -> Vec<Source> {
    let mut found: Vec<Source> = Vec::new();
    for source in listed() {
        match found.iter_mut().find(|s| s.name == source.name) {
            Some(same) => same.channels = same.channels.or(source.channels),
            None => found.push(source),
        }
    }
    found
}

fn listed() -> Vec<Source> {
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
            channels: channels(d),
        })
    })
}

/// How many channels `d` has, of those [`element`] can deliver.
fn channels(d: &gstreamer::Device) -> Option<u16> {
    let props = d.properties()?;
    let has = match props.get::<String>("audio.channels") {
        Ok(said) => said.parse().ok()?,
        // PulseAudio's caps are what a stream may ask for, which is a range.
        Err(_) => d.caps()?.structure(0)?.get::<i32>("channels").ok()?,
    };
    let has = u16::try_from(has).ok().filter(|&n| n > 0)?;
    let through_pipewire = has <= 2 || props.has_field("node.name") && pipewire();
    Some(if through_pipewire { has } else { 2 })
}

/// Whether `pipewiresrc` is here and has a server to ask. A sandbox may hold PulseAudio's socket and
/// not PipeWire's.
fn pipewire() -> bool {
    let set = |key| std::env::var_os(key).filter(|v| !v.is_empty());
    let name = set("PIPEWIRE_REMOTE").unwrap_or_else(|| "pipewire-0".into());
    let folders = [set("PIPEWIRE_RUNTIME_DIR"), set("XDG_RUNTIME_DIR")];
    let folders = folders.into_iter().flatten();
    gstreamer::ElementFactory::find("pipewiresrc").is_some()
        && folders
            .chain(["/run/pipewire".into()])
            .any(|folder| Path::new(&folder).join(&name).exists())
}

/// How many channels the default input has. PulseAudio alone is asked: the other providers of a
/// listing open sound cards to look, which a webcam can hold up for ten seconds.
pub fn default_channels() -> Option<u16> {
    gstreamer::init().ok()?;
    let provider = gstreamer::DeviceProviderFactory::by_name("pulsedeviceprovider")?;
    let is_default = |d: &gstreamer::Device| {
        let says = d
            .properties()
            .and_then(|p| p.get::<bool>("is-default").ok());
        d.has_classes("Audio/Source") && says == Some(true)
    };
    channels(provider.devices().iter().find(|d| is_default(d))?)
}

/// The source element for a named PulseAudio source, up to the conversion, or for the default input
/// where the name is empty. Of more than two `channels` it is PipeWire's.
///
/// `provide-clock=false` and `do-timestamp=true`: the pipeline exists to hand blocks to an
/// analyzer as they arrive, and nothing downstream of the sink cares what time it is, so
/// there is no reason for the sound card to become the pipeline's clock.
pub fn element(name: &str, channels: Option<u16>) -> Result<Head, String> {
    if let Some(n) = channels.filter(|&n| n > 2) {
        let text = format!(
            "pipewiresrc name=device do-timestamp=true \
             stream-properties=\"props,stream.dont-remix=(string)true,\
             node.dont-fallback=(string)true\" \
             ! audio/x-raw,format=F32LE,rate={RATE},channels={n},channel-mask=(bitmask)0"
        );
        return Ok(if name.is_empty() {
            Head::from(text)
        } else {
            Head::on(text, "target-object", name)
        });
    }
    Ok(Head::on(
        "pulsesrc name=device provide-clock=false do-timestamp=true",
        "device",
        name,
    ))
}
