// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mixer: two decks, a fade, and eight ways to cross between them.
//!
//! It is silvia's `MainMixer`, and it is not a node. An Output claims a deck with `Show on A`
//! or `Show on B`; the mixer samples the two claimed Outputs' published textures and draws
//! the crossfade into one target, which is what the preview, the editor background and the
//! projector all show. **The mixer's program is the one program that never recompiles**: it
//! is linked once, it is written against two textures rather than any graph, and an edit,
//! an undo or a rebuild of either deck's graph never touches it. That is what lets a
//! performer build deck B while deck A is on air — a DJ cueing the next record on the deck
//! that is not playing. See [docs/rendering.md](../docs/rendering.md#the-mixer).
//!
//! Pure: what the mixer *is* lives here, in the project's tier of saved state, and
//! `render/mixer.rs` is what draws it.

use crate::graph::{ControlRange, Graph, NodeId};
use serde::{Deserialize, Serialize};

/// One of the two decks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    A,
    B,
}

/// How the crossfade gets from deck A to deck B. The index is what the shader branches on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    #[default]
    Blend,
    HorizontalWipe,
    VerticalWipe,
    RadialWipe,
    DarkFirst,
    LightFirst,
    Checkerboard,
    HorizontalLines,
}

impl Method {
    /// Every method, in the order the shader numbers them.
    pub const ALL: [Method; 8] = [
        Method::Blend,
        Method::HorizontalWipe,
        Method::VerticalWipe,
        Method::RadialWipe,
        Method::DarkFirst,
        Method::LightFirst,
        Method::Checkerboard,
        Method::HorizontalLines,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Method::Blend => "Simple mix",
            Method::HorizontalWipe => "Horizontal wipe",
            Method::VerticalWipe => "Vertical wipe",
            Method::RadialWipe => "Radial wipe",
            Method::DarkFirst => "Dark fade first",
            Method::LightFirst => "Light fade first",
            Method::Checkerboard => "Checkerboard",
            Method::HorizontalLines => "Horizontal lines",
        }
    }

    /// The branch the shader takes: the method's position in [`Method::ALL`].
    pub fn index(self) -> i32 {
        Method::ALL
            .iter()
            .position(|m| *m == self)
            .map_or(0, |i| i as i32)
    }
}

/// How large the mix is drawn.
///
/// `Display`, the default, is the physical size of the connected display with the fewest
/// pixels — on a rig of a laptop and a projector, the projector, whose picture a smaller mix
/// would be scaled up to fill — and is `Viewport`'s size where no display has been reported.
/// `Viewport` follows the editor's canvas, capped at 1080 rows, which is silvia's *Match
/// Viewport*; `Fixed` is any size the resolution picker makes, for a projector whose shape is
/// known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Resolution {
    #[default]
    Display,
    Viewport,
    Fixed(u32, u32),
}

impl Resolution {
    /// The tallest a viewport-matched mix is drawn. A 4K editor window does not make the
    /// mix 4K; the projector is the size it is.
    pub const VIEWPORT_MAX_HEIGHT: u32 = 1080;

    /// What the picker calls the two that follow something, given the smallest display's size
    /// where one is known; `None` for a fixed size, which the picker names itself.
    pub fn label(self, display: Option<(u32, u32)>) -> Option<String> {
        match (self, display) {
            (Resolution::Display, Some((w, h))) => Some(format!("Match display ({w}x{h})")),
            (Resolution::Display, None) => Some("Match display".to_string()),
            (Resolution::Viewport, _) => Some("Match viewport".to_string()),
            (Resolution::Fixed(..), _) => None,
        }
    }

    /// The size to draw at, given the editor's canvas in pixels and the smallest display's
    /// physical size where one is known ([`smallest_display`]).
    pub fn pixels(self, viewport: (u32, u32), display: Option<(u32, u32)>) -> (u32, u32) {
        match self {
            Resolution::Display => match display {
                Some((w, h)) => (w.max(1), h.max(1)),
                None => Resolution::Viewport.pixels(viewport, None),
            },
            Resolution::Fixed(w, h) => (w.max(1), h.max(1)),
            Resolution::Viewport => {
                let (vw, vh) = (viewport.0.max(1), viewport.1.max(1));
                let height = vh.min(Self::VIEWPORT_MAX_HEIGHT);
                // Rounded, not truncated, so a 16:9 canvas at 1080 rows is 1920 wide and
                // not 1919.
                let width = (f64::from(height) * f64::from(vw) / f64::from(vh)).round() as u32;
                (width.max(1), height)
            }
        }
    }
}

/// The display with the fewest pixels among `displays`, each its physical size, or `None`
/// where there is none to read — a headless run, or a window system that has not reported
/// one. An empty size is no display, and the first of two the same size is the one.
pub fn smallest_display(displays: &[(u32, u32)]) -> Option<(u32, u32)> {
    displays
        .iter()
        .copied()
        .filter(|&(w, h)| w > 0 && h > 0)
        .min_by_key(|&(w, h)| u64::from(w) * u64::from(h))
}

impl From<Resolution> for String {
    fn from(r: Resolution) -> Self {
        match r {
            Resolution::Display => "display".to_string(),
            Resolution::Viewport => "viewport".to_string(),
            Resolution::Fixed(w, h) => format!("{w}x{h}"),
        }
    }
}

impl TryFrom<String> for Resolution {
    type Error = String;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        match s.as_str() {
            "display" => return Ok(Resolution::Display),
            "viewport" => return Ok(Resolution::Viewport),
            _ => {}
        }
        crate::nodes::output::parse_resolution(&s)
            .filter(|(w, h)| *w > 0 && *h > 0)
            .map(|(w, h)| Resolution::Fixed(w, h))
            .ok_or_else(|| format!("{s:?} is not \"display\", \"viewport\" or WIDTHxHEIGHT"))
    }
}

/// Which of the mixer's MIDI-bound controls a hand moved since the editor last told the
/// synth: what lets a hand's move win over a knob's or a note's write the editor had not seen,
/// even where the hand put the control back where the write found it — which, for a press,
/// is every time.
// One of each, and each read alone.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hands {
    pub balance: bool,
    pub master: bool,
    pub blackout: bool,
    pub freeze: bool,
}

/// The fade's ends: −1 is deck A alone, +1 is deck B alone.
pub const BALANCE: ControlRange = ControlRange {
    min: -1.0,
    max: 1.0,
    step: 0.01,
};

/// The Master's ends: 0 is black, 1 is the mix as it is.
pub const MASTER: ControlRange = ControlRange {
    min: 0.0,
    max: 1.0,
    step: 0.01,
};

/// What the mixer is set to. Project data: the rig, not any one workspace.
///
/// **Never an edit.** Claiming a deck, moving the fade and picking a method are playing the
/// instrument, and none of them enters the undo history — which is also what keeps undo,
/// which rebuilds every Output, from ever touching what is on air.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mixer {
    /// The Output on deck A, if one has claimed it.
    pub a: Option<NodeId>,
    /// The Output on deck B.
    pub b: Option<NodeId>,
    /// −1 is deck A alone, +1 is deck B alone. silvia's fade, curved through
    /// [`mix_amount`] so the ends are hard.
    pub balance: f32,
    pub method: Method,
    pub resolution: Resolution,
    /// Paint the mix behind the canvas, nodes and cables floating on the show.
    ///
    /// **Off at every launch, and never written to the project.** It is a way of *looking* at
    /// the patch you are editing right now, not a property of the show: opening a project to
    /// find the canvas already covered by the mix is a surprise, and one that hides the very
    /// graph the project was opened to work on. `H` is the same idea at full strength and is
    /// also not remembered.
    #[serde(skip)]
    pub background: bool,
    /// **The Master**: how bright the mix is as it goes out, wherever it is shown, from 0,
    /// which is black, to 1, which is the mix as it is. It is over Freeze and under Blackout.
    /// Playing, not editing, and never saved.
    #[serde(skip)]
    pub master: f32,
    /// **Blackout**: the mix is black until it is pressed again, wherever the mix is shown —
    /// the panel, the canvas behind the graph, a picture window, NDI and Syphon. The decks go
    /// on drawing under it, so letting go shows the mix as it stands and not as it was.
    /// Playing, not editing, and never saved.
    #[serde(skip)]
    pub blackout: bool,
    /// **Freeze**: the mix's last frame is shown again and again until it is pressed again,
    /// wherever the mix is shown, while the decks go on underneath. Blackout outranks it:
    /// both held is black, and letting Blackout go shows the frozen frame. Never saved.
    #[serde(skip)]
    pub freeze: bool,
}

impl Default for Mixer {
    fn default() -> Self {
        Self {
            a: None,
            b: None,
            balance: -1.0,
            method: Method::Blend,
            resolution: Resolution::Display,
            background: false,
            master: MASTER.max,
            blackout: false,
            freeze: false,
        }
    }
}

impl Mixer {
    /// Put an Output on a deck. The one that was there is simply replaced; an Output may be
    /// on both decks at once, as in silvia.
    pub fn claim(&mut self, channel: Channel, node: NodeId) {
        match channel {
            Channel::A => self.a = Some(node),
            Channel::B => self.b = Some(node),
        }
    }

    /// Take an Output off whichever decks it is on.
    pub fn release(&mut self, node: NodeId) {
        if self.a == Some(node) {
            self.a = None;
        }
        if self.b == Some(node) {
            self.b = None;
        }
    }

    pub fn on(&self, channel: Channel) -> Option<NodeId> {
        match channel {
            Channel::A => self.a,
            Channel::B => self.b,
        }
    }

    /// Whether a picture put on deck A changes nothing anyone is watching: A holds no Output,
    /// and either B holds none or the fade is hard over on it.
    pub fn a_is_free(&self) -> bool {
        self.a.is_none() && (self.b.is_none() || mix_amount(self.balance) >= 1.0)
    }

    /// Which decks this Output is on: `(A, B)`.
    pub fn decks_of(&self, node: NodeId) -> (bool, bool) {
        (self.a == Some(node), self.b == Some(node))
    }

    /// Every Output on a deck, each once.
    pub fn claimed(&self) -> impl Iterator<Item = NodeId> {
        self.a
            .into_iter()
            .chain(self.b.filter(|b| Some(*b) != self.a))
    }

    pub fn set_balance(&mut self, balance: f32) {
        self.balance = if balance.is_finite() {
            balance.clamp(BALANCE.min, BALANCE.max)
        } else {
            BALANCE.min
        };
    }

    pub fn set_master(&mut self, master: f32) {
        self.master = if master.is_finite() {
            master.clamp(MASTER.min, MASTER.max)
        } else {
            MASTER.max
        };
    }

    /// Drop a deck whose Output is gone, or whose id belongs to something that is not an
    /// Output any more. Run against the graph on both sides of the file and after any graph
    /// replacement, as the session is.
    pub fn reconcile(&mut self, graph: &Graph) {
        let is_output = |id: NodeId| graph.get(id).is_some_and(|n| n.def.is_output);
        if let Some(a) = self.a
            && !is_output(a)
        {
            self.a = None;
        }
        if let Some(b) = self.b
            && !is_output(b)
        {
            self.b = None;
        }
        self.set_balance(self.balance);
    }
}

/// How far short of the pole the fade stops. `tan` at exactly ±π/2 in 32-bit float lands
/// on whichever side of the pole the rounding put it, so hard B can come out as hard A;
/// 0.999 of the way is already hundreds of times past the unit range, so the ends are hard
/// and the sign is never in doubt.
const FADE_LIMIT: f32 = 0.999;

/// silvia's fade curve: the control runs −1 to +1 and the ends are hard A and hard B.
///
/// The shader computes the same curve; this is for the tests and the panel.
pub fn mix_amount(balance: f32) -> f32 {
    if balance.is_nan() {
        // A NaN fade would be a black frame; deck A is the answer instead.
        return 0.0;
    }
    let curved =
        0.5 + 0.5 * (balance.clamp(-FADE_LIMIT, FADE_LIMIT) * std::f32::consts::FRAC_PI_2).tan();
    curved.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fade_is_hard_at_both_ends_and_even_in_the_middle() {
        assert_eq!(mix_amount(-1.0), 0.0);
        assert_eq!(mix_amount(1.0), 1.0);
        assert!((mix_amount(0.0) - 0.5).abs() < 1e-6);
        assert_eq!(mix_amount(-7.0), 0.0, "clamped, not wrapped");
        assert_eq!(
            mix_amount(f32::NAN),
            0.0,
            "a NaN fade is deck A, not a black frame"
        );
    }

    #[test]
    fn the_master_is_between_black_and_the_mix() {
        let mut m = Mixer::default();
        for (to, stands) in [(0.4, 0.4), (-1.0, 0.0), (3.0, 1.0), (f32::NAN, 1.0)] {
            m.set_master(to);
            assert_eq!(m.master, stands, "{to}");
        }
    }

    /// Deck A is free where nothing on it or behind it is on show.
    #[test]
    fn a_is_free_only_where_nobody_would_see_it_change() {
        let mut m = Mixer::default();
        assert!(m.a_is_free());
        m.claim(Channel::B, NodeId(1));
        assert!(!m.a_is_free(), "a black A is half of this mix");
        m.set_balance(0.0);
        assert!(!m.a_is_free());
        m.set_balance(1.0);
        assert!(m.a_is_free(), "B alone is showing");
        m.claim(Channel::A, NodeId(2));
        assert!(!m.a_is_free());
    }

    #[test]
    fn a_resolution_round_trips_as_a_string() {
        for r in [
            Resolution::Display,
            Resolution::Viewport,
            Resolution::Fixed(1280, 720),
            Resolution::Fixed(720, 1280),
        ] {
            let s: String = r.into();
            assert_eq!(Resolution::try_from(s).unwrap(), r);
        }
        assert!(Resolution::try_from("banana".to_string()).is_err());
        assert!(Resolution::try_from("0x0".to_string()).is_err());
    }

    #[test]
    fn a_viewport_resolution_keeps_the_canvas_aspect_under_the_cap() {
        let display = Some((1280, 800));
        assert_eq!(
            Resolution::Viewport.pixels((1600, 900), display),
            (1600, 900)
        );
        assert_eq!(
            Resolution::Viewport.pixels((3840, 2160), None),
            (1920, 1080)
        );
        assert_eq!(
            Resolution::Viewport.pixels((0, 0), None),
            (1, 1),
            "never zero"
        );
        assert_eq!(
            Resolution::Fixed(1080, 1920).pixels((1600, 900), display),
            (1080, 1920)
        );
    }

    /// The default mix is the smallest display's size, uncapped, because that display is the
    /// projector; with no display reported it is the viewport-matched mix.
    #[test]
    fn a_display_resolution_is_the_smallest_display_or_else_the_viewport() {
        assert_eq!(
            Resolution::Display.pixels((1600, 900), Some((3840, 2160))),
            (3840, 2160)
        );
        assert_eq!(
            Resolution::Display.pixels((3840, 2160), None),
            Resolution::Viewport.pixels((3840, 2160), None)
        );
    }

    #[test]
    fn the_smallest_display_is_the_one_with_the_fewest_pixels() {
        // An ultrawide, a projector and a laptop: the projector has the fewest pixels.
        assert_eq!(
            smallest_display(&[(3440, 1440), (1920, 1080), (2560, 1600)]),
            Some((1920, 1080))
        );
        // Fewest pixels, not the shortest side: 1080x1920 is 2.07 MP and 1600x1200 is 1.92.
        assert_eq!(
            smallest_display(&[(1080, 1920), (1600, 1200)]),
            Some((1600, 1200))
        );
        assert_eq!(
            smallest_display(&[(1920, 1080), (1080, 1920)]),
            Some((1920, 1080)),
            "the first of two the same size"
        );
        assert_eq!(smallest_display(&[(2560, 1440)]), Some((2560, 1440)));
        assert_eq!(smallest_display(&[]), None, "headless: nothing to read");
        assert_eq!(
            smallest_display(&[(0, 0), (1920, 1080)]),
            Some((1920, 1080)),
            "an empty size is no display"
        );
        assert_eq!(smallest_display(&[(0, 1080)]), None);
    }

    #[test]
    fn the_matching_entries_are_labeled_and_a_fixed_size_is_not() {
        assert_eq!(
            Resolution::Display.label(Some((1920, 1080))).as_deref(),
            Some("Match display (1920x1080)")
        );
        assert_eq!(
            Resolution::Display.label(None).as_deref(),
            Some("Match display")
        );
        assert_eq!(
            Resolution::Viewport.label(None).as_deref(),
            Some("Match viewport")
        );
        assert_eq!(Resolution::Fixed(1920, 1080).label(None), None);
    }

    #[test]
    fn the_default_is_hard_a_matching_the_display_and_off_the_background() {
        let m = Mixer::default();
        assert_eq!(m.balance, -1.0);
        assert_eq!(m.method, Method::Blend);
        assert_eq!(m.resolution, Resolution::Display);
        assert!(!m.background, "the canvas is not covered until a hand asks");
        assert!(!m.blackout && !m.freeze, "the show is not held at launch");
        assert_eq!(m.master, 1.0, "nor held down");
        assert_eq!(m.claimed().count(), 0);
    }

    /// Projecting to the background is about the editor in front of you this minute, so a
    /// project that was saved with it on opens with it off.
    #[test]
    fn projecting_to_the_background_is_not_saved() {
        let m = Mixer {
            background: true,
            master: 0.25,
            blackout: true,
            freeze: true,
            ..Mixer::default()
        };
        let json = serde_json::to_string(&m).expect("serializes");
        for field in ["background", "master", "blackout", "freeze"] {
            assert!(!json.contains(field), "{field} is not written: {json}");
        }
        let back: Mixer = serde_json::from_str(&json).expect("reads back");
        assert!(!back.background, "and it comes back off");
        assert!(!back.blackout && !back.freeze, "and so do the holds");
        assert_eq!(back.master, 1.0, "and the mix at its own brightness");
    }

    #[test]
    fn one_output_on_both_decks_is_claimed_once() {
        let mut m = Mixer::default();
        m.claim(Channel::A, NodeId(3));
        m.claim(Channel::B, NodeId(3));
        assert_eq!(m.claimed().collect::<Vec<_>>(), vec![NodeId(3)]);
        assert_eq!(m.decks_of(NodeId(3)), (true, true));
        m.release(NodeId(3));
        assert_eq!(m.claimed().count(), 0);
    }

    #[test]
    fn reconcile_drops_a_deck_whose_output_is_gone() {
        let mut g = Graph::new();
        let out = crate::nodes::add_to_graph(&mut g, "output", emath::Pos2::ZERO).unwrap();
        let not_an_output =
            crate::nodes::add_to_graph(&mut g, "checkerboard", emath::Pos2::ZERO).unwrap();
        let mut m = Mixer::default();
        m.claim(Channel::A, out);
        m.claim(Channel::B, not_an_output);
        m.balance = 4.0;
        m.reconcile(&g);
        assert_eq!(m.a, Some(out));
        assert_eq!(m.b, None, "a checkerboard cannot be on a deck");
        assert_eq!(m.balance, 1.0, "a fade outside its range is brought back");
        g.remove_node(out);
        m.reconcile(&g);
        assert_eq!(m.a, None);
    }
}
