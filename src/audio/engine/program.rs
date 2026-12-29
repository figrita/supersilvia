// SPDX-License-Identifier: AGPL-3.0-or-later

//! A patch as the steps that make its sound: [`Plan`], what the graph says, and [`Program`], the
//! same put in order and ready to run.

use super::given::{Given, Outside};
use super::unit::{Block, Runs, Told, Wire};
use super::{BLOCK, HOLDS, LOUD, List, QUIET, Stereo};
use crate::graph::{NodeId, PortRef};
use crate::nodes::action::Edge;
use std::collections::HashMap;

/// What feeds one input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    /// The sound of another step, by the output it is.
    Sound(PortRef),
    /// A number, a list or an action from outside, as [`Plan`] gave it out.
    Number(usize),
    List(usize),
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

struct Step {
    port: PortRef,
    runs: Box<dyn Runs>,
    ins: Vec<Feed>,
    late: bool,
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
    pub fn step(&mut self, port: PortRef, runs: Box<dyn Runs>, ins: Vec<Feed>, late: bool) {
        self.steps.push(Step {
            port,
            runs,
            ins,
            late,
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
    /// Where it gets to, and how much it goes in a sample.
    target: f64,
    slope: f64,
    /// How many samples are left of the line.
    left: usize,
    /// The whole block holds the target already.
    settled: bool,
}

impl Number {
    fn now(&self) -> f64 {
        self.target - self.slope * self.left as f64
    }

    fn aim(&mut self, target: f64, over: usize) {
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
    ins: Vec<Wire>,
    /// The first of its block among the wires, as those that read it see it.
    base: usize,
    late: bool,
}

impl Placed {
    /// The first of its block as it writes it.
    fn out(&self) -> usize {
        self.base + usize::from(self.late)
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
    /// Every number, every sound from outside and every step's, one block each and a sample more: a step read late
    /// writes a sample further on than it is read.
    wires: Vec<f64>,
    numbers: Vec<Number>,
    lists: Vec<List>,
    list_ports: Vec<PortRef>,
    presses: Vec<Option<Edge>>,
    /// How many samples ago what is pressed began.
    intos: Vec<i64>,
    press_ports: Vec<PortRef>,
    givens: Vec<Given>,
    steps: Vec<Placed>,
    groups: Vec<Group>,
    outs: Vec<Placement>,
    /// How long the last block was.
    last: usize,
}

const STRIDE: usize = BLOCK + 1;

/// A cable goes round with nothing in it that is read late: these outputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endless(pub Vec<PortRef>);

impl Program {
    /// Nothing at all, which is silence.
    pub fn nothing() -> Self {
        Self::new(Plan::default()).expect("no steps, so no loop")
    }

    pub fn new(plan: Plan) -> Result<Self, Endless> {
        // Where the wires of the sounds from outside begin, and of the steps after them.
        let given = plan.numbers.len();
        let made = given + plan.givens.len();
        let places: HashMap<PortRef, usize> = plan
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| (s.port, i))
            .collect();
        let groups = order(&plan.steps, &places)?;
        let wire = |feed: Feed| match feed {
            Feed::Sound(port) => places
                .get(&port)
                .map_or(Wire::None, |i| Wire::Number(((made + i) * STRIDE) as u32)),
            Feed::Given(i) => Wire::Number(((given + i) * STRIDE) as u32),
            Feed::Number(i) => Wire::Number((i * STRIDE) as u32),
            Feed::List(i) => Wire::List(i as u32),
            Feed::Press(i) => Wire::Press(i as u32),
            Feed::Nothing => Wire::None,
        };
        let outs = plan.outs.iter().map(|out| Placement {
            on: (out.on.iter())
                .map(|(id, loud)| (*id, wire(*loud), vec![[0.0; 2]; BLOCK]))
                .collect(),
            out: out.clone(),
            wires: [out.left, out.right, out.level].map(wire),
            muted: 0,
            sound: vec![[0.0; 2]; BLOCK],
        });
        let outs = outs.collect();
        let steps = plan.steps.into_iter().enumerate().map(|(i, s)| Placed {
            port: s.port,
            runs: s.runs,
            ins: s.ins.into_iter().map(wire).collect(),
            base: (made + i) * STRIDE,
            late: s.late,
        });
        let steps: Vec<Placed> = steps.collect();
        Ok(Self {
            wires: vec![0.0; (made + steps.len()) * STRIDE],
            numbers: plan
                .numbers
                .into_iter()
                .map(|(to, target)| Number {
                    to,
                    target,
                    slope: 0.0,
                    left: 0,
                    settled: false,
                })
                .collect(),
            list_ports: plan.lists.iter().map(|(to, _)| *to).collect(),
            lists: plan.lists.into_iter().map(|(_, l)| List::new(l)).collect(),
            presses: vec![None; plan.presses.len()],
            intos: vec![0; plan.presses.len()],
            press_ports: plan.presses,
            givens: plan.givens.into_iter().map(Given::new).collect(),
            steps,
            groups,
            outs,
            last: 0,
        })
    }

    /// Whether it makes any sound at all.
    pub fn is_silent(&self) -> bool {
        self.outs.is_empty()
    }

    /// Take over what `old` remembers, each node and each number its own, so the same patch goes on
    /// as it was. Its numbers go on from where they are to where this one's are, over `over`.
    pub(super) fn adopt(&mut self, old: &Program, over: usize) {
        let was: HashMap<PortRef, &Number> = old.numbers.iter().map(|n| (n.to, n)).collect();
        for number in &mut self.numbers {
            if let Some(was) = was.get(&number.to) {
                let target = std::mem::replace(&mut number.target, was.now());
                number.aim(target, over);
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
        for (press, to) in self.presses.iter_mut().zip(&self.press_ports) {
            let i = old.press_ports.iter().position(|p| p == to);
            *press = i.and_then(|i| old.presses[i]);
        }
        for given in &mut self.givens {
            if let Some(was) = old.givens.iter().find(|g| g.from == given.from) {
                given.clone_from(was);
            }
        }
        let was: HashMap<PortRef, &Placed> = old.steps.iter().map(|s| (s.port, s)).collect();
        for step in &mut self.steps {
            if let Some(was) = was.get(&step.port) {
                step.runs.adopt(was.runs.as_ref());
                if step.late && was.late {
                    self.wires[step.base] = old.wires[was.base + old.last];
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
        self.lists[list].aim(now, over);
    }

    /// Whether something happens on an action at the next sample already.
    pub(super) fn is_pressed(&self, press: usize) -> bool {
        self.presses[press].is_some()
    }

    /// What is pressed at the next sample began so many samples ago.
    pub(super) fn begun(&mut self, press: usize, ago: i64) {
        self.intos[press] = ago;
    }

    /// Something happens on an action at the next sample.
    pub(super) fn press(&mut self, press: usize, edge: Edge) {
        self.presses[press] = Some(edge);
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
            givens,
            steps,
            groups,
            outs,
            last,
            ..
        } = self;
        for step in steps.iter().filter(|s| s.late) {
            wires[step.base] = wires[step.base + *last];
        }
        *last = n;
        for (i, number) in numbers.iter_mut().enumerate() {
            number.fill(&mut wires[i * STRIDE..][..n]);
        }
        for (i, given) in givens.iter_mut().enumerate() {
            given.fill(&mut wires[(numbers.len() + i) * STRIDE..][..n]);
        }
        let run = |step: &mut Placed, wires: &mut [f64], from: usize, to: usize| {
            let block = Block {
                wires,
                ins: &step.ins,
                lists,
                presses,
                intos,
                out: step.out(),
                at,
            };
            step.runs.run(block, from, to)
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
                                wires[steps[*i].out() + k] = 0.0;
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
