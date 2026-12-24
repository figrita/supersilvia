// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where every timeline is.
//!
//! **The timeline in front has the show's one playhead.** Everything that moves reads the
//! transport, a patch on a row included, so while a timeline is what is being worked on the
//! transport is where its ruler is: opening its tab takes the transport there, and leaving the
//! tab puts the transport back where the show was. Play, pause and a seek are then the
//! transport's own, and nothing in a patch knows a timeline is there.
//!
//! **One that is not in front keeps its own place**, moves on by what the transport moves while
//! it is on air, and holds otherwise: a finished piece on a deck plays through beside the
//! patches of the show.
//!
//! The editor says which has the playhead ([`Msg::Inputs`](super::Msg::Inputs)), and says none
//! does while the show is out in a window or on the network, so opening a tab never stops one.
//!
//! **A patch of a timeline plays with it.** One made of a clip, or of what is beneath one, has the
//! timeline in front while its own tab is, so the clip runs through the patch as it is made. One
//! that is out by itself keeps its timeline moving, and a render of one runs it as the film does.
//!
//! **A timeline is heard where it is seen.** In front, in its own window or sent out it is as loud
//! as it is mixed, and on a deck it has the deck's share of the fade.

use super::plan::{OutputPlan, Why};
use super::{Synth, offline};
use crate::graph::{Graph, NodeId};
use crate::nodes::cpu::Cue;
use crate::timeline::{Feed, Frames, Head, Layers, RowKind, Timeline};
use crate::transport::{Command, Seen, Transport};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub(super) struct Heads {
    /// Where each timeline is, or for the one in front was when it came there.
    at: HashMap<NodeId, Head>,
    /// The timeline that has the transport.
    front: Option<NodeId>,
    /// The one the editor last said should: not taken up while a render has the transport.
    asked: Option<NodeId>,
    /// Where the show was when a timeline took the transport.
    show: Option<Head>,
    seen: Option<Seen>,
    /// The timeline whose end is not one for now.
    runs_on: Option<NodeId>,
}

impl Heads {
    /// Another project: none of the timelines are there, and the show starts over.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Which timeline plays on past its end, from here on.
    pub fn run_on(&mut self, id: Option<NodeId>) {
        self.runs_on = id;
    }

    /// The editor says which timeline is in front.
    pub fn ask(&mut self, front: Option<NodeId>, transport: &mut Transport) {
        self.asked = front;
        self.settle(transport);
    }

    /// Hand the transport to whichever was asked for, where another has it.
    pub fn settle(&mut self, transport: &mut Transport) {
        if self.front == self.asked || transport.is_rendering() {
            return;
        }
        let now = Head {
            at: transport.playhead(),
            playing: transport.playing(),
        };
        match self.front {
            Some(id) => {
                self.at.insert(id, now);
            }
            None => self.show = Some(now),
        }
        self.front = self.asked;
        let next = match self.front {
            Some(id) => self.at.get(&id).copied().unwrap_or_default(),
            None => self.show.take().unwrap_or(now),
        };
        put(transport, next);
    }

    /// Play, pause or seek one timeline. While a render has the playhead, the one in front has no
    /// other place to go to.
    pub fn command(
        &mut self,
        id: NodeId,
        command: Command,
        timeline: Option<&Timeline>,
        transport: &mut Transport,
    ) {
        if self.front == Some(id) && transport.is_rendering() {
            // Whether it plays is for when the render is over.
            return transport.apply(command);
        }
        let mut head = self.head(id, transport, None);
        match command {
            Command::Pause => head.playing = false,
            Command::Seek(at) if at.is_finite() => head.at = at.max(0.0),
            Command::Seek(_) => return,
            Command::Play => {
                head.playing = true;
                // From its end there is nothing to play, so it starts again.
                if let Some(timeline) = timeline
                    && self.runs_on != Some(id)
                    && at_end(timeline, head.at)
                {
                    head.at = timeline.fps.seconds(timeline.plays().0);
                }
            }
        }
        if self.front == Some(id) {
            if head.at != transport.playhead() {
                transport.apply(Command::Seek(head.at));
            }
            transport.apply(if head.playing {
                Command::Play
            } else {
                Command::Pause
            });
        } else {
            self.at.insert(id, head);
        }
    }

    /// The transport is about to be a render's: the timeline in front is where it is now for as
    /// long as that takes.
    pub fn park(&mut self, transport: &Transport) {
        if let Some(id) = self.front {
            let at = transport.playhead();
            self.at.insert(id, Head { at, playing: false });
        }
    }

    /// Move every timeline on by this tick, after the transport has. One that is not in front
    /// moves only while `on_air` says it is.
    pub fn tick(
        &mut self,
        graph: &Graph,
        transport: &mut Transport,
        on_air: impl Fn(NodeId) -> bool,
    ) {
        let time = transport.time_since(self.seen);
        self.at.retain(|id, _| graph.get(*id).is_some());
        // Played since the last tick, a seek apart.
        let played = match time.landed {
            Some(landed) => time.playhead - landed,
            None if time.jumped => 0.0,
            None => time.advance,
        };
        if let Some(id) = self.front
            && self.runs_on != Some(id)
            && transport.playing()
            && !transport.is_rendering()
            && let Some(timeline) = graph.get(id).and_then(|n| n.timeline())
        {
            let now = Head {
                at: transport.playhead(),
                playing: true,
            };
            let next = played_on(timeline, now, played);
            if next != now {
                put(transport, next);
            }
        }
        for (id, head) in &mut self.at {
            if Some(*id) == self.front || !head.playing {
                continue;
            }
            let timeline = graph.get(*id).and_then(|n| n.timeline());
            match timeline.filter(|_| on_air(*id)) {
                Some(timeline) => {
                    head.at += played;
                    if self.runs_on != Some(*id) {
                        *head = played_on(timeline, *head, played);
                    }
                }
                None => head.playing = false,
            }
        }
        self.seen = Some(transport.seen());
    }

    /// Where `id` is. A film it is in has it where the film is: `filmed`, where there is one.
    pub fn head(&self, id: NodeId, transport: &Transport, filmed: Option<&[NodeId]>) -> Head {
        let shared = match filmed {
            Some(filmed) => filmed.contains(&id),
            None => self.front == Some(id),
        };
        if shared {
            Head {
                at: transport.playhead(),
                playing: transport.playing() || transport.is_rendering(),
            }
        } else {
            self.at.get(&id).copied().unwrap_or_default()
        }
    }

    /// The timeline with the show's playhead.
    pub fn front(&self) -> Option<NodeId> {
        self.front
    }
}

fn put(transport: &mut Transport, head: Head) {
    transport.apply(Command::Seek(head.at));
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
    on(to) && at < fps.seconds(to) || on(timeline.end())
}

/// `head`, having just played `by` seconds, where the timeline lets it be: round to the start
/// if it loops, and stopped on its last frame if not. One that was past the end it plays to goes
/// on, and stops on the last frame of all.
fn played_on(timeline: &Timeline, head: Head, by: f64) -> Head {
    // Under a frame's rounding.
    const NEAR: f64 = 1e-6;
    let fps = timeline.fps;
    let (first, to) = timeline.plays();
    let (from, end) = (fps.seconds(first), fps.seconds(to));
    let past = head.at - by >= end - NEAR && to < timeline.end();
    let to = if past { timeline.end() } else { to };
    let end = fps.seconds(to);
    if head.at < end - NEAR {
        return head;
    }
    if timeline.looping && !past && end > from {
        Head {
            at: from + (head.at - end).max(0.0) % (end - from),
            playing: true,
        }
    } else {
        Head {
            at: fps.seconds((to - 1).max(first)),
            playing: false,
        }
    }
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

    /// Every timeline that moves: those something shows, and those that give a picture or a number
    /// to a patch something shows.
    pub(super) fn moving_timelines(&self) -> HashSet<NodeId> {
        let mut moving = self.shown_timelines();
        moving.extend(self.giving());
        let rows = self.graph.iter().filter(|(_, n)| n.automation().is_some());
        let looked_at = self.looked_at();
        let goes = |id| self.graph.downstream_outputs(id).into_iter();
        let rows = rows.filter(|(id, _)| goes(*id).any(|output| looked_at.contains(&output)));
        moving.extend(rows.filter_map(|(id, _)| Some(self.graph.timeline_of(id)?.0)));
        moving
    }

    /// The awake timelines that give a picture to an Output that is looked at.
    fn giving(&self) -> impl Iterator<Item = NodeId> + '_ {
        let looked_at = self.looked_at();
        let outputs = self.plan.outputs.iter();
        outputs
            .filter(move |o| !o.asks.is_empty() && looked_at.contains(&o.node))
            .flat_map(|o| o.on.iter().copied())
            .filter(|id| self.awake.contains(id))
    }

    /// The Outputs that are looked at, on screen or going out, with what each needs. In a render,
    /// only the film's.
    pub(super) fn looked_at(&self) -> HashSet<NodeId> {
        let film = self.offline.as_ref().map(offline::Render::output);
        let outputs = self.plan.outputs.iter();
        outputs
            .filter(|o| film.map_or_else(|| self.is_shown(o), |film| film == o.node))
            .flat_map(|o| std::iter::once(o.node).chain(o.needs.iter().copied()))
            .collect()
    }

    /// The timelines that play as the film being rendered does, where one is: the Output rendered,
    /// or those that give a picture to it or to what it needs.
    pub(super) fn filmed(&self) -> Option<Vec<NodeId>> {
        let output = self.offline.as_ref()?.output();
        Some(self.giving().chain([output]).collect())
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

    /// The clip in front of those shown through `output` this tick, and its picture. Where more
    /// than one timeline has one: first of those with it on a frame that is drawn, then with it
    /// on one that is not, and then of the one last in front. A film's is a timeline in the film.
    pub(super) fn clip_through(
        &self,
        output: &OutputPlan,
        drawing: &HashSet<NodeId>,
        filmed: Option<&[NodeId]>,
    ) -> Option<Feed> {
        let on = output.on.iter();
        let feeds = on.filter(|id| filmed.is_none_or(|filmed| filmed.contains(id)));
        let feeds = feeds.filter_map(|id| {
            let mut feeds = self.layers_of(*id)?.feeds.iter();
            let feed = feeds.find(|feed| feed.output == output.node)?;
            Some(((!feed.on, !drawing.contains(id)), *feed))
        });
        feeds.min_by_key(|(rank, _)| *rank).map(|(_, feed)| feed)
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

    /// What a timeline plays by this tick.
    pub(super) fn cue(&self, id: NodeId, timeline: &Timeline) -> Cue {
        let output = self.offline.as_ref().map(offline::Render::output);
        let filmed = self.filmed();
        let head = self.heads.head(id, &self.transport, filmed.as_deref());
        Cue {
            head,
            frame: timeline.fps.frames(head.at),
            volume: if output == Some(id) {
                1.0
            } else {
                self.heard(id)
            },
            scrubs: self.heads.front() == Some(id),
            rendering: filmed.is_some_and(|filmed| filmed.contains(&id)),
            looked_at: self.looked_through(timeline),
        }
    }

    /// What an automation row moves by this tick: where its timeline is. In a film it is where the
    /// film is, whether that is of the timeline or of a patch the row goes into.
    pub(super) fn cue_of_row(&self, row: NodeId) -> Option<Cue> {
        let (id, timeline) = self.graph.timeline_of(row)?;
        let filmed = self.offline.as_ref().map(|_| [id]);
        let filmed = filmed.as_ref().map(<[NodeId; 1]>::as_slice);
        let head = self.heads.head(id, &self.transport, filmed);
        let frame = timeline.fps.frames(head.at);
        Some(Cue {
            head,
            frame,
            ..Cue::default()
        })
    }

    /// The Outputs clips of `timeline` are shown through that are looked at, or that another of
    /// its patches is made of.
    fn looked_through(&self, timeline: &Timeline) -> Vec<NodeId> {
        let mut through: Vec<NodeId> = (timeline.rows.iter())
            .flat_map(|row| row.clips.iter().filter_map(|clip| clip.through))
            .collect();
        if through.is_empty() {
            return through;
        }
        through.sort_unstable();
        through.dedup();
        let looked_at = self.looked_at();
        let patches = timeline.outputs();
        let outputs = self.plan.outputs.iter();
        let read: HashSet<NodeId> = outputs
            .filter(|o| patches.contains(&o.node))
            .flat_map(|o| o.needs.iter().copied())
            .collect();
        through.retain(|output| looked_at.contains(output) || read.contains(output));
        through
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

    fn run(
        (graph, heads, transport, clock): &mut (Graph, Heads, Transport, f64),
        seconds: f64,
        air: bool,
    ) {
        for _ in 0..(seconds * 60.0).round() as usize {
            *clock += 1.0 / 60.0;
            transport.follow(*clock);
            heads.tick(graph, transport, |_| air);
        }
    }

    /// A seek in the timeline in front as something is rendered goes nowhere, and is not what
    /// starts it playing when that is done.
    #[test]
    fn a_seek_during_a_render_is_no_play() {
        let mut s = setup(4, false);
        s.1.ask(Some(T), &mut s.2);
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
        let node = s.0.get_mut(T).unwrap();
        let ranged = [Change::Range(Some((90, 120)))];
        let timeline = node.timeline().unwrap().apply(&ranged).unwrap();
        let timeline = std::sync::Arc::new(timeline);
        node.values.insert(
            crate::nodes::timeline::CLIPS,
            crate::graph::Value::Timeline(std::sync::Arc::clone(&timeline)),
        );
        s.1.ask(Some(T), &mut s.2);
        for _ in 0..2 {
            s.1.command(T, Command::Play, Some(&timeline), &mut s.2);
            run(&mut s, 1.0, false);
            assert!((s.2.playhead() - 1.0).abs() < 1e-6, "{}", s.2.playhead());
            run(&mut s, 2.0, false);
            assert!((s.2.playhead() - 59.0 / 30.0).abs() < 1e-6);
            assert!(!s.2.playing());
        }
    }

    #[test]
    fn a_timeline_in_front_has_the_playhead_and_gives_it_back() {
        let mut s = setup(4, false);
        run(&mut s, 1.0, false);
        s.1.ask(Some(T), &mut s.2);
        assert_eq!(s.2.playhead(), 0.0, "its own place");
        assert!(!s.2.playing(), "which it holds");
        run(&mut s, 1.0, false);
        assert_eq!(s.2.playhead(), 0.0);
        let timeline = s.0.get(T).unwrap().timeline().cloned();
        s.1.command(T, Command::Play, timeline.as_deref(), &mut s.2);
        run(&mut s, 1.0, false);
        assert!((s.2.playhead() - 1.0).abs() < 1e-6);
        s.1.ask(None, &mut s.2);
        assert!(
            (s.2.playhead() - 11.0).abs() < 1e-6,
            "the show where it was"
        );
        assert!(s.2.playing());
        // Off air it holds, and it is there when the tab comes back.
        run(&mut s, 2.0, false);
        s.1.ask(Some(T), &mut s.2);
        assert!((s.2.playhead() - 1.0).abs() < 1e-6);
        assert!(!s.2.playing());
    }

    #[test]
    fn one_on_air_plays_on_behind_another_tab() {
        let mut s = setup(4, false);
        s.1.ask(Some(T), &mut s.2);
        s.1.command(T, Command::Play, None, &mut s.2);
        run(&mut s, 1.0, true);
        s.1.ask(None, &mut s.2);
        run(&mut s, 1.0, true);
        let head = s.1.head(T, &s.2, None);
        assert!((head.at - 2.0).abs() < 1e-6, "{head:?}");
        run(&mut s, 5.0, true);
        let head = s.1.head(T, &s.2, None);
        assert!(!head.playing, "stopped on its last frame");
        assert!((head.at - (4.0 - 1.0 / 30.0)).abs() < 1e-6, "{head:?}");
    }

    /// A one second timeline that something is recorded onto, played from its last frame, and one
    /// that loops: neither its end nor its loop is there until the recording is over.
    #[test]
    fn one_that_is_recorded_onto_plays_on_past_its_end() {
        for looping in [false, true] {
            let mut s = setup(1, looping);
            s.1.ask(Some(T), &mut s.2);
            s.1.run_on(Some(T));
            let timeline = s.0.get(T).unwrap().timeline().cloned();
            s.1.command(T, Command::Seek(29.0 / 30.0), timeline.as_deref(), &mut s.2);
            s.1.command(T, Command::Play, timeline.as_deref(), &mut s.2);
            run(&mut s, 2.0, false);
            assert!(s.2.playing());
            assert!((s.2.playhead() - (2.0 + 29.0 / 30.0)).abs() < 1e-6);
            s.1.run_on(None);
            run(&mut s, 0.1, false);
            assert!(!s.2.playing() || s.2.playhead() < 1.0, "it ends again");
        }
    }

    #[test]
    fn it_stops_at_its_end_and_plays_again_from_its_start() {
        let mut s = setup(1, false);
        s.1.ask(Some(T), &mut s.2);
        s.1.command(T, Command::Play, None, &mut s.2);
        run(&mut s, 2.0, false);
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
        s.1.ask(Some(T), &mut s.2);
        s.1.command(T, Command::Play, None, &mut s.2);
        run(&mut s, 2.5, false);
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
            s.1.ask(Some(T), &mut s.2);
            // Before the range it plays into it, and stops on its last frame or goes round.
            play(&mut s);
            run(&mut s, 1.25, false);
            let at = if looping { 0.75 } else { 29.0 / 30.0 };
            assert!((s.2.playhead() - at).abs() < 1e-6, "{}", s.2.playhead());
            assert_eq!(s.2.playing(), looping);
            // Put past it, it goes on from there.
            s.1.command(T, Command::Seek(2.0), Some(&timeline), &mut s.2);
            play(&mut s);
            assert_eq!(s.2.playhead(), 2.0);
            run(&mut s, 0.5, false);
            assert!((s.2.playhead() - 2.5).abs() < 1e-6 && s.2.playing());
            run(&mut s, 1.0, false);
            assert!((s.2.playhead() - 89.0 / 30.0).abs() < 1e-6 && !s.2.playing());
            play(&mut s);
            assert_eq!(s.2.playhead(), 0.5, "from the start of the range");
        }
    }

    #[test]
    fn it_keeps_its_place_while_another_output_is_rendered() {
        let mut s = setup(4, false);
        s.1.ask(Some(T), &mut s.2);
        s.1.command(T, Command::Seek(1.5), None, &mut s.2);
        s.1.command(T, Command::Play, None, &mut s.2);
        s.1.park(&s.2);
        let live = s.2.start_render(0.0);
        s.2.drive(3.0, 3.0);
        let head = s.1.head(T, &s.2, Some(&[NodeId(5)]));
        assert_eq!((head.at, head.playing), (1.5, false));
        s.2.resume(live, s.3);
        let head = s.1.head(T, &s.2, None);
        assert_eq!((head.at, head.playing), (1.5, true));
    }

    #[test]
    fn a_render_has_the_playhead_until_it_is_done() {
        let mut s = setup(4, false);
        let live = s.2.start_render(0.0);
        s.1.ask(Some(T), &mut s.2);
        assert_eq!(s.1.front(), None, "not while it renders");
        s.2.drive(1.5, 1.5);
        assert_eq!(s.1.head(T, &s.2, Some(&[T])).at, 1.5);
        assert_eq!(s.1.head(T, &s.2, Some(&[NodeId(5)])).at, 0.0);
        s.2.resume(live, s.3);
        s.1.settle(&mut s.2);
        assert_eq!(s.1.front(), Some(T));
        assert_eq!(s.2.playhead(), 0.0);
    }
}
