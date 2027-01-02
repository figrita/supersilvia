# Nodes

## The shape of a definition

A node is a `const NodeDef`: static data, plus one generator function per output. It is not
a trait implementation.

```rust
pub static DEF: NodeDef = NodeDef {
    slug: "checkerboard",
    icon: "🏁",
    label: "Checkerboard",
    tooltip: "Alternating checkerboard pattern. Frequency sets grid resolution.",
    inputs: &[
        InputDef { key: "frequency", label: "Frequency", ty: VaryingNumber,
            control: Control::num(8.0, 1.0, 64.0, 1.0, "/⬓") },
        InputDef { key: "color1", label: "Odd Color", ty: VaryingColor,
            control: Control::color("#ffffffff") },
        InputDef { key: "color2", label: "Even Color", ty: VaryingColor,
            control: Control::color("#000000ff") },
    ],
    outputs: &[OutputDef {
        key: "output", label: "Output", ty: VaryingColor, kind: OutputKind::Shader,
        wgsl: |node, ctx, _func| {
            let frequency = ctx.input(node, "frequency", "uv");
            let c1 = ctx.input(node, "color1", "uv");
            let c2 = ctx.input(node, "color2", "uv");
            format!(
                "    let frequency = {frequency};
    let grid = floor(uv * (frequency / 2.0));
    let checker = floor_mod(grid.x + grid.y, 2.0);
    return mix({c1}, {c2}, checker);"
            )
        },
        ..OutputDef::EMPTY
    }],
    ..NodeDef::EMPTY
};
```

Two fields beside the ports carry the halves a node may have outside its own WGSL:
`cpu: Option<CpuDef>` is per-instance state with a `tick` ([CPU nodes](#cpu-nodes)), and
`measure_wgsl: Option<fn(NodeId, &mut CompileContext)>` is the measurement a node that turns a
picture into uniform numbers declares — a function of a point, called once per node per
shader, whose body `fs_main` runs over a grid rather than at a consumer's coordinate
([Nodes with both halves](#nodes-with-both-halves)). A registry test holds a node with a
`measure_wgsl` to having a `cpu` half, which is what reads the slot back.

A node that opens a camera, a microphone or the screen, or takes or sends a picture outside the
app, names it in `devices: &[nodes::device::Uses]`, each with whether a node asks for it as its
options stand. That is what a project from elsewhere opens with off
([architecture.md](architecture.md#what-a-project-may-use-of-this-computer)); the node itself does
nothing about it. A test over the registry holds every `live` kind to naming one or being on its
list of those that need none.

One field on an *output* does the same for arithmetic: `eval: Option<EvalFn>`, the body above
written in Rust, which makes the output **dual** — a varying number where it is fed fields
and a uniform number where it is fed uniforms ([Dual outputs](#dual-outputs)).

### The `node!` macro

A node that is nothing but WGSL — a port list, an option list and one body per output — is a
declaration rather than a struct literal. `nodes::macros::node!` expands to exactly the
`const NodeDef` above, so the registry, the compiler, the menu and the tests cannot tell one
from the other, and a node moves out of the macro the day it grows a `cpu` half.

```rust
node! {
    CIRCLE,
    slug: "circle", icon: "🥏", label: "Circle", category: Generate,
    tooltip: "A circle with an adjustable radius, position and edge softness.",
    inputs: [
        VaryingColor "foreground" "Foreground" = Control::color("#ffffffff"),
        VaryingColor "background" "Background" = Control::color("#000000ff"),
        VaryingNumber "radius" "Radius" = Control::num(0.5, 0.0, 2.0, 0.01, "⬓"),
        VaryingNumber "softness" "Softness" = Control::num(0.01, 0.0, 0.5, 0.001, ""),
    ],
    wgsl_common: "    let radius = {radius};
    let softness = {softness};
    let mask = 1.0 - smoothstep(radius - softness, radius + softness, length(uv));
",
    outputs: [
        VaryingColor "color" "Color" = "    return mix({background}, {foreground}, mask);",
        VaryingNumber "mask" "Mask" in "[0, 1]" = "    return mask;",
    ],
}
```

**A body is WGSL with `{key}` holes in it**, and a hole is filled by `ctx.input` — the same
one-character abstraction boundary a hand-written generator has. Two things follow from the
splice happening at run time rather than through `format!`: WGSL braces need no doubling,
because only an exact `{key}` is a hole; and a hole nobody wrote is never asked for, so an
output that ignores an input neither declares its uniform nor drags that input's producer
into the shader.

`wgsl_common` is WGSL prepended to every one of the node's bodies — the coverage test a color
and its mask share — and may be left out. An input may name the uv it is sampled at, with
`at "cellCenter"` before its `=`, which is how a polka dot reads its radius at the center of
the dot it is drawing rather than at the fragment; an output may name the range its maths
bounds it to, with `in "[0, 1]"` before its `=`, and its Rust twin with `eval(f)` after that
([Dual outputs](#dual-outputs)); and an option may say `free "placeholder"` after its
choices — with `checked by f` after that — for a row that is a typed field with those choices
as presets. A body whose WGSL depends on an option is `varying(|node, ctx| …)` instead of a
string; `ctx.option` is how it asks. `wgsl_utils: [...]` names the module-scope WGSL
functions the bodies call — a noise gradient, a hash — and they reach `NodeDef::wgsl_utils`,
which the compiler emits once into a shader that touches such a node and never into one that
does not.

`timing: Timing::periodic(0.5),` after `width` and before `inputs:` makes the node one
that moves with time, and reaches `NodeDef::timing` — [Timing](#timing); `timing_xy:` is the
same on two axes. The node writes no time row itself: the macro puts Time, Speed and Offset
after the `inputs:` list and before an optional `after_time:` list, and the Timing heading
and its mode after the options. A body reads where the node is through the Time hole and
Offset's, by the prelude's helper for its kind of period: `time_periodic({clock},
{phaseOffset})` is the cycle on a periodic node, `time_repeat({clock}, N, {phaseOffset})` its
time round a period `N`, `time_cells({clock}, N, {phaseOffset})` the lattice cell it is in
round `N` and the fraction into it, and `time_unbounded({clock}, {phaseOffset})` its time on a
line. The
arm adds no `cpu` half and no output: the Time hole is a count the synth writes each tick,
and a body never reads Speed.

Every definition also names a `Category`, which `NodeDef::EMPTY` supplies a default for and
`every_node_declares_a_category` insists is a real one. The Nodes menu is `Category::ALL`
crossed with `REGISTRY`, so a new node appears in it by existing — silvia keeps a list of
slugs beside its menu, and that list is the one place a new node there has to be added twice.
The one thing a new node needs outside its definition is a row in `nodes/words.rs`, the ordinary
words the browser finds it by; a registry test fails without it.

A definition may also carry `hidden` controls: inputs with **no port and no row**, stored on
the node, saved and undoable like any control, and edited somewhere other than a row of the
node's body. An audio source's band center and Q are the case they exist for — the handle on
the scope edits them — and a number a node draws in a region of its own is the same thing:
`cosinegradient`'s twelve coefficients and `euclideanrhythm`'s twelve lane numbers are hidden
controls laid out by [a region](ui.md), each cell the same inset s-number a row would have
carried. A hidden control is still a control everywhere else: the compiler resolves one to
the same `u.u_control_…` uniform, the loader seats it by key, the command bus writes it,
`capped_by` moves its range, and MIDI binds it under the same `{node, key}` a port's control
has. A node that sounds reads its own as it reads its inputs (`Setup::hidden`): sixteen for each pad of a
`drumsampler`, three and more for each drum of an `analogkit`, and all that a `polymini`'s or a `computerbass`' sound is made of. A definition's `unbindable` names the controls MIDI does not bind — an Output's render
numbers — and a registry test holds each to being a control of its node, as one holds that a
hidden control has no port.

A node that computes something outside a shader adds a `cpu` half — see [CPU
nodes](#cpu-nodes), and [cpu.md](cpu.md) for the whole model — and everything else about it
stays data.

Why data and not a trait: a node with several outputs is several `OutputDef`s, each carrying
its own generator, rather than one method dispatching on a port key. **Adding an output
without a generator is then a compile error** instead of a runtime panic on the day someone
connects it. 36 of silvia's 146 nodes have two or more generators and `math.js` has 14, so
that dispatch would not have been an edge case.

The registry is `&'static [&'static NodeDef]`. No trait objects, no vtables.

## Outputs are ports, and a node has as many as it declares

A `VaryingColor` output is an **expression**. `OutputKind::Shader` inlines one into the
consumer's module; `OutputKind::Texture` samples a frame the node's `tick` published. Nothing
limits how many of either a node declares, and `video` has two textures — its picture and its
oscilloscope — beside three uniform numbers, three lists and three actions.

**Every one of them is addressed by its port.** `publish_frame` takes a port key, `App::frames`
and `FrameJob::sources` are keyed by `PortRef`, and the renderer's upload and uniform map are
too, so two textures on one node are two uniforms sampling two frames. Three tests pin it —
`tests/compile.rs` for the naming, `tests/video.rs` for the publish, and `tests/gpu_upload.rs`
for the two textures actually reaching the GPU.

## The generator contract

A generator is `fn(node, ctx, func) -> String`, and it **returns only the function's body**, in
WGSL. The signature is derived from the port's `PortType`:

- `PortType::VaryingNumber` → `fn name(uv: vec2f) -> f32`
- `PortType::VaryingColor` → `fn name(uv: vec2f) -> vec4f`
- `PortType::Solid` → `fn name(p: vec3f) -> vec4f`, twice: see [Solids](#solids)
- `PortType::UniformNumber` → no function. The output carries `no_wgsl`, and the compiler
  resolves the port to a uniform before it could ever call it. `Action` is the same, and never
  reaches the compiler at all.

A measurement is `fn name(p: vec2f)`, and its body may also write to the tap buffer, `tap`, at
the offset `ctx.tap_slot` returned; the buffer is declared only in a shader with at least one
slot. Its coordinate is `p`, the point `fs_main` handed it, and not `uv`.

`f32` and `vec4f` are the only two *function* shapes there are — across all 201 generator
functions in silvia there are no others. Deriving the signature means the declared port type
and the emitted return type cannot disagree.

`ctx.input(node, key, uv)` returns the expression to splice in. What comes back may be a
function call, a uniform, a prelude global, or a fallback, and the node neither knows nor
cares: all four are valid WGSL of the right type. **That interpolation site is the
abstraction boundary, and it is one character wide.**

## WGSL

The renderer draws WGSL, wgpu's own language, which naga validates and writes out as MSL
on Metal, SPIR-V on Vulkan and HLSL on Direct3D 12 with nothing between ([proposals/shader-path.md](../proposals/shader-path.md)).
The compiler's entry points are `compile::wgsl::build` for an Output, `build_probe` for the
cost probe, `build_pass` for a workspace's
[pass](rendering.md#the-workspace-pass) — its measurements and its thumbnails — and
`build_measure` for one node's measurement alone; each returns a `Shader` whose module holds
both entry points. An output nobody has written a body
for gets `no_wgsl`: a magenta (or zero) placeholder and a `Diagnostic::Untranslated`, so the
module still validates.

**A chain is followed 300 nodes up** (`compile::MOST_NESTED`). Each node's function is written
from inside its consumer's, one call deeper, and a longer chain would run the thread out of
stack and end the program. The node past the limit reads as nothing connected, and the Output's
row in the Status box says which.

**The function** is `fn name(uv: vec2f) -> vec4f` for a color and `-> f32` for a number,
`fn name(p: vec3f) -> vec4f` for a solid, and a measurement is `fn name(p: vec2f)`. A parameter is immutable: a body that moves its
coordinate declares `var st = uv;` first.

**What `ctx` hands back.** Every uniform is a member of the module's one struct `u` —
`u.u_control_perlin3_scale`, `u.u_opt_mix1_method` (an `i32`) and
`u.u_float_autoexposure2_gain` — and the fallbacks are
`defaultUvMap(uv)`, `0.0` and `vec4f(0.0)`. The compiler writes the struct, the bindings and
`fs_main`; `compile::wgsl::uniform_layout` and `bindings` tell the renderer where each one is,
from the `Shader` alone.

**A texture** is two names: `ctx.texture_uniform(node, port)` is a `texture_2d<f32>`, and
`ctx.sampler(node, port)` is the one of four shared samplers that port's `wrap` and `filter`
pick. **Sample with `textureSampleLevel(tex, sampler, t, 0.0)`, always.** `textureSample`
takes implicit derivatives, which WGSL allows only in uniform control flow; naga does not
check that, and a driver answers garbage outside it. No texture here has mip levels, so level
0 is the whole picture. `textureSize(t, 0)` in a silvia body is
`vec2f(textureDimensions(t))`, `texelFetch(t, p, 0)` is `textureLoad(t, p, 0)`.

**The tap buffer** is `tap: array<atomic<u32>>` at binding 1, and every access to it is atomic:
`atomicAdd(&tap[i], v)`, `atomicMax`, `atomicMin`, a write is `atomicStore(&tap[i], v)`.
A float's bits are `bitcast<u32>(x)`. `tap::stats_wgsl` and `tap::color_wgsl` are the
shared measurements, and the probe's counting is the compiler's.

**A helper** in `wgsl_utils` is a module-scope function, and WGSL has no overloading: a helper
that wants two types is two names (`mod289_v3`, `mod289_v4`), and a name is unique across the
whole registry, which `every_wgsl_util_name_is_unique` checks by parsing every util into one
module. The prelude, `compile/prelude.wgsl`, has `PI`, `floor_mod` (and `floor_mod2`, `3`,
`4`), `count_mod` for which of `n` a whole number is, counted round (`floor_mod(n, n)` is `n` on a
GPU that divides by a rounded `1 / n`), `whole_mod` for a clock's whole part (in integers, which Metal's fast math cannot fold into
the fraction added after it), the time helpers and `WHOLE_WRAP` ([Timing](#timing)), `hash2`,
`hsv2rgb2`, `defaultUvMap` and the vertex stage.

**Every loop in the library** is a `for` over an integer counter that ends within a constant
number of iterations: a literal bound, or an option's value the generator writes in as one,
with a `break` for a count that is a field — the fractal noise's `for (var i = 0; i < 8;
i++) { if (i >= octaves) { break; } … }`. `lyapunov` has no count to read: its exponent runs a
fixed ten, `fractals::ITERATIONS`, with no control, port or option to change it (see
[decisions.md](decisions.md#a-number-stays-varying)). No node writes a `loop {}` or a `while`, and no test holds
either claim. naga adds a counter to every loop it translates, and its cost falls on nodes
that run many iterations per pixel; [loop-bounding.md](loop-bounding.md) lists every loop,
the three that end by a clamp or a direction of travel rather than a literal, and what a loop
costs.

**Porting a silvia node.** silvia's shaders are GLSL, and these are the translations that
bite:

| silvia's GLSL | WGSL |
| --- | --- |
| `float`, `int`, `uint`, `vec2`…`vec4`, `ivec2`, `uvec2` | `f32`, `i32`, `u32`, `vec2f`…`vec4f`, `vec2i`, `vec2u` |
| `float x = …;` | `let x = …;`, or `var x = …;` if it is assigned again |
| a global `float g;` | `var<private> g: f32;` |
| `mod(x, y)` | `floor_mod(x, y)`, never `%`: WGSL's `%` truncates and differs for negatives |
| `atan(y, x)` | `atan2(y, x)` |
| `c ? a : b` | `select(b, a, c)`, which evaluates both; an `if` where one side writes or costs |
| `x * i` with `float x`, `int i` | `x * f32(i)`: no implicit conversion, except a literal |
| `clamp(v, 0.0, 1.0)`, `max(v, 0.0)`, `pow(v, 2.2)`, `step(0.5, v)`, `smoothstep(0.0, 1.0, v)` on a vector | splat the scalar, `clamp(v, vec3f(0.0), vec3f(1.0))`; `mix(a, b, t)`, `v * s` and `v + s` need none |
| `c.rgb = x;` | `c = vec4f(x, c.a);` — a single component, `c.r = …`, is fine |
| `a == b` on two vectors, as a `bool` | `all(a == b)` |
| `float k[3] = float[](…)` | `var k = array<f32, 3>(…)` |
| an `out` parameter | a returned struct |
| `for (int i = 0; i < n; i++)` | `for (var i = 0; i < n; i++)` |
| `if (x) y();` | `if (x) { y(); }` — a brace is required even for one statement |
| `<<`, `>>` chained, or mixed with `&`/`|` unparenthesized | each shift its own parenthesized step, and the shift amount a `u32`: `((by & 2) >> 1u) << 3u` |
| `c.rgb *= x;` | rebuilt like a plain swizzle assignment: `c = vec4f(c.rgb * x, c.a);` |
| `smoothstep(e0, e1, x)` with `e0 > e1` | undefined in MSL, and naga neither warns nor rewrites it: `1.0 - smoothstep(e1, e0, x)`, the same curve with the edges back in order |
| `floatBitsToUint(x)` | `bitcast<u32>(x)` |
| a name WGSL reserves: `mod`, `filter`, `common`, `target`, `smooth`, `type`, `self`, `set`, `match` | another name |
| a local named `u` | shadows `u`, the module's uniform struct instance, so every `u.u_…` read after it silently reads the wrong thing and nothing catches it — never name a local `u` |
| a helper inside a `node!` body named `wgsl_common` | collides with the `fn wgsl_common` the macro itself defines and shadows it — pick another name |

Constant expressions are evaluated when the module is parsed, and one that overflows is an
error; a run-time `u32` sum still wraps, which a tap's carry relies on. `fs_main` builds `uv`
from `@builtin(position)` with no flip, so row 0 of an Output's texture is the bottom of its
picture, and a CPU source's `1.0 - …` on `v` reads its top-first bytes the right way up.

`tests/shader_targets.rs` is the gate: every module — each node unconnected and connected,
each probe, every code option's every choice — is parsed, validated with the capabilities
wgpu gives a plain device, and written as MSL, SPIR-V and HLSL, and its struct and bindings are held
to `uniform_layout` and `bindings`; it refuses `textureSample(`, `dpdx`, `dpdy` and `fwidth`
outright, and a local named `u` outside the module's own `var<uniform> u: Uniforms;`.
`tests/compile.rs` snapshots every node as `wgsl_{group}_{slug}_{wiring}`; a new node's first
run writes none of them, so `INSTA_FORCE_PASS=1 cargo test --test compile` then
`cargo insta accept` takes every new snapshot in one pass rather than one prompt apiece.
The renderer's own stages and `slimemold`'s, `fluid`'s and `particles`' kernels are WGSL too:
a kernel's barrier is `workgroupBarrier()`, its shared memory `var<workgroup>`, an `r32f` layer
is `texture_storage_2d<r32float, read_write>`, a `Half` pair is read as a `texture_2d<f32>` and
written as `texture_storage_2d<rgba16float, write>`, the arrivals are `array<atomic<u32>>`, and
a drawing kernel is a `vs_main` and an `fs_main` reading the agents as `var<storage, read>`.

## Input fallbacks

`Control` says what an input falls back to when nothing is connected:

| Variant | Unconnected behavior |
| --- | --- |
| `None` | `defaultUvMap(uv)` for a color, `0.0` for a number |
| `Number { default, min, max, step, unit, log }` | a `float` uniform, and an s-number control on the node |
| `Color { default: "#rrggbbaa" }` | a `vec4` uniform, and an s-color swatch |
| `Press` | on an `Action` input only: a momentary button in the row, reported as a level — see [cpu.md](cpu.md#the-event-half) |

`Control::num`, `Control::num_log` and `Control::color` are `const` constructors for these,
and are what a node file uses — the struct literals are for matching. `num_log` scrubs in log
space, which a range spanning decades — a zoom of 0.01 to 100 — needs, or a linear drag
spends its whole travel below 1.

`Control::num_capped` is a fourth: a number whose **top end is another input's value**. The
command bus writes the named control's number into this control's own `ControlRange` and
refits the value, inside the same command, so a kaleidoscope's Source Segment stops at the
segment count and comes down with it. It follows the control, not the port — a cable into the
capping input leaves the range alone. `kaleidoscope`'s `sourceSegment` is the one there is,
and `nodes::capped_ranges` is where the question is answered.

A typed value with its own row and no port — Lyapunov's `sequence` — is not a `Control`
variant: it is an `OptionDef` with `placeholder` set, below.

## A number stays varying

An input on a GPU node is a `VaryingNumber`, whether it is a strength, a radius, a seed or
a count of segments: a count that varies across the frame is a picture a person makes on
purpose. A `UniformNumber` input on a GPU node is the exception, kept for Time — one moment
per node, which the CPU reads as well ([Timing](#timing)) — and Speed, its rate — for a whole
number the node's cycle is built on, Rotozoom's Turns, which as a field would stop the node
coming back every cycle, and for an input the node could publish a uniform of its own from,
and weighed even then. A CPU node's inputs are uniforms by construction. See
[decisions.md](decisions.md#a-number-stays-varying).

## A node's own values

A node instance keeps three kinds of state. What separates them is who draws them.

| | stored under | drawn by | example |
| --- | --- | --- | --- |
| `controls` | an input port's name | the port's `Control` | a frequency knob |
| `options` | an `OptionDef`'s name | one piece of shared code, for every node | a blend-mode select |
| `values` | a `ValueDef`'s name, or the input a range narrows | the node's own `ValueKind` | a note's text, an `automation`'s recording, a `stepsequencer`'s pattern |

**An option is portable.** Its row is drawn by code that never learns which node it belongs
to. That code knows four shapes: a select, a file button, a tick, a one-line field. So a node
can declare a choice and get a row for free, without anyone writing drawing code for it.

**A value is drawn by the node's own code**, so the list of shapes stays open. There are
six: `Text`, a box of prose, a note's or a [text input](#text)'s; `Formula`, a box of arithmetic ([below](#formulas)); `Points`, a curve a hand performed — `{ time, value }` each,
with the ends it is drawn against on the declaration; `Cells`, a grid of `lanes` by
`steps` a hand lights one cell at a time — `stepsequencer`'s pattern, stored as one string a
lane, `x` for a lit cell and `.` for an unlit one, the notation every rhythm table uses, so the
`.ssw` reads as the pattern it plays, a lane shorter than the grid or any character but `x` is
unlit, and a new node holds no value at all, which is every cell dark; and `Painting`, a
picture a hand painted — RGBA8 pixels behind an `Arc` in memory, and in the `.ssw` the
reference to a PNG the project's save writes into `assets/`, named by its content (see
[decisions.md](decisions.md#a-painting-is-saved-with-the-project)); and `Numbers`, the List
node's bars, each its share of the way from the node's Min to its Max, `0` to `1`, so moving
Min or Max rescales what was drawn rather than rewriting it, and a bar past the stored ones is
at Min. A pad, a step grid and a paint surface arrive with the rest of the node-body controls.

A value is a row of the node unless its kind takes none: `Points`, `Cells`, `Painting` and
`Numbers` are drawn in one of the node's own regions instead — the ordered list in
`NodeDef::regions` — because a curve, a grid, a picture and a row of bars want the width of
the body, and `ValueDef::rows`
returning zero is what says so. The region reads the saved value straight off the `Node`, so a
patch just opened draws its performance, its pattern or its picture before anything has ticked.
A region that edits one sends `RegionEvent::Value`, which is the `SetValue` a click is: one
step back.

A value the *tick* writes goes through `TickContext::write_value`, which is
`write_control`'s sibling and takes the same seam: the synth's graph now, the document through
the command bus a frame later. `automation` writes its recording that way when the recording
stops, which is one step of the undo history per performance.

There is one rule a `ValueKind` may not break: it cannot make `ui/` special-case a particular
node. The kind *is* what `ui/` draws from. That is what keeps node-specific drawing out of a
module every node shares.

A control's range on one particular node is also a value. It is stored under the name of the
input it narrows, not under a `ValueDef`, because every number control can have one and there
is nothing for a node to declare. A registry test stops a node declaring a value with the same
name as one of its own ports, which is the only way those two could collide.

**A formula is the one value that reaches a shader**, so it does not go in by `SetValue`:
`Command::SetFormula` carries the text, reads it, and marks the Outputs downstream only where
the code changed.

None of the three is ever a step away from being saved. All three are document data: undoable,
and written into the `.ssw`.

## Formulas

`formula` gives numbers from arithmetic typed on it, and `colorformula` a picture. The language
is `src/formula/`: `parse` reads the text into a `Program`, a list of steps over numbered values,
and the program is run on the CPU by `Program::eval` and written as WGSL by `Program::wgsl`.

**Nothing typed reaches a shader as text.** A name is looked up, a typed number becomes a
uniform (`UniformProvider::Formula`), and the WGSL is written from the steps, so a workspace from
a stranger can do arithmetic and nothing else. The caps are in `formula/mod.rs`, checked as the
text is read: 8,000 letters, brackets 48 deep, 4,000 steps, 20,000 steps a pixel with the loops
turned, 64 picture reads a pixel, 256 numbers, loops 3 deep. They bound one node. A picture read
runs whatever draws that picture, so nodes that read many times each multiply when they are
chained, as two Blurs do; an Output between them stops it.

**The lines.** `r = length(x, y)` names a value for the lines after it, a name may be given a new
value, and the last line is the result. A line ends at its end or at a `;`, and goes on past it
inside brackets or after a sign. `//` starts a remark. Upper and lower case are one. The signs,
loosest first: `or`, `and`, `not`, comparisons, `+ -`, `* / %`, a leading `-`, `^`. A comparison
is 1 or 0, equal is within 10⁻⁵, and anything further from 0 than that is true.

**The values** are numbers, points and colors. `(x, y)` is a point, with `.x` and `.y`; it goes
wherever a function wants a place, and arithmetic does both halves. In Color Formula three or four
numbers in brackets are a color, as `rgb` of them is. A color has `.r`, `.g`, `.b`
and `.a`. The names that hold something from the start are `a` to `d`, `x` and `y` in worldspace,
`radius`, `angle` (radians, 0 to `tau`, anticlockwise from the right), `pi`, `tau`, and in the
Formula node `item` and `items`. Angles in functions are radians. `formula::words` is the list of
functions, which the node's Functions button shows with a few whole formulas to start from
(`words::RECIPES`); a test compiles every one as it is written.

**No answer is 0**, on both sides alike: dividing by less than 10⁻⁹, a remainder over less than
10⁻⁵, the root or logarithm of a negative, a negative to a fraction, zero to a negative. Nothing
is ever infinite: inputs, places and pictures are held to ±10⁹, the parser knows how large each
value can get and puts in a clamp only where a product could pass an `f32`, and a color goes out
within ±10,000, which a 16-bit texture holds.

**There is no time and no memory.** A clock is a cable: a gear's Phase into A. Typing `t` or
`time` says so. What a formula gives is a function of what is cabled in, so feedback stays with
an Output's Frame Out, an accumulator with the nodes that are one, and a value carried from the
frame before with a [Last Frame](#last-frame) cabled from an output back into an input.

**A list goes in as into any dual node** ([below](#dual-outputs)): the formula runs once an item,
`item` counts them from 0 and `items` is how many. `before(r, 0)` is what `r` came to on the item
before, and 0 on the first: a running sum, a walk. It carries nothing to the next frame, so the
list out is a function of the list in. There is no reading another item by number; Get and
Lookup do that.

**`sum(i, 1, 8, ...)`**, `average` and `product` run their last part once for each whole `i`.
Typed ends are part of the code and the loop is exactly that long. Ends that are worked out are a
loop of at most 64 turns.

**A color is premultiplied**, and arithmetic is written for that once, in the parser: a number
acts on the color and leaves its alpha, so `c * 0.9` darkens and does not fade; adding two colors
keeps the larger alpha; multiplying two multiplies theirs; `mix` and `average` blend all four; and
a power, a floor or `.r` reads the color as seen. A number where a color goes is an opaque gray.

**`pic1(x, y)`** reads a picture anywhere, as often as the formula likes and at a place another
read gave. Past its edge a texture mirrors, and `pic1(x, y, wrap)` or `clamp` tile or hold it by
its own frame (`CompileContext::frame_aspect`).

**`pixel1(x, y)`** is the one pixel the place is in, to the bit, where `pic1` between two pixels is a
blend of them. It mirrors, wraps and clamps by the same word and counts toward the same 64 reads.
**`px1`** to `px4` are how wide a picture's pixels are, so `pixel1(x + px1, y)` is the pixel to the
right, `floor(x / px1)` tells the columns apart, and a formula that steps by `px1` follows the
picture's size. The pixels are the picture's own, not those of the Output being drawn: at twice
the size each is a block of four, and at half the size one of each four is drawn, always the same one.

It is the place that is moved, to the middle of its pixel, before the picture is asked: whatever is
cabled in is a function of a place, and a texture read at the middle of a pixel blends in none
of its neighbors. So it works through any node that leaves a picture where it was, an Edge
Detection or a Color Shift, by the same walk that finds the frame (`CompileContext::frame_size`).
**A picture with no pixels of its own**, a pattern, or anything a transform has moved, is read at the
place asked for, as `pic1` reads it, and its `px1` is one line of 720 (`nodes::REFERENCE_HEIGHT`).
Smoothing a transform does inside itself stays: cable the Output's Frame Out straight in and move
the place in the formula instead.

**The program that runs is the last that was one.** `graph::Value::Formula` holds the text as
typed, that program, and what is wrong with the text if anything is. A file holds the text alone
while the two agree and `{ text, runs }` where they do not, so a workspace saved in the middle of a line opens
with its picture. A formula that reads `x` or `y` is a field, and where the cables around its
node do not allow one (a list comes in, or what it feeds takes one number a frame) it waits in
the same way, and `Graph::settle_formulas` takes it up when they do.

**Changing a number links nothing.** The code's print leaves the numbers out, so the module is the
same to the letter. An edit that does change the code links beside the shader that is drawing, and
that one goes on reading its own numbers, not the new formula's (`synth::formulas`).

## Option kinds

`OptionDef::kind` says what changing an option costs, and it is the only thing that separates
the four. It is the [recompile boundary](architecture.md#the-recompile-boundary) applied to
options: an option that does not change the emitted WGSL has no business paying for a rebuild.

| Kind | Read by | A change costs |
| --- | --- | --- |
| `Code` | the generator, through `ctx.option` | **a shader rebuild** — the choice is baked into the emitted WGSL |
| `Uniform` | the shader, through `ctx.option_uniform` | one `i32` in the uniform buffer: the index of the chosen value among `choices` |
| `Asset` | the renderer, as a texture to bind | nothing in the shader |
| `Runtime` | the node's `tick`, or the renderer | nothing in the shader; it lands on the next frame |
| `Presentation` | only the canvas | nothing at all |

`Code` is the default and most options are one. **`Uniform` pays the cost the other way**:
every branch is in the compiled program whether it runs or not, and the driver allocates
registers for the worst of them. So it is right where a rebuild is the thing that must not
happen — a crossfade method changed in the middle of a set, a tap's `jitter` turned on while
it is reading — and wrong for a choice that
changes the shape of the code rather than one term in it. A `Code` option with cheap,
similar branches is the case that can go either way, and the question to ask is whether
anybody changes it while the picture is live.

An **`Asset`** carries no `choices`: it holds a path into the project, the canvas offers a
file button instead of a select, `accepts` says which files, and `every_node_compiles_on_the_gpu`
treats it as one value. It is how a node names a file. `video`'s `file` is the one there is.

A `Code` option's row may also be **free text** rather than a closed list, when
`OptionDef::placeholder` is `Some`: the canvas draws an always-open field instead of a select,
its `choices` offered as presets a person can still type rather than the only values
`option_is_valid` accepts, and `validate` — a plain `fn(&str) -> bool` — says what the row's
border reads while what is typed would otherwise silently compile as the default.
`lyapunov`'s `sequence` is the one there is: `parse_sequence` already accepts any string its
grammar describes, so the option needed a field, not a new kind — the cost of changing it is
still `Code`, only how a person reaches a value differs. See
[decisions.md](decisions.md#a-free-text-option-not-a-new-control) for why this is an
`OptionDef` field and not a `Control` variant.

A **`Runtime`** option is read while running rather than while compiling: a camera's device
and a clip's loop are read by `tick`, and an Output's resolution is read into every frame's
job, from which the renderer resizes while keeping the program. That resolution, and the Text
node's Texture Size, set `OptionDef::resolution`: any `WIDTHxHEIGHT` from 16 to 16384 a side,
drawn as the [resolution picker](ui.md#options-and-the-file-button) rather than a select,
`nodes::output::read_resolution` the one reading of it. An Output's default is 1280x720
(`output::DEFAULT_RESOLUTION`), and a new one — from the Nodes menu, the browser, a dropped
cable or a new video workspace — is made at the size Preferences ▸ Editing names instead, where
one is named: the app writes it over the default as the node is added, through what an edit
reads from outside the document (`app::document::Env`), so `nodes/` reads no preference. An
Output already made and every file opened keep the size they hold. A node whose outputs are all
`UniformNumber` or `Action` — `mastergear`, `counter` — emits no WGSL at all, which puts every
option it has here.

A **`Presentation`** option reaches no shader at all — `audio_ports::SHOW`, how much of an
audio node to draw — and gets the same answer `SetCollapsed` does: the ports and the cables
are untouched, so the shader that was running still describes the graph.

**Both directions are asserted, in `tests/compile.rs`.** A `Code` option whose choices all
generate identical WGSL fails `every_code_option_changes_the_shader` — it is a driver recompile
mid-set for nothing, and wants another kind. An option outside `Code` whose value *does* reach
the WGSL fails `no_option_outside_code_reaches_the_shader` — that one is a correctness bug
rather than a slow one, because nothing rebuilds and the running shader would describe a graph
that no longer exists. That second law is why `Code` stays the default: the safe mistake is
the slow one.

Registry tests hold each kind to its shape: an `Asset` has no choices, everything else has
them, and every option that has choices has its default among them — a `Uniform` doubly so,
because `index_of` falls back to the default's index and a default that is not a choice would
silently read as zero.

An option may also name an input that answers its question better than it does, in
`OptionDef::overridden_by`. While something is connected to that input the generator reads
the cable and not the choice, and the canvas draws the select **disabled**, showing the
input's label in place of the chosen value. It is a field rather than a case in the canvas,
so `ui/` draws the state without knowing which node it belongs to, and a registry test holds
the key to a real input of the same node. `tap.measure` is the one that has it.

`OptionDef::switch` draws the choices side by side with the chosen one lit, for two or three short
ones. Color Range's Keep is one.

## Timing

There is one clock, the transport's playhead in seconds ([cpu.md](cpu.md#the-transport)).
A node that moves with time says so once, in **`NodeDef::timing: Option<nodes::Timing>`**,
and `nodes::timing` — whose module doc is the one place these rules are written beside the
code — expands everything else from that declaration: its time rows, its heading, its mode,
the WGSL it reads them through, what a CPU node reads, and what the loop arithmetic reads.

**A `Timing`** is the node's pace, whether a new one stands still, its period and its axes.
`pace` is how many of its own cycles one second is, at a Speed of 1 in Free mode and on
ambient time in Loop mode; `still` starts a new node's Speed at 0, as silvia keeps it still;
`period: fn(&Node) -> Option<f64>` is
how long its picture takes to come back in its own cycles by what its options and controls
say — one for a periodic node, a noise's Repeat, a fraction of a cycle where a setting brings
the picture back sooner, `None` for a picture that never repeats; and `axes` is one, or X and
Y on Shaky Cam, whose Y keeps a pace and a period of its own (`pace_y`, `period_y`, read
through `Timing::pace_of` and `Timing::period_of`); and `clip` marks a node whose pace is one
play over a length it reads off its own file, a clip's or a GIF's, which the graph does not
hold. `Timing::periodic(pace)` is a periodic node, `Timing::repeating(pace, period)` one with
a period of its own, `.still()` one that stands still when new, `.xy()` a second axis,
`.y(pace, period)` a second axis with its own cycle, and `.clip()` a pace by a length of its
own.

**One cycle is the least the node comes back after as it opens**, at its defaults, so a gear's
turn, the loop meter and the picture agree: Rotozoom's and Shaky Cam's X's 20π of silvia's
time, Shaky Cam's Y a quarter of that, the tunnel's flight of 64 units. **A period is the
least the picture comes back after, or none is claimed**, and a setting can shorten it to a
fraction of a cycle: a coefficient at zero stills the waves it scales and what still moves
comes back sooner — Rotozoom with its cosines off and an even Turns every half cycle, Shaky
Cam's X with its cosine off every tenth — and a straight tunnel, Twist at zero, every eighth
under Mirror. A period reads the node's controls, which keep the knob a cable has replaced, so
`nodes::timing::period_in` takes every cabled control off the node first and a period reads a
missing control as any value it could be: the period every value shares, the cycle on each of
these.

**Two modes, so the first time row means one thing at a time.** The option `clockMode`
(`nodes::timing::MODE`), values `free` and `loop`, shown "Free" and "Loop", default `free`:

- **Free** — the row is **Speed** (key `speed`, `nodes::timing::SPEED`): a uniform number with
  a knob and a port, −4 to 4, a multiple of the node's pace. 1 is its normal pace, 0 stands
  still, negative runs backwards. Its knob starts at 1, so a new one moves as silvia's does,
  and at 0 on a `still` one that silvia keeps still. The
  synth integrates it against the transport's advance — the same advance a gear integrates,
  never a frame's raw `dt` — into the node's own playhead in `f64`, one per axis
  (`nodes::timing::Pace`), and publishes `playhead × pace` under the Time key. So it pauses
  with the show, follows a seek by `speed × the jump`, wakes from a closed tab having moved by
  the gap, and is born where the playhead puts it, `speed × playhead`, as a Master Gear is: at
  Speed 1 it reads exactly what Loop mode's ambient reading does, and a render, which starts
  every playhead again, is deterministic. A knob turned glides to its new value over 50 ms in
  closed form, so a stepped knob bends the motion rather than kinking it and lands on the same
  phase at 30, 60 or 144 frames a second. A cable into Speed — an LFO, an envelope — changes
  how fast the node runs, not where it is.
- **Loop** — the row is **Time** (key `clock`, `nodes::TIME`): a port with **no knob**, in
  the node's own cycles. Unplugged it is ambient time, `playhead × pace`, so every node in
  Loop mode moves with the show, a `still` one too. Plugged, whatever
  arrives **replaces** it — usually a gear's Cycles, which drives the node exactly and closes
  a loop to the bit. Time is one moment per node, which the CPU reads as well as the shader,
  so a field cabled into it is an ordinary type mismatch. Where Speed's knob stands in Free
  mode, the row carries a **loop meter**: the node's period cut into its cycles and filled by
  how far through it the node's Time is, `3/4` in its middle, or on a picture that never comes
  back the cycle it is in with its right end open (`nodes::timing::Progress`,
  [ui.md](ui.md#the-loop-meter)).

**Time reads a count whole.** In both modes the synth publishes where the node is under the
Time key, `u_count_{slug}{id}_clock`. Whatever arrives there — a gear's Cycles, the Time
node's Seconds, the ambient reading, a free-running playhead, a Phase, an oscillator, a Math
node's arithmetic on a count — is an `f64` on the CPU, which a CPU node reads as it is and a
shader as its whole part and its fraction ([cpu.md](cpu.md#the-shader-boundary)), so a Time is
as precise a million cycles on as at the first. A CPU node's own reading, with nothing cabled
in, is published under its Time key by `TickContext::cycle`, before its Offset and at a clip's
own rate, for the loop meter to read. A body never reads Speed.

**Switching mode** puts one row away and shows the other in place, at the same height, so the
node does not grow or shrink. The cable in the row that goes away is dropped by the same
step (`Graph::drop_inactive`, from `SetOption`), one undo: a gear's Cycles, a growing count,
left in a Speed would race off as a rate. A cable can never land on the row a mode puts away
(`nodes::timing::is_inactive`, which `Graph::can_connect` refuses as `ConnectError::Inactive`),
from a hand or from a file.

**Offset** (key `phaseOffset`, `nodes::timing::OFFSET`) is in the node's own cycles — 1 is one
cycle, or one unit on a node whose picture never repeats — from a knob at zero that adds
nothing, and it is **added** in both modes: to Time in Loop mode, to the node's own playhead in
Free mode. On a node that draws it is a varying number, so a field makes a ripple with one
cable: a radial into Offset spreads the picture outward as rings. On a CPU node, whose tick has
no pixel, it is a uniform number.

**Its knob reaches one whole period either way**, `−P` to `P`, by the period `P` the node's
options give it now (`Timing::period`, read by `nodes::timing::range`, which
`nodes::control_range` asks): −1 to 1 on a periodic node, −4 to 4 on a Perlin at Repeat 4 and
−16 to 16 at 16, a quarter either way on the tunnel's Helix, a sequencer's bars where its
lanes' figures come round together, and −1 to 1 where the picture never comes back — Repeat
Never, Depth Wrap None, a clip on Hold, the oscillator's Noise. The range follows the options live, with nothing stored on the node, so
the range editor's Default column says it too and a hand's own range, once set, stays where it
was put. Its step is the finest of 0.001, 0.01, 0.1 and 1 that is at least a thousandth of `P`,
so a drag across ±1 and one across ±64 are about as long. **An edit that shrinks the period**
— a Repeat lowered, a depth wrap turned off, a lane shortened — takes a stored Offset round the
new period in the same undo step (`nodes::timing::fit_offsets`), keeping its sign: 10 at
Repeat 16 is 2 at Repeat 4, which draws the same picture; with no period left it is clamped to
one cycle either way, since nothing else draws the same. A value typed or loaded outside the
range is clamped, as every control's is. A field cabled into Offset is added as it arrives,
whatever the knob's range.

The time rows are adjacent — Time, Speed, Offset, one of the first two shown — folded under a
**Timing** heading (`nodes::timing::HEADING`, key `timing`) that starts closed, with the mode
as two segments, Free and Loop, at the right end of its bar, drawn whether the heading is open
or closed ([ui.md](ui.md#options-and-the-file-button) has the bar).

**What a body reads.** One prelude helper per kind of period, each taking the Time count and
Offset: `time_periodic` for a node that comes back every cycle, the fraction plus Offset;
`time_repeat(time, n, offset)` for one that comes back every `n`, the whole part reduced by
`n`, then the fraction, then Offset; `time_cells(time, n, offset)` for one on a lattice,
`vec2f(cell, fraction)`, the whole cell Time plus Offset is in, taken round `n`, and how far
into it, the two never added, so the fraction is as fine ten thousand cells on as in the
first; and `time_unbounded` for one that never does, the whole count plus Offset, an `f32`
that resolves 2⁻⁸ of a cycle where the whole part wraps and jumps there. A noise at Repeat
Never is `time_cells` round `WHOLE_WRAP`, the prelude's `phasor::WHOLE_WRAP`; the tunnel is
`time_periodic`, a cycle a flight of 64 units. The body
takes the result round its own period where it needs to.

**The pace is silvia's default speed** in the node's own cycles, so a node dropped in moves as
silvia's does, and it is the pace in both modes: Free at Speed 1, and Loop with nothing in its
Time. Where silvia's period was 20π it is rounded to whole seconds, which is under 5% off.
Where silvia is still at its default, the node is `still`: its Speed starts at 0, so a new one
sits still in Free mode, and its pace is one chosen to look natural.

| node | one cycle, or one unit | pace: Free at Speed 1, Loop on ambient time | Speed starts | the body takes Time round |
| --- | --- | --- | --- | --- |
| `mandelbrot`, `juliaset` | one drift of the Map orbit | 0.5 | 1 | 1 |
| `cosinegradient` | one shift of the palette | 0.1: a shift every 10 s | 0 | 1 |
| `rotozoom` | silvia's 20π super-cycle: one set of zoom waves | 1/60 | 1 | 1 |
| `shakycam` | X: the 20π super-cycle; Y: a quarter of it, where its two waves line up | 1/60 on X, 1/15 on Y | 1, per axis | 1 |
| `geissflow` | the 20π flow cycle | 1/160 | 1 | 1 |
| `perlin` | a lattice cell along the time axis | 0.5 | 1 | `N` under Repeat, else nothing: back 80640 on, past forty minutes at Speed 4 |
| `simplex`, `fractal`, `domainwarp` | a lattice cell | 0.5 cells a second | 0 | `N` under Repeat, else nothing: back 80640 on, past forty minutes at Speed 4 |
| `static` | a roll | 6 rolls a second | 0 | `N` under Repeat, else nothing: back 80640 on, past forty minutes at Speed 4 |
| `tunnel3d` | a flight of 64 units of camera depth | 1/128 | 1 | 1 while the depth wraps, else its input's: it can't be told |
| `oscillator` | one wave | 1 | 1 | read unwrapped on the CPU |
| `video`, `imagegif` | one play of the clip | 1 ÷ the clip's length | 1 | read unwrapped on the CPU |
| `turntable` | one turn of the table | 0.1: a turn every 10 s | 1 | read on the CPU, wrapped at a turn |
| `stepsequencer`, `euclideanrhythm` | one bar of sixteen steps | 0.5: a bar every 2 s, 120 BPM | 0 | read unwrapped on the CPU |
| `pianoroll` | one bar of four beats | 0.5: a bar every 2 s, 120 BPM | 1 | read unwrapped on the CPU |
| `arpeggiator` | one bar, which *Rate* parts into steps | 0.5: a bar every 2 s, 120 BPM | 1 | read unwrapped on the CPU |

Rotozoom, Shaky Cam and Geiss Flow keep silvia's uneven wave rates inside their cycle — 1,
0.7, 0.8 and 1.2, which line up over 20π — and scale the cycle, `time_periodic`, back to
silvia's units in the body, so their knobs and their looks are hers: Rotozoom's waves run 10,
7, 8 and 12 times a cycle. Shaky Cam's X runs its 1 and 0.7 as 10 and 7 waves a cycle, and its
Y, whose 0.8 and 1.2 line up four times over 20π, runs them as 2 and 3 a cycle of its own at
four times the pace, so the shake on screen is silvia's and each axis's cycle is its true
repeat. **Rotozoom's Turns**, a
whole number from −10 to 10, default 5, is how many turns one cycle makes: silvia's equal
speeds give five, 4π into 20π. Zero is zoom alone and a sign reverses the turn; being whole, it
is a ratio inside the node, which still comes back every cycle. **Shaky Cam has its time rows
per axis** — Time X, Speed X and Offset X keyed `clock`, `speed` and `phaseOffset`, Time Y,
Speed Y and Offset Y keyed `clockY`, `speedY` and `phaseOffsetY` — under one mode, so Y can
shake alone, at a speed of its own or on a gear of its own; all six rows fold under the one
Timing heading.

**Repeat.** A noise's picture never comes back on its own, so `perlin`, `simplex`, `fractal`
and `domainwarp` carry a **Repeat** option: Never, the default and silvia's look, or every 1,
2, 4, 8 or 16 cells. `static`'s is Never or every 4, 8, 16, 32, 64 or 128 rolls. With a length
`N`, a noise walks a circle of circumference `N` through a four-dimensional noise, turned
`time_repeat(Time, N, Offset) ÷ N` (`loopCircle`, with `PERLIN4D_WGSL`, `SIMPLEX4D_WGSL` and
`FBM_LOOP_WGSL`, Gustavson's `webgl-noise`), so its picture comes back every `N`; Static reads
its roll modulo `N` (`time_cells`). Every `N` divides the 80640 the whole part wraps at, so a
noise on a gear never meets a seam. It is a `Code` option and rebuilds, and a person chooses it, because a
circle through four dimensions is not the line through three and the picture changes. Offset
on a noise does not wrap unless Repeat is on, and then it wraps at `N`, which is also how far
its knob reaches either way. At rest, Perlin at
Repeat 4 comes back every 8 s; driven by a gear at a cell a cycle, Repeat 1 comes back every
cycle.

**Never is forty minutes at Speed 4, at least.** A picture that says it never repeats neither
comes back nor meets a seam within forty minutes of the show at the Speed knob's top: 4800
cells for a noise, 57600 rolls for Static. A shader tells a count apart only round its whole
part's wrap, so a noise at Never walks its line round `WHOLE_WRAP`, 80640 cells — the cell
hashed, the fraction kept apart (`time_cells`) — and comes back there exactly, with no seam,
672 minutes on at Speed 4 and 2688 at Speed 1; Static's rolls come back at 80640, 56 minutes
on at Speed 4. The line's lattice is hashed by an integer hash, `LATTICE_HASH_WGSL`, not
webgl-noise's permutation, whose lattice comes back slid 17 cells across 17 cells on along
time;
the gradients are webgl-noise's, so the look is its own
([decisions.md](decisions.md#two-modes-and-a-loop-is-read-from-the-clocks)). The four-dimensional
circle keeps webgl-noise's hash, which never reaches 17 cells round a circle of 16.

**The tunnel's path is tuned so its flight repeats.** Every path frequency is silvia's times
5π/16: Sine's and Lissajous's 0.3 and 0.5 are 0.2945 and 0.4909, and the Helix's 0.4 is
0.3927. Sine and Lissajous then come back every 64 units of depth and the Helix every 16,
each a whole number of the wall's depth wrap, 8 units under Mirror and 4 under Repeat. One
cycle is a flight of 64 units, which the camera's depth is Time's fraction plus Offset of, so
a Time a cycle on draws Time 0 to the byte at any count. Its period is what its path and its
wall come back after together: a cycle on Sine and Lissajous, a quarter on the Helix, and with
Twist at zero — a straight tube — the wall's own eighth or sixteenth. Depth Wrap None never
repeats on its own: the camera's depth still turns round the flight, which every path comes
back after, and the wall is read on from the whole flights behind it, so it comes back when its
input does along the tube. It says so (`Timing::open`), and a loop over it can't be told.

**What a CPU node reads.** No uniform is written for a CPU node. Its tick asks
`TickContext::cycle(id)` — where the node is with its Offset added: in Loop mode what is
cabled into Time, a count read whole in `f64`, or the playhead times its rate, and in Free
mode its own playhead times its pace — or `cycle_at(id, rate)` where the node works out its
own rate, a clip's one play over its length, which is both its rate and its pace. `oscillator`
plays its wave at that in waves, `video` and `imagegif` play it in plays of the clip, and the
sequencers step on crossings of `floor(16 × cycle)`, in bars — backwards, in reverse order,
under a negative Speed in Free mode, and never across a seek. Each is in
[the library](#the-library) below.

**Stateful nodes are not on Time.** A simulation, an envelope or a filter steps from wherever
it is, on the transport's `dt`, clamped at `transport::MAX_DT`, 0.1 s. A pause holds it and a
seek carries it across. Each keeps a rate of its own, labelled for what it is rather than as
a speed:

| node | what it keeps | label |
| --- | --- | --- |
| `slimemold` | steps owed at the label's times 30 a second | **Rate**, ×30/s |
| `fluid` | steps of `1 / (Rate × 30)` s owed at the label's times 30 a second, the fraction carried | **Rate**, ×30/s |
| `particles` | steps of `1 / (Rate × 30)` s owed at the label's times 30 a second, the fraction carried; each point's age | **Rate**, ×30/s |
| `stroke` | each point's last position, and how far they have gone | — |
| `motion` | last tick's brightness; a tick of no time takes no step | — |
| `datamosh` | steps owed at the label's times a second, the fraction carried | **Frames**, /s |
| `cellularautomata` | generations owed at the label's times 30 a second, the fraction carried | **Rate**, ×30/s |
| `smoothcounter` | the ease toward its target | **Rate** |
| `autoexposure` | how fast the gain approaches the one it wants | **Response** |
| `stargate` | the drag, in pixels per drawn frame | **Drift** |

`animation`, `automation`, `adsr`, `slew`, `autogain`, `brickgame`, `xypad`,
`clockdivider`, `randomfire` and an Output's feedback keep their own rates and their own
starts: an envelope is something a person or an event starts, not a clock. `clock`, the time
of day, is live and outside the model.

**Offset is only ever the time input.** An input that shifts something else is named for what
it shifts, its key still silvia's `offset`: the oscillator's level added to the wave is
**Level**, `clock`'s hours from UTC **Zone**, the two gradients' and the kaleidoscope's slide
**Shift**, `chromaticaberration`'s parting of the channels **Spread**, Emboss's flat gray
**Gray**, and `stargate`'s slit **Position**. A compound label cannot be mistaken for the
time input, so Translate's X Offset and Y Offset, Tile's Offset X and Offset Y and the Slime
Mold's Sensor Offset keep theirs.

### When a loop closes

Nothing in the app switches into a loop. Whether a picture comes back is a property of the
clocks it is on, read by `nodes::chain` from its gears and from each node's `Timing` and mode:
the caption under every Master Gear reads it, and `examples/loop_gifs` renders each
workspace's Output through the ordinary render for as long as its Master Gear says. **A claim
is exact and the shortest that is true, or it is not made**: where the walk cannot follow, the
caption says it cannot tell rather than guess. Everything is counted in the master's cycles as
an exact fraction, `chain::Fraction`, a node's period `P` among them — any positive fraction of
its own cycles, a quarter on the tunnel's Helix, two and a half bars on a sequencer — read out
of its `f64` by `Fraction::near` (the least denominator up to 4096 whose multiple is within two
`f32` roundings of a whole number, and never more than 10⁻⁴ from it). The rule:

- `chain::master_loop` walks every node downstream of a Master Gear `M`, along every cable,
  and asks of each how many of `M`'s cycles it comes back in; the loop is the least common
  multiple of those and of one, so a whole number of `M`'s cycles. A **Ratio Gear** multiplies
  its Clock In's rate by its Teeth, exactly `p/q` in lowest terms, negative in Reverse, a
  product of fractions down a chain; a reversed gear counts down at the same speed, and comes
  back in as many cycles. With anything but a count in its Clock In — a Phase, a Ping-pong, a
  number that comes back — it is a function of that, and comes back when it does. Its
  **Offset** is read as any Offset is: a knob shifts nothing, a count there adds its rate to
  the gear's, and anything that comes back on its own sways the gear, so everything reading
  the gear comes back only when that does too. **A gear is counted
  through what reads it**, and one whose readings reach nothing by its own turn: four on the
  floor on a ÷4 gear loops in one cycle of the master, and a ÷4 left alone in four.
- **A node that moves with time** is where each of its Times and Offsets put it (any of a node's
  Times, `nodes::is_time`, Shaky Cam's Time Y as well as its Time X, each at its own pace and
  period), read round its period `P` as the graph gives it (`timing::period_in`, a control a
  cable drives read as any value it could be): a gear's Cycles at rate `r` comes back every
  `P ÷ r` of `M`'s cycles; a **Phase** every cycle of its gear, or every `P ÷ r` where `P`
  divides one, and in a sequencer, which reads it as a count, every `P ÷ r`; a **Ping-pong**
  every two cycles of its gear; a count in an **Offset** adds its rate to where the node is,
  and anything else there comes back when it does. A sequencer with a beat in its **Step**
  advances a sixteenth of a bar a beat and reads nothing else of time. Every other input a node
  reads — an Amplitude, a Gate — adds what arrives there: a Phase, a Ping-pong or anything
  that comes back on its own, and a count, which grows without bound, cannot be told.
- **An angle read round a whole turn** — an input declared with `Control::turn`
  (`InputDef::turns`): a rotation, a hue, a Sine's Phase, a solid's Yaw, Pitch and Roll, and
  Displace's, Warp's and Noise Displace's Phase — draws the same picture a whole turn on, so a
  gear's Cycles there at rate `r` comes back every `1 ÷ r` of `M`'s cycles, every cycle of its
  gear. Only an angle the body turns by alone is declared: the Wave's Phase is not, since its
  Noise hashes it, nor a whirl, scaled by the distance out, a twist's Rate, scaled by the
  height, a Repeat Around's Spread or a random Spin, and a count in one of those cannot be
  told.
- **A Trigger** beats once a cycle of its gear; a **Clock Divider** at ÷n beats every `n` of
  those.
- **A node on its own clock** — Loop mode with nothing in its Time, or running free on its
  Speed's knob — moves at its rate in seconds times `M`'s seconds a cycle, read as a fraction:
  an LFO at Speed 0.3 beside a two-second master moves 3/5 of a wave a cycle, so the two meet
  every five. A rate no such fraction is never comes round with `M`. A clip's own clock is a
  play over a length the graph does not hold, which cannot be told. Alone, it closes over a
  length `L` where its rate times `L ÷ P` is whole (`chain::closes_alone`); a node standing
  still closes on anything.
- **A node with no CPU half** — arithmetic, a shader, an Output — comes back when all its
  inputs have, and so does the Text node, whose CPU half lays out its words alone while its
  shader mixes its colors in. Any other CPU node keeps state the walk cannot read: still
  while nothing that moves reaches it, never back where it reads a device, and otherwise it
  cannot be told. A loop through a frame — feedback — cannot be told, and nor can one through a
  Last Frame, or anything downstream of one.
- **What never closes**: a picture that never repeats — a noise at Repeat Never, a clip on
  Hold, the oscillator's Noise — on a moving clock; a count in a
  Speed, a rate that keeps growing; a ratio that is no fraction with a denominator up to 64;
  and a loop longer than the arithmetic can count, which no practical length closes. **What
  cannot be told**: a cable in a Ratio, a Speed or a Divide, a gear's count through a Math
  node or into anything but a Time, an Offset or an angle read round a whole turn, a beat
  into a gear reset or held, a CPU node's
  state, a clip on its own clock, the tunnel at Depth Wrap None, which comes back when its input
  does.
- An unconnected color input falls back to the hue wheel, `defaultUvMap`, which stands still
  and so closes on any loop.

The caption reads "loops in 4 cycles · 8.000 s (÷4 on perlin5)", naming the node that asks
for the most; "2 nodes will not close (perlin5)", naming the first; or, where nothing is known
never to close but something cannot be told, "can't tell when 1 node closes (multiply3)".
**A period is the shortest the walk can know**: a picture with a symmetry it is not told of — a
cosine on a Ping-pong, back every cycle and not every two — comes back sooner than it says.

**A loop that closes closes to the bit.** A node takes its Time round its own period before
it adds Offset — the prelude's `time_periodic`, `time_repeat`, `time_cells` and
`time_unbounded` — Time's fraction plus Offset on a periodic node, `Time mod N` under Repeat, a
noise's circle and Static's roll alike, each the whole part
reduced and the fraction added — so a Time one whole period on draws exactly what a Time of
zero drew, whatever the Offset or the field in it. Added the other way round, `Time + Offset`
rounds the Offset differently a period on, and a loop comes back a grey level off in a few
pixels. And a count reaches a Time as its whole part and the `f32` of its fraction, so the
fraction a loop on is the fraction before it to the bit, before zero as after it: a render's
warm-up at negative time draws what the loop draws. An angle read round a whole turn takes the
same care: a uniform cabled into one reaches the shader as its `fract`, and a Sine's own
arithmetic on the CPU takes its Phase's fraction too, so a count a whole number of turns on
turns by exactly what it turned by at zero.

A stateful node closes only where it has settled or its state happens to come back, and
nothing reads that for it: `loop_gifs` compares the frame one loop on with the first, which
is the seam a person would see. Feedback through an Output's frame is the case to know: it
carries the rounding of every frame before it, and in eight bits a multiplicative fade rounds a
dim echo back up to itself, so the faint trails a loop on can differ from the first by a grey
level even where everything feeding them closes.

## Output kinds

| Kind | Meaning |
| --- | --- |
| `Shader` | a WGSL function, inlined into the consumer's module |
| `Texture` | a texture sampled through `u_texture_{slug}{id}_{key}`; also marks the port **delayed**. An Output's frame, what a CPU node captured, or what a timeline gives |
| `Uniform` | one `f64` per frame, published from `tick` and read as it is by every CPU node, reaching a shader as `u_float_{slug}{id}_{key}`, its `f32`, or in a Time as `u_count_{slug}{id}_{key}`, a `vec2f` of its whole part and its fraction |
| `Action` | an event, fired from `tick` and delivered inside the same one; never a uniform |

A `Shader` output may also be **dual**, by `OutputDef::eval`: its declared type is
`VaryingNumber` and its effective type on an instance is `UniformNumber` wherever every input
resolves to a uniform, so one node is both the field arithmetic and the uniform arithmetic.
See [Dual outputs](#dual-outputs).

A uniform output may also be **delayed**, by `OutputDef::delayed` rather than by its
kind: a tap's `color`, `mean`, `max`, `min`, `x` and `y`, a sample's `color` and its eight
numbers, and `autoexposure`'s `gain` and `luma` all set it, because the CPU half that publishes them read
the shader's measurement back a frame after it ran, and [Last Frame](#last-frame)'s `output`,
which holds its input over. `port_defs` builds the same delayed
`PortDef` from either source — a `Texture` kind or this flag — so `Graph::can_connect` and the
topological order treat the two alike; see
[architecture.md](architecture.md#delayed-ports-and-feedback).

A `Texture` output also says **how it is sampled**: `OutputDef::wrap` is `Mirror` or
`Repeat` and `OutputDef::filter` is `Linear` or `Nearest`. Mirrored and linear is
[the rule](rendering.md#texture-wrapping) and `OutputDef::EMPTY`'s answer, so almost no
definition mentions either. In wgpu the pair belongs to a sampler, not to the texture: the
compiler names the one the output declares in the module that reads it, out of four every
module with a texture binds, and the app copies both into the frame job per published texture
for the picture a viewer blits, because the renderer may not read the registry. A change picks
another sampler — never a reallocation.

An output that draws a picture with edges says **whose frame it draws**, by
`OutputDef::frame`: `FrameOf::Texture`, a texture its node publishes and the output maps into
worldspace by its aspect, or `FrameOf::Input`, an input whose picture the output leaves where
it was. Sources and an Output's Frame say the first. A color map, a kernel, a smear, a screen
of dots and a tap's Pass-Through say the second, `frame: "input"` in a `node!`. A transform, a
glitch or a CRT's curve, which move the picture, a mix or a switch, which has several, and a
pattern say nothing. A registry test holds every output that reads a texture's size to naming
that texture. [Profiles](#profiles) are cut at the frame.

A registry test holds the port type and the kind to each other: a `UniformNumber` port is a
`Uniform` kind, a node with a `UniformNumber` or a non-Output `Texture` output has a `cpu`
half unless that texture is given by a timeline (`OutputDef::given`), and a CPU node's
inputs are never fields — it reads them in `tick`, which can hold a number and not a `uv`. Another holds a delayed output to a `UniformNumber` type on a node with
a `cpu` half and either the `measure_wgsl` that fills it or one input and no other output, which
is `lastframe` alone, and a `Texture` output to never carrying
the flag itself, since its kind delays it already. A third holds `wrap` and `filter` off their
defaults to a `Texture` output — a `Shader` output has no texture to parametrize — and names the
whole list of outputs that move either: `cellularautomata`'s `cells` (`Repeat`, `Nearest`) and
`slimemold`'s `trail` (`Repeat`), the two worlds that wrap in their own simulation.

## Nodes with both halves

A `tap` has WGSL — it returns its input — a `measure_wgsl`, and a `cpu` half that decodes the slot
the measurement wrote. The measurement claims the slot with `ctx.tap_slot(node, kind)`, reads
its inputs at the point through `ctx.input(node, key, "p")`, emits the atomic writes and
registers itself with `ctx.measure_grid(node, grid, jitter, body)` — or
`ctx.measure_once(node, body)` for a `sample`, whose point is its own two uniform numbers; its
`tick` reads `ctx.readback(node)`, and says *measuring* where it has one. The measurement
runs in its workspace's [pass](rendering.md#the-workspace-pass), never in an Output's module,
where the node is its pass-through alone. The registry test that forbids
field inputs on CPU nodes exempts a node that also has a `Shader` output, because that output is
what reads the field.

## CPU nodes

```rust
cpu: Some(CpuDef { create: || Box::new(Slew { value: None }), integrates: true, live: false }),
```

`create` builds the instance's state; the state implements `CpuNode`, whose `tick` runs once
a frame with a `TickContext` and whose `reset` puts it back where `create` made it.
`integrates` says the tick sums `dt` into that state and `live` that it reads a device — the
two facts an offline render needs, in [cpu.md](cpu.md#lifetime). `connected(id, key)` says whether an input is driven, for a
node whose behavior depends on it. The context resolves inputs the way the compiler does — a
connected uniform number reads its producer's published value, an unconnected one reads its
control — and takes what the node publishes: `publish(id, port, f32)` for a uniform,
`publish_list(id, port, items)` for a list, read downstream with `list(id, key)`,
`publish_frame(id, Arc<Frame>)` for a texture, and `publish_sim(id, port, Simulation)` for a
world the node steps on the GPU. `error()` reaches the status line; `status()`
and `progress()` describe work in progress and are drawn on the node itself — a transcoding
`video` node's file button is its progress bar — as well as beside the status line; `debug()`
goes to the Status box.

The state is where a device lives. `audioin` and `camera` open theirs on the first
tick, because the options that say which device are on the node, open another when they change, and
close it on drop.

A `tick` reads the newest thing a device thread published and never waits. The thread side
is `audio/` and `video/`.

The nodes with a `cpu` half and nothing else are `number`, `textvalue`, `format`, `pickline`, `clock`, `oscillator`,
`animation`, `automation`, `slew`, `lastframe`, `button`, `clockdivider`, `counter`, `adsr`,
`euclideanrhythm`, `stepsequencer`, `transport` and the three in Gears, `mastergear`, `ratiogear` and
`time`; `tap`, `sample`, `autoexposure`, `autogain`, `cellularautomata`, `slimemold` and
`brickgame` have both halves, and
`audioin`, `camera`, `screencapture`, `syphon`, `ndi`, `video`, `imagegif`, `turntable`, `drawingcanvas`,
`text` and `maininput` are the sources. `model` converts its file on the CPU and is drawn by its
shader. The twelve generators and transforms that move with time have
no `cpu` half: the synth writes their Time ([Timing](#timing)).
`ctx.downs(id, key, &mut gate)` is how a node reads a button that may also have a cable in
it: the number of downs this frame, hand included, so a toggle flips once per press wherever
the press came from.

## Lists

A list is any number of values a frame, held on the CPU: the list **rate**
(`graph::Rate::List`) of the number kind, `ListNumber`. Its length may change every frame and
may be zero, and its items are `f64`s, as a number between nodes is. A producer publishes at
most `nodes::list::CAP` items (1,024); `TickContext::publish_list` drops the rest and turns a
NaN into zero, as `publish` does.

**A list feeds a list and nothing else**, and a single number feeds a list input as a list of
one, so a knob or an oscillator reaches every item alike. A one-value input — a number, a field, a setting —
never reads a quiet first item. A list dragged onto a number shows the conversion ring, and
letting go offers, in order, **Item**, a Get whose Index starts at the first item;
**Average**, **Highest**, **Lowest** and **Sum**, a Reduce set to Mean, Max, Min or Sum;
and **Count**, a Length (`nodes::bridge`). A row
that is a Reduce lands it with its mode already set — `Bridge::options`, carried by
`Command::Bridge`, so the node, its option and its two cables are one undo step. The shape
lost: a field input reading a list per copy, which made what a node read depend on a repeat
downstream of it.

**One matching rule, stretch.** Wherever a list of `n` items is read over `m`, item `i` reads
item `floor(i · n / m)` of it (`nodes::list::stretch`): three items over twelve is AAAA BBBB
CCCC. A list read over its own length reads itself, a single number is a list of one, and
wrapping and averaging are nodes of their own, Cycle and Resample.

**The dual maths runs per item.** A list cabled into any input of a [dual](#dual-outputs) node
— the eighteen Math nodes, Reframe Range, Slide Rule, RGBA and HSLA — puts it in **list
mode**: its output is a list, and the tick runs its `eval` once per item. **Its inputs say what they
take before one arrives**: each is [the outline of every shape](ui.md#ports) that goes in it, while its
output shows what it gives now, a dot from knobs. A field cabled in leaves no room for a list. The
output is as long as the longest list cabled in, a shorter one stretched across it and a single
number or a knob the same on every item; an empty list cabled in makes the output empty. A node
fed a list and a field at once would be both, so the second of those cables is refused on
type: a field onto a list-mode node is refused outright, and a list onto a node a field is in
shows the conversion ring and offers the menu's rows. A list cabled into the one input a field
is in replaces it. Nothing in `math.rs` knows about lists: `TickContext::publish_per_item`
sets an item cursor, and `ctx.input` reads the current item of a list it finds cabled in.

**Color lists.** A `ListColor` is the color kind at the list rate, straight colors on the
CPU as every published color is. **RGBA and HSLA are dual as the maths is**, by an
`OutputDef::eval_color`, the body in Rust (`hsla::hsl2rgb` the twin of `HSL2RGB_WGSL`): from
knobs and single numbers their output is one `UniformColor` a frame, which a solid's Color
takes; with a list in any input it is a color list, one color per item, so a Range into
HSLA's Hue is a rainbow of as many colors as the Range has items; with a field in any input
it is the picture it always was. A color list reaches a shader as a number list does,
premultiplied there, one `vec4f` an item and every one of its 1,024. Its row draws its colors as stripes. A renderer driven without
the synth works a dual output's value out by `nodes::cpu::evaluate_duals`.

**Get gathers.** With a list on its Index, a Get's Item is a list: the items those indices
name, in their order, each wrapping as a single index does. So Sort's Order on a Get's Index
reorders a sibling list, and one Order keeps X, Y and a size in step. Its Item is dual at two
rates, `OutputDef::gathers`, so the graph types it as it types the maths.
[Last Frame](#last-frame)'s Output is dual the same way.

| node | ports | what it does |
| --- | --- | --- |
| **List** (`list`) | Count, Min, Max → List | Numbers drawn by hand on the node's own bars (`Region::Bars`): a drag sets the bar under it and every bar it sweeps across, and each bar is its share of the way from Min to Max, saved as the node's own `Value::Numbers` |
| **Range** (`range`) | Count, From, To, Ends → List | Count values evenly spaced From one To the other; Ends set to From Only leaves the last out, so a Range of turns closes a ring |
| **Random** (`randomlist`) | Count, Min, Max, Seed → List | Count numbers between Min and Max, item `i` a hash of the seed and `i`, so a bigger Count keeps the items already there |
| **Circle Points** (`circlepoints`) | Count, Radius, Center X, Center Y, Start, Spread → X, Y, Angle | Points round a circle; Angle in turns from Start, Spread the share of a turn they cover. A whole turn spaces them evenly with none on top of the first; an arc runs from end to end |
| **Grid Points** (`gridpoints`) | Columns, Rows, Width, Height, Center X, Center Y → X, Y, Column, Row | The middle of each cell of a lattice over the rectangle, row after row from the bottom left |
| **Get** (`get`) | List, Index → Item | One item; Index 0 is the first, and one past the end wraps round. A list of indices gathers. An empty list publishes nothing |
| **Length** (`length`) | List → Count | How many items |
| **Reduce** (`reduce`) | List, Mode → Value | Sum, Mean, Min, Max or Argmax, the index of the first of the highest. An empty list sums to zero and publishes nothing for the rest |
| **Lookup** (`lookup`) | List, Position, Mode → Value | The list at Position, 0 to 1 and round again: Step holds each item for its share, Linear glides to the next and the last back to the first. A phase on Position is a step sequencer |
| **Resample** (`resample`) | List, Count, Mode → List | The list over Count items: Nearest stretches, Linear glides first to last, Average gives each item the mean of the ones under it |
| **Slice** (`slice`) | List, Start, Count → List | Count items from Start, stopping at the end |
| **Join** (`join`) | A, B → List | A, then B |
| **Reverse** (`reverse`) | List → List | Last first |
| **Sort** (`sort`) | List → Sorted, Order | Lowest first, equal items in the order they came; Order is where each sorted item was |
| **Cycle** (`cycle`) | List, Count, Shift → List | The list repeated round to Count, moved Shift places towards the end |
| **Bands** (`bands`) | Spectrum, Low, High, Count → Bands | Count bands of a Spectrum between Low and High (20 Hz and 16 kHz), their edges log-spaced, each the average of the buckets under it |
| **Pick Color** (`pickcolor`) | Colors, Index → Color, and its Luminosity, Lightness, Hue, Saturation and four channels | One color of a list, or a single one, taken apart on the CPU with no trip to the GPU. The index is read as Get's is |
| **Split Colors** (`splitcolors`) | Colors → the same eight, a list each | Every color of a list taken apart |
| **Lag** (`lag`) | List, Rise, Fall → Output | Each item eased toward its input, Rise and Fall its time constants in seconds |

**Plot (`plot`) draws a number list as a line**, its first item at the left and its last at the right, Low
at the bottom of its Height and High at the top. It is as thick as it says up a steep part too, since a
fragment asks how far it is from the nearest piece of the line, over the pieces near enough across to reach
it ([loop-bounding.md](loop-bounding.md#every-loop-in-the-library)). A number is a list of one, which is a level line. A list
dropped on a picture input is offered it. The Oscilloscope of an audio source is one line of its Waveform,
always the same; a Waveform into a Plot is that line with a color, a thickness and a place.

**Every audio source publishes a Spectrum** — Audio In, Main Input and Video, through
`audio_ports` — the analyzer's 128 buckets from 20 Hz to 20 kHz as they are this frame
([media.md](media.md#the-spectrum)). Bands and Lag (`nodes::spectrum`) are what it is shaped
by. **Bands averages**: a band's edges are log-spaced, so each is as many buckets wide as the
next, and a band is the mean of the buckets under it, an edge's bucket weighed by how much of
it the band holds. A band narrower than one bucket reads a window one bucket wide round its
middle — the spectrum interpolated between bucket centers — so no band is ever empty. Low above
High runs the bands from high to low; any list is read as a spectrum, its items log-spaced over
20 Hz to 20 kHz whatever its length, and an empty one is no bands.

**Every audio source publishes its sound as numbers too**: Waveform, its newest 512 samples, and
Raw Spectrum, the 512 even bins those levels are gathered from, both only while something is
cabled to them ([media.md](media.md#the-sound-as-numbers)).

**Lag is Slew's list form**, easing only: an item covers `1 − e^(−dt / Rise)` of the way up
each tick and Fall's on the way down, so a step is 63% there after one of them, and zero lands
at once; it steps on `dt`, so it holds while paused and across a jump. Its state is per item,
by index: through a change of length the items that stay keep theirs, a new one starts at its
input, and a dropped one is forgotten. A reset forgets them all.

A list's row draws its items as a bar chart the height of the row, from zero, with its count
beside it (`×8`). The chart's width is fixed, so a list that grows never moves the label; past
one item a pixel column, a column draws the lowest and highest of the items under it.

## Text

A `Text` port carries a string, once and until it changes: `TickContext::publish_text` compares
what a node says with what it said last, so a still string is published once.

**Every text input has a box of its own.** The words typed there are what it reads until a cable
is plugged in; then it reads the cable's, and the box shows them, dimmed and closed to the
keyboard. The typed words stay where they were and are back when the cable goes, and the box is
one size throughout. The words are a `ValueKind::Text` [value](#a-nodes-own-values) under the
input's own key, which a registry test holds every text input to having, so they are saved,
undone and sized by hand as a note's are. A node declares the input with `Control::None` and the
value beside it, and its `tick` reads `ctx.text(id, key)`.

**No words arriving is no words.** A source that says nothing, or has not run, leaves the input
empty rather than showing what was typed: a title that ends is a title gone.

Text feeds only text. Every node whose job is words is in the **Text** category: **Text**, the
picture ([below](#the-library)), and

- **Text Value** (`textvalue`) — words typed in one place and read wherever a cable reaches, as
  `number` is for a number.
- **Format** (`format`) — numbers written into text, and what the conversion menu offers for a
  number let go on a text input. Its **Template** is a text input with a place in it for each
  number: `{a}` to `{d}` are **A** to **D**. A number is written with as many decimals as it
  takes, up to two, and after a colon a place shows how to write it instead: `{a:0.0}` is always
  one decimal, so a changing number keeps its width, and `{a:000}` at least three digits. A place
  that names nothing stays in the text as it was typed, which is where a slip is seen, and `{{`
  and `}}` are braces. A new one's template is `{a}`.
- **Read Numbers** (`readnumbers`) — the numbers there are in a text, as a list, and the first as a number
  of its own. Whatever is between them is passed by.
- **List to Text** (`listtotext`) — a list written down, with a comma, a space or a new line **Between** its
  items and at most as many decimals as it is told.
- **Pick Line** (`pickline`) — one line of the text on **Lines** by **Index**, read as Get's is:
  rounded, 0 the first, and past either end round to the other. A Counter with Step at 1 steps
  through lyrics, a set list or slides. A blank line is a line that says nothing, and a last
  line's own break adds none. The lines are one text rather than a list of texts, so they are
  typed in one box, or arrive on one cable.

## Last Frame

`lastframe` is one number in and one out: what was on Input **one frame ago**. It is how a loop of
numbers is closed. Add into Last Frame into the same Add counts up by B a frame, and a Formula
whose outputs come back into its inputs is a small simulation. Its output is one value a frame,
the same for everything that reads it, and nothing downstream knows it came late.

- **Exactly one frame**, in a loop or out of one, whatever order the nodes were made in, and two
  in a row are two ([cpu.md](cpu.md#the-tick)). The number is the `f64` that went in.
- **It starts from nothing**: 0, when it is made, on a reset, on a seek and on a render's first
  frame, so a render is the same twice; a render hands the live show its number back.
- **A paused show holds it.** The frame the show stopped on is worked out again on every tick, so
  a knob turned meanwhile shows at once and nothing goes round. A closed tab holds it too.
- **A list in is last frame's list out**, one list, and it starts with no items. So a loop through
  Join is a shift register that grows from empty, while a loop of Math alone round a list stays
  empty for good, since the maths gives an empty list wherever one comes in ([per
  item](#lists)).
- **A loop that overflows starts again.** Past the largest number there is, a node publishes 0, as
  every node does for an answer there is not, and that is what goes round next: never a NaN.
- **It counts frames, not seconds.** A loop through it runs faster on a faster screen, and a render
  steps it at the render's frame rate. A Clock or a gear is what a steady speed is for.
- **A loop with it cannot promise to close**, so a Master Gear's caption
  [cannot tell](#when-a-loop-closes).

It takes no picture and no field, which are not one value: a picture onto Input is offered the
conversion menu's readings of it, as onto any number. A picture one frame ago is an Output's
Frame Out.

## Dual outputs

```rust
outputs: &[OutputDef {
    key: "output", label: "Output", ty: VaryingNumber, kind: OutputKind::Shader,
    wgsl: |node, ctx, _func| { /* "    return ({a}) + ({b});" */ },
    eval: Some(|node, ctx| ctx.input(node, "a") + ctx.input(node, "b")),
    ..OutputDef::EMPTY
}],
```

An output with an `eval` is **dual**: it declares `VaryingNumber`, and its *effective* type
on an instance is whatever what feeds it makes it. There is nothing per-pixel about `a + b`
when `a` and `b` are uniform numbers, so a `math` node with knobs on it is a constant the CPU
can hold, the same node with a noise cabled in is a field, and with a list cabled in it is a
list. One `add`, not three.

**The rule.** A dual node runs at the highest rate any of its dual inputs brings, ordered
uniform < list < varying. A dual output is `UniformNumber` when **every** input resolves to a
uniform: a connected input whose source's effective type is `UniformNumber`, or an unconnected
one holding a `ControlValue::Float` or a `ControlValue::Color` — a control, which compiles
to a uniform anyway. A list on any input and a field on none makes it `ListNumber` ([per
item](#lists)). A field on any input, or an input bound to a prelude global, makes
it `VaryingNumber`. The rule is written by rate rather than
by a pair of types: `Graph` computes one `Rate` for the node and hands every dual port
`PortType::with_rate` of it, so a dual color output would slot into the same rule now that
`UniformColor` exists. `Graph` writes
the answer into the instance's own `PortDef::ty` and recomputes it over the downstream closure
after every `connect`, `disconnect`, `add_node` and `remove_node`, and once at the end of a
file load or an import. So the compiler, `can_connect`, the port dot and the readout all read
the type they already read, and `PortDef::dual` — set by `port_defs` from `eval.is_some()` or
`gathers`, on the output and on every number input of the same node that is not a list — is
how `graph/` finds one without matching on a slug. A list-mode node's dual inputs are
`ListNumber`, so a field onto one is refused on type; in the uniform and varying modes a list lands on a
dual input whose `PortDef::takes_list` the graph set, which it does unless a field is in
another input of the node or the node is pinned against a list.

**A sound is a mode beside list and field**: above uniform and list, and never with a field in one
node. A list beside a sound is an item a voice ([sound.md](sound.md#voices)). A sound cabled into any dual input makes the node one that is worked out at every sample, its
inputs and outputs `SoundNumber`, where every output of it can be (`NodeDef::sounds`: an `eval` and
no `cpu` half, or Last Frame). `PortDef::takes_sound` says where one lands, as `takes_list` does,
and a node pinned against a list is pinned against a sound by the same readers.

**Demotion is unofferable, and a pinned node's inputs say so.** A `VaryingNumber` does not
feed a `UniformNumber` input, so a cable that flips a dual node to `VaryingNumber` while
something reads its number would break the cable that reads it. A dual node in that position
is **pinned**: it is in `UniformNumber` mode, and one of the outputs a flip would turn into a
field feeds — directly, or transitively through dual nodes that would flip with it — an input
that is `UniformNumber` or a list of its own, or a dual node fed a list elsewhere, which would
be both. A node is pinned **against a list** the same way, by anything downstream that is not
a list input or a dual node fed a field elsewhere, and its inputs then refuse a list with the
conversion ring. **A node pinned against a field has dual inputs of effective type
`UniformNumber`**, written into the instance's own `PortDef::ty` beside the output's, so a
field onto one is an ordinary `ConnectError::TypeMismatch`: the input *is* a uniform number,
the port draws the round hole that says so, and nothing has to be dragged at it to find out.
Unplug the `slew` first, or put the field somewhere else. Pinning never orphans a cable,
because a pinned node is in `UniformNumber` mode and every input of it that is connected at
all is fed by a uniform already. Promotion is never refused: a disconnect or a removal turns a
field back into a uniform number, which is what every `UniformNumber` input wanted. A **bulk**
change is the exception, because whether one of a file's cables demotes depends on which of
the others are in yet: a load and an import go in through `Graph::connect_loading`, which
walks past the pinning refusal and nothing else, and `settle_effective_types` then resolves
the types once and drops whatever cable is left reading a field as a uniform number, with a
`LoadWarning`.

The output modes settle over the downstream closure of a change; the pins run the other way,
upstream from the `UniformNumber` consumer back through the dual producers feeding it, so
`Graph::repin` computes both that way — one pass over the cables finds the dual nodes a
reader pins directly, and a walk back through the dual producers feeding those
carries the answer to everything that would flip with them. One pass over the edges, beside
the order over immediate edges the output modes settle in; asking each dual node the
question separately costs a downstream walk per node and each of those rescans the edges.

**The tick evaluates one.** `Synth::tick` walks `tick_order`; a node with no `cpu` half whose
dual output is effectively `UniformNumber` has its `eval` run through the same `TickContext` a
CPU node gets — `ctx.input(id, key)` already resolves a connected uniform or the control — and
the result is published on that port. One that is effectively `ListNumber` has its `eval` run
once per item by `TickContext::publish_per_item`, which moves an item cursor that
`ctx.input` reads the current item through, and publishes the items as a list. A dual output
that has flipped to `VaryingNumber` is withdrawn, so its row draws nothing rather than a stale
number. One in sound mode is withdrawn too, and the engine runs its `eval` once per sample
(`nodes::Reads`, `nodes::sound::patch`), with no allocation. Producers tick before consumers, so a chain of duals resolves inside one frame.

**The family** is `add`, `subtract`, `multiply`, `divide`, `min`, `max`, `sine`, `cosine`,
`abs`, `ceil`, `floor`, `atan2`, `lerp`, `modulo`, `power`, `pythagorean`,
`smoothstep` and `threshold` — every `Math` node but `random`, which is a CPU node because
silvia's answers one number for the whole frame from a hash of its seed, and one number for
the frame is what a uniform number is — plus `reframerange` and `sliderule`, the two `Convert`
nodes built the same dual way, and `formula`, whose `eval` is its [program](#formulas) run on the
CPU. Each other `eval` is the WGSL body in Rust with WGSL's semantics where
they differ, in `f64` where the shader is in `f32`, since a number between nodes is an `f64`
([cpu.md](cpu.md#the-shader-boundary)): a Multiply on a gear's Cycles is the count times its
factor however long the show runs. The two implementations are held equal on the GPU by
`a_dual_nodes_two_implementations_agree` in `tests/gpu_nodes.rs`: the node in circle mode,
one input driven by a constant field and the rest knobs, measured through a tap's `number`
sidechain, against what the tick published on the same values. A dual node with no
equivalence case is itself a test failure. A formula is held to it over random ones, by
`random_formulas_agree_on_both_sides` beside it.

**A formula that asks for `x` or `y` is `VaryingNumber` whatever comes in** (`Node::reads_point`),
which `effective_rate` answers first, and `repin` counts such a node as one with a field cabled
in: no list goes into it, nor into a dual node that feeds it.

**To add one**, write the `eval` beside the `wgsl` — `eval(f)` before the `=` in the `node!`
macro — and add a case to `DUAL_CASES`. The registry test
`a_dual_output_is_a_varying_number_a_tick_can_evaluate` holds the rest: a dual output is a
`VaryingNumber` of `OutputKind::Shader` on a node with no `cpu` half and no `measure_wgsl`, and
every input of that node is a `VaryingNumber` with a number control, since an input that
could never carry a uniform number would leave the `eval` unreachable.

## Naming

| Thing | Form |
| --- | --- |
| function | `{slug}{id}_{portKey}` |
| control uniform | `u_control_{slug}{id}_{key}` |
| texture uniform | `u_texture_{slug}{id}_{key}` |
| published uniform | `u_float_{slug}{id}_{key}` |

`id` is `NodeId`, the node's only identity: a `u32`, assigned from a counter that never
rewinds, so an id is never reused even after the node holding it is deleted. A stale
reference and a stale WGSL function name therefore can never address a live node.

This is silvia's scheme, kept because it is a good one — unique without a symbol table,
greppable, derived entirely from node identity. **supersilvia's WGSL is not required to match
silvia's GLSL**; port bodies freely.

## Worldspace

Square units, centerd at (0,0), height exactly 2.0, width 2·aspect. Nodes do not
aspect-correct unless they must — images and video. Preserve this or every ported node looks
wrong.

**A size in pixels is measured against a 720-high frame.** `nodes::REFERENCE_HEIGHT` is that
height, and every kernel and grid whose control is in pixels divides by it, so the offset a
control names is the same distance in world units whatever the Output's size: the node is one
field rather than one field per Output. Worldspace is 2.0 tall, so one world unit is half the
reference height in pixels — which is why a screentone's grid is
`uv * (REFERENCE_HEIGHT * 0.5)`, one cell per pixel of that frame. **Both axes divide by the
height**, so a step is square: it reaches as far across as it does down, which is the
worldspace convention applied to the step as well as to the coordinate.

**An angle is in turns.** 1 is one full turn on every angle knob and input — a shape's or a
pattern's Rotation, Rotate's, the gradients', Star Gate's, Emboss's, Motion Blur's, Halftone's
and Chromatic Aberration's Angle, Whirl & Pinch's Whirl Angle, Phyllotaxis's seed Angle,
Color Shift's Hue Shift, the Wave's Phase and Rotation and Sine's and Cosine's Phase — so a
gear's Phase, 0 to 1, cabled into one turns it once a cycle with no snap, and a body reads
`({angle}) * 2.0 * PI`. The knob's unit is `nodes::TURNS`, the glyph `↻`, which fits beside
three decimals in the 100-point number control as silvia's `π` did; its ranges are silvia's
halved, ±2 turns where she had ±4π. `every_angle_knob_is_in_turns` in `nodes/mod.rs` holds
the list and holds every knob in the registry off `π`. A knob in degrees — Slime Mold's
sensor and turn angles — is not an angle a gear drives and keeps silvia's degrees; the
camcorder's Rotate keeps its radians.

**No node body names `u_resolution`, `frag_coord` or `@builtin(position)`**, nor `gl_FragCoord`,
which a body ported from silvia would reach for. A node that reads any of them is a different
field in Outputs of different size, and a tap or a thumbnail behind it, drawn in the workspace's
pass, reads a field no Output of another size draws. `no_node_function_reads_the_resolution` in
`nodes/mod.rs` runs every output's generator of every node in the registry, over every choice of
every option, and holds the emitted function text to it, with no exception. Render 3D alone asks
how wide a pixel is, through `CompileContext::pixel_in_uv`, to smooth its edges and nothing
else, and the same test holds every other node off that. `u_resolution` belongs to the uniform
struct and `frag_coord` to `fs_main`, which is where `uv` is built and where a measurement's
cell comes from. [decisions.md](decisions.md#no-node-reads-the-resolution) has the argument.

## What a generator publishes beside its picture

**Where a node computes a field on the way to its picture, that field is an output.** A
shape's coverage, a fractal's escape count, the polar sweep a spiral is drawn along: the
consumer should read the field the node already had rather than re-derive it from the
color. [decisions.md](decisions.md#a-node-publishes-the-field-it-already-computed)
has the argument.

The names are a closed vocabulary, and that is the point of them — a library this size
written without one is one idea under seventy names.

| Key | Type | Means |
| --- | --- | --- |
| `output` | `VaryingColor` | the picture, where it is the node's only one |
| `color` | `VaryingColor` | the picture, where a field is published beside it |
| `map` | `VaryingColor` | a second picture: the input read through the node's own geometry |
| `mask` | `VaryingNumber` | **coverage, 0 to 1, 1 inside.** Never anything else |
| `value` | `VaryingNumber` | the raw 0 to 1 quantity the picture was made from |
| `smooth` | `VaryingNumber` | an escape count, normalized, 0 inside the set |
| `angle` | `VaryingNumber` | a polar sweep, 0 to 1 |
| `x`, `y` | `VaryingNumber` | the point's own place, in worldspace |

`mask` is the load-bearing one: it *means* coverage or an inside/outside test, so a node
whose natural field is an escape fraction publishes that as `smooth` and keeps `mask` for the
set itself. Every other name is simply the quantity it is.

`value` is the one that is not a shape's field at all: a noise computes a number and *then*
chooses a color from it, and that number is neither coverage nor an escape count. The five
noises publish it, and so does `domainwarp`, whose displacement length is the same kind of
thing — the raw quantity, before the picture. It is the widest of the names, which is why the
narrow ones come first: a field that is coverage says `mask`, and only a field that is nothing
more specific says `value`.

`x` and `y` are the pair that is not a field at all: `worldcoordinates` publishes the
point's own place, which is what every other body's field is a function *of*. They are the
two names a coordinate has and they are spoken for by that one node.

**Not every generator has one.** `stripes`, `houndstooth`, `checkerboard`, `phyllotaxis`,
`sierpinski`, `prideflag` and both gradients publish no field, because in each of those the
field *is* the picture and a `VaryingNumber` beside it would be the same number twice.
`emboss` is the same case one category over: what it returns is `vec3(relief)`, so the relief
is the picture. The question per node is only *did this compute a field it is throwing away*.

**The vocabulary is not only a generator's.** Four categories draw a picture — a `Generate`
makes one, a `Color` maps one, a `Transform` resamples one, an `Effect` reads a
neighborhood or a cell of one — and all four name their fields out of the table above. Three
of them also follow the picture rule: one picture is `output`, and a picture with a field
beside it is `color`. A `Transform` is the exception, and deliberately: its picture is the
input passed through, so that port is `output` whether or not a mask sits beside it.
`Convert` and `Math` are outside this entirely, since they publish no picture at all and
their port *is* the quantity — a `channelsplitter`'s are `r`, `g`, `b` and `a`.

**A set is the one thing the vocabulary does not name.** `palette` draws eight pictures that
differ only in where along an arc they sit, so there is no picture that is *the* picture and
no name for any one of them that is not its index: its ports are `a` through `h`. The
vocabulary names a quantity, and the eighth of a fan is not one. So the picture rule does not
apply to a node whose every picture is a member of a set, which
`a_node_names_its_outputs_from_the_vocabulary` reads as: more than one picture, and every one
of them a letter in order.

`a_node_names_its_outputs_from_the_vocabulary` in `nodes/mod.rs` holds all four categories to
the table, and `tests/gpu_nodes.rs` holds a circle's and a Mandelbrot's `mask`, and a
Perlin's `value`, to what those words mean, on the GPU.

## The Timeline node

`timelineplayer` plays a timeline from a canvas (`nodes/timelineplayer.rs`): Play, Pause, Restart, Jump and what goes to
an event are buttons with a port each, so a pad, a key, a Clock Divider or an OSC message presses them as a hand does.
Its *Timeline* list has the project's timelines, and the way to the one it holds.

| Port | What it is |
|---|---|
| Play, Pause | go on from where it is, from the start where that is the end; stop there |
| Restart | go to the start of the range and play |
| Jump | go to *Jump To*, 0 to 1 of the range, and play on or stay stopped as it was |
| Next, Previous | go to the next [event](ui.md#event-rows) of its row, or the one before, round the range where the timeline loops. Previous within 0.3 s of an event that plays is the one before that |
| Number, Go to Number | go to the event of that number |
| Event 1 to Event 9 | go to the event of that number, each from its own port |
| Position | where it is, 0 to 1 of the range |
| Seconds | where it is on its ruler, in seconds: into a gear's Clock In, the gear runs with the timeline |
| End | an event as the timeline comes to its end, each time round where it loops |

- **It holds its timeline by the node** (`Value::Cue`), as a clip holds its patch, and follows it into a
  duplicate and an import. Several may hold one. A new one has the project's first timeline.
- **It works with its tab closed**, with all that is cabled into it (`live_nodes`). What it plays may be
  out in the show, and a pad that stopped answering because a tab was put away is a fault nobody finds.
- **It jumps in one row of events**, picked at *Events* under the timeline's name (`Value::Lane`), or the first there
  is while none is. So chorus and verse are one row, the beats another, and two Timeline nodes may jump in
  either.
- **What jumps is under a heading that folds**, closed on a new one. A button says the name of its event, and is
  dim while there is none of its number. On a timeline of lanes an event is where every number stands at
  once, so nine pads are nine looks, and a Slew after a lane goes from one to the next.
- **The moment within the tick counts.** A press half way through one starts the timeline half a tick in,
  and End is fired as far into its tick as the timeline ended. So one timeline's End into another's
  Restart is the two on end, as long as both.
- **In a film** it plays the timelines beside the one being rendered, from presses that are in the film: a
  gear's, a Clock's, an End. It never moves the one that is being made into the film.

An [event row](ui.md#event-rows) presses these as a pad does: one at the end of a chorus into the
chorus's button, it goes round there until another is pressed, and into Pause it waits for a hand. What a
jump passes over is not pressed.

A timeline that is on the beat has its Restart from a Clock Divider, once in as many beats as it is long.

## Tags

`track`, `soundtrack` and `captions` stand for rows of a timeline, or some of its clips, in the graph
(`nodes/tag.rs`). Each is of one timeline and holds which rows and clips under one value, `of`
(`ValueKind::Tag`, a `timeline::tag::Of`). They are on the timeline's workspace, as an automation row
is, and on no canvas: a patch has the cable, and the library does not offer them.

| Node | Port | What it is |
|---|---|---|
| Track | `frame`, a texture | those clips alone at the timeline's playhead, the layers under a row, or all of the film, laid by the renderer |
| Soundtrack | `sound`, a sound | those sounds, mixed by the timeline's node, in an input for a sound |
| | `volume`, a uniform number | how loud those are there, published by the timeline's node, in any other |
| Captions | `text`, a text | the line of a row of captions that is there, and nothing between two, published the same way |

None has a CPU half or a shader of its own. `Command::Tag` makes one with its first cable, and a
second cable of the same clips or row is from the same one. A tag is gone with its last cable, and with
its row or its timeline. [media.md](media.md#a-tag-is-rows-and-clips-in-a-patch) has what is in them.

Cabled into a node, a tag is a picture or a number like any other: into an Input it is a picture, into
Color Range one to take a color from, into a Tap one to measure. A line of captions is a text like any
other: into a Text node it is what that sets.

## The rows of a timeline that are nodes

`automationrow`, `actionrow` and `noterow` are on their timeline's workspace and on no canvas, and the library does not
offer them. So is `rowinput`, which is no row but what [a row of sounds records](sound.md#recording-into-a-row): it
has a Left and a Right, holds which row it is of, and is there while it has a cable. Each of the three rows holds what
is on it under one value.

| Node | Holds | Ports |
|---|---|---|
| Automation Row | `keys`, a `timeline::automation::Automation` | `value`, the number at the timeline's playhead |
| Event Row (`actionrow`) | `hits`, a `timeline::hits::Hits` | `press`, an event down where one begins and up where it ends; `name`, a text, that of the last one; `progress`, 0 to 1 from that one to the next |
| Note Row | `notes`, a `timeline::notes::Notes` | `notes`, one cable that carries the pitch in Hz, the gate and the velocity of each voice (`nodes::voices`) |

An Event Row's press goes by what its timeline played on the tick and not by where the playhead is
(`Cue::spans`): from where it was put or had come to, to where it is, and round where it loops. So each is
pressed once however long the tick, and never by a playhead that is put past it. A Note Row does the same,
but that a note the playhead is put into the middle of begins there, as one does that it was stopped in when it goes on, and one it leaves by a
jump is let go.

## The library

| | |
| --- | --- |
| `Source` | `audioin`, `camera`, `screencapture`, `syphon`, `ndi`, `video`, `imagegif`, `turntable`, `drawingcanvas`, `mouseinput`, `gamepad`, `oscin` |
| `Generate` | `color`, `checkerboard`, `circle`, `polygon`, `star`, `plot`, `stripes`, `grid`, `polkadot`, `houndstooth`, `spiral`, `phyllotaxis`, `prideflag`, `lineargradient`, `radialgradient`, `mandelbrot`, `juliaset`, `lyapunov`, `sierpinski`, `perlin`, `simplex`, `worley`, `fractal`, `static`, `randomhurl`, `cellularautomata`, `slimemold`, `fluid`, `motion`, `particles`, `brickgame`, `worldcoordinates` |
| `Color` | `rgba`, `hsla`, `pickcolor`, `splitcolors`, `mix`, `layerblend`, `muxevent`, `muxnumber`, `cosinegradient`, `ramp`, `contrast`, `gamma`, `levels`, `invert`, `posterize`, `vignette`, `simplelight`, `saturate`, `vibrance`, `wavefold`, `palette`, `colorize`, `colormapping`, `colorshift`, `coloradjust`, `colorrange`, `colorcurves`, `mask` |
| `Transform` | `zoom`, `rotate`, `fisheye`, `translate`, `offset`, `mirror`, `stretchskew`, `perspective`, `polarcoords`, `rotozoom`, `shakycam`, `wave`, `whirlandpinch`, `kaleidoscope`, `tile`, `repeater`, `regionabsolute`, `regionsized`, `domainwarp`, `scatter`, `stamp`, `tunnel3d`, `wallpaper`, `geissflow` |
| `Effect` | `edgedetection`, `chromaticaberration`, `autoexposure`, `blur`, `sharpen`, `emboss`, `bloom`, `dilate`, `erode`, `heighttonormal`, `halftone`, `mosaic`, `dither`, `kuwahara`, `motionblur`, `radialblur`, `sincfilter`, `supersampling`, `streaks`, `pixelsort`, `stargate`, `glitch`, `datamosh`, `camcordercrt`, `colorformula`, `chromakey` |
| `Convert` | `luminosity`, `lightness`, `value`, `average`, `hue`, `saturation`, `chroma`, `red`, `green`, `blue`, `alpha`, `channelsplitter`, `sliderule`, `reframerange`, `slope` |
| `Tap` | `tap`, `sample` |
| `Math` | `formula`, `add`, `subtract`, `multiply`, `divide`, `min`, `max`, `sine`, `cosine`, `abs`, `ceil`, `floor`, `atan2`, `lerp`, `modulo`, `power`, `pythagorean`, `smoothstep`, `threshold`, `random` |
| `List` | `list`, `range`, `randomlist`, `circlepoints`, `gridpoints`, `get`, `length`, `reduce`, `lookup`, `resample`, `slice`, `join`, `reverse`, `sort`, `cycle`, `bands`, `lag` |
| `Text` | `text`, `textvalue`, `format`, `pickline`, `readnumbers`, `listtotext` |
| `Control` | `number`, `clock`, `oscillator`, `animation`, `automation`, `slew`, `lastframe`, `autogain`, `button`, `clockdivider`, `counter`, `adsr`, `smoothcounter`, `triggeredrandom`, `triggeredcolor`, `randomfire`, `euclideanrhythm`, `stepsequencer`, `xypad`, `stroke`, `crossing`, `timelineplayer` |
| `Gear` | `mastergear`, `ratiogear`, `time` |
| `Solid` | `model`, `sphere`, `box`, `torus`, `cylinder`, `capsule`, `octahedron`, `ground`, `union`, `solidsubtract`, `intersect`, `place`, `stretch`, `solidmirror`, `twist`, `bend`, `repeatgrid`, `repeataround`, `inflate`, `shell`, `paint`, `displace`, `surfacetexture`, `cone`, `hexprism`, `pyramid`, `link`, `gyroid`, `elongate`, `morph`, `stripes3d`, `heightgradient`, `menger`, `mandelbulb`, `boxframe`, `superellipsoid`, `ellipsoid`, `helix`, `slab`, `dodecahedron`, `icosahedron`, `stairsunion`, `columnsunion`, `solidxor`, `warp`, `foldplane`, `wrap`, `fold`, `scattersphere`, `noisedisplace`, `checker3d`, `proximity`, `facing`, `distancebands`, `extrude`, `revolve`, `heightfield`, `solidrender` |
| `Input` | `maininput` |
| `Output` | `output` |

The left column is the node's own `Category`, not a heading invented here: the Nodes menu is
`Category::ALL` crossed with `REGISTRY`, each solid's `Family` inside Solids, and the
workspace's kind deciding which categories lead and which are gathered under one
(`nodes::library::menu`). `Category::kind` says whose library a category is — the video
categories a video workspace's, Solids a solids one's, and Math, List, Text, Control, Gears,
Input and Output both — and that is all the browser filters by.

The `Convert` nodes are one macro over one table: a `VaryingColor` in, a `VaryingNumber`
out, eleven ways of asking a picture for a number per pixel. `decompose::CONVERSIONS` holds
each one's slug, label, float expression over `color` and the range that expression bounds it
to, and the macro reads its own entry out of it by slug, so a slug that is not in the table is
a build failure. **The same table is a `tap`'s
`measure` choices**, which is what stops the eleven quantities and the picker saying different
things about any of them. `luminosity` weights the channels the way the eye does, `lightness`
and `value` disagree about what makes a saturated red bright, and `hue`, `saturation` and
`chroma` are guarded on a gray pixel so a flat region reads 0 rather than turning the frame
to NaN. Every one reads the color's own channels, its input through the prelude's
`unpremultiply`, so half-transparent red reads a red of one and an alpha of a half.
**`channelsplitter` is the twelfth**, and it reads the same table: one color in and
`r`, `g`, `b`, `a` out of one node, taking its four expressions from the table's `red`,
`green`, `blue` and `alpha` entries by slug, so it cannot say anything the four nodes beside
it do not. **`sliderule` and `reframerange` are the thirteenth and fourteenth and read no color at
all**: they are the category's other two conversions, one number's range onto another's, and
they sit here because that is the question they answer rather than because they decompose
anything. **`slope` is the fifteenth and reads a number field instead of a color or a
number range**: the rise of its input per unit of distance along X and along Y, as two fields, by
central differences over a Distance in world units — two explicit reads of the input a side,
`uv + offset`, as `heighttonormal` takes its neighbors, since no node takes a screen
derivative. A linear field reads its constant whatever the Distance; a noise reads its
steepness, which cabled into `offset`'s X and Y is a refraction. It is not dual, because a
slope is a question about the neighborhood, and a uniform number has none.

The `Generate` family is five files grouped the way `decompose` groups: `shapes.rs` for the
things drawn around a center, `patterns.rs` for the ones that repeat across the frame,
`gradients.rs` for the two ramps, `fractals.rs` for the iterated ones, `noise.rs` for the
random ones. Every one of them is the `node!` macro except `checkerboard`, the hand-written
example above. `mandelbrot` and `juliaset` read Time and Offset on
their `map` output, where silvia read `u_time` directly, one cycle a drift of the orbit map,
a drift every two seconds at rest — [Timing](#timing) has the rule; `color`, `smooth` and
`mask` hold still, and `smooth` is the escape count over Iterations, 0 to 1, so more Iterations
darkens it and `color`. `lyapunov`'s `sequence` is typed free
text, like silvia's own field, and silvia's Random Seq writes it: a
[`Region::Buttons`](ui.md#a-nodes-own-buttons) row of one under the rows, rolling two to
eleven letters of `A` and `B`, both present, exactly as silvia's `randomSequence` does. A press
is a `SetSettings`, so it rebuilds the shader, is one undo step and is saved; it is a button and
not silvia's action input, because a cable that rewrote a `Code` option would rebuild the
shader every time it fired.

The five noises — `perlin`, `simplex`, `worley`, `fractal`, `static` — each compute a number
and then choose a color from it, so each publishes that number as `value`. `worley` picks
between the distance to its nearest feature point, one flat tone per cell, and the Voronoi
edges; `fractal` sums octaves of `simplex`; `static` redraws its whole field once a roll,
the whole cell `Time + Offset` is in. `perlin`, `simplex` and `fractal` walk their time axis
in lattice cells, the cell and the fraction apart (`time_cells`), and the three with `static`
carry the Repeat option that walks a circle instead ([Timing](#timing)); `worley` has no time
input at all.
Their gradient functions are `NodeDef::wgsl_utils`, so a shader with no noise in it carries
none of them.

**`cellularautomata` is the first `Generate` whose picture is computed on the CPU**, and the
shape it takes is the one every simulation here takes, wherever its steps run. Its `tick` holds the grid and publishes
two channels of it as a `Texture` output — `cells`, red for the cell and green for silvia's
trail map — and its `output` is WGSL that samples that texture and mixes the `Alive Color` and
`Dead Color` inputs by the trail, which is silvia's own `mix(deadColor, aliveColor, state)`.
**The state is the port and the picture is the shader reading it**, so the colors stay
patchable and changing one rebuilds nothing. `algorithm` picks between silvia's four rulesets —
Life, HighLife, Day & Night and Brian's Brain, which is three-state — and `gridScale` sizes
the world in silvia's sixteens; both are `Runtime`, because a rule is a lookup table and a
size is a reallocation and neither is WGSL. **The grid is a torus**, so every neighborhood
count wraps in x and y and `cells` declares `Repeat` and `Nearest` — silvia's own parameters
for this texture, and [the declared exception](rendering.md#texture-wrapping) to the
mirror-wrap rule: the picture tiles across the world, and a mirrored tiling would fold a seam
through a world that has none. `Step` and `Randomize` are actions, `Auto-Run` is silvia's
checkbox as a 0/1 uniform number so a gate can start the world, and `Init Threshold`,
`Trail Decay` and **Rate** — silvia's Steps/Frame, the key still `stepsPerFrame` — are the
rest of silvia's s-numbers as inputs. Generations are owed to the transport's `dt` at Rate ×
30 a second, silvia's 30 Hz rather than the frame rate, the fraction of one carried from tick
to tick so the pace does not depend on the tick rate; a tick's batch is cut to what the grid
can afford — at 256×256 that is six generations rather than twenty, because a `tick` never
waits.
**The grid is on the node**, as silvia's is: `cells` is a
[`Region::Preview`](ui.md#preview-and-on-node-render) region under the standard **Preview**
heading, so a press of `Step` changes something a hand can see without the node first being
wired to an Output and that Output put on a deck. Drawing *into* the grid, which silvia also
does, is not here: it needs pointer input on a node's body, which nothing has. **`Init
Threshold` is read when `Randomize` fires**, not as the knob turns — a cable on it would
otherwise refill the grid at frame rate — and the node's help text says so, because a knob
that appears to do nothing under the hand otherwise reads as broken.

`slimemold` is the same shape over Jeff Jones' Physarum rules: agents that sniff a scent
field with three forward sensors, turn toward the strongest reading or away from it, and
deposit as they move, with the field diffusing and fading under them. Its `trail` texture is
the field — red the scent against its own running maximum, alpha where an agent is standing —
`color` is silvia's `bg → trail → agent` stack, and `value` is the density the picture was
made from, which is silvia's `trail × Heatmap`. **Its world is a torus too**: an agent that
walks off an edge comes back on the other one, its sensors sniff wrapped cells, its deposit
lands on the cell it came around to, and the diffusion reads across every edge, so `trail`
declares `Repeat` — keeping `Linear`, because a scent field is smooth where a grid of cells is
not. `gridScale` and `population` are the `Runtime` options, because both are allocations;
`mode` picks Attract or Repel; and the
`Trails` and `Agents` ticks are the one pair of **`Code`** checkboxes in the library, since
what they change is which layers the picture's WGSL mixes. **It is stepped on the GPU**: the
agents, the field and the picture are the renderer's, the rules are compute kernels in the
node's own file, and the tick decides how many steps the one clock's `dt` is worth —
**Rate**, silvia's Speed, × 30 a second, paid every tick rather than in a lump — and publishes
them as passes; see [cpu.md](cpu.md#a-world-on-the-gpu). `trail` is therefore a picture the kernels drew
rather than a frame uploaded, bound to its consumers the same way. **silvia's two ways to
find a look are both here.** `Randomize` is an action input, as silvia's is, and rolls Sense
Angle and Turn Angle anywhere from 1 to 180 degrees and Sense Dist a whole 1 to 39 cells onto
the knobs through `TickContext::write_control`. silvia's nine presets are action inputs too,
under [a Presets heading](ui.md#options-and-the-file-button), each named for what it grows —
Veins, Ripples, Web, Scales, Neurons, Spots, Network, Haze, Strands — and each sets silvia's
values for the three knobs and the Mode. So a hand, a cable or a MIDI pad fires any of them,
and none rebuilds anything, since the knobs are uniforms and the Mode is `Runtime`. Both end in
silvia's nudge: the scent knocked back to nine tenths and one agent in eight thrown somewhere
else.

`fluid` is Plume's stable fluids, stepped on the GPU the same way: a velocity on a coarse
**Grid** (72 to 256 cells on the short side) and a dye on a finer **Detail** (512 to 1280), both
in the frame's shape, so a cell is square on screen. Each step is Plume's passes in Plume's
order — curl; vorticity confinement at **Swirl** with the buoyancy (**Rise**, dense dye lifting)
added in the same pass; divergence, with the edge cell mirrored at a wall so nothing flows
through it; **Accuracy** Jacobi iterations of the pressure starting from 0.8 of the last step's;
the gradient subtracted; then the motion and the dye each carried back along the motion and
faded, at **Motion Fade** and **Dye Fade** a second. The step is fixed, `1 / (Rate × 30)` s — a
sixtieth at the default Rate of 2, Plume's own — and owed to the one clock's `dt` with the
fraction carried, so the same pushes on the same ticks make the same fluid live or rendered. The
push is not a step's: it is added once a tick, for the tick's own `dt`, ahead of the steps, so
one held for a single tick lands whole at any tick rate — above 60 a second some ticks owe no
step at the default Rate, and would never read it. Swirl confines at half Plume's strength,
which keeps the eddies the size they were when the looks were made at Rate 4. Its units are
worldspace's: a speed is units a second on a frame 2 tall. **What moves it and what colors it
are fields** — **Push X** and **Push Y**, added to the motion every second in units a second
squared, and **Dye**, a color added every second whose alpha is density, capped at 6 as Plume
caps it — read through two inlets ([rendering.md](rendering.md#simulations)), so anything that
draws can push it: a Stroke, a knob for a wind, another Output's frame. Its four outputs sample
its layers: **Dye**, HDR and premultiplied; **Flow X** and **Flow Y**, the velocity; **Curl**,
the spin in radians a second. They are the world the tick before left, as an Output's `frame`
is, so its Dye may go through any picture nodes and back into its own Dye input. **Edges** is
Plume's closed **Wall** or **Wrap**, where every read goes round and the outputs are read
through the repeating sampler, so the fluid tiles. **Clear** is Plume's 0.6 s fast fade, not a
cut. The dye is the node's own preview.

`stroke` turns moving points into the pictures a fluid wants, Plume's finger. **X** and **Y**
take lists of up to 64 points, stretched over each other; the CPU half holds where each was last
tick and publishes this tick's segments as a list under its own key, which its WGSL reads
through `CompileContext::own_list_quads`, a point's eight numbers as two `vec4f`s. **Shape** is
a soft capsule along each point's path since last tick, Plume's Gaussian of **Radius** across
it, so a fast drag is a line and not dots; **Push X** and **Push Y** are each capsule times its
point's velocity times 38 a second — the rate Plume's splat drags the fluid at — summed, with an
outward kick of **Burst** units a second at the brush's edge on the tick **Down** goes up,
spread over that tick's length, which a Fluid adds whole; a press on a tick of no length, paused
or landing from a seek, keeps its kick for the first tick that has one. **Travel** is the
distance the points have covered, to walk a palette as Plume's hue walks. Uncabled, Down is one
and the stroke always paints; a point new this tick, and every point on the tick Down goes up,
starts where it is rather than streaking in from where it last was.

`motion` measures how a picture's brightness moved since last tick, as three number fields
that a Fluid's Push, an Offset or a Mix can read: **Amount**, how much it changed, 0 upward;
**Flow X** and **Flow Y**, which way, in worldspace units a second on a frame 2 tall with y up.
**It measures brightness, not objects**: a light dimming reads as motion, and a patch of one
color moving reads only at its rim. The picture comes in through an inlet at twice the **Grid**
(36 to 128 cells on the short side, 48 by default: motion wants no detail) and each cell reads
the mean of four texels, so a camera's grain is averaged before it can look like movement.
Each tick takes **Threshold** off every cell's change, so a change under it reads as none and
one over it by what is over; solves, over a **Smooth** window of cells out from each cell (0 to
8, 2 by default), the Lucas–Kanade system `(Σ g gᵀ + λ) v = −Σ It g` of the slope `g` and the
change `It`; and multiplies by **Sensitivity**. A tick of no time takes no step and the first
tick only remembers the picture. The outputs are the world the tick before left, as a Fluid's
are. A camera slower than the clock gives one tick in a few the whole change and the rest none,
so the mean is right and a single tick is not smooth; a move of more than about a cell between
two pictures reads slow, which a smaller Grid raises the limit of. Same frames, same clock,
same fields to the last bit.

`datamosh` is a picture put through a codec whose stream is tampered with, live and with no codec. A codec sends a
picture whole once and then only how it changes: where each block was in the frame before, and what is still
wrong once every block has moved. The node finds both between the input a step ago and now, and
keeps a picture of its own that nothing but those changes moves. While none is lost its picture is the input.

- **A cut is lost by itself**, with **Cuts** at *Smear*, so the shot before is dragged about by the motion of the
  one after. A cut is a step on which over a fifth of the blocks are found nowhere near where they were and the
  whole is far off. *Show* lets the new shot through. After a blank picture there is nothing to smear, and what
  comes is shown.
- **Break** loses the changes for as long as it is down: the picture stands, and what moves after it is let
  go drags it. **Glide** makes the last change over and over. **Clean** takes the input whole.
- **Stretch**, 1 to 8, makes each change that many times. **Residue** is how much of what motion does not explain
  is added; at 0 the new shot gives its motion alone and none of its color.
- **Blocks** are 8, 16 or 32 texels, and **Size** is the short side of its picture. It steps at **Frames** a
  second. A step on which the input has not changed at all is none, so a video slower than Frames is one
  change a frame of its own, and Glide has a real motion to go on with.

Its colors are 0 to 1, as a video's are. Same frames, same clock, same picture to the last bit.

`particles` is free points carried by any two number fields, drawn as soft dots into a long
exposure: Plume's particle looks — Stardust, Fireflies, Snow — as one node, stepped on the GPU
the same way, at a fixed `1 / (Rate × 30)` s owed to the one clock. **Flow X** and **Flow Y**,
in units a second, and **Spawn** are fields read through one inlet at the trail's size, so
what carries the points may be a Fluid's flow, the Slope of a noise turned a quarter round, a
swirl of maths or two knobs for a wind. Each step a point is carried by the flow times
**Speed**, drifts by **Gravity X** and **Gravity Y** (scaled per point from 0.55 to 1.45, as
Plume's is) and wanders on a slow loop of its own at **Wander**; it lives about **Life** seconds,
two thirds to one and a half of it by its seed, fading in and out, and 0 lives forever; and its
speed is smoothed as Plume smooths it. **Spawn is where a point is born, by rejection**: a
random place is kept with the chance Spawn holds there, up to sixteen tries, and a point that
found nowhere waits unseen and tries again next step — so an Edge Detection of a camera,
through Luminosity, sheds sparks off its edges, and a Spawn of 0 births nothing. Uncabled it is
1, anywhere. **Edges** is **Respawn**, a point that leaves the frame born again, or **Wrap**, where
it comes in on the other side and the output reads through the repeating sampler. Every number
a point moves or shines by is a function of the point's own seed and age, never a clock, and
every random one is hashed from the step's seed. Each step the trail is faded at **Fade** a
second (0 keeps it whole) and every point is drawn into it by
[the drawing pass](rendering.md#simulations), a quad each blended one and one: Plume's dot,
brightest at its middle, **Size** pixels across at the reference height and larger as it
moves, faded by its life, pulsed at **Twinkle** on a rate of its own, its light **Brightness**
times its speed's share by **Speed Glow** — 0 is as bright still as moving, 1 is dark when
still, Plume's Stardust — and a dot too small to cover a cell drawn a cell across at its own
energy. Its color is read from **Colors**, a color list handed to the kernels as the tick's
table: by the point's seed round the list as a ring, by its speed from the first to the last,
or both as Plume does (**Color By**), and Ramp's five where nothing is cabled. **Count** is how
many of the 250,000 points the world holds move and draw; raising it births only the new ones.
**Detail** sizes the trail as Fluid's sizes its dye, **Clear** is Fluid's 0.6 s fast fade on
the trail, and **Trail** out is HDR and premultiplied, its alpha held to 1, and the node's
preview. A step adds Plume's frame of light times `step × 60`, so a Rate draws as bright as
another.

`brickgame` is the third, and it is the one that plays. Its `field` texture is the game
rasterized into a 300-square frame, `color` mixes `Foreground` over `Background` by the ink,
and `mask` is that ink as coverage — both clipped to the background outside a hairline
border, silvia's, which is what keeps a square field square in an Output of any shape. The
paddles are **`Action` inputs read as levels**: `ctx.pressed` for the hand and
`action::level_after` for whatever the cables last said, so a gamepad button, a sequencer lane
and a finger are the same thing to it. `score`, `bricksLeft` and `ballVelocity` are uniform
numbers the graph can drive anything with, and `brickBroken`, `ballLost`, `gameWon` and
`gameStarted` are one-frame gates: `Down` on the tick it happened, `Up` on the next, because
[an action is a gate, not a pulse](decisions.md#an-action-is-a-gate-not-a-pulse) and a moment
is the narrowest gate there is. silvia advances the game by a fixed step per animation frame;
here the step is `dt x 60`, bounded at four of silvia's frames, so it plays at silvia's pace
on any display and a late frame cannot tunnel the ball through a brick. `Launch Speed` and
`Paddle Width` are ports whose defaults are the numbers silvia hard-codes over its own dead
`values`. **The field is on the node**: `field` is a
[`Region::Preview`](ui.md#preview-and-on-node-render) region under the standard **Preview**
heading, because a game is the one node in the library where not being able to watch it is
not being able to use it. The knob that launches the ball is `Launch Speed` and the live
readout is `Ball Speed`: silvia calls both Ball Speed, and one thing you set and one thing
you read cannot share a name three rows apart. The key under `Launch Speed` is silvia's
`ballSpeed` still, so no saved patch has to be patched.

**`Effect` is the category that reads the picture somewhere other than under the fragment**,
and `Color` is the one whose answer is a function of the texel under it and nothing else.
That test, not silvia's menu, is what splits its `Effects` heading of thirty-three: `contrast`,
`gamma`, `levels`, `invert` and `posterize` are color maps however dramatic, and so is
`vignette`, whose factor comes from `uv` and whose color comes from the one texel it was
handed — it publishes that factor as `mask`. `blur`, `sharpen`, `emboss`, `bloom`, `dilate`
and `erode` are in `convolve.rs` because each reads a neighborhood, and `halftone`, `mosaic`
and `dither` are in `screentone.rs` because each reads a *cell*: what a fragment gets depends
on where it sits inside a tile. `dither` is the furthest from a color map of the three — it
takes a `VaryingNumber` field and two colors rather than a picture, and thresholds the field
against an ordered pattern over the pixel grid. `posterize` is the one on the line: its
Pattern and Scale are silvia's Color Dither, so at a scale wider than a pixel it reads its
input at the cell's center — but the default scale *is* one pixel of a 720-high frame, which
is the texel under the fragment, so it stays a `Color`.

**What is nonlinear in a color works on its own channels**
([decisions.md](decisions.md#colors-in-the-graph-are-premultiplied)). The color maps, the
recolorings, `palette`, `wavefold` and `halftone` take their input through the prelude's
`unpremultiply` and hand their answer back through `premultiply` at the input's alpha, so a
half-transparent picture comes out as the opaque one would, scaled by its alpha. A node that
builds one color out of several samples — `glitch` and `chromaticaberration` splitting the
channels, `edgedetection`, `kuwahara`, `emboss` and `sharpen` — reads each sample's own
channels and premultiplies the result at the center's alpha, so no channel outgrows its
coverage across an edge of alpha. A luminance a node compares or thresholds — `bloom`,
`dilate`, `erode`, `heighttonormal`, `pixelsort`'s keys — is the own color's. The sums are
left as they are: a blur, a bloom's gather and its add-back, a `vignette`'s factor and every
`mix` are exact on premultiplied colors.

`streaks` is `motionblur` along a field that turns: line integral convolution. From each
pixel it walks half of Length forward and half backward along the **normalized** X and Y,
re-reading both at every step at the point reached, and averages the picture it meets there,
so a swirl combs the picture round it where a line through the pixel could only blur it one
way. Length is the whole streak in world units and the field's size does not matter, only its
direction; where the field is zero the walk stops and the pixel keeps its color. Samples, 8,
16 or 32, is an option, as every loop's bound is, and is the number of reads of the picture:
the field is read twice that, and the tooltip says so — at 32 everything upstream of the
picture runs thirty-two times and everything upstream of the field sixty-four, so it earns the taps
warning at 16 and 32 by itself.

`pixelsort` is the third shape an `Effect` takes, and it is its own file: it reads the
picture along a **run** rather than over a patch or inside a cell. Each row or column is cut
into chunks at hashed boundaries and the pixels of a chunk are sorted by brightness or hue,
so a fragment's color is whichever of its chunk's pixels sorts to its place. Chunk Size is
the loop's bound and so an option with its sample count on each label — at 64 that is
sixty-four samples of everything upstream per fragment and an insertion sort over them,
which makes it the most expensive node in the library. Its `mask` is where it sorted, 0
where a chunk's contrast fell under Threshold and the picture passed through. silvia's New
Seed button is a `seed` knob here, which a Triggered Random re-rolls and a moving number
animates — silvia's Animate switch was the second of those, so it is not a row.

**Color Adjust (`coloradjust`) sets a picture right**: its light, with Exposure, Contrast,
Highlights, Shadows, Whites and Blacks, and its color, with Temperature, Tint, Saturation and
Vibrance. Each number is 0 where it changes nothing, so a new node is the picture as it was, what is
over white with it, and all ten are one pass. Exposure is in stops and goes 4 either way; the rest go
1 either way, and a cable past that is held to it.

- **The order is fixed: the light, the tones, the contrast, the color.** It is the order a picture is
  made in: a lamp and a lens come before what is done to the picture they made, and how strong a
  color should be is judged on the light it ends up with. The order the numbers are turned in does
  not matter.
- **Exposure, Temperature and Tint work on linear light**, as a stop and a lamp do. The transfer
  curve is a power, 2.2, the one `palette` reads by, so a gain on the light is a gain on the stored
  channel and nothing is decoded. A gray comes out of Temperature and Tint as light as it went in.
- **The tones, the contrast and the color work on the channels as they are stored**, which is near to
  how light a thing looks. In linear light the middle of a slider would be nearly white.
- **Exposure up bends under white.** Up to 0.6 it is the gain alone, a stop being a stop, and above
  that it bends so that white stays white and two bright things that differ go on differing. Whites up
  bends from 0.75. Exposure down is the gain alone.
- **No hue is bent.** A curve on each channel by itself moves the one in the middle by more or less
  than the other two, and orange turns yellow. Here the lightest channel and the darkest go through
  the curve, and the third stays as far between them as it was. The tones scale all three by what
  became of the lightest. Contrast up is half of each, since all of it in the channels makes every
  color stronger and skin orange.
- **No halo.** It looks at one texel, so there is no neighborhood to bleed from. A curve that is steep
  just under white makes one all the same: in a sunset red is full near the sun and still rising
  around it, and a steep curve draws that edge as a ring. So Highlights down is a shift that leaves
  the slope at the top alone, which takes white down with it, and Whites brings that back.
- **Saturation up is more dye**: the lightest channel is held and the others go down, a strong color
  by less than a weak one, so none is ever full and none is clipped. Down, it goes to the gray that is
  as light, by the Luminosity node's weights. **Vibrance** gives most to what has least color, and to
  reds, oranges and yellows, where skin is, four tenths of what the others have.

It is a node beside `contrast`, `levels`, `saturate`, `vibrance` and `colorshift`, and does not use
their code. Those map every channel by itself, or stop at a full saturation, and clip, which is right
for a patch that wants exactly one of them and is what goes wrong with five in a row.

`colorrange` keeps the colors inside a band of hue, a band of saturation and a band of brightness,
and makes the rest clear. A band is a **middle and a Q**, as an audio analyzer's is, and its row is
[a graph with one dot](ui.md#the-color-bands). `NodeDef::bands` names the numbers, and the canvas
knows the node by that alone.

- **A band reaches the length of its graph over its Q** to each side of its middle: 1 for
  saturation and brightness, and a half for hue, which goes round. So a Q of 1 takes in everything,
  wherever the middle is. Past that it fades over **Softness**, a share of the same reach.
- **The mask is the least of the three**, or 1 minus that where Keep is Outside. **Color** is the
  premultiplied picture times the mask, so a pixel half kept is half as opaque, and laid over the
  picture it was taken from the two are that picture again.
- **A gray has no hue** and counts as the farthest from every one. A color with little saturation or
  little light counts as nearly as far, so the noise in a black sky is not kept as red.
- **The Color holds no value.** Its swatch is the color the three middles make, and one picked is
  written to the three. A color cabled in is the middle of every band that has no cable of its own.

A clip into Color Range into a Blur into the Output is that blur on those colors alone, as it is of
any picture.

`colorcurves` reads one of hue, saturation and brightness and changes one of them, the same or
another: Hue vs Hue turns the green of a picture to pink. The curve is flat but for its **handles**,
and a flat curve gives back the picture it was given.

- **A handle** has a place along what is read and a change from -1 to 1: half a turn of hue either
  way, or a saturation or a brightness from none to twice what it is, and no brighter than white.
- **Width** is how far a handle reaches, falling off as a `smoothstep`. Between two the curve is a
  mean that goes through both, however close they stand.
- **Where hue is read a color counts by its saturation and brightness**, so grays and black stay as
  they are, and so does skin while a far color is turned.
- **The handles are the node's own value**, a `Value::Points` as Automation's recording is. The
  node's tick publishes them as a list of its own, which the shader reads (`own_list`), so moving one
  builds nothing.

`NodeDef::curve` names the parts, and the canvas draws [the graph](ui.md#the-color-curve) on any node
that has one.

`chromakey` keys a soft edge as the mixture it is. Motion, hair and the lens make pixels that are
a share `a` of the person and the rest of the screen, and the node works out `a`, takes the
screen's share out of the color, and lays what is left over the Background at `a`. For that it
has to know the screen's own color at that place, which is darker in a corner and duller in a
shadow, so it reads the picture at the fragment and at eight places around it, a tenth of the
frame's height away, and takes the mean of what is near the Key Color. Inside a person, where
no reading is the screen, the Key Color stands in, and so it does where one reading alone is:
that one may be on the person's own soft edge, and half a screen. It is an `Effect` for that, and
nine samples of everything upstream.

How far a color is from the screen is the larger of two measures. Both are 0 at the screen and 1
about as far from it as gray is, so one Threshold and Softness fit every green, and picking the
screen's own needs nothing else touched:

- **Four fifths of its distance**, the difference of the two in YCbCr divided by the screen's own
  chroma, plus a fifth of the difference in luminance. What lies on past the screen in its own hue
  is left out, since more light on a screen makes the same green stronger. The default Key Color,
  `#38b048`, is a camera's green, and cuts a pure one too. This keeps a lime or a teal shirt, and
  is all a red or a gray key is measured by. A gray key has a chroma of 0.1 to be divided by.
- **What is missing of the screen's lead**, for a green or a blue key. The lead is how far the
  screen's channel is above a limit halfway between the mean of the other two and the larger of
  them. It mixes as light does, so half of a gray jacket before a screen has half its lead.

**Threshold** is the distance from which on a color is whole, 0.75, and **Softness** is how much
of the way there the edge takes, 0.9, as a straight line. At 0.75 a gray jacket with a quarter of
the screen's light on it is still solid. An edge of a person who leans from the screen's hue, as
skin does from green, is whole from a little over half its share on, which leaves it slightly wide.

**Spill Suppression** works on all that is kept, since the light a screen throws lies on skin and
cloth the key keeps in full. What lead is left is the screen's light, and as much of the Key Color
is taken off as makes it. A limit of the mean alone turns yellow orange, and of the larger alone
leaves a green rim on skin. Its default is 1, all of the light. Lower keeps more of a teal
or a lime shirt's own color, and 0 leaves what is kept as it is.

The measures read the picture's own color, unpremultiplied, and what is kept, scaled by the
picture's alpha, is laid over the Background by Porter–Duff over. The
Background is clear until one is chosen, so the node cuts a hole; with one, it shows through a
transparent picture as it does through a keyed color. It publishes the key as `mask`, 1 where the
picture stays, so Mix and Layer Blend can do the stacking.

**Mask (`mask`) shows a picture through a shape**: a Line, which keeps one side of it, a Band, a
Circle, a Rectangle, a Heart or a Star. The shape has a place, a Width and a Height, a Rotation and a
Feather, each a port, and Invert keeps what is outside it. A new one is a circle in the middle, a
third of the frame's height either way. What is left is the picture times the coverage, whole colors
as the graph holds them, so a picture that was half transparent is half transparent inside the shape;
the coverage is the `mask` beside it. It is a `Color`, as it reads the
texel under the fragment and no other.

- **A feather is as wide all the way round.** The coverage is a ramp of the distance to the outline
  after the shape is stretched, and it is centered on the outline, so a feather does not make a shape
  larger. The distances are true ones. An oval has none that can be written down, and is stepped to
  in three steps.
- **An edge is one pixel of a 720-high frame at its hardest**, at a Feather of 0. No node reads how
  many pixels it is drawn into, so an edge is as wide a part of the picture in a small window as in
  an export.
- **A shape closed to nothing leaves nothing.** Thinner than its feather it fades, so a Band can open
  from a Height of 0.
- **A Star and a Heart are regular at a Width and a Height that are equal.** A Star's points are on
  the oval of that size, and it turns about its middle, so it spins in place.
- Round is for a Rectangle alone, and at 1 its shorter side is half a circle, as a clip's is on a
  timeline. A Line has no size, and a Band only a Height.

It is a node beside `regionabsolute` and `regionsized`, whose rectangle does not turn and which say
what is drawn outside it, and beside `circle` and `star`, which draw a shape in a color and take no
picture.

`stargate` is the one `Effect` that reads a *second* picture somewhere other than under the
fragment. A thin slit shows the live picture and everywhere else is last frame, shifted along
the slit's own normal in opposite directions on its two sides. silvia samples the frame
history of whichever Output it was drawn into; here **last frame is a port**, so an Output's
Frame Out is cabled into it and the node drags any picture rather than only the one it sits
in. Its `mask` is the slit's coverage, **Position** places the slit, and the drag is
**Drift**, its key silvia's `speed`, in pixels of a 720-high frame per
frame — silvia steps one texel of the real output, which is a different speed in every
Output. Nothing on the node accumulates: the integral of the drag is the loop itself.

**A sampling radius is a `VaryingNumber`; a kernel size is an option.** A radius scales an
offset and changes no code, so a cable drives it. A loop's half-width *is* generated code, so
it is an option, and every loop in `convolve.rs` has a constant bound as a result. These are
single-pass and therefore quadratic — there is no intermediate target to separate a blur into
two passes — so a half-width of `r` is `(2r+1)²` reads of everything upstream, and the
tooltips carry the counts.

`layerblend` sits beside `mix` rather than replacing it. `mix` crossfades two colors by one
amount; `layerblend` composites a foreground, scaled by an opacity, over a background through
one of nine layer modes, by the W3C's compositing formula on premultiplied colors:
`fg·(1 − bg.a) + bg·(1 − fg.a) + fg.a·bg.a·B`, where `B` is the mode's blend function of the
two layers' own colors. Normal is Porter–Duff over, every mode blends only where both layers
cover, and opaque layers at full opacity draw silvia's modes. Its Normal mode is not the
crossfade, and a feedback patch wants the crossfade. `mix` also carries three of silvia's eight crossfades as its `method` option —
the plain mix and the two luminance fades, the three whose answer is a function of the color
under the fragment — and its fader warp as `curve`, both `OptionKind::Uniform` so a change is
a uniform write and not a rebuild; `amount` stays the port, 0…1, and `curve: fader` is what
reads it as silvia's −1…1 fade would. The five that sweep across a screen — the wipes, the
checkers — are [the Main Mixer's](rendering.md#the-mixer), which has all eight.
`cosinegradient` is Iñigo Quílez's `bias + amp · cos(2π(freq · t + phase))`: a
number in, a color out, so a mask or a noise's value becomes a ramp. It is drawn as silvia
draws it — a gradient strip and the three channel curves over a grid of the twelve
coefficients three across under R, G and B — and the twelve are the node's own values rather
than ports, so what a cable can reach is what goes through the palette and what drifts it.
Time and Offset shift the three cosines' own phases together, in cycles of the palette: still
on a new node, as silvia's Cycle of zero is, Offset placing the palette and a Speed turned up
or a gear cabled into Time drifting it; the strip on the node drifts with it. Phase on this node is only the grid's
per-channel coefficients. **Freq is a whole number, 1 to 4**, stepping by one: a shift scrolls
each channel's wave along the number's 0 to 1, and only whole waves in that span meet themselves
at its ends, so a Freq that is not whole drew a seam at the strip's edge, and in any picture fed a
number that wraps, while the shape between the ends changed through the cycle. A flat channel is
an Amp of 0. The shader and `cosinegradient::eval` round a stored value half up and clamp it to
1 to 4, so a value loaded or set past the knob draws what the knob would. **`ramp` is its
other half, the colors taken from a list**: a number walked through a `ListColor` — an HSLA
over a Range, a Rainbow — where 0 is the first color and 1 the last, the rest evenly between.
*Interpolation* is Smooth (a smoothstep per pair, so each color is a plateau the number
slides through), Linear or Steps (each color held for its equal share); *Ends* is Clamp, or
Cycle, which makes the list a ring so that 1 is the first color again and a gear's Phase
walks it round forever ([decisions.md](decisions.md#a-ramps-ends-and-its-colors)). The lerp is
of the premultiplied colors, so a transparent stop fades. The list reaches the shader as every
color list does, at most 256; nothing cabled into Colors walks a built-in five, and a single
color cabled in is a list of one. No node makes a color list by hand: HSLA and RGBA over
number lists are the two that make one. `reframerange` maps
`in[min, max]` onto `out[min, max]` with all four bounds as ports
and an optional clamp, and carries silvia's five named bases — 0 to 1, 0 to 360, -1 to 1, 0
to 255, 0 to 2π — as two rows of buttons in a region of its own, `widgets::ranges`: a press
writes the two bounds through `SetControls` and lets go, so the conversions a patch asks for
over and over are one press rather than two typed numbers and the bounds stay knobs something
can drive. The Swap under them exchanges Output Min and Output Max, which is how this node
runs a map backwards. silvia's `sliderule` is the same map with the bounds *picked* rather
than written, one basis each side and a per-side invert, and it is filed beside it: what it
shows on the canvas is the range an instance is in — *From 0 to 1, To 0 to 360* — where
`reframerange` shows four numbers. Its picks are `OptionKind::Code`, so the shader carries
the one arithmetic they name rather than silvia's branch over two `int` uniforms. Both are
`Convert` and both are dual, so either maps a uniform number onto a uniform number on the
CPU.

**`muxevent` and `muxnumber` are the same four inputs under two hands.** `muxevent` walks its
channel on `next` and `prev`, jumps to one of the four on `rand` and returns to the first on
`reset` — silvia's three buttons plus ours — and publishes the channel as a `UniformNumber`,
counting from one so the number reads as the row labels Input 1 through Input 4 do. That
output declares `OutputDef::integral`, which is what draws it with no decimal places: a count
is not a measurement, and two zeroes on a number that only lands on whole ones say otherwise.
`muxnumber` takes the same choice from a number instead, which is where the crossfade lives —
`mode: switch` wraps the whole number round the four, `mode: crossfade` clamps it and blends
the two either side of the fraction, with the fourth fading into itself rather than back round
to the first. The asymmetry is silvia's and deliberate: a counter wants to come round, a fader
does not want to slam home. `mode` is `OptionKind::Uniform`, because a fade turned into a cut
mid-set must not rebuild a shader.

**`Transform` is the category a distortion is in.** A distortion moves the sampling
coordinate, which is what the category is defined as; how wild the result looks is not a
different kind of operation. So `wave`, `whirlandpinch`, `kaleidoscope`, `tile`, `repeater`,
`domainwarp`, `scatter` and `tunnel3d` sit in `distort.rs` beside `zoom`, `rotate`,
`fisheye` and the eight in `transform.rs` below them — `translate`, `offset`, `mirror`,
`stretchskew`, `perspective`, `polarcoords`, `rotozoom` and `shakycam`, silvia's own Transform
family and `offset` — and each of the nineteen reads its input at a coordinate of its own:
through the macro's `at`, or,
for the four with Per copy rows, which the macro has no form for, through a body written out
by hand. `translate` is the plain slide, and `offset` the same read scaled and signed the
other way — the picture at `uv + Amount · (X, Y)`, so a positive X reads further right and
the picture moves left — made for the fields something computed rather than a distance
typed: a Slope's X and Y for refraction, a noise for haze, a flow for a picture carried
along ([decisions.md](decisions.md#offset-is-translate-with-an-amount)),
`stretchskew` a scale per axis and a shear, `perspective` a divide by a leaning plane,
`mirror` a fold or a flip about a line through a center it can place, and `polarcoords` the
remap between straight and round coordinates in four directions, the two into round ones
each also Smooth, which folds the input's width around the circle as a curved mirror where the
plain mode cuts its two edges together; `rotozoom` and `shakycam`
read Time and Offset in their 20π cycle — a quarter of it on Shaky Cam's Y — where silvia
read `u_time`, and Rotozoom's Turns
says how many turns a cycle makes. `tile` wraps the whole
plane onto one rectangle; `repeater` lays one bounded rectangle out in a finite grid over a
background, and publishes `mask` — *Grid Mask* on the row, silvia's name, since a patch where
three nodes publish a Mask needs to know which one a cable came from — for where a copy
landed. `scatter` lays each of its copies over what is already under it, Porter–Duff over,
starting from its background; Density, Presence, Jitter, Scale and Seed decide where its
copies fall and which show. `regionabsolute` and `regionsized` are one crop reached by two sets of handles, four
edges or a center and a size, in `region.rs`: outside the rectangle is a background color, the
rectangle tiled, the rectangle mirror-tiled or the edge smeared out, and the coverage is the
`mask` beside the picture. The background color is behind the input too, composited
premultiplied, so it shows through wherever the input is transparent. `domainwarp` and `tunnel3d` read Time and Offset where silvia
read `u_time` and drove a CPU phase accumulator respectively: the warp in lattice cells with
the noises' Repeat, the tunnel in flights of 64 units of camera depth on its retuned path,
which comes back every flight while the depth wraps, its Helix every quarter. The tunnel's
wall reads only the input's middle, −1 to 1 each way: Cartesian wraps that square's width once
around the tube and its height along every 4 units of depth, and Polar reads the disc of
radius 1, angle around and radius along, so a pattern reads coarser on the wall than in the
frame; the tooltip says so.

**The picture repeats vary their copies by the solid repeats' Per copy rows**, in two
dimensions ([Repetition](#repetition)): Offset X and Y, Turn, Scale X and Y and Color, under the
same keys and labels and the same folding heading. A copy reads its picture at its own uv,
measured from the copy's center, moved by the Offset, turned by −Turn about that center and
divided by the Scale on each axis, and what it reads is multiplied by the Color, premultiplied,
so the Color's alpha is the copy's opacity. A negative Scale flips the copy: a list of 1 and −1
into Scale X mirrors every other one. Mirror takes no rows, since its copies are reflections of
one picture.

| node | the copy | its rows' item |
| --- | --- | --- |
| Tile | the tile, column and row | endless: `(column + row) mod n` |
| Repeater | the cell | counted: `row · columns + column` of rows × columns, from the bottom left |
| Kaleidoscope | the wedge, counted round from the angle's zero | counted: of Segments |
| Scatter | the lattice cell, the layer added | endless: `(x + y + layer) mod n` |
| Stamp | the stamp | counted: of Count |

**A copy is cut at its cell.** Tile, Repeater and Stamp's folding layouts read the one cell a
fragment is in, so a copy its rows move or grow past the cell is sliced at the cell's edge;
Tile and Repeater draw nothing outside a copy's rectangle, Tile transparent and Repeater its
background. A Kaleidoscope's rows move, turn and size what its wedge samples about the center,
and the wedge's edge is its cut. Repeater's Rows and Columns and Kaleidoscope's Segments are
count rows: a list cabled in is a count of its length, as Count is on Repeat. Repeater lays a
copy over its background, so a half-transparent picture or Color shows the background through
it.

**Stamp** (`stamp`, `nodes::stamp`) copies its Picture's middle square, −1 to 1 each way, Count
times, each Size across, over its Background. Its **Layout** is Grid — rows of Columns from the
bottom left, Spacing apart, centered — Ring, round a circle of Radius from the angle's zero, Line,
along x Spacing apart and centered, or Points. **Grid, Ring and Line fold**: the stamp a
fragment is in comes from its uv, so the Picture is read once a fragment whatever the count,
and **Overlap** reads the neighbors as well, two on a ring or a line and eight round a grid
cell, for a copy moved or grown a little past its cell. **Points puts copy i at its Offset**,
so lists into Offset X and Y are where the copies go, and a fragment loops over every copy, at
most 256 ([loop-bounding.md](loop-bounding.md#stamps-cap)); a copy's box rejects a fragment
outside it before its picture is read. The last copy is in front: copies composite front to
back from the last, `acc + copy · (1 − acc.a)`, the background goes under them all, and Points
stops at a fragment already covered. Count takes a list's length.

`slew` is the reference CPU node: three `UniformNumber` inputs — `input`, `rise` and `fall` —
one `UniformNumber` out, and a `tick` that integrates `dt`. `Shape` picks which of the two
smoothings it is: `Rate Limit` leaves at a constant speed and arrives with a corner, and
`Ease` is the exponential approach silvia buried inside its Smooth Counter, `1 − exp(−rate ·
dt)` of the remaining gap each frame, so it slows as it lands. The same two knobs read as a
speed in one and as an approach rate in the other, which is what keeps a fall slower than a
rise in both. Its output is dual as Last Frame's is: a list in is a list out, each item followed
by its place, and a sound is followed at every sample. [Last Frame](#last-frame) remembers by the frame instead.
`audioin` publishes level, peak,
three bands and three lists of the sound, smoothed only as much as its control asks —
zero by default. `Device` is the default input, what the computer plays, or an input by name, and
`Channel` all of it or one input of an interface by number
([media.md](media.md#a-device-and-a-channel-at-the-audio-in-node)). `camera` publishes a V4L2 device, or the GStreamer test pattern, as a
texture; `auto` probes for the first node that can capture, since `/dev/video0` is an
output-only loopback on any desktop running OBS. Its icon is silvia's camcorder, `📹`, not a
still camera. A 4:3 camera in an Output of another shape mirrors out to the sides rather than
reading a clamped edge — [the texture's own wrap mode](rendering.md#texture-wrapping), not an
option on the node.

`screencapture` is `camera` with the desktop's picker in front of it: each node holds a
portal session of its own, asked for when the node opens and given up with the node, so a mix
can carry two windows at once. The panel's screen source stays what it is — one capture for
the rig, read by as many `maininput` nodes as want it — and this is the node for the second
window. There is no Start button: opening the node puts the picker up, *Choose Screen* puts it
up again and *Stop* ends the session, both of them `Action` inputs so a sequencer can press
either, and the status line says which of the three it is in. Nothing is resumed from a saved
token; see [media.md](media.md#screen-capture-as-a-node).

`syphon` is a picture another app on the machine publishes over Syphon on a Mac or Spout on
Windows, one server a node, so a patch can take several — Resolume's composition in one
corner, a VDMX layer in another. It is labelled *Syphon* or *Spout* as the machine names it
(`platform::syphon::NAME`) and saved as `syphon` on both. Its `Server` menu lists what the
machine's directory has now, by "App – Server" on a Mac and the sender's name on Windows, which
is what the node saves; one that is not running is waited for and taken up when it starts, and
the status line says which it is doing. **Flip** reads the surface the other way up from the
convention's row order, Syphon's bottom row first and Spout's top row first, and
**Transparent** keeps its alpha rather than reading it opaque. Each frame is copied into a
texture of the node's own, since the server draws into its surface again. Linux has neither:
the library does not offer the node there (`NodeDef::offered`), and one in a Mac's or
Windows' project loads and says so. See [media.md](media.md#syphon).

`ndi` is a picture another machine on the network sends over NDI®, one source a node, on Linux
as on a Mac. Its `Source` menu lists what the network has now, by the name NDI gives it,
`MACHINE (Stream)`, which is what the node saves; one that is not there is waited for, one that
goes keeps its last frame up, and either is taken up when it appears, the status line saying
which. **Transparent** keeps a source's alpha rather than reading it opaque. Where the NDI®
runtime is missing, the status line says so and where it looked. See [media.md](media.md#ndi);
NDI® is a registered trademark of Vizrt NDI AB, [ndi.video](https://ndi.video).

`text` is the one node that puts a letter on the screen. The words are its **Words** input,
a [text input](#text) whose box is four lines tall, and
the letters are rasterized by GStreamer's pango plugin — no font crate is taken on — into a
picture of the size **Texture Size** names, any width and height the [resolution
picker](ui.md#options-and-the-file-button) makes. `ink` is that picture as a port, white on black,
and `output` is WGSL mixing **Text Color** into **Background Color** by it, which is silvia's
own `mix(bg, textColor, mask)` and the shape `cellularautomata` takes: the state is the port
and the picture is the shader reading it. So a color on a cable and a keystroke both cost no
rebuild — a new string is a new pipeline, never a new program, and the last picture stays up
until it has drawn. **Font** is every family there is, the one that comes with the app first, **Size** is
a plain number field holding a whole number from silvia's 8 to 512, **Weight** is silvia's three and
*Heavy*, and **Align** and **Baseline** are silvia's selects. **Shrink to fit**, off on a new one, draws words too large
for the picture at the largest size that keeps them all in it, for words that arrive on a cable and
may be any length: Size is then the largest they are ever drawn. The other fonts are the machine's, so a
project opened elsewhere may set words in one of those in another face; see
[media.md](media.md#words-as-a-picture).

`oscin` is what another program sends to one address over OSC. **Address** is a
[text input](#text), and **Learn** fills it with the next address that moves. A message's numbers
are **Values**, a list, and the first of them **Value**, a true being 1 and a false 0; its strings
are **Text**, with a space between them. What arrived last stands, and a message with no numbers
leaves the numbers and one with no strings the text, so a title and its level can share an
address. **Event** fires on every message whose first number is not 0, or, set to *Held until 0*,
stays down until one is. **Test** does what is in the box over it as though it had arrived,
numbers as numbers and anything else as text, so a patch can be made with nothing sending. The
line at its foot is the port it hears on and the last message at any address. See
[media.md](media.md#osc).

`maininput` is the odd one: **it owns nothing.** Every other source opens its own device; this
one reads whatever the [Main Input panel](media.md#the-main-input) is holding, so eight of them
in a project open one camera and analyze one signal. That is the whole reason it exists, and it
is silvia's shape. Its ports are the bundle `video` and `audioin` publish, down to the key, so
a patch built against a clip plays against the panel's camera unchanged.

**It draws silvia's three level bars**, with the panel's threshold square on each, and it
does not draw the rig's picture: the panel is already showing that, and a level wants setting
on the band it measures rather than at the far left of the window. The bars are read-only —
the threshold is the rig's one number — and the two ticks over them are `audioin`'s
**Uniforms** and **Events**, so a Main Input used for its picture alone is a short node with
one row rather than ten.

**With nothing chosen in the panel it says where to choose.** The band the bars fill holds a
button, *Choose a camera, sound or clip*, with *in the Main Input panel, at the left* under
it, and the button unfolds that panel. It is the bars' own band, so choosing a source moves
nothing on the node.

It therefore has **no tuning and no thresholds of its own**, and no `monitor`. Those are the
panel's, and not as a matter of taste: the bands are measured and the thresholds crossed on
the audio thread inside the one capture every reader shares, so a per-node copy would mean
whichever node ticked last decided what all of them saw. A node that wants its own tuning is
an `audioin`, which owns its capture and can have one. It reads the frame's
`TickContext::main_input` — one `MainInputFeed` the app assembles once and hands to every one
of them, which is what makes them agree.

`tap` and `sample` go the other way, from a picture to uniform numbers, and do it as a side
effect inside a shader evaluating the picture's expression — their workspace's pass — see
[architecture.md](architecture.md#going-down-side-effects-in-the-expression).
Both pass their input through untouched. **What each measures is its own input over the unit
square**, not the picture a consumer asked for, so a transform between the node and its
Output moves the picture and leaves the reading alone. `tap` publishes the `mean`, `max` and
`min` of one quantity and the centroid `x`, `y` weighted by it, over an `N`x`N` grid of
points: `grid` is the `N` — 32, 64, 128 or 256, default 128 — and `jitter`, off by default,
moves each point inside its own cell by a hash of the cell and the clock, so a pattern finer
than the grid stops biasing the mean. Turning jitter on rebuilds nothing; changing the grid
rebuilds the shader. **Which quantity is a picker**: `measure` offers the eleven `Convert`
reductions out of the one table they are defined in, and defaults to `luminosity`. **A
`VaryingNumber` plugged into `number` overrides it** and is measured instead — a tap that
measures a field is still a tap, and the picture still passes through — so the select goes
inert and reads `Number` while that cable is there. Whatever is measured is signed, and read
to 1/65536 over a range of -32768 to 32767. The centroid weights by the positive part of the
quantity, so `x` and `y` say where it is positive and a field that is negative everywhere
leaves them at the origin. The quantity is read from the input's own channels, as a `Convert`
node reads them. A tap publishes its input's **mean color** beside all of that, which is a different question
from the picked quantity — *what color is this picture on average*, rather than *how much of
this quantity is in it*. It is weighted by coverage and opaque, so a mostly-transparent
picture still shows the hue it is being asked about instead of reporting itself invisible, and
a transparent texel lends it nothing.
**Both label their pass-through row *Pass-Through* rather than *Output***, because on these
two nodes it is the input leaving untouched and the row under it is a color as well;
`autoexposure` keeps *Output*, since what leaves it is the picture times its gain.
`sample` takes `x` and `y` as uniform number inputs and publishes the
`color` of its input at exactly that point, as its own channels and its alpha, with `r`, `g`, `b`, `a`, `luma`, `hue`,
`saturation` and `lightness` beside it — one call, no tolerance, so a transform downstream
cannot put the point off the screen. The reading is published twice over because the two are
wanted for different things: the `color` lands on any color input and shows itself on that
input's swatch, while a number is what arithmetic takes.

**`hue`, `saturation` and `lightness` are `decompose::hsl`**, the same three rows of the
conversion table the `hue`, `saturation` and `lightness` nodes compile, written out in Rust.
They are on the node rather than left to those nodes because those are shaders: each turns a
picture into a *field*, and collapsing one back to a uniform number takes a `tap` over sixteen
thousand grid points — the wrong instrument for a question about one pixel the CPU is already
holding. Being a transcription, it is held to the table by a GPU test that renders the three
nodes over a color and compares their pixels with what the Rust returns. `luma` and
`lightness` are both there and are not the same number: luma is Rec.709 perceived brightness,
lightness the midpoint of the brightest and darkest channel. Both are one frame late, and **a
tap on a workspace is measured whether or not it reaches an Output**: its workspace's pass runs
the measurement, so the rows read and the status says *measuring*. Where nothing measures a
node — it is suspended, or no reading has come back yet — both **withdraw everything they
publish**, the sample's color included, so the rows draw nothing and the status says
*not measuring* rather than reading `0.00`. See
[cpu.md](cpu.md#taps-the-other-direction). A tap on a video, its `mean` into a slew, the
slew into a hue: the color changes on a flash.

`autogain` and `autoexposure` close loops over those numbers. `autogain` tracks a floor and
a ceiling of a uniform number — up at the attack rate, down at the release — and publishes
where the input sits between them, so the microphone reads the same in a loud room and a quiet
one; `span` is the smallest gap allowed, so silence is not stretched to full scale.
`autoexposure` measures its input the way `tap` does — over the unit square, at the grid it
offers no choice about — computes the gain that brings the mean
luminance to `target`, slews toward it in log space at the pace **Response** sets, clamps
it, and multiplies — open loop on the input, and inside a feedback loop it holds the loop at a
level instead of letting it run away or die. The slew leads with `√a − a` of each change in the
gain it wants, `a` being the fraction of the gap it closes a tick: in a loop that adds light over
a dim source the frame's log brightness integrates the log of the gain, and a plain slew on that
is an undamped spring, which this damps to half; off a loop a step in the input is answered
`√a` at once and never overshot. A Response under a second can still outrun the late reading in
such a loop, which the tooltip says, with Max gain 1 as the hold. Its WGSL reads the gain its own tick published,
through `ctx.own_uniform`, which is how a node closes a loop over itself without a cable.

`video` plays a file. On first use the file is transcoded into all-intra H.264 in the cache
(see [decisions.md](decisions.md#video-files-are-transcoded-on-import-into-all-intra-h264)),
so every frame costs the same to reach. **The position is the primitive**: each tick the node
decides which frame it wants, and **a clip is an oscillator whose shape is a frame lookup**.
One cycle is one play of the clip. **Time** counts plays: unplugged, it is ambient time at the
clip's native speed, a play every clip length, read through `TickContext::cycle_at`, and
running free its Speed is a multiple of that native speed, so Speed 2 plays it twice as fast and
−1 backwards; in Loop mode a gear cabled in replaces Time, so a Ratio Gear at 2 : 1 plays it
twice as fast. **Offset**, 1 a play and −1 to 1 on its knob, is **added**; `loop` wraps the sum, or at Hold
clamps it to one play, and the frame is `round(position × frames)`. The node keeps no position
of its own, so the same sum is the same frame however it was reached. A slow wave on Offset
scratches around the playing clip, and a still number in Time leaves a cable on Offset the
whole position, a scrub. The scrubber on the picture writes Offset, so the sum lands where
the hand let go. **In a render the clip waits for its frame**: live, the picture is whatever the decoder has
delivered, a tick late after a jump, and a render holds its frame until each clip has the one
its position names ([cpu.md](cpu.md#the-transport)), so a render of a clip is the same film
twice. Its `file` is an [`Asset` option](#option-kinds) — a
file button on the node, a dropped clip makes the node, and swapping a clip rebuilds no
shader — and `supersilvia friday/` opens
a project from the command line. A clip still being transcoded says
`Preparing clip… 40%  0:07` across its own preview band, the words, the encoder's position and
a clock, because a percentage alone cannot say how long a wait has left in it. A clip that
cannot play says why in the same place: a failed transcode's error, or a picture refused by
name — `loop.gif is a picture: an Image/GIF node shows it`, since a picture is `imagegif`'s
and the transcode has no clip to make of one. Sampled outside its own frame — an aspect mismatch with the
Output it feeds — it mirrors out to the sides the same way `camera` does, the same texture
wrap mode.

`imagegif` shows a still picture or an animated GIF, **on the node** — a
[`Region::Preview`](ui.md#preview-and-on-node-render) region under the standard **Preview**
heading, the clip node's own, so a row of them reads as a contact sheet. Its `file` is an
[`Asset` option](#option-kinds) like `video`'s — a file button on the node, the project's own
pictures offered before the dialog — and it takes png, jpg, jpeg, gif and webp; a **dropped**
one of those makes one of these, animated GIFs included, where a clip makes a `video`.
The decode
happens on a worker and the tick polls it, so a large file never costs a frame; `status` says
how many frames have arrived, across the picture band, which is a count and not a fraction
because a GIF's header does not say how long it is. **Time counts plays of the animation**, by
`video`'s rule: unplugged, ambient time at the GIF's own pace, a play every length of the
delays it was authored with; a gear cabled in replaces it, a Ratio Gear at 2 : 1 twice as
fast. Offset, 1 across the animation laid over those delays and −1 to 1 on its knob, is added,
the sum wrapping as a GIF does, and the frame shown is the one whose delay the sum falls
inside, so the node keeps no playhead of its own. `frame` and `frames` publish where the sum
is and how many there are. A still is one frame and Time does nothing to it. Sampled outside its own picture it mirrors out to
the sides the way `camera` and `video` do — [the texture's own wrap
mode](rendering.md#texture-wrapping), which is what silvia asks for on this node too. See
[media.md](media.md#images-and-gifs).

`drawingcanvas` is a picture a hand paints on the node, silvia's: a surface that claims the
pointer, six tools — pen, eraser, line, rectangle, circle and fill — with silvia's keys while
it has focus, a brush size and color and a background as the node's own hidden controls, and
eight symmetry modes, None to 8-Fold, that repeat a stroke as a mirror or a mandala.
**The painting is one of its values, `Value::Painting`, and it is saved** — written by the
project's save into `assets/` as `painting-<print>.png`, named by its content, read back on
open, carried by the autosave, a copy and an export, and a stroke is one undo step
([decisions.md](decisions.md#a-painting-is-saved-with-the-project)). The painting is the node's
`output`, a `Texture` published as the value's straight pixels premultiplied — a copy made
once for each painting and size — sampled by the aspect it has
with silvia's Wrap outside it — Mirror by default, Repeat and Clamp by folding the coordinate;
`mask` is its luminance times its alpha, so an erased pixel is no mask; and `strokeDone` fires
for one frame when a stroke lifts, which is what makes the canvas a drum pad as well. **Canvas
Size** is silvia's five sizes, and moving it stretches the painting rather than clearing it;
**Clear** is an action input that fills the canvas with the background, a step of the history
each time and none for a canvas already blank. The surface and its brush are
two regions — ui.md, *A region may be painted on*; the pixel arithmetic — round caps, source-over, the eraser's
`destination-out`, `strokeRect`'s square corners, the fill's tolerance of twenty — is
`nodes::drawingcanvas`, pure and tested without a window.

The gears, `time`, `oscillator` and `animation` are all CPU halves, and none of them
multiplies a speed by a time.

**The gears** are the one place a rate is set, changed or divided, and they hold the only
state in the time model besides a free-running node's own playhead, which the synth keeps:
everything they drive is a function of what they publish ([Timing](#timing)). They are the `Gear` category, **Gears** in the menu under ⚙,
between Control and Output, in `nodes::gear`, with `time` beside them; see
[cpu.md](cpu.md#gears) for their tick.

**`mastergear`, the Master Gear**, is the show's own clock at a length: **Length** in seconds,
two by default, a bar at 120 BPM. It integrates the playhead's advance over one cycle's
seconds in `f64`, so a Length turned bends from where it is and never jumps, and it is born at
`playhead ÷ length`: two Master Gears of one length agree, and at the playhead's zero every one
of them is at the start of its cycle. **Reset**, **Hold** and **Sync** are three buttons under
Length, each with a port an event can press it through. **Gate** is how long its Trigger stays
down, in cycles.
A beat is a Master Gear a beat long, and a bar a Ratio Gear at 1 : 4 below it.

**`ratiogear`, the Ratio Gear**, is a pure product of its parent: `±(parent × p ÷ q) +
offset`, worked out each tick and never integrated, so it has no position of its own and a
seek, a render, a relaunch or a reopened tab lands it on the same count to the bit. **Clock
In** (key `clock`) is a port with no knob, the parent: whatever arrives, read exactly in
`f64`, so a Phase cabled in gives a gear that comes round with it; with nothing cabled the
parent is the playhead's seconds. **Offset** (key `phaseOffset`), under it,
is every CPU node's Offset, in the gear's own cycles, −1 to 1 by thousandths, with a port: added
after the product and its sign, it places the gear inside its cycle, and an LFO cabled in sways
it about where it is locked. **Teeth** is one row of two whole numbers with no port, `p : q`
(keys `p` and `q`, 1 to 64, both 1 by default; `Region::Teeth`): the gear turns `p` times for
every `q` turns of its parent, so 3 : 2 is three turns against two and 2 : 1 twice the parent —
not physical gears, where fewer teeth turn faster. They are kept as typed and reduced only in
the arithmetic, so 2 : 4 counts as 1 : 2 and still reads 2 : 4. **Under them, its direction**,
Forward | Reverse (option `direction`, `forward` by default or `reverse`, drawn by the Teeth row):
Reverse negates the product, so the gear turns `p` times backwards for every `q` turns of its
parent and comes back after as many of the parent's cycles as forwards. **A change of Teeth or
direction lands at once**, on the product for the new setting, where the gear would be had it
always run that way, and fires nothing for the cycles it jumped. Neither number can be cabled,
and the gear has no Hold and no Reset: a layer that should pause or bend runs free on its
Speed, and one that should be placed is placed by an Offset, the gear's or its own
([decisions.md](decisions.md#a-ratio-gear-is-a-pure-product-of-its-parent)).

**Both publish the same four.** **Cycles** are a count, a time rather than a fraction, since
a wrap at one would put a seam in front of every reader not periodic at one cycle, and
nothing on the CPU wraps it: every CPU reader — a Math node, a sequencer, a Ratio Gear — and
the row get the `f64` itself, so Cycles times 0.37 is the count times 0.37 however long the
show runs, a reversed gear's count stays negative, and the row climbs for as long as the show
runs. A shader's Time reads it as its whole part, wrapped at 80640 and centered on zero, and
the `f32` of its fraction, so a count a hundredth below zero reads −0.01, a render's warm-up
counts before zero as precisely as after it, and the millionth cycle is as precise as the
first. 80640 is twice the least common multiple of 2520 and 128, which every Repeat and
Static's 128 divide, and the most a picture that never repeats can run before it comes back
([Timing](#timing)). A count cabled into a shader input that is not a Time is its `f32`, which
holds no fraction of a cycle past 2²³ cycles ([cpu.md](cpu.md#the-shader-boundary)). **Phase** (key
`wrapped`) is the fraction alone, 0 to 1; **Ping-pong** a triangle that reaches 1 at one cycle
and 0 at two; and **Trigger** an event on each whole cycle, placed where inside the frame it
fell, down for the Master Gear's Gate or for half a cycle of the Ratio Gear, on each whole
cycle passed going down as well as up. A Master Gear's
**Hold** is a toggle that freezes it where it stands and closes the gate it left open; its
**Reset** puts it at the start of a cycle and is a beat; its **Sync** puts it back on the
show's time, `playhead ÷ length`, where it would be had nothing held, reset or bent it, and
lets go of Hold. Sync seeks nothing, so nothing else moves: the gear jumps there alone, a Ratio
Gear below lands on its new product at once, a sequencer plays nothing on the way, and it is a
beat where it lands on a whole cycle. A gear already on the show's time is left there, and
fires nothing. The tick walks the frame's syncs, holds and resets moment by moment, so two
inside one frame land in the order they happened, and two at one moment are taken Sync, Hold,
Reset. A seek —
the time readout's reset among them — and a render's start are a jump: every gear is born
again where the playhead puts it, and fires nothing on the way but the beat it lands on, where
it lands on a whole cycle. A Ratio Gear whose Clock In a Reset above puts back, by any
distance, or a number that is not a gear's sent back more than a cycle in a frame, fires at most
one downbeat: its own, where the clock's motion this frame carried it past one. A gear's
reading going down with no Reset — a gear in Reverse above, however fast — is a clock running
backwards, and the gear counts down with it, a beat a cycle.

**A gear draws itself** in `Region::Gear` (`widgets::gear`), 92 units tall under the rows, by
its **Display** option, a `Runtime` one that changes nothing it publishes. **Rosette**, the
default, is a still spirograph: for Teeth `p : q` in lowest terms, a turn round the picture
each input cycle,
so `q` loops, with `p` petals waving in and out across them — a ÷4 is one petal wound over
four loops — a tick at every petal's tip, `p` of them evenly round the ring, where a whole
output cycle lands on the curve, the top one — where the first, and every loop, begins —
drawn longer, thinned to an even stride past a few dozen so a large `p` does not read as a
solid ring, and a dot riding the curve at the
output's phase, the other way round it in Reverse, a Master Gear's a ring of a clock face's twelve
ticks. **Gears** is the input's gear of `k·p` teeth meshing with the output's of `k·q`, a
Master Gear's one gear of twelve teeth. Both turn by the gear's own phases, never an animation
clock, so a paused show is still. Beside the picture are the ratio, `×3`, `÷4` or `3/2`,
what it closes in, and the Rosette's petals and loops or, under Gears, the Teeth as typed. Under a Master Gear's is a caption, `nodes::chain::caption` — "loops in 4
cycles · 8.000 s (÷4 on ratiogear12)", "2 nodes will not close (perlin5)" or "can't tell when 1
node closes (multiply3)" — shown up to its " (" with the whole on hover ([When a loop
closes](#when-a-loop-closes)).

**`beattracker`, the Beat Tracker**, is the room's clock where a Master Gear is the show's: the
beat of the sound at the [Main Input](media.md#the-beat), which has no cable to it. **Cycles** is a
cycle a beat, a count like a gear's, that a Time, a Ratio Gear or a sequencer takes; **Phase** its
fraction, 0 on the beat; **Beat** and **Downbeat** events held for half a beat, each placed where inside
the frame it fell; **BPM** the tempo and **Confidence** how sure it is, 0 to 1. Half time, double time
and a bar are a Ratio Gear below it. Until a beat is found every number is 0.

**The first beat of a bar is a hand's to say.** **One**, a button and a port, makes the beat nearest the
press the first: Cycles counts from it, and Downbeat fires on it and on every **Beats per Bar** after,
4 by default. Pressed a little late, Downbeat fires at the press. It moves Cycles by whole beats and
Beat not at all. **Offset**, −250 to 250 ms, is added as every Offset is, so more of it is an earlier
beat, for a projector that is late.

The room plays on while the show is paused, so a pause holds every reading and playing on jumps to
the room's count. That, a beat found afresh and a seek are jumps, said as a gear says them, and fire
nothing for what they skip. To a Master Gear's caption a node that reads a tracker
will not close, as one that reads a microphone will not.

Its picture, `Region::Beat`, is [a ring of the bar's beats](ui.md#the-gear-region), and the line under
it says what it is doing: "no sound at the Main Input", "the Main Input is silent", "finding the beat…",
"on the beat", "lost it, counting on" or "held while the show is paused".

`time` is **ambient time as a number**: `Seconds`, the playhead published in `f64`, so it jumps
with a seek, holds with a pause, is negative before the playhead's zero and **counts on**: every
CPU reader, a Math node among them, and its row read the playhead to the bit. It has no inputs,
and no cycles or phase of its own: a rate against the show is a Ratio Gear, and a count of
cycles a Master Gear's.

`oscillator` is silvia's, and it publishes a `UniformNumber`: seven waveforms in silvia's own
phases at `Time + Offset`, in waves, times Amplitude, lifted by **Level**, silvia's Offset.
Unplugged, Time is a wave a second, silvia's default 1 Hz; a gear cabled in is where a
frequency is set, stopped or restarted, a Ratio Gear's Teeth and a Master Gear's Hold and
Reset standing for silvia's Frequency, Start/Stop and Reset, and a frequency that bends is its
Speed, running free. Offset is added, in waves, so a slow wave there
modulates the phase of this one. The node keeps nothing, so its value is the same wherever the
show was sought or played to; **Noise** draws a fresh value each wave, keyed by
`floor(Time + Offset)` and the node's id, so it holds for a wave and is the same twice, and
never comes back: its period is none. A
one-shot is `animation`'s. Its body carries a trace of what it published, the ring
`CpuNode::trace` keeps, so the waveform on the node is the wave the graph is getting. The
field version, whose frequency and phase could themselves be pictures, is
[proposals/field-oscillator.md](../proposals/field-oscillator.md).

`animation` is silvia's travel: `startValue` to `endValue` over `duration`, with an approach
curve out and a return curve home — `linear`, `smooth`, `ease_in`, `ease_out`, plus `jump`
(start the next pass from the near end) and `stay` (never leave the far one) on the return.
It starts stopped, holding its start value, because a travel is something a performer fires;
`startStop` toggles, and in `stay` a second press replays rather than pausing at a value that
is not going anywhere. It carries a trace of what it published, as the oscillator does.

The four event nodes are the event half of the library, and each proves one thing about it.
`button` is one action out and a `Control::Press` on it — the hello-world. A beat at a tempo
is a Master Gear's Trigger.
`clockdivider` takes actions and emits actions, which is the composability
test — Clock In and Divided Out, silvia's names, with a status-line region counting where it
is in the group and a count that starts over when Division moves. `counter` and `adsr` are the door out: actions in, a `UniformNumber` out, and a uniform
number feeds a varying number input for free, so an envelope reaches a shader with no
plumbing of its own. `counter` is silvia's four buttons — Increment, Decrement, Reset and
Set to Max — over silvia's own default range, 0 to 1 in hundredths, which is a fade rather
than an index; `smoothcounter` is that plus an ease at its **Rate**, publishing `value`, `normalized` and
`target`. Every audio source fires its band and volume thresholds as actions too,
dated by the sample they crossed on. `adsr`'s body carries a trace of the envelope itself —
the last three seconds of `value`, a ring `CpuNode::trace` keeps and `tick` pushes into every
frame — because a stage and a number do not say what a shape looks like, and under it the two
cells `CpuNode::caption` publishes: whether the gate is on, and which stage the envelope is
in, which is silvia's own pair of readouts.

`adsr`'s three moving stages each follow a **curve over the stage's own time** rather than a
constant rate: silvia's `Linear`, `Exponential` and `Logarithmic`, with silvia's defaults —
linear on the attack, exponential on the decay and the release, which is what gives a fall its
taper. The four times are silvia's too (0.01, 0.1, 0.7, 0.2, nudged in thousandths), and so is
the gate: a fresh gate snaps to zero and attacks from there rather than carrying on from what
is left of a release. There is no Max Level — the envelope is 0 to 1 and a gain is a multiply
downstream, as every other normalized output here works. What stays ours is the sub-frame
timing and the gate being the sum of every source rather than whichever spoke last.

**The two step sequencers are one clock under two patterns.** `euclideanrhythm` and
`stepsequencer` both run `nodes::sequencer::Transport` — their time rows in bars, silvia's Step
as an action row, Gate as a knob with a port, four lanes out — and each hands it only what a
lane plays at a step: Bjorklund's figure over three numbers a lane, or the cells a hand lit.
**A step is a crossing of `floor(16 × cycle)`**, `TickContext::cycle` in bars, stamped where
in the frame it fell. A new one stands still — Speed at 0, a sequencer starts stopped, as
silvia's does — and Speed 1 runs it at a bar every two seconds, 120 BPM; in Loop mode a Master
Gear a bar long cabled into Time is the tempo, and its Hold and Reset are the play and the
reset silvia's Start/Stop and Reset were. Nothing is integrated: the node remembers only last tick's
reading, to see what it crossed, and a cabled Time read as a count whole, or unwrapped where
its source declares its wrap, so a gear's Phase passing one is a frame's motion. A reading
that moves more than a bar in a tick, across a seek or onto another clock as its Time cable
is moved is a jump and fires nothing, and so is the first reading, and one the gear in Time
says it put there — a Reset, a Teeth or direction change; so is one that moves backwards on a
clock that is not a gear. On a gear going down — a Ratio Gear in Reverse, a Ping-pong's way
back — and running free at a negative Speed, the steps play backwards, each entered at its top
boundary and held a gate length as forwards: a gear says when it jumps, so its going back is
motion. A step it lands exactly on, with a gear driving Time or a Speed
moving it and the show playing, plays at once, so a render's first frame is its bar's downbeat; any other step it
lands in plays on the next tick, so a Master Gear's Reset lands on the downbeat. A Time that stands
still — a gear held, the show paused — closes whatever a step opened as the Time passed it,
and leaves what a landing opened on the step it stands on open until the Time moves on, so a
render's first frame has step 0's gate open after a Hold warm-up as after Black or Run. Each
lit step opens its lane and the gate closes it a gate length later, and each lane reads the
absolute step modulo its own length, so a lane of five against sixteen keeps its phase. **Its
period is the shortest run of steps every lane comes back in** (`sequencer::bars`): each lane's
figure at the least shift that leaves it as it is (`sequencer::repeat`) — E(k, n) every
`n ÷ gcd(n, k)` steps whatever its rotation, a silent or a full lane every step, four lit cells
on the beat every four — and the least common multiple of the four, in bars: a bar for a
pattern with no shorter repeat, two and a half for lanes of 4, 5 and 8, a quarter for four on
the floor. **Step is the one stateful
path**: while something is cabled into it, each down advances the grid by exactly one and the
sequencer ignores its Time, because an event clock — a tap, a threshold — is not a gear. Which
step last played stays in the `CpuNode` — `CpuNode::playhead`, which the grid rings, taken
modulo a multiple of every lane's length that an `f32` holds whole — and is never saved: a
patch opens with nothing lit. `stepsequencer`'s pattern is its one value, `Cells`, four lanes
of silvia's sixteen, drawn and edited in [the grid](ui.md) with silvia's Clear under it; a
click on a cell is one step back. **A Shift-click ties a cell to the one before it** (`-` in the pattern):
that one's gate stays open into it, so the two are one press however short Gate is, and a run of them
is one long note. The cells are drawn joined. A tied cell after an unlit one is a lit one.

`xypad` is silvia's XY Pad, the one node here you throw: a puck on a square in the node's body
with drag, bounce, a spring to the middle, gravity on each axis, a temperature that jitters it,
gravity wells and tethers, and silvia's nine presets, from a DVD bounce to a three-body tangle.
It publishes `x` and `y` between the four range ends, `speed` in the same units, and `bounced`,
a one-frame gate on every edge it bounces off; each edge is silvia's Bounce, Wrap, Clamp or
Unbound, per axis, and **Click** is silvia's Slingshot or Cursor. The ten knobs are rows with
ports; the pad is [`Region::XyPad`](ui.md#the-xy-pad), a region that claims the pointer.
**Where the hand put the puck is four hidden controls** — `padX` and `padY`, drawn under the
pad as silvia's X and Y and bindable to a knob like any number, and `vx` and `vy`, the velocity
a throw or a preset leaves it with — and the tick takes each the moment the document changes it
and integrates everything in between, so a knob on Pad X moves the puck and a throw flies on
after the hand lets go. The flight, the trail and the wells are runtime, as silvia's
`runtimeState` is: a patch reopens with the puck at rest where the hand last put it. A
right-click on a well takes it away and a preset replaces them all; there is no button that
clears them. Its action inputs are **Reset**, which puts the puck at rest in the middle, and
the nine presets, under [a Presets heading](ui.md#options-and-the-file-button): one that fires
sets the knobs, the edges and the wells and starts its flight from the top, so firing it again
starts the same flight over. The physics runs on the square, -1 to 1, and the range ends map it
onto `x` and `y`, which at silvia's default -1 to 1 are the same numbers; see
[decisions.md](decisions.md#the-xy-pad-the-hands-place-is-the-document-and-the-flight-is-the-ticks).

The math nodes come from two macros, since the only thing differing between them is one
expression. Node definitions are data, so a macro over them is ordinary — not the case if
they were trait implementations.

## Solids

A **solid** is a shape in three dimensions, `PortType::Solid`: `fn f(p: vec3f) -> vec4f`, the
signed distance from `p` to the surface in `.x`, negative inside, and the color there in
`.yzw`. The video graph's rule holds one axis up: every output is a function and every cable
is a call. A primitive measures a distance, a boolean combines two, and a node that moves
space hands its input a different point, as `zoom` hands its input a different `uv`:

```rust
// twist
let inner = ctx.input(node, "input", "q");
format!("    let k = {{rate}} * 6.2831853;
    let xz = sd_rot2(p.xz, k * p.y);
    let q = vec3f(xz.x, p.y, xz.y);
    let r = {inner};
    return vec4f(r.x / sqrt(1.0 + k * k * dot(p.xz, p.xz)), r.yzw);")
```

Color rides through a boolean the way the distance does. The units are
[worldspace](#worldspace)'s lifted one axis: the viewport is 2 tall, and `y` is up. An angle
is in turns. The helpers every solid node shares — `sd_rot2`, `sd_turn`, the three booleans,
`sd_hash3` and `sd_hue` — are one `wgsl_util`, `solids::SDF`, so a module with no solid node
carries none of them. **An unconnected solid input is nothing, a long way off**:
`vec4f(SOLID_FAR, 0.5, 0.5, 0.5)`, with `compile::SOLID_FAR` at `1.0e4`, so a union with it is
the other side alone. A solid reaches a picture through [Render 3D](rendering.md#render-3d),
and nothing else. [solids-demo.html](../proposals/solids-demo.html) is the sketch in HTML and
JS the library was ported from.

### Bounds

**A solid can say how big it is.** `NodeDef::bounds` gives a WGSL `SdBounds` — a box, `lo` and
`hi`, holding the node's solid in its output's space — built from the node's numbers as one
value a frame (`CompileContext::uniform_fill`) and its solid inputs' own bounds
(`CompileContext::solid_bounds`). It is worked out in the shader, from the same uniforms the
distance reads, so a knob turned or an oscillator cabled in keeps it true, and once a module in
a function of its own, `sdb_{slug}{id}()`, which asks for each input's box once however often
its formula names it (a driver writes every call out). A shape gives its own box about its center through
`solids::shape_bounds`, which moves it to its X, Y and Z, turns and scales it under its
Transform rows — a turned box held by the ball round its corners — grows it by Blend and lands
it on Onto's by its Mode. A node with no `bounds` cannot say, and what reads it assumes nothing.

**A field cabled into a shape's size counts as the largest it can be**
(`CompileContext::widest_fill`). `NodeDef::span` says the least and the most a field output can
be: 0 and 1 for a noise, and for arithmetic, Lerp, Reframe Range and Cast what their own inputs'
make of it, worked out in the shader from the same uniforms. An output with none is taken at the
range it declares. So a Perlin through a Multiply into a Radius has a box. A shape cannot say
where its field has no known end — a formula, a coordinate, a divisor that passes zero — or where
a field moves or turns the shape rather than sizing it.

**Every solid that is finite whenever its inputs are says**, each from its own math:

- **The shapes** through `shape_bounds`.
- **Combine**: Union, Exclusive and Morph hold their inputs' boxes — a mix of two distances is
  below zero only where one of them is — Union's grown by Smooth. Stairs Union's and Columns
  Union's seams lie where `a + b` is under Radius, so both boxes grow by Radius. Subtract keeps
  A's box, and Intersect the overlap of both. Intersect and Morph with one solid cabled in are
  that solid, box and all.
- **Space**: Place moves, turns and scales the box, Stretch scales it on each axis, and Elongate
  pulls it apart by X, Y and Z. Mirror Space keeps each folded axis's far side and reflects it
  for the near one, and Fold Plane adds the box round the box's reflection. Twist turns a point
  about an axis through the origin, keeping its distance from that axis, so the box keeps the
  input's extent along the axis and is the circle round the input's furthest reach across it.
  Bend's is the box round its arc. Wrap maps depth `z` to the distance `R − z` from Y and keeps
  height, so the ring lies within `R` less the box's nearest depth, however long the row along
  X. Warp moves a point by at most Amount on each axis, and grows the box by that.
- **Surface**: Round, Shell and Displace grow the box by how far they move the surface, Noise
  Displace by twice Amount, since its noise never passes 1. They move it by a *reported*
  distance, and a solid after a Stretch, a Twist, a Warp or a Displace, or an Ellipsoid, is
  further off than it reports. `NodeDef::slack` says by how many times at a distance,
  `solid_slack` multiplies it along the chain, and the growth is that much more. A Twist's grows
  with the distance, and Bend's and Wrap's is at most 2.3. Paint, Texture and the color fields
  pass their input's through.
- **Fold** lies in a ball round the origin: an iteration takes a point at distance `ρ` to at
  least `k·ρ − |o|`, `o` being Offset scaled by `k − 1`, so a point whose final image is within
  the input's reach `R` began within `R·k⁻ⁿ + |Offset|·(1 − k⁻ⁿ)`.
- **The repeats** hold every copy's reach, and a Repeat going on Forever is a box without end on
  each axis it repeats along.

**Ground, Slab, Gyroid and Heightfield fill space without end** and cannot say, except where one
is carved out of Onto or kept only where Onto is: then its solid lies within Onto's box, which
it gives (`solids::endless_bounds`). A chain with Ground in it has a top all the same, which
Render 3D alone reads (`solids::topped_bounds`).

### Two functions per solid

A march asks a solid for its distance dozens to hundreds of times a pixel, and for its color
once, where the ray lands. **So every solid node's generator runs twice**: once for the whole
solid, and once for its distance alone, named with a `_d` suffix (`sphere3_solid_d`).
`ctx.solid_color()` says which one the generator is writing, and the distance-only one leaves
out whatever only colors. `ctx.input` asks a solid input for the variant being written.
`ctx.solid_input(node, key, p, color)` asks for one by name: Render 3D marches the distance
alone and asks for the whole where the ray hit, and Texture's sides, a picture on a shape's Color and Facing take a
normal from four distance-only taps of their own input. In the distance-only variant the
first component means what it means in the whole; the other three are whatever was cheapest.
Paint, Texture and the color fields return their input untouched there, so a march never pays
for them, and `solids::tint` writes a color input's rgb in the whole and zero in the distance
alone.

### Numbers on a solid

**Every number input on a solid node takes a field**, as a video node's does, and a uniform
number and a control as before. So a CPU node — a slew, an oscillator, a gear, a MIDI knob —
reaches any of them, and Noise into a Sphere's Radius makes a lumpy ball. Nothing on a solid
moves by itself: a gear's Cycles into Displace's Phase moves the ripple, and an oscillator into
a Sphere's Radius moves the ball.

**A field is read at the point's front view**, `p.xy`, so a pattern goes straight through the
solid from front to back, like a slide through a projector — **or along the axes its line was
given** (`graph::Axes`, `Node::axes`): the field's across along one of X, Y and Z, its up along
another, either run backwards, the picture running unchanged through the third. The input's
line carries a chip while a field arrives there ([ui.md](ui.md#the-axes-chip)), and a change
rebuilds, since the two coordinates are written into the read. `CompileContext::input_at_point`
reads it through a wrapper that records the point in `sd_at` round the call, and puts back
whatever was there: a field can hold a render of its own, whose solids ask too. **Cast**
(`cast`) reads that point and lays its field on by another Projection — Front, Top, Side,
Around, Sphere, or Box, three of them blended by which way the point lies from the center —
with Scale and Offset. In a picture no solid is asking, the point is the pixel on the picture's
plane, and Front hands the field back unchanged. Cast reads its own input as a picture, so a
Cast inside a Cast projects once.

**The same chip chooses a plane where a node works in one** (`NodeDef::axes`, which names the
input line and what it starts at): Bend's Solid line is the axis a solid is bent along and the
one it curves toward, X toward Y to start; Twist's is the plane it turns in, X and Z about Y;
Extrude's Profile and Heightfield's Picture are the plane the picture lies on, Front for
Extrude and flat for Heightfield, across along X and its top away along −Z. Each works on the
point taken into that frame (`Axes::into_frame`) and hands its input the point taken back out
(`Axes::out_of_frame`); a frame only permutes and mirrors axes, so a distance stays a distance.
Revolve's picture keeps its upright axis: one axis is all a lathe has, and the chip's two would
offer nothing for the other.

**Render 3D's numbers are `UniformNumber`s** (`solids::uniform`): its camera is one camera for
the whole picture. It publishes that picture as `output` and what the solids and the floor cover as
`mask` ([rendering.md](rendering.md#render-3d)).

`a_solid_node_publishes_a_solid` in `nodes/mod.rs` holds every Solids node to publishing a
solid keyed `solid`, but Render 3D and Cast, which reads the point, and every
solid port to a node in the Solids category.

### A distance stays a bound

Sphere tracing steps along a ray by the distance the solid reports, so **a distance may never
claim more room than there is**. A node that stretches space divides its distance by the most
it stretches. A march then never steps through a surface; it takes more steps instead, which
Render 3D's Steps shading shows.

- A move, a turn and a mirror pass the distance as it is.
- A uniform scale multiplies it back: Place's Scale, a shape's Transform Scale, Repeat's Size,
  Repeat Around's Grow, and the scale Fold gathers over its iterations.
- Stretch, a scale per axis, multiplies by its smallest factor.
- Twist divides by how far the point is from the axis it turns about.
- Wrap and Bend make a ring, Wrap's round Y and Bend's round a line `1 / Curvature` toward Y,
  and integrate the squeeze of space toward its axis. A step is held at the seam opposite the
  ring's start, where the straight solid's two ends meet, to what stands across it; and a ring
  round an input that says how big it is lies between two cylinders, and is no nearer than they
  are.
- Displace divides by its Amount, either way, times its Frequency, and Warp and Noise Displace
  by their noise's steepest slope. Each moves a surface so far and no further, so the input's
  distance less that is a bound too, and far off the better one: they give the larger, and past
  three times the Amount Displace and Noise Displace leave their ripple out.
- Extrude, Revolve and Heightfield divide by their Steepness ([profiles](#profiles)).

A few shapes are bounds rather than exact distances: the gyroid, the
ellipsoid, the superellipsoid and the helix. The Mandelbulb's is an estimate scaled down by a quarter. Each module's comment
argues its bound.

### The chain

**Every shape node lands its shape on the solid built so far.** A primitive, a regular solid,
a fractal and a profile each take that solid on their first row, **Onto**, and combine with it
by **Mode** — Union, Subtract or Intersect — with **Blend** melting the seam. With nothing in
Onto a shape is itself alone, whatever the mode. So a scene is a row of shapes, each cabled
into the next. A blend carries color across the seam as it carries the shape, and a
subtracted shape's cut face takes the cutter's color.

Under a **Transform** heading, closed on a new node, every shape also turns by Yaw, Pitch and
Roll and scales by Scale, about its own center: its X, Y and Z where it has them, the origin
where it has none. A primitive carries its own place and color, so a simple scene needs no
transform node.

**From the fourth shape in a chain on, one too far off to matter is not worked out**: what is on
Onto is measured first, and the ball round the shape's own box says whether it can change that,
Blend included. Intersect always asks. Asking costs about what a shape or two does, so a short
chain does not (`WORTH_SKIPPING`).
A thumbnail works out every one: it is a few cells, and the question is text it is weighed by.

**The compiler writes the chain, once, for every shape.** A shape's generator writes only its
own shape. `CompileContext::emit` makes that body a function of its own, `{func}_own`, for
every node `solids::is_shape` says is one — a node with an Onto input — and wraps it in
`solids::chain`, which turns and scales the point, scales the distance back and combines the
result with Onto by the mode. A shape declares its rows with `shape_inputs!`, its options with
`shape_options!` and its heading with `solids::ROW_HEADINGS`.

Union (up to four inputs), Subtract and Intersect, each with a Smooth, are for merging
branches: two chains built apart. Place is for moving a group: it moves, turns and scales
whatever is cabled into it, a whole chain at once. See
[decisions.md](decisions.md#every-shape-lands-on-the-last-rather-than-a-tree-of-unions).

### Repetition

Repeat (`repeatgrid`), Repeat Around (`repeataround`) and Scatter on Sphere (`scattersphere`)
make copies of their input. **A counted one lists its copies** on the GPU each draw and finds
the ones near a point through a grid (below), so composes whatever the copies are: a copy
bigger than its spacing, turned across its neighbors, or a repeat inside a repeat draws whole.
**Repeat's Forever folds space** into one cell instead, so the input is evaluated once however
many copies show and an endless repeat costs what one copy does; it ends where the march gives
up, 80 units out, and Render 3D's Fog is what hides that edge.

**Count is how many copies.** A Counted Repeat lays Count copies on each axis, centered;
Repeat Around and Scatter on Sphere lay Copies. A count row takes a list, and its length is the
count, so one list of sixteen heights into Count X and Scale Y draws sixteen bars.

**The repeats vary their copies themselves, by their Per copy rows** (`nodes::percopy`): Offset
X, Y and Z, Turn about the copy's own up axis, Scale X, Y and Z, and a Color the copy's color is
multiplied by, folded under a **Per copy** heading. Each row is a list port with a knob. A knob
or a single number reaches every copy alike; a list gives each copy an item: copy i of m reads
item `floor(i · n / m)` of a list of n on a counted repeat, a ring or a sphere, so a list
stretches over the copies, and on a Forever Repeat item `(x + y + z) mod n` of the cell's
coordinates, so the list cycles and each row starts one further along. A Range into Offset Y
is a spiral stair on Repeat Around; Random into Turn scatters the copies' headings. Nothing
else differs per copy: whatever is upstream of a repeat is the same solid in every cell. The
picture repeats — Tile, Repeater, Kaleidoscope, Scatter and Stamp — take the same rows in two
dimensions, as [the library](#the-library)'s Transform paragraphs say.

**A counted repeat lists its copies** (`compile::instances`). Before the picture, compute
passes over the Output's own uniform block write each copy as an instance — a rigid map from
the repeat's space into the copy's frame, its cell or its place round the ring or on the sphere
and its own Offset and Turn folded in, its Scale on the input's axes, its Color, and its box,
the input's [bounds](#bounds) carried out through the map — and a grid over the repeat's own
box, each cell listing the copies whose box, grown by a margin of half the narrowest cell,
touches it. No cell is narrower than a copy along any axis, so a copy is listed in at most
three cells along each. A point's distance asks the copies its cell lists, each skipped where
its box is further off than the nearest so far, a tie going to the lower index since the lists
fill in any order and a render must not flicker. A copy not listed is further than the margin
from the whole cell, so while Render 3D marches a ray (`sd_march`) a step is held to the
margin, a true bound; a shadow, the occlusion and a normal read the copies listed, exact within
it. The cost is the copies a cell lists: a copy much bigger than the gap between copies — two
hundred fat cones round a ball — is listed in many cells and costs accordingly. Every Output,
probe and workspace pass whose module holds a listing repeat runs the passes, and its program
owns the buffers, sized when the module is compiled: 32,768 copies for a Repeat, 64 round a
ring, 500 on a sphere. **A repeat folds instead** where its input cannot say how big it is, or
a field reaches its Spacing, Radius or Spread; and for a draw whose copies outgrow the buffers,
which the passes find and mark.

**A folding repeat measures the copies that can reach the point.** The copy in another cell can be
nearer a point than the copy in its own: a taller copy beside a short one — from either side of
the cell, since a point high over a short copy is nearer a tall neighbor across the cell than
the copy under it — or a copy bigger than its cell, as a row of bars is in a ring's wedge. So a
repeat asks its input how big it is ([Bounds](#bounds)) and works out how far a copy can reach
from its own cell: the input's box scaled by the largest Scale any copy has, swung round where
any copy turns, and moved by the largest Offset — a list's largest item, which the CPU sends
with it. It measures every cell that reach covers, with a tenth of a cell to spare and at most
three either side on a grid, eight on a ring, where across a ring only the reach across its
plane counts, since a copy lifted high is no wider for it. A copy that fits its cell costs
what one copy did. Each candidate is skipped, before anything is asked of its input, where its
own box — the input's moved, scaled and turned by that copy's own rows — is further off than
the nearest so far. **Past the cells measured**, while Render 3D marches a ray
(`sd_march`), a step is held by the boxes of the copies there, so a march never steps
into one; the spare tenth keeps that from holding a step to nothing. A shadow, the occlusion
and a normal read the copies' own distance. **Where the input cannot say how big it is**, a
repeat measures the nearest copy and the ones either side of it on each axis, three times the
work for a row or a ring, five for a plane, seven for a grid in three dimensions, and holds a
march to the outer walls of those cells. A copy reaching past what is measured is cut there.
Scatter on Sphere does the same over its lattice: a copy's box, seen from the sphere's center,
lies within an angle of the copy's own direction, so it measures the copies within that angle
and one lattice spacing of the point's direction, found among the band of heights that covers,
and holds a march's step to the spacing's angle, which every copy further round is past. The
wider a copy against the spacing, the more copies a point measures. Where its input cannot say
how big it is, it measures the nearest copy alone, and a copy wider than the spacing is sliced.

**A copy is measured at its own size where its shape allows.** A scale that differs between
axes stretches space, and a distance measured in stretched space is only a bound, the input's
distance times the smallest scale. Near a copy pressed flat that says the surface is nearer
than it is, so a march creeps up to the copy and stops wherever the bound runs under its
threshold: anywhere in the copy's box, since outside it a copy is no nearer than the box
(`sd_box_gap`). A quiet band's flattened sphere draws as a square. **A shape that can take a
scale exactly declares `NodeDef::scaled`**: its body written once over a scale `sc`, which its
ordinary function holds at one. `CompileContext::solid_scaled` wraps it so its center and its
own Scale scale with the copy and a field is read at the unscaled point, and the repeats ask it
at each copy's size (`percopy::evaluate`). Box does at any scale; Cylinder, Cone, Hex Prism and
Pyramid while their two widths scale alike, since a round shape squeezed one way is no longer
that shape. A shape turned under its Transform rows or landing on something takes the bound, as
every other solid does.

**A list reaches a shader whole**, in two parts (`UniformProvider::NodeList`): a `vec4f` in the
uniform block, its length, its largest magnitude and where its items start, and its items in
the module's one read-only storage buffer, `list_items: array<vec4f>` at binding 104
(`compile::wgsl::ITEMS`), numbers packed four to an element and a color to each. A module reads
them through a `{list}_at(item, fallback)` it carries. A length change rebuilds nothing. Why a
storage buffer is in [decisions.md](decisions.md#a-lists-items-are-in-a-storage-buffer).

**Which item a copy reads is worked out exactly**, by `list_stretch` on a counted repeat and
`list_cycle` on an endless one: a GPU's `f32` division may land just under a whole quotient, and
an Intel GPU's does, which gave copy 7 of 14 the item before its own.

### Pictures on a solid

**A picture goes on a solid at its own scale.** It is a function over the whole plane and goes on
past its frame, so nothing is fitted and no solid is measured: a face of a default Box, 1.6 wide,
shows the middle of a 16:9 picture, 3.6 by 2. A picture is an Output's `frame` from another
workspace, a camera, a clip, or a whole video chain, computed where the ray lands.

**A shape's Color takes one** (`solids::skin`), on all of its sides, laid from the shape's center
in the space its own function is written in, inside the chain's turn and scale. So the picture
moves, turns and scales with the shape, and each shape in a chain has its own.
`CompileContext::picture_on_shape` writes the read, and `solids::tint` puts it where a flat
color's rgb would be. A transparent picture shows black through it.

**Texture (`surfacetexture`) puts one on everything built before it**, by its Projection: All
Sides; Front, Back, Left, Right, Top or Bottom alone, fading out as the surface turns away, so
six in a row are six pictures on a cube; or Around or Sphere, which wrap one round the up axis or
the center. Scale, Offset X and Y and Mix are its numbers, and a transparent picture shows the
solid's own color through it. A transform downstream of a Texture moves the picture with the
solid. A transform upstream of it, or a shape's own X, Y and Z, moves the solid through the
picture, which is then a projector.

**A side is chosen by the surface's normal**, four taps of the solid's distance, and the picture
is right way round on each seen from outside: across is a viewer's right, up is Y, and on the top
it stands with its foot to the front (`sd_side_x`, `sd_side_y`, `sd_side_z`). On All Sides three
reads are blended where the surface is slanted, and only one is made where it squarely faces an
axis. All of it is in the whole function alone, so it is paid once a pixel for each picture in the
scene, and once more where a One bounce reflection hits. There are no mipmaps, so a distant
textured surface shimmers ([rendering.md](rendering.md#render-3d)).

### Profiles

Extrude, Revolve and Heightfield make a shape from a picture: pushed out into a slab Depth
deep, spun round the upright axis as a lathe turns a vase, or raised into terrain. They are
the one place a field enters a distance, because a profile has a `uv`. **The picture is the
shape**, so unlike Texture's it is asked in the distance-only function too, at every march
step near enough for it to matter. A heavy chain behind it is paid at every step; an Output's
Frame, one texture read, is cheapest. With Colored by Picture, its color is read in the whole
function alone.

**A picture's value is not a distance.** A brightness or an alpha over Threshold says only
inside or outside. So each takes a **Steepness**: the fastest the value changes per unit of
the picture, about one over the width of its soft edge. The edge is then at least
`|Threshold − v| / Steepness` away, and that is the distance each reports, scaled into the
world. Too low and the march oversteps, and is put back on the surface it went
through ([rendering.md](rendering.md#render-3d)), but steps over parts thinner than the step; too
high and it creeps.
Outside the picture's frame the picture counts as empty.

**The frame is the picture's own.** It is two units tall and as wide as the picture's aspect
makes it, so an Extrude of a 1280 by 256 Text is ten units wide and a square camera's is two.
A cable carries no size: each output says whose frame it draws (`OutputDef::frame`), and
`CompileContext::frame_aspect` walks up from Profile through the nodes that leave a picture
where it was, a Blur among them, to the texture it came from, and reads that texture's size in
the shader. So a picture that changes size rebuilds nothing, and [the bounds](#bounds) of an
Extrude and a Revolve widen with it. Where the walk finds no texture — a drawn shape, a
picture moved by a Zoom, a Mix of two — the frame is 16:9. Heightfield has no frame: its
ground runs on past the picture, as the picture's own wrap draws it.

**A soft edge is what makes a low Steepness true**: a shape's own Softness, or a blurred
texture such as a Text. A Blur of a drawn shape is not one. It is a staircase of its taps, each
step as steep as the edge, so the surface speckles.

### Models

A 3D model is an STL, binary or text, or an OBJ (`mesh.rs`), and **two nodes show one, for two
different things**. Only the shape is read: an OBJ's texture and material are not, and a normal in
the file is not trusted, since many programs write zeros there. An STL is stood up, its third axis
being its height. Either node centers the model and makes its longest side two units.

**Model (`model`) is a solid**, so everything here carves, melts, twists and repeats it. A march
asks how far the surface is, which triangles do not say, so the file is converted into a grid of
distances (`mesh::grid`), and the shader reads the grid. Drawing it then costs what the grid costs,
however many triangles the file has. Edges are as sharp as the grid is fine. What the grid is made
by is four settings, set in [the import window](ui.md#the-import-window) and not on the node's
rows, because each converts the file again:

| | |
| --- | --- |
| Detail | points along the longest side, 16 to 256, default 96. Memory grows with its cube |
| Thickness | how far the surface is moved outward, for a part too thin for the grid to hold |
| Smoothing | how many times the distances are averaged with their neighbors, default 1, which takes the grain off a rough scan. It also wears away a part about as thin as the grid is fine: 0 keeps it |
| Holes | Filled is solid all through and wants a closed model; Hollow is the surface alone, for one that is open |

A model with nothing inside it says so on the node and names Hollow. The conversion is on a
worker, a rough grid first and then the one asked for (`mesh::bake`), and a render waits for the
second.

**Turntable (`turntable`) is a video source.** It draws the file's own triangles, so every edge is
as sharp as it was modelled, and nothing can be carved from it. Its camera, globe, light and
shading are [Render 3D](rendering.md#render-3d)'s, under the same names; Time turns the table.
Background is a color or any picture, cabled in. **Output** is the model over the background,
**Mask** is where it is, and **Model** is its picture alone, clear round it.
[rendering.md](rendering.md#a-models-triangles) has how it is drawn.

### The library

**Every solid node but Render 3D declares a family**, `NodeDef::family`, a `nodes::Family`
written in its own file under `solids/`, and the family is its submenu in the Nodes menu
([`nodes::library`](ui.md#the-nodes-menu-a-start-button-two-timers-and-a-mouse-that-speaks-in-crossings)).
Render 3D declares none: it turns a solid into a picture rather than making or changing one, so
it stands beside the families — at the head of the Solids submenu on a video workspace, and
at the top of the menu on a solids one. A registry test holds every solid but the render to a
family and no other node to one.

| Family | Nodes |
| --- | --- |
| Shapes | [Model](#models), Sphere, Box, Torus, Cylinder, Capsule, Octahedron, Ground, Cone, Hex Prism, Pyramid, Link, Box Frame, Ellipsoid, Superellipsoid, Helix, Slab, Dodecahedron, Icosahedron; Gyroid, a sheet that fills all of space, for intersecting with something finite |
| Fractals | Menger Sponge and Mandelbulb, whose Iterations is a `Code` option because it multiplies everything a render does; Fold, a kaleidoscope of the solid's copies |
| Profiles | Extrude, Revolve, Heightfield |
| Combine | Union, Subtract, Intersect; Stairs Union and Columns Union, two shaped seams; Exclusive, the overlap hollowed out; Morph, A into B by Amount |
| Space | Place, Stretch, Mirror Space, Fold Plane, Elongate |
| Surface | Round, Shell, Paint, Texture |
| Color | Stripes 3D, Height Gradient, Checker 3D, Facing, and Proximity and Contours, which paint by the distance to a second solid that is not drawn |
| Heavy | Repeat, Repeat Around, Scatter on Sphere, Twist, Bend, Wrap, Warp, Displace, Noise Displace |
| — | Render 3D |

Every shape in the first three rows but Model and Fold is in the chain. A color field changes only
color, so a march reads its input through it untouched. Each node's tooltip names its knobs.

**Heavy is the last family and holds the nine that make a render slow or clipped when
stacked**: `repeatgrid`, `repeataround`, `scattersphere`, `twist`, `bend`, `wrap`, `warp`,
`displace` and `noisedisplace`, in that order. They are nodes like any other, offered wherever a
node is, and fine alone; why they are set apart is in
[decisions.md](decisions.md#nine-solids-sit-in-a-heavy-family). The sections below, Repetition
among them, describe the code as it is.

### Thumbnails

**A solid port's thumbnail is a small render** from a fixed camera up and to the right of the
origin, `compile::wgsl::solid_thumbnail`, drawn in [the workspace
pass](rendering.md#the-workspace-pass) beside every other thumbnail. It marches the
distance-only function 48 steps, with no shadow and no floor, lights the hit from over the
camera's shoulder, and leaves the rest transparent black. The compiler emits both variants for
it.

## Adding a node

1. `src/nodes/yourname.rs` with a `pub static DEF: NodeDef`.
2. Add `pub mod yourname;` and `&yourname::DEF` to `REGISTRY` in `src/nodes/mod.rs`.
3. `cargo test` — the registry tests check slug uniqueness, that no key names two ports of a
   node (`no_two_ports_of_a_node_share_a_key`, an input and an output included), that option
   defaults are among their choices, that color defaults parse, that a hidden control has no
   port, and that a `Control::Press` sits on an `Action` input and nowhere else. Seven of them
   are constraints to satisfy rather than facts to discover:
   `uniform_ports_are_uniform_output_kinds` holds a uniform port — a number or a color — and
   an `OutputKind::Uniform` to each other — and an `Action` port to an `OutputKind::Action` — and
   refuses a field input on a CPU node, `uniform_outputs_and_cpu_state_come_together` refuses
   a CPU output without a `cpu` half or a `cpu` half with nothing to publish,
   `a_measurement_belongs_to_a_node_with_a_cpu_half` refuses a `measure_wgsl` with no `tick` to
   read the slot back, `a_dual_output_is_a_varying_number_a_tick_can_evaluate` refuses an
   `OutputDef::eval` anywhere its formula could not be the same function as the WGSL beside
   it, `a_moving_node_has_the_rows_its_timing_expands_into` holds a node with
   `NodeDef::timing` to the time rows, heading and mode `nodes::timing` expands it into, and
   `the_moving_nodes_and_their_rates_and_paces` names every node that moves with time with its
   rate and its pace,
   `no_node_function_reads_the_resolution` runs every generator of every
   node over every choice of every option and refuses `u_resolution`, `frag_coord`, the position
   builtin or `gl_FragCoord` in the emitted text, and `every_node_declares_a_category`
   refuses a node that is not in one of the menu's groups.
4. **Ask what field the body computed and threw away.** A shape's coverage, a noise value
   before it became a color, an escape count, a vignette's falloff, a halftone's ink: if the
   generator calculated one, it is an `OutputDef` beside the color. Name it out of the
   vocabulary in [what a generator
   publishes](#what-a-generator-publishes-beside-its-picture) — `mask` **only** for coverage
   or an inside/outside test, `value` for a raw quantity that is nothing more specific — and
  if the name it wants is not there, widen the list in
   `a_node_names_its_outputs_from_the_vocabulary` deliberately rather than by
   accident. If the field *is* the picture, as in a gradient, a checkerboard or an emboss,
   there is nothing to publish.
5. Snapshot the generated [WGSL](#wgsl), review it once by eye, and accept its `wgsl_`
   snapshots; `tests/shader_targets.rs` takes the module through naga to MSL, SPIR-V and HLSL.
6. Compile it on the GPU. `every_node_compiles_on_the_gpu` builds a shader for **every node
   in the registry, in every option combination, with inputs connected and unconnected**, and
   hands each to the driver. That is what makes porting cheap: a typo in a shader body is a
   test failure carrying the driver's own message, not a black frame found mid-set.
7. For a CPU node, give it CPU inputs, a `cpu` half, and the output kind that matches what
   it publishes — see [cpu.md](cpu.md). A parameter it wants to *write* rather than read is
   still an input with a control: `TickContext::write_control` moves the node's own knob
   through the command bus, which is how a roll of `slimemold`'s knobs lands somewhere a
   person can see it, and a private field would not be saved, shown or undoable. A node publishing a uniform number takes
   `OutputKind::Uniform` with `no_wgsl`, and is tested in `tests/uniform.rs` by ticking a
   headless `App` and reading `App::uniform` back. A node publishing a uniform **color** takes
   the same kind and is read back through `App::uniform_color`; `color` is the whole of that
   shape — a swatch its tick reads with `TickContext::color` and republishes with
   `publish_color`, which is what puts one color on every swatch downstream. A node publishing a *picture* — `camera`,
   `video` — takes `OutputKind::Texture` instead, publishes an `Arc<Frame>` from `tick`, and
   is tested the way `tests/video.rs` does it: tick until a frame arrives, then read the
   pixels back. A
   device it opens must fail into `error()`, never a panic: a missing microphone is a status
   line, not a crash.
