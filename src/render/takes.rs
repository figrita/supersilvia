// SPDX-License-Identifier: AGPL-3.0-or-later

//! An Output drawn again in one tick, for each clip on a timeline that is not in front.
//!
//! A clip shown through an Output is that Output drawn from the clip's picture, and one that is an
//! Output made of what is beneath it is that Output drawn from there. So two clips of one Output
//! on one frame, which is what a cross-fade between them is, are two pictures. **The one in front
//! is the Output's own frame**, in its ring, and all that everything else sees of it: its preview,
//! its window, a graph that samples it, what is read back and timed. Each of the others is a
//! [`Take`]: the same program with the same numbers, drawn once more into a target of the take's
//! own that only its timeline samples.
//!
//! **An Output with one clip on the frame has none**, no target and no draw. A target lives as
//! long as each tick shows its take.
//!
//! **A take of a patch that reads its own last frame reads the clip's own**: where that clip was
//! drawn a tick ago, whether that was a take or the Output's frame. A clip that was not drawn
//! then goes on from the Output's last frame, as one that follows another with a cut does. So as
//! two clips cross, the one that comes in goes on from the trail there is and the one that goes
//! keeps its own. That is two targets, one to read and one to draw into.
//!
//! **Everything else that remembers is one**: a simulation, a measurement and a node on the CPU
//! have one state each, which is of the clip in front, and a take reads it. Where the clip reaches
//! an Output through those alone every take would be the same picture, so there are none
//! ([`super::OutputRenderer::splits`]).

use super::gpu::Gpu;
use super::ring::Format;
use crate::graph::NodeId;
use crate::timeline::ClipId;

/// The most clips of one Output drawn apart on one tick. One more shows what the clip in front
/// does.
pub const MOST: usize = 8;

/// An Output as one clip on one timeline shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Take {
    pub output: NodeId,
    pub timeline: NodeId,
    pub clip: ClipId,
}

/// The targets of one take.
struct Kept {
    of: Take,
    size: (u32, u32),
    /// The one drawn last, and the one drawn before it where the program reads that.
    views: Vec<wgpu::TextureView>,
    used: bool,
}

/// One Output's takes.
#[derive(Default)]
pub struct Takes {
    kept: Vec<Kept>,
}

impl Takes {
    /// Start a tick: let go of each that the last one did not show.
    pub fn begin(&mut self) {
        self.kept.retain_mut(|k| std::mem::take(&mut k.used));
    }

    /// Let go of all of them, and of what they remember.
    pub fn clear(&mut self) {
        self.kept.clear();
    }

    /// How many there are.
    pub fn count(&self) -> usize {
        self.kept.len()
    }

    /// The last picture of `of`.
    pub fn last(&self, of: Take) -> Option<&wgpu::TextureView> {
        self.kept.iter().find(|k| k.of == of)?.views.first()
    }

    /// The last picture of `of` for a tick that shows it and does not draw it.
    pub fn show(&mut self, of: Take) -> Option<&wgpu::TextureView> {
        let kept = self.kept.iter_mut().find(|k| k.of == of)?;
        kept.used = true;
        kept.views.first()
    }

    /// The target to draw `of` into, which is its last picture from now on. Where it `remembers`,
    /// the one it had is left as it is until the next.
    pub fn target(
        &mut self,
        gpu: &Gpu,
        of: Take,
        size: (u32, u32),
        remembers: bool,
    ) -> wgpu::TextureView {
        self.kept.retain(|k| k.of != of || k.size == size);
        let at = self.kept.iter().position(|k| k.of == of);
        let at = at.unwrap_or_else(|| {
            self.kept.push(Kept {
                of,
                size,
                views: Vec::new(),
                used: true,
            });
            self.kept.len() - 1
        });
        let kept = &mut self.kept[at];
        kept.used = true;
        let most = if remembers { 2 } else { 1 };
        kept.views.truncate(most);
        if kept.views.len() < most {
            kept.views.insert(0, target(gpu, size));
        } else {
            kept.views.rotate_right(1);
        }
        kept.views[0].clone()
    }
}

fn target(gpu: &Gpu, (width, height): (u32, u32)) -> wgpu::TextureView {
    let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("take"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: Format::Half.texture_format(),
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}
