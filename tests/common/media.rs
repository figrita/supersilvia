// SPDX-License-Identifier: AGPL-3.0-or-later

//! The media tests make for themselves, and the sound of what the app made of it. A test file takes
//! it with `#[path = "common/media.rs"] mod media;`.

#![allow(dead_code)]

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::path::Path;
use supersilvia::video::clip::Codec;

/// The samples a second of every sound here.
pub const RATE: usize = 48_000;

/// Play `pipeline` through to its end.
pub fn ended(pipeline: &gst::Element) {
    supersilvia::platform::video::one_display(pipeline);
    pipeline.set_state(gst::State::Playing).unwrap();
    stopped(pipeline);
}

/// Wait for a pipeline that is playing to come to its end, and stop it.
pub fn stopped(pipeline: &impl IsA<gst::Element>) {
    let end = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(120),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    let end = end.expect("it ends");
    assert!(matches!(end.view(), gst::MessageView::Eos(_)), "{end:?}");
}

/// Play the pipeline of this description through to its end.
pub fn made(description: &str) {
    gst::init().unwrap();
    ended(&gst::parse::launch(description).unwrap());
}

/// A video of a ball that moves, at 30 frames a second, so each frame is a picture of its own.
pub fn film(path: &Path, codec: &Codec, frames: u32, (width, height): (u32, u32)) {
    made(&format!(
        "videotestsrc pattern=ball num-buffers={frames} \
         ! video/x-raw,width={width},height={height},framerate=30/1 ! videoconvert \
         ! {} ! mp4mux ! filesink location=\"{}\"",
        codec.encode_chain(),
        path.display()
    ));
}

/// A sound of these samples, left and right.
pub fn wav(path: &Path, samples: impl Iterator<Item = [i16; 2]>) {
    let data: Vec<u8> = samples.flatten().flat_map(i16::to_le_bytes).collect();
    let size = data.len() as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 4).to_le_bytes());
    wav.extend(b"\x04\0\x10\0data");
    wav.extend(size.to_le_bytes());
    wav.extend(data);
    std::fs::write(path, wav).unwrap();
}

/// Sample `i` of a note `loud` of full, on both sides.
pub fn note(i: usize, hertz: f64, loud: f64) -> [i16; 2] {
    let at = std::f64::consts::TAU * hertz * i as f64 / RATE as f64;
    [(at.sin() * loud * 32_767.0) as i16; 2]
}

/// The sound of `file` as a player hears it: each side.
pub fn heard(file: &Path) -> [Vec<f32>; 2] {
    let pipeline = gst::parse::launch(
        "filesrc name=file ! qtdemux name=demux demux.audio_0 ! queue ! decodebin \
         ! audioconvert ! audioresample \
         ! audio/x-raw,format=F32LE,channels=2,rate=48000,layout=interleaved \
         ! appsink name=sink sync=false",
    )
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let source = pipeline.by_name("file").unwrap();
    source.set_property("location", file);
    let sink = pipeline.by_name("sink").unwrap();
    let sink = sink.downcast::<gst_app::AppSink>().unwrap();
    supersilvia::platform::video::one_display(&pipeline);
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut sides = [Vec::new(), Vec::new()];
    while let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_seconds(10)) {
        let map = sample.buffer().unwrap().map_readable().unwrap();
        for (i, word) in map.as_chunks::<4>().0.iter().enumerate() {
            sides[i % 2].push(f32::from_le_bytes(*word));
        }
    }
    assert!(sink.is_eos(), "{} has a sound", file.display());
    pipeline.set_state(gst::State::Null).unwrap();
    sides
}

/// The highest sample of `sound`.
pub fn loudest(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |most, s| most.max(s.abs()))
}
