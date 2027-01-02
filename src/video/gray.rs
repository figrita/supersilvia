// SPDX-License-Identifier: AGPL-3.0-or-later

//! The frames of a video as small gray pictures, in order: what its cuts are found in
//! ([`super::shots`]).
//!
//! Every frame is decoded, once, and none of it in color. Whoever reads them waits for each one, so
//! this is for a worker.

use super::clip::{self, ClipInfo};
use super::{file, strip};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::VideoFrameExt as _;
use std::path::{Path, PathBuf};

/// One frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gray {
    /// Which frame of the file it is, the first being 0.
    pub number: u64,
    /// How wide and how tall it is, the way up that it is shown.
    pub size: (usize, usize),
    /// How bright each place is, row by row with nothing between them.
    pub levels: Vec<u8>,
}

/// A video being read.
pub struct Grays {
    path: PathBuf,
    pipeline: gst::Pipeline,
    sink: gst_app::AppSink,
    info: ClipInfo,
}

impl Grays {
    /// Open the video at `path` for its frames, each `tall` rows high and as wide as its shape says.
    ///
    /// # Errors
    /// It holds no picture, or it cannot be decoded.
    pub fn open(path: &Path, tall: u32) -> Result<Self, String> {
        let probed = file::probe(path)?;
        if probed.matte.is_some() {
            return Err("its picture shares a frame with its matte".to_string());
        }
        let info = ClipInfo::of(&probed);
        let wide = f64::from(tall) * f64::from(info.width) / f64::from(info.height.max(1));
        let wide = (wide.round() as u32).max(1);
        let standing = probed.standing(tall.min(wide));
        let pipeline = file::launch(
            path,
            "decodebin",
            &format!(
                "dec. ! queue name=in-line max-size-buffers=2 ! {standing}videoscale ! videoconvert \
                 ! video/x-raw,format=GRAY8,width={wide},height={tall},pixel-aspect-ratio=1/1 \
                 ! appsink name=sink sync=false max-buffers=2"
            ),
        )?;
        clip::sink_other_streams(&pipeline, "dec");
        crate::platform::video::settle_before_eos(&pipeline);
        strip::unhurried(&pipeline);
        strip::gate(&pipeline, None)?;
        let sink = pipeline
            .by_name("sink")
            .ok_or("no appsink")?
            .downcast::<gst_app::AppSink>()
            .map_err(|_| "sink is not an appsink".to_string())?;
        // From here on it is stopped however this ends.
        let grays = Self {
            path: path.to_owned(),
            pipeline,
            sink,
            info,
        };
        clip::start(&grays.pipeline).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(grays)
    }

    /// What the video is: its own size, its rate and how many frames it should have.
    pub fn info(&self) -> ClipInfo {
        self.info
    }

    /// The next frame, or `None` after the last. Waits for it, and gives up as soon as `stopped`.
    ///
    /// # Errors
    /// It could not be decoded, none came in time, or it was stopped.
    pub fn next(&mut self, stopped: &dyn Fn() -> bool) -> Result<Option<Gray>, String> {
        let Some(sample) = strip::next(&self.path, &self.pipeline, &self.sink, stopped)? else {
            return Ok(None);
        };
        let caps = sample.caps().ok_or("no caps")?;
        let info = gst_video::VideoInfo::from_caps(caps).map_err(|e| e.to_string())?;
        let at = sample.buffer().and_then(gst::BufferRef::pts);
        let at = sample
            .segment()
            .map_or(0.0, |segment| strip::in_file(segment, at));
        let buffer = sample.buffer_owned().ok_or("no buffer")?;
        let frame = gst_video::VideoFrame::from_buffer_readable(buffer, &info)
            .map_err(|_| "a frame could not be read".to_string())?;
        let size = (info.width() as usize, info.height() as usize);
        let stride = usize::try_from(frame.plane_stride()[0]).map_err(|e| e.to_string())?;
        let rows = frame.plane_data(0).map_err(|e| e.to_string())?;
        let rows = rows.chunks(stride.max(1)).take(size.1);
        let levels: Vec<u8> = rows
            .flat_map(|row| row.iter().take(size.0))
            .copied()
            .collect();
        if levels.len() != size.0 * size.1 {
            return Err(format!("{}: a frame is cut short", self.path.display()));
        }
        Ok(Some(Gray {
            number: (at * self.info.fps).round() as u64,
            size,
            levels,
        }))
    }
}

impl Drop for Grays {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}
