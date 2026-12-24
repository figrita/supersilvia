// SPDX-License-Identifier: AGPL-3.0-or-later

//! A voice recorded onto the timeline in front, which plays while it is said.
//!
//! **The timeline waits for the input.** Record opens it with the playhead at rest where the voice
//! is to start, and plays once the first tenth of a second is in, so a slow input loses no words. What it heard
//! before the playhead moved is in the file and not in the clip.
//!
//! **Where it goes is worked out from two moments**: when the first sample was said
//! ([`Heard::first`]), and when the playhead was at the start ([`Against::zero`]), which is off the
//! clock the playhead is read from. When anything reached the editor is no part of it.
//!
//! **The timeline is not edited until it is over.** While it goes on the rows are drawn from the
//! timeline with the clip as it would be by now, by the same [`voicing`] that puts it down.
//!
//! The input is closed as soon as the voice ends: at Stop, where the playhead is stopped or moved
//! by anything else, and where the timeline is no longer the tab in front.

use crate::app::App;
use crate::app::files::name_of;
use crate::app::leaving::Pending;
use crate::audio::voice::{Heard, Input, Made, Take};
use crate::command::Command;
use crate::graph::NodeId;
use crate::synth::Msg;
use crate::timeline::edit::{Edit, voicing};
use crate::timeline::wave::Wave;
use crate::timeline::{Fps, Frames, Source, Timeline};
use crate::transport;
use crate::ui::timeline::VoiceAsk;
use eframe::egui::Context;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One voice, from Record until it is on the timeline.
pub(super) struct Voice {
    take: Take,
    node: NodeId,
    /// The project it is said into.
    root: PathBuf,
    /// The frame the playhead was on at Record.
    start: Frames,
    stage: Stage,
}

#[derive(Debug, Clone, Copy)]
enum Stage {
    /// The input is being opened.
    Opening,
    /// The first of it is in, and the timeline has been told to play.
    Asked,
    Playing(Against),
    /// The input is being closed. What is to be kept, where anything is.
    Ending(Option<Against>),
}

/// A playhead against the wall.
#[derive(Debug, Clone, Copy)]
struct Against {
    /// The moment it was where the voice starts, and the show's clock then.
    zero: Instant,
    elapsed: f64,
    /// Where it was last seen, in seconds.
    head: f64,
}

/// How far a playhead that plays may be from where the clock says, in seconds: rounding, and less
/// than any frame.
const NEAR: f64 = 1e-3;

/// How much of a voice is in before the timeline plays, in seconds: a playhead that is told to play
/// goes from the tick before, which is not to be before the first of it.
const AHEAD: f64 = 0.1;

/// The voices of a project while it is open.
#[derive(Default)]
pub(super) struct Voices {
    on: Option<Voice>,
    /// The one before, and how loud it is, for its clip until the file has been measured.
    last: Option<(String, Arc<Wave>)>,
    /// A Quit, an Open or a New that waits for the voice to be kept.
    then: Option<Pending>,
}

impl Voices {
    /// How loud a file is that is being recorded, or was just now.
    pub(super) fn wave(&self, file: &str) -> Option<Arc<Wave>> {
        if let Some(voice) = &self.on {
            let heard = voice.take.heard();
            return (heard.file.as_deref() == Some(file)).then_some(heard.wave);
        }
        let (_, wave) = self.last.as_ref().filter(|(last, _)| last == file)?;
        Some(Arc::clone(wave))
    }
}

/// `one` less `other`, in seconds.
fn since(one: Instant, other: Instant) -> f64 {
    match one.checked_duration_since(other) {
        Some(after) => after.as_secs_f64(),
        None => -(other - one).as_secs_f64(),
    }
}

/// The frames a voice is on and how far into its file the first of them is, for a playhead that
/// went from `start` to `head` seconds. The file has `seconds`, and `lead` of them were before the
/// playhead moved; where that is less than none, the clip starts once there is something in it.
/// `None` where there is no whole frame of it.
fn placed(
    fps: Fps,
    (start, head): (Frames, f64),
    lead: f64,
    seconds: f64,
) -> Option<((Frames, Frames), f64)> {
    let late = (-lead).max(0.0) * fps.rate();
    let late = (late - 1e-6).ceil() as Frames;
    let from = lead + fps.seconds(late);
    let played = fps.frame(head) + 1 - start - late;
    let length = played.min(fps.frame(seconds - from));
    (length > 0).then_some(((start + late, length), from))
}

impl Voice {
    /// Where what is said so far goes, and the second of the file it starts at.
    fn placed(&self, heard: &Heard, against: Against, fps: Fps) -> Option<((Frames, Frames), f64)> {
        let lead = since(against.zero, heard.first?);
        placed(fps, (self.start, against.head), lead, heard.seconds())
    }
}

impl App {
    /// The inputs a voice can be recorded from: every named one but what is being played.
    fn voice_inputs(&self) -> Vec<Input> {
        if let Some(inputs) = &self.voice_sources {
            return inputs.clone();
        }
        let listed = self.link.snapshot().main_input.devices.iter();
        listed
            .filter(|listed| !listed.monitor)
            .filter_map(|listed| match &listed.device {
                crate::audio::Device::Default => None,
                crate::audio::Device::Pulse { name } => Some(Input {
                    name: name.clone(),
                    label: listed.label.clone(),
                    opens: crate::platform::audio::element,
                }),
            })
            .collect()
    }

    /// The inputs as the menu lists them, by name and label, and which of them is chosen: the one
    /// last used, or the first where none was. One that was used and is not there is not replaced
    /// by another.
    pub(super) fn voices_offered(&self) -> (Vec<(String, String)>, Option<String>) {
        let inputs = self.voice_inputs();
        let chosen = match &self.prefs.get().voice_input {
            Some(used) => inputs.iter().find(|i| i.name == *used),
            None => inputs.first(),
        };
        let chosen = chosen.map(|input| input.name.clone());
        let listed = inputs.into_iter().map(|i| (i.name, i.label));
        (listed.collect(), chosen)
    }

    /// How long the voice being recorded onto this timeline is, in seconds: 0 until it plays.
    pub(super) fn voice_on(&self, node: NodeId) -> Option<f64> {
        let voice = self.backstage.voices.on.as_ref()?;
        let fps = self.doc.graph().get(node)?.timeline()?.fps;
        (voice.node == node).then_some(match voice.stage {
            Stage::Opening | Stage::Asked | Stage::Ending(None) => 0.0,
            Stage::Playing(at) | Stage::Ending(Some(at)) => {
                (at.head - fps.seconds(voice.start)).max(0.0)
            }
        })
    }

    /// Whether a voice is being recorded.
    pub(in crate::app) fn recording_voice(&self) -> bool {
        self.backstage.voices.on.is_some()
    }

    pub(super) fn answer_voice(&mut self, node: NodeId, ask: VoiceAsk) {
        match ask {
            VoiceAsk::Use(name) => self.prefs.set_voice_input(name),
            VoiceAsk::Look => self.link.send(Msg::ForgetDevices),
            VoiceAsk::Record => {
                if let Err(why) = self.record_voice(node) {
                    self.fail(format!("no voice recorded: {why}"));
                }
            }
            VoiceAsk::Stop => self.end_voice(true),
            VoiceAsk::Discard => self.end_voice(false),
        }
    }

    /// Record the chosen input onto this timeline from its playhead on, until
    /// [`Self::end_voice`]. Nothing is opened before this, and nothing here waits.
    ///
    /// # Errors
    /// It cannot now, and why.
    pub fn record_voice(&mut self, node: NodeId) -> Result<(), String> {
        if self.rendering() {
            return Err("a render is running: cancel it first".to_owned());
        }
        if self.recording_voice() {
            return Err("one is being recorded".to_owned());
        }
        self.synth_runs()?;
        if self.timeline_in_front() != Some(node) {
            return Err("the timeline does not play by itself while the show is out".to_owned());
        }
        let (_, chosen) = self.voices_offered();
        let input = (self.voice_inputs().into_iter()).find(|i| Some(&i.name) == chosen.as_ref());
        let input = input.ok_or("choose an input first")?;
        let timeline = self.doc.graph().get(node).and_then(|n| n.timeline());
        let fps = timeline.ok_or("it is not a timeline")?.fps;
        let start = self.playhead(node);
        let paths = self.project.asset_paths();
        self.prefs.set_voice_input(input.name.clone());
        let take = Take::start(input, move || {
            let (file, path, reference) = (paths.numbered("Voice", "wav"))
                .map_err(|e| format!("its file could not be made: {e}"))?;
            Ok(Made {
                file,
                path,
                reference,
            })
        })?;
        self.timeline_transport(node, transport::Command::Pause);
        self.timeline_transport(node, transport::Command::Seek(fps.seconds(start)));
        self.backstage.voices.on = Some(Voice {
            take,
            node,
            root: self.project.root().to_path_buf(),
            start,
            stage: Stage::Opening,
        });
        Ok(())
    }

    /// Close the input and stop the timeline. The voice lands once its file is whole, or is thrown
    /// away with the playhead back where it was.
    pub fn end_voice(&mut self, keep: bool) {
        let Some(voice) = &mut self.backstage.voices.on else {
            return;
        };
        let kept = match voice.stage {
            Stage::Ending(_) => return,
            Stage::Playing(against) if keep => Some(against),
            _ => None,
        };
        voice.stage = Stage::Ending(kept);
        if kept.is_some() {
            voice.take.stop();
        } else {
            voice.take.discard();
        }
        let (node, start) = (voice.node, voice.start);
        self.timeline_transport(node, transport::Command::Pause);
        self.link.send(Msg::RunOn(None));
        let timeline = self.doc.graph().get(node).and_then(|n| n.timeline());
        if let Some(fps) = timeline.map(|t| t.fps).filter(|_| kept.is_none()) {
            self.timeline_transport(node, transport::Command::Seek(fps.seconds(start)));
        }
    }

    /// Take the voice being recorded on by a frame, and put it down where it is over. It never
    /// waits.
    pub(in crate::app) fn keep_voice(&mut self, ctx: &Context) {
        let Some(voice) = &self.backstage.voices.on else {
            return;
        };
        ctx.request_repaint();
        let (node, start) = (voice.node, voice.start);
        let heard = voice.take.heard();
        if let (Stage::Ending(kept), true) = (voice.stage, heard.done) {
            if let Some(voice) = self.backstage.voices.on.take() {
                self.land_voice(&voice, kept, &heard);
            }
            return;
        }
        let shown = self.timeline_in_front() == Some(node)
            && self.timeline_here().is_some_and(|(here, _)| here == node);
        let timeline = self.doc.graph().get(node).and_then(|n| n.timeline());
        let snapshot = self.link.snapshot();
        let (head, clock) = (snapshot.heads.get(&node).copied(), snapshot.clock);
        let (Some(timeline), Some(head), true) = (timeline, head, shown && !heard.done) else {
            self.end_voice(true);
            return;
        };
        let from = timeline.fps.seconds(start);
        let next = match voice.stage {
            Stage::Opening if heard.seconds() >= AHEAD && !head.playing => {
                self.link.send(Msg::RunOn(Some(node)));
                self.timeline_transport(node, transport::Command::Play);
                Stage::Asked
            }
            Stage::Asked if head.playing => {
                let gone = head.at - from;
                let read = clock.at.unwrap_or_else(Instant::now);
                let ago = Duration::try_from_secs_f64(gone).unwrap_or_default();
                Stage::Playing(Against {
                    zero: read.checked_sub(ago).unwrap_or(read),
                    elapsed: clock.elapsed - gone,
                    head: head.at,
                })
            }
            Stage::Playing(against) => {
                let due = from + clock.elapsed - against.elapsed;
                if !head.playing || (head.at - due).abs() > NEAR {
                    self.end_voice(true);
                    return;
                }
                Stage::Playing(Against {
                    head: head.at,
                    ..against
                })
            }
            stage => stage,
        };
        if let Some(voice) = &mut self.backstage.voices.on {
            voice.stage = next;
        }
    }

    /// Put a voice that is over on its timeline: one step, and what is selected. Whatever there is
    /// of it is in the project's media, whether or not it can go down.
    fn land_voice(&mut self, voice: &Voice, kept: Option<Against>, heard: &Heard) {
        let why = heard.failed.clone();
        let Some(file) = heard.file.clone() else {
            if let Some(why) = why {
                self.fail(format!("no voice recorded: {why}"));
            }
            return;
        };
        let name = name_of(Path::new(&file));
        self.backstage.voices.last = Some((file.clone(), Arc::clone(&heard.wave)));
        if !self.project.is_at(&voice.root) {
            let there = voice.root.join(&file);
            self.fail(format!("the voice is in {}", there.display()));
            return;
        }
        // What was read of it while it was being written is not what it is.
        self.media.forget_asset(&file, &self.project);
        let timeline = self.doc.graph().get(voice.node).and_then(|n| n.timeline());
        let place = timeline.zip(kept).and_then(|(timeline, kept)| {
            Some((timeline, voice.placed(heard, kept, timeline.fps)?))
        });
        let Some((timeline, (over, from))) = place else {
            let why = why.map_or_else(String::new, |why| format!("{why}: "));
            self.fail(format!("{why}{name} is in Media and not on the timeline"));
            return;
        };
        let (changes, clip) = voicing(timeline, Source::Sound(file), over, from);
        let edit = Command::EditTimeline {
            node: voice.node,
            edit: Edit::new("Record voice", changes),
        };
        self.end_gesture();
        if let Err(e) = self.apply(edit) {
            self.fail(format!("{name} is in Media and not on the timeline: {e}"));
            return;
        }
        self.end_gesture();
        let desk = self.desks.entry(voice.node).or_default();
        desk.selected = BTreeSet::from([clip]);
        match why {
            Some(why) => self.fail(format!("{why}: what was said is kept in {name}")),
            None => self.say(format!("recorded {name}")),
        }
    }

    /// This timeline with the voice being recorded onto it as it would be by now.
    pub(super) fn with_voice(&self, node: NodeId, timeline: &Timeline) -> Option<Arc<Timeline>> {
        let voice = self.backstage.voices.on.as_ref();
        let voice = voice.filter(|voice| voice.node == node)?;
        let (Stage::Playing(against) | Stage::Ending(Some(against))) = voice.stage else {
            return None;
        };
        let heard = voice.take.heard();
        let (over, from) = voice.placed(&heard, against, timeline.fps)?;
        let (changes, _) = voicing(timeline, Source::Sound(heard.file?), over, from);
        timeline.apply(&changes).ok().map(Arc::new)
    }

    /// End a voice that is being recorded, kept, before this is done. False where there is none.
    pub(in crate::app) fn voice_before(&mut self, pending: &Pending) -> bool {
        if !self.recording_voice() {
            return false;
        }
        self.end_voice(true);
        self.backstage.voices.then = Some(pending.clone());
        true
    }

    /// What waited for a voice to be kept, once it has been.
    pub(in crate::app) fn after_voice(&mut self) -> Option<Pending> {
        if self.recording_voice() {
            return None;
        }
        self.backstage.voices.then.take()
    }

    /// **Test seam.** Record voices from these and from no input of the machine.
    #[doc(hidden)]
    pub fn set_voice_sources(&mut self, sources: Vec<Input>) {
        self.voice_sources = Some(sources);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At 25 frames a second, from frame 50, with the playhead in the middle of frame 74: 25
    /// frames, a fifth of a second into the file.
    #[test]
    fn a_voice_starts_where_the_playhead_did() {
        let fps = Fps::whole(25);
        assert_eq!(placed(fps, (50, 2.98), 0.2, 9.0), Some(((50, 25), 0.2)));
        // Only as many of them as there is sound for: 0.6 s after the start is 15.
        assert_eq!(placed(fps, (50, 2.98), 0.2, 0.8), Some(((50, 15), 0.2)));
    }

    /// The first of it came 0.05 s after the playhead moved, which is within the second frame: the
    /// clip starts on the third, 0.03 s into the file.
    #[test]
    fn a_voice_that_came_late_starts_on_the_first_frame_it_fills() {
        let ((start, length), from) =
            placed(Fps::whole(25), (50, 2.98), -0.05, 9.0).expect("there is some of it");
        assert_eq!((start, length), (52, 23));
        assert!((from - 0.03).abs() < 1e-9, "{from}");
    }

    #[test]
    fn a_voice_of_no_frame_is_none() {
        let fps = Fps::whole(25);
        assert_eq!(placed(fps, (50, 2.0), 0.2, 0.22), None);
        assert_eq!(placed(fps, (50, 2.0), -0.3, 9.0), None);
    }

    #[test]
    fn a_moment_is_before_or_after_another() {
        let now = Instant::now();
        let later = now + Duration::from_millis(250);
        assert_eq!((since(later, now), since(now, later)), (0.25, -0.25));
    }
}
