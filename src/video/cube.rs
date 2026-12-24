// SPDX-License-Identifier: AGPL-3.0-or-later

//! A color look: a `.cube` file's table of what each color turns into, which camera makers and
//! grading programs give away.
//!
//! The file is text. It says how fine its table is, then holds the table's colors, one a line.
//! A 3D table is a cube of colors, red counting fastest and blue slowest. A 1D table is a curve
//! for each channel. Between two entries a color is blended from those round it, in a cube from
//! the four corners of the tetrahedron it is in, so a gray stays on the line of grays.
//!
//! **The file is a stranger's.** Its size is read alone and held to a bound before anything is
//! allocated for it, every number in it has to be one, and a file that is not a look is refused
//! with the line that says so.
//!
//! [`Table::frame`] lays the table out for a shader and [`Table::look`] is what that shader does
//! with it ([`crate::nodes::lut`]), which the picture on a card is made by.

use super::png::Image;
use crate::nodes::{Frame, Pixels};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

/// The finest cube taken, by the entries along a side: 274,625 colors.
pub const FINEST_CUBE: usize = 65;

/// The most entries a curve has.
pub const FINEST_CURVE: usize = 65_536;

/// The entries of a curve in one row of its [`Table::frame`]. A texture is not as wide as the
/// finest curve is long.
pub const ACROSS: usize = 1024;

/// Both kinds of table, by how many numbers say which entry is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Curve,
    Cube,
}

/// What each color turns into.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub form: Form,
    /// The entries along a side.
    pub size: usize,
    /// The color the first entry is for and the one the last is for, in each channel. A color
    /// outside is held to the nearer.
    pub low: [f32; 3],
    pub high: [f32; 3],
    entries: Vec<[f32; 3]>,
}

impl Table {
    /// Read the look at `path`. Blocks for as long as reading takes: **call this on a worker.**
    pub fn open(path: &Path) -> Result<Self, String> {
        let bytes =
            crate::folder::read_bytes(path).map_err(|e| format!("could not read the look: {e}"))?;
        // A title in another encoding is no reason to refuse the table under it.
        Self::parse(&String::from_utf8_lossy(&bytes))
    }

    /// The table a `.cube` file's text holds, or what is wrong with it and on which line.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut head = Head::default();
        let mut entries = Vec::new();
        let mut last = 0;
        for (at, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            last = at + 1;
            let line = line.split('#').next().unwrap_or_default().trim();
            let Some(word) = line.split_whitespace().next() else {
                continue;
            };
            let told = |why: String| format!("line {last}: {why}");
            if word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
                if !entries.is_empty() {
                    return Err(told(format!("{} where a color should be", shown(word))));
                }
                head.read(word, line, last).map_err(told)?;
                continue;
            }
            let count = head
                .entries()
                .ok_or_else(|| told(format!("{} before the size of the table", shown(word))))?;
            if entries.is_empty() {
                entries.reserve_exact(count);
            }
            if entries.len() == count {
                return Err(told(format!("more colors than the {count} the table has")));
            }
            entries.push(numbers(line).map_err(told)?);
        }
        let count = head
            .entries()
            .ok_or("this is no color look: it never says how large its table is")?;
        if entries.len() != count {
            let held = entries.len();
            return Err(format!(
                "line {last}: the file ends after {held} of the table's {count} colors"
            ));
        }
        let Head {
            size,
            low,
            high,
            bounds,
            ..
        } = head;
        if low.iter().zip(&high).any(|(low, high)| low >= high) {
            return Err(format!("line {bounds}: the table's range is empty"));
        }
        let (form, size) = size.ok_or("this is no color look")?;
        Ok(Self {
            form,
            size,
            low,
            high,
            entries,
        })
    }

    /// The table for a shader: half floats, a color as three beside each other. A cube is its rows
    /// of red one under the other, green counting fastest, and a curve is rows of [`ACROSS`].
    pub fn frame(&self) -> Frame {
        let across = match self.form {
            Form::Cube => self.size,
            Form::Curve => ACROSS,
        };
        let rows = self.entries.len().div_ceil(across);
        let mut bytes = Vec::with_capacity(across * rows * 6);
        for v in self.entries.iter().flatten() {
            bytes.extend(half::f16::from_f32(*v).to_le_bytes());
        }
        bytes.resize(across * rows * 6, 0);
        Frame {
            width: across as u32 * 3,
            height: rows as u32,
            pixels: Pixels::Half(bytes),
        }
    }

    /// What a color turns into.
    pub fn look(&self, color: [f32; 3]) -> [f32; 3] {
        let most = (self.size - 1) as f32;
        let at: [f32; 3] = std::array::from_fn(|c| {
            let along = (color[c] - self.low[c]) / (self.high[c] - self.low[c]);
            along.clamp(0.0, 1.0) * most
        });
        // The cell it is in, and how far into it.
        let cell = at.map(|v| v.min(most - 1.0).max(0.0) as usize);
        let into: [f32; 3] = std::array::from_fn(|c| at[c] - cell[c] as f32);
        if self.form == Form::Curve {
            return std::array::from_fn(|c| {
                let [a, b] = [0, 1].map(|step| self.entries[cell[c] + step][c]);
                a + (b - a) * into[c]
            });
        }
        // From the cell's first corner to its last along its sides, the longest way first.
        let mut order = [0, 1, 2];
        order.sort_by(|a, b| into[*b].total_cmp(&into[*a]));
        let mut corner = cell;
        let mut out = self.entry(corner);
        for side in order {
            let from = self.entry(corner);
            corner[side] += 1;
            let to = self.entry(corner);
            for c in 0..3 {
                out[c] += (to[c] - from[c]) * into[side];
            }
        }
        out
    }

    fn entry(&self, [r, g, b]: [usize; 3]) -> [f32; 3] {
        self.entries[r + self.size * (g + self.size * b)]
    }

    /// A picture of the look: every hue across, from white down through the color to black, and
    /// the grays along the foot.
    pub fn picture(&self, (width, height): (u32, u32)) -> Image {
        let foot = height - height / 5;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let across = (x as f32 + 0.5) / width as f32;
                let color = if y < foot {
                    let down = 2.0 * (y as f32 + 0.5) / foot as f32;
                    [0.0, 4.0, 2.0].map(|turn: f32| {
                        let hue = (across * 6.0 + turn).rem_euclid(6.0);
                        let pure = ((hue - 3.0).abs() - 1.0).clamp(0.0, 1.0);
                        if down < 1.0 {
                            1.0 + (pure - 1.0) * down
                        } else {
                            pure * (2.0 - down)
                        }
                    })
                } else {
                    [across; 3]
                };
                let seen = self.look(color);
                rgba.extend(seen.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
                rgba.push(255);
            }
        }
        Image {
            width,
            height,
            rgba,
        }
    }
}

/// What the lines before the table say.
struct Head {
    size: Option<(Form, usize)>,
    low: [f32; 3],
    high: [f32; 3],
    /// The line that last said either.
    bounds: usize,
}

impl Default for Head {
    fn default() -> Self {
        Self {
            size: None,
            low: [0.0; 3],
            high: [1.0; 3],
            bounds: 0,
        }
    }
}

impl Head {
    /// How many colors the table has, once its size has been said.
    fn entries(&self) -> Option<usize> {
        self.size.map(|(form, size)| match form {
            Form::Curve => size,
            Form::Cube => size.pow(3),
        })
    }

    /// One line that opens with a word. A word that is not one of the format's own is another
    /// program's note to itself.
    fn read(&mut self, word: &str, line: &str, at: usize) -> Result<(), String> {
        let rest = line[word.len()..].trim();
        match word {
            "LUT_1D_SIZE" => self.sized(Form::Curve, rest, FINEST_CURVE)?,
            "LUT_3D_SIZE" => self.sized(Form::Cube, rest, FINEST_CUBE)?,
            "DOMAIN_MIN" => (self.low, self.bounds) = (numbers(rest)?, at),
            "DOMAIN_MAX" => (self.high, self.bounds) = (numbers(rest)?, at),
            "LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE" => {
                let [low, high] = numbers(rest)?;
                (self.low, self.high, self.bounds) = ([low; 3], [high; 3], at);
            }
            _ => {}
        }
        Ok(())
    }

    fn sized(&mut self, form: Form, said: &str, most: usize) -> Result<(), String> {
        if self.size.is_some() {
            return Err(
                "a second size, and a file with more than one table is not read".to_owned(),
            );
        }
        // A number too long to be one is too large as well.
        let digits = !said.is_empty() && said.bytes().all(|b| b.is_ascii_digit());
        if !digits {
            return Err(format!(
                "a table's size is a whole number, not {}",
                shown(said)
            ));
        }
        match said.parse() {
            Ok(size) if (2..=most).contains(&size) => {
                self.size = Some((form, size));
                Ok(())
            }
            _ => Err(format!(
                "a table's size is 2 to {most} along a side, not {}",
                shown(said)
            )),
        }
    }
}

/// The numbers a line holds, where it holds just that many and each is one a shader can have.
fn numbers<const N: usize>(line: &str) -> Result<[f32; N], String> {
    let mut words = line.split_whitespace();
    let mut out = [0.0; N];
    for (held, slot) in out.iter_mut().enumerate() {
        let word = words
            .next()
            .ok_or_else(|| format!("{held} numbers where there should be {N}"))?;
        *slot = word
            .parse()
            .ok()
            .filter(|v| half::f16::from_f32(*v).is_finite())
            .ok_or_else(|| format!("{} is not a number a color has", shown(word)))?;
    }
    if words.next().is_some() {
        return Err(format!("more than {N} numbers"));
    }
    Ok(out)
}

/// A piece of the file as an error quotes it.
fn shown(word: &str) -> String {
    const MOST: usize = 24;
    let mut said: String = word
        .chars()
        .filter(|c| !c.is_control())
        .take(MOST)
        .collect();
    if word.chars().count() > MOST {
        said.push('…');
    }
    format!("\"{said}\"")
}

/// A look being read on a worker, from being named to being there.
pub struct Look {
    news: Option<mpsc::Receiver<Result<Read, String>>>,
    read: Result<Option<Read>, String>,
}

/// A look as a shader has it.
#[derive(Clone)]
pub struct Read {
    pub form: Form,
    pub size: usize,
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub frame: Arc<Frame>,
}

impl Look {
    pub fn open(path: PathBuf) -> Self {
        let (outbox, news) = mpsc::channel();
        std::thread::spawn(move || {
            let read = Table::open(&path).map(|table| Read {
                form: table.form,
                size: table.size,
                low: table.low,
                high: table.high,
                frame: Arc::new(table.frame()),
            });
            // Whoever asked may be gone by now.
            let _ = outbox.send(read);
        });
        Self {
            news: Some(news),
            read: Ok(None),
        }
    }

    /// Take what the worker has read, if it has. Never waits.
    pub fn poll(&mut self) {
        let Some(news) = &self.news else {
            return;
        };
        self.read = match news.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(read) => read.map(Some),
            Err(mpsc::TryRecvError::Disconnected) => Err("the look was not read".to_owned()),
        };
        self.news = None;
    }

    pub fn read(&self) -> Option<&Read> {
        self.read.as_ref().ok()?.as_ref()
    }

    pub fn error(&self) -> Option<&str> {
        self.read.as_ref().err().map(String::as_str)
    }

    /// Still being read.
    pub fn working(&self) -> bool {
        self.news.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file's text: a table of `size` entries a side, each `of` its own color.
    fn cube(size: usize, of: impl Fn([f32; 3]) -> [f32; 3]) -> String {
        let most = (size - 1) as f32;
        let rows = (0..size.pow(3)).map(|i| {
            let at = [i % size, i / size % size, i / size / size].map(|v| v as f32 / most);
            let [r, g, b] = of(at);
            format!("{r} {g} {b}")
        });
        let rows: Vec<String> = rows.collect();
        format!("LUT_3D_SIZE {size}\n{}\n", rows.join("\n"))
    }

    fn near(a: [f32; 3], b: [f32; 3]) {
        let off = a.iter().zip(b).map(|(a, b)| (a - b).abs());
        assert!(off.fold(0.0, f32::max) < 1e-5, "{a:?} for {b:?}");
    }

    /// Everything a file may hold besides its table, as programs write it.
    #[test]
    fn a_file_reads_as_programs_write_it() {
        let rows = "0 0 0\r\n1 0 0\r\n0 1 0\r\n1 1 0\r\n0 0 1\r\n1 0 1\r\n0 1 1\r\n1 1 1\r\n";
        let text = format!(
            "\u{feff}# made by hand\r\nTITLE \"Warm # 1\"\r\n\r\nLUT_3D_SIZE 2\r\n\
             LUT_IN_VIDEO_RANGE\r\nDOMAIN_MIN -1 0 0\r\nDOMAIN_MAX 3.0 1 +1e0\r\n\
             # the table\r\n{rows}\r\n# the end"
        );
        let table = Table::parse(&text).unwrap();
        assert_eq!((table.form, table.size), (Form::Cube, 2));
        assert_eq!((table.low, table.high), ([-1.0, 0.0, 0.0], [3.0, 1.0, 1.0]));
        near(table.look([1.0, 0.5, 0.25]), [0.5, 0.5, 0.25]);
        near(table.look([9.0, -4.0, 1.0]), [1.0, 0.0, 1.0]);

        // The other way of saying the range, and a table of curves.
        let table = Table::parse("LUT_1D_SIZE 3\nLUT_1D_INPUT_RANGE 0 2\n0 1 0\n\t.5 0 0 \n1 1 1");
        let table = table.unwrap();
        assert_eq!((table.form, table.size), (Form::Curve, 3));
        near(table.look([1.0, 0.5, 1.5]), [0.5, 0.5, 0.5]);
        near(table.look([2.0, 5.0, -1.0]), [1.0, 1.0, 0.0]);
    }

    /// A blend of entries is exact where the look is straight, and a gray is a blend of grays
    /// where the entries round it are wild.
    #[test]
    fn a_color_between_entries_is_blended_from_its_tetrahedron() {
        let bent = |[r, g, b]: [f32; 3]| [1.0 - r, 0.5 * g + 0.25 * b, r * 0.5 + b * 0.5];
        let table = Table::parse(&cube(5, bent)).unwrap();
        for i in 0..200 {
            let at = [37, 59, 83].map(|k| (i * k % 101) as f32 / 100.0);
            near(table.look(at), bent(at));
        }
        let wild = |[r, g, b]: [f32; 3]| {
            if r == g && g == b {
                [r; 3]
            } else {
                [9.0, -7.0, 3.0]
            }
        };
        let table = Table::parse(&cube(4, wild)).unwrap();
        for i in 0..=20 {
            near(table.look([i as f32 / 20.0; 3]), [i as f32 / 20.0; 3]);
        }
    }

    /// Each refusal says what is wrong and on which line.
    #[test]
    fn a_bad_file_is_refused_with_its_line() {
        let short = cube(2, |c| c);
        let short = short.trim_end().rsplit_once('\n').unwrap().0;
        for (text, said) in [
            ("", "never says how large"),
            ("hello\nthere", "never says how large"),
            ("<html>", "line 1: \"<html>\" before the size"),
            ("# a\n0 0 0\nLUT_3D_SIZE 2", "line 2: \"0\" before the size"),
            (
                "LUT_3D_SIZE 66",
                "line 1: a table's size is 2 to 65 along a side, not \"66\"",
            ),
            ("LUT_3D_SIZE 1", "line 1: a table's size is 2 to 65"),
            (
                "LUT_3D_SIZE 99999999999999999999999999",
                "2 to 65 along a side, not \"9999",
            ),
            (
                "\nLUT_3D_SIZE -2",
                "line 2: a table's size is a whole number",
            ),
            ("LUT_3D_SIZE", "line 1: a table's size is a whole number"),
            ("LUT_1D_SIZE 65537", "2 to 65536"),
            ("LUT_1D_SIZE 2\nLUT_3D_SIZE 2", "line 2: a second size"),
            (
                "LUT_1D_SIZE 2\n0 0 0\n1 1",
                "line 3: 2 numbers where there should be 3",
            ),
            (
                "LUT_1D_SIZE 2\n0 0 0\n1 1 1 1",
                "line 3: more than 3 numbers",
            ),
            ("LUT_1D_SIZE 2\n0 0 nan", "line 2: \"nan\" is not a number"),
            (
                "LUT_1D_SIZE 2\n0 1e30 0",
                "line 2: \"1e30\" is not a number",
            ),
            ("LUT_1D_SIZE 2\n0,5 0 0", "line 2: \"0,5\" is not a number"),
            (
                "LUT_1D_SIZE 2\n0 0 0\nTITLE x",
                "line 3: \"TITLE\" where a color should be",
            ),
            (
                "LUT_1D_SIZE 2\n0 0 0\n1 1 1\n2 2 2",
                "line 4: more colors than the 2",
            ),
            (
                short,
                "line 8: the file ends after 7 of the table's 8 colors",
            ),
            (
                "LUT_1D_SIZE 2\nDOMAIN_MIN 0 1 0\n0 0 0\n1 1 1",
                "line 2: the table's range is empty",
            ),
            ("LUT_1D_SIZE 2\nDOMAIN_MAX 1 1\n", "line 2: 2 numbers"),
        ] {
            let why = Table::parse(text).expect_err(text);
            assert!(why.contains(said), "{text:?}: {why}");
        }
        // What is quoted of a line is short, and prints.
        let long = format!("LUT_1D_SIZE 2\n0 0 \u{1b}[31m{}", "x".repeat(5000));
        let why = Table::parse(&long).unwrap_err();
        assert!(why.len() < 100 && !why.contains('\u{1b}'), "{why}");
    }

    /// No file brings it down: a good one cut anywhere, and one with bytes changed anywhere, is a
    /// table or a refusal.
    #[test]
    fn a_cut_or_a_broken_file_is_only_refused() {
        let good = "TITLE \"é\"\nDOMAIN_MAX 1 1 1\n".to_owned() + &cube(3, |c| c);
        assert!(Table::parse(&good).is_ok());
        let bytes = good.as_bytes();
        let read = |bytes: &[u8]| Table::parse(&String::from_utf8_lossy(bytes));
        for end in 0..bytes.len() - 1 {
            // Cut inside its last number it is still a whole file.
            let cut = read(&bytes[..end]);
            assert!(cut.is_err() || end + 1 >= bytes.len() - 1, "{end}");
        }
        let mut seed = 7_u32;
        let mut next = |below: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % below
        };
        for _ in 0..3000 {
            let mut broken = bytes.to_vec();
            for _ in 0..=next(6) {
                let at = next(broken.len());
                broken[at] = [b'\n', b' ', b'-', b'9', b'e', b'#', 0, 0xff][next(8)];
            }
            if let Ok(table) = read(&broken) {
                // Whatever was read can be laid out and looked up.
                let frame = table.frame();
                assert!(frame.width > 0 && frame.height > 0);
                assert!(
                    table
                        .look([0.3, f32::INFINITY, 2.0])
                        .iter()
                        .all(|v| v.is_finite())
                );
            }
        }
    }

    /// A file far too long is refused before it is read.
    #[test]
    fn a_file_far_too_long_is_not_read() {
        let path = std::env::temp_dir().join(format!("ssv-look-{}.cube", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(crate::folder::MOST_TEXT + 1).unwrap();
        let why = Table::open(&path).unwrap_err();
        assert!(why.contains("larger than 64 MB"), "{why}");
        std::fs::remove_file(&path).unwrap();
        assert!(Table::open(&path).is_err());
    }

    /// Each entry is where the shader looks for it.
    #[test]
    fn a_frame_holds_every_entry() {
        let of = |[r, g, b]: [f32; 3]| [r, 2.0 * g, 3.0 * b];
        let table = Table::parse(&cube(5, of)).unwrap();
        let read = |frame: &Frame, x: usize, y: usize| {
            let Pixels::Half(bytes) = &frame.pixels else {
                panic!("half floats");
            };
            let at = (y * frame.width as usize + x) * 2;
            half::f16::from_le_bytes([bytes[at], bytes[at + 1]]).to_f32()
        };
        let frame = table.frame();
        assert_eq!((frame.width, frame.height), (15, 25));
        for (r, g, b) in [(0, 0, 0), (4, 0, 1), (1, 3, 2), (4, 4, 4)] {
            let want = of([r, g, b].map(|v| v as f32 / 4.0));
            near([0, 1, 2].map(|c| read(&frame, r * 3 + c, g + 5 * b)), want);
        }

        let rows: Vec<String> = (0..1500).map(|i| format!("{i} 0 {}", -i)).collect();
        let rows = rows.join("\n");
        let frame = Table::parse(&format!("LUT_1D_SIZE 1500\n{rows}"))
            .unwrap()
            .frame();
        assert_eq!((frame.width, frame.height), (3 * ACROSS as u32, 2));
        assert_eq!(read(&frame, 1023 * 3, 0), 1023.0);
        assert_eq!(read(&frame, 475 * 3 + 2, 1), -1499.0);
    }

    /// The finest of each kind is a texture every GPU has.
    #[test]
    fn the_finest_tables_are_no_larger_than_a_texture() {
        for (form, size) in [(Form::Cube, FINEST_CUBE), (Form::Curve, FINEST_CURVE)] {
            let count = Head {
                size: Some((form, size)),
                ..Head::default()
            };
            let table = Table {
                form,
                size,
                low: [0.0; 3],
                high: [1.0; 3],
                entries: vec![[0.5; 3]; count.entries().unwrap()],
            };
            let frame = table.frame();
            assert!(frame.width.max(frame.height) <= 8192, "{form:?}");
        }
    }

    /// The card's picture is what the look does: here, to swap red and blue.
    #[test]
    fn a_picture_of_a_look_is_its_hues_and_its_grays() {
        let table = Table::parse(&cube(2, |[r, g, b]| [b, g, r])).unwrap();
        let picture = table.picture((60, 40));
        let at = |x: usize, y: usize| {
            let from = (y * 60 + x) * 4;
            [0, 1, 2, 3].map(|c| picture.rgba[from + c])
        };
        let [r, g, b, a] = at(0, 15);
        assert!(
            b > 220 && r < 30 && g < 40 && a == 255,
            "red is blue: {r} {g} {b}"
        );
        assert!(at(0, 0)[1] > 230 && at(30, 31)[..3].iter().all(|v| *v < 20));
        let [r, g, b, _] = at(30, 39);
        assert!(
            r == g && g == b && (r as i32 - 130).abs() < 3,
            "a gray: {r} {g} {b}"
        );
    }
}
