// SPDX-License-Identifier: AGPL-3.0-or-later

//! The one thing supersilvia sends over a socket of its own: the answer to a ping.
//!
//! [`answer`] sends one packet for one that has a ping in it, to whoever sent that one, and
//! nothing else ever. It carries the version and a count of seconds, some twenty bytes more than
//! the ping, so nobody can use it to send much to somebody else. `tests/rules.rs` holds the rest of
//! `osc/` to never sending, and this file to one send.

use super::packet;
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

const PING: &str = "/supersilvia/ping";
const PONG: &str = "/supersilvia/pong";

/// Answer `packet` where it is a ping: `/supersilvia/pong`, the version as a string and how long
/// the show has `run` in whole seconds.
pub(super) fn answer(socket: &UdpSocket, packet: &[u8], from: SocketAddr, run: Duration) {
    if packet::read(packet).iter().any(|m| m.address == PING) {
        // Whoever asked may have gone, which is nothing to this side.
        let _ = socket.send_to(&pong(run), from);
    }
}

fn pong(run: Duration) -> Vec<u8> {
    let seconds = i32::try_from(run.as_secs()).unwrap_or(i32::MAX);
    let mut out = Vec::new();
    for text in [PONG, ",si", env!("CARGO_PKG_VERSION")] {
        out.extend(text.as_bytes());
        out.resize((out.len() / 4 + 1) * 4, 0);
    }
    out.extend(seconds.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::{PING, packet, pong};
    use std::time::Duration;

    #[test]
    fn a_pong_is_the_version_and_the_seconds_and_little_more_than_a_ping() {
        let sent = pong(Duration::from_millis(90_500));
        let said = packet::read(&sent).remove(0);
        assert_eq!(said.address, "/supersilvia/pong");
        assert_eq!(said.words.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(said.numbers, [90.0]);
        assert!(sent.len() <= PING.len() + 32, "{} bytes", sent.len());
        let years = packet::read(&pong(Duration::MAX)).remove(0);
        assert_eq!(years.numbers, [f64::from(i32::MAX)]);
    }
}
