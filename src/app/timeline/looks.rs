// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pictures of the looks words can have, for the tiles they are chosen by.
//!
//! **They are drawn by what draws the words of a timeline** ([`Lettering`]), so a tile shows what
//! a click on it does. They are drawn on a thread, the first time a text clip is selected, and
//! kept while the app runs: a look is the same in every project. On a screen with other pixels
//! they are drawn again, the old ones staying up until then.

use crate::timeline::words::{Look, Style};
use crate::ui::timeline::LOOK_ROOM;
use crate::video::lettering::Lettering;
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions, Vec2, vec2};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, channel};

/// How tall the letters of a sample are, in points.
const SIZE: f32 = 23.0;

#[derive(Default)]
pub(super) struct Looks {
    pictures: HashMap<Style, TextureHandle>,
    /// The ones drawn or being drawn, and how many pixels of a screen are a point there.
    asked: HashSet<Style>,
    fine: f32,
    drawing: Vec<Receiver<(Style, ColorImage)>>,
}

impl Looks {
    pub(super) fn pictures(&self) -> &HashMap<Style, TextureHandle> {
        &self.pictures
    }

    /// Have the pictures of these looks made, and take in the ones that are.
    pub(super) fn keep<'a>(&mut self, ctx: &Context, looks: impl Iterator<Item = &'a Look>) {
        let fine = ctx.pixels_per_point();
        if self.fine.to_bits() != fine.to_bits() {
            self.fine = fine;
            self.asked.clear();
            // Its worker stops at the next picture nobody takes.
            self.drawing.clear();
        }
        let new: Vec<Style> = (looks.map(|look| &look.style))
            .filter(|style| self.asked.insert((*style).clone()))
            .cloned()
            .collect();
        if !new.is_empty() {
            let (tx, drawing) = channel();
            self.drawing.push(drawing);
            let wake = ctx.clone();
            std::thread::spawn(move || {
                for style in new {
                    let picture = match sample(&style, fine) {
                        Ok(picture) => picture,
                        Err(why) => {
                            log::debug!("the picture of a look: {why}");
                            continue;
                        }
                    };
                    if tx.send((style, picture)).is_err() {
                        break;
                    }
                    wake.request_repaint();
                }
            });
        }
        for (style, picture) in self.drawing.iter().flat_map(Receiver::try_iter) {
            let texture = ctx.load_texture("look", picture, TextureOptions::LINEAR);
            self.pictures.insert(style, texture);
        }
    }
}

/// A few letters in a style on nothing, small enough for a tile, whatever size the style is.
fn sample(style: &Style, fine: f32) -> Result<ColorImage, String> {
    // What lights each word is seen where there is another one.
    let (text, lit) = match style.lit {
        Some(_) => ("A b c", Some(1)),
        None => ("Aa", None),
    };
    let at = |size: f32| {
        let style = Style {
            size: 108,
            ..style.clone()
        };
        // On a frame ten times as tall as they are they come out at this size.
        let tall = (size * 10.0).round() as u32;
        let words = Lettering::new(text.to_owned(), style, (tall * 4, tall));
        Lettering { lit, ..words }.draw()
    };
    let mut frame = at(SIZE * fine)?;
    // A shadow may go off the tile, where it is faint.
    let bare = Style {
        shadow: None,
        ..style.clone()
    };
    let past = Lettering::around(style).0 - Lettering::around(&bare).0;
    let size =
        vec2(frame.width as f32, frame.height as f32) - Vec2::splat(2.0 * past * SIZE * fine);
    let fits = (LOOK_ROOM * fine / size).min_elem();
    if fits < 1.0 {
        frame = at(SIZE * fine * fits)?;
    }
    let bytes = frame.bytes().ok_or("no picture")?;
    let size = [frame.width as usize, frame.height as usize];
    Ok(ColorImage::from_rgba_premultiplied(size, bytes))
}
