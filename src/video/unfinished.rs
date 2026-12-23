// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is whole of a recording that never finished.
//!
//! A recording is written in pieces a second long, each its pictures and then the box that
//! places them, the first a `moov` and the rest a `moof` each, so a file cut anywhere plays up
//! to its last whole piece. Closing it puts one index at the end and turns everything before
//! into a single `mdat`, by writing over the head of the first pictures and the name of the first
//! `moov`, which is an ordinary MP4. A disk that fills during the close leaves neither: the pieces
//! are hidden and the index is not there. So the [`first`] piece's boxes are read before a close,
//! and [`cut`] puts them back and ends the file after its last whole piece.
//!
//! A file with sound has a second track, whose encoder starts with a lead that is not in the
//! show. [`skip_lead`] writes into a whole file's index that it is to be passed over.

use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;

/// The bytes of a file's first piece that a close writes over, and where each run of them goes:
/// the head of every box up to the first `moov`, and all of that.
pub(super) type First = Vec<(u64, Vec<u8>)>;

/// The first piece's boxes in the file at `path`, to give [`cut`] should the close that follows
/// fail. Empty where that piece is not whole.
pub(super) fn first(path: &Path) -> First {
    let read = || -> io::Result<First> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let (mut at, mut boxes) = (0, Vec::new());
        while let Some((name, next)) = next_box(&mut file, at, len)? {
            let last = &name == b"moov";
            let bytes = if last { next - at } else { HEAD.min(next - at) };
            boxes.push((at, bytes_at(&mut file, at, bytes)?));
            if last {
                return Ok(boxes);
            }
            at = next;
        }
        Ok(Vec::new())
    };
    read().unwrap_or_default()
}

/// Put `first` back, where a close was begun, end the file after its last whole piece, and count
/// the pictures in it. `None` where there is no whole piece.
///
/// # Errors
/// The file could not be read or written.
pub(super) fn cut(path: &Path, first: &First) -> io::Result<Option<u64>> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    for (at, bytes) in first {
        file.seek(SeekFrom::Start(*at))?;
        file.write_all(bytes)?;
    }
    let len = file.metadata()?.len();
    let Some((end, pictures)) = whole(&mut file, len)? else {
        return Ok(None);
    };
    file.set_len(end)?;
    Ok(Some(pictures))
}

/// The length of a box's head with its size written the long way.
const HEAD: u64 = 16;

fn bytes_at(file: &mut File, at: u64, len: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(at))?;
    file.take(len).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The name of the box at `at` in a file `len` long, and where it ends. `None` past the last
/// whole box, where a piece still being written says its size is zero.
fn next_box(file: &mut File, at: u64, len: u64) -> io::Result<Option<([u8; 4], u64)>> {
    let head = bytes_at(file, at, HEAD)?;
    let (Some(short), Some(name)) = (four(&head, 0), head.get(4..8)) else {
        return Ok(None);
    };
    let size = match (short, four(&head, 8), four(&head, 12)) {
        (1, Some(high), Some(low)) => u64::from(high) << 32 | u64::from(low),
        _ => u64::from(short),
    };
    let mut tag = [0; 4];
    tag.copy_from_slice(name);
    Ok(at
        .checked_add(size)
        .filter(|next| size >= 8 && *next <= len)
        .map(|next| (tag, next)))
}

fn four(bytes: &[u8], at: usize) -> Option<u32> {
    let mut four = [0; 4];
    four.copy_from_slice(bytes.get(at..at + 4)?);
    Some(u32::from_be_bytes(four))
}

/// Where the last whole piece of a file `len` long ends, after the last box that places
/// samples, and how many pictures are placed. A second `moov` is a close's index and no piece.
///
/// The pictures are the first track's, the one the muxer was given first; a sound's samples are
/// placed by boxes of the same names in pieces of its own.
fn whole(file: &mut File, len: u64) -> io::Result<Option<(u64, u64)>> {
    let (mut at, mut found, mut pictures) = (0, None, None);
    while let Some((name, next)) = next_box(file, at, len)? {
        let placed = match (&name, found) {
            (b"moov", None) => {
                let moov = bytes_at(file, at + 8, next - at - 8)?;
                let track = boxes(&moov, *b"trak").next().unwrap_or_default();
                pictures = track_of(track);
                let table = within(track, &[b"mdia", b"minf", b"stbl", b"stsz"]);
                Some(table.and_then(|t| four(t, 8)).map_or(0, u64::from))
            }
            (b"moof", Some((_, before))) => {
                let moof = bytes_at(file, at + 8, next - at - 8)?;
                let run = boxes(&moof, *b"traf")
                    .filter(|traf| {
                        let track = within(traf, &[b"tfhd"]).and_then(|t| four(t, 4));
                        pictures.is_none() || track.is_none() || track == pictures
                    })
                    .filter_map(|traf| four(within(traf, &[b"trun"])?, 4))
                    .map(u64::from)
                    .sum::<u64>();
                Some(before + run)
            }
            _ => None,
        };
        if let Some(placed) = placed {
            found = Some((next, placed));
        }
        at = next;
    }
    Ok(found)
}

/// The insides of every box called `name` directly in `body`.
fn boxes(body: &[u8], name: [u8; 4]) -> impl Iterator<Item = &[u8]> {
    spans(body)
        .filter(move |(tag, _)| *tag == name)
        .filter_map(|(_, span)| body.get(span))
}

/// Every whole box directly in `body`: its name, and where its inside is.
fn spans(body: &[u8]) -> impl Iterator<Item = ([u8; 4], std::ops::Range<usize>)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let left = body.get(at..)?;
        let size = four(left, 0)? as usize;
        let name = <[u8; 4]>::try_from(left.get(4..8)?).ok()?;
        if size < 8 || size > left.len() {
            return None;
        }
        let span = at + 8..at + size;
        at += size;
        Some((name, span))
    })
}

/// The inside of the first box at the end of `way` in `body`.
fn within<'a>(body: &'a [u8], way: &[&[u8; 4]]) -> Option<&'a [u8]> {
    way.iter()
        .try_fold(body, |body, name| boxes(body, **name).next())
}

/// The number a `trak` goes by, which its later pieces name it with.
fn track_of(trak: &[u8]) -> Option<u32> {
    let head = within(trak, &[b"tkhd"])?;
    four(head, if head.first() == Some(&1) { 20 } else { 12 })
}

/// Have the whole file at `path` pass over the first `lead` samples of its sound, and end it
/// `seconds` in. A sound encoder gives back that much before what it was given, and says
/// so to nobody; an index's edit list is where a file says it, and every player reads it.
///
/// # Errors
/// The file could not be read or written, or its index has no one edit for its sound.
pub(super) fn skip_lead(path: &Path, lead: u32, seconds: f64) -> io::Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let len = file.metadata()?.len();
    let (mut at, mut index) = (0, None);
    while let Some((name, next)) = next_box(&mut file, at, len)? {
        if &name == b"moov" {
            index = Some((at + 8, next));
        }
        at = next;
    }
    let none = || io::Error::other("the file has no edit list for its sound");
    let (start, end) = index.ok_or_else(none)?;
    let moov = bytes_at(&mut file, start, end - start)?;
    for (at, bytes) in edits(&moov, lead, seconds).ok_or_else(none)? {
        file.seek(SeekFrom::Start(start + at as u64))?;
        file.write_all(&bytes)?;
    }
    Ok(())
}

/// What to write over in the index `moov`, and where: the sound's one edit, from its length to
/// where it starts, and the lengths the sound and the whole file say they have.
fn edits(moov: &[u8], lead: u32, seconds: f64) -> Option<Vec<(usize, Vec<u8>)>> {
    let film = inside(moov, &(0..moov.len()), *b"mvhd")?;
    let head = moov.get(film.clone())?;
    let scale = four(head, if head.first() == Some(&1) { 20 } else { 12 })?;
    let length = (seconds * f64::from(scale)).round() as u64;
    let (_, trak) = spans(moov).find(|(name, span)| {
        let hears = |trak| within(trak, &[b"mdia", b"hdlr"])?.get(8..12);
        name == b"trak" && moov.get(span.clone()).and_then(hears) == Some(b"soun")
    })?;
    let list = inside(moov, &inside(moov, &trak, *b"edts")?, *b"elst")?;
    let body = moov.get(list.clone())?;
    if four(body, 4) != Some(1) {
        return None;
    }
    let edit = if body.first() == Some(&1) {
        [length.to_be_bytes(), u64::from(lead).to_be_bytes()].concat()
    } else {
        let length = u32::try_from(length).ok()?;
        [length.to_be_bytes(), lead.to_be_bytes()].concat()
    };
    let mut all = vec![(list.start + 8, edit)];
    let track = inside(moov, &trak, *b"tkhd")?;
    // Each head's length comes after its dates, which are as wide as it is.
    for (head, short, long) in [(film, 16, 24), (track, 20, 28)] {
        let body = moov.get(head.clone())?;
        let (at, bytes) = if body.first() == Some(&1) {
            (long, length.to_be_bytes().to_vec())
        } else {
            (short, u32::try_from(length).ok()?.to_be_bytes().to_vec())
        };
        // A file cut off says none, and is as long as its pieces.
        let says = body.get(at..at + bytes.len())?;
        if says.iter().any(|b| *b != 0) {
            all.push((head.start + at, bytes));
        }
    }
    Some(all)
}

/// Where the inside of the first box called `name` in `moov` between `from` is.
fn inside(
    moov: &[u8],
    from: &std::ops::Range<usize>,
    name: [u8; 4],
) -> Option<std::ops::Range<usize>> {
    let (_, span) = spans(moov.get(from.clone())?).find(|(n, _)| *n == name)?;
    Some(from.start + span.start..from.start + span.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_box(name: [u8; 4], inside: &[u8]) -> Vec<u8> {
        let size = u32::try_from(8 + inside.len()).unwrap().to_be_bytes();
        [&size[..], &name, inside].concat()
    }

    /// A first piece of 30 pictures and a second of 12.
    fn pieces() -> Vec<u8> {
        let mut moov = a_box(*b"stsz", &[[0; 4], [0; 4], 30u32.to_be_bytes()].concat());
        for name in [*b"stbl", *b"minf", *b"mdia", *b"trak", *b"moov"] {
            moov = a_box(name, &[a_box(*b"free", &[]), moov].concat());
        }
        let trun = a_box(*b"trun", &[[0; 4], 12u32.to_be_bytes()].concat());
        [
            a_box(*b"ftyp", &[7; 24]),
            a_box(*b"free", &[]),
            a_box(*b"mdat", &[7; 100]),
            moov,
            a_box(*b"mdat", &[7; 90]),
            a_box(*b"moof", &a_box(*b"traf", &trun)),
        ]
        .concat()
    }

    /// A sound's pieces are counted for where the file ends and not as pictures.
    #[test]
    fn a_sound_beside_the_pictures_is_not_counted_as_pictures() {
        let track = |id: u32, count: u32| {
            let head = a_box(
                *b"tkhd",
                &[[0; 4], [0; 4], [0; 4], id.to_be_bytes()].concat(),
            );
            let mut table = a_box(*b"stsz", &[[0; 4], [0; 4], count.to_be_bytes()].concat());
            for name in [*b"stbl", *b"minf", *b"mdia"] {
                table = a_box(name, &table);
            }
            a_box(*b"trak", &[head, table].concat())
        };
        let piece = |id: u32, count: u32| {
            let head = a_box(*b"tfhd", &[[0; 4], id.to_be_bytes()].concat());
            let run = a_box(*b"trun", &[[0; 4], count.to_be_bytes()].concat());
            a_box(*b"moof", &a_box(*b"traf", &[head, run].concat()))
        };
        let bytes = [
            a_box(*b"moov", &[track(1, 30), track(2, 47)].concat()),
            piece(2, 47),
            piece(1, 12),
            piece(2, 20),
        ]
        .concat();
        let path = std::env::temp_dir().join(format!("supersilvia-heard-{}", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(cut(&path, &Vec::new()).unwrap(), Some(42));
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "to the sound's last");
        let _ = std::fs::remove_file(&path);
    }

    /// A file cut in the middle of a piece ends after the one before; one whose head a close had
    /// written over gets it back; and one with no whole piece is left alone.
    #[test]
    fn a_file_ends_after_its_last_whole_piece() {
        let path = std::env::temp_dir().join(format!("supersilvia-cut-{}", std::process::id()));
        let whole = pieces();
        let torn = [&whole[..], &a_box(*b"mdat", &[7; 50])[..20]].concat();
        std::fs::write(&path, &torn).unwrap();
        assert_eq!(cut(&path, &Vec::new()).unwrap(), Some(42));
        assert_eq!(std::fs::read(&path).unwrap(), whole);

        std::fs::write(&path, &torn).unwrap();
        let first = first(&path);
        let moov = 40 + 108;
        assert_eq!(&torn[moov + 4..moov + 8], b"moov");
        let mut closing = torn.clone();
        closing[40..44].copy_from_slice(&900u32.to_be_bytes());
        closing[moov + 4..moov + 8].copy_from_slice(b"hoov");
        closing.extend(&a_box(*b"moov", &[7; 90])[..50]);
        std::fs::write(&path, &closing).unwrap();
        assert_eq!(
            cut(&path, &Vec::new()).unwrap(),
            None,
            "the pieces are hidden"
        );
        assert_eq!(cut(&path, &first).unwrap(), Some(42));
        assert_eq!(std::fs::read(&path).unwrap(), whole);

        std::fs::write(&path, &whole[..120]).unwrap();
        assert_eq!(cut(&path, &Vec::new()).unwrap(), None);
        assert_eq!(std::fs::read(&path).unwrap().len(), 120);
        let _ = std::fs::remove_file(&path);
    }
}
