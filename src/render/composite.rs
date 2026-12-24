// SPDX-License-Identifier: AGPL-3.0-or-later

//! What lays a timeline's clips together into its picture.
//!
//! **A timeline's picture is an Output's in every way but who draws it.** Its frame goes into
//! its own [`OutputRenderer`](super::OutputRenderer)'s ring, opened and closed as a program's is,
//! so what publishes, reads back, times, records and mixes an Output asks nothing here. It is
//! drawn after every other Output of the tick that has a program, and reads the frame each has
//! just drawn. It never reads another timeline's.
//!
//! **A frame is its layers, back first, in runs.** A run is one pass over the target, and one begins
//! where a layer has to read what is beneath it: a copy of that, no larger than the layer, is made
//! first ([`Under`]).
//!
//! **The picture of a tag is laid as a timeline's is**, of the clips it has and over nothing, into a
//! target of its own that lasts while each tick draws it. One with nothing on it is no draw.
//!
//! **What is under a clip is laid as the film is, and then drawn as it is seen through the clip's
//! box** ([`Through`]). Past the film's edge it is mirrored, as every picture is that a shader reads
//! past its own: a blur in a box that hangs over the edge is of the film to the last pixel. Through a
//! box that is just the frame there is nothing more to draw.
//!
//! **Most layers need no copy.** On premultiplied colors Normal, Add, Screen and Exclusion are
//! each `fg · f + bg · g` with factors the GPU's own blending has, whatever either alpha is; the
//! other five are not, and [`Blend::Multiply`] only over an opaque ground. Over nothing every mode
//! is the picture itself, so the layer at the back is never copied for.
//!
//! **A cross-fade is from one result to the other**: each picture is placed and blended with what
//! is beneath by its own mode, and the fade is between those two. Where both modes are one the GPU
//! blends, that is the same as mixing the pictures and blending once, which is what is drawn.
//!
//! **A picture drawn smaller is averaged and not mipped.** No texture here has mips, and one
//! that changes each frame would need them made each frame. A pixel takes as many linear samples
//! across as leave under a texel and a half between them, and since a picture has fewer pixels the
//! smaller it is drawn, a layer never costs more than about half a sample a texel of its picture
//! ([`taps`]).
//!
//! **A clip's edge is shaped in the layer's shader**: how much of a pixel is inside a box with round
//! corners, by the distance to it, and how far in it is where the edge fades. It is what the
//! picture covers, before its opacity, its mode and a cross-fade.
//!
//! **A plain layer has pipelines of its own**, from the same shader told that each picture is one
//! sample at a pixel with a square hard edge ([`Placed::plain`]). A video at its own size is that,
//! and so is a cross-fade of two. Either takes the GPU about half as long as it does with the rest
//! of the shader there.
//!
//! **The pipelines are few and made once**, on a thread, on the first tick a job has a timeline
//! in it, open or not. A project with none makes none. Until they are there a timeline is an
//! Output whose program is linking, so a render waits for it and nothing blank is published.

use super::gpu::Gpu;
use super::output::Sampled;
use super::ring::Format;
use super::shared::{self, Shared};
use super::uniforms::Growing;
use crate::compile::wgsl::{self, Sampler};
use crate::graph::{NodeId, PortRef};
use crate::timeline::{Blend, Fit, Layer, Picture, Shot};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// The fragment entry point that blends with a copy of what is beneath.
const ONTO_ENTRY: &str = "fs_onto";

/// The size of `Layer` in `composite.wgsl`, in bytes.
const BLOCK: usize = 224;

/// The size of `Shot` in it.
const SHOT: usize = 96;

/// The most samples across a pixel: a picture drawn 21 times smaller than it is, still whole.
const MOST_TAPS: i32 = 16;

/// The module: the prelude, Layer Blend's modes and the layer's stage, for
/// any layer or for a `plain` one ([`Placed::plain`]).
pub fn composite_wgsl(plain: bool) -> String {
    let plain = format!("const PLAIN: bool = {plain};");
    [
        wgsl::PRELUDE,
        &plain,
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
        (self.size.0 / self.scale, self.size.1 / self.scale)
    }
}

/// How a film is seen through a clip on it: the clip's box, as it is before its cut, is all of a
/// picture. The clip draws that picture with its box where it was, so what is in the film is in the
/// same place again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Through {
    /// The picture's size, and the film's.
    size: (u32, u32),
    film: (u32, u32),
    /// The film's middle in the picture, and its across and up.
    center: [f64; 2],
    across: [f64; 2],
    up: [f64; 2],
    /// Its whole sides in the picture's pixels.
    whole: [f64; 2],
}

impl Through {
    /// Through `shot`, whose picture is `size` large, on a film of `film`. None where its box is a
    /// point or a line.
    pub fn new(shot: &Shot, size: (u32, u32), film: (u32, u32)) -> Option<Self> {
        let frame = Frame {
            size: film,
            scale: 1,
        };
        let (whole, center) = sides(shot, size, frame);
        if whole[0] <= 0.0 || whole[1] <= 0.0 {
            return None;
        }
        // The box's own across and up in the film. What is along them there is along the picture's
        // sides here.
        let (sin, cos) = (f64::from(shot.turn) * std::f64::consts::TAU).sin_cos();
        let across = if shot.mirror {
            [-cos, -sin]
        } else {
            [cos, sin]
        };
        let along = |v: [f64; 2]| [across, [-sin, cos]].map(|s| s[0] * v[0] + s[1] * v[1]);
        let [sides, middle, off] = [
            [size.0, size.1].map(f64::from),
            [size.0, size.1].map(|side| 0.5 * f64::from(side)),
            along([
                0.5 * f64::from(film.0) - center[0],
                0.5 * f64::from(film.1) - center[1],
            ]),
        ];
        let by = [sides[0] / whole[0], sides[1] / whole[1]];
        let (across, up) = (along([1.0, 0.0]), along([0.0, 1.0]));
        // The two differ by what a picture was off the film's shape, a part of a pixel, if at all.
        let lies = across[0].abs() >= across[1].abs();
        let [wide, high] = if lies { by } else { [by[1], by[0]] };
        Some(Self {
            size,
            film,
            center: [0, 1].map(|i| middle[i] + off[i] * by[i]),
            across,
            up,
            whole: [f64::from(film.0) * wide, f64::from(film.1) * high],
        })
    }

    /// Whether the picture is the film itself.
    fn is_all(&self) -> bool {
        let near = |a: [f64; 2], b: [f64; 2]| (0..2).all(|i| (a[i] - b[i]).abs() < 1e-3);
        let film = [self.film.0, self.film.1].map(f64::from);
        self.size == self.film
            && near(self.center, film.map(|side| 0.5 * side))
            && near(self.across, [1.0, 0.0])
            && near(self.up, [0.0, 1.0])
            && near(self.whole, film)
    }

    /// The film in the picture, all of which it is on.
    fn placed(&self) -> Placed {
        const FAR: f64 = 1e6;
        let film = [self.film.0, self.film.1].map(f64::from);
        // Larger than it is, each of its pixels is a square, so the clip draws it back as it was.
        let larger = (self.whole[0] / film[0]).min(self.whole[1] / film[1]);
        Placed {
            turn: [self.across[0], self.across[1], self.up[0], self.up[1]],
            center: self.center,
            onto: self.whole.map(|side| 1.0 / side),
            keep: [-FAR, -FAR, FAR, FAR],
            inside: [-FAR, -FAR, FAR, FAR],
            taps: taps(film[0] / self.whole[0]),
            opacity: 1.0,
            sharp: larger.max(1.0) as f32,
            edge: [0.0; 2],
            touches: Some([0, 0, self.size.0, self.size.1]),
        }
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

/// A layer ready to draw.
struct Drawn {
    pictures: [Option<Picture>; 2],
    /// Where its block is in the tick's buffer.
    block: u32,
    /// The part of the frame it touches: left, bottom, width and height.
    part: [u32; 4],
    /// Which of [`FIXED`] blends it, or none where the shader does.
    fixed: Option<usize>,
    /// Each of its pictures is.
    plain: bool,
}

/// One frame, worked out and not drawn: its layers back first, in runs.
pub struct Walk {
    layers: Vec<Drawn>,
    /// The layers of each pass. One at least, so a frame of nothing is drawn too.
    runs: Vec<Range<usize>>,
}

impl Walk {
    fn new(layers: usize) -> Self {
        Self {
            layers: Vec::with_capacity(layers),
            runs: vec![Range::default()],
        }
    }

    /// Whether nothing is on it.
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Put a layer in front of the rest, in a run of its own where the shader has to read what is
    /// beneath it.
    fn lay(&mut self, layer: Drawn) {
        let at = self.layers.len();
        if layer.fixed.is_none() && self.runs.last().is_some_and(|run| !run.is_empty()) {
            self.runs.push(at..at);
        }
        self.layers.push(layer);
        if let Some(run) = self.runs.last_mut() {
            run.end = at + 1;
        }
    }
}

/// The target of a tag's picture.
struct Tagged {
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
    views: [wgpu::TextureView; 3],
    bound: wgpu::BindGroup,
    used: bool,
}

pub struct Composer {
    stage: Stage,
    /// Every layer's block of the tick, of every frame's.
    blocks: Growing,
    /// Each frame laid together this tick, by the timeline's node or the tag's.
    frames: HashMap<NodeId, Walk>,
    /// Those that a film under a clip is seen through it in, by the tag's node.
    seen: HashMap<NodeId, Walk>,
    tags: HashMap<NodeId, Tagged>,
    /// What a film under a clip is laid in before that, one of each size: each is done with before the
    /// next is laid.
    films: Vec<Tagged>,
    groups: Vec<Group>,
    /// The size a copy of what is beneath is made at.
    largest: (u32, u32),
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
            seen: HashMap::new(),
            tags: HashMap::new(),
            films: Vec::new(),
            groups: Vec::new(),
            largest: (0, 0),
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

    pub fn is_ready(&self) -> bool {
        matches!(self.stage, Stage::Ready(_))
    }

    /// Start a tick: forget the last one's frames, and let go of what it did not draw with.
    pub fn begin(&mut self) {
        self.blocks.bytes.clear();
        self.frames.clear();
        self.seen.clear();
        self.groups.retain_mut(|g| std::mem::take(&mut g.used));
        self.tags.retain(|_, t| std::mem::take(&mut t.used));
        self.films.retain_mut(|f| std::mem::take(&mut f.used));
        self.largest = (0, 0);
    }

    /// Work out one frame, a timeline's or a tag's. `size` says how large a picture is, or nothing for
    /// one that is not there, which is left out: the other half of a cross-fade is then shown whole.
    pub fn plan(
        &mut self,
        node: NodeId,
        frame: Frame,
        layers: &[Layer],
        size: impl Fn(Picture) -> Option<(u32, u32)>,
    ) {
        let mut walk = Walk::new(layers.len());
        for layer in layers {
            let back = walk.is_empty();
            if let Some((mut drawn, numbers)) = laid(layer, frame, back, &size) {
                drawn.block = self.blocks.aligned() as u32;
                self.blocks.bytes.extend(&numbers);
                walk.lay(drawn);
            }
        }
        self.frames.insert(node, walk);
        let (width, height) = frame.size;
        self.largest = (self.largest.0.max(width), self.largest.1.max(height));
    }

    /// Work out what is under a clip as it is seen through it, once its film is planned. `film` is the
    /// port that is on when this is drawn.
    pub fn see(&mut self, film: PortRef, through: &Through) {
        if through.is_all() {
            return;
        }
        let (mut drawn, numbers) = seen(film, through);
        drawn.block = self.blocks.aligned() as u32;
        self.blocks.bytes.extend(&numbers);
        let mut walk = Walk::new(1);
        walk.lay(drawn);
        self.seen.insert(film.node, walk);
    }

    /// Take a frame to draw it.
    pub fn take(&mut self, node: NodeId) -> Option<Walk> {
        self.frames.remove(&node)
    }

    /// Take what draws the film of a tag as it is seen through a clip. None where it is seen as it is.
    pub fn take_seen(&mut self, tag: NodeId) -> Option<Walk> {
        self.seen.remove(&tag)
    }

    /// Where a film of `size` is laid that is seen through a clip.
    pub fn film(&mut self, gpu: &Gpu, size: (u32, u32)) -> wgpu::TextureView {
        let at = self.films.iter().position(|film| film.size == size);
        let at = at.unwrap_or_else(|| {
            self.films.push(Tagged {
                size,
                view: target(gpu, "film", size),
                used: true,
            });
            self.films.len() - 1
        });
        self.films[at].used = true;
        self.films[at].view.clone()
    }

    /// The target of a tag's picture of `size`, made where there is none.
    pub fn target(&mut self, gpu: &Gpu, tag: NodeId, size: (u32, u32)) -> wgpu::TextureView {
        let new = || Tagged {
            size,
            view: target(gpu, "tag", size),
            used: true,
        };
        let held = self.tags.entry(tag).or_insert_with(new);
        if held.size != size {
            *held = new();
        }
        held.used = true;
        held.view.clone()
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

    /// Record a whole frame into `target`, from what the Outputs sample.
    pub fn draw(
        &mut self,
        (gpu, shared): (&Gpu, &Shared),
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        walk: &Walk,
        sampled: &Sampled<'_>,
    ) {
        for at in 0..walk.runs.len() {
            self.run((gpu, shared), encoder, target, (walk, at), sampled);
        }
    }

    /// Record run `at` of `walk`.
    fn run(
        &mut self,
        (gpu, shared): (&Gpu, &Shared),
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        (walk, at): (&Walk, usize),
        sampled: &Sampled<'_>,
    ) {
        let layers = &walk.layers[walk.runs[at].clone()];
        let bound: Vec<usize> = layers
            .iter()
            .map(|layer| self.group((gpu, shared), layer, sampled))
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
        self.tags.clear();
        self.under = None;
    }

    /// The bind group `layer` is drawn with, made where the last tick drew with none like it:
    /// its place in `groups`.
    fn group(
        &mut self,
        (gpu, shared): (&Gpu, &Shared),
        layer: &Drawn,
        sampled: &Sampled<'_>,
    ) -> usize {
        let [first, second] = layer.pictures.map(|picture| {
            picture
                .and_then(|picture| match picture {
                    Picture::Source(port) => sampled.textures.get(&port),
                    Picture::Output(node) => sampled.latest.get(&node),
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
        let views = [first.clone(), second.clone(), under.clone()];
        let at = self.groups.iter().position(|g| g.views == views);
        let at = at.unwrap_or_else(|| {
            self.groups.push(Group {
                bound: bound((gpu, shared), &pipelines.layout, blocks, &views),
                views,
                used: true,
            });
            self.groups.len() - 1
        });
        self.groups[at].used = true;
        at
    }
}

/// What a picture on the way to a frame is drawn into and sampled from.
pub(super) fn target(gpu: &Gpu, label: &str, size: (u32, u32)) -> wgpu::TextureView {
    let usage = wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::RENDER_ATTACHMENT
        | wgpu::TextureUsages::COPY_SRC;
    picture(gpu, label, size, usage).create_view(&wgpu::TextureViewDescriptor::default())
}

/// A texture of a frame's format.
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
        let numbers = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: wgpu::BufferSize::new(BLOCK as u64),
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("timeline"),
            entries: &[
                entry(0, numbers),
                entry(1, sampler),
                entry(2, picture),
                entry(3, picture),
                entry(4, picture),
            ],
        });
        let pipeline = |module, fragment, blend| {
            let format = Format::Half.texture_format();
            shared::fullscreen_from(device, module, &layout, format, "timeline", fragment, blend)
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
                pipeline(module, wgsl::FRAGMENT_ENTRY, Some(blend))
            });
            Blends {
                fixed: fixed.collect(),
                onto: pipeline(module, ONTO_ENTRY, None),
            }
        };
        let (any, plain) = (blends(&any), blends(&plain));
        if let Some(error) = super::adapter::block_on(scope.pop()) {
            return Err(error.to_string());
        }
        Ok(Self { layout, any, plain })
    }
}

/// What a pass draws with: a layer's numbers, the sampler and its pictures.
fn bound(
    (gpu, shared): (&Gpu, &Shared),
    layout: &wgpu::BindGroupLayout,
    blocks: &wgpu::Buffer,
    [first, second, under]: &[wgpu::TextureView; 3],
) -> wgpu::BindGroup {
    let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
    let numbers = wgpu::BufferBinding {
        buffer: blocks,
        offset: 0,
        size: wgpu::BufferSize::new(BLOCK as u64),
    };
    let sampler = shared.sampler(Sampler::MirrorLinear);
    let entries = [
        entry(0, wgpu::BindingResource::Buffer(numbers)),
        entry(1, wgpu::BindingResource::Sampler(sampler)),
        entry(2, wgpu::BindingResource::TextureView(first)),
        entry(3, wgpu::BindingResource::TextureView(second)),
        entry(4, wgpu::BindingResource::TextureView(under)),
    ];
    gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("timeline"),
        layout,
        entries: &entries,
    })
}

// ------------------------------------------------------------------------------- the numbers

/// A picture of a layer.
struct Half {
    picture: Picture,
    placed: Placed,
    blend: u32,
}

/// `layer` and `Layer`'s numbers of it, in `frame`, or nothing where it shows nothing. The one at the
/// `back` has nothing beneath it to blend with.
fn laid(
    layer: &Layer,
    frame: Frame,
    back: bool,
    size: &impl Fn(Picture) -> Option<(u32, u32)>,
) -> Option<(Drawn, [u8; BLOCK])> {
    let of = |shot: &Shot, blend: Blend| {
        // A clip's own frame has its top first.
        let flip = matches!(shot.picture, Picture::Source(_));
        Some(Half {
            picture: shot.picture,
            placed: place(shot, size(shot.picture)?, flip, frame),
            blend: blend.index(),
        })
    };
    let over = layer.over.as_ref();
    let first = of(&layer.shot, layer.blend);
    let second = over.and_then(|o| of(&o.shot, o.blend));
    let (first, second) = match first {
        Some(first) => (first, second),
        None => (second?, None),
    };
    let amount = over.filter(|_| second.is_some()).map_or(0.0, |o| o.amount);
    let blends = [
        first.blend,
        second.as_ref().map_or(first.blend, |s| s.blend),
    ];
    let halves = [Some(&first), second.as_ref()];
    let part = halves
        .into_iter()
        .flatten()
        .filter_map(|half| half.placed.touches)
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
    let mut plain = true;
    for (i, half) in halves.into_iter().enumerate() {
        let Some(half) = half else { continue };
        put(SHOT * i, &half.placed.words());
        plain &= half.placed.plain();
    }
    let rest = 2 * SHOT;
    put(rest, &(frame.size.0 as f32).to_ne_bytes());
    put(rest + 4, &(frame.size.1 as f32).to_ne_bytes());
    put(rest + 8, &blends[0].to_ne_bytes());
    put(rest + 12, &blends[1].to_ne_bytes());
    put(rest + 16, &amount.to_ne_bytes());
    let drawn = Drawn {
        pictures: [Some(first.picture), second.map(|s| s.picture)],
        block: 0,
        part: [part[0], part[1], part[2] - part[0], part[3] - part[1]],
        fixed: mode.and_then(|mode| FIXED.iter().position(|(b, _, _)| b.index() == mode)),
        plain,
    };
    Some((drawn, block))
}

/// The one layer that a film is seen through a clip in, and `Layer`'s numbers of it.
fn seen(film: PortRef, through: &Through) -> (Drawn, [u8; BLOCK]) {
    let placed = through.placed();
    let mut block = [0u8; BLOCK];
    block[..SHOT].copy_from_slice(&placed.words());
    let (width, height) = through.size;
    let rest = 2 * SHOT;
    block[rest..rest + 4].copy_from_slice(&(width as f32).to_ne_bytes());
    block[rest + 4..rest + 8].copy_from_slice(&(height as f32).to_ne_bytes());
    let drawn = Drawn {
        pictures: [Some(Picture::Source(film)), None],
        block: 0,
        part: [0, 0, width, height],
        fixed: Some(0),
        plain: placed.plain(),
    };
    (drawn, block)
}

/// A picture in the frame: `Shot` in `composite.wgsl`, and what it touches.
struct Placed {
    turn: [f64; 4],
    center: [f64; 2],
    onto: [f64; 2],
    keep: [f64; 4],
    inside: [f64; 4],
    taps: i32,
    opacity: f32,
    sharp: f32,
    /// The radius of its corners and how wide its edge fades, in pixels.
    edge: [f32; 2],
    /// The pixels it is on, from the low corner to past the high one. None where it is on none.
    touches: Option<[u32; 4]>,
}

impl Placed {
    /// It is one sample at a pixel, and square and hard at its edge.
    fn plain(&self) -> bool {
        let hard = self.edge.iter().all(|by| *by <= 0.0);
        hard && self.taps == 1 && self.sharp <= 1.0
    }

    /// It as the shader reads it.
    fn words(&self) -> [u8; SHOT] {
        let numbers = [
            &self.turn[..],
            &self.center,
            &self.onto,
            &self.keep,
            &self.inside,
        ];
        let mut words = [0u8; SHOT];
        for (at, v) in numbers.into_iter().flatten().enumerate() {
            words[at * 4..at * 4 + 4].copy_from_slice(&(*v as f32).to_ne_bytes());
        }
        words[64..68].copy_from_slice(&self.taps.to_ne_bytes());
        let more = [self.opacity, self.sharp, self.edge[0], self.edge[1]];
        for (i, v) in more.iter().enumerate() {
            words[68 + i * 4..72 + i * 4].copy_from_slice(&v.to_ne_bytes());
        }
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
    // pixels lie on the frame's and words are sharp. Scaled and turned, that half pixel is too.
    let odd = [texels.0 ^ own.0, texels.1 ^ own.1].map(|odd| f64::from(odd & 1));
    let shown = f64::from(shot.scale) / f64::from(shot.fine);
    let half = 0.5 * f64::from(frame.scale) * shown;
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
    let whole_pixels = (0..2).all(|i| (whole[i] - texels[i] * scale).abs() < 1e-3);
    let sharp = if whole_pixels { frame.scale } else { 1 };

    let shorter = (to[0] - from[0]).min(to[1] - from[1]).max(0.0);
    // An edge that fades is at least as round as it is wide: along a sharp corner two fades would
    // meet in a crease.
    let soft = f64::from(shot.feather).clamp(0.0, 0.5) * shorter;
    let round = (f64::from(shot.round).clamp(0.0, 1.0) * 0.5 * shorter).max(soft);

    let seen = shot.opacity > 0.0 && whole[0] > 0.0 && from[0] < to[0] && from[1] < to[1];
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
        taps: if seen { taps(texels[0] / whole[0]) } else { 1 },
        opacity: shot.opacity.clamp(0.0, 1.0),
        sharp: sharp as f32,
        edge: [round as f32, soft as f32],
        touches: seen
            .then(|| touched([from, to], [cos, sin], center, frame.size))
            .flatten(),
    }
}

/// The pixels of a frame of `size` under the box from the first of `corners` to the second, turned
/// about the frame's `center`, with the half pixel its edges are softened over.
fn touched(
    [from, to]: [[f64; 2]; 2],
    [cos, sin]: [f64; 2],
    center: [f64; 2],
    size: (u32, u32),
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
    let side = [size.0, size.1].map(f64::from);
    // Those whose middle is inside.
    let [left, bottom] = [0, 1].map(|i| (low[i] + 0.5).floor().clamp(0.0, side[i]) as u32);
    let [right, top] = [0, 1].map(|i| (high[i] - 0.5).ceil().clamp(0.0, side[i]) as u32);
    (left < right && bottom < top).then_some([left, bottom, right, top])
}

#[cfg(test)]
mod tests {
    use super::*;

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
        };
        let runs = |walk: &Walk| {
            let runs = walk.runs.iter();
            runs.map(|r| (r.start, r.end)).collect::<Vec<_>>()
        };
        let mut walk = Walk::new(0);
        assert_eq!(runs(&walk), [(0, 0)], "nothing is one empty run");
        for fixed in [Some(0), Some(1), None, Some(0), None, None] {
            walk.lay(layer(fixed));
        }
        assert_eq!(runs(&walk), [(0, 2), (2, 4), (4, 5), (5, 6)]);
    }
}
