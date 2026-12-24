// SPDX-License-Identifier: AGPL-3.0-or-later

//! The face that comes with the app, so words look the same on every machine that takes it.
//!
//! It is for letters that [`super::text`] draws, on a timeline and in a Text node. It is added to
//! the fonts of this process before the first word is drawn, and is then a family like any the
//! machine has. A letter it does not have is drawn in one of the machine's own.
//!
//! The files are whole and as its makers ship them: "Red Hat" is a Reserved Font Name of its
//! licence, so a face that was changed in any way could not have the name.

use std::sync::Once;

pub const FAMILY: &str = "Red Hat Display";

/// Its files, a weight in each.
static FILES: [(&str, &[u8]); 4] = [
    (
        "RedHatDisplay-Light.otf",
        include_bytes!("../../assets/faces/RedHatDisplay-Light.otf"),
    ),
    (
        "RedHatDisplay-Regular.otf",
        include_bytes!("../../assets/faces/RedHatDisplay-Regular.otf"),
    ),
    (
        "RedHatDisplay-Bold.otf",
        include_bytes!("../../assets/faces/RedHatDisplay-Bold.otf"),
    ),
    (
        "RedHatDisplay-Black.otf",
        include_bytes!("../../assets/faces/RedHatDisplay-Black.otf"),
    ),
];

/// Have it among the fonts words are drawn in. The first call adds it, and one that comes
/// meanwhile waits for that.
pub(super) fn add() {
    static ADDED: Once = Once::new();
    ADDED.call_once(|| {
        for (name, font) in FILES {
            if let Err(why) = crate::platform::fonts::add(name, font) {
                log::debug!("{name} is not among the fonts: {why}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::words::Style;

    /// So they are the same on every machine.
    #[test]
    fn new_words_are_in_the_face_that_comes_with_it() {
        for style in [Style::default(), Style::captions()] {
            assert_eq!(style.font, FAMILY);
        }
    }
}
