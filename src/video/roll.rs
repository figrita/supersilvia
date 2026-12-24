// SPDX-License-Identifier: AGPL-3.0-or-later

//! One reader's place in a picture file, and the picture there.
//!
//! [`Stills`] holds a still, and a GIF that is short enough, whole, and a [`Roll`] on one hands
//! over what it is asked for at once. A longer GIF is decoded as it plays, on a thread of the
//! roll's own: the pictures around the one last asked for are held, half of them ahead of it, so
//! one that plays forward finds each decoded. A GIF is read from its start and no other way, so a
//! place before the ones held is reached by starting over.
//!
//! Everyone who shows a long GIF has a roll of its own, or two places in one file would take turns
//! starting over.

use super::stills::{self, Stills};
use crate::nodes::Frame;
use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// The bytes of the pictures held around the one asked for.
const AROUND: usize = 64 << 20;

/// And the fewest of them, however large.
const FEWEST: usize = 4;

/// The pictures of a long GIF that are held.
#[derive(Default)]
struct Held {
    /// The picture asked for, by its number.
    want: usize,
    /// The number of the first of `frames`.
    from: usize,
    frames: VecDeque<Arc<Frame>>,
    /// Why the file is not read any more.
    fault: Option<String>,
    /// Nobody reads it now.
    left: bool,
}

impl Held {
    fn wanted(&self) -> Option<&Arc<Frame>> {
        self.frames.get(self.want.checked_sub(self.from)?)
    }

    /// Hold the next picture, and let the first go where there are more than `most`. A picture is
    /// asked for before the ones after it are held, so it is not the one let go.
    fn hold(&mut self, frame: Frame, most: usize) {
        self.frames.push_back(Arc::new(frame));
        if self.frames.len() > most {
            self.frames.pop_front();
            self.from += 1;
        }
    }

    /// Whether enough is held after the one asked for, of `most` together.
    fn is_ahead(&self, most: usize) -> bool {
        self.from + self.frames.len() > self.want + most / 2
    }
}

type Shared = Arc<(Mutex<Held>, Condvar)>;

fn lock(shared: &Shared) -> MutexGuard<'_, Held> {
    shared.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Read the GIF at `path` for as long as anybody wants one of its pictures, holding `around` bytes
/// of them.
fn read(path: &Path, around: usize, shared: &Shared) {
    // Sleep while `rests`, and say whether to go on from here.
    let rest = |rests: &dyn Fn(&Held) -> bool| {
        let mut held = lock(shared);
        while !held.left && held.want >= held.from && rests(&held) {
            held = shared.1.wait(held).unwrap_or_else(PoisonError::into_inner);
        }
        !held.left && held.want >= held.from
    };
    loop {
        {
            let mut held = lock(shared);
            if held.left {
                return;
            }
            held.frames.clear();
            held.from = 0;
        }
        let read = stills::each(path, |picture, _| {
            let frame = stills::rgba(picture);
            let most = (around / (frame.width as usize * frame.height as usize * 4)).max(FEWEST);
            lock(shared).hold(frame, most);
            if rest(&|held| held.is_ahead(most)) {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        });
        if let Err(why) = read {
            lock(shared).fault = Some(why);
            return;
        }
        // At its end there is no more to read until something before what is held is wanted.
        rest(&|_| true);
    }
}

/// A place in a picture file.
pub struct Roll {
    /// The long GIF it is on, and what of it is held.
    on: Option<(PathBuf, Shared)>,
    waiting: bool,
    /// The bytes it holds of one.
    around: usize,
}

impl Default for Roll {
    fn default() -> Self {
        Self {
            on: None,
            waiting: false,
            around: AROUND,
        }
    }
}

impl Roll {
    /// Picture `index` of `stills`, where it is there yet.
    pub fn at(&mut self, stills: &Stills, index: usize) -> Option<Arc<Frame>> {
        self.waiting = false;
        let Some(path) = stills.long() else {
            self.leave();
            return stills.frame(index).cloned();
        };
        if self.on.as_ref().is_none_or(|(on, _)| on != path) {
            self.leave();
            let shared = Shared::default();
            lock(&shared).want = index;
            let (file, held) = (path.to_path_buf(), Arc::clone(&shared));
            let around = self.around;
            std::thread::spawn(move || read(&file, around, &held));
            self.on = Some((path.to_path_buf(), shared));
        }
        let (_, shared) = self.on.as_ref()?;
        let mut held = lock(shared);
        if held.want != index {
            held.want = index;
            shared.1.notify_all();
        }
        let frame = held.wanted().cloned();
        self.waiting = frame.is_none() && held.fault.is_none();
        frame
    }

    /// The picture last asked for is being read.
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// Why a file that was being read is not any more.
    pub fn fault(&self) -> Option<String> {
        lock(&self.on.as_ref()?.1).fault.clone()
    }

    fn leave(&mut self) {
        if let Some((_, shared)) = self.on.take() {
            lock(&shared).left = true;
            shared.1.notify_all();
        }
    }
}

impl Drop for Roll {
    fn drop(&mut self) {
        self.leave();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A GIF of `count` pictures of 4 by 4, each its own number in red and green.
    fn numbered(name: &str, count: usize) -> PathBuf {
        let path = std::env::temp_dir().join(format!("supersilvia-{}-{name}", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        let mut gif = image::codecs::gif::GifEncoder::new(file);
        for n in 0..count {
            let color = image::Rgba([(n % 256) as u8, (n / 256) as u8, 0, 255]);
            let picture = image::RgbaImage::from_pixel(4, 4, color);
            let delay = image::Delay::from_numer_denom_ms(20, 1);
            let frame = image::Frame::from_parts(picture, 0, 0, delay);
            gif.encode_frame(frame).unwrap();
        }
        path
    }

    fn opened(path: &Path, whole: usize) -> Stills {
        let mut stills = Stills::holding(path.to_path_buf(), whole);
        while stills.decoding() {
            stills.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        stills
    }

    /// The number on picture `index`, once it is there.
    fn shown(roll: &mut Roll, stills: &Stills, index: usize) -> usize {
        let deadline = Instant::now() + Duration::from_secs(20);
        let frame = loop {
            if let Some(frame) = roll.at(stills, index) {
                break frame;
            }
            assert!(roll.waiting(), "{:?}", roll.fault());
            assert!(Instant::now() < deadline, "picture {index} never came");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(!roll.waiting());
        let bytes = frame.bytes().unwrap();
        usize::from(bytes[0]) + 256 * usize::from(bytes[1])
    }

    /// A GIF of 300 pictures, 64 bytes each, held ten at a time: every one is there when it is asked
    /// for, forward and round again, backward, and far away.
    #[test]
    fn every_picture_of_a_long_gif_is_there_to_be_had() {
        let path = numbered("long.gif", 300);
        let stills = opened(&path, 64 * 299);
        assert_eq!(stills.count(), 300);
        assert!((stills.length().unwrap() - 6.0).abs() < 1e-3);
        assert!(stills.frame(0).is_none(), "it is not held whole");
        let mut roll = Roll::default();
        roll.around = 640;
        let forward = (0..310).map(|n| n % 300);
        let backward = (270..290).rev();
        for index in forward.chain(backward).chain([5, 299, 150, 0]) {
            assert_eq!(shown(&mut roll, &stills, index), index);
            let held = lock(&roll.on.as_ref().unwrap().1);
            assert!(held.frames.len() <= 10, "{} are held", held.frames.len());
        }
        // One that is no longer read lets go of its thread.
        let shared = Arc::downgrade(&roll.on.as_ref().unwrap().1);
        drop(roll);
        let deadline = Instant::now() + Duration::from_secs(20);
        while shared.strong_count() > 0 {
            assert!(Instant::now() < deadline, "its thread is still there");
            std::thread::sleep(Duration::from_millis(1));
        }

        let whole = opened(&path, 64 * 300);
        assert!(whole.long().is_none());
        assert_eq!(shown(&mut Roll::default(), &whole, 299), 299);
        std::fs::remove_file(&path).unwrap();
    }

    /// One whose file goes as it plays says why, and is not waited for.
    #[test]
    fn a_long_gif_that_goes_away_is_not_waited_for() {
        let path = numbered("gone.gif", 60);
        let stills = opened(&path, 64);
        let mut roll = Roll::default();
        roll.around = 640;
        assert_eq!(shown(&mut roll, &stills, 40), 40);
        std::fs::remove_file(&path).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while roll.at(&stills, 0).is_none() && roll.waiting() {
            assert!(Instant::now() < deadline, "it is waited for");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(roll.fault().unwrap().contains("gone.gif"));
    }
}
