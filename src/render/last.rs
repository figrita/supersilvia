// SPDX-License-Identifier: AGPL-3.0-or-later

//! The last picture of each clip that is a patch of its own, for its place on the rows.
//!
//! A patch made of what is beneath its clip has a picture only while the playhead is on the clip.
//! **The frame it drew there is the picture** for as long as its Output draws nothing after it,
//! and costs nothing. An Output that goes on to another clip leaves a small copy of that frame
//! behind, made once, as [a take](super::takes) does that ends.

use super::composite::target;
use super::gpu::Gpu;
use super::ring::Format;
use super::shared::Shared;
use super::takes::Take;
use super::{Picture, Texture};
use crate::compile::wgsl::Sampler;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How tall a copy is, in pixels, where its frame is taller.
const TALL: u32 = 160;

#[derive(Default)]
pub struct Last {
    /// Every clip there is that is a patch of its own.
    clips: Arc<HashSet<Take>>,
    kept: HashMap<Take, Picture>,
}

impl Last {
    /// Take which clips there are, and let go of the pictures of the others.
    pub fn set(&mut self, clips: &Arc<HashSet<Take>>) {
        self.clips = Arc::clone(clips);
        self.kept.retain(|of, _| clips.contains(of));
    }

    /// Whether there is such a clip.
    pub fn has(&self, of: Take) -> bool {
        self.clips.contains(&of)
    }

    /// Record a copy of a frame that a clip had, in place of the one before.
    pub fn keep(
        &mut self,
        (gpu, shared): (&Gpu, &Shared),
        encoder: &mut wgpu::CommandEncoder,
        of: Take,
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

    pub fn pictures(&self) -> impl Iterator<Item = (Take, &Picture)> {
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
