// SPDX-License-Identifier: AGPL-3.0-or-later

//! The grid of ready-made choices (`ui::tiles`), by itself.

use eframe::egui::{self, Color32, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use supersilvia::ui::theme::Theme;
use supersilvia::ui::tiles::Grid;

const NAMES: [&str; 5] = [
    "One",
    "Two",
    "Three",
    "Four",
    "A name far too long for a tile",
];

/// What a drawing of it left: the picture each tile was given to paint in, and the clicks.
#[derive(Default)]
struct Left {
    chosen: Option<usize>,
    pictures: Vec<(usize, Rect)>,
    clicked: Vec<usize>,
}

fn grid(chosen: Option<usize>) -> Grid<'static> {
    Grid {
        name: "look",
        tiles: &NAMES,
        chosen,
        across: 3,
        tall: 30.0,
    }
}

fn shown<'a>(zoom: f32) -> Harness<'a, Left> {
    let theme = Theme::default();
    let mut h = Harness::builder()
        .with_size(vec2(700.0, 400.0))
        .build_ui_state(
            move |ui, left: &mut Left| {
                left.pictures.clear();
                let grid = grid(left.chosen);
                let at = Rect::from_min_size(pos2(10.0, 20.0), vec2(308.0, grid.height(zoom)));
                let clicked = grid.show(ui, at, &theme, zoom, |painter, rect, i| {
                    painter.rect_filled(rect, 0.0, Color32::RED);
                    left.pictures.push((i, rect));
                });
                left.clicked.extend(clicked);
            },
            Left::default(),
        );
    h.run_steps(2);
    h
}

#[test]
fn its_height_is_known_and_its_tiles_fill_it() {
    // Two rows of a picture of 30 and a name of 14, 4 apart.
    assert_eq!(grid(None).height(1.0), 92.0);
    assert_eq!(grid(None).height(2.0), 184.0);
    let none = Grid {
        tiles: &[],
        ..grid(None)
    };
    assert_eq!(none.height(1.0), 0.0);

    let h = shown(1.0);
    let at = |i: usize| h.state().pictures[i].1;
    assert_eq!(h.state().pictures.len(), 5);
    assert_eq!(
        at(0),
        Rect::from_min_size(pos2(10.0, 20.0), vec2(100.0, 30.0))
    );
    assert_eq!(at(2).min, pos2(218.0, 20.0));
    assert_eq!(at(3).min, pos2(10.0, 68.0));
    // Twice as large, the gaps too, in a rect as wide: 292 between three.
    let h = shown(2.0);
    let third = h.state().pictures[2].1;
    assert_eq!(third.height(), 60.0);
    assert!((third.width() - 97.33).abs() < 0.01);
    assert!((third.max.x - 318.0).abs() < 0.01);
}

#[test]
fn a_tile_is_chosen_by_a_click_and_says_when_it_is() {
    use egui::accesskit::Toggled;
    let mut h = shown(1.0);
    let on = |h: &Harness<'_, Left>, name: &str| {
        h.get_by_label(name).accesskit_node().toggled() == Some(Toggled::True)
    };
    assert!(!NAMES.iter().any(|n| on(&h, &format!("look {n}"))));
    h.get_by_label("look Three").click();
    h.run_steps(2);
    assert_eq!(h.state().clicked, [2]);
    h.state_mut().chosen = Some(2);
    h.run_steps(2);
    assert!(on(&h, "look Three") && !on(&h, "look Two"));
    // The one in use is not asked for again.
    h.get_by_label("look Three").click();
    h.run_steps(2);
    h.get_by_label("look A name far too long for a tile")
        .click();
    h.run_steps(2);
    assert_eq!(h.state().clicked, [2, 4]);
}
