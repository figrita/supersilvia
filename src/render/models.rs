// SPDX-License-Identifier: AGPL-3.0-or-later

//! A model's triangles drawn into a source's texture: the one pass here with a depth buffer.
//!
//! The picture is premultiplied and clear where the model is not, its edges by how much of a
//! pixel they cover, so what reads it lays it over whatever ground it likes. A triangle is
//! drawn from both sides and lit as if it faced the eye: a file winds some of its triangles
//! the wrong way round, and an open model shows its back.

use super::gpu::Gpu;
use super::queue::Recording;
use crate::mesh::corners::{CORNER, Corners};
use crate::nodes::cpu::{ModelShading, ModelView};
use std::sync::{Arc, Weak};

pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Samples a pixel, for its edges.
const SAMPLES: u32 = 4;

/// The nearest and farthest a model is drawn, along the way the camera looks: what the widest
/// lens is not clipped by, and past the farthest it stands.
const NEAR: f32 = 0.02;
const FAR: f32 = 200.0;

/// The light is Render 3D's Lit, less the shadow and the occlusion, which want a distance.
const MODEL: &str = "
struct View {
    eye: vec3f, spin: f32,
    ahead: vec3f, lens: f32,
    right: vec3f, aspect: f32,
    up: vec3f, orthographic: f32,
    light: vec3f, shading: f32,
    color: vec3f, near: f32,
    far: f32,
}
@group(0) @binding(0) var<uniform> view: View;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
}

fn spun(p: vec3f) -> vec3f {
    let c = cos(view.spin);
    let s = sin(view.spin);
    return vec3f(c * p.x + s * p.z, p.y, c * p.z - s * p.x);
}

@vertex
fn vs_main(@location(0) at: vec3f, @location(1) facing: vec4f) -> Varying {
    var out: Varying;
    out.world = spun(at);
    out.normal = spun(facing.xyz);
    let to = out.world - view.eye;
    let ahead = dot(to, view.ahead);
    let across = vec2f(dot(to, view.right) / view.aspect, dot(to, view.up)) * view.lens;
    if (view.orthographic > 0.5) {
        // It sees what is behind the eye too.
        out.position = vec4f(across, 0.5 + 0.5 * ahead / view.far, 1.0);
    } else {
        let deep = view.far * (ahead - view.near) / (view.far - view.near);
        out.position = vec4f(across, deep, ahead);
    }
    return out;
}

@fragment
fn fs_main(in: Varying) -> @location(0) vec4f {
    let flat_side = cross(dpdx(in.world), dpdy(in.world));
    let away = select(normalize(in.world - view.eye), view.ahead, view.orthographic > 0.5);
    var n = select(in.normal, flat_side, view.shading == 1.0);
    n = n / max(length(n), 1.0e-12);
    if (dot(n, away) > 0.0) { n = -n; }
    if (view.shading == 2.0) { return vec4f(view.color, 1.0); }
    if (view.shading == 3.0) { return vec4f(n * 0.5 + 0.5, 1.0); }
    let dif = max(dot(n, view.light), 0.0);
    let amb = 0.5 + 0.5 * n.y;
    let spe = pow(max(dot(n, normalize(view.light - away)), 0.0), 40.0) * dif * 0.35;
    let lin = pow(view.color, vec3f(2.2));
    return vec4f(pow(lin * (dif * 1.25 + amb * 0.30) + spe, vec3f(1.0 / 2.2)), 1.0);
}
";

const BLOCK: u64 = 112;

/// The pipeline every model is drawn by.
pub struct Models {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

/// One source's model on the GPU, and what its pass draws into before it is resolved.
pub struct Held {
    corners: Weak<Corners>,
    vertices: wgpu::Buffer,
    count: u32,
    block: wgpu::Buffer,
    group: wgpu::BindGroup,
    size: (u32, u32),
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}

impl Models {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("model"),
            source: wgpu::ShaderSource::Wgsl(MODEL.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("model"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(BLOCK),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("model"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("model"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: CORNER as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm8x4],
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: SAMPLES,
                ..wgpu::MultisampleState::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(FORMAT.into())],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline, layout }
    }

    /// Record the pass drawing `view` into `target`, a picture of `size`, its triangles written
    /// to the GPU where `held` is another model's or none.
    pub fn draw(
        &self,
        gpu: &Gpu,
        recording: &mut Recording,
        held: &mut Option<Held>,
        view: &ModelView,
        target: &wgpu::TextureView,
        size: (u32, u32),
    ) {
        let fits = held.as_ref().is_some_and(|h| {
            h.size == size && std::ptr::eq(h.corners.as_ptr(), Arc::as_ptr(&view.corners))
        });
        if !fits {
            *held = Some(self.hold(gpu, held.as_ref(), &view.corners, size));
        }
        let held = held.as_ref().expect("made above");
        gpu.queue().write_buffer(&held.block, 0, &block(view, size));
        let mut pass = recording
            .encoder()
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("model"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &held.color,
                    depth_slice: None,
                    resolve_target: Some(target),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &held.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &held.group, &[]);
        pass.set_vertex_buffer(0, held.vertices.slice(..));
        pass.draw(0..held.count, 0..1);
    }

    fn hold(
        &self,
        gpu: &Gpu,
        old: Option<&Held>,
        corners: &Arc<Corners>,
        size: (u32, u32),
    ) -> Held {
        let device = gpu.device();
        let same = |h: &Held| std::ptr::eq(h.corners.as_ptr(), Arc::as_ptr(corners));
        let vertices = match old {
            Some(held) if same(held) => held.vertices.clone(),
            _ => {
                let vertices = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("model"),
                    size: corners.bytes.len() as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                gpu.queue().write_buffer(&vertices, 0, &corners.bytes);
                vertices
            }
        };
        let block = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("model view"),
            size: BLOCK,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("model"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: block.as_entire_binding(),
            }],
        });
        let attachment = |format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("model"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: SAMPLES,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        Held {
            corners: Arc::downgrade(corners),
            vertices,
            count: corners.count,
            block,
            group,
            size,
            color: attachment(FORMAT),
            depth: attachment(DEPTH),
        }
    }
}

/// `view`'s numbers as [`MODEL`]'s `View` lays them out.
fn block(view: &ModelView, size: (u32, u32)) -> [u8; BLOCK as usize] {
    let shading = match view.shading {
        ModelShading::Smooth => 0.0,
        ModelShading::Faceted => 1.0,
        ModelShading::Flat => 2.0,
        ModelShading::Normals => 3.0,
    };
    let rows = [
        (view.eye, view.spin),
        (view.ahead, view.lens),
        (view.right, size.0 as f32 / size.1 as f32),
        (view.up, f32::from(u8::from(view.orthographic))),
        (view.light, shading),
        (view.color, NEAR),
        ([FAR, 0.0, 0.0], 0.0),
    ];
    let mut out = [0; BLOCK as usize];
    let numbers = rows.iter().flat_map(|([x, y, z], w)| [x, y, z, w]);
    for (into, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(numbers) {
        into.copy_from_slice(&v.to_le_bytes());
    }
    out
}
