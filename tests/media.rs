// SPDX-License-Identifier: AGPL-3.0-or-later

//! Media as strangers bring it: a phone's uneven and upright clips, pictures that claim more
//! than they hold, and playlists named as clips. Every file is made here, and the only
//! network is a listener of the test's own on 127.0.0.1.
//!
//! The tests take turns: two of them read what the whole process does.

use emath::Pos2;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use supersilvia::audio::Track;
use supersilvia::graph::{NodeId, PortRef};
use supersilvia::nodes::Frame;
use supersilvia::video::Delivery;
use supersilvia::video::clip::{self, Codec, Player, Settings, Transcode};
use supersilvia::{App, Command};

static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("supersilvia-media-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn codec() -> Option<Codec> {
    let codec = Codec::probe();
    if codec.is_none() {
        eprintln!("no hardware codec pair here; skipping");
    }
    codec
}

const WIDTH: usize = 320;
const HEIGHT: usize = 240;
/// Bits of a frame's number, a white or a black stripe each, the lowest on the left.
const BITS: usize = 8;

/// A clip whose frame `n` is shown from `times[n]` milliseconds and has `n` written across it
/// in stripes, with the orientation tag a phone writes, if one is given.
fn striped(path: &Path, codec: Codec, times: &[u64], orientation: Option<&str>) {
    gst::init().unwrap();
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=src format=time caps=video/x-raw,format=I420,width={WIDTH},height={HEIGHT},\
         framerate=0/1 ! videoconvert ! {} ! mp4mux name=mux ! filesink location=\"{}\"",
        codec.encode_chain(),
        path.display()
    ))
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let src = pipeline
        .by_name("src")
        .unwrap()
        .downcast::<gst_app::AppSrc>()
        .unwrap();
    supersilvia::platform::video::one_display(&pipeline);
    pipeline.set_state(gst::State::Playing).unwrap();
    for (n, ms) in times.iter().enumerate() {
        let until = times.get(n + 1).copied().unwrap_or(ms + 33);
        let mut bytes = vec![128u8; WIDTH * HEIGHT * 3 / 2];
        for (i, luma) in bytes[..WIDTH * HEIGHT].iter_mut().enumerate() {
            let bit = (i % WIDTH) * BITS / WIDTH;
            *luma = if n >> bit & 1 == 1 { 235 } else { 16 };
        }
        let mut buffer = gst::Buffer::from_mut_slice(bytes);
        let b = buffer.get_mut().unwrap();
        b.set_pts(gst::ClockTime::from_mseconds(*ms));
        b.set_duration(gst::ClockTime::from_mseconds(until - ms));
        if n == 0
            && let Some(orientation) = orientation
        {
            // Before the first buffer, once the pad has said what stream this is.
            let mut tags = gst::TagList::new();
            tags.get_mut()
                .unwrap()
                .add::<gst::tags::ImageOrientation>(&orientation, gst::TagMergeMode::Replace);
            let mux = pipeline.by_name("mux").unwrap();
            let pad = mux
                .pads()
                .into_iter()
                .find(|p| p.direction() == gst::PadDirection::Sink);
            let tagged = std::sync::atomic::AtomicBool::new(false);
            pad.unwrap()
                .add_probe(gst::PadProbeType::BUFFER, move |pad, _| {
                    if !tagged.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        pad.send_event(gst::event::Tag::new(tags.clone()));
                    }
                    gst::PadProbeReturn::Ok
                });
        }
        src.push_buffer(buffer).unwrap();
    }
    src.end_of_stream().unwrap();
    let end = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(60),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    let end = end.expect("encoded in time");
    assert!(!matches!(end.view(), gst::MessageView::Error(_)), "{end:?}");
}

/// The number written across a frame.
fn number(frame: &Frame) -> usize {
    let bytes = frame.bytes().expect("RGBA was asked for");
    let row = frame.height as usize / 2 * frame.width as usize;
    (0..BITS)
        .filter(|bit| {
            let x = (2 * bit + 1) * frame.width as usize / (2 * BITS);
            bytes[(row + x) * 4] > 128
        })
        .map(|bit| 1 << bit)
        .sum()
}

fn prepare(source: &Path, dest: &Path, codec: Codec) -> Result<PathBuf, String> {
    let settings = Settings {
        short_side: 1080,
        codec,
    };
    let job = Transcode::start(source.to_path_buf(), dest.to_path_buf(), settings);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(result) = job.result() {
            return result;
        }
        assert!(Instant::now() < deadline, "the clip was never prepared");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The frame delivered as `index`, or a panic saying which came instead.
fn arrives(player: &mut Player, index: u64) -> std::sync::Arc<Frame> {
    player.request(index);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last = None;
    while Instant::now() < deadline {
        if let Some((got, frame)) = player.latest() {
            if got == index {
                return frame;
            }
            last = Some(got);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!(
        "frame {index} never arrived: {last:?} did, {:?}",
        player.error()
    );
}

/// Seconds of processor time this process has used.
#[cfg(target_os = "linux")]
fn processor() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<&str> = stat.rsplit(") ").next().unwrap().split(' ').collect();
    (fields[11].parse::<f64>().unwrap() + fields[12].parse::<f64>().unwrap()) / 100.0
}

/// Thirty frames a second with one in seventeen missing, as a phone drops them.
fn dropped() -> Vec<u64> {
    (0..170u64)
        .filter(|i| i % 17 != 16)
        .map(|i| i * 100 / 3)
        .collect()
}

/// Half at thirty frames a second, then half at twenty, as a phone does going into the dark.
fn darkening() -> Vec<u64> {
    let bright = (0..60u64).map(|i| i * 100 / 3);
    bright.chain((0..60u64).map(|i| 2_000 + i * 50)).collect()
}

/// Sixty frames a second, a millisecond early or late.
fn jittered() -> Vec<u64> {
    (0..120u64)
        .map(|i| i * 50 / 3 + [0, 1, 2, 1, 0][i as usize % 5])
        .collect()
}

/// **A clip with an uneven frame rate plays every frame it has.** Each index of the prepared
/// clip arrives, in order and out of it; every source frame is among them, never one out of
/// order; and preparing it twice shows the same.
#[test]
fn an_uneven_clip_plays_every_frame() {
    let _turn = turn();
    let Some(codec) = codec() else { return };
    let dir = scratch("uneven");
    for (name, times, fps) in [
        ("dropped", dropped(), 30.0),
        ("darkening", darkening(), 30.0),
        ("jittered", jittered(), 60.0),
    ] {
        let source = dir.join(format!("{name}.mp4"));
        striped(&source, codec, &times, None);
        let mut runs = Vec::new();
        for run in 0..2 {
            let prepared = prepare(&source, &dir.join(format!("{name}-{run}-out.mp4")), codec);
            let mut player = Player::open_with(&prepared.unwrap(), Delivery::Rgba).unwrap();
            let info = player.info();
            assert!((info.fps - fps).abs() < 0.01, "{name}: {info:?}");
            let shown: Vec<usize> = (0..info.frames)
                .map(|i| number(&arrives(&mut player, i)))
                .collect();
            for i in [info.frames - 1, 3, info.frames / 2, 16, 15, 0] {
                assert_eq!(
                    number(&arrives(&mut player, i)),
                    shown[i as usize],
                    "{name}: {i}"
                );
            }
            assert!(shown.is_sorted(), "{name}: {shown:?}");
            let missing: Vec<usize> = (0..times.len()).filter(|n| !shown.contains(n)).collect();
            assert_eq!(missing, Vec::<usize>::new(), "{name}: {shown:?}");
            // A frame stands within one frame of where the source has it.
            for (i, n) in shown.iter().enumerate() {
                let off = i as f64 / fps - times[*n] as f64 / 1000.0;
                let held = times
                    .get(n + 1)
                    .map_or(0.1, |t| (t - times[*n]) as f64 / 1000.0);
                assert!(
                    off > -1.1 / fps && off < held + 0.1 / fps,
                    "{name}: {n} is {off} s off"
                );
            }
            assert_eq!(player.error(), None);
            runs.push(shown);
        }
        assert_eq!(runs[0], runs[1], "{name}: the same film twice");
    }
}

/// A frame a file does not hold is answered once with the one nearest it, and the worker rests:
/// asked of a clip still in its own uneven timing, as a poster asks.
#[test]
fn a_frame_that_is_not_there_is_answered_and_let_be() {
    let _turn = turn();
    let Some(codec) = codec() else { return };
    let dir = scratch("absent");
    let source = dir.join("dropped.mp4");
    striped(&source, codec, &dropped(), None);
    let mut player = Player::open_with(&source, Delivery::Rgba).unwrap();
    let frames = player.info().frames;
    let first: Vec<usize> = (0..frames)
        .map(|i| number(&arrives(&mut player, i)))
        .collect();
    let again: Vec<usize> = (0..frames)
        .rev()
        .map(|i| number(&arrives(&mut player, i)))
        .collect();
    assert!(first.iter().eq(again.iter().rev()), "{first:?}\n{again:?}");
    #[cfg(target_os = "linux")]
    for index in [16, 33, 50] {
        player.request(index);
        std::thread::sleep(Duration::from_millis(300));
        let before = processor();
        std::thread::sleep(Duration::from_millis(700));
        let used = processor() - before;
        assert!(used < 0.2, "holding frame {index} used {used} s of 0.7");
    }
}

/// A clip filmed upright, which its file holds lying down with a note to turn it, stands
/// upright when it is prepared, and so does its poster.
#[test]
fn a_clip_filmed_upright_stands_upright() {
    let _turn = turn();
    let Some(codec) = codec() else { return };
    let dir = scratch("upright");
    let times: Vec<u64> = (0..45u64).map(|i| i * 100 / 3).collect();
    for (tag, size) in [
        ("rotate-90", (240, 320)),
        ("rotate-180", (320, 240)),
        ("rotate-270", (240, 320)),
    ] {
        let source = dir.join(format!("{tag}.mp4"));
        striped(&source, codec, &times, Some(tag));
        let info = clip::discover(&source).unwrap();
        assert_eq!((info.width, info.height), size, "{tag}");

        let prepared = prepare(&source, &dir.join(format!("{tag}-out.mp4")), codec).unwrap();
        let mut player = Player::open_with(&prepared, Delivery::Rgba).unwrap();
        let info = player.info();
        assert_eq!(
            (info.width, info.height, info.frames),
            (size.0, size.1, 45),
            "{tag}"
        );
        let frame = arrives(&mut player, 30);
        assert_eq!((frame.width, frame.height), size, "{tag}");
        upright(tag, frame.width, frame.bytes().unwrap(), 30);

        let poster = dir.join(format!("{tag}.png"));
        clip::write_poster(&source, &poster).unwrap();
        let poster = supersilvia::video::png::read(&poster).unwrap();
        assert_eq!((poster.width, poster.height), size, "{tag}");
        upright(tag, poster.width, &poster.rgba, 30);
    }
}

/// A clip this machine has no decoder for says which one it wants.
#[test]
fn a_clip_with_no_decoder_names_it() {
    let _turn = turn();
    let Some(codec) = codec() else { return };
    let dir = scratch("codec");
    let source = dir.join("odd.mp4");
    striped(&source, codec, &[0, 33, 67], None);
    let mut bytes = std::fs::read(&source).unwrap();
    let at = (0..bytes.len() - 4)
        .rfind(|i| {
            [b"avc1", b"hvc1", b"hev1", b"av01"]
                .iter()
                .any(|c| bytes[*i..].starts_with(*c))
        })
        .expect("the codec's name in the file");
    bytes[at..at + 4].copy_from_slice(b"zq7x");
    std::fs::write(&source, bytes).unwrap();
    let said = prepare(&source, &dir.join("out.mp4"), codec).unwrap_err();
    assert!(
        said.starts_with("odd.mp4 needs a decoder that is not installed: ")
            && said.contains("zq7x"),
        "{said}"
    );
}

/// The stripes of frame `n`, read where turning the picture put them.
fn upright(tag: &str, width: u32, rgba: &[u8], n: usize) {
    let height = rgba.len() / 4 / width as usize;
    let width = width as usize;
    for bit in 0..BITS {
        let along = (2 * bit + 1) * WIDTH / (2 * BITS);
        let (x, y) = match tag {
            "rotate-90" => (width / 2, along),
            "rotate-180" => (width - 1 - along, height / 2),
            _ => (width / 2, height - 1 - along),
        };
        let white = rgba[(y * width + x) * 4] > 128;
        assert_eq!(white, n >> bit & 1 == 1, "{tag}: stripe {bit}");
    }
}

// ------------------------------------------------------------------------------ pictures

fn gif(screen: (u16, u16), frame: (u16, u16)) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend(screen.0.to_le_bytes());
    out.extend(screen.1.to_le_bytes());
    out.extend([0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
    out.extend([0x2c, 0, 0, 0, 0]);
    out.extend(frame.0.to_le_bytes());
    out.extend(frame.1.to_le_bytes());
    out.extend([0, 2, 2, 0x44, 1, 0, 0x3b]);
    out
}

/// A PNG's header alone: what it claims, with nothing behind it.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n\0\0\0\x0d".to_vec();
    let mut header = b"IHDR".to_vec();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([1, 0, 0, 0, 0]);
    let mut crc = u32::MAX;
    for byte in &header {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    out.extend(&header);
    out.extend((!crc).to_be_bytes());
    out.extend(b"\0\0\0\0IDAT\x35\xaf\x06\x1e");
    out
}

/// What an Image/GIF node says about a file, once it has finished with it.
fn shown(file: &Path) -> (App, NodeId) {
    let mut app = App::headless();
    let workspace = app.graph().default_workspace();
    app.apply(Command::AddNode {
        slug: "imagegif",
        at: Pos2::ZERO,
        workspace,
    })
    .unwrap();
    let node = app.graph().iter().next().unwrap().0;
    app.apply(Command::SetOption {
        node,
        key: "file",
        value: file.display().to_string(),
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        app.tick(1.0 / 60.0);
        let real = app
            .frame(PortRef::new(node, "output"))
            .is_some_and(|f| f.width != 2);
        if real || app.problems().iter().any(|p| p.go == Some(node)) {
            return (app, node);
        }
        assert!(
            Instant::now() < deadline,
            "{}: never finished",
            file.display()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// **A picture is measured before it is read.** One that claims more than can be held or drawn
/// is refused on its node in plain words, whatever its format and however small its file.
#[test]
fn a_picture_that_claims_too_much_is_refused_by_its_size() {
    let _turn = turn();
    let dir = scratch("pictures");
    for (name, bytes, says) in [
        (
            "huge.gif",
            gif((65535, 65535), (1, 1)),
            "huge.gif is 65535x65535: the largest picture is 16384 on a side",
        ),
        (
            "wide.png",
            png(17000, 100),
            "wide.png is 17000x100: the largest picture is 16384 on a side",
        ),
        (
            "square.png",
            png(16000, 16000),
            "square.png is 16000x16000: too large to load",
        ),
        (
            "many.gif",
            gif((16000, 16000), (1, 1)),
            "many.gif is 16000x16000: too large to load",
        ),
        (
            "within.gif",
            gif((4, 4), (65535, 65535)),
            "within.gif holds a frame too large to load",
        ),
    ] {
        let file = dir.join(name);
        std::fs::write(&file, bytes).unwrap();
        let (app, node) = shown(&file);
        let said: Vec<String> = app
            .problems()
            .iter()
            .filter(|p| p.go == Some(node))
            .map(|p| p.text.clone())
            .collect();
        assert!(said.iter().any(|s| s.contains(says)), "{name}: {said:?}");
    }

    // And one within bounds still opens.
    let small = dir.join("small.gif");
    std::fs::write(&small, gif((7, 5), (1, 1))).unwrap();
    let (app, node) = shown(&small);
    let frame = app.frame(PortRef::new(node, "output")).unwrap();
    assert_eq!((frame.width, frame.height), (7, 5));
}

/// A PNG the app reads for itself, a card's or a painting's, is measured before it is read too.
#[test]
fn a_png_that_claims_too_much_is_refused_before_it_is_read() {
    let _turn = turn();
    let file = scratch("claims").join("claims.png");
    std::fs::write(&file, png(60_000, 60_000)).unwrap();
    let Err(e) = supersilvia::video::png::read(&file) else {
        panic!("read");
    };
    assert!(e.contains("60000x60000"), "{e}");
}

// ----------------------------------------------------------------------------- playlists

/// **A media file never makes the app reach for the network.** Every kind of playlist and
/// manifest, under a clip's and a sound's name, plain and behind a tag, is refused by every
/// path that opens media, and a listener standing where each points is never called.
#[test]
fn a_playlist_is_refused_and_nothing_is_fetched() {
    let _turn = turn();
    let dir = scratch("playlists");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());

    let hls = format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n\
         #EXTINF:2.0,\n{at}/a.ts\n#EXTINF:2.0,\n{at}/b.ts\n#EXT-X-ENDLIST\n"
    );
    let master = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100000,RESOLUTION=320x240\n{at}/variant.m3u8\n"
    );
    let dash = format!(
        "<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
         mediaPresentationDuration=\"PT4S\" minBufferTime=\"PT1S\" \
         profiles=\"urn:mpeg:dash:profile:isoff-on-demand:2011\"><BaseURL>{at}/</BaseURL><Period>\
         <AdaptationSet mimeType=\"video/mp4\"><Representation id=\"1\" bandwidth=\"1000\" \
         codecs=\"avc1.42c00d\" width=\"320\" height=\"240\"><SegmentTemplate media=\"$Number$.m4s\" \
         initialization=\"init.mp4\" duration=\"2\" startNumber=\"1\"/></Representation>\
         </AdaptationSet></Period></MPD>\n"
    );
    let smooth = format!(
        "<?xml version=\"1.0\"?>\n<SmoothStreamingMedia MajorVersion=\"2\" MinorVersion=\"0\" \
         Duration=\"40000000\"><StreamIndex Type=\"video\" Chunks=\"1\" QualityLevels=\"1\" \
         Url=\"{at}/Q({{bitrate}})/F({{start time}})\"><QualityLevel Index=\"0\" Bitrate=\"100000\" \
         FourCC=\"H264\" MaxWidth=\"320\" MaxHeight=\"240\" CodecPrivateData=\"\"/>\
         <c d=\"40000000\"/></StreamIndex></SmoothStreamingMedia>\n"
    );
    let sdp = "v=0\no=- 0 0 IN IP4 127.0.0.1\ns=x\nc=IN IP4 127.0.0.1\nt=0 0\n\
               m=video 5004 RTP/AVP 96\na=rtpmap:96 H264/90000\n"
        .to_string();
    let list = format!("{at}/a.mp4\n{at}/b.mp4\n");
    // An ID3 tag, as an AAC playlist's segment opens with one, and the playlist behind it.
    let mut tagged = b"ID3\x04\0\0\0\0\0\x0aTIT2\0\0\0\0\0\0".to_vec();
    tagged.extend(hls.as_bytes());

    let cases: Vec<(&str, Vec<u8>, bool)> = vec![
        ("hls", hls.into_bytes(), true),
        ("master", master.into_bytes(), true),
        ("dash", dash.into_bytes(), true),
        ("smooth", smooth.into_bytes(), true),
        ("sdp", sdp.into_bytes(), true),
        ("tagged", tagged, true),
        // Plain text to every decoder, which none opens.
        ("list", list.into_bytes(), false),
    ];
    for (name, bytes, said) in &cases {
        for extension in ["mp4", "mp3"] {
            let file = dir.join(format!("{name}.{extension}"));
            std::fs::File::create(&file)
                .unwrap()
                .write_all(bytes)
                .unwrap();
            let started = Instant::now();
            let mut answers = vec![
                ("discover", clip::discover(&file).map(|_| ())),
                ("poster", clip::write_poster(&file, &dir.join("poster.png"))),
                (
                    "player",
                    Player::open_with(&file, Delivery::Rgba).map(|_| ()),
                ),
                (
                    "sound",
                    Track::decode(&file, &dir.join("cache")).map(|_| ()),
                ),
            ];
            if let Some(codec) = Codec::probe() {
                answers.push((
                    "clip",
                    prepare(&file, &dir.join("out.mp4"), codec).map(|_| ()),
                ));
            }
            for (path, answer) in answers {
                let Err(e) = answer else {
                    panic!("{name}.{extension}: {path} opened it");
                };
                let plain = format!("{name}.{extension} is a playlist, not a media file");
                assert!(!said || e.contains(&plain), "{path}: {e}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(8),
                "{name}: {:?}",
                started.elapsed()
            );
            assert!(
                listener.accept().is_err(),
                "{name}.{extension} reached the network"
            );
        }
    }
    std::thread::sleep(Duration::from_millis(500));
    assert!(listener.accept().is_err(), "something reached the network");
}

/// **An upright clip is prepared at the pixels it has**, as the same clip on its side is.
#[test]
fn an_upright_clip_keeps_its_pixels() {
    let _turn = turn();
    let Some(codec) = codec() else { return };
    let dir = scratch("upright-size");
    for (width, height) in [(1080, 1920), (1920, 1080)] {
        let source = dir.join(format!("{width}.mp4"));
        let pipeline = gst::parse::launch(&format!(
            "videotestsrc num-buffers=10 ! video/x-raw,width={width},height={height} \
             ! videoconvert ! {} ! mp4mux ! filesink location=\"{}\"",
            codec.encode_chain(),
            source.display()
        ))
        .unwrap();
        supersilvia::platform::video::one_display(&pipeline);
        pipeline.set_state(gst::State::Playing).unwrap();
        let end = pipeline.bus().unwrap().timed_pop_filtered(
            gst::ClockTime::from_seconds(60),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        pipeline.set_state(gst::State::Null).unwrap();
        let end = end.expect("encoded in time");
        assert!(matches!(end.view(), gst::MessageView::Eos(_)), "{end:?}");
        let prepared = prepare(&source, &dir.join(format!("{width}-out.mp4")), codec).unwrap();
        let info = Player::open_with(&prepared, Delivery::Rgba).unwrap().info();
        assert_eq!((info.width, info.height), (width, height));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// **A file that was opened is let go of**: its decoder, its conversion and its soundtrack each
/// hold sockets and a handle of the GPU, and a process has a thousand or so.
#[cfg(target_os = "linux")]
#[test]
fn what_was_opened_is_closed() {
    let _turn = turn();
    let Some(codec) = codec() else { return };
    let dir = scratch("closed");
    let source = dir.join("a.mp4");
    let times: Vec<u64> = (0..10).map(|i| i * 100 / 3).collect();
    striped(&source, codec, &times, None);
    let open = || std::fs::read_dir("/proc/self/fd").unwrap().count();
    let each = || {
        let made = dir.join("made.mp4");
        prepare(&source, &made, codec).unwrap();
        arrives(&mut Player::open(&made).unwrap(), 5);
        clip::write_poster(&source, &dir.join("a.png")).unwrap();
        Track::decode(&source, &dir.join("cache")).unwrap();
        std::fs::remove_file(made).unwrap();
    };
    // What the first opens for good is the libraries' own.
    each();
    let before = open();
    for _ in 0..5 {
        each();
    }
    // The thread of the last conversion may still be on its way out.
    let deadline = Instant::now() + Duration::from_secs(5);
    while open() > before + 3 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let more = open().saturating_sub(before);
    assert!(more <= 3, "{more} more after five");
    let _ = std::fs::remove_dir_all(dir);
}

/// Where each click starts in `track`, in samples.
fn clicks(track: &Track) -> Vec<usize> {
    let mut sound = Vec::new();
    track.read_between(0.0, track.duration(), &mut sound);
    let mut out: Vec<usize> = Vec::new();
    for (i, _) in sound.iter().enumerate().filter(|(_, s)| s.abs() > 0.25) {
        if out.last().is_none_or(|last| i - last > 12_000) {
            out.push(i);
        }
    }
    out
}

/// A second of `rate` samples with a click of ten milliseconds at 0, 0.25 and 0.7 seconds, encoded
/// by `chain` into `path`.
fn click_into(path: &Path, rate: usize, chain: &str) {
    let mut bytes = Vec::new();
    for i in 0..rate {
        let inside = |ms: usize| (ms * rate / 1000..(ms + 10) * rate / 1000).contains(&i);
        let click = [0, 250, 700].into_iter().any(inside);
        let high = (i * 1000 / rate).is_multiple_of(2);
        let sample: i16 = match (click, high) {
            (false, _) => 0,
            (true, true) => 24_000,
            (true, false) => -24_000,
        };
        bytes.extend(sample.to_le_bytes());
    }
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=src format=time ! {chain} ! filesink location=\"{}\"",
        path.display()
    ))
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let src = pipeline
        .by_name("src")
        .unwrap()
        .downcast::<gst_app::AppSrc>()
        .unwrap();
    let caps = format!("audio/x-raw,format=S16LE,layout=interleaved,channels=1,rate={rate}");
    src.set_caps(Some(&caps.parse().unwrap()));
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut buffer = gst::Buffer::from_mut_slice(bytes);
    buffer.get_mut().unwrap().set_pts(gst::ClockTime::ZERO);
    src.push_buffer(buffer).unwrap();
    src.end_of_stream().unwrap();
    let end = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(60),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    let end = end.expect("encoded in time");
    assert!(!matches!(end.view(), gst::MessageView::Error(_)), "{end:?}");
}

/// **A click is heard where it is in the sound, whatever the sound is written as.** MP3 begins
/// with 1105 samples that are not in it, and says so in some files and not in others.
#[test]
fn a_click_in_an_mp3_is_where_it_is_in_a_wav() {
    let _turn = turn();
    gst::init().unwrap();
    if gst::ElementFactory::find("lamemp3enc").is_none() {
        eprintln!("no MP3 encoder here; skipping");
        return;
    }
    let dir = scratch("clicks");
    for (rate, starts) in [(48_000, [0, 12_000, 33_600]), (44_100, [0, 12_000, 33_600])] {
        for (name, chain) in [
            ("plain.wav", "wavenc"),
            ("bare.mp3", "lamemp3enc bitrate=192"),
            ("tagged.mp3", "lamemp3enc bitrate=192 ! xingmux ! id3v2mux"),
            (
                "film.mkv",
                "lamemp3enc bitrate=192 ! mpegaudioparse ! matroskamux",
            ),
            (
                "film.mp4",
                "lamemp3enc bitrate=192 ! mpegaudioparse ! mp4mux",
            ),
        ] {
            let file = dir.join(format!("{rate}-{name}"));
            click_into(&file, rate, chain);
            let got = clicks(&Track::decode(&file, &dir.join("cache")).unwrap());
            assert_eq!(got.len(), 3, "{rate} {name}: {got:?}");
            for (got, want) in got.iter().zip(starts) {
                assert!(got.abs_diff(want) <= 64, "{rate} {name}: {got} for {want}");
            }
        }
    }
}
