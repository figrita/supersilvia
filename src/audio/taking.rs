// SPDX-License-Identifier: AGPL-3.0-or-later

//! Writing down what is recorded into the rows of a timeline: a sound file for each, while it is
//! played.
//!
//! **What comes says where it belongs** ([`Heard::at`]), a sample of the timeline, and is written
//! there. So a take of a patch lies on the samples it was played on, however the pieces came, and a
//! piece that is lost leaves a hole of its own length and moves nothing.
//!
//! **What was played live came late** ([`Heard::late`]): the player heard the timeline after it was
//! made, and the microphone was heard after that. The file has it where it came, and the middle of all
//! that was measured says where in the file the clip is to begin ([`Taken::begins`]). A little of what
//! came before is kept ahead of it, so nothing is thrown away and the clip can be slipped both ways.
//!
//! **A file is whole all the time.** It has its last name from the start, and its header is written
//! again every second, so a computer that stops in the middle leaves a recording that plays. It is
//! 32 bits a sample, so it holds a sound that is too loud as it came, for another program: played
//! here it is cut off at full, as every file is ([`super::track`]).
//!
//! **What cannot be written ends its row's recording there**, and is said at once
//! ([`Taking::faults`]). What was written before it is kept, and the other rows go on.

use super::tape::Stereo;
use super::track::RATE;
use crate::graph::NodeId;
use crate::timeline::wave::Wave;
use std::fs::File;
use std::io::{self, Seek as _, SeekFrom, Write as _};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Peaks a second of the wave that is drawn as it grows.
const PEAKS: usize = 100;

/// How long a piece that does not go on from the last takes to come in: 2 ms.
const EASE: usize = RATE as usize / 500;

/// The furthest back a piece is put over what is there already.
const BACK: usize = RATE as usize / 5;

/// How much is kept from before what is played live: a quarter of a second.
pub const AHEAD: i64 = RATE as i64 / 4;

/// How long it waits for the last of the sound.
const WAITS: Duration = Duration::from_secs(2);

/// The bytes ahead of the samples.
const HEADER: u64 = 44;

/// The most bytes of samples a file has, whose header counts them in 32 bits: whole samples of either
/// width, and the header with them.
const MOST: u64 = (u32::MAX as u64 - HEADER) / 8 * 8;

/// A piece of what is played while it is recorded.
#[derive(Debug, Clone, Default)]
pub struct Heard {
    /// The sample of the timeline it begins on.
    pub at: i64,
    /// What came to each row.
    pub each: Vec<(NodeId, Vec<Stereo>)>,
    /// How many samples after the moment it was played to it came, for what is played live.
    pub late: Option<f64>,
}

/// One row to write down.
#[derive(Debug, Clone)]
pub struct Want {
    /// The node its sound comes to.
    pub node: NodeId,
    pub path: PathBuf,
    /// Its two sides are not the same.
    pub wide: bool,
    /// It is played live, and comes late.
    pub live: bool,
}

/// How a row's recording came out.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub node: NodeId,
    pub path: PathBuf,
    /// How many samples of it there are up to where the timeline was stopped.
    pub len: i64,
    /// The sample of it that was played to the first of the take: 0 for what was not played live.
    pub begins: f64,
    /// The loudest there is in it.
    pub peak: f32,
    /// Why there is no more of it.
    pub error: Option<String>,
}

enum Word {
    Heard(Heard),
    /// The timeline was stopped at this sample.
    Stop(i64),
}

/// Where the thread that plays puts what it played.
#[derive(Clone)]
pub struct Tap(Sender<Word>);

impl Tap {
    pub fn hear(&self, heard: Heard) {
        // Nobody listens any more once the take is over.
        let _ = self.0.send(Word::Heard(heard));
    }
}

/// A recording under way. Dropping it ends it where it is.
pub struct Taking {
    tx: Sender<Word>,
    done: Receiver<Vec<Taken>>,
    waves: Vec<(NodeId, Arc<Mutex<Wave>>)>,
    faults: Vec<(NodeId, Fault)>,
}

/// Why no more of a row is written, once that is so.
type Fault = Arc<OnceLock<String>>;

impl Taking {
    /// Write these down from sample `from` of the timeline.
    pub fn start(from: i64, wants: Vec<Want>) -> Self {
        let (tx, rx) = channel();
        let (over, done) = channel();
        let tracks: Vec<Track> = wants.into_iter().map(Track::new).collect();
        let waves = tracks.iter().map(|t| (t.want.node, Arc::clone(&t.wave)));
        let waves = waves.collect();
        let faults = tracks.iter().map(|t| (t.want.node, Arc::clone(&t.fault)));
        let faults = faults.collect();
        let spawned = std::thread::Builder::new()
            .name("takes".into())
            .spawn(move || {
                let _ = over.send(write(&rx, from, tracks));
            });
        if let Err(e) = spawned {
            log::error!("no thread to record on: {e}");
        }
        Self {
            tx,
            done,
            waves,
            faults,
        }
    }

    pub fn tap(&self) -> Tap {
        Tap(self.tx.clone())
    }

    /// The timeline was stopped at this sample: nothing after it is of the take.
    pub fn stop(&self, at: i64) {
        let _ = self.tx.send(Word::Stop(at));
    }

    /// The wave of each row, as far as it has come.
    pub fn waves(&self) -> &[(NodeId, Arc<Mutex<Wave>>)] {
        &self.waves
    }

    /// The rows no more is written of, and why.
    pub fn faults(&self) -> impl Iterator<Item = (NodeId, &str)> {
        let faults = self.faults.iter();
        faults.filter_map(|(node, fault)| Some((*node, fault.get()?.as_str())))
    }

    /// What came of it, once it is all written.
    pub fn done(&self) -> Option<Vec<Taken>> {
        match self.done.try_recv() {
            Ok(taken) => Some(taken),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Vec::new()),
        }
    }
}

/// The thread.
fn write(rx: &Receiver<Word>, from: i64, mut tracks: Vec<Track>) -> Vec<Taken> {
    let mut end: Option<i64> = None;
    let mut until = Instant::now();
    loop {
        // The tap is the engine's too, which may go on for a while.
        let word = match end {
            Some(end) if tracks.iter().all(|t| t.has(end)) => break,
            Some(_) => match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(word) => word,
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(word) => word,
                Err(_) => break,
            },
        };
        match word {
            Word::Stop(at) => {
                end = Some((at - from).max(0));
                until = Instant::now() + WAITS;
            }
            Word::Heard(heard) => {
                for track in &mut tracks {
                    let came = heard.each.iter().find(|(node, _)| *node == track.want.node);
                    if let Some((_, sound)) = came {
                        track.put(heard.at - from + track.ahead(), sound, heard.late);
                    }
                }
            }
        }
    }
    tracks.into_iter().map(|t| t.finish(end)).collect()
}

struct Track {
    want: Want,
    file: Option<File>,
    /// How many samples there are.
    len: i64,
    /// The last of them, for what is put over them.
    last: Vec<Stereo>,
    /// How many of them are in the wave.
    drawn: i64,
    /// How many there were when the header was last written.
    said: i64,
    late: Vec<f64>,
    peak: f32,
    /// The loudest and the quietest since the last peak of the wave.
    part: (f32, f32),
    wave: Arc<Mutex<Wave>>,
    fault: Fault,
}

impl Track {
    fn new(want: Want) -> Self {
        let wave = Wave {
            rate: PEAKS as f64,
            peaks: Vec::new(),
        };
        let mut track = Self {
            want,
            file: None,
            len: 0,
            last: Vec::new(),
            drawn: 0,
            said: 0,
            late: Vec::new(),
            peak: 0.0,
            part: (0.0, 0.0),
            wave: Arc::new(Mutex::new(wave)),
            fault: Fault::default(),
        };
        let opened = File::create(&track.want.path).and_then(|mut file| {
            file.write_all(&header(0, track.want.wide))?;
            Ok(file)
        });
        match opened {
            Ok(file) => track.file = Some(file),
            Err(e) => track.fail(&e),
        }
        track
    }

    /// Where in the file the first sample of the take is.
    fn ahead(&self) -> i64 {
        if self.want.live { AHEAD } else { 0 }
    }

    /// Whether there is all of it up to sample `end` of the take, or as much as there will be.
    fn has(&self, end: i64) -> bool {
        self.file.is_none() || self.len >= end + self.ahead()
    }

    /// No more is written. The file is whole up to there, as far as it can still be.
    fn fail(&mut self, e: &io::Error) {
        log::error!("recording {}: {e}", self.want.path.display());
        let _ = self.fault.set(e.to_string());
        if let Some(mut file) = self.file.take() {
            let header = header(self.len as u64, self.want.wide);
            let _ = (file.seek(SeekFrom::Start(0))).and_then(|_| file.write_all(&header));
        }
    }

    /// `sound` belongs at sample `at` of the file.
    fn put(&mut self, at: i64, sound: &[Stereo], late: Option<f64>) {
        let before = usize::try_from(-at).unwrap_or(0).min(sound.len());
        let (at, sound) = (at.max(0), &sound[before..]);
        if sound.is_empty() || self.file.is_none() {
            return;
        }
        if self.want.live {
            self.late.extend(late);
        }
        // A hole is silence. What is put back over the last of what is there takes its place and that
        // of all after it, which the next piece goes on with.
        let gap = usize::try_from(at - self.len).unwrap_or(0);
        let mut new = vec![[0.0; 2]; gap];
        new.extend_from_slice(sound);
        let back = usize::try_from(self.len - at).unwrap_or(0);
        let lost = back.saturating_sub(self.last.len());
        if lost >= new.len() {
            return;
        }
        new.drain(..lost);
        let back = back - lost;
        let start = self.last.len() - back;
        for (k, (new, was)) in new
            .iter_mut()
            .zip(&self.last[start..])
            .enumerate()
            .take(EASE)
        {
            let part = (k + 1) as f32 / EASE as f32;
            for side in 0..2 {
                new[side] = was[side] + (new[side] - was[side]) * part;
            }
        }
        let first = self.len - back as i64;
        if let Err(e) = self.save(first, &new) {
            return self.fail(&e);
        }
        self.last.truncate(start);
        self.last.extend_from_slice(&new);
        let old = self.last.len().saturating_sub(BACK);
        self.last.drain(..old);
        self.draw(first, &new);
        self.len = first + new.len() as i64;
    }

    fn save(&mut self, first: i64, new: &[Stereo]) -> io::Result<()> {
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        let wide = self.want.wide;
        let sides = if wide { 2 } else { 1 };
        let len = first + new.len() as i64;
        if len as u64 * sides as u64 * 4 > MOST {
            return Err(io::Error::other(
                "its file is full at 4 GB: record the rest as another take",
            ));
        }
        let mut bytes = Vec::with_capacity(new.len() * sides * 4);
        for sample in new {
            for v in &sample[..sides] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        let at = HEADER + first as u64 * sides as u64 * 4;
        file.seek(SeekFrom::Start(at))?;
        file.write_all(&bytes)?;
        if len - self.said >= i64::from(RATE) {
            self.said = len;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(&header(len as u64, wide))?;
        }
        Ok(())
    }

    /// Go on with the wave. What is put over what it has is not drawn again.
    fn draw(&mut self, first: i64, new: &[Stereo]) {
        const EVERY: i64 = RATE as i64 / PEAKS as i64;
        let mut wave = self.wave.lock().unwrap_or_else(PoisonError::into_inner);
        let drawn = self.drawn;
        self.drawn = drawn.max(first + new.len() as i64);
        for (i, s) in (first..).zip(new).filter(|(i, _)| *i >= drawn) {
            let (low, high) = (s[0].min(s[1]), s[0].max(s[1]));
            self.part = (self.part.0.min(low), self.part.1.max(high));
            if (i + 1) % EVERY == 0 {
                let (low, high) = std::mem::take(&mut self.part);
                self.peak = self.peak.max(high).max(-low);
                let peak = |v: f32| (v * 127.0).round().clamp(-127.0, 127.0) as i8;
                wave.peaks.push((peak(low), peak(high)));
            }
        }
    }

    /// Close it, with nothing in it after `end`.
    fn finish(mut self, end: Option<i64>) -> Taken {
        let len = end.map_or(self.len, |end| (end + self.ahead()).min(self.len));
        if let Some(file) = &mut self.file {
            let wide = self.want.wide;
            let bytes = header(self.len as u64, wide);
            let closed = file.seek(SeekFrom::Start(0));
            let closed = closed
                .and_then(|_| file.write_all(&bytes))
                .and_then(|()| file.sync_all());
            if let Err(e) = closed {
                self.fail(&e);
            }
        }
        self.late.sort_by(f64::total_cmp);
        let late = self.late.get(self.late.len() / 2).copied();
        let begins = (self.ahead() as f64 + late.unwrap_or(0.0)).max(0.0);
        Taken {
            node: self.want.node,
            path: self.want.path,
            len,
            begins,
            peak: self.peak,
            error: self.fault.get().cloned(),
        }
    }
}

/// Write one side of samples as a WAV file, over the empty one that is there.
pub fn write_all(path: &std::path::Path, samples: &[f32]) -> io::Result<()> {
    write_wav(path, header(samples.len() as u64, false), samples)
}

/// Write both sides as a WAV file, in the same way.
pub fn write_both(path: &std::path::Path, samples: &[Stereo]) -> io::Result<()> {
    write_wav(
        path,
        header(samples.len() as u64, true),
        samples.as_flattened(),
    )
}

fn write_wav(
    path: &std::path::Path,
    header: [u8; HEADER as usize],
    samples: &[f32],
) -> io::Result<()> {
    let mut out = io::BufWriter::new(File::create(path)?);
    out.write_all(&header)?;
    for sample in samples {
        out.write_all(&sample.to_le_bytes())?;
    }
    out.into_inner()?.sync_all()
}

/// The header of a WAV file of so many samples, 32 bits each and with a point.
fn header(len: u64, wide: bool) -> [u8; HEADER as usize] {
    let sides: u16 = if wide { 2 } else { 1 };
    let bytes = (len * u64::from(sides) * 4).min(MOST) as u32;
    let mut out = [0; HEADER as usize];
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        out[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    };
    put(b"RIFF");
    put(&(bytes + 36).to_le_bytes());
    put(b"WAVEfmt ");
    put(&16u32.to_le_bytes());
    // Numbers with a point.
    put(&3u16.to_le_bytes());
    put(&sides.to_le_bytes());
    put(&RATE.to_le_bytes());
    put(&(RATE * u32::from(sides) * 4).to_le_bytes());
    put(&(sides * 4).to_le_bytes());
    put(&32u16.to_le_bytes());
    put(b"data");
    put(&bytes.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: NodeId = NodeId(3);

    /// What a file has in it, one side.
    fn read(path: &std::path::Path, sides: usize) -> Vec<f32> {
        let bytes = std::fs::read(path).unwrap();
        let said = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
        let samples = bytes[44..44 + said].chunks_exact(4 * sides);
        let first = |b: &[u8]| f32::from_le_bytes(b[..4].try_into().unwrap());
        samples.map(first).collect()
    }

    fn piece(at: i64, len: i64) -> Heard {
        let sound = (at..at + len).map(|i| [i as f32 / 1e6; 2]).collect();
        Heard {
            at,
            each: vec![(NODE, sound)],
            late: Some(at as f64),
        }
    }

    fn taking(name: &str, live: bool) -> (PathBuf, Taking) {
        let name = format!("supersilvia-taking-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&path);
        let want = Want {
            node: NODE,
            path: path.clone(),
            wide: false,
            live,
        };
        (path, Taking::start(1000, vec![want]))
    }

    fn wait(taking: &Taking) -> Taken {
        for _ in 0..500 {
            if let Some(mut done) = taking.done() {
                return done.remove(0);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("it never ended");
    }

    #[test]
    fn a_piece_is_where_it_belongs() {
        let (path, taking) = taking("a.wav", false);
        let tap = taking.tap();
        // From before the take, with a hole in it.
        for at in [900, 1100, 1500] {
            tap.hear(piece(at, 200));
        }
        taking.stop(1600);
        let taken = wait(&taking);
        assert_eq!((taken.len, taken.begins, taken.error), (600, 0.0, None));
        let there = read(&path, 1);
        assert_eq!(there.len(), 700);
        std::fs::remove_file(&path).unwrap();
        for (i, v) in there.iter().enumerate() {
            let at = i as i64 + 1000;
            let hole = (1300..1500).contains(&at);
            assert_eq!(*v, if hole { 0.0 } else { at as f32 / 1e6 }, "{at}");
        }
    }

    #[test]
    fn a_piece_put_back_takes_the_place_of_what_was_there() {
        let (path, taking) = taking("b.wav", true);
        let tap = taking.tap();
        tap.hear(piece(1000, 1000));
        tap.hear(piece(1800, 500));
        taking.stop(2300);
        let taken = wait(&taking);
        // As late as the middle of what was said of it.
        let ahead = AHEAD as usize;
        assert_eq!(
            (taken.len, taken.begins),
            (AHEAD + 1300, AHEAD as f64 + 1800.0)
        );
        let there = read(&path, 1).split_off(ahead);
        for (i, v) in there.iter().enumerate() {
            assert!((v - (i as f32 + 1000.0) / 1e6).abs() < 1e-7, "{i}");
        }
        assert_eq!(there.len(), 1300);
        std::fs::remove_file(&path).unwrap();
    }

    /// What is on no clock but the take's own begins where the take does, past what is kept ahead of it.
    #[test]
    fn what_comes_on_time_is_not_put_back() {
        let (path, taking) = taking("d.wav", true);
        let mut heard = piece(1000, 1000);
        heard.late = None;
        taking.tap().hear(heard);
        taking.stop(2000);
        let taken = wait(&taking);
        std::fs::remove_file(&path).unwrap();
        assert_eq!((taken.len, taken.begins), (AHEAD + 1000, AHEAD as f64));
    }

    /// What cannot be written is said while the rest is still played, and the take is as long as what is
    /// there.
    #[test]
    fn a_file_that_cannot_be_made_is_said_at_once() {
        let want = Want {
            node: NODE,
            path: std::env::temp_dir().join("supersilvia-no-such-folder/a.wav"),
            wide: false,
            live: false,
        };
        let taking = Taking::start(1000, vec![want]);
        assert_eq!(taking.faults().count(), 1);
        taking.tap().hear(piece(1000, 4800));
        let since = Instant::now();
        taking.stop(5800);
        let taken = wait(&taking);
        assert!(since.elapsed() < WAITS, "it waits for nothing more");
        assert!(taken.len == 0 && taken.error.is_some());
        assert!(taking.waves()[0].1.lock().unwrap().peaks.is_empty());
    }

    /// A track that has written two pieces, the second of them after `then`.
    fn broken(name: &str, then: impl FnOnce(&mut Track)) -> (i64, Track, Vec<f32>) {
        let name = format!("supersilvia-taking-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut track = Track::new(Want {
            node: NODE,
            path: path.clone(),
            wide: false,
            live: false,
        });
        track.put(0, &vec![[0.5; 2]; 4800], None);
        then(&mut track);
        let was = track.len;
        for k in 0..3 {
            track.put(was + k * 4800, &vec![[0.5; 2]; 4800], None);
        }
        let said = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let samples = said[44..].as_chunks().0.iter();
        let samples = samples.map(|b| f32::from_le_bytes(*b));
        (was, track, samples.collect())
    }

    /// A disk that is full ends it there: it grows no longer, and what was written stays.
    #[test]
    fn a_take_ends_where_it_cannot_be_written() {
        let (was, track, there) = broken("e.wav", |track| {
            // One that is only read takes nothing.
            track.file = Some(File::open(&track.want.path).unwrap());
        });
        assert!(track.file.is_none() && track.fault.get().is_some());
        assert_eq!(track.wave.lock().unwrap().peaks.len(), 10);
        assert_eq!((track.finish(Some(19_200)).len, was), (4800, 4800));
        assert_eq!(there, vec![0.5; 4800]);
    }

    /// A file ends before its header can no longer say how long it is.
    #[test]
    fn a_take_ends_where_its_file_is_full() {
        let full = (MOST / 4) as i64;
        let mut track = Track::new(Want {
            node: NODE,
            path: std::env::temp_dir()
                .join(format!("supersilvia-taking-{}-f.wav", std::process::id())),
            wide: false,
            live: false,
        });
        // As if so much of it had been written.
        track.len = full - 100;
        let too_much = track.save(track.len, &[[0.5; 2]; 101]);
        assert!(too_much.unwrap_err().to_string().contains("4 GB"));
        track.fail(&io::Error::other("full"));
        let bytes = std::fs::read(&track.want.path).unwrap();
        std::fs::remove_file(&track.want.path).unwrap();
        let said = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(i64::from(said(40)), (full - 100) * 4);
        assert_eq!(u64::from(said(4)), u64::from(said(40)) + 36);
    }

    /// Nothing is ever closed, as where the computer stops, and what is there plays.
    #[test]
    fn a_file_is_whole_while_it_is_written() {
        let (path, taking) = taking("c.wav", false);
        let tap = taking.tap();
        for k in 0..30 {
            tap.hear(piece(1000 + k * 4800, 4800));
        }
        let mut there = Vec::new();
        for _ in 0..500 {
            there = read(&path, 1);
            if there.len() >= RATE as usize * 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(there.len() >= RATE as usize * 2);
        assert!(taking.done().is_none());
        let peaks = taking.waves()[0].1.lock().unwrap().peaks.len();
        assert!(peaks >= 200);
        std::fs::remove_file(&path).unwrap();
    }
}
