// SPDX-License-Identifier: AGPL-3.0-or-later

//! The show's sound: what the graph says of it, handed to the engine that makes it
//! ([`crate::audio::engine`]).
//!
//! **A tick says and never plays.** At the end of each it knows what every number is and what
//! fired, and says so for the samples it covers ([`Said`]): a number goes in a straight line from
//! where it was a tick ago, an event is on its own sample. What plays it is one of two:
//!
//! - **Live, a thread of its own** ([`run`]), which the speakers are a clock for. It follows the ticks
//!   a little behind, so what they say is there before it is due, and keeps the monitor's channel a
//!   little ahead. A tick that comes late finds it playing on with what it had.
//! - **Where time is stepped**, a render or a test, the tick itself, for exactly its samples. So a
//!   film has the same sound every time, to the bit, however long a frame took.
//!
//! **A number that moved because something fired moves when it did.** A Step Sequencer's Value and
//! its Gate change at one moment, and a pitch that slid there over the tick would be heard. So a
//! number with something behind it that fired this tick is put where it is at that sample
//! ([`PUT`]), and every other goes in its line.
//!
//! **A preview is a sound of its own**, a click on the wave of a Tape: that node and what is
//! cabled into it, played once more beside the show, whether the show is paused or not. It goes to
//! the speakers alone, so no file has it, no node hears it and nothing cabled to the node changes.
//!
//! **No sound costs nothing**: with no node awake that a sound ends in there is no thread, no
//! device and no work in a tick.

use crate::audio::ear::{self, Ear};
use crate::audio::engine::{
    Change, Endless, Engine, FADE, Outside, PUT, Plan, Played, Program, Said, Told, What, Widths,
};
use crate::audio::monitor::{Monitor, Send, Source};
use crate::audio::taking::{Heard, Tap};
use crate::audio::tape::{Stereo, grid};
use crate::audio::track::RATE;
use crate::graph::{Graph, NodeId, PortRef};
use crate::nodes::action::{Edge, Event, Holds};
use crate::nodes::cpu::{Brought, Touch, edges, number, number_list};
use crate::nodes::sound::End;
use crate::nodes::sound::patch::{ALONE, Ending, Shape, behind, ends, is_had, patch};
use crate::nodes::sound::tape::PLAY;
use crate::project::AssetPaths;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// What went wrong with a sound, on the node it went wrong at.
const BROKE: &str = "This got far too loud, so it is silent for a moment. If a cable goes round \
                     through it, turn something down in the loop.";

/// Seconds it is said for after the last time.
const SAID: f64 = 3.0;

/// Seconds until sound whose thread is gone is begun again.
const AGAIN: f64 = 1.0;

/// What a tick has worked out, for the sound that is made of it.
#[derive(Clone, Copy)]
pub(super) struct Tick<'a> {
    pub graph: &'a Graph,
    pub uniforms: &'a HashMap<PortRef, f64>,
    pub lists: &'a HashMap<PortRef, Vec<f64>>,
    /// The sounds its nodes made for the patches.
    pub sounds: &'a [&'a Brought],
    /// How loud a timeline is on the speakers.
    pub volume: &'a dyn Fn(NodeId) -> f32,
}

/// What fired on a tick.
#[derive(Clone, Copy)]
pub(super) struct Fired<'a> {
    pub actions: &'a HashMap<PortRef, Vec<Event>>,
    pub late: &'a HashMap<PortRef, Vec<Event>>,
    /// The buttons held now and on the tick before.
    pub held: &'a HashSet<PortRef>,
    pub before: &'a HashSet<PortRef>,
    /// The number outputs that were put somewhere.
    pub jumps: &'a HashSet<PortRef>,
}

/// An input that a program reads from outside, what it last said, and what is behind it.
struct Reading<T> {
    to: PortRef,
    said: Option<T>,
    behind: HashSet<NodeId>,
}

impl<T> Reading<T> {
    fn new(to: PortRef, said: Option<T>) -> Self {
        Self {
            to,
            said,
            behind: HashSet::new(),
        }
    }
}

/// What a program is made of, and the last that was.
#[derive(Default)]
struct Made {
    plan: Plan,
    /// None has been made of that plan yet.
    fresh: bool,
    /// How many voices everything had in it, and the sample it began at.
    widths: Widths,
    at: i64,
}

/// See the module.
#[derive(Default)]
pub(super) struct Sound {
    /// The graph, what is awake or where the files are is not what it was.
    stale: bool,
    shape: Shape,
    made: Made,
    /// How many sounds each output in it gives.
    pub voices: HashMap<PortRef, usize>,
    /// Something is heard in it, rather than only listened to.
    speaks: bool,
    numbers: Vec<Reading<f64>>,
    lists: Vec<Reading<Vec<f64>>>,
    presses: Vec<PortRef>,
    givens: Vec<Outside>,
    /// The sample the last tick ended at. `None` before the first.
    at: Option<i64>,
    /// What has fired on this tick: which action, the seconds into it, and what, on which item.
    fired: Vec<(usize, f64, Option<u8>, Edge)>,
    /// What has each action down. A hand on it is the action itself.
    holds: HashMap<PortRef, Holds>,
    /// The items that were let go of by losing what had them down: which action, and which item.
    lost: Vec<(usize, Option<u8>)>,
    /// The nodes that fired on this tick, on which item, and when the last of it was.
    causes: HashMap<(NodeId, Option<u8>), f64>,
    player: Option<Player>,
    /// What came to each node a sound ends in, since it last ticked.
    pub heard: HashMap<NodeId, Vec<Stereo>>,
    /// What each node's own sound last had to say, while it is in the patch.
    pub told: HashMap<NodeId, Told>,
    /// What went wrong, and until when on the show's clock it is said.
    broke: HashMap<NodeId, f64>,
    /// The nodes in a loop that nothing in it holds over, which no graph should have.
    endless: Vec<NodeId>,
    /// When what is heard is begun again, its thread having gone.
    again: Option<f64>,
    preview: Option<Box<Sound>>,
    /// This is a preview, and of this node.
    only: Option<NodeId>,
    /// Where that is heard, and the action that plays it.
    alone: End,
    played_by: &'static str,
    /// Which has begun.
    is_begun: bool,
    /// Where what comes to the rows of a timeline is written down, while it is.
    pub rolling: Option<Rolling>,
}

/// A recording under way, as whoever plays the patches needs to know it.
#[derive(Clone)]
pub(super) struct Rolling {
    pub tap: Tap,
    pub timeline: NodeId,
    /// How many samples ahead of the show's clock the timeline is.
    pub lead: i64,
    /// What is heard from outside in it.
    pub ears: Arc<[Arc<Ear>]>,
}

impl Rolling {
    /// What was `played` from sample `from` of the show's clock, each stretch of it where it belongs.
    /// `heard` is the sample that is heard now where the timeline plays nothing of its own.
    fn write(&self, from: i64, played: &Played, moved: &Moved, heard: Option<f64>) {
        let end = (from + played.mix.len() as i64) as f64;
        // What it played last was heard at the microphone that long ago, and then the player heard
        // something of the timeline.
        let late = ear::latest(&self.ears).map(|ago| {
            let timeline = Monitor::shared().hears(Source::Timeline(self.timeline));
            end - timeline.or(heard).unwrap_or(end) + ago * f64::from(RATE)
        });
        for (stretch, by) in moved.stretches(from, played.mix.len()) {
            let each = played.each.iter().map(|(id, sound)| {
                let (a, b) = (stretch.start, stretch.end.min(sound.len()));
                (*id, sound.get(a..b).unwrap_or_default().to_vec())
            });
            self.tap.hear(Heard {
                at: from + stretch.start as i64 + by + self.lead,
                each: each.collect(),
                late,
            });
        }
    }
}

enum Player {
    Live(Live),
    Stepped(Box<Engine>, Send, Sends),
}

impl Sound {
    /// Look at the graph again on the next tick.
    pub fn look_again(&mut self) {
        self.stale = true;
        if let Some(preview) = &mut self.preview {
            preview.stale = true;
        }
    }

    /// What a hand did on a node's body, where that is to hear it on the speakers: all of a node
    /// from its beginning, or a stop where that is what is heard; or one action of it, each time.
    pub fn touch(&mut self, node: NodeId, touch: &Touch) {
        let (alone, played_by, stops) = match *touch {
            Touch::Preview => (ALONE, PLAY, true),
            Touch::Again => (ALONE, PLAY, false),
            Touch::Hit { press, left, right } => (
                End {
                    left,
                    right,
                    ..ALONE
                },
                press,
                false,
            ),
            Touch::Well { .. } | Touch::Unwell(_) | Touch::Key(_) => return,
        };
        let was = self.preview.take().and_then(|p| p.only);
        self.preview = (!stops || was != Some(node)).then(|| {
            Box::new(Self {
                stale: true,
                only: Some(node),
                alone,
                played_by,
                ..Self::default()
            })
        });
    }

    /// Its thread fades out what it was playing and ends.
    pub fn end_preview(&mut self) {
        self.preview = None;
    }

    /// The node that is heard in a preview, and what that says of itself.
    pub fn previewed(&self) -> Option<(NodeId, &Told)> {
        let preview = self.preview.as_deref()?;
        let node = preview.only?;
        Some((node, preview.told.get(&node)?))
    }

    /// Whether this is a preview that has come to its end.
    fn is_over(&self) -> bool {
        let told = self.only.and_then(|node| self.told.get(&node));
        told.is_some_and(|told| told.ended.is_some() && told.place.is_none())
    }

    /// Whether there is anything to do on a tick.
    fn is_on(&self) -> bool {
        self.player.is_some() || self.made.fresh
    }

    /// Ahead of a tick: take what has been played, and see whether the graph has another sound in
    /// it.
    ///
    /// Of `heard` the rows that are recorded are let through to the speakers.
    pub fn begin(
        &mut self,
        graph: &Graph,
        (awake, heard): (&HashSet<NodeId>, &HashSet<NodeId>),
        files: &AssetPaths,
        now: f64,
    ) {
        if let Some(Player::Live(live)) = &self.player {
            let mut back = live.back.lock().unwrap_or_else(PoisonError::into_inner);
            let played = std::mem::take(&mut *back);
            drop(back);
            self.take(played, now);
        }
        self.broke.retain(|_, until| *until > now);
        if self.again.is_some_and(|at| at <= now) {
            self.again = None;
            self.made.fresh = true;
        }
        if let Some(preview) = &mut self.preview {
            // What is recorded is heard in it, and it records nothing.
            let files = files.with_reels(files.reels().read());
            preview.begin(graph, (awake, heard), &files, now);
            let gone = preview.only.is_none_or(|node| !awake.contains(&node));
            if gone || preview.is_over() {
                self.preview = None;
            }
        }
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let mut ends = match self.only {
            Some(node) if awake.contains(&node) => vec![Ending {
                end: self.alone,
                ..Ending::alone(node)
            }],
            Some(_) => Vec::new(),
            None => ends(graph, |id| awake.contains(&id)),
        };
        for ending in &mut ends {
            ending.end.speaks |= heard.contains(&ending.node);
        }
        ends.retain(|ending| is_had(graph, ending));
        if ends.is_empty() && !self.is_on() {
            return;
        }
        let shape = Shape::of(graph, &ends, files);
        if shape != self.shape {
            let patch = patch(graph, &ends, files);
            self.speaks = ends.iter().any(|ending| ending.end.speaks);
            self.made.plan = patch.plan;
            self.made.fresh = true;
            // A number that goes on is where it was, and one that is new is put where it is.
            let mut was: HashMap<PortRef, Option<f64>> =
                self.numbers.drain(..).map(|r| (r.to, r.said)).collect();
            let numbers = patch.numbers.into_iter();
            self.numbers = numbers
                .map(|to| Reading::new(to, was.remove(&to).flatten()))
                .collect();
            let mut was: HashMap<PortRef, Option<Vec<f64>>> =
                self.lists.drain(..).map(|r| (r.to, r.said)).collect();
            let lists = patch.lists.into_iter();
            self.lists = lists
                .map(|to| Reading::new(to, was.remove(&to).flatten()))
                .collect();
            self.presses = patch.presses;
            self.holds.retain(|to, _| self.presses.contains(to));
            self.givens = patch.givens;
            self.heard.retain(|id, _| graph.get(*id).is_some());
            self.told.retain(|id, _| shape.has(*id));
            self.shape = shape;
        }
        for reading in &mut self.numbers {
            reading.behind = behind(graph, reading.to);
        }
        for reading in &mut self.lists {
            reading.behind = behind(graph, reading.to);
        }
    }

    /// What was played is what the next tick's nodes hear.
    fn take(&mut self, played: Played, now: f64) {
        for (id, sound) in played.each {
            self.heard.entry(id).or_default().extend(sound);
        }
        for id in played.broke {
            self.broke.insert(id, now + SAID);
        }
        let told = played.told.into_iter();
        self.told.extend(told.filter(|(id, _)| self.shape.has(*id)));
    }

    /// Once every node has ticked: what fired. Said again, where a render ticks a frame again, it is
    /// the last that counts.
    pub fn fire(&mut self, graph: &Graph, fired: &Fired<'_>) {
        if let Some(preview) = &mut self.preview {
            preview.fire(graph, fired);
        }
        self.fired.clear();
        self.causes.clear();
        // Whatever ends a sound has heard this by now.
        self.heard.clear();
        for told in self.told.values_mut() {
            told.ended = None;
        }
        if !self.is_on() {
            return;
        }
        for (i, to) in self.presses.iter().enumerate() {
            // What a preview plays, a hand on its wave does.
            if self.only == Some(to.node) {
                if to.key == self.played_by && !std::mem::replace(&mut self.is_begun, true) {
                    // One voice of it, where there are several.
                    self.fired.push((i, 0.0, Some(0), Edge::Down));
                }
                continue;
            }
            let pair = (fired.before.contains(to), fired.held.contains(to));
            let hand = match pair {
                (false, true) => Some(Edge::Down),
                (true, false) => Some(Edge::Up),
                _ => None,
            };
            self.fired.extend(hand.map(|edge| (i, 0.0, None, edge)));
            let holds = self.holds.entry(*to).or_default();
            let lost = holds.drop_gone(graph, *to).into_iter();
            self.lost.extend(lost.map(|item| (i, item)));
            let is_its_own = graph.get(to.node).is_some_and(|n| n.is_its_own(to.key));
            if !is_its_own {
                let edge = if pair.1 { Edge::Down } else { Edge::Up };
                holds.hear(*to, Event::now(edge));
            }
            for (from, e) in edges(graph, fired.actions, fired.late, *to) {
                holds.hear(from, e);
                self.fired.push((i, f64::from(e.at), e.item, e.edge));
            }
            // What a node's own tick plays on its own input, as Analog Kit's pattern does. It holds
            // nothing down that a cable or a hand would have to let go of. The notes a Computer Bass
            // plays itself came as from a cable, above.
            let own = fired.actions.get(to).filter(|_| !is_its_own);
            for e in own.into_iter().flatten() {
                self.fired.push((i, f64::from(e.at), e.item, e.edge));
            }
        }
        for (port, events) in fired.actions {
            for event in events.iter().filter(|e| e.is_down()) {
                let at = f64::from(event.at);
                let last = self.causes.entry((port.node, event.item)).or_insert(at);
                *last = last.max(at);
            }
        }
        for port in fired.jumps {
            self.causes.entry((port.node, None)).or_insert(0.0);
        }
    }

    /// The end of a tick that brought the show's clock to `now`: say what it was, and where time is
    /// `stepped` play it.
    pub fn say(&mut self, tick: Tick<'_>, now: f64, playing: bool, stepped: bool) {
        if let Some(preview) = &mut self.preview {
            preview.say(tick, now, true, stepped);
        }
        let to = grid(now);
        let from = self.at.replace(to).map_or(to, |from| from.min(to));
        let lost = std::mem::take(&mut self.lost);
        if !self.is_on() {
            return;
        }
        let over = usize::try_from(to - from).unwrap_or(0);
        let program = self.make(tick, from);
        let is_new = program.is_some();
        // Nothing is said for a moment past the tick, however long a stall made it.
        let sample = |at: f64| from + ((at * f64::from(RATE)) as i64).min((to - from - 1).max(0));
        let causes = &self.causes;
        // What begins on a node begins with the numbers that came with it, so a slice picked by the
        // step that plays it is the one that plays.
        let (fired, on) = (&self.fired, &self.presses);
        let begins = |node: NodeId, item: Option<usize>, at: i64| {
            fired.iter().any(|&(i, when, of, edge)| {
                let its = of.is_none() || item.is_none() || of.map(usize::from) == item;
                edge == Edge::Down && on[i].node == node && sample(when) == at && its
            })
        };
        // Where a number goes, and over how long. An item of a list goes when its own note began, where
        // what is behind it says which it was.
        let moves = |node: NodeId, behind: &HashSet<NodeId>, item: Option<usize>| {
            let put = || causes.iter().filter(|((id, _), _)| behind.contains(id));
            let own = |of: Option<u8>| item.is_some() && of.map(usize::from) == item;
            let its = put().filter(|((_, of), _)| own(*of)).map(|(_, at)| *at);
            let its = its.reduce(f64::max);
            match its.or_else(|| put().map(|(_, at)| *at).reduce(f64::max)) {
                Some(at) if begins(node, item, sample(at)) => (sample(at), 0),
                Some(at) => (sample(at), PUT),
                None => (from, if over == 0 { PUT } else { over }),
            }
        };
        let mut changes = Vec::new();
        for (i, reading) in self.numbers.iter_mut().enumerate() {
            let value = number(tick.graph, tick.uniforms, reading.to);
            let was = reading.said.replace(value);
            // A program just made knows no number. One it has not had before is where it is at once.
            if is_new {
                let what = What::Number(i, was.unwrap_or(value), 0);
                changes.push(Change { at: from, what });
            }
            if was.is_some_and(|was| was.to_bits() != value.to_bits()) {
                let (at, over) = moves(reading.to.node, &reading.behind, None);
                let what = What::Number(i, value, over);
                changes.push(Change { at, what });
            }
        }
        for (i, reading) in self.lists.iter_mut().enumerate() {
            let list = number_list(tick.graph, tick.uniforms, tick.lists, reading.to);
            if is_new {
                let was = reading.said.clone().unwrap_or_else(|| list.to_vec());
                let what = What::List(i, was, 0);
                changes.push(Change { at: from, what });
            }
            if reading.said.as_deref() == Some(&*list) {
                continue;
            }
            let Some(was) = reading.said.replace(list.to_vec()) else {
                continue;
            };
            if self.made.plan.is_items(i) {
                for (item, now) in list.iter().enumerate() {
                    if was
                        .get(item)
                        .is_none_or(|was| was.to_bits() != now.to_bits())
                    {
                        let (at, over) = moves(reading.to.node, &reading.behind, Some(item));
                        let what = What::Item(i, item, *now, over);
                        changes.push(Change { at, what });
                    }
                }
                continue;
            }
            let (at, over) = moves(reading.to.node, &reading.behind, None);
            let what = What::List(i, list.into_owned(), over);
            changes.push(Change { at, what });
        }
        changes.extend(self.let_go(&lost).map(|what| Change { at: from, what }));
        let presses = self.fired.drain(..).map(|(i, at, item, edge)| Change {
            at: sample(at),
            what: What::Press(i, item, edge),
        });
        changes.extend(presses);
        let heard = tick.sounds.iter().filter_map(|b| {
            let i = self.givens.iter().position(|of| *of == b.of)?;
            let what = What::Given(i, b.sound.clone());
            Some(Change { at: b.from, what })
        });
        changes.extend(heard);
        // Stable, so a note's number is there when the note begins.
        changes.sort_by_key(|change| change.at);
        let quiet = self.shape == Shape::default();
        let said = Said {
            from,
            program,
            changes,
            playing,
        };
        let timelines = self.givens.iter().filter_map(|of| match of {
            Outside::Clips { timeline, .. } => Some((*timeline, (tick.volume)(*timeline))),
            Outside::Port(_) => None,
        });
        let timelines: Vec<(NodeId, f32)> = timelines.collect();
        if stepped {
            self.step((said, &timelines), from, over, now);
            return;
        }
        if !matches!(self.player, Some(Player::Live(_))) {
            self.player = Some(Player::Live(Live::start(from, self.source())));
        }
        let Some(Player::Live(live)) = &mut self.player else {
            return;
        };
        let frame = Frame {
            said,
            to,
            speaks: self.speaks,
            timelines,
            rolling: self.rolling.clone(),
        };
        // Its thread ends when it has nothing left to play and nobody to play it for.
        let is_gone = live.tx.send(frame).is_err();
        if is_gone || quiet {
            self.player = None;
        }
        if is_gone && !quiet {
            log::error!("the sound's thread is gone: another is started");
            self.again = Some(now + AGAIN);
        }
    }

    /// Every voice that what was `lost` had down and nothing has down now comes up.
    fn let_go(&self, lost: &[(usize, Option<u8>)]) -> impl Iterator<Item = What> {
        let mut out = Vec::new();
        for (i, to) in self.presses.iter().enumerate() {
            let many = self.made.widths.press(i);
            for voice in 0..many {
                // One voice hears any item.
                let is_its =
                    |of: Option<u8>| many == 1 || of.is_none_or(|of| usize::from(of) == voice);
                let had = lost.iter().any(|(of, item)| *of == i && is_its(*item));
                let has = |holds: &Holds| holds.items().any(is_its);
                if had && !self.holds.get(to).is_some_and(has) {
                    out.push(What::Press(i, Some(voice as u8), Edge::Up));
                }
            }
        }
        out.into_iter()
    }

    /// The program a tick needs, where it is not the one there is: another patch, or another number of
    /// voices, which the lists of this tick say.
    fn make(&mut self, tick: Tick<'_>, from: i64) -> Option<Program> {
        let many = |of: PortRef| tick.lists.get(&of).map_or(0, Vec::len);
        let list = |i: usize| tick.graph.source_of(self.lists[i].to).map_or(0, many);
        let press = |i: usize| {
            let sources = tick.graph.sources_of(self.presses[i]);
            sources.map(many).max().unwrap_or(0)
        };
        let widths = self.made.plan.widths(list, press);
        // A list may be another length on every tick, and each program fades in before the next.
        // One that something happens on a new voice of does not wait: there is nobody else to hear it.
        let is_new = |(i, _, item, _): &(usize, f64, Option<u8>, Edge)| {
            let item = item.map_or(0, usize::from);
            (self.made.widths.press(*i)..widths.press(*i)).contains(&item)
        };
        let is_wide = widths != self.made.widths
            && ((from - self.made.at).abs() >= FADE as i64 || self.fired.iter().any(is_new));
        if !std::mem::take(&mut self.made.fresh) && !is_wide {
            return None;
        }
        self.endless.clear();
        let program = Program::new(&self.made.plan, &widths);
        let program = program.unwrap_or_else(|Endless(ports)| {
            self.endless.extend(ports.iter().map(|port| port.node));
            Program::nothing()
        });
        (self.made.widths, self.made.at) = (widths, from);
        self.voices = program.voices().collect();
        Some(program)
    }

    /// Whose it is to the speakers and to a file: a preview is in none.
    fn source(&self) -> Source {
        self.only.map_or(Source::Node, |_| Source::Aside)
    }

    /// Play a tick's samples here and now.
    fn step(&mut self, (said, timelines): (Said, &[(NodeId, f32)]), from: i64, n: usize, now: f64) {
        if !matches!(self.player, Some(Player::Stepped(..))) {
            let send = Monitor::shared().open(self.source());
            // A file has it as loud as it is, and the speakers are not a stepped show's.
            send.hear_in_files();
            self.player = Some(Player::Stepped(
                Box::new(Engine::new(from, 0)),
                send,
                Sends::default(),
            ));
        }
        let Some(Player::Stepped(engine, send, sends)) = &mut self.player else {
            return;
        };
        engine.hear(said);
        let begins = engine.now();
        let played = engine.play(n);
        if let Some(rolling) = &self.rolling {
            rolling.write(begins, &played, &Moved::default(), None);
        }
        send.play(from, &played.mix);
        sends.set(timelines);
        sends.play(&played, |send, sound| send.play(from, sound));
        if engine.is_idle() {
            self.player = None;
        }
        self.take(played, now);
    }

    /// What is wrong with a node's sound, for its flag.
    pub fn faults(&self) -> impl Iterator<Item = (NodeId, String)> {
        let mute = self.preview.as_ref().and_then(|preview| {
            let why = Monitor::shared().error()?;
            Some((preview.only?, format!("no speakers: {why}")))
        });
        let broke = self.broke.keys().map(|id| (*id, BROKE.to_string()));
        let endless = self.endless.iter();
        broke
            .chain(endless.map(|id| {
                let why = "This goes round in a loop with nothing in it that holds it over: put an \
                       Echo or a Last Frame in it.";
                (*id, why.to_string())
            }))
            .chain(mute)
    }
}

// ---------------------------------------------------------------- live

/// What a tick hands the thread.
struct Frame {
    said: Said,
    /// The show's sample the tick ended at.
    to: i64,
    speaks: bool,
    /// The timelines that have some of it as clips, and how loud each is.
    timelines: Vec<(NodeId, f32)>,
    rolling: Option<Rolling>,
}

/// A channel for what each timeline has of the patches, which is its own as its other sounds are, and
/// whether it still has any.
#[derive(Default)]
struct Sends(HashMap<NodeId, (Send, bool)>);

impl Sends {
    fn set(&mut self, timelines: &[(NodeId, f32)]) {
        for (_, has) in self.0.values_mut() {
            *has = false;
        }
        for (id, volume) in timelines {
            let open = || (Monitor::shared().open(Source::Timeline(*id)), true);
            let (send, has) = self.0.entry(*id).or_insert_with(open);
            send.set_volume(*volume);
            *has = true;
        }
    }

    /// Give each what was `played` of it. One that has none any more goes once that has faded out.
    fn play(&mut self, played: &Played, play: impl Fn(&Send, &[Stereo])) {
        self.0.retain(|id, (send, has)| {
            let sound = played.on.iter().find(|(timeline, _)| timeline == id);
            if let Some((_, sound)) = sound {
                play(send, sound);
            }
            *has || sound.is_some()
        });
    }

    /// [`Send::ahead`] of the first that has it.
    fn ahead(&self) -> Option<(usize, usize)> {
        self.0.values().find_map(|(send, _)| send.ahead())
    }
}

/// The thread's near end.
struct Live {
    tx: Sender<Frame>,
    /// What it has played since a tick last took it.
    back: Arc<Mutex<Played>>,
}

impl Live {
    fn start(from: i64, source: Source) -> Self {
        let (tx, rx) = channel();
        let back = Arc::new(Mutex::new(Played::default()));
        let theirs = Arc::clone(&back);
        let spawned = std::thread::Builder::new()
            .name("sound".into())
            .spawn(move || run(&rx, &theirs, from, source));
        if let Err(e) = spawned {
            log::error!("no thread to make sound on: {e}");
        }
        Self { tx, back }
    }
}

/// How often the thread looks: two milliseconds.
const LOOK: Duration = Duration::from_millis(2);

/// How far ahead of the device it keeps, beside the most the device asks for at once: 20 ms.
const LEAD: usize = RATE as usize / 50;

/// How much further each time the device found nothing left, and the furthest: 10 ms and 100 ms.
const LONGER: usize = RATE as usize / 100;
const LONGEST: usize = RATE as usize / 10;

/// How far past the end of what a tick said the thread should be when the next one comes, at the
/// least: 2 ms.
const MARGIN: i64 = RATE as i64 / 500;

/// How much more than that is let be: a tick is not always as long as the last.
const SLACK: i64 = RATE as i64 / 100;

/// The furthest it is behind a tick, whatever the ticks do: 250 ms.
const FURTHEST: i64 = RATE as i64 / 4;

/// How long it watches the ticks before it goes nearer to them, in samples: five seconds. And how
/// much nearer at a time, 5 ms, which is too little to hear in a rhythm. So a late tick is heard once,
/// and those after it not at all.
const WATCHES: usize = RATE as usize * 5;
const NEARER: i64 = RATE as i64 / 200;

/// The most played for one look, a stall made up for: 100 ms.
const MOST: usize = RATE as usize / 10;

/// The most that waits for a tick to take it: a second.
const KEPT: usize = RATE as usize;

/// How far behind the ticks the thread is: near enough to them that a hand hears itself, and far
/// enough that what one says is there before it is due.
struct Follow {
    /// The least there was still to play as a tick came, since it last moved.
    least: i64,
    /// Samples played since.
    since: usize,
}

impl Follow {
    fn new() -> Self {
        Self {
            least: i64::MAX,
            since: 0,
        }
    }

    /// A tick came, with `left` still to play of the one before, and the engine at `now`. Where the
    /// engine should be instead, if anywhere.
    fn came(&mut self, left: i64, now: i64) -> Option<i64> {
        self.least = self.least.min(left);
        let to = if left < MARGIN {
            // It ran dry, or nearly: further behind, at once.
            now + left - MARGIN
        } else if left > FURTHEST {
            now + left - MARGIN - SLACK
        } else if self.since > WATCHES {
            let spare = self.least - MARGIN - SLACK;
            *self = Self::new();
            if spare <= 0 {
                return None;
            }
            return Some(now + spare.min(NEARER));
        } else {
            return None;
        };
        *self = Self::new();
        Some(to)
    }
}

/// Where what is played belongs after the samples were counted again.
///
/// What the ticks before had said was still on its way then, and goes on as it was, so it belongs where
/// it did by the old count, and so does the little that is made up for a tick that is late. From where
/// the next tick begins the new count is right, and what is written there takes the place of what was
/// made up. So a tick that comes late moves nothing of a take.
#[derive(Default)]
struct Moved(Vec<(i64, i64)>);

impl Moved {
    /// The count goes from `was` to `now`, and is right again from sample `from` on.
    fn count(&mut self, was: i64, now: i64, from: i64) {
        self.0.retain(|(until, _)| *until > now);
        for (_, by) in &mut self.0 {
            *by += was - now;
        }
        if self.0.last().is_none_or(|(until, _)| *until < from) && from > now {
            self.0.push((from, was - now));
        }
    }

    /// The parts of the next `len` samples from `from`, and how much further on each belongs.
    fn stretches(&self, from: i64, len: usize) -> Vec<(std::ops::Range<usize>, i64)> {
        let (mut stretches, mut done) = (Vec::new(), 0);
        for (until, by) in self.0.iter().copied().chain([(i64::MAX, 0)]) {
            let end = usize::try_from(until.saturating_sub(from)).unwrap_or(0);
            let end = end.min(len);
            if end > done {
                stretches.push((done..end, by));
                done = end;
            }
        }
        stretches
    }
}

/// How far what a file has of the patches may be from the show's count and be let be: 10 ms.
const NEAR: i64 = RATE as i64 / 100;

/// How much quicker or slower a file has them until they are that near: 1 in 200, a twelfth of a
/// semitone.
const BEND: f64 = 0.005;

/// Where the next sample goes in a file.
///
/// The thread plays by the device's clock and a file is by the show's, and the engine's count goes
/// back and forth between the two while its sound runs on. So a file has the sound without a break,
/// and has it a little longer or shorter for as long as it is off the count.
struct Taped {
    next: i64,
    /// The part of a sample that is still to be made up.
    owed: f64,
}

impl Taped {
    fn new(next: i64) -> Self {
        Self { next, owed: 0.0 }
    }

    /// Where the next `n` samples go, which are the show's from `now` on, and as how many.
    fn put(&mut self, now: i64, n: usize) -> (i64, usize) {
        // The thread stood still, and what it did not play is not there.
        if now - self.next > FURTHEST / 2 {
            self.next = now;
        }
        let off = now - self.next;
        self.owed = if off.abs() > NEAR {
            self.owed + n as f64 * BEND * off.signum() as f64
        } else {
            0.0
        };
        let more = self.owed.trunc();
        self.owed -= more;
        let long = n.saturating_add_signed(more as isize);
        let at = self.next;
        self.next += long as i64;
        (at, long)
    }
}

/// The engine as the thread has it, behind the ticks.
struct Behind {
    engine: Engine,
    follow: Follow,
    moved: Moved,
    /// Where the last tick ended, or the first began.
    to: i64,
    first: bool,
    rolling: Option<Rolling>,
}

impl Behind {
    fn new(from: i64, opening: usize) -> Self {
        Self {
            engine: Engine::new(from - MARGIN - SLACK, opening),
            follow: Follow::new(),
            moved: Moved::default(),
            to: from,
            first: true,
            rolling: None,
        }
    }

    /// A tick came, that ended at `to`.
    fn hear(&mut self, said: Said, to: i64, rolling: Option<Rolling>) {
        let was = self.engine.now();
        self.rolling = rolling;
        // Nearer to the ticks is for when nothing is recorded: it leaves a hole.
        if !std::mem::take(&mut self.first)
            && let Some(now) = self.follow.came(self.to - was, was)
            && (self.rolling.is_none() || now < was)
        {
            self.moved.count(was, now, said.from);
            self.engine.renumber(now);
        }
        self.to = to;
        self.engine.hear(said);
    }

    /// The next `n` samples. `heard` says which is heard now, once they are played.
    fn play(&mut self, n: usize, heard: impl FnOnce(&Engine, &Played) -> Option<f64>) -> Played {
        let begins = self.engine.now();
        let played = self.engine.play(n);
        let heard = heard(&self.engine, &played);
        if let Some(rolling) = &self.rolling {
            rolling.write(begins, &played, &self.moved, heard);
        }
        self.follow.since += n;
        played
    }
}

/// The thread: keep the device fed, and the ticks followed. It ends once the last tick said there is
/// nothing to play and that has faded out.
fn run(rx: &Receiver<Frame>, back: &Mutex<Played>, from: i64, source: Source) {
    let monitor = Monitor::shared();
    let send = monitor.open(source);
    let mut sends = Sends::default();
    // A show comes up out of silence. A preview begins with the first sample of a file.
    let opening = if source == Source::Aside { 0 } else { FADE };
    let mut behind = Behind::new(from, opening);
    let mut open = true;
    let mut taped = Taped::new(behind.engine.now());
    let mut looked = Instant::now();
    let mut owed = 0.0;
    let mut came = Instant::now();
    let mut lead = LEAD;
    // It has been fed, so nothing left of it is a gap.
    let mut is_fed = false;
    loop {
        while open {
            match rx.try_recv() {
                Ok(frame) => {
                    came = Instant::now();
                    // At every tick, since that is what tries again for a device that is gone. What
                    // no longer speaks is heard until it has faded out.
                    let speaks = frame.speaks || behind.engine.speaks();
                    send.set_volume(if speaks { 1.0 } else { 0.0 });
                    sends.set(&frame.timelines);
                    behind.hear(frame.said, frame.to, frame.rolling);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    open = false;
                    let engine = &mut behind.engine;
                    engine.hear(Said {
                        from: engine.now(),
                        program: Some(Program::nothing()),
                        changes: Vec::new(),
                        playing: engine.is_playing(),
                    });
                }
            }
        }
        // What it leaves in the channels is played out ([`Monitor::open`]).
        if !open && behind.engine.is_idle() {
            return;
        }
        let gone = looked.elapsed().as_secs_f64();
        looked = Instant::now();
        // A render has the clock, and the show stands still until it is over.
        if monitor.is_rendering() {
            std::thread::sleep(LOOK * 5);
            looked = Instant::now();
            continue;
        }
        // A preview is heard from its first sample, so it waits for a device that is being opened.
        if open && source == Source::Aside && send.awaits_device() {
            std::thread::sleep(LOOK);
            continue;
        }
        // The device says how fast time goes, and where there is none the clock on the wall does.
        let device = send.ahead();
        let device = device.or_else(|| sends.ahead());
        let n = if let Some((queued, asked)) = device {
            if queued == 0 && std::mem::replace(&mut is_fed, false) {
                lead = (lead + LONGER).min(LONGEST);
            }
            (asked + lead).saturating_sub(queued)
        } else {
            is_fed = false;
            owed += gone * f64::from(RATE);
            let whole = owed as usize;
            owed -= whole as f64;
            whole
        };
        let n = n.min(MOST);
        if n > 0 {
            let place = taped.put(behind.engine.now(), n);
            // With no speakers it is played to the picture, which is where the show is.
            let shown = behind.to as f64 + came.elapsed().as_secs_f64() * f64::from(RATE);
            let played = behind.play(n, |engine, played| {
                send.stream(place, &played.mix);
                sends.play(played, |send, sound| send.stream(place, sound));
                let ahead = send.ahead().or_else(|| sends.ahead());
                let heard = ahead.zip(monitor.behind()).map(|((queued, _), behind)| {
                    engine.now() as f64 - queued as f64 - behind * f64::from(RATE)
                });
                heard.or(Some(shown))
            });
            is_fed = device.is_some();
            hand_back(back, played);
        }
        std::thread::sleep(LOOK);
    }
}

/// Put what was played with what a tick has not taken yet.
fn hand_back(back: &Mutex<Played>, played: Played) {
    let mut back = back.lock().unwrap_or_else(PoisonError::into_inner);
    let n = played.mix.len();
    // What it said before is so much longer ago, and still to be taken.
    let mut was: HashMap<NodeId, usize> = std::mem::take(&mut back.told)
        .into_iter()
        .filter_map(|(id, told)| Some((id, told.ended? + n)))
        .collect();
    back.told = played.told;
    for (id, told) in &mut back.told {
        told.ended = told.ended.or(was.remove(id));
    }
    for (id, sound) in played.each {
        if let Some((_, there)) = back.each.iter_mut().find(|(of, _)| *of == id) {
            there.extend(sound);
            let old = there.len().saturating_sub(KEPT);
            there.drain(..old);
        } else {
            back.each.push((id, sound));
        }
    }
    back.broke.extend(played.broke);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ticks of `every` samples, each late by what `late` says, followed by a thread that plays as
    /// time goes. How far behind it settles, and how often it ran dry once it had.
    fn followed(every: i64, late: impl Fn(i64) -> i64) -> (i64, usize) {
        let mut follow = Follow::new();
        let (mut now, mut to) = (-MARGIN - SLACK, 0);
        let (mut dry, mut lag) = (0, 0);
        let mut clock = 0;
        for tick in 1..2000 {
            let comes = tick * every + late(tick);
            now += comes - clock;
            follow.since += (comes - clock) as usize;
            clock = comes;
            if to - now < 0 && tick > 1000 {
                dry += 1;
            }
            if let Some(put) = follow.came(to - now, now) {
                now = put;
            }
            to = tick * every;
            lag = to - now;
        }
        (lag, dry)
    }

    /// A picture that sticks for 80 ms every three seconds is heard the first time and no more.
    #[test]
    fn a_picture_that_sticks_is_heard_once() {
        // The ticks behind the one that is late all come with it.
        let (_, dry) = followed(800, |tick| (3840 - tick % 180 * 800).max(0));
        assert_eq!(dry, 0);
    }

    /// It settles about a tick behind, whatever a tick is, and further where they come unevenly.
    #[test]
    fn it_follows_the_ticks_and_does_not_run_dry() {
        for every in [480, 800, 1600] {
            let (lag, dry) = followed(every, |_| 0);
            assert_eq!(dry, 0, "{every}");
            assert!(lag <= every + MARGIN + SLACK + 1, "{every}: {lag}");
            let (lag, dry) = followed(every, |tick| (tick * 7919) % 300);
            assert_eq!(dry, 0, "{every}");
            assert!(lag <= every + 300 + MARGIN + 2 * SLACK, "{every}: {lag}");
        }
    }

    /// **A tick that comes late moves nothing of a take.** A row's own sound goes through the engine to
    /// the file of its take, with ticks of any length and some of them so late that the thread ran dry:
    /// the file has every sample where the row has it, but for the few milliseconds at a gap.
    #[test]
    fn a_take_is_on_its_samples_however_late_the_ticks_are() {
        use crate::audio::engine::{Feed, Out, Plan};
        use crate::audio::taking::{Taking, Want};
        let (from, node) = (PortRef::new(NodeId(1), "sound"), NodeId(2));
        let mut plan = Plan::default();
        let left = plan.given(Outside::Port(from));
        plan.out(Out {
            node,
            left,
            right: Feed::Nothing,
            level: Feed::Nothing,
            speaks: true,
            on: Vec::new(),
        });
        let mut program = Program::new(&plan, &Widths::default()).ok();
        // Noise, in which no sample is like the next.
        let row = |at: i64| ((at.rem_euclid(1 << 20) * 7919) % 2001) as f32 / 4000.0 - 0.25;
        let root = std::env::temp_dir().join(format!("supersilvia-late-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("take.wav");
        let want = Want {
            node,
            path: path.clone(),
            wide: false,
            live: false,
        };
        let taking = Taking::start(0, vec![want]);
        let rolling = Rolling {
            tap: taking.tap(),
            timeline: node,
            lead: 0,
            ears: Arc::from([]),
        };
        let mut behind = Behind::new(0, 0);
        let (mut to, mut clock, mut gaps) = (0, 0, Vec::new());
        for tick in 1..600_i64 {
            let (begins, long) = (to, 700 + tick % 7 * 40);
            to += long;
            let late = match tick % 50 {
                // Later each time, or it is far enough behind already.
                20 => 900 + tick * 7,
                _ => tick * 7919 % 200,
            };
            // Two milliseconds at a time until it comes, as the thread looks. The first is what
            // starts the thread.
            let comes = if tick == 1 { 0 } else { to + late };
            while clock < comes {
                let n = (comes - clock).min(96);
                behind.play(n as usize, |_, _| None);
                clock += n;
            }
            let was = behind.engine.now();
            let sound = What::Given(0, (begins..to).map(row).collect());
            let changes = vec![Change {
                at: begins,
                what: sound,
            }];
            let said = Said {
                from: begins,
                program: program.take(),
                changes,
                playing: true,
            };
            behind.hear(said, to, Some(rolling.clone()));
            if behind.engine.now() != was {
                gaps.push(begins);
            }
        }
        let end = to - RATE as i64;
        taking.stop(end);
        let taken = loop {
            if let Some(taken) = taking.done() {
                break taken;
            }
            std::thread::sleep(LOOK);
        };
        assert_eq!(taken[0].len, end);
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let samples = bytes[44..].as_chunks::<4>().0;
        assert!(gaps.len() > 10, "{gaps:?}");
        for (at, v) in (0..end).zip(samples).skip(FADE) {
            let v = f32::from_le_bytes(*v);
            // It is eased in after a gap, for two milliseconds in the engine and in the file.
            let eased = gaps.iter().any(|gap| (*gap..gap + 200).contains(&at));
            assert!(eased || (v - row(at)).abs() < 1e-6, "{at}: {v}");
        }
    }

    /// A file has a patch where the show has it, and without a break, on a device that is quicker than
    /// the clock or slower and that asks for much at once.
    #[test]
    fn a_file_stays_with_the_show_on_any_device() {
        for quicker in [-2000.0, 0.0, 2000.0] {
            let mut behind = Behind::new(0, 0);
            let mut taped = Taped::new(behind.engine.now());
            let (mut device, mut queued, mut to) = (0.0, 0, 0);
            let mut next = None;
            for look in 1..30_000_i64 {
                let clock = look * 96;
                device += 96.0 * (1.0 + quicker / 1e6);
                if device >= 1024.0 {
                    device -= 1024.0;
                    queued -= 1024;
                }
                while to + 800 <= clock {
                    let said = Said {
                        from: to,
                        program: None,
                        changes: Vec::new(),
                        playing: true,
                    };
                    to += 800;
                    behind.hear(said, to, None);
                }
                let n = 1024 + LEAD as i64 - queued;
                if n <= 0 {
                    continue;
                }
                queued += n;
                let now = behind.engine.now();
                let (at, long) = taped.put(now, n as usize);
                assert!(next.is_none_or(|next| next == at), "{quicker}: a break");
                assert!((long as i64 - n).abs() <= 8, "{quicker}: {n} as {long}");
                next = Some(at + long as i64);
                behind.play(n as usize, |_, _| None);
                // It starts a whole queue ahead, and has ten seconds to come nearer. The count goes
                // back and forth by the slack of the ticks.
                let off = (at - now).abs();
                assert!(
                    clock < 480_000 || off < NEAR + 2 * SLACK,
                    "{quicker}: {off}"
                );
            }
        }
    }

    /// The thread ends by itself once nobody says anything more, playing or paused, preview or not.
    #[test]
    fn the_thread_ends_with_what_it_plays_for() {
        for source in [Source::Node, Source::Aside] {
            for playing in [true, false] {
                let (tx, rx) = channel();
                let thread = std::thread::spawn(move || run(&rx, &Mutex::default(), 0, source));
                for (from, playing) in [(0, true), (800, playing)] {
                    let said = Said {
                        from,
                        program: None,
                        changes: Vec::new(),
                        playing,
                    };
                    let frame = Frame {
                        said,
                        to: from + 800,
                        speaks: true,
                        timelines: vec![(NodeId(7), 1.0)],
                        rolling: None,
                    };
                    tx.send(frame).unwrap();
                }
                drop(tx);
                let since = Instant::now();
                while !thread.is_finished() {
                    assert!(since.elapsed() < Duration::from_secs(20), "{playing}");
                    std::thread::sleep(LOOK);
                }
            }
        }
    }

    /// A timeline whose last clip of a patch is taken off it has the end of the fade before its channel
    /// goes.
    #[test]
    fn a_timeline_hears_the_fade_to_its_end() {
        let timeline = NodeId(7);
        let mut sends = Sends::default();
        sends.set(&[(timeline, 1.0)]);
        sends.set(&[]);
        let mut played = Played {
            on: vec![(timeline, vec![[0.5; 2]; 8])],
            ..Played::default()
        };
        let heard = std::cell::Cell::new(0);
        let play = |_: &Send, sound: &[Stereo]| heard.set(heard.get() + sound.len());
        sends.play(&played, play);
        assert_eq!((heard.get(), sends.0.len()), (8, 1));
        played.on.clear();
        sends.play(&played, play);
        assert!(sends.0.is_empty());
        // One with a clip is there whether or not anything is heard of it.
        sends.set(&[(timeline, 1.0)]);
        sends.play(&played, play);
        assert_eq!(sends.0.len(), 1);
    }

    /// A graph with no sound in it, with what is awake in it changing under it, starts nothing: no
    /// program, no engine and no thread. Nor does a sound that nothing ends.
    #[test]
    fn no_sound_costs_nothing() {
        let mut graph = Graph::new();
        let at = emath::Pos2::ZERO;
        let tone = crate::nodes::add_to_graph(&mut graph, "tone", at).unwrap();
        crate::nodes::add_to_graph(&mut graph, "oscillator", at).unwrap();
        let mut sound = Sound::default();
        let files = AssetPaths::default();
        let (none, held, jumps) = (HashMap::new(), HashSet::new(), HashSet::new());
        let (uniforms, lists) = (HashMap::new(), HashMap::new());
        let tick = |sound: &mut Sound, graph: &Graph, now: f64| {
            let awake: HashSet<NodeId> = graph.iter().map(|(id, _)| id).collect();
            sound.look_again();
            sound.begin(graph, (&awake, &HashSet::new()), &files, now);
            let fired = Fired {
                actions: &none,
                late: &none,
                held: &held,
                before: &held,
                jumps: &jumps,
            };
            sound.fire(graph, &fired);
            let said = Tick {
                graph,
                uniforms: &uniforms,
                lists: &lists,
                sounds: &[],
                volume: &|_| 1.0,
            };
            sound.say(said, now, true, true);
        };
        for i in 1..4 {
            tick(&mut sound, &graph, f64::from(i) / 60.0);
            assert!(sound.player.is_none() && !sound.made.fresh);
            assert!(sound.numbers.is_empty() && sound.heard.is_empty());
        }
        // One comes, and when it goes nothing is left of it.
        let out = crate::nodes::add_to_graph(&mut graph, "soundout", at).unwrap();
        let to = PortRef::new(out, "left");
        graph.connect(PortRef::new(tone, "sound"), to).unwrap();
        tick(&mut sound, &graph, 4.0 / 60.0);
        assert!(sound.player.is_some());
        graph.remove_node(out);
        for i in 5..9 {
            tick(&mut sound, &graph, f64::from(i) / 60.0);
        }
        assert!(!sound.is_on());
    }

    /// Sound whose thread has gone is begun again, and not on every tick.
    #[test]
    fn sound_comes_back_when_its_thread_has_gone() {
        let mut graph = Graph::new();
        let at = emath::Pos2::ZERO;
        let tone = crate::nodes::add_to_graph(&mut graph, "tone", at).unwrap();
        let out = crate::nodes::add_to_graph(&mut graph, "soundout", at).unwrap();
        let to = PortRef::new(out, "left");
        graph.connect(PortRef::new(tone, "sound"), to).unwrap();
        let (awake, heard) = (HashSet::from([tone, out]), HashSet::new());
        let files = AssetPaths::default();
        let mut sound = Sound::default();
        sound.look_again();
        sound.begin(&graph, (&awake, &heard), &files, 0.0);
        sound.player = Some(Player::Live(Live {
            tx: channel().0,
            back: Arc::default(),
        }));
        let (uniforms, lists) = (HashMap::new(), HashMap::new());
        let said = Tick {
            graph: &graph,
            uniforms: &uniforms,
            lists: &lists,
            sounds: &[],
            volume: &|_| 1.0,
        };
        sound.say(said, 0.1, true, false);
        assert!(sound.player.is_none());
        sound.begin(&graph, (&awake, &heard), &files, 0.2);
        assert!(!sound.is_on());
        sound.begin(&graph, (&awake, &heard), &files, 0.1 + AGAIN);
        assert!(sound.is_on());
    }
}
