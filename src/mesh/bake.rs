// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model file on its way to being a solid: read, converted and laid out for the GPU, on a
//! worker of its own.
//!
//! **Rough first.** A fine grid takes seconds, so each asking is answered twice: a grid coarse
//! enough to follow a hand, then the one asked for, which is given up as soon as something else
//! is. [`Bake::poll`] never waits.

use super::Mesh;
use super::grid::{Grid, Settings};
use crate::nodes::{Frame, Pixels};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

/// The detail of the grid shown while a finer one is made.
const ROUGH: u32 = 48;

/// Distances as one sheet of half floats: the grid's slices along `z`, side by side in rows.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub frame: Arc<Frame>,
    /// The grid's points along each axis, and the space between two.
    pub size: [usize; 3],
    pub step: f32,
}

impl Sheet {
    fn of(grid: &Grid) -> Self {
        let [x, y, z] = grid.size;
        let columns = across(grid.size);
        let (width, height) = (columns * x, z.div_ceil(columns) * y);
        let mut bytes = vec![0u8; width * height * 2];
        for (at, row) in grid.distance.chunks_exact(x).enumerate() {
            let (slice, line) = (at / y, at % y);
            let from = ((slice / columns * y + line) * width + slice % columns * x) * 2;
            for (texel, d) in bytes[from..].as_chunks_mut::<2>().0.iter_mut().zip(row) {
                texel.copy_from_slice(&half::f16::from_f32(*d).to_le_bytes());
            }
        }
        Self {
            frame: Arc::new(Frame {
                width: width as u32,
                height: height as u32,
                pixels: Pixels::Half(bytes),
            }),
            size: grid.size,
            step: grid.step,
        }
    }

    /// What it takes of the GPU's memory.
    pub fn bytes(&self) -> usize {
        self.frame.width as usize * self.frame.height as usize * 2
    }
}

/// How many slices lie side by side, for a sheet about as wide as it is tall.
fn across([x, y, z]: [usize; 3]) -> usize {
    (((y * z) as f32 / x as f32).sqrt().ceil() as usize).clamp(1, z)
}

enum News {
    Sheet {
        asking: u64,
        sheet: Sheet,
        whole: bool,
    },
    Failed {
        asking: u64,
        why: String,
    },
}

struct Worker {
    asks: mpsc::Sender<(u64, PathBuf, Settings)>,
    news: mpsc::Receiver<News>,
}

/// One model being kept converted to what was last asked.
#[derive(Default)]
pub struct Bake {
    worker: Option<Worker>,
    /// Counts the askings; the worker reads it to know its own has been passed.
    newest: Arc<AtomicU64>,
    asked: Option<(PathBuf, Settings)>,
    sheet: Option<Sheet>,
    whole: bool,
    error: Option<String>,
}

impl Bake {
    /// Ask for the model at `path` as `settings` say. Asking the same again is nothing.
    pub fn ask(&mut self, path: PathBuf, settings: Settings) {
        let asking = (path, settings);
        if self.asked.as_ref() == Some(&asking) {
            return;
        }
        let number = self.newest.fetch_add(1, Ordering::Relaxed) + 1;
        if self.asked.as_ref().is_none_or(|(p, _)| *p != asking.0) {
            self.sheet = None;
        }
        self.whole = false;
        self.error = None;
        let newest = &self.newest;
        let worker = self.worker.get_or_insert_with(|| {
            let (asks, inbox) = mpsc::channel();
            let (outbox, news) = mpsc::channel();
            let newest = Arc::clone(newest);
            std::thread::spawn(move || work(&inbox, &outbox, &newest));
            Worker { asks, news }
        });
        let _ = worker.asks.send((number, asking.0.clone(), asking.1));
        self.asked = Some(asking);
    }

    /// Nothing is asked for any more.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Take what the worker has finished. Never waits.
    pub fn poll(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        let newest = self.newest.load(Ordering::Relaxed);
        while let Ok(news) = worker.news.try_recv() {
            match news {
                // A sheet of an earlier asking is still the nearest there is, unless what
                // it shows is another file.
                News::Sheet {
                    asking,
                    sheet,
                    whole,
                } => {
                    let own = asking == newest;
                    if own || self.sheet.is_some() {
                        self.sheet = Some(sheet);
                    }
                    self.whole = own && whole;
                }
                News::Failed { asking, why } if asking == newest => {
                    self.sheet = None;
                    self.error = Some(why);
                }
                News::Failed { .. } => {}
            }
        }
    }

    pub fn sheet(&self) -> Option<&Sheet> {
        self.sheet.as_ref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The sheet asked for has not come yet, though a rough one may have.
    pub fn working(&self) -> bool {
        self.asked.is_some() && !self.whole && self.error.is_none()
    }
}

impl Drop for Bake {
    /// A worker in the middle of a fine grid stops at its next look.
    fn drop(&mut self) {
        self.newest.fetch_add(1, Ordering::Relaxed);
    }
}

fn work(
    inbox: &mpsc::Receiver<(u64, PathBuf, Settings)>,
    outbox: &mpsc::Sender<News>,
    newest: &AtomicU64,
) {
    let mut held: Option<(PathBuf, Mesh)> = None;
    while let Ok(mut ask) = inbox.recv() {
        while let Ok(later) = inbox.try_recv() {
            ask = later;
        }
        let (asking, path, settings) = ask;
        if held.as_ref().is_none_or(|(p, _)| *p != path) {
            held = match Mesh::open(&path) {
                Ok(mesh) => Some((path, mesh)),
                Err(why) => {
                    let _ = outbox.send(News::Failed { asking, why });
                    None
                }
            };
        }
        let Some((_, mesh)) = &held else {
            continue;
        };
        let rough = Settings {
            detail: settings.detail.min(ROUGH),
            ..settings
        };
        // The rough one is always finished, so a hand on a slider sees it move.
        let mut last = Grid::of(mesh, rough, &|| false);
        let whole = rough == settings;
        if !whole {
            send(outbox, asking, last.as_ref(), false);
            last = Grid::of(mesh, settings, &|| newest.load(Ordering::Relaxed) != asking);
        }
        match &last {
            Some(grid) if grid.inside() == 0 => {
                let why = "nothing is inside this model: set Holes to Hollow".to_owned();
                let _ = outbox.send(News::Failed { asking, why });
            }
            grid => send(outbox, asking, grid.as_ref(), true),
        }
    }
}

fn send(outbox: &mpsc::Sender<News>, asking: u64, grid: Option<&Grid>, whole: bool) {
    if let Some(grid) = grid {
        let sheet = Sheet::of(grid);
        let _ = outbox.send(News::Sheet {
            asking,
            sheet,
            whole,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::grid::Fill;
    use super::*;

    const SETTINGS: Settings = Settings {
        detail: 64,
        fill: Fill::Solid,
        thickness: 0.0,
        smoothing: 0,
    };

    fn model(name: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("ssv-bake-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        path
    }

    fn finish(bake: &mut Bake) {
        let start = std::time::Instant::now();
        while bake.working() {
            assert!(start.elapsed().as_secs() < 60, "never finished");
            std::thread::sleep(std::time::Duration::from_millis(2));
            bake.poll();
        }
    }

    const TETRAHEDRON: &str =
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n";

    /// Each slice is where the sheet's reader looks for it, and holds the grid's distances.
    #[test]
    fn a_sheet_holds_every_slice() {
        let mesh = Mesh::obj(TETRAHEDRON.as_bytes()).unwrap();
        let grid = Grid::of(&mesh, SETTINGS, &|| false).unwrap();
        let sheet = Sheet::of(&grid);
        let Pixels::Half(bytes) = &sheet.frame.pixels else {
            panic!("half floats");
        };
        let width = sheet.frame.width as usize;
        assert_eq!(bytes.len(), sheet.bytes());
        let [x, y, z] = grid.size;
        let columns = width / x;
        for (px, py, pz) in [
            (0, 0, 0),
            (x - 1, y - 1, z - 1),
            (5, 9, 11),
            (x / 2, y / 2, z / 2),
        ] {
            let at = ((pz / columns * y + py) * width + pz % columns * x + px) * 2;
            let read = half::f16::from_le_bytes([bytes[at], bytes[at + 1]]).to_f32();
            let held = grid.distance[(pz * y + py) * x + px];
            assert!((read - held).abs() < 0.001, "{read} for {held}");
        }
    }

    #[test]
    fn the_last_asking_is_what_comes() {
        let path = model("last.obj", TETRAHEDRON);
        let mut bake = Bake::default();
        for detail in [64, 72, 80] {
            bake.ask(path.clone(), Settings { detail, ..SETTINGS });
        }
        finish(&mut bake);
        let sheet = bake.sheet().expect("converted");
        assert!((sheet.step - 2.0 / 79.0).abs() < 1.0e-6, "{}", sheet.step);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_file_that_is_no_model_says_so() {
        let path = model("not.stl", "hello");
        let mut bake = Bake::default();
        bake.ask(path.clone(), SETTINGS);
        finish(&mut bake);
        assert!(bake.error().is_some() && bake.sheet().is_none());
        std::fs::remove_file(path).unwrap();
    }
}
