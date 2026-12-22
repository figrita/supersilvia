// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a driver holds of a function while it compiles, worked out from the module's text.
//!
//! Every driver inlines: a function called in two places is there twice, and all it calls with
//! it. So a port at the end of a chain costs the chain, and a workspace's thumbnails, one for
//! each port along it, cost about the square of its length — a chain of 35 blends of a noise
//! took gigabytes. The text is short either way, since it holds each function once.

use std::collections::HashMap;

/// Every function of `module` by name, and how long its text is with every call in it written
/// out, in bytes. A function is weighed by those above it in the text, as the compiler emits
/// them, and never past `u64`.
pub(super) fn written_out(module: &str) -> HashMap<&str, u64> {
    let mut weights: HashMap<&str, u64> = HashMap::new();
    let starts: Vec<usize> = (module.match_indices("fn "))
        .map(|(at, _)| at)
        .filter(|at| *at == 0 || module.as_bytes()[at - 1] == b'\n')
        .collect();
    for (i, start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(module.len());
        let text = &module[start + 3..end];
        let Some(open) = text.find('(') else { continue };
        let (name, body) = text.split_at(open);
        let mut weight = text.len() as u64;
        for (at, _) in body.match_indices('(').skip(1) {
            let before = &body[..at];
            let word = before
                .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .map_or(before, |p| &before[p + 1..]);
            weight = weight.saturating_add(weights.get(word).copied().unwrap_or(0));
        }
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
}
