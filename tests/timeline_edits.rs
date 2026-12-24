// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: long random runs of every edit a hand can make to a timeline, and what holds after
//! each: it is one a timeline may be, it comes back from its file as it was, a gesture changes
//! what it is of and nothing else.

use std::collections::{BTreeMap, BTreeSet};
use supersilvia::graph::NodeId;
use supersilvia::timeline::automation::Automations;
use supersilvia::timeline::curve::Ease;
use supersilvia::timeline::edit::{
    Change, Lifted, closing, cutting, extracting, fading, freezing, keying, lasting, linking,
    moving, nudging, placing, removing, replacing, restating, ripple, rolling, setting, slipping,
    stretching, trimming, trimming_to, turning_off, unlinking,
};
use supersilvia::timeline::words::{Caption, Style, Words, captioning, saying};
use supersilvia::timeline::{
    Clip, ClipId, End, Fps, Frames, Knob, Mark, Row, RowId, RowKind, Shape, Source, Timeline,
};

/// Numbers that look random and are the same every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: i64) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as i64) % below.max(1)
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> Option<T> {
        of.get(self.roll(of.len() as i64) as usize).copied()
    }
}

/// Every file is ten seconds long.
fn ten(source: &Source) -> Shape {
    Shape {
        seconds: source.is_timed().then_some(10.0),
        size: Some((1280, 720)),
        fps: Some(30.0),
        sound: matches!(source, Source::Video(_)),
    }
}

const KNOBS: [Knob; 4] = [Knob::X, Knob::Scale, Knob::Opacity, Knob::Left];

/// One edit around `far` frames in, and what it is called when it goes wrong.
fn edit(dice: &mut Dice, timeline: &Timeline, far: Frames) -> (&'static str, Vec<Change>) {
    let ids: Vec<ClipId> = timeline.clips().map(|c| c.id).collect();
    let rows: Vec<RowId> = timeline.rows.iter().map(|r| r.id).collect();
    let id = dice.one(&ids).unwrap_or_default();
    let row = dice.one(&rows).unwrap_or_default();
    let end = if dice.roll(2) == 0 {
        End::Start
    } else {
        End::Finish
    };
    let near = dice.roll(500);
    let at = far + near;
    let some: BTreeSet<ClipId> = (ids.iter().copied())
        .filter(|_| dice.roll(4) == 0)
        .chain([id])
        .collect();
    let knob = dice.one(&KNOBS).unwrap();
    let value = dice.roll(100) as f32 / 40.0 - 0.5;
    let kinds = if ids.is_empty() { 4 } else { 46 };
    match dice.roll(kinds) {
        0 => {
            let source = match dice.roll(4) {
                0 => Source::Picture("assets/still.png".into()),
                1 => Source::Output(NodeId(3)),
                2 => Source::Sound("assets/song.ogg".into()),
                _ => Source::Text(Words::new("said")),
            };
            let media = [(source.clone(), ten(&source))];
            (
                "place",
                placing(timeline, &media, at, dice.roll(4) as usize).0,
            )
        }
        1 | 2 => {
            let source = Source::Video("assets/a.mp4".into());
            let shape = Shape {
                seconds: Some(dice.roll(100) as f64 / 10.0),
                sound: dice.roll(2) == 0,
                ..ten(&source)
            };
            let media = vec![(source, shape); 1 + dice.roll(2) as usize];
            (
                "video",
                placing(timeline, &media, at, dice.roll(3) as usize).0,
            )
        }
        3 => {
            let lines: Vec<Caption> = (0..dice.roll(6))
                .map(|_| {
                    let from = timeline.fps.seconds(far) + dice.roll(400) as f64 / 40.0;
                    Caption {
                        from,
                        to: from + dice.roll(80) as f64 / 40.0,
                        text: "line".into(),
                    }
                })
                .collect();
            ("captions", captioning(timeline, &lines).0)
        }
        4 | 5 => (
            "move",
            moving(timeline, &some, id, near - 250, dice.roll(5) as i32 - 2),
        ),
        6 | 7 => ("trim", trimming(timeline, id, end, at, ten)),
        8 => ("stretch", stretching(timeline, id, end, at, ten)),
        9 => {
            let speed = dice.roll(60) as f64 / 10.0 - 3.0;
            (
                "speed",
                keying(timeline, id, None, ten, |c| c.speed = speed),
            )
        }
        10..=12 => {
            let none = BTreeSet::new();
            // Often where a clip begins or ends.
            let edge = timeline.clip(id).map_or(at, |c| match dice.roll(3) {
                0 => c.start,
                1 => c.end(),
                _ => at,
            });
            let of = if dice.roll(2) == 0 { &some } else { &none };
            ("cut", cutting(timeline, of, edge))
        }
        13 => ("take", removing(timeline, &some)),
        14 | 15 => ("paste", Lifted::of(timeline, &some).pasted(timeline, at).0),
        16 => ("slip", slipping(timeline, id, value.into(), ten)),
        17 => ("fade", fading(timeline, id, end, near / 4)),
        18 => ("link", linking(timeline, &some)),
        19 => ("unlink", unlinking(timeline, &some)),
        20 => (
            "key",
            setting(timeline, &some, |c| {
                let on = c.start + at % c.length;
                match at % 3 {
                    0 => c.key(knob, on),
                    1 => c.unkey(knob, on),
                    _ => c.turn(knob, on, value),
                }
            }),
        ),
        21 => (
            "shift key",
            setting(timeline, &some, |c| {
                for curve in c.curves.values_mut() {
                    let key = curve.keys()[0].at;
                    curve.shift_key(key, at % c.length);
                    curve.ease(at % c.length, Ease::Hold);
                }
            }),
        ),
        22 => (
            "through",
            setting(timeline, &some, |c| {
                c.through = (at % 2 == 0).then_some(NodeId(5));
            }),
        ),
        23 => {
            let fps = Fps::ALL[dice.roll(8) as usize];
            ("rate", vec![Change::Fps(fps)])
        }
        24 => {
            let marks = (0..dice.roll(4)).map(|i| Mark {
                at: far + (near * (i + 3)) % 377,
                name: String::new(),
            });
            let range = (far + dice.roll(200), far + dice.roll(400));
            let range = (range.0 < range.1).then_some(range);
            (
                "marks",
                vec![Change::Marks(marks.collect()), Change::Range(range)],
            )
        }
        25 => {
            let line = saying(timeline, row, at, "more");
            let is = timeline.row(row).is_some_and(|r| r.captions.is_some());
            let line = line.filter(|_| is);
            ("say", line.map(|(change, _)| change).into_iter().collect())
        }
        26 => {
            let kind = timeline.row(row).unwrap().kind;
            let beside = timeline.rows.iter().position(|r| r.id == row).unwrap();
            let row = Row::new(RowId(timeline.next()), kind);
            ("add row", vec![Change::AddRow { row, at: beside }])
        }
        27 => {
            let style = Style {
                size: 5000,
                ..Style::default()
            };
            let is = (timeline.row(row)).is_some_and(|r| r.captions.is_some() && !r.locked);
            let style = is.then_some(Change::Captions(row, style));
            ("restyle", style.into_iter().collect())
        }
        28 | 29 | 43 | 44 => commands(dice, timeline, id, &some, at),
        36..=38 => ("ripple", rippled(dice, timeline, (id, end), &some, at)),
        30 => ("trim to", trimming_to(timeline, &some, end, at)),
        31 => ("trim to", trimming_to(timeline, &BTreeSet::new(), end, at)),
        32 => ("nudge", nudging(timeline, &some, near - 250)),
        33 => ("nudge", nudging(timeline, &some, near % 21 - 10)),
        34 | 35 => {
            let next = timeline.find(id).and_then(|(row, clip)| {
                let mut later = row.clips.iter().filter(|c| c.start > clip.start);
                later.next().filter(|next| next.start <= clip.end())
            });
            let by = near - 250;
            let rolled = next.map(|next| rolling(timeline, (id, next.id), by, ten));
            ("roll", rolled.unwrap_or_default())
        }
        39..=42 => ("ramp", ramped(dice, timeline, id)),
        _ => {
            let Row { kind, locked, .. } = *timeline.row(row).unwrap();
            let more = timeline.rows.iter().filter(|r| r.kind == kind).count() > 1;
            let more = more && !locked;
            let gone = more.then_some(Change::RemoveRow(row));
            ("remove row", gone.into_iter().collect())
        }
    }
}

/// A key of the speed put, turned, taken, moved or let go of another way.
fn ramped(dice: &mut Dice, timeline: &Timeline, id: ClipId) -> Vec<Change> {
    let clip = timeline.clip(id).unwrap();
    let on = dice.roll(clip.length);
    let (to, value) = (dice.roll(300), dice.roll(1600) as f32 / 100.0);
    let keys = clip.ramp().map_or(&[][..], |curve| curve.keys());
    let near = keys.get(dice.roll(4) as usize).map_or(on, |key| key.at);
    let kind = dice.roll(5);
    let stays = match kind {
        0 => Some(on),
        1 => Some(to),
        _ => None,
    };
    keying(timeline, id, stays, ten, |clip| {
        let curves = clip.curves.get_mut(&Knob::Speed);
        match kind {
            0 => clip.key(Knob::Speed, clip.start + on),
            1 => curves.into_iter().for_each(|c| c.shift_key(near, to)),
            2 => clip.turn(Knob::Speed, clip.start + near, value),
            3 => clip.unkey(Knob::Speed, clip.start + near),
            _ => {
                let ease = Ease::ALL[(to % 5) as usize];
                curves.into_iter().for_each(|c| c.ease(near, ease));
            }
        }
    })
}

/// The ones that move the rest of a row, and one file for another.
fn commands(
    dice: &mut Dice,
    timeline: &Timeline,
    id: ClipId,
    some: &BTreeSet<ClipId>,
    at: Frames,
) -> (&'static str, Vec<Change>) {
    let (row, clip) = timeline.find(id).unwrap();
    match dice.roll(8) {
        0 | 1 => ("close", closing(timeline, row.id, clip.end() + at % 9)),
        2 => ("extract", extracting(timeline, some)),
        3 => {
            let on = clip.start + at % clip.length;
            let frozen = freezing(timeline, id, on);
            ("freeze", frozen.map_or(Vec::new(), |(changes, _)| changes))
        }
        4 | 5 => {
            let (long, rippling) = (dice.roll(400), dice.roll(2) == 0);
            let mut keys = Automations::new();
            let rippling = rippling.then_some(&mut keys);
            let (then, _) = lasting(timeline, some, |_| long, rippling, ten);
            ("length", ripple::between(timeline, &then))
        }
        6 => ("turn off", turning_off(timeline, some)),
        _ => {
            let source = match dice.roll(4) {
                0 => Source::Picture("assets/other.png".into()),
                1 => Source::Sound("assets/other.ogg".into()),
                _ => Source::Video("assets/b.mp4".into()),
            };
            let shape = Shape {
                seconds: Some(dice.roll(100) as f64 / 10.0),
                ..ten(&source)
            };
            ("replace", replacing(timeline, id, &source, shape))
        }
    }
}

/// The ones that take what comes after them along.
fn rippled(
    dice: &mut Dice,
    timeline: &Timeline,
    (id, end): (ClipId, End),
    some: &BTreeSet<ClipId>,
    at: Frames,
) -> Vec<Change> {
    let (row, clip) = timeline.find(id).unwrap();
    let video = [(Source::Video("assets/b.mp4".into()), ten(&clip.source))];
    let keys = &mut Automations::new();
    match dice.roll(9) {
        0 | 1 => ripple::trimming(timeline, id, end, at, Some(keys), ten),
        2 => ripple::stretching(timeline, id, end, at, Some(keys), ten),
        3 => ripple::removing(timeline, some, Some(keys)),
        4 => ripple::closing(timeline, row.id, clip.end() + at % 9, Some(keys)),
        5 => ripple::placing(timeline, &video, (at, 0), Some(keys)).0,
        6 => ripple::duplicating(timeline, some, Some(keys)).0,
        7 => ripple::replacing(timeline, id, (&video[0].0, video[0].1), Some(keys)),
        _ => {
            let frozen = ripple::freezing(timeline, id, clip.start + at % clip.length, Some(keys));
            frozen.map_or(Vec::new(), |(changes, _)| changes)
        }
    }
}

/// The clips that cross on a row, in pairs.
fn crossing(timeline: &Timeline) -> BTreeSet<(ClipId, ClipId)> {
    let pairs = timeline.rows.iter().flat_map(|row| row.clips.windows(2));
    let over = pairs.filter(|pair| pair[0].end() > pair[1].start);
    over.map(|pair| (pair[0].id, pair[1].id)).collect()
}

/// What a clip plays on a frame: its source, the second of it, and how it is placed.
#[derive(Debug)]
struct Seen {
    source: (Source, Option<NodeId>),
    numbers: [f64; 5],
}

impl PartialEq for Seen {
    fn eq(&self, other: &Self) -> bool {
        let mut pairs = self.numbers.iter().zip(&other.numbers);
        self.source == other.source && pairs.all(|(a, b)| (a - b).abs() < 1e-4)
    }
}

/// What each row plays on `frame`, but where two clips cross.
fn seen(timeline: &Timeline, frame: Frames) -> BTreeMap<RowId, Seen> {
    let one = |row: &Row| {
        let mut on = row.clips.iter().filter(|c| c.holds(frame));
        let (clip, None) = (on.next()?, on.next()) else {
            return None;
        };
        let [x, scale, opacity, left] = KNOBS.map(|k| f64::from(clip.knob(k, frame)));
        let second = clip.second_at(frame, timeline.fps);
        let seen = Seen {
            source: (clip.source.clone(), clip.through),
            numbers: [second, x, scale, opacity, left],
        };
        Some((row.id, seen))
    };
    timeline.rows.iter().filter_map(one).collect()
}

/// How near what a clip plays is worked out, in seconds. What keys come to is right to a
/// thousandth of a frame.
fn near(clip: &Clip) -> f64 {
    if clip.ramp().is_some() { 1e-4 } else { 1e-6 }
}

/// The rows with their seconds to a billionth, which is as near as a file keeps them.
fn rounded(timeline: &Timeline) -> Vec<Row> {
    let mut rows = timeline.rows.clone();
    for clip in rows.iter_mut().flat_map(|row| &mut row.clips) {
        clip.from = (clip.from * 1e9).round() / 1e9;
        clip.speed = (clip.speed * 1e9).round() / 1e9;
    }
    rows
}

/// The row each clip is on.
fn seats(timeline: &Timeline) -> BTreeMap<ClipId, RowId> {
    let of = |row: &Row| {
        let id = row.id;
        row.clips
            .iter()
            .map(move |c| (c.id, id))
            .collect::<Vec<_>>()
    };
    timeline.rows.iter().flat_map(of).collect()
}

#[test]
fn any_run_of_edits_leaves_a_timeline_and_does_only_what_it_says() {
    for seed in 0..60 {
        // Half of them an hour in.
        let far = if seed % 2 == 0 { 0 } else { 107_892 };
        let (mut dice, mut locks) = (Dice(seed * 7919 + 1), Dice(seed * 4243 + 9));
        let mut timeline = Timeline::default();
        // At another rate a clip may end part of a frame past what its file has.
        let mut rated = false;
        for step in 0..150 {
            // Now and then a row is locked, or let go of.
            if locks.roll(20) == 0 {
                let rows: Vec<RowId> = timeline.rows.iter().map(|r| r.id).collect();
                let row = locks.one(&rows).unwrap();
                let lock = Change::Lock(row, locks.roll(3) == 0);
                timeline = timeline.apply(&[lock]).unwrap();
            }
            let (name, changes) = edit(&mut dice, &timeline, far);
            let at = || format!("seed {seed} step {step}, {name}");
            let after = match timeline.apply(&changes) {
                Ok(after) => after,
                Err(fault) => panic!("{}: {fault:?}\n{changes:#?}\n{:#?}", at(), timeline.rows),
            };
            after.check().unwrap();
            rated |= name == "rate";

            // It comes back from its file as it was.
            let text = serde_json::to_string(&after).unwrap();
            let read: Timeline = serde_json::from_str(&text).unwrap();
            assert_eq!(rounded(&read), rounded(&after), "{}", at());
            assert_eq!((&read.marks, read.range), (&after.marks, after.range));
            assert_eq!(read.next(), after.next(), "{}", at());

            for clip in after.clips() {
                assert!(clip.fade.0 + clip.fade.1 <= clip.length, "{}", at());
                assert!(clip.fade.0 >= 0 && clip.fade.1 >= 0, "{}", at());
                for (knob, curve) in &clip.curves {
                    assert!(!clip.knobs.contains_key(knob), "{}: one place", at());
                    let keys = curve.keys();
                    assert!(!keys.is_empty() && keys.is_sorted_by(|a, b| a.at < b.at));
                }
                let used = clip.id.0.max(clip.link.unwrap_or(0));
                assert!(used < after.next(), "{}", at());
                if clip.source.is_timed() && !rated {
                    let last = clip.second_at(clip.end() - 1, after.fps);
                    let (low, high) = (clip.from.min(last), clip.from.max(last));
                    let near = near(clip);
                    let is = low > -near && high < 10.0 + near;
                    assert!(is, "{}: plays {low} to {high}", at());
                }
            }
            for row in after.rows.iter().filter(|r| r.captions.is_some()) {
                let words = |c: &Clip| matches!(c.source, Source::Text(_));
                assert!(row.clips.iter().all(words), "{}: among captions", at());
            }

            // What is on a locked row stays, and only the length of a frame moves it.
            let fixed = timeline.rows.iter().filter(|row| row.locked);
            for row in fixed.filter(|_| name != "rate") {
                assert_eq!(after.row(row.id), Some(row), "{}: locked", at());
            }

            let (was, is) = (seats(&timeline), seats(&after));
            let stays = [
                "trim", "trim to", "stretch", "cut", "slip", "fade", "close", "nudge", "roll",
                "freeze", "speed", "ramp", "length",
            ];
            if stays.contains(&name) {
                for (id, row) in &was {
                    assert_eq!(is.get(id), Some(row), "{}: on another row", at());
                }
            }
            // None runs into another. The half after a frozen frame crosses what its clip did.
            if matches!(name, "close" | "nudge" | "freeze" | "length") {
                let (then, now) = (crossing(&timeline), crossing(&after));
                let new = now.difference(&then).next();
                assert!(now.len() <= then.len(), "{}: {now:?}", at());
                assert!(new.is_none() || name == "freeze", "{}: {new:?}", at());
            }
            // A new clip crosses none that was there, and copies only what they did.
            if matches!(name, "place" | "video" | "paste") {
                let mut new = crossing(&after);
                new.retain(|pair| !crossing(&timeline).contains(pair));
                let old = |id: &ClipId| timeline.clip(*id).is_some();
                let over = new.iter().find(|(a, b)| old(a) || old(b));
                assert!(over.is_none(), "{}: {over:?}", at());
            }
            // What is on a frame before and after shows the same of its source there.
            if matches!(name, "trim" | "trim to" | "roll") {
                for clip in timeline.clips() {
                    let now = after.clip(clip.id).unwrap();
                    let both = clip.start.max(now.start)..clip.end().min(now.end());
                    for frame in [both.start, both.end - 1] {
                        let second = |c: &Clip| c.second_at(frame, timeline.fps);
                        let off = (second(clip) - second(now)).abs();
                        assert!(off < near(clip), "{}: by {off}", at());
                    }
                }
            }
            if name == "cut" {
                for frame in far..far + 600 {
                    let (was, is) = (seen(&timeline, frame), seen(&after, frame));
                    for (row, one) in &was {
                        assert_eq!(is.get(row), Some(one), "{}: frame {frame}", at());
                    }
                }
            }
            // A drag back to where it began leaves it as it was.
            if matches!(name, "move" | "trim" | "stretch" | "slip" | "fade") {
                let ids: BTreeSet<ClipId> = was.keys().copied().collect();
                let back = after.apply(&restating(&after, &timeline, &ids)).unwrap();
                assert_eq!(back.rows, timeline.rows, "{}: put back", at());
            }
            timeline = after;
        }
    }
}

/// Pictures on one row with a gap between each two, and the sound of each linked to it.
fn long(count: u32) -> Timeline {
    let mut rows = [
        Row::new(RowId(1), RowKind::Picture),
        Row::new(RowId(2), RowKind::Sound),
    ];
    for i in 0..count {
        let start = Frames::from(i) * 50;
        for (row, source) in rows.iter_mut().zip([
            Source::Video("assets/a.mp4".into()),
            Source::Sound("assets/a.mp4".into()),
        ]) {
            let id = 1000 + i * 2 + row.id.0;
            let mut clip = Clip::new(ClipId(id), source, start, 46);
            clip.link = Some(1_000_000 + i);
            row.clips.push(clip);
        }
    }
    let new = Timeline::default();
    let gone = new.rows.iter().map(|row| Change::RemoveRow(row.id));
    let rows = rows.into_iter().map(|row| Change::AddRow {
        row,
        at: usize::MAX,
    });
    new.apply(&gone.chain(rows).collect::<Vec<_>>()).unwrap()
}

/// **A long selection costs about as much more as there is more of it**: each clip is not looked
/// for among all the others. The times are far over what these take and far under what they take
/// where each is.
#[test]
fn a_drag_of_a_long_selection_keeps_up() {
    let quickest = |mut what: Box<dyn FnMut()>| {
        let took = (0..5).map(|_| {
            let from = std::time::Instant::now();
            what();
            from.elapsed().as_millis()
        });
        took.min().unwrap()
    };
    let film = long(10_000);
    let all: BTreeSet<ClipId> = film.clips().map(|c| c.id).collect();
    let changes = moving(&film, &all, ClipId(1001), 7, 0);
    assert_eq!(changes.len(), 20_000);
    let applied = {
        let film = film.clone();
        quickest(Box::new(move || drop(film.apply(&changes).unwrap())))
    };
    assert!(applied < 300, "{applied} ms to apply");

    let rippled = quickest(Box::new(move || {
        let shape = |_: &Source| Shape::default();
        drop(ripple::trimming(
            &film,
            ClipId(1001),
            End::Finish,
            30,
            Some(&mut Automations::new()),
            shape,
        ));
    }));
    assert!(rippled < 700, "{rippled} ms to ripple");
}
