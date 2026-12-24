// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Main Mixer panel: silvia's right panel over the two decks and the fade.
//!
//! The mix first and largest, since it is what the audience sees; A and B side by side under it,
//! each a live picture of the Output on it with the name of the workspace it lives on beside its
//! letter, or *No Output assigned* inside the box; the balance as a crossfader, which answers to
//! everything an `s-number` answers to; the **Master**, how bright the mix goes out; **Blackout** and
//! **Freeze**, the two presses a show is caught with; the crossfade method; and the mix's
//! resolution, *Project to background*, and the mix's own pop-out marks. All of it fits a window
//! 720 points tall at the panel's own width.
//! What it draws over is [`crate::mixer::Mixer`], the rig's, and like every
//! surface in `ui/` it draws and returns what was asked for — a [`MixerAction`] per gesture,
//! and a slot per picture for `App` to fill with a paint callback, since `ui/` has no GPU.
//!
//! **Every control here is a real `Response` with a name**, so a test and the agent-driven
//! layer find the balance as `A / B balance` and the method by the name it shows.

use crate::graph::{NodeId, WorkspaceId};
use crate::mixer::{BALANCE, MASTER, Method, Resolution};
use crate::ui::Thumbnail;
use crate::ui::number::{self, Fader, NumberSpec};
use crate::ui::panel::{self, ROW_GAP, SECTION_GAP, Scrubbed, heading};
use crate::ui::surface::RaisedSelect as _;
use crate::ui::theme::{self, Theme};
use eframe::egui::{ComboBox, FontId, Key, Modifiers, Rect, Sense, Ui, vec2};

/// A picture mark's painter: what `node_widget` draws a mark on a picture with.
type Mark = fn(&eframe::egui::Painter, Rect, eframe::egui::Color32);

/// What the panel asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum MixerAction {
    SetBalance(f32),
    SetMaster(f32),
    /// `Alt` + click on the fade, the Master, Blackout or Freeze: bind it to the next MIDI message, as
    /// any control.
    LearnMidi(crate::midi::Target),
    /// Blackout's press: the mix black wherever it is shown, or back.
    SetBlackout(bool),
    /// Freeze's press: the mix's last frame wherever it is shown, or back.
    SetFreeze(bool),
    SetMethod(Method),
    SetResolution(Resolution),
    /// One of the mix's two picture marks: a window of its own, or that window fullscreen.
    /// The projector was this, with a button of its own and a window of its own kind; the
    /// mix is a picture like any other and wears the pair every picture wears.
    PopOut(crate::ui::PopOutRequest),
    /// Paint the mix behind the canvas, or stop.
    SetBackground(bool),
    /// Publish the mix over Syphon or Spout, or stop.
    Syphon(bool),
    /// Send the mix over NDI, or stop.
    Ndi(bool),
    /// The channel's workspace name was clicked: show that workspace, centerd on the deck.
    GoTo {
        workspace: WorkspaceId,
        node: NodeId,
    },
}

/// One deck as the panel draws it.
pub struct ChannelView<'a> {
    pub node: NodeId,
    /// The first workspace the Output is shown on, and its name. `None` for an Output on
    /// no workspace at all, which a project file can describe and the graph cannot draw.
    pub workspace: Option<(WorkspaceId, &'a str)>,
}

/// The fade or the Master as the panel draws it.
#[derive(Debug, Clone, Default)]
pub struct FaderView {
    pub value: f32,
    /// What drives it, as the trigger's label, where a knob has been bound to it.
    pub bound: Option<String>,
    /// Waiting for a MIDI message: it wears the learning ring.
    pub learning: bool,
    /// Where the fader bound to it is, while soft takeover holds it out of pick-up.
    pub ghost: Option<f32>,
}

/// One of the mixer's two presses as the panel draws it.
#[derive(Debug, Clone, Default)]
pub struct SwitchView {
    /// Held: lit, until it is pressed again.
    pub on: bool,
    /// What drives it, as the trigger's label, where a note has been bound to it.
    pub bound: Option<String>,
    /// Waiting for a MIDI message: it wears the learning ring.
    pub learning: bool,
}

/// The read-only slice of the mixer the panel draws from.
pub struct MixerView<'a> {
    pub a: Option<ChannelView<'a>>,
    pub b: Option<ChannelView<'a>>,
    pub balance: FaderView,
    pub master: FaderView,
    pub blackout: SwitchView,
    pub freeze: SwitchView,
    pub method: Method,
    pub resolution: Resolution,
    /// The smallest connected display's physical size, which *Match display* names, where
    /// one has been reported.
    pub display: Option<(u32, u32)>,
    /// Whether the mix has a window of its own, and whether that window is fullscreen.
    pub popped: Option<bool>,
    /// Why there are no picture windows in this session — no Wayland, no GPU, a
    /// thread that died. `None` where there can be. The marks say it rather than failing
    /// silently when they are pressed.
    pub no_windows: Option<&'a str>,
    /// Whether the mix is painted behind the canvas.
    pub background: bool,
    /// Whether the mix is published over Syphon or Spout; `None` on a machine with neither,
    /// where the mark is not drawn.
    pub syphon: Option<bool>,
    /// Whether the mix is sent over NDI, or why NDI cannot be used here: the runtime is missing.
    pub ndi: Result<bool, &'a str>,
}

/// What one frame of the panel produced.
#[derive(Default)]
pub struct MixerOutput {
    pub actions: Vec<MixerAction>,
    /// Where each deck's picture goes. `App` fills the slot with a paint callback blitting
    /// that Output's published frame, exactly as it fills a node's on-body render.
    pub previews: Vec<Thumbnail>,
    /// Where the mix's picture goes, and its slot. `None` while the panel is folded.
    pub mix: Option<(Rect, eframe::egui::layers::ShapeIdx)>,
}

/// What the panel is called, in its header and up its spine.
pub const TITLE: &str = "Main Mixer";

/// The closed row's scale here, against the node canvas's own `zoom`: the panel's rows are
/// drawn at the Crossfade `ComboBox`'s size, not a node's tiny one, so the resolution row's
/// text and chevron are asked for at that size too, rather than the canvas's `FONT_TINY`.
const CLOSED_ZOOM: f32 = theme::FONT_BASE / theme::FONT_TINY;

/// The mix's resolution picker: the closed row across the panel row, and its popover with
/// *Match display* and *Match viewport* above the strip while it is open. Returns a
/// resolution picked.
fn resolution_picker(
    ui: &mut Ui,
    current: Resolution,
    display: Option<(u32, u32)>,
    theme: &Theme,
) -> Option<Resolution> {
    use crate::ui::resolution;
    const NAME: &str = "mix resolution";
    const FOLLOWING: [Resolution; 2] = [Resolution::Display, Resolution::Viewport];
    let open_id = ui.id().with("mix-resolution-open");
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let label = current.label(display);
    let (size, shown) = match (current, &label) {
        (Resolution::Fixed(w, h), _) => (Some((w, h)), resolution::Shown::Size(w, h)),
        (_, label) => (
            None,
            resolution::Shown::Named(label.as_deref().unwrap_or("")),
        ),
    };
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), ui.spacing().interact_size.y),
        Sense::hover(),
    );
    let response = resolution::closed(ui, rect, NAME, shown, open, theme, CLOSED_ZOOM);
    if response.clicked() {
        open = !open;
    }
    let mut picked = None;
    if open {
        let labels = FOLLOWING.map(|r| r.label(display).unwrap_or_default());
        let entries = [
            resolution::Entry {
                key: "display",
                label: &labels[0],
                on: current == Resolution::Display,
                size: display,
                note: "The canvas's shape, until a display is reported",
            },
            resolution::Entry {
                key: "viewport",
                label: &labels[1],
                on: current == Resolution::Viewport,
                size: None,
                note: "The canvas's shape, up to 1080 rows",
            },
        ];
        let popped = resolution::popover(ui, rect.left_bottom(), NAME, size, &entries, theme);
        picked = popped.picked.map(|pick| match pick {
            resolution::Pick::Entry(i) => FOLLOWING[i],
            resolution::Pick::Size(w, h) => Resolution::Fixed(w, h),
        });
        if popped.dismissed && !response.clicked() {
            open = false;
        }
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    picked
}

/// Draw what is under the panel's header. The mix's own picture is a slot the caller fills, as each deck's is.
pub fn show(ui: &mut Ui, view: &MixerView<'_>, theme: &Theme, lock_cursor: bool) -> MixerOutput {
    let mut out = MixerOutput::default();
    panel::section(ui, "Mix", theme);
    out.mix = Some(panel::screen(ui, theme));
    ui.add_space(ROW_GAP);
    decks(ui, view, theme, &mut out);
    ui.add_space(ROW_GAP);
    balance(ui, view, theme, lock_cursor, &mut out.actions);
    ui.add_space(ROW_GAP);
    panel::row(ui, "Master", theme, |ui| {
        master(ui, view, theme, lock_cursor, &mut out.actions);
    });
    ui.add_space(ROW_GAP);
    holds(ui, view, theme, &mut out.actions);
    ui.add_space(ROW_GAP);
    panel::row(ui, "Crossfade", theme, |ui| {
        let mut method = view.method;
        ComboBox::from_id_salt("crossfade-method")
            .selected_text(method.label())
            .width(ui.available_width())
            .show_raised(ui, |ui| {
                for m in Method::ALL {
                    ui.selectable_value(&mut method, m, m.label());
                }
            })
            .response
            .on_hover_cursor(eframe::egui::CursorIcon::PointingHand);
        if method != view.method {
            out.actions.push(MixerAction::SetMethod(method));
        }
    });
    ui.add_space(SECTION_GAP);

    panel::section(ui, "Projection", theme);
    panel::row(ui, "Resolution", theme, |ui| {
        if let Some(resolution) = resolution_picker(ui, view.resolution, view.display, theme) {
            out.actions.push(MixerAction::SetResolution(resolution));
        }
    });
    ui.add_space(ROW_GAP);
    let mut background = view.background;
    if panel::row(ui, "", theme, |ui| {
        ui.checkbox(&mut background, "Project to background")
            .on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
            .on_hover_text("Paint the mix behind the canvas, the nodes and cables floating on the show. H hides them.")
            .changed()
    }) {
        out.actions.push(MixerAction::SetBackground(background));
    }
    ui.add_space(ROW_GAP);
    // The mix's own two picture marks, the pair every picture in the app carries, as worded
    // buttons: the panel has the room a node's header does not, and a word is read where an
    // icon is decoded. Each keeps its icon beside the word, so it is still the same gesture
    // as the marks on a picture. Lit while the thing it asks for is already true: the pop-out
    // says the window is up, fullscreen says it is fullscreen.
    panel::row(ui, "Window", theme, |ui| {
        let [left, right] = halves(ui);
        let worded = words_fit(ui, right, &["Pop out", "Fullscreen"]);
        for (rect, fullscreen, word, draw) in [
            (
                left,
                false,
                "Pop out",
                crate::ui::node_widget::popout_mark as Mark,
            ),
            (
                right,
                true,
                "Fullscreen",
                crate::ui::node_widget::expand_mark,
            ),
        ] {
            let lit = match (view.popped, fullscreen) {
                (Some(full), true) => full,
                (Some(_), false) => true,
                (None, _) => false,
            };
            let w = worded_mark(
                ui,
                rect,
                ui.id().with(("mix-mark", fullscreen)),
                if fullscreen {
                    "fullscreen the mix"
                } else {
                    "pop out the mix"
                },
                word,
                draw,
                worded,
                lit,
                theme,
            )
            .on_hover_text(view.no_windows.unwrap_or(if fullscreen {
                "The mix in a window of its own, filling a screen. Escape leaves it."
            } else {
                "The mix in a window of its own: no decorations, dragged by the picture, F for fullscreen."
            }));
            if w.clicked() {
                out.actions
                    .push(MixerAction::PopOut(crate::ui::PopOutRequest {
                        picture: crate::ui::PopOut::Mix,
                        fullscreen,
                    }));
            }
        }
    });
    ui.add_space(ROW_GAP);
    // The mix sent to other apps and other machines rather than to a window, lit while it is.
    // NDI is everywhere; Syphon only on a Mac and Spout only on Windows, where it takes the
    // first half.
    panel::row(ui, "Send", theme, |ui| {
        let [left, right] = halves(ui);
        let worded = words_fit(ui, right, &[crate::platform::syphon::NAME, "NDI®"]);
        let ndi_at = if let Some(on) = view.syphon {
            let w = worded_mark(
                ui,
                left,
                ui.id().with("mix-syphon"),
                &format!("publish the mix over {}", crate::platform::syphon::NAME),
                crate::platform::syphon::NAME,
                crate::ui::node_widget::syphon_mark,
                worded,
                on,
                theme,
            )
            .on_hover_text(format!(
                "The mix published over {} as “{}Mix”, for another app on this computer to take as a source. Not saved.",
                crate::platform::syphon::NAME,
                crate::platform::syphon::PREFIX
            ));
            if w.clicked() {
                out.actions.push(MixerAction::Syphon(!on));
            }
            right
        } else {
            left
        };
        let w = worded_mark(
            ui,
            ndi_at,
            ui.id().with("mix-ndi"),
            "send the mix over NDI",
            "NDI®",
            crate::ui::node_widget::ndi_mark,
            worded,
            view.ndi == Ok(true),
            theme,
        )
        .on_hover_text(view.ndi.err().unwrap_or(
            "The mix sent over NDI® as “supersilvia Mix”, for other machines on the network to take as a source. Not saved. ndi.video",
        ));
        if w.clicked()
            && let Ok(on) = view.ndi
        {
            out.actions.push(MixerAction::Ndi(!on));
        }
    });
    ui.add_space(ROW_GAP * 2.0);

    out
}

/// The two decks side by side, each half the panel, over the crossfader's two ends.
fn decks(ui: &mut Ui, view: &MixerView<'_>, theme: &Theme, out: &mut MixerOutput) {
    let room = ui.available_rect_before_wrap();
    let half = ((room.width() - HOLD_GAP) / 2.0).max(1.0);
    let mut foot = room.min.y;
    for (i, (letter, name, channel)) in [("A", "Channel A", &view.a), ("B", "Channel B", &view.b)]
        .into_iter()
        .enumerate()
    {
        let left = room.min.x + (half + HOLD_GAP) * i as f32;
        let column = Rect::from_min_size(
            eframe::egui::pos2(left, room.min.y),
            vec2(half, room.height()),
        );
        let deck = ui.scope_builder(
            eframe::egui::UiBuilder::new()
                .id_salt(name)
                .max_rect(column),
            |ui| channel_preview(ui, letter, name, channel.as_ref(), theme, out),
        );
        foot = foot.max(deck.response.rect.max.y);
    }
    ui.advance_cursor_after_rect(room.with_max_y(foot));
}

/// A deck: its letter with the name of its workspace beside it, cut to the room, and its picture 16:9 under them. A deck with nothing on it is the same black with
/// *No Output assigned* in it. `name` is the deck in the tree: `Channel A`, and
/// `Channel A: no Output assigned`.
fn channel_preview(
    ui: &mut Ui,
    letter: &str,
    name: &str,
    channel: Option<&ChannelView<'_>>,
    theme: &Theme,
    out: &mut MixerOutput,
) {
    ui.horizontal(|ui| {
        let head = heading(ui, letter, theme);
        crate::ui::accessible(&head, eframe::egui::WidgetType::Label, name);
        workspace_link(ui, channel, theme, out);
    });
    // A deck is an Output, so the picture is the node's own render.
    let unassigned = format!("{name}: no Output assigned");
    out.previews.extend(panel::picture(
        ui,
        channel.map(|c| (c.node, None)),
        Some(("No Output assigned", &unassigned)),
        theme,
    ));
}

/// The workspace a deck's Output lives on, as a link that goes there; nothing for an empty
/// deck, whose box says so.
fn workspace_link(
    ui: &mut Ui,
    channel: Option<&ChannelView<'_>>,
    theme: &Theme,
    out: &mut MixerOutput,
) {
    match channel {
        Some(ChannelView {
            node,
            workspace: Some((workspace, ws_name)),
        }) => {
            let response = ui.add(
                eframe::egui::Label::new(eframe::egui::RichText::new(*ws_name).color(theme.link()))
                    .truncate()
                    .show_tooltip_when_elided(false)
                    .sense(Sense::click()),
            );
            let response = response
                .on_hover_text(format!("Show {ws_name}"))
                .on_hover_cursor(eframe::egui::CursorIcon::PointingHand);
            if response.clicked() {
                out.actions.push(MixerAction::GoTo {
                    workspace: *workspace,
                    node: *node,
                });
            }
        }
        Some(ChannelView {
            workspace: None, ..
        }) => {
            ui.add(
                eframe::egui::Label::new(
                    eframe::egui::RichText::new("On no workspace").color(theme.text_muted()),
                )
                .truncate(),
            );
        }
        None => {}
    }
}

/// The fade, as a crossfader under the two decks it fades between: `A` at one end, `B` at the
/// other, and a cap on a groove between them.
fn balance(
    ui: &mut Ui,
    view: &MixerView<'_>,
    theme: &Theme,
    lock_cursor: bool,
    actions: &mut Vec<MixerAction>,
) {
    let width = ui.available_width();
    let (control, _) = ui.allocate_exact_size(vec2(width, number::FADER_HEIGHT), Sense::hover());
    let spec = NumberSpec {
        fader: Some(Fader::Between("A", "B")),
        ghost: view.balance.ghost,
        ..panel::spec(
            view.balance.value,
            BALANCE.min,
            BALANCE,
            view.balance.learning,
        )
    };
    match panel::scrubbed(ui, control, "A / B balance", &spec, theme, lock_cursor) {
        Some(Scrubbed::Set(v)) => actions.push(MixerAction::SetBalance(v)),
        Some(Scrubbed::Learn) => actions.push(MixerAction::LearnMidi(crate::midi::Target::Balance)),
        Some(Scrubbed::Ask) | None => {}
    }
    bound(ui, control, "A / B balance", &view.balance, theme);
}

/// The Master, as a bar as full as the mix is bright. A right-click opens its default.
fn master(
    ui: &mut Ui,
    view: &MixerView<'_>,
    theme: &Theme,
    lock_cursor: bool,
    actions: &mut Vec<MixerAction>,
) {
    let width = ui.available_width();
    let (control, _) = ui.allocate_exact_size(vec2(width, number::HEIGHT), Sense::hover());
    let spec = NumberSpec {
        label: "Brightness of the mix",
        fader: Some(Fader::Level),
        ghost: view.master.ghost,
        ..panel::spec(view.master.value, MASTER.max, MASTER, view.master.learning)
    };
    let asking = ui.id().with("master asks");
    let mut asked = ui.data(|d| d.get_temp::<bool>(asking)).unwrap_or(false);
    match panel::scrubbed(ui, control, "Master", &spec, theme, lock_cursor) {
        Some(Scrubbed::Set(v)) => actions.push(MixerAction::SetMaster(v)),
        Some(Scrubbed::Learn) => actions.push(MixerAction::LearnMidi(crate::midi::Target::Master)),
        Some(Scrubbed::Ask) => asked = true,
        None if asked => {
            let menu = number::default_menu(ui, control.left_bottom(), theme);
            if menu.inner {
                actions.push(MixerAction::SetMaster(MASTER.max));
            }
            let escaped = ui.input(|i| i.key_pressed(Key::Escape));
            asked = !(menu.inner || menu.clicked_away || escaped);
        }
        None => {}
    }
    ui.data_mut(|d| d.insert_temp(asking, asked));
    bound(ui, control, "Master", &view.master, theme);
}

/// The dot every bound control wears, on a fader's corner as on Blackout's and Freeze's.
/// Unbinding is in the MIDI window, on the fader's own row.
fn bound(ui: &Ui, control: Rect, name: &str, view: &FaderView, theme: &Theme) {
    if let Some(trigger) = &view.bound {
        let at = crate::ui::MarkAt::Corner(control);
        let unbind = "unbind it in Project ▸ MIDI";
        crate::ui::midi_mark(ui, at, 1.0, theme, name, trigger, unbind);
    }
}

/// The space between Blackout and Freeze, wide enough for a bound press's dot in the gutter,
/// and between the two buttons of any row split in half.
const HOLD_GAP: f32 = 8.0;

/// What is left of a row, an `s-number` tall, as two halves with [`HOLD_GAP`] between them.
fn halves(ui: &mut Ui) -> [Rect; 2] {
    let (row, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), number::HEIGHT), Sense::hover());
    let half = (row.width() - HOLD_GAP) / 2.0;
    [
        Rect::from_min_size(row.min, vec2(half, row.height())),
        Rect::from_min_size(
            row.min + vec2(half + HOLD_GAP, 0.0),
            vec2(half, row.height()),
        ),
    ]
}

/// Whether every one of `words` fits a button as wide as `rect` with its icon before it. Asked of
/// a row's words together, so a narrow panel's row loses all of them and not the longest.
fn words_fit(ui: &Ui, rect: Rect, words: &[&str]) -> bool {
    let font = theme::ui_font(theme::FONT_BASE);
    words.iter().all(|word| {
        let width = ui
            .painter()
            .layout_no_wrap(
                (*word).to_string(),
                font.clone(),
                eframe::egui::Color32::WHITE,
            )
            .size()
            .x;
        rect.height() + width + 10.0 <= rect.width()
    })
}

/// A picture mark with its word beside it, as a button filling `rect`: the field every press
/// here wears, the icon and the word centerd in it together. Lit, it is ringed and inked in
/// the primary hue, which is what a lit mark on a picture is. Named `name` in the tree, which
/// is the name the mark carries everywhere else. Not `worded`, it is the icon alone.
#[allow(clippy::too_many_arguments)]
fn worded_mark(
    ui: &mut Ui,
    rect: Rect,
    id: eframe::egui::Id,
    name: &str,
    word: &str,
    draw: fn(&eframe::egui::Painter, Rect, eframe::egui::Color32),
    worded: bool,
    lit: bool,
    theme: &Theme,
) -> eframe::egui::Response {
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(eframe::egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        eframe::egui::WidgetInfo::selected(eframe::egui::WidgetType::Button, true, lit, name)
    });
    let fill = if response.hovered() {
        theme.bg_hover()
    } else {
        theme.bg_interactive()
    };
    let border = if lit { theme.primary() } else { theme.edge() };
    crate::ui::field(ui.painter(), rect, fill, None, border);
    let ink = if lit {
        theme.primary()
    } else {
        theme.text_secondary()
    };
    let galley =
        ui.painter()
            .layout_no_wrap(word.to_string(), theme::ui_font(theme::FONT_BASE), ink);
    let icon = rect.height();
    let gap = 2.0;
    let width = icon + gap + galley.size().x;
    if !worded {
        let side = icon.min(rect.width());
        draw(
            ui.painter(),
            Rect::from_center_size(rect.center(), vec2(side, side)),
            ink,
        );
        return response;
    }
    let left = rect.center().x - width * 0.5;
    draw(
        ui.painter(),
        Rect::from_min_size(eframe::egui::pos2(left, rect.min.y), vec2(icon, icon)),
        ink,
    );
    ui.painter().galley(
        eframe::egui::pos2(left + icon + gap, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    response
}

/// Blackout and Freeze, side by side under the Master, each half the panel and the height of an
/// `s-number`, so a lit one changes no width and moves nothing.
fn holds(ui: &mut Ui, view: &MixerView<'_>, theme: &Theme, actions: &mut Vec<MixerAction>) {
    let width = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(width, number::HEIGHT), Sense::hover());
    let half = (row.width() - HOLD_GAP) / 2.0;
    let left = Rect::from_min_size(row.min, vec2(half, row.height()));
    let right = Rect::from_min_size(
        row.min + vec2(half + HOLD_GAP, 0.0),
        vec2(half, row.height()),
    );
    // Alt as the machine names it: `Alt` here, `⌥` on a Mac.
    let alt = ui.ctx().format_modifiers(Modifiers::ALT);
    for (rect, name, switch, target, hint) in [
        (
            left,
            "Blackout",
            &view.blackout,
            crate::midi::Target::Blackout,
            format!(
                "Blackout: the mix black wherever it is shown — this panel, the canvas, a \
                 picture window, NDI and {} — until pressed again. Not saved. {alt} + click \
                 binds a MIDI note.",
                crate::platform::syphon::NAME
            ),
        ),
        (
            right,
            "Freeze",
            &view.freeze,
            crate::midi::Target::Freeze,
            format!(
                "Freeze: the mix's last frame wherever it is shown, while the decks go on \
                 underneath, until pressed again. Not saved. {alt} + click binds a MIDI note."
            ),
        ),
    ] {
        match hold(ui, rect, name, target, switch, theme, &hint) {
            Some(Hold::Toggle) => actions.push(if target == crate::midi::Target::Blackout {
                MixerAction::SetBlackout(!switch.on)
            } else {
                MixerAction::SetFreeze(!switch.on)
            }),
            Some(Hold::Learn) => actions.push(MixerAction::LearnMidi(target)),
            None => {}
        }
    }
}

/// What a hand did to one of the two presses.
enum Hold {
    Toggle,
    Learn,
}

/// One press: the press button's field, lit with a painted `●` before its name while it holds —
/// Freeze in the accent, Blackout in the danger color with a thick edge, since a show that is
/// black is an alarm whoever asked for it. A real `Response` named `Blackout` or `Freeze`,
/// selected while it holds.
fn hold(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    target: crate::midi::Target,
    switch: &SwitchView,
    theme: &Theme,
    hint: &str,
) -> Option<Hold> {
    let response = ui.interact(rect, ui.id().with(("mixer-hold", name)), Sense::click());
    crate::ui::cursor(&response, eframe::egui::CursorIcon::PointingHand);
    let learn = ui.ctx().input(|i| i.modifiers.alt) && response.clicked();
    let alarm = switch.on && target == crate::midi::Target::Blackout;
    let (fill, border, ink) = if alarm {
        (theme.danger(), theme.danger(), theme.bg_header())
    } else if switch.on {
        (theme.accent(), theme.accent(), theme.bg_primary())
    } else if response.hovered() {
        (theme.bg_hover(), theme.edge(), theme.text_primary())
    } else {
        (theme.bg_interactive(), theme.edge(), theme.text_secondary())
    };
    crate::ui::field(ui.painter(), rect, fill, None, border);
    if alarm {
        ui.painter().rect_stroke(
            rect,
            theme::RADIUS_SHARP,
            eframe::egui::Stroke::new(2.0, theme.text_primary()),
            eframe::egui::StrokeKind::Inside,
        );
    }
    if switch.learning {
        crate::ui::learning_ring(ui, rect, 1.0, theme);
    }
    let galley = ui.painter().layout_no_wrap(
        name.to_string(),
        FontId::proportional(theme::FONT_BASE),
        ink,
    );
    let size = theme::FONT_BASE;
    let lead = if switch.on { size + 2.0 } else { 0.0 };
    let content = lead + galley.size().x;
    let left = rect.center().x - content * 0.5;
    if switch.on {
        crate::ui::icon::paint(
            ui.painter(),
            Rect::from_center_size(
                eframe::egui::pos2(left + size * 0.5, rect.center().y),
                vec2(size, size),
            ),
            crate::ui::icon::Icon::Dot,
            ink,
        );
    }
    ui.painter().galley(
        eframe::egui::pos2(left + lead, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    let label = if switch.learning {
        format!("{name} {}", crate::ui::LEARNING)
    } else {
        name.to_string()
    };
    response.widget_info(|| {
        eframe::egui::WidgetInfo::selected(
            eframe::egui::WidgetType::Button,
            true,
            switch.on,
            &label,
        )
    });
    if let Some(trigger) = &switch.bound {
        crate::ui::midi_mark(
            ui,
            crate::ui::MarkAt::Corner(rect),
            1.0,
            theme,
            name,
            trigger,
            "unbind it in Project ▸ MIDI",
        );
    }
    let response = response.on_hover_text(hint);
    if learn {
        Some(Hold::Learn)
    } else if response.clicked() {
        Some(Hold::Toggle)
    } else {
        None
    }
}
