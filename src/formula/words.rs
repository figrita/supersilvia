// SPDX-License-Identifier: AGPL-3.0-or-later

//! The functions and names a formula has, as the node's own list shows them and as a
//! misspelling is matched against.

use super::Dialect;

/// One line of the list.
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

/// The names that hold a value without being given one.
pub const NAMES: &[Entry] = &[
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
];

pub const FUNCTIONS: &[Entry] = &[
    c(
        &["pic1", "pic2", "pic3", "pic4"],
        "pic1(x, y)",
        "A picture's color at any place",
    ),
    c(
        &["pic1", "pic2", "pic3", "pic4"],
        "pic1(x, y, wrap)",
        "The same, tiled past its edge; or clamp",
    ),
    c(
        &["pixel1", "pixel2", "pixel3", "pixel4"],
        "pixel1(x, y)",
        "The one pixel there, unsmoothed. wrap or clamp too",
    ),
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
    f(
        &["if"],
        "if(a > b, 1, 0)",
        "The second where the first is true, or the third",
    ),
    f(&["sin"], "sin(a * tau)", "A wave, one every tau"),
    f(&["cos"], "cos(a * tau)", "The same, a quarter turn ahead"),
    f(&["tan"], "tan(a)", "Tangent"),
    f(&["abs"], "abs(a)", "Without its sign"),
    f(&["min"], "min(a, b)", "The smallest"),
    f(&["max"], "max(a, b)", "The largest"),
    f(&["clamp"], "clamp(a, 0, 1)", "Held between two numbers"),
    f(&["saturate", "sat"], "saturate(a)", "Held between 0 and 1"),
    f(&["mix", "lerp"], "mix(a, b, 0.5)", "From one to the other"),
    f(
        &["step"],
        "step(0.5, a)",
        "1 from the first number up, 0 below",
    ),
    f(
        &["smoothstep"],
        "smoothstep(0, 1, a)",
        "The same with a soft edge",
    ),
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
    f(&["atan2"], "atan2(y, x)", "The angle to a point"),
    f(&["asin"], "asin(a)", "The angle with this sine"),
    f(&["acos"], "acos(a)", "The angle with this cosine"),
    f(&["atan"], "atan(a)", "The angle with this tangent"),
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
    f(
        &["wrap"],
        "wrap(a, -1, 1)",
        "Taken round between two numbers",
    ),
    f(&["sign"], "sign(a)", "-1, 0 or 1"),
    f(&["above"], "above(a, b)", "1 or 0, as a > b"),
    f(&["below"], "below(a, b)", "1 or 0, as a < b"),
    f(&["equal"], "equal(a, b)", "1 or 0, as a == b"),
    f(
        &["noise"],
        "noise(x * 3, y * 3, a)",
        "Soft random shapes, 0 to 1",
    ),
    f(
        &["random", "rand"],
        "random(item, a)",
        "0 to 1, its own for each whole number",
    ),
    f(
        &["sum"],
        "sum(i, 1, 8, sin(i * a) / i)",
        "Added up with i from 1 to 8",
    ),
    f(
        &["average"],
        "average(i, 1, 8, sin(i * a))",
        "The same, divided by how many",
    ),
    f(
        &["product"],
        "product(i, 1, 4, a + i)",
        "The same, multiplied",
    ),
    n(
        &["before"],
        "r = before(r, 0) + a",
        "A name's value at the list's item before",
    ),
];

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
