// SPDX-License-Identifier: AGPL-3.0-or-later

//! A camera that comes back: what the Camera node and the Main Input read a device through.
//!
//! A cable pulled out for a moment ends the pipeline on it for good, so a [`Steady`] opens the
//! device again once a second for as long as its camera is stopped, silent past
//! [`NOT_RESPONDING`](crate::video::silence::NOT_RESPONDING) or never opened, and keeps the last
//! picture up meanwhile.
//!
//! **Every try is a thread's.** Opening a device lists the machine's, waits on the driver and
//! lets go of the pipeline that died, none of which a tick may wait for; the tick reads the
//! answer from a channel. One try runs at a time, and one that lands after the reader has gone
//! is dropped where it was made.
//!
//! **Auto comes back as the camera it was.** Another camera is not what a show with a loose
//! cable wants on its screen.

use crate::nodes::Frame;
use crate::video::silence::{NOT_RESPONDING_SAYS, Silence};
use crate::video::{Camera, Source};
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

/// How long after a try began the next one may.
const AGAIN: Duration = Duration::from_secs(1);

/// What a camera that delivered and then stopped says until it delivers again.
pub const STOPPED_SAYS: &str = "the camera stopped: it comes back when it is plugged in again";

/// One camera, opened again whenever it goes.
pub struct Steady {
    source: Source,
    size: Option<(u32, u32)>,
    camera: Option<Camera>,
    /// A try in flight.
    opening: Option<mpsc::Receiver<Result<Camera, String>>>,
    /// When the last try began.
    tried: Instant,
    /// How long the camera has delivered nothing new, from when it was opened.
    silence: Silence,
    /// The frame last delivered, kept up while the camera is away.
    last: Option<Arc<Frame>>,
    error: Option<String>,
}

impl Steady {
    /// Open `source`, as [`Camera::open`] does, on this thread. A camera that is not there is
    /// this reader's error and its first reason to try again.
    pub fn open(source: Source, size: Option<(u32, u32)>, now: Instant) -> Self {
        let mut steady = Self {
            source,
            size,
            camera: None,
            opening: None,
            tried: now,
            silence: Silence::new(now),
            last: None,
            error: None,
        };
        let opened = Camera::open(&steady.source, size);
        steady.land(opened, now);
        steady
    }

    fn land(&mut self, opened: Result<Camera, String>, now: Instant) {
        self.silence = Silence::new(now);
        match opened {
            Ok(camera) => {
                self.source = camera.source.clone();
                self.camera = Some(camera);
            }
            // A camera that was running says that it stopped, not each try's reason.
            Err(e) if self.last.is_none() => self.error = Some(e),
            Err(_) => {}
        }
    }

    /// The newest frame, the last one while the camera is away, or `None` before the first.
    /// Never waits.
    pub fn latest(&mut self, now: Instant) -> Option<Arc<Frame>> {
        if let Some(opening) = &self.opening {
            match opening.try_recv() {
                Ok(opened) => {
                    self.opening = None;
                    self.land(opened, now);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.opening = None,
            }
        }
        let mut gone = self.camera.is_none();
        if let Some(camera) = &mut self.camera {
            if let Some(frame) = camera.latest()
                && !self.last.as_ref().is_some_and(|l| Arc::ptr_eq(l, &frame))
            {
                self.silence.heard(now);
                self.last = Some(frame);
                self.error = None;
            }
            if let Some(e) = camera.error() {
                gone = true;
                self.error = Some(if self.last.is_some() {
                    STOPPED_SAYS.to_string()
                } else {
                    e
                });
            } else if self.silence.not_responding(now) {
                gone = true;
                self.error = Some(NOT_RESPONDING_SAYS.to_string());
                // Whoever else reads this pipeline is reading a dead one too.
                camera.condemn(NOT_RESPONDING_SAYS);
            }
        }
        if gone && self.opening.is_none() && now.saturating_duration_since(self.tried) >= AGAIN {
            self.retry(now);
        }
        self.last.clone()
    }

    fn retry(&mut self, now: Instant) {
        self.tried = now;
        let (tx, rx) = mpsc::channel();
        let (dead, source, size) = (self.camera.take(), self.source.clone(), self.size);
        let started = std::thread::Builder::new()
            .name("camera".into())
            .spawn(move || {
                // Let go of first: a device still held is busy.
                drop(dead);
                // A reader gone is no error, and the camera it asked for goes with the send.
                let _ = tx.send(Camera::open(&source, size));
            });
        match started {
            Ok(_) => self.opening = Some(rx),
            Err(e) => log::warn!("a camera could not be opened again: {e}"),
        }
    }

    /// Why there is no picture, or no new one.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The pipeline running, for the Status box.
    pub fn description(&self) -> Option<&str> {
        self.camera.as_ref().map(|c| c.description.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A second of pictures on disk, which a described source plays as fast as a camera would
    /// and then ends: a device that is there while the file is.
    fn stand_in(name: &str) -> (PathBuf, Source) {
        let dir = std::env::temp_dir();
        let file = dir.join(format!("supersilvia-steady-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let source = Source::Described(format!(
            "filesrc location=\"{}\" ! rawvideoparse format=gray8 width=160 height=120 \
             framerate=30/1 ! identity sleep-time=10000",
            file.display()
        ));
        (file, source)
    }

    fn plug_in(file: &std::path::Path, shade: u8) {
        let part = file.with_extension("part");
        std::fs::write(&part, vec![shade; 160 * 120 * 30]).unwrap();
        std::fs::rename(part, file).unwrap();
    }

    /// Tick until `done`, holding every tick to a time no wait on a device would fit in.
    fn tick_until(steady: &mut Steady, what: &str, done: impl Fn(&Steady) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(steady) {
            let started = Instant::now();
            steady.latest(started);
            assert!(
                started.elapsed() < Duration::from_millis(100),
                "{what}: a tick waited"
            );
            assert!(Instant::now() < deadline, "{what}: {:?}", steady.error);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn shade(steady: &Steady) -> Option<u8> {
        let frame = steady.last.as_ref()?;
        match &frame.pixels {
            crate::nodes::Pixels::Mapped(m) => m.plane(0, frame.width, frame.height).map(|p| p[0]),
            _ => None,
        }
    }

    /// **A camera pulled out comes back when it is plugged in again**, and so does one that was
    /// not there to begin with: tried once a second, on no tick's time, with the last picture
    /// up and the reason said until a new one arrives.
    #[test]
    fn a_camera_that_goes_comes_back() {
        let (file, source) = stand_in("back");
        let mut steady = Steady::open(source, None, Instant::now());
        assert!(steady.error().is_some(), "nothing is plugged in");
        assert!(steady.latest(Instant::now()).is_none());

        plug_in(&file, 200);
        tick_until(&mut steady, "plugged in", |s| s.last.is_some());
        assert_eq!(steady.error(), None);
        let first = shade(&steady);

        std::fs::remove_file(&file).unwrap();
        tick_until(&mut steady, "pulled out", |s| s.error.is_some());
        assert_eq!(steady.error(), Some(STOPPED_SAYS));
        let until = Instant::now() + Duration::from_millis(2500);
        let mut tries = 0;
        let mut tried = steady.tried;
        while Instant::now() < until {
            assert!(
                steady.latest(Instant::now()).is_some(),
                "the last picture stays up"
            );
            if steady.tried != tried {
                (tried, tries) = (steady.tried, tries + 1);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            (1..=3).contains(&tries),
            "{tries} tries in two and a half seconds"
        );
        assert_eq!(
            steady.error(),
            Some(STOPPED_SAYS),
            "and one reason throughout"
        );

        plug_in(&file, 60);
        tick_until(&mut steady, "back", |s| {
            s.error.is_none() && shade(s) != first
        });
        let _ = std::fs::remove_file(&file);
    }

    /// A camera that stops without saying so is opened again too, and not by joining the
    /// pipeline another reader still holds on it.
    #[test]
    fn a_silent_camera_is_opened_afresh() {
        let source = Source::Described(
            "videotestsrc is-live=true pattern=snow ! video/x-raw,width=176,height=96".to_string(),
        );
        let mut other = Camera::open(&source, None).expect("pipeline");
        let now = Instant::now();
        let mut steady = Steady::open(source, None, now);
        tick_until(&mut steady, "open", |s| s.last.is_some());
        let paused = steady.camera.as_ref().and_then(Camera::pipeline).cloned();
        gstreamer::prelude::ElementExt::set_state(&paused.unwrap(), gstreamer::State::Paused)
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        steady.latest(Instant::now());
        let later = Instant::now() + Duration::from_secs(11);
        steady.latest(later);
        assert_eq!(steady.error(), Some(NOT_RESPONDING_SAYS));
        assert!(steady.opening.is_some(), "opened again at once");
        steady.tried = Instant::now();
        tick_until(&mut steady, "afresh", |s| s.error.is_none());
        assert!(other.error().is_some(), "the other reader is told");
        other.latest();
    }
}
