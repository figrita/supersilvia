// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Main Input: one video source and one audio source, chosen once for the whole rig.
//!
//! silvia's, and like the mixer it is the rig's rather than a node's. A `maininput` node
//! anywhere in the project reads what is chosen here, so a patch with eight of them opens one
//! camera and analyzes one signal. That is the whole argument for it: **one device, many
//! readers**. Choosing per node is what `camera`, `video` and `audioin` are for, and they stay
//! exactly as they are — this is the other shape, not a replacement for them.
//!
//! What is here is only the *choice*. Opening the device, decoding the file and holding the
//! portal session are [`crate::app::maininput`]'s, the way [`crate::mixer::Mixer`] describes
//! the decks and `render/mixer.rs` runs them.
//!
//! **Saved with the project, never undoable**, as silvia's is. Every save writes it into the
//! manifest and Open reads it back through [`MainInput::restored`], which keeps silvia's
//! rule: a clip, a sound file and the tuning come back, and a camera, a capture device or a
//! screen does not, so opening a project opens no device and puts up no picker. What did not come
//! back is [`PutAway`], which the next save writes again, and an installation's show turns on
//! ([`MainInput::in_a_show`]). Choosing a source is playing rather than editing, so none of it is a
//! command.
//!
//! What is *not* here, from silvia's panel: the demo video, which was a bundled file for a web
//! page with nothing else to show; and the Gain / Expand / Smooth grid, because a band's level
//! is shaped by the graph here rather than by nine numbers behind the analyzer — `slew` and an
//! exciter do it where they can be seen, which is [decisions.md](../docs/decisions.md)'s call
//! and not a thing to quietly undo in a panel.

use crate::audio::{BANDS, BandConfig, Device, bands};
use serde::{Deserialize, Serialize};

/// Where the Main Input's own picture is uploaded for the panel to draw it.
///
/// A port on node zero, which is an id no graph ever hands out — `Graph::add` increments
/// before it uses one, so the first node is 1. The renderer keys an uploaded frame by port,
/// and the panel's picture is a picture with no node behind it: this is how it gets a key of
/// its own without a special case anywhere in `render/`.
pub const PREVIEW: crate::graph::PortRef =
    crate::graph::PortRef::new(crate::graph::NodeId(0), "frame");

/// Where the Main Input's picture comes from.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum VideoSource {
    /// Nothing. The node publishes black, and no device is open.
    #[default]
    None,
    /// A clip, a picture or a GIF in the project's assets, played at speed one and looped.
    ///
    /// Deliberately without a transport: a source a whole rig reads wants to be *running*,
    /// and everything a performance does to a clip — speed, scrubbing, a position from a
    /// cable — is what the `video` node is for.
    File { asset: String },
    /// A capture device. Empty is whichever one GStreamer finds first.
    Camera { device: String },
    /// A screen, a window or a region, as chosen through the desktop's own picker.
    ///
    /// Nothing is named here, and nothing *can* be: the portal does the naming, and what it
    /// hands back is one session's. The token for resuming the same pick without asking again
    /// is a preference — it is issued by this desktop to this application and means nothing
    /// on another machine, so a project carrying one would be carrying a dead string.
    ///
    /// It has to stay out of here for a second reason, which cost an afternoon: this enum is
    /// compared against the last one to decide whether to reopen the source. A token written
    /// back into it after a successful pick is a *change*, so the next frame tore the session
    /// down and put the picker up again, for ever.
    Screen,
    /// A picture another app on the machine publishes over Syphon on a Mac or Spout on
    /// Windows, by the server's label — "App – Server" on a Mac, the sender's name on Windows —
    /// read the other way up from the convention's row order where `flip` says and with its
    /// alpha where `transparent` does. A server is not a device: it is reconnected on Open, and
    /// taken up whenever it runs.
    Syphon {
        server: String,
        #[serde(default)]
        flip: bool,
        #[serde(default)]
        transparent: bool,
    },
    /// A picture another machine sends over NDI®, by the source's name, `MACHINE (Stream)`,
    /// read with its alpha where `transparent` says. A source is not a device: it is taken up
    /// again on Open, whenever it is on the network.
    Ndi {
        source: String,
        #[serde(default)]
        transparent: bool,
    },
}

impl VideoSource {
    /// Whether a file is a picture, still or moving, rather than a clip.
    pub fn is_picture(file: &str) -> bool {
        crate::nodes::Accepts::IMAGE.matches(file)
    }

    /// A picture taken from another app or from the network, by the name it goes under there:
    /// what a project from elsewhere opens with off. A camera and a screen are never opened by
    /// opening a project: see [`MainInput::restored`].
    pub fn taken(&self) -> Option<(crate::nodes::device::Device, &str)> {
        use crate::nodes::device::Device;
        let (device, name) = match self {
            Self::Ndi { source, .. } => (Device::FromNdi, source),
            Self::Syphon { server, .. } if crate::platform::syphon::available() => {
                (Device::FromSyphon, server)
            }
            Self::None
            | Self::File { .. }
            | Self::Camera { .. }
            | Self::Screen
            | Self::Syphon { .. } => return None,
        };
        (!name.is_empty()).then_some((device, name.as_str()))
    }

    /// What a file is called where the panel says what is playing.
    pub fn kind_of(file: &str) -> &'static str {
        if Self::is_picture(file) {
            "picture"
        } else {
            "clip"
        }
    }
}

/// What the Main Input listens to.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AudioSource {
    /// Nothing. Every band reads zero.
    #[default]
    None,
    /// A sound file in the project's assets, played at speed one and looped.
    File { asset: String },
    /// A capture device: a microphone, a line in, or the loopback.
    Live {
        #[serde(default)]
        device: Device,
    },
    /// The video source's own soundtrack, when the video source is a file that has one.
    Video,
    /// The sound of the timeline that is in front, or of the one being rendered: what a patch on
    /// it moves to.
    Timeline,
}

impl AudioSource {
    /// The loopback: whatever is going to the default output.
    pub fn system() -> Self {
        Self::Live {
            device: Device::system(),
        }
    }
}

/// The Main Input as the project file carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MainInput {
    pub video: VideoSource,
    pub audio: AudioSource,
    /// Applied to every published level. One number, as silvia has it.
    pub gain: f32,
    /// Where each band listens, dragged on the panel's scope.
    ///
    /// Global rather than per node, which is the point: **one analysis read in eight places
    /// says the same thing in all eight.** It could not be otherwise: the tuning is applied on
    /// the audio thread, inside the one capture every node reads, so a per-node copy would
    /// mean whichever node ticked last decided what all of them saw. A node that wants a
    /// tuning of its own is an `audioin` or a `video`, which own their capture and so can.
    pub bands: [BandConfig; BANDS],
    /// The level each band fires its event at, dragged on the panel's meters.
    ///
    /// Global for exactly the reason the tuning is, and thresholds are crossed on the audio
    /// thread at the sample they happened on — which is the whole advantage of doing it there,
    /// and is not something a per-node copy on the frame thread could keep.
    pub levels: [f32; BANDS],
    /// How loudly the input is heard through the speakers. Zero is off, as everywhere else.
    ///
    /// Off by default, and it matters more here than anywhere: a microphone monitored through
    /// the speakers beside it is a howl, and the loopback monitored back into the output it
    /// came from is the same howl by another route.
    pub monitor: f32,
}

impl Default for MainInput {
    fn default() -> Self {
        Self {
            video: VideoSource::None,
            audio: AudioSource::None,
            gain: 1.0,
            bands: bands::DEFAULT,
            // One, the top of a band's range: nothing fires until a hand moves it down.
            levels: [1.0; BANDS],
            monitor: 0.0,
        }
    }
}

impl MainInput {
    /// The files it names in the project's assets.
    pub fn assets(&self) -> impl Iterator<Item = &str> {
        let video = match &self.video {
            VideoSource::File { asset } => Some(asset.as_str()),
            _ => None,
        };
        let audio = match &self.audio {
            AudioSource::File { asset } => Some(asset.as_str()),
            _ => None,
        };
        video.into_iter().chain(audio)
    }

    /// Name `to` wherever it names the asset `from`.
    pub fn repoint(&mut self, from: &str, to: &str) {
        if let VideoSource::File { asset } = &mut self.video
            && asset == from
        {
            to.clone_into(asset);
        }
        if let AudioSource::File { asset } = &mut self.audio
            && asset == from
        {
            to.clone_into(asset);
        }
    }

    /// Neither a picture nor a sound is chosen.
    pub fn is_unset(&self) -> bool {
        self.video == VideoSource::None && self.audio == AudioSource::None
    }

    /// The Main Input as Open brings it back from the file: silvia's `deserialize`.
    ///
    /// A file, a Syphon server, an NDI source, a sound file, the video source's sound, a
    /// timeline's, the gain,
    /// the band tuning and the thresholds are kept. A camera, a capture device and a screen are
    /// **None**, because opening one is a device switched on or a picker put up that nobody
    /// asked for tonight; a Syphon server or an NDI source is another app's picture, and is off
    /// until it is turned on where the project came from elsewhere ([`crate::app::devices`]).
    /// The monitor is off, because a sound coming out of the speakers on Open is the same
    /// surprise.
    #[must_use]
    pub fn restored(self) -> Self {
        let away = PutAway::of(&self);
        Self {
            video: away.video.map_or(self.video, |_| VideoSource::None),
            audio: away.audio.map_or(self.audio, |_| AudioSource::None),
            monitor: 0.0,
            ..self
        }
    }

    /// The Main Input as an installation's show opens it: as it was saved, camera and live sound
    /// included, since whoever started the show chose its project.
    ///
    /// A screen is **None** all the same: the system asks which one at every start, and nobody is
    /// there to say. **Live sound is not heard through the speakers**, whatever the monitor was
    /// left at. A microphone in the room with them can howl, what the computer plays would be
    /// played into itself, and nobody is there to turn it down. The patch hears it as ever. A sound
    /// file, a clip or a timeline cannot howl, and is as loud as it was saved.
    #[must_use]
    pub fn in_a_show(self) -> Self {
        let video = match self.video {
            VideoSource::Screen => VideoSource::None,
            kept => kept,
        };
        let monitor = match self.audio {
            AudioSource::Live { .. } => 0.0,
            _ => self.monitor,
        };
        Self {
            video,
            monitor,
            ..self
        }
    }

    /// Is anything open at all? What the panel's header says when it is collapsed.
    pub fn is_idle(&self) -> bool {
        self.video == VideoSource::None && self.audio == AudioSource::None
    }

    /// A short line naming what is on, for the collapsed panel and the node's body.
    pub fn summary(&self) -> String {
        let video = match &self.video {
            VideoSource::None => "no video",
            VideoSource::File { asset } => VideoSource::kind_of(asset),
            VideoSource::Camera { .. } => "camera",
            VideoSource::Screen => "screen",
            VideoSource::Syphon { .. } => "syphon",
            VideoSource::Ndi { .. } => "ndi",
        };
        let audio = match &self.audio {
            AudioSource::None => "no audio".to_string(),
            AudioSource::File { .. } => "sound file".to_string(),
            AudioSource::Live { device } if device.is_system() => "system audio".to_string(),
            AudioSource::Live { .. } => "input".to_string(),
            AudioSource::Video => "clip audio".to_string(),
            AudioSource::Timeline => "timeline audio".to_string(),
        };
        format!("{video}, {audio}")
    }
}

/// What [`MainInput::restored`] left off, for the next save to write again: a project opened,
/// changed elsewhere and saved keeps the camera its show needs. Each goes as soon as a hand chooses
/// something in its place, None included.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PutAway {
    pub video: Option<VideoSource>,
    pub audio: Option<AudioSource>,
    pub monitor: Option<f32>,
}

impl PutAway {
    /// What of the saved `input` stays off when a project opens.
    pub fn of(input: &MainInput) -> Self {
        let video = matches!(
            input.video,
            VideoSource::Camera { .. } | VideoSource::Screen
        );
        let audio = matches!(input.audio, AudioSource::Live { .. });
        Self {
            video: video.then(|| input.video.clone()),
            audio: audio.then(|| input.audio.clone()),
            monitor: (input.monitor != 0.0).then_some(input.monitor),
        }
    }

    /// `input` with this back in its place.
    pub fn put_back(&self, input: &MainInput) -> MainInput {
        let mut input = input.clone();
        if let Some(video) = &self.video {
            input.video = video.clone();
        }
        if let Some(audio) = &self.audio {
            input.audio = audio.clone();
        }
        input.monitor = self.monitor.unwrap_or(input.monitor);
        input
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default is nothing open, so a new project costs no device.
    #[test]
    fn a_new_main_input_opens_nothing() {
        let input = MainInput::default();
        assert!(input.is_idle());
    }

    /// Saved with the project, so it has to survive the round trip a manifest makes.
    #[test]
    fn a_choice_survives_the_project_file() {
        let input = MainInput {
            video: VideoSource::Camera {
                device: "/dev/video2".to_string(),
            },
            audio: AudioSource::system(),
            ..MainInput::default()
        };
        let json = serde_json::to_string(&input).expect("serializes");
        let back: MainInput = serde_json::from_str(&json).expect("reads back");
        assert_eq!(back, input);
    }

    /// An older project file has no Main Input at all, and must open as one that is off
    /// rather than fail to open.
    #[test]
    fn a_project_without_one_reads_as_idle() {
        let back: MainInput = serde_json::from_str("{}").expect("every field defaults");
        assert!(back.is_idle());
        assert_eq!(back.gain, 1.0);
    }

    /// Open keeps a file and the tuning, and lets go of every device and of the monitor.
    #[test]
    fn a_reopened_choice_keeps_its_files_and_opens_no_device() {
        let clip = VideoSource::File {
            asset: "assets/gumbasia.webm".to_string(),
        };
        let tuned = MainInput {
            video: clip.clone(),
            audio: AudioSource::Video,
            gain: 2.0,
            levels: [0.5; BANDS],
            monitor: 0.7,
            ..MainInput::default()
        };
        let back = tuned.clone().restored();
        assert_eq!(back.video, clip);
        assert_eq!(back.audio, AudioSource::Video);
        assert_eq!((back.gain, back.levels), (2.0, [0.5; BANDS]));
        assert_eq!(back.monitor, 0.0, "nothing is heard on Open");

        for video in [
            VideoSource::Camera {
                device: "/dev/video2".to_string(),
            },
            VideoSource::Screen,
        ] {
            let live = MainInput {
                video,
                audio: AudioSource::system(),
                ..tuned.clone()
            };
            let back = live.restored();
            assert!(back.is_idle(), "{back:?} opens a device");
            assert_eq!(back.gain, 2.0, "the tuning stays with the devices gone");
        }
    }

    /// A show has the devices the project was saved with, but no screen, and no live sound out of
    /// the speakers. A file is as loud as it was saved.
    #[test]
    fn a_show_has_what_was_saved_and_cannot_howl() {
        let camera = VideoSource::Camera {
            device: "/dev/video2".to_string(),
        };
        let live = MainInput {
            video: camera.clone(),
            audio: AudioSource::system(),
            monitor: 0.7,
            ..MainInput::default()
        };
        let show = live.clone().in_a_show();
        assert_eq!((&show.video, &show.audio), (&camera, &live.audio));
        assert_eq!(show.monitor, 0.0);

        let film = MainInput {
            video: VideoSource::Screen,
            audio: AudioSource::Timeline,
            ..live
        };
        let show = film.in_a_show();
        assert_eq!(show.video, VideoSource::None);
        assert_eq!(show.monitor, 0.7);
    }

    /// An NDI source comes back on Open with its Transparent tick, as a Syphon server does, and
    /// a choice with no tick reads it as off.
    #[test]
    fn a_timelines_sound_is_kept_on_open() {
        let input = MainInput {
            audio: AudioSource::Timeline,
            ..MainInput::default()
        };
        let json = serde_json::to_string(&input).expect("serializes");
        let back: MainInput = serde_json::from_str(&json).expect("reads back");
        assert_eq!(back.restored().audio, AudioSource::Timeline);
    }

    #[test]
    fn an_ndi_source_is_kept_on_open() {
        let ndi = VideoSource::Ndi {
            source: "STUDIO (Resolume Arena)".to_string(),
            transparent: true,
        };
        let input = MainInput {
            video: ndi.clone(),
            ..MainInput::default()
        };
        let json = serde_json::to_string(&input).expect("serializes");
        let back: MainInput = serde_json::from_str(&json).expect("reads back");
        assert_eq!(back.restored().video, ndi);
        let bare: VideoSource =
            serde_json::from_str(r#"{"kind":"ndi","source":"A (B)"}"#).expect("reads back");
        assert_eq!(
            bare,
            VideoSource::Ndi {
                source: "A (B)".to_string(),
                transparent: false,
            }
        );
    }

    /// A Syphon server comes back on Open with its two looks, since opening it switches nothing
    /// on; an older file's choice with no looks reads them as off.
    #[test]
    fn a_syphon_server_is_kept_on_open() {
        let syphon = VideoSource::Syphon {
            server: "Arena – Composition".to_string(),
            flip: true,
            transparent: false,
        };
        let input = MainInput {
            video: syphon.clone(),
            ..MainInput::default()
        };
        let json = serde_json::to_string(&input).expect("serializes");
        let back: MainInput = serde_json::from_str(&json).expect("reads back");
        assert_eq!(back.restored().video, syphon);
        let bare: VideoSource =
            serde_json::from_str(r#"{"kind":"syphon","server":"Arena – Composition"}"#)
                .expect("reads back");
        assert_eq!(
            bare,
            VideoSource::Syphon {
                server: "Arena – Composition".to_string(),
                flip: false,
                transparent: false,
            }
        );
    }

    /// The loopback is recognized however it arrived: chosen in the panel, or read back out
    /// of a project file saved last week.
    #[test]
    fn the_loopback_is_recognized_after_a_round_trip() {
        let json = serde_json::to_string(&AudioSource::system()).expect("serializes");
        let back: AudioSource = serde_json::from_str(&json).expect("reads back");
        assert!(matches!(back, AudioSource::Live { device } if device.is_system()));
    }
}
