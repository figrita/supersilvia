// SPDX-License-Identifier: AGPL-3.0-or-later

//! The notes of a MIDI file, a row for each of its tracks.
//!
//! **A note is where it is in beats**, and a beat is as long as the timeline says it is, so what is
//! read is on the timeline's grid whatever tempo the file was made at. The file's own tempo is its
//! first, and what it does after that, its instruments and its pedals are left out.

use super::grid::TEMPOS;
use super::notes::{Note, NoteId, Notes};

/// The most notes of a file that are read: several times those of a symphony.
const MOST: usize = 200_000;

/// What such a file ends in.
pub const FILES: [&str; 2] = ["mid", "midi"];

/// What a file holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Song {
    /// In beats a minute, where the file says and a timeline can have it.
    pub tempo: Option<f32>,
    /// Each part that has notes.
    parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq)]
struct Part {
    name: String,
    /// With their moments in beats.
    notes: Vec<Note>,
}

/// What is left to read of a file, or of a part of it. `None` is past its end.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, many: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(many)?;
        self.0 = rest;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    /// A number most of which are small: seven bits a byte, and the eighth says that there are more.
    fn number(&mut self) -> Option<usize> {
        let mut number = 0;
        for _ in 0..4 {
            let byte = self.byte()?;
            number = number << 7 | usize::from(byte & 0x7f);
            if byte < 0x80 {
                return Some(number);
            }
        }
        None
    }

    /// The next piece of a file: its four letters, and what is in it. One cut short is as long as
    /// there is.
    fn piece(&mut self) -> Option<(&'a [u8], Bytes<'a>)> {
        let is = self.take(4)?;
        let long = u32::from_be_bytes(self.take(4)?.try_into().ok()?) as usize;
        Some((is, Bytes(self.take(long.min(self.0.len()))?)))
    }
}

/// Read a file, or say what is wrong with it.
pub fn read(bytes: &[u8]) -> Result<Song, &'static str> {
    const NONE: &str = "is not a MIDI file";
    let mut file = Bytes(bytes);
    let (is, head) = file.piece().ok_or(NONE)?;
    let &[_, _, _, _, high, low, ..] = head.0 else {
        return Err(NONE);
    };
    if is != b"MThd" {
        return Err(NONE);
    }
    let beat = u16::from_be_bytes([high, low]);
    if beat == 0 || beat >= 0x8000 {
        return Err("counts in frames of film and not in beats");
    }
    let mut song = Song {
        tempo: None,
        parts: Vec::new(),
    };
    while let Some((is, track)) = file.piece() {
        if is == b"MTrk" {
            song.track(track, f64::from(beat));
        }
        if song
            .parts
            .iter()
            .map(|part| part.notes.len())
            .sum::<usize>()
            > MOST
        {
            return Err("has more than 200 000 notes in it");
        }
    }
    if song.parts.is_empty() {
        return Err("has no notes in it");
    }
    Ok(song)
}

impl Song {
    /// Take in a track, as far as it can be read. One that has several channels, as a file of one
    /// track has, is a part for each.
    fn track(&mut self, mut track: Bytes<'_>, beat: f64) {
        let mut name = String::new();
        let mut channels: [Vec<Note>; 16] = std::array::from_fn(|_| Vec::new());
        let mut held: Vec<Held> = Vec::new();
        let (mut ticks, mut status) = (0_u64, 0);
        while let Some((after, event)) = event(&mut track, &mut status) {
            ticks += after as u64;
            let at = ticks as f64 / beat;
            match event {
                Event::Name(said) if name.is_empty() => {
                    String::from_utf8_lossy(said).trim().clone_into(&mut name);
                }
                Event::Tempo(micros) if micros > 0 && self.tempo.is_none() => {
                    let tempo = (60e6 / f64::from(micros)) as f32;
                    let is = TEMPOS.0..=TEMPOS.1;
                    // To a hundredth: a file counts in whole millionths of a second.
                    self.tempo = Some((tempo * 100.0).round() / 100.0).filter(|t| is.contains(t));
                }
                Event::Note(channel, key, velocity) => {
                    let notes = &mut channels[channel];
                    let mut same = held.iter();
                    let same = same.position(|on| on.channel == channel && on.key == key);
                    let mut owed = 0;
                    if let Some(i) = same {
                        let on = &mut held[i];
                        let note = &mut notes[on.place];
                        if velocity == 0 || !on.is_let_go {
                            note.long = at - note.at;
                        }
                        on.is_let_go = true;
                        on.owed -= usize::from(velocity == 0);
                        owed = on.owed;
                        if velocity > 0 || owed == 0 {
                            held.swap_remove(i);
                        }
                    }
                    if velocity > 0 {
                        held.push(Held {
                            channel,
                            key,
                            place: notes.len(),
                            owed: owed + 1,
                            is_let_go: false,
                        });
                        notes.push(Note {
                            id: NoteId::default(),
                            at,
                            long: 0.0,
                            key,
                            velocity: f32::from(velocity) / 127.0,
                        });
                    }
                }
                Event::End => break,
                _ => {}
            }
        }
        for on in held.into_iter().filter(|on| !on.is_let_go) {
            let note = &mut channels[on.channel][on.place];
            note.long = ticks as f64 / beat - note.at;
        }
        let several = channels.iter().filter(|notes| !notes.is_empty()).count() > 1;
        for (channel, notes) in channels.into_iter().enumerate() {
            if !notes.is_empty() {
                let name = match (several, name.is_empty()) {
                    (true, _) => format!("{name} {}", channel + 1).trim_start().to_owned(),
                    (false, true) => format!("Track {}", self.parts.len() + 1),
                    (false, false) => name.clone(),
                };
                self.parts.push(Part { name, notes });
            }
        }
    }

    /// A row for each part, where a beat is this many seconds.
    pub fn rows(self, beat: f64) -> Vec<Notes> {
        let parts = self.parts.into_iter();
        let rows = parts.map(|part| {
            let mut row = Notes::new(part.name);
            let notes = part.notes.into_iter().map(|note| Note {
                at: note.at * beat,
                long: note.long * beat,
                ..note
            });
            row.put(notes.collect());
            row
        });
        rows.collect()
    }
}

/// A key of a channel that is down.
///
/// **One that is struck again before it is let go of comes up twice**, and the first of those is the
/// end of the note before: the last note of it goes on until as many ends as beginnings have come. In a
/// file that leaves one out, it is as long as to the last there was.
struct Held {
    channel: usize,
    key: u8,
    /// Which of its channel's notes it plays.
    place: usize,
    /// How many ends are still to come.
    owed: usize,
    /// One has come since that note began.
    is_let_go: bool,
}

enum Event<'a> {
    Name(&'a [u8]),
    /// In millionths of a second to a beat.
    Tempo(u32),
    /// The channel, the key and how hard, 0 where it is let go.
    Note(usize, u8, u8),
    End,
    Other,
}

/// The next thing in a track, and how long after the last it is. `status` is what kind that was,
/// which one like it leaves out.
fn event<'a>(track: &mut Bytes<'a>, status: &mut u8) -> Option<(usize, Event<'a>)> {
    let after = track.number()?;
    let first = *track.0.first()?;
    if first >= 0x80 {
        track.byte();
        if first < 0xf0 {
            *status = first;
        }
    }
    let is = if first >= 0x80 { first } else { *status };
    let event = match is {
        0xff => {
            let what = track.byte()?;
            let long = track.number()?;
            match (what, track.take(long)?) {
                (0x2f, _) => Event::End,
                (0x03, name) => Event::Name(name),
                (0x51, &[a, b, c]) => Event::Tempo(u32::from_be_bytes([0, a, b, c])),
                _ => Event::Other,
            }
        }
        0xf0 | 0xf7 => {
            let long = track.number()?;
            track.take(long)?;
            Event::Other
        }
        0x80..=0x9f => {
            let (key, velocity) = (track.byte()? & 0x7f, track.byte()? & 0x7f);
            let velocity = if is < 0x90 { 0 } else { velocity };
            Event::Note(usize::from(is & 0xf), key, velocity)
        }
        0xc0..=0xdf => {
            track.byte()?;
            Event::Other
        }
        0xa0..=0xef => {
            track.take(2)?;
            Event::Other
        }
        _ => return None,
    };
    Some((after, event))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(is: [u8; 4], what: &[u8]) -> Vec<u8> {
        let long = (what.len() as u32).to_be_bytes();
        [&is[..], &long[..], what].concat()
    }

    fn file(tracks: &[&[u8]]) -> Vec<u8> {
        let head = [0, 1, 0, tracks.len() as u8, 0, 96];
        let mut file = piece(*b"MThd", &head);
        for track in tracks {
            file.extend(piece(*b"MTrk", track));
        }
        file
    }

    fn is(row: &Notes) -> Vec<(f64, f64, u8)> {
        let near = |x: f64| (x * 1e6).round() / 1e6;
        let notes = row.notes().iter();
        notes.map(|n| (near(n.at), near(n.long), n.key)).collect()
    }

    /// The tempo is on a track with no notes, as most have it. The second has a name, a chord whose
    /// kind is said once, an end that is a note with no force, and a wait of two bytes.
    #[test]
    fn a_track_with_notes_is_a_row() {
        let tempo = [0, 0xff, 0x51, 3, 0x07, 0xa1, 0x20, 0, 0xff, 0x2f, 0];
        let keys = [
            0, 0xff, 0x03, 4, b'K', b'e', b'y', b's', //
            0, 0xb0, 64, 127, 0, 0xc0, 5, // a pedal and an instrument
            0, 0x90, 60, 127, 0, 64, 64, // a chord
            96, 60, 0, // a beat on, its lower note ends
            0x81, 0x40, 0x80, 64, 0, // two more, and so does the other
            0, 0xf0, 2, 1, 0xf7, // something of a maker's own
            48, 0x90, 67, 100, 96, 0xff, 0x2f, 0, // one held to the end
        ];
        let song = read(&file(&[&tempo, &keys])).unwrap();
        assert_eq!(song.tempo, Some(120.0));
        let rows = song.rows(0.5);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Keys");
        let told = [(0.0, 0.5, 60), (0.0, 1.5, 64), (1.75, 0.5, 67)];
        assert_eq!(is(&rows[0]), told);
        assert_eq!(rows[0].notes()[0].velocity, 1.0);
    }

    #[test]
    fn a_track_of_several_channels_is_a_row_for_each() {
        let both = [
            0, 0x90, 60, 100, 0, 0x99, 36, 100, 48, 0x80, 60, 0, 0, 0x89, 36, 0,
        ];
        let rows = read(&file(&[&both])).unwrap().rows(1.0);
        let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["1", "10"]);
        assert_eq!(is(&rows[1]), [(0.0, 0.5, 36)]);
    }

    /// A key struck again while it is held ends the note before, whose own end is not the new one's,
    /// at one moment with it or after. An end that never comes is the last there was.
    #[test]
    fn a_key_struck_while_it_is_held_is_a_note_of_its_own() {
        let on = [0, 0x90, 60, 100];
        let twice = |more: &[u8]| {
            let track = [&on[..], more].concat();
            is(&read(&file(&[&track])).unwrap().rows(1.0)[0])
        };
        let at_once = twice(&[96, 60, 100, 0, 60, 0, 96, 60, 0]);
        assert_eq!(at_once, [(0.0, 1.0, 60), (1.0, 1.0, 60)]);
        let over = twice(&[48, 60, 100, 48, 60, 0, 96, 60, 0]);
        assert_eq!(over, [(0.0, 0.5, 60), (0.5, 1.5, 60)]);
        let one_short = twice(&[48, 60, 100, 48, 60, 0, 96, 60, 100, 96, 60, 0, 96, 1, 0]);
        let told = [(0.0, 0.5, 60), (0.5, 0.5, 60), (2.0, 1.0, 60)];
        assert_eq!(one_short, told);
    }

    #[test]
    fn a_file_of_far_too_many_notes_is_refused() {
        let song = |many: usize| {
            let first = [0, 0x90, 60, 100];
            let more = (1..many).flat_map(|i| [1, (i % 128) as u8, 100]);
            read(&file(&[&first
                .into_iter()
                .chain(more)
                .collect::<Vec<u8>>()]))
        };
        assert_eq!(song(MOST).unwrap().rows(1.0)[0].notes().len(), MOST);
        assert!(song(MOST + 1).unwrap_err().contains("notes"));
    }

    /// Any bytes at all are read or refused, and a file cut short is what there is of it.
    #[test]
    fn a_file_that_is_broken_breaks_nothing() {
        let whole = file(&[&[0, 0x90, 60, 100, 96, 0x90, 62, 100, 96, 62, 0]]);
        for end in 0..whole.len() {
            let _ = read(&whole[..end]);
        }
        let cut = read(&whole[..whole.len() - 3]).unwrap().rows(1.0);
        assert_eq!(cut[0].notes().len(), 2);
        assert!(read(b"RIFF....").is_err());
        let mut film = whole.clone();
        film[12] = 0xe7;
        assert!(read(&film).unwrap_err().contains("frames"));
        let mut seed = 7_u32;
        for _ in 0..2000 {
            let mut noise = whole.clone();
            for _ in 0..4 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = 14 + (seed >> 8) as usize % (noise.len() - 14);
                noise[at] = (seed >> 24) as u8;
            }
            let _ = read(&noise).map(|song| song.rows(0.5));
        }
    }
}
