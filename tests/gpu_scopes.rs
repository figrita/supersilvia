// SPDX-License-Identifier: AGPL-3.0-or-later

//! The scopes: every texel of a picture counted where its own numbers say, on color bars and on a
//! ramp, nothing counted that is not shown or is there already, and what is counted drawn where it
//! is read. The counts are read back here and nowhere else.

#[path = "common/gpu.rs"]
mod gpu;

use eframe::egui::{Rect, epaint, pos2, vec2};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use supersilvia::compile::wgsl::Sampler;
use supersilvia::graph::NodeId;
use supersilvia::render::scopes::{
    COLUMNS, HISTOGRAM, LEVELS, REACH, Scope, Scopes, VECTOR, place,
};
use supersilvia::render::{Gpu, Picture, Published, Texture, Viewer, shared};
use wgpu::util::DeviceExt as _;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const NODE: NodeId = NodeId(7);

/// A picture `size` large, each texel what `color` says of its place.
fn picture(
    gpu: &Gpu,
    size: (u32, u32),
    tick: u64,
    color: impl Fn(u32, u32) -> [f32; 4],
) -> Picture {
    let (width, height) = size;
    let mut bytes = Vec::new();
    for y in 0..height {
        for x in 0..width {
            bytes.extend(color(x, y).iter().flat_map(|v| v.to_ne_bytes()));
        }
    }
    let texture = gpu.device().create_texture_with_data(
        gpu.queue(),
        &wgpu::TextureDescriptor {
            label: Some("a known picture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::default(),
        &bytes,
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Picture {
        texture: Texture::new(texture, view),
        width,
        height,
        flip: false,
        sampler: Sampler::MirrorLinear,
        drawn_tick: Some(tick),
    }
}

/// The counts after `picture` is counted for `shown`.
fn counted(gpu: &Gpu, scopes: &Scopes, picture: &Picture, shown: &[Scope]) -> Vec<u32> {
    let device = gpu.device();
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    scopes.count(&mut encoder, NODE, picture, shown.iter().copied());
    let counts = scopes.counts();
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("the counts"),
        size: counts.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(counts, 0, &read, 0, counts.size());
    gpu.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |r| r.expect("mapped"));
    gpu::drain(gpu);
    let bytes = read.get_mapped_range(..).expect("mapped");
    let words = bytes.as_chunks::<4>().0.iter();
    words.map(|w| u32::from_ne_bytes(*w)).collect()
}

const ALL: [Scope; 4] = [
    Scope::Waveform,
    Scope::Parade,
    Scope::Vectorscope,
    Scope::Histogram,
];

/// White, yellow, cyan, green, magenta, red, blue and black.
const BARS: [[f32; 3]; 8] = [
    [1.0, 1.0, 1.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 1.0],
    [0.0, 1.0, 0.0],
    [1.0, 0.0, 1.0],
    [1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, 0.0],
];

fn level(value: f32) -> usize {
    (value * 255.0).round() as usize
}

fn channels([r, g, b]: [f32; 3]) -> [f32; 4] {
    [0.2126 * r + 0.7152 * g + 0.0722 * b, r, g, b]
}

#[test]
fn color_bars_are_counted_where_each_of_them_is() {
    let gpu = gpu::gpu();
    let scopes = Scopes::new(&gpu, FORMAT).unwrap();
    // Two texels to a column, and every bar three quarters as light as it can be.
    let (wide, high) = (1024, 96);
    let bar = |x: u32| BARS[(x / (wide / 8)) as usize].map(|v| v * 0.75);
    let bars = picture(&gpu, (wide, high), 1, |x, _| {
        let [r, g, b] = bar(x);
        [r, g, b, 1.0]
    });
    let counts = counted(&gpu, &scopes, &bars, &ALL);

    for channel in 0..4 {
        for column in 0..COLUMNS {
            let from = (channel * COLUMNS + column) * LEVELS;
            let is = channels(bar(column as u32 * 2))[channel];
            for (at, count) in counts[from..from + LEVELS].iter().enumerate() {
                let should = if at == level(is) { 2 * high } else { 0 };
                assert_eq!(
                    *count, should,
                    "channel {channel} column {column} level {at}"
                );
            }
        }
    }

    // One place on the wheel for each color, and one for the white and the black.
    let mut wheel = vec![0; LEVELS * LEVELS];
    for color in BARS {
        let at = place(color.map(|v| v * 0.75)).map(|v| ((v * 0.5 + 0.5) * LEVELS as f32) as usize);
        wheel[at[1] * LEVELS + at[0]] += wide / 8 * high;
    }
    let is: u32 = counts[VECTOR..HISTOGRAM].iter().sum();
    assert_eq!(is, wide * high);
    assert_eq!(wheel.iter().filter(|n| **n > 0).count(), 7);
    for (at, should) in wheel.iter().enumerate().filter(|(_, n)| **n > 0) {
        // One that is on the edge of two places may be in either.
        let near = |i: usize| counts[VECTOR + at + (i / 3) * LEVELS + i % 3 - LEVELS - 1];
        let there: u32 = (0..9).map(near).sum();
        assert_eq!(there, *should, "at {} {}", at % LEVELS, at / LEVELS);
    }

    for channel in 0..3 {
        let mut shares = vec![0; LEVELS];
        for color in BARS {
            shares[level(color[channel] * 0.75)] += wide / 8 * high;
        }
        let from = HISTOGRAM + channel * LEVELS;
        assert_eq!(counts[from..from + LEVELS], shares, "channel {channel}");
    }
}

#[test]
fn a_ramp_is_a_line_from_black_to_white() {
    let gpu = gpu::gpu();
    let scopes = Scopes::new(&gpu, FORMAT).unwrap();
    // Narrower than the most columns there are: each texel has its own.
    let ramp = picture(&gpu, (256, 33), 1, |x, _| {
        let v = x as f32 / 255.0;
        [v, v, v, 1.0]
    });
    let counts = counted(&gpu, &scopes, &ramp, &ALL);
    for channel in 0..4 {
        for column in 0..COLUMNS {
            let from = (channel * COLUMNS + column) * LEVELS;
            for (at, count) in counts[from..from + LEVELS].iter().enumerate() {
                assert_eq!(*count, if at == column { 33 } else { 0 }, "{column} {at}");
            }
        }
    }
    assert_eq!(counts[HISTOGRAM..HISTOGRAM + 3 * LEVELS], [33; 3 * LEVELS]);
    // Every gray is the middle of the wheel.
    let middle = VECTOR + (LEVELS + 1) * LEVELS / 2;
    let there: u32 = (0..4)
        .map(|i| counts[middle - (i % 2) - (i / 2) * LEVELS])
        .sum();
    assert_eq!(there, 256 * 33);
    // The most there is of a level.
    assert_eq!(counts[HISTOGRAM + 3 * LEVELS..], [33; 3]);
}

#[test]
fn a_level_past_what_is_shown_is_counted_at_the_end_it_is_past() {
    let gpu = gpu::gpu();
    let scopes = Scopes::new(&gpu, FORMAT).unwrap();
    // Half of a white over black is gray, and nothing at all is black.
    let odd = [
        [4.0, 4.0, 4.0, 1.0],
        [-1.0, -1.0, -1.0, 1.0],
        [0.5, 0.5, 0.5, 0.5],
        [0.0; 4],
    ];
    let odd = picture(&gpu, (4, 1), 1, |x, _| odd[x as usize]);
    let counts = counted(&gpu, &scopes, &odd, &ALL);
    let shares = &counts[HISTOGRAM..HISTOGRAM + LEVELS];
    let mut should = [0; LEVELS];
    (should[0], should[128], should[255]) = (2, 1, 1);
    assert_eq!(shares, should);
    // No level is measured against the black and the white there are.
    assert_eq!(counts[HISTOGRAM + 3 * LEVELS..], [1; 3]);
}

#[test]
fn only_what_is_shown_is_counted_and_only_once() {
    let gpu = gpu::gpu();
    let scopes = Scopes::new(&gpu, FORMAT).unwrap();
    let gray = |tick, v: f32| picture(&gpu, (64, 64), tick, move |_, _| [v, v, v, 1.0]);
    let sum = |counts: &[u32]| counts.iter().map(|n| u64::from(*n)).sum::<u64>();
    let texels = 64 * 64;

    // What there is no scope for is not counted. A histogram is made of the waveform's columns.
    let counts = counted(&gpu, &scopes, &gray(1, 0.2), &[Scope::Vectorscope]);
    assert_eq!(sum(&counts[..VECTOR]), 0);
    assert_eq!(sum(&counts[VECTOR..HISTOGRAM]), texels);
    assert_eq!(sum(&counts[HISTOGRAM..]), 0);
    for scope in [Scope::Waveform, Scope::Parade] {
        let counts = counted(&gpu, &scopes, &gray(2, 0.2), &[scope]);
        assert_eq!(sum(&counts[..VECTOR]), 4 * texels);
        assert_eq!(sum(&counts[VECTOR..]), 0);
    }
    let counts = counted(&gpu, &scopes, &gray(2, 0.2), &[Scope::Histogram]);
    assert_eq!(sum(&counts[VECTOR..HISTOGRAM]), 0);
    assert_eq!(sum(&counts[HISTOGRAM..HISTOGRAM + 3 * LEVELS]), 3 * texels);

    // A picture of the same tick is the one that is counted, so another in its place is not seen.
    let waves = |v: f32, counts: &[u32]| counts[level(v)];
    let counts = counted(&gpu, &scopes, &gray(3, 0.2), &ALL);
    assert_eq!(waves(0.2, &counts), 64);
    for shown in [&ALL[..], &[Scope::Histogram], &ALL] {
        let counts = counted(&gpu, &scopes, &gray(3, 0.8), shown);
        assert_eq!((waves(0.2, &counts), waves(0.8, &counts)), (64, 0));
    }
    let counts = counted(&gpu, &scopes, &gray(4, 0.8), &ALL);
    assert_eq!((waves(0.2, &counts), waves(0.8, &counts)), (0, 64));
}

/// `scopes` of `picture` as egui's own renderer paints them on black, each in its square of a target
/// this many pixels wide and half as high: RGB of a pixel, rows from the top.
fn drawn(
    gpu: &Gpu,
    picture: Picture,
    side: u32,
    scopes: [Scope; 2],
) -> impl Fn(u32, u32) -> [u8; 3] + use<> {
    let viewer = Arc::new(Viewer::new(gpu, FORMAT).unwrap());
    let published = Arc::new(Published {
        outputs: [(NODE, picture)].into(),
        ..Published::default()
    });
    let half = side as f32 * 0.5;
    let whole = Rect::from_min_size(pos2(0.0, 0.0), vec2(side as f32, half));
    let (left, right) = whole.split_left_right_at_x(half);
    let (made, wait) = mpsc::channel();
    let ask = || {
        let places = scopes.into_iter().zip([left, right]).collect();
        let made = made.clone();
        let made = move || made.send(()).unwrap();
        viewer.scopes_callback(&published, whole, NODE, places, made)
    };
    // They are made on a thread, and the frame that asks for them goes on without.
    assert!(ask().is_none());
    wait.recv_timeout(Duration::from_secs(60)).expect("made");
    let callback = ask().expect("there now");

    let device = gpu.device();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("a window"),
        size: wgpu::Extent3d {
            width: side,
            height: side / 2,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut renderer =
        egui_wgpu::Renderer::new(device, FORMAT, egui_wgpu::RendererOptions::default());
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [side, side / 2],
        pixels_per_point: 1.0,
    };
    let shapes = [epaint::ClippedPrimitive {
        clip_rect: whole,
        primitive: epaint::Primitive::Callback(callback),
    }];
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let first = renderer.update_buffers(device, gpu.queue(), &mut encoder, &shapes, &screen);
    let black = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
    let mut pass = shared::begin(&mut encoder, &view, black, "a window").forget_lifetime();
    renderer.render(&mut pass, &shapes, &screen);
    drop(pass);
    gpu.submit(first.into_iter().chain([encoder.finish()]));
    gpu::drain(gpu);
    let bytes = gpu::bytes_of(gpu, &target);
    move |x, y| {
        let at = ((y * side + x) * 4) as usize;
        [bytes[at], bytes[at + 1], bytes[at + 2]]
    }
}

#[test]
fn a_ramp_is_drawn_as_a_line_and_all_of_a_histogram() {
    let gpu = gpu::gpu();
    let ramp = picture(&gpu, (256, 40), 1, |x, _| {
        let v = x as f32 / 255.0;
        [v, v, v, 1.0]
    });
    let pixel = drawn(&gpu, ramp, 512, [Scope::Waveform, Scope::Histogram]);
    for x in 0..256 {
        for y in 0..256 {
            let [r, _, b] = pixel(x, y);
            // Black is at the foot.
            if x + y == 255 {
                assert!(r > 180 && b > 180, "{x} {y} is {r} {b}");
            } else {
                assert_eq!((r, b), (0, 0), "{x} {y}");
            }
            // As much of every level, so each is as high as there is room.
            let shares = pixel(256 + x, y);
            assert!(shares.iter().all(|c| *c > 60), "{x} {y} is {shares:?}");
        }
    }
}

#[test]
fn two_bars_are_steps_in_the_parade_and_two_places_on_the_wheel() {
    let gpu = gpu::gpu();
    // A red beside a gray.
    let bars = picture(&gpu, (512, 40), 1, |x, _| {
        let color = [[0.75, 0.0, 0.0, 1.0], [0.5, 0.5, 0.5, 1.0]];
        color[usize::from(x >= 256)]
    });
    let pixel = drawn(&gpu, bars, 1024, [Scope::Parade, Scope::Vectorscope]);
    // Where in a third of the parade a column is lit, from the foot.
    let lit = |third: u32, part: f32| {
        let x = ((third as f32 + part) * 512.0 / 3.0) as u32;
        let ink = |y: u32| pixel(x, 511 - y).iter().any(|c| *c > 60);
        (0..512).filter(|y| ink(*y)).collect::<Vec<_>>()
    };
    let at = |v: f32| vec![level(v) as u32 * 2, level(v) as u32 * 2 + 1];
    for third in 0..3 {
        let left = if third == 0 { 0.75 } else { 0.0 };
        assert_eq!(lit(third, 0.3), at(left), "third {third}");
        assert_eq!(lit(third, 0.7), at(0.5), "third {third}");
    }

    let seen = |color: [f32; 3], way: f32| {
        let [x, y] = place(color).map(|v| (v * way * 0.5 + 0.5) * 512.0);
        pixel(512 + x as u32, 511 - y as u32)
    };
    let [r, g, b] = seen([0.75, 0.0, 0.0], 1.0);
    assert!(r > 180 && r > 2 * g && r > 2 * b, "{r} {g} {b}");
    let gray = seen([0.5; 3], 1.0);
    assert!(gray.iter().all(|c| *c > 90), "{gray:?}");
    for way in [-1.0, 0.5] {
        assert_eq!(seen([0.75, 0.0, 0.0], way), [0; 3]);
    }
}

#[test]
fn the_strongest_colors_are_inside_the_wheel() {
    for color in BARS {
        let [x, y] = place(color);
        assert!(x.hypot(y) <= 1.0, "{color:?} at {x} {y}");
    }
    // Magenta and green are the farthest out.
    let [x, y] = place([1.0, 0.0, 1.0]);
    assert!((x.hypot(y) * REACH - 0.5957).abs() < 1e-3);
}
