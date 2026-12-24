// SPDX-License-Identifier: AGPL-3.0-or-later

//! A video file as a timeline plays it: converted once, then opened as many times as it is on
//! screen.
//!
//! **Nothing here waits.** Looking for a file, converting it, opening a decoder and closing one
//! each take from a few milliseconds to minutes, so each has a thread, and the tick that asked
//! reads what has come of it. A [`Film`] is one file and a [`Reel`] is one decoder on it; two
//! clips of one file that are on screen at once are two reels of one film.

use super::clip::{self, ClipInfo, Player, Settings, Transcode};
use super::png;
use crate::nodes::{Frame, Pixels};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// What looking for a file finds.
enum Found {
    /// There is no such file, or none that can be read.
    Missing,
    /// It is converted, and here.
    Converted(PathBuf),
    /// It is to be converted into this, with the picture there is of it meanwhile.
    Raw(PathBuf, Option<Arc<Frame>>),
}

enum Stage {
    /// Nothing is known of it yet.
    Unknown,
    /// It could not be played when it was last tried, and why.
    Lost(Instant, String),
    Raw(PathBuf),
    Converting(Transcode),
    Ready(PathBuf),
    Failed(String),
}

/// How long until a file that would not play is looked for again: a drive may be plugged in, or
/// the file put back.
const AGAIN: Duration = Duration::from_secs(2);

/// One video file, from its name to a clip any frame of which is as near as any other.
pub struct Film {
    source: PathBuf,
    cache: PathBuf,
    settings: Settings,
    stage: Stage,
    looking: Option<mpsc::Receiver<Found>>,
    poster: Option<Arc<Frame>>,
    /// Its copy has given a frame since it last would not.
    plays: bool,
    /// Its copy has been thrown away and made again.
    remade: bool,
    /// When a decoder last said that a frame is not in its copy.
    doubted: Option<Instant>,
}

impl Film {
    /// Look for `source`, and for what `cache` has of it.
    pub fn find(source: PathBuf, cache: PathBuf, settings: Settings) -> Self {
        let mut film = Self {
            source,
            cache,
            settings,
            stage: Stage::Unknown,
            looking: None,
            poster: None,
            plays: true,
            remade: false,
            doubted: None,
        };
        film.look(None);
        film
    }

    /// Look for it on a thread, which first throws `away` a copy that is no good.
    fn look(&mut self, away: Option<PathBuf>) {
        let (tx, rx) = mpsc::channel();
        let (source, cache, settings) = (self.source.clone(), self.cache.clone(), self.settings);
        std::thread::spawn(move || {
            if let Some(copy) = away {
                // One that stays is found again, and is no better.
                let _ = std::fs::remove_file(copy);
            }
            // Whoever asked may be gone by now, and a send to nobody is not an error.
            let _ = tx.send(look(&source, &cache, settings));
        });
        self.looking = Some(rx);
    }

    /// Take what has finished since the last call.
    pub fn poll(&mut self) {
        if let Some(looking) = &self.looking {
            let found = match looking.try_recv() {
                Ok(found) => found,
                Err(mpsc::TryRecvError::Disconnected) => Found::Missing,
                Err(mpsc::TryRecvError::Empty) => return,
            };
            self.looking = None;
            self.stage = match found {
                Found::Missing => Stage::Lost(Instant::now(), "cannot be found".to_string()),
                Found::Converted(path) => Stage::Ready(path),
                Found::Raw(path, poster) => {
                    self.poster = poster;
                    Stage::Raw(path)
                }
            };
        }
        match &self.stage {
            Stage::Lost(since, _) if since.elapsed() > AGAIN => self.look(None),
            Stage::Converting(job) => match job.result() {
                Some(Ok(path)) => self.stage = Stage::Ready(path),
                Some(Err(e)) => self.stage = Stage::Failed(e),
                None => {}
            },
            _ => {}
        }
    }

    /// Start converting it, where it is to be and is not already.
    pub fn convert(&mut self) {
        if let Stage::Raw(into) = &self.stage {
            let job = Transcode::start(self.source.clone(), into.clone(), self.settings);
            self.stage = Stage::Converting(job);
        }
    }

    /// The converted file.
    pub fn ready(&self) -> Option<&Path> {
        match &self.stage {
            Stage::Ready(path) => Some(path),
            _ => None,
        }
    }

    /// Whether it is on its way to being ready, by itself or once it is asked to convert.
    pub fn preparing(&self) -> bool {
        matches!(
            self.stage,
            Stage::Unknown | Stage::Raw(_) | Stage::Converting(_)
        )
    }

    /// Its copy has given a frame that was asked for.
    pub fn played(&mut self) {
        self.plays = true;
    }

    /// Its copy would not open, or stopped giving frames. It is opened again, since a decoder may
    /// fail where the file is good; and where that is no better it is made again, once, since a
    /// machine that went off as it was written leaves one that is not whole. After that it is
    /// looked for again now and then.
    pub fn lose(&mut self, why: &str) {
        // Another decoder on it may have said so already.
        let Stage::Ready(copy) = &self.stage else {
            return;
        };
        let copy = copy.clone();
        if std::mem::take(&mut self.plays) {
            self.stage = Stage::Unknown;
            self.look(None);
        } else if !std::mem::replace(&mut self.remade, true) {
            log::warn!("{}: its copy is made again: {why}", self.source.display());
            self.stage = Stage::Unknown;
            self.look(Some(copy));
        } else {
            self.stage = Stage::Lost(Instant::now(), why.to_owned());
        }
    }

    /// A decoder says that frame `index` is not in its copy, which has every frame: whether to
    /// ask another. A second that says as much is right, and then the copy is made again, once.
    /// One that has been is as good as it gets, and is played as it is.
    pub fn doubt(&mut self, index: u64) -> bool {
        if self.remade {
            return false;
        }
        let before = self.doubted.replace(Instant::now());
        if before.is_some_and(|at| at.elapsed() < AGAIN) {
            self.plays = false;
            self.lose(&format!("frame {index} is not in it"));
        }
        true
    }

    /// How far its conversion is, 0 to 1, and how long it has taken.
    pub fn converting(&self) -> Option<(f32, Duration)> {
        match &self.stage {
            Stage::Converting(job) => Some((job.progress(), job.elapsed())),
            _ => None,
        }
    }

    /// Whether it has yet to be converted, and nothing has asked for it.
    pub fn is_raw(&self) -> bool {
        matches!(self.stage, Stage::Raw(_))
    }

    /// Whether nothing is known of it yet.
    pub fn is_unknown(&self) -> bool {
        matches!(self.stage, Stage::Unknown)
    }

    /// Why it will not play.
    pub fn error(&self) -> Option<&str> {
        match &self.stage {
            Stage::Lost(_, e) | Stage::Failed(e) => Some(e),
            _ => None,
        }
    }

    /// A small picture of it, to show until it is ready.
    pub fn poster(&self) -> Option<&Arc<Frame>> {
        self.poster.as_ref()
    }
}

fn look(source: &Path, cache: &Path, settings: Settings) -> Found {
    let Some(into) = clip::cache_path(cache, source, settings) else {
        return Found::Missing;
    };
    if into.is_file() {
        return Found::Converted(into);
    }
    let poster = clip::poster_path(cache, source).filter(|p| p.is_file());
    let poster = poster.and_then(|p| png::read(&p).ok()).map(|image| {
        // A frame of a video, which has no clear parts to premultiply.
        Arc::new(Frame {
            width: image.width,
            height: image.height,
            pixels: Pixels::Bytes(image.rgba),
        })
    });
    Found::Raw(into, poster)
}

/// How many decoders may be on their way open at once. A hand dragged across a hundred clips
/// asks for as many, and most are passed before they are open.
const OPENINGS: usize = 4;

/// Counts the decoders being opened, whoever still waits for them.
#[derive(Default)]
pub struct Openings(Arc<()>);

impl Openings {
    /// Whether another may be opened now, and leave room for `spare` more.
    pub fn room(&self, spare: usize) -> bool {
        let opening = Arc::strong_count(&self.0) - 1;
        opening + spare < OPENINGS
    }
}

enum Decoder {
    Opening(mpsc::Receiver<Result<Player, String>>),
    Open(Box<Player>),
    Failed(String),
}

/// One decoder on a converted file, and the frame it is at.
pub struct Reel {
    decoder: Decoder,
    asked: Option<u64>,
    delivered: Option<(u64, Arc<Frame>)>,
}

impl Reel {
    /// Open `path` at `second`.
    pub fn open(path: PathBuf, second: f64, openings: &Openings) -> Self {
        let (tx, rx) = mpsc::channel();
        let held = Arc::clone(&openings.0);
        std::thread::spawn(move || {
            let player = Player::open(&path);
            if let Ok(player) = &player {
                player.request(index(&player.info(), second));
            }
            drop(held);
            // Whoever asked may be gone, and then it is closed here.
            let _ = tx.send(player);
        });
        Self {
            decoder: Decoder::Opening(rx),
            asked: None,
            delivered: None,
        }
    }

    /// Ask for the frame that shows `second` of the file, the first or the last where that is
    /// outside it, and take the newest one there is.
    pub fn show(&mut self, second: f64) {
        if let Decoder::Opening(rx) = &self.decoder {
            self.decoder = match rx.try_recv() {
                Ok(Ok(player)) => Decoder::Open(Box::new(player)),
                Ok(Err(e)) => Decoder::Failed(e),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Decoder::Failed("the decoder never opened".to_string())
                }
                Err(mpsc::TryRecvError::Empty) => return,
            };
        }
        if let Decoder::Open(player) = &mut self.decoder {
            let index = index(&player.info(), second);
            player.request(index);
            self.asked = Some(index);
            if let Some(latest) = player.latest() {
                self.delivered = Some(latest);
            }
        }
    }

    /// The newest frame there is.
    pub fn frame(&self) -> Option<&Arc<Frame>> {
        self.delivered.as_ref().map(|(_, frame)| frame)
    }

    /// Which frame of the file that is.
    pub fn at(&self) -> Option<u64> {
        self.delivered.as_ref().map(|(index, _)| *index)
    }

    pub fn opening(&self) -> bool {
        matches!(self.decoder, Decoder::Opening(_))
    }

    /// Whether the newest frame is not the one asked for.
    pub fn waiting(&self) -> bool {
        match self.decoder {
            Decoder::Opening(_) => true,
            Decoder::Open(_) => self.asked != self.at(),
            Decoder::Failed(_) => false,
        }
    }

    /// The frame asked for, where it is not in the file and a later one is shown for it.
    pub fn lacks(&self) -> Option<u64> {
        let Decoder::Open(player) = &self.decoder else {
            return None;
        };
        self.asked.filter(|i| player.lacks(*i))
    }

    /// Why the frame asked for will never come.
    pub fn failed(&self) -> Option<String> {
        match &self.decoder {
            Decoder::Failed(e) => Some(e.clone()),
            Decoder::Open(player) if self.asked.is_some_and(|i| player.gave_up(i)) => {
                Some(player.error().unwrap_or_default())
            }
            Decoder::Open(_) | Decoder::Opening(_) => None,
        }
    }
}

impl Drop for Reel {
    /// Closing a decoder waits for its thread, so another waits for that. One still opening may
    /// have opened by now.
    fn drop(&mut self) {
        let closed = Decoder::Failed(String::new());
        let decoder = std::mem::replace(&mut self.decoder, closed);
        if !matches!(decoder, Decoder::Failed(_)) {
            std::thread::spawn(move || drop(decoder));
        }
    }
}

/// The frame of a file showing `second` of it, and its first or its last outside it. A moment a
/// rounding error short of a frame's own start is that frame's.
fn index(info: &ClipInfo, second: f64) -> u64 {
    let frame = (second * info.fps + 1e-6).floor().max(0.0) as u64;
    frame.min(info.frames.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One decoder's word that a frame is missing opens another. A second's has the copy made again,
    /// and that is done once: one that still lacks a frame is played as it is.
    #[test]
    fn a_copy_that_lacks_a_frame_is_made_again_once() {
        let Some(&codec) = clip::CODECS.first() else {
            return;
        };
        let settings = Settings {
            short_side: 1080,
            codec,
        };
        let copy = std::env::temp_dir().join(format!("supersilvia-{}-hole", std::process::id()));
        std::fs::write(&copy, b"holes").unwrap();
        let mut film = Film::find(PathBuf::from("/nowhere.mp4"), PathBuf::new(), settings);
        film.looking = None;
        film.stage = Stage::Ready(copy.clone());

        assert!(film.doubt(26), "another decoder is asked");
        assert_eq!(film.ready(), Some(copy.as_path()), "of the same copy");
        assert!(film.doubt(27));
        assert!(film.is_unknown(), "and then it is made again");
        let deadline = Instant::now() + Duration::from_secs(20);
        while copy.exists() {
            assert!(Instant::now() < deadline, "the copy is still there");
            std::thread::sleep(Duration::from_millis(1));
        }
        film.stage = Stage::Ready(copy);
        assert!(!film.doubt(26) && !film.doubt(26), "no more than once");
        assert!(film.ready().is_some());
    }

    #[test]
    fn a_second_is_the_frame_showing_then() {
        let info = |fps, frames| ClipInfo {
            width: 2,
            height: 2,
            fps,
            frames,
            duration: Duration::from_secs(1),
        };
        let film = info(30.0, 40);
        assert_eq!(index(&film, 0.0), 0);
        assert_eq!(index(&film, 0.0333), 0, "the first is on until the second");
        assert_eq!(index(&film, 1.0 / 30.0), 1);
        assert_eq!(index(&film, 29.0 / 30.0), 29);
        assert_eq!(index(&film, -0.5), 0, "before it is its first");
        assert_eq!(index(&film, 9.0), 39, "past it is its last");
        // Every frame of a rate that is no whole number is found from its own start.
        let ntsc = info(30_000.0 / 1001.0, 100_000);
        for n in [1u64, 7, 1000, 54_321] {
            assert_eq!(index(&ntsc, n as f64 * 1001.0 / 30_000.0), n);
        }
    }
}
