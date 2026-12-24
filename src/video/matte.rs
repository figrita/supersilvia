// SPDX-License-Identifier: AGPL-3.0-or-later

//! A video that can be seen through, in a converted copy whose encoder knows nothing of that.
//!
//! No hardware encoder takes an alpha channel. So the copy of such a file is a video of twice the
//! pixels: the picture, and a gap away from it its alpha as a gray one, its **matte**. Both are in
//! every frame, so they never part, and the copy is encoded, sought and read backwards as any
//! other. **[`Matte`] alone says where the two lie**: this puts them there, the size of a file is
//! read by it, and the renderer puts them together by it, in the pass that makes RGB of every
//! YUV frame. The copy says which way it is laid in a tag of its own ([`mark`]), so nobody
//! guesses it from a shape. Such a frame is delivered as bytes on every machine.
//!
//! **The colors are straight in the copy and premultiplied once they are read.** The chroma of the
//! copy is halved, and an encoder smears across an edge what differs there. What lies under a
//! clear pixel is whatever the program that wrote the file left, often black, and mixed into the
//! edge it would be a rim. So a clear pixel is given the color of the seen ones nearest to it
//! ([`fill`]), before the picture is scaled, and there is nothing at an edge but its own color.
//! The matte has the whole of its luma, so it is as sharp as the picture.

use crate::nodes::{Frame, Layout, Matte, Pixels};
use gst_video::gst_base;
use gst_video::subclass::prelude::*;
use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;
use std::sync::{Mutex, OnceLock, PoisonError};

/// The element's name in a pipeline.
const ELEMENT: &str = "andmatte";

/// What a copy says of itself in its comment.
fn said(matte: Matte) -> &'static str {
    match matte {
        Matte::Under => "supersilvia: the alpha is under the picture",
        Matte::Beside => "supersilvia: the alpha is beside the picture",
    }
}

/// The end of a chain whose pictures are RGBA: each with its matte, in the YUV the encoders take.
pub(super) fn chain() -> Result<String, String> {
    static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| {
            let kind = AndMatte::static_type();
            gst::Element::register(None, ELEMENT, gst::Rank::NONE, kind).map_err(|e| e.to_string())
        })
        .clone()?;
    Ok(format!(
        "{ELEMENT} ! videoconvert ! video/x-raw,format=NV12,colorimetry=bt709 ! "
    ))
}

/// Give the clear pixels of each RGBA picture that goes into `pad` a color to be scaled and
/// encoded with ([`Fill`]).
pub(super) fn fill(pad: &gst::Pad) {
    let fill = Mutex::new(Fill::default());
    pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
        if let Some(gst::PadProbeData::Buffer(buffer)) = &mut info.data
            && let Some(caps) = pad.current_caps()
            && let Ok(shape) = gst_video::VideoInfo::from_caps(&caps)
            && let Ok(mut frame) =
                gst_video::VideoFrameRef::from_buffer_ref_writable(buffer.make_mut(), &shape)
        {
            let stride = usize::try_from(frame.plane_stride()[0]).unwrap_or(0);
            let width = shape.width() as usize;
            if let Ok(rgba) = frame.plane_data_mut(0)
                && stride >= width * 4
            {
                let mut fill = fill.lock().unwrap_or_else(PoisonError::into_inner);
                fill.over(rgba, stride, (width, shape.height() as usize));
            }
        }
        gst::PadProbeReturn::Ok
    });
}

/// Have the file that `muxer` writes say where the matte of a picture of this size lies.
pub(super) fn mark(muxer: &gst::Element, size: (u32, u32)) {
    if let Some(tags) = muxer.dynamic_cast_ref::<gst::TagSetter>() {
        let said = said(Matte::of(size));
        tags.add_tag::<gst::tags::Comment>(&said, gst::TagMergeMode::Replace);
    }
}

/// Where the matte lies in the file a decoder's `pad` is of, where it is such a copy.
pub(super) fn marked(pad: &gst::Pad) -> Option<Matte> {
    let mut found = None;
    pad.sticky_events_foreach(|event| {
        if let gst::EventView::Tag(tag) = event.view()
            && let Some(comment) = tag.tag().get::<gst::tags::Comment>()
        {
            let ways = [Matte::Under, Matte::Beside].into_iter();
            found = { ways }.find(|way| said(*way) == comment.get()).or(found);
        }
        std::ops::ControlFlow::Continue(gst::EventForeachAction::Keep)
    });
    found
}

/// Whether raw `caps` have an alpha channel.
pub(super) fn is_in(caps: &gst::CapsRef) -> bool {
    let format = caps.structure(0).and_then(|s| s.get::<&str>("format").ok());
    format.is_some_and(|format| {
        let format = gst_video::VideoFormat::from_string(format);
        gst_video::VideoFormatInfo::from_format(format).has_alpha()
    })
}

/// A frame of such a copy as the picture that is in it, whose matte lies as `matte` says.
pub(super) fn read(mut frame: Frame, matte: Matte) -> Result<Frame, String> {
    match &mut frame.pixels {
        Pixels::Mapped(mapped) if mapped.layout == Layout::Nv12 => {
            mapped.layout = Layout::Nv12AndMatte(matte);
        }
        _ => return Err("a picture and its matte are NV12 in memory".to_string()),
    }
    (frame.width, frame.height) = matte.picture((frame.width, frame.height));
    Ok(frame)
}

/// Color for what is not seen: that of the seen pixels next to it, and where there are none, of the
/// ones about it in the picture halved, and halved again, until there are. So it is one with
/// its neighbors at an edge and even far from one.
#[derive(Default)]
struct Fill {
    /// The picture halved once, twice and so on to a single cell.
    halves: Vec<Half>,
}

/// Red, green and blue, each times how much was seen, and that. A cell nothing was seen in is given
/// a color afterwards, and the last is then less than nothing.
type Cell = [f32; 4];

#[derive(Default)]
struct Half {
    size: (usize, usize),
    cells: Vec<Cell>,
}

impl Half {
    /// Take the shape of the half of a picture of this size, with nothing in it.
    fn clear(&mut self, (width, height): (usize, usize)) {
        self.size = (width.div_ceil(2), height.div_ceil(2));
        self.cells.clear();
        self.cells.resize(self.size.0 * self.size.1, [0.0; 4]);
    }

    fn at(&self, (x, y): (usize, usize)) -> Cell {
        self.cells[y * self.size.0 + x]
    }
}

fn add(cell: &mut Cell, more: Cell) {
    for (cell, more) in cell.iter_mut().zip(more) {
        *cell += more;
    }
}

/// The color of a cell that has one, or black.
fn color([r, g, b, seen]: Cell) -> [f32; 3] {
    let seen = seen.abs().max(1e-6);
    [r / seen, g / seen, b / seen]
}

/// What is seen in a cell and the eight about it, of a picture of this size.
fn about(
    size: (usize, usize),
    (x, y): (usize, usize),
    at: impl Fn((usize, usize)) -> Cell,
) -> Cell {
    let mut all = [0.0; 4];
    for y in y.saturating_sub(1)..(y + 2).min(size.1) {
        for x in x.saturating_sub(1)..(x + 2).min(size.0) {
            let cell = at((x, y));
            if cell[3] > 0.0 {
                add(&mut all, cell);
            }
        }
    }
    all
}

/// A pixel of RGBA as a cell.
fn cell(pixel: [u8; 4]) -> Cell {
    let [r, g, b, a] = pixel.map(f32::from);
    [r * a, g * a, b * a, a]
}

impl Fill {
    /// Color the clear pixels of an RGBA picture, whose rows are `stride` bytes apart. The others
    /// and every alpha are left as they are.
    fn over(&mut self, rgba: &mut [u8], stride: usize, size: (usize, usize)) {
        let row = |y: usize| y * stride..y * stride + size.0 * 4;
        if !(0..size.1).any(|y| is_clear_in(&rgba[row(y)])) {
            return;
        }
        self.halve(size, |y| &rgba[row(y)]);
        let [half, ..] = &self.halves[..] else {
            return;
        };
        for y in 0..half.size.1 {
            for x in 0..half.size.0 {
                let near = about(half.size, (x, y), |at| half.at(at))[3] > 0.0;
                for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(r, d)| (x * 2 + r, y * 2 + d))
                {
                    if x >= size.0 || y >= size.1 || rgba[y * stride + x * 4 + 3] > 0 {
                        continue;
                    }
                    let pixel = |(x, y): (usize, usize)| {
                        let at = y * stride + x * 4;
                        cell([rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]])
                    };
                    let next = near.then(|| about(size, (x, y), pixel));
                    let from = next.filter(|next| next[3] > 0.0);
                    let color = color(from.unwrap_or_else(|| half.at((x / 2, y / 2))));
                    let at = y * stride + x * 4;
                    rgba[at..at + 3].copy_from_slice(&color.map(|c| (c + 0.5) as u8));
                }
            }
        }
    }

    /// Halve a picture until it is a cell, and give each cell of every half a color.
    fn halve<'a>(&mut self, mut size: (usize, usize), row: impl Fn(usize) -> &'a [u8]) {
        let mut count = 0;
        while count == 0 || size.0.max(size.1) > 1 {
            if self.halves.len() == count {
                self.halves.push(Half::default());
            }
            let (above, below) = self.halves.split_at_mut(count);
            let half = &mut below[0];
            half.clear(size);
            for y in 0..size.1 {
                let to = &mut half.cells[y / 2 * half.size.0..][..half.size.0];
                if let Some(larger) = above.last() {
                    let from = larger.cells[y * size.0..][..size.0].chunks(2);
                    for (to, two) in to.iter_mut().zip(from) {
                        for more in two {
                            add(to, *more);
                        }
                    }
                } else {
                    let from = row(y).as_chunks::<4>().0.chunks(2);
                    for (to, two) in to.iter_mut().zip(from) {
                        for pixel in two {
                            add(to, cell(*pixel));
                        }
                    }
                }
            }
            size = half.size;
            count += 1;
        }
        self.halves.truncate(count);
        for n in (1..count).rev() {
            let (larger, smaller) = self.halves.split_at_mut(n);
            let (larger, smaller) = (&mut larger[n - 1], &smaller[0]);
            for y in 0..larger.size.1 {
                for x in 0..larger.size.0 {
                    if larger.at((x, y))[3] > 0.0 {
                        continue;
                    }
                    let next = about(larger.size, (x, y), |at| larger.at(at));
                    let from = if next[3] > 0.0 {
                        next
                    } else {
                        smaller.at((x / 2, y / 2))
                    };
                    let [r, g, b] = color(from);
                    larger.cells[y * larger.size.0 + x] = [r, g, b, -1.0];
                }
            }
        }
    }
}

/// Whether a row of RGBA has a clear pixel.
fn is_clear_in(row: &[u8]) -> bool {
    row.as_chunks::<4>().0.iter().any(|pixel| pixel[3] == 0)
}

glib::wrapper! {
    /// RGBA in, and out a picture of its color and one of its alpha, as [`Matte`] lays them.
    struct AndMatte(ObjectSubclass<Work>)
        @extends gst_video::VideoFilter, gst_base::BaseTransform, gst::Element, gst::Object;
}

#[derive(Default)]
struct Work;

#[glib::object_subclass]
impl ObjectSubclass for Work {
    const NAME: &'static str = "SupersilviaAndMatte";
    type Type = AndMatte;
    type ParentType = gst_video::VideoFilter;
}

impl ObjectImpl for Work {}

impl GstObjectImpl for Work {}

impl ElementImpl for Work {
    fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
        static METADATA: OnceLock<gst::subclass::ElementMetadata> = OnceLock::new();
        Some(METADATA.get_or_init(|| {
            gst::subclass::ElementMetadata::new(
                "And its matte",
                "Filter/Converter/Video",
                "Puts a picture's alpha beside or under it as a gray one",
                "supersilvia",
            )
        }))
    }

    fn pad_templates() -> &'static [gst::PadTemplate] {
        static TEMPLATES: OnceLock<Vec<gst::PadTemplate>> = OnceLock::new();
        TEMPLATES.get_or_init(|| {
            let of = |name, direction, format| {
                let caps = gst_video::VideoCapsBuilder::new().format(format).build();
                gst::PadTemplate::new(name, direction, gst::PadPresence::Always, &caps)
            };
            [
                of("sink", gst::PadDirection::Sink, IN),
                of("src", gst::PadDirection::Src, OUT),
            ]
            .into_iter()
            .flatten()
            .collect()
        })
    }
}

const IN: gst_video::VideoFormat = gst_video::VideoFormat::Rgba;
const OUT: gst_video::VideoFormat = gst_video::VideoFormat::Rgbx;

impl BaseTransformImpl for Work {
    const MODE: gst_base::subclass::BaseTransformMode =
        gst_base::subclass::BaseTransformMode::NeverInPlace;
    const PASSTHROUGH_ON_SAME_CAPS: bool = false;
    const TRANSFORM_IP_ON_PASSTHROUGH: bool = false;

    fn transform_caps(
        &self,
        direction: gst::PadDirection,
        caps: &gst::Caps,
        filter: Option<&gst::Caps>,
    ) -> Option<gst::Caps> {
        let into = direction == gst::PadDirection::Sink;
        let mut other = gst::Caps::new_empty();
        for shape in caps.iter() {
            let mut shape = shape.to_owned();
            shape.set("format", if into { OUT } else { IN }.to_str());
            let side = |key| (shape.get::<i32>(key).ok()).and_then(|n| u32::try_from(n).ok());
            let sizes = match (side("width"), side("height"), into) {
                (Some(width), Some(height), true) => {
                    vec![Matte::of((width, height)).whole((width, height))]
                }
                // Either way of lying, where a picture that comes of it lies so.
                (Some(width), Some(height), false) => [Matte::Under, Matte::Beside]
                    .into_iter()
                    .map(|way| (way, way.picture((width, height))))
                    .filter(|(way, size)| Matte::of(*size) == *way)
                    .map(|(_, size)| size)
                    .collect(),
                // A size left open is any.
                _ => {
                    shape.remove_fields(["width", "height"]);
                    other.make_mut().append_structure(shape);
                    continue;
                }
            };
            for (width, height) in sizes {
                let mut shape = shape.clone();
                shape.set("width", width.cast_signed());
                shape.set("height", height.cast_signed());
                other.make_mut().append_structure(shape);
            }
        }
        let other = other.intersect(&gst_video::VideoCapsBuilder::new().build());
        Some(match filter {
            Some(filter) => filter.intersect_with_mode(&other, gst::CapsIntersectMode::First),
            None => other,
        })
    }
}

impl VideoFilterImpl for Work {
    fn transform_frame(
        &self,
        from: &gst_video::VideoFrameRef<&gst::BufferRef>,
        to: &mut gst_video::VideoFrameRef<&mut gst::BufferRef>,
    ) -> Result<gst::FlowSuccess, gst::FlowError> {
        let stride =
            |strides: &[i32]| usize::try_from(strides[0]).map_err(|_| gst::FlowError::Error);
        let (read, written) = (stride(from.plane_stride())?, stride(to.plane_stride())?);
        let size = (from.width(), from.height());
        let picture = |bytes| Rgba {
            bytes,
            stride: read,
            size,
        };
        let from = from.plane_data(0).map_err(|_| gst::FlowError::Error)?;
        let to = to.plane_data_mut(0).map_err(|_| gst::FlowError::Error)?;
        lay(&picture(from), to, written);
        Ok(gst::FlowSuccess::Ok)
    }
}

/// A picture of RGBA.
struct Rgba<'a> {
    bytes: &'a [u8],
    stride: usize,
    size: (u32, u32),
}

/// Put `picture` and its matte where [`Matte`] has them, into rows `stride` bytes apart. Each goes
/// on into the gap as its last pixels, so neither is mixed into the other.
fn lay(picture: &Rgba<'_>, to: &mut [u8], stride: usize) {
    let way = Matte::of(picture.size);
    let (whole, away) = (way.whole(picture.size), way.away(picture.size));
    let [width, height, right, down] =
        [picture.size.0, picture.size.1, away.0, away.1].map(|n| n as usize);
    let half = Matte::GAP as usize / 2;
    let row = |y: usize| {
        let y = y.min(height - 1);
        &picture.bytes[y * picture.stride..][..width * 4]
    };
    let color = |[r, g, b, _]: [u8; 4]| [r, g, b, 255];
    let matte = |[_, _, _, a]: [u8; 4]| [a, a, a, 255];
    for (y, to) in to.chunks_mut(stride).take(whole.1 as usize).enumerate() {
        let to = to[..whole.0 as usize * 4].as_chunks_mut::<4>().0;
        let put = |to: &mut [[u8; 4]], y: usize, of: &dyn Fn([u8; 4]) -> [u8; 4]| {
            for (to, from) in to.iter_mut().zip(row(y).as_chunks::<4>().0) {
                *to = of(*from);
            }
        };
        match way {
            Matte::Under if y < height + half => put(to, y, &color),
            Matte::Under => put(to, y.saturating_sub(down), &matte),
            Matte::Beside => {
                put(&mut to[..width], y, &color);
                put(&mut to[right..], y, &matte);
                let (last, first) = (to[width - 1], to[right]);
                to[width..width + half].fill(last);
                to[width + half..right].fill(first);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    /// What a program left under a clear pixel.
    const GREEN: [u8; 4] = [0, 255, 0, 0];

    fn filled(pixels: &[[u8; 4]], size: (usize, usize)) -> Vec<[u8; 4]> {
        let mut bytes = pixels.as_flattened().to_vec();
        Fill::default().over(&mut bytes, size.0 * 4, size);
        bytes.as_chunks().0.to_vec()
    }

    /// A clear pixel next to a seen one has its color, one far from any has one that is there, and
    /// no alpha changes.
    #[test]
    fn a_clear_pixel_is_given_the_color_of_the_seen_ones_by_it() {
        let mut row = [GREEN; 32];
        (row[0], row[31]) = (RED, BLUE);
        let got = filled(&row, (32, 1));
        assert_eq!((got[0], got[31]), (RED, BLUE));
        assert_eq!((got[1], got[30]), ([255, 0, 0, 0], [0, 0, 255, 0]));
        for (x, pixel) in got.iter().enumerate().take(31).skip(1) {
            assert_eq!((pixel[1], pixel[3]), (0, 0), "pixel {x} is {pixel:?}");
        }
        // One seen by a quarter has a quarter of the say: (255 * 64 + 0 * 192) / 256.
        let between = [[255, 0, 0, 64], GREEN, [0, 0, 255, 192]];
        assert_eq!(filled(&between, (3, 1))[1], [64, 0, 191, 0]);
    }

    /// One with nothing clear in it is as it was, and one with nothing else is black.
    #[test]
    fn a_solid_picture_is_left_alone_and_an_empty_one_is_black() {
        let solid = [RED, BLUE, [1, 2, 3, 4], [9, 9, 9, 1]];
        assert_eq!(filled(&solid, (2, 2)), solid);
        assert_eq!(filled(&[GREEN; 6], (3, 2)), [[0; 4]; 6]);
    }

    fn laid(pixels: &[[u8; 4]], size: (u32, u32)) -> Vec<[u8; 4]> {
        let picture = Rgba {
            bytes: pixels.as_flattened(),
            stride: size.0 as usize * 4,
            size,
        };
        let whole = Matte::of(size).whole(size);
        let mut to = vec![0; (whole.0 * whole.1 * 4) as usize];
        lay(&picture, &mut to, whole.0 as usize * 4);
        to.as_chunks().0.to_vec()
    }

    /// The colors are first, then eight pixels of their last, eight of the matte's first, and it.
    #[test]
    fn a_picture_is_laid_with_its_matte_and_a_gap_that_goes_on_as_each() {
        let gray = |a| [a, a, a, 255];
        let (one, two) = ([10, 20, 30, 40], [50, 60, 70, 80]);
        let across = laid(&[one, one, one, two, two, two], (3, 2));
        assert_eq!(across.len(), 3 * (2 + 16 + 2));
        let rows: Vec<_> = across.chunks(3).map(|row| row[0]).collect();
        assert_eq!((rows[0], rows[1]), ([10, 20, 30, 255], [50, 60, 70, 255]));
        assert!(rows[2..10].iter().all(|row| *row == rows[1]));
        assert!(rows[10..19].iter().all(|row| *row == gray(40)));
        assert_eq!(rows[19], gray(80));

        let down = laid(&[one, two, one, two, one, two], (2, 3));
        assert_eq!(down.len(), (2 + 16 + 2) * 3);
        for row in down.chunks(20) {
            assert_eq!((row[0], row[1]), ([10, 20, 30, 255], [50, 60, 70, 255]));
            assert!(row[2..10].iter().all(|pixel| *pixel == row[1]));
            assert!(row[10..19].iter().all(|pixel| *pixel == gray(40)));
            assert_eq!(row[19], gray(80));
        }
    }

    /// A frame's size gives back the picture's, both ways up, and the longest a copy is made keeps
    /// within what an encoder takes.
    #[test]
    fn a_frame_and_its_matte_give_back_the_pictures_size() {
        for (size, way, whole) in [
            ((1920, 1080), Matte::Under, (1920, 2176)),
            ((1080, 1920), Matte::Beside, (2176, 1920)),
            ((640, 640), Matte::Under, (640, 1296)),
            ((4096, 1080), Matte::Under, (4096, 2176)),
        ] {
            assert_eq!(Matte::of(size), way);
            assert_eq!(way.whole(size), whole);
            assert_eq!(way.picture(whole), size);
        }
    }
}
