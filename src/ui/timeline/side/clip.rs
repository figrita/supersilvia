// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clips selected have to set: one clip's, a video's with its own sound's, or several
//! clips' at once, a dash standing where they differ.
//!
//! A number is read at the playhead, or at the end of the clip nearest it, and set there: one with
//! keys gets another, and one without is what it is all through the clip.

use super::super::{Desk, Drawn, View, crossings, naming, nearest};
use super::{LEFT, RIGHT, Rows, Side, ZOOM, length, mark, scrolled, title};
use crate::graph::ControlRange;
use crate::nodes::Control;
use crate::timeline::curve::Ease;
use crate::timeline::edit::{Change, Edit, keying, restating, setting};
use crate::timeline::ways::Way;
use crate::timeline::{
    Blend, Clip, ClipId, End, Fit, Frames, Knob, RowKind, SPEEDS, Shape, Source, Timeline,
};
use crate::ui::icon::Icon;
use crate::ui::number::{NumberAction, NumberSpec};
use crate::ui::popup::Popup;
use crate::ui::theme::Theme;
use crate::ui::{check, cursor};
use eframe::egui::{
    Color32, CursorIcon, Pos2, Rect, Sense, Shape as Drawing, Stroke, Ui, Vec2, WidgetInfo,
    WidgetType, pos2, vec2,
};
use std::collections::BTreeSet;
use std::sync::Arc;

const PLACE: &str = "Place";
pub(super) const CROP: &str = "Crop";
const LOOK: &str = "Look";
const SOUND: &str = "Sound";
const TIME: &str = "Time";
const TRANSITION: &str = "Transition";

/// The three marks at the end of a number that can move, each this wide.
const KEY: f32 = 13.0;
/// A key's half-width.
const DIAMOND: f32 = 4.5;

/// How many seconds a way of coming or going is given where the clip had no fade for it.
const MOVE: f64 = 0.5;

/// The longest crossing a drag gives, in seconds. A longer one is typed, or made on the rows.
const CROSS: f64 = 5.0;

/// The speeds a click away.
const COMMON: [(f64, &str); 5] = [
    (0.25, "0.25x"),
    (0.5, "0.5x"),
    (1.0, "1x"),
    (2.0, "2x"),
    (4.0, "4x"),
];

/// Clips of the timeline, and what names them in an edit.
pub(super) struct Set<'a> {
    pub(super) clips: Vec<&'a Clip>,
    pub(super) ids: BTreeSet<ClipId>,
}

impl<'a> Set<'a> {
    pub(super) fn of(clips: &[&'a Clip], is: impl Fn(&Clip) -> bool) -> Self {
        let clips: Vec<_> = clips.iter().copied().filter(|c| is(c)).collect();
        let ids = clips.iter().map(|c| c.id).collect();
        Self { clips, ids }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    /// What all of them have, or `None` where they differ.
    pub(super) fn same<T: PartialEq>(&self, of: impl Fn(&Clip) -> T) -> Option<T> {
        let mut all = self.clips.iter().map(|c| of(c));
        let first = all.next()?;
        all.all(|v| v == first).then_some(first)
    }
}

pub(super) fn show(ui: &mut Ui, desk: &mut Desk, view: &View<'_>, out: &mut Drawn) {
    let clips: Vec<&Clip> = desk
        .selected
        .iter()
        .filter_map(|id| view.timeline.clip(*id))
        .collect();
    let subject = desk.subject(view.timeline);
    let (name, kind) = called(subject, &clips, view);
    title(ui, &name, &kind, view.theme);
    let rows = Rows {
        theme: view.theme,
        lock_cursor: view.lock_cursor,
        end: KEY * 3.0 * ZOOM,
    };
    let pictures = Set::of(&clips, |c| c.source.kind() == RowKind::Picture);
    let sounds = Set::of(&clips, |c| c.source.kind() == RowKind::Sound);
    let one = subject.is_some_and(|c| c.source.kind() == RowKind::Picture);
    scrolled(ui, "clip panel", |ui| {
        // First, since a click on a crossing is for this. Then what one kind of source alone has,
        // over what every picture has.
        transition(ui, rows, desk, view, &clips, out);
        let texts = Set::of(&clips, |c| matches!(c.source, Source::Text(_)));
        super::words::show(ui, rows, desk, view, &texts, out);
        let paints = Set::of(&clips, |c| matches!(c.source, Source::Color(_)));
        super::paint::show(ui, rows, &mut desk.side, view, &paints, out);
        if !pictures.is_empty() {
            place(ui, rows, desk, view, &pictures, one, out);
        }
        super::effects::show(ui, rows, desk, view, &clips, out);
        if !sounds.is_empty() && rows.section(ui, SOUND, &mut desk.side) {
            knob(ui, rows, &mut desk.side, view, &sounds, Knob::Volume, out);
        }
        time(ui, rows, desk, view, &clips, out);
    });
}

/// What the panel is headed: the clip's own name and what it is, or how many there are.
fn called(subject: Option<&Clip>, clips: &[&Clip], view: &View<'_>) -> (String, String) {
    let Some(clip) = subject else {
        return (format!("{} clips", clips.len()), String::new());
    };
    let kind = match &clip.source {
        Source::Video(_) if clips.len() > 1 => "Video and sound",
        Source::Video(_) => "Video",
        Source::Picture(_) => "Picture",
        Source::Sound(_) => "Sound",
        Source::Output(_) if view.chains.home(clip).is_some() => {
            // Its effects, as on its row: the clip is nothing else.
            return (naming::called(view, clip), "Adjustment".to_owned());
        }
        Source::Output(_) => "Patch",
        Source::Text(_) => "Text",
        // A plain one is called that already.
        Source::Color(paint) if paint.to.is_none() => "",
        Source::Color(_) => "Color",
    };
    (view.media.name(&clip.source), kind.to_owned())
}

/// Where a picture is and how it goes onto what is behind it.
fn place(
    ui: &mut Ui,
    rows: Rows<'_>,
    desk: &mut Desk,
    view: &View<'_>,
    pictures: &Set<'_>,
    one: bool,
    out: &mut Drawn,
) {
    let theirs = |c: &Clip| !matches!(c.source, Source::Text(_) | Source::Color(_));
    if rows.section(ui, PLACE, &mut desk.side) {
        // The handles are on one picture.
        if one {
            let chosen = usize::from(desk.viewer.crop);
            let captions = ["Move", "Crop"];
            if let Some(i) = rows.segments(ui, "Handles", "handles", &captions, Some(chosen)) {
                desk.viewer.crop = i == 1;
                if desk.viewer.crop {
                    desk.side.folded.remove(CROP);
                }
            }
        }
        for k in [Knob::X, Knob::Y, Knob::Scale, Knob::Turn] {
            knob(ui, rows, &mut desk.side, view, pictures, k, out);
        }
        // Words are drawn for the frame, and are the size they are. A color fills it.
        let framed = Set::of(&pictures.clips, theirs);
        if !framed.is_empty() {
            let chosen = framed.same(|c| c.fit);
            let chosen = chosen.and_then(|f| Fit::ALL.iter().position(|o| *o == f));
            let labels = Fit::ALL.map(Fit::label);
            if let Some(i) = rows.select(ui, "Fit", &mut desk.side, &labels, chosen) {
                set(view, out, "Change fit", &framed.ids, |c| {
                    c.fit = Fit::ALL[i];
                });
            }
        }
        let mirrored = pictures.same(|c| c.mirror).map(usize::from);
        if let Some(i) = rows.segments(ui, "Mirror", "mirror", &["Off", "On"], mirrored) {
            set(view, out, "Mirror", &pictures.ids, |c| c.mirror = i == 1);
        }
        super::layout::show(ui, rows, &mut desk.side, view, pictures, out);
        super::motion::show(ui, rows, &mut desk.side, view, pictures, out);
    }
    if rows.section(ui, CROP, &mut desk.side) {
        for k in [Knob::Left, Knob::Right, Knob::Top, Knob::Bottom] {
            knob(ui, rows, &mut desk.side, view, pictures, k, out);
        }
        // Words have no edge to shape.
        let edged = Set::of(&pictures.clips, |c| !matches!(c.source, Source::Text(_)));
        if !edged.is_empty() {
            for k in [Knob::Round, Knob::Soft] {
                knob(ui, rows, &mut desk.side, view, &edged, k, out);
            }
        }
    }
    if rows.section(ui, LOOK, &mut desk.side) {
        let side = &mut desk.side;
        knob(ui, rows, side, view, pictures, Knob::Opacity, out);
        let chosen = pictures.same(|c| c.blend.index() as usize);
        let labels = Blend::ALL.map(Blend::label);
        if let Some(i) = rows.select(ui, "Blend", side, &labels, chosen) {
            let blend = Blend::ALL[i];
            set(view, out, "Change blend", &pictures.ids, |c| {
                c.blend = blend;
            });
        }
    }
}

/// One edit to every clip of `ids`.
fn set(
    view: &View<'_>,
    out: &mut Drawn,
    name: &'static str,
    ids: &BTreeSet<ClipId>,
    to: impl FnMut(&mut Clip),
) {
    let changes = setting(view.timeline, ids, to);
    out.edit(view.node, Edit::new(name, changes));
}

/// What turning a number is called in the Edit menu. Its handle on the picture says the same.
fn turning(knob: Knob) -> &'static str {
    match knob {
        Knob::X | Knob::Y => "Move picture",
        Knob::Scale => "Scale picture",
        Knob::Turn => "Turn picture",
        Knob::Opacity => "Change opacity",
        Knob::Left | Knob::Right | Knob::Top | Knob::Bottom => "Crop picture",
        Knob::Round => "Round corners",
        Knob::Soft => "Soften edge",
        Knob::Volume => "Change volume",
        Knob::Speed => "Change speed",
    }
}

/// Where one number of several clips stands at the playhead.
struct Reading {
    value: f32,
    mixed: bool,
    /// Some of them have keys, and all of them have one here.
    moves: bool,
    here: bool,
    /// The nearest keys either side of the playhead, in frames of the timeline.
    before: Option<Frames>,
    after: Option<Frames>,
}

impl Reading {
    /// With the playhead on frame `head`.
    fn of(clips: &[&Clip], knob: Knob, head: Frames) -> Self {
        let on = |c: &Clip| head.clamp(c.start, c.end() - 1);
        let value = |c: &Clip| c.knob(knob, on(c));
        let first = clips.first().map_or(0.0, |c| value(c));
        // A key that was trimmed off is not one to go to.
        let keys = clips.iter().flat_map(|c| {
            let keys = c.curves.get(&knob).map_or(&[][..], |curve| curve.keys());
            let keys = keys.iter().map(|k| k.at + c.start);
            keys.filter(|at| c.holds(*at))
        });
        let keys: Vec<Frames> = keys.collect();
        Self {
            value: first,
            mixed: clips.iter().any(|c| value(c).to_bits() != first.to_bits()),
            moves: clips.iter().any(|c| c.curves.contains_key(&knob)),
            here: clips.iter().all(|c| {
                let at = on(c) - c.start;
                (c.curves.get(&knob)).is_some_and(|curve| curve.key(at).is_some())
            }),
            before: keys.iter().copied().filter(|at| *at < head).max(),
            after: keys.iter().copied().filter(|at| *at > head).min(),
        }
    }
}

/// One of a clip's numbers on its row, with its keys at the end.
fn knob(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    set_of: &Set<'_>,
    knob: Knob,
    out: &mut Drawn,
) {
    let Control::Number {
        default,
        min,
        max,
        step,
        unit,
        log,
        ..
    } = knob.control()
    else {
        return;
    };
    let head = view.timeline.fps.frame(view.head.at);
    let read = Reading::of(&set_of.clips, knob, head);
    let range = ControlRange { min, max, step };
    let spec = NumberSpec {
        unit,
        log,
        ..plain(knob.label(), (read.value, read.mixed), default, range)
    };
    let name = format!("clip {}", knob.label().to_lowercase());
    let (action, band, slot) = rows.number(ui, &name, &spec);
    let action = action.or_else(|| default_menu(ui, side, knob.label(), slot, view.theme));
    let (ids, edit) = (&set_of.ids, turning(knob));
    match action {
        Some(NumberAction::Set(value)) => {
            let turn = |c: &mut Clip| c.turn(knob, nearest(c, view), value);
            let changes = setting(view.timeline, ids, turn);
            out.edit(view.node, Edit::live(edit, changes));
        }
        // All of it: the number back where a new clip has it, and no keys.
        Some(NumberAction::ResetAll) => set(view, out, edit, ids, |c| c.set(knob, default)),
        Some(NumberAction::Cancel(_)) => out.effects.cancel_timeline = Some(view.node),
        Some(NumberAction::OpenRange) => side.menu = Some(knob.label()),
        // The steps and the ends are every clip's, and a clip's number answers no controller.
        Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => {}
    }
    keys(ui, view, set_of, (knob, &read), band, out);
}

/// A number that is a clip's own.
pub(super) fn plain(
    label: &'static str,
    (value, mixed): (f32, bool),
    default: f32,
    range: ControlRange,
) -> NumberSpec {
    NumberSpec {
        label,
        fader: None,
        value,
        default,
        range,
        declared: range,
        unit: "",
        log: false,
        varying: false,
        list: None,
        mixed,
        picture: None,
        learning: false,
        ghost: None,
    }
}

/// What a right-click on a number opens: its default.
pub(super) fn default_menu(
    ui: &Ui,
    side: &mut Side,
    label: &'static str,
    slot: Rect,
    theme: &Theme,
) -> Option<NumberAction> {
    if side.menu != Some(label) {
        return None;
    }
    let menu = Popup::new(ui.id().with("number menu"), slot.left_bottom());
    let shown = menu.show(ui.ctx(), theme, |ui| {
        ui.selectable_label(false, "Default").clicked()
    });
    if shown.inner || shown.clicked_away {
        side.menu = None;
    }
    shown.inner.then_some(NumberAction::ResetAll)
}

/// The key at the playhead and the ways to the ones either side: hollow while the number has none,
/// half full while it moves with none here, and full on one.
fn keys(
    ui: &Ui,
    view: &View<'_>,
    set_of: &Set<'_>,
    (knob, read): (Knob, &Reading),
    band: Rect,
    out: &mut Drawn,
) {
    let theme = view.theme;
    let name = knob.label().to_lowercase();
    let cell = |i: f32| {
        let x = band.max.x - RIGHT * 0.5 - KEY * ZOOM * (2.5 - i);
        Rect::from_center_size(pos2(x, band.center().y), Vec2::splat(KEY * ZOOM))
    };
    for (i, icon, to, which) in [
        (0.0, Icon::ChevronLeft, read.before, "before"),
        (2.0, Icon::ChevronRight, read.after, "after"),
    ] {
        let Some(to) = to else { continue };
        let (called, says) = (format!("{name} key {which}"), format!("The key {which}"));
        if mark(ui, cell(i), icon, &called, &says, theme) {
            out.seek(view.timeline, to);
        }
    }

    let at = cell(1.0);
    let button = ui.interact(at, ui.id().with(("key", knob)), Sense::click());
    button.widget_info(|| {
        let called = format!("{name} key");
        WidgetInfo::selected(WidgetType::Checkbox, true, read.here, called)
    });
    cursor(&button, CursorIcon::PointingHand);
    diamond(ui, at.center(), read, button.hovered(), theme);
    // A key of the speed is one more of a clip's length.
    let mut rekey = |name: &'static str, to: &dyn Fn(&mut Clip)| {
        if knob == Knob::Speed {
            let changes = sped(view, view.timeline, set_of, true, to);
            out.edit(view.node, Edit::new(name, changes));
        } else {
            set(view, out, name, &set_of.ids, to);
        }
    };
    if button.clicked() {
        let here = read.here;
        let word = if here { "Take key away" } else { "Add key" };
        rekey(word, &|c| {
            let at = nearest(c, view);
            if here {
                c.unkey(knob, at);
            } else {
                c.key(knob, at);
            }
        });
    }
    if read.here {
        let into = |c: &Clip| nearest(c, view) - c.start;
        let ease = set_of.same(|c| Some(c.curves.get(&knob)?.key(into(c))?.ease));
        button.context_menu(|ui| {
            for way in Ease::ALL {
                let on = ease == Some(Some(way));
                if ui.selectable_label(on, way.label()).clicked() {
                    rekey("Change how it moves", &|c| {
                        let at = into(c);
                        if let Some(curve) = c.curves.get_mut(&knob) {
                            curve.ease(at, way);
                        }
                    });
                    ui.close();
                }
            }
        });
        button.on_hover_text("Take this key away. Right-click for how the number leaves it");
    } else {
        button.on_hover_text("Put a key here");
    }
}

fn diamond(ui: &Ui, at: Pos2, read: &Reading, hovered: bool, theme: &Theme) {
    let r = DIAMOND * ZOOM;
    let [top, right] = [vec2(0.0, -r), vec2(r, 0.0)].map(|v| at + v);
    let [bottom, left] = [vec2(0.0, r), vec2(-r, 0.0)].map(|v| at + v);
    let ink = if read.moves {
        theme.primary()
    } else if hovered {
        theme.text_primary()
    } else {
        theme.text_disabled()
    };
    let filled = if read.here {
        vec![top, right, bottom, left]
    } else if read.moves {
        vec![top, bottom, left]
    } else {
        Vec::new()
    };
    let painter = ui.painter();
    if !filled.is_empty() {
        painter.add(Drawing::convex_polygon(filled, ink, Stroke::NONE));
    }
    let line = Stroke::new(1.0, ink);
    painter.add(Drawing::convex_polygon(
        vec![top, right, bottom, left],
        Color32::TRANSPARENT,
        line,
    ));
}

/// How long it is, how fast it plays and which way, and how it comes and goes.
fn time(
    ui: &mut Ui,
    rows: Rows<'_>,
    desk: &mut Desk,
    view: &View<'_>,
    clips: &[&Clip],
    out: &mut Drawn,
) {
    if !rows.section(ui, TIME, &mut desk.side) {
        return;
    }
    length::show(ui, rows, desk, view, clips, out);
    // A still and a patch have no speed.
    let timed = Set::of(clips, |c| c.source.is_timed());
    if !timed.is_empty() {
        speed(ui, rows, &mut desk.side, view, &timed, out);
    }
    for end in [End::Start, End::Finish] {
        fade(ui, rows, &mut desk.side, view, clips, end, out);
    }
}

/// How long the clips take to come in or to go, and beside it how a picture does. A sound only
/// fades.
fn fade(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    clips: &[&Clip],
    end: End,
    out: &mut Drawn,
) {
    let all = Set::of(clips, |_| true);
    let fps = view.timeline.fps;
    // Read from the longest: a shorter one stops at its own length while a drag goes on.
    let widest = clips.iter().max_by_key(|c| c.length);
    let longest = widest.map_or(1, |c| c.length);
    let range = ControlRange {
        min: 0.0,
        max: fps.seconds(longest) as f32,
        step: fps.seconds(1) as f32,
    };
    let (label, how, step) = match end {
        End::Start => ("Fade in", "How it comes", "Change how it comes in"),
        End::Finish => ("Fade out", "How it goes", "Change how it goes out"),
    };
    let frames = |c: &Clip| match end {
        End::Start => c.fade.0,
        End::Finish => c.fade.1,
    };
    let last = |c: &mut Clip, frames: Frames| {
        match end {
            End::Start => c.fade.0 = frames,
            End::Finish => c.fade.1 = frames,
        }
        c.fit_fades(end);
    };
    let first = widest.map_or(0, |c| frames(c));
    let mixed = all.same(frames).is_none();
    let pictures = Set::of(clips, |c| c.source.kind() == RowKind::Picture);
    // Where the list beside it says how, the row says which end.
    let caption = match (pictures.is_empty(), end) {
        (true, _) => label,
        (false, End::Start) => "In",
        (false, End::Finish) => "Out",
    };
    let spec = NumberSpec {
        unit: "s",
        ..plain(caption, (fps.seconds(first) as f32, mixed), 0.0, range)
    };
    let name = format!("clip {}", label.to_lowercase());
    let (action, band, slot) = rows.number(ui, &name, &spec);
    let action = action.or_else(|| default_menu(ui, side, label, slot, view.theme));
    let to = match action {
        Some(NumberAction::Set(seconds)) => Some(fps.nearest(f64::from(seconds))),
        Some(NumberAction::ResetAll) => Some(0),
        Some(NumberAction::Cancel(_)) => {
            out.effects.cancel_timeline = Some(view.node);
            None
        }
        Some(NumberAction::OpenRange) => {
            side.menu = Some(label);
            None
        }
        Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => None,
    };
    if let Some(to) = to {
        let changes = setting(view.timeline, &all.ids, |c| last(c, to));
        out.edit(view.node, Edit::live(label, changes));
    }

    if pictures.is_empty() {
        return;
    }
    let way = |c: &Clip| match end {
        End::Start => c.comes,
        End::Finish => c.goes,
    };
    let chosen = pictures.same(way);
    let chosen = chosen.and_then(|way| Way::ALL.iter().position(|w| *w == way));
    let labels = Way::ALL.map(Way::label);
    let beside = beside(band, slot);
    if let Some(i) = rows.list(ui, (beside, beside.width()), how, side, &labels, chosen) {
        let picked = Way::ALL[i];
        set(view, out, step, &pictures.ids, |c| {
            match end {
                End::Start => c.comes = picked,
                End::Finish => c.goes = picked,
            }
            // A way that takes no time is not seen.
            if picked != Way::Fade && frames(c) == 0 {
                last(c, fps.nearest(MOVE));
            }
        });
    }
}

/// The room in a number's row between what it is called, a word as short as *Speed*, and the
/// number.
fn beside(band: Rect, slot: Rect) -> Rect {
    let from = band.min.x + LEFT + 33.0 * ZOOM;
    Rect::from_x_y_ranges(from..=slot.min.x - 5.0 * ZOOM, band.y_range())
}

/// The speed as a number and as the ones most asked for, and which way it plays.
fn speed(
    ui: &mut Ui,
    rows: Rows<'_>,
    side: &mut Side,
    view: &View<'_>,
    timed: &Set<'_>,
    out: &mut Drawn,
) {
    const LABEL: &str = "Speed";
    const NAME: &str = "Change speed";
    let range = ControlRange {
        min: SPEEDS.0 as f32,
        max: SPEEDS.1 as f32,
        step: 0.01,
    };
    let read = Reading::of(&timed.clips, Knob::Speed, side.head(view));
    let spec = NumberSpec {
        unit: "x",
        log: true,
        ..plain(LABEL, (read.value, read.mixed), 1.0, range)
    };
    let (action, band, slot) = rows.number(ui, "clip speed", &spec);
    pitch(ui, view, timed, beside(band, slot), out);
    let action = action.or_else(|| default_menu(ui, side, LABEL, slot, view.theme));
    match action {
        Some(NumberAction::Set(to)) => {
            let turning = side.turning(view);
            let (from, head) = (Arc::clone(&turning.from), turning.head);
            let turn = |c: &mut Clip| c.turn(Knob::Speed, head.clamp(c.start, c.end() - 1), to);
            let changes = sped(view, &from, timed, false, turn);
            // The key in hand stays on its picture and the playhead on the key, so what is seen
            // is the moment that is being made faster or slower.
            let on = |c: &&Clip| timed.ids.contains(&c.id) && c.holds(head) && c.ramp().is_some();
            let key = (from.clips()).find(|c| !view.head.playing && on(c));
            if let Some(key) = key.and_then(|was| turned_to(was, head, &changes)) {
                side.send(view, key, out);
            }
            let (left, at) = (view.timeline.apply(&changes).ok(), side.head(view));
            side.turning(view).left = left.map(|left| (left, at));
            out.edit(view.node, Edit::live(NAME, changes));
        }
        Some(NumberAction::ResetAll) => {
            let changes = sped(view, view.timeline, timed, false, |c| {
                c.set(Knob::Speed, 1.0);
                c.speed = 1.0;
            });
            out.edit(view.node, Edit::new(NAME, changes));
        }
        Some(NumberAction::Cancel(_)) => {
            let head = side.turning(view).head;
            if read.moves && !view.head.playing {
                side.send(view, head, out);
            }
            out.effects.cancel_timeline = Some(view.node);
        }
        Some(NumberAction::OpenRange) => side.menu = Some(LABEL),
        Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => {}
    }
    // A clip that is held has no speed to put a key on.
    if timed.clips.iter().any(|c| c.speed != 0.0) {
        keys(ui, view, timed, (Knob::Speed, &read), band, out);
    }

    let is = |c: &Clip, speed: f64| c.ramp().is_none() && (c.speed.abs() - speed).abs() < 1e-9;
    let chosen = COMMON
        .iter()
        .position(|(speed, _)| timed.clips.iter().all(|c| is(c, *speed)));
    let captions = COMMON.map(|(_, caption)| caption);
    if let Some(i) = rows.segments(ui, "", "speed", &captions, chosen) {
        let to = COMMON[i].0 as f32;
        let changes = sped(view, view.timeline, timed, false, |c| {
            c.set(Knob::Speed, to);
        });
        out.edit(view.node, Edit::new(NAME, changes));
    }

    // Held is neither way, and is not a speed a hand scrubs to.
    let going = timed.same(|c| {
        if c.speed == 0.0 {
            2
        } else {
            usize::from(c.speed < 0.0)
        }
    });
    let ways = ["Forward", "Reverse", "Hold"];
    if let Some(i) = rows.segments(ui, "Plays", "plays", &ways, going) {
        let changes = sped(view, view.timeline, timed, false, |c| {
            let fast = if c.speed == 0.0 { 1.0 } else { c.speed.abs() };
            c.speed = [fast, -fast, 0.0][i];
        });
        out.edit(view.node, Edit::new(ways[i], changes));
    }
}

/// The frame of the timeline that the key `was` has on `head`, or was given there, is on after
/// these changes. No key goes past another, so it is the one with as many before it.
fn turned_to(was: &Clip, head: Frames, changes: &[Change]) -> Option<Frames> {
    let before = was.ramp()?.keys().iter();
    let before = before.filter(|key| key.at < head - was.start).count();
    let now = changes.iter().find_map(|change| match change {
        Change::Put { clip, .. } if clip.id == was.id => Some(clip),
        _ => None,
    })?;
    Some(now.start + now.ramp()?.keys().get(before)?.at)
}

/// Beside the speed, whether the sound keeps its pitch at it: the clips' own, and what is linked
/// to a video's.
fn pitch(ui: &mut Ui, view: &View<'_>, timed: &Set<'_>, slot: Rect, out: &mut Drawn) {
    let sounds: Vec<&Clip> = (view.timeline.with_links(&timed.ids).iter())
        .filter_map(|id| view.timeline.clip(*id))
        .filter(|c| c.source.kind() == RowKind::Sound)
        .collect();
    if sounds.is_empty() {
        return;
    }
    let keeps = !sounds[0].tape;
    let keeps = sounds.iter().all(|c| c.tape != keeps).then_some(keeps);
    let name = "keep pitch";
    let tick = check::tick(ui, slot, "Keep pitch", keeps, name, view.theme, ZOOM);
    if tick.clicked() {
        let ids = sounds.iter().map(|c| c.id).collect();
        set(view, out, "Keep pitch", &ids, |c| {
            c.tape = keeps == Some(true);
        });
    }
}

/// The changes that leave the speed of every clip, and what is linked to it, as `to` does, worked
/// out from the timeline as it was in `from`: a length that was rounded once is not rounded again.
/// With `stays` a key at the playhead is on its frame after it, and otherwise on its picture.
fn sped(
    view: &View<'_>,
    from: &Timeline,
    timed: &Set<'_>,
    stays: bool,
    to: impl Fn(&mut Clip),
) -> Vec<Change> {
    let shape = |s: &Source| -> Shape { view.media.shape(s).unwrap_or_default() };
    let mut after = from.clone();
    let mut done = BTreeSet::new();
    for id in &timed.ids {
        let Some(clip) = from.clip(*id).filter(|_| !done.contains(id)) else {
            continue;
        };
        done.extend(from.linked(*id));
        let at = stays.then(|| nearest(clip, view) - clip.start);
        let changes = keying(&after, *id, at, shape, &to);
        if let Ok(next) = after.apply(&changes) {
            after = next;
        }
    }
    restating(view.timeline, &after, &done)
}

/// How the clips give way to those they meet, and for how long: a cut, or one of the crossings. A
/// sound only fades across.
fn transition(
    ui: &mut Ui,
    rows: Rows<'_>,
    desk: &mut Desk,
    view: &View<'_>,
    clips: &[&Clip],
    out: &mut Drawn,
) {
    const LASTS: &str = "Lasts";
    let over = |c: &Clip| crossings::over(view.timeline, c);
    let picture = |c: &Clip| c.source.kind() == RowKind::Picture;
    let pictures = Set::of(clips, |c| picture(c) && over(c).is_some());
    // A video's own sound goes with it.
    let sounds = Set::of(clips, |c| {
        over(c).is_some() && !clips.iter().any(|c| picture(c))
    });
    let meeting = if pictures.is_empty() {
        &sounds
    } else {
        &pictures
    };
    let side = &mut desk.side;
    if meeting.is_empty() || !rows.section(ui, TRANSITION, side) {
        return;
    }
    let fps = view.timeline.fps;
    let half = crossings::half(fps);
    if !pictures.is_empty() {
        let (labels, ways): (Vec<_>, Vec<_>) = crossings::ways().unzip();
        let chosen = pictures.same(|c| crossings::way(view.timeline, c));
        let chosen = chosen.and_then(|now| ways.iter().position(|way| *way == now));
        if let Some(i) = rows.select(ui, "Method", side, &labels, chosen) {
            let changes = crossings::entering(view, &meeting.ids, ways[i]);
            out.edit(view.node, Edit::new(crossings::STEP, changes));
        }
    }

    let range = ControlRange {
        min: 0.0,
        max: CROSS as f32,
        step: fps.seconds(1) as f32,
    };
    let longest = meeting.clips.iter().filter_map(|c| over(c)).max();
    let lasts = fps.seconds(longest.unwrap_or(0)) as f32;
    let mixed = meeting.same(over).is_none();
    let spec = NumberSpec {
        unit: "s",
        ..plain(LASTS, (lasts, mixed), fps.seconds(half) as f32, range)
    };
    let (action, _, slot) = rows.number(ui, "transition lasts", &spec);
    let action = action.or_else(|| default_menu(ui, side, LASTS, slot, view.theme));
    let to = match action {
        Some(NumberAction::Set(seconds)) => fps.nearest(f64::from(seconds)),
        Some(NumberAction::ResetAll) => half,
        Some(NumberAction::Cancel(_)) => {
            out.effects.cancel_timeline = Some(view.node);
            return;
        }
        Some(NumberAction::OpenRange) => {
            side.menu = Some(LASTS);
            return;
        }
        Some(NumberAction::SetStep(_) | NumberAction::Learn) | None => return,
    };
    let began = side.began.get_or_insert_with(|| Arc::clone(view.timeline));
    let changes = crossings::crossed(view, began, &meeting.ids, |_| {}, |_| to);
    out.edit(view.node, Edit::live("Change transition length", changes));
}
