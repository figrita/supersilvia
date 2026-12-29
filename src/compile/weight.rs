// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a driver holds of a function while it compiles, worked out from the module's text.
//!
//! Every driver inlines: a function called in two places is there twice, and all it calls with
//! it. So a port at the end of a chain costs the chain, and a workspace's thumbnails, one for
//! each port along it, cost about the square of its length — a chain of 35 blends of a noise
//! took gigabytes. The text is short either way, since it holds each function once.

use std::collections::{BTreeMap, HashMap};

/// Every function of `module` in the order they are written: its name, and everything after it.
fn functions(module: &str) -> impl Iterator<Item = (&str, &str)> {
    let starts: Vec<usize> = (module.match_indices("fn "))
        .map(|(at, _)| at)
        .filter(|at| *at == 0 || module.as_bytes()[at - 1] == b'\n')
        .collect();
    (0..starts.len()).filter_map(move |i| {
        let end = starts.get(i + 1).copied().unwrap_or(module.len());
        let text = &module[starts[i] + 3..end];
        Some(text.split_at(text.find('(')?))
    })
}

/// Every word of a function's `body` with a parenthesis after it, and where that is.
fn calls(body: &str) -> impl Iterator<Item = (usize, &str)> {
    body.match_indices('(').skip(1).map(|(at, _)| {
        let before = &body[..at];
        let word = before
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(before, |p| &before[p + 1..]);
        (at, word)
    })
}

/// Which stretches of `body` a loop runs: from its keyword to its closing brace.
fn loops(body: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    for key in ["for (", "while (", "loop {"] {
        for (start, _) in body.match_indices(key) {
            if body[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            let mut depth = 0;
            let end = body[start..].char_indices().find(|(_, c)| {
                depth += match c {
                    '{' => 1,
                    '}' => -1,
                    _ => 0,
                };
                *c == '}' && depth == 0
            });
            found.push(start..end.map_or(body.len(), |(at, _)| start + at));
        }
    }
    found
}

/// The functions `of` names that one fragment runs, and how often: more than once where one is
/// called in two places, in a loop, or by a function that is. Every call of one `once` names counts
/// as one, loop or not.
///
/// Read from the text, callees above callers as the compiler emits them. What a function run more
/// than once calls in turn is not followed, since it will run somewhere else.
pub(super) fn runs_of(
    module: &str,
    of: impl Fn(&str) -> bool,
    once: impl Fn(&str) -> bool,
) -> Vec<(&str, u64)> {
    let mut runs: HashMap<&str, u64> = HashMap::from([(super::wgsl::FRAGMENT_ENTRY, 1)]);
    let mut found = Vec::new();
    for (name, body) in functions(module).collect::<Vec<_>>().into_iter().rev() {
        let entry = u64::from(name.starts_with("cs_"));
        let times = runs.get(name).copied().unwrap_or(entry);
        if times == 0 {
            continue;
        }
        if of(name) {
            found.push((name, times));
            if times > 1 {
                continue;
            }
        }
        // By callee and by the `return` a call is in: a function leaves by one of its returns, so
        // of those only the busiest counts.
        let mut called: BTreeMap<(&str, Option<usize>), u64> = BTreeMap::new();
        let loops = loops(body);
        for (at, word) in calls(body) {
            let statement = body[..at].rfind([';', '{', '}']).map_or(0, |p| p + 1);
            let leaves = body[statement..at].trim_start().starts_with("return ");
            let looped = loops.iter().any(|l| l.contains(&at));
            *called
                .entry((word, leaves.then_some(statement)))
                .or_insert(0) += 1 + u64::from(looped);
        }
        let mut inside: HashMap<&str, (u64, u64)> = HashMap::new();
        for ((word, leaves), n) in called {
            let (always, leaving) = inside.entry(word).or_insert((0, 0));
            match leaves {
                None => *always += n,
                Some(_) => *leaving = (*leaving).max(n),
            }
        }
        for (word, (always, leaving)) in inside {
            let each = if once(name) { 1 } else { always + leaving };
            let runs = runs.entry(word).or_insert(0);
            *runs = runs.saturating_add(times.saturating_mul(each));
        }
    }
    found
}

/// Every function of `module` by name, and how long its text is with every call in it written
/// out, in bytes. A function is weighed by those above it in the text, as the compiler emits
/// them, and never past `u64`.
pub(super) fn written_out(module: &str) -> HashMap<&str, u64> {
    let mut weights: HashMap<&str, u64> = HashMap::new();
    for (name, body) in functions(module) {
        let own = (name.len() + body.len()) as u64;
        let weight = calls(body).fold(own, |sum, (_, word)| {
            sum.saturating_add(weights.get(word).copied().unwrap_or(0))
        });
        weights.insert(name, weight);
    }
    weights
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_counts_for_everything_it_brings() {
        let module = "fn a(x: f32) -> f32 { return x; }\n\
                      fn b(x: f32) -> f32 { return a(x) + a(max(x, 0.0)); }\n\
                      fn c(x: f32) -> f32 { return b(b(x)); }\n";
        let weights = written_out(module);
        let own = |name: &str| {
            let line = module.lines().find(|l| l[3..].starts_with(name)).unwrap();
            line.len() as u64 - 2
        };
        assert_eq!(weights["a"], own("a"));
        assert_eq!(weights["b"], own("b") + 2 * weights["a"]);
        assert_eq!(weights["c"], own("c") + 2 * weights["b"]);
    }

    #[test]
    fn a_loop_two_calls_and_a_busy_caller_run_a_function_often() {
        let module = |b: &str, main: &str| {
            format!(
                "fn costly(x: f32) -> f32 {{ return x; }}\n\
                 fn b(x: f32) -> f32 {{ {b} }}\n\
                 fn fs_main(x: f32) -> f32 {{ {main} }}\n"
            )
        };
        let often = |b: &str, main: &str| {
            runs_of(&module(b, main), |f| f == "costly", |f| f == "quiet")
                .iter()
                .any(|(_, times)| *times > 1)
        };
        let once = "return costly(x);";
        assert!(!often(once, "return b(x);"));
        assert!(!often("for (;;) { x; } return costly(x);", "return b(x);"));
        assert!(often("return costly(x) + costly(-x);", "return b(x);"));
        assert!(often(
            "for (;;) { if (x) { y; } costly(x); }",
            "return b(x);"
        ));
        assert!(often(once, "return b(x) + b(-x);"));
        assert!(often(once, "return b(x) + costly(x);"));
        assert!(!often("return costly(x) + costly(-x);", "return x;"));
        assert!(!often(
            "if (x) { return costly(x); } return costly(-x);",
            "return b(x);"
        ));
        let quiet = module("for (;;) { costly(x); }", "return b(x);").replace("fn b(", "fn quiet(");
        let quiet = quiet.replace("return b(x)", "return quiet(x)");
        let runs = runs_of(&quiet, |f| f == "costly", |f| f == "quiet");
        assert_eq!(runs, [("costly", 1)]);
    }
}
