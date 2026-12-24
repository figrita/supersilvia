// SPDX-License-Identifier: AGPL-3.0-or-later

//! A color read off a published picture: a few texels about a point, averaged.
//!
//! The read is a copy into a staging buffer and a map ([`Read`]), submitted on its own and
//! looked at on later frames, so the frame that asks waits for nothing. The average is taken
//! over premultiplied texels, where a clear one weighs nothing, and is handed over straight, as
//! a control holds a color.

use super::readback::{Landed, Read, half};
use super::{Picture, Viewer};

/// How many texels a color is averaged over, across and down.
const TEXELS: u32 = 5;

/// A color on its way from the GPU.
pub struct Reading {
    read: Read,
    /// How the bytes are told, and how many of them are a texel.
    texel: (Texel, u32),
    /// The bytes of a row, without what pads it.
    row: u32,
}

/// What a read has come to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Color {
    Pending,
    /// Straight, each channel within `0..=1`.
    Read([f32; 3]),
    /// The picture is clear there, or the read failed.
    Nothing,
}

/// One texel's bytes as a color.
type Texel = fn(&[u8]) -> [f32; 4];

/// How a format's texels are told, and how many bytes one is. `None` for a format no picture on
/// screen has.
fn texel(format: wgpu::TextureFormat) -> Option<(Texel, u32)> {
    match format {
        wgpu::TextureFormat::Rgba16Float => Some((
            |b| [0, 2, 4, 6].map(|i| half(u16::from_ne_bytes([b[i], b[i + 1]]))),
            8,
        )),
        wgpu::TextureFormat::Rgba8Unorm => Some((|b| [0, 1, 2, 3].map(|i| byte(b[i])), 4)),
        wgpu::TextureFormat::Bgra8Unorm => Some((|b| [2, 1, 0, 3].map(|i| byte(b[i])), 4)),
        _ => None,
    }
}

fn byte(value: u8) -> f32 {
    f32::from(value) / 255.0
}

impl Reading {
    /// The color, once it is here. Never waits.
    pub fn color(&mut self, viewer: &Viewer) -> Color {
        viewer.gpu().poll();
        let (texel, bytes) = self.texel;
        let (row, stride) = (self.row, padded(self.row));
        let landed = self.read.take(|mapped| {
            let rows = mapped.chunks(stride as usize).map(|r| &r[..row as usize]);
            let mut sum = [0.0; 4];
            for texels in rows.flat_map(|r| r.chunks_exact(bytes as usize)) {
                for (sum, value) in sum.iter_mut().zip(texel(texels)) {
                    *sum += value;
                }
            }
            sum
        });
        match landed {
            Landed::Pending => Color::Pending,
            // `max` first, which answers a texel that is not a number with 0.
            Landed::Bytes([r, g, b, a]) if a > 0.0 => {
                Color::Read([r, g, b].map(|v| (v / a).max(0.0).clamp(0.0, 1.0)))
            }
            Landed::Bytes(_) | Landed::Lost => Color::Nothing,
        }
    }
}

/// A row of a copy, as wide as one is laid.
fn padded(row: u32) -> u32 {
    row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

impl Viewer {
    /// Ask for the color of `picture` at `at`, a share of its width and height from its top
    /// left. `None` where its texture cannot be read.
    pub fn read_color(&self, picture: &Picture, at: [f32; 2]) -> Option<Reading> {
        let texture = picture.texture.texture();
        let texel = texel(texture.format())?;
        if !texture.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            return None;
        }
        // A picture an Output drew has its bottom row first.
        let down = if picture.flip { at[1] } else { 1.0 - at[1] };
        let span = |share: f32, size: u32| {
            let middle = ((share * size as f32) as u32).min(size - 1);
            let first = middle.saturating_sub(TEXELS / 2);
            (first, (middle + TEXELS / 2 + 1).min(size) - first)
        };
        let (x, width) = span(at[0], texture.width());
        let (y, height) = span(down, texture.height());
        let (row, gpu) = (width * texel.1, self.gpu());
        let mut read = Read::new(gpu, u64::from(padded(row) * height), "eyedropper");
        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("eyedropper"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x, y, z: 0 },
                ..texture.as_image_copy()
            },
            wgpu::TexelCopyBufferInfo {
                buffer: read.buffer(),
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded(row)),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        read.copied();
        read.map(&gpu.submit([encoder.finish()]));
        Some(Reading { read, texel, row })
    }
}
