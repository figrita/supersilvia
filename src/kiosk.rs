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
//! pictures. The window is watched apart ([`Pulse::painted`]), since a desktop stops asking a
//! window to draw while its projector is off: one that has drawn and then not for [`UNPAINTED`] is
//! not well, and one that never drew yet is waiting for a display. So a projector switched off
//! for the night costs one restart, and not one after another until morning.
//!
//! **How it ends.** A show that ends with success was left by a hand, and the keeper goes too. Any
//! other end is one to come back from.

use jiff::civil::{DateTime, Time};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read as _, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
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
    log.say(&format!(
        "supersilvia {} shows {}{}",
        env!("CARGO_PKG_VERSION"),
        named.display(),
        (asked.restart_at)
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
        asked.restart_at,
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
#[derive(Clone, Default)]
pub struct Pulse(Arc<Beats>);

#[derive(Default)]
struct Beats {
    /// Pictures the synth has published.
    drawn: AtomicU64,
    /// Frames the window has painted.
    painted: AtomicU64,
    /// The keeper has been asked for a restart.
    restart: AtomicBool,
}

impl Pulse {
    /// The synth published a picture.
    pub fn drew(&self) {
        self.0.drawn.fetch_add(1, Ordering::Relaxed);
    }

    /// The window painted a frame.
    pub fn painted(&self) {
        self.0.painted.fetch_add(1, Ordering::Relaxed);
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
    /// asked for the end or gone. A show that does not close is ended here.
    pub fn start(&self, close: impl FnOnce() + Send + 'static) {
        let beats = Arc::clone(&self.0);
        std::thread::spawn(move || {
            let mut health = Health::default();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let drawn = beats.drawn.load(Ordering::Relaxed);
                let painted = beats.painted.load(Ordering::Relaxed);
                if health.well(drawn, painted, Instant::now()) {
                    tell(ALIVE);
                }
            }
        });
        std::thread::spawn(move || {
            let mut nothing = Vec::new();
            let _ = std::io::stdin().lock().read_to_end(&mut nothing);
            log::info!("the keeper asked the show to end");
            close();
            // A window with no display to draw on hears no close.
            std::thread::sleep(ENDING);
            crate::app::crashlog::closed();
            std::process::exit(0);
        });
    }
}

/// Say a line to the keeper.
fn tell(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// Whether the show is drawing, from two counts read now and then.
#[derive(Default)]
struct Health {
    drawn: u64,
    painted: u64,
    /// When the window last painted, once it has.
    last: Option<Instant>,
    unwell: bool,
}

impl Health {
    fn well(&mut self, drawn: u64, painted: u64, now: Instant) -> bool {
        if painted != self.painted {
            (self.painted, self.last) = (painted, Some(now));
        }
        let drawing = drawn != self.drawn;
        self.drawn = drawn;
        let stuck = self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) > UNPAINTED);
        let well = drawing && !stuck;
        if !well && !self.unwell {
            let what = if stuck { "window" } else { "synth" };
            log::warn!("the {what} has stopped drawing");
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
            assert!(waiting.well(s, 0, at(s)), "no display yet, at {s}");
        }
        assert!(!waiting.well(199, 0, at(200)), "the synth stopped");

        let mut shown = Health::default();
        for s in 1..=60 {
            assert!(shown.well(s, 1, at(s)), "drawn once, at {s}");
        }
        assert!(!shown.well(70, 1, at(70)));
        assert!(shown.well(71, 2, at(71)), "and drawn again");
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
