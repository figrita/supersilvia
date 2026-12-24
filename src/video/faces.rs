// SPDX-License-Identifier: AGPL-3.0-or-later

//! The faces that come with the app, so words look the same on every machine that takes them.
//!
//! They are for letters that [`super::text`] draws, on a timeline and in a Text node. Each is
//! added to the fonts of this process before the first word is drawn, and is then a family like
//! any the machine has. A letter none of them has is drawn in one of the machine's own.
//!
//! `scripts/word-faces.py` makes the files, and says what is in them.

use std::sync::Once;

/// Their families, in the order menus have them.
pub const FAMILIES: [&str; 4] = [
    "Red Hat Display",
    "Noto Sans Condensed Black",
    "Noto Serif",
    "Hack",
];

/// Hack Regular, whole, out of egui's own crate source (`epaint_default_fonts`). It is the
/// interface's monospace face too.
pub static HACK: &[u8] = include_bytes!("../../assets/fonts/Hack-Regular.ttf");

macro_rules! faces {
    ($($file:literal),*) => {
        [$(($file, include_bytes!(concat!("../../assets/faces/", $file)))),*]
    };
}

/// The files of the first three, a weight in each.
static FACES: [(&str, &[u8]); 7] = faces![
    "RedHatDisplay-Light.otf",
    "RedHatDisplay-Regular.otf",
    "RedHatDisplay-Bold.otf",
    "RedHatDisplay-Black.otf",
    "NotoSans-CondensedBlack.ttf",
    "NotoSerif-Regular.ttf",
    "NotoSerif-Bold.ttf"
];

/// Have them among the fonts words are drawn in. The first call adds them, and one that comes
/// meanwhile waits for it.
pub(super) fn add() {
    static ADDED: Once = Once::new();
    ADDED.call_once(|| {
        for (name, font) in FACES.into_iter().chain([("Hack-Regular.ttf", HACK)]) {
            if let Err(why) = crate::platform::fonts::add(name, font) {
                log::debug!("{name} is not among the fonts: {why}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::words::Look;

    /// So a look is the same on every machine.
    #[test]
    fn the_looks_of_words_are_in_faces_that_come_with_it() {
        for look in Look::ready() {
            let font = look.style.font.as_str();
            assert!(FAMILIES.contains(&font), "{} is in {font}", look.name);
        }
    }
}
