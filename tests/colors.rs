// SPDX-License-Identifier: AGPL-3.0-or-later

//! What color a file's picture is, by every way a file is read: its converted copy, its poster,
//! the pictures along it and its preview. Each file is four flat patches made here, whose numbers
//! are worked out by hand from the standard the file says it keeps.

#[path = "common/media.rs"]
mod media;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use supersilvia::video::clip::{self, CODECS, Codec, Player, Settings, Transcode};
use supersilvia::video::look::{self, Kind};
use supersilvia::video::preview::Preview;
use supersilvia::video::{Delivery, png, strip};

const WIDTH: usize = 320;
const HEIGHT: usize = 240;
const FRAMES: u64 = 30;

/// Red, green and blue of a patch as a viewer sees it.
type Rgb = [u8; 3];

/// Four patches side by side, each of these Y, Cb and Cr, in ten bits.
type Patches = [[u16; 3]; 4];

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("supersilvia-colors-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// An encoder here that takes pictures of this format, or `None`, having said the test is skipped.
fn encoder(format: &str) -> Option<Codec> {
    gst::init().unwrap();
    let caps = format!("video/x-raw,format={format}").parse::<gst::Caps>();
    let caps = caps.unwrap();
    let found = Codec::probe().and_then(|_| {
        CODECS.iter().copied().filter(Codec::available).find(|c| {
            let encode = c.encode_chain();
            let element = encode.split(' ').next().unwrap();
            gst::ElementFactory::find(element).is_some_and(|f| f.can_sink_any_caps(&caps))
        })
    });
    if found.is_none() {
        eprintln!("no hardware encoder for {format} here; skipping");
    }
    found
}

/// A clip of the patches: P010 where it is `deep` and NV12 where it is not, whose caps say
/// `colorimetry` and whatever `more`.
fn file(path: &Path, codec: Codec, deep: bool, colorimetry: &str, more: &str, patches: Patches) {
    let format = if deep { "P010_10LE" } else { "NV12" };
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=src format=time caps=\"video/x-raw,format={format},width={WIDTH},\
         height={HEIGHT},framerate=30/1,interlace-mode=progressive,\
         colorimetry=(string){colorimetry}{more}\" ! {} ! mp4mux ! filesink location=\"{}\"",
        codec.encode_chain(),
        path.display()
    ));
    let pipeline = pipeline.unwrap().downcast::<gst::Pipeline>().unwrap();
    let src = pipeline.by_name("src").unwrap();
    let src = src.downcast::<gst_app::AppSrc>().unwrap();
    // As near to lossless as it goes: near black, two steps of a thousand that an encoder is off by
    // are ten of a color's 255, and it is what reads the file that is looked at.
    for element in pipeline.iterate_elements().into_iter().flatten() {
        for quantizer in ["qpi", "qpp"] {
            if element.has_property(quantizer) {
                element.set_property_from_str(quantizer, "1");
            }
        }
    }
    supersilvia::platform::video::one_display(&pipeline);
    supersilvia::platform::video::settle_before_eos(&pipeline);
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut bytes = Vec::new();
    let mut put = |value: u16| {
        if deep {
            bytes.extend((value << 6).to_le_bytes());
        } else {
            bytes.push((value / 4) as u8);
        }
    };
    let patch = |x: usize| patches[x * 4 / WIDTH];
    for _ in 0..HEIGHT {
        (0..WIDTH).for_each(|x| put(patch(x)[0]));
    }
    for _ in 0..HEIGHT / 2 {
        for x in (0..WIDTH).step_by(2) {
            put(patch(x)[1]);
            put(patch(x)[2]);
        }
    }
    for n in 0..FRAMES {
        let mut buffer = gst::Buffer::from_slice(bytes.clone());
        let at = |n: u64| gst::ClockTime::from_nseconds(n * 1_000_000_000 / 30);
        let b = buffer.get_mut().unwrap();
        b.set_pts(at(n));
        b.set_duration(at(n + 1) - at(n));
        src.push_buffer(buffer).unwrap();
    }
    src.end_of_stream().unwrap();
    media::stopped(&pipeline);
}

fn within<T>(what: &str, mut ask: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(answer) = ask() {
            return answer;
        }
        assert!(Instant::now() < deadline, "{what} in time");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The middle of each patch of a picture, the first `across` pixels of rows of `width`.
fn middles(rgba: &[u8], (width, across, height): (u32, u32, u32)) -> [Rgb; 4] {
    std::array::from_fn(|patch| {
        let x = across as usize * (patch * 2 + 1) / 8;
        let at = (height as usize / 2 * width as usize + x) * 4;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    })
}

/// The four patches of the file as each way of reading it has them. What a copy has is read by
/// a player that hands on the bytes and by the converter the copy's own tags drive.
fn seen(dir: &Path, source: &Path, codec: Codec) -> Vec<(&'static str, [Rgb; 4])> {
    let mut seen = Vec::new();
    let copy = dir.join("copy.mp4");
    let settings = Settings {
        short_side: 720,
        codec,
    };
    let job = Transcode::start(source.to_path_buf(), copy.clone(), settings);
    within("a copy", || job.result()).unwrap();
    for (name, path) in [("copy", copy.as_path()), ("original", source)] {
        let mut player = Player::open_with(path, Delivery::Rgba).unwrap();
        player.request(12);
        let (_, frame) = within("a frame", || player.latest());
        let size = (frame.width, frame.width, frame.height);
        seen.push((name, middles(frame.bytes().unwrap(), size)));
    }

    let poster = dir.join("poster.png");
    clip::write_poster(source, &poster).unwrap();
    let poster = png::read(&poster).unwrap();
    let size = (poster.width, poster.width, poster.height);
    seen.push(("poster", middles(&poster.rgba, size)));

    let shape = look::shape(source, Kind::Clip).unwrap().unwrap();
    let film = |copy: Option<&Path>| {
        let cache = dir.join(format!("cache-{}", copy.is_some()));
        std::fs::create_dir_all(&cache).unwrap();
        let (plan, image) =
            strip::at(&cache, source, (Kind::Clip, &shape), copy, &|| false).unwrap();
        middles(&image.rgba, (image.width, plan.tile.0, plan.tile.1))
    };
    seen.push(("strip", film(None)));
    seen.push(("strip of the copy", film(Some(&copy))));

    let preview = Preview::open(source.to_path_buf(), || {});
    let shown = within("a preview", || {
        let shown = preview.shown();
        assert_eq!(shown.error, None);
        shown.picture
    });
    let size = (shown.width, shown.width, shown.height);
    seen.push(("preview", middles(&shown.rgba, size)));
    preview.close();
    seen
}

/// Each way of reading the file gives `want`, to `by` steps in every color of every patch.
fn reads(name: &str, said: (bool, &str, &str), patches: Patches, want: [Rgb; 4], by: u8) {
    let Some(codec) = encoder(if said.0 { "P010_10LE" } else { "NV12" }) else {
        return;
    };
    let dir = scratch(name);
    let source = dir.join("clip.mp4");
    file(&source, codec, said.0, said.1, said.2, patches);
    for (way, got) in seen(&dir, &source, codec) {
        for (patch, (got, want)) in got.iter().zip(want).enumerate() {
            let off = got.iter().zip(want).map(|(a, b)| a.abs_diff(b)).max();
            assert!(
                off.unwrap() <= by,
                "{name}, {way}, patch {patch}: {got:?} and not {want:?}"
            );
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A gray card, reference white, BT.709's red at 50 nits and a skin of 80, 45 and 30, all as HDR has
/// them, are what SDR has of the same: `255 (n / 203)^(1/2.4)`, and white at 159 nits after
/// BT.2390's curve.
const HDR_SEEN: [Rgb; 4] = [
    [108, 108, 108],
    [230, 230, 230],
    [142, 0, 0],
    [173, 136, 115],
];

/// What a phone films by itself, HLG, comes out as BT.709 wherever it is shown.
#[test]
fn a_phones_hdr_is_seen_as_sdr_has_it() {
    let patches = [
        [397, 512, 512],
        [721, 512, 512],
        [259, 440, 649],
        [501, 464, 551],
    ];
    reads("hlg", (true, "bt2100-hlg", ""), patches, HDR_SEEN, 10);
}

/// So does HDR10, whether or not it says what it was graded on, or says what cannot be.
#[test]
fn hdr10_is_seen_as_sdr_has_it() {
    let patches = [
        [397, 512, 512],
        [573, 512, 512],
        [295, 453, 593],
        [451, 492, 528],
    ];
    let lit = |nits: u32| {
        format!(
            ",mastering-display-info=(string)35400:14600:8500:39850:6550:2300:15635:16450:{}:1",
            nits * 10_000
        )
    };
    for (name, more) in [
        ("pq", String::new()),
        ("pq-1000", lit(1000)),
        ("pq-of-3-nits", lit(3)),
    ] {
        reads(name, (true, "bt2100-pq", &more), patches, HDR_SEEN, 10);
    }
}

/// A file of eight bits that says it is PQ is believed, and is a picture and not black.
#[test]
fn eight_bits_that_say_pq_are_a_picture() {
    let patches = [
        [397, 512, 512],
        [573, 512, 512],
        [723, 512, 512],
        [940, 512, 512],
    ];
    let want = [[108; 3], [230; 3], [255; 3], [255; 3]];
    reads("pq-8", (false, "bt2100-pq", ""), patches, want, 10);
}

/// SDR of every matrix and range, whether or not all of it is said: mid gray, white, red and blue, by
/// each standard's own numbers for them.
#[test]
fn sdr_is_seen_as_it_is_whatever_its_matrix() {
    let want = [[128; 3], [255; 3], [254, 0, 0], [0, 0, 254]];
    let eight = |patches: [[u16; 3]; 4]| patches.map(|patch| patch.map(|value| value * 4));
    let bt601 = eight([
        [126, 128, 128],
        [235, 128, 128],
        [81, 90, 240],
        [41, 240, 110],
    ]);
    let bt709 = eight([
        [126, 128, 128],
        [235, 128, 128],
        [63, 102, 240],
        [32, 240, 118],
    ]);
    let full = eight([
        [128, 128, 128],
        [255, 128, 128],
        [54, 99, 255],
        [18, 255, 116],
    ]);
    for (name, said, patches) in [
        ("bt601", "bt601", bt601),
        ("bt709", "bt709", bt709),
        ("a-matrix-alone", "0:3:0:0", bt709),
        ("the-other-alone", "0:4:0:0", bt601),
        ("the-full-range", "1:3:5:1", full),
    ] {
        reads(name, (false, said, ""), patches, want, 6);
    }
    // BT.2020 without HDR: the same gray and white, and BT.709's red and a skin at 50 nits of 203.
    let wide = [
        [504, 512, 512],
        [940, 512, 512],
        [284, 440, 639],
        [556, 465, 552],
    ];
    let want = [[128; 3], [255; 3], [142, 0, 0], [173, 136, 115]];
    reads("bt2020", (true, "bt2020-10", ""), wide, want, 6);
}
