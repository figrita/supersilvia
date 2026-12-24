// SPDX-License-Identifier: AGPL-3.0-or-later

//! What lays a timeline's clips together into its picture.
//!
//! **A timeline's picture is an Output's in every way but who draws it.** Its frame goes into
//! its own [`OutputRenderer`](super::OutputRenderer)'s ring, opened and closed as a program's is,
//! so what publishes, reads back, times, records and mixes an Output asks nothing here. It is
//! drawn after every other Output of the tick that has a program, and reads the frame each has
//! just drawn. It never reads another timeline's.
//!
//! **A frame is a walk over its layers, back first, in runs.** A run is one pass over the target,
//! and all that one run hands the next is what the target holds, so a walk may stop between two.
//! A run begins where a layer has to read what is beneath it: a copy of that, no larger than the
//! layer, is made first ([`Under`]).
//!
//! **It also stops before a layer whose Output is made of what is beneath it**, one with a Lens
//! upstream ([`Made::Beneath`]). The frame so far is drawn into a picture of that clip's own,
//! through the inverse of its placing ([`beneath`]), then the Output's passes run over it, and
//! the walk goes on with a layer that shows them. So an adjustment is of this frame, and one over
//! another sees what the lower did. The two sides of a transition are of the frame under the
//! whole layer. Two clips of one Output are each of what is beneath their own ([`super::takes`]).
//!
//! **Most layers need no copy.** On premultiplied colors Normal, Add, Screen and Exclusion are
//! each `fg · f + bg · g` with factors the GPU's own blending has, whatever either alpha is; the
//! other five are not, and [`Blend::Multiply`] only over an opaque ground. Over nothing every mode
//! is the picture itself, so the layer at the back is never copied for.
//!
//! **A transition is from one result to the other**: each picture is placed and blended with what
//! is beneath by its own mode, and the way across is between those two, by the mixer's own
//! crossings ([`super::mixer::CROSS`]). Where both modes are one the GPU blends, that is the same
//! as crossing the pictures and blending once, which is what is drawn. Where one clip's frame moves
//! over the other's each picture has its own part of the frame, and the pixel the edge is on is
//! the sum of the two: laid one over the other they would leave a dark line there.
//!
//! **A picture drawn smaller is averaged and not mipped.** No texture here has mips, and one
//! that changes each frame would need them made each frame. A pixel takes as many linear samples
//! across as leave under a texel and a half between them, and since a picture has fewer pixels the
//! smaller it is drawn, a layer never costs more than about half a sample a texel of its picture
//! ([`taps`]).
//!
//! **A picture with the frame filled behind it is one picture** ([`Fit::Blurred`]): the two are laid
//! together in the layer's own shader, before its opacity, its mode and the way across. What is
//! behind is drawn just before the run its layer is in ([`backdrop`]).
//!
//! **A clip's edge is shaped in the layer's shader**: how much of a pixel is inside a box with round
//! corners, by the distance to it, and how far in it is where the edge fades. It is what the
//! picture covers, before what fills the frame behind it, its opacity, its mode and the way across.
//!
//! **A plain layer has pipelines of its own**, from the same shader told that each picture is one
//! sample at a pixel with nothing behind it and a square hard edge ([`Placed::plain`]). A video at its own size is that,
//! and so is a cross-fade of two. Either takes the GPU about half as long as it does with the rest
//! of the shader there.
//!
//! **The pipelines are few and made once**, on a thread, on the first tick a job has a timeline
//! in it, open or not. A project with none makes none. Until they are there a timeline is an
//! Output whose program is linking, so a render waits for it and nothing blank is published.

mod backdrop;

use super::gpu::Gpu;
use super::output::Sampled;
use super::ring::Format;
use super::shared::{self, Shared};
use super::takes::Take;
use super::uniforms::Growing;
use crate::compile::wgsl::{self, Sampler};
use crate::graph::{NodeId, PortRef};
use crate::mixer::Method;
use crate::timeline::{Across, Blend, ClipId, Fit, Layer, Layers, Picture, Shot};
use backdrop::{Backdrops, Behind, Small};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// The fragment entry point that blends with a copy of what is beneath.
const ONTO_ENTRY: &str = "fs_onto";

/// The size of `Layer` in `composite.wgsl`, in bytes.
const BLOCK: usize = 480;

/// The size of `Shot` in it.
const SHOT: usize = 112;

/// The size of `Beneath` in it.
const BENEATH: usize = 32;

/// The fragment entry point that draws what is beneath a clip, and a picture small.
const BENEATH_ENTRY: &str = "fs_beneath";

/// The most samples across a pixel: a picture drawn 21 times smaller than it is, still whole.
const MOST_TAPS: i32 = 16;

/// The module: the prelude, the mixer's crossings, Layer Blend's modes and the layer's stage, for
/// any layer or for a `plain` one ([`Placed::plain`]).
pub fn composite_wgsl(plain: bool) -> String {
    let plain = format!("const PLAIN: bool = {plain};\nconst INSTEAD: u32 = {INSTEAD}u;");
    [
        wgsl::PRELUDE,
        &plain,
        super::mixer::CROSS,
        &crate::nodes::mix::layer_blend_wgsl(),
        include_str!("composite.wgsl"),
    ]
    .join("\n")
}

/// Whether a timeline can be drawn, asked as whether an Output's program has linked is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readiness {
    Linking,
    Ready,
    Refused(String),
}

/// The frame a timeline is drawn at.
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    /// In pixels, as it is drawn.
    pub size: (u32, u32),
    /// How many of those pixels a pixel of the timeline's own is, each way: more than one in a
    /// supersampled render.
    pub scale: u32,
}

impl Frame {
    /// The timeline's own size.
    fn own(self) -> (u32, u32) {
        let scale = self.scale.max(1);
        (self.size.0 / scale, self.size.1 / scale)
    }
}

/// Where a frame is drawn: the target, and the timestamps its passes write.
pub struct Target {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub timestamps: Option<Stamped>,
}

/// The two timestamps a frame's first pass and its last write.
pub struct Stamped {
    pub queries: wgpu::QuerySet,
    pub beginning: Option<u32>,
    pub end: Option<u32>,
}

/// The texture a layer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shown {
    Source(PortRef),
    /// An Output's own frame.
    Output(NodeId),
    /// An Output drawn again for a clip that is not in front.
    Take(Take),
}

/// A picture a layer shows, as the renderer knows it.
#[derive(Debug, Clone, Copy)]
pub struct Seen {
    pub shown: Shown,
    pub size: (u32, u32),
    /// Its first row is its top.
    pub flip: bool,
    pub made: Made,
    /// It is what is beneath its clip, changed, and is shown instead of that ([`INSTEAD`]).
    pub instead: bool,
}

/// What a picture is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    /// Nothing the timeline has: it is there before the walk begins.
    Alone,
    /// What is beneath its clip: its Output is drawn in the walk, once that is.
    Beneath,
    /// The same, on a tick its Output does not draw, so it shows the frame it has and what was
    /// beneath that is kept.
    Resting,
}

enum Stage {
    /// No job has had a timeline in it.
    Unasked,
    Linking(Receiver<Result<Pipelines, String>>),
    Ready(Pipelines),
    Refused(String),
}

/// What draws a layer: one pipeline per way the GPU blends, and one that writes what the shader
/// blended.
struct Pipelines {
    layout: wgpu::BindGroupLayout,
    any: Blends,
    /// The same for a layer that is [`Placed::plain`], which cost half as much to draw.
    plain: Blends,
    /// What draws the frame so far into a clip's own picture of it.
    beneath: wgpu::RenderPipeline,
    /// What blurs a small picture, one way and then the other.
    blur: [wgpu::RenderPipeline; 2],
    beneath_layout: wgpu::BindGroupLayout,
}

/// A pipeline for each way a layer is blended.
struct Blends {
    /// In [`FIXED`]'s order.
    fixed: Vec<wgpu::RenderPipeline>,
    onto: wgpu::RenderPipeline,
}

/// The modes the GPU's own blending is exact for, and what the color is blended by. Alpha is
/// always `fg.a + bg.a · (1 − fg.a)`.
const FIXED: [(Blend, wgpu::BlendFactor, wgpu::BlendFactor); 4] = {
    use wgpu::BlendFactor::{One, OneMinusDst, OneMinusSrc, OneMinusSrcAlpha};
    [
        (Blend::Normal, One, OneMinusSrcAlpha),
        (Blend::Add, One, One),
        (Blend::Screen, One, OneMinusSrc),
        (Blend::Exclusion, OneMinusDst, OneMinusSrc),
    ]
};

/// Past the last of [`Blend::ALL`]: a picture made of what is beneath it, in the place of that. Its
/// own alpha is not how much of that it covers, which is its box, its edge and its opacity.
const INSTEAD: u32 = Blend::ALL.len() as u32;

/// A layer ready to draw.
struct Drawn {
    pictures: [Option<Shown>; 2],
    /// Where its block is in the tick's buffer.
    block: u32,
    /// The part of the frame it touches: left, bottom, width and height.
    part: [u32; 4],
    /// Which of [`FIXED`] blends it, or none where the shader does.
    fixed: Option<usize>,
    /// Each of its pictures is, and has nothing behind it.
    plain: bool,
    /// What fills the frame behind each picture.
    behind: [Option<Behind>; 2],
}

/// One timeline's frame, worked out and not drawn: its layers back first, in runs.
pub struct Walk {
    layers: Vec<Drawn>,
    /// One at least, so a frame of nothing is drawn too.
    runs: Vec<Run>,
}

/// One pass over the frame, and what stops the walk before it.
struct Run {
    /// The Outputs and takes its layers show that are made of what the runs before it left.
    clips: Vec<Clip>,
    layers: Range<usize>,
}

/// An Output or a take of one to draw in the walk, and what is beneath its clip.
#[derive(Clone, Copy)]
pub struct Clip {
    pub shown: Shown,
    size: (u32, u32),
    /// Where its numbers are in the tick's buffer. None where nothing is beneath it.
    block: Option<u32>,
}

impl Walk {
    fn new(layers: usize) -> Self {
        Self {
            layers: Vec::with_capacity(layers),
            runs: vec![Run {
                clips: Vec::new(),
                layers: 0..0,
            }],
        }
    }

    pub fn runs(&self) -> usize {
        self.runs.len()
    }

    /// The Outputs to draw before run `at`, each once [`Composer::beneath`] has drawn what it is
    /// made of.
    pub fn clips(&self, at: usize) -> &[Clip] {
        &self.runs[at].clips
    }

    /// Every Output and take drawn in the walk.
    pub fn drawn_in_it(&self) -> impl Iterator<Item = Shown> + '_ {
        self.runs.iter().flat_map(|r| &r.clips).map(|c| c.shown)
    }

    /// Put a layer in front of the rest, in a run of its own where the shader has to read what is
    /// beneath it.
    fn lay(&mut self, layer: Drawn) {
        if layer.fixed.is_none() {
            self.stop();
        }
        self.layers.push(layer);
        let end = self.layers.len();
        if let Some(run) = self.runs.last_mut() {
            run.layers.end = end;
        }
    }

    /// End the run being gathered, where it has a layer in it.
    fn stop(&mut self) {
        let end = self.layers.len();
        if self.runs.last().is_some_and(|r| !r.layers.is_empty()) {
            self.runs.push(Run {
                clips: Vec::new(),
                layers: end..end,
            });
        }
    }
}

/// What is beneath one Output's clip: a picture of its own, since what reads a Lens after the
/// Outputs, a thumbnail or a measurement, finds there what that Output was drawn from.
struct Lens {
    size: (u32, u32),
    view: wgpu::TextureView,
    used: bool,
}

/// A copy of what is beneath a layer, for the shader to blend with: as large as the largest
/// timeline the tick draws, and shared by all of them, since each is done with it before the
/// next layer copies.
struct Under {
    size: (u32, u32),
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// A bind group, and whether this tick has drawn with it. It holds its textures, so one a tick
/// did not draw with is let go at the next.
struct Group {
    views: [wgpu::TextureView; 5],
    bound: wgpu::BindGroup,
    used: bool,
}

pub struct Composer {
    stage: Stage,
    /// Every layer's block of the tick, of every timeline's.
    blocks: Growing,
    /// Each timeline drawing this tick.
    frames: HashMap<NodeId, Walk>,
    /// The Outputs and takes drawn inside one of those walks.
    claimed: HashSet<Shown>,
    lenses: HashMap<Shown, Lens>,
    groups: Vec<Group>,
    backdrops: Backdrops,
    /// The size a copy of what is beneath is made at.
    largest: (u32, u32),
    /// The longest side of a texture on this device.
    most: u32,
    under: Option<Under>,
}

impl Composer {
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            stage: Stage::Unasked,
            blocks: Growing::new(
                "layers",
                wgpu::BufferUsages::UNIFORM,
                gpu.device().limits().min_uniform_buffer_offset_alignment,
            ),
            frames: HashMap::new(),
            claimed: HashSet::new(),
            lenses: HashMap::new(),
            groups: Vec::new(),
            backdrops: Backdrops::default(),
            largest: (0, 0),
            most: gpu.device().limits().max_texture_dimension_2d,
            under: None,
        }
    }

    /// Whether a timeline can be drawn, sending the pipelines to link where none has been.
    /// Never waits.
    pub fn readiness(&mut self, gpu: &Gpu) -> Readiness {
        match &self.stage {
            Stage::Unasked => {
                let (send, receive) = mpsc::channel();
                let gpu = gpu.clone();
                let spawned = std::thread::Builder::new()
                    .name("linker".into())
                    .spawn(move || {
                        // Nobody is listening where the renderer has gone.
                        let _ = send.send(Pipelines::new(&gpu));
                    });
                self.stage = match spawned {
                    Ok(_) => Stage::Linking(receive),
                    Err(e) => Stage::Refused(format!("could not start a linker thread: {e}")),
                };
            }
            Stage::Linking(receive) => match receive.try_recv() {
                Ok(Ok(made)) => self.stage = Stage::Ready(made),
                Ok(Err(e)) => self.stage = Stage::Refused(e),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.stage = Stage::Refused("the link panicked".into());
                }
            },
            Stage::Ready(_) | Stage::Refused(_) => {}
        }
        match &self.stage {
            Stage::Unasked | Stage::Linking(_) => Readiness::Linking,
            Stage::Ready(_) => Readiness::Ready,
            Stage::Refused(e) => Readiness::Refused(e.clone()),
        }
    }

    /// Start a tick: forget the last one's frames, and let go of what it did not draw with.
    pub fn begin(&mut self) {
        self.blocks.bytes.clear();
        self.frames.clear();
        self.claimed.clear();
        self.groups.retain_mut(|g| std::mem::take(&mut g.used));
        self.lenses.retain(|_, l| std::mem::take(&mut l.used));
        self.backdrops.begin();
        self.largest = (0, 0);
    }

    /// Work out one timeline's frame. `seen` says what the picture of a clip is, or nothing for one
    /// that is not there, which is left out: the other half of a transition is then shown whole.
    ///
    /// An Output or a take made of what is beneath its clip is drawn from beneath the first layer
    /// to show it. That is so for a clip that shows nothing of it too, faded out or off the frame:
    /// an Output that remembers its frames is not to miss one.
    pub fn plan(
        &mut self,
        node: NodeId,
        frame: Frame,
        layers: &Layers,
        seen: impl Fn(ClipId, Picture) -> Option<Seen>,
    ) {
        let mut walk = Walk::new(layers.layers.len());
        for layer in &layers.layers {
            let over = layer.over.as_ref().map(|o| (o.clip, &o.shot));
            for (clip, shot) in std::iter::once((layer.clip, &layer.shot)).chain(over) {
                if let Some(picture) = seen(clip, shot.picture) {
                    self.stop_for(shot, picture, frame, &mut walk);
                }
            }
            let Some((mut drawn, numbers)) = laid(layer, frame, walk.layers.is_empty(), &seen)
            else {
                continue;
            };
            drawn.block = self.block(&numbers.layer);
            drawn.behind = numbers.behind.map(|behind| {
                let small = behind?;
                let block = self.block(&small.numbers);
                Some(self.backdrops.plan(small.size, block))
            });
            walk.lay(drawn);
        }
        self.frames.insert(node, walk);
        let (width, height) = frame.size;
        self.largest = (self.largest.0.max(width), self.largest.1.max(height));
    }

    /// Stop `walk` where `picture`, which `shot` shows, is made of what is beneath that, to draw it
    /// first.
    fn stop_for(&mut self, shot: &Shot, picture: Seen, frame: Frame, walk: &mut Walk) {
        let shown = picture.shown;
        if picture.made == Made::Alone {
            return;
        }
        if let Some(lens) = self.lenses.get_mut(&shown) {
            lens.used = true;
        }
        if picture.made == Made::Resting || !self.claimed.insert(shown) {
            return;
        }
        let (size, numbers) = beneath(shot, picture.size, frame, self.most);
        let numbers = numbers.filter(|_| !walk.layers.is_empty());
        let block = numbers.map(|numbers| self.block(&numbers));
        walk.stop();
        if let Some(run) = walk.runs.last_mut() {
            run.clips.push(Clip { shown, size, block });
        }
    }

    /// Put `bytes` in the tick's buffer: where they are.
    fn block(&mut self, bytes: &[u8]) -> u32 {
        let at = self.blocks.aligned() as u32;
        self.blocks.bytes.extend(bytes);
        at
    }

    /// Whether `node` is drawn inside a timeline's walk this tick, and so not before it.
    pub fn claims(&self, node: NodeId) -> bool {
        self.claimed.contains(&Shown::Output(node))
    }

    /// Take `node`'s frame to draw it: every run in order, and before each its Outputs.
    pub fn take(&mut self, node: NodeId) -> Option<Walk> {
        self.frames.remove(&node)
    }

    /// What is beneath the clip that shows this as it was last drawn, where a timeline shows it.
    /// For an Output that rests, and for one whose timeline has no target to draw into.
    pub fn held(&self, shown: Shown) -> Option<&wgpu::TextureView> {
        self.lenses.get(&shown).map(|l| &l.view)
    }

    /// Put every planned layer's numbers in the tick's buffer, before the first is drawn, and
    /// let go of a copy that is not the size these frames need.
    pub fn upload(&mut self, gpu: &Gpu) {
        if self.under.as_ref().is_some_and(|u| u.size != self.largest) {
            self.under = None;
        }
        let before = self.blocks.buffer.clone();
        self.blocks.upload(gpu);
        if self.blocks.buffer != before {
            self.groups.clear();
        }
    }

    /// Draw what is beneath `clip` into its picture and give that, or a transparent one where
    /// nothing is.
    pub fn beneath(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        encoder: &mut wgpu::CommandEncoder,
        clip: Clip,
        target: &Target,
    ) -> wgpu::TextureView {
        let (Some(block), Stage::Ready(pipelines), Some(blocks)) =
            (clip.block, &self.stage, &self.blocks.buffer)
        else {
            self.lenses.remove(&clip.shown);
            return shared.clear().clone();
        };
        let lens = self
            .lenses
            .entry(clip.shown)
            .and_modify(|l| {
                if l.size != clip.size {
                    *l = Lens::new(gpu, clip.size);
                }
            })
            .or_insert_with(|| Lens::new(gpu, clip.size));
        lens.used = true;
        let group = pipelines.beneath_group(gpu, shared, blocks, &target.view);
        let load = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let mut pass = shared::begin(encoder, &lens.view, load, "beneath");
        pass.set_pipeline(&pipelines.beneath);
        pass.set_bind_group(0, &group, &[block]);
        pass.draw(0..3, 0..1);
        lens.view.clone()
    }

    /// Record run `at` of `walk` into `target`, from what the Outputs sample and every take.
    pub fn run(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        (walk, at): (&Walk, usize),
        (sampled, takes): (&Sampled<'_>, &HashMap<Take, wgpu::TextureView>),
    ) {
        let layers = &walk.layers[walk.runs[at].layers.clone()];
        let bound: Vec<usize> = layers
            .iter()
            .map(|layer| self.group((gpu, shared), encoder, layer, (sampled, takes)))
            .collect();
        let Stage::Ready(pipelines) = &self.stage else {
            return;
        };
        if let (Some(layer), Some(under)) =
            (layers.first().filter(|l| l.fixed.is_none()), &self.under)
        {
            copy(encoder, &target.texture, &under.texture, layer.part);
        }
        let (first, last) = (at == 0, at + 1 == walk.runs.len());
        let load = if first {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        // The frame's span is from its first pass's beginning to its last one's end.
        let timestamps = target
            .timestamps
            .as_ref()
            .filter(|_| first || last)
            .map(|t| wgpu::RenderPassTimestampWrites {
                query_set: &t.queries,
                beginning_of_pass_write_index: t.beginning.filter(|_| first),
                end_of_pass_write_index: t.end.filter(|_| last),
            });
        let mut pass = shared::begin_timed(encoder, &target.view, load, "timeline", timestamps);
        for (layer, group) in layers.iter().zip(&bound) {
            let by = if layer.plain {
                &pipelines.plain
            } else {
                &pipelines.any
            };
            pass.set_pipeline(layer.fixed.map_or(&by.onto, |i| &by.fixed[i]));
            pass.set_bind_group(0, &self.groups[*group].bound, &[layer.block]);
            let [x, y, width, height] = layer.part;
            pass.set_scissor_rect(x, y, width, height);
            pass.draw(0..3, 0..1);
        }
    }

    /// Let go of every texture held: the project is closing.
    pub fn forget(&mut self) {
        self.begin();
        self.groups.clear();
        self.lenses.clear();
        self.backdrops.clear();
        self.under = None;
    }

    /// The bind group `layer` is drawn with, made where the last tick drew with none like it:
    /// its place in `groups`. What is behind its pictures is drawn first.
    fn group(
        &mut self,
        (gpu, shared): (&Gpu, &Shared),
        encoder: &mut wgpu::CommandEncoder,
        layer: &Drawn,
        (sampled, takes): (&Sampled<'_>, &HashMap<Take, wgpu::TextureView>),
    ) -> usize {
        let [first, second] = layer.pictures.map(|picture| {
            picture
                .and_then(|picture| match picture {
                    Shown::Source(port) => sampled.textures.get(&port),
                    Shown::Output(node) => sampled.latest.get(&node),
                    Shown::Take(take) => takes.get(&take),
                })
                .unwrap_or(shared.black())
        });
        let under = if layer.fixed.is_some() {
            shared.black()
        } else {
            let size = self.largest;
            &self.under.get_or_insert_with(|| Under::new(gpu, size)).view
        };
        let (Stage::Ready(pipelines), Some(blocks)) = (&self.stage, &self.blocks.buffer) else {
            unreachable!("a layer is drawn once its pipelines and its block are there")
        };
        let mut backdrop = |behind: Option<Behind>, picture| match behind {
            Some(behind) => {
                let by = (pipelines, blocks);
                (self.backdrops).draw((gpu, shared), encoder, by, behind, picture)
            }
            None => shared.black().clone(),
        };
        let behind = [
            backdrop(layer.behind[0], first),
            backdrop(layer.behind[1], second),
        ];
        let [behind_first, behind_second] = behind;
        let views = [
            first.clone(),
            second.clone(),
            under.clone(),
            behind_first,
            behind_second,
        ];
        let at = self.groups.iter().position(|g| g.views == views);
        let at = at.unwrap_or_else(|| {
            let group = pipelines.group(gpu, shared, blocks, &views);
            self.groups.push(Group {
                views,
                bound: group,
                used: true,
            });
            self.groups.len() - 1
        });
        self.groups[at].used = true;
        at
    }
}

impl Lens {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT;
        Self {
            size,
            view: picture(gpu, "beneath", size, usage)
                .create_view(&wgpu::TextureViewDescriptor::default()),
            used: true,
        }
    }
}

/// A picture of the compositor's own, of a frame's format.
fn picture(gpu: &Gpu, label: &str, size: (u32, u32), usage: wgpu::TextureUsages) -> wgpu::Texture {
    gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: Format::Half.texture_format(),
        usage,
        view_formats: &[],
    })
}

/// Copy `part` of `from` to the same place in `to`.
fn copy(
    encoder: &mut wgpu::CommandEncoder,
    from: &wgpu::Texture,
    to: &wgpu::Texture,
    [x, y, width, height]: [u32; 4],
) {
    let at = |texture| wgpu::TexelCopyTextureInfo {
        texture,
        mip_level: 0,
        origin: wgpu::Origin3d { x, y, z: 0 },
        aspect: wgpu::TextureAspect::All,
    };
    encoder.copy_texture_to_texture(
        at(from),
        at(to),
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

impl Under {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let texture = picture(gpu, "under", size, usage);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            size,
            texture,
            view,
        }
    }
}

impl Pipelines {
    /// Every pipeline, or the error that refused one. Waits for the driver's compile.
    fn new(gpu: &Gpu) -> Result<Self, String> {
        let device = gpu.device();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = |plain| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("timeline"),
                source: wgpu::ShaderSource::Wgsl(composite_wgsl(plain).into()),
            })
        };
        let [any, plain] = [false, true].map(module);
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let picture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let numbers = |size: usize| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: wgpu::BufferSize::new(size as u64),
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let group = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("timeline"),
                entries,
            })
        };
        let layout = group(&[
            entry(0, numbers(BLOCK)),
            entry(1, sampler),
            entry(2, picture),
            entry(3, picture),
            entry(4, picture),
            entry(6, picture),
            entry(7, picture),
        ]);
        let beneath_layout = group(&[
            entry(1, sampler),
            entry(2, picture),
            entry(5, numbers(BENEATH)),
        ]);
        let pipeline = |layout, (module, fragment), blend| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("timeline"),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("timeline"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(wgsl::VERTEX_ENTRY),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fragment),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: Format::Half.texture_format(),
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let by = |src_factor, dst_factor| wgpu::BlendComponent {
            src_factor,
            dst_factor,
            operation: wgpu::BlendOperation::Add,
        };
        let blends = |module| {
            let fixed = FIXED.iter().map(|(_, src, dst)| {
                let blend = wgpu::BlendState {
                    color: by(*src, *dst),
                    alpha: by(wgpu::BlendFactor::One, wgpu::BlendFactor::OneMinusSrcAlpha),
                };
                pipeline(&layout, (module, wgsl::FRAGMENT_ENTRY), Some(blend))
            });
            Blends {
                fixed: fixed.collect(),
                onto: pipeline(&layout, (module, ONTO_ENTRY), None),
            }
        };
        let beneath = pipeline(&beneath_layout, (&any, BENEATH_ENTRY), None);
        let blur =
            backdrop::BLUR_ENTRIES.map(|entry| pipeline(&beneath_layout, (&any, entry), None));
        let (any, plain) = (blends(&any), blends(&plain));
        if let Some(error) = super::adapter::block_on(scope.pop()) {
            return Err(error.to_string());
        }
        Ok(Self {
            layout,
            any,
            plain,
            beneath,
            blur,
            beneath_layout,
        })
    }

    fn group(
        &self,
        gpu: &Gpu,
        shared: &Shared,
        blocks: &wgpu::Buffer,
        views: &[wgpu::TextureView; 5],
    ) -> wgpu::BindGroup {
        let view = |i: usize| wgpu::BindingResource::TextureView(&views[i]);
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("timeline"),
            layout: &self.layout,
            entries: &[
                entry(
                    0,
                    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: blocks,
                        offset: 0,
                        size: wgpu::BufferSize::new(BLOCK as u64),
                    }),
                ),
                entry(
                    1,
                    wgpu::BindingResource::Sampler(shared.sampler(Sampler::MirrorLinear)),
                ),
                entry(2, view(0)),
                entry(3, view(1)),
                entry(4, view(2)),
                entry(6, view(3)),
                entry(7, view(4)),
            ],
        })
    }

    /// What the frame so far is drawn through into a clip's picture of it.
    fn beneath_group(
        &self,
        gpu: &Gpu,
        shared: &Shared,
        blocks: &wgpu::Buffer,
        frame: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let sampler = shared.sampler(Sampler::MirrorLinear);
        let numbers = wgpu::BufferBinding {
            buffer: blocks,
            offset: 0,
            size: wgpu::BufferSize::new(BENEATH as u64),
        };
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("beneath"),
            layout: &self.beneath_layout,
            entries: &[
                entry(1, wgpu::BindingResource::Sampler(sampler)),
                entry(2, wgpu::BindingResource::TextureView(frame)),
                entry(5, wgpu::BindingResource::Buffer(numbers)),
            ],
        })
    }
}

// ------------------------------------------------------------------------------- the numbers

/// A layer's numbers: its own, and those of what fills the frame behind its pictures.
struct Numbers {
    layer: [u8; BLOCK],
    behind: [Option<Small>; 2],
}

/// A picture of a layer, and what fills the frame behind it.
struct Half {
    shown: Shown,
    placed: Placed,
    /// [`Blend::index`], or [`INSTEAD`].
    blend: u32,
    behind: Option<(Placed, Small)>,
}

/// `layer` and its numbers, in `frame`, or nothing where it shows nothing. The one at the
/// `back` has nothing beneath it to blend with.
fn laid(
    layer: &Layer,
    frame: Frame,
    back: bool,
    seen: &impl Fn(ClipId, Picture) -> Option<Seen>,
) -> Option<(Drawn, Numbers)> {
    let of = |clip, shot: &Shot, blend: Blend| {
        let picture = seen(clip, shot.picture)?;
        let behind = shot.behind().and_then(|behind| {
            let small = backdrop::small(shot, picture.size, picture.flip, frame)?;
            Some((place(&behind, frame.own(), false, frame), small))
        });
        let instead = picture.instead && blend == Blend::Normal && behind.is_none();
        Some(Half {
            shown: picture.shown,
            placed: place(shot, picture.size, picture.flip, frame),
            blend: if instead { INSTEAD } else { blend.index() },
            behind,
        })
    };
    let over = layer.over.as_ref();
    let first = of(layer.clip, &layer.shot, layer.blend);
    let second = over.and_then(|o| of(o.clip, &o.shot, o.blend));
    let crossing = first.is_some() && second.is_some();
    let (first, second) = match first {
        Some(first) => (first, second),
        None => (second?, None),
    };
    let blends = [
        first.blend,
        second.as_ref().map_or(first.blend, |s| s.blend),
    ];
    let halves = [Some(&first), second.as_ref()];
    let part = halves
        .into_iter()
        .flatten()
        .flat_map(|half| {
            let behind = half.behind.as_ref().map(|(placed, _)| placed);
            std::iter::once(&half.placed).chain(behind)
        })
        .filter_map(|placed| placed.touches)
        .reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })?;
    let mode = if back {
        Some(Blend::Normal.index())
    } else {
        (blends[0] == blends[1]).then_some(blends[0])
    };
    let mut block = [0u8; BLOCK];
    let mut put = |at: usize, words: &[u8]| block[at..at + words.len()].copy_from_slice(words);
    let mut backed = 0u32;
    let mut plain = true;
    for (i, half) in halves.into_iter().enumerate() {
        let Some(half) = half else { continue };
        put(SHOT * i, &half.placed.words());
        plain &= half.placed.plain() && half.behind.is_none();
        if let Some((placed, _)) = &half.behind {
            put(BLOCK - SHOT * (2 - i), &placed.words());
            backed |= 1 << i;
        }
    }
    let rest = 2 * SHOT;
    put(rest, &(frame.size.0 as f32).to_ne_bytes());
    put(rest + 4, &(frame.size.1 as f32).to_ne_bytes());
    let (amount, method) = over.map_or((0.0, 0), |o| {
        let method = match o.across {
            Across::Mixed(method) => method.index(),
            Across::Slid => Method::ALL.len() as i32,
        };
        (o.amount, method)
    });
    put(rest + 8, &amount.to_ne_bytes());
    put(rest + 12, &method.to_ne_bytes());
    put(rest + 16, &blends[0].to_ne_bytes());
    put(rest + 20, &blends[1].to_ne_bytes());
    put(rest + 24, &u32::from(crossing).to_ne_bytes());
    put(rest + 28, &backed.to_ne_bytes());
    let small = |half: &Half| half.behind.as_ref().map(|(_, small)| *small);
    let numbers = Numbers {
        layer: block,
        behind: [small(&first), second.as_ref().and_then(small)],
    };
    let drawn = Drawn {
        pictures: [Some(first.shown), second.map(|s| s.shown)],
        block: 0,
        part: [part[0], part[1], part[2] - part[0], part[3] - part[1]],
        fixed: mode.and_then(|mode| FIXED.iter().position(|(b, _, _)| b.index() == mode)),
        plain,
        behind: [None, None],
    };
    Some((drawn, numbers))
}

/// Sides past every frame's.
const EVERYWHERE: [f64; 4] = [-1e6, -1e6, 1e6, 1e6];

/// A picture in the frame: `Shot` in `composite.wgsl`, and what it touches.
struct Placed {
    turn: [f64; 4],
    center: [f64; 2],
    onto: [f64; 2],
    keep: [f64; 4],
    inside: [f64; 4],
    /// The frame its clip is seen in.
    within: [f64; 4],
    taps: i32,
    opacity: f32,
    sharp: f32,
    zoom: f32,
    /// The radius of its corners and how wide its edge fades, in pixels.
    edge: [f32; 2],
    /// The pixels it is on, from the low corner to past the high one. None where it is on none.
    touches: Option<[u32; 4]>,
}

impl Placed {
    /// It is one sample at a pixel, no larger inside its own sides, and square and hard at its
    /// edge.
    fn plain(&self) -> bool {
        let hard = self.edge.iter().all(|by| *by <= 0.0);
        hard && self.taps == 1 && self.sharp <= 1.0 && self.zoom.to_bits() == 1.0f32.to_bits()
    }

    /// It as the shader reads it.
    fn words(&self) -> [u8; SHOT] {
        let numbers = [
            &self.turn[..],
            &self.center,
            &self.onto,
            &self.keep,
            &self.inside,
            &self.within,
        ];
        let mut words = [0u8; SHOT];
        for (at, v) in numbers.into_iter().flatten().enumerate() {
            words[at * 4..at * 4 + 4].copy_from_slice(&(*v as f32).to_ne_bytes());
        }
        words[80..84].copy_from_slice(&self.taps.to_ne_bytes());
        words[84..88].copy_from_slice(&self.opacity.to_ne_bytes());
        words[88..92].copy_from_slice(&self.sharp.to_ne_bytes());
        words[92..96].copy_from_slice(&self.zoom.to_ne_bytes());
        words[96..100].copy_from_slice(&self.edge[0].to_ne_bytes());
        words[100..104].copy_from_slice(&self.edge[1].to_ne_bytes());
        words
    }
}

/// How many samples across a pixel a picture takes, drawn at `texels` of its own to a pixel:
/// one until it is a third smaller than it is, so a picture at its own size is its own texels.
fn taps(texels: f64) -> i32 {
    ((texels * 0.75 - 1e-6).ceil() as i32).clamp(1, MOST_TAPS)
}

/// A picture's whole sides in `frame`, in its pixels, before its crop and its turn, and where its
/// middle is.
fn sides(shot: &Shot, texels: (u32, u32), frame: Frame) -> ([f64; 2], [f64; 2]) {
    let own = frame.own();
    let drawn = [frame.size.0, frame.size.1].map(f64::from);
    // Half a side in the frame, which is 2 tall, is a whole one in pixels at the frame's height.
    // Whole to a thousandth is whole: an edge on a pixel's edge covers all of the pixel.
    let whole = shot.half(texels, own).map(|half| {
        let side = f64::from(half) * drawn[1];
        let near = (side - side.round()).abs() < 1e-3;
        if near { side.round() } else { side }
    });
    // At its own size, an odd picture in an even frame has its middle half a pixel off, so its
    // pixels lie on the frame's and words are sharp. Scaled and turned, that half pixel is too: it
    // is where the picture is in the middle of one as large as the frame, which is what a patch
    // made of words draws.
    let odd = [texels.0 ^ own.0, texels.1 ^ own.1].map(|odd| f64::from(odd & 1));
    let shown = f64::from(shot.scale) / f64::from(shot.fine);
    let half = 0.5 * f64::from(frame.scale.max(1)) * shown;
    let off = [
        if shot.mirror { -half } else { half } * odd[0],
        half * odd[1],
    ];
    let (sin, cos) = (f64::from(shot.turn) * std::f64::consts::TAU).sin_cos();
    let off = [cos * off[0] - sin * off[1], sin * off[0] + cos * off[1]];
    let middle = [0, 1].map(|i| {
        let at = 0.5 * drawn[i] + 0.5 * drawn[1] * f64::from(shot.at[i]);
        if shot.fit == Fit::Own {
            at - off[i]
        } else {
            at
        }
    });
    (whole, middle)
}

/// The size of the picture of what is beneath `shot`'s clip, and the numbers it is drawn by; none
/// where the clip has no size to look through.
///
/// It is as large as the clip's picture of `texels` is in the frame at a Scale of 1, so a clip that
/// fills the frame has the frame there pixel for pixel, whatever its Output's own resolution. Its
/// size does not follow a Scale that moves.
fn beneath(
    shot: &Shot,
    texels: (u32, u32),
    frame: Frame,
    most: u32,
) -> ((u32, u32), Option<[u8; BENEATH]>) {
    let own = frame.own();
    let unscaled = Shot {
        scale: 1.0,
        ..shot.clone()
    };
    let size = unscaled
        .half(texels, own)
        .map(|half| (f64::from(half) * f64::from(own.1)).max(1.0));
    // A long thin picture that fills the frame is far larger than it, and held to twice its side.
    let most = f64::from(most.min(2 * own.0.max(own.1)));
    let less = (most / size[0].max(size[1])).min(1.0);
    let size = size.map(|side| (side * less).round().max(1.0));

    let (whole, middle) = sides(shot, texels, frame);
    // A node that reads the picture takes its shape from its size, which is in whole pixels. The
    // Output's own shape is the clip's.
    let shape = (size[0] / size[1]) / (f64::from(texels.0.max(1)) / f64::from(texels.1.max(1)));
    let mirror = if shot.mirror { -1.0 } else { 1.0 };
    // From one of its pixels to the next, in the frame's.
    let step = [mirror * shape * whole[0] / size[0], whole[1] / size[1]];
    let (sin, cos) = (f64::from(shot.turn) * std::f64::consts::TAU).sin_cos();
    let across = [cos * step[0], sin * step[0]];
    let up = [-sin * step[1], cos * step[1]];
    let origin = [0, 1].map(|i| middle[i] - f64::midpoint(across[i] * size[0], up[i] * size[1]));
    let pitch = step[0].abs().max(step[1]);
    let numbers = (pitch > 0.0).then(|| {
        let mut block = [0u8; BENEATH];
        let words = [across, up, origin].concat();
        for (at, v) in words.iter().enumerate() {
            block[at * 4..at * 4 + 4].copy_from_slice(&(*v as f32).to_ne_bytes());
        }
        block[24..28].copy_from_slice(&taps(pitch).to_ne_bytes());
        // Drawn larger than it is, the frame's own pixels are kept, so they are what the clip
        // puts back.
        let sharp = if pitch < 1.0 - 1e-6 { 1.0 / pitch } else { 1.0 };
        block[28..32].copy_from_slice(&(sharp as f32).to_ne_bytes());
        block
    });
    ((size[0] as u32, size[1] as u32), numbers)
}

/// Where `shot`'s picture of `texels` goes in `frame`, its first row its top where `flip` says
/// so.
fn place(shot: &Shot, texels: (u32, u32), flip: bool, frame: Frame) -> Placed {
    let (whole, center) = sides(shot, texels, frame);
    let (sin, cos) = (f64::from(shot.turn) * std::f64::consts::TAU).sin_cos();
    let texels = [texels.0, texels.1].map(|s| f64::from(s.max(1)));

    // What the cut leaves, 0 to 1 from the picture's left and from its bottom.
    let [left, right, top, bottom] = shot.crop.map(f64::from);
    let low = [left, bottom];
    let high = [1.0 - right, 1.0 - top];
    let sign = [shot.mirror, flip].map(|turned| if turned { -1.0 } else { 1.0 });
    // A mirror turns the ends about, on the frame and not on the picture.
    let across = |share: f64, i: usize| (share - 0.5) * whole[i];
    let (mut from, mut to) = (
        [across(low[0], 0), across(low[1], 1)],
        [across(high[0], 0), across(high[1], 1)],
    );
    if shot.mirror {
        (from[0], to[0]) = (-to[0], -from[0]);
    }
    // A sample never reaches past the cut. Half a texel in, or the middle of what is thinner.
    let mut inside = [0.0; 4];
    for i in 0..2 {
        let middle = f64::midpoint(low[i], high[i]);
        let half = 0.5 / texels[i];
        let (a, b) = ((low[i] + half).min(middle), (high[i] - half).max(middle));
        // The texture's own rows, which run down where the first is the top.
        (inside[i], inside[i + 2]) = if i == 1 && flip {
            (1.0 - b, 1.0 - a)
        } else {
            (a, b)
        };
    }

    // At its own size in a frame drawn larger its pixels are kept whole, so where they lie on the
    // timeline's, averaging the frame down gives them back.
    let scale = f64::from(frame.scale);
    let zoom = f64::from(shot.moved.zoom);
    let whole_pixels = (0..2).all(|i| (whole[i] * zoom - texels[i] * scale).abs() < 1e-3);
    let sharp = if whole_pixels { frame.scale.max(1) } else { 1 };

    // A clip that slides takes its frame along.
    let within = if shot.moved.by == [0.0; 2] {
        EVERYWHERE
    } else {
        let [x, y] = shot
            .moved
            .by
            .map(|by| 0.5 * f64::from(frame.size.1) * f64::from(by));
        let [width, height] = [frame.size.0, frame.size.1].map(f64::from);
        [x, y, x + width, y + height]
    };

    let shorter = (to[0] - from[0]).min(to[1] - from[1]).max(0.0);
    // An edge that fades is at least as round as it is wide: along a sharp corner two fades would
    // meet in a crease.
    let soft = f64::from(shot.feather).clamp(0.0, 0.5) * shorter;
    let round = (f64::from(shot.round).clamp(0.0, 1.0) * 0.5 * shorter).max(soft);

    let seen =
        shot.opacity > 0.0 && zoom > 0.0 && whole[0] > 0.0 && from[0] < to[0] && from[1] < to[1];
    Placed {
        turn: [cos, sin, -sin, cos],
        center,
        onto: [0, 1].map(|i| if seen { sign[i] / whole[i] } else { 0.0 }),
        keep: if seen {
            [from[0], from[1], to[0], to[1]]
        } else {
            [0.0; 4]
        },
        inside,
        within,
        taps: if seen {
            taps(texels[0] / (whole[0] * zoom))
        } else {
            1
        },
        opacity: shot.opacity.clamp(0.0, 1.0),
        sharp: sharp as f32,
        zoom: zoom as f32,
        edge: [round as f32, soft as f32],
        touches: seen
            .then(|| touched([from, to], [cos, sin], center, (within, frame.size)))
            .flatten(),
    }
}

/// The pixels of a frame of `size` under the box from the first of `corners` to the second, turned
/// about the frame's `center`, with the half pixel its edges are softened over: those `within`
/// what is seen of it.
fn touched(
    [from, to]: [[f64; 2]; 2],
    [cos, sin]: [f64; 2],
    center: [f64; 2],
    (within, size): ([f64; 4], (u32, u32)),
) -> Option<[u32; 4]> {
    let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
    for x in [from[0] - 0.5, to[0] + 0.5] {
        for y in [from[1] - 0.5, to[1] + 0.5] {
            let at = [center[0] + cos * x - sin * y, center[1] + sin * x + cos * y];
            for i in 0..2 {
                low[i] = low[i].min(at[i]);
                high[i] = high[i].max(at[i]);
            }
        }
    }
    for i in 0..2 {
        low[i] = low[i].max(within[i] - 0.5);
        high[i] = high[i].min(within[i + 2] + 0.5);
    }
    let side = [size.0, size.1].map(f64::from);
    // Those whose middle is inside.
    let [left, bottom] = [0, 1].map(|i| (low[i] + 0.5).floor().clamp(0.0, side[i]) as u32);
    let [right, top] = [0, 1].map(|i| (high[i] - 0.5).ceil().clamp(0.0, side[i]) as u32);
    (left < right && bottom < top).then_some([left, bottom, right, top])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Moved;

    fn shot() -> Shot {
        Shot {
            picture: Picture::Output(NodeId(1)),
            fine: 1.0,
            fit: Fit::Inside,
            at: [0.0, 0.0],
            scale: 1.0,
            turn: 0.0,
            crop: [0.0; 4],
            round: 0.0,
            feather: 0.0,
            mirror: false,
            opacity: 1.0,
            moved: Moved::default(),
        }
    }

    /// The compositor is told a mode by its place in `Blend::ALL` and Layer Blend's function reads
    /// it as a place in the node's menu.
    #[test]
    fn a_clips_modes_are_layer_blends_in_its_order() {
        let menu: Vec<&str> = crate::nodes::mix::LAYERBLEND
            .option("blend_mode")
            .expect("it has one")
            .choices
            .iter()
            .map(|(key, _)| *key)
            .collect();
        let clips: Vec<String> = Blend::ALL
            .iter()
            .map(|b| serde_json::to_value(b).unwrap().as_str().unwrap().into())
            .collect();
        assert_eq!(clips, menu);
        assert!(
            Blend::ALL
                .iter()
                .enumerate()
                .all(|(i, b)| b.index() == i as u32)
        );
    }

    #[test]
    fn a_smaller_picture_takes_more_samples_and_never_many() {
        assert_eq!([0.1, 1.0, 1.3].map(taps), [1; 3]);
        assert_eq!([1.4, 2.0, 2.6].map(taps), [2; 3]);
        assert_eq!([4.0, 20.0, 500.0].map(taps), [3, 15, MOST_TAPS]);
    }

    /// A picture half the frame across, its middle a quarter of the frame's width right of the
    /// frame's: from the frame's middle to its right side.
    #[test]
    fn a_layer_touches_the_pixels_it_is_on() {
        let texels = (400, 200);
        let frame = Frame {
            size: texels,
            scale: 1,
        };
        let whole = place(&shot(), texels, true, frame);
        assert_eq!(whole.touches, Some([0, 0, 400, 200]));
        let half = Shot {
            scale: 0.5,
            at: [1.0, 0.0],
            ..shot()
        };
        let placed = place(&half, texels, true, frame);
        assert_eq!(placed.touches, Some([200, 50, 400, 150]));
        // A quarter turn stands it up: 100 wide and 200 tall about (300, 100).
        let stood = Shot { turn: 0.25, ..half };
        let placed = place(&stood, texels, true, frame);
        assert_eq!(placed.touches, Some([250, 0, 350, 200]));
        for gone in [
            Shot {
                at: [5.0, 0.0],
                ..shot()
            },
            Shot {
                opacity: 0.0,
                ..shot()
            },
            Shot {
                scale: 0.0,
                ..shot()
            },
            Shot {
                crop: [0.6, 0.4, 0.0, 0.0],
                ..shot()
            },
        ] {
            assert_eq!(place(&gone, texels, true, frame).touches, None, "{gone:?}");
        }
    }

    /// 100 by 51 at its own size in a frame of 400 by 200: its rows lie on the frame's, and drawn
    /// twice as large each of its pixels is four.
    #[test]
    fn a_picture_at_its_own_size_lies_on_the_frames_pixels() {
        let own = Shot {
            fit: Fit::Own,
            ..shot()
        };
        let at = |scale| {
            let size = (400 * scale, 200 * scale);
            place(&own, (100, 51), true, Frame { size, scale }).touches
        };
        assert_eq!(at(1), Some([150, 74, 250, 125]));
        assert_eq!(at(2), Some([300, 148, 500, 250]));
    }

    /// A pass ends only where a layer has to read what is beneath it.
    #[test]
    fn a_run_goes_on_to_the_next_layer_that_reads_what_is_beneath() {
        let layer = |fixed| Drawn {
            pictures: [None, None],
            block: 0,
            part: [0; 4],
            fixed,
            plain: true,
            behind: [None, None],
        };
        let runs = |walk: &Walk| {
            walk.runs
                .iter()
                .map(|r| (r.layers.start, r.layers.end))
                .collect::<Vec<_>>()
        };
        let mut walk = Walk::new(0);
        assert_eq!(runs(&walk), [(0, 0)], "nothing is one empty run");
        for fixed in [Some(0), Some(1), None, Some(0), None, None] {
            walk.lay(layer(fixed));
        }
        assert_eq!(runs(&walk), [(0, 2), (2, 4), (4, 5), (5, 6)]);
        // Stopped twice in one place it stops once.
        walk.stop();
        walk.stop();
        walk.lay(layer(Some(0)));
        assert_eq!(runs(&walk)[3..], [(5, 6), (6, 7)]);
    }

    /// The numbers [`beneath`] gives the shader: a pixel's step across and up, the low corner, how
    /// many samples and how sharp.
    fn through(shot: &Shot, texels: (u32, u32), frame: Frame) -> ((u32, u32), [f32; 8]) {
        let (size, block) = beneath(shot, texels, frame, 8192);
        let words = block.expect("it has a size").as_chunks::<4>().0.to_vec();
        let mut numbers = [0.0; 8];
        for (at, word) in words.iter().enumerate() {
            numbers[at] = f32::from_ne_bytes(*word);
        }
        numbers[6] = i32::from_ne_bytes(words[6]) as f32;
        (size, numbers)
    }

    #[test]
    fn a_clip_that_fills_the_frame_has_the_frame_beneath_it_pixel_for_pixel() {
        let once = Frame {
            size: (1920, 1080),
            scale: 1,
        };
        // Whatever its Output's own size.
        for texels in [(1920, 1080), (1280, 720), (3840, 2160)] {
            let (size, numbers) = through(&shot(), texels, once);
            assert_eq!(size, (1920, 1080));
            assert_eq!(numbers, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0]);
        }
        // Drawn twice as large, each of its pixels is the average of four.
        let twice = Frame {
            size: (3840, 2160),
            scale: 2,
        };
        let (size, numbers) = through(&shot(), (1280, 720), twice);
        assert_eq!(size, (1920, 1080));
        assert_eq!(numbers, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0, 2.0, 1.0]);
    }

    #[test]
    fn what_is_beneath_a_clip_is_taken_through_its_placing() {
        let frame = Frame {
            size: (400, 200),
            scale: 1,
        };
        // Half as large, a quarter turn round and a unit right, so about (300, 100): its right is
        // the frame's up, its up the frame's left, and its low corner the lower right one.
        let placed = Shot {
            at: [1.0, 0.0],
            scale: 0.5,
            turn: 0.25,
            ..shot()
        };
        let (size, numbers) = through(&placed, (400, 200), frame);
        assert_eq!(size, (400, 200), "whatever its Scale");
        let want = [0.0, 0.5, -0.5, 0.0, 350.0, 0.0, 1.0, 2.0];
        for (got, want) in numbers.iter().zip(want) {
            assert!((got - want).abs() < 1e-3, "{numbers:?}");
        }
        // Mirrored, its right is the frame's down.
        let mirrored = Shot {
            mirror: true,
            ..placed
        };
        let (_, numbers) = through(&mirrored, (400, 200), frame);
        assert!((numbers[1] + 0.5).abs() < 1e-3 && (numbers[5] - 200.0).abs() < 1e-3);
        // A square that fills the frame is as wide as it, and square.
        let fill = Shot {
            fit: Fit::Fill,
            ..shot()
        };
        assert_eq!(through(&fill, (64, 64), frame).0, (400, 400));
        let flat = Shot {
            scale: 0.0,
            ..shot()
        };
        assert!(beneath(&flat, (400, 200), frame, 8192).1.is_none());
    }
}
