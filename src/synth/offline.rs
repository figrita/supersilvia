// SPDX-License-Identifier: AGPL-3.0-or-later

//! An offline render: the Output rendered to a PNG sequence or a video, one frame per frame,
//! with time a function of the frame index and nothing dropped.
//!
//! **It runs on the synth thread**, because everything it drives is the synth's: the clock,
//! every `CpuNode`, the renderer and the context the frames are drawn on. The editor asks for
//! one with [`super::Msg::StartRender`], watches it through the snapshot, and stops it with
//! [`super::Msg::CancelRender`]; `app/render.rs` is what reads the settings off the node and
//! what draws the banner.
//!
//! Per tick, in place of the live beat: [`Synth::render_frame`] takes the frames the renderer
//! has read back and hands them to the writer, then drives the clock and the transport's
//! playhead to the next frame, `T = (n − warm) / fps`, and ticks the graph — the open workspaces, exactly what live play ticks — and draws it. A step
//! happens only once the previous one has been drawn, since the count of captures the
//! renderer has issued is what tells a drawn frame from a stepped one, and only while the
//! writer has room, which is the back-pressure that slows the stepper rather than losing a
//! frame. The document is closed for the length of it: `App::apply` refuses every command.
//!
//! **A render is done when its file is.** With the last frame handed over the writer's queue is
//! closed, and the writer closes the file on its own thread and looks at what is on disk; only
//! then does the render end, as done or as failed with the reason. The synth polls for that and
//! never waits, a canceled render's file closing the same way.
//! See [docs/rendering.md](../../docs/rendering.md#the-render-job).

use super::Synth;
use crate::app::render::{Format, Outcome, RenderSettings};
use crate::audio::monitor::{Listening, Monitor};
use crate::audio::tape::{Stereo, Takes, Tape};
use crate::clock::{Clock, Stepper, Warmup};
use crate::compile::UniformProvider;
use crate::graph::NodeId;
use crate::video::fault::whole;
use crate::video::png;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How many frames may wait for the writer before the stepper holds.
const WRITER_DEPTH: usize = 8;

/// How many ticks a render may go without the Output drawing before it is given up on: an
/// Output that never draws would otherwise hold the document closed for good.
const HOLD_LIMIT: u32 = 600;

/// How long a render holds one frame for a clip's decoder, or a Text node's drawing, before it
/// draws what has arrived.
/// A frame of an all-intra clip is milliseconds; this is a decoder that has stopped.
const WAIT_LIMIT: Duration = Duration::from_secs(5);

/// How long a render waits for the program it draws with — the Output's program to link —
/// before it is given up on.
const LINK_LIMIT: Duration = Duration::from_secs(60);

/// The render in progress.
#[allow(clippy::struct_excessive_bools)] // each is true or not on its own
pub struct Render {
    output: NodeId,
    /// The editor's number for this render, carried out on the outcome.
    seq: u64,
    /// Where the playhead is on the first frame kept: a timeline's own first exported frame,
    /// and 0 for any other Output.
    from: f64,
    stepper: Stepper,
    /// Where the frames are going, so the outcome can say so.
    destination: PathBuf,
    /// The Output's size at the start, which every captured frame must be. The film's size,
    /// not the size it is drawn at: a supersampled render draws larger and the renderer
    /// brings each frame back down to this before it is read back.
    size: (u32, u32),
    /// Every Output starts from black: a black warm-up, and any film of a timeline, whose patches
    /// begin where their clips do and not from what the show had on them.
    blank: bool,
    /// How much larger than `size` every frame is drawn: 1, 2 or 4.
    scale: u32,
    /// How each captured frame is read back for the writer: straight for a PNG and a GIF,
    /// which carry alpha; premultiplied for a video, whose encoder drops it, so the color it
    /// encodes is the picture over black.
    alpha: crate::render::readback::Alpha,
    /// The live clock, put back when the render ends.
    live: Clock,
    /// The live show's transport, put back whole when the render ends.
    transport: crate::transport::Transport,
    /// Every CPU node's live instance the render runs a fresh one in place of, and where each
    /// node last read the transport, put back when the render ends: the live show carries on
    /// as the render found it.
    parked: HashMap<NodeId, (&'static str, Box<dyn crate::nodes::CpuNode>)>,
    seen: HashMap<NodeId, crate::transport::Seen>,
    /// Every free-running node's own playheads, which the render starts again from its first
    /// frame, put back with them.
    paces: HashMap<NodeId, crate::nodes::timing::Pace>,
    /// Where the Main Input's file was, put back with it.
    live_position: f64,
    /// What is recorded in the film, which is nothing of the show's.
    pub(super) reels: crate::audio::reel::Reels,
    /// What makes the live show's sound, which stands still for the length of it.
    sound: super::sound::Sound,
    /// The frames the live show's CPU nodes had published, and what its taps last measured,
    /// put back with them.
    frames: HashMap<crate::graph::PortRef, std::sync::Arc<crate::nodes::Frame>>,
    readbacks: HashMap<NodeId, [u32; crate::compile::TAP_WORDS]>,
    /// Frames stepped, and captures the renderer had issued at the last collect.
    stepped: u32,
    issued: u64,
    /// Captured frames received, warm-up included.
    captured: u32,
    /// The Output's drops when the capture began: one more is a frame the film is missing.
    drops_at_start: u64,
    capturing: bool,
    /// Ticks in a row that neither stepped nor collected.
    holds: u32,
    /// The frame stepped last is held for a clip's decoder, since this moment: it is ticked
    /// again where it is, and drawn once every clip has the frame it asked for.
    waiting: Option<Instant>,
    /// The first frame was ticked before every file was read and converted, so what the nodes
    /// made of it is not the film's: it is ticked again as the first once they are.
    unready: bool,
    /// No frame is stepped while the program it would be drawn with is still on its way, nor
    /// drawn while a simulation's is, since this moment: see `Synth::program_ready` and
    /// `Synth::worlds_ready`.
    linking: Option<Instant>,
    canceled: bool,
    /// How it ends once the writer has closed what was written.
    ending: Option<Outcome>,
    writer: Writer,
    /// What is heard, where the film has sound.
    tape: Option<Listening>,
}

impl Render {
    /// Does the next job blank every Output first, before anything is drawn.
    pub fn wants_clear(&self) -> bool {
        self.blank && self.issued == 0
    }

    /// Is there nothing to draw: the last frame stepped has been drawn, or none has, or the
    /// render is over and its file is closing. A job built now suspends every Output, so a tick
    /// that stepped nothing — the writer was full, the run is over — draws nothing, and a
    /// feedback ring advances once per frame of the film rather than once per tick.
    pub fn holding(&self) -> bool {
        self.ending.is_some() || self.issued >= u64::from(self.stepped)
    }

    pub fn cancel(&mut self) {
        self.canceled = true;
    }

    pub fn output(&self) -> NodeId {
        self.output
    }

    /// The supersampling multiplier, which is what the Output is drawn at for the length of
    /// the render and what its capture divides back out.
    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// How the capture reads each frame back for the writer.
    pub fn alpha(&self) -> crate::render::readback::Alpha {
        self.alpha
    }
}

/// A thread writing the frames — PNGs, a video through the hardware encoder, or a GIF — so
/// no encode is ever on the synth thread either.
struct Writer {
    tx: Option<SyncSender<(u32, Vec<u8>)>>,
    handle: Option<std::thread::JoinHandle<()>>,
    written: Arc<AtomicU32>,
    error: Arc<Mutex<Option<String>>>,
    /// Sound the writer has not taken yet.
    sound: Arc<Mutex<Vec<Stereo>>>,
    /// Frames sent and not yet written.
    sent: u32,
}

impl Writer {
    fn spawn(
        destination: PathBuf,
        size: (u32, u32),
        fps: f64,
        format: Format,
        sound: bool,
    ) -> Result<Self, String> {
        // Opened before the first frame, so a machine with no encoder refuses the render
        // rather than failing it a frame in.
        let mut encoder = match format {
            Format::PngSequence => {
                std::fs::create_dir_all(&destination).map_err(|e| e.to_string())?;
                None
            }
            Format::Video => Some(File::Video(crate::video::encode::Encoder::open(
                &destination,
                size,
                fps,
                crate::video::encode::Shape { live: false, sound },
            )?)),
            Format::Gif => Some(File::Gif(crate::video::gif::Writer::start(
                &destination,
                size.0,
                size.1,
                fps,
            )?)),
        };
        let (tx, rx) = sync_channel::<(u32, Vec<u8>)>(WRITER_DEPTH);
        let written = Arc::new(AtomicU32::new(0));
        let error = Arc::new(Mutex::new(None));
        let sound = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&sound);
        let (count, failure) = (Arc::clone(&written), Arc::clone(&error));
        let handle = std::thread::Builder::new()
            .name("render-writer".into())
            .spawn(move || {
                let fail = |what: String| {
                    *failure
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(what);
                };
                for (index, rgba) in rx {
                    let result = if let Some(encoder) = &mut encoder {
                        encoder
                            .hear(&taken(&heard))
                            .and_then(|()| encoder.push(&rgba))
                    } else {
                        let image = png::Image {
                            width: size.0,
                            height: size.1,
                            rgba,
                        };
                        let path = destination.join(format!("{index:05}.png"));
                        png::write(&path, &image)
                    };
                    if let Err(e) = result {
                        fail(e);
                        return;
                    }
                    count.fetch_add(1, Ordering::Release);
                }
                // The channel closed: the render is over, or canceled, and what was pushed
                // is closed into a file either way.
                let closed = match encoder.take() {
                    Some(mut encoder) => encoder
                        .hear(&taken(&heard))
                        .and_then(|()| encoder.finish())
                        .and_then(|file| whole(&file)),
                    None => (0..count.load(Ordering::Acquire))
                        .try_for_each(|i| whole(&destination.join(format!("{i:05}.png")))),
                };
                if let Err(e) = closed {
                    fail(e);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            tx: Some(tx),
            handle: Some(handle),
            written,
            error,
            sound,
            sent: 0,
        })
    }

    /// The next of the sound. Handed over ahead of the pictures it goes with, which are still on
    /// the GPU.
    fn hear(&self, sound: Vec<Stereo>) {
        self.sound
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(sound);
    }

    fn written(&self) -> u32 {
        self.written.load(Ordering::Acquire)
    }

    fn error(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Frames handed over and not yet on disk.
    fn backlog(&self) -> usize {
        (self.sent - self.written()) as usize
    }

    fn send(&mut self, index: u32, rgba: Vec<u8>) -> Result<(), String> {
        let Some(tx) = &self.tx else {
            return Err("the writer is closed".to_string());
        };
        match tx.try_send((index, rgba)) {
            Ok(()) => {
                self.sent += 1;
                Ok(())
            }
            Err(TrySendError::Full(_)) => Err("the writer fell behind its backlog".to_string()),
            Err(TrySendError::Disconnected(_)) => Err(self
                .error()
                .unwrap_or_else(|| "the writer stopped".to_string())),
        }
    }

    /// No more frames: the writer writes what is queued and closes the file on its own thread.
    fn close(&mut self) {
        self.tx = None;
    }

    /// Once closed, whether the file is too, or why it is not. `None` until then.
    fn closed(&mut self) -> Option<Result<(), String>> {
        if self.handle.as_ref().is_some_and(|h| !h.is_finished()) {
            return None;
        }
        let died = self.handle.take().is_some_and(|h| h.join().is_err());
        Some(match self.error() {
            Some(e) => Err(e),
            None if died => Err("the writer stopped without a word".to_string()),
            None => Ok(()),
        })
    }
}

/// The sound handed over since it was last asked for.
fn taken(sound: &Mutex<Vec<Stereo>>) -> Vec<Stereo> {
    std::mem::take(
        &mut *sound
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

/// A single-file writer: a video or a GIF.
enum File {
    Video(crate::video::encode::Encoder),
    Gif(crate::video::gif::Writer),
}

impl File {
    fn push(&mut self, rgba: &[u8]) -> Result<(), String> {
        match self {
            Self::Video(e) => e.push(rgba),
            Self::Gif(g) => g.push(rgba),
        }
    }

    fn hear(&mut self, sound: &[Stereo]) -> Result<(), String> {
        match self {
            Self::Video(e) => e.hear(sound),
            Self::Gif(_) => Ok(()),
        }
    }

    fn finish(self) -> Result<PathBuf, String> {
        match self {
            Self::Video(e) => e.finish(),
            Self::Gif(g) => g.finish(),
        }
    }
}

impl Synth {
    /// Begin a render. Every CPU node is reset and the live clock is put aside.
    pub(super) fn start_render(&mut self, output: NodeId, settings: &RenderSettings, seq: u64) {
        if self.offline.is_some() {
            return;
        }
        // A render steps the clock a recording follows: never both.
        if self.recording() {
            self.outcome = Some((seq, Outcome::Failed("a recording is running".to_string())));
            return;
        }
        let size = self
            .graph
            .get(output)
            .map_or(crate::nodes::output::DEFAULT_RESOLUTION, |n| {
                crate::nodes::output::resolution_of(n)
            });
        // 1, 2 or 4, and never a size the Output's own resolution does not divide by: the
        // film is `size` and the capture brings the drawn frame down to exactly that.
        let scale = match settings.supersample {
            2 if size.0.is_multiple_of(2) && size.1.is_multiple_of(2) => 2,
            4 if size.0.is_multiple_of(4) && size.1.is_multiple_of(4) => 4,
            _ => 1,
        };
        // Before the file is opened, since every frame of a size the GPU refuses is blank.
        let held = self
            .renderer
            .as_ref()
            .map_or(Ok(()), |r| crate::render::ring::holds(r.gpu(), size, scale));
        if let Err(e) = held {
            self.outcome = Some((seq, Outcome::Failed(e)));
            return;
        }
        let timeline = self.graph.get(output).and_then(|n| n.timeline());
        // A device says nothing in a render, and a file with nothing to hear has no sound.
        let of_timeline = timeline.is_some();
        let main = self.main_input.plays_in_a_render(of_timeline);
        let sound = (settings.sound)
            .filter(|takes| settings.format == Format::Video && (*takes != Takes::Main || main));
        // A timeline's film begins where the part of it that is exported does.
        let from = timeline.map_or(0.0, |t| t.fps.seconds(t.span().0));
        let writer = match Writer::spawn(
            settings.destination.clone(),
            size,
            settings.fps,
            settings.format,
            sound.is_some(),
        ) {
            Ok(w) => w,
            Err(e) => {
                self.outcome = Some((seq, Outcome::Failed(e)));
                return;
            }
        };
        self.heads.roll(output, &self.transport);
        let parked = self.set_aside_cpu();
        // And what the live show reads next off the GPU: every world a node steps there, which
        // the render grows afresh from each node's seed as it does the nodes' own state, and
        // every Output's latest frame, which feedback reads and the render draws over. With
        // them, the frames the CPU nodes published and what the taps last measured.
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.park_live();
        }
        let frames = self.frames.clone();
        let readbacks = self.readbacks.clone();
        let seen = self.seen.clone();
        let paces = std::mem::take(&mut self.paces);
        self.reset_cpu();
        let mut heard = std::mem::take(&mut self.sound);
        heard.end_preview();
        self.sound.look_again();
        let live = std::mem::take(&mut self.clock);
        let live_position = self.main_input.position();
        let stepper = Stepper::new(settings.fps, settings.frames, settings.warmup);
        // The first frame's time, as a seek: every gear is born again on the tick it lands,
        // where the playhead puts it, so each one is at the start of its cycle on the first
        // kept frame, at playhead zero.
        let transport = self.transport.start_render(from + stepper.place_of(0));
        // On the film's own clock, whose zero is its first frame.
        let monitor = Monitor::shared();
        monitor.set_rendering(true);
        let tape = sound.map(|takes| monitor.listen(Tape::new(takes, 0.0, 0.0)));
        self.offline = Some(Render {
            tape,
            output,
            seq,
            from,
            stepper,
            destination: settings.destination.clone(),
            size,
            blank: settings.warmup == Warmup::Black || of_timeline,
            scale,
            alpha: match settings.format {
                Format::Video => crate::render::readback::Alpha::Premultiplied,
                Format::PngSequence | Format::Gif => crate::render::readback::Alpha::Straight,
            },
            live,
            transport,
            parked,
            seen,
            paces,
            live_position,
            reels: crate::audio::reel::Reels::of_film(),
            sound: heard,
            frames,
            readbacks,
            stepped: 0,
            issued: 0,
            captured: 0,
            drops_at_start: 0,
            capturing: false,
            holds: 0,
            waiting: None,
            unready: false,
            linking: None,
            canceled: false,
            ending: None,
            writer,
        });
        self.outcome = None;
    }

    /// One tick of a render: collect, step, draw. Called by [`Synth::step`] in place of the
    /// live beat for as long as one is running.
    pub(super) fn render_frame(&mut self) {
        // Only a recording's writer still closing its file: nothing records beside a render.
        self.record_collect();
        // And only a take of a timeline's rows closing its files. None of them is heard in it.
        self.follow_roll();
        self.hear_rows();
        self.render_collect();
        self.render_step();
        // Always, whether or not a frame was stepped: a job built while the render holds
        // suspends every Output, so a tick that stepped nothing draws nothing — but the
        // renderer still allocates the Output's targets from the job, and `set_capturing`
        // is what waits on those. A render that never drew would otherwise never start.
        self.render();
        self.publish();
    }

    /// Take what the renderer has read back, hand it to the writer, and end the render when
    /// everything is on disk. Before the first step, this is also what turns the capture on.
    fn render_collect(&mut self) {
        let Some(r) = &mut self.offline else { return };
        let output = r.output;
        if r.ending.is_some() {
            self.render_close();
            return;
        }
        if self.renderer.is_none() {
            // Nothing will ever draw it. A cancel still lands, and a render nothing can draw
            // is given up on rather than holding the document closed for good.
            let Some(r) = &mut self.offline else { return };
            if r.canceled {
                self.finish_render(Outcome::Canceled);
                return;
            }
            r.holds += 1;
            if r.holds > HOLD_LIMIT {
                self.finish_render(Outcome::Failed("no GPU to render with".to_string()));
            }
            return;
        }
        if r.canceled {
            self.set_capturing(output, false);
            self.finish_render(Outcome::Canceled);
            return;
        }
        if let Some(e) = r.writer.error() {
            self.set_capturing(output, false);
            self.finish_render(Outcome::Failed(e));
            return;
        }
        if !r.capturing && r.stepped < r.stepper.len() {
            if self.set_capturing(output, true) {
                let dropped = self.dropped(output);
                let Some(r) = &mut self.offline else { return };
                r.capturing = true;
                r.drops_at_start = dropped;
            } else {
                let Some(r) = &mut self.offline else { return };
                r.holds += 1;
                if r.holds > HOLD_LIMIT {
                    self.finish_render(Outcome::Failed("the Output never drew".to_string()));
                }
                return;
            }
        }
        let issued = self
            .renderer
            .as_ref()
            .map_or(0, |rr| rr.captures_issued(output));
        let dropped = self.dropped(output);
        let Some(r) = &mut self.offline else { return };
        // Only a frame stepped and not drawn is the Output holding the render up. A tick
        // that stepped nothing because the writer is full — a GIF quantizing, a slow disk —
        // or because every frame is drawn and the writer is finishing is the writer's time,
        // and it has no limit; a frame held for a clip is not stepped until it is drawn, and
        // its own limit is `WAIT_LIMIT`.
        if issued == r.issued
            && r.stepped > 0
            && issued < u64::from(r.stepped)
            && r.waiting.is_none()
        {
            r.holds += 1;
        } else {
            r.holds = 0;
        }
        r.issued = issued;
        if r.capturing && dropped > r.drops_at_start {
            self.set_capturing(output, false);
            self.finish_render(Outcome::Failed(
                "the GPU did not finish a frame in time".to_string(),
            ));
            return;
        }
        if r.holds > HOLD_LIMIT {
            self.set_capturing(output, false);
            self.finish_render(Outcome::Failed("the Output stopped drawing".to_string()));
            return;
        }
        // Every frame has been drawn: nothing more is wanted from the GPU, and the frames
        // any further draws would read are not the film's.
        if r.capturing && r.issued >= u64::from(r.stepper.len()) {
            self.set_capturing(output, false);
            if let Some(r) = &mut self.offline {
                r.capturing = false;
            }
        }
        let captured = self
            .renderer
            .as_mut()
            .map(|rr| rr.take_captured(output))
            .unwrap_or_default();
        for bytes in captured {
            let Some(r) = &mut self.offline else { return };
            let i = r.captured;
            r.captured += 1;
            if i >= r.stepper.len() {
                continue;
            }
            let Some(kept) = r.stepper.kept_index(i) else {
                continue;
            };
            if bytes.len() != (r.size.0 * r.size.1 * 4) as usize {
                self.finish_render(Outcome::Failed(format!(
                    "frame {kept} came back the wrong size"
                )));
                return;
            }
            if let Err(e) = r.writer.send(kept, bytes) {
                self.set_capturing(output, false);
                self.finish_render(Outcome::Failed(e));
                return;
            }
        }
        let Some(r) = &self.offline else { return };
        if r.captured >= r.stepper.len() {
            let (last, heard) = (r.stepper.time_of(r.stepper.len()), r.tape.is_some());
            let playhead = r.from + last;
            // What is heard while the last frame is on screen is what plays from it to the frame
            // that would follow, so that frame is stepped to and never drawn.
            if heard {
                self.clock.set_elapsed(last);
                self.transport.drive(playhead, last);
                self.film_heads(false);
                self.main_input.drive(Some(playhead));
                self.tick(f32::INFINITY);
                self.say_sound(true);
                if let Some(r) = &self.offline
                    && let Some(tape) = &r.tape
                {
                    r.writer.hear(tape.rest(last));
                }
            }
            let Some(r) = &self.offline else { return };
            let film = self.cpu.get(&output);
            let done = Outcome::Done {
                frames: r.stepper.frames(),
                destination: r.destination.clone(),
                without: film.map_or_else(Vec::new, |(_, node)| node.without().to_vec()),
            };
            self.finish_render(done);
        }
    }

    /// Take no more frames, and end the render as `outcome` once the writer has closed the file.
    fn finish_render(&mut self, outcome: Outcome) {
        if let Some(r) = &mut self.offline {
            r.writer.close();
            r.ending = Some(outcome);
        }
        self.render_close();
    }

    /// End a render whose writer has finished. A film its writer could not finish is a failure,
    /// whatever the frames did, and a render that failed already keeps its own reason.
    fn render_close(&mut self) {
        let Some(r) = &mut self.offline else { return };
        let Some(closed) = r.writer.closed() else {
            return;
        };
        let outcome = match (r.ending.take(), closed) {
            (Some(Outcome::Done { .. }) | None, Err(e)) => Outcome::Failed(e),
            (Some(outcome), _) => outcome,
            (None, Ok(())) => Outcome::Canceled,
        };
        self.end_render(outcome);
    }

    fn set_capturing(&mut self, output: NodeId, on: bool) -> bool {
        let scale = self.offline.as_ref().map_or(1, Render::scale);
        let alpha = self
            .offline
            .as_ref()
            .map_or_else(Default::default, Render::alpha);
        self.renderer
            .as_mut()
            .is_some_and(|r| r.set_capturing(output, on, scale, alpha))
    }

    fn dropped(&self, output: NodeId) -> u64 {
        self.renderer
            .as_ref()
            .map_or(0, |r| r.dropped_frames(output))
    }

    /// Drive the clock to the next frame and tick the graph, if the last frame stepped has
    /// been drawn and the writer has room. Returns whether a frame was stepped.
    fn render_step(&mut self) -> bool {
        let Some(r) = &mut self.offline else {
            return false;
        };
        if !r.capturing
            || r.canceled
            || r.ending.is_some()
            || r.stepped >= r.stepper.len()
            || r.issued < u64::from(r.stepped)
        {
            return false;
        }
        // The writer's room gates a new frame and the drawing of a held one, never the
        // re-tick that lets a held clip's decoder deliver: the wait's five seconds are the
        // decoder's, not the writer's.
        let full = r.writer.backlog() >= WRITER_DEPTH;
        let first = r.stepped == 0;
        let t = r.stepper.time_of(r.stepped);
        let playhead = r.from + r.stepper.place_of(r.stepped);
        let held = r.waiting;
        if let Some(since) = held {
            // The frame is held for a clip: only what is waiting ticks again, with the
            // transport where it was, so it sees no advance and asks for the same frame, and
            // nothing else takes a second step.
            let mut waiting: HashSet<NodeId> = self.waiting().into_iter().collect();
            let input = self.main_input.waiting();
            if input {
                // The nodes that hand on what the Main Input has wait with it, or they keep what
                // came before.
                let readers = self.graph.iter().filter(|(_, n)| {
                    n.def.slug == "maininput" || crate::nodes::beattracker::is_one(n)
                });
                waiting.extend(readers.map(|(id, _)| id));
            }
            if input || !waiting.is_empty() {
                self.tick_only(f32::INFINITY, Some(&waiting));
            }
            // A file being converted takes as long as it takes, and the limit is a frame's.
            let preparing = self.preparing();
            let Some(r) = &mut self.offline else {
                return false;
            };
            if preparing {
                r.waiting = Some(Instant::now());
            } else if std::mem::take(&mut r.unready) {
                r.waiting = Some(Instant::now());
                self.reset_cpu();
                self.tick(f32::INFINITY);
            }
            if (!self.waiting().is_empty() || self.main_input.waiting())
                && (preparing || since.elapsed() < WAIT_LIMIT)
            {
                return false;
            }
            if !self.worlds_ready() {
                self.hold_for_link("a simulation's program never linked");
                return false;
            }
            if full {
                return false;
            }
        } else {
            if full {
                return false;
            }
            if !self.program_ready() {
                self.hold_for_link("the Output's program never linked");
                return false;
            }
            if let Some(r) = &mut self.offline {
                r.linking = None;
            }
            self.clock.set_elapsed(t);
            // Round from the end of a loop, as a loop goes round live.
            let round = playhead < self.transport.playhead();
            if round {
                self.transport.seek(playhead);
            }
            // The playhead at the frame's own time and each frame's advance exactly the step
            // between: a constant speed telescopes to `speed × T` at any frame rate.
            self.transport.drive(playhead, t);
            self.film_heads(round || first);
            // The Main Input's clip and sound file sit at the frame's own time, not where live
            // play left them: an audio-reactive patch renders against the file, exactly.
            self.main_input.drive(Some(playhead));
            // A stepped frame is not a stall: no step is clamped.
            self.tick(f32::INFINITY);
            if !self.waiting().is_empty() || self.main_input.waiting() {
                // A clip asked for a frame its decoder has not delivered: live play would
                // show what it has, and a render waits for the frame the position names.
                let preparing = self.preparing();
                if let Some(r) = &mut self.offline {
                    r.waiting = Some(Instant::now());
                    r.unready = preparing && r.stepped == 0;
                }
                return false;
            }
            if !self.worlds_ready() {
                // The worlds' kernels are known once they have ticked, and their inlets are
                // sent to link by the job this hold draws nothing with.
                if let Some(r) = &mut self.offline {
                    r.waiting = Some(Instant::now());
                }
                return false;
            }
        }
        let Some(r) = &mut self.offline else {
            return false;
        };
        r.waiting = None;
        r.linking = None;
        r.stepped += 1;
        self.say_sound(true);
        self.render_hear(t);
        true
    }

    /// Hand the writer what was heard up to `t` on the film's clock.
    fn render_hear(&self, t: f64) {
        if let Some(r) = &self.offline
            && let Some(tape) = &r.tape
        {
            r.writer.hear(tape.take(t));
        }
    }

    /// Hold a render for a program on its way, and give it up after [`LINK_LIMIT`], saying
    /// `why`.
    fn hold_for_link(&mut self, why: &str) {
        let Some(r) = &mut self.offline else {
            return;
        };
        if r.linking.get_or_insert_with(Instant::now).elapsed() > LINK_LIMIT {
            let output = r.output;
            self.set_capturing(output, false);
            self.finish_render(Outcome::Failed(why.to_string()));
        }
    }

    /// Every Output a render draws: its own, every Output that one reads, and every Output a
    /// simulation's inlet reads, with what it reads in turn. Empty with no render.
    pub(super) fn rendered(&self) -> HashSet<NodeId> {
        let Some(r) = &self.offline else {
            return HashSet::new();
        };
        let fed = self.plan.inlets.iter().flat_map(|i| {
            i.uniforms.iter().filter_map(|(_, p)| match p {
                UniformProvider::NodeTexture { node, .. } => Some(*node),
                _ => None,
            })
        });
        // All of a timeline's patches, so none is still linking when its clip comes up. A patch
        // that is rendered by itself may be made of what a timeline draws.
        let filmed = self.filmed().unwrap_or_default();
        let laid = (filmed.iter()).filter_map(|id| self.graph.get(*id)?.timeline());
        std::iter::once(r.output)
            .chain(laid.flat_map(|t| t.patches()))
            .chain(filmed.iter().copied())
            .chain(fed)
            .filter_map(|id| self.plan.outputs.iter().find(|o| o.node == id))
            .flat_map(|o| std::iter::once(o.node).chain(o.needs.iter().copied()))
            .collect()
    }

    /// Whether the next frame would be drawn with the programs the plan names: none still
    /// crossing to, or linking for, any Output the render draws ([`Synth::rendered`]), or a
    /// pass measuring for it. A render's hold hands a waiting program over without drawing
    /// (`Synth::job`), and a link in flight would otherwise draw the program it replaces into
    /// the film.
    fn program_ready(&self) -> bool {
        let rendered = self.rendered();
        let outputs = rendered.iter().all(|id| {
            let crossing = self.plan.outputs.iter().any(|o| {
                o.node == *id
                    && o.shader.is_some()
                    && matches!(o.mode, super::Mode::Idle | super::Mode::Draw { .. })
            });
            let linking = self.renderer.as_ref().is_some_and(|rr| rr.is_linking(*id));
            !crossing && !linking
        });
        outputs
            && self
                .plan
                .passes
                .iter()
                .filter(|p| p.measures || p.wanted_by.iter().any(|o| rendered.contains(o)))
                .all(|p| {
                    p.shader.is_none()
                        && !self
                            .renderer
                            .as_ref()
                            .is_some_and(|rr| rr.is_pass_linking(p.key))
                })
    }

    /// Whether every simulation can take this frame's steps on this frame's job: every kernel
    /// its passes name and every inlet's program linked, or failed for good. A world that had
    /// to wait would step later in the film than its clock says, and differently each time.
    fn worlds_ready(&mut self) -> bool {
        let Some(renderer) = &mut self.renderer else {
            return true;
        };
        let kernels = renderer.link_simulations(self.sims.values());
        let ticking: HashSet<NodeId> = self.sims.keys().map(|port| port.node).collect();
        kernels
            && self
                .plan
                .inlets
                .iter()
                .filter(|i| ticking.contains(&i.node))
                .all(|i| renderer.is_inlet_linked(i.node, i.name, i.source))
    }

    /// Set every CPU node's live instance aside and put a fresh one in its place, for a render
    /// to run: all but a device's and those that reset where they are
    /// ([`crate::nodes::CpuNode::reset_in_place`]), which [`Synth::reset_cpu`] resets. A Beat
    /// Tracker opens no device, and is given its One back.
    fn set_aside_cpu(&mut self) -> HashMap<NodeId, (&'static str, Box<dyn crate::nodes::CpuNode>)> {
        let mut parked = HashMap::new();
        for (id, (slug, state)) in &mut self.cpu {
            let Some(node) = self.graph.get(*id) else {
                continue;
            };
            let Some(cpu) = node.def.cpu.as_ref() else {
                continue;
            };
            let device = cpu.live && !crate::nodes::beattracker::is_one(node);
            if device || state.reset_in_place() {
                continue;
            }
            parked.insert(*id, (*slug, std::mem::replace(state, (cpu.create)())));
        }
        parked
    }

    /// Hand the synth back to the live show.
    fn end_render(&mut self, outcome: Outcome) {
        let Some(r) = self.offline.take() else {
            return;
        };
        let seq = r.seq;
        if let Outcome::Failed(why) = &outcome {
            log::warn!("render of output {}: {why}", r.output);
        }
        // The live clock was put aside at the start of the render and its `last` is still
        // the wall time it was put aside at. Restoring it as it stands would hand the first
        // live tick an interval the length of the whole render, and the transport would play
        // the show on by that much. So it is re-anchored to now, which is what `set_elapsed`
        // already does for the other direction.
        let mut live = r.live;
        live.reanchor();
        // The live show back as the render found it: every node it set aside, where each node
        // last read the transport, and the transport itself, so nothing sees a jump — a held
        // gear is held where it was, a pad has its wells, an animation runs on.
        for (id, (slug, state)) in r.parked {
            if let Some(entry) = self.cpu.get_mut(&id)
                && entry.0 == slug
            {
                entry.1 = state;
            }
        }
        // And what it read off the GPU: each simulation's world, so a slime mold grows on from
        // where it was, and each Output's frame, so feedback builds on the frame it left; the
        // frames the nodes published and what the taps last measured.
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.restore_live();
        }
        // The render's steps, where it ended holding a frame it had ticked: not the live
        // worlds' work.
        for sim in self.sims.values_mut() {
            sim.passes.clear();
        }
        self.sound = r.sound;
        self.sound.look_again();
        self.frames = r.frames;
        self.readbacks = r.readbacks;
        self.seen = r.seen;
        self.paces = r.paces;
        self.transport.resume(r.transport, live.elapsed());
        self.heads.wrap();
        self.clock = live;
        Monitor::shared().set_rendering(false);
        self.main_input.drive(None);
        self.main_input.set_position(r.live_position);
        // Put back where live play had it, so the return's jump is not added to it as well.
        self.main_input_seen = None;
        self.outcome = Some((seq, outcome));
    }

    /// Where the render is, for the snapshot.
    pub(super) fn offline_report(&self) -> super::snapshot::RenderState {
        super::snapshot::RenderState {
            running: self
                .offline
                .as_ref()
                .map(|r| super::snapshot::RenderProgress {
                    output: r.output,
                    written: r.writer.written(),
                    frames: r.stepper.frames(),
                    destination: r.destination.clone(),
                }),
            outcome: self.outcome.clone(),
        }
    }
}

/// Keeps the module's one public type reachable from the snapshot's `Debug`.
impl std::fmt::Debug for Render {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Render")
            .field("output", &self.output)
            .field("stepped", &self.stepped)
            .field("captured", &self.captured)
            .finish_non_exhaustive()
    }
}
