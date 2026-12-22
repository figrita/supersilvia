// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an OSC packet says: a message, or a bundle of them, as the messages in it.
//!
//! **A packet is a stranger's bytes.** Every read is checked against what is left, a bundle
//! inside a bundle stops at [`DEPTH`], and a packet that breaks the format anywhere says
//! nothing from there on. What a message can come to is an address, numbers and words, and
//! nothing else.

/// How far bundles may be inside one another.
const DEPTH: usize = 8;

/// The most words one message may bring, in bytes: a title, a verse, not a book.
const WORDS: usize = 4096;

/// One message: where it is addressed, and what it carries.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Message {
    pub address: String,
    /// Every number in it, in order. True is 1 and false is 0. One that is not finite is left
    /// out.
    pub numbers: Vec<f64>,
    /// Every string in it, with a space between them, or `None` where it has none.
    pub words: Option<String>,
}

impl Message {
    /// What a person would type to say the same: all numbers, or words. Nothing typed is a
    /// message that carries nothing.
    pub fn typed(address: &str, says: &str) -> Self {
        let says = says.trim();
        let numbers: Option<Vec<f64>> = says
            .split_whitespace()
            .map(|word| word.parse().ok().filter(|v: &f64| v.is_finite()))
            .collect();
        let words = numbers.is_none().then(|| says.to_string());
        Self {
            address: address.to_string(),
            numbers: numbers.unwrap_or_default(),
            words,
        }
    }

    /// What it carries, on one line.
    pub fn says(&self) -> String {
        let mut line: Vec<String> = self
            .numbers
            .iter()
            .take(4)
            .map(|v| format!("{}", (v * 1000.0).round() / 1000.0))
            .collect();
        if self.numbers.len() > 4 {
            line.push("…".to_string());
        }
        line.extend(self.words.clone());
        line.join(" ")
    }
}

/// Every message in a packet, in the order they are in it. A bundle's time is not kept: what
/// arrives is said when it arrives.
pub fn read(packet: &[u8]) -> Vec<Message> {
    let mut out = Vec::new();
    element(packet, DEPTH, &mut out);
    out
}

fn element(bytes: &[u8], depth: usize, out: &mut Vec<Message>) {
    if let Some(bundle) = bytes.strip_prefix(b"#bundle\0") {
        let Some(mut rest) = bundle.get(8..).filter(|_| depth > 0) else {
            return;
        };
        while let Some(length) = take::<4>(&mut rest).map(u32::from_be_bytes) {
            let Some((inside, after)) = rest.split_at_checked(length as usize) else {
                return;
            };
            element(inside, depth - 1, out);
            rest = after;
        }
    } else if let Some(message) = message(bytes) {
        out.push(message);
    }
}

fn message(mut bytes: &[u8]) -> Option<Message> {
    let address = string(&mut bytes)?;
    if !address.starts_with('/') {
        return None;
    }
    let mut message = Message {
        address,
        ..Message::default()
    };
    // Senders from before the format had type tags leave them out, and what they carry cannot
    // be told: the message is its address alone.
    let Some(tags) = string(&mut bytes).filter(|tags| tags.starts_with(',')) else {
        return Some(message);
    };
    let mut words: Option<String> = None;
    let mut say = |more: &str| {
        let words = words.get_or_insert_default();
        if !words.is_empty() {
            words.push(' ');
        }
        words.extend(more.chars().filter(|c| !c.is_control() || *c == '\n'));
        words.truncate(words.floor_char_boundary(WORDS));
    };
    for tag in tags.chars().skip(1) {
        let number = match tag {
            'i' => f64::from(i32::from_be_bytes(take(&mut bytes)?)),
            'f' => f64::from(f32::from_be_bytes(take(&mut bytes)?)),
            'd' => f64::from_be_bytes(take(&mut bytes)?),
            'h' => i64::from_be_bytes(take(&mut bytes)?) as f64,
            'T' => 1.0,
            'F' => 0.0,
            's' | 'S' => {
                say(&string(&mut bytes)?);
                continue;
            }
            'c' => {
                let letter = char::from_u32(u32::from_be_bytes(take(&mut bytes)?))?;
                say(letter.encode_utf8(&mut [0; 4]));
                continue;
            }
            // A time, a blob, a color and a MIDI message: stepped over.
            't' => {
                take::<8>(&mut bytes)?;
                continue;
            }
            'r' | 'm' => {
                take::<4>(&mut bytes)?;
                continue;
            }
            'b' => {
                let length = u32::from_be_bytes(take(&mut bytes)?) as usize;
                bytes = bytes.get(length.checked_next_multiple_of(4)?..)?;
                continue;
            }
            'N' | 'I' | '[' | ']' => continue,
            // Nobody can say how long an unknown one is.
            _ => return None,
        };
        if number.is_finite() {
            message.numbers.push(number);
        }
    }
    message.words = words;
    Some(message)
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
    let (taken, rest) = bytes.split_first_chunk::<N>()?;
    *bytes = rest;
    Some(*taken)
}

/// A string: its bytes up to a nul, filled out with nuls to a multiple of four. The last one in
/// a packet may leave the filling out.
fn string(bytes: &mut &[u8]) -> Option<String> {
    let end = bytes.iter().position(|b| *b == 0)?;
    let text = String::from_utf8_lossy(&bytes[..end]).into_owned();
    *bytes = bytes.get((end / 4 + 1) * 4..).unwrap_or_default();
    Some(text)
}

#[cfg(test)]
pub(super) mod tests {
    use super::{Message, WORDS, read};

    pub fn padded(text: &str) -> Vec<u8> {
        let mut out = text.as_bytes().to_vec();
        out.resize((out.len() / 4 + 1) * 4, 0);
        out
    }

    pub fn packet(address: &str, tags: &str, args: &[&[u8]]) -> Vec<u8> {
        [padded(address), padded(tags), args.concat()].concat()
    }

    fn bundle(inside: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"#bundle\0\0\0\0\0\0\0\0\x01".to_vec();
        for one in inside {
            out.extend((one.len() as u32).to_be_bytes());
            out.extend(one);
        }
        out
    }

    #[test]
    fn a_message_is_its_numbers_and_its_words() {
        let sent = packet(
            "/deck/1",
            ",ifsTdNhs",
            &[
                &7i32.to_be_bytes(),
                &0.5f32.to_be_bytes(),
                &padded("Blue Monday"),
                &2.25f64.to_be_bytes(),
                &(-3i64).to_be_bytes(),
                &padded("1983"),
            ],
        );
        assert_eq!(
            read(&sent),
            [Message {
                address: "/deck/1".into(),
                numbers: vec![7.0, 0.5, 1.0, 2.25, -3.0],
                words: Some("Blue Monday 1983".into()),
            }]
        );
    }

    /// What carries no number and no word is stepped over, by its own length.
    #[test]
    fn a_blob_a_time_and_a_color_are_stepped_over() {
        let sent = packet(
            "/a",
            ",btrmi",
            &[
                &5u32.to_be_bytes(),
                &[9; 8],
                &[0; 8],
                &[1, 2, 3, 4],
                &[5, 6, 7, 8],
                &42i32.to_be_bytes(),
            ],
        );
        assert_eq!(read(&sent)[0].numbers, [42.0]);
    }

    #[test]
    fn a_bundle_is_the_messages_in_it_and_bundles_within_end() {
        let one = packet("/one", ",f", &[&1f32.to_be_bytes()]);
        let two = packet("/two", ",", &[]);
        let sent = bundle(&[one.clone(), bundle(&[two])]);
        let got: Vec<String> = read(&sent).into_iter().map(|m| m.address).collect();
        assert_eq!(got, ["/one", "/two"]);

        let mut deep = one;
        for _ in 0..500 {
            deep = bundle(&[deep]);
        }
        assert!(read(&deep).is_empty());
    }

    /// Any bytes at all are read without a panic, and so is every packet cut short.
    #[test]
    fn a_broken_packet_says_nothing_and_breaks_nothing() {
        let whole = bundle(&[packet(
            "/a",
            ",sfb",
            &[
                &padded("words"),
                &1f32.to_be_bytes(),
                &8u32.to_be_bytes(),
                &[1; 8],
            ],
        )]);
        for cut in 0..whole.len() {
            read(&whole[..cut]);
        }
        let mut seed = 1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        for round in 0..20_000 {
            let mut bytes = whole.clone();
            if round % 2 == 0 {
                bytes = (0..next()).map(|_| next()).collect();
            } else {
                for _ in 0..4 {
                    let at = next() as usize % bytes.len();
                    bytes[at] = next();
                }
            }
            read(&bytes);
        }
        for not_osc in [&b"GET / HTTP/1.1\r\n"[..], b"", b"\0\0\0\0", b"/unended"] {
            assert!(read(not_osc).is_empty());
        }
        let huge = packet("/a", ",b", &[&u32::MAX.to_be_bytes()]);
        assert!(read(&huge).is_empty());
    }

    #[test]
    fn words_are_kept_to_a_length_and_numbers_to_the_finite() {
        let long = "é".repeat(WORDS);
        let sent = packet("/a", ",sf", &[&padded(&long), &f32::NAN.to_be_bytes()]);
        let got = read(&sent).remove(0);
        assert_eq!(got.words.expect("words").len(), WORDS);
        assert!(got.numbers.is_empty());
    }

    #[test]
    fn what_a_person_types_is_numbers_or_words() {
        assert_eq!(Message::typed("/a", " 0.5 2 ").numbers, [0.5, 2.0]);
        assert_eq!(Message::typed("/a", "0.5").words, None);
        let words = Message::typed("/a", "7 Seconds");
        assert_eq!(words.words.as_deref(), Some("7 Seconds"));
        assert!(words.numbers.is_empty());
        assert_eq!(Message::typed("/a", ""), Message::typed("/a", "  "));
        assert_eq!(Message::typed("/a", "").words, None);
    }
}
