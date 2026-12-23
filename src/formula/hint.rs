// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the box a formula is typed in knows about the text in it: what each word is, for its
//! color, and what the word or the function at the caret could be. Both read text that is half
//! typed, which [`super::parse`] refuses, through the same [`piece`]s it reads.

use super::Dialect;
use super::parse::{Piece, piece};
use super::words::{self, Entry};

/// What a stretch of a formula is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// Signs, spaces, and a word that means nothing yet.
    Plain,
    Number,
    /// What the formula is given: an input, a place, `tau`.
    Given,
    /// What reads a picture.
    Picture,
    Function,
    /// A name the formula gives a value itself.
    Own,
    Remark,
}

/// A stretch of a formula's text, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub ink: Ink,
    pub start: usize,
    pub end: usize,
}

/// What would help at the caret.
#[derive(Debug, Clone, PartialEq)]
pub enum Hint {
    /// The word at the caret, from `start` to `end`, is the beginning of these, best first.
    Finish {
        start: usize,
        end: usize,
        names: Vec<String>,
    },
    /// The function the caret is in: how it is written, which of its parts the caret is in, and
    /// what it does.
    Takes {
        usage: String,
        part: Option<usize>,
        about: &'static str,
    },
}

/// How much of a word is typed before it is offered finished.
const ENOUGH: usize = 2;

/// Every piece of `text`, with where it starts and ends.
fn pieces(text: &str) -> Vec<(Piece, usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some((piece, length)) = piece(&text[at..]) {
        out.push((piece, at, at + length));
        at += length;
    }
    out
}

/// The names `text` gives a value: each before an `=`, and a loop's counter.
fn own(text: &str, pieces: &[(Piece, usize, usize)]) -> Vec<String> {
    let words: Vec<_> = pieces
        .iter()
        .filter(|(piece, ..)| !matches!(piece, Piece::Space | Piece::Remark))
        .collect();
    let mut names = Vec::new();
    for (i, &&(piece, start, end)) in words.iter().enumerate() {
        if piece != Piece::Name {
            continue;
        }
        let gets = matches!(
            words.get(i + 1),
            Some((Piece::Sign("=" | "+=" | "-=" | "*=" | "/="), ..))
        );
        let counts = i >= 2
            && words[i - 1].0 == Piece::Sign("(")
            && words[i - 2].0 == Piece::Name
            && matches!(
                text[words[i - 2].1..words[i - 2].2]
                    .to_ascii_lowercase()
                    .as_str(),
                "sum" | "average" | "product"
            );
        let name = text[start..end].to_ascii_lowercase();
        if (gets || counts) && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn entry(name: &str, dialect: Dialect) -> Option<&'static Entry> {
    words::entries(dialect).find(|e| e.names.contains(&name))
}

/// `text` from end to end, in stretches of one ink.
pub fn spans(text: &str, dialect: Dialect) -> Vec<Span> {
    let pieces = pieces(text);
    let own = own(text, &pieces);
    let mut spans: Vec<Span> = Vec::new();
    for (piece, start, end) in pieces {
        let ink = match piece {
            Piece::Space | Piece::Line | Piece::Sign(_) | Piece::Strange => Ink::Plain,
            Piece::Remark => Ink::Remark,
            Piece::Number => Ink::Number,
            Piece::Name => {
                let name = text[start..end].to_ascii_lowercase();
                match entry(&name, dialect) {
                    _ if own.contains(&name) => Ink::Own,
                    Some(_) if name.starts_with("pic") || name.starts_with("pixel") => Ink::Picture,
                    Some(entry) if entry.is_function() => Ink::Function,
                    Some(_) => Ink::Given,
                    None => Ink::Plain,
                }
            }
        };
        match spans.last_mut() {
            Some(last) if last.ink == ink => last.end = end,
            _ => spans.push(Span { ink, start, end }),
        }
    }
    spans
}

/// What would help with the caret at byte `caret` of `text`.
pub fn hint(text: &str, caret: usize, dialect: Dialect) -> Option<Hint> {
    let pieces = pieces(text);
    let at_caret = pieces
        .iter()
        .find(|(_, start, end)| *start < caret && caret <= *end);
    if let Some((Piece::Remark, ..)) = at_caret {
        return None;
    }
    if let Some(&(Piece::Name, start, end)) = at_caret {
        let word = text[start..end].to_ascii_lowercase();
        let own = own(text, &pieces);
        let whole = own.contains(&word);
        match entry(&word, dialect).filter(|_| !whole) {
            Some(entry) if entry.is_function() => {
                return Some(Hint::Takes {
                    usage: entry.call(&word),
                    part: None,
                    about: entry.about,
                });
            }
            None if !whole && caret == end && word.len() >= ENOUGH => {
                let given = words::entries(dialect).flat_map(|e| e.names.iter().copied());
                let mut names: Vec<String> = Vec::new();
                for name in own.iter().map(String::as_str).chain(given) {
                    if name.starts_with(&word) && !names.iter().any(|n| n == name) {
                        names.push(name.to_string());
                    }
                }
                if !names.is_empty() {
                    return Some(Hint::Finish { start, end, names });
                }
            }
            _ => {}
        }
    }
    // The brackets still open at the caret, each with the word before it and the commas since.
    let mut open: Vec<(Option<String>, usize)> = Vec::new();
    let mut before = None;
    for &(piece, start, end) in pieces.iter().take_while(|(.., end)| *end <= caret) {
        match piece {
            Piece::Sign("(") => open.push((before.take(), 0)),
            Piece::Sign(")") => {
                open.pop();
            }
            Piece::Sign(",") => {
                if let Some((_, commas)) = open.last_mut() {
                    *commas += 1;
                }
            }
            _ => {}
        }
        before = (piece == Piece::Name).then(|| text[start..end].to_ascii_lowercase());
    }
    open.into_iter().rev().find_map(|(name, commas)| {
        let name = name?;
        let entry = entry(&name, dialect).filter(|e| e.is_function())?;
        Some(Hint::Takes {
            usage: entry.call(&name),
            part: Some(commas),
            about: entry.about,
        })
    })
}
