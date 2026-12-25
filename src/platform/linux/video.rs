// SPDX-License-Identifier: AGPL-3.0-or-later

//! Video on Linux: V4L2 for a camera, VA-API or NVENC for the hardware codecs, and DMA-BUF
//! for a frame that reaches the GPU without a copy.
//!
//! **Whether the GPU can import a DMA-BUF is the renderer's to say.** The question needs the
//! renderer's device, which only `render/dmabuf.rs` is served, so [`dmabuf_imports`] and
//! [`dmabuf_caps`] ask it — the one edge out of the pure modules' reach that
//! `tests/rules.rs` steps over, named there by both files.

use crate::nodes::{DmaBuf, Frame, Pixels};
use crate::platform::Head;
use crate::video::clip::{Codec, NVENC};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_allocators::DmaBufMemory;
use gstreamer_video as gst_video;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------------------ cameras

/// A camera is saved by its device path, which a menu shows as it is.
pub const NAMED_CAMERAS: bool = false;

/// Every V4L2 capture device GStreamer can see, as `(path, name)`, in probe order.
pub fn capture_devices() -> Vec<(String, String)> {
    crate::platform::devices("Video/Source", |d| {
        let props = d.properties()?;
        let path = v4l2_path(&props)?;
        let name = props
            .get::<String>("api.v4l2.cap.card")
            .unwrap_or_else(|_| d.display_name().to_string());
        Some((path, name))
    })
}

/// A listed device's V4L2 node. The V4L2 provider calls it `device.path`; PipeWire's calls it
/// `api.v4l2.path`, and where both are installed GStreamer lists PipeWire's and hides the
/// other. PipeWire's also carries the card's own name as `api.v4l2.cap.card`, which is the
/// name the V4L2 provider would have listed, where its display name is only the product ID.
fn v4l2_path(props: &gst::StructureRef) -> Option<String> {
    props
        .get::<String>("device.path")
        .or_else(|_| props.get::<String>("api.v4l2.path"))
        .ok()
}

/// The formats and sizes the V4L2 device at `path` offers, raw and JPEG, from the device
/// monitor's listing. `None` where the monitor does not list it, which it does not where udev
/// is out of reach.
pub fn device_caps(path: &str) -> Option<gst::Caps> {
    gst::init().ok()?;
    // Ours before any monitor loads a system's NDI plugin in its place: see `video::ndi`.
    let _ = crate::video::ndi::register();
    let monitor = gst::DeviceMonitor::new();
    monitor.add_filter(Some("Video/Source"), None);
    monitor.start().ok()?;
    let caps = monitor.devices().iter().find_map(|d| {
        let props = d.properties()?;
        let listed = v4l2_path(&props)?;
        if listed == path { d.caps() } else { None }
    });
    monitor.stop();
    caps
}

/// The first device that can actually capture.
///
/// The device monitor answers only where udev is reachable, which inside a container it
/// often is not. Then every `/dev/video*` is tried in order: a webcam exposes a metadata
/// node beside its capture node, and a loopback or virtual camera is output-only, so the
/// only reliable question is whether `v4l2src` will open it.
pub fn first_capture_device() -> Option<String> {
    let mut devices = capture_devices();
    // Probe order is not device order; the lowest-numbered node is the least surprising.
    devices.sort();
    if let Some((path, _)) = devices.into_iter().next() {
        return Some(path);
    }
    let mut nodes: Vec<String> = std::fs::read_dir("/dev")
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with("video").then(|| format!("/dev/{name}"))
        })
        .collect();
    nodes.sort_by_key(|p| {
        p.trim_start_matches("/dev/video")
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });
    nodes.into_iter().find(|p| can_capture(p))
}

/// Does `v4l2src` accept this node as a capture device? Reaching `Ready` is enough to open
/// it and read its capabilities without starting a stream.
fn can_capture(path: &str) -> bool {
    let Ok(src) = gst::ElementFactory::make("v4l2src")
        .property("device", path)
        .build()
    else {
        return false;
    };
    let ok = src.set_state(gst::State::Ready).is_ok();
    let _ = src.set_state(gst::State::Null);
    ok
}

/// The source element for a V4L2 device node, `/dev/video` and its number. Any other name is
/// refused.
pub fn device_element(path: &str) -> Result<Head, String> {
    let number = path.strip_prefix("/dev/video").unwrap_or_default();
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{path:?} is not a camera"));
    }
    Ok(Head::on("v4l2src name=device", "device", path))
}

/// Have `decodebin` decode JPEG with `vajpegdec` where the element exists.
///
/// An MJPEG webcam's every frame is a JPEG, and `jpegdec` decodes it on one CPU thread.
/// `vajpegdec` decodes on the video engine, but its rank is none, so decodebin never
/// considers it. Raising the rank would reach every decodebin in the process — a poster
/// of a progressive JPEG the video engine cannot decode among them — so the preference is
/// this pipeline's alone: once `jpegparse` has said what the stream is, the decoder list
/// decodebin is about to try gets `vajpegdec` at its head, and `jpegdec` stays behind it
/// for a stream it refuses.
pub fn prefer_hardware_jpeg(decodebin: &gst::Element) {
    let Some(va) = gst::ElementFactory::find("vajpegdec") else {
        return;
    };
    decodebin.connect("autoplug-sort", false, move |args| {
        // Null is "no opinion": decodebin keeps its own order.
        let none = None::<gst::glib::ValueArray>.to_value();
        let caps = args.get(2).and_then(|v| v.get::<gst::Caps>().ok());
        let factories = args
            .get(3)
            .and_then(|v| v.get::<gst::glib::ValueArray>().ok());
        let (Some(caps), Some(factories)) = (caps, factories) else {
            return Some(none);
        };
        if !caps.iter().any(|s| s.name() == "image/jpeg") || !va.can_sink_all_caps(&caps) {
            return Some(none);
        }
        let mut order = gst::glib::ValueArray::new([va.to_value()]);
        for f in factories.iter() {
            if f.get::<gst::ElementFactory>().ok().as_ref() != Some(&va) {
                order.append(f.clone());
            }
        }
        Some(order.to_value())
    });
}

// ------------------------------------------------------------------------------- codecs

/// The hardware codecs a clip's cache may be written with, in order of preference. The VA
/// elements come first because that is what Mesa exposes on AMD and Intel; the `nv` ones are
/// NVIDIA's own plugin. `nvcudah264enc` and `nvcudah265enc` are GStreamer 1.24's second NVENC
/// encoders, on the presets every NVIDIA driver serves, and follow the older `nvh264enc` and
/// `nvh265enc`, which a newer driver refuses; from GStreamer 1.26 those two names are the newer
/// encoders themselves.
pub const CODECS: &[Codec] = &[
    Codec {
        name: "h264",
        encoder: "vah264enc",
        plugin: "va",
        decoder: "vah264dec",
        parser: "h264parse",
        intra: "key-int-max=1 rate-control=cqp",
        delivery: "rate-control=cqp",
    },
    Codec {
        name: "h265",
        encoder: "vah265enc",
        plugin: "va",
        decoder: "vah265dec",
        parser: "h265parse",
        intra: "key-int-max=1 rate-control=cqp",
        delivery: "rate-control=cqp",
    },
    Codec {
        name: "av1",
        encoder: "vaav1enc",
        plugin: "va",
        decoder: "vaav1dec",
        parser: "av1parse",
        intra: "key-int-max=1 rate-control=cqp",
        delivery: "rate-control=cqp",
    },
    NVENC[0],
    NVENC[1],
    NVENC[2],
    NVENC[3],
    NVENC[4],
];

/// What a status line names when [`CODECS`] has nothing this machine can run.
pub const CODEC_HINT: &str = "VA-API (Mesa) or NVENC";

/// Nothing: the VA-API and NVENC codecs drain every frame they hold at the end of a stream.
pub fn settle_before_eos(_pipeline: &gst::Pipeline) {}

// ----------------------------------------------------------------------------- DMA-BUF

/// The DRM format `vapostproc` will export RGBA as on this machine, with the modifier the
/// driver chose, as a caps string — or `None` where the element or the format is missing.
///
/// Read from the element's own pad template, because the modifier is the GPU's tiling and
/// differs by vendor and generation; asking for a linear layout would make the video engine
/// untile every frame.
pub fn dmabuf_format() -> Option<String> {
    gst::init().ok()?;
    let factory = gst::ElementFactory::find("vapostproc")?;
    let template = factory
        .static_pad_templates()
        .into_iter()
        .find(|t| t.direction() == gst::PadDirection::Src)?;
    let caps = template.caps();
    for s in caps.iter() {
        if !s.name().starts_with("video/x-raw") {
            continue;
        }
        let Ok(list) = s.get::<gst::List>("drm-format") else {
            continue;
        };
        for v in list.iter() {
            let Ok(f) = v.get::<String>() else { continue };
            // RGBA in memory order first, then the byte-swapped one the device still imports.
            if f.starts_with("AB24:") || f.starts_with("AR24:") {
                return Some(f);
            }
        }
    }
    None
}

/// Can a decoded clip reach the GPU as DMA-BUFs here: `vapostproc` exports a format, and
/// the renderer's device imports one.
pub fn clip_dmabuf() -> bool {
    dmabuf_format().is_some() && dmabuf_imports()
}

/// Can the renderer's device import a DMA-BUF at all. False before there is a renderer.
pub fn dmabuf_imports() -> bool {
    crate::render::dmabuf::imports()
}

/// The conversion that exports a decoder's or a camera's frames as RGBA DMA-BUFs, up to the
/// sink: `vapostproc` on the video engine, in the format [`dmabuf_format`] read. `None`
/// where there is none.
pub fn dmabuf_chain() -> Option<String> {
    Some(format!(
        "vapostproc ! video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format={}",
        dmabuf_format()?
    ))
}

/// Hand `pipeline` the one VA-API display the process has.
///
/// A pipeline that is handed none opens its own and closes it as it ends. Intel's driver has some
/// things of every display in one place, and frees them when any display is closed without
/// waiting for the others: a decoder closed as another opened took the process down, about once in
/// a thousand. This one is never closed. It is the display of the elements named for no device, and
/// those of a second GPU still open their own.
pub fn one_display(pipeline: &impl IsA<gst::Element>) {
    static DISPLAY: OnceLock<Option<gst::Context>> = OnceLock::new();
    if let Some(display) = DISPLAY.get_or_init(open_display) {
        pipeline.set_context(display);
    }
}

/// A VA-API display, as the first element that hands on the one it has opened gives it: a decoder
/// does and a mixer does not. `None` where there is none.
fn open_display() -> Option<gst::Context> {
    let named = |f: gst::PluginFeature| f.downcast::<gst::ElementFactory>().ok();
    let elements = gst::Registry::get().features_by_plugin("va");
    let elements = elements.into_iter().filter_map(named);
    let mut elements = elements.filter(|f| !f.name().contains("renderD"));
    elements.find_map(|element| {
        let pipeline = gst::Pipeline::new();
        pipeline.add(&element.create().build().ok()?).ok()?;
        let _ = pipeline.set_state(gst::State::Ready);
        let bus = pipeline.bus()?;
        let said = bus.iter().find_map(|message| match message.view() {
            gst::MessageView::HaveContext(have) => Some(have.context()),
            _ => None,
        });
        let _ = pipeline.set_state(gst::State::Null);
        said.filter(|context| context.context_type() == "gst.va.display.handle")
    })
}

/// Nothing: the frames a zero-copy pipeline makes need no device handed to it here.
pub fn dmabuf_context(_pipeline: &gst::Pipeline) {}

/// The DMA-BUF caps a screen cast's appsink accepts: the RGB formats and tilings the
/// renderer's device imports. `None` where nothing is importable here — there is no renderer
/// yet, or none of its formats is one this reads.
pub fn dmabuf_caps() -> Option<gst::Caps> {
    let formats: Vec<String> = crate::render::dmabuf::importable_here()
        .into_iter()
        .map(|(fourcc, modifier)| gst_video::dma_drm_fourcc_to_string(fourcc, modifier).into())
        .collect();
    if formats.is_empty() {
        return None;
    }
    Some(
        gst::Caps::builder("video/x-raw")
            .features([gstreamer_allocators::CAPS_FEATURE_MEMORY_DMABUF])
            .field("format", "DMA_DRM")
            .field("drm-format", gst::List::new(formats))
            .build(),
    )
}

/// A sample in DMA-BUF memory as a `Frame`: the descriptor, its format and tiling, and the
/// buffer held behind it so the memory stays valid for as long as the frame does. `None`
/// where the sample's caps are not DMA-BUF caps, and the caller maps it as bytes.
pub fn dmabuf_frame(caps: &gst::CapsRef, buffer: &gst::BufferRef) -> Option<Result<Frame, String>> {
    gst_video::is_dma_drm_caps(caps).then(|| described(caps, buffer))
}

/// The descriptor behind a sample whose caps say DMA-BUF.
fn described(caps: &gst::CapsRef, buffer: &gst::BufferRef) -> Result<Frame, String> {
    let drm = gst_video::VideoInfoDmaDrm::from_caps(caps).map_err(|e| e.to_string())?;
    let mem = buffer.peek_memory(0);
    let dma = mem
        .downcast_memory_ref::<DmaBufMemory>()
        .ok_or("DMA_DRM caps on memory that is not a DMA-BUF")?;
    // The stride and offset travel in the meta, not the caps; that is why the sink has to
    // advertise it.
    let (stride, offset) = if let Some(m) = buffer.meta::<gst_video::VideoMeta>() {
        (m.stride()[0] as u32, m.offset()[0] as u32)
    } else {
        let info = drm.to_video_info().map_err(|e| e.to_string())?;
        (info.stride()[0] as u32, 0)
    };
    let buf = DmaBuf {
        fd: dma.fd(),
        fourcc: drm.fourcc(),
        modifier: drm.modifier(),
        stride,
        offset: offset + mem.offset() as u32,
        keep: Arc::new(buffer.to_owned()),
        refused: None,
    };
    written(&buf);
    Ok(Frame {
        width: drm.width(),
        height: drm.height(),
        pixels: Pixels::DmaBuf(buf),
    })
}

/// Wait until the GPU has written `buf`, on the thread of the pipeline that hands it on.
///
/// `vapostproc` and a compositor hand a buffer on as soon as its writes are queued, and a
/// Vulkan driver need not wait for them: on RADV a frame was drawn with the picture its buffer
/// held before, a few frames off. The kernel keeps the writes' fences on the buffer, and a poll
/// for reading is ready once they have passed, a millisecond or so where they had not.
/// A GPU that takes longer than [`WRITTEN_WITHIN`] is hung, and the frame goes on as it is.
fn written(buf: &DmaBuf) {
    use rustix::event::{PollFd, PollFlags, poll};
    let Some(fd) = crate::render::dmabuf::descriptor(buf) else {
        return;
    };
    let deadline = Instant::now() + WRITTEN_WITHIN;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let left = rustix::time::Timespec::try_from(left).ok();
        match poll(
            &mut [PollFd::from_borrowed_fd(fd, PollFlags::IN)],
            left.as_ref(),
        ) {
            Err(rustix::io::Errno::INTR) => {}
            Ok(0) => return log::warn!("a video frame's writes did not finish in time"),
            Err(e) => return log::warn!("a video frame's writes could not be waited for: {e}"),
            Ok(_) => return,
        }
    }
}

/// How long a frame's writes are waited for.
const WRITTEN_WITHIN: Duration = Duration::from_secs(1);

#[cfg(test)]
mod tests {
    use super::*;

    /// Only prints. Whether a camera exists is a fact about the machine, not the code.
    #[test]
    fn capture_devices_can_be_listed() {
        for (path, name) in capture_devices() {
            println!("{path}: {name}");
        }
        println!("first capture device: {:?}", first_capture_device());
    }

    /// Either provider's name for the node is read: V4L2's own, and PipeWire's, which hides
    /// V4L2's where both are installed.
    #[test]
    fn a_device_path_is_read_from_either_provider() {
        gst::init().unwrap();
        let v4l2 = gst::Structure::builder("v4l2deviceprovider")
            .field("device.path", "/dev/video1")
            .build();
        let pipewire = gst::Structure::builder("pipewire-proplist")
            .field("api.v4l2.path", "/dev/video1")
            .field("object.path", "v4l2:/dev/video1")
            .build();
        let neither = gst::Structure::builder("pipewire-proplist").build();
        assert_eq!(v4l2_path(&v4l2).as_deref(), Some("/dev/video1"));
        assert_eq!(v4l2_path(&pipewire).as_deref(), Some("/dev/video1"));
        assert_eq!(v4l2_path(&neither), None);
    }

    /// Elements of the GPU's video engine opened and closed on eight threads at once, a few
    /// thousand times. Each on a display of its own, Intel's driver does not live through it.
    #[test]
    fn video_engines_open_and_close_at_once() {
        gst::init().unwrap();
        if gst::ElementFactory::find("vapostproc").is_none() {
            eprintln!("no VA-API here; skipping");
            return;
        }
        assert!(open_display().is_some());
        std::thread::scope(|threads| {
            for _ in 0..8 {
                threads.spawn(|| {
                    for _ in 0..500 {
                        let pipeline = gst::Pipeline::new();
                        one_display(&pipeline);
                        let element = gst::ElementFactory::make("vapostproc").build().unwrap();
                        pipeline.add(&element).unwrap();
                        pipeline.set_state(gst::State::Ready).unwrap();
                        pipeline.set_state(gst::State::Null).unwrap();
                    }
                });
            }
        });
    }
}
