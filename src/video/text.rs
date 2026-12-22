// SPDX-License-Identifier: AGPL-3.0-or-later

//! Words into a picture, through the same GStreamer that already decodes the clips.
//!
//! `nodes/` may take no graphical dependency and a font rasterizer is one, so the letters are
//! drawn by the **pango** plugin that is in the box for subtitles: `textoverlay` composites a
//! string onto a frame of the size the node asked for, with a font description, a horizontal
//! and a vertical alignment. That is the whole of the drawing, and no font crate is taken on
//! to get it.
//!
//! **It is `textoverlay` rather than `textrender`.** The two are one plugin and one
//! rasterizer; what differs is the canvas. `textrender` sizes its output to the text it was
//! given, which would make the Size control a resolution rather than a size — a word would
//! fill the frame whatever it said. `textoverlay` draws into a frame of a stated size, which
//! is silvia's own canvas with `fillText` on it, so Size, Align and Baseline mean there what
//! they mean there.
//!
//! **One frame per string.** The pipeline carries `num-buffers=1`: it renders once and is taken
//! down. The whole of its life is a worker thread's, because building a pipeline and stopping
//! one each take milliseconds a tick does not have.
//! Nothing republishes while nothing changes — the node holds the `Arc` and hands the same one
//! out every tick, which the renderer skips having seen it — and a keystroke builds a new
//! pipeline rather than a new shader.
//!
//! **The words are literal.** `textoverlay` hands its `text` to pango as markup and has no
//! property that says otherwise, so the string is escaped on its way in.
//!
//! The picture is white on black, which is silvia's: only the coverage is used, and the two
//! colors are the patch's, mixed over it in WGSL.

use super::{Delivery, propose_video_meta, sink_chain};
use crate::nodes::Frame;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Everything a rendering depends on. A tick builds one and compares it with the last, so a
/// frame is drawn when something changed and never otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub text: String,
    /// A font family as the machine's font list names it. A face that is not installed falls
    /// back, which is what a browser did for silvia.
    pub family: String,
    /// The pango weight keyword: `Normal`, `Bold` or `Light`.
    pub weight: &'static str,
    /// Pixels, not points — the size is a size on this canvas, as silvia's `64px` is.
    pub size: u32,
    /// `left`, `center` or `right`.
    pub align: &'static str,
    /// `top`, `center` or `bottom`, which is `textoverlay`'s spelling of silvia's baseline.
    pub baseline: &'static str,
    pub width: u32,
    pub height: u32,
}

impl Spec {
    /// The pango font description the size, the family and the weight come to.
    ///
    /// The comma ends the family. Without it pango reads a family's last word as a style
    /// where it is one — `Times New Roman` as `Times New` in roman, `DIN Condensed` as `DIN`
    /// condensed — and draws the fallback.
    fn font_desc(&self) -> String {
        format!("{}, {} {}px", self.family, self.weight, self.size)
    }
}

/// A person's words as pango markup that draws exactly them. A nul, which would end the string
/// early, is dropped.
fn literal(text: &str) -> gst::glib::GString {
    gst::glib::markup_escape_text(&text.replace('\0', ""))
}

/// How long a pipeline may go without a picture before it is given up on. The first one on a
/// machine may wait for fontconfig to read every font there is.
const LIMIT: Duration = Duration::from_secs(60);

/// One string being drawn, on a thread of its own.
pub struct Words {
    drawn: mpsc::Receiver<Result<Arc<Frame>, String>>,
}

impl Words {
    /// Start drawing a string. Returns at once; [`Words::poll`] says when it has been.
    pub fn render(spec: &Spec) -> Self {
        let (tx, drawn) = mpsc::channel();
        let spec = spec.clone();
        // A thread that cannot be made drops the sender, which `poll` reads as a failure.
        let _ = std::thread::Builder::new()
            .name("text".to_string())
            .spawn(move || {
                let pipeline = match Pipeline::play(&spec) {
                    Ok(pipeline) => pipeline,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                // Sent before the pipeline is stopped. The node may be gone by then, and a
                // send to nobody is not an error.
                let _ = tx.send(pipeline.frame().map(Arc::new));
            });
        Self { drawn }
    }

    /// The frame once it has been drawn, or why there will be none. `None` until one or the
    /// other, and never waits. Said once.
    pub fn poll(&mut self) -> Option<Result<Arc<Frame>, String>> {
        match self.drawn.try_recv() {
            Ok(landed) => Some(landed),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("text: the drawing stopped".to_string()))
            }
        }
    }
}

/// The pipeline that draws one string, stopped when dropped.
struct Pipeline {
    pipeline: gst::Pipeline,
    sink: gst_app::AppSink,
}

impl Pipeline {
    fn play(spec: &Spec) -> Result<Self, String> {
        gst::init().map_err(|e| format!("gstreamer: {e}"))?;

        // A black frame of the asked-for size, the string composited onto it, and the sink
        // chain every other source here ends in. The string itself is set as a property
        // rather than spliced into this, because a newline and a quotation mark are both
        // things a person types and neither survives `parse::launch`.
        let description = format!(
            "videotestsrc pattern=black num-buffers=1 \
             ! video/x-raw,format=RGBA,width={},height={},framerate=1/1 \
             ! textoverlay name=words ! {}",
            spec.width,
            spec.height,
            sink_chain(Delivery::Rgba).ok_or("no sink chain")?,
        );
        let pipeline = gst::parse::launch(&description)
            .map_err(|e| format!("{description}: {e}"))?
            .downcast::<gst::Pipeline>()
            .map_err(|_| "not a pipeline".to_string())?;

        let words = pipeline.by_name("words").ok_or("no textoverlay")?;
        words.set_property("text", literal(&spec.text));
        words.set_property("font-desc", spec.font_desc());
        // The size is in the font description and must stay there: `auto-resize` would scale
        // it by the frame's own height against a 640x480 reference, so the same Size would
        // mean a different picture at each Texture Size.
        words.set_property("auto-resize", false);
        // silvia draws the glyphs and nothing else. An outline and a shadow are both ink in
        // the mask, so both would end up mixed as if they were letters.
        words.set_property("draw-outline", false);
        words.set_property("draw-shadow", false);
        words.set_property("shaded-background", false);
        // White: only the coverage is read, and the colors are the patch's.
        words.set_property("color", 0xffff_ffffu32);
        words.set_property_from_str("halignment", spec.align);
        // silvia's one Align governs both where the block sits and how its lines sit against
        // each other, because a canvas `textAlign` does both.
        words.set_property_from_str("line-alignment", spec.align);
        words.set_property_from_str("valignment", spec.baseline);

        let sink = pipeline
            .by_name("sink")
            .ok_or("no appsink")?
            .downcast::<gst_app::AppSink>()
            .map_err(|_| "sink is not an appsink".to_string())?;
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .propose_allocation(propose_video_meta)
                .build(),
        );

        let playing = Self { pipeline, sink };
        playing
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| format!("{description}: {e}"))?;
        Ok(playing)
    }

    /// Wait for the one frame, or for why there is none.
    fn frame(&self) -> Result<Frame, String> {
        let deadline = Instant::now() + LIMIT;
        while Instant::now() < deadline {
            let pulled = self.sink.try_pull_sample(gst::ClockTime::from_mseconds(50));
            if let Some(sample) = pulled {
                return super::clip::frame_from(&sample, Delivery::Rgba);
            }
            if let Some(bus) = self.pipeline.bus()
                && let Some(msg) = bus.pop_filtered(&[gst::MessageType::Error])
                && let gst::MessageView::Error(e) = msg.view()
            {
                return Err(format!("text: {}", e.error()));
            }
            if self.sink.is_eos() {
                break;
            }
        }
        Err("text: nothing was drawn".to_string())
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// The families this machine can draw, as a Font menu: pango's three generic names first,
/// then every installed family by its first name, in order.
///
/// Asked of the machine — fontconfig on Linux, AppKit's font collection on macOS — once and
/// kept, leaked, for the life of the process: the menu is `'static` like every other
/// option's, and a font installed while the app runs appears on the next launch. A face's other names (`Cantarell Light`,
/// `CaskaydiaMono NFM`) are left off: the Weight row asks for the light or bold of a family,
/// and pango resolves the rest.
///
/// Empty where the machine cannot be asked, and the menu then falls back to the node's
/// declared choices.
pub fn families() -> &'static [(&'static str, &'static str)] {
    static FAMILIES: std::sync::OnceLock<Vec<(&'static str, &'static str)>> =
        std::sync::OnceLock::new();
    FAMILIES.get_or_init(|| {
        let Some(installed) = crate::platform::fonts::installed() else {
            return Vec::new();
        };
        ["Sans", "Serif", "Monospace"]
            .into_iter()
            .chain(
                installed
                    .into_iter()
                    .map(|f| &*Box::leak(f.into_boxed_str())),
            )
            .map(|f| (f, f))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The menu leads with the generic names, which draw on any machine, and lists each
    /// installed family once.
    #[test]
    fn the_font_menu_is_the_machines_families() {
        let menu = families();
        assert!(
            menu.len() > 3,
            "this machine lists no families of its own: {menu:?}"
        );
        assert_eq!(
            &menu[..3],
            &[
                ("Sans", "Sans"),
                ("Serif", "Serif"),
                ("Monospace", "Monospace")
            ]
        );
        let mut seen = std::collections::HashSet::new();
        assert!(
            menu[3..].iter().all(|(f, _)| seen.insert(*f)),
            "a family listed twice"
        );
    }

    fn spec(text: &str) -> Spec {
        Spec {
            text: text.to_string(),
            family: "Sans".to_string(),
            weight: "Bold",
            size: 64,
            align: "center",
            baseline: "center",
            width: 320,
            height: 180,
        }
    }

    /// A string is drawn as white ink on black, in a frame of the size that was asked for.
    #[test]
    fn a_string_is_drawn_as_ink_on_black() {
        let mut words = Words::render(&spec("HI"));
        let frame = drawn(&mut words);
        assert_eq!((frame.width, frame.height), (320, 180));
        let bytes = frame.bytes().expect("bytes were asked for");
        let ink = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 200)
            .count();
        assert!(ink > 100, "two capitals are more ink than {ink} pixels");
        assert!(
            ink < 320 * 180 / 2,
            "and less than half the frame: {ink} pixels"
        );
    }

    /// A family on the menu is the face that draws: a monospace family sets the words
    /// differently from a name no machine has, which pango answers with its fallback.
    #[test]
    fn a_family_on_the_menu_draws_as_itself() {
        const MONOSPACE: [&str; 3] = ["Menlo", "DejaVu Sans Mono", "Liberation Mono"];
        let Some(&(family, _)) = families().iter().find(|(f, _)| MONOSPACE.contains(f)) else {
            eprintln!("none of {MONOSPACE:?} is on this machine's menu; skipping");
            return;
        };
        let draw = |family: &str| {
            let spec = Spec {
                family: family.to_string(),
                weight: "Normal",
                ..spec("Wil Wil")
            };
            drawn(&mut Words::render(&spec))
                .bytes()
                .expect("bytes were asked for")
                .to_vec()
        };
        let listed = draw(family);
        let fallback = draw("No Such Family Anywhere");
        assert_ne!(listed, fallback, "{family} drew as the fallback does");
    }

    /// The frame a rendering produces, within ten seconds.
    fn drawn(words: &mut Words) -> Arc<Frame> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Some(landed) = words.poll() {
                return landed.expect("a picture");
            }
            assert!(std::time::Instant::now() < deadline, "nothing was drawn");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// An empty string is a black frame rather than a failure.
    #[test]
    fn an_empty_string_draws_nothing_and_fails_at_nothing() {
        let mut words = Words::render(&spec(""));
        let frame = drawn(&mut words);
        let bytes = frame.bytes().expect("bytes were asked for");
        assert!(
            bytes.as_chunks::<4>().0.iter().all(|p| p[0] < 16),
            "no ink anywhere"
        );
    }

    /// The size is in pixels of this frame, which is what keeps Size meaning a size, and the
    /// family is closed by a comma, which keeps a last word like `Roman` in its name.
    #[test]
    fn the_font_description_asks_for_pixels() {
        assert_eq!(spec("x").font_desc(), "Sans, Bold 64px");
    }

    /// The words are the author's own characters: pango's markup is escaped, so an ampersand
    /// and an angle bracket draw as themselves, and a tag draws as its letters.
    #[test]
    fn markup_in_the_words_is_drawn_as_typed() {
        let draw = |text: &str| {
            drawn(&mut Words::render(&spec(text)))
                .bytes()
                .expect("bytes were asked for")
                .to_vec()
        };
        let ink = |bytes: &[u8]| {
            let lit = bytes.as_chunks::<4>().0.iter().filter(|p| p[0] > 200);
            lit.count()
        };
        let (and, less) = (draw("A & B"), draw("A < B"));
        assert!(ink(&and) > 100, "A & B drew {} pixels", ink(&and));
        assert!(ink(&less) > 100, "A < B drew {} pixels", ink(&less));
        assert_ne!(and, less);
        assert_ne!(draw("<b>A</b>"), draw("A"), "a tag is letters");
        assert_ne!(draw("&amp;"), draw("&"), "and so is an entity");
        assert_eq!(draw("A\0B"), draw("AB"), "a nul ends nothing");
        assert!(
            ink(&draw("A\u{1}")) > 100,
            "and a control character fails nothing"
        );
    }
}
