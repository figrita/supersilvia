// SPDX-License-Identifier: AGPL-3.0-or-later

//! The design tokens, ported from the silvia design system.
//!
//! Everything is derived from eight HSL anchors — main UI, number, color, event, solid,
//! text, sound, notes — plus a lightness ladder. Neutrals are near gray: the theme hue at a trace of the theme
//! saturation, so setting `main.s` to zero yields a genuinely grayscale theme. Pick eight colors
//! and the whole editor's accents, ports and cables follow.

use eframe::egui::{Color32, CornerRadius, Stroke, Visuals};
use serde::{Deserialize, Serialize};

/// One HSL anchor. `s` and `l` are 0..1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hsl {
    pub h: f32,
    pub s: f32,
    pub l: f32,
}

impl Hsl {
    pub const fn new(h: f32, s: f32, l: f32) -> Self {
        Self { h, s, l }
    }

    #[must_use]
    pub fn with(self, s: f32, l: f32) -> Self {
        Self { h: self.h, s, l }
    }

    /// Scale lightness, as the CSS does with `calc(var(--theme-light) * 1.4)`.
    #[must_use]
    pub fn lighten(self, factor: f32) -> Self {
        Self {
            l: (self.l * factor).clamp(0.0, 1.0),
            ..self
        }
    }

    #[must_use]
    pub fn saturate(self, factor: f32) -> Self {
        Self {
            s: (self.s * factor).clamp(0.0, 1.0),
            ..self
        }
    }

    pub fn color(self) -> Color32 {
        self.color_alpha(255)
    }

    pub fn color_alpha(self, a: u8) -> Color32 {
        let (h, s, l) = (
            self.h.rem_euclid(360.0),
            self.s.clamp(0.0, 1.0),
            self.l.clamp(0.0, 1.0),
        );
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let hp = h / 60.0;
        let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
        let (r, g, b) = match hp as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = l - c / 2.0;
        let q = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        Color32::from_rgba_unmultiplied(q(r), q(g), q(b), a)
    }

    /// The inverse of [`Self::color`], for the one direction that needs it: a color picked
    /// out of the `s-color` popup, which speaks RGB, becoming one of the eight anchors, which
    /// are HSL.
    ///
    /// A gray has no hue to recover — every hue produces it — so it keeps the one it came in
    /// with. Without that, dragging an anchor's saturation to zero in the picker would throw
    /// the hue away and dragging back up would come back a different color, which is the
    /// same trap the picker's own square carries its angles across frames to avoid.
    pub fn from_rgb(r: f32, g: f32, b: f32, keep_hue: f32) -> Self {
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = f32::midpoint(max, min);
        let c = max - min;
        if c <= f32::EPSILON {
            return Self::new(keep_hue, 0.0, l);
        }
        let s = c / (1.0 - (2.0 * l - 1.0).abs()).max(f32::EPSILON);
        let h = if max == r {
            60.0 * (((g - b) / c) % 6.0)
        } else if max == g {
            60.0 * ((b - r) / c + 2.0)
        } else {
            60.0 * ((r - g) / c + 4.0)
        };
        Self::new(h.rem_euclid(360.0), s.clamp(0.0, 1.0), l)
    }
}

/// The six themeable anchors, plus everything derived from them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub main: Hsl,
    pub number: Hsl,
    pub color: Hsl,
    pub event: Hsl,
    pub solid: Hsl,
    pub text: Hsl,
    pub sound: Hsl,
    pub notes: Hsl,
}

impl Default for Theme {
    /// The canonical "vapor" preset: cyan UI on near-black, violet number ports, magenta
    /// color ports, amber event ports, green solid ports, blue text
    /// ports.
    fn default() -> Self {
        Self {
            main: Hsl::new(186.0, 0.84, 0.58),
            number: Hsl::new(277.0, 0.84, 0.58),
            color: Hsl::new(330.0, 0.81, 0.60),
            event: Hsl::new(45.0, 0.91, 0.57),
            solid: Hsl::new(115.5, 0.84, 0.58),
            text: Hsl::new(222.0, 0.95, 0.72),
            sound: Hsl::new(187.9, 0.86, 0.53),
            notes: Hsl::new(300.0, 0.95, 0.80),
        }
    }
}

/// One named look: eight anchors under a name and the emoji silvia files it under.
///
/// A preset is data the person picks, not a second source of truth. Choosing one writes its
/// six colors into the preference and nothing else happens — there is no "current preset"
/// to fall out of step with the anchors, because the moment an anchor is dragged the six
/// colors are simply no longer any preset's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    /// Stable, lowercase, and what a file would be named if these ever become files.
    pub key: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub theme: Theme,
}

/// [`PRESETS`] is written with these: a name, then each anchor in turn.
impl Preset {
    const fn new(key: &'static str, label: &'static str, icon: &'static str) -> Self {
        let black = Hsl::new(0.0, 0.0, 0.0);
        Self {
            key,
            label,
            icon,
            theme: Theme {
                main: black,
                number: black,
                color: black,
                event: black,
                solid: black,
                text: black,
                sound: black,
                notes: black,
            },
        }
    }

    const fn main(mut self, h: f32, s: f32, l: f32) -> Self {
        self.theme.main = Hsl::new(h, s, l);
        self
    }

    const fn number(mut self, h: f32, s: f32, l: f32) -> Self {
        self.theme.number = Hsl::new(h, s, l);
        self
    }

    const fn color(mut self, h: f32, s: f32, l: f32) -> Self {
        self.theme.color = Hsl::new(h, s, l);
        self
    }

    const fn event(mut self, h: f32, s: f32, l: f32) -> Self {
        self.theme.event = Hsl::new(h, s, l);
        self
    }

    const fn solid(mut self, h: f32, s: f32, l: f32) -> Self {
        self.theme.solid = Hsl::new(h, s, l);
        self
    }

    const fn text(mut self, h: f32, s: f32, l: f32) -> Self {
        self.theme.text = Hsl::new(h, s, l);
        self
    }

    const fn sound(mut self, h: f32, s: f32, l: f32) -> Self {
        self.theme.sound = Hsl::new(h, s, l);
        self
    }

    const fn notes(mut self, h: f32, s: f32, l: f32) -> Self {
        self.theme.notes = Hsl::new(h, s, l);
        self
    }
}

/// silvia's sixteen looks, from `js/settings.js`, as eight anchors each.
///
/// Ported rather than reinvented: sixteen is the right number because a look is *chosen*,
/// the way a VJ chooses one, and a list this long is browsed rather than read. silvia gives
/// each preset six anchors. Its `audio` and `midi` are `sound` and `notes` here, where they stand apart
/// from the look's other ports, and otherwise the color that is furthest from all of those.
/// `solid` and `text` are this editor's own, chosen by hand in each look to stand apart from its
/// other port colors.
///
/// `gothic`'s event is this editor's own too: silvia's navy is too dark to see on a node. So
/// are the lightnesses of `mountain`'s number, color and event, `gothic`'s number and color and
/// `coralreef`'s color, each lifted until its cable reads on the canvas.
///
/// `vapor` is the exception to "ported verbatim": it carries this editor's own colors,
/// which are silvia's vapor rounded when the palette was first brought across. Keeping them
/// means [`Theme::default`] *is* a preset rather than something near one, so a person who
/// wanders off the default can get back to it by name.
pub const PRESETS: [Preset; 16] = [
    Preset::new("vanilla", "Vanilla", "🍦")
        .main(317.0, 0.91, 0.57)
        .number(160.0, 0.84, 0.39)
        .color(38.0, 0.92, 0.50)
        .event(258.0, 0.90, 0.66)
        .solid(338.0, 0.85, 0.60)
        .text(200.0, 0.90, 0.72)
        .sound(85.0, 0.95, 0.56)
        .notes(327.4, 0.87, 0.82),
    Preset::new("mountain", "Mountain", "🏔️")
        .main(225.0, 0.36, 0.59)
        .number(157.0, 0.74, 0.33)
        .color(0.0, 0.72, 0.50)
        .event(22.0, 0.78, 0.42)
        .solid(262.0, 0.70, 0.72)
        .text(48.0, 0.85, 0.75)
        .sound(199.4, 0.95, 0.74)
        .notes(120.0, 0.95, 0.50),
    Preset::new("honey", "Honey", "🍯")
        .main(38.0, 0.92, 0.50)
        .number(45.0, 0.93, 0.47)
        .color(21.0, 0.90, 0.48)
        .event(35.0, 0.92, 0.33)
        .solid(135.0, 0.50, 0.55)
        .text(212.0, 0.80, 0.64)
        .sound(300.0, 0.95, 0.50)
        .notes(180.0, 0.95, 0.80),
    Preset::new("vapor", "Vapor", "💜")
        .main(186.0, 0.84, 0.58)
        .number(277.0, 0.84, 0.58)
        .color(330.0, 0.81, 0.60)
        .event(45.0, 0.91, 0.57)
        .solid(115.5, 0.84, 0.58)
        .text(222.0, 0.95, 0.72)
        .sound(187.9, 0.86, 0.53)
        .notes(300.0, 0.95, 0.80),
    Preset::new("gothic", "Gothic", "🦇")
        .main(220.0, 0.09, 0.46)
        .number(215.0, 0.14, 0.50)
        .color(0.0, 0.80, 0.48)
        .event(215.0, 0.40, 0.72)
        .solid(288.0, 0.55, 0.62)
        .text(45.0, 0.50, 0.80)
        .sound(120.0, 0.95, 0.50)
        .notes(35.0, 0.70, 0.50),
    Preset::new("av", "AV", "👨‍🔧")
        .main(0.0, 0.00, 0.46)
        .number(0.0, 0.00, 1.00)
        .color(48.0, 0.96, 0.53)
        .event(0.0, 0.96, 0.59)
        .solid(130.0, 0.60, 0.48)
        .text(210.0, 0.90, 0.58)
        .sound(295.0, 0.95, 0.56)
        .notes(320.0, 0.85, 0.80),
    Preset::new("graphite", "Graphite", "✏️")
        .main(216.0, 0.19, 0.51)
        .number(210.0, 0.20, 0.98)
        .color(189.0, 0.94, 0.43)
        .event(0.0, 0.84, 0.60)
        .solid(75.0, 0.75, 0.52)
        .text(278.0, 0.80, 0.70)
        .sound(20.0, 0.85, 0.74)
        .notes(175.0, 0.95, 0.50),
    Preset::new("paprika", "Paprika", "🌶️")
        .main(15.0, 0.90, 0.56)
        .number(50.0, 0.98, 0.64)
        .color(160.0, 0.84, 0.39)
        .event(17.0, 0.89, 0.60)
        .solid(200.0, 0.85, 0.55)
        .text(285.0, 0.75, 0.68)
        .sound(180.0, 0.95, 0.68)
        .notes(120.0, 0.95, 0.50),
    Preset::new("rogue", "Rogue", "🗡️")
        .main(0.0, 0.66, 0.53)
        .number(350.0, 0.89, 0.60)
        .color(50.0, 0.98, 0.64)
        .event(175.0, 0.77, 0.26)
        .solid(112.0, 0.62, 0.47)
        .text(215.0, 0.90, 0.72)
        .sound(270.7, 0.91, 0.65)
        .notes(175.0, 0.95, 0.50),
    Preset::new("blueprint", "Blueprint", "📐")
        .main(213.0, 0.84, 0.43)
        .number(50.0, 0.98, 0.64)
        .color(212.0, 0.96, 0.78)
        .event(221.0, 0.39, 0.64)
        .solid(130.0, 0.60, 0.50)
        .text(5.0, 0.88, 0.66)
        .sound(300.0, 0.95, 0.50)
        .notes(165.0, 0.95, 0.68),
    Preset::new("hazard", "Hazard", "⚠️")
        .main(0.0, 0.00, 0.50)
        .number(48.0, 0.96, 0.53)
        .color(0.0, 0.84, 0.60)
        .event(142.0, 0.71, 0.45)
        .solid(300.0, 0.80, 0.65)
        .text(222.0, 0.90, 0.66)
        .sound(200.0, 0.95, 0.80)
        .notes(355.0, 0.85, 0.80),
    Preset::new("aubergine", "Aubergine", "🍆")
        .main(274.0, 0.84, 0.51)
        .number(350.0, 0.89, 0.60)
        .color(158.0, 0.64, 0.52)
        .event(221.0, 0.39, 0.64)
        .solid(290.0, 0.80, 0.64)
        .text(55.0, 0.88, 0.76)
        .sound(35.0, 0.70, 0.56)
        .notes(327.4, 0.87, 0.82),
    Preset::new("coralreef", "Coral reef", "🪸")
        .main(351.0, 0.95, 0.71)
        .number(199.0, 0.89, 0.48)
        .color(163.0, 0.88, 0.32)
        .event(221.0, 0.39, 0.64)
        .solid(295.0, 0.80, 0.64)
        .text(55.0, 0.90, 0.60)
        .sound(20.0, 0.95, 0.50)
        .notes(180.0, 0.95, 0.50),
    Preset::new("polar", "Polar", "📄")
        .main(204.0, 1.00, 0.97)
        .number(199.0, 0.89, 0.48)
        .color(221.0, 0.39, 0.64)
        .event(142.0, 0.71, 0.45)
        .solid(48.0, 0.90, 0.68)
        .text(330.0, 0.80, 0.62)
        .sound(180.0, 0.95, 0.56)
        .notes(30.0, 0.95, 0.50),
    Preset::new("forest", "Forest", "🌲")
        .main(142.0, 0.64, 0.39)
        .number(83.0, 0.78, 0.55)
        .color(25.0, 0.95, 0.53)
        .event(160.0, 0.84, 0.39)
        .solid(207.0, 0.80, 0.62)
        .text(292.0, 0.65, 0.70)
        .sound(185.0, 0.95, 0.80)
        .notes(250.0, 0.95, 0.68),
    Preset::new("peachy", "Peachy", "🍑")
        .main(27.0, 0.96, 0.61)
        .number(26.0, 0.90, 0.37)
        .color(350.0, 0.89, 0.60)
        .event(160.0, 0.84, 0.39)
        .solid(75.0, 0.75, 0.66)
        .text(218.0, 0.85, 0.72)
        .sound(290.0, 0.95, 0.56)
        .notes(5.0, 0.85, 0.80),
];

/// The lightness ladder. Neutrals rise in lightness as they become more interactive, at one
/// saturation.
impl Theme {
    fn sat(&self, fraction: f32) -> f32 {
        self.main.s * fraction
    }

    /// Near gray, so the chrome does not color the eye that is judging a picture beside it: a
    /// hint of the look's own hue and no more.
    fn neutral(&self, l: f32) -> Color32 {
        self.main.with(self.sat(0.15).min(0.05), l).color()
    }

    pub fn primary(&self) -> Color32 {
        self.main.color()
    }
    pub fn primary_muted(&self) -> Color32 {
        self.main.saturate(0.50).lighten(0.8).color()
    }
    /// Words that go somewhere: [`Self::primary`], lifted in a look whose main color is too
    /// dark to read as text on a panel.
    pub fn link(&self) -> Color32 {
        lifted(self.main, self.bg_primary())
    }

    /// A word of a formula by what it is, on [`Self::well`]. What comes in by a port has the
    /// port's color, so the text and the cables name the same thing the same way.
    pub fn formula(&self, ink: crate::formula::Ink) -> Color32 {
        use crate::formula::Ink;
        match ink {
            Ink::Plain => self.text_secondary(),
            Ink::Own => self.text_primary(),
            Ink::Remark => self.text_muted(),
            Ink::Given => lifted(self.number, self.well()),
            Ink::Picture => lifted(self.color, self.well()),
            Ink::Function => lifted(self.main, self.well()),
            Ink::Number => {
                let Hsl { h, .. } = self.main;
                lifted(Hsl::new(h + 30.0, self.sat(0.50), 0.55), self.well())
            }
        }
    }
    pub fn accent(&self) -> Color32 {
        Hsl::new(self.main.h + 30.0, self.sat(0.50), 0.55).color()
    }

    /// Something failed, or the show is black: the one alarm color, literal as the audio bands
    /// are ([`Self::band`]), so it means the same thing in every look. It is near a port color
    /// in some of them, so it never stands alone: a triangle or a thick edge comes with it.
    pub fn danger(&self) -> Color32 {
        Color32::from_rgb(0xff, 0x5c, 0x4d)
    }

    /// A row that is armed or recorded: the red every recorder has. It is always a full dot beside
    /// rings, or a moving edge, so it is not told from [`Self::danger`] by its hue.
    pub fn recording(&self) -> Color32 {
        self.danger()
    }

    /// The ground under a failure's words: a raised panel's, tinted with [`Self::danger`].
    pub fn danger_ground(&self) -> Color32 {
        self.bg_secondary().lerp_to_gamma(self.danger(), 0.18)
    }

    pub fn bg_primary(&self) -> Color32 {
        self.neutral(0.158)
    }
    pub fn bg_secondary(&self) -> Color32 {
        self.neutral(0.172)
    }
    pub fn bg_tertiary(&self) -> Color32 {
        self.neutral(0.198)
    }
    pub fn bg_interactive(&self) -> Color32 {
        self.neutral(0.262)
    }
    pub fn bg_hover(&self) -> Color32 {
        self.neutral(0.312)
    }
    pub fn bg_active(&self) -> Color32 {
        self.neutral(0.360)
    }
    /// Node body and floating chrome sit below `bg_primary`.
    pub fn bg_sunken(&self) -> Color32 {
        self.neutral(0.105)
    }
    /// The bottom of a groove and the edge of a cap, darker still.
    pub fn bg_header(&self) -> Color32 {
        self.neutral(0.060)
    }

    /// A node's title bar: plain gray, a step up from the body it heads. What the node makes is
    /// said by its ports, not by its bar.
    pub fn title_bar(&self) -> Color32 {
        self.neutral(0.245)
    }

    /// An Output's slot before its first frame: a screen that is off.
    pub fn screen_off(&self) -> Color32 {
        self.neutral(0.0)
    }

    /// The canvas, and what the window is cleared to: the lowest surface there is, so whatever
    /// lies on it stands off it.
    pub fn canvas(&self) -> Color32 {
        self.neutral(0.090)
    }

    /// A node's own ground, showing in the gaps between its blocks of rows.
    pub fn body(&self) -> Color32 {
        self.neutral(0.150)
    }

    /// The ground of what is cut into a surface: a number, a text field, a dial, a track.
    pub fn well(&self) -> Color32 {
        self.neutral(0.105)
    }

    /// The dark outline of a raised surface, and the seam between two of them.
    pub fn edge(&self) -> Color32 {
        self.neutral(0.055)
    }

    pub fn border_subtle(&self) -> Color32 {
        self.neutral(0.245)
    }
    pub fn border_normal(&self) -> Color32 {
        self.neutral(0.310)
    }
    pub fn border_strong(&self) -> Color32 {
        self.neutral(0.430)
    }

    pub fn text_primary(&self) -> Color32 {
        self.neutral(0.900)
    }
    pub fn text_secondary(&self) -> Color32 {
        self.neutral(0.740)
    }
    pub fn text_muted(&self) -> Color32 {
        self.neutral(0.550)
    }
    pub fn text_disabled(&self) -> Color32 {
        self.neutral(0.380)
    }

    /// The canvas dot grid.
    ///
    /// Bright enough to read as a grid. It was a tenth of an alpha step off the ground and
    /// only legible on a dark theme at full brightness — and the grid is what tells you where
    /// the plane is and how far you have panned, so a grid you have to hunt for is doing none
    /// of its job.
    pub fn grid_dot(&self) -> Color32 {
        self.main.with(self.sat(0.05), 0.55).color_alpha(38)
    }

    /// The anchor for one port type.
    pub fn port_anchor(&self, ty: crate::graph::PortType) -> Hsl {
        let anchor = match ty.kind() {
            // It is numbers, and goes into no input of one: it wants a node between.
            _ if ty.is_sound() => self.sound,
            crate::graph::Kind::Number => self.number,
            crate::graph::Kind::Color => self.color,
            crate::graph::Kind::Event => self.event,
            crate::graph::Kind::Solid => self.solid,
            crate::graph::Kind::Text => self.text,
            crate::graph::Kind::Notes => self.notes,
        };
        // A uniform is its kind's color exactly; the diamond alone says which rate it is,
        // so the two rates read as one family under any theme.
        let _ = ty.rate();
        anchor
    }

    /// The color of one audio band, `0` low to `2` high: red, green, blue.
    ///
    /// **The one place a literal color is right.** Everything else in the editor derives from
    /// the eight anchors so a re-theme moves it; these three do not, because they are not
    /// decoration. Low-mid-high as red-green-blue is silvia's convention and a convention is
    /// what makes a dot on a meter legible without a label — the same reason dashed *means*
    /// action. A themed triple would rotate with the anchors and stop meaning anything.
    pub fn band(&self, index: usize) -> Color32 {
        match index {
            0 => Color32::from_rgb(0xff, 0x66, 0x66),
            1 => Color32::from_rgb(0x66, 0xff, 0x66),
            _ => Color32::from_rgb(0x66, 0x66, 0xff),
        }
    }

    pub fn port(&self, ty: crate::graph::PortType) -> Color32 {
        self.port_anchor(ty).color()
    }

    /// An unconnected port's interior: a hole rather than empty canvas.
    ///
    /// The ring around it is the port's own hue at full strength, so the inside is that same
    /// hue sunk far enough to read as a shadow — a hole punched in the body, not a gap in it.
    /// Silvia's dots are filled solid; this is that shape's answer to "nothing is plugged in
    /// here" without falling back to transparent canvas or a flat neutral, which is what a
    /// second, smaller dot inside the ring used to stand in for.
    pub fn port_hole(&self, ty: crate::graph::PortType) -> Color32 {
        let a = self.port_anchor(ty);
        a.with(a.s * 0.5, 0.12).color()
    }

    /// The value a uniform number port published, drawn on its row.
    ///
    /// The uniform number port's own hue, sunk to a neutral label's weight: a readout
    /// belongs to the dot it is measured at, and a number as bright as the port would
    /// compete with it.
    pub fn readout(&self) -> Color32 {
        let a = self.port_anchor(crate::graph::PortType::UniformNumber);
        a.with(a.s * 0.65, 0.66).color()
    }

    /// The ground of a cross-workspace tag: the port's own hue, sunk far enough to sit
    /// under its own label.
    pub fn tag_fill(&self, ty: crate::graph::PortType) -> Color32 {
        let a = self.port_anchor(ty);
        a.with(a.s * 0.55, 0.16).color()
    }

    /// The ground of a node drawn as its icon and its name, on a canvas zoomed out past
    /// `canvas::DETAIL_ZOOM`: the body's fill tinted with the color of what the node makes, and
    /// a neutral for a node with no port at all.
    ///
    /// The tint is [`FAR_TINT`] of the port's color, less where the color is so light that
    /// [`Self::text_primary`] on it would fall under [`FAR_CONTRAST`].
    pub fn far_ground(&self, ty: Option<crate::graph::PortType>) -> Color32 {
        let Some(ty) = ty else {
            return self.bg_tertiary();
        };
        let (body, port) = (self.bg_sunken(), self.port(ty));
        let ink = self.text_primary();
        let mut tint = FAR_TINT;
        loop {
            let ground = body.lerp_to_gamma(port, tint);
            if tint <= 0.1 || contrast(ink, ground) >= FAR_CONTRAST {
                return ground;
            }
            tint -= 0.02;
        }
    }

    /// Its outline, a step brighter than the ground and dimmer than the label.
    pub fn tag_border(&self, ty: crate::graph::PortType) -> Color32 {
        let a = self.port_anchor(ty);
        a.with(a.s * 0.70, 0.40).color()
    }

    /// Its label, in the cable's own color: the pill stands for the cable that is not
    /// drawn, so it is colored like one.
    pub fn tag_text(&self, ty: crate::graph::PortType) -> Color32 {
        self.wire(ty)
    }

    /// Wires are a less saturated version of their port, an action's lighter too, so a dense graph reads as
    /// cables over nodes rather than a second set of dots.
    pub fn wire(&self, ty: crate::graph::PortType) -> Color32 {
        let a = self.port_anchor(ty);
        if ty.is_event() {
            a.saturate(0.7).lighten(1.4).color()
        } else {
            a.saturate(0.75).color()
        }
    }
}

/// How much of a port's color a zoomed-out node's ground takes: [`Theme::far_ground`].
const FAR_TINT: f32 = 0.38;
/// The least contrast between that ground and the name on it: WCAG's 4.5 for small text, and a
/// little over.
const FAR_CONTRAST: f32 = 4.8;

/// What [`Theme::link`] reaches on a panel: the least WCAG asks of small text.
const LINK_CONTRAST: f32 = 4.5;

/// `ink`, made as much lighter as it takes to read on `ground`.
fn lifted(mut ink: Hsl, ground: Color32) -> Color32 {
    while ink.l < 1.0 && contrast(ink.color(), ground) < LINK_CONTRAST {
        ink.l += 0.01;
    }
    ink.color()
}

/// The WCAG contrast ratio of two opaque colors, 1 to 21.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let luminance = |c: Color32| {
        let [r, g, b, _] = eframe::egui::Rgba::from(c).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Radii, from the design system: tight everywhere, a node's top the roundest.
pub const RADIUS_SHARP: u8 = 2;
pub const RADIUS_SM: u8 = 3;
pub const RADIUS_MD: u8 = 4;
pub const RADIUS_LG: u8 = 5;

/// The cross-workspace tag: the pill beside a port whose cable goes to or comes from a node
/// that is not on this workspace. Sharp like everything that is not a node, and sized from
/// the port row it sits in.
pub const TAG_HEIGHT: f32 = 18.0;
/// Space either side of a tag's label.
pub const TAG_PAD: f32 = 6.0;
/// Clear space between the port dot and the pill's near edge, and between two pills on one
/// port.
pub const TAG_GAP: f32 = 12.0;
/// The widest a tag gets, however long the workspace's name is. A longer one is elided.
pub const TAG_MAX_WIDTH: f32 = 132.0;
/// What a tag naming a **closed** workspace is multiplied by. Closed is still in the
/// project, so the tag is quieter rather than absent.
pub const TAG_CLOSED: f32 = 0.45;

/// Base font size. silvia sets `html { font-size: 12px }` and scales in rem from there.
pub const FONT_BASE: f32 = 12.0;
pub const FONT_TINY: f32 = FONT_BASE * 0.8;
/// A side panel's name in its header bar, one step above the text under it.
pub const FONT_TITLE: f32 = 13.0;
/// The family of the strong face, Inter Medium: headings, and a name that has to stand out
/// from the text around it. egui picks a face by family rather than by weight, so the weight
/// is a family of its own.
pub const STRONG: &str = "strong";

/// The text face at `size`: Inter, with tabular digits.
pub fn ui_font(size: f32) -> eframe::egui::FontId {
    eframe::egui::FontId::proportional(size)
}

/// The strong face at `size`: Inter Medium.
pub fn strong_font(size: f32) -> eframe::egui::FontId {
    eframe::egui::FontId::new(size, eframe::egui::FontFamily::Name(STRONG.into()))
}

/// The square an icon beside text is drawn in, in points before zoom.
///
/// An emoji carries far more detail than a letter and has to be told from a hundred and fifty
/// others, so at the text's own size it is a smudge. At 18 points beside 12-point text its
/// shape reads, and it still stands inside a 22-point row.
pub const ICON: f32 = 18.0;

/// [`ICON`] in a cable's tag, whose text is [`FONT_TINY`] and whose row is 20 points.
pub const ICON_TINY: f32 = 14.0;

/// Canvas font sizes to a doubling of the zoom: 1.45% apart, too close to see a step, and few
/// enough that egui's glyph cache holds every size a zoom sweep passes through.
pub const FONT_STEPS: f32 = 48.0;

/// The scale canvas text is drawn at, at `zoom`: the nearest of [`FONT_STEPS`] geometric steps
/// a doubling, exactly 1 at zoom 1, and never more than half a step from the zoom. See "Canvas
/// fonts step on a 48-per-octave ladder" in `docs/decisions.md`.
pub fn font_scale(zoom: f32) -> f32 {
    ((FONT_STEPS * zoom.log2()).round() / FONT_STEPS).exp2()
}

/// A canvas font size: `base` at [`font_scale`].
pub fn font_size(base: f32, zoom: f32) -> f32 {
    base * font_scale(zoom)
}

/// What the editor's window is cleared to before egui paints a frame: the ground every panel
/// and the canvas stand on, opaque, in the gamma-space floats eframe hands `glClear`.
///
/// A clear is nearly free where a fill is not: each full-window fill is a read and a write
/// of every pixel it covers, and the canvas's ground is most of a screenful. With the window
/// cleared to this color, [`apply_cleared`] takes egui's own panel fill away and the canvas
/// leaves its ground out, and the pixels are the ones the fills wrote. The bars and the side
/// panels stand above the canvas in a lighter gray, so each fills its own.
pub fn clear_color(theme: &Theme) -> [f32; 4] {
    theme.canvas().to_normalized_gamma_f32()
}

/// [`apply`], for a window cleared to [`clear_color`]: every panel's fill is transparent,
/// because the clear under it is already that color. A window's fill stays, since a window
/// floats over something else.
pub fn apply_cleared(ctx: &eframe::egui::Context, theme: &Theme) {
    apply(ctx, theme);
    ctx.all_styles_mut(|style| style.visuals.panel_fill = Color32::TRANSPARENT);
}

/// The theme `ctx` was last given.
pub fn of(ctx: &eframe::egui::Context) -> Theme {
    ctx.data(|d| d.get_temp(eframe::egui::Id::NULL))
        .unwrap_or_default()
}

/// Apply the theme to egui's own chrome, so panels and buttons match the canvas.
///
/// The theme goes with it, for what is drawn over egui's own widgets: see [`of`].
pub fn apply(ctx: &eframe::egui::Context, theme: &Theme) {
    ctx.data_mut(|d| d.insert_temp(eframe::egui::Id::NULL, *theme));
    let mut visuals = Visuals::dark();
    visuals.panel_fill = theme.bg_primary();
    visuals.window_fill = theme.bg_primary();
    visuals.extreme_bg_color = theme.well();
    visuals.faint_bg_color = theme.bg_secondary();
    visuals.override_text_color = Some(theme.text_primary());
    visuals.hyperlink_color = theme.link();
    visuals.error_fg_color = theme.danger();
    visuals.selection.bg_fill = theme.primary().gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0, theme.primary());
    visuals.window_stroke = Stroke::new(1.0, theme.edge());
    // egui's own buttons, menu entries and selectable rows: the pointing hand, as every
    // hand-drawn button wears through `ui::cursor`.
    visuals.interact_cursor = Some(eframe::egui::CursorIcon::PointingHand);

    let radius = CornerRadius::same(RADIUS_SM);
    for (widget, fill, stroke) in [
        (
            &mut visuals.widgets.noninteractive,
            theme.bg_secondary(),
            theme.edge(),
        ),
        (
            &mut visuals.widgets.inactive,
            theme.bg_interactive(),
            theme.border_subtle(),
        ),
        (
            &mut visuals.widgets.hovered,
            theme.bg_hover(),
            theme.primary_muted(),
        ),
        (
            &mut visuals.widgets.active,
            theme.bg_active(),
            theme.primary_muted(),
        ),
        (
            &mut visuals.widgets.open,
            theme.bg_interactive(),
            theme.border_normal(),
        ),
    ] {
        // A tick box and a radio button are cut into what they stand on; a button is not.
        widget.bg_fill = theme.well();
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, stroke);
        widget.corner_radius = radius;
        widget.fg_stroke = Stroke::new(1.0, theme.text_primary());
    }
    ctx.set_visuals(visuals);

    ctx.set_fonts(fonts());

    // Text is Inter, headings its Medium. Monospace is kept for what is read column by
    // column: a path, a MIDI message, the Status box.
    ctx.all_styles_mut(|style| {
        use eframe::egui::{FontId, TextStyle};
        style.text_styles = [
            (TextStyle::Heading, strong_font(FONT_TITLE)),
            (TextStyle::Body, ui_font(FONT_BASE)),
            (TextStyle::Monospace, FontId::monospace(FONT_BASE)),
            (TextStyle::Button, ui_font(FONT_BASE)),
            (TextStyle::Small, ui_font(FONT_TINY)),
        ]
        .into();

        // Room around a button's words, so it is a thing with a face and not a lit word.
        style.spacing.button_padding = eframe::egui::vec2(7.0, 1.0);

        // **No label anywhere selects its text.** egui defaults this on, for document-like
        // UIs; here it is nothing but a way to lose clicks. A selectable label senses click
        // and drag to select, so it takes the press before whatever is under it — which made
        // the name and size on an asset card, and on a workspace card, dead to the pointer
        // while the padding around them worked. Both cards are one target with text drawn on
        // them, and that shape is the normal one here rather than the exception. Turning
        // this back on breaks them again; a `TextEdit` is unaffected, and is where text is
        // selected.
        style.interaction.selectable_labels = false;
    });
}

/// Hack Regular, vendored whole: the monospace face, for what is read column by column — a
/// path, a MIDI message, the Status box.
///
/// `eframe`'s `default_fonts` feature is off, so egui carries no faces of its own; this is
/// the one file it would have supplied, taken unmodified from its own crate source
/// (`epaint_default_fonts`), MIT and Bitstream Vera.
const HACK: &[u8] = include_bytes!("../../assets/fonts/Hack-Regular.ttf");

/// Noto Emoji, whole, vendored.
///
/// `default_fonts` off means egui carries no emoji font to fall back on at all, subset or
/// otherwise, so this is the only one in the stack: every emoji the library draws, not the
/// 887 of some other font's cut-down set.
///
/// It is vendored rather than read from the system so the build does not depend on which
/// fonts a machine happens to have: an icon that renders here renders everywhere.
const NOTO_EMOJI: &[u8] = include_bytes!("../../assets/fonts/NotoEmoji-Regular.ttf");

/// Noto Sans Math, cut to the blocks a UI draws icons from by `scripts/subset-fonts.py`.
///
/// The symbol icons — `∿` for Sine, `∼` for Cosine — are Mathematical Operators, which no
/// emoji font carries. 81 KB against the full face's 967.
const NOTO_SANS_MATH: &[u8] = include_bytes!("../../assets/fonts/NotoSansMath-Subset.ttf");

/// Inter Regular and Medium, cut to text by `scripts/text-fonts.py`, with tabular
/// digits.
const TEXT: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const TEXT_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Inter-Medium.ttf");

/// The font stack, built from nothing: `default_fonts` is off, so
/// [`eframe::egui::FontDefinitions::default`] returns empty and every family here is one this
/// function writes in full, rather than one it reorders.
///
/// Monospace is Hack alone, plus the two symbol fallbacks every family carries. Proportional
/// and [`STRONG`] put their own text face first — Inter Regular and Medium — for the
/// same reason: it carries letters, digits and punctuation only, so an icon drawn as text
/// still falls through to a face that has it.
///
/// The symbol faces go last on every family, deliberately. epaint walks a family's list in
/// order and moves on when a face has no glyph, so they are reached only where the
/// alternative is a box.
pub fn fonts() -> eframe::egui::FontDefinitions {
    use eframe::egui::{FontData, FontDefinitions, FontFamily};

    let mut defs = FontDefinitions::default();
    for (name, bytes) in [
        ("text", TEXT),
        ("text-medium", TEXT_MEDIUM),
        ("hack", HACK),
        ("noto-emoji-full", NOTO_EMOJI),
        ("noto-sans-math", NOTO_SANS_MATH),
    ] {
        defs.font_data.insert(
            name.to_owned(),
            std::sync::Arc::new(FontData::from_static(bytes)),
        );
    }

    let fallbacks = ["noto-emoji-full", "noto-sans-math"].map(str::to_owned);
    defs.families.insert(
        FontFamily::Proportional,
        std::iter::once("text".to_owned())
            .chain(fallbacks.clone())
            .collect(),
    );
    defs.families.insert(
        FontFamily::Monospace,
        std::iter::once("hack".to_owned())
            .chain(fallbacks.clone())
            .collect(),
    );
    defs.families.insert(
        FontFamily::Name(STRONG.into()),
        std::iter::once("text-medium".to_owned())
            .chain(fallbacks)
            .collect(),
    );
    defs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(c: Color32) -> String {
        format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
    }

    /// The ladder: zoom 1 is the base size exactly, a size never shrinks as the zoom grows, a
    /// step is at most 1.5%, a zoom draws the same size every time it comes back, and the size
    /// is within half a step of the zoom's.
    #[test]
    fn canvas_fonts_step_on_a_fine_ladder() {
        assert_eq!(font_size(FONT_TINY, 1.0), FONT_TINY);
        assert_eq!(font_size(FONT_TITLE, 1.0), FONT_TITLE);
        // Zooms on one step draw one size, to the bit, which is what egui caches by.
        assert_eq!(font_size(FONT_TINY, 1.005).to_bits(), FONT_TINY.to_bits());
        assert_eq!(
            font_size(FONT_TINY, 2.01).to_bits(),
            (FONT_TINY * 2.0).to_bits()
        );
        let half_step = (0.5 / FONT_STEPS).exp2();
        let mut sizes = 0;
        let mut zoom = crate::ui::canvas::MIN_ZOOM;
        let mut last = font_size(FONT_BASE, zoom);
        while zoom <= crate::ui::canvas::MAX_ZOOM {
            let size = font_size(FONT_BASE, zoom);
            assert_eq!(size.to_bits(), font_size(FONT_BASE, zoom).to_bits());
            assert!(size >= last, "the size shrinks at zoom {zoom}");
            assert!(
                size <= last * 1.015,
                "a step of {} at zoom {zoom}",
                size / last
            );
            let ratio = size / (FONT_BASE * zoom);
            assert!(
                (1.0 / half_step - 1e-5..=half_step + 1e-5).contains(&ratio),
                "{size} at zoom {zoom} is {ratio} of the zoom's size"
            );
            if size != last {
                sizes += 1;
            }
            last = size;
            zoom += 0.0005;
        }
        // 0.25 to 3 is 3.58 doublings.
        assert!(sizes <= 175, "{sizes} sizes over the canvas's zooms");
    }

    #[test]
    fn the_anchors_resolve_to_the_vapor_preset() {
        let t = Theme::default();
        // The HSL triples are the tokens; the hex in the design system's comments is the
        // color they were rounded from, so the two differ by a shade. hsl(186,84%,58%) is
        // #3adcee, while the comment reads #3adfed = hsl(184.6,83.3%,57.8%). The tokens win,
        // because they are what the theme system actually interpolates.
        assert_eq!(hex(t.main.color()), "#3adcee");
        assert_eq!(hex(t.number.color()), "#a93aee");
        assert_eq!(hex(t.color.color()), "#ec4699");
        assert_eq!(hex(t.event.color()), "#f5c32e");
        assert_eq!(hex(t.solid.color()), "#47ee3a");
        assert_eq!(hex(t.text.color()), "#749cfb");
    }

    #[test]
    fn a_grayscale_theme_produces_true_gray_neutrals() {
        let mut t = Theme::default();
        t.main.s = 0.0;
        let bg = t.bg_primary();
        assert_eq!(bg.r(), bg.g());
        assert_eq!(bg.g(), bg.b());
    }

    /// The default is a preset by name, not merely near one. It is silvia's `vapor` rounded
    /// when the palette was first ported, and the table carries those rounded numbers so a
    /// person who wanders off the default can get back to it by clicking its name.
    #[test]
    fn choosing_vapor_returns_to_the_default() {
        let vapor = PRESETS
            .iter()
            .find(|p| p.key == "vapor")
            .expect("silvia's vapor is one of the sixteen");
        assert_eq!(vapor.theme, Theme::default());
    }

    /// Sixteen distinct looks. A duplicate key would make two buttons that cannot be told
    /// apart, and a duplicate theme would light two of them up at once.
    #[test]
    fn the_presets_are_sixteen_distinct_looks() {
        assert_eq!(PRESETS.len(), 16);
        for (i, a) in PRESETS.iter().enumerate() {
            for b in &PRESETS[i + 1..] {
                assert_ne!(a.key, b.key, "two presets named {}", a.key);
                assert_ne!(
                    a.theme, b.theme,
                    "{} and {} are the same look",
                    a.key, b.key
                );
            }
        }
    }

    /// Every preset survives the trip a preference makes: eight anchors out to JSON and back.
    #[test]
    fn a_theme_round_trips_through_the_preferences_file() {
        for preset in &PRESETS {
            let json = serde_json::to_string(&preset.theme).expect("serialize");
            let back: Theme = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(back, preset.theme, "{} did not survive", preset.key);
        }
    }

    /// A theme written without the solid or the text anchor loads: the anchors it names are
    /// kept and the missing one is the default's.
    #[test]
    fn a_theme_without_an_anchor_still_loads() {
        let default = Theme::default();
        for preset in &PRESETS {
            let t = preset.theme;
            for (key, expected) in [
                (
                    "solid",
                    Theme {
                        solid: default.solid,
                        ..t
                    },
                ),
                (
                    "text",
                    Theme {
                        text: default.text,
                        ..t
                    },
                ),
            ] {
                let mut json = serde_json::to_value(t).expect("serialize");
                json.as_object_mut()
                    .expect("a theme is an object")
                    .remove(key)
                    .expect("every anchor is written");
                let back: Theme = serde_json::from_value(json).expect("deserialize");
                assert_eq!(back, expected, "{} without {key}", preset.key);
            }
        }
    }

    /// The name on a zoomed-out node reads at 4.5:1 or better in every look, whatever the node
    /// makes, and its ground is not the canvas's.
    #[test]
    fn a_zoomed_out_node_reads_in_every_preset() {
        use crate::graph::PortType;
        use std::fmt::Write as _;
        for preset in &PRESETS {
            let t = preset.theme;
            let kinds = [
                Some(PortType::VaryingNumber),
                Some(PortType::VaryingColor),
                Some(PortType::Action),
                Some(PortType::Solid),
                Some(PortType::Text),
                Some(PortType::Notes),
                Some(PortType::SoundNumber),
                Some(PortType::UniformNumber),
                Some(PortType::UniformColor),
                Some(PortType::ListNumber),
                Some(PortType::ListColor),
                None,
            ];
            let mut row = format!("{:<10}", preset.key);
            for ty in kinds {
                let ratio = contrast(t.text_primary(), t.far_ground(ty));
                let _ = write!(row, " {ratio:5.2}");
                assert!(ratio >= 4.5, "{}: {ty:?} is {ratio}", preset.key);
                assert_ne!(t.far_ground(ty), t.bg_primary(), "{}: {ty:?}", preset.key);
            }
            println!("{row}");
        }
    }

    /// A cable reads on the canvas at 3:1 or better in every look, whatever it carries.
    #[test]
    fn a_cable_reads_on_the_canvas_in_every_preset() {
        use crate::graph::PortType;
        let mut dim = Vec::new();
        for preset in &PRESETS {
            let t = preset.theme;
            for ty in [
                PortType::VaryingNumber,
                PortType::VaryingColor,
                PortType::Action,
                PortType::Solid,
                PortType::Text,
                PortType::Notes,
                PortType::SoundNumber,
            ] {
                let ratio = contrast(t.wire(ty), t.canvas());
                if ratio < 3.0 {
                    dim.push(format!("{} {ty:?} {ratio:.2}", preset.key));
                }
            }
        }
        assert!(dim.is_empty(), "{dim:?}");
    }

    /// A link reads on a panel in every look, and is the main color itself where that does.
    #[test]
    fn a_link_reads_on_a_panel_in_every_preset() {
        for preset in &PRESETS {
            let t = preset.theme;
            let ratio = contrast(t.link(), t.bg_primary());
            assert!(ratio >= LINK_CONTRAST, "{}: {ratio}", preset.key);
            if contrast(t.primary(), t.bg_primary()) >= LINK_CONTRAST {
                assert_eq!(t.link(), t.primary(), "{}", preset.key);
            }
        }
    }

    /// Every word of a formula reads in its box in every look.
    #[test]
    fn a_formula_reads_in_its_box_in_every_preset() {
        use crate::formula::Ink;
        for preset in &PRESETS {
            let t = preset.theme;
            for (ink, least) in [
                (Ink::Plain, LINK_CONTRAST),
                (Ink::Number, LINK_CONTRAST),
                (Ink::Given, LINK_CONTRAST),
                (Ink::Picture, LINK_CONTRAST),
                (Ink::Function, LINK_CONTRAST),
                (Ink::Own, LINK_CONTRAST),
                // A remark is quieter than what runs.
                (Ink::Remark, 3.0),
            ] {
                let ratio = contrast(t.formula(ink), t.well());
                assert!(ratio >= least, "{} {ink:?}: {ratio}", preset.key);
            }
        }
    }

    /// The danger color reads on every ground it is drawn on in every look: the bar's, a
    /// list's, a node's two row bands, and a title bar and a toast's own tint, where it is the
    /// glyph and the words are the ordinary ink; and dark ink reads on it, Blackout's caption.
    #[test]
    fn the_danger_color_reads_in_every_preset() {
        for preset in &PRESETS {
            let t = preset.theme;
            for (ground, least) in [
                (t.bg_header(), 4.5),
                (t.bg_primary(), 4.5),
                (t.bg_secondary(), 4.5),
                (t.bg_tertiary(), 4.0),
                (t.title_bar(), 3.0),
                (t.danger_ground(), 3.0),
            ] {
                let ratio = contrast(t.danger(), ground);
                assert!(ratio >= least, "{}: {ratio} on {ground:?}", preset.key);
            }
            assert!(contrast(t.bg_header(), t.danger()) >= 4.5, "{}", preset.key);
            let ratio = contrast(t.text_primary(), t.danger_ground());
            assert!(ratio >= 4.5, "{}: a toast's words at {ratio}", preset.key);
        }
    }

    /// A color in OKLab, where a straight-line distance is close to a perceived one.
    fn oklab(c: Color32) -> [f32; 3] {
        let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        let l = (0.412_221_5 * r + 0.536_332_5 * g + 0.051_445_99 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    }

    /// The ports silvia's looks have no color for are told from every other by color in every look. Black
    /// to white is 1 in OKLab.
    #[test]
    fn every_port_stands_apart_from_the_others_in_every_preset() {
        const APART: f32 = 0.15;
        let mut near = Vec::new();
        for preset in &PRESETS {
            let t = preset.theme;
            let others = [
                ("number", t.number),
                ("color", t.color),
                ("event", t.event),
                ("solid", t.solid),
                ("text", t.text),
                ("sound", t.sound),
            ];
            for (name, anchor, against) in [
                ("solid", t.solid, &others[..3]),
                ("text", t.text, &others[..4]),
                ("sound", t.sound, &others[..5]),
                ("notes", t.notes, &others[..]),
            ] {
                for (other, color) in against {
                    let distance = oklab(anchor.color())
                        .iter()
                        .zip(oklab(color.color()))
                        .map(|(a, b)| (a - b).powi(2))
                        .sum::<f32>()
                        .sqrt();
                    if distance < APART {
                        near.push(format!("{}: {name} {distance:.3} {other}", preset.key));
                    }
                }
            }
        }
        assert!(near.is_empty(), "{near:#?}");
    }

    /// `from_rgb` is the inverse of `color`, which is what makes a color picked in the
    /// popup land back on the anchor it came from rather than one step off it.
    #[test]
    fn a_color_picked_out_of_the_popup_lands_back_on_its_anchor() {
        for preset in &PRESETS {
            for anchor in [
                preset.theme.main,
                preset.theme.number,
                preset.theme.color,
                preset.theme.event,
                preset.theme.solid,
                preset.theme.text,
                preset.theme.sound,
                preset.theme.notes,
            ] {
                let c = anchor.color();
                let back = Hsl::from_rgb(
                    f32::from(c.r()) / 255.0,
                    f32::from(c.g()) / 255.0,
                    f32::from(c.b()) / 255.0,
                    anchor.h,
                );
                // Through eight bits a channel and back, so the tolerance is one step of
                // that quantization rather than a float epsilon.
                assert_eq!(
                    back.color(),
                    c,
                    "{} {anchor:?} came back as {back:?}",
                    preset.key
                );
            }
        }
    }

    /// A gray has no hue of its own — every hue makes it — so it keeps the one it had.
    /// Without this, dragging an anchor's saturation to nothing and back would return a
    /// different color than it left with.
    #[test]
    fn a_gray_keeps_the_hue_it_came_in_with() {
        let gray = Hsl::from_rgb(0.5, 0.5, 0.5, 277.0);
        assert_eq!(gray.h, 277.0);
        assert_eq!(gray.s, 0.0);
    }

    #[test]
    fn neutrals_climb_in_lightness_as_they_get_more_interactive() {
        let t = Theme::default();
        let l = |c: Color32| c.r() as u32 + c.g() as u32 + c.b() as u32;
        assert!(l(t.bg_header()) < l(t.bg_sunken()));
        assert!(l(t.bg_sunken()) < l(t.bg_primary()));
        assert!(l(t.bg_primary()) < l(t.bg_secondary()));
        assert!(l(t.bg_secondary()) < l(t.bg_tertiary()));
        assert!(l(t.bg_tertiary()) < l(t.bg_interactive()));
        assert!(l(t.bg_interactive()) < l(t.bg_hover()));
        assert!(l(t.bg_hover()) < l(t.bg_active()));
    }
}
