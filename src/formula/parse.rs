// SPDX-License-Identifier: AGPL-3.0-or-later

//! A formula's text to its [`Program`], in one pass: each part is turned into steps as it is
//! read, so there is no tree to walk and nothing recurses further than the brackets go.
//!
//! **Points and colors are taken apart here.** A point is two values and a color is four,
//! premultiplied as every color in the graph is, and the steps know numbers alone. What a sum
//! does to a color's alpha is therefore written down once, in [`Parser::binary`]: a number acts
//! on the color and leaves the alpha, two colors keep the larger alpha when added and multiply
//! theirs when multiplied, and anything bent (a power, a floor) bends the color as seen.
//!
//! **Every value's largest size is known** ([`Parser::sizes`]): the inputs are held to ±10⁹ and
//! each step says how much larger it can make them, so a product that could pass an `f32` is
//! held before it is taken ([`Parser::within`]) and no other needs a guard.

use std::collections::HashMap;

use super::program::{Edge, Fold, Grain, OUTS, One, Op, Program, Reg, Routine, Step, Two, prune};
use super::words;
use super::{
    Dialect, Fault, MAX_CARRIED, MAX_DEPTH, MAX_LOOPS, MAX_NUMBERS, MAX_READS, MAX_STEPS, MAX_TEXT,
    MAX_TURNS, MAX_WORK,
};

/// The largest size a value is let grow to: an `f32` holds 3.4 × 10³⁸.
const MOST: f64 = 1e36;
/// The largest a finished color's channel may be: a 16-bit texture holds 65504.
const MOST_COLOR: i8 = 4;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Number(f64),
    Name(String),
    Sign(&'static str),
    /// A line's end, or a `;`.
    End,
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    start: usize,
    end: usize,
}

const SIGNS: &[&str] = &[
    "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "&&", "||", "+", "-", "*", "/", "^", "%", "(",
    ")", ",", "=", "<", ">", "!", ".", "?", ":", ";",
];

/// What part of the text a value came from.
type Span = (usize, usize);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Value {
    Number(Reg),
    Point([Reg; 2]),
    Color([Reg; 4]),
}

/// A value with the text it came from.
#[derive(Debug, Clone, Copy)]
struct Part {
    value: Value,
    at: Span,
}

type Out<T> = Result<T, Fault>;

pub fn parse(text: &str, dialect: Dialect) -> Result<Program, Fault> {
    if text.len() > MAX_TEXT {
        return Err(Fault {
            says: format!("Too long: a formula holds {MAX_TEXT} letters"),
            line: 1,
            start: 0,
            end: 0,
        });
    }
    tokens(text).and_then(|tokens| Parser::new(text, dialect, tokens).program())
}

fn fault(text: &str, (start, end): Span, says: impl Into<String>) -> Fault {
    let start = start.min(text.len());
    Fault {
        says: says.into(),
        line: 1 + text[..start].matches('\n').count(),
        start,
        end: end.clamp(start, text.len()),
    }
}

/// One stretch of a formula's text, as it is written. [`tokens`] makes sense of them and the
/// box they are typed in colors them, so the two never read a word differently.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Piece {
    Space,
    /// A new line.
    Line,
    Remark,
    Number,
    Name,
    Sign(&'static str),
    /// A letter that means nothing here.
    Strange,
}

/// What `rest` begins with and how many bytes of it that is, or `None` at its end.
pub(super) fn piece(rest: &str) -> Option<(Piece, usize)> {
    let ch = rest.chars().next()?;
    Some(if ch == '\n' {
        (Piece::Line, 1)
    } else if ch.is_whitespace() {
        (Piece::Space, ch.len_utf8())
    } else if rest.starts_with("//") || ch == '#' {
        (Piece::Remark, rest.find('\n').unwrap_or(rest.len()))
    } else if ch.is_ascii_digit()
        || (ch == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit()))
    {
        (Piece::Number, number_length(rest))
    } else if ch.is_ascii_alphabetic() || ch == '_' {
        let length = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        (Piece::Name, length)
    } else {
        // What a word processor or a web page turns these into.
        match ch {
            '\u{d7}' | '\u{b7}' => (Piece::Sign("*"), ch.len_utf8()),
            '\u{f7}' => (Piece::Sign("/"), ch.len_utf8()),
            '\u{2212}' | '\u{2013}' => (Piece::Sign("-"), ch.len_utf8()),
            '\u{2264}' => (Piece::Sign("<="), ch.len_utf8()),
            '\u{2265}' => (Piece::Sign(">="), ch.len_utf8()),
            _ => match SIGNS.iter().find(|s| rest.starts_with(**s)) {
                Some(sign) => (Piece::Sign(sign), sign.len()),
                None => (Piece::Strange, ch.len_utf8()),
            },
        }
    })
}

fn tokens(text: &str) -> Out<Vec<Token>> {
    let mut out: Vec<Token> = Vec::new();
    // Inside brackets a new line is a space, so a long part can be laid out over several.
    let mut open = 0_usize;
    let mut end = 0;
    while let Some((piece, length)) = piece(&text[end..]) {
        let start = end;
        end += length;
        let tok = match piece {
            Piece::Space | Piece::Remark => continue,
            Piece::Line if open > 0 => continue,
            Piece::Line | Piece::Sign(";") => Tok::End,
            Piece::Number => {
                let value: f64 = text[start..end]
                    .parse()
                    .map_err(|_| fault(text, (start, end), "This number cannot be read"))?;
                if value > 1e9 {
                    let says = "Too large: numbers go up to 1000000000";
                    return Err(fault(text, (start, end), says));
                }
                Tok::Number(value)
            }
            Piece::Name => Tok::Name(text[start..end].to_ascii_lowercase()),
            Piece::Sign(sign) => {
                match sign {
                    "(" => open += 1,
                    ")" => open = open.saturating_sub(1),
                    _ => {}
                }
                Tok::Sign(sign)
            }
            Piece::Strange => {
                let says = format!("{} means nothing here", &text[start..end]);
                return Err(fault(text, (start, end), says));
            }
        };
        out.push(Token { tok, start, end });
    }
    Ok(out)
}

/// How many letters of `rest`, which starts with a digit or a point, are its number.
fn number_length(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let digits = |mut i: usize| {
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let mut end = digits(0);
    if bytes.get(end) == Some(&b'.') {
        end = digits(end + 1);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let power = digits(end + 1 + sign);
        if power > end + 1 + sign {
            end = power;
        }
    }
    end
}

struct Parser<'a> {
    text: &'a str,
    dialect: Dialect,
    tokens: Vec<Token>,
    at: usize,
    /// How many brackets, signs and calls deep the reading is.
    depth: usize,

    /// The most each value can be, either side of 0.
    sizes: Vec<f64>,
    /// The number a value was typed as, where it was.
    typed: Vec<Option<f64>>,
    constants: Vec<f64>,
    /// Steps that are the same wherever they are asked for, kept ahead of all others so that
    /// a loop finds them made.
    base: Vec<Step>,
    made: HashMap<Op, Reg>,
    /// The steps being written, and inside a loop the loop's own on top.
    blocks: Vec<Vec<Step>>,
    /// How often the steps being written run.
    turns: Vec<u32>,
    count: usize,
    work: usize,
    reads: usize,

    names: HashMap<String, Value>,
    /// The names `before` was asked for, each with where.
    carried: Vec<(String, Span)>,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str, dialect: Dialect, tokens: Vec<Token>) -> Self {
        Self {
            text,
            dialect,
            tokens,
            at: 0,
            depth: 0,
            sizes: Vec::new(),
            typed: Vec::new(),
            constants: Vec::new(),
            base: Vec::new(),
            made: HashMap::new(),
            blocks: vec![Vec::new()],
            turns: Vec::new(),
            count: 0,
            work: 0,
            reads: 0,
            names: HashMap::new(),
            carried: Vec::new(),
        }
    }

    // ---------------------------------------------------------------------- the lines

    fn program(mut self) -> Out<Program> {
        let mut result: Option<Part> = None;
        let mut outs: [Option<Reg>; OUTS] = [None; OUTS];
        // A line that gave its value no name: only the last may.
        let mut unnamed: Option<Span> = None;
        loop {
            while self.peek() == Some(&Tok::End) {
                self.at += 1;
            }
            if self.peek().is_none() {
                break;
            }
            if let Some(at) = unnamed {
                return Err(self.says(
                    at,
                    "Nothing uses this line: name it, as in r = ..., or put it last",
                ));
            }
            let (name, part) = self.statement()?;
            if let Some(k) = name.as_deref().and_then(|n| self.out_named(n)) {
                let Value::Number(r) = part.value else {
                    return Err(self.says(part.at, "An output here is one number"));
                };
                outs[k] = Some(r);
            } else {
                unnamed = name.is_none().then_some(part.at);
                result = Some(part);
            }
            match self.peek() {
                None | Some(Tok::End) => {}
                Some(_) => return Err(self.unexpected()),
            }
        }
        let Some(result) = result else {
            if outs.iter().any(Option::is_some) {
                let end = self.text.len();
                return Err(self.says((end, end), "The first output needs a line of its own"));
            }
            return Ok(Program::nothing(self.text.to_string()));
        };
        let mut keeps = Vec::new();
        for (k, (name, at)) in std::mem::take(&mut self.carried).into_iter().enumerate() {
            match self.names.get(&name) {
                Some(Value::Number(r)) => {
                    let r = self.limit(*r, 9);
                    keeps.push((k as u8, r));
                }
                Some(_) => return Err(self.says(at, "before carries one number at a time")),
                None => {
                    return Err(self.says(at, format!("No line gives {name} a value to carry")));
                }
            }
        }
        let routines: [Option<Vec<Reg>>; OUTS] = match (self.dialect, result.value) {
            (Dialect::Number, Value::Number(r)) => {
                outs[0] = Some(r);
                outs.map(|r| r.map(|r| vec![self.limit(r, 9)]))
            }
            (Dialect::Number, Value::Point(_)) => {
                return Err(self.says(
                    result.at,
                    "The last line is a point: end on one number, such as its .x",
                ));
            }
            (Dialect::Number, Value::Color(_)) => {
                return Err(self.says(result.at, "The last line has to be a number"));
            }
            (Dialect::Color, _) => {
                let [r, g, b, a] = self.as_color(result)?;
                let mut lanes = vec![
                    self.limit(r, MOST_COLOR),
                    self.limit(g, MOST_COLOR),
                    self.limit(b, MOST_COLOR),
                ];
                let (zero, one) = (self.literal(0.0), self.literal(1.0));
                let a = self.two(Two::Max, a, zero);
                lanes.push(self.two(Two::Min, a, one));
                [Some(lanes), None, None, None]
            }
        };
        if self.count > MAX_STEPS || self.work > MAX_WORK {
            let end = self.text.len();
            return Err(self.says((end, end), "Too much to work out for each pixel"));
        }
        let mut steps = std::mem::take(&mut self.base);
        steps.append(&mut self.blocks[0]);
        let outs: [Option<Routine>; OUTS] =
            routines.map(|r| r.map(|result| prune(&steps, result, &keeps)));
        Ok(Program::new(self.text.to_string(), self.constants, outs))
    }

    /// Which output a name is, past the first.
    fn out_named(&self, name: &str) -> Option<usize> {
        if self.dialect != Dialect::Number {
            return None;
        }
        ["out2", "out3", "out4"]
            .iter()
            .position(|n| *n == name)
            .map(|k| k + 1)
    }

    fn statement(&mut self) -> Out<(Option<String>, Part)> {
        let name = match (self.peek(), self.tokens.get(self.at + 1).map(|t| &t.tok)) {
            (Some(Tok::Name(name)), Some(Tok::Sign(s @ ("=" | "+=" | "-=" | "*=" | "/=")))) => {
                Some((name.clone(), *s))
            }
            _ => None,
        };
        let Some((name, sign)) = name else {
            return Ok((None, self.expression()?));
        };
        let at = self.span();
        if is_function(&name) || matches!(name.as_str(), "pi" | "tau") {
            return Err(self.says(at, format!("{name} is taken: call this something else")));
        }
        self.at += 1;
        let old = if sign == "=" {
            None
        } else {
            Some(Part {
                value: self.named(&name, at)?,
                at,
            })
        };
        self.at += 1;
        self.skip_ends();
        let mut part = self.expression()?;
        if let Some(old) = old {
            let sign = match sign {
                "+=" => Two::Add,
                "-=" => Two::Sub,
                "*=" => Two::Mul,
                _ => Two::Div,
            };
            part = self.binary(sign, old, part)?;
        }
        self.names.insert(name.clone(), part.value);
        Ok((Some(name), part))
    }

    // ---------------------------------------------------------------------- reading

    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.at).map(|t| &t.tok)
    }

    /// Where the next token is, or the text's end.
    fn span(&self) -> Span {
        self.tokens
            .get(self.at)
            .map_or((self.text.len(), self.text.len()), |t| (t.start, t.end))
    }

    fn says(&self, at: Span, says: impl Into<String>) -> Fault {
        fault(self.text, at, says)
    }

    fn skip_ends(&mut self) {
        // A line that stops at a sign goes on in the next; a `;` always ends it.
        while self
            .tokens
            .get(self.at)
            .is_some_and(|t| t.tok == Tok::End && self.text.as_bytes()[t.start] == b'\n')
        {
            self.at += 1;
        }
    }

    /// Whether the next token is `sign`, taking it if so.
    fn take(&mut self, sign: &str) -> bool {
        let is = matches!(self.peek(), Some(Tok::Sign(s)) if *s == sign);
        self.at += usize::from(is);
        is
    }

    fn word(&mut self, word: &str) -> bool {
        let is = matches!(self.peek(), Some(Tok::Name(n)) if n == word);
        self.at += usize::from(is);
        is
    }

    /// The fault for a token that cannot come here.
    fn unexpected(&self) -> Fault {
        let at = self.span();
        let says = match self.peek() {
            None | Some(Tok::End) => "The line stops too soon".to_string(),
            Some(Tok::Sign("=")) => "To compare, write ==".to_string(),
            Some(Tok::Sign(")")) => "This ) has no ( before it".to_string(),
            Some(Tok::Sign("?" | ":")) => "To choose, write if(test, one, other)".to_string(),
            Some(Tok::Sign(",")) => "A comma only goes between a function's numbers".to_string(),
            Some(Tok::Sign(s)) => format!("Something is missing before {s}"),
            Some(Tok::Number(_) | Tok::Name(_)) => {
                "A sign is missing before this, such as *".to_string()
            }
        };
        self.says(at, says)
    }

    fn deeper<T>(&mut self, read: impl FnOnce(&mut Self) -> Out<T>) -> Out<T> {
        if self.depth >= MAX_DEPTH {
            return Err(self.says(
                self.span(),
                "Too many brackets inside each other: give a part its own line",
            ));
        }
        self.depth += 1;
        let read = read(self);
        self.depth -= 1;
        read
    }

    fn expression(&mut self) -> Out<Part> {
        self.deeper(|p| p.level(0))
    }

    /// The signs that take a value either side, loosest first.
    fn level(&mut self, level: usize) -> Out<Part> {
        const LEVELS: [&[(&str, Two)]; 5] = [
            &[("or", Two::Or), ("||", Two::Or)],
            &[("and", Two::And), ("&&", Two::And)],
            &[
                ("==", Two::Equal),
                ("!=", Two::Equal),
                ("<=", Two::LessEq),
                (">=", Two::LessEq),
                ("<", Two::Less),
                (">", Two::Less),
            ],
            &[("+", Two::Add), ("-", Two::Sub)],
            &[("*", Two::Mul), ("/", Two::Div), ("%", Two::Mod)],
        ];
        let Some(signs) = LEVELS.get(level) else {
            return self.signed();
        };
        // `not` is loose, so that `not a > b` asks about the whole of it.
        if level == 2 && self.word("not") {
            let part = self.deeper(|p| p.level(level))?;
            return self.each(One::Not, part);
        }
        let mut left = self.level(level + 1)?;
        while let Some((sign, two)) = signs.iter().find(|(s, _)| match self.peek() {
            Some(Tok::Sign(t)) => t == s,
            Some(Tok::Name(t)) => t == s,
            _ => false,
        }) {
            self.at += 1;
            self.skip_ends();
            let right = self.level(level + 1)?;
            left = match *sign {
                ">" | ">=" => self.binary(*two, right, left)?,
                "!=" => {
                    let same = self.binary(*two, left, right)?;
                    self.each(One::Not, same)?
                }
                _ => self.binary(*two, left, right)?,
            };
            left.at = (left.at.0.min(right.at.0), left.at.1.max(right.at.1));
        }
        Ok(left)
    }

    fn signed(&mut self) -> Out<Part> {
        let start = self.span().0;
        if self.take("-") {
            let part = self.deeper(Self::signed)?;
            let mut part = self.negative(part);
            part.at.0 = start;
            return Ok(part);
        }
        if self.take("+") {
            return self.deeper(Self::signed);
        }
        if self.take("!") || self.word("not") {
            let part = self.deeper(Self::signed)?;
            return self.each(One::Not, part);
        }
        self.power()
    }

    fn power(&mut self) -> Out<Part> {
        let base = self.dotted()?;
        if !self.take("^") {
            return Ok(base);
        }
        self.skip_ends();
        // To the right first, and a sign may stand in front: 2^-1.
        let by = self.deeper(Self::signed)?;
        let mut part = self.binary(Two::Pow, base, by)?;
        part.at = (base.at.0, by.at.1);
        Ok(part)
    }

    /// A value and the part of it asked for: `.r`, `.x`.
    fn dotted(&mut self) -> Out<Part> {
        let mut part = self.atom()?;
        while self.take(".") {
            let at = self.span();
            let Some(Tok::Name(name)) = self.peek().cloned() else {
                return Err(self.says(at, "After the point goes r, g, b, a, x or y"));
            };
            self.at += 1;
            let value = match (part.value, name.as_str()) {
                (Value::Point([x, _]), "x") => x,
                (Value::Point([_, y]), "y") => y,
                (Value::Color([_, _, _, a]), "a") => a,
                (Value::Color([r, _, _, a]), "r") => self.unmultiplied(r, a),
                (Value::Color([_, g, _, a]), "g") => self.unmultiplied(g, a),
                (Value::Color([_, _, b, a]), "b") => self.unmultiplied(b, a),
                (Value::Point(_), _) => {
                    return Err(self.says(at, "A point has an .x and a .y"));
                }
                (Value::Color(_), _) => {
                    return Err(self.says(at, "A color has .r, .g, .b and .a, one at a time"));
                }
                (Value::Number(_), _) => {
                    return Err(self.says(at, "This is one number and has no parts"));
                }
            };
            part = Part {
                value: Value::Number(value),
                at: (part.at.0, at.1),
            };
        }
        Ok(part)
    }

    fn atom(&mut self) -> Out<Part> {
        let at = self.span();
        match self.peek().cloned() {
            Some(Tok::Number(v)) => {
                self.at += 1;
                Ok(Part {
                    value: Value::Number(self.constant(v, at)?),
                    at,
                })
            }
            Some(Tok::Name(name)) => {
                self.at += 1;
                if matches!(self.peek(), Some(Tok::Sign("("))) && !self.names.contains_key(&name) {
                    self.at += 1;
                    let mut part = self.deeper(|p| p.call(&name, at))?;
                    part.at = (at.0, self.tokens[self.at - 1].end);
                    return Ok(part);
                }
                Ok(Part {
                    value: self.named(&name, at)?,
                    at,
                })
            }
            Some(Tok::Sign("(")) => {
                self.at += 1;
                self.skip_ends();
                let first = self.expression()?;
                self.skip_ends();
                let mut part = first;
                let mut more = Vec::new();
                while more.len() < 3 && self.take(",") {
                    self.skip_ends();
                    let next = self.expression()?;
                    more.push(self.number(next)?);
                    self.skip_ends();
                }
                self.close(at)?;
                part.at = (at.0, self.tokens[self.at - 1].end);
                if !more.is_empty() {
                    more.insert(0, self.number(first)?);
                    part.value = match *more {
                        [x, y] => Value::Point([x, y]),
                        _ if self.dialect == Dialect::Number => {
                            return Err(self.says(part.at, "Colors are for the Color Formula node"));
                        }
                        [r, g, b] => self.color([r, g, b], None),
                        _ => self.color([more[0], more[1], more[2]], Some(more[3])),
                    };
                }
                Ok(part)
            }
            _ => Err(self.unexpected()),
        }
    }

    /// The `)` for a bracket opened at `open`.
    fn close(&mut self, open: Span) -> Out<()> {
        if self.take(")") {
            return Ok(());
        }
        Err(match self.peek() {
            None => self.says(open, "This ( is never closed"),
            Some(Tok::Sign(",")) => self.says(self.span(), "One number too many"),
            // What stops the reading is on a later line, so it is the bracket that is wrong.
            Some(Tok::Number(_) | Tok::Name(_) | Tok::Sign("="))
                if self.text[open.0..self.span().0].contains('\n') =>
            {
                self.says(open, "This ( is never closed")
            }
            Some(_) => self.unexpected(),
        })
    }

    /// A color as it is seen, of `alpha`, as every color in the graph is held.
    fn color(&mut self, rgb: [Reg; 3], alpha: Option<Reg>) -> Value {
        let (zero, one) = (self.literal(0.0), self.literal(1.0));
        let alpha = match alpha {
            Some(a) => {
                let a = self.two(Two::Max, a, zero);
                self.two(Two::Min, a, one)
            }
            None => one,
        };
        let [r, g, b] = rgb.map(|v| self.two(Two::Mul, v, alpha));
        Value::Color([r, g, b, alpha])
    }

    /// What a name holds.
    fn named(&mut self, name: &str, at: Span) -> Out<Value> {
        if let Some(value) = self.names.get(name) {
            return Ok(*value);
        }
        if matches!(name, "item" | "items") {
            self.takes_lists(name, at)?;
        }
        let value = match name {
            "a" => self.input(0),
            "b" => self.input(1),
            "c" => self.input(2),
            "d" => self.input(3),
            "x" => self.shared(Op::X, 1e9),
            "y" => self.shared(Op::Y, 1e9),
            "pi" => self.literal(std::f64::consts::PI),
            "tau" => self.literal(std::f64::consts::TAU),
            "px1" | "px2" | "px3" | "px4" => {
                if self.dialect == Dialect::Number {
                    return Err(
                        self.says(at, "The Color Formula node reads pictures, not this one")
                    );
                }
                self.shared(Op::PixelSize(name.as_bytes()[2] - b'1'), 2.0)
            }
            "item" => self.shared(Op::Item, 1e6),
            "items" => self.shared(Op::Items, 1e6),
            "radius" => {
                let (x, y) = (self.shared(Op::X, 1e9), self.shared(Op::Y, 1e9));
                let [xx, yy] = [x, y].map(|v| self.shared(Op::Two(Two::Mul, v, v), 1e18));
                let sum = self.shared(Op::Two(Two::Add, xx, yy), 2e18);
                self.shared(Op::One(One::Sqrt, sum), 2e9)
            }
            "angle" => {
                let (x, y) = (self.shared(Op::X, 1e9), self.shared(Op::Y, 1e9));
                let around = self.shared(Op::Two(Two::Atan2, y, x), 4.0);
                let tau = self.literal(std::f64::consts::TAU);
                self.shared(Op::Two(Two::Mod, around, tau), 7.0)
            }
            _ => return Err(self.unknown(name, at)),
        };
        Ok(Value::Number(value))
    }

    fn takes_lists(&self, name: &str, at: Span) -> Out<()> {
        if self.dialect == Dialect::Number {
            return Ok(());
        }
        Err(self.says(
            at,
            format!("{name} is about a list, which the Formula node takes"),
        ))
    }

    fn unknown(&self, name: &str, at: Span) -> Fault {
        let says = match name {
            "t" | "time" => "No time in here: cable a gear's Phase into A and write a".to_string(),
            "frame" | "fps" | "bass" | "mid" | "treb" | "treble" | "vol" | "beat" => {
                format!("No {name} in here: cable it into A and write a")
            }
            "rad" => "Write radius for how far from the center".to_string(),
            "ang" => "Write angle for the way from the center".to_string(),
            "uv" => "Write (x, y) for the pixel's place".to_string(),
            "e" => "Write exp(1) for e".to_string(),
            "true" => "Write 1 for true".to_string(),
            "false" => "Write 0 for false".to_string(),
            "pic" | "picture" => "The pictures are pic1 to pic4".to_string(),
            "pixel" => "Write pixel1(x, y) for one pixel of Picture 1".to_string(),
            "px" | "texsize" => "Write px1 for the size of Picture 1's pixels".to_string(),
            _ if is_function(name) => format!("{name} needs brackets, as in {}", usage(name)),
            _ => {
                let known = self
                    .names
                    .keys()
                    .map(String::as_str)
                    .chain(known_functions(self.dialect).map(|n: &str| n));
                match words::nearest(name, known) {
                    Some(near) => format!("Nothing is called {name}. Is it {near}?"),
                    None => format!("Nothing is called {name}"),
                }
            }
        };
        self.says(at, says)
    }

    // ---------------------------------------------------------------------- functions

    /// A function's values, up to its `)`.
    fn values(&mut self, open: Span) -> Out<Vec<Part>> {
        let mut values = Vec::new();
        self.skip_ends();
        if self.take(")") {
            return Ok(values);
        }
        loop {
            values.push(self.expression()?);
            self.skip_ends();
            if !self.take(",") {
                break;
            }
            self.skip_ends();
        }
        self.close(open)?;
        Ok(values)
    }

    /// A function, its `(` read.
    fn call(&mut self, name: &str, at: Span) -> Out<Part> {
        if let Some((k, grain)) = picture(name) {
            if self.dialect == Dialect::Number {
                return Err(self.says(at, "The Color Formula node reads pictures, not this one"));
            }
            let value = self.read(k, grain, at)?;
            return Ok(Part { value, at });
        }
        match name {
            "sum" => return self.repeat(Fold::Add, false, at),
            "average" => return self.repeat(Fold::Add, true, at),
            "product" => return self.repeat(Fold::Times, false, at),
            "before" => return self.before(at),
            _ => {}
        }
        if !is_function(name) {
            return Err(match name {
                "a" | "b" | "c" | "d" | "x" | "y" | "pi" | "tau" | "radius" | "angle" => {
                    self.says(at, format!("A sign is missing after {name}, such as *"))
                }
                "vec2" | "float2" => self.says(at, "Write a point as (x, y)"),
                "vec3" | "vec4" | "float3" | "float4" => {
                    self.says(at, "Write a color as rgb(r, g, b), in a Color Formula")
                }
                "tex2d" | "texture" => self.says(at, "Write pic1(x, y), in a Color Formula"),
                _ => self.unknown(name, at),
            });
        }
        if self.dialect == Dialect::Number && matches!(name, "rgb" | "hsv" | "hsl") {
            return Err(self.says(at, "Colors are for the Color Formula node"));
        }
        let args = self.values(at)?;
        let wrong = |p: &Self| p.says(at, format!("Write it as {}", usage(name)));
        let part = |value| Ok(Part { value, at });
        let number = |r| {
            Ok(Part {
                value: Value::Number(r),
                at,
            })
        };
        // The functions of a place take its two numbers apart or as a point.
        let flat = |p: &mut Self| -> Out<Vec<Reg>> {
            let mut flat = Vec::new();
            for arg in &args {
                match arg.value {
                    Value::Number(r) => flat.push(r),
                    Value::Point(xy) => flat.extend(xy),
                    Value::Color(_) => return Err(p.says(arg.at, "This takes numbers")),
                }
            }
            Ok(flat)
        };
        let one = |p: &mut Self, f: One| match args.as_slice() {
            [v] => p.each(f, *v),
            _ => Err(wrong(p)),
        };
        let two = |p: &mut Self, f: Two| match args.as_slice() {
            [a, b] => p.binary(f, *a, *b),
            _ => Err(wrong(p)),
        };
        match name {
            "sin" => one(self, One::Sin),
            "cos" => one(self, One::Cos),
            "tan" => one(self, One::Tan),
            "asin" => one(self, One::Asin),
            "acos" => one(self, One::Acos),
            "atan" if args.len() == 2 => two(self, Two::Atan2),
            "atan" => one(self, One::Atan),
            "atan2" => two(self, Two::Atan2),
            "sqrt" => one(self, One::Sqrt),
            "exp" => one(self, One::Exp),
            "log" | "ln" => one(self, One::Ln),
            "log2" | "log10" => {
                let log = one(self, One::Ln)?;
                let base: f64 = if name == "log2" { 2.0 } else { 10.0 };
                let by = self.literal(1.0 / base.ln());
                self.binary(
                    Two::Mul,
                    log,
                    Part {
                        value: Value::Number(by),
                        at,
                    },
                )
            }
            "hz" => match args.as_slice() {
                // 440 at note 69, twice as much every 12.
                [v] => {
                    let step = std::f64::consts::LN_2 / 12.0;
                    let (step, low) = (
                        self.typed(step, at),
                        self.typed(440.0_f64.ln() - 69.0 * step, at),
                    );
                    let up = self.binary(Two::Mul, *v, step)?;
                    let up = self.binary(Two::Add, up, low)?;
                    self.each(One::Exp, up)
                }
                _ => Err(wrong(self)),
            },
            // The other way.
            "note" => {
                let log = one(self, One::Ln)?;
                let step = 12.0 / std::f64::consts::LN_2;
                let (step, low) = (
                    self.typed(step, at),
                    self.typed(69.0 - step * 440.0_f64.ln(), at),
                );
                let up = self.binary(Two::Mul, log, step)?;
                self.binary(Two::Add, up, low)
            }
            "abs" => one(self, One::Abs),
            "sign" => one(self, One::Sign),
            "floor" => one(self, One::Floor),
            "ceil" => one(self, One::Ceil),
            "int" | "trunc" => one(self, One::Whole),
            "frac" | "fract" => one(self, One::Fract),
            "round" => match args.as_slice() {
                [v] => {
                    let half = self.typed(0.5, at);
                    let up = self.binary(Two::Add, *v, half)?;
                    self.each(One::Floor, up)
                }
                _ => Err(wrong(self)),
            },
            "sqr" => match args.as_slice() {
                [v] => self.binary(Two::Mul, *v, *v),
                _ => Err(wrong(self)),
            },
            "pow" => two(self, Two::Pow),
            "mod" | "fmod" => two(self, Two::Mod),
            "above" => match args.as_slice() {
                [a, b] => self.binary(Two::Less, *b, *a),
                _ => Err(wrong(self)),
            },
            "below" => two(self, Two::Less),
            "equal" => two(self, Two::Equal),
            "min" | "max" => {
                let f = if name == "min" { Two::Min } else { Two::Max };
                let [first, rest @ ..] = args.as_slice() else {
                    return Err(wrong(self));
                };
                if rest.is_empty() {
                    return Err(wrong(self));
                }
                let mut so_far = *first;
                for v in rest {
                    so_far = self.binary(f, so_far, *v)?;
                }
                Ok(so_far)
            }
            "clamp" => match args.as_slice() {
                [v, lo, hi] => {
                    let up = self.binary(Two::Max, *v, *lo)?;
                    self.binary(Two::Min, up, *hi)
                }
                _ => Err(wrong(self)),
            },
            "saturate" | "sat" => match args.as_slice() {
                [v] => {
                    let (zero, one) = (self.typed(0.0, at), self.typed(1.0, at));
                    let up = self.binary(Two::Max, *v, zero)?;
                    self.binary(Two::Min, up, one)
                }
                _ => Err(wrong(self)),
            },
            "wrap" => match args.as_slice() {
                [v, lo, hi] => {
                    let from = self.binary(Two::Sub, *v, *lo)?;
                    let size = self.binary(Two::Sub, *hi, *lo)?;
                    let round = self.binary(Two::Mod, from, size)?;
                    self.binary(Two::Add, *lo, round)
                }
                _ => Err(wrong(self)),
            },
            "step" => match args.as_slice() {
                // 1 at the edge itself, as every shader's.
                [edge, v] => self.binary(Two::LessEq, *edge, *v),
                _ => Err(wrong(self)),
            },
            "smoothstep" => match args.as_slice() {
                [a, b, v] => {
                    let a = self.number(*a)?;
                    let b = self.number(*b)?;
                    let [a, b] = [a, b].map(|r| self.within(r, 30));
                    self.lanes(*v, |p, r| {
                        let r = p.within(r, 30);
                        p.emit(Op::Smooth(a, b, r), 1.0)
                    })
                }
                _ => Err(wrong(self)),
            },
            "mix" | "lerp" => match args.as_slice() {
                [a, b, t] => self.mix(*a, *b, *t),
                _ => Err(wrong(self)),
            },
            "if" => match args.as_slice() {
                [test, yes, no] => {
                    let test = self.number(*test)?;
                    self.choose(test, *yes, *no)
                }
                _ => Err(wrong(self)),
            },
            "length" => {
                if let [
                    Part {
                        value: Value::Color([r, g, b, a]),
                        ..
                    },
                ] = args.as_slice()
                {
                    let rgb = [*r, *g, *b].map(|v| self.unmultiplied(v, *a));
                    let length = self.long(&rgb);
                    return number(length);
                }
                let flat = flat(self)?;
                if flat.len() < 2 || flat.len() > 4 {
                    return Err(wrong(self));
                }
                let length = self.long(&flat);
                number(length)
            }
            "dot" => match args.as_slice() {
                [a, b] => match (a.value, b.value) {
                    (Value::Point([ax, ay]), Value::Point([bx, by])) => {
                        let (x, y) = (self.two(Two::Mul, ax, bx), self.two(Two::Mul, ay, by));
                        let sum = self.two(Two::Add, x, y);
                        number(sum)
                    }
                    _ => Err(wrong(self)),
                },
                _ => Err(wrong(self)),
            },
            "turn" | "rotate" => {
                let flat = flat(self)?;
                let [x, y, by] = flat.as_slice() else {
                    return Err(self.says(at, "Write it as turn((x, y), a)"));
                };
                let (cos, sin) = (self.one(One::Cos, *by), self.one(One::Sin, *by));
                let [xc, yc] = [*x, *y].map(|v| self.two(Two::Mul, v, cos));
                let [xs, ys] = [*x, *y].map(|v| self.two(Two::Mul, v, sin));
                part(Value::Point([
                    self.two(Two::Sub, xc, ys),
                    self.two(Two::Add, xs, yc),
                ]))
            }
            "noise" => {
                let mut place = flat(self)?;
                if place.is_empty() || place.len() > 3 {
                    return Err(wrong(self));
                }
                place.resize_with(3, || self.literal(0.0));
                let [x, y, z] = [place[0], place[1], place[2]].map(|r| self.within(r, 6));
                let noise = self.emit(Op::Noise(x, y, z), 1.0);
                number(noise)
            }
            "random" | "rand" => {
                let mut of = flat(self)?;
                if of.is_empty() || of.len() > 2 {
                    return Err(wrong(self));
                }
                of.resize_with(2, || self.literal(0.0));
                let [a, b] = [of[0], of[1]].map(|r| self.within(r, 9));
                let random = self.emit(Op::Random(a, b), 1.0);
                number(random)
            }
            "lum" | "luma" | "luminance" => match args.as_slice() {
                [
                    Part {
                        value: Value::Color(c),
                        ..
                    },
                ] => {
                    let lum = self.lum(*c);
                    number(lum)
                }
                _ => Err(wrong(self)),
            },
            "rgb" | "hsv" | "hsl" => {
                let mut of = Vec::new();
                for arg in &args {
                    of.push(self.number(*arg)?);
                }
                if of.len() == 1 && name == "rgb" {
                    of = vec![of[0]; 3];
                }
                if !matches!(of.len(), 3 | 4) {
                    return Err(wrong(self));
                }
                let mut rgb = [of[0], of[1], of[2]];
                if name != "rgb" {
                    rgb = self.hue(name == "hsl", rgb);
                }
                part(self.color(rgb, of.get(3).copied()))
            }
            _ => Err(self.unknown(name, at)),
        }
    }

    /// `picN(x, y)` or `pixelN(x, y)` and how it reads past its edge, the `(` read.
    fn read(&mut self, k: usize, grain: Grain, at: Span) -> Out<Value> {
        self.skip_ends();
        let usage = match grain {
            Grain::Smooth => "Say where, as in pic1(x, y)",
            Grain::Pixel => "Say where, as in pixel1(x, y)",
        };
        if self.take(")") {
            return Err(self.says(at, usage));
        }
        let first = self.expression()?;
        self.skip_ends();
        let [x, y] = match first.value {
            Value::Point(xy) => xy,
            Value::Number(x) if self.take(",") => {
                self.skip_ends();
                let y = self.expression()?;
                self.skip_ends();
                [x, self.number(y)?]
            }
            _ => return Err(self.says(at, usage)),
        };
        let mut edge = Edge::Mirror;
        if self.take(",") {
            self.skip_ends();
            edge = if self.word("wrap") {
                Edge::Wrap
            } else if self.word("clamp") {
                Edge::Clamp
            } else if self.word("mirror") {
                Edge::Mirror
            } else {
                return Err(self.says(self.span(), "Past its edge it can wrap, clamp or mirror"));
            };
            self.skip_ends();
        }
        self.close(at)?;
        self.reads += self.often();
        if self.reads > MAX_READS {
            return Err(self.says(
                at,
                format!("Pictures are read more than {MAX_READS} times a pixel"),
            ));
        }
        let [x, y] = [x, y].map(|r| self.within(r, 6));
        let color = self.emit(Op::Read(k as u8, x, y, edge, grain), 1e9);
        self.room(at)?;
        Ok(Value::Color([0, 1, 2, 3].map(|i| {
            let size = if i == 3 { 1.0 } else { 1e9 };
            self.emit(Op::Channel(color, i), size)
        })))
    }

    /// `before(name, start)`, the `(` read.
    fn before(&mut self, at: Span) -> Out<Part> {
        self.takes_lists("before", at)?;
        let usage = "Write it as r = before(r, 0) + a";
        self.skip_ends();
        let Some(Tok::Name(name)) = self.peek().cloned() else {
            return Err(self.says(at, usage));
        };
        let named = self.span();
        self.at += 1;
        if !self.turns.is_empty() {
            return Err(self.says(at, "before goes outside a sum, on a line of its own"));
        }
        self.skip_ends();
        if !self.take(",") {
            return Err(self.says(at, usage));
        }
        self.skip_ends();
        let start = self.expression()?;
        let start = self.number(start)?;
        let start = self.limit(start, 9);
        self.skip_ends();
        self.close(at)?;
        let k = match self.carried.iter().position(|(n, _)| *n == name) {
            Some(k) => k,
            None if self.carried.len() < usize::from(MAX_CARRIED) => {
                self.carried.push((name, named));
                self.carried.len() - 1
            }
            None => {
                return Err(self.says(at, format!("A formula carries at most {MAX_CARRIED} names")));
            }
        };
        Ok(Part {
            value: Value::Number(self.emit(Op::Before(k as u8, start), 1e9)),
            at,
        })
    }

    /// `sum(i, 1, 8, ...)`, the `(` read.
    fn repeat(&mut self, fold: Fold, average: bool, at: Span) -> Out<Part> {
        let usage = "Write it as sum(i, 1, 8, sin(i * a))";
        self.skip_ends();
        let Some(Tok::Name(name)) = self.peek().cloned() else {
            return Err(self.says(at, usage));
        };
        let named = self.span();
        self.at += 1;
        if is_function(&name) {
            return Err(self.says(named, format!("{name} is taken: count with i")));
        }
        let comma = |p: &mut Self| {
            p.skip_ends();
            if !p.take(",") {
                return Err(p.says(at, usage));
            }
            p.skip_ends();
            Ok(())
        };
        comma(self)?;
        let from = self.expression()?;
        let from = self.number(from)?;
        comma(self)?;
        let to_at = self.span();
        let to = self.expression()?;
        let to = self.number(to)?;
        comma(self)?;
        if self.turns.len() >= MAX_LOOPS {
            return Err(self.says(at, format!("Sums go {MAX_LOOPS} deep at most")));
        }
        let whole = |r: Reg| self.typed[r as usize].filter(|v| v.fract() == 0.0);
        let (first, most, count) =
            // A typed length is part of the code: the loop is exactly that long.
            if let (Some(first), Some(last)) = (whole(from), whole(to)) {
                let turns = (last - first + 1.0).max(0.0);
                if turns > MAX_WORK as f64 {
                    return Err(self.says(to_at, "Too many turns"));
                }
                (self.literal(first), turns as u32, None)
            } else {
                let span = self.two(Two::Sub, to, from);
                let one = self.literal(1.0 + 1e-3);
                let turns = self.two(Two::Add, span, one);
                (from, MAX_TURNS, Some(self.one(One::Floor, turns)))
            };
        let depth = self.turns.len() as u8;
        self.turns.push(most);
        self.blocks.push(Vec::new());
        let turn = self.emit(Op::Turn(depth), f64::from(most.max(1)));
        let i = self.two(Two::Add, turn, first);
        let shadowed = self.names.insert(name.clone(), Value::Number(i));
        let body = self.expression();
        match shadowed {
            Some(value) => self.names.insert(name, value),
            None => self.names.remove(&name),
        };
        let body = body?;
        let regs: Vec<Reg> = match body.value {
            Value::Number(r) => vec![r],
            Value::Point(xy) => xy.to_vec(),
            Value::Color(c) => c.to_vec(),
        };
        // Small enough that every turn at its largest still adds up to a number.
        let to_ten = if fold == Fold::Times { 18 } else { 30 };
        let regs: Vec<Reg> = regs.into_iter().map(|r| self.within(r, to_ten)).collect();
        let steps = self.blocks.pop().unwrap_or_default();
        self.turns.pop();
        self.skip_ends();
        self.close(at)?;
        let sizes: Vec<f64> = regs
            .iter()
            .map(|r| match fold {
                Fold::Add => (self.sizes[*r as usize] * f64::from(most)).max(1.0),
                Fold::Times => 1e18,
            })
            .collect();
        let to = self.emit(
            Op::Loop {
                depth,
                most,
                count,
                body: steps,
                folds: regs.iter().map(|r| (fold, *r)).collect(),
            },
            sizes[0],
        );
        for size in &sizes[1..] {
            self.sizes.push(*size);
            self.typed.push(None);
        }
        self.room(at)?;
        let mut lanes: Vec<Reg> = (0..regs.len() as Reg).map(|k| to + k).collect();
        if average {
            let many = match count {
                Some(count) => {
                    let top = self.literal(f64::from(most));
                    self.two(Two::Min, count, top)
                }
                None => self.literal(f64::from(most)),
            };
            lanes = lanes
                .into_iter()
                .map(|r| self.two(Two::Div, r, many))
                .collect();
        }
        Ok(Part {
            value: match lanes.as_slice() {
                [x, y] => Value::Point([*x, *y]),
                [r, g, b, a] => {
                    // Colors laid over each other are no more opaque than the most opaque.
                    let one = self.literal(1.0);
                    Value::Color([*r, *g, *b, self.two(Two::Min, *a, one)])
                }
                _ => Value::Number(lanes[0]),
            },
            at,
        })
    }

    // ---------------------------------------------------------------------- arithmetic

    fn number(&self, part: Part) -> Out<Reg> {
        match part.value {
            Value::Number(r) => Ok(r),
            Value::Point(_) => Err(self.says(part.at, "One number goes here: a point has two")),
            Value::Color(_) => Err(self.says(
                part.at,
                "One number goes here: take a color's .r, or lum(...)",
            )),
        }
    }

    fn as_color(&mut self, part: Part) -> Out<[Reg; 4]> {
        match part.value {
            Value::Number(r) => Ok([r, r, r, self.literal(1.0)]),
            Value::Color(c) => Ok(c),
            Value::Point(_) => Err(self.says(part.at, "A color goes here, and this is a point")),
        }
    }

    /// `f` of each number in a value: of a color, its channels as seen.
    fn each(&mut self, f: One, part: Part) -> Out<Part> {
        if f == One::Abs
            && let Value::Color([r, g, b, a]) = part.value
        {
            let [r, g, b] = [r, g, b].map(|v| self.one(One::Abs, v));
            return Ok(Part {
                value: Value::Color([r, g, b, a]),
                at: part.at,
            });
        }
        self.lanes(part, |p, r| p.one(f, r))
    }

    fn lanes(&mut self, part: Part, mut f: impl FnMut(&mut Self, Reg) -> Reg) -> Out<Part> {
        let value = match part.value {
            Value::Number(r) => Value::Number(f(self, r)),
            Value::Point(xy) => Value::Point(xy.map(|r| f(self, r))),
            Value::Color([r, g, b, a]) => {
                let [r, g, b] = [r, g, b].map(|v| {
                    let v = self.unmultiplied(v, a);
                    let v = f(self, v);
                    self.two(Two::Mul, v, a)
                });
                Value::Color([r, g, b, a])
            }
        };
        self.room(part.at)?;
        Ok(Part { value, at: part.at })
    }

    fn negative(&mut self, part: Part) -> Part {
        let value = match part.value {
            Value::Number(r) => Value::Number(self.one(One::Neg, r)),
            Value::Point(xy) => Value::Point(xy.map(|r| self.one(One::Neg, r))),
            Value::Color([r, g, b, a]) => {
                let [r, g, b] = [r, g, b].map(|r| self.one(One::Neg, r));
                Value::Color([r, g, b, a])
            }
        };
        Part { value, at: part.at }
    }

    fn binary(&mut self, f: Two, left: Part, right: Part) -> Out<Part> {
        let at = (left.at.0.min(right.at.0), left.at.1.max(right.at.1));
        let value = match (left.value, right.value) {
            (Value::Number(l), Value::Number(r)) => Value::Number(self.two(f, l, r)),
            (Value::Point(l), Value::Point(r)) => {
                Value::Point([0, 1].map(|i| self.two(f, l[i], r[i])))
            }
            (Value::Point(l), Value::Number(r)) => Value::Point(l.map(|l| self.two(f, l, r))),
            (Value::Number(l), Value::Point(r)) => Value::Point(r.map(|r| self.two(f, l, r))),
            (Value::Point(_), Value::Color(_)) | (Value::Color(_), Value::Point(_)) => {
                return Err(self.says(at, "A point and a color do not go together"));
            }
            (l, r) => {
                if matches!(
                    f,
                    Two::Less | Two::LessEq | Two::Equal | Two::And | Two::Or | Two::Atan2
                ) {
                    return Err(self.says(at, "This takes numbers: use a color's .r, or lum(...)"));
                }
                Value::Color(self.colors(f, l, r))
            }
        };
        self.room(at)?;
        Ok(Part { value, at })
    }

    /// `f` of two values at least one of which is a color.
    fn colors(&mut self, f: Two, l: Value, r: Value) -> [Reg; 4] {
        let rgb = |c: [Reg; 4]| [c[0], c[1], c[2]];
        let ((lc, la), (rc, ra)) = match (l, r) {
            (Value::Color(l), Value::Color(r)) => ((rgb(l), l[3]), (rgb(r), r[3])),
            // A number is that much of every channel, as opaque as the color beside it.
            (Value::Color(l), Value::Number(n)) => {
                let scaled = match f {
                    Two::Mul | Two::Div => {
                        let [r, g, b] = rgb(l).map(|c| self.two(f, c, n));
                        return [r, g, b, l[3]];
                    }
                    _ => self.two(Two::Mul, n, l[3]),
                };
                ((rgb(l), l[3]), ([scaled; 3], l[3]))
            }
            (Value::Number(n), Value::Color(r)) => {
                if f == Two::Mul {
                    return self.colors(f, Value::Color(r), Value::Number(n));
                }
                let scaled = self.two(Two::Mul, n, r[3]);
                (([scaled; 3], r[3]), (rgb(r), r[3]))
            }
            // `binary` sends no other pair here.
            _ => {
                let zero = self.literal(0.0);
                return [zero; 4];
            }
        };
        let alpha = match f {
            Two::Mul => self.two(Two::Mul, la, ra),
            _ if la == ra => la,
            _ => self.two(Two::Max, la, ra),
        };
        let [r, g, b] = [0, 1, 2].map(|i| match f {
            Two::Add | Two::Sub | Two::Mul | Two::Min | Two::Max => self.two(f, lc[i], rc[i]),
            _ => {
                let (l, r) = (self.unmultiplied(lc[i], la), self.unmultiplied(rc[i], ra));
                let v = self.two(f, l, r);
                self.two(Two::Mul, v, alpha)
            }
        });
        [r, g, b, alpha]
    }

    fn mix(&mut self, from: Part, to: Part, by: Part) -> Out<Part> {
        let at = (from.at.0, by.at.1);
        let blend = |p: &mut Self, a: Reg, b: Reg, t: Reg| {
            let far = p.two(Two::Sub, b, a);
            let part = p.two(Two::Mul, far, t);
            p.two(Two::Add, a, part)
        };
        let value = match (from.value, to.value) {
            (Value::Color(_), _) | (_, Value::Color(_)) => {
                let (a, b) = (self.as_color(from)?, self.as_color(to)?);
                let t = self.number(by)?;
                Value::Color([0, 1, 2, 3].map(|i| {
                    if a[i] == b[i] {
                        a[i]
                    } else {
                        blend(self, a[i], b[i], t)
                    }
                }))
            }
            (Value::Number(a), Value::Number(b)) => {
                let t = self.number(by)?;
                Value::Number(blend(self, a, b, t))
            }
            (a, b) => {
                let t = self.number(by)?;
                let [a, b] = [a, b].map(|v| match v {
                    Value::Point(xy) => xy,
                    Value::Number(r) => [r, r],
                    Value::Color([r, g, ..]) => [r, g],
                });
                Value::Point([0, 1].map(|i| blend(self, a[i], b[i], t)))
            }
        };
        self.room(at)?;
        Ok(Part { value, at })
    }

    fn choose(&mut self, test: Reg, yes: Part, no: Part) -> Out<Part> {
        let pick = |p: &mut Self, a: Reg, b: Reg| {
            if a == b {
                return a;
            }
            let size = p.sizes[a as usize].max(p.sizes[b as usize]);
            p.emit(Op::If(test, a, b), size)
        };
        let value = match (yes.value, no.value) {
            (Value::Number(a), Value::Number(b)) => Value::Number(pick(self, a, b)),
            (Value::Point(a), Value::Point(b)) => {
                Value::Point([0, 1].map(|i| pick(self, a[i], b[i])))
            }
            (Value::Color(_), _) | (_, Value::Color(_)) => {
                let (a, b) = (self.as_color(yes)?, self.as_color(no)?);
                Value::Color([0, 1, 2, 3].map(|i| pick(self, a[i], b[i])))
            }
            _ => return Err(self.says(no.at, "Both choices have to be the same kind of value")),
        };
        self.room(yes.at)?;
        Ok(Part { value, at: yes.at })
    }

    fn long(&mut self, of: &[Reg]) -> Reg {
        let mut sum = None;
        for r in of {
            let r = self.within(*r, 17);
            let square = self.two(Two::Mul, r, r);
            sum = Some(match sum {
                None => square,
                Some(sum) => self.two(Two::Add, sum, square),
            });
        }
        let sum = sum.unwrap_or_else(|| self.literal(0.0));
        self.one(One::Sqrt, sum)
    }

    fn lum(&mut self, [r, g, b, a]: [Reg; 4]) -> Reg {
        let mut sum = None;
        for (v, by) in [(r, 0.2126), (g, 0.7152), (b, 0.0722)] {
            let v = self.unmultiplied(v, a);
            let by = self.literal(by);
            let part = self.two(Two::Mul, v, by);
            sum = Some(match sum {
                None => part,
                Some(sum) => self.two(Two::Add, sum, part),
            });
        }
        sum.unwrap_or(r)
    }

    /// Hue in turns, saturation, and value or lightness, as red, green and blue.
    fn hue(&mut self, light: bool, [h, s, v]: [Reg; 3]) -> [Reg; 3] {
        let [zero, half, one] = [0.0, 0.5, 1.0].map(|v| self.literal(v));
        let [three, six] = [3.0, 6.0].map(|v| self.literal(v));
        let s = self.two(Two::Max, s, zero);
        let s = self.two(Two::Min, s, one);
        // How far the channels reach from the middle one.
        let reach = if light {
            let twice = self.two(Two::Add, v, v);
            let off = self.two(Two::Sub, twice, one);
            let off = self.one(One::Abs, off);
            self.two(Two::Sub, one, off)
        } else {
            v
        };
        let reach = self.two(Two::Mul, reach, s);
        [0.0, 2.0 / 3.0, 1.0 / 3.0].map(|by| {
            let by = self.literal(by);
            let turn = self.two(Two::Add, h, by);
            let turn = self.one(One::Fract, turn);
            let six = self.two(Two::Mul, turn, six);
            let from = self.two(Two::Sub, six, three);
            let far = self.one(One::Abs, from);
            let k = self.two(Two::Sub, far, one);
            let k = self.two(Two::Max, k, zero);
            let k = self.two(Two::Min, k, one);
            let k = self.two(Two::Sub, k, if light { half } else { one });
            let k = self.two(Two::Mul, k, reach);
            self.two(Two::Add, v, k)
        })
    }

    /// A premultiplied channel as it is seen.
    fn unmultiplied(&mut self, v: Reg, alpha: Reg) -> Reg {
        self.two(Two::Div, v, alpha)
    }

    // ---------------------------------------------------------------------- steps

    /// How often a step written now runs.
    fn often(&self) -> usize {
        self.turns
            .iter()
            .fold(1usize, |n, t| n.saturating_mul(*t as usize))
    }

    /// A fault once the formula is more than a pixel should have to do.
    fn room(&self, at: Span) -> Out<()> {
        if self.count > MAX_STEPS {
            return Err(self.says(at, "Too long: use two nodes, one after the other"));
        }
        if self.work > MAX_WORK {
            return Err(self.says(at, "Too much to work out for each pixel: use fewer turns"));
        }
        Ok(())
    }

    fn register(&mut self, size: f64, typed: Option<f64>) -> Reg {
        self.sizes.push(size);
        self.typed.push(typed);
        (self.sizes.len() - 1) as Reg
    }

    fn emit(&mut self, op: Op, size: f64) -> Reg {
        let to = self.register(size, None);
        self.count += 1;
        self.work = self.work.saturating_add(self.often());
        if let Some(block) = self.blocks.last_mut() {
            block.push(Step { to, op });
        }
        to
    }

    /// A step that is one value however often it is asked for: it is made of nothing a loop
    /// changes.
    fn shared(&mut self, op: Op, size: f64) -> Reg {
        if let Some(r) = self.made.get(&op) {
            return *r;
        }
        let to = self.register(size, None);
        self.count += 1;
        self.work += 1;
        self.base.push(Step { to, op: op.clone() });
        self.made.insert(op, to);
        to
    }

    fn input(&mut self, k: u8) -> Reg {
        self.shared(Op::Input(k), 1e9)
    }

    /// A number of the code's own, which nobody typed.
    fn literal(&mut self, v: f64) -> Reg {
        let r = self.shared(Op::Literal(v.to_bits()), v.abs());
        self.typed[r as usize] = Some(v);
        r
    }

    fn typed(&mut self, v: f64, at: Span) -> Part {
        Part {
            value: Value::Number(self.literal(v)),
            at,
        }
    }

    /// A number typed in the formula.
    fn constant(&mut self, v: f64, at: Span) -> Out<Reg> {
        if self.constants.len() >= MAX_NUMBERS {
            return Err(self.says(at, format!("A formula holds {MAX_NUMBERS} numbers")));
        }
        // Its size is one of two, so that one number for another is the same code.
        let size = if v.abs() <= 1000.0 { 1000.0 } else { 1e9 };
        let to = self.register(size, Some(v));
        self.base.push(Step {
            to,
            op: Op::Constant(self.constants.len() as u32),
        });
        self.count += 1;
        self.work += 1;
        self.constants.push(v);
        Ok(to)
    }

    /// `r`, held to ± ten to `to` where it could be larger.
    fn within(&mut self, r: Reg, to: i8) -> Reg {
        if self.sizes[r as usize] <= 10f64.powi(i32::from(to)) {
            return r;
        }
        self.limit(r, to)
    }

    fn limit(&mut self, r: Reg, to: i8) -> Reg {
        let most = 10f64.powi(i32::from(to));
        if self.sizes[r as usize] <= most {
            return r;
        }
        self.emit(Op::Limit(r, to), most)
    }

    fn one(&mut self, f: One, r: Reg) -> Reg {
        let size = self.sizes[r as usize];
        let size = match f {
            One::Neg | One::Abs | One::Whole => size,
            One::Floor | One::Ceil => size + 1.0,
            One::Sign | One::Fract | One::Sin | One::Cos | One::Not => 1.0,
            One::Tan => 1e9,
            One::Asin | One::Atan => 2.0,
            One::Acos => 4.0,
            One::Exp => 1e18,
            One::Ln => 90.0,
            One::Sqrt => size.sqrt().max(1.0),
        };
        let to = self.emit(Op::One(f, r), size);
        if f == One::Neg {
            self.typed[to as usize] = self.typed[r as usize].map(|v| -v);
        }
        to
    }

    fn two(&mut self, f: Two, l: Reg, r: Reg) -> Reg {
        // What the code itself put there, not what was typed: those may change unseen.
        let is = |p: &Self, r: Reg, v: f64| p.made.get(&Op::Literal(f64::to_bits(v))) == Some(&r);
        match f {
            Two::Mul | Two::Div if is(self, r, 1.0) => return l,
            Two::Mul if is(self, l, 1.0) => return r,
            Two::Min | Two::Max if l == r => return l,
            _ => {}
        }
        let (mut l, mut r) = (l, r);
        if f == Two::Pow
            && let Some(times @ (2.0 | 3.0 | 4.0)) = self.typed[r as usize]
        {
            let square = self.two(Two::Mul, l, l);
            return match times {
                2.0 => square,
                3.0 => self.two(Two::Mul, square, l),
                _ => self.two(Two::Mul, square, square),
            };
        }
        let size = |p: &Self, r: Reg| p.sizes[r as usize];
        match f {
            Two::Add | Two::Sub if size(self, l) + size(self, r) > MOST => {
                l = self.within(l, 35);
                r = self.within(r, 35);
            }
            Two::Mul if size(self, l) * size(self, r) > MOST => {
                l = self.within(l, 18);
                r = self.within(r, 18);
            }
            Two::Div => l = self.within(l, 27),
            Two::Mod => {
                l = self.within(l, 30);
                r = self.within(r, 30);
            }
            _ => {}
        }
        let (a, b) = (size(self, l), size(self, r));
        let size = match f {
            Two::Add | Two::Sub => a + b,
            Two::Mul => a * b,
            Two::Div => a * 1e9,
            Two::Mod => b + a * 1e-6,
            Two::Min | Two::Max => a.max(b),
            Two::Pow => 1e18,
            Two::Atan2 => 4.0,
            Two::Less | Two::LessEq | Two::Equal | Two::And | Two::Or => 1.0,
        };
        self.emit(Op::Two(f, l, r), size)
    }
}

fn is_function(name: &str) -> bool {
    words::function(name).is_some()
}

fn known_functions(dialect: Dialect) -> impl Iterator<Item = &'static str> {
    words::entries(dialect).flat_map(|e| e.names.iter().copied())
}

fn usage(name: &str) -> &'static str {
    words::function(name).map_or("", |e| e.usage)
}

/// Which picture `pic2` and `pixel2` read, from 0, and how.
fn picture(name: &str) -> Option<(usize, Grain)> {
    let (number, grain) = match name.strip_prefix("pixel") {
        Some(number) => (number, Grain::Pixel),
        None => (name.strip_prefix("pic")?, Grain::Smooth),
    };
    let k = ["1", "2", "3", "4"].iter().position(|n| *n == number)?;
    Some((k, grain))
}
