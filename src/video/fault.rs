// SPDX-License-Identifier: AGPL-3.0-or-later

//! Why a pipeline stopped, in words a person can use.
//!
//! An element that fails says so on its pipeline's bus and nowhere else: a push into the
//! pipeline goes on succeeding into a queue nothing empties. [`posted`] is that bus read
//! without waiting. What a person is told is one plain line; the element, GStreamer's own words
//! and its debug text go to the log, which is what a bug report carries.

use gstreamer as gst;
use gstreamer::prelude::*;
use std::path::Path;

/// The error on `pipeline`'s bus, if one was posted, in plain words, every one of them logged.
/// Never waits.
pub(super) fn posted(pipeline: &gst::Pipeline) -> Option<String> {
    let bus = pipeline.bus()?;
    let first = bus.pop_filtered(&[gst::MessageType::Error])?;
    Some(read(&bus, &first))
}

/// `first`, an error taken off `bus`, and any behind it, in plain words. An element that fails
/// is followed by its source saying only that the data stopped flowing, and either can be
/// posted first, so the first that says more than that is the reason.
pub(super) fn read(bus: &gst::Bus, first: &gst::Message) -> String {
    let mut said = said(first);
    while let Some(next) = bus.pop_filtered(&[gst::MessageType::Error]) {
        let more = self::said(&next);
        if !said.1 && more.1 {
            said = more;
        }
    }
    said.0
}

/// One error message, logged: its plain words, and whether they say more than that the data
/// stopped flowing.
fn said(message: &gst::Message) -> (String, bool) {
    let gst::MessageView::Error(e) = message.view() else {
        return ("the video pipeline stopped".to_string(), false);
    };
    let source = message.src();
    let path = source.map_or_else(|| "unknown".to_string(), |s| s.path_string().to_string());
    let element = source
        .and_then(|s| s.downcast_ref::<gst::Element>())
        .and_then(gst::Element::factory)
        .map(|f| f.name().to_string());
    let debug = e.debug().map(|d| d.to_string()).unwrap_or_default();
    let error = e.error();
    log::warn!(
        "video pipeline: {} ({path}): {error}; {debug}",
        element.as_deref().unwrap_or("unknown element")
    );
    plain(&error, element.as_deref(), &debug)
}

/// An error in plain words, and whether they say more than that the data stopped flowing.
fn plain(error: &gst::glib::Error, element: Option<&str>, debug: &str) -> (String, bool) {
    if error.matches(gst::ResourceError::NoSpaceLeft) {
        return ("the disk is full".to_string(), true);
    }
    if element == Some("filesink") {
        // The system's own reason, which GStreamer puts in the debug text.
        let system = debug
            .lines()
            .find_map(|l| l.split_once("system error: "))
            .map(|(_, reason)| reason.trim());
        return (
            system.map_or_else(
                || "the file could not be written".to_string(),
                |reason| format!("the file could not be written: {reason}"),
            ),
            true,
        );
    }
    if debug.contains("not-negotiated") {
        return (
            "the video encoder refused the picture's size or format".to_string(),
            false,
        );
    }
    if debug.contains("streaming stopped, reason") {
        return ("the video encoder stopped with an error".to_string(), false);
    }
    let words = error.message().trim().trim_end_matches('.').to_string();
    (
        match element {
            Some(element) => format!("{element}: {words}"),
            None => words,
        },
        true,
    )
}

/// Whether `path` is a file with something in it, which is what a finished video, GIF or PNG
/// has to be.
///
/// # Errors
/// It is not there, or it is empty.
pub(crate) fn whole(path: &Path) -> Result<(), String> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() > 0 => Ok(()),
        Ok(m) if m.is_file() => Err(format!("{}: the file came out empty", path.display())),
        Ok(_) => Err(format!("{}: not a file", path.display())),
        Err(e) => Err(format!("{}: no file was written ({e})", path.display())),
    }
}
