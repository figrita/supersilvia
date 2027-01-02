// SPDX-License-Identifier: AGPL-3.0-or-later

//! Find Loops: the window over a Tape that says where its sound goes round.
//!
//! The file is listened to on a thread of its own, once while the window is open, and read again from
//! what was heard when a person corrects the tempo or the bars. A chosen loop is the Tape's Start and
//! End and its Mode, one step of undo, so the window keeps no loop itself: the one that is marked is the
//! one the Tape plays.

use super::App;
use crate::audio::samples::Samples;
use crate::audio::song::{self, Asked, LENGTHS, Loop, Song, hear::Heard};
use crate::command::Command;
use crate::graph::{ControlValue, Node, NodeId, PortRef};
use crate::nodes::cpu::Touch;
use crate::nodes::sound::tape::{END, FILE, MODE, ROUND, START};
use crate::ui::loops::{Found, LoopsAction, Shown, View};
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// The window while it is open.
pub(super) struct Finding {
    node: NodeId,
    file: String,
    sound: Option<Samples>,
    heard: Arc<OnceLock<Heard>>,
    asked: Asked,
    length: usize,
    /// What is being read, and what was last.
    reading: Option<Receiver<Read>>,
    read: Option<Read>,
    /// Frames until the Tape is heard: what it is to play has to reach it first.
    hear_in: u8,
}

struct Read {
    song: Song,
    loops: [Vec<Loop>; LENGTHS.len()],
}

/// A loop on its way to the disk.
pub(super) struct Saving {
    path: PathBuf,
    written: Receiver<Result<(), String>>,
}

impl Finding {
    fn new(node: NodeId, file: &str) -> Self {
        Self {
            node,
            file: file.to_owned(),
            sound: None,
            heard: Arc::default(),
            asked: Asked::default(),
            length: 2,
            reading: None,
            read: None,
            hear_in: 0,
        }
    }

    /// Read the sound as it is asked to be, away from the frame.
    fn start(&mut self) {
        let Some(sound) = self.sound.clone() else {
            return;
        };
        let (heard, asked) = (Arc::clone(&self.heard), self.asked);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let samples = sound.landed().and_then(Result::ok).unwrap_or_default();
            let heard = heard.get_or_init(|| Heard::of(samples));
            let song = Song::of(heard, asked);
            let loops = LENGTHS.map(|bars| song.loops(heard, samples, bars));
            let _ = tx.send(Read { song, loops });
        });
        self.reading = Some(rx);
    }

    /// Which loop the Tape plays, of those that are shown.
    fn chosen(&self, node: &Node) -> Option<usize> {
        let samples = self.sound.as_ref()?.landed()?.ok()?;
        let ends = [node.number(START), node.number(END)];
        let loops = &self.read.as_ref()?.loops[self.length];
        // A number on the Tape is good to about a sample.
        let near = |at: usize, end: f32| (part(at, samples.len()) - end).abs() < 1e-6;
        (loops.iter()).position(|it| near(it.from, ends[0]) && near(it.to, ends[1]))
    }
}

/// A sample as the Tape's ends are said, 0 to 1 along the file.
fn part(at: usize, len: usize) -> f32 {
    (at as f64 / len.max(1) as f64) as f32
}

impl App {
    /// Open Find Loops over this Tape, or bring it to another.
    pub(super) fn find_loops(&mut self, node: NodeId) {
        if let Some(held) = self.doc.graph().get(node) {
            self.finding = Some(Finding::new(node, held.option(FILE)));
        }
    }

    pub(super) fn show_loops(&mut self, ctx: &egui::Context) {
        self.land_saved_loop();
        let Some(mut finding) = self.finding.take() else {
            return;
        };
        let Some(node) = self.doc.graph().get(finding.node).cloned() else {
            return;
        };
        if node.option(FILE) != finding.file {
            finding = Finding::new(finding.node, node.option(FILE));
        }
        if finding.sound.is_none() {
            finding.sound = Samples::named(&finding.file, &self.project);
        }
        let sound = finding.sound.clone();
        let landed = sound.as_ref().and_then(Samples::landed);
        let is_ready = matches!(landed, Some(Ok(_)));
        if is_ready && finding.read.is_none() && finding.reading.is_none() {
            finding.start();
        }
        match finding.reading.as_ref().map(Receiver::try_recv) {
            Some(Ok(read)) => (finding.read, finding.reading) = (Some(read), None),
            Some(Err(TryRecvError::Disconnected)) => finding.reading = None,
            _ => {}
        }
        if finding.reading.is_some() || (!finding.file.is_empty() && landed.is_none()) {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if finding.hear_in > 0 {
            finding.hear_in -= 1;
            ctx.request_repaint();
            if finding.hear_in == 0 {
                self.hear_tape(finding.node, Touch::Again);
            }
        }
        let wave = finding.sound.as_ref().and_then(Samples::wave).cloned();
        let shown = match (landed, &finding.read, &wave) {
            _ if finding.file.is_empty() => Shown::Nothing("There is no sound on this Tape"),
            (Some(Err(why)), ..) => Shown::Nothing(why),
            (Some(Ok(_)), Some(read), _) if read.song.beats.len() < 4 => {
                Shown::Nothing("No beat is heard in this sound")
            }
            (Some(Ok(samples)), Some(read), Some(wave)) => Shown::Found(Found {
                song: &read.song,
                loops: &read.loops[finding.length],
                wave,
                samples,
            }),
            (None, ..) => Shown::Waiting("Reading the file"),
            _ => Shown::Waiting("Listening to it"),
        };
        let snapshot = self.link.snapshot();
        let is_heard = snapshot.previewed == Some(finding.node);
        let view = View {
            file: finding.file.rsplit('/').next().unwrap_or_default(),
            shown,
            asked: finding.asked,
            length: finding.length,
            chosen: finding.chosen(&node),
            playhead: snapshot.playheads.get(&finding.node).copied(),
            is_heard,
        };
        let actions = crate::ui::loops::show(ctx, &view, &self.theme, &self.prefs.get().windows);
        for action in actions {
            match action {
                LoopsAction::Ask(asked) => {
                    finding.asked = asked;
                    finding.start();
                }
                LoopsAction::Length(length) => finding.length = length,
                LoopsAction::Choose(i) => self.choose_loop(&mut finding, i),
                LoopsAction::Hear => self.hear_tape(finding.node, Touch::Preview),
                LoopsAction::Save(i) => self.save_loop(&finding, i),
                LoopsAction::Close => {
                    if is_heard {
                        self.hear_tape(finding.node, Touch::Preview);
                    }
                    return;
                }
            }
        }
        self.finding = Some(finding);
    }

    fn hear_tape(&mut self, node: NodeId, touch: Touch) {
        self.link
            .send(crate::synth::Msg::Touches(vec![(node, touch)]));
    }

    /// Have the Tape play this loop, round and round, and hear it.
    fn choose_loop(&mut self, finding: &mut Finding, i: usize) {
        let it = finding
            .read
            .as_ref()
            .and_then(|r| r.loops[finding.length].get(i));
        let samples = finding.sound.as_ref().and_then(Samples::landed);
        let (Some(it), Some(Ok(samples))) = (it, samples) else {
            return;
        };
        let (node, len) = (finding.node, samples.len());
        let is_cabled = |key| {
            self.doc
                .graph()
                .source_of(PortRef::new(node, key))
                .is_some()
        };
        if is_cabled(START) || is_cabled(END) {
            return self.fail("find loops: a cable holds this Tape's Start or End".to_owned());
        }
        let at = |sample| ControlValue::Float(part(sample, len));
        let command = Command::SetSettings {
            node,
            options: vec![(MODE, ROUND.to_owned())],
            controls: vec![(START, at(it.from)), (END, at(it.to))],
        };
        match self.apply(command) {
            Ok(()) => finding.hear_in = 3,
            Err(e) => self.fail(format!("find loops: {e}")),
        }
        self.end_gesture();
    }

    /// Cut this loop out as a file of the project's.
    fn save_loop(&mut self, finding: &Finding, i: usize) {
        let it = finding
            .read
            .as_ref()
            .and_then(|r| r.loops[finding.length].get(i));
        let Some(it) = it.filter(|_| self.saving_loop.is_none()).cloned() else {
            return;
        };
        let source = self.project.resolve(&finding.file);
        let cache = self.project.cache_dir();
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let name = format!("{stem} {}.wav", song::named(it.bars));
        let (_, path) = match self.project.new_asset(&name) {
            Ok(made) => made,
            Err(e) => return self.fail(format!("find loops: no file can be made: {e}")),
        };
        let (tx, written) = channel();
        let to = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(song::save(&source, &cache, &it, &to));
        });
        self.saving_loop = Some(Saving { path, written });
    }

    fn land_saved_loop(&mut self) {
        let Some(saving) = &self.saving_loop else {
            return;
        };
        let written = match saving.written.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("it was not written".to_owned()),
            Ok(written) => written,
        };
        let path = saving.path.clone();
        self.saving_loop = None;
        match written {
            Ok(()) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.media.set_status(format!("{name} is in Media"));
            }
            Err(why) => {
                let _ = std::fs::remove_file(&path);
                self.fail(format!("find loops: {why}"));
            }
        }
        self.media.refresh_assets(&self.project);
    }
}
