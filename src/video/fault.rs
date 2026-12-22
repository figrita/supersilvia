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
use std::sync::LazyLock;

use crate::repeats::Repeats;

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

/// Why a pipeline reading `what` — *the camera* — stopped, in plain words, with the element,
/// its message and `description`, the whole pipeline, in the log. Never waits. A camera is
/// tried again every second, so a line already logged is held back.
///
/// End-of-stream counts. A camera unplugged and a screen cast the desktop stopped — its own
/// "stop sharing" button — both arrive as one rather than as an error, and without it the
/// source freezes on its last frame and says nothing.
pub(super) fn source(pipeline: &gst::Pipeline, what: &str, description: &str) -> Option<String> {
    let bus = pipeline.bus()?;
    let mut said: Option<(String, bool)> = None;
    // Asked for together, since the bus drops every message ahead of the one asked for.
    while let Some(message) = bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos]) {
        let gst::MessageView::Error(e) = message.view() else {
            said.get_or_insert_with(|| (format!("{what} stopped"), false));
            continue;
        };
        let (error, debug) = (e.error(), e.debug().unwrap_or_default());
        let from = message.src().map(|s| s.path_string().to_string());
        log_source(&format!(
            "{} ({}): {error}; {debug}",
            from.unwrap_or_default(),
            description
        ));
        let more = plain_source(&error, what, &debug);
        if said.as_ref().is_none_or(|s| !s.1 && more.1) {
            said = Some(more);
        }
    }
    said.map(|(words, _)| words)
}

/// What is said of a source whose pipeline would not start and gave no reason of its own.
/// `why` and `description` go to the log.
pub(super) fn unopened(what: &str, why: &str, description: &str) -> String {
    log_source(&format!("{description}: {why}"));
    format!("{what} could not be opened: the log says why")
}

fn log_source(line: &str) {
    static SAID: LazyLock<Repeats> = LazyLock::new(Repeats::default);
    if let Some(line) = SAID.say(line) {
        log::warn!("video source: {line}");
    }
}

/// An error of a source's pipeline in plain words, and whether they say more than that its
/// frames stopped.
fn plain_source(error: &gst::glib::Error, what: &str, debug: &str) -> (String, bool) {
    if error.matches(gst::ResourceError::NotFound) {
        return (format!("{what} is not there: is it plugged in?"), true);
    }
    if error.matches(gst::ResourceError::Busy) {
        return (format!("{what} is in use by another program"), true);
    }
    if error.matches(gst::ResourceError::NotAuthorized) {
        return (format!("{what} may not be used: allow it first"), true);
    }
    if debug.contains("not-negotiated") {
        let words = format!("{what} has no picture of that size: set Size to Auto");
        return (words, true);
    }
    if debug.contains("streaming stopped, reason") {
        return (format!("{what} stopped"), false);
    }
    let words = error.message().trim().trim_end_matches('.').to_string();
    (format!("{what} could not be read: {words}"), true)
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
