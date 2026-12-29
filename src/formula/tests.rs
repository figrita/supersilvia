// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;

fn number(text: &str) -> f64 {
    with(text, [2.0, 3.0, 5.0, 7.0])
}

fn with(text: &str, inputs: [f64; 4]) -> f64 {
    let program = parse(text, Dialect::Number).unwrap_or_else(|f| panic!("{text}: {f:?}"));
    program.eval(0, &|i| inputs[i], (0, 1), &mut Scratch::default())
}

fn says(text: &str) -> String {
    let fault = parse(text, Dialect::Number).expect_err(text);
    format!("{}: {}", fault.line, fault.says)
}

#[test]
fn signs_bind_as_they_do_on_paper() {
    for (text, is) in [
        ("1 + 2 * 3", 7.0),
        ("(1 + 2) * 3", 9.0),
        ("8 - 3 - 2", 3.0),
        ("8 / 4 / 2", 1.0),
        ("2 ^ 3 ^ 2", 512.0),
        ("-2 ^ 2", -4.0),
        ("(-2) ^ 2", 4.0),
        ("(-2) ^ 3", -8.0),
        ("(-2) ^ (1 + 4)", -32.0),
        ("2 ^ -1", 0.5),
        ("-a % 3", 1.0),
        ("a * -b", -6.0),
        ("1 + 1 < 3", 1.0),
        ("1 < 2 and 3 < 2", 0.0),
        ("0 && 0 || 1", 1.0),
        ("not 0 + 1", 0.0),
        ("not a > b", 1.0),
        ("!0", 1.0),
        ("a != 2", 0.0),
        ("a >= 2", 1.0),
        ("A + Sin(0)", 2.0),
        ("1.5e2 + .5", 150.5),
    ] {
        assert!(
            (number(text) - is).abs() < 1e-9,
            "{text} gave {}",
            number(text)
        );
    }
}

#[test]
fn lines_name_values_for_the_lines_after() {
    assert_eq!(
        number("r = a * 2 // twice\n\nr = r + 1; r *= 2\nr + 0.5"),
        10.5
    );
    assert_eq!(number("r = a +\n  b\nmax(r,\n  1)"), 5.0);
    assert_eq!(number("r = a * 2"), 4.0, "a last line may have a name");
    assert_eq!(number(""), 0.0);
    assert_eq!(number("// only words"), 0.0);
    let p = parse("out2 = a\nq = b\nout3 = q * 2", Dialect::Number).unwrap();
    let at = |k| {
        p.eval(
            k,
            &|i| [2.0, 3.0, 0.0, 0.0][i],
            (0, 1),
            &mut Scratch::default(),
        )
    };
    assert_eq!([at(0), at(1), at(2), at(3)], [3.0, 2.0, 6.0, 0.0]);
}

#[test]
fn points_and_sums_and_choices() {
    assert_eq!(number("p = (a, b)\nq = p * 2 + 1\nq.x * 100 + q.y"), 507.0);
    assert!((number("length(turn((a, 0), 1.2))") - 2.0).abs() < 1e-9);
    assert_eq!(number("dot((a, b), (1, 10))"), 32.0);
    assert_eq!(number("sum(i, 1, 4, i * a)"), 20.0);
    assert_eq!(number("sum(i, 1, a + 2, i)"), 10.0);
    assert_eq!(number("average(i, 1, 4, i)"), 2.5);
    assert_eq!(number("product(i, 1, 4, i)"), 24.0);
    assert_eq!(number("sum(i, 1, 3, sum(j, 1, i, j))"), 10.0);
    assert_eq!(number("sum(i, 3, 1, i)"), 0.0);
    assert_eq!(number("if(a > b, 10, if(a == 2, 20, 30))"), 20.0);
    assert_eq!(number("wrap(5, -1, 1)"), -1.0);
}

#[test]
fn no_answer_is_zero_and_nothing_is_infinite() {
    for (text, is) in [
        ("a / 0", 0.0),
        ("a % 0", 0.0),
        ("sqrt(-4)", 0.0),
        ("log(0)", 0.0),
        ("log(-1)", 0.0),
        ("(-2) ^ 0.5", 0.0),
        ("0 ^ -1", 0.0),
        ("0 ^ (a - 2)", 1.0),
        ("asin(9) - asin(1)", 0.0),
        ("atan2(0, 0)", 0.0),
        ("smoothstep(1, 0, 0.25)", 0.84375),
        ("smoothstep(1, 1, 2)", 1.0),
        ("(1\n + 2\n) * max(3,\n 4)\n", 12.0),
    ] {
        assert!(
            (number(text) - is).abs() < 1e-9,
            "{text} gave {}",
            number(text)
        );
    }
    for text in [
        "exp(a) ^ b",
        "exp(a)*exp(a)*exp(a)*exp(a)*exp(a)",
        "tan(a)/a",
        "1/a^4/a^4",
    ] {
        for a in [f64::NAN, f64::INFINITY, -f64::INFINITY, 1e300, 1e-9, 0.0] {
            let v = with(text, [a, 1e300, 0.0, 0.0]);
            assert!(v.abs() <= 1e9, "{text} of {a} gave {v}");
        }
    }
}

/// The Hz of a note, in between two keys too, over the whole of a piano and past it.
#[test]
fn a_note_is_its_pitch() {
    assert!((number("hz(69)") - 440.0).abs() < 1e-9);
    for note in [0.0, 21.0, 60.0, 60.5, 108.0, 127.0] {
        let is = 440.0 * 2f64.powf((note - 69.0) / 12.0);
        let got = with("hz(a)", [note, 0.0, 0.0, 0.0]);
        assert!((got / is - 1.0).abs() < 1e-9, "{note}: {got}");
        let back = with("note(a)", [is, 0.0, 0.0, 0.0]);
        assert!((back - note).abs() < 1e-9, "{note}: {back}");
    }
}

#[test]
fn a_name_is_carried_from_item_to_item() {
    let p = parse("r = before(r, 10) + a\nr", Dialect::Number).unwrap();
    let run = || {
        let mut carried = Scratch::default();
        (0..4)
            .map(|k| p.eval(0, &|_| k as f64, (k, 4), &mut carried))
            .collect::<Vec<_>>()
    };
    assert_eq!(run(), [10.0, 11.0, 13.0, 16.0]);
    // Two names that read each other, only one of them the result.
    let p = parse(
        "p = before(q, 1)\nq = before(p, 2) + before(q, 1)\nq",
        Dialect::Number,
    )
    .unwrap();
    let mut carried = Scratch::default();
    let got: Vec<f64> = (0..4)
        .map(|k| p.eval(0, &|_| 0.0, (k, 4), &mut carried))
        .collect();
    assert_eq!(got, [3.0, 4.0, 7.0, 11.0]);
}

#[test]
fn a_mistake_is_said_in_plain_words() {
    for (text, is) in [
        (
            "sin(t)",
            "1: No time in here: cable a gear's Phase into A and write a",
        ),
        (
            "r = 1\nr + radus",
            "2: Nothing is called radus. Is it radius?",
        ),
        (
            "smothstep(0, 1, a)",
            "1: Nothing is called smothstep. Is it smoothstep?",
        ),
        ("2a", "1: A sign is missing before this, such as *"),
        ("a = = 2", "1: To compare, write =="),
        ("if(a = 1, 1, 2)", "1: To compare, write =="),
        ("(a + 1", "1: This ( is never closed"),
        ("(a\n  + 1\nb = 2", "1: This ( is never closed"),
        ("(a, 1, 2)", "1: Colors are for the Color Formula node"),
        ("a + 1)", "1: This ) has no ( before it"),
        ("a +", "1: The line stops too soon"),
        (
            "a\nb",
            "1: Nothing uses this line: name it, as in r = ..., or put it last",
        ),
        ("clamp(a, 1)", "1: Write it as clamp(a, 0, 1)"),
        ("sin", "1: sin needs brackets, as in sin(a * tau)"),
        ("sin = 2", "1: sin is taken: call this something else"),
        (
            "pic1(x, y)",
            "1: The Color Formula node reads pictures, not this one",
        ),
        (
            "(x, y)",
            "1: The last line is a point: end on one number, such as its .x",
        ),
        ("a $ b", "1: $ means nothing here"),
        ("x(1)", "1: A sign is missing after x, such as *"),
        ("r = before(q, 0)", "1: No line gives q a value to carry"),
        (
            "pixel1(x, y)",
            "1: The Color Formula node reads pictures, not this one",
        ),
        (
            "x + px1",
            "1: The Color Formula node reads pictures, not this one",
        ),
    ] {
        assert_eq!(says(text), is, "{text}");
    }
    let fault = parse("r = 1\nr + radus", Dialect::Number).unwrap_err();
    assert_eq!((fault.start, fault.end), (10, 15));
    let fault = parse("lum(pic1(x, y)) + pic1(x)", Dialect::Color).unwrap_err();
    assert_eq!(fault.says, "Say where, as in pic1(x, y)");
    for (text, is) in [
        ("pixel2(x)", "Say where, as in pixel1(x, y)"),
        (
            "pixel1(x, y, 3)",
            "Past its edge it can wrap, clamp or mirror",
        ),
        (
            "pixel(x, y)",
            "Write pixel1(x, y) for one pixel of Picture 1",
        ),
        (
            "pic1(x + px, y)",
            "Write px1 for the size of Picture 1's pixels",
        ),
        ("pixel3 = 1", "pixel3 is taken: call this something else"),
        ("pixel5(x, y)", "Nothing is called pixel5. Is it pixel1?"),
    ] {
        assert_eq!(parse(text, Dialect::Color).unwrap_err().says, is, "{text}");
    }
}

#[test]
fn a_hostile_formula_is_refused() {
    let long = "1+".repeat(MAX_TEXT);
    let deep = |n| format!("{}1{}", "(".repeat(n), ")".repeat(n));
    let minus = format!("{}1", "-".repeat(7000));
    let not = format!("{}1", "not ".repeat(1900));
    let power = format!("{}1", "1^".repeat(3900));
    let loops = "sum(i,1,200,sum(j,1,200,i*j))";
    let nested = "sum(i,1,9,sum(j,1,9,sum(k,1,9,sum(l,1,9,l))))";
    let numbers = vec!["1"; MAX_NUMBERS + 1].join("+");
    let doubling = format!("r = pic1(x, y)\n{}r", "r = pic1(r.r, r.g)\n".repeat(80));
    for text in [
        &long,
        &deep(3000),
        &minus,
        &not,
        &power,
        loops,
        nested,
        &numbers,
        &doubling,
        "sum(i,1,999999999,i)",
        "sum(i, 1, 65, pic1(i, y))",
        "sum(i, 1, 33, pic1(i, y)) + sum(i, 1, 32, pixel2(i, y, wrap))",
    ] {
        let fault = parse(text, Dialect::Color).expect_err(text);
        assert!(fault.says.len() < 80, "{}", fault.says);
    }
    assert!(parse(&deep(MAX_DEPTH - 1), Dialect::Number).is_ok());
    // Long and flat: nothing here recurses with the length.
    let flat = vec!["a"; 1300].join("+");
    assert_eq!(number(&flat), 2600.0);
    for junk in [
        "\u{0}",
        "\u{1f3a8}",
        "é = 2",
        "((((",
        ",,,",
        ".",
        "1..2",
        "a.b.c",
        "sum(",
        "before(",
    ] {
        let _ = parse(junk, Dialect::Number).unwrap_err();
    }
}

#[test]
fn changing_a_number_changes_no_code() {
    let code = |text| parse(text, Dialect::Color).unwrap().code();
    let of = "pic1(x * 1.5, y + sin(a) * 0.25) * 0.9";
    assert_eq!(
        code(of),
        code("pic1(x * 1.7, y + sin(a) * 25) * 99 // brighter")
    );
    assert_ne!(code(of), code("pic1(x * 1.5, y - sin(a) * 0.25) * 0.9"));
    assert_ne!(code("sum(i, 1, 3, i)"), code("sum(i, 1, 4, i)"));
}

/// A pixel's size is a name like any other, which a line may give a value of its own.
#[test]
fn px1_can_be_a_name_of_ones_own() {
    let code = |text| parse(text, Dialect::Color).unwrap().code();
    assert_eq!(code("px1 = a\npic1(px1, y)"), code("pic1(a, y)"));
    assert_ne!(code("pic1(x, y)"), code("pixel1(x, y)"));
    assert_ne!(code("pic1(px1, y)"), code("pic1(px2, y)"));
}

#[test]
fn every_function_listed_works_as_written() {
    for entry in words::GROUPS.iter().flat_map(|g| g.entries) {
        let dialect = entry.only.unwrap_or(Dialect::Number);
        for name in entry.names {
            let text = entry.usage.replacen(entry.names[0], name, 1);
            parse(&text, dialect).unwrap_or_else(|f| panic!("{text}: {f:?}"));
        }
    }
}

#[test]
fn every_recipe_works_as_written() {
    for recipe in words::RECIPES {
        parse(recipe.text, recipe.dialect).unwrap_or_else(|f| panic!("{}: {f:?}", recipe.name));
    }
}

#[test]
fn a_function_is_put_in_without_what_its_usage_does_around_it() {
    let call = |name: &str| words::function(name).unwrap().call(name);
    assert_eq!(call("turn"), "turn((x, y), a)");
    assert_eq!(call("rotate"), "rotate((x, y), a)");
    assert_eq!(call("before"), "before(r, 0)");
    assert_eq!(call("lerp"), "lerp(a, b, 0.5)");
    let turn = call("turn");
    let parts: Vec<&str> = words::parts(&turn).into_iter().map(|p| &turn[p]).collect();
    assert_eq!(parts, ["(x, y)", " a"]);
}

/// The text of each stretch that has an ink of its own.
fn inked(text: &str, dialect: Dialect) -> Vec<(&str, Ink)> {
    let spans = spans(text, dialect);
    let mut at = 0;
    for span in &spans {
        assert_eq!(span.start, at, "no letter is left out");
        at = span.end;
    }
    assert_eq!(at, text.len());
    spans
        .iter()
        .filter(|s| s.ink != Ink::Plain)
        .map(|s| (&text[s.start..s.end], s.ink))
        .collect()
}

#[test]
fn each_word_of_a_formula_is_colored_by_what_it_is() {
    assert_eq!(
        inked(
            "wave = 2 * sin(a) // up\npic1(x, wave) @ wrod",
            Dialect::Color
        ),
        [
            ("wave", Ink::Own),
            ("2", Ink::Number),
            ("sin", Ink::Function),
            ("a", Ink::Given),
            ("// up", Ink::Remark),
            ("pic1", Ink::Picture),
            ("x", Ink::Given),
            ("wave", Ink::Own),
        ]
    );
    // A loop's own counter, a name taken over, and a word the other node has.
    assert_eq!(
        inked("sum(i, 1, 2, i)", Dialect::Number)[1],
        ("i", Ink::Own)
    );
    assert_eq!(inked("RADIUS = 1", Dialect::Number)[0].1, Ink::Own);
    assert_eq!(inked("pic1", Dialect::Number), []);
    // Half typed, it is colored as far as it goes.
    assert_eq!(inked("sin(", Dialect::Number), [("sin", Ink::Function)]);
}

#[test]
fn what_is_typed_can_be_finished() {
    let names = |text: &str, dialect| match hint(text, text.len(), dialect) {
        Some(Hint::Finish { names, start, end }) => {
            assert_eq!(end, text.len());
            assert!(names.iter().all(|n| n.starts_with(&text[start..end])));
            names
        }
        _ => Vec::new(),
    };
    assert_eq!(names("a + smo", Dialect::Number), ["smoothstep"]);
    assert_eq!(names("ripple = 1\nri", Dialect::Number), ["ripple"]);
    assert_eq!(
        names("pic", Dialect::Color),
        ["pic1", "pic2", "pic3", "pic4"]
    );
    assert_eq!(names("pic", Dialect::Number), [""; 0]);
    assert_eq!(
        names("s", Dialect::Number),
        [""; 0],
        "one letter says little"
    );
    assert_eq!(names("sin", Dialect::Number), [""; 0], "it is whole");
    assert_eq!(names("// smo", Dialect::Number), [""; 0]);
}

#[test]
fn a_function_says_what_it_takes_and_where_the_caret_is_in_it() {
    let takes = |text: &str| {
        let caret = text.find('|').unwrap();
        let text = text.replace('|', "");
        match hint(&text, caret, Dialect::Number) {
            Some(Hint::Takes { usage, part, .. }) => Some((usage, part)),
            _ => None,
        }
    };
    let at = |usage: &str, part| Some((usage.to_string(), part));
    assert_eq!(takes("smoothstep|"), at("smoothstep(0, 1, a)", None));
    assert_eq!(takes("smoothstep(|"), at("smoothstep(0, 1, a)", Some(0)));
    assert_eq!(
        takes("smoothstep(0, 1, |)"),
        at("smoothstep(0, 1, a)", Some(2))
    );
    assert_eq!(takes("turn((x, |y), a)"), at("turn((x, y), a)", Some(0)));
    assert_eq!(takes("mix(sin(a), |"), at("mix(a, b, 0.5)", Some(1)));
    assert_eq!(takes("sin(a)|"), None);
    assert_eq!(takes("(x, |"), None);
}

#[test]
fn a_broken_formula_keeps_the_last_that_worked_and_saves_both() {
    let mut f = Formula::new("a * 2", Dialect::Number);
    assert_eq!(serde_json::to_string(&f).unwrap(), "\"a * 2\"");
    f.write("a * ".into(), Dialect::Number, None);
    assert_eq!(f.program().source(), "a * 2");
    let saved = serde_json::to_string(&f).unwrap();
    let mut back: Formula = serde_json::from_str(&saved).unwrap();
    back.settle(Dialect::Number);
    assert_eq!(back, f);
}
