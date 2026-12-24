// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a recorded voice goes down.

use super::Change;
use crate::timeline::{Clip, ClipId, Frames, Row, RowId, RowKind, Source, Timeline};

/// What a row of voices is called. A second one is `Voice 2`.
const NAME: &str = "Voice";

/// Which row of voices this name is of, where it is of one.
fn number(name: &str) -> Option<u32> {
    match name.strip_prefix(NAME)? {
        "" => Some(1),
        rest => rest.strip_prefix(' ')?.parse().ok(),
    }
}

/// Put `voice` down over `length` frames from `start`, its first frame `from` seconds into it: on
/// the first row of voices that is on and not locked and has room for all of it, or else on a new one behind the
/// last. The answer has the clip it is, linked to nothing.
pub fn voicing(
    timeline: &Timeline,
    voice: Source,
    (start, length): (Frames, Frames),
    from: f64,
) -> (Vec<Change>, ClipId) {
    let id = ClipId(timeline.next());
    let mut clip = Clip::new(id, voice, start, length.max(1));
    clip.from = from.max(0.0);
    let sounds = || (timeline.rows.iter().enumerate()).filter(|(_, r)| r.kind == RowKind::Sound);
    let voices = || sounds().filter(|(_, row)| number(&row.name).is_some());
    let free = |row: &Row| {
        let mut clips = row.clips.iter();
        !row.off && !row.locked && clips.all(|c| c.end() <= clip.start || clip.end() <= c.start)
    };
    if let Some((_, row)) = voices().find(|(_, row)| free(row)) {
        return (vec![Change::Put { row: row.id, clip }], id);
    }
    let last = voices().next_back().or_else(|| sounds().next_back());
    let taken = voices().filter_map(|(_, row)| number(&row.name)).max();
    let mut row = Row::new(RowId(id.0 + 1), RowKind::Sound);
    row.name = match taken {
        Some(taken) => format!("{NAME} {}", taken + 1),
        None => NAME.to_owned(),
    };
    row.clips.push(clip);
    let at = last.map_or(timeline.rows.len(), |(at, _)| at + 1);
    (vec![Change::AddRow { row, at }], id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(timeline: &Timeline, start: Frames, length: Frames) -> Timeline {
        let voice = Source::Sound("assets/Voice 1.wav".to_owned());
        let (changes, id) = voicing(timeline, voice, (start, length), 0.25);
        let after = timeline.apply(&changes).unwrap();
        let clip = after.clip(id).unwrap();
        assert_eq!((clip.start, clip.length), (start, length));
        assert_eq!((clip.from, clip.link), (0.25, None));
        after
    }

    /// Each row of sounds: what it is called, and where its clips are.
    fn rows(timeline: &Timeline) -> Vec<(String, Vec<(Frames, Frames)>)> {
        let sounds = timeline.rows.iter().filter(|r| r.kind == RowKind::Sound);
        let clips = |row: &Row| row.clips.iter().map(|c| (c.start, c.end())).collect();
        sounds
            .map(|row| (timeline.row_name(row.id), clips(row)))
            .collect()
    }

    #[test]
    fn a_voice_has_a_row_and_the_next_where_there_is_something() {
        let timeline = Timeline {
            rows: vec![
                Row::new(RowId(1), RowKind::Picture),
                Row::new(RowId(2), RowKind::Sound),
            ],
            used: 2,
            ..Timeline::default()
        };
        let one = said(&timeline, 10, 20);
        let sound = ("Sound 1".to_owned(), vec![]);
        let voice = |clips: &[_]| ("Voice".to_owned(), clips.to_vec());
        assert_eq!(rows(&one), [sound.clone(), voice(&[(10, 30)])]);
        // What meets it and is not over it is beside it.
        let two = said(&said(&one, 30, 5), 40, 5);
        let all = voice(&[(10, 30), (30, 35), (40, 45)]);
        assert_eq!(rows(&two), [sound.clone(), all.clone()]);
        // One frame over what is there, it is on the next.
        let three = said(&two, 35, 6);
        let second = ("Voice 2".to_owned(), vec![(35, 41)]);
        assert_eq!(rows(&three), [sound, all, second]);
    }

    #[test]
    fn a_voice_is_not_put_where_it_would_not_be_heard() {
        let mut quiet = Row::new(RowId(1), RowKind::Sound);
        quiet.name = "Voice".to_owned();
        quiet.off = true;
        let mut other = Row::new(RowId(2), RowKind::Sound);
        other.name = "Voices of others".to_owned();
        let timeline = Timeline {
            rows: vec![quiet, other],
            used: 2,
            ..Timeline::default()
        };
        let after = said(&timeline, 0, 5);
        let names: Vec<String> = rows(&after).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["Voice", "Voice 2", "Voices of others"]);
    }
}
