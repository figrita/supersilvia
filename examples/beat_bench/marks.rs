// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a track's beats are, as a person marked them. The format is in `main.rs`'s doc.

use std::fmt::Write as _;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub at: f64,
    pub downbeat: bool,
}

/// A track's beats in order, and the stretches that are not scored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub beats: Vec<Mark>,
    /// From a `break` to its `back`, or to the end.
    pub breaks: Vec<(f64, f64)>,
}

impl Marks {
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines: Vec<(f64, &str)> = Vec::new();
        for (n, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            // Audacity writes a label's frequencies on a line of their own.
            if line.trim().is_empty() || line.starts_with(['#', '\\']) {
                continue;
            }
            let tabs: Vec<&str> = line.split('\t').collect();
            let (at, word) = if tabs.len() >= 3 {
                // Audacity: from, to, label. A beat is where the label starts.
                (tabs[0], tabs[2])
            } else {
                let mut words = line.split_whitespace();
                (
                    words.next().unwrap_or_default(),
                    words.next().unwrap_or_default(),
                )
            };
            let at: f64 = (at.trim().parse())
                .ok()
                .filter(|at: &f64| at.is_finite())
                .ok_or_else(|| format!("line {}: {at:?} is not a time", n + 1))?;
            lines.push((at, word.trim()));
        }
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut marks = Self::default();
        let mut broke: Option<f64> = None;
        for (at, word) in lines {
            match word.to_ascii_lowercase().as_str() {
                "break" => broke = broke.or(Some(at)),
                "back" => marks.breaks.push((
                    broke.take().ok_or(format!("{at}: back before a break"))?,
                    at,
                )),
                "1" | "d" | "downbeat" => marks.beats.push(Mark { at, downbeat: true }),
                "" | "b" | "beat" => marks.beats.push(Mark {
                    at,
                    downbeat: false,
                }),
                number if number.parse::<u32>().is_ok() => marks.beats.push(Mark {
                    at,
                    downbeat: false,
                }),
                other => return Err(format!("{at}: {other:?} is not a mark")),
            }
        }
        if let Some(at) = broke {
            marks.breaks.push((at, f64::INFINITY));
        }
        Ok(marks)
    }

    /// The marks as [`Marks::parse`] reads them.
    pub fn written(&self) -> String {
        let mut lines: Vec<(f64, &str)> = (self.beats.iter())
            .map(|m| (m.at, if m.downbeat { " 1" } else { "" }))
            .collect();
        for &(from, to) in &self.breaks {
            lines.push((from, " break"));
            if to.is_finite() {
                lines.push((to, " back"));
            }
        }
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut text = String::new();
        for (at, word) in lines {
            let _ = writeln!(text, "{at:.4}{word}");
        }
        text
    }

    pub fn in_break(&self, at: f64) -> bool {
        self.breaks.iter().any(|&(from, to)| at >= from && at < to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_file_and_an_audacity_export_say_the_same() {
        let plain = "# a track\n0.5 1\n1.0\n1.5 3\n2 break\n4.25 back\n4.5 1\n";
        let audacity = "0.5\t0.5\t1\n\\\t100\t200\n1.0\t1.0\t\n1.5\t1.5\tb\n2.0\t2.0\tbreak\n\
                        4.25\t4.25\tback\n4.5\t4.5\tdownbeat\n";
        let marks = Marks::parse(plain).unwrap();
        assert_eq!(Marks::parse(audacity).unwrap(), marks);
        assert_eq!(Marks::parse(&marks.written()).unwrap(), marks);
        let downbeats: Vec<bool> = marks.beats.iter().map(|m| m.downbeat).collect();
        assert_eq!(downbeats, [true, false, false, true]);
        assert!(marks.in_break(3.0) && !marks.in_break(4.25));
    }

    #[test]
    fn what_is_not_a_mark_is_said_and_not_skipped() {
        assert!(Marks::parse("0.5 one\n").is_err());
        assert!(Marks::parse("half\n").is_err());
        assert!(Marks::parse("1 back\n").is_err());
    }
}
