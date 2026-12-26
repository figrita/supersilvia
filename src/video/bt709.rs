// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the numbers in a file's frames mean, and how any of them become BT.709, which is what
//! every picture here is.
//!
//! A frame says its **matrix**, which makes red, green and blue of its luma and chroma, its
//! **transfer**, which makes light of those, and its **primaries**, which say what red is. BT.601
//! differs from BT.709 in the matrix, which every converter knows. A phone's HDR differs in all
//! three, and no element of GStreamer's makes SDR of it: `videoconvert` scales the format's
//! brightest to white, which leaves the picture dark. So a file whose [`colorimetry`] is
//! [`foreign`] goes through [`ELEMENT`], which this module gives GStreamer, at the head of
//! every chain that reads the file ([`chain`]): its converted copy, its poster, its strip and its
//! preview. What leaves it is what an SDR file would have given.
//!
//! **The method is published, and each step is its standard's:**
//!
//! 1. Light from the signal, by ITU-R BT.2100: PQ's EOTF, or HLG's inverse OETF and its OOTF on
//!    the 1000 nit display it is defined for, whose system gamma is 1.2.
//! 2. BT.709's primaries from the file's, by the matrix of BT.2407, worked out from both sets'
//!    chromaticities.
//! 3. The tone curve of ITU-R BT.2390, its EETF, from the brightest the picture was graded for
//!    down to [`WHITE`], the 203 nits that ITU-R BT.2408 has reference white at. All up to 88 nits
//!    is left as it is, so skin and mid grays are where SDR has them, and what is over that is
//!    rolled off to white and never cut. It is worked out from the largest of a pixel's three
//!    colors and applied to all of them alike (BT.2390's maxRGB), so a bright color stays its
//!    color.
//! 4. The signal for a BT.1886 display, whose gamma is 2.4. A color outside BT.709 is brought to
//!    its edge (BT.2407's simple conversion).
//!
//! By that a gray card, 26 nits, is 42 % of the signal, where BT.709 has 41 %, and reference
//! white 90 %, with what is over it left for the highlights. BT.2020 and Display P3 without HDR
//! have their primaries changed and no tone curve.
//!
//! **The powers are tables** ([`Curve`]), read by the leading bits of a float, so each is as fine
//! in the shadows as at white and off by less than half of an 8-bit step. A frame is worked on
//! by up to four threads and never by more than a quarter of the machine's. One larger than is
//! wanted is halved on its way through, as often as leaves it no smaller.
//!
//! **Tags that make no sense are read as the nearest that do**: a part left unsaid is the one that
//! goes with the rest, and a peak that no display has is 1000 nits.

use gst_video::gst_base;
use gst_video::subclass::prelude::*;
use gst_video::{
    VideoColorMatrix as Matrix, VideoColorPrimaries as Primaries, VideoColorRange as Range,
    VideoColorimetry, VideoTransferFunction as Transfer,
};
use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;
use std::array;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// The element's name in a pipeline.
const ELEMENT: &str = "tobt709";

/// Reference white, in nits: ITU-R BT.2408.
const WHITE: f64 = 203.0;

/// The display HLG is defined for, and the peak of a PQ picture that names none that could be.
const NOMINAL: f64 = 1000.0;

/// PQ's own peak.
const PQ_PEAK: f64 = 10_000.0;

// ---------------------------------------------------------------------------------- the tags

/// What `said` says, with what it leaves out filled in: studio range, and the matrix, transfer and
/// primaries that go with the ones it has. A picture up to 576 lines tall that names no matrix
/// has BT.601's, as GStreamer has it.
fn completed(said: &VideoColorimetry, height: u32) -> VideoColorimetry {
    let wide = matches!(said.matrix(), Matrix::Bt2020)
        || matches!(said.primaries(), Primaries::Bt2020)
        || matches!(said.transfer(), Transfer::AribStdB67 | Transfer::Smpte2084);
    let small = matches!(said.matrix(), Matrix::Bt601)
        || matches!(said.matrix(), Matrix::Unknown) && !wide && height <= 576;
    let (matrix, transfer, primaries) = match (wide, small) {
        (true, _) => (Matrix::Bt2020, Transfer::Bt202010, Primaries::Bt2020),
        (_, true) => (Matrix::Bt601, Transfer::Bt601, Primaries::Smpte170m),
        _ => (Matrix::Bt709, Transfer::Bt709, Primaries::Bt709),
    };
    VideoColorimetry::new(
        match said.range() {
            Range::Unknown => Range::Range16_235,
            range => range,
        },
        match said.matrix() {
            Matrix::Unknown => matrix,
            matrix => matrix,
        },
        match said.transfer() {
            Transfer::Unknown => transfer,
            transfer => transfer,
        },
        match said.primaries() {
            Primaries::Unknown => primaries,
            primaries => primaries,
        },
    )
}

/// The colorimetry of raw YUV `caps`, whole, and what goes with the picture's height where they say
/// nothing of it. `None` for any other caps.
fn colorimetry(caps: &gst::CapsRef) -> Option<VideoColorimetry> {
    let shape = caps.structure(0)?;
    let said = match shape.get::<&str>("colorimetry") {
        Ok(said) => said.parse().ok()?,
        Err(_) => VideoColorimetry::new(
            Range::Unknown,
            Matrix::Unknown,
            Transfer::Unknown,
            Primaries::Unknown,
        ),
    };
    let format = shape.get::<&str>("format").ok()?;
    let format = gst_video::VideoFormat::from_string(format);
    if !gst_video::VideoFormatInfo::from_format(format).is_yuv() {
        return None;
    }
    let height = shape.get::<i32>("height").ok()?;
    Some(completed(&said, u32::try_from(height).unwrap_or(0)))
}

/// Have what `pad` hands on name its colors whole. **A stream may name its matrix and leave out its
/// range**, and `videoconvert` reads a range that is not named as the full one: black at 16 and
/// white at 235, in the picture. **Or it names nothing**, and each element goes by the height of the
/// picture it is given, so one that is scaled before it is converted is read as BT.601 when it is
/// not. Every pad of a file's decoder goes through this.
pub(super) fn name_whole(pad: &gst::Pad) {
    pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, info| {
        if let Some(gst::PadProbeData::Event(event)) = &mut info.data
            && let gst::EventView::Caps(said) = event.view()
            && let Some(whole) = colorimetry(said.caps())
        {
            let mut caps = said.caps_owned();
            caps.make_mut().set("colorimetry", whole.to_string());
            if caps.as_ref() != said.caps() {
                *event = gst::event::Caps::new(&caps);
            }
        }
        gst::PadProbeReturn::Ok
    });
}

/// Whether a picture of this is not BT.709 once `videoconvert` has changed its matrix.
fn foreign(color: &VideoColorimetry) -> bool {
    matches!(color.transfer(), Transfer::AribStdB67 | Transfer::Smpte2084)
        || matches!(
            color.primaries(),
            Primaries::Bt2020 | Primaries::Smpteeg432 | Primaries::Smpterp431
        )
}

/// The head of a chain for a decoder's `caps`, which makes the picture BT.709 where it is not and
/// is nothing where it is. A picture wanted at `short_side`, where that is not 0, may be halved in
/// it and is never smaller than that.
pub(super) fn chain(caps: &gst::CapsRef, short_side: u32) -> String {
    if !colorimetry(caps).is_some_and(|color| foreign(&color)) {
        return String::new();
    }
    if let Err(e) = register() {
        log::warn!("HDR is shown as it lies: {e}");
        return String::new();
    }
    format!("videoconvert ! video/x-raw,format=P010_10LE ! {ELEMENT} short-side={short_side} ! ")
}

fn register() -> Result<(), String> {
    static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| {
            let kind = ToBt709::static_type();
            gst::Element::register(None, ELEMENT, gst::Rank::NONE, kind).map_err(|e| e.to_string())
        })
        .clone()
}

// ---------------------------------------------------------------------------- the standards

/// PQ, BT.2100 table 4: the signal of so many nits.
fn pq_signal(nits: f64) -> f64 {
    let y = (nits / PQ_PEAK).clamp(0.0, 1.0).powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * y) / (1.0 + PQ_C3 * y)).powf(PQ_M2)
}

/// The nits of a PQ signal.
fn pq_nits(signal: f64) -> f64 {
    let e = signal.clamp(0.0, 1.0).powf(1.0 / PQ_M2);
    PQ_PEAK * ((e - PQ_C1).max(0.0) / (PQ_C2 - PQ_C3 * e)).powf(1.0 / PQ_M1)
}

const PQ_M1: f64 = 2610.0 / 16384.0;
const PQ_M2: f64 = 2523.0 / 4096.0 * 128.0;
const PQ_C1: f64 = 3424.0 / 4096.0;
const PQ_C2: f64 = 2413.0 / 4096.0 * 32.0;
const PQ_C3: f64 = 2392.0 / 4096.0 * 32.0;

/// HLG, BT.2100 table 5: the light of the scene, 0 to 1, of a signal.
fn hlg_scene(signal: f64) -> f64 {
    const A: f64 = 0.178_832_77;
    let b = 1.0 - 4.0 * A;
    let c = 0.5 - A * (4.0 * A).ln();
    let signal = signal.clamp(0.0, 1.0);
    if signal <= 0.5 {
        signal * signal / 3.0
    } else {
        (((signal - c) / A).exp() + b) / 12.0
    }
}

/// What HLG's display multiplies the light of a scene by, whose luminance is `scene`, in nits:
/// the OOTF of BT.2100 at [`NOMINAL`], whose gamma is 1.2.
fn hlg_gain(scene: f64) -> f64 {
    NOMINAL * scene.powf(1.2 - 1.0)
}

/// BT.2390's EETF: where `nits` of a picture graded for `peak` is put on a display that has
/// [`WHITE`] and no more. Both are black at black.
fn rolled(nits: f64, peak: f64) -> f64 {
    let top = pq_signal(peak);
    let most = pq_signal(WHITE) / top;
    let e = (pq_signal(nits) / top).min(1.0);
    let knee = 1.5 * most - 0.5;
    if e < knee || most >= 1.0 {
        return nits.min(WHITE);
    }
    let t = (e - knee) / (1.0 - knee);
    let (t2, t3) = (t * t, t * t * t);
    let e = (2.0 * t3 - 3.0 * t2 + 1.0) * knee
        + (t3 - 2.0 * t2 + t) * (1.0 - knee)
        + (3.0 * t2 - 2.0 * t3) * most;
    pq_nits(e * top)
}

type Matrix3 = [[f64; 3]; 3];

/// The x and y of red, green and blue. White is D65 in all of them.
type Chromaticities = [(f64, f64); 3];

/// BT.709's, BT.2020's and Display P3's (SMPTE EG 432-1).
const BT709: Chromaticities = [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06)];
const BT2020: Chromaticities = [(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)];
const P3: Chromaticities = [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)];
const D65: (f64, f64) = (0.3127, 0.3290);

fn times(m: &Matrix3, v: [f64; 3]) -> [f64; 3] {
    array::from_fn(|row| m[row].iter().zip(v).map(|(m, v)| m * v).sum())
}

fn inverse(m: &Matrix3) -> Matrix3 {
    let minor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let whole: f64 = (0..3).map(|c| m[0][c] * minor(0, c)).sum();
    array::from_fn(|r| array::from_fn(|c| minor(c, r) / whole))
}

/// XYZ of these primaries, by SMPTE RP 177: each as bright as makes the three of them white.
fn to_xyz(primaries: &Chromaticities) -> Matrix3 {
    let xyz = |(x, y): (f64, f64)| [x / y, 1.0, (1.0 - x - y) / y];
    let columns = primaries.map(xyz);
    let bare: Matrix3 = array::from_fn(|row| array::from_fn(|c| columns[c][row]));
    let share = times(&inverse(&bare), xyz(D65));
    bare.map(|row| array::from_fn(|c| row[c] * share[c]))
}

/// BT.709's red, green and blue of these primaries', in linear light.
fn to_bt709(primaries: &Chromaticities) -> Matrix3 {
    let (from, to) = (to_xyz(primaries), inverse(&to_xyz(&BT709)));
    let columns: [[f64; 3]; 3] = array::from_fn(|c| times(&to, from.map(|row| row[c])));
    array::from_fn(|row| array::from_fn(|c| columns[c][row]))
}

// -------------------------------------------------------------------------------- the tables

/// How many pixels are worked on at a time.
const RUN: usize = 128;
type Run = [f32; RUN];

/// Added to this, a number under 2^23 is rounded into the last bits of the float.
const WHOLE: f32 = (1 << 23) as f32;

/// `f` of each of its steps.
fn table<const STEPS: usize>(f: impl Fn(u32) -> f64) -> Box<[f32; STEPS]> {
    let values: Box<[f32]> = (0..STEPS as u32).map(|step| f(step) as f32).collect();
    values.try_into().expect("as many as there are steps")
}

/// A function of light as a table: 256 steps to each doubling, up from [`FAINT`].
struct Curve(Box<[f32; Curve::STEPS]>);

/// The least light a table tells from none: a tenth of an 8-bit step, in the signal.
const FAINT: f32 = 1.0 / (1 << 27) as f32;

impl Curve {
    const STEPS: usize = 8192;
    /// Bits of a float below the eight of its fraction that tell the steps of a doubling apart.
    const BELOW: u32 = f32::MANTISSA_DIGITS - 1 - 8;

    fn of(f: impl Fn(f64) -> f64) -> Self {
        Self(table(|step| {
            let middle = FAINT.to_bits() + (step << Self::BELOW) + (1 << (Self::BELOW - 1));
            f(f64::from(f32::from_bits(middle)))
        }))
    }

    /// Put the function of each of `light`, which is 1 at the most, in its place.
    #[inline]
    fn at(&self, light: &mut Run) {
        let mut steps = [0; RUN];
        for (step, light) in steps.iter_mut().zip(light.iter()) {
            let light = if *light > FAINT { *light } else { FAINT };
            let light = if light < 1.0 { light } else { 1.0 };
            *step = (light.to_bits() - FAINT.to_bits()) >> Self::BELOW;
        }
        for (value, step) in light.iter_mut().zip(&steps) {
            *value = self.0[*step as usize % Self::STEPS];
        }
    }
}

/// A function of the signal as a table, whose steps are a quarter of a 10-bit one.
struct Signal(Box<[f32; Signal::STEPS]>);

impl Signal {
    const STEPS: usize = 4096;

    fn of(f: impl Fn(f64) -> f64) -> Self {
        Self(table(|step| f(f64::from(step) / (Self::STEPS - 1) as f64)))
    }

    /// Put the function of each of `signal` in its place.
    #[inline]
    fn at(&self, signal: &mut Run) {
        let mut steps = [0; RUN];
        for (step, signal) in steps.iter_mut().zip(signal.iter()) {
            let signal = if *signal > 0.0 { *signal } else { 0.0 };
            let signal = if signal < 1.0 { signal } else { 1.0 };
            *step = (signal * (Self::STEPS - 1) as f32 + WHOLE).to_bits();
        }
        for (value, step) in signal.iter_mut().zip(&steps) {
            *value = self.0[*step as usize % Self::STEPS];
        }
    }
}

/// How one kind of picture becomes BT.709.
struct Mapping {
    /// `(value - black) * scale` of a 16-bit luma, and the same of a chroma about its middle.
    luma: (f32, f32),
    chroma: f32,
    /// What red takes of V, green of U and of V, and blue of U.
    of_chroma: [f32; 4],
    /// Light of the signal, as a share of the brightest there is.
    light: Signal,
    /// HLG's gain by the luminance of the scene, whose shares of red, green and blue are beside it.
    scene: Option<(Curve, [f32; 3])>,
    primaries: [[f32; 3]; 3],
    /// The gain of the tone curve by the largest color, which takes the brightest there is to white.
    tone: Curve,
    /// BT.1886's signal.
    signal: Curve,
}

impl Mapping {
    /// For a picture of this colorimetry, graded for `peak` nits where it is PQ.
    fn new(color: &VideoColorimetry, peak: f64) -> Self {
        let chromaticities = match color.primaries() {
            Primaries::Bt2020 => &BT2020,
            Primaries::Smpteeg432 | Primaries::Smpterp431 => &P3,
            _ => &BT709,
        };
        let primaries = to_bt709(chromaticities);
        // The most one color of BT.709 can be of a color within the other primaries.
        let most: f64 = primaries
            .iter()
            .map(|row| row.iter().filter(|m| **m > 0.0).sum())
            .fold(1.0, f64::max);
        let (light, scene, brightest) = match color.transfer() {
            Transfer::AribStdB67 => {
                let shares = to_xyz(chromaticities)[1].map(|share| share as f32);
                let gain = Curve::of(|scene| hlg_gain(scene) / NOMINAL);
                (Signal::of(hlg_scene), Some((gain, shares)), NOMINAL)
            }
            Transfer::Smpte2084 => (
                Signal::of(|signal| (pq_nits(signal) / peak).min(1.0)),
                None,
                peak,
            ),
            _ => (Signal::of(|signal| signal.powf(2.4)), None, WHITE),
        };
        let tone = Curve::of(|largest| {
            let nits = largest * most * brightest;
            rolled(nits, brightest) / WHITE / largest
        });
        let (kr, kb) = (color.matrix().kr_kb()).unwrap_or(match chromaticities {
            &BT709 => (0.2126, 0.0722),
            _ => (0.2627, 0.0593),
        });
        let kg = 1.0 - kr - kb;
        // Of 16 bits, whose lowest six are nothing in a frame of 10.
        let step = f64::from(1 << 8);
        let (black, tall, wide) = if color.range() == Range::Range0_255 {
            (0.0, 1023.0 * 64.0, 1023.0 * 64.0)
        } else {
            (16.0 * step, 219.0 * step, 224.0 * step)
        };
        Self {
            luma: (black as f32, (1.0 / tall) as f32),
            chroma: (1.0 / wide) as f32,
            of_chroma: [
                2.0 * (1.0 - kr),
                -2.0 * kb * (1.0 - kb) / kg,
                -2.0 * kr * (1.0 - kr) / kg,
                2.0 * (1.0 - kb),
            ]
            .map(|v| v as f32),
            light,
            scene,
            // As shares of the largest one there can be, which is what the tone curve takes.
            primaries: primaries.map(|row| row.map(|m| (m / most) as f32)),
            tone,
            signal: Curve::of(|light| light.powf(1.0 / 2.4)),
        }
    }

    /// BT.709's signal of a run of pixels: red, green and blue, 0 to 1. `y` is their luma, and `u`
    /// and `v` their chroma, a value for each two of them, as they lie in 16 bits.
    #[inline]
    #[allow(clippy::needless_range_loop)] // One place in many arrays at once.
    fn over(&self, y: &Run, [u, v]: &[[f32; RUN / 2]; 2], out: &mut [Run; 3]) {
        const MIDDLE: f32 = 32768.0;
        let [of_v, by_u, by_v, of_u] = self.of_chroma;
        let [r, g, b] = out;
        for (n, y) in y.as_chunks::<2>().0.iter().enumerate() {
            let u = (u[n] - MIDDLE) * self.chroma;
            let v = (v[n] - MIDDLE) * self.chroma;
            let (red, green, blue) = (of_v * v, by_u * u + by_v * v, of_u * u);
            for (i, y) in y.iter().enumerate() {
                let y = (y - self.luma.0) * self.luma.1;
                r[n * 2 + i] = y + red;
                g[n * 2 + i] = y + green;
                b[n * 2 + i] = y + blue;
            }
        }
        self.light.at(r);
        self.light.at(g);
        self.light.at(b);
        let mut gain = [1.0; RUN];
        if let Some((curve, of)) = &self.scene {
            for i in 0..RUN {
                gain[i] = of[0] * r[i] + of[1] * g[i] + of[2] * b[i];
            }
            curve.at(&mut gain);
        }
        let larger = |a: f32, b: f32| if a > b { a } else { b };
        let mut tone = [0.0; RUN];
        let [of_r, of_g, of_b] = &self.primaries;
        for i in 0..RUN {
            let from = [r[i] * gain[i], g[i] * gain[i], b[i] * gain[i]];
            r[i] = of_r[0] * from[0] + of_r[1] * from[1] + of_r[2] * from[2];
            g[i] = of_g[0] * from[0] + of_g[1] * from[1] + of_g[2] * from[2];
            b[i] = of_b[0] * from[0] + of_b[1] * from[1] + of_b[2] * from[2];
            tone[i] = larger(larger(r[i], g[i]), b[i]);
        }
        self.tone.at(&mut tone);
        for color in [r, g, b] {
            for (color, tone) in color.iter_mut().zip(&tone) {
                *color *= tone;
            }
            self.signal.at(color);
        }
    }

    /// Two rows of the picture, NV12's luma and the chroma they share, from the rows of `source`
    /// that lie under them.
    fn rows(&self, source: &Source<'_>, row: usize, luma: [&mut [u8]; 2], chroma: &mut [u8]) {
        let [upper, lower] = luma;
        let both = upper.chunks_mut(RUN).zip(lower.chunks_mut(RUN));
        for (n, (luma, chroma)) in both.zip(chroma.chunks_mut(RUN)).enumerate() {
            let at = n * RUN;
            let [mut u, mut v] = [[0.0; RUN / 2]; 2];
            source.chroma(at / 2, row / 2, [&mut u, &mut v]);
            // Of the four pixels each chroma is for.
            let mut sums = [[0.0; RUN / 2]; 3];
            for (line, luma) in [luma.0, luma.1].into_iter().enumerate() {
                let mut y = [0.0; RUN];
                source.luma(at, row + line, &mut y);
                let mut out = [[0.0; RUN]; 3];
                self.over(&y, &[u, v], &mut out);
                let [r, g, b] = &out;
                let mut value = [0; RUN];
                for (i, value) in value.iter_mut().enumerate() {
                    let y = luminance(r[i], g[i], b[i]);
                    *value = (WHOLE + (16.0 + 219.0 * y)).to_bits() as u8;
                }
                luma.copy_from_slice(&value[..luma.len()]);
                for (sum, color) in sums.iter_mut().zip(&out) {
                    for (sum, two) in sum.iter_mut().zip(color.as_chunks::<2>().0) {
                        *sum += two[0] + two[1];
                    }
                }
            }
            let [r, g, b] = &sums;
            let mut pairs = [[0; 2]; RUN / 2];
            for (i, pair) in pairs.iter_mut().enumerate() {
                let y = luminance(r[i], g[i], b[i]);
                let part = |of: f32| (WHOLE + (128.0 + 224.0 / 4.0 * of)).to_bits();
                let u = part((b[i] - y) * (1.0 / 1.8556));
                let v = part((r[i] - y) * (1.0 / 1.5748));
                *pair = ((u & 0xff | v << 8) as u16).to_le_bytes();
            }
            chroma.copy_from_slice(&pairs.as_flattened()[..chroma.len()]);
        }
    }

    /// The whole picture, on as many `threads`.
    fn frame(&self, source: &Source<'_>, to: Target<'_>, threads: usize) {
        let Target {
            luma,
            chroma,
            strides,
            width,
            height,
        } = to;
        let pairs = height.div_ceil(2);
        let each = pairs.div_ceil(threads.max(1)).max(1);
        std::thread::scope(|scope| {
            let luma = luma.chunks_mut(strides[0] * 2 * each);
            let chroma = chroma.chunks_mut(strides[1] * each);
            for (part, (luma, chroma)) in luma.zip(chroma).take(threads).enumerate() {
                let first = part * each;
                let work = move || {
                    let mut spare = vec![0; width];
                    let luma = luma.chunks_mut(strides[0] * 2);
                    let chroma = chroma.chunks_mut(strides[1]);
                    for (pair, (luma, chroma)) in (first..pairs).zip(luma.zip(chroma)) {
                        let (upper, lower) = luma.split_at_mut(strides[0].min(luma.len()));
                        // The last row of an odd number of them has none beside it.
                        let lower = if pair * 2 + 1 < height {
                            &mut lower[..width]
                        } else {
                            &mut spare[..]
                        };
                        let chroma = &mut chroma[..width.div_ceil(2) * 2];
                        self.rows(source, pair * 2, [&mut upper[..width], lower], chroma);
                    }
                };
                scope.spawn(work);
            }
        });
    }
}

/// BT.709's luma of a signal.
#[inline]
fn luminance(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// A frame of P010.
struct Source<'a> {
    luma: &'a [u8],
    chroma: &'a [u8],
    strides: [usize; 2],
    width: usize,
    height: usize,
    /// How many of its pixels across, and down, are one of the picture's.
    halved: usize,
}

impl Source<'_> {
    fn luma(&self, at: usize, row: usize, to: &mut Run) {
        let plane = Plane {
            bytes: self.luma,
            stride: self.strides[0],
            size: (self.width, self.height),
        };
        plane.means::<1>(0, self.halved, (at, row), to);
    }

    fn chroma(&self, at: usize, row: usize, to: [&mut [f32; RUN / 2]; 2]) {
        let plane = Plane {
            bytes: self.chroma,
            stride: self.strides[1],
            size: (self.width.div_ceil(2), self.height.div_ceil(2)),
        };
        for (part, to) in to.into_iter().enumerate() {
            plane.means::<2>(part, self.halved, (at, row), to);
        }
    }
}

/// One plane of 16-bit numbers.
struct Plane<'a> {
    bytes: &'a [u8],
    stride: usize,
    /// Pixels across and down.
    size: (usize, usize),
}

impl Plane<'_> {
    /// Number `part` of the `PARTS` each pixel has, from pixel `at` of row `row` of the picture
    /// on, each the mean of a square of the plane's, `halved` a side. Past an edge the last one
    /// stands.
    #[inline]
    fn means<const PARTS: usize>(
        &self,
        part: usize,
        halved: usize,
        (at, row): (usize, usize),
        to: &mut [f32],
    ) {
        let (width, height) = self.size;
        let start = (at * halved).min(width - 1);
        let within = ((width - start) / halved).clamp(1, to.len());
        let (to, past) = to.split_at_mut(within);
        to.fill(0.0);
        for line in 0..halved {
            let line = (row * halved + line).min(height - 1) * self.stride;
            let pixels = self.bytes[line..].as_chunks::<2>().0.as_chunks::<PARTS>().0;
            let pixels = &pixels[start..];
            // The sizes there are most of are spelled out, for the compiler to do many at once.
            match halved {
                1 => add::<PARTS, 1>(part, pixels.as_chunks().0, to),
                2 => add::<PARTS, 2>(part, pixels.as_chunks().0, to),
                _ => {
                    for (to, run) in to.iter_mut().zip(pixels.chunks(halved)) {
                        *to += sum(part, run);
                    }
                }
            }
        }
        let share = 1.0 / (halved * halved) as f32;
        for to in to.iter_mut() {
            *to *= share;
        }
        past.fill(to[within - 1]);
    }
}

/// Add to each of `to` number `part` of the pixels of its run.
#[inline]
fn add<const PARTS: usize, const LONG: usize>(
    part: usize,
    runs: &[[[[u8; 2]; PARTS]; LONG]],
    to: &mut [f32],
) {
    for (to, run) in to.iter_mut().zip(runs) {
        *to += sum(part, run);
    }
}

#[inline]
fn sum<const PARTS: usize>(part: usize, run: &[[[u8; 2]; PARTS]]) -> f32 {
    let numbers = run.iter().map(|pixel| u16::from_le_bytes(pixel[part]));
    // Processors have an instruction for a signed one.
    numbers.map(i32::from).sum::<i32>() as f32
}

/// A frame of NV12 to be filled in.
struct Target<'a> {
    luma: &'a mut [u8],
    chroma: &'a mut [u8],
    strides: [usize; 2],
    width: usize,
    height: usize,
}

// ------------------------------------------------------------------------------- the element

/// How many pixels of a picture this size are to be one, across and down: as many halvings as leave
/// its shorter side no shorter than `short_side`, and both sides whole and even.
fn halving(width: i32, height: i32, short_side: u32) -> i32 {
    let mut halved = 1;
    let fits = |by: i32| {
        width % (by * 2) == 0
            && height % (by * 2) == 0
            && u32::try_from(width.min(height) / by).is_ok_and(|side| side >= short_side)
    };
    while short_side > 0 && halved < 64 && fits(halved * 2) {
        halved *= 2;
    }
    halved
}

/// The most threads one frame is worked on by: a quarter of the machine's, four at most, since
/// somebody is editing meanwhile.
fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |all| (all.get() / 4).clamp(1, 4))
}

/// The nits a PQ picture was graded for: its mastering display's peak as BT.2390 has it, or the
/// brightest in it, or [`NOMINAL`] where neither is one that could be.
fn peak(caps: &gst::CapsRef) -> f64 {
    let display = gst_video::VideoMasteringDisplayInfo::from_caps(caps)
        .map(|display| f64::from(display.max_display_mastering_luminance()) / 10_000.0);
    let content = gst_video::VideoContentLightLevel::from_caps(caps)
        .map(|content| f64::from(content.max_content_light_level()));
    [display.ok(), content.ok()]
        .into_iter()
        .flatten()
        .find(|nits| (WHITE..=PQ_PEAK).contains(nits))
        .unwrap_or(NOMINAL)
}

glib::wrapper! {
    /// P010 of any colorimetry in, NV12 in BT.709 out.
    struct ToBt709(ObjectSubclass<Work>)
        @extends gst_video::VideoFilter, gst_base::BaseTransform, gst::Element, gst::Object;
}

#[derive(Default)]
struct Work {
    short_side: AtomicU32,
    mapping: Mutex<Option<Arc<Mapping>>>,
}

#[glib::object_subclass]
impl ObjectSubclass for Work {
    const NAME: &'static str = "SupersilviaToBt709";
    type Type = ToBt709;
    type ParentType = gst_video::VideoFilter;
}

impl ObjectImpl for Work {
    fn properties() -> &'static [glib::ParamSpec] {
        static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
        PROPERTIES.get_or_init(|| {
            let short_side = glib::ParamSpecUInt::builder("short-side")
                .blurb("The picture is halved while its shorter side is no shorter than this")
                .build();
            vec![short_side]
        })
    }

    fn set_property(&self, _id: usize, value: &glib::Value, _pspec: &glib::ParamSpec) {
        if let Ok(short_side) = value.get() {
            self.short_side.store(short_side, Ordering::Relaxed);
        }
    }

    fn property(&self, _id: usize, _pspec: &glib::ParamSpec) -> glib::Value {
        self.short_side.load(Ordering::Relaxed).to_value()
    }
}

impl GstObjectImpl for Work {}

impl ElementImpl for Work {
    fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
        static METADATA: OnceLock<gst::subclass::ElementMetadata> = OnceLock::new();
        Some(METADATA.get_or_init(|| {
            gst::subclass::ElementMetadata::new(
                "To BT.709",
                "Filter/Converter/Video",
                "Makes BT.709 of HDR and wide-gamut pictures",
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
                of("sink", gst::PadDirection::Sink, DEEP),
                of("src", gst::PadDirection::Src, gst_video::VideoFormat::Nv12),
            ]
            .into_iter()
            .flatten()
            .collect()
        })
    }
}

/// Ten bits in sixteen, which is what the machines' decoders make of them.
const DEEP: gst_video::VideoFormat = gst_video::VideoFormat::P01010le;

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
        let short_side = self.short_side.load(Ordering::Relaxed);
        let mut other = caps.clone();
        for shape in other.make_mut().iter_mut() {
            shape.remove_fields([
                "colorimetry",
                "chroma-site",
                "mastering-display-info",
                "content-light-level",
            ]);
            if direction == gst::PadDirection::Sink {
                shape.set("format", "NV12");
                shape.set("colorimetry", "bt709");
                let size = (shape.get::<i32>("width"), shape.get::<i32>("height"));
                if let (Ok(width), Ok(height)) = size {
                    let halved = halving(width, height, short_side);
                    shape.set("width", width / halved);
                    shape.set("height", height / halved);
                    continue;
                }
            } else {
                shape.set("format", DEEP.to_str());
            }
            shape.remove_fields(["width", "height"]);
        }
        // A size left open is any.
        let open = gst_video::VideoCapsBuilder::new().build();
        let other = other.intersect(&open);
        Some(match filter {
            Some(filter) => filter.intersect_with_mode(&other, gst::CapsIntersectMode::First),
            None => other,
        })
    }
}

impl VideoFilterImpl for Work {
    fn set_info(
        &self,
        caps: &gst::Caps,
        info: &gst_video::VideoInfo,
        _to: &gst::Caps,
        _to_info: &gst_video::VideoInfo,
    ) -> Result<(), gst::LoggableError> {
        let color = completed(&info.colorimetry(), info.height());
        let mapping = Arc::new(Mapping::new(&color, peak(caps)));
        *self.mapping.lock().unwrap_or_else(PoisonError::into_inner) = Some(mapping);
        Ok(())
    }

    fn transform_frame(
        &self,
        from: &gst_video::VideoFrameRef<&gst::BufferRef>,
        to: &mut gst_video::VideoFrameRef<&mut gst::BufferRef>,
    ) -> Result<gst::FlowSuccess, gst::FlowError> {
        let mapping = self.mapping.lock().unwrap_or_else(PoisonError::into_inner);
        let mapping = mapping.clone().ok_or(gst::FlowError::NotNegotiated)?;
        let strides = |strides: &[i32]| {
            [strides[0], strides[1]].map(|stride| usize::try_from(stride).unwrap_or(0))
        };
        let [luma, chroma, ..] = from.planes_data();
        let source = Source {
            luma,
            chroma,
            strides: strides(from.plane_stride()),
            width: from.width() as usize,
            height: from.height() as usize,
            halved: (from.width() / to.width().max(1)).max(1) as usize,
        };
        let (width, height) = (to.width() as usize, to.height() as usize);
        let strides = strides(to.plane_stride());
        let [luma, chroma, ..] = to.planes_data_mut();
        let target = Target {
            luma,
            chroma,
            strides,
            width,
            height,
        };
        mapping.frame(&source, target, threads());
        Ok(gst::FlowSuccess::Ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(got: f64, want: f64, by: f64) {
        assert!((got - want).abs() <= by, "{got} for {want}");
    }

    /// The numbers the standards print. BT.2408 table 1: a gray card is 26 nits and 38 % of both
    /// signals, reference white 203 nits, 58 % of PQ and 75 % of HLG. BT.2100: PQ's top is 10,000.
    #[test]
    fn the_curves_give_the_numbers_the_standards_print() {
        for (nits, signal) in [(26.0, 0.38), (203.0, 0.58), (1000.0, 0.75), (10_000.0, 1.0)] {
            near(pq_signal(nits), signal, 0.005);
            near(pq_nits(pq_signal(nits)), nits, nits * 1e-9);
        }
        let hlg = |signal: f64| hlg_scene(signal) * hlg_gain(hlg_scene(signal));
        near(hlg(0.38), 26.0, 0.5);
        near(hlg(0.75), 203.0, 0.5);
        near(hlg(1.0), 1000.0, 0.01);
        near(hlg_scene(0.5), 1.0 / 12.0, 1e-9);
    }

    /// The green of a picture of `height` whose caps name no colors, made RGB after it is scaled to
    /// the height of a strip.
    fn green_once_scaled(height: i32) -> [u8; 3] {
        gst::init().unwrap();
        let pipeline = gst::parse::launch(&format!(
            "appsrc name=src format=time \
             caps=video/x-raw,format=NV12,width=640,height={height},framerate=30/1 \
             ! identity name=dec ! videoscale ! videoconvert \
             ! video/x-raw,format=RGBA,width=80,height=48 ! appsink name=sink sync=false"
        ));
        let pipeline = pipeline.unwrap().downcast::<gst::Pipeline>().unwrap();
        name_whole(&pipeline.by_name("dec").unwrap().static_pad("src").unwrap());
        let src = pipeline.by_name("src").unwrap();
        let src = src.downcast::<gstreamer_app::AppSrc>().unwrap();
        let sink = pipeline.by_name("sink").unwrap();
        let sink = sink.downcast::<gstreamer_app::AppSink>().unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        // BT.709's numbers for pure green.
        let luma = 640 * usize::try_from(height).unwrap();
        let mut bytes = vec![173; luma];
        bytes.extend([42, 26].repeat(luma / 4));
        src.push_buffer(gst::Buffer::from_slice(bytes)).unwrap();
        src.end_of_stream().unwrap();
        let sample = sink.pull_sample().unwrap();
        let picture = sample.buffer().unwrap().map_readable().unwrap();
        let green = [picture[0], picture[1], picture[2]];
        drop(picture);
        pipeline.set_state(gst::State::Null).unwrap();
        green
    }

    /// The height that says which matrix it is, is the file's and not the strip's: by BT.601 the same
    /// numbers have some red in them.
    #[test]
    fn colors_that_are_not_named_go_by_the_height_of_the_file() {
        for (height, red) in [(720, 0.0), (480, 20.0)] {
            let seen = green_once_scaled(height).map(f64::from);
            near(seen[0], red, 5.0);
            near(seen[1], 255.0, 5.0);
        }
    }

    /// BT.2407's matrix from BT.2020 to BT.709, to the four places it prints, and no gray changed.
    #[test]
    fn the_primaries_change_by_the_printed_matrix() {
        let printed = [
            [1.6605, -0.5876, -0.0728],
            [-0.1246, 1.1329, -0.0083],
            [-0.0182, -0.1006, 1.1187],
        ];
        for (row, printed) in to_bt709(&BT2020).iter().zip(printed) {
            for (got, printed) in row.iter().zip(printed) {
                near(*got, printed, 6e-5);
            }
            near(row.iter().sum(), 1.0, 1e-9);
        }
        for row in to_bt709(&P3) {
            near(row.iter().sum(), 1.0, 1e-9);
        }
        near(to_xyz(&BT2020)[1][0], 0.2627, 5e-5);
        near(to_xyz(&BT709)[1][2], 0.0722, 5e-5);
    }

    /// What is under the knee is as it was, 203 nits of 1000 are 159, the top is white, and all
    /// between go up without a stop or a bend back.
    #[test]
    fn highlights_are_rolled_off_and_not_cut() {
        for nits in [0.0, 0.5, 26.0, 87.0] {
            near(rolled(nits, 1000.0), nits, 1e-9);
        }
        near(rolled(203.0, 1000.0), 159.0, 0.5);
        near(rolled(203.0, 4000.0), 127.9, 0.5);
        for peak in [250.0, 400.0, 1000.0, 4000.0, 10_000.0] {
            near(rolled(peak, peak), WHITE, 1e-6);
            let steps = (1..=200).map(|i| rolled(peak * f64::from(i) / 200.0, peak));
            let steps: Vec<_> = steps.collect();
            assert!(steps.is_sorted_by(|a, b| a < b), "{peak}: {steps:?}");
        }
        near(rolled(150.0, WHITE), 150.0, 1e-9);
        near(rolled(300.0, WHITE), WHITE, 1e-9);
    }

    fn color(said: &str) -> VideoColorimetry {
        gst::init().unwrap();
        completed(&said.parse().unwrap(), 1080)
    }

    /// Bytes of 10-bit numbers as P010 has them, a row at a time, each row `spare` bytes longer
    /// than it needs to be.
    fn deep(rows: impl Iterator<Item = Vec<u16>>, spare: usize) -> (Vec<u8>, usize) {
        let mut stride = 0;
        let mut bytes = Vec::new();
        for row in rows {
            bytes.extend(row.iter().flat_map(|v| (v << 6).to_le_bytes()));
            bytes.resize(bytes.len() + spare, 0xff);
            stride = row.len() * 2 + spare;
        }
        (bytes, stride)
    }

    /// The Y, Cb and Cr that a flat picture of these becomes, on every pixel of it alike.
    fn patch(mapping: &Mapping, [y, u, v]: [u16; 3]) -> [u8; 3] {
        let (width, height) = (201_usize, 7_usize);
        let (luma, across) = deep((0..height).map(|_| vec![y; width]), 10);
        let pairs = |_| [u, v].repeat(width.div_ceil(2));
        let (chroma, along) = deep((0..height.div_ceil(2)).map(pairs), 6);
        let source = Source {
            luma: &luma,
            chroma: &chroma,
            strides: [across, along],
            width,
            height,
            halved: 1,
        };
        let strides = [208, 204];
        let [mut luma, mut chroma] = [vec![0; 208 * height], vec![0; 204 * height.div_ceil(2)]];
        let target = Target {
            luma: &mut luma,
            chroma: &mut chroma,
            strides,
            width,
            height,
        };
        mapping.frame(&source, target, 3);
        for row in luma.chunks(strides[0]) {
            assert!(row[..width].iter().all(|v| *v == luma[0]));
            assert!(row[width..].iter().all(|v| *v == 0), "past its end");
        }
        for row in chroma.chunks(strides[1]) {
            assert!(row[..202].chunks(2).all(|pair| pair == &chroma[..2]));
            assert!(row[202..].iter().all(|v| *v == 0), "past its end");
        }
        [luma[0], chroma[0], chroma[1]]
    }

    /// To a step. A color with none of another in it, whose chroma is far from the middle, is held
    /// to two and a half: what it has none of is one large number less another, and the tables'
    /// last bit is left over.
    fn becomes(mapping: &Mapping, from: [u16; 3], want: [f64; 3]) {
        let got = patch(mapping, from);
        let far = from[1..].iter().any(|c| c.abs_diff(512) > 60);
        let by = if far { 2.5 } else { 1.2 };
        for (got, want) in got.iter().zip(want) {
            assert!(
                (f64::from(*got) - want).abs() <= by,
                "{from:?} is {got:?} and not {want}"
            );
        }
    }

    /// Grays by hand: the signal of HLG at 0, 38, 50, 75 and 100 %, and of PQ at 0, 26, 50, 203 and
    /// 1000 nits, and the BT.1886 signal of what BT.2390 leaves of each, `16 + 219 (n / 203)^(1/2.4)`.
    #[test]
    fn grays_are_where_sdr_has_them() {
        let hlg = Mapping::new(&color("bt2100-hlg"), NOMINAL);
        for (from, to) in [
            (64, 16.0),
            (397, 109.0),
            (502, 138.2),
            (721, 213.8),
            (940, 235.0),
        ] {
            becomes(&hlg, [from, 512, 512], [to, 128.0, 128.0]);
        }
        let pq = Mapping::new(&color("bt2100-pq"), 1000.0);
        for (from, to) in [
            (64, 16.0),
            (397, 109.0),
            (450, 138.2),
            (573, 213.8),
            (723, 235.0),
            (940, 235.0),
        ] {
            becomes(&pq, [from, 512, 512], [to, 128.0, 128.0]);
        }
        // Graded for 4000 nits, reference white leaves more room over it.
        let bright = Mapping::new(&color("bt2100-pq"), 4000.0);
        becomes(&bright, [573, 512, 512], [196.7, 128.0, 128.0]);
        // BT.2020 without HDR is as bright as it was, at every step.
        let sdr = Mapping::new(&color("bt2020-10"), NOMINAL);
        for from in (64..=940).step_by(12) {
            let to = f64::from(from) / 4.0;
            becomes(&sdr, [from, 512, 512], [to, 128.0, 128.0]);
        }
    }

    /// BT.709's red, green and blue at 50 nits, and a skin's color, as each format has them in whole
    /// numbers of 10 bits. What is wanted is the standards' own arithmetic of those numbers, worked
    /// without a table. The colors themselves are `[42.0, 113.7, 190.5]`, `[103.4, 79.8, 71.3]`,
    /// `[24.8, 190.5, 122.3]` and `[138.3, 115.0, 145.0]`: half a 10-bit step of a color that is not
    /// there is as much as five steps of 8 bits away from it.
    #[test]
    fn a_color_of_bt709_comes_back_as_itself() {
        let hlg = Mapping::new(&color("bt2100-hlg"), NOMINAL);
        becomes(&hlg, [259, 440, 649], [42.0, 113.7, 190.5]);
        becomes(&hlg, [431, 385, 436], [105.1, 81.9, 74.1]);
        becomes(&hlg, [163, 732, 522], [27.4, 189.1, 124.4]);
        becomes(&hlg, [501, 464, 551], [138.4, 115.0, 144.8]);
        let pq = Mapping::new(&color("bt2100-pq"), 1000.0);
        becomes(&pq, [295, 453, 593], [45.1, 112.0, 188.5]);
        becomes(&pq, [412, 437, 478], [106.4, 81.6, 76.9]);
        becomes(&pq, [204, 641, 532], [26.3, 189.9, 121.3]);
        becomes(&pq, [451, 492, 528], [138.6, 115.0, 145.2]);
        let sdr = Mapping::new(&color("bt2020-10"), NOMINAL);
        becomes(&sdr, [284, 440, 639], [42.0, 113.7, 190.6]);
        becomes(&sdr, [475, 385, 440], [103.3, 79.9, 71.3]);
        becomes(&sdr, [178, 704, 525], [26.5, 189.6, 124.9]);
        becomes(&sdr, [556, 465, 552], [138.3, 114.9, 145.1]);
        // The full range: black is 0 and white 1023.
        let full = Mapping::new(&color("1:6:13:7"), NOMINAL);
        becomes(&full, [0, 512, 512], [16.0, 128.0, 128.0]);
        becomes(&full, [1023, 512, 512], [235.0, 128.0, 128.0]);
    }

    /// A red as bright as HDR has it is told from one that is brighter still, and is the same red.
    #[test]
    fn a_bright_color_keeps_its_color_and_its_steps() {
        let pq = Mapping::new(&color("bt2100-pq"), 1000.0);
        let mut before = 0;
        for red in [150.0, 250.0, 400.0, 600.0] {
            let (r, rest) = (pq_signal(red), pq_signal(red / 4.0));
            let y = 0.2627 * r + 0.7373 * rest;
            let part = |c: f64| (512.0 + 896.0 * c).round() as u16;
            let [y, u, v] = patch(
                &pq,
                [
                    (64.0 + 876.0 * y).round() as u16,
                    part((rest - y) / 1.8814),
                    part((r - y) / 1.4746),
                ],
            );
            assert!(y > before, "{red} nits: {y} after {before}");
            before = y;
            // By BT.709's matrix, how much of the red there is of each of the others.
            let (y, u, v) = (
                f64::from(y) - 16.0,
                f64::from(u) - 128.0,
                f64::from(v) - 128.0,
            );
            let (y, u, v) = (y / 219.0, u / 224.0, v / 224.0);
            let (r, b) = (y + 1.5748 * v, y + 1.8556 * u);
            assert!(r < 1.01, "{red} nits: not past white");
            // In light: (1.6605 - 0.1651) and (-0.0182 + 0.2545) of the red.
            near((b / r).powf(2.4), 0.2363 / 1.4954, 0.012);
        }
    }

    /// The tables against the powers they stand for, all over the signal: under a step apart.
    #[test]
    fn the_tables_are_as_good_as_the_powers() {
        for (said, peak) in [
            ("bt2100-hlg", NOMINAL),
            ("bt2100-pq", 1000.0),
            ("bt2100-pq", 4000.0),
        ] {
            let color = color(said);
            let mapping = Mapping::new(&color, peak);
            let matrix = to_bt709(&BT2020);
            for y in (64..=940).step_by(73) {
                for u in (64..=960).step_by(128) {
                    for v in (64..=960).step_by(128) {
                        let run = |v: i32| v as f32 * 64.0;
                        let chroma = [[run(u); RUN / 2], [run(v); RUN / 2]];
                        let mut got = [[0.0; RUN]; 3];
                        mapping.over(&[run(y); RUN], &chroma, &mut got);
                        let y = f64::from(y - 64) / 876.0;
                        let (u, v) = (f64::from(u - 512) / 896.0, f64::from(v - 512) / 896.0);
                        let (r, b) = (y + 1.4746 * v, y + 1.8814 * u);
                        let g = (y - 0.2627 * r - 0.0593 * b) / 0.678;
                        let nits = if peak == NOMINAL && said == "bt2100-hlg" {
                            let scene = [r, g, b].map(hlg_scene);
                            let gain = hlg_gain(times(&to_xyz(&BT2020), scene)[1]);
                            scene.map(|c| c * gain)
                        } else {
                            [r, g, b].map(|c| pq_nits(c).min(peak))
                        };
                        let nits = times(&matrix, nits);
                        let largest = nits[0].max(nits[1]).max(nits[2]);
                        for (got, nits) in got.into_iter().map(|c| c[0]).zip(nits) {
                            let light = nits.max(0.0) * rolled(largest, peak) / largest.max(1e-9);
                            let want = (light / WHITE).powf(1.0 / 2.4);
                            // Next to a strong color a tenth of the signal is as good as none.
                            let by = if want < 0.1 { 4.0 } else { 0.8 };
                            near(f64::from(got), want, by / 255.0);
                        }
                    }
                }
            }
        }
    }

    /// A stream that names part of its colors has the rest filled in to go with it.
    #[test]
    fn tags_are_filled_in_with_what_goes_with_them() {
        gst::init().unwrap();
        let whole = |said: &str, height| {
            let said = completed(&said.parse().unwrap(), height);
            said.to_string()
        };
        assert_eq!(whole("0:3:0:0", 480), "bt709");
        assert_eq!(whole("0:4:0:0", 1080), "bt601");
        assert_eq!(whole("0:0:0:0", 480), "bt601");
        assert_eq!(whole("0:0:0:0", 1080), "bt709");
        assert_eq!(whole("1:3:0:0", 1080), "1:3:5:1", "the full range stays");
        assert_eq!(whole("0:0:15:0", 480), "bt2100-hlg");
    }
}
