// SPDX-License-Identifier: AGPL-3.0-or-later

//! A patch as the steps that make its sound: [`Plan`], what the graph says, and [`Program`], the
//! same put in order and ready to run.

use super::given::{Given, Outside};
use super::unit::{Block, Runs, Told, Wire, added};
use super::{BLOCK, HOLDS, LOUD, List, QUIET, Stereo, VOICES};
use crate::graph::{NodeId, PortRef};
use crate::nodes::action::Edge;
use crate::nodes::list::stretch;
use std::collections::HashMap;
use std::ops::Range;

/// What feeds one input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    /// The sound of another step, by the output it is.
    Sound(PortRef),
    /// A number, a list or an action from outside, as [`Plan`] gave it out.
    Number(usize),
    List(usize),
    /// A list that is a number for each voice, an item each.
    Items(usize),
    Press(usize),
    /// A sound from outside.
    Given(usize),
    Nothing,
}

/// Where a patch's sound ends.
#[derive(Debug, Clone)]
pub struct Out {
    pub node: NodeId,
    pub left: Feed,
    /// [`Feed::Nothing`] is the left again.
    pub right: Feed,
    /// [`Feed::Nothing`] is full.
    pub level: Feed,
    /// It goes to the speakers, rather than to the node alone.
    pub speaks: bool,
    /// The timelines it is a clip of, and how loud each has it: what each gets of it.
    pub on: Vec<(NodeId, Feed)>,
}

/// What a step makes of several sounds that come in one cable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Several {
    /// A sound of each.
    Each,
    /// One of them all, added up.
    Adds,
    /// One, of a step that hears each note by itself and plays them all.
    Plays,
    /// One, which goes by the note that was struck last of those that are held. Its Gate is the input
    /// in this place.
    Last(usize),
}

struct Step {
    port: PortRef,
    runs: Box<dyn Runs>,
    ins: Vec<Feed>,
    late: bool,
    several: Several,
}

/// How long each list and each action of a [`Plan`] is that has an item a voice, by their places in
/// it: all there is to know of its voices that a graph does not say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Widths {
    lists: Vec<usize>,
    presses: Vec<usize>,
}

impl Widths {
    /// How many voices hear the action in this place an item each.
    pub fn press(&self, i: usize) -> usize {
        self.presses.get(i).copied().unwrap_or(1)
    }
}

/// A patch, in any order.
#[derive(Default)]
pub struct Plan {
    numbers: Vec<(PortRef, f64)>,
    lists: Vec<(PortRef, Vec<f64>)>,
    presses: Vec<PortRef>,
    givens: Vec<Outside>,
    steps: Vec<Step>,
    outs: Vec<Out>,
}

impl Plan {
    /// A number that comes from outside, on the input `to`.
    pub fn number(&mut self, to: PortRef, now: f64) -> Feed {
        self.numbers.push((to, now));
        Feed::Number(self.numbers.len() - 1)
    }

    pub fn list(&mut self, to: PortRef, now: Vec<f64>) -> Feed {
        self.lists.push((to, now));
        Feed::List(self.lists.len() - 1)
    }

    /// A list on an input that takes one number or sound, which gives each voice an item of it.
    pub fn items(&mut self, to: PortRef) -> Feed {
        self.lists.push((to, Vec::new()));
        Feed::Items(self.lists.len() - 1)
    }

    /// Whether the list in this place is an item a voice.
    pub fn is_items(&self, list: usize) -> bool {
        self.feeds().any(|feed| feed == Feed::Items(list))
    }

    /// The program's [`Widths`], where the list in place `i` has `list(i)` items and the action in it
    /// `press(i)`.
    pub fn widths(&self, list: impl Fn(usize) -> usize, press: impl Fn(usize) -> usize) -> Widths {
        let mut lists = vec![0; self.lists.len()];
        for feed in self.feeds() {
            if let Feed::Items(i) = feed {
                lists[i] = list(i).min(VOICES);
            }
        }
        let presses = (0..self.presses.len()).map(|i| press(i).clamp(1, VOICES));
        let mut presses: Vec<usize> = presses.collect();
        // One that adds has one voice, and hears any item's.
        for feed in self
            .steps
            .iter()
            .filter(|s| s.several == Several::Adds)
            .flat_map(|s| &s.ins)
        {
            if let Feed::Press(i) = feed {
                presses[*i] = 1;
            }
        }
        Widths { lists, presses }
    }

    /// What feeds anything in it.
    fn feeds(&self) -> impl Iterator<Item = Feed> + '_ {
        let outs = self.outs.iter().flat_map(|o| [o.left, o.right, o.level]);
        let steps = self.steps.iter().flat_map(|s| s.ins.iter().copied());
        steps.chain(outs)
    }

    pub fn press(&mut self, to: PortRef) -> Feed {
        self.presses.push(to);
        Feed::Press(self.presses.len() - 1)
    }

    /// A sound that comes from outside. All that read it read one.
    pub fn given(&mut self, from: Outside) -> Feed {
        let there = self.givens.iter().position(|port| *port == from);
        Feed::Given(there.unwrap_or_else(|| {
            self.givens.push(from);
            self.givens.len() - 1
        }))
    }

    /// Every sound that comes from outside, in the order of their places.
    pub fn givens(&self) -> &[Outside] {
        &self.givens
    }

    /// The sound `port` gives, made by `runs` from `ins`. A `late` one is read a sample after it is
    /// made, which is what lets a cable go round through it.
    pub fn step(
        &mut self,
        port: PortRef,
        runs: Box<dyn Runs>,
        ins: Vec<Feed>,
        late: bool,
        several: Several,
    ) {
        self.steps.push(Step {
            port,
            runs,
            ins,
            late,
            several,
        });
    }

    pub fn out(&mut self, out: Out) {
        self.outs.push(out);
    }

    pub fn is_empty(&self) -> bool {
        self.outs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }
}

/// A number on its way in a straight line to where it was last told to be.
struct Number {
    to: PortRef,
    /// Which item it is, of a list that is there.
    item: usize,
    /// It is somewhere already, so it goes to the next in a line.
    told: bool,
    /// Where it gets to, and how much it goes in a sample.
    target: f64,
    slope: f64,
    /// How many samples are left of the line.
    left: usize,
    /// The whole block holds the target already.
    settled: bool,
}

impl Number {
    fn new(to: PortRef, item: usize, target: f64, told: bool) -> Self {
        Self {
            to,
            item,
            told,
            target,
            slope: 0.0,
            left: 0,
            settled: false,
        }
    }

    fn now(&self) -> f64 {
        self.target - self.slope * self.left as f64
    }

    fn aim(&mut self, target: f64, over: usize) {
        let over = if self.told { over } else { 0 };
        self.told = true;
        let from = self.now();
        self.target = target;
        self.left = if from.to_bits() == target.to_bits() {
            0
        } else {
            over
        };
        self.slope = (target - from) / over.max(1) as f64;
        self.settled = false;
    }

    fn fill(&mut self, block: &mut [f64]) {
        if self.settled {
            return;
        }
        for (k, v) in block.iter_mut().enumerate() {
            let left = self.left.saturating_sub(k + 1);
            *v = self.target - self.slope * left as f64;
        }
        self.left = self.left.saturating_sub(block.len());
        // A block shorter than the longest leaves the rest of its wire as it was.
        self.settled =
            self.left == 0 && block.len() == BLOCK && block[0].to_bits() == self.target.to_bits();
    }
}

/// Steps that run a block at a time, and those a cable goes round, which can only run a sample at a
/// time, one after the other.
enum Group {
    One(usize),
    Loop(Vec<usize>),
}

/// A step in its place.
struct Placed {
    port: PortRef,
    runs: Box<dyn Runs>,
    voices: usize,
    /// What each voice reads, all of one's inputs and then all of the next one's.
    ins: Vec<Wire>,
    /// How many inputs one has.
    each: usize,
    /// The first of its first voice's block among the wires, as those that read it see it.
    base: usize,
    late: bool,
    last: Option<Last>,
}

/// The one note that a step with [`Several::Last`] goes by.
struct Last {
    /// The action of its Gate as each voice would hear it, and the one that it hears.
    gates: Vec<usize>,
    hears: usize,
    /// The voice it is: the last one's still, once nothing is held.
    voice: usize,
    is_down: bool,
}

impl Last {
    /// Go to the note that is held and was struck last, and say what its Gate does by that. One that is
    /// gone back to as a later one is let go of is not struck again.
    fn follow(&mut self, struck: &[u64], presses: &mut [Option<Edge>]) {
        let mut newest = 0;
        for (voice, gate) in self.gates.iter().enumerate() {
            if struck[*gate] > newest {
                (newest, self.voice) = (struck[*gate], voice);
            }
        }
        let was = std::mem::replace(&mut self.is_down, newest > 0);
        let mut gates = self.gates.iter();
        presses[self.hears] = if gates.any(|gate| presses[*gate] == Some(Edge::Down)) {
            Some(Edge::Down)
        } else {
            (was && !self.is_down).then_some(Edge::Up)
        };
    }
}

impl Placed {
    /// The first of a voice's block, as those that read it see it.
    fn read(&self, voice: usize) -> usize {
        self.base + voice * STRIDE
    }

    /// The same as it writes it.
    fn out(&self, voice: usize) -> usize {
        self.read(voice) + usize::from(self.late)
    }
}

struct Placement {
    out: Out,
    wires: [Wire; 3],
    /// How many samples it is still kept silent for, after it was too loud to be a sound.
    muted: usize,
    /// What it gave over the last block.
    sound: Vec<Stereo>,
    /// The same as each timeline has it.
    on: Vec<(NodeId, Wire, Vec<Stereo>)>,
}

/// A patch in the order its steps run.
pub struct Program {
    /// Every number, every sound from outside and every step's voices, one block each and a sample more: a step read late
    /// writes a sample further on than it is read.
    wires: Vec<f64>,
    numbers: Vec<Number>,
    lists: Vec<List>,
    list_ports: Vec<PortRef>,
    /// Where the items of each list are among the numbers, where it has one a voice.
    items: Vec<Range<usize>>,
    presses: Vec<Option<Edge>>,
    /// How many samples ago what is pressed began.
    intos: Vec<i64>,
    press_ports: Vec<PortRef>,
    /// When each was struck, by [`Program::strikes`], and 0 once it is let go of.
    struck: Vec<u64>,
    /// How many times anything was.
    strikes: u64,
    /// Where the items of each action are among those.
    pressed: Vec<Range<usize>>,
    givens: Vec<Given>,
    steps: Vec<Placed>,
    groups: Vec<Group>,
    outs: Vec<Placement>,
    /// How long the last block was.
    last: usize,
}

pub(super) const STRIDE: usize = BLOCK + 1;

/// A cable goes round with nothing in it that is read late: these outputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endless(pub Vec<PortRef>);

impl Program {
    /// Nothing at all, which is silence.
    pub fn nothing() -> Self {
        Self::new(&Plan::default(), &Widths::default()).expect("no steps, so no loop")
    }

    pub fn new(plan: &Plan, widths: &Widths) -> Result<Self, Endless> {
        let places: HashMap<PortRef, usize> = plan
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| (s.port, i))
            .collect();
        let groups = order(&plan.steps, &places)?;
        let voices = voices(plan, &places, &groups, widths);

        let told = |(to, now): &(PortRef, f64)| Number::new(*to, 0, *now, true);
        let mut numbers: Vec<Number> = plan.numbers.iter().map(told).collect();
        let mut items = Vec::with_capacity(plan.lists.len());
        for ((to, _), many) in plan.lists.iter().zip(&widths.lists) {
            let from = numbers.len();
            numbers.extend((0..*many).map(|item| Number::new(*to, item, 0.0, false)));
            items.push(from..numbers.len());
        }
        let mut presses = 0;
        let pressed = widths.presses.iter().map(|many| {
            presses += many;
            presses - many..presses
        });
        let pressed: Vec<Range<usize>> = pressed.collect();
        // Where the wires of the sounds from outside begin, and of each step after them.
        let given = numbers.len();
        let mut blocks = given + plan.givens.len();
        let bases = voices.iter().map(|many| {
            blocks += many;
            (blocks - many) * STRIDE
        });
        let bases: Vec<usize> = bases.collect();

        // What voice `v` of `of` reads: an item of what has fewer, stretched over them all. One that
        // adds reads everything there is.
        let one = |base: usize, many: usize, (v, of): (usize, usize), adds: bool| match many {
            0 => Wire::None,
            many if adds && many > 1 => Wire::Voices(base as u32, many as u8),
            many => Wire::Number((base + stretch(many, v, of) * STRIDE) as u32),
        };
        let wire = |feed: Feed, voice: (usize, usize), adds: bool| match feed {
            Feed::Sound(port) => places
                .get(&port)
                .map_or(Wire::None, |i| one(bases[*i], voices[*i], voice, adds)),
            Feed::Items(i) => one(items[i].start * STRIDE, items[i].len(), voice, adds),
            Feed::Given(i) => Wire::Number(((given + i) * STRIDE) as u32),
            Feed::Number(i) => Wire::Number((i * STRIDE) as u32),
            Feed::List(i) => Wire::List(i as u32),
            Feed::Press(i) if adds && pressed[i].len() > 1 => {
                Wire::Presses(pressed[i].start as u32, pressed[i].len() as u8)
            }
            Feed::Press(i) => {
                let item = stretch(pressed[i].len(), voice.0, voice.1);
                Wire::Press((pressed[i].start + item) as u32)
            }
            Feed::Nothing => Wire::None,
        };
        let outs = plan.outs.iter().map(|out| Placement {
            on: (out.on.iter())
                .map(|(id, loud)| (*id, wire(*loud, (0, 1), true), vec![[0.0; 2]; BLOCK]))
                .collect(),
            out: out.clone(),
            wires: [out.left, out.right, out.level].map(|feed| wire(feed, (0, 1), true)),
            muted: 0,
            sound: vec![[0.0; 2]; BLOCK],
        });
        let outs = outs.collect();
        let mut steps = Vec::with_capacity(plan.steps.len());
        for (i, s) in plan.steps.iter().enumerate() {
            let is_last = matches!(s.several, Several::Last(_));
            let of = if is_last {
                widest(&s.ins, &places, &voices, widths)
            } else {
                voices[i]
            };
            let ins = (0..of).flat_map(|v| s.ins.iter().map(move |feed| (v, *feed)));
            let adds = matches!(s.several, Several::Adds | Several::Plays);
            let mut ins: Vec<Wire> = ins.map(|(v, feed)| wire(feed, (v, of), adds)).collect();
            let mut last = None;
            if let Several::Last(gate) = s.several {
                let gates = ins.iter_mut().skip(gate).step_by(s.ins.len());
                let gates = gates.filter_map(|wire| {
                    match std::mem::replace(wire, Wire::Press(presses as u32)) {
                        Wire::Press(at) => Some(at as usize),
                        _ => None,
                    }
                });
                last = Some(Last {
                    gates: gates.collect(),
                    hears: presses,
                    voice: 0,
                    is_down: false,
                });
                presses += 1;
            }
            steps.push(Placed {
                port: s.port,
                runs: s.runs.voices(voices[i]),
                voices: voices[i],
                each: s.ins.len(),
                ins,
                base: bases[i],
                late: s.late,
                last,
            });
        }
        let lists = plan.lists.iter();
        Ok(Self {
            wires: vec![0.0; blocks * STRIDE],
            list_ports: lists.clone().map(|(to, _)| *to).collect(),
            lists: lists.map(|(_, l)| List::new(l.clone())).collect(),
            presses: vec![None; presses],
            intos: vec![0; presses],
            struck: vec![0; presses],
            strikes: 0,
            press_ports: plan.presses.clone(),
            givens: plan.givens.iter().copied().map(Given::new).collect(),
            numbers,
            items,
            pressed,
            steps,
            groups,
            outs,
            last: 0,
        })
    }

    /// How many sounds each output gives.
    pub fn voices(&self) -> impl Iterator<Item = (PortRef, usize)> {
        self.steps.iter().map(|s| (s.port, s.voices))
    }

    /// Whether it makes any sound at all.
    pub fn is_silent(&self) -> bool {
        self.outs.is_empty()
    }

    /// Take over what `old` remembers, each node and each number its own, so the same patch goes on
    /// as it was. Its numbers go on from where they are to where this one's are, over `over`.
    pub(super) fn adopt(&mut self, old: &Program, over: usize) {
        let was = old.numbers.iter().filter(|n| n.told);
        let was: HashMap<_, _> = was.map(|n| ((n.to, n.item), n)).collect();
        for number in &mut self.numbers {
            if let Some(was) = was.get(&(number.to, number.item)) {
                let target = std::mem::replace(&mut number.target, was.now());
                if std::mem::replace(&mut number.told, true) {
                    number.aim(target, over);
                }
            }
        }
        for (list, to) in self.lists.iter_mut().zip(&self.list_ports) {
            if let Some(i) = old.list_ports.iter().position(|p| p == to) {
                let now = std::mem::replace(list, old.lists[i].clone()).now;
                if now != list.now {
                    list.aim(now, over);
                }
            }
        }
        for (at, to) in self.pressed.iter().zip(&self.press_ports) {
            if let Some(i) = old.press_ports.iter().position(|p| p == to) {
                for (new, was) in at.clone().zip(old.pressed[i].clone()) {
                    self.presses[new] = old.presses[was];
                    self.struck[new] = old.struck[was];
                }
            }
        }
        self.strikes = old.strikes;
        for given in &mut self.givens {
            if let Some(was) = old.givens.iter().find(|g| g.from == given.from) {
                given.clone_from(was);
            }
        }
        let was: HashMap<PortRef, &Placed> = old.steps.iter().map(|s| (s.port, s)).collect();
        for step in &mut self.steps {
            if let Some(was) = was.get(&step.port) {
                // One voice of many and the one that goes by the last note are the same note's.
                let (mut from, mut to) = (0, 0);
                match (&mut step.last, &was.last) {
                    (Some(last), Some(was)) => {
                        last.voice = was.voice.min(last.gates.len().saturating_sub(1));
                        last.is_down = was.is_down;
                    }
                    (Some(last), None) => {
                        last.follow(&self.struck, &mut self.presses);
                        self.presses[last.hears] = None;
                        from = last.voice;
                    }
                    (None, Some(was)) => to = was.voice,
                    (None, None) => {}
                }
                step.runs.adopt(was.runs.as_ref(), from, to);
                if step.late && was.late {
                    for v in 0..step.voices.min(was.voices) {
                        self.wires[step.read(v)] = old.wires[was.read(v) + old.last];
                    }
                }
            }
        }
        for out in &mut self.outs {
            let was = old.outs.iter().find(|o| o.out.node == out.out.node);
            out.muted = was.map_or(0, |o| o.muted);
        }
        self.last = 0;
    }

    pub(super) fn aim(&mut self, number: usize, target: f64, over: usize) {
        self.numbers[number].aim(target, over);
    }

    pub(super) fn aim_list(&mut self, list: usize, now: Vec<f64>, over: usize) {
        let items = self.items[list].clone();
        // One with fewer items than there are voices leaves the others where they are, until there is
        // a program with as many.
        for (number, now) in self.numbers[items].iter_mut().zip(&now) {
            number.aim(*now, over);
        }
        self.lists[list].aim(now, over);
    }

    pub(super) fn aim_item(&mut self, list: usize, item: usize, now: f64, over: usize) {
        if let Some(number) = self.items[list].clone().nth(item) {
            self.numbers[number].aim(now, over);
        }
    }

    /// Where an item of an action is, or every one. An action with one voice hears any.
    fn item(&self, press: usize, item: Option<u8>) -> Range<usize> {
        let all = self.pressed[press].clone();
        match item {
            Some(item) if all.len() > 1 => {
                let at = (all.start + usize::from(item)).min(all.end);
                at..(at + 1).min(all.end)
            }
            _ => all,
        }
    }

    /// Whether something happens on an action at the next sample already.
    pub(super) fn is_pressed(&self, press: usize, item: Option<u8>) -> bool {
        self.presses[self.item(press, item)]
            .iter()
            .any(Option::is_some)
    }

    /// What is pressed at the next sample began so many samples ago.
    pub(super) fn begun(&mut self, press: usize, item: Option<u8>, ago: i64) {
        let at = self.item(press, item);
        self.intos[at].fill(ago);
    }

    /// Something happens on an action at the next sample.
    pub(super) fn press(&mut self, press: usize, item: Option<u8>, edge: Edge) {
        let at = self.item(press, item);
        self.presses[at.clone()].fill(Some(edge));
        self.strikes += 1;
        let struck = if edge == Edge::Down { self.strikes } else { 0 };
        self.struck[at].fill(struck);
    }

    /// What this sound from outside is.
    pub(super) fn given(&self, given: usize) -> Outside {
        self.givens[given].from
    }

    /// The next stretch of this sound from outside, where that is in it.
    pub(super) fn take(&mut self, from: Outside, sound: &[f32]) {
        let given = self.givens.iter_mut().find(|g| g.from == from);
        if let Some(given) = given {
            given.take(sound);
        }
    }

    /// The next `n` samples, at most [`BLOCK`], from the show's sample `at`. The nodes that gave no sound a sound can be are put
    /// in `broke`.
    pub(super) fn run(&mut self, (at, n): (i64, usize), broke: &mut Vec<NodeId>) {
        let Self {
            wires,
            numbers,
            lists,
            presses,
            intos,
            struck,
            givens,
            steps,
            groups,
            outs,
            last,
            ..
        } = self;
        for step in steps.iter().filter(|s| s.late) {
            for v in 0..step.voices {
                wires[step.read(v)] = wires[step.read(v) + *last];
            }
        }
        *last = n;
        for (i, number) in numbers.iter_mut().enumerate() {
            number.fill(&mut wires[i * STRIDE..][..n]);
        }
        for (i, given) in givens.iter_mut().enumerate() {
            given.fill(&mut wires[(numbers.len() + i) * STRIDE..][..n]);
        }
        for step in steps.iter_mut() {
            if let Some(last) = &mut step.last {
                last.follow(struck, presses);
                intos[last.hears] = last.gates.get(last.voice).map_or(0, |gate| intos[*gate]);
            }
        }
        let run = |step: &mut Placed, wires: &mut [f64], from: usize, to: usize| {
            // One voice is what most have, and a loop comes by here at every sample.
            if step.voices == 1 {
                let reads = step.last.as_ref().map_or(0, |last| last.voice);
                let block = Block {
                    wires,
                    ins: &step.ins[reads * step.each..][..step.each],
                    lists,
                    presses,
                    intos,
                    out: step.out(0),
                    at,
                };
                return step.runs.run(block, 0, from, to);
            }
            let mut broke = false;
            for voice in 0..step.voices {
                let block = Block {
                    wires,
                    ins: &step.ins[voice * step.each..][..step.each],
                    lists,
                    presses,
                    intos,
                    out: step.out(voice),
                    at,
                };
                broke |= step.runs.run(block, voice, from, to);
            }
            broke
        };
        for group in groups.iter() {
            match group {
                Group::One(i) => {
                    if run(&mut steps[*i], wires, 0, n) {
                        broke.push(steps[*i].port.node);
                    }
                }
                Group::Loop(round) => {
                    for k in 0..n {
                        let mut bad = None;
                        for i in round {
                            if run(&mut steps[*i], wires, k, k + 1) {
                                bad = Some(steps[*i].port.node);
                            }
                        }
                        // What went wrong would go round again from everything it went through.
                        if let Some(node) = bad {
                            broke.push(node);
                            for i in round {
                                steps[*i].runs.reset();
                                for v in 0..steps[*i].voices {
                                    wires[steps[*i].out(v) + k] = 0.0;
                                }
                            }
                        }
                    }
                }
            }
        }
        for out in outs.iter_mut() {
            out.gather(wires, n, broke);
        }
        for list in lists.iter_mut() {
            list.left = list.left.saturating_sub(n);
        }
        presses.fill(None);
        intos.fill(0);
    }

    /// What its nodes have to say that is no sound.
    pub(super) fn tells(&self) -> impl Iterator<Item = (NodeId, Told)> {
        let steps = self.steps.iter();
        steps.filter_map(|s| Some((s.port.node, s.runs.tells()?)))
    }

    /// What each out gave over the last block, by its node, and whether the speakers get it.
    pub(super) fn outs(&self) -> impl Iterator<Item = (NodeId, bool, &[Stereo])> {
        let outs = self.outs.iter();
        outs.map(|o| (o.out.node, o.out.speaks, &o.sound[..self.last]))
    }
}

impl Program {
    /// What each timeline gets of the last block.
    pub(super) fn on(&self) -> impl Iterator<Item = (NodeId, &[Stereo])> {
        let on = self.outs.iter().flat_map(|out| &out.on);
        on.map(|(id, _, sound)| (*id, &sound[..self.last]))
    }
}

impl Placement {
    fn gather(&mut self, wires: &[f64], n: usize, broke: &mut Vec<NodeId>) {
        let at = |wire: Wire, k: usize| match wire {
            Wire::Number(at) => Some(wires[at as usize + k]),
            Wire::Voices(at, many) => Some(added(wires, at as usize + k, many)),
            _ => None,
        };
        let [left, right, level] = self.wires;
        for (k, sound) in self.sound[..n].iter_mut().enumerate() {
            let level = at(level, k).unwrap_or(1.0);
            let l = at(left, k).unwrap_or(0.0) * level;
            let r = at(right, k).map_or(l, |r| r * level);
            if (self.out.speaks || !self.on.is_empty()) && l.abs().max(r.abs()) > LOUD {
                if self.muted == 0 {
                    broke.push(self.out.node);
                }
                self.muted = QUIET;
            }
            // Back in over the last of the silence rather than at once.
            let gain = if self.muted == 0 {
                1.0
            } else {
                self.muted -= 1;
                (1.0 - self.muted as f64 / super::FADE as f64).max(0.0)
            };
            *sound = [(l * gain) as f32, (r * gain) as f32];
        }
        for (_, loud, on) in &mut self.on {
            for (k, (to, s)) in on[..n].iter_mut().zip(&self.sound).enumerate() {
                let loud = at(*loud, k).unwrap_or(0.0) as f32;
                *to = [s[0] * loud, s[1] * loud];
            }
        }
    }
}

/// How many come in the widest of these, and none where one is an empty list.
fn widest(
    ins: &[Feed],
    places: &HashMap<PortRef, usize>,
    voices: &[usize],
    widths: &Widths,
) -> usize {
    let mut most = 1;
    for feed in ins {
        most = most.max(match feed {
            Feed::Items(i) if widths.lists[*i] == 0 => return 0,
            Feed::Items(i) => widths.lists[*i],
            Feed::Press(i) => widths.presses[*i],
            Feed::Sound(port) => places.get(port).map_or(1, |i| voices[*i]),
            _ => 1,
        });
    }
    most
}

/// How many voices each step has: as many as the widest thing that comes to it. One that makes one
/// sound of them has one, and one with an empty list for its voices has none, which is silence. Steps that a
/// cable goes round are worked out again until none of them moves, so a loop is as wide as its
/// widest.
fn voices(
    plan: &Plan,
    places: &HashMap<PortRef, usize>,
    groups: &[Group],
    widths: &Widths,
) -> Vec<usize> {
    let mut voices = vec![1; plan.steps.len()];
    let of = |i: usize, voices: &[usize]| {
        let step = &plan.steps[i];
        match step.several {
            Several::Each => widest(&step.ins, places, voices, widths),
            Several::Adds | Several::Plays => 1,
            Several::Last(_) => widest(&step.ins, places, voices, widths).min(1),
        }
    };
    for group in groups {
        match group {
            Group::One(i) => voices[*i] = of(*i, &voices),
            Group::Loop(round) => loop {
                let mut moved = false;
                for i in round {
                    let now = of(*i, &voices);
                    moved |= std::mem::replace(&mut voices[*i], now) != now;
                }
                if !moved {
                    break;
                }
            },
        }
    }
    voices
}

/// The steps in an order where each comes after what it reads, with those a cable goes round
/// together (Tarjan).
fn order(steps: &[Step], places: &HashMap<PortRef, usize>) -> Result<Vec<Group>, Endless> {
    let reads: Vec<Vec<usize>> = steps
        .iter()
        .map(|s| {
            let sounds = s.ins.iter().filter_map(|f| match f {
                Feed::Sound(port) => places.get(port).copied(),
                _ => None,
            });
            sounds.collect()
        })
        .collect();
    let rounds = rounds(&reads);
    let mut groups = Vec::with_capacity(rounds.len());
    for round in rounds {
        let alone = round.len() == 1 && !reads[round[0]].contains(&round[0]);
        if alone {
            groups.push(Group::One(round[0]));
            continue;
        }
        // Inside, only what is read at the same sample has to come first.
        let within: Vec<Vec<usize>> = round
            .iter()
            .map(|i| {
                let now = reads[*i].iter().filter(|r| !steps[**r].late);
                now.filter_map(|r| round.iter().position(|j| j == r))
                    .collect()
            })
            .collect();
        let inner = self::rounds(&within);
        if inner.len() < round.len() || within.iter().enumerate().any(|(i, r)| r.contains(&i)) {
            return Err(Endless(round.iter().map(|i| steps[*i].port).collect()));
        }
        groups.push(Group::Loop(
            inner.into_iter().map(|one| round[one[0]]).collect(),
        ));
    }
    Ok(groups)
}

/// The strongly connected parts of a graph where `reads[i]` is what `i` reads, each after those it
/// reads from. No recursion, since a patch may be a long chain.
fn rounds(reads: &[Vec<usize>]) -> Vec<Vec<usize>> {
    const NEW: usize = usize::MAX;
    let n = reads.len();
    let (mut index, mut low, mut on) = (vec![NEW; n], vec![0; n], vec![false; n]);
    let (mut stack, mut found, mut next) = (Vec::new(), Vec::new(), 0);
    for root in 0..n {
        if index[root] != NEW {
            continue;
        }
        let mut path = vec![(root, 0)];
        while let Some((i, at)) = path.pop() {
            if at == 0 {
                (index[i], low[i]) = (next, next);
                next += 1;
                stack.push(i);
                on[i] = true;
            } else {
                let r = reads[i][at - 1];
                low[i] = low[i].min(low[r]);
            }
            let mut at = at;
            let mut deeper = false;
            while let Some(&r) = reads[i].get(at) {
                at += 1;
                if index[r] == NEW {
                    path.push((i, at));
                    path.push((r, 0));
                    deeper = true;
                    break;
                } else if on[r] {
                    low[i] = low[i].min(index[r]);
                }
            }
            if deeper {
                continue;
            }
            if low[i] == index[i] {
                let from = stack.iter().rposition(|j| *j == i).expect("pushed above");
                let round = stack.split_off(from);
                for j in &round {
                    on[*j] = false;
                }
                found.push(round);
            }
        }
    }
    found
}

const _: () = assert!(HOLDS > LOUD);
