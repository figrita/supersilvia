// SPDX-License-Identifier: AGPL-3.0-or-later

//! Node icons in color, from one sheet of Twemoji.
//!
//! egui's text has no color glyphs, so an icon is a quad on a texture of its own beside the
//! text. The whole library is on one sheet, uploaded once: an icon costs four vertices and at
//! most two draw calls, whichever icon it is. See docs/design-system.md, "Icons".

mod cells;

use cells::{CELLS, COLUMNS, GAP, SIZES};
use eframe::egui::{
    Align2, Color32, ColorImage, Context, FontId, Id, Painter, Pos2, Rect, TextureHandle,
    TextureId, TextureOptions, Vec2, pos2, vec2,
};

/// The sheet's cell for `icon`, or `None` where the icon is a symbol and not an emoji.
fn cell(icon: &str) -> Option<u32> {
    let mut chars = icon.chars();
    let (first, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    CELLS.binary_search(&first).ok().map(|n| n as u32)
}

/// Whether `icon` is drawn in color.
pub fn in_color(icon: &str) -> bool {
    cell(icon).is_some()
}

/// Where cell `n` is on the sheet, in texels, at the smallest size that covers `pixels`.
fn texels(n: u32, pixels: f32) -> Rect {
    let level = SIZES
        .iter()
        .rposition(|&size| size as f32 >= pixels - 0.5)
        .unwrap_or(0);
    let rows = CELLS.len() as u32;
    let rows = rows.div_ceil(COLUMNS);
    let pitch = |size: u32| size + 2 * GAP;
    let top: u32 = SIZES[..level].iter().map(|&size| rows * pitch(size)).sum();
    let size = SIZES[level];
    let min = pos2(
        (n % COLUMNS * pitch(size) + GAP) as f32,
        (top + n / COLUMNS * pitch(size) + GAP) as f32,
    );
    Rect::from_min_size(min, Vec2::splat(size as f32))
}

/// Paint `icon` in a square of `size` points centered on `center`: in color where the sheet
/// has it, faded by `ink`'s alpha, and otherwise as a glyph in `ink`.
pub fn paint(painter: &Painter, center: Pos2, size: f32, icon: &str, ink: Color32) {
    let Some(n) = cell(icon) else {
        painter.text(
            center,
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(size),
            ink,
        );
        return;
    };
    // On whole pixels, so an icon at a size the sheet has is that art and not a blur of it.
    let scale = painter.pixels_per_point();
    let pixels = (size * scale).round().max(1.0);
    let min = ((center - Vec2::splat(size * 0.5)) * scale).round() / scale;
    let (texture, sheet) = sheet(painter.ctx());
    let from = texels(n, pixels);
    let uv = Rect::from_min_max(
        (from.min.to_vec2() / sheet).to_pos2(),
        (from.max.to_vec2() / sheet).to_pos2(),
    );
    painter.image(
        texture,
        Rect::from_min_size(min, Vec2::splat(pixels / scale)),
        uv,
        Color32::from_white_alpha(ink.a()),
    );
}

/// The sheet and its size in texels, decoded once and kept in egui's memory.
fn sheet(ctx: &Context) -> (TextureId, Vec2) {
    const PNG: &[u8] = include_bytes!("../../../assets/emoji/sheet.png");
    let id = Id::new("emoji-sheet");
    let texture = ctx
        .data(|d| d.get_temp::<TextureHandle>(id))
        .unwrap_or_else(|| {
            let image = image::load_from_memory(PNG)
                .expect("the sheet is compiled in, so it decodes or the build is broken")
                .into_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            let texture = ctx.load_texture(
                "emoji-sheet",
                ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                TextureOptions::LINEAR,
            );
            ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
            texture
        });
    let [w, h] = texture.size();
    (texture.id(), vec2(w as f32, h as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cells_are_in_the_order_they_are_searched_in() {
        assert!(CELLS.is_sorted());
    }

    /// The art is picked at the size it is shown at, and never smaller than it while there is
    /// a larger one.
    #[test]
    fn an_icon_is_sampled_from_the_smallest_art_that_covers_it() {
        for (pixels, art) in [
            (10.0, 18.0),
            (18.0, 18.0),
            (19.0, 36.0),
            (40.0, 72.0),
            (200.0, 72.0),
        ] {
            assert_eq!(texels(0, pixels).width(), art, "at {pixels}");
        }
    }

    #[test]
    fn a_symbol_is_not_in_color() {
        assert!(in_color("📺") && !in_color("∑") && !in_color(""));
    }
}
