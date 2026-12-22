// SPDX-License-Identifier: AGPL-3.0-or-later

//! Numbers written into words: a template with a place in it for each number.
//!
//! `{a}` to `{d}` are the four numbers, and after a colon a place says how its number is
//! written by showing it: `{a:0.0}` is one decimal, `{a:000}` at least three digits. A place
//! that names nothing here stays in the text as it was typed, so a slip is seen where it was
//! made. `{{` and `}}` are the braces themselves.

use crate::graph::NodeId;
use crate::graph::PortType::{Text, UniformNumber};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OutputDef, OutputKind, TickContext,
    ValueDef, ValueKind,
};
use std::fmt::Write as _;

/// The numbers, in the order their places are lettered.
const NUMBERS: [&str; 4] = ["a", "b", "c", "d"];

const fn number(key: &'static str, label: &'static str) -> InputDef {
    InputDef {
        key,
        label,
        ty: UniformNumber,
        control: Control::num(0.0, -100.0, 100.0, 0.01, ""),
    }
}

pub static DEF: NodeDef = NodeDef {
    slug: "format",
    category: Category::Text,
    icon: "🏷",
    label: "Format",
    tooltip: "Numbers written into text. {a} to {d} in the Template are A to D, and a colon says \
              how one is written: {a:0.0} with one decimal, {a:000} with three digits. {{ is a \
              brace.",
    width: Some(232.0),
    inputs: &[
        InputDef {
            key: "template",
            label: "Template",
            ty: Text,
            control: Control::None,
        },
        number("a", "A"),
        number("b", "B"),
        number("c", "C"),
        number("d", "D"),
    ],
    outputs: &[OutputDef {
        key: "text",
        label: "Text",
        ty: Text,
        kind: OutputKind::Text,
        ..OutputDef::EMPTY
    }],
    values: &[ValueDef {
        key: "template",
        label: "",
        kind: ValueKind::Text {
            rows: 2,
            placeholder: "{a:0.0} bpm",
            default: "{a}",
        },
    }],
    cpu: Some(CpuDef {
        create: || Box::new(Format::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// The text it is writing, kept so a tick writes into the storage of the last one.
#[derive(Default)]
struct Format {
    text: String,
}

impl CpuNode for Format {
    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let numbers = NUMBERS.map(|key| ctx.input(id, key));
        self.text.clear();
        write(&mut self.text, ctx.text(id, "template"), &numbers);
        ctx.publish_text(id, "text", &self.text);
    }
}

/// `template` into `out` with each place's number in it.
fn write(out: &mut String, template: &str, numbers: &[f64; 4]) {
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        if from.starts_with("{{") || from.starts_with("}}") {
            out.push_str(&from[..1]);
            rest = &from[2..];
            continue;
        }
        let place = from
            .find('}')
            .filter(|_| from.starts_with('{'))
            .and_then(|end| Some((end, Place::read(&from[1..end])?)));
        if let Some((end, place)) = place {
            place.write(out, numbers[place.number]);
            rest = &from[end + 1..];
        } else {
            out.push_str(&from[..1]);
            rest = &from[1..];
        }
    }
    out.push_str(rest);
}

/// The most digits a place pads to on either side of its point: past what an `f64` holds.
const DIGITS: usize = 20;

/// One place in a template: which number, and how it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    number: usize,
    /// Its least whole digits and its decimals, or `None` for as many decimals as it takes, up
    /// to two.
    shape: Option<(usize, usize)>,
}

impl Place {
    /// What is between the braces, or `None` where it is no place.
    fn read(inside: &str) -> Option<Self> {
        let (name, shape) = match inside.split_once(':') {
            Some((name, shape)) => (name, Some(shape.trim())),
            None => (inside, None),
        };
        let name = name.trim();
        let number = NUMBERS.iter().position(|n| n.eq_ignore_ascii_case(name))?;
        let shape = match shape {
            None => None,
            Some(shape) => {
                let (whole, decimals) = shape.split_once('.').unwrap_or((shape, ""));
                let zeros = |s: &str| s.bytes().all(|b| b == b'0') && s.len() <= DIGITS;
                if shape.is_empty() || shape == "." || !zeros(whole) || !zeros(decimals) {
                    return None;
                }
                Some((whole.len(), decimals.len()))
            }
        };
        Some(Self { number, shape })
    }

    fn write(self, out: &mut String, value: f64) {
        let start = out.len();
        let decimals = self.shape.map_or(2, |(_, decimals)| decimals);
        let _ = write!(out, "{:.decimals$}", value.abs());
        if self.shape.is_none() {
            let kept = out.trim_end_matches('0').trim_end_matches('.').len();
            out.truncate(kept.max(start + 1));
        }
        let digits = out[start..].find('.').unwrap_or(out.len() - start);
        for _ in digits..self.shape.map_or(0, |(whole, _)| whole) {
            out.insert(start, '0');
        }
        // A number that rounds to nothing has no sign.
        if value < 0.0 && out[start..].bytes().any(|b| (b'1'..=b'9').contains(&b)) {
            out.insert(start, '-');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::write;

    fn say(template: &str, numbers: [f64; 4]) -> String {
        let mut out = String::new();
        write(&mut out, template, &numbers);
        out
    }

    #[test]
    fn each_place_takes_its_own_number() {
        assert_eq!(
            say("{a} of {B}, {c}{d}", [3.0, 12.0, 0.5, 7.0]),
            "3 of 12, 0.57"
        );
        assert_eq!(say("{ a }", [1.0, 0.0, 0.0, 0.0]), "1");
        assert_eq!(say("no places\n", [1.0; 4]), "no places\n");
        assert_eq!(say("", [1.0; 4]), "");
    }

    #[test]
    fn a_place_shows_how_its_number_is_written() {
        for (place, value, want) in [
            ("{a}", 120.0, "120"),
            ("{a}", 100.0, "100"),
            ("{a}", 0.0, "0"),
            ("{a}", 120.5, "120.5"),
            ("{a}", 1.0 / 3.0, "0.33"),
            ("{a}", -0.001, "0"),
            ("{a}", -2.5, "-2.5"),
            ("{a:0}", 2.6, "3"),
            ("{a:0.0}", 2.0, "2.0"),
            ("{a:0.000}", 2.0, "2.000"),
            ("{a:000}", 7.0, "007"),
            ("{a:00.0}", -7.25, "-07.2"),
            ("{a:.00}", 0.5, "0.50"),
            ("{a:00}", 12345.0, "12345"),
        ] {
            assert_eq!(
                say(place, [value, 0.0, 0.0, 0.0]),
                want,
                "{place} of {value}"
            );
        }
    }

    /// A slip is left in the text where it was made, and what is round it still works.
    #[test]
    fn what_is_no_place_stays_as_it_was_typed() {
        for typed in [
            "{e}",
            "{}",
            "{a:}",
            "{a:.}",
            "{a:x}",
            "{a:0,0}",
            "{a:0.0.0}",
            "{a",
            "a}",
            "{",
            "}",
            "{é}",
        ] {
            assert_eq!(say(typed, [1.0; 4]), typed);
        }
        assert_eq!(say("{x {a}", [1.0; 4]), "{x 1");
        assert_eq!(say("{{a}} is {a}", [1.0; 4]), "{a} is 1");
        assert_eq!(
            say(&format!("{{a:{}}}", "0".repeat(21)), [1.0; 4]).len(),
            25
        );
    }
}
