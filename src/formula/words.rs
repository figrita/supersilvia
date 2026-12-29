// SPDX-License-Identifier: AGPL-3.0-or-later

//! The functions and names a formula has, as the node's card shows them, as typing is finished
//! from them and as a misspelling is matched against them; and the formulas to start from.

use super::Dialect;

/// One line of the card.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    /// Its name, then every other spelling it answers to.
    pub names: &'static [&'static str],
    /// How it is written. A formula of its own: a test compiles each.
    pub usage: &'static str,
    pub about: &'static str,
    /// The one node that has it, where it is not both.
    pub only: Option<Dialect>,
}

impl Entry {
    pub fn is_for(&self, dialect: Dialect) -> bool {
        self.only.is_none_or(|only| only == dialect)
    }

    /// Whether it is used with brackets, rather than being a value itself.
    pub fn is_function(&self) -> bool {
        self.opening().is_some()
    }

    /// Where in [`Self::usage`] its own bracket opens.
    fn opening(&self) -> Option<usize> {
        let name = self.names[0];
        self.usage
            .match_indices(name)
            .map(|(at, _)| at + name.len())
            .find(|&end| self.usage[end..].starts_with('('))
    }

    /// The function alone as `name` writes it, without what its usage does around it:
    /// `turn((x, y), a)`. Another name is itself.
    pub fn call(&self, name: &str) -> String {
        let Some(open) = self.opening() else {
            return name.to_string();
        };
        let close = parts(&self.usage[open..])
            .last()
            .map_or(self.usage.len(), |part| open + part.end + 1);
        format!("{name}{}", &self.usage[open..close])
    }
}

const fn f(names: &'static [&'static str], usage: &'static str, about: &'static str) -> Entry {
    Entry {
        names,
        usage,
        about,
        only: None,
    }
}

const fn c(names: &'static [&'static str], usage: &'static str, about: &'static str) -> Entry {
    Entry {
        names,
        usage,
        about,
        only: Some(Dialect::Color),
    }
}

const fn n(names: &'static [&'static str], usage: &'static str, about: &'static str) -> Entry {
    Entry {
        names,
        usage,
        about,
        only: Some(Dialect::Number),
    }
}

/// Entries that belong together, under the heading the card gives them.
#[derive(Debug, Clone, Copy)]
pub struct Group {
    pub title: &'static str,
    pub entries: &'static [Entry],
}

pub const GROUPS: &[Group] = &[
    Group {
        title: "What it is given",
        entries: &[
            f(&["a", "b", "c", "d"], "a", "The node's number inputs"),
            f(
                &["x", "y"],
                "x",
                "The pixel's place: 0 at the center, 1 at the top",
            ),
            f(
                &["radius"],
                "radius",
                "How far the pixel is from the center",
            ),
            f(
                &["angle"],
                "angle",
                "Which way it is from the center, 0 to tau",
            ),
            f(&["pi", "tau"], "tau", "Half a turn and a whole one"),
            n(
                &["item", "items"],
                "item",
                "Which item of a list this is, from 0, and how many",
            ),
            c(
                &["px1", "px2", "px3", "px4"],
                "px1",
                "The size of a picture's pixels: x + px1 is one over",
            ),
            n(
                &["out2", "out3", "out4"],
                "out2 = b; a",
                "Fills one of the other outputs",
            ),
        ],
    },
    Group {
        title: "Pictures",
        entries: &[
            c(
                &["pic1", "pic2", "pic3", "pic4"],
                "pic1(x, y)",
                "A picture's color at any place",
            ),
            c(
                &["pic1", "pic2", "pic3", "pic4"],
                "pic1(x, y, wrap)",
                "A picture tiled past its edge. clamp holds the edge",
            ),
            c(
                &["pixel1", "pixel2", "pixel3", "pixel4"],
                "pixel1(x, y)",
                "The one pixel there, unsmoothed. wrap or clamp too",
            ),
        ],
    },
    Group {
        title: "Colors",
        entries: &[
            c(
                &["rgb"],
                "rgb(1, 0.5, 0)",
                "A color, as (1, 0.5, 0) is too. A fourth number is alpha",
            ),
            c(
                &["hsv"],
                "hsv(0.6, 1, 1)",
                "A color from hue, saturation and value",
            ),
            c(
                &["hsl"],
                "hsl(0.6, 1, 0.5)",
                "A color from hue, saturation and lightness",
            ),
            c(
                &["lum", "luma", "luminance"],
                "lum(pic1(x, y))",
                "How bright a color is",
            ),
        ],
    },
    Group {
        title: "Choosing",
        entries: &[
            f(
                &["if"],
                "if(a > b, 1, 0)",
                "The second where the first is true, or the third",
            ),
            f(
                &["step"],
                "step(0.5, a)",
                "1 from the first number up, 0 below",
            ),
            f(
                &["smoothstep"],
                "smoothstep(0, 1, a)",
                "A step from 0 to 1 with a soft edge",
            ),
            f(&["above"], "above(a, b)", "1 or 0, as a > b"),
            f(&["below"], "below(a, b)", "1 or 0, as a < b"),
            f(&["equal"], "equal(a, b)", "1 or 0, as a == b"),
        ],
    },
    Group {
        title: "Blending and limits",
        entries: &[
            f(&["mix", "lerp"], "mix(a, b, 0.5)", "From one to the other"),
            f(&["min"], "min(a, b)", "The smallest"),
            f(&["max"], "max(a, b)", "The largest"),
            f(&["clamp"], "clamp(a, 0, 1)", "Held between two numbers"),
            f(&["saturate", "sat"], "saturate(a)", "Held between 0 and 1"),
            f(
                &["wrap"],
                "wrap(a, -1, 1)",
                "Taken round between two numbers",
            ),
        ],
    },
    Group {
        title: "Chance",
        entries: &[
            f(
                &["noise"],
                "noise(x * 3, y * 3, a)",
                "Soft random shapes, 0 to 1",
            ),
            f(
                &["random", "rand"],
                "random(floor(x * 8), a)",
                "0 to 1, its own for each whole number",
            ),
        ],
    },
    Group {
        title: "Waves and angles",
        entries: &[
            f(&["sin"], "sin(a * tau)", "A wave, one every tau"),
            f(
                &["cos"],
                "cos(a * tau)",
                "A wave, a quarter turn ahead of sin",
            ),
            f(&["tan"], "tan(a)", "Tangent"),
            f(&["atan2"], "atan2(y, x)", "The angle to a point"),
            f(&["asin"], "asin(a)", "The angle with this sine"),
            f(&["acos"], "acos(a)", "The angle with this cosine"),
            f(&["atan"], "atan(a)", "The angle with this tangent"),
        ],
    },
    Group {
        title: "Places",
        entries: &[
            f(&["length"], "length(x, y)", "How long, by Pythagoras"),
            f(
                &["turn", "rotate"],
                "length(turn((x, y), a))",
                "A point turned about the center",
            ),
            f(
                &["dot"],
                "dot((x, y), (a, b))",
                "Two points multiplied and added up",
            ),
        ],
    },
    Group {
        title: "Over and over",
        entries: &[
            f(
                &["sum"],
                "sum(i, 1, 8, sin(i * a) / i)",
                "Added up with i from 1 to 8",
            ),
            f(
                &["average"],
                "average(i, 1, 8, sin(i * a))",
                "The average, with i from 1 to 8",
            ),
            f(
                &["product"],
                "product(i, 1, 4, a + i)",
                "Multiplied together, with i from 1 to 4",
            ),
            n(
                &["before"],
                "r = before(r, 0) + a",
                "A name's value at the list's item before",
            ),
        ],
    },
    Group {
        title: "Powers",
        entries: &[
            f(&["sqrt"], "sqrt(a)", "Square root, 0 for a negative"),
            f(&["sqr"], "sqr(a)", "Times itself"),
            f(&["pow"], "pow(a, 2)", "To a power, as a^2"),
            f(&["exp"], "exp(a)", "e to a power"),
            f(
                &["log", "ln"],
                "log(a)",
                "Natural logarithm, 0 at and below 0",
            ),
            f(&["log2"], "log2(a)", "Base 2"),
            f(&["log10"], "log10(a)", "Base 10"),
            f(
                &["hz"],
                "hz(a)",
                "The pitch of a note: 60 is middle C, 69 is 440 Hz, 12 an octave",
            ),
            f(
                &["note"],
                "note(a)",
                "The note of a pitch in Hz, as hz the other way",
            ),
        ],
    },
    Group {
        title: "Whole numbers and signs",
        entries: &[
            f(&["floor"], "floor(a)", "The whole number below"),
            f(&["ceil"], "ceil(a)", "The whole number above"),
            f(&["round"], "round(a)", "The nearest whole number"),
            f(&["int", "trunc"], "int(a)", "Without its fraction"),
            f(&["frac", "fract"], "frac(a)", "Only its fraction"),
            f(
                &["mod", "fmod"],
                "mod(a, 3)",
                "What is left after dividing, as a % 3",
            ),
            f(&["abs"], "abs(a)", "Without its sign"),
            f(&["sign"], "sign(a)", "-1, 0 or 1"),
        ],
    },
];

/// Everything a formula of `dialect` can use.
pub fn entries(dialect: Dialect) -> impl Iterator<Item = &'static Entry> {
    GROUPS
        .iter()
        .flat_map(|g| g.entries)
        .filter(move |e| e.is_for(dialect))
}

/// The function called `name`, in either node.
pub fn function(name: &str) -> Option<&'static Entry> {
    GROUPS
        .iter()
        .flat_map(|g| g.entries)
        .find(|e| e.is_function() && e.names.contains(&name))
}

/// A whole formula to start from.
#[derive(Debug, Clone, Copy)]
pub struct Recipe {
    pub name: &'static str,
    pub about: &'static str,
    pub text: &'static str,
    pub dialect: Dialect,
}

/// Each makes something with nothing cabled but a picture, and moves with a Phase in A.
pub const RECIPES: &[Recipe] = &[
    Recipe {
        name: "Ripple",
        about: "Rings going out from the center",
        text: "0.5 + 0.5 * sin((radius * 6 - a) * tau)",
        dialect: Dialect::Number,
    },
    Recipe {
        name: "Petals",
        about: "Rings bent into a flower of six petals",
        text: "r = radius * (1 + 0.25 * cos(angle * 6))\n0.5 + 0.5 * sin((r * 4 - a) * tau)",
        dialect: Dialect::Number,
    },
    Recipe {
        name: "Spiral",
        about: "Three arms wound round the center",
        text: "0.5 + 0.5 * sin(angle * 3 + (radius * 3 - a) * tau)",
        dialect: Dialect::Number,
    },
    Recipe {
        name: "Checkers",
        about: "Squares, black and white by turns",
        text: "size = 0.25\n(floor(x / size) + floor(y / size)) % 2",
        dialect: Dialect::Number,
    },
    Recipe {
        name: "Clouds",
        about: "Two sizes of soft noise, one over the other",
        text: "big = noise(x * 2, y * 2, a)\nsmall = noise(x * 6, y * 6, a)\nmix(big, small, 0.3)",
        dialect: Dialect::Number,
    },
    Recipe {
        name: "Ripple",
        about: "Picture 1 seen through rings on water",
        text: "wave = 0.05 * sin((radius * 6 - a) * tau)\npic1((x, y) * (1 + wave))",
        dialect: Dialect::Color,
    },
    Recipe {
        name: "Swirl",
        about: "Picture 1 wound up at the center, and back",
        text: "wound = 3 * cos(a * tau) * exp(-radius * 2)\npic1(turn((x, y), wound))",
        dialect: Dialect::Color,
    },
    Recipe {
        name: "Kaleidoscope",
        about: "One slice of Picture 1, mirrored six times round",
        text: "slice = tau / 6\nway = abs(wrap(angle + a * tau, -slice / 2, slice / 2))\n\
               pic1(radius * cos(way), radius * sin(way))",
        dialect: Dialect::Color,
    },
    Recipe {
        name: "Mosaic",
        about: "Picture 1 in square tiles, each one color",
        text: "size = 0.1\npic1((floor(x / size) + 0.5) * size, (floor(y / size) + 0.5) * size)",
        dialect: Dialect::Color,
    },
    Recipe {
        name: "Color split",
        about: "Picture 1's red and blue pulled apart",
        text: "far = 0.03\nrgb(pic1(x + far, y).r, pic1(x, y).g, pic1(x - far, y).b)",
        dialect: Dialect::Color,
    },
];

/// Where each part between the brackets of `call` lies, up to the bracket that closes the
/// first one opened.
pub fn parts(call: &str) -> Vec<std::ops::Range<usize>> {
    let mut parts = Vec::new();
    let (mut deep, mut start) = (0_usize, 0);
    for (at, letter) in call.char_indices() {
        match letter {
            '(' => {
                deep += 1;
                if deep == 1 {
                    start = at + 1;
                }
            }
            ',' | ')' if deep == 1 => {
                parts.push(start..at);
                if letter == ')' {
                    break;
                }
                start = at + 1;
            }
            ')' => deep = deep.saturating_sub(1),
            _ => {}
        }
    }
    parts
}

/// The known name nearest to `word`, if one is near enough to be meant.
pub fn nearest<'a>(word: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let most = if word.chars().count() < 5 { 1 } else { 2 };
    names
        .filter(|n| n.len() > 1)
        .map(|n| (distance(word, n), n))
        .filter(|(d, n)| *d <= most && *d < n.len())
        .min_by_key(|(d, _)| *d)
        .map(|(_, n)| n)
}

/// How many letters put in, taken out, changed or swapped with the next make `a` into `b`.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().take(32).collect(), b.chars().collect());
    let mut rows = vec![(0..=b.len()).collect::<Vec<usize>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let mut best = (rows[i - 1][j] + 1)
                .min(row[j - 1] + 1)
                .min(rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}
