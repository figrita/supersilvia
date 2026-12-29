// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a formula compiles to: straight steps over numbered values, run on the CPU in `f64`
//! ([`Program::eval`]) and written out as WGSL in `f32` ([`Program::wgsl`]).
//!
//! **Both sides walk the same steps**, so there is one meaning and two spellings of it: a rule
//! about a zero divisor or a negative root is a step here and never a rule of one side. Colors
//! are gone by this point — four numbers each, worked out by [`super::parse`] — so the CPU side
//! is numbers alone and never needs a picture.
//!
//! **No step gives an infinity or a NaN.** Everything that comes in is held to ±10⁹, a step
//! with no answer gives 0, and the parser keeps how large each value can get, putting a
//! [`Op::Limit`] in wherever a product could pass an `f32`'s range.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};

use super::Dialect;

/// A step's value, by number.
pub type Reg = u32;

/// How many outputs a formula has: the result, `out2`, `out3` and `out4`.
pub const OUTS: usize = 4;

/// How a picture reads past its own edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edge {
    /// As every texture here does: reflected back in.
    Mirror,
    /// Tiled.
    Wrap,
    /// Its last texel, on and on.
    Clamp,
}

/// What a picture gives at a place between its pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Grain {
    /// Its neighbors blended, as every texture is read.
    Smooth,
    /// The one pixel the place is in. A picture with no pixels of its own is read at the place.
    Pixel,
}

/// One number in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum One {
    Neg,
    Abs,
    Sign,
    Floor,
    Ceil,
    /// Toward zero.
    Whole,
    Fract,
    Sin,
    Cos,
    /// Held to ±10⁹, which it passes only beside a pole.
    Tan,
    /// The argument held to −1 to 1.
    Asin,
    Acos,
    Atan,
    /// The argument held under 41, so the answer to 10¹⁸.
    Exp,
    /// 0 at and below 10⁻³⁰.
    Ln,
    /// 0 for a negative.
    Sqrt,
    /// 1 for 0, 0 for anything else.
    Not,
}

/// Two numbers in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Two {
    Add,
    Sub,
    Mul,
    /// 0 for a divisor nearer zero than 10⁻⁹, as the Divide node.
    Div,
    /// The remainder on the divisor's side, 0 for a divisor nearer zero than 10⁻⁵, as the
    /// Modulo node.
    Mod,
    Min,
    Max,
    /// 0 where there is no answer: a negative to a fraction, zero to a negative. Held to ±10¹⁸.
    Pow,
    Atan2,
    Less,
    LessEq,
    /// Within 10⁻⁵, since the two sides round apart.
    Equal,
    And,
    Or,
}

/// How a loop puts its turns together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fold {
    Add,
    Times,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Op {
    /// A number typed in the formula, by its place among them: a uniform in a shader, so
    /// changing one changes no code.
    Constant(u32),
    /// A number the code itself depends on, as an `f64`'s bits: pi, a loop's length.
    Literal(u64),
    /// One of the node's number inputs, held to ±10⁹.
    Input(u8),
    /// The pixel's own place, held to ±10⁹.
    X,
    Y,
    /// Which item of the list cabled in, and how many: 0 and 1 where there is none.
    Item,
    Items,
    /// What the item before kept in this place, or the start, a value, for the first item and
    /// where there is no list.
    Before(u8, Reg),
    /// The turn a loop is on, 0 for the first, by how deep the loop is.
    Turn(u8),
    One(One, Reg),
    Two(Two, Reg, Reg),
    /// The second where the first is not 0, the third where it is.
    If(Reg, Reg, Reg),
    /// Held to ± ten to this.
    Limit(Reg, i8),
    /// `smoothstep` of `x` between two edges, either way round; a hard step where they meet.
    Smooth(Reg, Reg, Reg),
    /// The Perlin node's noise at a place, 0 to 1.
    Noise(Reg, Reg, Reg),
    /// A number 0 to 1 that belongs to a pair of whole numbers.
    Random(Reg, Reg),
    /// A picture at a place: its color in four channels, premultiplied, each its own step.
    Read(u8, Reg, Reg, Edge, Grain),
    /// How wide one pixel of a picture is.
    PixelSize(u8),
    Channel(Reg, u8),
    /// `most` turns, or `count` of them where it is fewer. Its folds are the values from the
    /// step's own on, one each.
    Loop {
        depth: u8,
        most: u32,
        /// `None` where every turn is taken.
        count: Option<Reg>,
        body: Vec<Step>,
        folds: Vec<(Fold, Reg)>,
    },
}

/// One value worked out.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Step {
    pub to: Reg,
    pub op: Op,
}

/// One output's own steps, with nothing it does not need: one number, or a color's four
/// premultiplied channels.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Routine {
    pub steps: Vec<Step>,
    pub result: Vec<Reg>,
    /// What each item of a list keeps for the next, by place: [`Op::Before`] reads it.
    pub keeps: Vec<(u8, Reg)>,
}

/// A formula that works.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub(super) source: String,
    pub(super) constants: Vec<f64>,
    pub(super) outs: [Option<Routine>; OUTS],
    pub(super) reads_point: bool,
    pub(super) code: u64,
}

/// FNV-1a: a hash that is the same in every build, since it is part of a uniform's name.
struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// What a shader gives the steps that reach outside the formula.
pub trait Shader {
    /// The expression for a number typed in the formula.
    fn constant(&mut self, index: usize) -> String;
    /// The expression for a number input at the pixel.
    fn input(&mut self, index: usize) -> String;
    /// The expression for a picture's `vec4f` at the place `x`, `y`, two values' names.
    fn picture(&mut self, index: usize, x: &str, y: &str, edge: Edge, grain: Grain) -> String;
    /// The expression for how wide one pixel of a picture is.
    fn pixel_size(&mut self, index: usize) -> String;
}

impl Program {
    /// The formula with nothing in it: 0 everywhere.
    pub fn nothing(source: String) -> Self {
        Self::new(source, Vec::new(), [None, None, None, None])
    }

    pub(super) fn new(source: String, constants: Vec<f64>, outs: [Option<Routine>; OUTS]) -> Self {
        let mut hasher = Fnv(0xcbf2_9ce4_8422_2325);
        outs.hash(&mut hasher);
        let reads_point = outs
            .iter()
            .flatten()
            .any(|r| any(&r.steps, &|op| matches!(op, Op::X | Op::Y | Op::Read(..))));
        Self {
            source,
            constants,
            outs,
            reads_point,
            code: hasher.finish(),
        }
    }

    /// The text it was made from.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Whether it asks where the pixel is, and so is a field whatever is cabled in.
    pub fn reads_point(&self) -> bool {
        self.reads_point
    }

    /// Its code's print: equal for two formulas that differ only in their numbers, which are
    /// one shader.
    pub fn code(&self) -> u64 {
        self.code
    }

    /// The numbers typed in it, in order.
    pub fn constants(&self) -> &[f64] {
        &self.constants
    }

    /// Whether it calls [`NOISE_UTILS`].
    pub fn makes_noise(&self) -> bool {
        self.outs
            .iter()
            .flatten()
            .any(|r| any(&r.steps, &|op| matches!(op, Op::Noise(..) | Op::Random(..))))
    }

    /// How many steps output `out` takes, each loop's body once.
    pub fn steps(&self, out: usize) -> usize {
        fn count(steps: &[Step]) -> usize {
            steps
                .iter()
                .map(|s| match &s.op {
                    Op::Loop { body, .. } => 1 + count(body),
                    _ => 1,
                })
                .sum()
        }
        self.outs[out].as_ref().map_or(0, |r| count(&r.steps))
    }

    /// Output `out` for one frame, or one item of a list: `input` reads a number input. 0 for
    /// an output the formula does not name, and for one that asks where the pixel is, which
    /// has no one answer.
    ///
    /// `scratch` holds what the item before kept, written over with what this one keeps. Items
    /// are run in order, from 0, which starts afresh whatever it holds, so an item's value
    /// depends on the inputs alone. Nothing is allocated once the scratch has been through a run.
    pub fn eval(
        &self,
        out: usize,
        input: &dyn Fn(usize) -> f64,
        (item, items): (usize, usize),
        scratch: &mut Scratch,
    ) -> f64 {
        self.run(out, input, (item, items), item == 0, scratch)
    }

    /// Output `out` for the next sample of a sound: what an item is to the one before it, a sample
    /// is to the last, so `before` is the last sample. `first` starts afresh.
    pub fn eval_sample(
        &self,
        out: usize,
        input: &dyn Fn(usize) -> f64,
        first: bool,
        scratch: &mut Scratch,
    ) -> f64 {
        self.run(out, input, (0, 1), first, scratch)
    }

    fn run(
        &self,
        out: usize,
        input: &dyn Fn(usize) -> f64,
        (item, items): (usize, usize),
        first: bool,
        scratch: &mut Scratch,
    ) -> f64 {
        let Some(routine) = self.outs[out].as_ref().filter(|_| !self.reads_point) else {
            return 0.0;
        };
        let mut run = Run {
            values: &mut scratch.values,
            sums: &mut scratch.sums,
            constants: &self.constants,
            input,
            item: item as f64,
            items: items as f64,
            turns: [0.0; super::MAX_LOOPS],
            before: if first { &[] } else { &scratch.carried },
        };
        run.steps(&routine.steps);
        let result = run.at(routine.result[0]);
        scratch.carried = [0.0; CARRIED];
        for (k, r) in &routine.keeps {
            let kept = scratch.values.get(*r as usize);
            scratch.carried[usize::from(*k)] = kept.copied().unwrap_or(0.0);
        }
        result
    }

    /// The body of output `out`'s function, in WGSL, over `uv`; `return 0.0;` or a clear color's
    /// for an output the formula does not name. It calls the helpers in [`UTILS`].
    pub fn wgsl(&self, out: usize, dialect: Dialect, shader: &mut dyn Shader) -> String {
        let Some(routine) = &self.outs[out] else {
            return match dialect {
                Dialect::Number => "    return 0.0;".to_string(),
                Dialect::Color => "    return vec4f(0.0);".to_string(),
            };
        };
        let mut body = String::new();
        write_steps(&routine.steps, 1, shader, &mut body);
        match routine.result.as_slice() {
            [r, g, b, a] => {
                let _ = write!(body, "    return vec4f(v{r}, v{g}, v{b}, v{a});");
            }
            one => {
                let _ = write!(body, "    return v{};", one[0]);
            }
        }
        body
    }
}

/// Whether any step, inside loops too, is one `is` says.
fn any(steps: &[Step], is: &dyn Fn(&Op) -> bool) -> bool {
    steps.iter().any(|s| {
        is(&s.op)
            || match &s.op {
                Op::Loop { body, .. } => any(body, is),
                _ => false,
            }
    })
}

/// `steps` with only what `result` needs, the order kept, and of `keeps` only the places those
/// steps read.
pub(super) fn prune(steps: &[Step], result: Vec<Reg>, keeps: &[(u8, Reg)]) -> Routine {
    let mut kept: Vec<(u8, Reg)> = Vec::new();
    loop {
        let mut wanted: HashSet<Reg> = result
            .iter()
            .chain(kept.iter().map(|(_, r)| r))
            .copied()
            .collect();
        let needed = needed(steps, &mut wanted);
        let read: Vec<(u8, Reg)> = keeps
            .iter()
            .filter(|(k, _)| any(&needed, &|op| matches!(op, Op::Before(at, _) if at == k)))
            .copied()
            .collect();
        // What one item keeps can itself read another place, so until nothing is added.
        if read == kept {
            return Routine {
                steps: needed,
                result,
                keeps: kept,
            };
        }
        kept = read;
    }
}

fn needed(steps: &[Step], wanted: &mut HashSet<Reg>) -> Vec<Step> {
    let mut kept = Vec::new();
    for step in steps.iter().rev() {
        let wants = match &step.op {
            Op::Loop { folds, .. } => {
                (0..folds.len() as Reg).any(|k| wanted.contains(&(step.to + k)))
            }
            _ => wanted.contains(&step.to),
        };
        if !wants {
            continue;
        }
        let mut step = step.clone();
        match &mut step.op {
            Op::Constant(_)
            | Op::Literal(_)
            | Op::Input(_)
            | Op::X
            | Op::Y
            | Op::Item
            | Op::Items
            | Op::PixelSize(_)
            | Op::Turn(_) => {}
            Op::One(_, a) | Op::Limit(a, _) | Op::Channel(a, _) | Op::Before(_, a) => {
                wanted.insert(*a);
            }
            Op::Two(_, a, b) | Op::Random(a, b) | Op::Read(_, a, b, ..) => {
                wanted.extend([*a, *b]);
            }
            Op::If(a, b, c) | Op::Smooth(a, b, c) | Op::Noise(a, b, c) => {
                wanted.extend([*a, *b, *c]);
            }
            Op::Loop {
                count, body, folds, ..
            } => {
                wanted.extend(count.iter().copied());
                wanted.extend(folds.iter().map(|(_, r)| *r));
                *body = needed(body, wanted);
            }
        }
        kept.push(step);
    }
    kept.reverse();
    kept
}

// ------------------------------------------------------------------------------ on the CPU

/// Nearer zero than this is no.
const NEAR: f64 = 1e-5;

const CARRIED: usize = super::MAX_CARRIED as usize;

/// Where a run works, kept from one to the next.
#[derive(Debug, Clone, Default)]
pub struct Scratch {
    values: Vec<f64>,
    /// What each loop has put together so far, an inner one's after the one it is in.
    sums: Vec<f64>,
    /// What the item, or the sample, before kept.
    pub carried: [f64; CARRIED],
}

struct Run<'a> {
    values: &'a mut Vec<f64>,
    sums: &'a mut Vec<f64>,
    constants: &'a [f64],
    input: &'a dyn Fn(usize) -> f64,
    item: f64,
    items: f64,
    turns: [f64; super::MAX_LOOPS],
    before: &'a [f64],
}

impl Run<'_> {
    fn at(&self, r: Reg) -> f64 {
        self.values.get(r as usize).copied().unwrap_or(0.0)
    }

    fn set(&mut self, r: Reg, v: f64) {
        let r = r as usize;
        if self.values.len() <= r {
            self.values.resize(r + 1, 0.0);
        }
        self.values[r] = v;
    }

    fn steps(&mut self, steps: &[Step]) {
        for step in steps {
            let v = match &step.op {
                Op::Constant(i) => self.constants.get(*i as usize).copied().unwrap_or(0.0),
                Op::Literal(bits) => f64::from_bits(*bits),
                Op::Input(i) => {
                    let v = (self.input)(usize::from(*i));
                    if v.is_nan() { 0.0 } else { hold(v, 9) }
                }
                Op::Item => self.item,
                Op::Items => self.items,
                Op::Turn(depth) => self.turns[usize::from(*depth)],
                Op::Before(k, start) => match self.before.get(usize::from(*k)) {
                    Some(v) => *v,
                    None => self.at(*start),
                },
                Op::One(f, a) => one(*f, self.at(*a)),
                Op::Two(f, a, b) => two(*f, self.at(*a), self.at(*b)),
                Op::If(c, a, b) => {
                    if self.at(*c).abs() > NEAR {
                        self.at(*a)
                    } else {
                        self.at(*b)
                    }
                }
                Op::Limit(a, to) => hold(self.at(*a), *to),
                Op::Smooth(a, b, x) => smooth(self.at(*a), self.at(*b), self.at(*x)),
                Op::Noise(x, y, z) => super::noise::noise(self.at(*x), self.at(*y), self.at(*z)),
                Op::Random(a, b) => super::noise::random(self.at(*a), self.at(*b)),
                // Only where a picture or a place is read, which has no one answer: `eval`
                // stops before it gets here.
                Op::X | Op::Y | Op::Read(..) | Op::Channel(..) | Op::PixelSize(_) => 0.0,
                Op::Loop {
                    depth,
                    most,
                    count,
                    body,
                    folds,
                } => {
                    let count = count.map_or(f64::from(*most), |r| self.at(r));
                    let own = self.sums.len();
                    let start = folds.iter().map(|(f, _)| truth(*f == Fold::Times));
                    self.sums.extend(start);
                    for turn in 0..*most {
                        if f64::from(turn) >= count {
                            break;
                        }
                        self.turns[usize::from(*depth)] = f64::from(turn);
                        self.steps(body);
                        for (k, (fold, r)) in folds.iter().enumerate() {
                            let v = self.at(*r);
                            let sum = &mut self.sums[own + k];
                            *sum = match fold {
                                Fold::Add => *sum + v,
                                Fold::Times => hold(*sum * v, 18),
                            };
                        }
                    }
                    for k in 0..folds.len() {
                        self.set(step.to + k as Reg, self.sums[own + k]);
                    }
                    self.sums.truncate(own);
                    continue;
                }
            };
            self.set(step.to, v);
        }
    }
}

/// `v` held to ± ten to `to`.
fn hold(v: f64, to: i8) -> f64 {
    let most = 10f64.powi(i32::from(to));
    v.clamp(-most, most)
}

fn truth(yes: bool) -> f64 {
    if yes { 1.0 } else { 0.0 }
}

fn one(f: One, a: f64) -> f64 {
    match f {
        One::Neg => -a,
        One::Abs => a.abs(),
        One::Sign => truth(a > 0.0) - truth(a < 0.0),
        One::Floor => a.floor(),
        One::Ceil => a.ceil(),
        One::Whole => a.trunc(),
        One::Fract => a - a.floor(),
        One::Sin => a.sin(),
        One::Cos => a.cos(),
        One::Tan => hold(a.tan(), 9),
        One::Asin => a.clamp(-1.0, 1.0).asin(),
        One::Acos => a.clamp(-1.0, 1.0).acos(),
        One::Atan => a.atan(),
        One::Exp => a.min(41.0).exp(),
        One::Ln => {
            if a > 1e-30 {
                a.ln()
            } else {
                0.0
            }
        }
        One::Sqrt => a.max(0.0).sqrt(),
        One::Not => truth(a.abs() <= NEAR),
    }
}

fn two(f: Two, a: f64, b: f64) -> f64 {
    match f {
        Two::Add => a + b,
        Two::Sub => a - b,
        Two::Mul => a * b,
        Two::Div => {
            if b.abs() < 1e-9 {
                0.0
            } else {
                a / b
            }
        }
        Two::Mod => {
            if b.abs() < 1e-5 {
                0.0
            } else {
                a - b * (a / b).floor()
            }
        }
        Two::Min => a.min(b),
        Two::Max => a.max(b),
        Two::Pow => pow(a, b),
        Two::Atan2 => {
            if a == 0.0 && b == 0.0 {
                0.0
            } else {
                a.atan2(b)
            }
        }
        Two::Less => truth(a < b),
        Two::LessEq => truth(a <= b),
        Two::Equal => truth((a - b).abs() < NEAR),
        Two::And => truth(a.abs() > NEAR && b.abs() > NEAR),
        Two::Or => truth(a.abs() > NEAR || b.abs() > NEAR),
    }
}

/// `b` to the `e`, a power within 10⁻⁴ of a whole one taken as whole for a negative base.
fn pow(b: f64, e: f64) -> f64 {
    if e.abs() < 1e-9 {
        return 1.0;
    }
    if b.abs() < 1e-30 {
        return 0.0;
    }
    let size = hold(b.abs().powf(e), 18);
    if b > 0.0 {
        return size;
    }
    let whole = (e + 0.5).floor();
    if (e - whole).abs() > 1e-4 {
        0.0
    } else if (whole * 0.5).fract() == 0.0 {
        size
    } else {
        -size
    }
}

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    if (b - a).abs() < 1e-5 {
        return truth(x >= a);
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ------------------------------------------------------------------------------ as WGSL

/// The steps with a rule of their own, in WGSL: the same rules as the functions above.
pub const UTILS: &str = "fn formulaDiv(a: f32, b: f32) -> f32 {
    let none = abs(b) < 1e-9;
    return select(a / select(b, 1.0, none), 0.0, none);
}
fn formulaMod(a: f32, b: f32) -> f32 {
    let none = abs(b) < 1e-5;
    let by = select(b, 1.0, none);
    return select(a - by * floor(a / by), 0.0, none);
}
fn formulaPow(b: f32, e: f32) -> f32 {
    if (abs(e) < 1e-9) { return 1.0; }
    if (abs(b) < 1e-30) { return 0.0; }
    let size = min(exp2(clamp(clamp(e, -1e9, 1e9) * log2(abs(b)), -120.0, 59.8)), 1e18);
    if (b > 0.0) { return size; }
    let whole = floor(e + 0.5);
    if (abs(e - whole) > 1e-4) { return 0.0; }
    let half = whole * 0.5;
    return select(-size, size, half == floor(half));
}
fn formulaTile(p: vec2f, wide: f32) -> vec2f {
    let size = vec2f(wide * 2.0, 2.0);
    let q = p + size * 0.5;
    return q - size * floor(q / size) - size * 0.5;
}
fn formulaAtan2(y: f32, x: f32) -> f32 {
    if (y == 0.0 && x == 0.0) { return 0.0; }
    return atan2(y, x);
}
fn formulaLn(a: f32) -> f32 {
    if (a > 1e-30) { return log(a); }
    return 0.0;
}
fn formulaSmooth(a: f32, b: f32, x: f32) -> f32 {
    if (abs(b - a) < 1e-5) { return select(0.0, 1.0, x >= a); }
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}";

/// [`Op::Noise`] and [`Op::Random`], over the Perlin node's own noise and its lattice hash.
pub const NOISE_UTILS: &str = "fn formulaNoise(x: f32, y: f32, z: f32) -> f32 {
    let k = floor(z);
    return clamp(cnoise3(vec2f(x, y), vec2f(k, z - k)) * 0.5 + 0.5, 0.0, 1.0);
}
fn formulaRandom(a: f32, b: f32) -> f32 {
    let at = bitcast<vec2u>(vec2i(vec2f(floor(a + 1e-3), floor(b + 1e-3))));
    let h = latticeHash(vec4u(at.x) + latticeHash(vec4u(at.y) + latticeHash(vec4u(1u)))).x;
    return f32(h >> 8u) * (1.0 / 16777216.0);
}";

fn write_steps(steps: &[Step], indent: usize, shader: &mut dyn Shader, body: &mut String) {
    let pad = "    ".repeat(indent);
    for step in steps {
        let to = step.to;
        let value = match &step.op {
            Op::Constant(i) => shader.constant(*i as usize),
            Op::Literal(bits) => literal(f64::from_bits(*bits)),
            Op::Input(i) => format!("clamp({}, -1e9, 1e9)", shader.input(usize::from(*i))),
            Op::X => "clamp(uv.x, -1e9, 1e9)".to_string(),
            Op::Y => "clamp(uv.y, -1e9, 1e9)".to_string(),
            Op::Item => "0.0".to_string(),
            Op::Items => "1.0".to_string(),
            Op::Turn(depth) => format!("f32(k{depth})"),
            Op::Before(_, start) => format!("v{start}"),
            Op::One(f, a) => one_wgsl(*f, *a),
            Op::Two(f, a, b) => two_wgsl(*f, *a, *b),
            Op::If(c, a, b) => format!("select(v{b}, v{a}, abs(v{c}) > 1e-5)"),
            Op::Limit(a, to) => format!("clamp(v{a}, -1e{to}, 1e{to})"),
            Op::Smooth(a, b, x) => format!("formulaSmooth(v{a}, v{b}, v{x})"),
            Op::Noise(x, y, z) => format!("formulaNoise(v{x}, v{y}, v{z})"),
            Op::Random(a, b) => format!("formulaRandom(v{a}, v{b})"),
            Op::PixelSize(picture) => shader.pixel_size(usize::from(*picture)),
            Op::Read(picture, x, y, edge, grain) => {
                let read = shader.picture(
                    usize::from(*picture),
                    &format!("v{x}"),
                    &format!("v{y}"),
                    *edge,
                    *grain,
                );
                format!("clamp({read}, vec4f(-1e9), vec4f(1e9))")
            }
            Op::Channel(a, i) => format!("v{a}.{}", ["x", "y", "z", "w"][usize::from(*i)]),
            Op::Loop {
                depth,
                most,
                count,
                body: inner,
                folds,
            } => {
                for (k, (fold, _)) in folds.iter().enumerate() {
                    let from = if *fold == Fold::Times { "1.0" } else { "0.0" };
                    let _ = writeln!(body, "{pad}var v{} = {from};", to + k as Reg);
                }
                let _ = writeln!(
                    body,
                    "{pad}for (var k{depth} = 0; k{depth} < {most}; k{depth}++) {{"
                );
                if let Some(count) = count {
                    let _ = writeln!(body, "{pad}    if (f32(k{depth}) >= v{count}) {{ break; }}");
                }
                write_steps(inner, indent + 1, shader, body);
                for (k, (fold, r)) in folds.iter().enumerate() {
                    let sum = to + k as Reg;
                    let _ = match fold {
                        Fold::Add => writeln!(body, "{pad}    v{sum} = v{sum} + v{r};"),
                        Fold::Times => {
                            writeln!(body, "{pad}    v{sum} = clamp(v{sum} * v{r}, -1e18, 1e18);")
                        }
                    };
                }
                let _ = writeln!(body, "{pad}}}");
                continue;
            }
        };
        let _ = writeln!(body, "{pad}let v{to} = {value};");
    }
}

/// A number as WGSL writes an `f32`, a point always in it.
fn literal(v: f64) -> String {
    format!("{:?}", v as f32)
}

fn one_wgsl(f: One, a: Reg) -> String {
    match f {
        One::Neg => format!("-v{a}"),
        One::Abs => format!("abs(v{a})"),
        One::Sign => format!("sign(v{a})"),
        One::Floor => format!("floor(v{a})"),
        One::Ceil => format!("ceil(v{a})"),
        One::Whole => format!("trunc(v{a})"),
        One::Fract => format!("v{a} - floor(v{a})"),
        One::Sin => format!("sin(v{a})"),
        One::Cos => format!("cos(v{a})"),
        One::Tan => format!("clamp(tan(v{a}), -1e9, 1e9)"),
        One::Asin => format!("asin(clamp(v{a}, -1.0, 1.0))"),
        One::Acos => format!("acos(clamp(v{a}, -1.0, 1.0))"),
        One::Atan => format!("atan(v{a})"),
        One::Exp => format!("exp(min(v{a}, 41.0))"),
        One::Ln => format!("formulaLn(v{a})"),
        One::Sqrt => format!("sqrt(max(v{a}, 0.0))"),
        One::Not => format!("select(1.0, 0.0, abs(v{a}) > 1e-5)"),
    }
}

fn two_wgsl(f: Two, a: Reg, b: Reg) -> String {
    match f {
        Two::Add => format!("v{a} + v{b}"),
        Two::Sub => format!("v{a} - v{b}"),
        Two::Mul => format!("v{a} * v{b}"),
        Two::Div => format!("formulaDiv(v{a}, v{b})"),
        Two::Mod => format!("formulaMod(v{a}, v{b})"),
        Two::Min => format!("min(v{a}, v{b})"),
        Two::Max => format!("max(v{a}, v{b})"),
        Two::Pow => format!("formulaPow(v{a}, v{b})"),
        Two::Atan2 => format!("formulaAtan2(v{a}, v{b})"),
        Two::Less => format!("select(0.0, 1.0, v{a} < v{b})"),
        Two::LessEq => format!("select(0.0, 1.0, v{a} <= v{b})"),
        Two::Equal => format!("select(0.0, 1.0, abs(v{a} - v{b}) < 1e-5)"),
        Two::And => format!("select(0.0, 1.0, abs(v{a}) > 1e-5 && abs(v{b}) > 1e-5)"),
        Two::Or => format!("select(0.0, 1.0, abs(v{a}) > 1e-5 || abs(v{b}) > 1e-5)"),
    }
}
