// SPDX-License-Identifier: AGPL-3.0-or-later

//! OSC in: numbers and words other programs send over UDP.
//!
//! **The one socket supersilvia opens itself, and it only listens**, but for the answer to a ping
//! ([`pong`]). It is open while a node that reads it exists and closed when the last one goes, so a
//! project with no OSC In node has no port open. An installation's show whose project has remote
//! control on holds it open too ([`remote()`]). It takes messages from this computer alone unless a
//! person has asked for the network's, which is a preference and never a project's to say: a project
//! somebody else made cannot open this machine to a room. `tests/rules.rs` holds every other file to
//! naming no socket, and this folder to sending nothing but that answer.
//!
//! The shape every device here takes: a thread of its own reads the socket, and a tick takes
//! what has arrived and never waits. One [`Hub`] is shared by every node, since a port has one
//! listener, and each node has an [`Ear`] that keeps the messages at one address.
//!
//! What a message can do is come out of a node. It names no control, no file and no command. In
//! that show, and nowhere else, five addresses ask a thing each of the show itself ([`Asked`]).

mod packet;
mod pong;
mod remote;

pub use packet::Message;
pub use remote::{Asked, Remote};

use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

/// The port listened on until a person says another: what most programs that send OSC start on.
pub const PORT: u16 = 9000;

/// How long the thread waits for a packet before looking at what it is asked for again.
const POLL: Duration = Duration::from_millis(100);

/// How long a port that could not be opened is left before it is tried again.
const RETRY: Duration = Duration::from_secs(1);

/// The most messages an ear keeps for a tick that has not come. The oldest go first.
const KEPT: usize = 256;

/// The most addresses whose last message is remembered, for Learn to tell one that moves.
const REMEMBERED: usize = 1024;

/// How long an address has been quiet when the same message on it again counts as moving.
const QUIET: Duration = Duration::from_millis(600);

/// What a person has said about listening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub port: u16,
    /// Take messages from other machines on the network, not from this computer alone.
    pub network: bool,
}

impl Settings {
    fn bind(self) -> std::io::Result<UdpSocket> {
        let from = if self.network {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        let socket = UdpSocket::bind((from, self.port))?;
        socket.set_read_timeout(Some(POLL))?;
        Ok(socket)
    }
}

/// What the listener is doing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Listening {
    /// Nobody has said to: a test, or a program that has only just started.
    #[default]
    Off,
    On(Settings),
    /// The port would not open, and why. It is tried again.
    Failed(String),
}

#[derive(Default)]
struct State {
    settings: Option<Settings>,
    listening: Listening,
    ears: Vec<Weak<Mutex<Inbox>>>,
    /// The show's, in an installation with remote control on.
    remote: Weak<remote::Desk>,
    /// The thread is up. It takes itself down, under this lock, when nobody is left.
    running: bool,
    /// Each address's last message, and when.
    last: HashMap<String, (Message, Instant)>,
}

impl State {
    /// Whether nobody listens, once the ears that have gone are forgotten.
    fn is_unheard(&mut self) -> bool {
        self.ears.retain(|ear| ear.strong_count() > 0);
        self.ears.is_empty() && self.remote.strong_count() == 0
    }
}

/// The one listener.
#[derive(Default)]
struct Hub(Mutex<State>);

static HUB: LazyLock<Arc<Hub>> = LazyLock::new(Arc::default);

/// Let nodes listen, and say where. The running app's, once: until it is called nothing opens a
/// socket, which is every test.
pub fn open(settings: Settings) {
    HUB.configure(settings);
}

/// Say where to listen from now on, where listening has been let at all. The same again changes
/// nothing.
pub fn configure(settings: Settings) {
    let opened = lock(&HUB.0).settings.is_some();
    if opened {
        HUB.configure(settings);
    }
}

/// An ear on the one listener, which starts it where it was not listening.
pub fn listen() -> Ear {
    HUB.listen()
}

/// Hear what is asked of an installation's show, which starts the listener where it was not
/// listening. `restart` is called on its thread each time a restart is asked for, and must not wait.
pub fn remote(restart: impl Fn() + Send + Sync + 'static) -> Remote {
    HUB.remote(restart)
}

/// Hand a packet to every ear as though it had arrived. **For tests**, which open no socket.
#[doc(hidden)]
pub fn arrive(packet: &[u8]) {
    HUB.hear(packet, Instant::now());
}

fn lock<T>(slot: &Mutex<T>) -> MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hub {
    fn configure(self: &Arc<Self>, settings: Settings) {
        let mut state = lock(&self.0);
        if state.settings != Some(settings) {
            state.settings = Some(settings);
            self.start(&mut state);
        }
    }

    fn listen(self: &Arc<Self>) -> Ear {
        let inbox = Arc::default();
        let mut state = lock(&self.0);
        state.ears.push(Arc::downgrade(&inbox));
        self.start(&mut state);
        Ear {
            hub: Arc::clone(self),
            inbox,
        }
    }

    fn remote(self: &Arc<Self>, restart: impl Fn() + Send + Sync + 'static) -> Remote {
        let remote = Remote::new(restart);
        let mut state = lock(&self.0);
        state.remote = Arc::downgrade(&remote.0);
        self.start(&mut state);
        remote
    }

    /// Start the thread where there is something to listen for and nobody is.
    fn start(self: &Arc<Self>, state: &mut State) {
        if state.is_unheard() || state.running || state.settings.is_none() {
            return;
        }
        let hub = Arc::clone(self);
        match std::thread::Builder::new()
            .name("osc".into())
            .spawn(move || hub.run())
        {
            Ok(_) => state.running = true,
            Err(e) => state.listening = Listening::Failed(format!("no OSC thread: {e}")),
        }
    }

    fn run(&self) {
        let mut socket: Option<(Settings, UdpSocket)> = None;
        let mut buffer = vec![0; 65_536];
        loop {
            let wanted = {
                let mut state = lock(&self.0);
                if state.is_unheard() {
                    // Closed before the lock is let go of, so the next to start finds it free.
                    drop(socket.take());
                    state.running = false;
                    state.listening = Listening::Off;
                    state.last.clear();
                    return;
                }
                state.settings
            };
            let Some(wanted) = wanted else {
                std::thread::sleep(POLL);
                continue;
            };
            if socket.as_ref().is_none_or(|(at, _)| *at != wanted) {
                drop(socket.take());
                match wanted.bind() {
                    Ok(open) => {
                        log::info!("osc: listening on port {}", wanted.port);
                        lock(&self.0).listening = Listening::On(wanted);
                        socket = Some((wanted, open));
                    }
                    Err(e) => {
                        let why = if e.kind() == std::io::ErrorKind::AddrInUse {
                            format!(
                                "port {} is in use by another program: choose another in \
                                 Preferences ▸ Editing",
                                wanted.port
                            )
                        } else {
                            format!("port {} would not open: {e}", wanted.port)
                        };
                        let failed = Listening::Failed(why.clone());
                        // Tried again every second, and said once.
                        if std::mem::replace(&mut lock(&self.0).listening, failed.clone()) != failed
                        {
                            log::warn!("osc: {why}");
                        }
                        self.wait(wanted);
                        continue;
                    }
                }
            }
            let Some((_, open)) = &socket else { continue };
            // An error is a timeout, or on Windows word that an earlier packet's sender has gone.
            if let Ok((length, from)) = open.recv_from(&mut buffer) {
                let packet = &buffer[..length];
                let remote = lock(&self.0).remote.upgrade();
                if let Some(remote) = remote {
                    pong::answer(open, packet, from, remote.began.elapsed());
                }
                self.hear(packet, Instant::now());
            }
        }
    }

    /// Wait before a port is tried again, for as long as it is still the one wanted.
    fn wait(&self, wanted: Settings) {
        let until = Instant::now() + RETRY;
        while Instant::now() < until {
            std::thread::sleep(POLL);
            let mut state = lock(&self.0);
            if state.is_unheard() || state.settings != Some(wanted) {
                return;
            }
        }
    }

    fn hear(&self, packet: &[u8], at: Instant) {
        let messages = packet::read(packet);
        if messages.is_empty() {
            return;
        }
        let mut state = lock(&self.0);
        let remote = state.remote.upgrade();
        for message in messages {
            if let Some(remote) = &remote {
                remote.hear(&message);
            }
            let moved = state
                .last
                .get(&message.address)
                .is_none_or(|(last, when)| *last != message || at.duration_since(*when) > QUIET);
            for ear in state.ears.iter().filter_map(Weak::upgrade) {
                lock(&ear).hear(&message, moved, at);
            }
            if state.last.len() < REMEMBERED || state.last.contains_key(&message.address) {
                state.last.insert(message.address.clone(), (message, at));
            }
        }
    }
}

/// What has arrived for one node.
#[derive(Default)]
struct Inbox {
    address: String,
    messages: VecDeque<(Message, Instant)>,
    /// The last message at any address, on one line: what is being sent, where a node hears
    /// nothing.
    heard: Option<String>,
    learning: bool,
    learned: Option<String>,
}

impl Inbox {
    fn hear(&mut self, message: &Message, moved: bool, at: Instant) {
        self.heard = Some(format!("{} {}", message.address, message.says()));
        if self.learning && moved {
            self.learning = false;
            self.learned = Some(message.address.clone());
            self.address.clone_from(&message.address);
        }
        if self.address == message.address {
            if self.messages.len() == KEPT {
                self.messages.pop_front();
            }
            self.messages.push_back((message.clone(), at));
        }
    }
}

/// One node's hold on the listener. The last one dropped closes the port.
pub struct Ear {
    hub: Arc<Hub>,
    inbox: Arc<Mutex<Inbox>>,
}

impl Ear {
    /// Keep the messages at this address, and drop what another left.
    pub fn at(&self, address: &str) {
        let mut inbox = lock(&self.inbox);
        if inbox.address != address {
            inbox.address = address.to_string();
            inbox.messages.clear();
        }
    }

    /// Take the next address that moves as this one's: one that says something new, or speaks
    /// after a quiet. A program that repeats itself all evening is passed over.
    pub fn learn(&self, on: bool) {
        lock(&self.inbox).learning = on;
    }

    pub fn learning(&self) -> bool {
        lock(&self.inbox).learning
    }

    /// The address Learn took, said once.
    pub fn learned(&self) -> Option<String> {
        lock(&self.inbox).learned.take()
    }

    /// Every message at the address since the last take, oldest first.
    pub fn take(&self) -> VecDeque<(Message, Instant)> {
        std::mem::take(&mut lock(&self.inbox).messages)
    }

    /// The last message at any address, on one line.
    pub fn heard(&self) -> Option<String> {
        lock(&self.inbox).heard.clone()
    }

    pub fn listening(&self) -> Listening {
        lock(&self.hub.0).listening.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::packet::tests::packet;
    use super::{Ear, Hub, Listening, Message, QUIET, Settings, lock};
    use std::net::{Ipv4Addr, UdpSocket};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn number(address: &str, value: f32) -> Vec<u8> {
        packet(address, ",f", &[&value.to_be_bytes()])
    }

    fn numbers(ear: &Ear) -> Vec<f64> {
        ear.take()
            .into_iter()
            .flat_map(|(m, _)| m.numbers)
            .collect()
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A port nobody is on, as the system picks one.
    fn free() -> u16 {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket.local_addr().unwrap().port()
    }

    #[test]
    fn an_ear_keeps_its_own_address_and_no_other() {
        let hub = Arc::<Hub>::default();
        let (a, b) = (hub.listen(), hub.listen());
        a.at("/a");
        b.at("/b");
        let now = Instant::now();
        hub.hear(&number("/a", 1.0), now);
        hub.hear(&number("/b", 2.0), now);
        hub.hear(&number("/a", 3.0), now);
        assert_eq!(numbers(&a), [1.0, 3.0]);
        assert!(numbers(&a).is_empty(), "each is taken once");
        assert_eq!(a.heard().as_deref(), Some("/a 3"));
        b.at("/c");
        assert!(numbers(&b).is_empty(), "what the last address left is gone");
    }

    /// A sender's heartbeat is not what a hand moved.
    #[test]
    fn learn_takes_the_address_that_moves() {
        let hub = Arc::<Hub>::default();
        let ear = hub.listen();
        let start = Instant::now();
        hub.hear(&number("/alive", 1.0), start);
        ear.learn(true);
        hub.hear(&number("/alive", 1.0), start + QUIET / 2);
        assert!(ear.learning() && ear.learned().is_none());
        hub.hear(&number("/fader", 0.25), start + QUIET / 2);
        assert_eq!(ear.learned().as_deref(), Some("/fader"));
        assert!(!ear.learning() && ear.learned().is_none());
        assert_eq!(numbers(&ear), [0.25], "and hears the move itself");

        // A pad that only ever says 1, hit again.
        ear.learn(true);
        hub.hear(&number("/alive", 1.0), start + QUIET * 3);
        assert_eq!(ear.learned().as_deref(), Some("/alive"));
    }

    /// The port is open while an ear is, on this computer alone, and closed after the last.
    #[test]
    fn the_port_is_open_only_while_somebody_listens() {
        let hub = Arc::<Hub>::default();
        let port = free();
        let settings = Settings {
            port,
            network: false,
        };
        hub.configure(settings);
        assert!(!lock(&hub.0).running, "nobody listens yet");
        assert!(UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).is_ok());

        let ear = hub.listen();
        ear.at("/x");
        until("it never opened", || {
            ear.listening() == Listening::On(settings)
        });
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sender
            .send_to(&number("/x", 0.5), (Ipv4Addr::LOCALHOST, port))
            .unwrap();
        let mut got = Vec::new();
        until("nothing arrived", || {
            got.extend(numbers(&ear));
            !got.is_empty()
        });
        assert_eq!(got, [0.5]);

        drop(ear);
        until("it stayed open", || {
            UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
        });
    }

    /// A ping is answered to whoever sent it while a show listens, with no ear, and nothing else
    /// that arrives is answered. An ear alone, which is the editor, answers none.
    #[test]
    fn a_ping_is_answered_while_a_show_listens() {
        let ask = |show: bool| {
            let hub = Arc::<Hub>::default();
            let settings = Settings {
                port: free(),
                network: false,
            };
            hub.configure(settings);
            let ear = (!show).then(|| hub.listen());
            let remote = show.then(|| hub.remote(|| {}));
            until("it never opened", || {
                lock(&hub.0).listening == Listening::On(settings)
            });
            let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let wait = Duration::from_millis(if show { 10_000 } else { 300 });
            sender.set_read_timeout(Some(wait)).unwrap();
            let to = (Ipv4Addr::LOCALHOST, settings.port);
            let blackout = packet("/supersilvia/blackout", ",", &[]);
            for sent in [&b"\xff\0garbage"[..], &blackout, b"/supersilvia/ping\0"] {
                sender.send_to(sent, to).unwrap();
            }
            let mut buffer = [0; 256];
            let answer = sender.recv_from(&mut buffer).ok();
            let answer = answer.map(|(length, _)| super::packet::read(&buffer[..length]));
            if show {
                sender
                    .set_read_timeout(Some(Duration::from_millis(300)))
                    .unwrap();
                assert!(sender.recv_from(&mut buffer).is_err(), "one answer");
            }
            assert_eq!(
                remote.map(|r| r.take().blackout),
                show.then_some(Some(true))
            );
            drop(ear);
            until("it stayed open", || {
                UdpSocket::bind((Ipv4Addr::LOCALHOST, settings.port)).is_ok()
            });
            answer
        };
        let pong = ask(true).expect("an answer").remove(0);
        assert_eq!(pong.address, "/supersilvia/pong");
        assert_eq!(pong.words.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(pong.numbers.len(), 1);
        assert_eq!(ask(false), None);
    }

    /// A port in use says so, and is taken up when it is free or another is asked for.
    #[test]
    fn a_port_in_use_says_so_and_is_tried_again() {
        let hub = Arc::<Hub>::default();
        let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = held.local_addr().unwrap().port();
        let settings = Settings {
            port,
            network: false,
        };
        hub.configure(settings);
        let ear = hub.listen();
        until(
            "it never said",
            || matches!(ear.listening(), Listening::Failed(why) if why.contains("in use")),
        );
        drop(held);
        until("it never opened", || {
            ear.listening() == Listening::On(settings)
        });
    }

    #[test]
    fn a_message_on_one_line_is_short() {
        let many = Message {
            numbers: vec![0.123_456; 9],
            ..Message::default()
        };
        assert_eq!(many.says(), "0.123 0.123 0.123 0.123 …");
    }
}
