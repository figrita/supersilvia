// SPDX-License-Identifier: AGPL-3.0-or-later

//! The GStreamer elements the app makes on every machine, by the plugin set each ships in. Each
//! backend's `GROUPS` is these and its own.

use crate::check::{Element, Group, el};

pub const CORE: &str = "gstreamer";
pub const BASE: &str = "gst-plugins-base";
pub const GOOD: &str = "gst-plugins-good";
pub const BAD: &str = "gst-plugins-bad";
pub const UGLY: &str = "gst-plugins-ugly";
pub const LIBAV: &str = "gst-libav";

pub const PIPELINES: Group = Group {
    what: "pipelines",
    required: true,
    elements: &[&[
        el("filesrc", CORE),
        el("filesink", CORE),
        el("queue", CORE),
        el("multiqueue", CORE),
        el("capsfilter", CORE),
        el("fakesink", CORE),
        el("typefind", CORE),
        el("appsrc", BASE),
        el("appsink", BASE),
        el("decodebin", BASE),
        el("parsebin", BASE),
        el("videoconvert", BASE),
        el("videoscale", BASE),
        el("videorate", BASE),
        el("audioconvert", BASE),
        el("audioresample", BASE),
        el("videotestsrc", BASE),
    ]],
};

pub const STILLS: Group = Group {
    what: "PNG and JPEG",
    required: false,
    elements: &[&[el("pngenc", GOOD), el("pngdec", GOOD), el("jpegdec", GOOD)]],
};

pub const TEXT: Group = Group {
    what: "Text node",
    required: false,
    elements: &[&[el("textoverlay", BASE)]],
};

/// The sound of a video file made here. AAC comes with `gst-libav` or a distribution's own plugin
/// and is taken where it is; this is what is there without either (`video/encode.rs`).
pub const SOUND: Group = Group {
    what: "sound in a video",
    required: false,
    elements: &[&[el("opusenc", BASE)]],
};

/// What importing a clip makes.
pub const IMPORT: &[Element] = &[
    el("mp4mux", GOOD),
    el("videoflip", GOOD),
    el("deinterlace", GOOD),
    el("qtdemux", GOOD),
    el("h264parse", BAD),
    el("h265parse", BAD),
];

/// What `decodebin` reaches for the files `nodes::Accepts` lets in.
pub const FORMATS: &[Element] = &[
    el("matroskademux", GOOD),
    el("avidemux", GOOD),
    el("flvdemux", GOOD),
    el("wavparse", GOOD),
    el("id3demux", GOOD),
    el("aacparse", GOOD),
    el("mpegaudioparse", GOOD),
    el("flacparse", GOOD),
    el("flacdec", GOOD),
    el("mpg123audiodec", GOOD),
    el("vp8dec", GOOD),
    el("vp9dec", GOOD),
    el("oggdemux", BASE),
    el("opusdec", BASE),
    el("vorbisdec", BASE),
    el("tsdemux", BAD),
    el("mpegpsdemux", BAD),
    el("aiffparse", BAD),
    el("vp8alphadecodebin", BAD),
    el("vp9alphadecodebin", BAD),
    el("asfdemux", UGLY),
    el("avdec_mpeg4", LIBAV),
    el("avdec_mpeg2video", LIBAV),
    el("avdec_aac", LIBAV),
    el("avdec_ac3", LIBAV),
    el("avdec_wmav2", LIBAV),
];
