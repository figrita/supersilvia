// SPDX-License-Identifier: AGPL-3.0-or-later

//! The last picture of each clip that is an Output that reads a tag, for its place on the rows.
//!
//! Such a clip has a picture of its own only while the playhead is on it. **The frame its Output
//! drew there is the picture** for as long as that draws nothing after it, and costs nothing. An
//! Output that goes on to another clip leaves a small copy of that frame behind, made once.

use super::composite::target;
use super::gpu::Gpu;
use super::ring::Format;
use super::shared::Shared;
use super::{Picture, Texture};
use crate::compile::wgsl::Sampler;
use crate::graph::NodeId;
use crate::timeline::ClipId;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How tall a copy is, in pixels, where its frame is taller.
const TALL: u32 = 160;

/// An Output that is a clip on a timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputClip {
    pub output: NodeId,
    pub timeline: NodeId,
    pub clip: ClipId,
}

#[derive(Default)]
pub struct Last {
    /// Every clip there is that has one kept.
    clips: Arc<HashSet<OutputClip>>,
    kept: HashMap<OutputClip, Picture>,
}

impl Last {
    /// Take which clips there are, and let go of the pictures of the others.
    pub fn set(&mut self, clips: &Arc<HashSet<OutputClip>>) {
        self.clips = Arc::clone(clips);
        self.kept.retain(|of, _| clips.contains(of));
    }

    /// Whether there is such a clip.
    pub fn has(&self, of: OutputClip) -> bool {
        self.clips.contains(&of)
    }

    /// Record a copy of a frame that a clip had, in place of the one before.
    pub fn keep(
        &mut self,
        (gpu, shared): (&Gpu, &Shared),
        encoder: &mut wgpu::CommandEncoder,
        of: OutputClip,
        frame: &wgpu::TextureView,
    ) {
        if !self.has(of) {
            return;
        }
        let from = (frame.texture().width(), frame.texture().height());
        let tall = from.1.min(TALL);
        let size = ((from.0 * tall / from.1).max(1), tall);
        let copy = target(gpu, "last picture", size);
        shared.carry(gpu, encoder, (frame, from), &copy, size, Format::Half);
        self.kept.insert(of, picture(&copy));
    }

    pub fn pictures(&self) -> impl Iterator<Item = (OutputClip, &Picture)> {
        self.kept.iter().map(|(of, picture)| (*of, picture))
    }

    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// What a viewer is shown of a frame an Output drew that is not in its ring.
pub fn picture(view: &wgpu::TextureView) -> Picture {
    let texture = view.texture();
    Picture {
        texture: Texture::new(texture.clone(), view.clone()),
        width: texture.width(),
        height: texture.height(),
        flip: false,
        sampler: Sampler::MirrorLinear,
        drawn_tick: None,
    }
}
