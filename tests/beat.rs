// SPDX-License-Identifier: AGPL-3.0-or-later

//! The beat of the Main Input's sound, from a file to a Beat Tracker's readings
//! (`supersilvia::audio::beat`).

#[path = "common/media.rs"]
mod media;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};
use supersilvia::audio::beat::{Beat, Tracker};
use supersilvia::audio::track::{RATE, Reader, Track};
use supersilvia::maininput::{AudioSource, MainInput};
use supersilvia::synth::maininput::Live;
use supersilvia::transport::Time;

thread_local! {
    static ALLOCATED: Cell<u32> = const { Cell::new(0) };
}

/// The system's allocator, counting what each thread asks of it.
struct Counting;

// SAFETY: every call goes to the system's allocator as it came.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.with(|n| n.set(n.get() + 1));
        // SAFETY: the caller's promises are the system's allocator's.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Kicks at 125 a minute, sixteen beats of them to the sample: four bars that loop.
fn four_bars() -> Vec<f32> {
    let beat = RATE as usize * 60 / 125;
    (0..16 * beat)
        .map(|i| {
            let on = (i % beat) as f64 / f64::from(RATE);
            let turns = 50.0 * on + 110.0 / 35.0 * (1.0 - (-35.0 * on).exp());
            (0.9 * (std::f64::consts::TAU * turns).sin() * (-9.0 * on).exp()) as f32
        })
        .collect()
}

/// How far a count is from the beats of [`four_bars`] at `t` seconds, in beats.
fn off(beat: &Beat, t: f64) -> f64 {
    let off = beat.count - t * 125.0 / 60.0;
    (off - off.round()).abs()
}

#[test]
fn listening_allocates_nothing() {
    let mut tracker = Tracker::new(RATE);
    tracker.want(true);
    let sound = four_bars();
    let before = ALLOCATED.get();
    for block in sound.chunks(700) {
        tracker.push(block);
    }
    assert_eq!(ALLOCATED.get(), before);
    assert!(tracker.beat().found());
}

#[test]
fn a_file_that_starts_again_keeps_its_beat_and_a_seek_looks_again() {
    let track = Arc::new(Track::from_samples(four_bars()));
    let length = track.duration();
    let mut reader = Reader::with_beat(Arc::clone(&track));
    reader.analyzer_mut().want_beat(true);
    let mut epoch = None;
    for frame in 0..60 * 32 {
        let t = f64::from(frame) / 60.0;
        let beat = reader.advance_round(t % length, 0.0).analysis.beat;
        if t > 8.0 {
            assert!(beat.found() && off(&beat, t) < 0.06, "{t}: {beat:?}");
            assert_eq!(*epoch.get_or_insert(beat.epoch), beat.epoch, "{t}");
        }
    }
    assert_eq!(
        reader.advance_round(3.0, 0.0).analysis.beat,
        Beat::default()
    );
}

/// The Main Input on a file of [`four_bars`], decoded.
fn live(name: &str) -> (Live, impl Fn(&mut Live, f64)) {
    let folder =
        std::env::temp_dir().join(format!("supersilvia-beat-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("bars.wav");
    media::wav(
        &file,
        (four_bars().into_iter()).map(|s| [(s * 32767.0) as i16; 2]),
    );
    let want = MainInput {
        audio: AudioSource::File {
            asset: file.to_string_lossy().into_owned(),
        },
        ..MainInput::default()
    };
    let tick = move |live: &mut Live, advance: f64| {
        let time = Time {
            advance,
            ..Time::default()
        };
        live.reconcile(&want, &|r| r.into(), &folder, (&time, 0.0));
    };
    let mut live = Live::default();
    let started = Instant::now();
    while !live.hears() {
        assert!(started.elapsed() < Duration::from_secs(60), "not decoded");
        tick(&mut live, 0.0);
        std::thread::sleep(Duration::from_millis(5));
    }
    (live, tick)
}

#[test]
fn the_main_input_looks_for_a_beat_only_when_asked() {
    let (mut live, tick) = live("asked");
    for _ in 0..500 {
        tick(&mut live, 0.02);
    }
    assert_eq!(live.beat(), Beat::default());
    live.want_beat(true);
    for _ in 0..500 {
        tick(&mut live, 0.02);
    }
    assert!(live.beat().found());
    live.want_beat(false);
    tick(&mut live, 0.02);
    assert_eq!(live.beat(), Beat::default());
}

#[test]
fn a_renders_first_frame_has_the_beat_and_every_render_the_same() {
    let (mut live, tick) = live("render");
    live.want_beat(true);
    tick(&mut live, 0.02);
    let mut film = || {
        live.rewind_sound();
        let frames: Vec<Beat> = (0..90)
            .map(|frame| {
                live.drive(Some(2.0 + f64::from(frame) / 30.0));
                tick(&mut live, 0.0);
                live.beat()
            })
            .collect();
        live.drive(None);
        for _ in 0..7 {
            tick(&mut live, 0.013);
        }
        assert!(live.beat().found(), "and the show has it again");
        frames
    };
    let first = film();
    for (frame, beat) in first.iter().enumerate() {
        let t = 2.0 + frame as f64 / 30.0;
        assert!(beat.found() && off(beat, t) < 0.06, "{t}: {beat:?}");
        assert_eq!(beat.epoch, first[0].epoch);
    }
    assert_eq!(film(), first);
}
