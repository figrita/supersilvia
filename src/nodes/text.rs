// SPDX-License-Identifier: AGPL-3.0-or-later

//! Words, as a picture.
//!
//! The one node in the library that puts a letter on the screen. The letters are rasterized by
//! GStreamer's pango plugin — [`crate::video::text`] — rather than by a font crate, because
//! `nodes/` may take no graphical dependency and a rasterizer is one.
//!
//! **The words are a text input, with a box of their own.** What is typed is a
//! [`ValueKind::Text`] under the input's key, four lines tall, and a cable's words stand in its
//! place while one is plugged in. Empty words draw nothing. See docs/nodes.md under *Text*.
//!
//! **The colors are the patch's.** The pipeline draws white on black and only the coverage is
//! used: `ink` is that picture as a port, and `output` is WGSL mixing Text Color into
//! Background Color by it — silvia's own `mix(bg, textColor, mask)`, and the shape
//! `cellularautomata` takes, where the state is the port and the picture is the shader reading
//! it. So a color on a cable costs no rebuild, and neither does a keystroke: a new string is a
//! new pipeline, never a new shader.
//!
//! **The last finished picture stays up until the next is ready**, and one rendering is under
//! way at a time: words that change faster than they can be drawn are drawn as often as they
//! can be, each rendering starting on the newest words when the one before it lands. See
//! [`Letters`].
//!
//! The fonts are the machine's. The Font menu is every family fontconfig lists, and a family
//! name goes to pango, which finds it through the same fontconfig. silvia's twenty faces stay
//! declared as the choices a machine that cannot list its fonts falls back to, and a project
//! naming a face this machine does not have falls back to one it does — which is what a
//! browser did for silvia.

use crate::graph::NodeId;
use crate::graph::PortType::{Text, VaryingColor};
use crate::nodes::{
    Category, Control, CpuDef, CpuNode, Frame, FrameOf, InputDef, NodeDef, NumberField, OptionDef,
    OptionKind, OutputDef, OutputKind, TickContext, ValueDef, ValueKind,
};
use crate::video::text::{Spec, Words};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How tall the box is, in lines: silvia's four, whose default is four short lines stacked.
const LINES: u8 = 4;

/// silvia's own default, kept.
const WORDS: &str = "This\nMachine\nKills\nFascists";

pub static DEF: NodeDef = NodeDef {
    slug: "text",
    category: Category::Text,
    icon: "✏",
    label: "Text",
    tooltip: "Words as a picture. Type into the box, or cable text into it; Text Color and Background Color are \
              mixed over the letters, so the patch colors them. The fonts are the machine's, \
              and a face it does not have falls back to one it does.",
    // Prose in a column the width of a number control is a column of single words, which is
    // what widened `note`.
    width: Some(232.0),
    inputs: &[
        InputDef {
            key: "words",
            label: "Words",
            ty: Text,
            control: Control::None,
        },
        InputDef {
            key: "textColor",
            label: "Text Color",
            ty: VaryingColor,
            control: Control::color("#ffffffff"),
        },
        InputDef {
            key: "backgroundColor",
            label: "Background Color",
            ty: VaryingColor,
            control: Control::color("#000000ff"),
        },
    ],
    outputs: &[
        OutputDef {
            key: "ink",
            label: "Ink",
            ty: VaryingColor,
            kind: OutputKind::Texture,
            frame: Some(FrameOf::Texture("ink")),
            // The rasterized string: white letters on black, mapped from worldspace into the
            // texture's own [0,1] by its real aspect, with v flipped because rows are
            // uploaded top first — the same mapping the camera and the clip use, and
            // mirrored outward past its own edge by the texture's own wrap mode.
            wgsl: |node, ctx, _func| {
                let tex = ctx.texture_uniform(node, "ink");
                let sampler = ctx.sampler(node, "ink");
                format!(
                    "{}\n    return textureSampleLevel({tex}, {sampler}, t, 0.0);",
                    sample_wgsl(&tex)
                )
            },
            ..OutputDef::EMPTY
        },
        OutputDef {
            key: "output",
            label: "Output",
            ty: VaryingColor,
            kind: OutputKind::Shader,
            frame: Some(FrameOf::Texture("ink")),
            // silvia's: the coverage is a mask between the two colors, and nothing of the
            // rendered picture's own color survives.
            // The sibling port's own sampler, since `ink` is the texture being read.
            wgsl: |node, ctx, _func| {
                let tex = ctx.texture_uniform(node, "ink");
                let sampler = ctx.sampler(node, "ink");
                let ink = ctx.input(node, "textColor", "uv");
                let ground = ctx.input(node, "backgroundColor", "uv");
                format!(
                    "{}\n    let mask = textureSampleLevel({tex}, {sampler}, t, 0.0).r;
    return mix({ground}, {ink}, mask);",
                    sample_wgsl(&tex)
                )
            },
            ..OutputDef::EMPTY
        },
    ],
    options: &[
        OptionDef {
            key: "font",
            label: "Font",
            // silvia's own default face.
            default: "Palatino Linotype",
            // What the menu offers: the machine's own families.
            found: Some(crate::video::text::families),
            // silvia's twenty, as family names, for a machine that cannot list its own: pango
            // takes a family and fontconfig finds the nearest thing the machine has, which is
            // the fallback a browser did for silvia's own comma-separated stacks.
            choices: &[
                ("Arial", "Arial"),
                ("Verdana", "Verdana"),
                ("Tahoma", "Tahoma"),
                ("Trebuchet MS", "Trebuchet MS"),
                ("Times New Roman", "Times New Roman"),
                ("Georgia", "Georgia"),
                ("Garamond", "Garamond"),
                ("Courier New", "Courier New"),
                ("Lucida Console", "Lucida Console"),
                ("Impact", "Impact"),
                ("Comic Sans MS", "Comic Sans MS"),
                ("Consolas", "Consolas"),
                ("Monaco", "Monaco"),
                ("Brush Script MT", "Brush Script MT"),
                ("Palatino Linotype", "Palatino Linotype"),
                ("Segoe UI", "Segoe UI"),
                ("Sans", "Generic Sans-Serif"),
                ("Serif", "Generic Serif"),
                ("Monospace", "Generic Monospace"),
                ("Cursive", "Generic Cursive"),
            ],
            // Read by `tick`, which builds the pipeline on it. No shader depends on it.
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "size",
            label: "Size",
            default: "64",
            // A plain number field: silvia's own control is a number from 8 to 512, and a
            // select of eight sizes would be a worse answer than a field that takes any of
            // them. The one choice is the default's home; the field takes any size.
            choices: &[("64", "64")],
            kind: OptionKind::Runtime,
            number: Some(SIZE),
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "weight",
            label: "Weight",
            default: "bold",
            choices: &[
                ("normal", "Normal"),
                ("bold", "Bold"),
                ("lighter", "Lighter"),
            ],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "align",
            label: "Align",
            default: "center",
            choices: &[("left", "Left"), ("center", "Center"), ("right", "Right")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "baseline",
            label: "Baseline",
            default: "middle",
            choices: &[("top", "Top"), ("middle", "Middle"), ("bottom", "Bottom")],
            kind: OptionKind::Runtime,
            ..OptionDef::EMPTY
        },
        OptionDef {
            key: "texsize",
            label: "Texture Size",
            default: "1280x720",
            // Any `WIDTHxHEIGHT` the resolution picker writes, as an Output's; the one choice
            // is the default's home.
            choices: &[("1280x720", "1280x720")],
            kind: OptionKind::Runtime,
            resolution: true,
            ..OptionDef::EMPTY
        },
        OptionDef::check("fit", "Shrink to fit", false, OptionKind::Runtime),
        crate::nodes::SHOW_PREVIEW,
    ],
    values: &[ValueDef {
        key: "words",
        // No label: the box is the whole row, and a caption reading "Text" over a box of text
        // is a caption that says nothing.
        label: "",
        kind: ValueKind::Text {
            rows: LINES,
            placeholder: "the words",
            default: WORDS,
        },
    }],
    // The letters on the node, under the heading every other source's picture is under: a
    // font or an alignment changed with nothing wired up otherwise changes nothing anybody
    // can see.
    regions: &[crate::nodes::Region::Preview("ink")],
    cpu: Some(CpuDef {
        create: || Box::new(TextNode::new()),
        integrates: false,
        live: false,
    }),
    ..NodeDef::EMPTY
};

/// The worldspace-to-texture mapping both bodies start from, declaring `t`.
fn sample_wgsl(tex: &str) -> String {
    format!(
        "    let texSize = vec2f(textureDimensions({tex}));
    let aspect = texSize.x / max(texSize.y, 1.0);
    let t = vec2f((uv.x / aspect + 1.0) * 0.5, 1.0 - (uv.y + 1.0) * 0.5);"
    )
}

/// The sizes silvia's own control would take, whole, from 8 to 512 pixels.
const SIZE: NumberField = NumberField {
    min: 8.0,
    max: 512.0,
    integer: true,
    unit: "px",
};

/// Size as the pipeline takes it, with anything unparseable landing on the default.
fn size_of(text: &str) -> u32 {
    SIZE.read(text).map_or(64, |v| v as u32)
}

/// silvia's weight names, as pango's.
fn weight_of(option: &str) -> &'static str {
    match option {
        "normal" => "Normal",
        "lighter" => "Light",
        _ => "Bold",
    }
}

/// silvia's vertical alignment, as `textoverlay`'s.
fn baseline_of(option: &str) -> &'static str {
    match option {
        "top" => "top",
        "bottom" => "bottom",
        _ => "center",
    }
}

/// And its horizontal one, which the two spell the same way.
fn align_of(option: &str) -> &'static str {
    match option {
        "left" => "left",
        "right" => "right",
        _ => "center",
    }
}

/// How long a rendering may take before a render stops holding its frame for it and the node
/// says so. It is still taken when it lands.
const PATIENCE: Duration = Duration::from_secs(10);

/// A rendering under way: its picture once it has one, or why it will have none.
trait Rendering {
    fn poll(&mut self) -> Option<Result<Arc<Frame>, String>>;
}

impl Rendering for Words {
    fn poll(&mut self) -> Option<Result<Arc<Frame>, String>> {
        Words::poll(self)
    }
}

/// The picture on show, and the one being drawn to replace it.
struct Letters<R> {
    /// What the last step asked for.
    wanted: Option<Spec>,
    /// The one rendering under way, what it is of and when it started. Left to land whatever
    /// is asked for meanwhile: words that change every tick would otherwise never finish.
    drawing: Option<(Spec, Instant, R)>,
    /// The last finished picture, and what it is of. Republished untouched: the renderer has
    /// seen this `Arc` and skips it, so a still string costs one upload in its life.
    shown: Option<(Spec, Arc<Frame>)>,
    /// What is wanted could not be drawn, and is not tried again until something else is.
    refused: bool,
    /// Why the last rendering to finish failed, if it did.
    error: Option<String>,
    /// The rendering under way has outlasted [`PATIENCE`].
    overdue: bool,
}

impl<R: Rendering> Letters<R> {
    fn new() -> Self {
        Self {
            wanted: None,
            drawing: None,
            shown: None,
            refused: false,
            error: None,
            overdue: false,
        }
    }

    /// Take what has landed, and start on `wanted` if it is not on show and nothing else is
    /// being drawn.
    fn step(&mut self, wanted: Spec, now: Instant, start: impl FnOnce(&Spec) -> R) {
        if self.wanted.as_ref() != Some(&wanted) {
            self.refused = false;
            self.wanted = Some(wanted);
        }
        self.land();
        if !self.settled()
            && self.drawing.is_none()
            && let Some(wanted) = &self.wanted
        {
            self.drawing = Some((wanted.clone(), now, start(wanted)));
        }
        if self.showing() {
            self.error = None;
        }
        self.overdue = !self.settled()
            && self
                .drawing
                .as_ref()
                .is_some_and(|(_, since, _)| now.saturating_duration_since(*since) >= PATIENCE);
    }

    fn land(&mut self) {
        let Some(landed) = self.drawing.as_mut().and_then(|(_, _, r)| r.poll()) else {
            return;
        };
        let Some((spec, ..)) = self.drawing.take() else {
            return;
        };
        match landed {
            // Words that came back to what is on show while others were drawn keep it.
            Ok(_) if self.showing() => {}
            Ok(frame) => {
                self.shown = Some((spec, frame));
                self.error = None;
            }
            Err(e) => {
                self.refused = self.wanted.as_ref() == Some(&spec);
                self.error = Some(e);
            }
        }
    }

    /// The picture on show is the one wanted.
    fn showing(&self) -> bool {
        self.shown.as_ref().map(|(spec, _)| spec) == self.wanted.as_ref()
    }

    /// There is nothing left to draw: what is wanted is on show, or cannot be drawn.
    fn settled(&self) -> bool {
        self.refused || self.showing()
    }

    fn waiting(&self) -> bool {
        !self.settled() && !self.overdue
    }

    fn error(&self) -> Option<String> {
        if self.overdue {
            return Some(format!("text: nothing drawn in {} s", PATIENCE.as_secs()));
        }
        self.error.clone()
    }
}

struct TextNode {
    letters: Letters<Words>,
    /// Published until the first picture arrives, so the sampler always has a texture.
    black: Arc<Frame>,
}

impl TextNode {
    fn new() -> Self {
        Self {
            letters: Letters::new(),
            black: Arc::new(Frame::solid(2, 2, [0, 0, 0, 255])),
        }
    }

    /// What the node is asking for this frame.
    fn spec(id: NodeId, ctx: &TickContext<'_>) -> Spec {
        let (width, height) = crate::nodes::output::read_resolution(ctx.option(id, "texsize"));
        Spec {
            text: ctx.text(id, "words").to_string(),
            family: ctx.option(id, "font").to_string(),
            weight: weight_of(ctx.option(id, "weight")),
            size: size_of(ctx.option(id, "size")),
            align: align_of(ctx.option(id, "align")),
            baseline: baseline_of(ctx.option(id, "baseline")),
            width,
            height,
            fit: ctx.option(id, "fit") == crate::nodes::ON,
        }
    }
}

impl CpuNode for TextNode {
    fn reset_in_place(&self) -> bool {
        true
    }

    fn reset(&mut self) {
        // Nothing accumulates. The picture is a function of the string and the options, and a
        // render starting over would draw the same letters.
    }

    fn tick(&mut self, id: NodeId, ctx: &mut TickContext<'_>) {
        self.letters
            .step(Self::spec(id, ctx), Instant::now(), Words::render);
        let frame = self
            .letters
            .shown
            .as_ref()
            .map_or(&self.black, |(_, frame)| frame);
        ctx.publish_frame(id, "ink", Arc::clone(frame));
    }

    fn waiting(&self) -> bool {
        self.letters.waiting()
    }

    fn error(&self) -> Option<String> {
        self.letters.error()
    }

    fn debug(&self) -> Option<String> {
        let spec = self.letters.wanted.as_ref()?;
        Some(format!(
            "text {}x{} {} {}px, {} chars",
            spec.width,
            spec.height,
            spec.family,
            spec.size,
            spec.text.chars().count(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Anything silvia's own control could hold is a size, and nothing else is.
    #[test]
    fn a_size_is_a_number_in_silvias_range() {
        for good in ["8", "64", " 512 "] {
            assert!(SIZE.holds(good), "{good}");
        }
        for bad in ["", "7", "513", "64px", "big"] {
            assert!(!SIZE.holds(bad), "{bad}");
        }
        assert_eq!(size_of("nonsense"), 64, "and a fallback is the default");
        assert_eq!(size_of("96"), 96);
        assert_eq!(size_of("1000"), 512, "and a size past the end is the end");
    }

    /// silvia's names for the weights and the baselines, as the renderer's.
    #[test]
    fn the_options_map_onto_pango() {
        assert_eq!(weight_of("lighter"), "Light");
        assert_eq!(weight_of("normal"), "Normal");
        assert_eq!(weight_of("bold"), "Bold");
        assert_eq!(baseline_of("middle"), "center");
        assert_eq!(baseline_of("top"), "top");
        assert_eq!(align_of("center"), "center");
    }

    /// The node starts holding silvia's four lines, so it draws something before it is typed
    /// into.
    #[test]
    fn the_words_start_at_silvias_own() {
        let value = DEF.value("words").expect("the text value");
        assert_eq!(value.default(), WORDS);
        assert_eq!(value.rows(), LINES);
    }

    /// A rendering the test lands by hand.
    type Landing = Rc<RefCell<Option<Result<Arc<Frame>, String>>>>;

    impl Rendering for Landing {
        fn poll(&mut self) -> Option<Result<Arc<Frame>, String>> {
            self.borrow_mut().take()
        }
    }

    /// [`Letters`] beside every rendering it started, oldest first.
    struct Desk {
        letters: Letters<Landing>,
        started: Vec<(String, Landing)>,
        now: Instant,
    }

    impl Desk {
        fn new() -> Self {
            Self {
                letters: Letters::new(),
                started: Vec::new(),
                now: Instant::now(),
            }
        }

        fn say(&mut self, text: &str) {
            let spec = Spec {
                text: text.to_string(),
                family: "Sans".to_string(),
                weight: "Bold",
                size: 64,
                align: "center",
                baseline: "center",
                width: 320,
                height: 180,
                fit: false,
            };
            let started = &mut self.started;
            self.letters.step(spec, self.now, |spec| {
                let landing = Landing::default();
                started.push((spec.text.clone(), Rc::clone(&landing)));
                landing
            });
        }

        /// Finish the newest rendering, for the next step to find.
        fn land(&mut self, how: Result<(), &str>) {
            let (_, landing) = self.started.last().expect("something started");
            *landing.borrow_mut() = Some(
                how.map(|()| Arc::new(Frame::solid(2, 2, [255; 4])))
                    .map_err(str::to_string),
            );
        }

        fn started(&self) -> Vec<&str> {
            self.started.iter().map(|(text, _)| text.as_str()).collect()
        }

        fn shown(&self) -> Option<&str> {
            self.letters.shown.as_ref().map(|(s, _)| s.text.as_str())
        }
    }

    /// One rendering at a time, the picture on show held until it lands, and the newest words
    /// next: those that came and went meanwhile are never drawn.
    #[test]
    fn the_newest_words_are_drawn_next_and_one_at_a_time() {
        let mut desk = Desk::new();
        desk.say("a");
        assert!(desk.letters.waiting());
        desk.land(Ok(()));
        desk.say("a");
        assert_eq!(desk.shown(), Some("a"));
        assert!(!desk.letters.waiting());

        for text in ["b", "c", "d"] {
            desk.say(text);
            assert_eq!(desk.shown(), Some("a"), "held while b is drawn");
            assert!(desk.letters.waiting());
        }
        assert_eq!(desk.started(), ["a", "b"]);
        desk.land(Ok(()));
        desk.say("d");
        assert_eq!(desk.shown(), Some("b"), "shown though d is wanted");
        assert_eq!(desk.started(), ["a", "b", "d"]);
        assert!(desk.letters.waiting(), "b is not what was asked for");
        desk.land(Ok(()));
        desk.say("d");
        assert_eq!(desk.shown(), Some("d"));
        assert!(!desk.letters.waiting());
        desk.say("d");
        assert_eq!(desk.started().len(), 3, "nothing changed, nothing drawn");
    }

    /// Words that go back to what is on show keep it: the ones drawn between never appear.
    #[test]
    fn words_that_come_back_keep_their_picture() {
        let mut desk = Desk::new();
        desk.say("a");
        desk.land(Ok(()));
        desk.say("a");
        desk.say("b");
        desk.say("a");
        assert!(!desk.letters.waiting());
        desk.land(Ok(()));
        desk.say("a");
        assert_eq!(desk.shown(), Some("a"));
        assert_eq!(desk.started(), ["a", "b"]);
    }

    /// A failure is said, holds no render and is not tried again until the words change; then
    /// the words that failed are tried afresh.
    #[test]
    fn a_failure_is_said_once_and_not_retried() {
        let mut desk = Desk::new();
        desk.say("a");
        desk.land(Ok(()));
        desk.say("a");
        desk.say("b");
        desk.land(Err("no"));
        for _ in 0..5 {
            desk.say("b");
            assert_eq!(desk.letters.error().as_deref(), Some("no"));
            assert!(!desk.letters.waiting());
            assert_eq!(desk.shown(), Some("a"), "the last picture stays");
        }
        assert_eq!(desk.started(), ["a", "b"]);
        desk.say("a");
        assert_eq!(desk.letters.error(), None, "a is on show");
        desk.say("b");
        assert_eq!(desk.started(), ["a", "b", "b"]);
        // Words that failed after they were replaced leave the newest to be drawn.
        desk.say("c");
        desk.land(Err("no"));
        desk.say("c");
        assert_eq!(desk.started(), ["a", "b", "b", "c"]);
        assert!(desk.letters.waiting());
    }

    /// A rendering that never ends stops holding a render, and says so; it is still taken if
    /// it lands.
    #[test]
    fn a_rendering_that_hangs_holds_no_render_for_good() {
        let mut desk = Desk::new();
        desk.say("a");
        desk.now += PATIENCE;
        for text in ["a", "b", "c"] {
            desk.say(text);
            assert!(!desk.letters.waiting(), "{text} is not waited for");
            assert!(desk.letters.error().is_some());
        }
        assert_eq!(desk.started(), ["a"]);
        desk.land(Ok(()));
        desk.say("a");
        assert_eq!(desk.shown(), Some("a"));
        assert_eq!(desk.letters.error(), None);
    }
}
