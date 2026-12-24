// SPDX-License-Identifier: AGPL-3.0-or-later

//! What fills the frame behind a picture that does not ([`Fit::Blurred`](crate::timeline::Fit)):
//! the same picture, blurred and darker.
//!
//! **It is a small picture**: as much of the clip's as fills the frame, averaged down to
//! [`LONGEST`] texels along the longer side, blurred there across and up, and drawn back without a
//! texel showing. That size is not the frame's, so a preview and an export of any size have the
//! same one, and it costs a few thousand pixels. Where it goes on the frame is
//! [`Shot::behind`](crate::timeline::Shot::behind).

use super::super::gpu::Gpu;
use super::super::shared::{self, Shared};
use super::{BENEATH, Frame, Pipelines, picture, taps};
use crate::timeline::Shot;

/// The longer side of one, in texels. `BLUR` in `composite.wgsl` is a share of it.
const LONGEST: f64 = 128.0;

/// The fragment entry points that blur a small picture, one way and then the other.
pub const BLUR_ENTRIES: [&str; 2] = ["fs_blur_across", "fs_blur_up"];

/// One layer's, planned and not drawn.
#[derive(Clone, Copy)]
pub struct Behind {
    pub size: (u32, u32),
    /// Where the numbers its picture is drawn small by are in the tick's buffer.
    pub block: u32,
    /// Its place among the tick's.
    pub at: usize,
}

/// How large a small picture is, and the numbers it is drawn by.
#[derive(Clone, Copy)]
pub struct Small {
    pub size: (u32, u32),
    pub numbers: [u8; BENEATH],
}

/// The picture of one, and what it is made by way of.
struct Backdrop {
    size: (u32, u32),
    views: [wgpu::TextureView; 2],
}

/// Every one of a tick's, in the order they are planned, so those of a frame like the last are
/// drawn into the last one's.
#[derive(Default)]
pub struct Backdrops {
    made: Vec<Backdrop>,
    planned: usize,
}

impl Backdrops {
    /// Start a tick: let go of those the last one had no use for.
    pub fn begin(&mut self) {
        self.made.truncate(std::mem::take(&mut self.planned));
    }

    pub fn clear(&mut self) {
        self.made.clear();
    }

    /// Plan one of this size, by the numbers at `block`.
    pub fn plan(&mut self, size: (u32, u32), block: u32) -> Behind {
        self.planned += 1;
        Behind {
            size,
            block,
            at: self.planned - 1,
        }
    }

    /// Draw one from the clip's `picture`, and give it.
    pub(super) fn draw(
        &mut self,
        (gpu, shared): (&Gpu, &Shared),
        encoder: &mut wgpu::CommandEncoder,
        (pipelines, blocks): (&Pipelines, &wgpu::Buffer),
        behind: Behind,
        picture: &wgpu::TextureView,
    ) -> wgpu::TextureView {
        while self.made.len() <= behind.at {
            self.made.push(Backdrop::new(gpu, behind.size));
        }
        let made = &mut self.made[behind.at];
        if made.size != behind.size {
            *made = Backdrop::new(gpu, behind.size);
        }
        let [kept, by_way] = &made.views;
        let [across, up] = &pipelines.blur;
        for (from, to, pipeline) in [
            (picture, kept, &pipelines.beneath),
            (kept, by_way, across),
            (by_way, kept, up),
        ] {
            let group = pipelines.beneath_group(gpu, shared, blocks, from);
            let load = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
            let mut pass = shared::begin(encoder, to, load, "backdrop");
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[behind.block]);
            pass.draw(0..3, 0..1);
        }
        kept.clone()
    }
}

impl Backdrop {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let view = || {
            picture(gpu, "backdrop", size, usage)
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        Self {
            size,
            views: [view(), view()],
        }
    }
}

/// What fills `frame` behind `shot`'s picture of `texels`: the middle of what the clip's cut leaves, as much as has the frame's shape.
/// Nothing where the cut leaves nothing.
pub fn small(shot: &Shot, texels: (u32, u32), flip: bool, frame: Frame) -> Option<Small> {
    let own = frame.own();
    let own = [own.0, own.1].map(|side| f64::from(side.max(1)));
    let size = own.map(|side| (side * LONGEST / own[0].max(own[1])).round().max(1.0));
    let texels = [texels.0, texels.1].map(f64::from);
    let [left, right, top, bottom] = shot.crop.map(f64::from);
    let low = [left * texels[0], bottom * texels[1]];
    let high = [(1.0 - right) * texels[0], (1.0 - top) * texels[1]];
    let left = [high[0] - low[0], high[1] - low[1]];
    if left[0] <= 0.0 || left[1] <= 0.0 {
        return None;
    }
    let times = (left[0] / own[0]).min(left[1] / own[1]);
    let pitch = [0, 1].map(|i| own[i] * times / size[i]);
    // Along the picture's own rows and columns, which run the other way in one that is mirrored
    // or has its top row first.
    let turned = [shot.mirror, flip];
    let middle = [
        f64::midpoint(low[0], high[0]),
        if flip {
            texels[1] - f64::midpoint(low[1], high[1])
        } else {
            f64::midpoint(low[1], high[1])
        },
    ];
    let step = [0, 1].map(|i| if turned[i] { -pitch[i] } else { pitch[i] });
    let origin = [0, 1].map(|i| middle[i] - 0.5 * size[i] * step[i]);
    let mut numbers = [0u8; BENEATH];
    let words = [step[0], 0.0, 0.0, step[1], origin[0], origin[1]];
    for (at, v) in words.iter().enumerate() {
        numbers[at * 4..at * 4 + 4].copy_from_slice(&(*v as f32).to_ne_bytes());
    }
    numbers[24..28].copy_from_slice(&taps(pitch[0].max(pitch[1])).to_ne_bytes());
    numbers[28..32].copy_from_slice(&1.0f32.to_ne_bytes());
    Some(Small {
        size: (size[0] as u32, size[1] as u32),
        numbers,
    })
}
