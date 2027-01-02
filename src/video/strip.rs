// SPDX-License-Identifier: AGPL-3.0-or-later

//! The small pictures along a video or a picture, all in one image: what its clip on a
//! timeline is drawn from.
//!
//! A video has one a second. A short one has [`FEWEST`], or every one of its own where it has
//! fewer, since its clip is looked at closely, and a long one has [`MOST`] spread along it, so the
//! image is a modest texture whatever the length. How a file's pictures are laid out is a
//! [`Plan`], worked out from its length and its size alone, so the image in the project's `cache/`
//! is all there is to keep.
//!
//! **A picture costs as little as the file allows.** The converted copy is all keyframes, so
//! each picture is one seek and one frame decoded. The file itself is played through and the
//! frames between are dropped as they leave the decoder, or, where the pictures are far enough
//! apart that this is most of the work, sought by its nearest keyframes.

use super::look::Kind;
use super::png::Image;
use super::{clip, file, png, stills};
use crate::timeline::Shape;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::VideoFrameExt as _;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How tall one picture is.
const TALL: u32 = 64;

/// How wide one may be. A file wider or narrower than this allows is squeezed, and drawn at its
/// own shape.
const WIDE: (u32, u32) = (16, 256);

/// How wide and how tall the image may be, in pixels and in pictures.
const ACROSS: u32 = 2048;
const DOWN: u32 = 32;

/// The most pictures one file has: a second each for the first five minutes.
const MOST: u32 = 300;

/// How many a short video has at least, where it has as many itself.
const FEWEST: u32 = 48;

/// How many a second a video is taken to have where it does not say.
const RATE: f64 = 30.0;

/// How many a picture that moves has.
const MOVING: u32 = 8;

/// Pictures this many seconds apart are sought in a file that is not all keyframes. A camera
/// and an encoder put a keyframe every second or few.
const FAR: f64 = 4.0;

/// How long a file may go without giving a picture.
const PATIENCE: Duration = Duration::from_secs(20);

/// The processor threads a software decoder has for this, which is never in a hurry, and what
/// the decoders call the setting.
const THREADS: &str = "2";
const THREADED: [&str; 3] = ["max-threads", "n-threads", "threads"];

/// How the pictures along one file are laid out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// One picture's size.
    pub tile: (u32, u32),
    /// Pictures across and down, filled row by row.
    pub grid: (u32, u32),
    pub count: u32,
    /// Seconds from one to the next, the first being the file's first.
    pub every: f64,
}

impl Plan {
    /// The plan for a file of this kind and shape. `None` for one with no picture.
    pub fn of(kind: Kind, shape: &Shape) -> Option<Self> {
        let (width, height) = shape.size.filter(|(w, h)| *w > 0 && *h > 0)?;
        let wide = f64::from(TALL) * f64::from(width) / f64::from(height);
        let tile = ((wide.round() as u32).clamp(WIDE.0, WIDE.1), TALL);
        let columns = ACROSS / tile.0;
        let most = MOST.min(columns * DOWN);
        let seconds = shape.seconds.filter(|s| *s > 0.0);
        let (count, every) = match (kind, seconds) {
            (Kind::Clip, Some(s)) if s <= f64::from(most) => {
                let own = 1.0 / shape.fps.filter(|fps| *fps > 0.0).unwrap_or(RATE);
                let every = (s / f64::from(FEWEST)).min(1.0).max(own);
                // A length a hair past a picture is a rounding and not another one.
                ((((s - 1e-3) / every).ceil().max(1.0)) as u32, every)
            }
            (Kind::Clip, Some(s)) => (most, s / f64::from(most)),
            (Kind::Picture, Some(s)) => (MOVING, s / f64::from(MOVING)),
            (Kind::Clip | Kind::Picture, None) => (1, 1.0),
            _ => return None,
        };
        let across = columns.min(count);
        Some(Self {
            tile,
            grid: (across, count.div_ceil(across)),
            count,
            every,
        })
    }

    /// The whole image's size.
    pub fn size(&self) -> (u32, u32) {
        (self.tile.0 * self.grid.0, self.tile.1 * self.grid.1)
    }
}

/// The pictures along `source`, which is a `kind` of this shape: read from `cache`, or made and
/// kept there. `copy` is its converted copy, where there is one. Blocks for as long as decoding
/// takes: **call this on a worker.** `stopped` gives it up.
///
/// # Errors
/// It has no picture, it could not be decoded, or it was stopped.
pub fn at(
    cache: &Path,
    source: &Path,
    (kind, shape): (Kind, &Shape),
    copy: Option<&Path>,
    stopped: &dyn Fn() -> bool,
) -> Result<(Plan, Image), String> {
    let named = |e: &str| format!("{}: {e}", source.display());
    let plan = Plan::of(kind, shape).ok_or_else(|| named("it has no picture"))?;
    let kept = clip::strip_path(cache, source).ok_or_else(|| named("cannot read"))?;
    if kept.is_file()
        && let Ok(image) = png::read(&kept)
        && (image.width, image.height) == plan.size()
    {
        return Ok((plan, image));
    }
    let image = match kind {
        Kind::Picture => still(source, &plan)?,
        _ => copy
            .and_then(|copy| {
                video(copy, &plan, true, stopped)
                    .inspect_err(|e| log::debug!("no pictures from the converted copy: {e}"))
                    .ok()
            })
            .map_or_else(|| video(source, &plan, false, stopped), Ok)?,
    };
    // Beside its place until it is whole, so one cut short is never read back.
    let partial = kept.with_extension(format!("{}.part", std::process::id()));
    png::write(&partial, &image)?;
    std::fs::rename(&partial, &kept).map_err(|e| format!("{}: {e}", kept.display()))?;
    Ok((plan, image))
}

/// The image being filled in.
struct Sheet<'a> {
    plan: &'a Plan,
    image: Image,
    /// Which pictures have been put in.
    filled: Vec<bool>,
}

impl<'a> Sheet<'a> {
    fn new(plan: &'a Plan) -> Self {
        let (width, height) = plan.size();
        Self {
            plan,
            image: Image::new(width, height),
            filled: vec![false; plan.count as usize],
        }
    }

    /// Where row `y` of picture `n` begins in the image's bytes.
    fn row(&self, n: u32, y: u32) -> usize {
        let (column, line) = (n % self.plan.grid.0, n / self.plan.grid.0);
        let y = line * self.plan.tile.1 + y;
        ((y * self.image.width + column * self.plan.tile.0) * 4) as usize
    }

    /// Put picture `n` in, from rows of RGBA `stride` bytes apart.
    fn put(&mut self, n: u32, bytes: &[u8], stride: usize) {
        let wide = (self.plan.tile.0 * 4) as usize;
        for (y, from) in (0..self.plan.tile.1).zip(bytes.chunks(stride)) {
            let to = self.row(n, y);
            if let Some(from) = from.get(..wide) {
                self.image.rgba[to..to + wide].copy_from_slice(from);
            }
        }
        self.filled[n as usize] = true;
    }

    /// The image, with each picture the file did not give as the one before it. `None` where it
    /// gave none.
    fn finished(mut self) -> Option<Image> {
        let first = (0..self.plan.count).find(|n| self.filled[*n as usize])?;
        let wide = (self.plan.tile.0 * 4) as usize;
        for n in 0..self.plan.count {
            if self.filled[n as usize] {
                continue;
            }
            let from = if n < first { first } else { n - 1 };
            for y in 0..self.plan.tile.1 {
                let (from, to) = (self.row(from, y), self.row(n, y));
                self.image.rgba.copy_within(from..from + wide, to);
            }
        }
        Some(self.image)
    }
}

/// A still's one picture, or the ones along a picture that moves.
fn still(source: &Path, plan: &Plan) -> Result<Image, String> {
    let mut sheet = Sheet::new(plan);
    let times: Vec<f64> = (0..plan.count)
        .map(|n| f64::from(n) * plan.every + 1e-6)
        .collect();
    for (n, picture) in (0..).zip(stills::small(source, plan.tile, &times)?) {
        sheet.put(n, picture.as_raw(), (picture.width() * 4) as usize);
    }
    sheet.finished().ok_or_else(|| "no frames".to_string())
}

/// Every element of `pipeline` that decodes on the processor, held to [`THREADS`].
pub(super) fn unhurried(pipeline: &gst::Pipeline) {
    pipeline.connect_deep_element_added(|_, _, element| {
        if element.is::<gst_video::VideoDecoder>()
            && let Some(name) = THREADED.iter().find(|n| element.has_property(n))
        {
            element.set_property_from_str(name, THREADS);
        }
    });
}

/// The pictures along the video at `path`, `keyed` where every frame of it is a keyframe.
fn video(
    path: &Path,
    plan: &Plan,
    keyed: bool,
    stopped: &dyn Fn() -> bool,
) -> Result<Image, String> {
    let (width, height) = plan.tile;
    let probed = file::probe(path)?;
    if probed.matte.is_some() {
        return Err("its picture shares a frame with its matte".to_string());
    }
    let standing = probed.standing(width.min(height));
    let pipeline = file::launch(
        path,
        "decodebin",
        &format!(
            "dec. ! queue name=in-line max-size-buffers=2 ! {standing}videoscale ! videoconvert \
             ! video/x-raw,format=RGBA,width={width},height={height},pixel-aspect-ratio=1/1 \
             ! appsink name=sink sync=false max-buffers=2"
        ),
    )?;
    clip::sink_other_streams(&pipeline, "dec");
    crate::platform::video::settle_before_eos(&pipeline);
    unhurried(&pipeline);
    let sink = pipeline
        .by_name("sink")
        .ok_or("no appsink")?
        .downcast::<gst_app::AppSink>()
        .map_err(|_| "sink is not an appsink".to_string())?;
    let mut reading = Reading {
        path,
        pipeline: &pipeline,
        sink: &sink,
        sheet: Sheet::new(plan),
        stopped,
    };
    let read = if keyed || plan.every >= FAR {
        reading.seek(keyed)
    } else {
        reading.through()
    };
    let _ = pipeline.set_state(gst::State::Null);
    read?;
    let sheet = reading.sheet;
    sheet
        .finished()
        .ok_or_else(|| format!("{}: no pictures in it", path.display()))
}

/// A video being read for its pictures.
struct Reading<'a> {
    path: &'a Path,
    pipeline: &'a gst::Pipeline,
    sink: &'a gst_app::AppSink,
    sheet: Sheet<'a>,
    stopped: &'a dyn Fn() -> bool,
}

impl Reading<'_> {
    /// Go to where each picture is and take the frame there.
    fn seek(&mut self, keyed: bool) -> Result<(), String> {
        gate(self.pipeline, None)?;
        clip::start(self.pipeline).map_err(|e| format!("{}: {e}", self.path.display()))?;
        let how = if keyed {
            gst::SeekFlags::ACCURATE
        } else {
            gst::SeekFlags::KEY_UNIT | gst::SeekFlags::SNAP_NEAREST
        };
        for n in 0..self.sheet.plan.count {
            let at = f64::from(n) * self.sheet.plan.every;
            let at = gst::ClockTime::from_nseconds((at * 1e9).round() as u64);
            // The first frame is what the pipeline starts on.
            if n > 0
                && (self.pipeline)
                    .seek_simple(gst::SeekFlags::FLUSH | how, at)
                    .is_err()
            {
                break;
            }
            // Past the last frame there is none, and the one before stands for it.
            if let Some(sample) = self.following()? {
                self.keep(n, &sample)?;
            }
        }
        Ok(())
    }

    /// Play the file through, taking the first frame at or after each picture's time.
    fn through(&mut self) -> Result<(), String> {
        let every = self.sheet.plan.every;
        gate(self.pipeline, Some(every))?;
        clip::start(self.pipeline).map_err(|e| format!("{}: {e}", self.path.display()))?;
        while let Some(sample) = self.following()? {
            let at = sample.buffer().and_then(gst::BufferRef::pts);
            let at = sample.segment().map_or(0.0, |segment| in_file(segment, at));
            let n = ((at + EARLY) / every) as u32;
            if n < self.sheet.plan.count {
                self.keep(n, &sample)?;
            }
        }
        Ok(())
    }

    fn following(&self) -> Result<Option<gst::Sample>, String> {
        next(self.path, self.pipeline, self.sink, self.stopped)
    }

    fn keep(&mut self, n: u32, sample: &gst::Sample) -> Result<(), String> {
        let caps = sample.caps().ok_or("no caps")?;
        let info = gst_video::VideoInfo::from_caps(caps).map_err(|e| e.to_string())?;
        let buffer = sample.buffer_owned().ok_or("no buffer")?;
        let frame = gst_video::VideoFrame::from_buffer_readable(buffer, &info)
            .map_err(|_| "a frame could not be read".to_string())?;
        let stride = usize::try_from(frame.plane_stride()[0]).map_err(|e| e.to_string())?;
        self.sheet
            .put(n, frame.plane_data(0).map_err(|e| e.to_string())?, stride);
        Ok(())
    }
}

/// Drop frames as they leave the decoder, on their way into the queue called `in-line`: all but the
/// first of every stretch of `every` seconds, where that is given, and any that cannot be read.
///
/// **A decoder on the GPU can hand over a frame that will not open**, and what converts it
/// passes on whatever its last one was, with no more than a warning. So a frame is opened
/// here first, and the next one stands for it where it will not.
pub(super) fn gate(pipeline: &gst::Pipeline, every: Option<f64>) -> Result<(), String> {
    let line = pipeline.by_name("in-line").ok_or("no queue")?;
    let pad = line.static_pad("sink").ok_or("no pad")?;
    let next = Mutex::new(0.0);
    pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
        let Some(gst::PadProbeData::Buffer(buffer)) = &info.data else {
            return gst::PadProbeReturn::Ok;
        };
        let Ok(mut next) = next.lock() else {
            return gst::PadProbeReturn::Ok;
        };
        let segment = pad.sticky_event::<gst::event::Segment>(0);
        let at = segment.map_or(0.0, |event| in_file(event.segment(), buffer.pts()));
        if every.is_some() && at + EARLY < *next || !opens(pad, buffer) {
            return gst::PadProbeReturn::Drop;
        }
        if let Some(every) = every {
            *next = (((at + EARLY) / every).floor() + 1.0) * every;
        }
        gst::PadProbeReturn::Ok
    });
    Ok(())
}

/// The next frame that comes to `sink` of a pipeline reading `path`, or `None` at the end of the
/// file. Gives up as soon as `stopped`.
pub(super) fn next(
    path: &Path,
    pipeline: &gst::Pipeline,
    sink: &gst_app::AppSink,
    stopped: &dyn Fn() -> bool,
) -> Result<Option<gst::Sample>, String> {
    let deadline = Instant::now() + PATIENCE;
    let bus = pipeline.bus().ok_or("no bus")?;
    let mut trouble = file::Trouble::new(path);
    loop {
        if stopped() {
            return Err("stopped".to_string());
        }
        let wait = gst::ClockTime::from_mseconds(100);
        if let Some(sample) = sink.try_pull_sample(wait) {
            return Ok(Some(sample));
        }
        if sink.is_eos() {
            return Ok(None);
        }
        while let Some(message) = bus.pop() {
            if let Some(e) = trouble.heard(&message) {
                return Err(e);
            }
        }
        if Instant::now() > deadline {
            return Err(format!("{}: no picture in time", path.display()));
        }
    }
}

/// Whether a frame on this pad can be read. One whose caps say nothing a frame is mapped by is
/// taken at its word.
fn opens(pad: &gst::Pad, buffer: &gst::BufferRef) -> bool {
    let info = pad
        .current_caps()
        .and_then(|caps| gst_video::VideoInfo::from_caps(&caps).ok());
    info.is_none_or(|info| {
        gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).is_ok()
    })
}

/// How early a frame may be and still be the one at a second, in seconds: less than a frame,
/// more than what a container rounds its times by.
const EARLY: f64 = 0.002;

/// Seconds into the file of a frame with this timestamp.
pub(super) fn in_file(segment: &gst::Segment, pts: Option<gst::ClockTime>) -> f64 {
    (segment.downcast_ref::<gst::ClockTime>())
        .and_then(|s| s.to_stream_time(pts))
        .map_or(0.0, |at| at.nseconds() as f64 / 1e9)
}
