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
/// pictures, and how many are placed. A second `moov` is a close's index and no piece.
fn whole(file: &mut File, len: u64) -> io::Result<Option<(u64, u64)>> {
    let (mut at, mut found) = (0, None);
    while let Some((name, next)) = next_box(file, at, len)? {
        let way = match (&name, found) {
            (b"moov", None) => Some((SAMPLES, 0)),
            (b"moof", Some((_, before))) => Some((RUN, before)),
            _ => None,
        };
        if let Some((way, before)) = way {
            let inside = bytes_at(file, at + 8, next - at - 8)?;
            found = Some((next, before + count(&inside, way)));
        }
        at = next;
    }
    Ok(found)
}

/// The boxes from a `moov` and from a `moof` to the one that counts its pictures, and how far
/// into that one the count is.
type Way = (&'static [&'static [u8; 4]], usize);
const SAMPLES: Way = (&[b"trak", b"mdia", b"minf", b"stbl", b"stsz"], 8);
const RUN: Way = (&[b"traf", b"trun"], 4);

/// The count at the end of `way` in the box whose inside is `body`: none where it is not there.
fn count(body: &[u8], way: Way) -> u64 {
    let (names, offset) = way;
    let Some((name, rest)) = names.split_first() else {
        return four(body, offset).map_or(0, u64::from);
    };
    let mut left = body;
    while let Some(size) = four(left, 0) {
        let size = size as usize;
        if size < 8 || size > left.len() {
            break;
        }
        if &left[4..8] == *name {
            return count(&left[8..size], (rest, offset));
        }
        left = &left[size..];
    }
    0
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
