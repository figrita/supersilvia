// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where every timeline is.
//!
//! **Each has a place of its own**, and one that plays goes on by the clock until something stops
//! it or it comes to its end, whether or not anything shows it. The show's pause holds them all, as
//! it holds everything, but the one whose own tab is in front, which plays when it is told to.
//!
//! **One in front that plays patches has the show's one playhead as its place.** Everything in a patch
//! that moves reads the transport, so while such a timeline is what is being worked on, the transport
//! is where its ruler is: opening its tab takes the transport there, and leaving the tab puts it back
//! where the show was. Nothing in a patch knows a timeline is there. The other timelines go on
//! meanwhile as the show was going, so one that is stopped to be worked on stops no other. A
//! timeline of videos, words or lanes alone has nothing on it that reads the transport, and never
//! takes it.
//!
//! The editor says which is in front ([`Msg::Inputs`](super::Msg::Inputs)), and says none is while
//! the show is out in a window or on the network, so opening a tab never stops one.
//!
//! **A film has places of its own too** ([`Film`]). The timeline being made into one is where the film
//! is, and every other that has a part in it plays beside it by the same rules as live, from its own
//! start.
//!
//! **A timeline is heard where it is seen.** In front, in its own window or sent out it is as loud
//! as it is mixed, and on a deck it has the deck's share of the fade.

use super::plan::{OutputPlan, TagPlan, Why};
use super::{Synth, offline};
use crate::graph::{Graph, NodeId, PortRef};
use crate::nodes::cpu::Cue;
use crate::nodes::tag::is_drawn;
use crate::timeline::hits::{self, Span};
use crate::timeline::tag::Of;
use crate::timeline::{Frames, Head, Layers, RowKind, Timeline};
use crate::transport::{Command, Transport};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub(super) struct Heads {
    /// Where each timeline is, or for the one that leads was when it began to.
    at: HashMap<NodeId, Head>,
    /// The timeline in front.
    front: Option<NodeId>,
    /// The one whose own tab is in front, whatever else is out.
    pub tab: Option<NodeId>,
    /// The timeline that has the transport: the one in front, where it plays patches.
    leads: Option<NodeId>,
    /// The one the editor last said is in front: not taken up while a render has the transport.
    asked: Option<NodeId>,
    /// Where the show was when a timeline took the transport, and whether it was going. None while
    /// it has it itself.
    show: Option<Head>,
    film: Option<Film>,
    /// What each played on this tick, and has played to.
    played: HashMap<NodeId, Played>,
    /// Those that play as their project opens have been started.
    opened: bool,
    /// The timeline that is recorded into, which nothing of its own stops.
    rolls: Option<NodeId>,
    /// Where that was when something stopped it or put it elsewhere.
    pub rolled: Option<f64>,
}

/// The places of the timelines that have a part in a render.
#[derive(Debug)]
struct Film {
    /// What is rendered. Where that is a timeline, its place is the transport's.
    output: NodeId,
    at: HashMap<NodeId, Head>,
    played: HashMap<NodeId, Played>,
}

/// What a timeline has played, which is what its action rows go by.
#[derive(Debug, Default)]
struct Played {
    /// What it went over on this tick, in order: more than one span where it went round, and none
    /// where it stood.
    spans: Vec<Span>,
    /// Where it had come to when it last played.
    to: Option<f64>,
    /// Where it was put since, and has not played from yet.
    put: Option<f64>,
}

impl Played {
    /// It was told something that put it at `now`, or left it there.
    fn told(&mut self, command: Command, was: f64, now: f64) {
        if matches!(command, Command::Seek(_)) || was != now {
            self.put = Some(now);
        }
    }

    /// It played on this tick, for the `step` seconds that came to `at`, and is where [`played_on`]
    /// has it.
    fn went(&mut self, timeline: &Timeline, step: f64, at: f64, next: Head, over: Option<f64>) {
        let on = self.to.filter(|to| (to - (at - step)).abs() < hits::NEAR);
        let put = self.put.take();
        let past = over.unwrap_or(0.0);
        self.spans.push(Span {
            from: put.or(on).unwrap_or(at - step),
            to: at - past,
            at: (step - past).max(0.0),
            lands: put.is_some() || on.is_none(),
            leaves: over.is_some(),
        });
        if over.is_some() && next.playing {
            let start = timeline.fps.seconds(timeline.plays().0);
            self.spans.push(Span {
                from: (next.at - step).max(start),
                to: next.at,
                at: step,
                lands: true,
                leaves: false,
            });
        }
        self.to = Some(next.at);
    }

    /// It is at `at`, which nothing it played comes to, and plays on from there.
    fn begins(&mut self, timeline: &Timeline, at: f64) {
        self.put = Some(at);
        self.went(timeline, 0.0, at, Head { at, playing: true }, None);
    }
}

impl Heads {
    /// Another project: none of the timelines are there, and the show starts over.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The editor says which timeline is in front.
    pub fn ask(&mut self, front: Option<NodeId>, graph: &Graph, transport: &mut Transport) {
        self.asked = front;
        self.settle(graph, transport);
    }

    /// Hand the transport to whichever should have it, where another has.
    pub fn settle(&mut self, graph: &Graph, transport: &mut Transport) {
        if transport.is_rendering() {
            return;
        }
        self.front = self.asked;
        let timeline = |id: &NodeId| graph.get(*id).and_then(|n| n.timeline());
        let leads = (self.front).filter(|id| timeline(id).is_some_and(|t| t.plays_patches()));
        if self.leads == leads {
            return;
        }
        let now = shows(transport);
        match self.leads {
            Some(id) => {
                self.at.insert(id, now);
            }
            None => self.show = Some(now),
        }
        self.leads = leads;
        let next = match leads {
            Some(id) => self.at.get(&id).copied().unwrap_or_default(),
            None => self.show.take().unwrap_or(now),
        };
        put(transport, next);
    }

    /// The show goes on where it was paused, under a timeline that has its transport too.
    pub fn unpause(&mut self, transport: &mut Transport) {
        match &mut self.show {
            Some(show) => show.playing = true,
            None => transport.apply(Command::Play),
        }
    }

    /// Play, pause or seek one timeline, as a hand does. While a render has the playhead, the one
    /// that leads has no other place to go to.
    pub fn command(
        &mut self,
        id: NodeId,
        command: Command,
        timeline: Option<&Timeline>,
        transport: &mut Transport,
    ) {
        if self.leads == Some(id) && transport.is_rendering() {
            // Whether it plays is for when the render is over.
            return transport.apply(command);
        }
        let was = if self.leads == Some(id) {
            shows(transport)
        } else {
            self.at.get(&id).copied().unwrap_or_default()
        };
        self.stirred(id, command, was.at);
        let head = told(was, command, timeline);
        let played = self.played.entry(id).or_default();
        played.told(command, was.at, head.at);
        self.place(id, head, transport);
    }

    /// Play `id` on from `at` to be recorded into, whatever is there: past its end, and through a loop
    /// or a range. The show plays with it.
    pub fn record(&mut self, id: NodeId, at: f64, transport: &mut Transport) {
        let was = self.head(id, transport);
        if !was.playing || was.at != at {
            let played = self.played.entry(id).or_default();
            played.told(Command::Seek(at), was.at, at);
            self.place(id, Head { at, playing: true }, transport);
        }
        if !transport.playing() {
            transport.apply(Command::Play);
        }
        (self.rolls, self.rolled) = (Some(id), None);
    }

    /// `id` was at `was` and is told this, which is the end of recording into it but where it plays on.
    fn stirred(&mut self, id: NodeId, command: Command, was: f64) {
        if self.rolls == Some(id) && !matches!(command, Command::Play) {
            (self.rolls, self.rolled) = (None, Some(was));
        }
    }

    /// Have the show's timeline `id` be here.
    fn place(&mut self, id: NodeId, head: Head, transport: &mut Transport) {
        if self.leads == Some(id) {
            put(transport, head);
        } else {
            self.at.insert(id, head);
        }
    }

    /// The same as a patch does it, by a Timeline node, `left` seconds before this tick is over: in a
    /// render to the film's own timelines, and never to the one that is being made into the film.
    pub fn cued(
        &mut self,
        id: NodeId,
        command: Command,
        left: f64,
        graph: &Graph,
        transport: &mut Transport,
    ) {
        let timeline = graph.get(id).and_then(|n| n.timeline());
        let Some(timeline) = timeline.map(std::convert::AsRef::as_ref) else {
            return;
        };
        let told = |was: Head, played: &mut Played| {
            let mut now = told(was, command, Some(timeline));
            played.told(command, was.at, now.at);
            // It has been going since then.
            if now.playing && now != was {
                now.at += left;
            }
            now
        };
        if let Some(film) = &mut self.film {
            if film.output != id {
                let head = film.at.entry(id).or_default();
                *head = told(*head, film.played.entry(id).or_default());
            }
            return;
        }
        let was = self.head(id, transport);
        self.stirred(id, command, was.at);
        let head = told(was, self.played.entry(id).or_default());
        self.place(id, head, transport);
    }

    /// The transport is about to be a render's, of this Output. The timeline that leads is where it is
    /// now for as long as that takes.
    pub fn roll(&mut self, output: NodeId, transport: &Transport) {
        if let Some(id) = self.leads {
            let at = transport.playhead();
            self.at.insert(id, Head { at, playing: false });
        }
        self.film = Some(Film {
            output,
            at: HashMap::new(),
            played: HashMap::new(),
        });
    }

    /// The render is over.
    pub fn wrap(&mut self) {
        self.film = None;
    }

    /// Move every timeline on by this tick, after the transport has.
    pub fn tick(&mut self, graph: &Graph, transport: &mut Transport) {
        self.at.retain(|id, _| graph.get(*id).is_some());
        self.played.retain(|id, _| graph.get(*id).is_some());
        self.played.values_mut().for_each(|p| p.spans.clear());
        if !std::mem::replace(&mut self.opened, true) {
            self.open(graph, transport);
        }
        let step = transport.step();
        let timeline = |id: NodeId| graph.get(id).and_then(|n| n.timeline());
        if let Some(id) = self.leads
            && transport.playing()
            && let Some(timeline) = timeline(id)
        {
            let now = Head {
                at: transport.playhead(),
                playing: true,
            };
            let (next, over) = if self.rolls == Some(id) {
                (now, None)
            } else {
                played_on(timeline, now, step)
            };
            let played = self.played.entry(id).or_default();
            played.went(timeline, step, now.at, next, over);
            if over.is_some() {
                put(transport, next);
            }
        }
        let going = (self.show).map_or_else(|| transport.playing(), |show| show.playing);
        for (id, head) in &mut self.at {
            let held = !going && self.tab != Some(*id);
            if held || !head.playing || self.leads == Some(*id) {
                continue;
            }
            let Some(timeline) = timeline(*id) else {
                continue;
            };
            let played = self.played.entry(*id).or_default();
            if self.rolls == Some(*id) {
                head.at += step;
                played.went(timeline, step, head.at, *head, None);
                continue;
            }
            play(timeline, step, head, played);
        }
    }

    /// Start those that play as their project opens.
    fn open(&mut self, graph: &Graph, transport: &mut Transport) {
        for (id, timeline) in graph.iter().filter_map(|(id, n)| Some((id, n.timeline()?))) {
            if timeline.on_open {
                let start = timeline.fps.seconds(timeline.plays().0);
                self.command(id, Command::Seek(start), Some(timeline), transport);
                self.command(id, Command::Play, Some(timeline), transport);
            }
        }
    }

    /// The same for a render, by one frame of the film, which these timelines have a part in. One
    /// that a Timeline node plays waits for that, unless it plays as the project opens. `anew` is a frame
    /// the film does not go on to from the last: its first, and the one it goes round to.
    pub fn film(
        &mut self,
        graph: &Graph,
        transport: &Transport,
        having: impl IntoIterator<Item = NodeId>,
        anew: bool,
    ) {
        let Some(film) = &mut self.film else {
            return;
        };
        film.played.values_mut().for_each(|p| p.spans.clear());
        if anew {
            film.at.clear();
            film.played.clear();
        }
        let step = transport.step();
        if let Some(timeline) = graph.get(film.output).and_then(|n| n.timeline()) {
            let (at, played) = (
                transport.playhead(),
                film.played.entry(film.output).or_default(),
            );
            if anew {
                played.begins(timeline, at);
            } else {
                played.went(timeline, step, at, Head { at, playing: true }, None);
            }
        }
        for id in having {
            let timeline = graph.get(id).and_then(|n| n.timeline());
            let Some(timeline) = timeline.filter(|_| id != film.output) else {
                continue;
            };
            let Some(head) = film.at.get_mut(&id) else {
                let waits = !timeline.on_open && graph.cued().any(|cued| cued == id);
                let at = transport.playhead();
                let head = Head { at, playing: true };
                let start = Head {
                    at: timeline.fps.seconds(timeline.plays().0),
                    playing: false,
                };
                // It is as far on as the film is, which may be more than it is long.
                let (head, _) = played_on(timeline, head, at.max(0.0));
                let head = if waits { start } else { head };
                film.at.insert(id, head);
                if head.playing {
                    let played = film.played.entry(id).or_default();
                    played.begins(timeline, head.at);
                }
                continue;
            };
            if !head.playing {
                continue;
            }
            let played = film.played.entry(id).or_default();
            play(timeline, step, head, played);
        }
    }

    /// Where `id` is.
    pub fn head(&self, id: NodeId, transport: &Transport) -> Head {
        let film = self.film.as_ref();
        let shared = film.map_or(self.leads, |film| Some(film.output));
        if shared == Some(id) {
            return Head {
                at: transport.playhead(),
                playing: transport.playing() || transport.is_rendering(),
            };
        }
        let filmed = film.and_then(|film| film.at.get(&id));
        filmed
            .or_else(|| self.at.get(&id))
            .copied()
            .unwrap_or_default()
    }

    /// What a timeline went over on this tick: nothing where it did not play.
    pub fn spans(&self, id: NodeId) -> Vec<Span> {
        let film = self.film.as_ref();
        let played = film.map_or(&self.played, |film| &film.played).get(&id);
        played.map_or_else(Vec::new, |played| played.spans.clone())
    }

    /// The timeline in front.
    pub fn front(&self) -> Option<NodeId> {
        self.front
    }

    /// The timeline with the show's playhead.
    pub fn leads(&self) -> Option<NodeId> {
        self.leads
    }
}

/// Move a timeline with a place of its own on by `step` seconds.
fn play(timeline: &Timeline, step: f64, head: &mut Head, played: &mut Played) {
    let at = head.at + step;
    let (next, over) = played_on(timeline, Head { at, ..*head }, step);
    *head = next;
    played.went(timeline, step, at, next, over);
}

/// `head` once it is told this.
fn told(head: Head, command: Command, timeline: Option<&Timeline>) -> Head {
    match command {
        Command::Pause => Head {
            playing: false,
            ..head
        },
        Command::Seek(at) if at.is_finite() => Head {
            at: at.max(0.0),
            ..head
        },
        Command::Seek(_) => head,
        // From its end there is nothing to play, so it starts again.
        Command::Play => Head {
            playing: true,
            at: match timeline.filter(|timeline| at_end(timeline, head.at)) {
                Some(timeline) => timeline.fps.seconds(timeline.plays().0),
                None => head.at,
            },
        },
    }
}

/// How many samples of the timeline are ahead of the show's clock, where it is at `at` as that comes
/// to `elapsed`: what [`crate::audio::cut`] plays it by.
pub(super) fn lead(at: f64, elapsed: f64) -> i64 {
    crate::audio::cut::lead(at, elapsed)
}

/// Where the show is.
fn shows(transport: &Transport) -> Head {
    Head {
        at: transport.playhead(),
        playing: transport.playing(),
    }
}

fn put(transport: &mut Transport, head: Head) {
    if head.at != transport.playhead() {
        transport.apply(Command::Seek(head.at));
    }
    transport.apply(if head.playing {
        Command::Play
    } else {
        Command::Pause
    });
}

/// Whether `at` is on the last frame a timeline plays to, or past everything on it. Past the end
/// of a range there is still something to play.
fn at_end(timeline: &Timeline, at: f64) -> bool {
    let (from, to) = timeline.plays();
    let fps = timeline.fps;
    let on = |end: Frames| at >= fps.seconds((end - 1).max(from));
    on(to) && at < fps.seconds(to) || on(timeline.last())
}

/// `head`, having just played `by` seconds, where the timeline lets it be: round to the start
/// if it loops, and stopped on its last frame if not. One that was past the end it plays to goes
/// on, and stops on the last frame of all. With it, how many seconds past an end it had come.
fn played_on(timeline: &Timeline, head: Head, by: f64) -> (Head, Option<f64>) {
    // Under a frame's rounding.
    const NEAR: f64 = 1e-6;
    let fps = timeline.fps;
    let (first, to) = timeline.plays();
    let (from, end) = (fps.seconds(first), fps.seconds(to));
    let past = head.at - by >= end - NEAR && to < timeline.last();
    let to = if past { timeline.last() } else { to };
    let end = fps.seconds(to);
    if head.at < end - NEAR {
        return (head, None);
    }
    let over = (head.at - end).max(0.0);
    let head = if timeline.looping && !past && end > from {
        Head {
            at: from + over % (end - from),
            playing: true,
        }
    } else {
        Head {
            at: fps.seconds((to - 1).max(first)),
            playing: false,
        }
    };
    (head, Some(over))
}

impl Synth {
    /// Every timeline that something shows.
    pub(super) fn shown_timelines(&self) -> HashSet<NodeId> {
        let timelines = self.plan.outputs.iter().filter(|o| o.composed);
        timelines
            .filter(|o| self.is_shown(o))
            .map(|o| o.node)
            .collect()
    }

    /// The timelines that give a picture, a number or a press to what is looked at: in a render, to the
    /// film.
    fn read_timelines(&self) -> HashSet<NodeId> {
        let looked_at = self.looked_at();
        let mut read: HashSet<NodeId> = self.giving(&looked_at).collect();
        let rows = self.graph.iter().filter(|(_, n)| n.row_name().is_some());
        let rows = rows.filter(|(id, _)| !self.graph.moves(*id).is_disjoint(&looked_at));
        read.extend(rows.filter_map(|(id, _)| Some(self.graph.timeline_of(id)?.0)));
        read
    }

    /// Move the film's timelines on to its next frame: those it reads, and those its patches may
    /// play.
    pub(super) fn film_heads(&mut self, anew: bool) {
        let mut having = self.read_timelines();
        having.extend(self.graph.cued());
        self.heads.film(&self.graph, &self.transport, having, anew);
    }

    /// The timelines a tag of which goes into one of these.
    fn giving(&self, outputs: &HashSet<NodeId>) -> impl Iterator<Item = NodeId> {
        let goes = |tag: &&TagPlan| tag.into.iter().any(|output| outputs.contains(output));
        self.plan.tags.iter().filter(goes).map(|tag| tag.timeline)
    }

    /// The Outputs that are looked at, on screen or going out, with every one behind them. In a
    /// render, only the film's.
    pub(super) fn looked_at(&self) -> HashSet<NodeId> {
        let film = self.offline.as_ref().map(offline::Render::output);
        let outputs = self.plan.outputs.iter();
        let shown =
            outputs.filter(|o| film.map_or_else(|| self.is_shown(o), |film| film == o.node));
        self.plan.behind(shown.map(|o| o.node))
    }

    /// The timelines that play as the film being rendered does, where one is: the Output rendered,
    /// or those a tag of which goes into it or into what is behind it.
    pub(super) fn filmed(&self) -> Option<HashSet<NodeId>> {
        let output = self.offline.as_ref()?.output();
        Some(self.giving(&self.looked_at()).chain([output]).collect())
    }

    /// The tags of this timeline that something may read on this tick, each with what it is of. The
    /// loudness of a sound and the words of captions are read by more than pictures, and cost little.
    fn wanted(&self, timeline: NodeId) -> Vec<(PortRef, Of)> {
        let mut tags = self.plan.tags.iter().filter(|tag| tag.timeline == timeline);
        let Some(first) = tags.next() else {
            return Vec::new();
        };
        let asked = self.plan.outputs.iter().filter(|o| {
            let pictured = self.renderer.as_ref().map(|r| r.wants_picture(o.node));
            o.mode.why().is_some() || self.is_shown(o) || pictured == Some(true)
        });
        let film = self.offline.as_ref().map(offline::Render::output);
        let drawn = self.plan.behind(asked.map(|o| o.node).chain(film));
        std::iter::once(first)
            .chain(tags)
            .filter(|tag| {
                !is_drawn(tag.port) || tag.beside || tag.into.iter().any(|o| drawn.contains(o))
            })
            .map(|tag| (tag.port, tag.of.clone()))
            .collect()
    }

    /// Whether an Output is on a screen, going out or being recorded.
    fn is_shown(&self, output: &OutputPlan) -> bool {
        let recorded = |r: &super::record::Recording| r.output() == output.node;
        self.why_shown(output).is_some() || self.recordings.iter().any(recorded)
    }

    /// Why an Output is on screen, where it is on one.
    fn why_shown(&self, output: &OutputPlan) -> Option<Why> {
        let screen = |why: &Why| matches!(why, Why::Tab | Why::Window | Why::Sent | Why::Capture);
        // The decks are the synth's own: a claim lands before the plan that knows of it.
        let id = Some(output.node);
        let deck = self.decks.0 == id || self.decks.1 == id;
        let why = output.mode.why().filter(screen);
        why.or(deck.then_some(Why::Deck))
    }

    /// [`Self::why_shown`], of the Output this is.
    fn why(&self, id: NodeId) -> Option<Why> {
        self.why_shown(self.plan.outputs.iter().find(|o| o.node == id)?)
    }

    /// What a timeline handed over this tick, where it ticks.
    pub(super) fn layers_of(&self, id: NodeId) -> Option<&Layers> {
        let (_, node) = self.cpu.get(&id).filter(|_| self.awake.contains(&id))?;
        node.layers().map(std::convert::AsRef::as_ref)
    }

    /// How loud a timeline is on the speakers, 0 to 1. The two decks' shares are of one power,
    /// so a fade between two sounds holds its loudness.
    fn heard(&self, id: NodeId) -> f32 {
        if self.heads.front() == Some(id) {
            return 1.0;
        }
        match self.why(id) {
            None => 0.0,
            Some(Why::Deck) => {
                let b = crate::mixer::mix_amount(self.balance);
                let a = if self.decks.0 == Some(id) {
                    1.0 - b
                } else {
                    0.0
                };
                let b = if self.decks.1 == Some(id) { b } else { 0.0 };
                (a + b).sqrt()
            }
            Some(_) => 1.0,
        }
    }

    /// How loud a timeline is where it is heard: the film being made is at full.
    pub(super) fn volume_of(&self, id: NodeId) -> f32 {
        let output = self.offline.as_ref().map(offline::Render::output);
        if output == Some(id) {
            1.0
        } else {
            self.heard(id)
        }
    }

    /// What a timeline plays by this tick.
    pub(super) fn cue(&self, id: NodeId, timeline: &Timeline) -> Cue {
        let filmed = self.filmed().is_some_and(|filmed| filmed.contains(&id));
        let head = self.heads.head(id, &self.transport);
        let front = self.heads.front() == Some(id);
        let tags = self.wanted(id);
        let seen = filmed
            || self.shown_timelines().contains(&id)
            || tags.iter().any(|tag| is_drawn(tag.0));
        Cue {
            head,
            frame: timeline.fps.frames(head.at),
            volume: self.volume_of(id),
            scrubs: front,
            rendering: filmed,
            unseen: !seen,
            spans: self.heads.spans(id),
            tags,
            hushed: self.hushed(id, timeline, head.at),
            records: false,
        }
    }

    /// What a row that is a node, or a Timeline node, goes by this tick: where its timeline is.
    pub(super) fn cue_of(&self, node: NodeId) -> Option<Cue> {
        let row = self.graph.timeline_of(node);
        let (id, timeline) = row.or_else(|| self.graph.cued_by(node))?;
        let head = self.heads.head(id, &self.transport);
        Some(Cue {
            head,
            frame: timeline.fps.frames(head.at),
            spans: self.heads.spans(id),
            records: self.is_armed(node),
            ..Cue::default()
        })
    }

    /// The timeline whose sound the Main Input hears where it is told to listen to one: the one
    /// being rendered, the one in front, or the loudest there is out.
    pub(super) fn soundtrack(&self) -> Option<NodeId> {
        if let Some(render) = &self.offline {
            let output = render.output();
            let timeline = self.graph.get(output).and_then(|n| n.timeline());
            return timeline.map(|_| output);
        }
        let loudest = || {
            // What the show has out before what is only looked at, and the first of two alike.
            let rank = |id: &NodeId| (self.why(*id) != Some(Why::Tab), self.heard(*id));
            let mut shown: Vec<_> = self.shown_timelines().into_iter().collect();
            shown.sort_unstable();
            shown
                .into_iter()
                .filter(|id| self.heard(*id) > 0.0)
                .reduce(|a, b| if rank(&b) > rank(&a) { b } else { a })
        };
        self.heads.front().or_else(loudest)
    }

    /// Whether a timeline has the speakers to itself: one in front, or being rendered, with
    /// sounds of its own is heard as its file will be, with nothing over it.
    pub(super) fn has_the_floor(&self) -> bool {
        let timeline = match &self.offline {
            Some(render) => Some(render.output()),
            None => self.heads.front(),
        };
        let timeline = timeline.and_then(|id| self.graph.get(id)?.timeline());
        timeline.is_some_and(|timeline| {
            let mut rows = timeline.rows.iter();
            rows.any(|r| r.kind == RowKind::Sound && r.clips_on().next().is_some())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::edit::Change;
    use crate::timeline::{Clip, ClipId, Source};

    const T: NodeId = NodeId(1);

    /// A graph holding one timeline of `seconds`, and a transport that has run for ten.
    fn setup(seconds: i64, looping: bool) -> (Graph, Heads, Transport, f64) {
        let mut graph = Graph::new();
        let on = graph.default_workspace();
        let id = crate::nodes::add_to_graph_on(&mut graph, "timeline", emath::Pos2::ZERO, on);
        assert_eq!(id, Some(T));
        let node = graph.get_mut(T).unwrap();
        let timeline = Timeline::default();
        let row = timeline.rows[0].id;
        let clip = Clip::new(ClipId(9), Source::Output(NodeId(77)), 0, seconds * 30);
        let changes = [Change::Put { row, clip }, Change::Looping(looping)];
        let timeline = std::sync::Arc::new(timeline.apply(&changes).unwrap());
        node.values.insert(
            crate::nodes::timeline::CLIPS,
            crate::graph::Value::Timeline(timeline),
        );
        let mut transport = Transport::default();
        transport.follow(0.0);
        transport.follow(10.0);
        (graph, Heads::default(), transport, 10.0)
    }

    type Show = (Graph, Heads, Transport, f64);

    fn run((graph, heads, transport, clock): &mut Show, seconds: f64) {
        for _ in 0..(seconds * 60.0).round() as usize {
            *clock += 1.0 / 60.0;
            transport.follow(*clock);
            heads.tick(graph, transport);
        }
    }

    fn ask(s: &mut Show, front: Option<NodeId>) {
        s.1.ask(front, &s.0, &mut s.2);
    }

    /// Change the timeline as an edit does.
    fn edit(s: &mut Show, id: NodeId, changes: &[Change]) -> std::sync::Arc<Timeline> {
        let node = s.0.get_mut(id).unwrap();
        let timeline = std::sync::Arc::new(node.timeline().unwrap().apply(changes).unwrap());
        let value = crate::graph::Value::Timeline(std::sync::Arc::clone(&timeline));
        node.values.insert(crate::nodes::timeline::CLIPS, value);
        timeline
    }

    /// Another timeline, of lanes alone: eight seconds.
    fn lanes(s: &mut Show) -> NodeId {
        let on =
            s.0.add_workspace("Lanes".into(), crate::graph::WorkspaceKind::Timeline);
        crate::nodes::add_to_graph_on(&mut s.0, "timeline", emath::Pos2::ZERO, on).unwrap()
    }

    fn head(s: &Show, id: NodeId) -> (f64, bool) {
        let head = s.1.head(id, &s.2);
        ((head.at * 1e6).round() / 1e6, head.playing)
    }

    /// How far into the last tick a timeline came to its end.
    fn ended(s: &Show, id: NodeId) -> Option<f64> {
        let spans = s.1.spans(id);
        spans.iter().find(|span| span.leaves).map(|span| span.at)
    }

    /// A seek in the timeline in front as something is rendered goes nowhere, and is not what
    /// starts it playing when that is done.
    #[test]
    fn a_seek_during_a_render_is_no_play() {
        let mut s = setup(4, false);
        ask(&mut s, Some(T));
        s.1.command(T, Command::Seek(1.0), None, &mut s.2);
        let live = s.2.start_render(0.0);
        s.1.command(T, Command::Seek(2.0), None, &mut s.2);
        s.2.resume(live, s.3);
        assert_eq!((s.2.playhead(), s.2.playing()), (1.0, false));
        let live = s.2.start_render(0.0);
        s.1.command(T, Command::Play, None, &mut s.2);
        s.2.resume(live, s.3);
        assert_eq!((s.2.playhead(), s.2.playing()), (1.0, true));
    }

    /// A range past the clips, which were longer when it was set, is as none: Space plays them,
    /// and stops on their last frame.
    #[test]
    fn a_range_with_nothing_in_it_holds_nothing_back() {
        let mut s = setup(2, false);
        let timeline = edit(&mut s, T, &[Change::Range(Some((90, 120)))]);
        ask(&mut s, Some(T));
        for _ in 0..2 {
            s.1.command(T, Command::Play, Some(&timeline), &mut s.2);
            run(&mut s, 1.0);
            assert!((s.2.playhead() - 1.0).abs() < 1e-6, "{}", s.2.playhead());
            run(&mut s, 2.0);
            assert!((s.2.playhead() - 59.0 / 30.0).abs() < 1e-6);
            assert!(!s.2.playing());
        }
    }

    #[test]
    fn a_timeline_in_front_has_the_playhead_and_gives_it_back() {
        let mut s = setup(4, false);
        run(&mut s, 1.0);
        ask(&mut s, Some(T));
        assert_eq!(s.2.playhead(), 0.0, "its own place");
        assert!(!s.2.playing(), "which it holds");
        run(&mut s, 1.0);
        assert_eq!(s.2.playhead(), 0.0);
        let timeline = s.0.get(T).unwrap().timeline().cloned();
        s.1.command(T, Command::Play, timeline.as_deref(), &mut s.2);
        run(&mut s, 1.0);
        assert!((s.2.playhead() - 1.0).abs() < 1e-6);
        ask(&mut s, None);
        assert!(
            (s.2.playhead() - 11.0).abs() < 1e-6,
            "the show where it was"
        );
        assert!(s.2.playing());
        // It goes on with nothing to see it, and is there when the tab comes back.
        run(&mut s, 2.0);
        ask(&mut s, Some(T));
        assert_eq!(head(&s, T), (3.0, true));
    }

    #[test]
    fn one_plays_on_behind_another_tab() {
        let mut s = setup(4, false);
        ask(&mut s, Some(T));
        s.1.command(T, Command::Play, None, &mut s.2);
        run(&mut s, 1.0);
        ask(&mut s, None);
        run(&mut s, 1.0);
        let head = s.1.head(T, &s.2);
        assert!((head.at - 2.0).abs() < 1e-6, "{head:?}");
        run(&mut s, 5.0);
        let head = s.1.head(T, &s.2);
        assert!(!head.playing, "stopped on its last frame");
        assert!((head.at - (4.0 - 1.0 / 30.0)).abs() < 1e-6, "{head:?}");
    }

    #[test]
    fn it_stops_at_its_end_and_plays_again_from_its_start() {
        let mut s = setup(1, false);
        ask(&mut s, Some(T));
        s.1.command(T, Command::Play, None, &mut s.2);
        run(&mut s, 2.0);
        assert!(!s.2.playing());
        assert!((s.2.playhead() - 29.0 / 30.0).abs() < 1e-6);
        let timeline = s.0.get(T).unwrap().timeline().cloned();
        s.1.command(T, Command::Play, timeline.as_deref(), &mut s.2);
        assert_eq!(s.2.playhead(), 0.0);
        assert!(s.2.playing());
    }

    #[test]
    fn a_loop_goes_round_without_losing_time() {
        let mut s = setup(1, true);
        ask(&mut s, Some(T));
        s.1.command(T, Command::Play, None, &mut s.2);
        run(&mut s, 2.5);
        assert!(s.2.playing());
        assert!((s.2.playhead() - 0.5).abs() < 1e-6, "{}", s.2.playhead());
    }

    /// Past the range there is still something to play: it goes on to the last frame of all, and
    /// from there back to the start of the range.
    #[test]
    fn past_its_range_it_plays_on_to_the_end_of_everything() {
        for looping in [false, true] {
            let mut s = setup(3, looping);
            let node = s.0.get_mut(T).unwrap();
            let range = [Change::Range(Some((15, 30)))];
            let timeline = std::sync::Arc::new(node.timeline().unwrap().apply(&range).unwrap());
            let value = crate::graph::Value::Timeline(std::sync::Arc::clone(&timeline));
            node.values.insert(crate::nodes::timeline::CLIPS, value);
            let play = |s: &mut (Graph, Heads, Transport, f64)| {
                s.1.command(T, Command::Play, Some(&timeline), &mut s.2);
            };
            ask(&mut s, Some(T));
            // Before the range it plays into it, and stops on its last frame or goes round.
            play(&mut s);
            run(&mut s, 1.25);
            let at = if looping { 0.75 } else { 29.0 / 30.0 };
            assert!((s.2.playhead() - at).abs() < 1e-6, "{}", s.2.playhead());
            assert_eq!(s.2.playing(), looping);
            // Put past it, it goes on from there.
            s.1.command(T, Command::Seek(2.0), Some(&timeline), &mut s.2);
            play(&mut s);
            assert_eq!(s.2.playhead(), 2.0);
            run(&mut s, 0.5);
            assert!((s.2.playhead() - 2.5).abs() < 1e-6 && s.2.playing());
            run(&mut s, 1.0);
            assert!((s.2.playhead() - 89.0 / 30.0).abs() < 1e-6 && !s.2.playing());
            play(&mut s);
            assert_eq!(s.2.playhead(), 0.5, "from the start of the range");
        }
    }

    #[test]
    fn it_keeps_its_place_while_another_output_is_rendered() {
        let mut s = setup(4, false);
        ask(&mut s, Some(T));
        s.1.command(T, Command::Seek(1.5), None, &mut s.2);
        s.1.command(T, Command::Play, None, &mut s.2);
        s.1.roll(NodeId(5), &s.2);
        let live = s.2.start_render(0.0);
        s.2.drive(3.0, 3.0);
        assert_eq!(head(&s, T), (1.5, false));
        s.2.resume(live, s.3);
        s.1.wrap();
        let head = s.1.head(T, &s.2);
        assert_eq!((head.at, head.playing), (1.5, true));
    }

    #[test]
    fn a_render_has_the_playhead_until_it_is_done() {
        let mut s = setup(4, false);
        s.1.roll(T, &s.2);
        let live = s.2.start_render(0.0);
        ask(&mut s, Some(T));
        assert_eq!(s.1.front(), None, "not while it renders");
        s.2.drive(1.5, 1.5);
        assert_eq!(head(&s, T), (1.5, true));
        s.2.resume(live, s.3);
        s.1.wrap();
        assert_eq!(head(&s, T), (0.0, false));
        s.1.settle(&s.0, &mut s.2);
        assert_eq!(s.1.front(), Some(T));
        assert_eq!(s.2.playhead(), 0.0);
    }

    /// One that is stopped to be worked on stops no other, and the show's pause stops them all.
    #[test]
    fn the_others_go_on_while_one_is_worked_on() {
        let mut s = setup(4, false);
        let other = lanes(&mut s);
        ask(&mut s, Some(T));
        s.1.command(other, Command::Play, None, &mut s.2);
        run(&mut s, 1.0);
        assert_eq!((head(&s, T), head(&s, other)), ((0.0, false), (1.0, true)));
        ask(&mut s, None);
        s.2.apply(Command::Pause);
        run(&mut s, 1.0);
        assert_eq!(head(&s, other), (1.0, true));
        s.2.apply(Command::Play);
        run(&mut s, 1.0);
        assert_eq!(head(&s, other), (2.0, true));
    }

    /// One with nothing on it that moves by the show's time leaves that alone, in front as well.
    #[test]
    fn a_timeline_of_lanes_never_takes_the_show() {
        let mut s = setup(4, false);
        let lanes = lanes(&mut s);
        ask(&mut s, Some(lanes));
        assert_eq!((s.1.front(), s.1.leads()), (Some(lanes), None));
        assert_eq!((s.2.playhead(), s.2.playing()), (10.0, true));
        s.1.command(lanes, Command::Play, None, &mut s.2);
        run(&mut s, 1.0);
        assert!((s.2.playhead() - 11.0).abs() < 1e-6);
        assert_eq!(head(&s, lanes), (1.0, true));
        // It is as long as it says, and goes round from there.
        edit(&mut s, lanes, &[Change::Looping(true)]);
        run(&mut s, 7.5);
        assert_eq!(head(&s, lanes), (0.5, true));
        // A range is played as it is, with nothing on it.
        edit(&mut s, lanes, &[Change::Range(Some((60, 120)))]);
        run(&mut s, 1.0);
        assert_eq!(head(&s, lanes), (1.5, true));
        run(&mut s, 3.0);
        assert_eq!(head(&s, lanes), (2.5, true));
        // With a patch on it, it does.
        let row = s.0.get(lanes).unwrap().timeline().unwrap().rows[0].id;
        let clip = Clip::new(ClipId(9), Source::Output(NodeId(77)), 0, 60);
        edit(&mut s, lanes, &[Change::Put { row, clip }]);
        s.1.settle(&s.0, &mut s.2);
        assert_eq!(s.1.leads(), Some(lanes));
        assert_eq!(head(&s, lanes), (2.5, true));
        assert!(s.2.playing());
    }

    #[test]
    fn one_that_plays_on_open_starts_once() {
        let mut s = setup(4, false);
        let changes = [Change::OnOpen(true), Change::Range(Some((30, 90)))];
        edit(&mut s, T, &changes);
        let other = lanes(&mut s);
        run(&mut s, 0.5);
        assert_eq!(head(&s, T), (1.5, true));
        assert_eq!(head(&s, other), (0.0, false));
        s.1.command(T, Command::Pause, None, &mut s.2);
        run(&mut s, 0.5);
        assert_eq!(head(&s, T), (1.5, false), "a hand stopped it");
        s.1.clear();
        run(&mut s, 0.5);
        assert_eq!(head(&s, T), (1.5, true), "another project is open");
    }

    /// The end is said on the tick it comes in, with the moment, and what follows it from there loses
    /// nothing.
    #[test]
    fn one_after_another_is_as_long_as_both() {
        let mut s = setup(1, false);
        let next = lanes(&mut s);
        s.1.command(T, Command::Play, None, &mut s.2);
        let mut ends = 0;
        // 48 ticks a second do not divide a second's frames.
        for _ in 0..70 {
            s.3 += 1.0 / 47.0;
            s.2.follow(s.3);
            s.1.tick(&s.0, &mut s.2);
            if let Some(at) = ended(&s, T) {
                ends += 1;
                let left = s.2.step() - at;
                (s.1).cued(next, Command::Play, left, &s.0, &mut s.2);
            }
        }
        assert_eq!(ends, 1);
        let at = 70.0 / 47.0 - 1.0;
        assert!((s.1.head(next, &s.2).at - at).abs() < 1e-6);
    }

    /// In a film a timeline that has a part in it starts where the film does, whatever it is doing
    /// live, and one that a Timeline node plays waits for that.
    #[test]
    fn a_film_has_places_of_its_own() {
        let mut s = setup(4, true);
        let lanes = lanes(&mut s);
        s.1.command(T, Command::Seek(3.0), None, &mut s.2);
        s.1.roll(NodeId(5), &s.2);
        let live = s.2.start_render(0.0);
        let frame = |s: &mut Show, at: f64, anew| {
            s.2.drive(at, at);
            s.1.film(&s.0, &s.2, [T, lanes], anew);
        };
        frame(&mut s, 0.0, true);
        assert_eq!((head(&s, T), head(&s, lanes)), ((0.0, true), (0.0, true)));
        frame(&mut s, 1.0, false);
        assert_eq!(head(&s, T), (1.0, true));
        s.1.cued(T, Command::Seek(2.0), 0.0, &s.0, &mut s.2);
        frame(&mut s, 4.0, false);
        assert_eq!(head(&s, T), (1.0, true), "three seconds on, and round");

        let on = s.0.default_workspace();
        let add = crate::nodes::add_to_graph_on(&mut s.0, "timelineplayer", emath::Pos2::ZERO, on);
        let cue = crate::graph::Value::Cue(lanes);
        let transport = s.0.get_mut(add.unwrap()).unwrap();
        transport
            .values
            .insert(crate::nodes::timelineplayer::TIMELINE, cue);
        frame(&mut s, 0.0, true);
        frame(&mut s, 1.0, false);
        assert_eq!((head(&s, T), head(&s, lanes)), ((1.0, true), (0.0, false)));
        s.1.cued(lanes, Command::Play, 0.25, &s.0, &mut s.2);
        frame(&mut s, 2.0, false);
        assert_eq!(head(&s, lanes), (1.25, true));
        s.2.resume(live, s.3);
        s.1.wrap();
        assert_eq!((head(&s, T), head(&s, lanes)), ((3.0, false), (0.0, false)));
    }

    /// A film's hits are on the frames they were put on, its own timeline's from where it starts and
    /// another's round its loop, and the same ones each time it is made.
    #[test]
    fn a_film_presses_the_same_each_time() {
        let mut s = setup(4, true);
        let lanes = lanes(&mut s);
        let second = [Change::Range(Some((0, 30))), Change::Looping(true)];
        edit(&mut s, lanes, &second);
        let mut row = hits::Hits::new("Kick".to_owned());
        for at in [0.0, 0.5, 1.5, 1.52] {
            row.put(hits::Hit { at, long: 0.1 });
        }
        s.1.command(T, Command::Seek(0.7), None, &mut s.2);
        run(&mut s, 0.1);
        for _ in 0..2 {
            s.1.roll(T, &s.2);
            let live = s.2.start_render(0.5);
            let (mut held, mut pressed) = ([None, None], [Vec::new(), Vec::new()]);
            for frame in 0..60 {
                let at = f64::from(frame) / 30.0;
                s.2.drive(0.5 + at, 0.5 + at);
                s.1.film(&s.0, &s.2, [T, lanes], frame == 0);
                for (i, id) in [T, lanes].into_iter().enumerate() {
                    for span in s.1.spans(id) {
                        row.play(&span, &mut held[i], |edge, _| {
                            if edge == crate::nodes::Edge::Down {
                                pressed[i].push(frame);
                            }
                        });
                    }
                }
            }
            assert_eq!(pressed, [vec![0, 30, 31], vec![0, 15, 30, 45]]);
            s.2.resume(live, s.3);
            s.1.wrap();
        }
    }
}
