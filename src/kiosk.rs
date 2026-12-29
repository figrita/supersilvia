// SPDX-License-Identifier: AGPL-3.0-or-later

//! `supersilvia --kiosk friday/`: a project shown as an installation, with nobody at the keyboard.
//!
//! **Two processes.** The one the flag starts is the *keeper*. It opens no window and no GPU; it
//! starts the *show*, the same executable with [`SHOW`], and starts it again whenever it ends or
//! goes quiet: at once, then after 5 seconds, then 30, then every minute, until one has run for
//! [`Timing::settled`]. The show is the ordinary app with the editor put away (`app::kiosk`).
//!
//! **Two pipes between them, and nothing else.** The show writes [`ALIVE`] on its stdout every
//! second it is well, and the keeper stops one that has been quiet for [`Timing::silent`]. It writes
//! [`RESTART`] to be started afresh, at once ([`Pulse::restart`]). The keeper holds the show's stdin
//! open and closes it to ask for an end, which is also what the system does when the keeper itself
//! dies, so a show never outlives its keeper.
//!
//! **Well means drawing.** The line is written while the synth's thread goes on publishing
//! pictures. Each window is watched apart ([`Pulse::window`]), since a desktop stops asking a
//! window to draw while its projector is off: one that has been drawing and then not for
//! [`UNPAINTED`] is not well, and one that has not begun is waiting for its display. So a projector
//! switched off for the night costs one restart, and not one after another until morning. A window
//! closed because its display was unplugged is no longer watched, and costs none.
//!
//! **How it ends.** A show that ends with success was left by a hand, and the keeper goes too. Any
//! other end is one to come back from.

use jiff::civil::{DateTime, Time};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read as _, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

/// The flag a person types.
pub const FLAG: &str = "--kiosk";
/// The flag the keeper starts the show with. Not a person's: it needs the keeper's two pipes.
pub const SHOW: &str = "--kiosk-show";
/// The flag the editor starts itself with to try a project: see [`try_out`]. Not a person's.
pub const TRY: &str = "--kiosk-try";
/// `--restart-at 04:00`, between [`FLAG`] and the project.
pub const RESTART_AT: &str = "--restart-at";
/// The line that says the show is well.
const ALIVE: &str = "alive";
/// The line that asks to be started afresh.
const RESTART: &str = "restart";
/// The keeper's log, beside the app's own.
pub const LOG: &str = "kiosk.log";
/// The log before it, once [`LOG`] has reached [`LOG_CAP`].
pub const OLD_LOG: &str = "kiosk-old.log";
/// The most [`LOG`] grows to, in bytes: with [`OLD_LOG`], years of a show that behaves.
const LOG_CAP: u64 = 1 << 20;
/// How long a window that has drawn may go without before the show is not well.
pub const UNPAINTED: Duration = Duration::from_secs(60);
/// How many failures in a row end a try.
const TRIES: usize = 3;
/// How many frames say that a window is being drawn. One opened on a display that is off paints
/// its first few before anybody asks it to, and then waits.
const DRAWING: u64 = 10;
/// How long `Escape` is held to leave, in seconds: longer than a cat or a cleaning cloth.
pub const LEAVE_S: f64 = 3.0;
/// How long a show asked to end is given to do it by itself, from its own side.
const ENDING: Duration = Duration::from_secs(5);

/// What `--kiosk` was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub project: PathBuf,
    /// The time of day the show is started afresh.
    pub restart_at: Option<Time>,
}

impl Asked {
    /// Read the arguments after [`FLAG`].
    ///
    /// # Errors
    /// What is wrong with them, for the terminal.
    pub fn read(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let (mut project, mut restart_at) = (None, None);
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == RESTART_AT {
                let time = args.next().unwrap_or_default();
                let time = time.to_string_lossy();
                restart_at = Some(time_of_day(&time).ok_or_else(|| {
                    format!("{RESTART_AT} takes a time of day such as 04:00, and not \"{time}\"")
                })?);
            } else if arg.to_string_lossy().starts_with("--") {
                return Err(format!("{FLAG} has no {}", arg.to_string_lossy()));
            } else if project.replace(PathBuf::from(&arg)).is_some() {
                return Err(format!("{FLAG} shows one project"));
            }
        }
        Ok(Self {
            project: project.ok_or_else(|| format!("{FLAG} needs the project to show"))?,
            restart_at,
        })
    }
}

/// `HH:MM`, on the 24-hour clock.
pub fn time_of_day(text: &str) -> Option<Time> {
    let (hour, minute) = text.split_once(':')?;
    if minute.len() != 2 {
        return None;
    }
    Time::new(hour.parse().ok()?, minute.parse().ok()?, 0, 0).ok()
}

/// How patient the keeper is.
#[derive(Debug, Clone)]
pub struct Timing {
    /// How long a show may say nothing, once it has said it is well.
    pub silent: Duration,
    /// How long it may take to say so the first time: a cold start on a slow machine.
    pub starting: Duration,
    /// How long one asked to end is waited for before it is stopped.
    pub ending: Duration,
    /// The waits before the first, second, third… start after one that failed. The last is every
    /// one after it.
    pub waits: Vec<Duration>,
    /// A show that ran this long did not fail to start, so the waits begin again.
    pub settled: Duration,
    /// How often the keeper looks.
    pub look: Duration,
    /// How many shows in a row may fail before the keeper gives up, or `None` for never.
    pub tries: Option<usize>,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            silent: Duration::from_secs(15),
            starting: Duration::from_secs(120),
            ending: Duration::from_secs(10),
            waits: [0, 5, 30, 60].map(Duration::from_secs).to_vec(),
            settled: Duration::from_secs(600),
            look: Duration::from_millis(250),
            tries: None,
        }
    }
}

/// Why a show is no longer running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// By a hand: it ended and said all was well.
    Left,
    Failed(ExitStatus),
    /// It went quiet, and was stopped.
    Silent,
    /// The keeper asked, for the daily restart.
    Daily,
    /// The keeper asked, because the show had: [`Pulse::restart`].
    Asked,
}

/// Whether `at` came round between two readings of the clock.
fn came_round(last: DateTime, now: DateTime, at: Time) -> bool {
    let today = now.date().to_datetime(at);
    last < today && today <= now
}

/// Keep `show` running until a hand ends it. `now` is the wall clock; `say` is told what
/// happened, a line at a time.
pub fn keep(
    show: &mut dyn FnMut() -> Command,
    timing: &Timing,
    restart_at: Option<Time>,
    now: &dyn Fn() -> DateTime,
    say: &mut dyn FnMut(&str),
) {
    let mut failures = 0;
    loop {
        let started = Instant::now();
        let ended = match start(&mut show()) {
            Ok((mut child, said)) => {
                say("the show has started");
                watch(&mut child, &said, timing, restart_at, now)
            }
            Err(e) => {
                say(&format!("the show could not be started: {e}"));
                Ended::Silent
            }
        };
        if started.elapsed() >= timing.settled {
            failures = 0;
        }
        match ended {
            Ended::Left => {
                say("the show was left");
                return;
            }
            Ended::Daily => {
                say("the daily restart");
                failures = 0;
                continue;
            }
            Ended::Asked => {
                say("a restart was asked for");
                continue;
            }
            Ended::Failed(status) => say(&format!("the show ended: {status}")),
            Ended::Silent => say("the show stopped answering, and was stopped"),
        }
        let wait = timing
            .waits
            .get(failures)
            .or(timing.waits.last())
            .copied()
            .unwrap_or_default();
        failures += 1;
        if timing.tries.is_some_and(|tries| failures >= tries) {
            say("the show does not run, and is not tried again");
            return;
        }
        if !wait.is_zero() {
            say(&format!("starting it again in {} seconds", wait.as_secs()));
        }
        std::thread::sleep(wait);
    }
}

/// What a show says on its stdout.
#[derive(Clone, Copy)]
enum Line {
    Alive(Instant),
    Restart,
}

/// Start the show, with a thread reading its stdout, which hands on each [`Line`] as it comes.
fn start(command: &mut Command) -> std::io::Result<(Child, mpsc::Receiver<Line>)> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let (tx, rx) = mpsc::channel();
    if let Some(out) = child.stdout.take() {
        // Read to its end whatever is in it, so a library that prints never fills the pipe.
        std::thread::spawn(move || {
            for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                let line = match line.trim_ascii() {
                    l if l == ALIVE.as_bytes() => Line::Alive(Instant::now()),
                    l if l == RESTART.as_bytes() => Line::Restart,
                    _ => continue,
                };
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
    }
    Ok((child, rx))
}

/// Watch one show to its end.
fn watch(
    child: &mut Child,
    said: &mpsc::Receiver<Line>,
    timing: &Timing,
    restart_at: Option<Time>,
    now: &dyn Fn() -> DateTime,
) -> Ended {
    let (mut heard, mut patience) = (Instant::now(), timing.starting);
    let mut last = now();
    loop {
        let mut restart = false;
        for line in said.try_iter() {
            match line {
                Line::Alive(at) => (heard, patience) = (at, timing.silent),
                Line::Restart => restart = true,
            }
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ended::Left,
            Ok(Some(status)) => return Ended::Failed(status),
            Ok(None) => {}
            Err(_) => {
                stop(child);
                return Ended::Silent;
            }
        }
        if heard.elapsed() > patience {
            stop(child);
            return Ended::Silent;
        }
        if restart {
            end(child, timing);
            return Ended::Asked;
        }
        let time = now();
        if restart_at.is_some_and(|at| came_round(last, time, at)) {
            end(child, timing);
            return Ended::Daily;
        }
        last = time;
        std::thread::sleep(timing.look);
    }
}

/// Ask the show to end, and stop it where it has not in time.
fn end(child: &mut Child, timing: &Timing) {
    drop(child.stdin.take());
    let asked = Instant::now();
    while asked.elapsed() < timing.ending {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(timing.look);
    }
    stop(child);
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// The keeper, from the command line to its exit code: 0 where a hand ended the show, 2 where it
/// could not begin.
pub fn keeper(args: impl IntoIterator<Item = OsString>) -> i32 {
    keeper_with(args, &Timing::default())
}

/// Try a project as an installation, and start the editor on it again once the show has been left.
/// One that fails [`TRIES`] times in a row is given up on, since there is no window to leave.
pub fn try_out(project: OsString) -> i32 {
    let timing = Timing {
        tries: Some(TRIES),
        ..Timing::default()
    };
    keeper_with([project.clone()], &timing);
    let program = crate::app::restart::executable();
    match program.and_then(|exe| Command::new(exe).arg(project).spawn()) {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("supersilvia: the editor could not be started again: {e}");
            1
        }
    }
}

fn keeper_with(args: impl IntoIterator<Item = OsString>, timing: &Timing) -> i32 {
    let asked = match Asked::read(args) {
        Ok(asked) => asked,
        Err(why) => return refuse(&why),
    };
    let folder = crate::app::crashlog::folder();
    if let Some(folder) = &folder {
        let _ = std::fs::create_dir_all(folder);
    }
    // One keeper on a computer: a second beside it would put a second show over the first.
    let held = folder
        .as_ref()
        .map(|dir| crate::platform::dirs::claim(&dir.join("kiosk.lock")));
    if matches!(held, Some(Ok(None))) {
        return refuse("a show is running as an installation already");
    }
    let mut log = Log {
        folder: folder.clone(),
    };
    let named = std::path::absolute(&asked.project).unwrap_or_else(|_| asked.project.clone());
    // A project on a drive the computer has not found yet is waited for. A folder that is there
    // and is no project is a mistake in what was typed.
    if named.exists() && crate::project::enclosing(&named).is_none() {
        return refuse(&format!("{} is not a project", named.display()));
    }
    if !named.exists() {
        log.say(&format!("waiting for {}", named.display()));
        while !named.exists() {
            std::thread::sleep(Duration::from_secs(5));
        }
    }
    let restart_at = restart_time(asked.restart_at, &named, &mut |line| log.say(line));
    log.say(&format!(
        "supersilvia {} shows {}{}",
        env!("CARGO_PKG_VERSION"),
        named.display(),
        restart_at
            .map(|at| format!(", started afresh every day at {}", at.strftime("%H:%M")))
            .unwrap_or_default()
    ));
    let mut show = || {
        let program =
            crate::app::restart::executable().unwrap_or_else(|_| PathBuf::from("supersilvia"));
        let mut command = Command::new(program);
        command.arg(SHOW).arg(&named);
        command
    };
    keep(
        &mut show,
        timing,
        restart_at,
        &|| jiff::Zoned::now().datetime(),
        &mut |line| {
            log.say(line);
            // Why, in the show's own words, where it wrote any before it went.
            if line.starts_with("the show ended")
                && let Some(why) = folder
                    .as_deref()
                    .and_then(crate::app::crashlog::reason_left)
            {
                log.say(&format!("it said: {why}"));
            }
        },
    );
    0
}

/// When the show is started afresh each day: as the command line `asked`, or else as the project
/// at `path` says. A project that says it badly has no daily restart, and `say` is told.
pub fn restart_time(asked: Option<Time>, path: &Path, say: &mut dyn FnMut(&str)) -> Option<Time> {
    if asked.is_some() {
        return asked;
    }
    let root = crate::project::enclosing(path)?;
    let text = match crate::project::Project::installation_at(&root) {
        Ok(installation) => installation.restart_at?,
        Err(e) => {
            say(&format!(
                "no daily restart: the project could not be read: {e}"
            ));
            return None;
        }
    };
    let time = time_of_day(&text);
    if time.is_none() {
        say(&format!(
            "no daily restart: the project says \"{text}\", which is not a time of day such as 04:00"
        ));
    }
    time
}

fn refuse(why: &str) -> i32 {
    eprintln!("supersilvia: {why}\nUsage: supersilvia {FLAG} [{RESTART_AT} HH:MM] <project>");
    2
}

/// The keeper's log: when each show started and why the last one ended, on stderr too.
struct Log {
    folder: Option<PathBuf>,
}

impl Log {
    fn say(&mut self, line: &str) {
        eprintln!("supersilvia: {line}");
        if let Some(folder) = &self.folder {
            let now = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S").to_string();
            let _ = write_log(folder, &format!("{now} {line}\n"), LOG_CAP);
        }
    }
}

/// Add to the log in `folder`, starting another where it has reached `cap`.
fn write_log(folder: &Path, line: &str, cap: u64) -> std::io::Result<()> {
    let path = folder.join(LOG);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() >= cap) {
        std::fs::rename(&path, folder.join(OLD_LOG))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

/// Whether this process is a show, which puts no box up on the desktop: nobody is there to
/// answer one, and the keeper waits for the process to end.
static SHOWING: AtomicBool = AtomicBool::new(false);

/// This process is a show.
pub fn show() {
    SHOWING.store(true, Ordering::Relaxed);
}

pub fn is_show() -> bool {
    SHOWING.load(Ordering::Relaxed)
}

/// The show's side of the two pipes.
#[derive(Debug, Clone, Default)]
pub struct Pulse(Arc<Beats>);

/// One show has one, so it is the same where it is the same beats.
impl PartialEq for Pulse {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Pulse {}

#[derive(Debug, Default)]
struct Beats {
    /// Pictures the synth has published.
    drawn: AtomicU64,
    /// Frames each window has painted, in the order they opened, for as long as each is there.
    windows: Mutex<Windows>,
    /// When `Escape` went down in a picture window, while it is held.
    escape: Mutex<Option<Instant>>,
    /// The keeper has been asked for a restart.
    restart: AtomicBool,
}

#[derive(Debug, Default)]
struct Windows {
    opened: u64,
    painted: Vec<(u64, Arc<AtomicU64>)>,
}

/// A window of the show, which is watched until this is dropped. One dropped by a panic goes on
/// being watched, so a window whose thread died is missed, and one that was closed is not.
#[derive(Debug)]
pub struct Beat {
    pulse: Pulse,
    which: u64,
    painted: Arc<AtomicU64>,
}

impl Beat {
    /// The window painted a frame.
    pub fn painted(&self) {
        self.painted.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for Beat {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let mut windows = locked(&self.pulse.0.windows);
            windows.painted.retain(|(which, _)| *which != self.which);
        }
    }
}

fn locked<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Pulse {
    /// The synth published a picture.
    pub fn drew(&self) {
        self.0.drawn.fetch_add(1, Ordering::Relaxed);
    }

    /// A window has opened, to be watched.
    pub fn window(&self) -> Beat {
        let painted = Arc::new(AtomicU64::new(0));
        let mut windows = locked(&self.0.windows);
        windows.opened += 1;
        let which = windows.opened;
        windows.painted.push((which, Arc::clone(&painted)));
        Beat {
            pulse: self.clone(),
            which,
            painted,
        }
    }

    /// Which windows there are, and how many frames each has painted.
    fn windows(&self) -> Vec<(u64, u64)> {
        let windows = locked(&self.0.windows);
        let painted = windows.painted.iter();
        painted
            .map(|(which, painted)| (*which, painted.load(Ordering::Relaxed)))
            .collect()
    }

    /// `Escape` went down in a picture window, or came up, or the keyboard left it. Kept here and
    /// not told to the app, whose own window may be on a display that is off, and hears nothing.
    pub fn escape(&self, down: bool) {
        let mut escape = locked(&self.0.escape);
        *escape = down.then(|| escape.unwrap_or_else(Instant::now));
    }

    /// Whether `Escape` has been held in a picture window for long enough to leave.
    fn left(&self, now: Instant) -> bool {
        locked(&self.0.escape)
            .is_some_and(|since| now.saturating_duration_since(since).as_secs_f64() >= LEAVE_S)
    }

    /// Ask the keeper to start the show afresh. It is asked once, however often this is called.
    pub fn restart(&self) {
        if !self.0.restart.swap(true, Ordering::Relaxed) {
            log::info!("asking the keeper for a restart");
            tell(RESTART);
        }
    }

    /// Whether [`Self::restart`] has been called.
    pub fn restart_asked(&self) -> bool {
        self.0.restart.load(Ordering::Relaxed)
    }

    /// Say every second that the show is well, while it is, and call `close` once the keeper has
    /// asked for the end or gone, or `Escape` was held in a picture window. A show that does not
    /// close is ended here.
    pub fn start(&self, close: impl Fn() + Send + Sync + 'static) {
        /// How often `Escape` is looked at.
        const LOOK: Duration = Duration::from_millis(250);
        let close = Arc::new(close);
        let end = move || {
            close();
            // A window with no display to draw on hears no close.
            std::thread::sleep(ENDING);
            crate::app::crashlog::closed();
            std::process::exit(0);
        };
        let pulse = self.clone();
        let leave = end.clone();
        std::thread::spawn(move || {
            let mut health = Health::default();
            loop {
                for _ in 0..4 {
                    std::thread::sleep(LOOK);
                    if pulse.left(Instant::now()) {
                        log::info!("Escape was held: leaving");
                        leave();
                    }
                }
                let drawn = pulse.0.drawn.load(Ordering::Relaxed);
                if health.well(drawn, &pulse.windows(), Instant::now()) {
                    tell(ALIVE);
                }
            }
        });
        std::thread::spawn(move || {
            let mut nothing = Vec::new();
            let _ = std::io::stdin().lock().read_to_end(&mut nothing);
            log::info!("the keeper asked the show to end");
            end();
        });
    }
}

/// Say a line to the keeper.
fn tell(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// Whether the show is drawing, from counts read now and then.
#[derive(Default)]
struct Health {
    drawn: u64,
    /// Each window's count, and when it last moved.
    windows: BTreeMap<u64, (u64, Instant)>,
    unwell: bool,
}

impl Health {
    /// `windows` is which there are and how many frames each has painted.
    fn well(&mut self, drawn: u64, windows: &[(u64, u64)], now: Instant) -> bool {
        self.windows = (windows.iter())
            .map(|&(which, painted)| {
                let before = self.windows.get(&which).copied();
                let same = before.filter(|(count, _)| *count == painted);
                (which, same.unwrap_or((painted, now)))
            })
            .collect();
        let drawing = drawn != self.drawn;
        self.drawn = drawn;
        let stuck = (self.windows.values()).any(|(painted, last)| {
            *painted >= DRAWING && now.saturating_duration_since(*last) > UNPAINTED
        });
        let well = drawing && !stuck;
        if !well && !self.unwell {
            let what = if stuck { "a window" } else { "the synth" };
            log::warn!("{what} has stopped drawing");
        }
        self.unwell = !well;
        well
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::{date, time};

    fn read(args: &[&str]) -> Result<Asked, String> {
        Asked::read(args.iter().map(OsString::from))
    }

    #[test]
    fn the_flag_takes_a_project_and_a_time() {
        let plain = read(&["friday"]).unwrap();
        assert_eq!(plain.project, PathBuf::from("friday"));
        assert_eq!(plain.restart_at, None);
        let daily = read(&["--restart-at", "04:30", "friday"]).unwrap();
        assert_eq!(daily.restart_at, Some(time(4, 30, 0, 0)));
        assert_eq!(read(&["friday", "--restart-at", "04:30"]).unwrap(), daily);
        for wrong in [
            &[][..],
            &["friday", "saturday"],
            &["--loud", "friday"],
            &["friday", "--restart-at"],
            &["friday", "--restart-at", "25:00"],
            &["friday", "--restart-at", "4"],
            &["friday", "--restart-at", "4:5"],
        ] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_time_of_day_comes_round_once_a_day() {
        let day = |d, h, m| date(2026, 12, d).at(h, m, 0, 0);
        let at = time(4, 0, 0, 0);
        assert!(came_round(day(31, 3, 59), day(31, 4, 0), at));
        assert!(!came_round(day(31, 4, 0), day(31, 4, 1), at), "once");
        assert!(!came_round(day(31, 23, 59), day(31, 23, 59), at));
        let new_year = date(2027, 1, 1).at(0, 0, 0, 0);
        assert!(!came_round(day(31, 23, 59), new_year, at));
        assert!(came_round(day(31, 23, 59), new_year, time(0, 0, 0, 0)));
        // The clock put forward over it, and back.
        assert!(came_round(day(31, 3, 30), day(31, 4, 30), at));
        assert!(!came_round(day(31, 4, 30), day(31, 3, 30), at));
    }

    /// A window that stops being drawn is not well after a minute, and one no display has ever
    /// asked to draw is waiting, however long.
    #[test]
    fn a_show_is_well_while_it_draws() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut waiting = Health::default();
        for s in 1..200 {
            // What a window paints before its display asks for any is no beginning.
            assert!(waiting.well(s, &[(1, 2)], at(s)), "no display yet, at {s}");
        }
        assert!(!waiting.well(199, &[(1, 2)], at(200)), "the synth stopped");

        let mut shown = Health::default();
        for s in 1..=60 {
            assert!(shown.well(s, &[(1, 60)], at(s)), "drawn once, at {s}");
        }
        assert!(!shown.well(70, &[(1, 60)], at(70)));
        assert!(shown.well(71, &[(1, 61)], at(71)), "and drawn again");
    }

    /// Of several windows each is watched, and one that has gone with its display is not.
    #[test]
    fn a_window_that_has_closed_is_not_missed() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut health = Health::default();
        for s in 1..=60 {
            assert!(health.well(s, &[(1, 60 * s), (2, 60)], at(s)));
        }
        assert!(!health.well(70, &[(1, 4200), (2, 60)], at(70)), "one hangs");
        assert!(health.well(71, &[(1, 4260)], at(71)), "it was unplugged");
        assert!(
            health.well(72, &[(1, 4320), (3, 1)], at(72)),
            "and put back"
        );

        let pulse = Pulse::default();
        let (one, two) = (pulse.window(), pulse.window());
        one.painted();
        assert_eq!(pulse.windows(), [(1, 1), (2, 0)]);
        drop(one);
        assert_eq!(pulse.windows(), [(2, 0)]);
        drop(two);
        assert_eq!(pulse.windows(), []);
    }

    #[test]
    fn escape_is_held_and_not_tapped() {
        let pulse = Pulse::default();
        let later = |s| Instant::now() + Duration::from_secs_f64(s);
        assert!(!pulse.left(later(100.0)));
        pulse.escape(true);
        pulse.escape(true);
        assert!(!pulse.left(later(LEAVE_S - 1.0)));
        assert!(pulse.left(later(LEAVE_S)));
        pulse.escape(false);
        assert!(!pulse.left(later(100.0)));
    }

    #[test]
    fn the_log_keeps_to_its_size() {
        let dir = std::env::temp_dir().join(format!("ssw-kiosk-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in 0..100 {
            write_log(&dir, &format!("line {n}\n"), 64).unwrap();
        }
        let read = |name| std::fs::read_to_string(dir.join(name)).unwrap();
        assert!(read(LOG).ends_with("line 99\n"));
        assert!(read(LOG).len() + read(OLD_LOG).len() < 200);
        std::fs::remove_dir_all(&dir).ok();
    }
}
