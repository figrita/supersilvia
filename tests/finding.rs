// SPDX-License-Identifier: AGPL-3.0-or-later

//! Find, in a clip's menu: from a file on a timeline to a row of events, and from that row on into what is
//! played. What is heard and seen is measured beside `audio::song`, `audio::pauses` and `video::shots`.

mod common;
#[path = "common/media.rs"]
mod media;

use common::{add_on, connect};
use eframe::egui;
use std::f32::consts::TAU;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use supersilvia::graph::{NodeId, PortRef, WorkspaceKind};
use supersilvia::timeline::edit::{Change, Edit};
use supersilvia::timeline::hits::Hits;
use supersilvia::timeline::{Clip, ClipId, RowId, Source};
use supersilvia::transport::Command as Transport;
use supersilvia::ui::timeline::Find;
use supersilvia::{App, Command};

/// Sixteen bars of four beats at 120 a minute: Am, F, C and G, each for a bar, over a drum on every beat.
fn song() -> Vec<f32> {
    let chords = [
        [45, 57, 60, 64],
        [41, 57, 60, 65],
        [48, 55, 60, 64],
        [43, 55, 59, 62],
    ];
    let sample = |i: usize| {
        let t = i as f32 / 48_000.0;
        let (beat, on) = ((t * 2.0) as usize, t % 0.5);
        let held = chords[beat / 4 % 4].iter().map(|key| {
            let hz = 440.0 * 2_f32.powf((*key as f32 - 69.0) / 12.0);
            let over = (1..5).map(|n| (TAU * hz * n as f32 * t).sin() / n as f32);
            0.06 * over.sum::<f32>() * (-1.5 * (t % 2.0)).exp()
        });
        let deep = if beat.is_multiple_of(4) { 0.5 } else { 0.25 };
        held.sum::<f32>() + deep * (TAU * 50.0 * on).sin() * (-14.0 * on).exp()
    };
    (0..48_000 * 32).map(sample).collect()
}

struct Show {
    app: App,
    node: NodeId,
    root: PathBuf,
}

impl Drop for Show {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Show {
    /// A timeline with this on its first row of sounds, two seconds in, from four seconds of it on.
    fn of(name: &str, sound: &[f32]) -> Self {
        let mut show = Self::new(name);
        let file = show.root.join("assets/song.wav");
        supersilvia::audio::taking::write_all(&file, sound).unwrap();
        let mut clip = Clip::new(ClipId(40), Source::Sound("assets/song.wav".into()), 60, 480);
        clip.from = 4.0;
        show.put(RowId(2), clip);
        show
    }

    fn put(&mut self, row: RowId, clip: Clip) {
        let edit = Edit::new("Put", vec![Change::Put { row, clip }]);
        let node = self.node;
        self.app
            .apply(Command::EditTimeline { node, edit })
            .unwrap();
    }

    /// An empty timeline in a project of its own.
    fn new(name: &str) -> Self {
        let name = format!("supersilvia-finding-{name}-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        let mut app = App::headless();
        app.new_project(root.clone());
        std::fs::create_dir_all(root.join("assets")).unwrap();
        app.add_workspace(WorkspaceKind::Timeline);
        let on = app.active_workspace().expect("a new tab shows");
        let (node, _) = app.graph().timeline_on(on).expect("born holding one");
        Self { app, node, root }
    }

    fn rows(&self) -> Vec<(NodeId, Hits)> {
        let rows = self.app.graph().hits_of(self.node);
        rows.map(|(id, row)| (id, row.clone())).collect()
    }

    /// The row that this makes.
    fn find(&mut self, what: Find) -> (NodeId, Hits) {
        let (many, ctx) = (self.rows().len(), egui::Context::default());
        self.app.find_in(&ctx, self.node, ClipId(40), what);
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.rows().len() == many {
            assert!(Instant::now() < deadline, "no {}", what.many());
            std::thread::sleep(Duration::from_millis(5));
            self.app.land_found();
        }
        self.rows().pop().unwrap()
    }

    fn tick(&mut self) {
        self.app.push_inputs();
        self.app.publish_plan();
        self.app.tick(1.0 / 60.0);
    }
}

#[test]
fn a_song_is_rows_of_its_beats_bars_and_chords() {
    let mut show = Show::of("song", &song());
    let (_, beats) = show.find(Find::Beats);
    assert_eq!(beats.name, "Beats");
    assert_eq!(beats.hits().len(), 32);
    for (i, beat) in beats.hits().iter().enumerate() {
        let at = 2.0 + i as f64 * 0.5;
        assert!((beat.at - at).abs() < 0.05, "{} is not {at}", beat.at);
    }
    let (_, bars) = show.find(Find::Bars);
    assert_eq!(bars.hits().len(), 8);
    let (row, chords) = show.find(Find::Chords);
    let named: Vec<&str> = chords.hits().iter().map(|hit| &*hit.name).collect();
    assert_eq!(named, ["C", "G", "Am", "F", "C", "G", "Am", "F"]);
    assert_eq!(show.find(Find::Beats).1.name, "Beats 2");
    assert!(show.app.undo());
    assert_eq!(show.rows().len(), 3, "one step each");

    // And the chords are played.
    let on = show.app.graph().default_workspace();
    let chord = add_on(&mut show.app, "chord", on);
    connect(&mut show.app, (row, "name"), (chord, "name"));
    connect(&mut show.app, (row, "press"), (chord, "play"));
    let node = show.node;
    show.app.timeline_transport(node, Transport::Seek(3.5));
    show.app.timeline_transport(node, Transport::Play);
    let mut down = Vec::new();
    for _ in 0..200 {
        show.tick();
        let lists = &show.app.snapshot().lists;
        let gates = lists.get(&PortRef::new(chord, "gate"));
        let pitches = lists.get(&PortRef::new(chord, "pitch"));
        let (Some(gates), Some(pitches)) = (gates, pitches) else {
            continue;
        };
        let on = gates.iter().zip(pitches).filter(|(gate, _)| **gate > 0.0);
        let key = |hz: &f64| (69.0 + 12.0 * (hz / 440.0).log2()).round() as i64;
        let mut on: Vec<i64> = on.map(|(_, hz)| key(hz)).collect();
        on.sort_unstable();
        if down.last() != Some(&on) {
            down.push(on);
        }
    }
    down.retain(|on| !on.is_empty());
    assert_eq!(down, [[55, 59, 62], [57, 60, 64]], "G and then Am");
}

#[test]
fn who_talks_has_pauses() {
    let talks = |t: f32| (t % 4.0) < 2.5;
    let sample = |i: usize| {
        let t = i as f32 / 48_000.0;
        let voice = (TAU * 180.0 * t).sin() * (0.6 + 0.4 * (TAU * 4.0 * t).sin());
        let room = ((i * 7919) % 1000) as f32 / 1000.0 - 0.5;
        0.004 * room + if talks(t) { 0.3 * voice } else { 0.0 }
    };
    let sound: Vec<f32> = (0..48_000 * 24).map(sample).collect();
    let mut show = Show::of("talk", &sound);
    let (_, pauses) = show.find(Find::Pauses);
    assert_eq!(pauses.hits().len(), 4);
    for (i, pause) in pauses.hits().iter().enumerate() {
        let from = 2.0 + 4.0 * i as f64 + 2.5;
        assert!((from..from + 0.3).contains(&pause.at), "{pause:?}");
        assert!((1.0..1.5).contains(&pause.long), "{pause:?}");
    }
}

/// A video of three pictures, one after another, of which the clip begins in the first.
#[test]
fn a_film_is_a_row_of_its_shots() {
    let mut show = Show::new("film");
    let file = show.root.join("assets/film.webm");
    let shot = |pattern: &str, frames: u32| {
        format!(
            "videotestsrc pattern={pattern} num-buffers={frames} \
             ! video/x-raw,format=I420,width=160,height=90,framerate=30/1 ! c. "
        )
    };
    let shots = [("ball", 60), ("smpte", 45), ("checkers-8", 60)];
    let all: String = shots.iter().map(|(of, long)| shot(of, *long)).collect();
    let out = "concat name=c ! vp8enc deadline=1 ! webmmux ! filesink location=";
    media::made(&format!("{all}{out}{}", file.display()));
    let source = Source::Video("assets/film.webm".into());
    let mut clip = Clip::new(ClipId(40), source, 10, 120);
    clip.from = 1.0;
    show.put(RowId(1), clip);
    let (_, shots) = show.find(Find::Shots);
    let frame = |at: f64| (at * 30.0).round() as i64;
    let at = shots
        .hits()
        .iter()
        .map(|hit| (frame(hit.at), frame(hit.long)));
    assert_eq!(at.collect::<Vec<_>>(), [(10, 30), (40, 45), (85, 45)]);
}
