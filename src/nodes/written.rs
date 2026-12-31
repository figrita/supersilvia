// SPDX-License-Identifier: AGPL-3.0-or-later

//! Numbers in and out of words: Read Numbers finds the ones in a text, and List to Text writes a list
//! down. A few numbers in a sentence of your own are [Format](super::format)'s.

use crate::graph::NodeId;
use crate::graph::PortType::{ListNumber, Text, UniformNumber};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, InputDef, NodeDef, OptionDef, OptionKind, OutputDef,
    OutputKind, TickContext, ValueDef, ValueKind,
};
use std::fmt::Write as _;

pub static READ_NUMBERS: NodeDef = NodeDef {
    slug: "readnumbers",
    category: Category::Text,
    icon: "🧐",
    label: "Read Numbers",
    tooltip: "The numbers in a text, wherever they stand among its words. Number is the first of \
              them, and Numbers are all.",
    width: Some(232.0),
    inputs: &[InputDef {
        key: "words",
        label: "Text",
        ty: Text,
        control: Control::None,
    }],
    outputs: &[
        OutputDef {
            key: "number",
            label: "Number",
            ty: UniformNumber,
            kind: OutputKind::Uniform,
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "numbers",
            label: "Numbers",
            ty: ListNumber,
            kind: OutputKind::List,
            ..OutputDef::EMPTY
        },
    ],
    values: &[ValueDef {
        key: "words",
        label: "",
        kind: ValueKind::Text {
            rows: 2,
            placeholder: "3 chairs, 4.5 m",
            default: "",
        },
    }],
    cpu: Some(CpuDef {
        create: || Box::new(ReadNumbers),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

struct ReadNumbers;

impl CpuNode for ReadNumbers {
    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let numbers = read(ctx.text(id, "words"));
        match numbers.first() {
            Some(first) => ctx.publish(id, "number", *first),
            // No number is not a number of 0.
            None => ctx.withdraw(id, "number"),
        }
        ctx.publish_list(id, "numbers", numbers);
    }
}

/// The numbers in a text. A dash is a minus where nothing it could join stands before it, so `3-4` is
/// a 3 and a 4.
fn read(words: &str) -> Vec<f64> {
    let bytes = words.as_bytes();
    let digit = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
    let mut numbers = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let is_point = bytes[i] == b'.' && digit(i + 1);
        if !digit(i) && !is_point {
            i += 1;
            continue;
        }
        let start = i;
        while digit(i) {
            i += 1;
        }
        if bytes.get(i) == Some(&b'.') && digit(i + 1) {
            i += 1;
            while digit(i) {
                i += 1;
            }
        }
        let Ok(number) = words[start..i].parse::<f64>() else {
            continue;
        };
        let mut before = words[..start].chars().rev();
        let is_minus = matches!(before.next(), Some('-' | '−'))
            && !before.next().is_some_and(char::is_alphanumeric);
        numbers.push(if is_minus { -number } else { number });
    }
    numbers
}

const BETWEEN: OptionDef = OptionDef {
    key: "between",
    label: "Between",
    default: "comma",
    choices: &[("comma", "Comma"), ("space", "Space"), ("line", "New line")],
    kind: OptionKind::Runtime,
    ..OptionDef::EMPTY
};

pub static LIST_TO_TEXT: NodeDef = NodeDef {
    slug: "listtotext",
    category: Category::Text,
    icon: "🍢",
    label: "List to Text",
    tooltip: "Writes a list down as text, with a comma, a space or a new line between its items. \
              Decimals is the most places an item has after its point.",
    inputs: &[
        InputDef {
            key: "list",
            label: "List",
            ty: ListNumber,
            control: Control::None,
        },
        InputDef {
            key: "decimals",
            label: "Decimals",
            ty: UniformNumber,
            control: Control::num(2.0, 0.0, 6.0, 1.0, ""),
        },
    ],
    outputs: &[OutputDef {
        key: "text",
        label: "Text",
        ty: Text,
        kind: OutputKind::Text,
        ..OutputDef::EMPTY
    }],
    options: &[BETWEEN],
    cpu: Some(CpuDef {
        create: || Box::new(ListToText::default()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// The text it is writing, kept so a tick writes into the storage of the last one.
#[derive(Default)]
struct ListToText {
    text: String,
}

impl CpuNode for ListToText {
    fn reset(&mut self) {}

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        let between = match ctx.option(id, BETWEEN.key) {
            "space" => " ",
            "line" => "\n",
            _ => ", ",
        };
        let decimals = ctx.input(id, "decimals").round().clamp(0.0, 6.0) as usize;
        self.text.clear();
        write(&mut self.text, &ctx.list(id, "list"), decimals, between);
        ctx.publish_text(id, "text", &self.text);
    }
}

fn write(out: &mut String, list: &[f64], decimals: usize, between: &str) {
    for (nth, item) in list.iter().enumerate() {
        if nth > 0 {
            out.push_str(between);
        }
        let start = out.len();
        let _ = write!(out, "{item:.decimals$}");
        if decimals > 0 {
            let kept = out.trim_end_matches('0').trim_end_matches('.').len();
            out.truncate(kept.max(start + 1));
        }
        // A number that rounds to nothing has no sign.
        if &out[start..] == "-0" {
            out.remove(start);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{read, write};

    #[test]
    fn the_numbers_in_a_text_are_read_wherever_they_stand() {
        for (words, want) in [
            ("120 bpm", &[120.0][..]),
            ("x: -1.5, y: .25.", &[-1.5, 0.25]),
            ("3-4 of 10", &[3.0, 4.0, 10.0]),
            ("−2 and a - 7", &[-2.0, 7.0]),
            ("no numbers. at - all", &[]),
            ("1.2.3", &[1.2, 0.3]),
            ("a1b2 é5", &[1.0, 2.0, 5.0]),
        ] {
            assert_eq!(read(words), want, "{words}");
        }
    }

    #[test]
    fn a_list_is_written_with_no_more_decimals_than_it_needs() {
        let say = |list: &[f64], decimals, between| {
            let mut out = String::new();
            write(&mut out, list, decimals, between);
            out
        };
        assert_eq!(say(&[1.0, 0.5, 1.0 / 3.0], 2, ", "), "1, 0.5, 0.33");
        assert_eq!(say(&[100.0, -0.001, 0.0], 2, " "), "100 0 0");
        assert_eq!(say(&[100.0, 2.6, -0.2], 0, "\n"), "100\n3\n0");
        assert_eq!(say(&[], 2, ", "), "");
    }
}
