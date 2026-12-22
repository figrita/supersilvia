// SPDX-License-Identifier: AGPL-3.0-or-later

//! A node's icon and name on a canvas zoomed out past `canvas::DETAIL_ZOOM`.
//!
//! The text is a fixed size on screen rather than the zoom's, so a name is as legible on a
//! node a quarter of its size as on one just under half. What gives instead is the
//! arrangement: the icon over the name, the two side by side, or the icon alone, whichever
//! first holds the name.

use crate::ui::theme::{self, Theme};
use eframe::egui::{Align2, Context, FontId, Painter, Pos2, Rect, Vec2, pos2, vec2};

/// The name's size on screen in points, and the smaller one tried before a word is broken.
const NAME: f32 = 10.5;
const NAME_SMALL: f32 = 9.0;
/// A line of the name, as a multiple of its size.
const LINE: f32 = 1.12;
/// The icon over a name, at most and at least, and beside one at most.
const ICON_MOST: f32 = 26.0;
const ICON_LEAST: f32 = 11.0;
const ICON_BESIDE: f32 = 14.0;
/// Between the icon and the name, one over the other and side by side.
const GAP_UNDER: f32 = 1.0;
const GAP_BESIDE: f32 = 3.0;
/// The fewest letters worth showing of a word: either side of a hyphen, and before a `…`.
const LETTERS: usize = 3;

/// What a name lost to fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Loss {
    /// Nothing: it stands on one line, or broke between words.
    None,
    /// A word was broken with a hyphen.
    Hyphen,
    /// Its end was cut, and a `…` stands for it.
    Cut,
}

/// A name on as many as `most` lines, each at most `room` wide by `width`, and what it lost.
/// `None` where not even the start of it is worth showing.
fn lines(
    name: &str,
    room: f32,
    most: usize,
    mut width: impl FnMut(char) -> f32,
) -> Option<(Vec<String>, Loss)> {
    let mut measure = |s: &str| s.chars().map(&mut width).sum::<f32>();
    if measure(name) <= room {
        return Some((vec![name.to_string()], Loss::None));
    }
    if most >= 2 {
        // Where a line may end and the next begin: at a space, which neither keeps, or after a
        // slash or a hyphen, which the first does.
        let breaks = || {
            name.match_indices([' ', '/', '-'])
                .map(|(at, c)| (if c == " " { at } else { at + 1 }, at + 1))
        };
        // At the break that leaves the longer of the two lines shortest.
        let even = breaks()
            .map(|(end, next)| (&name[..end], &name[next..]))
            .map(|(a, b)| (measure(a).max(measure(b)), a, b))
            .min_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((widest, a, b)) = even
            && widest <= room
        {
            return Some((vec![a.to_string(), b.to_string()], Loss::None));
        }
        // Otherwise the first line takes whole words while they fit, and part of a word where
        // the first alone does not.
        let whole = breaks()
            .take_while(|&(end, _)| measure(&name[..end]) <= room)
            .last();
        let (first, rest, loss) = if let Some((end, next)) = whole {
            (name[..end].to_string(), &name[next..], Loss::None)
        } else {
            let word = name.split(' ').next().unwrap_or(name);
            let count = word.chars().count();
            let mut used = measure("-");
            let mut kept = 0;
            for c in word.chars() {
                used += measure(c.encode_utf8(&mut [0; 4]));
                if used > room {
                    break;
                }
                kept += 1;
            }
            let kept = kept.min(count.saturating_sub(LETTERS));
            if kept < LETTERS {
                return cut(name, room, &mut measure).map(|s| (vec![s], Loss::Cut));
            }
            let at = word
                .char_indices()
                .nth(kept)
                .map_or(word.len(), |(at, _)| at);
            (format!("{}-", &name[..at]), &name[at..], Loss::Hyphen)
        };
        if measure(rest) <= room {
            return Some((vec![first, rest.to_string()], loss));
        }
        if let Some(rest) = cut(rest, room, &mut measure) {
            return Some((vec![first, rest], Loss::Cut));
        }
    }
    cut(name, room, &mut measure).map(|s| (vec![s], Loss::Cut))
}

/// The start of `name` and a `…`, or `None` where fewer than [`LETTERS`] of it would show.
fn cut(name: &str, room: f32, measure: &mut impl FnMut(&str) -> f32) -> Option<String> {
    let mut used = measure("…");
    let mut end = 0;
    for (at, c) in name.char_indices() {
        let next = at + c.len_utf8();
        used += measure(&name[at..next]);
        if used > room {
            break;
        }
        end = next;
    }
    let kept = name[..end].trim_end();
    (kept.chars().count() >= LETTERS).then(|| format!("{kept}…"))
}

/// An icon and a name placed in a rect.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    /// The icon's middle and its size.
    icon: (Pos2, f32),
    /// Each line's middle and its text.
    name: Vec<(Pos2, String)>,
    /// The name's size, on every line.
    size: f32,
}

/// Where an icon and `name` go in `area`: the first of these that holds the name, taking one
/// that keeps every word whole before one that breaks a word, and that before one that cuts
/// the name short. The icon alone, where none does.
fn place(area: Rect, name: &str, mut width: impl FnMut(f32, char) -> f32) -> Label {
    let mut best: Option<(Loss, Label)> = None;
    'arrangements: for beside in [false, true] {
        for size in [NAME, NAME_SMALL] {
            let line = size * LINE;
            let icon_least = if beside { 0.0 } else { ICON_LEAST + GAP_UNDER };
            let most = (((area.height() - icon_least) / line) as usize).min(2);
            if most == 0 {
                continue;
            }
            let icon = ICON_BESIDE.min(area.height());
            let room = area.width() - if beside { icon + GAP_BESIDE } else { 0.0 };
            let Some((text, loss)) = lines(name, room, most, |c| width(size, c)) else {
                continue;
            };
            if best.as_ref().is_some_and(|(least, _)| *least <= loss) {
                continue;
            }
            let tall = line * text.len() as f32;
            let wide = text
                .iter()
                .map(|l| l.chars().map(|c| width(size, c)).sum::<f32>())
                .fold(0.0, f32::max);
            let (icon, top, middle) = if beside {
                let left = area.center().x - (icon + GAP_BESIDE + wide) * 0.5;
                (
                    (pos2(left + icon * 0.5, area.center().y), icon),
                    area.center().y - tall * 0.5,
                    left + icon + GAP_BESIDE + wide * 0.5,
                )
            } else {
                // A whole point, so a zoom passes through a few sizes of icon and not a
                // size a frame.
                let icon = (area.height() - tall - GAP_UNDER)
                    .min(ICON_MOST)
                    .min(area.width())
                    .floor();
                let top = area.center().y - (icon + GAP_UNDER + tall) * 0.5;
                (
                    (pos2(area.center().x, top + icon * 0.5), icon),
                    top + icon + GAP_UNDER,
                    area.center().x,
                )
            };
            let name = text
                .into_iter()
                .enumerate()
                .map(|(i, l)| (pos2(middle, top + line * (i as f32 + 0.5)), l))
                .collect();
            best = Some((loss, Label { icon, name, size }));
            if loss == Loss::None {
                break 'arrangements;
            }
        }
    }
    best.map_or_else(
        || Label {
            icon: (
                area.center(),
                area.height().min(area.width()).min(ICON_MOST).floor(),
            ),
            name: Vec::new(),
            size: NAME_SMALL,
        },
        |(_, label)| label,
    )
}

/// Paint `icon` and `name` in `area`, as [`place`] arranges them.
pub fn label(ctx: &Context, painter: &Painter, area: Rect, icon: &str, name: &str, theme: &Theme) {
    if !area.is_positive() {
        return;
    }
    let fonts = [theme::strong_font(NAME), theme::strong_font(NAME_SMALL)];
    let placed = ctx.fonts_mut(|f| {
        place(area, name, |size, c| {
            f.glyph_width(&fonts[usize::from(size < NAME)], c)
        })
    });
    let ink = theme.text_primary();
    let (at, size) = placed.icon;
    if size >= 1.0 {
        // An icon glyph's box is taller than it: this is the font size it fills `size` at.
        painter.text(
            at,
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional((size * 0.86).round().max(1.0)),
            ink,
        );
    }
    let font = &fonts[usize::from(placed.size < NAME)];
    for (at, line) in placed.name {
        painter.text(at, Align2::CENTER_CENTER, line, font.clone(), ink);
    }
}

/// How far the icon and the name stay in from a body's edges, clear of the ports that hang
/// over its sides: half a port at `zoom`, and a little air.
pub fn inset(zoom: f32) -> Vec2 {
    vec2(crate::ui::canvas::PORT_RADIUS * zoom + 2.5, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Six points a letter, so a room is a count of letters.
    fn split(name: &str, letters: usize) -> Option<(String, Loss)> {
        lines(name, 6.0 * letters as f32, 2, |_| 6.0).map(|(l, loss)| (l.join("/"), loss))
    }

    #[test]
    fn a_name_wraps_at_a_space_then_breaks_a_word_then_is_cut() {
        let is = |text: &str, loss| Some((text.to_string(), loss));
        assert_eq!(split("Mix", 5), is("Mix", Loss::None));
        assert_eq!(split("Fisheye Lens", 8), is("Fisheye/Lens", Loss::None));
        assert_eq!(split("Edge Detection", 9), is("Edge/Detection", Loss::None));
        // The even one of two spaces.
        assert_eq!(split("Set of Colors", 7), is("Set of/Colors", Loss::None));
        assert_eq!(split("Checkerboard", 8), is("Checker-/board", Loss::Hyphen));
        assert_eq!(split("Image/GIF", 6), is("Image//GIF", Loss::None));
        // Never a stub after the hyphen.
        assert_eq!(split("Oscillator", 9), is("Oscilla-/tor", Loss::Hyphen));
        assert_eq!(split("Edge Detection", 6), is("Edge/Detec…", Loss::Cut));
        assert_eq!(
            split("Sierpinski Triangle", 6),
            is("Sierp-/inski…", Loss::Cut)
        );
        assert_eq!(split("Checkerboard", 3), None);
    }

    /// Whatever the room, what is placed is inside it, and a taller or wider room never
    /// shows less of the name.
    #[test]
    fn a_label_stays_inside_its_room() {
        let mut arranged = [false; 3];
        for name in ["Mix", "Oscillator", "Edge Detection", "Sierpinski Triangle"] {
            for h in 6..70 {
                for w in 20..120 {
                    let area = Rect::from_min_size(pos2(10.0, 10.0), vec2(w as f32, h as f32));
                    let label = place(area, name, |size, _| size * 0.55);
                    let (at, size) = label.icon;
                    let icon = Rect::from_center_size(at, Vec2::splat(size));
                    let slack = area.expand(0.01);
                    assert!(slack.contains_rect(icon), "{name} {w}x{h}: {label:?}");
                    for (at, line) in &label.name {
                        let wide = line.chars().count() as f32 * label.size * 0.55;
                        let line = Rect::from_center_size(*at, vec2(wide, label.size * LINE));
                        assert!(slack.contains_rect(line), "{name} {w}x{h}: {label:?}");
                        assert!(
                            !line.shrink(0.01).intersects(icon),
                            "{name} {w}x{h}: {label:?}"
                        );
                    }
                    let kind = match label.name.first() {
                        None => 2,
                        Some((at, _)) => usize::from(at.x > icon.max.x),
                    };
                    arranged[kind] = true;
                }
            }
        }
        assert_eq!(arranged, [true; 3], "over, beside and alone all come up");
    }
}
