// SPDX-License-Identifier: AGPL-3.0-or-later

//! Color Look's looks as tiles: the picture every look is shown on, through each of them, with the
//! file of the node's own last.
//!
//! The pictures are made once for as long as the app runs, on a worker, and a tile is empty until
//! they are there. The file's is the one its card has among the project's files.

use super::{RegionDef, RegionEvent, RegionUi};
use crate::graph::Node;
use crate::nodes::Region;
use crate::nodes::lut::{FILE, FROM_FILE, LOOK, LOOKS};
use crate::ui::icon::{self, Icon};
use crate::ui::{canvas, theme, tiles::Grid};
use crate::video::looks::{self, READY, TILE};
use crate::video::png::Image;
use eframe::egui::epaint::RectShape;
use eframe::egui::{
    Color32, ColorImage, Context, CornerRadius, Id, Painter, Rect, TextureHandle, TextureId,
    TextureOptions, Vec2, pos2, vec2,
};
use std::sync::OnceLock;

/// A drag that starts on a tile carries the node, as one on a picture does.
pub const TILES: RegionDef = RegionDef {
    size,
    show,
    width: Some(WIDTH),
    ..RegionDef::EMPTY
};

/// The narrowest body the names fit in.
const WIDTH: f32 = 250.0;

/// Air over the tiles, and at either side of them.
const ABOVE: f32 = 5.0;
const INSET: f32 = 8.0;

const NAMES: [&str; LOOKS.len()] = {
    let mut names = [""; LOOKS.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = LOOKS[i].1;
        i += 1;
    }
    names
};

fn grid(name: &str, chosen: Option<usize>) -> Grid<'_> {
    Grid {
        name,
        tiles: &NAMES,
        chosen,
        across: 3,
        tall: 40.0,
    }
}

fn size(_: &Node, _: Region) -> f32 {
    ABOVE + grid("", None).height(1.0) + canvas::BODY_PAD
}

fn show(r: &mut RegionUi<'_>) -> Vec<RegionEvent> {
    let (look, file) = (r.node.option(LOOK), r.node.option(FILE));
    // A file that is still to be chosen is not in use, so a click on its tile asks for it.
    let none = look == FROM_FILE && file.is_empty();
    let chosen = LOOKS.iter().position(|(key, _)| *key == look && !none);
    let sheet = sheet(r.ui.ctx());
    let card = r.live.posters.and_then(|all| all.get(file)?.as_ref());
    let ink = r.theme.text_secondary();
    let rect = Rect::from_min_max(
        r.rect.min + vec2(INSET, ABOVE) * r.zoom,
        r.rect.max - vec2(INSET, 0.0) * r.zoom,
    );
    let picture = |painter: &Painter, place: Rect, i: usize| {
        if i < READY.len() {
            if let Some(sheet) = sheet {
                paint(painter, place, sheet, part(i));
            }
        } else if let Some(card) = card {
            paint(
                painter,
                place,
                card.id(),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            );
        } else {
            let mark = Rect::from_center_size(place.center(), Vec2::splat(14.0 * r.zoom));
            icon::paint(painter, mark, Icon::Plus, ink);
        }
    };
    let name = r.name(LOOK);
    let clicked = grid(&name, chosen).show(r.ui, rect, r.theme, r.zoom, picture);
    let Some((value, _)) = clicked.map(|i| LOOKS[i]) else {
        return Vec::new();
    };
    vec![if value == FROM_FILE && file.is_empty() {
        RegionEvent::File(FILE)
    } else {
        RegionEvent::Option { key: LOOK, value }
    }]
}

/// Where on [`sheet`] a look's picture is, less half a pixel all round, so the one beside it does
/// not show at its edge.
fn part(i: usize) -> Rect {
    let (count, half) = (
        READY.len() as f32,
        vec2(0.5 / TILE.0 as f32, 0.5 / TILE.1 as f32),
    );
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)).shrink2(half);
    let down = |y: f32| (i as f32 + y) / count;
    Rect::from_min_max(
        pos2(whole.min.x, down(whole.min.y)),
        pos2(whole.max.x, down(whole.max.y)),
    )
}

/// Paint a look's picture over the whole of `place`, what does not fit cut off evenly.
fn paint(painter: &Painter, place: Rect, texture: TextureId, from: Rect) {
    let shape = place.aspect_ratio() * TILE.1 as f32 / TILE.0 as f32;
    let kept = vec2(shape.min(1.0), (1.0 / shape).min(1.0));
    let uv = Rect::from_center_size(from.center(), from.size() * kept);
    let radius = CornerRadius::same(theme::RADIUS_SM);
    let shape = RectShape::filled(place, radius, Color32::WHITE).with_texture(texture, uv);
    painter.add(shape);
}

/// The pictures of all of ours, one under the other, or `None` while they are made.
pub fn sheet(ctx: &Context) -> Option<TextureId> {
    static MADE: OnceLock<Image> = OnceLock::new();
    let (held, asked) = (Id::new("look pictures"), Id::new("look pictures asked"));
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(held)) {
        return Some(texture.id());
    }
    let Some(image) = MADE.get() else {
        let first = ctx.data_mut(|d| !std::mem::replace(d.get_temp_mut_or_default(asked), true));
        if first {
            let wake = ctx.clone();
            std::thread::spawn(move || {
                MADE.get_or_init(looks::pictures);
                wake.request_repaint();
            });
        }
        return None;
    };
    let size = [image.width as usize, image.height as usize];
    let colors = ColorImage::from_rgba_unmultiplied(size, &image.rgba);
    let texture = ctx.load_texture("look pictures", colors, TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(held, texture.clone()));
    Some(texture.id())
}
