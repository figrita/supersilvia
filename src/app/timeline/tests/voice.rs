// SPDX-License-Identifier: AGPL-3.0-or-later

//! A voice recorded onto a timeline, from sources made here: no input of the machine is opened.
//! They play in their own time, so the synth is stepped by the time that has gone.

use super::Bench;
use crate::app::leaving::Pending;
use crate::audio::voice::{Input, Opens};
use crate::timeline::edit::{Change, Edit};
use crate::timeline::{Clip, RowKind};
use crate::transport::Command;
use crate::ui::timeline::VoiceAsk;
use std::time::{Duration, Instant};

/// One that says how long it has been open: from nothing up by a tenth of full a second.
const SAYS: &str = "audiotestsrc is-live=true wave=saw freq=0.05 volume=1 samplesperbuffer=480 \
                    ! audio/x-raw,rate=48000";

struct Stage {
    bench: Bench,
    ticked: Instant,
}

impl Stage {
    fn new(name: &str, opens: Opens) -> Self {
        let mut bench = Bench::new(name);
        bench.app.set_voice_sources(vec![Input {
            name: "made".to_owned(),
            label: "A made input".to_owned(),
            opens,
        }]);
        let mut stage = Self {
            bench,
            ticked: Instant::now(),
        };
        stage.frame();
        stage.ask(Command::Pause);
        stage.frame();
        stage
    }

    fn ask(&mut self, command: Command) {
        self.bench.app.timeline_transport(self.bench.node, command);
    }

    fn frame(&mut self) {
        std::thread::sleep(Duration::from_millis(4));
        let gone = self.ticked.elapsed();
        self.ticked += gone;
        self.bench.app.tick(gone.as_secs_f32());
        self.bench.app.keep_voice(&self.bench.ctx);
        self.bench.frame();
    }

    fn until(&mut self, what: &str, so: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !so(self) {
            assert!(Instant::now() < deadline, "never {what}");
            self.frame();
        }
    }

    fn record(&mut self) {
        self.bench.app.record_voice(self.bench.node).unwrap();
    }

    /// Record until there is this much of it.
    fn say(&mut self, seconds: f64) {
        self.record();
        self.until("said", |s| s.said() >= seconds);
    }

    fn said(&self) -> f64 {
        self.bench.app.voice_on(self.bench.node).unwrap_or(0.0)
    }

    fn landed(&mut self) {
        self.until("over", |s| !s.bench.app.recording_voice());
    }

    fn head(&self) -> f64 {
        self.bench.app.link.snapshot().heads[&self.bench.node].at
    }

    fn voices(&self) -> Vec<Clip> {
        let clips = self.bench.clips(RowKind::Sound);
        clips.into_iter().cloned().collect()
    }

    /// Whether the file is in the project, which is what it is listed from as well.
    fn is_kept(&self) -> bool {
        let there = self.bench.dir.join("project/assets/Voice 1.wav").is_file();
        let mut listed = self.bench.app.media.assets().iter();
        assert_eq!(listed.any(|a| a.reference == "assets/Voice 1.wav"), there);
        there
    }
}

/// The timeline is empty, so it plays past its end all along. The input is open for a while
/// before the playhead moves, and what the clip begins with is what was said as it did.
#[test]
fn a_voice_is_on_the_frame_it_was_said_on() {
    let mut s = Stage::new("voice-place", |_| Ok(SAYS.to_owned().into()));
    s.ask(Command::Seek(2.0));
    s.until("there", |s| (s.head() - 2.0).abs() < 1e-9);
    let before = s.bench.app.undo_len();
    s.record();
    let file = s.bench.dir.join("project/assets/Voice 1.wav");
    // How long it had been open at a sample of it, which is what it says.
    let open = |bytes: &[u8], at: usize| {
        let sample = i16::from_le_bytes([bytes[at], bytes[at + 1]]);
        Duration::from_secs_f64(f64::from(sample) / 3276.8)
    };
    // When that was from: what is heard comes late to the file, and never early.
    let asked = Instant::now();
    let mut opened = asked + Duration::from_secs(20);
    while asked.elapsed().as_secs_f64() < 0.5 || Instant::now() < opened {
        assert!(asked.elapsed().as_secs() < 20, "never heard");
        std::thread::sleep(Duration::from_millis(2));
        let bytes = std::fs::read(&file).unwrap_or_default();
        if let Some(last) = (bytes.len() / 2).checked_sub(1).filter(|last| *last > 22) {
            opened = opened.min(Instant::now().checked_sub(open(&bytes, 2 * last)).unwrap());
        }
    }
    s.ticked = Instant::now();
    s.until("said", |s| s.said() >= 0.5);
    // When the playhead was at the start, by the wall and not by the voice.
    let played = Duration::from_secs_f64(s.head() - 2.0);
    let moved = s.ticked.checked_sub(played).unwrap();
    assert!(
        s.bench.timeline().clips().next().is_none(),
        "not until then"
    );
    s.bench.app.answer_voice(s.bench.node, VoiceAsk::Stop);
    let stopped = s.head();
    s.landed();

    let [clip] = &s.voices()[..] else {
        panic!("{:?}", s.voices());
    };
    let fps = s.bench.timeline().fps;
    assert_eq!(clip.start, fps.frame(2.0));
    // A fifth of a second, for a machine with more to do than this.
    assert!((clip.end() - fps.frame(stopped)).abs() <= 6, "{clip:?}");
    let bytes = std::fs::read(file).unwrap();
    let said = opened + open(&bytes, 44 + 2 * (clip.from * 48_000.0) as usize);
    let off = (said.max(moved) - said.min(moved)).as_secs_f64();
    assert!(clip.from > 0.1 && off < 0.1, "{off} s off, {clip:?}");

    // One step, chosen, on a row of its own and linked to nothing.
    let row = s.bench.timeline().find(clip.id).unwrap().0;
    assert_eq!((row.name.as_str(), clip.link), ("Voice", None));
    let desk = s.bench.app.desk_mut(s.bench.node);
    assert!(desk.selected.iter().eq([&clip.id]));
    assert_eq!(s.bench.app.undo_len(), before + 1);
    assert_eq!(s.bench.app.undo_name().as_deref(), Some("Record voice"));
    s.bench.app.undo();
    assert!(s.voices().is_empty());
    assert!(s.is_kept(), "the file stays in Media");
}

/// It is drawn as it grows, with its wave, and the timeline is as it was meanwhile.
#[test]
fn a_voice_grows_on_its_row_while_it_is_said() {
    let mut s = Stage::new("voice-grows", |_| Ok(SAYS.to_owned().into()));
    let node = s.bench.node;
    let drawn = |s: &Stage| {
        let timeline = s.bench.app.with_voice(node, s.bench.timeline())?;
        timeline.clips().next().cloned()
    };
    assert_eq!(drawn(&s), None);
    s.say(0.2);
    let some = drawn(&s).expect("there is some of it");
    s.until("said more", |s| s.said() >= 0.4);
    let more = drawn(&s).expect("there is more of it");
    assert_eq!((some.id, some.start), (more.id, more.start));
    assert!(some.length < more.length);
    let known = super::super::Known { app: &s.bench.app };
    let wave = crate::ui::timeline::Media::wave(&known, &more.source).unwrap();
    assert!(wave.peaks.len() >= 30, "{}", wave.peaks.len());
    s.bench.app.end_voice(true);
    s.landed();
    assert_eq!(s.voices()[0].id, more.id);
    // It has a wave from the first, before the file has been measured.
    let known = super::super::Known { app: &s.bench.app };
    assert!(crate::ui::timeline::Media::wave(&known, &more.source).is_some());
}

#[test]
fn a_voice_thrown_away_leaves_nothing() {
    let mut s = Stage::new("voice-discard", |_| Ok(SAYS.to_owned().into()));
    let before = s.bench.app.undo_len();
    s.say(0.2);
    assert!(s.head() > 0.1);
    s.bench.app.answer_voice(s.bench.node, VoiceAsk::Discard);
    s.landed();
    s.frame();
    assert!(s.voices().is_empty() && !s.is_kept());
    assert_eq!((s.head(), s.bench.app.undo_len()), (0.0, before));
}

/// Forty blocks of a hundredth of a second, and then the input is gone.
#[test]
fn an_input_that_goes_leaves_what_was_said() {
    let mut s = Stage::new("voice-gone", |_| {
        let short = SAYS.replace("samplesperbuffer", "num-buffers=40 samplesperbuffer");
        Ok(short.into())
    });
    s.record();
    s.landed();
    let [clip] = &s.voices()[..] else {
        panic!("{:?}", s.voices());
    };
    let seconds = s.bench.timeline().fps.seconds(clip.length);
    assert!(seconds > 0.1 && clip.from + seconds <= 0.4, "{clip:?}");
    let said = s.bench.app.media.status().to_owned();
    assert!(said.contains("A made input gives no sound"), "{said}");
    assert!(said.contains("Voice 1.wav"), "{said}");
    assert!(s.is_kept());
}

#[test]
fn an_input_that_does_not_open_is_said() {
    let mut s = Stage::new("voice-refused", |_| Err("it is in use".to_owned()));
    s.record();
    s.landed();
    assert_eq!(
        s.bench.app.media.status(),
        "no voice recorded: it is in use"
    );
    assert!(s.voices().is_empty() && !s.is_kept());
}

/// Whatever else stops the timeline or moves its playhead ends the voice where that was.
#[test]
fn a_voice_ends_with_the_playhead_that_it_follows() {
    for (name, command) in [("pause", Command::Pause), ("seek", Command::Seek(9.0))] {
        let name = format!("voice-{name}");
        let mut s = Stage::new(&name, |_| Ok(SAYS.to_owned().into()));
        s.say(0.3);
        s.bench.app.transport(command);
        s.landed();
        let length = s.bench.timeline().fps.seconds(s.voices()[0].length);
        assert!((0.2..2.0).contains(&length), "{name}: {length}");
    }
}

#[test]
fn a_voice_ends_with_the_tab_it_is_on() {
    let mut s = Stage::new("voice-tab", |_| Ok(SAYS.to_owned().into()));
    s.say(0.2);
    s.bench
        .app
        .add_workspace(crate::graph::WorkspaceKind::Video);
    s.landed();
    assert_eq!(s.voices().len(), 1);
}

/// A timeline that loops is recorded onto past its end, and the second voice has a row of its own.
#[test]
fn a_second_voice_over_the_first_is_on_the_next_row() {
    let mut s = Stage::new("voice-second", |_| Ok(SAYS.to_owned().into()));
    let looping = crate::command::Command::EditTimeline {
        node: s.bench.node,
        edit: Edit::new("Loop", vec![Change::Looping(true)]),
    };
    s.bench.app.apply(looping).unwrap();
    for _ in 0..2 {
        s.ask(Command::Seek(0.0));
        s.frame();
        let first = s.bench.timeline().fps.seconds(s.bench.timeline().end());
        s.say(first + 0.2);
        s.bench.app.end_voice(true);
        s.landed();
    }
    let rows = s
        .bench
        .timeline()
        .rows
        .iter()
        .filter(|r| !r.clips.is_empty());
    let rows: Vec<_> = rows.map(|r| (r.name.as_str(), r.clips.len())).collect();
    assert_eq!(rows, [("Voice", 1), ("Voice 2", 1)]);
}

#[test]
fn a_voice_and_a_render_wait_for_each_other() {
    let mut s = Stage::new("voice-render", |_| Ok(SAYS.to_owned().into()));
    s.bench.place(&[crate::timeline::Source::Text(
        crate::timeline::words::Words::new("Text"),
    )]);
    let settings = s.bench.app.render_settings_of(s.bench.node).unwrap();
    s.say(0.1);
    let refused = s.bench.app.start_render(s.bench.node, &settings);
    assert_eq!(
        refused.unwrap_err(),
        "a voice is being recorded: stop it first"
    );
    let refused = s.bench.app.record_voice(s.bench.node);
    assert_eq!(refused.unwrap_err(), "one is being recorded");
    s.bench.app.end_voice(false);
    s.landed();
    s.bench
        .app
        .media
        .begin_render(s.bench.node, s.bench.dir.join("out"));
    let refused = s.bench.app.record_voice(s.bench.node);
    assert_eq!(refused.unwrap_err(), "a render is running: cancel it first");
}

/// A Quit waits for the voice to be on the timeline, and then asks about it. A project that is
/// replaced without asking leaves the file where it was being written.
#[test]
fn a_project_closed_in_the_middle_keeps_the_voice() {
    let mut s = Stage::new("voice-quit", |_| Ok(SAYS.to_owned().into()));
    s.bench.app.save_project().unwrap();
    s.say(0.2);
    assert!(s.bench.app.must_ask(&Pending::Quit));
    assert!(s.bench.app.voice_before(&Pending::Quit));
    assert!(s.bench.app.after_voice().is_none(), "not yet");
    s.landed();
    assert!(matches!(s.bench.app.after_voice(), Some(Pending::Quit)));
    assert!(s.voices().len() == 1 && s.bench.app.must_ask(&Pending::Quit));

    s.say(0.2);
    let file = s.bench.dir.join("project/assets/Voice 2.wav");
    s.bench.app.new_project(s.bench.dir.join("other"));
    let deadline = Instant::now() + Duration::from_secs(20);
    // Its header is the last thing written, and says all of it is there.
    loop {
        let bytes = std::fs::read(&file).unwrap();
        let said = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
        if said > 0 && said == bytes.len() - 44 {
            break;
        }
        assert!(Instant::now() < deadline, "never closed");
        std::thread::sleep(Duration::from_millis(5));
    }
}
