// SPDX-License-Identifier: AGPL-3.0-or-later

//! What comes out of an MP3 or an AAC file before its sound does.
//!
//! Both are cut into frames that overlap, so an encoder begins before the sound, and what it began
//! with is decoded with the rest: some twenty milliseconds that nobody recorded. An MP4 can say how
//! much of it to pass over. Most other files say nothing, and two decoders are out by an amount of
//! their own. [`settle`] has each sample come out at the time it has in the sound.

use gstreamer as gst;
use gstreamer::prelude::*;

/// Samples of an MP3 before its sound: the 576 that LAME begins with, as most encoders do to within
/// a millisecond, and the 529 that every decoder is behind by.
const MP3: f64 = 576.0 + 529.0;

/// Samples of an AAC frame. No sound begins before the second: the first is made with half a frame
/// that is not there.
const AAC: f64 = 1024.0;

/// Seconds that FDK's AAC decoder is behind by, which is how far ahead its limiter looks.
const FDK: f64 = 0.015;

/// How many samples a second `caps` has, where it is AAC and where it is MP3.
fn rates(caps: &gst::CapsRef) -> (Option<f64>, Option<f64>) {
    let kind = caps.structure(0).filter(|s| s.name() == "audio/mpeg");
    let number = |name| kind.and_then(|s| s.get::<i32>(name).ok());
    let rate = number("rate").filter(|rate| *rate > 0).map(f64::from);
    match (number("mpegversion"), number("layer")) {
        (Some(2 | 4), _) => (rate, None),
        (Some(1), Some(3)) => (None, rate),
        _ => (None, None),
    }
}

/// Whether `packet`, the first at `pad`, is before the start of its file: the file then says where
/// its sound begins.
fn is_before(pad: &gst::Pad, packet: &gst::Buffer) -> bool {
    let segment = pad.sticky_event::<gst::event::Segment>(0);
    let running = segment
        .as_ref()
        .and_then(|event| event.segment().downcast_ref::<gst::ClockTime>())
        .and_then(|segment| segment.to_running_time_full(packet.pts()?));
    matches!(running, Some(gst::Signed::Negative(_)))
}

/// Have every sound decoder that `pipeline` comes to hold hand over each sample at the time it has
/// in the sound, so that what an encoder began with is before the start of the file.
pub(super) fn settle(pipeline: &gst::Pipeline) {
    let sound = gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_AUDIO;
    pipeline.connect_deep_element_added(move |_, _, element| {
        let pads = (element.static_pad("sink"), element.static_pad("src"));
        let decoder = element.factory().filter(|f| f.has_type(sound));
        let (Some(decoder), (Some(packets), Some(samples))) = (decoder, pads) else {
            return;
        };
        let own = if decoder.name() == "fdkaacdec" {
            FDK
        } else {
            0.0
        };
        packets.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            if let (Some(packet), Some(caps)) = (info.buffer(), pad.current_caps()) {
                let begun = match rates(&caps) {
                    _ if is_before(pad, packet) => 0.0,
                    (Some(aac), _) => AAC / aac,
                    (_, Some(mp3)) => MP3 / mp3,
                    _ => 0.0,
                };
                samples.set_offset(((begun + own) * -1e9) as i64);
            }
            gst::PadProbeReturn::Remove
        });
        if decoder.name() == "faad" {
            packets.add_probe(gst::PadProbeType::BUFFER, late);
        }
    });
}

/// Have the packet in `info` say it is a frame later. FAAD hands over nothing for the first packet
/// and gives each frame the time of the packet before its own.
fn late(pad: &gst::Pad, info: &mut gst::PadProbeInfo) -> gst::PadProbeReturn {
    let rate = pad.current_caps().and_then(|caps| rates(&caps).0);
    if let (Some(gst::PadProbeData::Buffer(packet)), Some(rate)) = (&mut info.data, rate) {
        let frame = packet
            .duration()
            .unwrap_or_else(|| gst::ClockTime::from_nseconds((AAC / rate * 1e9) as u64));
        let at = packet.pts().map(|at| at + frame);
        packet.make_mut().set_pts(at);
    }
    gst::PadProbeReturn::Ok
}
