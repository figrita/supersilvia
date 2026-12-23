// SPDX-License-Identifier: AGPL-3.0-or-later

//! What `--check` asks of a Mac: every GStreamer element the app makes, which the `.app`
//! carries and a development build takes from Homebrew's `gstreamer`. The rest of the machine
//! — the windows, the audio, MIDI — is the system's own on every Mac the app opens on, so
//! there is nothing further to ask.

use crate::check::{Group, Line, el};
use crate::platform::elements::{BAD, FORMATS, GOOD, IMPORT, PIPELINES, SOUND, STILLS, TEXT};

/// The rows of `packaging/gstreamer-plugins.txt` for macOS, grouped by what each serves; the
/// hardware codecs are `platform::video::CODECS`, which `--check` asks after separately.
pub const GROUPS: &[Group] = &[
    PIPELINES,
    Group {
        what: "video import",
        required: false,
        elements: &[IMPORT],
    },
    SOUND,
    STILLS,
    TEXT,
    Group {
        what: "cameras",
        required: false,
        elements: &[&[el("avfvideosrc", BAD)]],
    },
    Group {
        what: "microphones",
        required: false,
        elements: &[&[el("osxaudiosrc", GOOD)]],
    },
    Group {
        what: "clip formats",
        required: false,
        elements: &[FORMATS, &[el("av1parse", BAD), el("dav1ddec", BAD)]],
    },
];

/// Nothing past GStreamer and the GPU.
pub fn machine() -> Vec<Line> {
    Vec::new()
}

/// `macOS 14.2, aarch64`: the version `sw_vers` reports, and the processor.
pub fn os() -> String {
    let version = std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "version unknown".to_owned());
    format!("macOS {version}, {}", std::env::consts::ARCH)
}
