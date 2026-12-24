// SPDX-License-Identifier: AGPL-3.0-or-later

//! A voice being recorded: one input, listened to from [`Take::start`] until it is stopped, and
//! written to a file as it comes.
//!
//! A [`Take`] has a thread of its own, which makes the file, opens the input, writes and closes
//! both. Whoever holds the take reads how far it is ([`Take::heard`]) and never waits for a device
//! or for the disk.
//!
//! **What was said is kept, however the take ends.** The file is a WAV of 16-bit samples at
//! [`RATE`], which is what [`super::Track`] plays, so it is heard as it was written. Its header
//! says how long it is and is written again every second ([`Wav::settle`]): an input that is
//! unplugged or a disk that fills up ends the take with all of it there, and a machine that stops
//! dead loses the last second.
//!
//! **A sample's place in the file is when it was said.** Where the device leaves some out, as much
//! silence stands for them, or everything after would be early. The first sample's moment is the
//! pipeline's own stamp on it ([`Heard::first`]), and not when it got here.

use super::loudness::{self, STRETCHES};
use super::track::RATE;
use crate::platform::Head;
use crate::timeline::wave::Wave;
use std::fs::File;
use std::io::{ErrorKind, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How the element that opens an input is found from the input's name.
pub type Opens = fn(&str) -> Result<Head, String>;

/// An input to record.
#[derive(Debug, Clone)]
pub struct Input {
    /// What `opens` knows it by.
    pub name: String,
    /// What a person knows it by.
    pub label: String,
    pub opens: Opens,
}

/// The file a take goes into, just made.
#[derive(Debug)]
pub struct Made {
    pub file: File,
    pub path: PathBuf,
    /// What a clip of it names.
    pub reference: String,
}

/// How far a take is.
#[derive(Debug, Clone, Default)]
pub struct Heard {
    /// The file, once there is one. None after a take that kept nothing.
    pub file: Option<String>,
    /// When the first sample was said.
    pub first: Option<Instant>,
    /// How many samples there are.
    pub samples: u64,
    /// How loud it is along its length so far.
    pub wave: Arc<Wave>,
    /// It is over and both are closed.
    pub done: bool,
    /// Why it ended, where nobody asked it to.
    pub failed: Option<String>,
}

impl Heard {
    /// How long it is, in seconds.
    pub fn seconds(&self) -> f64 {
        self.samples as f64 / f64::from(RATE)
    }
}

/// One recording. See the module. Dropped, it ends as if stopped, by itself.
#[derive(Debug)]
pub struct Take {
    heard: Arc<Mutex<Heard>>,
    asked: Arc<AtomicU8>,
}

/// What a take was asked, most binding last.
const GO_ON: u8 = 0;
const STOP: u8 = 1;
const DISCARD: u8 = 2;

/// How long a take waits for a block before it looks at what it was asked.
const LOOK: Duration = Duration::from_millis(20);

/// How long an input may give nothing before it counts as gone: opening one that sleeps can take
/// some seconds, and one that is open gives silence as sound.
const OPENING: Duration = Duration::from_secs(8);
const GONE: Duration = Duration::from_secs(3);

impl Take {
    /// Open `input` and keep what it hears in the file that `make` makes, both on the take's own
    /// thread.
    ///
    /// # Errors
    /// There is no thread to be had.
    pub fn start(
        input: Input,
        make: impl FnOnce() -> Result<Made, String> + Send + 'static,
    ) -> Result<Self, String> {
        let take = Self {
            heard: Arc::default(),
            asked: Arc::default(),
        };
        let (heard, asked) = (Arc::clone(&take.heard), Arc::clone(&take.asked));
        std::thread::Builder::new()
            .name("voice".to_string())
            .spawn(move || {
                let failed = run(&input, make, &heard, &asked).err();
                if let Some(why) = &failed {
                    log::warn!("recording {}: {why}", input.label);
                }
                let mut heard = lock(&heard);
                heard.failed = failed;
                heard.done = true;
            })
            .map_err(|e| e.to_string())?;
        Ok(take)
    }

    pub fn heard(&self) -> Heard {
        lock(&self.heard).clone()
    }

    /// Close the input, and keep what there is.
    pub fn stop(&self) {
        self.asked.fetch_max(STOP, Ordering::Relaxed);
    }

    /// Close the input, and keep nothing.
    pub fn discard(&self) {
        self.asked.fetch_max(DISCARD, Ordering::Relaxed);
    }
}

impl Drop for Take {
    fn drop(&mut self) {
        self.stop();
    }
}

fn lock(heard: &Mutex<Heard>) -> std::sync::MutexGuard<'_, Heard> {
    heard.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A take from its first moment to its last.
fn run(
    input: &Input,
    make: impl FnOnce() -> Result<Made, String>,
    heard: &Mutex<Heard>,
    asked: &AtomicU8,
) -> Result<(), String> {
    let made = make()?;
    lock(heard).file = Some(made.reference);
    let mut wav = Wav::new(made.file);
    let ended = listen(input, &mut wav, heard, asked);
    let settled = wav.settle().map_err(|e| unwritten(&e));
    if wav.samples == 0 || asked.load(Ordering::Relaxed) == DISCARD {
        drop(wav);
        lock(heard).file = None;
        if let Err(e) = std::fs::remove_file(&made.path) {
            log::warn!("{}: {e}", made.path.display());
        }
    }
    ended.and(settled)
}

/// Write what `input` hears until the take is asked to end. The input is closed when this is over.
fn listen(
    input: &Input,
    wav: &mut Wav<File>,
    heard: &Mutex<Heard>,
    asked: &AtomicU8,
) -> Result<(), String> {
    use gstreamer::prelude::*;
    let source = (input.opens)(&input.name)?;
    let (pipeline, sink) = super::hearing(&source, ("S16LE", 1), "")?;
    // However this is left, the device goes with it.
    let pipeline = Open(pipeline);
    let gone = || format!("{} gives no sound", input.label);
    if pipeline.0.set_state(gstreamer::State::Playing).is_err() {
        return Err(refused(&pipeline.0).unwrap_or_else(gone));
    }
    let mut last = Instant::now();
    let mut stamped = None;
    let mut samples = Vec::with_capacity(4096);
    while asked.load(Ordering::Relaxed) == GO_ON {
        let wait = gstreamer::ClockTime::try_from(LOOK).unwrap_or_default();
        let Some(sample) = sink.try_pull_sample(wait) else {
            if let Some(why) = refused(&pipeline.0) {
                return Err(why);
            }
            let patience = if stamped.is_some() { GONE } else { OPENING };
            if sink.is_eos() || last.elapsed() > patience {
                return Err(gone());
            }
            continue;
        };
        last = Instant::now();
        let Some(buffer) = sample.buffer() else {
            continue;
        };
        let running = pipeline.0.current_running_time().unwrap_or_default();
        let at = buffer.pts().unwrap_or(running).min(running);
        let map = buffer.map_readable().map_err(|e| e.to_string())?;
        samples.clear();
        let words = map.as_slice().as_chunks::<2>().0;
        samples.extend(words.iter().map(|w| i16::from_le_bytes(*w)));
        let first = *stamped.get_or_insert_with(|| {
            let ago = Duration::from(running - at);
            lock(heard).first = last.checked_sub(ago).or(Some(last));
            at
        });
        let due = grid(Duration::from(at.saturating_sub(first)));
        let written = wav
            .fill(due)
            .and_then(|()| wav.write(&samples))
            .map_err(|e| unwritten(&e));
        let mut heard = lock(heard);
        heard.samples = wav.samples;
        wav.peaks.keep(&mut heard.wave);
        written?;
    }
    Ok(())
}

/// A pipeline that is closed when it is let go of.
struct Open(gstreamer::Pipeline);

impl Drop for Open {
    fn drop(&mut self) {
        use gstreamer::prelude::*;
        let _ = self.0.set_state(gstreamer::State::Null);
    }
}

/// The error on a pipeline's bus, where there is one. Its details go to the log.
fn refused(pipeline: &gstreamer::Pipeline) -> Option<String> {
    use gstreamer::prelude::*;
    let message = pipeline
        .bus()?
        .pop_filtered(&[gstreamer::MessageType::Error])?;
    let gstreamer::MessageView::Error(error) = message.view() else {
        return None;
    };
    log::warn!("voice: {}; {:?}", error.error(), error.debug());
    Some("the input stopped".to_string())
}

/// Why a file was not written, in plain words.
fn unwritten(error: &std::io::Error) -> String {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the disk is full".to_string(),
        ErrorKind::FileTooLarge => "a recording can be no longer".to_string(),
        _ => format!("the file could not be written: {error}"),
    }
}

/// How many samples go by in this long.
fn grid(time: Duration) -> u64 {
    (time.as_secs_f64() * f64::from(RATE)).round() as u64
}

/// A sound file as it is written: one channel of 16-bit samples at [`RATE`].
struct Wav<F> {
    file: F,
    /// How many samples there are, all of them written.
    samples: u64,
    /// How many of them the header says there are.
    said: Option<u64>,
    peaks: Peaks,
}

impl<F: Write + Seek> Wav<F> {
    const HEADER: u64 = 44;
    /// The most samples whose size a header can say.
    const MOST: u64 = (u32::MAX as u64 - Self::HEADER) / 2;

    fn new(file: F) -> Self {
        Self {
            file,
            samples: 0,
            said: None,
            peaks: Peaks::default(),
        }
    }

    /// Add these to the end.
    fn write(&mut self, samples: &[i16]) -> std::io::Result<()> {
        if self.said.is_none() {
            self.settle()?;
        }
        if self.samples + samples.len() as u64 > Self::MOST {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        self.file.write_all(&bytes)?;
        self.samples += samples.len() as u64;
        self.peaks.hear(samples);
        if self.samples >= self.said.unwrap_or(0) + u64::from(RATE) {
            self.settle()?;
        }
        Ok(())
    }

    /// Silence up to sample `due`, where the file is behind it by more than an input's own clock
    /// wanders.
    fn fill(&mut self, due: u64) -> std::io::Result<()> {
        let silence = [0; RATE as usize / 10];
        let mut short = due.saturating_sub(self.samples);
        if short <= super::tape::DRIFT.unsigned_abs() {
            return Ok(());
        }
        while short > 0 {
            let some = short.min(silence.len() as u64);
            self.write(&silence[..some as usize])?;
            short -= some;
        }
        Ok(())
    }

    /// Say in the header how long the file is by now. It is a whole sound file from here on,
    /// whatever happens to what is written next.
    fn settle(&mut self) -> std::io::Result<()> {
        let size = u32::try_from(self.samples * 2).unwrap_or(u32::MAX);
        let mut header = Vec::with_capacity(Self::HEADER as usize);
        header.extend(b"RIFF");
        header.extend((size.saturating_add(Self::HEADER as u32 - 8)).to_le_bytes());
        header.extend(b"WAVEfmt ");
        header.extend(16_u32.to_le_bytes());
        // Plain samples, one channel.
        header.extend(1_u16.to_le_bytes());
        header.extend(1_u16.to_le_bytes());
        header.extend(RATE.to_le_bytes());
        header.extend((RATE * 2).to_le_bytes());
        header.extend(2_u16.to_le_bytes());
        header.extend(16_u16.to_le_bytes());
        header.extend(b"data");
        header.extend(size.to_le_bytes());
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.said = Some(self.samples);
        let end = Self::HEADER + self.samples * 2;
        self.file.seek(SeekFrom::Start(end)).map(|_| ())
    }
}

/// How loud a sound is along its length, as it comes.
#[derive(Default)]
struct Peaks {
    /// The stretch that is not whole yet.
    part: Vec<f32>,
    /// Those that are, since they were last taken.
    whole: Vec<(i8, i8)>,
}

impl Peaks {
    fn hear(&mut self, samples: &[i16]) {
        for sample in samples {
            self.part.push(f32::from(*sample) / 32768.0);
            if self.part.len() == loudness::EACH {
                self.whole.push(loudness::peak(self.part.iter().copied()));
                self.part.clear();
            }
        }
    }

    /// Put what is new on the end of `wave`.
    fn keep(&mut self, wave: &mut Arc<Wave>) {
        if !self.whole.is_empty() {
            let wave = Arc::make_mut(wave);
            wave.rate = f64::from(STRETCHES);
            wave.peaks.append(&mut self.whole);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Track;
    use std::io::Cursor;
    use std::path::Path;

    /// A folder of a test's own, gone with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("supersilvia-voice-{name}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn made(&self) -> impl FnOnce() -> Result<Made, String> + Send + 'static {
            let path = self.file();
            move || {
                let file = crate::folder::create(&path).map_err(|e| e.to_string())?;
                let reference = "assets/Voice 1.wav".to_string();
                Ok(Made {
                    file,
                    path,
                    reference,
                })
            }
        }

        fn file(&self) -> PathBuf {
            self.0.join("Voice 1.wav")
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn input(opens: Opens) -> Input {
        Input {
            name: "made".to_string(),
            label: "A made input".to_string(),
            opens,
        }
    }

    fn until(take: &Take, what: impl Fn(&Heard) -> bool) -> Heard {
        let began = Instant::now();
        loop {
            let heard = take.heard();
            if what(&heard) {
                return heard;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "{heard:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn read(path: &Path) -> Vec<i16> {
        let bytes = std::fs::read(path).unwrap();
        let (header, samples) = bytes.split_at(44);
        let said = u32::from_le_bytes(header[40..].try_into().unwrap());
        assert_eq!(said as usize, samples.len(), "the header is the file's own");
        let words = samples.as_chunks::<2>().0;
        words.iter().map(|w| i16::from_le_bytes(*w)).collect()
    }

    #[test]
    fn a_file_is_heard_as_it_was_written() {
        let folder = Folder::new("exact");
        let written: Vec<i16> = (0..RATE as i32)
            .map(|n| (n * 7919 % 65536 - 32768) as i16)
            .collect();
        let mut wav = Wav::new(File::create(folder.file()).unwrap());
        for some in written.chunks(441) {
            wav.write(some).unwrap();
        }
        wav.settle().unwrap();
        assert_eq!(read(&folder.file()), written);
        let track = Track::decode(&folder.file(), &folder.0.join("cache")).unwrap();
        assert_eq!(track.len(), written.len());
        for (played, sample) in track.stretch(0, track.len(), None).iter().zip(&written) {
            assert_eq!(*played, [f32::from(*sample) / 32768.0; 2]);
        }
    }

    /// A disk with room for so many bytes.
    struct Small(Cursor<Vec<u8>>, usize);

    impl Write for Small {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let room = self.1.saturating_sub(self.0.position() as usize);
            if room == 0 {
                return Err(ErrorKind::StorageFull.into());
            }
            self.0.write(&bytes[..bytes.len().min(room)])
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Seek for Small {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.0.seek(to)
        }
    }

    /// Room for the header and 250 samples: two blocks of 100 are whole, and the half of the third
    /// that was written is not said to be there.
    #[test]
    fn a_full_disk_keeps_what_was_written_before_it() {
        let mut wav = Wav::new(Small(Cursor::default(), 44 + 500));
        wav.write(&[1; 100]).unwrap();
        wav.write(&[2; 100]).unwrap();
        let full = wav.write(&[3; 100]).unwrap_err();
        assert_eq!(unwritten(&full), "the disk is full");
        wav.settle().unwrap();
        let bytes = wav.file.0.into_inner();
        assert_eq!(bytes[40..44], 400_u32.to_le_bytes());
        assert_eq!(bytes[4..8], 436_u32.to_le_bytes());
        assert_eq!(bytes[44..46], [1, 0]);
    }

    /// The header is right every second, whatever comes after.
    #[test]
    fn a_file_is_whole_up_to_its_last_second() {
        let mut wav = Wav::new(Cursor::new(Vec::new()));
        for _ in 0..250 {
            wav.write(&[5; 480]).unwrap();
        }
        let said = &wav.file.get_ref()[40..44];
        assert_eq!(said, (2 * 48_000 * 2_u32).to_le_bytes());
    }

    /// A tenth of a second left out is as much silence. A twentieth is an input's own clock.
    #[test]
    fn what_an_input_leaves_out_is_silence() {
        let mut wav = Wav::new(Cursor::new(Vec::new()));
        wav.write(&[9; 480]).unwrap();
        wav.fill(480 + 2400).unwrap();
        assert_eq!(wav.samples, 480);
        wav.fill(480 + 4801).unwrap();
        assert_eq!(wav.samples, 5281);
        wav.write(&[9; 479]).unwrap();
        let mut wave = Arc::default();
        wav.peaks.keep(&mut wave);
        assert_eq!(wave.rate, 100.0);
        assert_eq!(wave.peaks.len(), 12);
        assert_eq!(wave.peaks[1..11], [(0, 0); 10]);
    }

    #[test]
    fn a_take_is_what_the_input_heard_until_it_was_stopped() {
        let folder = Folder::new("take");
        let from = Instant::now();
        let take = Take::start(
            input(|_| {
                Ok("audiotestsrc is-live=true wave=square volume=0.25"
                    .to_string()
                    .into())
            }),
            folder.made(),
        )
        .unwrap();
        let heard = until(&take, |h| h.samples >= 9600);
        assert_eq!(heard.file.as_deref(), Some("assets/Voice 1.wav"));
        let first = heard.first.expect("its first sample has a moment");
        assert!(from <= first && first < Instant::now());
        assert!(heard.wave.peaks.len() >= 20 && !heard.done);
        assert_eq!(heard.wave.peaks[5], (-32, 32));
        take.stop();
        let heard = until(&take, |h| h.done);
        assert_eq!(heard.failed, None);
        assert_eq!(read(&folder.file()).len() as u64, heard.samples);
        // What was said takes as long as it took to say.
        assert!(heard.seconds() <= first.elapsed().as_secs_f64() + 0.05);
    }

    #[test]
    fn a_take_thrown_away_leaves_no_file() {
        let folder = Folder::new("discard");
        let live = input(|_| Ok("audiotestsrc is-live=true".to_string().into()));
        let take = Take::start(live, folder.made()).unwrap();
        until(&take, |h| h.samples > 0);
        take.discard();
        // Stopping after it does not keep it.
        take.stop();
        let heard = until(&take, |h| h.done);
        assert_eq!((heard.file, heard.failed), (None, None));
        assert!(!folder.file().exists());
    }

    /// Five blocks of 1024 samples, and then the input is gone.
    #[test]
    fn an_input_that_goes_keeps_what_it_gave() {
        let folder = Folder::new("gone");
        let short = input(|_| {
            Ok(
                "audiotestsrc is-live=true num-buffers=5 samplesperbuffer=1024 \
                                  ! audio/x-raw,rate=48000"
                    .to_string()
                    .into(),
            )
        });
        let take = Take::start(short, folder.made()).unwrap();
        let heard = until(&take, |h| h.done);
        assert_eq!(heard.failed.as_deref(), Some("A made input gives no sound"));
        assert_eq!(heard.samples, 5120);
        assert_eq!(read(&folder.file()).len(), 5120);
    }

    /// A file on a disk with no room at all: the take says so and ends by itself.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_disk_with_no_room_ends_a_take() {
        let folder = Folder::new("full");
        let path = folder.file();
        let full = move || {
            let file = File::options().write(true).open("/dev/full");
            let reference = "assets/Voice 1.wav".to_string();
            let file = file.map_err(|e| e.to_string())?;
            Ok(Made {
                file,
                path,
                reference,
            })
        };
        let live = input(|_| Ok("audiotestsrc is-live=true".to_string().into()));
        let heard = until(&Take::start(live, full).unwrap(), |h| h.done);
        assert_eq!(heard.failed.as_deref(), Some("the disk is full"));
        assert_eq!((heard.file, heard.samples), (None, 0));
    }

    #[test]
    fn an_input_that_does_not_open_leaves_nothing() {
        let folder = Folder::new("refused");
        let take = Take::start(input(|_| Err("no such input".to_string())), folder.made());
        let heard = until(&take.unwrap(), |h| h.done);
        assert_eq!(heard.failed.as_deref(), Some("no such input"));
        assert_eq!(heard.file, None);
        assert!(!folder.file().exists());
    }
}
