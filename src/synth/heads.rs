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

use crate::graph::{Graph, NodeId};
use crate::timeline::{Head, Timeline};
use crate::transport::{Command, Seen, Transport};
use std::collections::HashMap;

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
}

impl Heads {
    /// Another project: none of the timelines are there, and the show starts over.
    pub fn clear(&mut self) {
        *self = Self::default();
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

    /// Play, pause or seek one timeline.
    pub fn command(
        &mut self,
        id: NodeId,
        command: Command,
        timeline: Option<&Timeline>,
        transport: &mut Transport,
    ) {
        let mut head = self.head(id, transport, None);
        match command {
            Command::Pause => head.playing = false,
            Command::Seek(at) if at.is_finite() => head.at = at.max(0.0),
            Command::Seek(_) => return,
            Command::Play => {
                head.playing = true;
                // From its end there is nothing to play, so it starts again.
                if let Some((from, last)) = timeline.map(stretch)
                    && head.at >= last
                {
                    head.at = from;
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
                    *head = played_on(timeline, *head, played);
                }
                None => head.playing = false,
            }
        }
        self.seen = Some(transport.seen());
    }

    /// Where `id` is. A render of it has it where the film is.
    pub fn head(&self, id: NodeId, transport: &Transport, rendering: Option<NodeId>) -> Head {
        let shared = match rendering {
            Some(output) => output == id,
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

/// Where a timeline starts playing from, and the start of its last frame, in seconds.
fn stretch(timeline: &Timeline) -> (f64, f64) {
    let (from, to) = timeline.span();
    let fps = timeline.fps;
    (fps.seconds(from), fps.seconds((to - 1).max(from)))
}

/// `head`, having just played `by` seconds, where the timeline lets it be: round to the start
/// if it loops, and stopped on its last frame if not. One already past the end it plays to goes
/// on to the end of the last clip.
fn played_on(timeline: &Timeline, head: Head, by: f64) -> Head {
    let (from, last) = stretch(timeline);
    let end = timeline.fps.seconds(timeline.span().1);
    // Under a frame's rounding.
    let near = 1e-6;
    if head.at < end - near {
        return head;
    }
    if head.at - by >= end - near && head.at < timeline.fps.seconds(timeline.end()) - near {
        return head;
    }
    if timeline.looping && end > from {
        Head {
            at: from + (head.at - end).max(0.0) % (end - from),
            playing: true,
        }
    } else {
        Head {
            at: last,
            playing: false,
        }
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

    #[test]
    fn a_render_has_the_playhead_until_it_is_done() {
        let mut s = setup(4, false);
        let live = s.2.start_render(0.0);
        s.1.ask(Some(T), &mut s.2);
        assert_eq!(s.1.front(), None, "not while it renders");
        s.2.drive(1.5, 1.5);
        assert_eq!(s.1.head(T, &s.2, Some(T)).at, 1.5);
        assert_eq!(s.1.head(T, &s.2, Some(NodeId(5))).at, 0.0);
        s.2.resume(live, s.3);
        s.1.settle(&mut s.2);
        assert_eq!(s.1.front(), Some(T));
        assert_eq!(s.2.playhead(), 0.0);
    }
}
