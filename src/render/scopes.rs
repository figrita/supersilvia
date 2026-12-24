// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the levels of a picture are: a waveform, a parade of its three colors, a vectorscope and a
//! histogram.
//!
//! **Every texel is counted on the GPU and the counts stay there.** Compute passes go over the
//! picture at the size it is worked out at, and a draw reads what they counted as it paints. It is
//! all in the editor's own submission, so nothing is waited for and nothing is read back.
//!
//! **Only what is shown is counted**, and a picture that is painted again as it was is not counted
//! again. The pipelines are made the first time a scope is shown, on a thread of their own
//! ([`Viewer::scopes_callback`]). While none is shown there is no work and, before the first, no
//! memory.
//!
//! **A group of the compute shader has a column of the waveform to itself** and counts it in its own
//! memory. Many texels are of one level, and adding each to one number in a buffer makes them wait
//! for each other: that is ten times as slow. The histogram is the columns added up. The
//! vectorscope has too many places for a group's memory, so neighbors of one color are added to
//! theirs together.
//!
//! The counts are one buffer: of luma, red, green and blue, 512 columns of 256 levels each; 256 by
//! 256 places on the wheel, the blue difference across and the red one up; 256 levels each of red,
//! green and blue; and the most there is of any level of those three.

use super::gpu::Gpu;
use super::viewer::{Viewer, Viewport, viewport_of};
use super::{Picture, Published};
use crate::graph::NodeId;
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use wgpu::util::DeviceExt as _;

/// One way to see the levels of a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// How light each column is, black at the foot.
    Waveform,
    /// The same of red, green and blue, side by side.
    Parade,
    /// Which colors there are and how strong, gray in the middle.
    Vectorscope,
    /// How much there is of each level, black at the left.
    Histogram,
}

impl Scope {
    /// What has to be counted for it, in `scopes.wgsl`'s bits.
    fn counts(self) -> u32 {
        match self {
            Self::Waveform | Self::Parade => 1,
            Self::Vectorscope => 2,
            Self::Histogram => 5,
        }
    }
}

/// The bit of [`Scope::counts`] that is the histogram's own.
const SHARES: u32 = 4;

/// What counts and what draws.
pub const SCOPES: &str = include_str!("scopes.wgsl");

/// The most columns a waveform has.
pub const COLUMNS: usize = 512;
/// The levels of a channel, and the places along a side of the vectorscope.
pub const LEVELS: usize = 256;
/// How far from gray the edge of the vectorscope is.
pub const REACH: f32 = 0.6;

/// Where a color is on the vectorscope, from -1 to 1: its blue difference and its red one, as
/// Rec. 709 has them.
pub fn place([r, g, b]: [f32; 3]) -> [f32; 2] {
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [(b - y) / 1.8556 / REACH, (r - y) / 1.5748 / REACH]
}

/// Where the vectorscope's counts begin, and the histogram's, and how many there are of all.
pub const VECTOR: usize = 4 * COLUMNS * LEVELS;
pub const HISTOGRAM: usize = VECTOR + LEVELS * LEVELS;
const COUNTS: usize = HISTOGRAM + 3 * LEVELS + 3;

/// What the counts are of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Counted {
    node: NodeId,
    tick: u64,
    size: (u32, u32),
    what: u32,
}

pub struct Scopes {
    gpu: Gpu,
    count: wgpu::ComputePipeline,
    share: wgpu::ComputePipeline,
    draw: wgpu::RenderPipeline,
    counts: wgpu::Buffer,
    counted: Mutex<Option<Counted>>,
}

impl Scopes {
    /// On `gpu`, drawn into targets of `format`. It compiles, so **call this on a worker.**
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Result<Self, String> {
        let device = gpu.device();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scopes"),
            source: wgpu::ShaderSource::Wgsl(SCOPES.into()),
        });
        let compute = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("scopes"),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        };
        // Added to what is there.
        let added = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let draw = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scopes"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: added,
                        alpha: added,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let made = Self {
            count: compute("count"),
            share: compute("share"),
            draw,
            counts: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("scopes"),
                size: COUNTS as u64 * 4,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            counted: Mutex::new(None),
            gpu: gpu.clone(),
        };
        match crate::render::adapter::block_on(scope.pop()) {
            Some(error) => Err(error.to_string()),
            None => Ok(made),
        }
    }

    /// The counts, as the last [`Self::count`] leaves them: a test's to read back.
    pub fn counts(&self) -> &wgpu::Buffer {
        &self.counts
    }

    /// Count what `scopes` need of `node`'s picture, unless that is what is there.
    pub fn count(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        node: NodeId,
        picture: &Picture,
        scopes: impl IntoIterator<Item = Scope>,
    ) {
        let what = scopes.into_iter().fold(0, |all, s| all | s.counts());
        let size = (picture.width, picture.height);
        let wanted = picture.drawn_tick.map(|tick| Counted {
            node,
            tick,
            size,
            what,
        });
        let mut counted = self.counted.lock().unwrap_or_else(PoisonError::into_inner);
        let there = |is: Counted| wanted == Some(Counted { what, ..is }) && is.what & what == what;
        if counted.is_some_and(there) {
            return;
        }
        *counted = wanted;
        encoder.clear_buffer(&self.counts, 0, None);
        let asked = [size.0, size.1, columns(size.0), what];
        let asked = self.uniform(&asked.map(u32::to_le_bytes));
        let bind = |pipeline: &wgpu::ComputePipeline, entries: &[wgpu::BindGroupEntry<'_>]| {
            let layout = pipeline.get_bind_group_layout(0);
            self.gpu
                .device()
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("scopes"),
                    layout: &layout,
                    entries,
                })
        };
        let part = |binding, first: usize, end: usize| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &self.counts,
                offset: first as u64 * 4,
                size: wgpu::BufferSize::new((end - first) as u64 * 4),
            }),
        };
        let texels = wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(picture.texture.view()),
        };
        let asked = wgpu::BindGroupEntry {
            binding: 1,
            resource: asked.as_entire_binding(),
        };
        let waves = part(2, 0, VECTOR);
        let wheel = part(3, VECTOR, HISTOGRAM);
        let shares = part(4, HISTOGRAM, COUNTS);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("scopes"),
            timestamp_writes: None,
        });
        let all = [texels, asked.clone(), waves.clone(), wheel];
        pass.set_pipeline(&self.count);
        pass.set_bind_group(0, &bind(&self.count, &all), &[]);
        pass.dispatch_workgroups(columns(size.0), 1, 1);
        if what & SHARES != 0 {
            pass.set_pipeline(&self.share);
            pass.set_bind_group(0, &bind(&self.share, &[asked, waves, shares]), &[]);
            pass.dispatch_workgroups(3, 1, 1);
        }
    }

    /// A block of these numbers.
    fn uniform(&self, words: &[[u8; 4]]) -> wgpu::Buffer {
        let device = self.gpu.device();
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scopes"),
            contents: words.as_flattened(),
            usage: wgpu::BufferUsages::UNIFORM,
        })
    }

    /// What draws `scope` of a picture `size` large at `at` of a target.
    fn ready(
        &self,
        scope: Scope,
        size: (u32, u32),
        at: Viewport,
        target: (u32, u32),
    ) -> wgpu::BindGroup {
        let numbers = [
            at.left as f32,
            at.top as f32,
            at.width as f32,
            at.height as f32,
            target.0 as f32,
            target.1 as f32,
            (f64::from(size.0) * f64::from(size.1)) as f32,
            columns(size.0) as f32,
        ];
        // A block's size is a whole number of sixteens.
        let mut block = [[0; 4]; 12];
        for (word, number) in block.iter_mut().zip(numbers) {
            *word = number.to_le_bytes();
        }
        block[numbers.len()] = (scope as u32).to_le_bytes();
        let block = self.uniform(&block);
        let layout = self.draw.get_bind_group_layout(0);
        let device = self.gpu.device();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scopes"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.counts.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: block.as_entire_binding(),
                },
            ],
        })
    }
}

fn columns(width: u32) -> u32 {
    width.clamp(1, COLUMNS as u32)
}

/// The scopes of a viewer, once one has been asked for and they have been made.
#[derive(Default)]
pub(super) struct Made {
    asked: AtomicBool,
    scopes: OnceLock<Option<Arc<Scopes>>>,
}

impl Viewer {
    /// A paint callback that draws scopes of one Output's picture, each into its rect, all of them
    /// inside `rect`. `None` until they have been made, which the first call asks for; `made` is
    /// called on the thread they are made on when they are there.
    pub fn scopes_callback(
        self: &Arc<Self>,
        published: &Arc<Published>,
        rect: egui::Rect,
        node: NodeId,
        places: Vec<(Scope, egui::Rect)>,
        made: impl FnOnce() + Send + 'static,
    ) -> Option<egui::PaintCallback> {
        if !self.scopes.asked.swap(true, Ordering::Relaxed) {
            let viewer = Arc::clone(self);
            let make = move || {
                let scopes = Scopes::new(viewer.gpu(), viewer.format());
                let scopes = scopes.map_err(|e| log::error!("no scopes: {e}"));
                viewer.scopes.scopes.set(scopes.ok().map(Arc::new)).ok();
                made();
            };
            let worker = std::thread::Builder::new().name("scopes".to_owned());
            if let Err(e) = worker.spawn(make) {
                log::error!("no scopes: {e}");
            }
        }
        let scopes = Arc::clone(self.scopes.scopes.get()?.as_ref()?);
        let callback = Callback {
            scopes,
            published: Arc::clone(published),
            node,
            places,
            prepared: Mutex::new(Vec::new()),
        };
        Some(egui_wgpu::Callback::new_paint_callback(rect, callback))
    }
}

/// Holds its `Published` until the submit that carries its reads, as every viewer does.
struct Callback {
    scopes: Arc<Scopes>,
    published: Arc<Published>,
    node: NodeId,
    places: Vec<(Scope, egui::Rect)>,
    prepared: Mutex<Vec<wgpu::BindGroup>>,
}

impl egui_wgpu::CallbackTrait for Callback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        _resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let mut prepared = Vec::new();
        if let Some(picture) = self.published.picture(self.node, None) {
            let shown = self.places.iter().map(|(scope, _)| *scope);
            self.scopes.count(encoder, self.node, &picture, shown);
            let size = (picture.width, picture.height);
            let [wide, tall] = screen.size_in_pixels;
            for (scope, rect) in &self.places {
                let at = viewport_of(*rect, screen.pixels_per_point);
                if at.width > 0 && at.height > 0 {
                    prepared.push(self.scopes.ready(*scope, size, at, (wide, tall)));
                }
            }
        }
        *self.prepared.lock().unwrap_or_else(PoisonError::into_inner) = prepared;
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &egui_wgpu::CallbackResources,
    ) {
        let [wide, tall] = info.screen_size_px;
        // The rects are placed against the whole target, as a viewer's are.
        pass.set_viewport(0.0, 0.0, wide as f32, tall as f32, 0.0, 1.0);
        pass.set_pipeline(&self.scopes.draw);
        let prepared = self.prepared.lock().unwrap_or_else(PoisonError::into_inner);
        for group in prepared.iter() {
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..4, 0..1);
        }
    }
}
