# SPDX-License-Identifier: AGPL-3.0-or-later
"""Fluid looks: a Fluid stirred by itself, then a handful of ordinary picture nodes that give
the dye a look. Every example is the same two halves — a stirrer that needs no hand (a ring of
points on a turning circle, or a row of them swaying along the floor) and the nodes after the
Fluid's Dye, Flow X, Flow Y or Curl — so what differs between tabs is the second half, and each
of those nodes works on any picture or number field. `cat_fluid.py` lists them after its own."""

import colorsys

# The Fluid's grid of dye: the Intel iGPU holds its rate here and not at 1024.
DETAIL = "512"

# Five hues of the toy's palettes, as (name, hues of its five hex colors, saturation, lightness
# shared by all five). A color list is an HSLA over number lists, and a number list made by
# hand is Numbers into a tree of Joins, so a palette carries its hues and one saturation and
# lightness.
PALETTES = {
    "aurora": ["#19f5c1", "#2b7cff", "#8a4dff", "#ff4fd8", "#6dff9a"],
    "ember": ["#ff2d55", "#ff6a00", "#ffb700", "#ff3d9a", "#8a2bff"],
    "lagoon": ["#00e5ff", "#0077ff", "#00ffb3", "#3d5afe", "#a8fff0"],
    "vapor": ["#ff71ce", "#01cdfe", "#05ffa1", "#b967ff", "#fffb96"],
    "sunset": ["#ff5e62", "#ff9966", "#ffd56b", "#c850c0", "#4158d0"],
    "cyber": ["#fcee0a", "#00f0ff", "#ff003c", "#7a00ff", "#00ff9f"],
}


def N(e, slug, options=None, **kw):
    """A node of `slug`: a tuple among `kw` is a cable from that (node, output) into the input of
    that name, anything else the input's knob. Returns (node, its first output)."""
    wires = {k: v for k, v in kw.items() if isinstance(v, tuple)}
    knobs = {k: v for k, v in kw.items() if not isinstance(v, tuple)}
    n = e.add(slug, 0, 0, controls=knobs, options=options)
    for key, (src, out) in wires.items():
        e.cable(src, out, n, key)
    return n, e.reg[slug]["outputs"][0]["key"]


def at(node, key):
    """Another output of a node `N` made."""
    return node[0], key


def hue_list(e, name):
    """The color list of a palette: its five hues Joined into a list, an HSLA's lightness and
    saturation the mean of the five."""
    hexes = PALETTES[name]
    hsl = [colorsys.rgb_to_hls(*(int(h[i : i + 2], 16) / 255 for i in (1, 3, 5))) for h in hexes]
    items = [N(e, "number", value=round(h, 3)) for h, _, _ in hsl]
    while len(items) > 1:
        joined = [N(e, "join", a=items[i], b=items[i + 1]) for i in range(0, len(items) - 1, 2)]
        items = joined + items[len(items) - len(items) % 2 :]
    sat = sum(s for _, _, s in hsl) / len(hsl)
    light = sum(l for _, l, _ in hsl) / len(hsl)
    return N(e, "hsla", h=items[0], s=round(max(sat, 0.9), 2), l=round(min(light, 0.56), 2))


def rainbow(e, count=6, s=0.85, l=0.55, start=0.0, end=1.0):
    """A color list round the hues: a Range into an HSLA's Hue."""
    hues = N(e, "range", options={"ends": "from"}, count=count, **{"from": start, "to": end})
    return N(e, "hsla", h=hues, s=s, l=l)


def heat(e, count=6, hot=0.14, dark=0.04, bright=0.97, s=1.0):
    """A color list from deep red to white-yellow: a Range for the hue and one for the lightness
    into one HSLA."""
    hues = N(e, "range", options={"ends": "both"}, count=count, **{"from": 0.0, "to": hot})
    lights = N(e, "range", options={"ends": "both"}, count=count, **{"from": dark, "to": bright})
    return N(e, "hsla", h=hues, s=s, l=lights)


def ring_stir(e, master, count=3, around=(0.3, 0.5), turns=1.0, brush=0.16, centre=None, spread=1.0, sway=None):
    """A Stroke of `count` points on a circle that `master` turns `turns` times a loop (a
    negative number turns it the other way), its radius breathing round `around` = (swing,
    middle). `centre` = (amplitude, offset) swings the circle's centre across, `sway` the same
    up and down."""
    breathe = e.add(
        "oscillator", 0, 0, controls={"amplitude": around[0], "offset": around[1], "speed": 0.37}
    )
    ring = e.add("circlepoints", 0, 0, controls={"count": float(count), "spread": spread})
    if turns == 1.0:
        e.cable(master, "cycles", ring, "start")
    else:
        spin = N(e, "multiply", a=(master, "cycles"), b=turns)
        e.cable(spin[0], "output", ring, "start")
    e.cable(breathe, "output", ring, "radius")
    for axis, swing in (("centerX", centre), ("centerY", sway)):
        if swing:
            osc = e.sway(0, 0, master, amplitude=swing[0], offset=swing[1])
            e.cable(osc, "output", ring, axis)
    stroke = e.add("stroke", 0, 0, controls={"radius": brush})
    e.cable(ring, "x", stroke, "x")
    e.cable(ring, "y", stroke, "y")
    return stroke


def floor_stir(e, master, count=4, height=-0.85, width=1.1, swing=0.35, brush=0.14):
    """A Stroke of `count` points in a row along the bottom of the frame, the row swaying side to
    side once a loop: the sources a fire, a smoke or a lamp rises from."""
    row = N(e, "range", options={"ends": "both"}, count=float(count), **{"from": -width, "to": width})
    level = N(e, "range", options={"ends": "both"}, count=float(count), **{"from": height, "to": height})
    osc = e.sway(0, 0, master, amplitude=swing, offset=0.0)
    xs = N(e, "add", a=row, b=(osc, "output"))
    stroke = e.add("stroke", 0, 0, controls={"radius": brush})
    e.cable(*xs, stroke, "x")
    e.cable(*level, stroke, "y")
    return stroke


def laid(e, stroke, color, strength=1.0):
    """`color` laid where the stroke's shape is: the Mix of nothing and the color by Shape, whose
    alpha is the density the Fluid is dyed with."""
    nothing = e.add("color", 0, 0, controls={"color": "#00000000"})
    amount = (stroke, "shape")
    if strength != 1.0:
        amount = N(e, "multiply", a=amount, b=strength)
    return N(e, "mix", a=(nothing, "output"), b=color, amount=amount)


def walked(e, stroke, colors, pace=0.3):
    """The stroke's dye: a Ramp through the color list `colors`, walked by how far the stroke has
    travelled."""
    walk = N(e, "multiply", a=(stroke, "travel"), b=pace)
    return N(e, "ramp", options={"interpolation": "smooth", "ends": "cycle"}, t=walk, colors=colors)


def fluid(e, stroke, dye, **knobs):
    """The Fluid, at the detail the iGPU holds, pushed by `stroke` and dyed by `dye`."""
    options = {"detail": DETAIL}
    options.update(knobs.pop("options", {}))
    node = e.add("fluid", 0, 0, controls=knobs, options=options)
    e.cable(stroke, "pushx", node, "pushx")
    e.cable(stroke, "pushy", node, "pushy")
    if dye is not None:
        e.cable(*dye, node, "dyeIn")
    return node


def show(e, picture):
    """`picture` into the example's one Output."""
    e.cable(*picture, e.output(0, 0), "input")


def hop(e, picture):
    """`picture` through an Output and back as its Frame: what a multi-tap node after it reads
    without running the chain behind it once a tap."""
    mid = e.output(0, 0)
    e.cable(*picture, mid, "input")
    return mid, "frame"


def opaque_hue(e, picture):
    """The dye's own hue at full strength: its straight red, green and blue back into an RGBA
    with an Alpha of one."""
    split = N(e, "channelsplitter", input=picture)
    return N(e, "rgba", r=at(split, "r"), g=at(split, "g"), b=at(split, "b"), a=1.0)


def density(e, dye):
    """The dye's Alpha, a number field."""
    return N(e, "alpha", input=dye)


def shoulder(e, field, k):
    """A soft shoulder of a density: x / (1 + x) of `k` times it, rising straight from nothing
    and curling over toward 1 where the toy's 1 - exp(-k·a) does."""
    x = N(e, "multiply", a=field, b=k)
    plus = N(e, "add", a=x, b=1.0)
    return N(e, "divide", a=x, b=plus)


def toned(e, dye, k=2.0, field=None):
    """The dye at its own hue, as strong as its density: the Mix of black and the opaque hue by
    the density's soft shoulder, so a thick dye saturates instead of clipping into white."""
    black = e.add("color", 0, 0, controls={"color": "#000000"})
    m = shoulder(e, field if field else density(e, dye), k)
    return N(e, "mix", a=(black, "output"), b=opaque_hue(e, dye), amount=m)


def gray(e, field):
    """A number field as a gray picture."""
    return N(e, "rgba", r=field, g=field, b=field, a=1.0)


def steep(e, field, distance=0.01):
    """How steep a field is, the length of its Slope."""
    s = N(e, "slope", input=field, distance=distance)
    return N(e, "pythagorean", a=at(s, "x"), b=at(s, "y"))


def relief(e, dye, strength, surface, light=(-0.6, 0.7, 0.9), ambient=0.35):
    """The dye's density as a height, lit from `light` over `surface`: Alpha into a gray
    picture into Height to Normal into Simple Light."""
    height = gray(e, density(e, dye))
    normals = N(e, "heighttonormal", input=height, strength=strength)
    return N(
        e,
        "simplelight",
        normalMap=at(normals, "color"),
        surfaceColor=surface,
        lightX=light[0],
        lightY=light[1],
        lightZ=light[2],
        ambient=ambient,
    )


def look(new, title, blurb, note, stirrer, fluid_knobs, chain, dyed=True, loop=8.0, width=420, strength=1.0):
    """One example: the note, a Master Gear, `stirrer(e, master)` → (stroke, color of the dye or
    None), the Fluid, and `chain(e, fluid)` → the picture shown."""
    e = new(title, blurb)
    e.note(40, 40, note, width=width)
    master = e.master(0, 0, length=loop)
    stroke, color = stirrer(e, master)
    dye = laid(e, stroke, color, strength) if dyed else None
    node = fluid(e, stroke, dye, **fluid_knobs)
    show(e, chain(e, node))
    return e


def ink(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=3, around=(0.3, 0.5), brush=0.16)
        return stroke, walked(e, stroke, hue_list(e, "aurora"))

    def chain(e, f):
        dye = (f, "dye")
        vivid = N(e, "saturate", input=toned(e, dye, 3.0), amount=1.3)
        return relief(e, dye, 5.0, vivid, ambient=0.6)

    return look(
        new,
        "Ink",
        "Dye through a soft shoulder, made vivid and lit from the side by its own density",
        "The Fluid's Dye is a premultiplied HDR picture whose alpha is the density. Gamma lifts "
        "the thin ink without clipping the thick, Saturate pushes the colors, and the same "
        "density, as a gray height through Height to Normal and Simple Light, is the relief the "
        "light rakes across. Try the light's X and Y on Simple Light, Height to Normal's "
        "Strength, or Dye Fade on the Fluid for ink that stays or goes.",
        stir,
        dict(swirl=18.0, dyeFade=0.55, motionFade=0.22),
        chain,
    )


def black(e):
    return e.add("color", 0, 0, controls={"color": "#000000"}), "output"


def paint(e, hex_color):
    return N(e, "color", color=hex_color)


def neon(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=2, around=(0.35, 0.5), turns=-1.0, brush=0.12)
        return stroke, walked(e, stroke, hue_list(e, "cyber"), pace=0.4)

    def chain(e, f):
        dye = (f, "dye")
        r = shoulder(e, steep(e, density(e, dye)), 1.5)
        hue = opaque_hue(e, dye)
        line = N(e, "mix", a=black(e), b=hue, amount=r)
        hot = N(e, "mix", a=hue, b=paint(e, "#ffffff"), amount=0.55)
        core = N(e, "mix", a=black(e), b=hot, amount=N(e, "multiply", a=N(e, "power", base=r, exponent=4.0), b=0.75))
        lit = N(e, "layerblend", options={"blend_mode": "add"}, background=line, foreground=core)
        glow = N(e, "bloom", options={"quality": "low"}, input=hop(e, lit), threshold=0.35, intensity=1.8, radius=0.025)
        return at(glow, "color")

    return look(
        new,
        "Neon",
        "Glowing lines wherever the dye's density is steep, and a bloom round them",
        "Slope reads how steeply the density rises, so only the edges of the dye light up: a "
        "thin ink shows nothing and a sharp front shows a bright line, in the dye's own hue with "
        "a hotter core. The picture goes through an Output's Frame before Bloom so the chain "
        "behind it is paid once. Try Bloom's Intensity and Radius, Slope's Distance, or Swirl "
        "on the Fluid for more edges to light.",
        stir,
        dict(swirl=28.0, dyeFade=1.0, motionFade=0.25),
        chain,
    )


def oil(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=3, around=(0.25, 0.45), turns=0.6, brush=0.17)
        return stroke, paint(e, "#ffffff")

    def chain(e, f):
        dye = (f, "dye")
        a = density(e, dye)
        film = N(e, "multiply", a=N(e, "power", base=a, exponent=0.45), b=0.8)
        bands = N(e, "ramp", options={"interpolation": "smooth", "ends": "cycle"}, t=film, colors=rainbow(e, 6, 0.6, 0.6))
        slick = N(e, "mix", a=black(e), b=bands, amount=shoulder(e, a, 2.5))
        return relief(e, dye, 6.0, slick, light=(-0.4, 0.6, 0.8), ambient=0.75)

    return look(
        new,
        "Oil film",
        "A thin-film rainbow read off the dye's density, with a sheen",
        "The Fluid lays plain white dye; the color is all in the Ramp. Alpha, bent by a Power "
        "so the thin edge of the dye spreads out, is the film's thickness, and the Ramp walks "
        "it round a ring of hues set to Cycle, so each fold of density is a new band. The same "
        "density lit by Simple Light is the highlight. Try the Power's Exponent for tighter or "
        "looser bands, the Ramp's Interpolation, or the Range's Count.",
        stir,
        dict(swirl=14.0, dyeFade=0.2, motionFade=0.3),
        chain,
    )


def marble(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=2, around=(0.3, 0.5), turns=0.5, brush=0.2, centre=(0.4, 0.0))
        return stroke, paint(e, "#ffffff")

    def chain(e, f):
        dye = (f, "dye")
        a = density(e, dye)
        veins = N(e, "multiply", a=N(e, "power", base=a, exponent=0.45), b=2.0)
        bands = N(e, "ramp", options={"interpolation": "steps", "ends": "cycle"}, t=veins, colors=hue_list(e, "sunset"))
        stone = N(e, "mix", a=black(e), b=bands, amount=shoulder(e, a, 25.0))
        return relief(e, dye, 3.0, stone, light=(-0.5, 0.6, 1.2), ambient=0.8)

    return look(
        new,
        "Marble",
        "Hard bands of color, one for each fold of the dye's density",
        "A Ramp set to Steps holds each color of its list flat, and what it walks is the "
        "density bent by a Power, so every contour of the dye is the edge of a band. The list "
        "is five hues Joined by hand and an HSLA. Dye Fade is low and Motion Fade high, so the "
        "ink stays and keeps folding over itself. Try the Ramp's Ends on Clamp, a smaller "
        "Exponent for more bands, or Swirl.",
        stir,
        dict(swirl=6.0, dyeFade=0.07, motionFade=1.0),
        chain,
    )


def flow(new):
    def stir(e, master):
        return ring_stir(e, master, count=3, around=(0.3, 0.5), turns=1.0, brush=0.2), None

    def chain(e, f):
        fx, fy = (f, "flowx"), (f, "flowy")
        angle = N(e, "atan2", x=fx, y=fy)
        turn = N(e, "add", a=N(e, "multiply", a=angle, b=0.159), b=0.5)
        colors = rainbow(e, 7, 0.95, 0.55)
        hues = N(e, "ramp", options={"interpolation": "smooth", "ends": "cycle"}, t=turn, colors=colors)
        speed = N(e, "pythagorean", a=fx, b=fy)
        return N(e, "mix", a=black(e), b=hues, amount=shoulder(e, speed, 0.3))

    return look(
        new,
        "Flow",
        "No dye at all: the direction the fluid moves is the hue, its speed the brightness",
        "Nothing here is dyed. Flow X and Flow Y are the fluid's motion as two number fields: "
        "Atan2 turns them into the direction it is moving, which a cycling Ramp turns into a "
        "hue, and Pythagorean is the speed, which is how bright it is. Where the fluid is "
        "still the picture is black. Try Motion Fade, for how long a push is felt, or the "
        "shoulder's multiplier on speed.",
        stir,
        dict(swirl=20.0, dyeFade=1.0, motionFade=0.35),
        chain,
        dyed=False,
    )


def fire(new):
    def stir(e, master):
        return floor_stir(e, master, count=5, height=-0.9, width=1.2, swing=0.4, brush=0.14), paint(e, "#ffffff")

    def chain(e, f):
        wx = N(e, "simplex", options={"timing": "on"}, scale=3.0, speed=0.6)
        wy = N(e, "simplex", options={"timing": "on"}, scale=3.0, speed=0.6, phaseOffset=0.5)
        wobbled = N(e, "offset", input=(f, "dye"), x=at(wx, "value"), y=at(wy, "value"), amount=0.08)
        a = density(e, wobbled)
        flame = N(e, "ramp", options={"interpolation": "smooth", "ends": "clamp"}, t=shoulder(e, a, 2.5), colors=heat(e))
        lit = N(e, "mix", a=black(e), b=flame, amount=shoulder(e, a, 12.0))
        glow = N(e, "bloom", options={"quality": "low"}, input=hop(e, lit), threshold=0.5, intensity=1.0, radius=0.025)
        return at(glow, "color")

    return look(
        new,
        "Fire",
        "A row of sources along the floor, rising, through a ramp from deep red to white",
        "A row of Stroke points sways along the bottom of the frame and Rise lifts the dense "
        "dye. Two Simplex noises, turning slowly, are the X and Y of an Offset that wobbles "
        "the dye a little at its edges. The density goes through a Ramp from deep red to "
        "white-yellow, a Range of hues and a Range of lightnesses into one HSLA, and Bloom "
        "gives it the glow. Try Rise, the noise Scale, or the heat ramp's Count.",
        stir,
        dict(swirl=26.0, dyeFade=0.8, motionFade=0.5, rise=200.0),
        chain,
        strength=4.0,
    )


def smoke(new):
    def stir(e, master):
        return floor_stir(e, master, count=3, height=-0.9, width=0.7, swing=0.35, brush=0.15), paint(e, "#ffffff")

    def chain(e, f):
        dye = (f, "dye")
        grey = N(e, "mix", a=black(e), b=paint(e, "#d8dce4"), amount=shoulder(e, density(e, dye), 4.0))
        return relief(e, dye, 7.0, grey, light=(-0.6, 0.8, 0.9), ambient=0.7)

    return look(
        new,
        "Smoke",
        "Grey, soft and lit from one side, rising from three sources",
        "Three Stroke points sway along the floor and Rise carries the dye upward. The picture "
        "is only the density: a soft shoulder of Alpha mixes black into grey, and Height to "
        "Normal and Simple Light rake a light across it from the upper left, so the plume has "
        "a side that is lit and a side that is not. Try the light's X and Y, Height to Normal's "
        "Strength, or Rise.",
        stir,
        dict(swirl=13.0, dyeFade=0.4, motionFade=0.3, rise=55.0),
        chain,
        strength=2.5,
    )


def lava(new):
    def stir(e, master):
        stroke = floor_stir(e, master, count=3, height=-0.8, width=0.7, swing=0.25, brush=0.2)
        return stroke, walked(e, stroke, hue_list(e, "ember"), pace=0.2)

    def chain(e, f):
        dye = (f, "dye")
        a = density(e, dye)
        blob = N(e, "threshold", input=shoulder(e, a, 2.0), threshold=0.45, smooth=0.03)
        body = opaque_hue(e, dye)
        lit = relief(e, dye, 8.0, body, light=(-0.4, 0.5, 0.7), ambient=0.65)
        backdrop = N(e, "lineargradient", startColor="#7a2410", endColor="#0c0408", angle=0.25)
        return N(e, "mix", a=backdrop, b=lit, amount=blob)

    return look(
        new,
        "Lava lamp",
        "Slow blobs with a lit rim, rising over a dark gradient",
        "Dye Fade is almost nothing and Swirl nearly so, so the wax stays and moves slowly. "
        "Threshold cuts the density into a hard-edged blob; where it is on, the picture is the "
        "dye lit by Simple Light, so the rim catches the light, and where it is off, a Linear "
        "Gradient shows. Try the Threshold's level and Smooth, Rise, or the gradient's colors.",
        stir,
        dict(swirl=1.5, dyeFade=0.15, motionFade=1.1, rise=42.0),
        chain,
        loop=12.0,
    )


def glass(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=3, around=(0.3, 0.5), turns=0.7, brush=0.18)
        return stroke, paint(e, "#ffffff")

    def chain(e, f):
        a = density(e, (f, "dye"))
        s = N(e, "slope", input=a, distance=0.04)
        sky = N(e, "lineargradient", startColor="#2a63ff", endColor="#ff5aa8", angle=0.2)
        reeds = N(e, "stripes", frequency=10.0, color1="#ffffff", color2="#707888", smoothing=0.3, rotation=0.25)
        behind = N(e, "layerblend", options={"blend_mode": "multiply"}, background=sky, foreground=reeds)
        bent = N(e, "offset", input=behind, x=at(s, "x"), y=at(s, "y"), amount=-0.1)
        return N(e, "chromaticaberration", input=hop(e, bent), offset=0.012)

    return look(
        new,
        "Glass",
        "A reeded picture seen through the dye, bent wherever the density slopes",
        "The dye is a lens and not a color. Slope reads which way the density rises, and Offset "
        "reads the picture behind it, a gradient under a reeded stripe, at that slope's "
        "distance from each point, so the stripes bend only where the fluid is thick. "
        "Chromatic Aberration, after an Output's Frame, pulls red and blue apart at the "
        "edges. Try the Offset's Amount, Slope's Distance, or the stripes' Frequency.",
        stir,
        dict(swirl=8.0, dyeFade=1.6, motionFade=0.5),
        chain,
    )


def silk(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=4, around=(0.3, 0.5), turns=-0.8, brush=0.15)
        return stroke, walked(e, stroke, hue_list(e, "vapor"), pace=0.3)

    def chain(e, f):
        dye = (f, "dye")
        grain = N(e, "perlin", scale=70.0, contrast=2.0)
        combed = N(e, "streaks", options={"samples": "16"}, input=hop(e, at(grain, "color")), x=(f, "flowx"), y=(f, "flowy"), length=0.3)
        tinted = N(e, "layerblend", options={"blend_mode": "overlay"}, background=opaque_hue(e, dye), foreground=combed)
        lit = N(e, "multiply", a=shoulder(e, density(e, dye), 2.2), b=1.6)
        return N(e, "mix", a=black(e), b=N(e, "gamma", input=tinted, gamma=2.0), amount=lit)

    return look(
        new,
        "Silk",
        "A fine grain combed along the flow and tinted by the dye",
        "Streaks smears a picture along two number fields, here Flow X and Flow Y, so the fine "
        "Perlin grain is combed into threads that run the way the fluid runs. The threads "
        "multiply the dye's own hue, and the dye's density says where they show. The grain "
        "goes through an Output's Frame first, so it is drawn once and read many times. Try "
        "Streaks' Length and Samples, the grain's Scale, or Swirl.",
        stir,
        dict(swirl=12.0, dyeFade=0.3, motionFade=0.4),
        chain,
    )


def watercolor(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=3, around=(0.3, 0.5), turns=0.8, brush=0.17)
        return stroke, walked(e, stroke, hue_list(e, "lagoon"), pace=0.25)

    def chain(e, f):
        dye = (f, "dye")
        a = density(e, dye)
        speckle = N(e, "perlin", scale=90.0, foreground="#ffffff", background="#cfc8b8", contrast=1.4)
        paper = N(e, "layerblend", options={"blend_mode": "multiply"}, background=paint(e, "#f6f1e4"), foreground=at(speckle, "color"))
        rim = N(e, "multiply", a=shoulder(e, steep(e, a), 0.4), b=0.3)
        wash = N(e, "add", a=shoulder(e, a, 1.5), b=rim)
        pigment = N(e, "saturate", input=opaque_hue(e, dye), amount=1.4)
        stain = N(e, "mix", a=paint(e, "#ffffff"), b=pigment, amount=wash)
        return N(e, "layerblend", options={"blend_mode": "multiply"}, background=paper, foreground=stain)

    return look(
        new,
        "Watercolor",
        "Pigment on paper: lighter where it is thin, darker at the rims, with grain",
        "The picture is subtractive: a paper color with a Perlin grain multiplied in, and over "
        "it a Multiply of the pigment. The pigment is the dye's hue mixed from white by its "
        "density, plus a little extra wherever Slope finds the edge, so each wash has a darker "
        "rim as drying leaves it. Dye Fade is low, so the washes last. Try the rim's multiplier, "
        "the paper color, or Motion Fade.",
        stir,
        dict(swirl=8.0, dyeFade=0.3, motionFade=0.7),
        chain,
        strength=0.5,
    )


def topography(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=3, around=(0.3, 0.5), turns=0.7, brush=0.2)
        return stroke, paint(e, "#ffffff")

    def chain(e, f):
        dye = (f, "dye")
        a = density(e, dye)
        height = N(e, "multiply", a=N(e, "power", base=a, exponent=0.45), b=1.3)
        bands = N(e, "ramp", options={"interpolation": "steps", "ends": "cycle"}, t=height, colors=hue_list(e, "lagoon"))
        land = N(e, "mix", a=black(e), b=bands, amount=shoulder(e, a, 30.0))
        edges = N(e, "edgedetection", options={"mode": "sobel_gray"}, input=hop(e, land), strength=2.0)
        tint = N(e, "mix", a=black(e), b=land, amount=0.25)
        return N(e, "layerblend", options={"blend_mode": "add"}, background=tint, foreground=edges)

    return look(
        new,
        "Topography",
        "Contour lines of the density, drawn where the stepped bands meet",
        "A Ramp set to Steps turns the density into flat bands of color, one per contour, and "
        "Edge Detection, after an Output's Frame, draws a line wherever one band meets the "
        "next, laid over a dim copy of the bands themselves like a map's tints. Try Edge "
        "Detection's Strength or its Mode, the Power's Exponent for more contours, or Swirl.",
        stir,
        dict(swirl=7.0, dyeFade=0.14, motionFade=0.7),
        chain,
    )


def pixel(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=3, around=(0.3, 0.5), turns=0.9, brush=0.16)
        return stroke, walked(e, stroke, hue_list(e, "vapor"), pace=0.3)

    def chain(e, f):
        cells = N(e, "mosaic", options={"shape": "square"}, input=(f, "dye"), cellSize=10.0, randomness=0.0, borderWidth=0.0)
        level = N(e, "multiply", a=shoulder(e, density(e, cells), 1.5), b=4.99)
        whole = N(e, "floor", input=level)
        part = N(e, "subtract", a=level, b=whole)
        tick = N(e, "dither", options={"mode": "bayer4"}, value=part, scale=2.0)
        stepped = N(e, "add", a=whole, b=at(tick, "mask"))
        shade = N(e, "multiply", a=stepped, b=0.2)
        look_up = N(e, "ramp", options={"interpolation": "steps", "ends": "clamp"}, t=shade, colors=hue_list(e, "vapor"))
        return N(e, "mix", a=paint(e, "#06060d"), b=look_up, amount=N(e, "threshold", input=shade, threshold=0.05, smooth=0.01))

    return look(
        new,
        "Pixel",
        "The dye in big square cells, five colors, dithered between neighbours",
        "Mosaic flattens the dye into square cells. The cell's density, bent by a soft "
        "shoulder, is cut into five levels; its remainder goes through Dither, whose Mask says "
        "whether this cell steps up to the next level, and a Ramp set to Steps turns the level "
        "into one of the palette's five colors. Try Mosaic's Cell Size with Dither's Scale "
        "matching it, Dither's Mode, or the Ramp's list.",
        stir,
        dict(swirl=16.0, dyeFade=0.5, motionFade=0.3),
        chain,
    )


def halftone(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=3, around=(0.3, 0.5), turns=-0.7, brush=0.17)
        return stroke, walked(e, stroke, hue_list(e, "vapor"), pace=0.25)

    def chain(e, f):
        dye = (f, "dye")
        wash = N(e, "mix", a=paint(e, "#ffffff"), b=opaque_hue(e, dye), amount=shoulder(e, density(e, dye), 4.0))
        dots = N(e, "halftone", options={"mode": "cmyk"}, input=wash, dotSize=10.0)
        return N(e, "layerblend", options={"blend_mode": "multiply"}, background=paint(e, "#f6f1e4"), foreground=at(dots, "color"))

    return look(
        new,
        "Halftone",
        "The dye printed as cyan, magenta and yellow dots on paper",
        "The dye is mixed from white by its density and handed to Halftone in CMYK mode, which "
        "prints each ink as dots at its own angle; Multiply lays that over a paper color so the "
        "white of the page shows between them. Try Dot Size, Smoothness, Halftone's Mode set to "
        "Mono, or the paper color.",
        stir,
        dict(swirl=12.0, dyeFade=0.4, motionFade=0.4),
        chain,
    )


def dragged(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=3, around=(0.3, 0.5), turns=1.0, brush=0.16)
        return stroke, None

    e = new("Dragged checkerboard", "A checkerboard painted onto a picture that the fluid's flow carries round")
    e.note(
        40,
        40,
        "The brush paints a checkerboard where the stroke is, and an Output's Frame is the "
        "picture so far. Each frame Offset reads that picture a little way back along Flow X "
        "and Flow Y, so the paint is carried by the fluid, and a Mix with black fades it. The "
        "Fluid shows nothing itself: it is only the wind. Try the Offset's Amount, the fade, "
        "the Checkerboard's Frequency, or Swirl.",
        width=420,
    )
    master = e.master(0, 0, length=8.0)
    stroke, _ = stir(e, master)
    f = fluid(e, stroke, None, swirl=14.0, dyeFade=1.0, motionFade=0.3)
    board = N(e, "checkerboard", frequency=14.0, color1="#ff4fd8", color2="#19f5c1")
    ink = laid(e, stroke, board, 2.0)
    out = e.output(0, 0)
    carried = N(e, "offset", input=(out, "frame"), x=(f, "flowx"), y=(f, "flowy"), amount=-0.05)
    dim = N(e, "mix", a=black(e), b=carried, amount=0.99)
    fresh = N(e, "layerblend", options={"blend_mode": "normal"}, background=dim, foreground=ink)
    e.cable(*fresh, out, "input")
    return e


def kaleidoscope(new):
    def stir(e, master):
        stroke = ring_stir(e, master, count=3, around=(0.25, 0.4), turns=-0.6, brush=0.17)
        return stroke, paint(e, "#ffffff")

    def chain(e, f):
        dye = (f, "dye")
        a = density(e, dye)
        film = N(e, "multiply", a=N(e, "power", base=a, exponent=0.45), b=0.9)
        bands = N(e, "ramp", options={"interpolation": "smooth", "ends": "cycle"}, t=film, colors=rainbow(e, 6, 0.7, 0.58))
        slick = N(e, "mix", a=black(e), b=bands, amount=shoulder(e, a, 3.0))
        return N(e, "kaleidoscope", input=slick, segments=8.0, twist=0.15, zoom=0.8)

    return look(
        new,
        "Kaleidoscope of a fluid",
        "A fluid's film colors folded into eight wedges",
        "The picture is Oil film's, a cycling Ramp of the dye's density, and Kaleidoscope folds "
        "the frame into eight mirrored wedges, so the one fluid is also its own reflection. "
        "Because it reads pictures and not pixels it costs almost nothing. Try Segments, Twist "
        "and Zoom on the Kaleidoscope, or the ring's turns.",
        stir,
        dict(swirl=14.0, dyeFade=0.2, motionFade=0.3),
        chain,
    )


def examples(new):
    return [
        ink(new),
        neon(new),
        oil(new),
        marble(new),
        flow(new),
        fire(new),
        smoke(new),
        lava(new),
        glass(new),
        silk(new),
        watercolor(new),
        topography(new),
        pixel(new),
        halftone(new),
        dragged(new),
        kaleidoscope(new),
    ]
