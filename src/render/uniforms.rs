// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every draw's uniform values and list items, in two buffers a tick.
//!
//! Each Output's and each probe's block is packed by its program's `wgsl::UniformLayout` —
//! `u_resolution` and `u_time` first, then the uniforms by name, at WGSL's own offsets — one
//! after another at the device's dynamic-offset alignment. A list's member there is its header
//! alone; the items of every list the draw reads go one after another in a second buffer, bound
//! as storage, since a uniform binding is 64 KB on Direct3D 12 and a list alone can be 16. The
//! whole tick goes up in one `queue.write_buffer` each before the tick's first submission. Each
//! draw binds the buffers at its own offsets. They are reused tick after tick and grow, never
//! shrink: a write lands in queue order behind every submission already made, so a tick still on
//! the GPU reads its own values. Never a buffer per draw (`proposals/wgpu.md`, costs to watch).

use super::UniformValue;
use super::gpu::Gpu;
use super::output::Block;
use crate::compile::wgsl::UniformLayout;
use std::sync::Arc;

/// One block's bytes: `layout.size` of them, the standard two and every value `layout` has a
/// member for. A value it has no member for — a texture, or a name the program before did not
/// know — is not written, and a member no value names stays zero.
///
/// A list's items are added to `items`, whole `vec4f`s of them, and its header counts where they
/// start from the length `items` came in at.
pub fn pack(
    layout: &UniformLayout,
    (width, height): (u32, u32),
    time: f32,
    values: &[(Arc<str>, UniformValue)],
    items: &mut Vec<u8>,
) -> Vec<u8> {
    let first = items.len();
    let mut block = vec![0u8; layout.size as usize];
    let mut put = |offset: u32, bytes: &[u8]| {
        let at = offset as usize;
        block[at..at + bytes.len()].copy_from_slice(bytes);
    };
    for field in &layout.fields {
        match &*field.name {
            "u_resolution" => {
                put(field.offset, &(width as f32).to_ne_bytes());
                put(field.offset + 4, &(height as f32).to_ne_bytes());
            }
            "u_time" => put(field.offset, &time.to_ne_bytes()),
            name => match values.iter().find(|(n, _)| &**n == name).map(|(_, v)| v) {
                Some(UniformValue::Float(v)) => put(field.offset, &v.to_ne_bytes()),
                Some(UniformValue::Int(v)) => put(field.offset, &v.to_ne_bytes()),
                Some(UniformValue::Vec2(v)) => {
                    for (k, c) in v.iter().enumerate() {
                        put(field.offset + 4 * k as u32, &c.to_ne_bytes());
                    }
                }
                Some(UniformValue::Vec4(v)) => {
                    for (k, c) in v.iter().enumerate() {
                        put(field.offset + 4 * k as u32, &c.to_ne_bytes());
                    }
                }
                Some(UniformValue::List(list)) => {
                    let most = list.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
                    let start = (items.len() - first) / 16;
                    header(&mut put, field.offset, list.len(), most, start);
                    items.extend(list.iter().flat_map(|v| v.to_ne_bytes()));
                    let whole = first + (items.len() - first).next_multiple_of(16);
                    items.resize(whole, 0);
                }
                Some(UniformValue::ColorList(list)) => {
                    let start = (items.len() - first) / 16;
                    header(&mut put, field.offset, list.len(), 0.0, start);
                    items.extend(list.iter().flatten().flat_map(|v| v.to_ne_bytes()));
                }
                Some(UniformValue::NodeTexture(_) | UniformValue::Tag(_)) | None => {}
            },
        }
    }
    block
}

/// A list's header at `offset`: its length, the largest of its magnitudes, and the element its
/// items start at.
fn header(put: &mut impl FnMut(u32, &[u8]), offset: u32, len: usize, most: f32, start: usize) {
    for (k, v) in [len as f32, most, start as f32].into_iter().enumerate() {
        put(offset + 4 * k as u32, &v.to_ne_bytes());
    }
}

/// Where one draw's values lie in the tick's buffers.
#[derive(Debug, Clone, Copy)]
pub struct Placed {
    block: u32,
    /// Its lists' items: the first byte and how many, never none.
    items: (u64, u64),
}

/// A buffer rewritten each tick, grown where the tick does not fit.
pub(super) struct Growing {
    label: &'static str,
    usage: wgpu::BufferUsages,
    pub bytes: Vec<u8>,
    pub buffer: Option<wgpu::Buffer>,
    /// The device's alignment for an offset in it.
    align: u32,
}

impl Growing {
    pub fn new(label: &'static str, usage: wgpu::BufferUsages, align: u32) -> Self {
        Self {
            label,
            usage,
            bytes: Vec::new(),
            buffer: None,
            align,
        }
    }

    /// Pad to the next offset a binding may start at, and give it.
    pub fn aligned(&mut self) -> usize {
        let offset = self.bytes.len().next_multiple_of(self.align as usize);
        self.bytes.resize(offset, 0);
        offset
    }

    pub fn upload(&mut self, gpu: &Gpu) {
        if self.bytes.is_empty() {
            return;
        }
        let needed = self.bytes.len() as u64;
        if self.buffer.as_ref().is_none_or(|b| b.size() < needed) {
            self.buffer = Some(gpu.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size: needed.next_power_of_two().max(u64::from(self.align)),
                usage: self.usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.buffer {
            gpu.queue().write_buffer(buffer, 0, &self.bytes);
        }
    }
}

/// The tick's blocks and list items, and the buffers they go up in.
pub struct Arena {
    blocks: Growing,
    items: Growing,
}

impl Arena {
    pub fn new(gpu: &Gpu) -> Self {
        let limits = gpu.device().limits();
        Self {
            blocks: Growing::new(
                "uniforms",
                wgpu::BufferUsages::UNIFORM,
                limits.min_uniform_buffer_offset_alignment,
            ),
            items: Growing::new(
                "list items",
                wgpu::BufferUsages::STORAGE,
                limits.min_storage_buffer_offset_alignment,
            ),
        }
    }

    /// Start a tick's blocks.
    pub fn clear(&mut self) {
        self.blocks.bytes.clear();
        self.items.bytes.clear();
    }

    /// Add one draw's block and its lists' items, and say where they will be.
    pub fn push(
        &mut self,
        layout: &UniformLayout,
        size: (u32, u32),
        time: f32,
        values: &[(Arc<str>, UniformValue)],
    ) -> Placed {
        let offset = self.blocks.aligned();
        let first = self.items.aligned();
        let block = pack(layout, size, time, values, &mut self.items.bytes);
        self.blocks.bytes.extend(block);
        // A binding is never empty, and every list may be.
        if self.items.bytes.len() == first {
            self.items.bytes.resize(first + 16, 0);
        }
        Placed {
            block: offset as u32,
            items: (first as u64, (self.items.bytes.len() - first) as u64),
        }
    }

    /// Put the tick's values in the buffers, growing each first where they do not fit. Queued
    /// ahead of the next submission.
    pub fn upload(&mut self, gpu: &Gpu) {
        self.blocks.upload(gpu);
        self.items.upload(gpu);
    }

    /// What the draw `placed` names binds. `None` before the first upload.
    pub fn block(&self, placed: Placed) -> Option<Block<'_>> {
        Some(Block {
            buffer: self.blocks.buffer.as_ref()?,
            offset: placed.block,
            items: wgpu::BufferBinding {
                buffer: self.items.buffer.as_ref()?,
                offset: placed.items.0,
                size: wgpu::BufferSize::new(placed.items.1),
            },
        })
    }
}
