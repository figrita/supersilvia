// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Main Input panel: silvia's left panel, over one video source and one audio source.
//!
//! The shape is silvia's — a Video Source section, an Audio Source section, and an analyzer
//! under them, each a section that folds — and the departures from it are deliberate.
//!
//! **No demo video.** It was a file bundled with a web page that had nothing else to show.
//!
//! **The analyzer is the scope this app already has**, not silvia's grid of nine numbers. Gain,
//! Expand and Smooth were three knobs per band behind the measurement, and shaping a band is
//! the graph's job here — `slew` smooths and an exciter expands, where they can be seen and
//! patched. What is left is the thing silvia's grid could not do: the spectrum, a handle per
//! band saying where it listens and how narrowly, and the threshold that fires its event
//! sitting on the meter it is compared against.
//!
//! **The project's media is under them** ([`media`]), to be carried from, under a header of its
//! own: it is the project's, and no part of the Main Input.
//!
//! Like every surface in `ui/`, it draws and returns: a [`MainInputAction`] per gesture, and a
//! slot for the picture, which `App` fills with a paint callback because `ui/` has no GPU.

mod media;

pub use media::{Carried, Narrowed};

use crate::audio::{BANDS, Scope, bands, device};
use crate::maininput::{AudioSource, MainInput, VideoSource};
use crate::preferences::MainInputFolds;
use crate::ui::Thumbnail;
use crate::ui::number;
use crate::ui::panel::{self, ROW_GAP, SECTION_GAP, Scrubbed};
use crate::ui::scope;
use crate::ui::sources;
use crate::ui::surface::RaisedButton as _;
use crate::ui::surface::RaisedSelect as _;
use crate::ui::theme::{self, Theme};
use eframe::egui::{ComboBox, FontId, Rect, Sense, Ui, vec2};

/// What the panel asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum MainInputAction {
    SetVideo(VideoSource),
    SetAudio(AudioSource),
    SetGain(f32),
    SetMonitor(f32),
    /// A band's center frequency and Q, from one drag on the scope.
    SetBand {
        band: usize,
        freq: f32,
        q: f32,
    },
    /// A band's threshold, from a drag on its meter.
    SetLevel {
        band: usize,
        level: f32,
    },
    /// Open a file dialog for a clip or a picture, or for a sound.
    PickFile {
        audio: bool,
    },
    /// Put the project's own media up, for the picture or for the sound — the same picker a
    /// `video` node's file button opens, with the dialog as its last entry.
    OpenPicker {
        audio: bool,
    },
    ClosePicker,
    /// Put the desktop's picker up again, forgetting whatever it last resumed.
    ChooseScreenAgain,
    /// Ask the machine what audio sources it has, again.
    RefreshDevices,
    /// Fold or unfold the sections.
    SetFolds(MainInputFolds),
    /// Copy a file into the project's media.
    ImportMedia,
    /// Show this file on the project tab.
    OpenMedia(String),
    /// Put these on the timeline in front, at its playhead, one after another.
    AddToTimeline(Vec<crate::timeline::Source>),
    /// Show the workspace this patch is on.
    GoToPatch(crate::graph::NodeId),
}

/// The timeline in front, and the patches that can go on it.
pub struct Onto<'a> {
    pub name: &'a str,
    pub patches: Vec<Patch<'a>>,
}

/// A patch as it is offered to a timeline: an Output, a Sound Out or a Sound File, under the name a
/// clip of it has.
pub struct Patch<'a> {
    pub source: crate::timeline::Source,
    pub node: crate::graph::NodeId,
    pub name: String,
    /// Its node's, where it is heard and has no picture.
    pub icon: Option<&'static str>,
    /// Its picture as the workspace was last saved with.
    pub picture: Option<&'a eframe::egui::TextureHandle>,
}

/// The read-only slice of the world the panel draws from.
// Each bool is one independent fact; see `MenuState`.
#[allow(clippy::struct_excessive_bools)]
pub struct MainInputView<'a> {
    /// What is chosen. The project's.
    pub input: &'a MainInput,
    /// What is actually happening, one line under each source.
    pub video_status: &'a str,
    pub audio_status: &'a str,
    pub error: Option<&'a str>,
    /// Every audio source the machine offers, for the list.
    pub devices: &'a [device::Listed],
    /// Every capture device, as `(path, name)`. Handed in already gathered: **this panel must
    /// never enumerate devices while drawing**, which is once a frame.
    pub cameras: &'a [(String, String)],
    /// Every Syphon or Spout server on the machine by its label, as the directory's listing
    /// last read them.
    pub syphon: Vec<String>,
    /// Whether this machine has Syphon or Spout. Where it has neither, the list does not offer
    /// it, and a project that chose it on a Mac or on Windows reads as [`SYPHON_ELSEWHERE`]
    /// with nothing under it.
    pub syphon_here: bool,
    /// Every NDI source on the network by its name, as the provider last listed them — listed
    /// only while an NDI source is chosen.
    pub ndi: Vec<String>,
    /// Why NDI cannot be used here, where the runtime is missing.
    pub ndi_missing: Option<&'static str>,
    /// The analysis, tuning and thresholds as one picture. `None` with nothing to hear, and
    /// the analyzer section then says so rather than drawing a flat line.
    pub scope: Option<Scope>,
    /// True while the Main Input has a picture to show.
    pub has_picture: bool,
    pub folds: MainInputFolds,
    /// Whether the project's media is listed under the sources.
    pub lists_media: bool,
    /// The timeline in front, where one is.
    pub onto: Option<Onto<'a>>,
    /// Every file in `assets/`, for the picker; the panel filters them to what each source plays.
    pub assets: &'a [crate::project::AssetInfo],
    /// Each asset's poster, by reference, as `App` has decoded them so far.
    pub posters: &'a std::collections::HashMap<String, Option<eframe::egui::TextureHandle>>,
    /// How long, how large and how fast each asset is, by reference, where that is known.
    pub shapes: &'a crate::video::look::Shapes,
    /// Which picker is up: `Some(false)` the clip's, `Some(true)` the sound's. `App`'s, so
    /// the panel stays a draw-and-return.
    pub picker: Option<bool>,
}

/// What one frame of the panel produced.
#[derive(Default)]
pub struct MainInputOutput {
    pub actions: Vec<MainInputAction>,
    /// Where the picture goes. `App` fills it, exactly as it fills a deck's.
    pub preview: Option<Thumbnail>,
    /// The sources' part of the panel, where a file carried onto it is played.
    pub sources: Option<Rect>,
    /// Where each patch's picture now goes, and what of it is in sight.
    pub patches: Vec<(Thumbnail, Rect)>,
}

/// The analyzer's height. The same proportion a node's scope region gives it: a third spectrum
/// above, the three meters below.
const SCOPE_HEIGHT: f32 = 120.0;

/// What the panel is called, in its header and up its spine.
pub const TITLE: &str = "Main Input";

/// What the select reads on a machine with neither Syphon nor Spout, for a project that chose
/// one on a Mac or on Windows.
const SYPHON_ELSEWHERE: &str = "Syphon or Spout (macOS and Windows only)";

/// The video sources, in the order the panel lists them.
const VIDEO_CHOICES: [(&str, &str); 6] = [
    ("none", "None"),
    ("camera", "Camera"),
    ("screen", "Screen or window"),
    ("syphon", crate::platform::syphon::NAME),
    ("ndi", "NDI®"),
    ("file", "File"),
];

/// Draw what is under the panel's header. `narrowed` is what the media is narrowed to.
pub fn show(
    ui: &mut Ui,
    view: &MainInputView<'_>,
    narrowed: &mut Narrowed,
    theme: &Theme,
    lock_cursor: bool,
) -> MainInputOutput {
    let mut out = MainInputOutput::default();
    let top = ui.min_rect().min.y;
    let mut folds = view.folds;

    // A source's status line is there only while a source is: with none, the picture box and
    // the analyzer say so themselves, and a line under them saying it again is noise.
    if panel::fold(ui, "Video", &mut folds.video, theme) {
        video_source(ui, view, theme, &mut out);
        if view.input.video != VideoSource::None {
            status_line(ui, view.video_status, theme);
        }
        ui.add_space(ROW_GAP);
        picture(ui, view, theme, &mut out);
        ui.add_space(SECTION_GAP);
    }

    if panel::fold(ui, "Audio", &mut folds.audio, theme) {
        audio_source(ui, view, theme, &mut out);
        if view.input.audio != AudioSource::None {
            status_line(ui, view.audio_status, theme);
        }
        ui.add_space(ROW_GAP);
        row(
            ui,
            "Gain",
            view.input.gain,
            GAIN,
            theme,
            lock_cursor,
            &mut |v| MainInputAction::SetGain(v),
            &mut out.actions,
        );
        row(
            ui,
            "Monitor",
            view.input.monitor,
            MONITOR,
            theme,
            lock_cursor,
            &mut MainInputAction::SetMonitor,
            &mut out.actions,
        );
        ui.add_space(SECTION_GAP);
    }

    if panel::fold(ui, "Analyzer", &mut folds.analyzer, theme) {
        analyzer(ui, view, theme, &mut out);
        ui.add_space(SECTION_GAP);
    }

    if let Some(error) = view.error {
        crate::ui::icon::failure(ui, error, eframe::egui::TextWrapMode::Wrap, theme);
        ui.add_space(SECTION_GAP);
    }
    let seen = ui.clip_rect();
    out.sources = Some(ui.min_rect().intersect(seen));

    // The project tab lists the same files, so there it is not said twice.
    if view.lists_media && panel::part(ui, "Media", &mut folds.media, theme) {
        media::show(ui, view, top, narrowed, theme, &mut out);
    }
    if folds != view.folds {
        out.actions.push(MainInputAction::SetFolds(folds));
    }
    out
}

/// Gain's range. silvia's own: one is unity and three is as far as its panel went.
const GAIN: crate::graph::ControlRange = crate::graph::ControlRange {
    min: 0.0,
    max: 3.0,
    step: 0.01,
};

/// The monitor's, which is every monitor's here: zero is off.
const MONITOR: crate::graph::ControlRange = crate::graph::ControlRange {
    min: 0.0,
    max: 1.0,
    step: 0.01,
};

/// Which of the four kinds a source is, for the select.
fn video_key(source: &VideoSource) -> &'static str {
    match source {
        VideoSource::None => "none",
        VideoSource::Camera { .. } => "camera",
        VideoSource::Screen => "screen",
        VideoSource::Syphon { .. } => "syphon",
        VideoSource::Ndi { .. } => "ndi",
        VideoSource::File { .. } => "file",
    }
}

/// What choosing one of [`VIDEO_CHOICES`] does, from the select or from the empty screen.
fn choose_video(view: &MainInputView<'_>, key: &str) -> MainInputAction {
    MainInputAction::SetVideo(match key {
        "none" => VideoSource::None,
        "camera" => VideoSource::Camera {
            device: String::new(),
        },
        // Choosing it *is* asking: the desktop's picker comes up, and the reconcile that
        // opens it is the same one any other source goes through.
        "screen" => VideoSource::Screen,
        // The first server listed, where there is one: a menu of one is a choice made.
        "syphon" => VideoSource::Syphon {
            server: view.syphon.first().cloned().unwrap_or_default(),
            flip: false,
            transparent: false,
        },
        // Nothing chosen yet: the network is listed from now on, and the menu fills.
        "ndi" => VideoSource::Ndi {
            source: String::new(),
            transparent: false,
        },
        // A file source with no file is nothing to show, so the picker opens with it — or the
        // dialog, where the project has none to offer yet.
        _ => return open_file(view, false),
    })
}

fn video_source(ui: &mut Ui, view: &MainInputView<'_>, theme: &Theme, out: &mut MainInputOutput) {
    let current = video_key(&view.input.video);
    let mut chosen = current;
    // None chosen again is a choice too: it lets go of a camera the project was saved with.
    let mut none = false;
    let offered = |key: &str| view.syphon_here || key != "syphon";
    let select = panel::row(ui, "Source", theme, |ui| {
        ComboBox::from_id_salt("main-input-video")
            .truncate()
            .selected_text(if offered(current) {
                VIDEO_CHOICES
                    .iter()
                    .find(|(key, _)| *key == current)
                    .map_or("None", |(_, label)| *label)
            } else {
                SYPHON_ELSEWHERE
            })
            .width(ui.available_width())
            .show_raised(ui, |ui| {
                for (key, label) in VIDEO_CHOICES.into_iter().filter(|(key, _)| offered(key)) {
                    let entry = ui.selectable_value(&mut chosen, key, label);
                    none |= key == "none" && entry.clicked();
                }
            })
            .response
    });
    crate::ui::pointing(&select);
    let select = select.rect;
    // Where the picker hangs: under the file's own button where there is one, else under
    // the select that asked for a file.
    let mut anchor = select;
    if none || chosen != current {
        out.actions.push(choose_video(view, chosen));
    }

    // A camera has devices to choose between, and a file can be swapped for another.
    match &view.input.video {
        VideoSource::Camera { device } => {
            let label = match device.as_str() {
                "" => "First one found".to_string(),
                "test" => "Test pattern".to_string(),
                id if crate::platform::video::NAMED_CAMERAS => view
                    .cameras
                    .iter()
                    .find(|(listed, _)| listed == id)
                    .map_or_else(|| id.to_string(), |(_, name)| name.clone()),
                path => path.to_string(),
            };
            let mut pick = device.clone();
            panel::row(ui, "Device", theme, |ui| {
                ComboBox::from_id_salt("main-input-camera-device")
                    .truncate()
                    .selected_text(label)
                    .width(ui.available_width())
                    .show_raised(ui, |ui| {
                        ui.selectable_value(&mut pick, String::new(), "First one found");
                        for (id, name) in view.cameras {
                            let label = crate::video::camera_label(id, name);
                            ui.selectable_value(&mut pick, id.clone(), label);
                        }
                        ui.separator();
                        ui.selectable_value(&mut pick, "test".to_string(), "Test pattern")
                            .on_hover_text(
                                "GStreamer's color bars. Always there, so a black picture means \
                             the patch rather than the hardware.",
                            );
                        if ui
                            .selectable_label(false, "Look for devices again")
                            .clicked()
                        {
                            out.actions.push(MainInputAction::RefreshDevices);
                        }
                    })
                    .response
                    .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
            });
            if pick != *device {
                out.actions
                    .push(MainInputAction::SetVideo(VideoSource::Camera {
                        device: pick,
                    }));
            }
        }
        VideoSource::File { asset } => {
            let button = file_button(ui, asset, theme);
            if button.clicked() {
                out.actions.push(open_file(view, false));
            }
            anchor = button.rect;
        }
        VideoSource::Screen => {
            let again = panel::row(ui, "", theme, |ui| {
                ui.raised_button("Choose another screen…")
                    .on_hover_text("Ask the desktop again. The picker it shows is its own.")
            });
            if again.clicked() {
                out.actions.push(MainInputAction::ChooseScreenAgain);
            }
        }
        VideoSource::Syphon {
            server,
            flip,
            transparent,
        } if view.syphon_here => syphon_source(ui, view, server, (*flip, *transparent), theme, out),
        VideoSource::Ndi {
            source,
            transparent,
        } => ndi_source(ui, view, source, *transparent, theme, out),
        // A Syphon or Spout source where there is neither: the select says so, and nothing is
        // under it.
        VideoSource::Syphon { .. } | VideoSource::None => {}
    }
    let current_file = match &view.input.video {
        VideoSource::File { asset } => asset.as_str(),
        _ => "",
    };
    picker(
        ui,
        view,
        false,
        current_file,
        anchor,
        theme,
        &mut out.actions,
    );
}

/// A Syphon or Spout source's server, by the label the directory lists it under, and its two looks.
/// A server that is not running stays chosen, and is taken up when it starts.
fn syphon_source(
    ui: &mut Ui,
    view: &MainInputView<'_>,
    server: &str,
    (flip, transparent): (bool, bool),
    theme: &Theme,
    out: &mut MainInputOutput,
) {
    let mut pick = server.to_string();
    panel::row(ui, "Server", theme, |ui| {
        ComboBox::from_id_salt("main-input-syphon-server")
            .truncate()
            .selected_text(if server.is_empty() {
                "No server chosen"
            } else {
                server
            })
            .width(ui.available_width())
            .show_raised(ui, |ui| {
                for label in &view.syphon {
                    ui.selectable_value(&mut pick, label.clone(), label.as_str());
                }
                if view.syphon.is_empty() {
                    ui.label(format!(
                        "No {} server is running",
                        crate::platform::syphon::NAME
                    ));
                }
            })
            .response
            .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
    });
    let (mut flipped, mut see_through) = (flip, transparent);
    panel::row(ui, "", theme, |ui| {
        ui.checkbox(&mut flipped, "Flip")
            .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
            .on_hover_text(if crate::platform::syphon::BOTTOM_FIRST {
                "Top row first, for a server that publishes the other way up."
            } else {
                "Bottom row first, for a server that publishes the other way up."
            });
        ui.checkbox(&mut see_through, "Transparent")
            .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
            .on_hover_text("The server's own alpha, rather than opaque.");
    });
    if (pick.as_str(), flipped, see_through) != (server, flip, transparent) {
        out.actions
            .push(MainInputAction::SetVideo(VideoSource::Syphon {
                server: pick,
                flip: flipped,
                transparent: see_through,
            }));
    }
}

/// An NDI source, by the name the network lists it under, and whether its alpha is kept. A
/// source that is not on the network stays chosen, and is taken up when it appears. Where the
/// runtime is missing, the panel says so under the menu.
fn ndi_source(
    ui: &mut Ui,
    view: &MainInputView<'_>,
    source: &str,
    transparent: bool,
    theme: &Theme,
    out: &mut MainInputOutput,
) {
    let mut pick = source.to_string();
    panel::row(ui, "Stream", theme, |ui| {
        ComboBox::from_id_salt("main-input-ndi-source")
            .truncate()
            .selected_text(if source.is_empty() {
                "No source chosen"
            } else {
                source
            })
            .width(ui.available_width())
            .show_raised(ui, |ui| {
                for name in &view.ndi {
                    ui.selectable_value(&mut pick, name.clone(), name.as_str());
                }
                if view.ndi.is_empty() {
                    ui.label(
                        view.ndi_missing
                            .unwrap_or("No NDI® source is on the network"),
                    );
                }
            })
            .response
            .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
    });
    if let Some(why) = view.ndi_missing {
        ui.label(why);
    }
    let mut see_through = transparent;
    panel::row(ui, "", theme, |ui| {
        ui.checkbox(&mut see_through, "Transparent")
            .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
            .on_hover_text("The source's own alpha, rather than opaque.");
    });
    if (pick.as_str(), see_through) != (source, transparent) {
        out.actions
            .push(MainInputAction::SetVideo(VideoSource::Ndi {
                source: pick,
                transparent: see_through,
            }));
    }
}

/// A source's file, by name, as the button that swaps it for another.
fn file_button(ui: &mut Ui, asset: &str, theme: &Theme) -> eframe::egui::Response {
    panel::row(ui, "File", theme, |ui| {
        let button = eframe::egui::Button::new(short(asset))
            .truncate()
            .min_size(vec2(ui.available_width(), 0.0));
        ui.raised_enabled(true, button).on_hover_text(asset)
    })
}

/// A reference's last part, which is what a button has room for.
fn short(reference: &str) -> String {
    reference
        .rsplit('/')
        .next()
        .unwrap_or(reference)
        .to_string()
}

/// The picture, 16:9 across the panel: the same box a deck gets. Not a node's output: the
/// Main Input's own frame, uploaded under a port of its own so the ordinary blit path draws
/// it. See `maininput::PREVIEW`.
fn picture(ui: &mut Ui, view: &MainInputView<'_>, theme: &Theme, out: &mut MainInputOutput) {
    // With no source the screen offers them. Asked of the choice and not of the frame: the
    // synth holds a black one while there is no source.
    if view.input.video == VideoSource::None {
        let (rect, _) = panel::screen(ui, theme);
        no_video(ui, view, rect, theme, out);
        return;
    }
    // A source with no frame yet is a black box with the status line under it saying why.
    let preview = crate::maininput::PREVIEW;
    let shown = (preview.node, Some(preview.key));
    out.preview = panel::picture(ui, view.has_picture.then_some(shown), None, theme);
}

/// The screen with no video source: every source there is, a click from running, and the test
/// pattern, which needs no hardware at all.
fn no_video(
    ui: &Ui,
    view: &MainInputView<'_>,
    rect: eframe::egui::Rect,
    theme: &Theme,
    out: &mut MainInputOutput,
) {
    use sources::{Glyph, Tile};
    let choices: Vec<(&str, Tile<'_>)> = [
        ("camera", Glyph::Camera, "Camera", "The first camera found"),
        (
            "screen",
            Glyph::Screen,
            "Screen",
            "A screen or a window, picked on your desktop",
        ),
        (
            "file",
            Glyph::Clip,
            "File",
            "A clip, a picture or a GIF, looping",
        ),
        (
            "syphon",
            Glyph::App,
            crate::platform::syphon::NAME,
            "A picture from another app",
        ),
        (
            "ndi",
            Glyph::Network,
            "NDI®",
            "A picture from another machine on the network",
        ),
        (
            "test",
            Glyph::Bars,
            "Test pattern",
            "Color bars, with nothing plugged in",
        ),
    ]
    .into_iter()
    .filter(|(key, ..)| view.syphon_here || *key != "syphon")
    .map(|(key, glyph, label, says)| (key, Tile { glyph, label, says }))
    .collect();
    let tiles: Vec<Tile<'_>> = choices.iter().map(|(_, tile)| *tile).collect();
    if let Some(i) = sources::tiles(ui, rect, &tiles, "No video source", theme) {
        out.actions.push(match choices[i].0 {
            "test" => MainInputAction::SetVideo(VideoSource::Camera {
                device: "test".to_string(),
            }),
            key => choose_video(view, key),
        });
    }
}

/// The analyzer with nothing to hear: the sounds there are to choose from. The video's own is
/// among them only while there is a video.
fn no_audio(
    ui: &Ui,
    view: &MainInputView<'_>,
    rect: eframe::egui::Rect,
    theme: &Theme,
    out: &mut MainInputOutput,
) {
    use sources::{Glyph, Tile};
    let mut choices = vec![
        (
            Some(AudioSource::system()),
            Tile {
                glyph: Glyph::Speaker,
                label: "System",
                says: "What you hear: any app playing on this computer",
            },
        ),
        (
            Some(AudioSource::Live {
                device: crate::audio::Device::Default,
            }),
            Tile {
                glyph: Glyph::Microphone,
                label: "Microphone",
                says: "The microphone or line in",
            },
        ),
    ];
    if view.input.video != VideoSource::None {
        choices.push((
            Some(AudioSource::Video),
            Tile {
                glyph: Glyph::Soundtrack,
                label: "Video",
                says: "The video source's own sound",
            },
        ));
    }
    choices.push((
        None,
        Tile {
            glyph: Glyph::Note,
            label: "Sound file",
            says: "A sound, looping",
        },
    ));
    let tiles: Vec<Tile<'_>> = choices.iter().map(|(_, tile)| *tile).collect();
    if let Some(i) = sources::tiles(ui, rect, &tiles, "No audio source", theme) {
        out.actions.push(match choices.swap_remove(i).0 {
            Some(source) => MainInputAction::SetAudio(source),
            None => open_file(view, true),
        });
    }
}

/// What a source is doing, under its controls. One line whatever it says, so nothing under it
/// moves.
fn status_line(ui: &mut Ui, text: &str, theme: &Theme) {
    panel::row(ui, "", theme, |ui| {
        let words = eframe::egui::RichText::new(text).color(theme.text_muted());
        ui.add(eframe::egui::Label::new(words).truncate());
    });
}

fn audio_source(ui: &mut Ui, view: &MainInputView<'_>, theme: &Theme, out: &mut MainInputOutput) {
    let current = view.input.audio.clone();
    let mut chosen = current.clone();
    // As for the picture.
    let mut none = false;
    let select = panel::row(ui, "Source", theme, |ui| {
        ComboBox::from_id_salt("main-input-audio")
            .truncate()
            .selected_text(audio_label(&current, view.devices))
            .width(ui.available_width())
            .show_raised(ui, |ui| {
                none = (ui.selectable_value(&mut chosen, AudioSource::None, "None")).clicked();
                // The loopback first, above the devices: it is the one a person comes looking
                // for, and it is a standing instruction rather than a device — it follows the
                // default output rather than pinning whichever one is default right now.
                ui.selectable_value(&mut chosen, AudioSource::system(), device::SYSTEM_SAYS);
                ui.selectable_value(
                    &mut chosen,
                    AudioSource::Live {
                        device: crate::audio::Device::Default,
                    },
                    device::DEFAULT_SAYS,
                );
                ui.selectable_value(&mut chosen, AudioSource::Video, "Video source");
                ui.selectable_value(&mut chosen, AudioSource::Timeline, "Timeline");
                // A rule only between two groups that both have something in them: with no device
                // found, the kinds of source run straight on into the two actions.
                let named = view.devices.iter().filter(|d| !d.device.is_system());
                if named.clone().next().is_some() {
                    ui.separator();
                }
                // The default monitor is already above, under a better name.
                for listed in named {
                    let value = AudioSource::Live {
                        device: listed.device.clone(),
                    };
                    let row = if listed.monitor {
                        crate::ui::icon::selectable_value(
                            ui,
                            &mut chosen,
                            value,
                            crate::ui::icon::Icon::Loopback,
                            &listed.label,
                        )
                    } else {
                        ui.selectable_value(&mut chosen, value, listed.label.as_str())
                    };
                    row.on_hover_text(if listed.monitor {
                        "What this output is playing"
                    } else {
                        "A capture device"
                    });
                }
                ui.separator();
                // Actions, in the same rows as the choices above them: a filled button in a list
                // of rows reads as something else.
                if ui.selectable_label(false, "Sound file…").clicked() {
                    out.actions.push(open_file(view, true));
                }
                if ui
                    .selectable_label(false, "Look for devices again")
                    .clicked()
                {
                    out.actions.push(MainInputAction::RefreshDevices);
                }
            })
            .response
    });
    crate::ui::pointing(&select);
    let select = select.rect;
    if none || chosen != current {
        out.actions.push(MainInputAction::SetAudio(chosen));
    }
    let mut anchor = select;
    let mut current_file = "";
    if let AudioSource::File { asset } = &view.input.audio {
        let button = file_button(ui, asset, theme);
        if button.clicked() {
            out.actions.push(open_file(view, true));
        }
        anchor = button.rect;
        current_file = asset;
    }
    picker(
        ui,
        view,
        true,
        current_file,
        anchor,
        theme,
        &mut out.actions,
    );
}

/// What the project offers for one of the two files: its clips and pictures, or its sounds.
fn offered<'a>(
    view: &MainInputView<'a>,
    audio: bool,
) -> impl Iterator<Item = &'a crate::project::AssetInfo> {
    let accepts = if audio {
        crate::nodes::Accepts::AUDIO
    } else {
        crate::nodes::Accepts::CLIP_OR_IMAGE
    };
    view.assets.iter().filter(move |a| accepts.matches(&a.name))
}

/// The gesture behind a file button: the picker where the project has something of this
/// kind to offer, and straight to the dialog where it does not — a picker with nothing in
/// it is not a choice.
fn open_file(view: &MainInputView<'_>, audio: bool) -> MainInputAction {
    if offered(view, audio).next().is_some() {
        MainInputAction::OpenPicker { audio }
    } else {
        MainInputAction::PickFile { audio }
    }
}

/// The picker under a file button, while it is up: the project's media of this kind as
/// cards, and the dialog as the last entry. The same popup a `video` node's button opens.
fn picker(
    ui: &mut Ui,
    view: &MainInputView<'_>,
    audio: bool,
    current: &str,
    under: eframe::egui::Rect,
    theme: &Theme,
    actions: &mut Vec<MainInputAction>,
) {
    use crate::ui::node_widget::{AssetChoice, Pick, asset_popup};
    if view.picker != Some(audio) {
        return;
    }
    let choices: Vec<AssetChoice<'_>> = offered(view, audio)
        .map(|info| AssetChoice {
            picture: view.posters.get(&info.reference).and_then(Option::as_ref),
            info,
        })
        .collect();
    let picked = asset_popup(
        ui,
        under.left_bottom(),
        ui.available_width().max(under.width()),
        current,
        &choices,
        theme,
    );
    match picked.chosen {
        Some(Pick::Asset(asset)) => {
            actions.push(if audio {
                MainInputAction::SetAudio(AudioSource::File { asset })
            } else {
                MainInputAction::SetVideo(VideoSource::File { asset })
            });
            actions.push(MainInputAction::ClosePicker);
        }
        Some(Pick::File) => {
            actions.push(MainInputAction::PickFile { audio });
            actions.push(MainInputAction::ClosePicker);
        }
        None if picked.dismissed => actions.push(MainInputAction::ClosePicker),
        None => {}
    }
}

/// What the audio select shows for what is chosen.
fn audio_label(source: &AudioSource, devices: &[device::Listed]) -> String {
    match source {
        AudioSource::None => "None".to_string(),
        AudioSource::Video => "Video source".to_string(),
        AudioSource::Timeline => "Timeline".to_string(),
        AudioSource::File { .. } => "Sound file".to_string(),
        AudioSource::Live { device } if device.is_system() => device::SYSTEM_SAYS.to_string(),
        AudioSource::Live {
            device: crate::audio::Device::Default,
        } => device::DEFAULT_SAYS.to_string(),
        AudioSource::Live { device } => devices.iter().find(|d| &d.device == device).map_or_else(
            || "A device that is no longer here".to_string(),
            |d| d.label.clone(),
        ),
    }
}

/// One labeled number across the panel, its label in the panel's label column.
#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut Ui,
    label: &str,
    value: f32,
    range: crate::graph::ControlRange,
    theme: &Theme,
    lock_cursor: bool,
    make: &mut dyn FnMut(f32) -> MainInputAction,
    actions: &mut Vec<MainInputAction>,
) {
    panel::row(ui, label, theme, |ui| {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, number::HEIGHT), Sense::hover());
        let default = if range.max > 1.0 { 1.0 } else { 0.0 };
        // `Learn` is nothing here: a binding's target is a node's port or the fade, and the
        // Main Input's controls are neither — see docs/media.md.
        if let Some(Scrubbed::Set(v)) = panel::number(
            ui,
            rect,
            label,
            value,
            default,
            range,
            theme,
            lock_cursor,
            false,
        ) {
            actions.push(make(v));
        }
    });
}

/// The spectrum, the band handles and the three meters — the node's scope, in the panel,
/// because here the tuning belongs to the input rather than to any one reader.
fn analyzer(ui: &mut Ui, view: &MainInputView<'_>, theme: &Theme, out: &mut MainInputOutput) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, SCOPE_HEIGHT), Sense::hover());
    ui.painter()
        .rect_filled(rect, theme::RADIUS_SM, theme.bg_sunken());
    let Some(scope) = &view.scope else {
        // A source still opening has no scope yet, and its status line says so.
        if view.input.audio == AudioSource::None {
            no_audio(ui, view, rect, theme, out);
        }
        return;
    };
    let inner = rect.shrink(2.0);
    for edit in scope::show(ui, inner, scope::Owner::MAIN_INPUT, scope, theme, 1.0) {
        // The scope speaks in the control keys every audio node uses. Here they are not
        // controls on anything, so they are read back into the band they name.
        let mut freq = None;
        let mut q = None;
        for (key, value) in edit {
            for band in 0..BANDS {
                if key == crate::nodes::audio_ports::FREQS[band] {
                    freq = Some((band, value));
                } else if key == crate::nodes::audio_ports::QS[band] {
                    q = Some(value);
                } else if key == crate::nodes::audio_ports::LEVELS[band] {
                    out.actions
                        .push(MainInputAction::SetLevel { band, level: value });
                }
            }
        }
        if let Some((band, freq)) = freq {
            out.actions.push(MainInputAction::SetBand {
                band,
                freq,
                q: q.unwrap_or(view.input.bands[band].q),
            });
        }
    }
    // What each band is listening to, a third of the width each: the numbers the two-axis handle sets,
    // said once rather than given six rows of their own.
    let (line, _) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
    let third = width / BANDS as f32;
    for (band, (name, tuned)) in bands::NAMES.iter().zip(&view.input.bands).enumerate() {
        ui.painter().text(
            line.left_center() + vec2(third * (band as f32 + 0.5), 0.0),
            eframe::egui::Align2::CENTER_CENTER,
            format!("{name} {:.0} Hz", tuned.freq),
            FontId::proportional(theme::FONT_BASE),
            theme.band(band),
        );
    }
}
