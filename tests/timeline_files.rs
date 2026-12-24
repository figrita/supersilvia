// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layer 1: a timeline out of a file somebody or something has been at. It loads as one a
//! timeline may be, or it is refused; nothing in it stops the app.

use serde_json::{Value, json};
use std::collections::BTreeSet;
use supersilvia::timeline::edit::{Change, Lifted, catches, cutting, moving, placing};
use supersilvia::timeline::edit::{keying, setting, stretching, trimming};
use supersilvia::timeline::words::{Caption, Style, captioning, written};
use supersilvia::timeline::{End, Fps, Shape, Source, Timeline};

/// A timeline with a bit of everything on it, as its file has it.
fn saved() -> Value {
    let style = serde_json::to_value(Style::captions()).unwrap();
    let clip = |id: u32, start: i64, source: Value| {
        json!({"id": id, "source": source, "start": start, "length": 60, "from": 1.0,
            "speed": 1.0, "fade": [5, 5], "link": 90, "knobs": {"x": 0.25},
            "curves": {"scale": [{"at": 3, "value": 1.0}, {"at": 9, "value": 2.0}]}})
    };
    json!({
        "frame": [1920, 1080],
        "fps": "30000/1001",
        "rows": [
            {"id": 7, "kind": "picture", "clips": [
                clip(20, 10, json!({"text": {"text": "one"}})),
                clip(21, 70, json!({"text": {"text": "two"}})),
            ], "captions": style},
            {"id": 1, "kind": "picture", "clips": [
                clip(10, 0, json!({"video": "assets/a.mp4"})),
                clip(11, 50, json!({"video": "assets/b.mp4"})),
                clip(14, 140, json!({"color": {"color": "#ff8000ff", "to": "#00000000", "turn": 125}})),
                clip(12, 200, json!({"output": 3})),
            ]},
            {"id": 2, "kind": "sound", "clips": [clip(13, 0, json!({"sound": "assets/a.mp4"}))]},
        ],
        "marks": [{"at": 30, "name": "drop"}, {"at": 90}],
        "range": [10, 100],
        "used": 90,
    })
}

fn load(file: &Value) -> Result<Timeline, String> {
    serde_json::from_str(&file.to_string()).map_err(|error| error.to_string())
}

/// `saved` with the part of it at `at` something else.
fn with(at: &str, to: Value) -> Value {
    let mut file = saved();
    *file.pointer_mut(at).unwrap_or_else(|| panic!("no {at}")) = to;
    file
}

/// What a person would do next, none of which may stop the app.
fn used(timeline: &Timeline) {
    let ten = |_: &Source| Shape {
        seconds: Some(10.0),
        ..Shape::default()
    };
    let try_out = |changes: Vec<Change>| {
        if let Ok(after) = timeline.apply(&changes) {
            after.check().unwrap();
        }
    };
    let (from, to) = timeline.span();
    assert!(0 <= from && from <= to, "{from} to {to}");
    assert!(timeline.marks.is_sorted_by_key(|m| m.at));
    for row in &timeline.rows {
        let _ = written(&timeline.captions(row.id));
    }
    let ids: Vec<_> = timeline.clips().map(|c| c.id).collect();
    for id in ids {
        let set = BTreeSet::from([id]);
        let clip = timeline.clip(id).unwrap();
        for at in [clip.start, clip.end() - 1, clip.start + clip.length / 2] {
            let _ = clip.second_at(at, timeline.fps);
            let _ = timeline
                .rows
                .iter()
                .filter(|r| r.showing(at).is_some())
                .count();
            try_out(cutting(timeline, &set, at));
            try_out(trimming(timeline, id, End::Start, at, ten));
            try_out(trimming(timeline, id, End::Finish, at, ten));
            try_out(stretching(timeline, id, End::Finish, at, ten));
            try_out(setting(timeline, &set, |c| {
                c.key(supersilvia::timeline::Knob::X, at);
            }));
            try_out(Lifted::of(timeline, &set).pasted(timeline, at).0);
        }
        try_out(moving(timeline, &set, id, 40, 1));
        try_out(moving(timeline, &set, id, -40, -1));
        try_out(keying(timeline, id, None, ten, |c| c.speed = 0.1));
        let _ = catches(timeline, &set, 5);
    }
    let video = Source::Video("assets/a.mp4".into());
    let media = [(video.clone(), ten(&video))];
    try_out(placing(timeline, &media, 0, 0).0);
    try_out(placing(timeline, &media, timeline.end(), 0).0);
    for fps in Fps::ALL {
        try_out(vec![Change::Fps(fps)]);
    }
    let line = Caption {
        from: 1.0,
        to: 2.0,
        text: "line".into(),
    };
    try_out(captioning(timeline, &[line]).0);
}

#[test]
fn a_file_as_it_was_saved_loads_and_works() {
    used(&load(&saved()).unwrap());
}

/// Every number in the file, each in turn made one nobody would write.
#[test]
fn no_number_in_a_file_stops_the_app() {
    let numbers = [
        json!(-1),
        json!(0),
        json!(-5000),
        json!(i64::MAX),
        json!(i64::MIN),
        json!(i64::MAX / 2 + 1),
        json!(u32::MAX),
        json!(u32::MAX - 1),
        json!(1e300),
        json!(-1e300),
        json!(1e-300),
        json!(null),
    ];
    let mut paths = Vec::new();
    numbered(&saved(), String::new(), &mut paths);
    assert!(paths.len() > 60, "{}", paths.len());
    let mut stopped = Vec::new();
    for path in &paths {
        for number in &numbers {
            let file = with(path, number.clone());
            let run = std::panic::catch_unwind(|| {
                if let Ok(timeline) = load(&file) {
                    timeline.check().unwrap();
                    used(&timeline);
                }
            });
            if run.is_err() {
                stopped.push(format!("{path} = {number}"));
            }
        }
    }
    assert!(stopped.is_empty(), "{stopped:#?}");
}

/// What can be put right is, and the rest is refused.
#[test]
fn a_file_out_of_order_is_put_in_order() {
    let mut file = saved();
    let clips = file.pointer_mut("/rows/1/clips").unwrap();
    clips.as_array_mut().unwrap().reverse();
    file["marks"] = json!([{"at": 90}, {"at": -4}, {"at": 30, "name": "drop"}]);
    assert_eq!(load(&file), load(&saved()));

    let ranges = [json!([-5, -2]), json!([100, 10]), json!([-5, 20])];
    for range in ranges {
        let timeline = load(&with("/range", range)).unwrap();
        assert_eq!(timeline.span(), (0, 260));
    }
    let over = with("/rows/1/clips/1/length", json!(5));
    assert_eq!(
        load(&over),
        Err("there is no room for the clip there".into())
    );
}

/// Where every number of `value` is.
fn numbered(value: &Value, at: String, out: &mut Vec<String>) {
    match value {
        Value::Number(_) => out.push(at),
        Value::Array(all) => {
            for (i, one) in all.iter().enumerate() {
                numbered(one, format!("{at}/{i}"), out);
            }
        }
        Value::Object(all) => {
            for (key, one) in all {
                numbered(one, format!("{at}/{key}"), out);
            }
        }
        _ => {}
    }
}
