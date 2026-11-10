# SPDX-License-Identifier: AGPL-3.0-or-later
"""Particles: free points carried by any two number fields and drawn into a long exposure.
Sparks shed off the edges of a camera picture, the same edges dyeing a fluid that carries them,
Plume's three particle looks — Stardust, Fireflies and Snow — on a fluid a Drift stirs, and
points riding the contours of a noise, which is no fluid at all. `cat_fluid.py` lists them
after its own."""

# A fluid's dye at the Detail the Intel iGPU holds its rate at.
DETAIL = "512"

CHOOSE_CAMERA = "Choose your camera under Main Input, in the panel on the left."


def camera(e):
    """The Main Input's picture, whatever video is chosen in its panel: the node and its port."""
    return e.add("maininput", 0, 0, options={"uniforms": "off", "events": "off"}), "frame"


def palette(e, hue_from, hue_to, s=1.0, l=0.6, count=5):
    """A color list of `count` hues from `hue_from` to `hue_to`: an HSLA over a Range."""
    hues = e.add("range", 0, 0, controls={"count": float(count), "from": hue_from, "to": hue_to})
    colors = e.add("hsla", 0, 0, controls={"s": s, "l": l})
    e.cable(hues, "list", colors, "h")
    return colors


def particles(e, colors=None, **controls):
    """A Particles at the examples' Detail, painted from `colors` where a list is given."""
    options = {"detail": DETAIL}
    for key in ("colorBy", "edges"):
        if key in controls:
            options[key] = controls.pop(key)
    p = e.add("particles", 0, 0, controls=controls, options=options)
    if colors is not None:
        e.cable(colors, "output", p, "colors")
    return p


def carried(e, fluid, p):
    """The points carried by the fluid's flow."""
    e.cable(fluid, "flowx", p, "flowx")
    e.cable(fluid, "flowy", p, "flowy")


def bloomed(e, picture, key, threshold, intensity, radius=0.02):
    """`picture` into an Output, and that Output's Frame through a Bloom into the one shown, so
    the bloom reads one picture rather than running everything before it again."""
    scene = e.output(0, 0)
    e.cable(picture, key, scene, "input")
    glow = e.add("bloom", 0, 0, controls={"threshold": threshold, "intensity": intensity, "radius": radius}, options={"quality": "medium"})
    e.cable(scene, "frame", glow, "input")
    e.cable(glow, "color", e.output(0, 0), "input")
    return glow


def added(e, under, under_key, over, over_key):
    """`over` added onto `under`: light over a picture."""
    blend = e.add("layerblend", 0, 0, options={"blend_mode": "add"})
    e.cable(under, under_key, blend, "background")
    e.cable(over, over_key, blend, "foreground")
    return blend


def edges_of(e, source, key, reach=1.0):
    """Where `source` has edges, as a number from 0 to 1: Edge Detection `reach` pixels across,
    its Luminosity, and a Smoothstep that keeps the camera's grain out. Returns the edge picture
    and the mask."""
    edges = e.add("edgedetection", 0, 0, controls={"sampleDistance": reach})
    e.cable(source, key, edges, "input")
    lum = e.add("luminosity", 0, 0)
    e.cable(edges, "output", lum, "input")
    mask = e.add("smoothstep", 0, 0, controls={"edgeA": 0.15, "edgeB": 0.5})
    e.cable(lum, "output", mask, "input")
    return edges, mask


def dimmed(e, source, key, white=0.35):
    """`source` darkened to `white`, a picture for light to be laid over."""
    dim = e.add("levels", 0, 0, controls={"outWhite": white})
    e.cable(source, key, dim, "input")
    return dim


def drift_fluid(e, **controls):
    """A Fluid at the examples' Detail stirred by Drift: three points on a circle the gear turns
    once in six seconds, its radius breathing, each a Stroke. Nothing dyes it."""
    master = e.master(0, 0, length=6.0)
    breathe = e.add("oscillator", 0, 0, controls={"amplitude": 0.3, "offset": 0.5, "speed": 0.37})
    ring = e.add("circlepoints", 0, 0, controls={"count": 3.0})
    e.cable(master, "cycles", ring, "start")
    e.cable(breathe, "output", ring, "radius")
    stroke = e.add("stroke", 0, 0, controls={"radius": 0.16})
    e.cable(ring, "x", stroke, "x")
    e.cable(ring, "y", stroke, "y")
    fluid = e.add("fluid", 0, 0, controls=controls, options={"detail": DETAIL})
    e.cable(stroke, "pushx", fluid, "pushx")
    e.cable(stroke, "pushy", fluid, "pushy")
    return fluid


def sparks_off_the_edges(new):
    e = new("Sparks off the edges", "Sparks born on the edges of the camera picture drift up over it")
    e.note(
        40,
        40,
        CHOOSE_CAMERA + " Edge Detection finds the outlines in the picture, and that is "
        "Particles' Spawn: a spark is born only where an edge is bright. They float up by "
        "Gravity Y, Wander sways them, and each lives about Life seconds before it is born "
        "again on an edge. Fade is how fast the streaks they leave go. Try Count, Size, or "
        "Gravity Y below zero to rain them down.",
    )
    source, key = camera(e)
    _, mask = edges_of(e, source, key)
    p = particles(
        e,
        palette(e, 0.0, 0.12),
        count=20000.0,
        size=1.5,
        life=2.0,
        wander=0.1,
        gravityy=0.25,
        speedGlow=0.0,
        fade=4.0,
        brightness=0.6,
        colorBy="seed",
    )
    e.cable(mask, "output", p, "spawn")
    scene = added(e, dimmed(e, source, key), "output", p, "trail")
    bloomed(e, scene, "output", 0.7, 0.6)
    return e


def edges_shed_into_a_fluid(new):
    e = new("Edges shed into a fluid", "The camera's edges dye a rising fluid, and the fluid carries the sparks born on them")
    e.note(
        40,
        40,
        CHOOSE_CAMERA + " The edges of the picture do two things: they are where Particles "
        "are born, and where they are, an orange is added to a Fluid's Dye. Rise lifts the dense "
        "dye like smoke, so the edges shed plumes, and Flow X and Flow Y carry the sparks up "
        "with it. Try Rise on the Fluid, Swirl for curlier plumes, or Speed on the Particles.",
    )
    source, key = camera(e)
    _, mask = edges_of(e, source, key, reach=3.0)
    nothing = e.add("color", 0, 0, controls={"color": "#00000000"})
    smoke = e.add("color", 0, 0, controls={"color": "#ff7a30"})
    dye = e.add("mix", 0, 0)
    e.cable(nothing, "output", dye, "a")
    e.cable(smoke, "output", dye, "b")
    e.cable(mask, "output", dye, "amount")
    fluid = e.add("fluid", 0, 0, controls={"rise": 200.0, "dyeFade": 0.2, "motionFade": 0.3, "swirl": 20.0}, options={"detail": DETAIL})
    e.cable(dye, "output", fluid, "dyeIn")
    p = particles(e, palette(e, 0.02, 0.15), count=30000.0, size=1.4, life=3.0, speedGlow=0.6, fade=5.0, brightness=0.6)
    e.cable(mask, "output", p, "spawn")
    carried(e, fluid, p)
    smoky = added(e, dimmed(e, source, key), "output", fluid, "dye")
    scene = added(e, smoky, "output", p, "trail")
    # No Bloom: the fluid and the two inlets reading the edges take the iGPU's frame already.
    e.cable(scene, "output", e.output(0, 0), "input")
    return e


def stardust(new):
    e = new("Stardust", "A hundred and fifty thousand points ride a fluid three points stir: Plume's Stardust")
    e.note(
        40,
        40,
        "Three points on a turning circle stir a Fluid, which shows nothing of itself: its Flow "
        "X and Flow Y carry a hundred and fifty thousand Particles. A point is faint while it "
        "is still and bright while it moves — Speed Glow — so the stir is drawn in the dust "
        "it moves. These are Plume's Stardust settings. Try Speed Glow at 0, Fade lower for "
        "longer streaks, or Color By.",
    )
    fluid = drift_fluid(e, swirl=22.0, motionFade=0.2)
    p = particles(
        e,
        palette(e, 0.45, 0.85, s=0.8),
        count=150000.0,
        size=1.2,
        life=6.25,
        speedGlow=0.97,
        fade=5.5,
        brightness=0.1,
    )
    carried(e, fluid, p)
    bloomed(e, p, "trail", 0.08, 0.85)
    return e


def fireflies(new):
    e = new("Fireflies", "Twelve hundred big soft points that twinkle as a slow fluid carries them: Plume's Fireflies")
    e.note(
        40,
        40,
        "Few, big Particles on a slowly stirred Fluid: Twinkle pulses each on a rate of its "
        "own, Wander sways it, and each lives about Life seconds, fading in and out. Speed at "
        "0.3 lets the fluid carry them at a third of its pace, and the Bloom makes them glow. "
        "These are Plume's Fireflies. Try Twinkle at 0, Speed at 1, Size, or Count.",
    )
    fluid = drift_fluid(e, swirl=14.0, motionFade=0.3)
    p = particles(
        e,
        palette(e, 0.12, 0.22),
        count=1200.0,
        size=8.0,
        life=12.5,
        wander=0.036,
        twinkle=1.0,
        speedGlow=0.3,
        fade=9.0,
        brightness=0.5,
        speed=0.3,
    )
    carried(e, fluid, p)
    bloomed(e, p, "trail", 0.1, 1.2)
    return e


def snow(new):
    e = new("Snow", "Seventy-five hundred small white points falling through a stirred fluid: Plume's Snow")
    e.note(
        40,
        40,
        "Many small, nearly white Particles fall by Gravity Y, sway by Wander and are blown "
        "about by the Fluid the three points stir, at Speed 0.4 of its pace. They live forever "
        "— Life 0 — and Edges is Wrap, so what falls out of the bottom comes in at the top. A "
        "quick Fade keeps each flake a dot. These are Plume's Snow settings. Try Gravity X for "
        "a wind.",
    )
    fluid = drift_fluid(e, swirl=12.0, motionFade=0.35)
    p = particles(
        e,
        palette(e, 0.55, 0.62, s=0.3, l=0.9),
        count=7500.0,
        size=3.5,
        life=0.0,
        gravityy=-0.15,
        wander=0.024,
        speedGlow=0.33,
        fade=40.0,
        brightness=0.6,
        speed=0.4,
        edges="wrap",
    )
    carried(e, fluid, p)
    bloomed(e, p, "trail", 0.5, 0.3)
    return e


def noise_currents(new):
    e = new("Noise currents", "Points flowing round the hills of a noise, with no fluid anywhere")
    e.note(
        40,
        40,
        "Particles follow any two number fields. Here they are a Perlin noise's Slope turned a "
        "quarter round: Flow X is the slope up and Flow Y the slope across, negated, so the "
        "points circle the hills of the noise instead of rolling down them, and the noise "
        "drifts slowly so the currents change. Color By Speed paints the fast ones last in the "
        "list. Try the Perlin's Scale, or swap the two flows to make them roll downhill.",
    )
    noise = e.add("perlin", 0, 0, controls={"scale": 2.5, "speed": 0.1})
    slope = e.add("slope", 0, 0, controls={"distance": 0.05})
    e.cable(noise, "value", slope, "input")
    across = e.add("multiply", 0, 0, controls={"b": -1.0})
    e.cable(slope, "x", across, "a")
    p = particles(
        e,
        palette(e, 0.5, 0.95, count=6),
        count=60000.0,
        size=1.0,
        life=4.0,
        speed=0.3,
        speedGlow=0.7,
        fade=1.5,
        brightness=0.35,
        colorBy="speed",
    )
    e.cable(slope, "y", p, "flowx")
    e.cable(across, "output", p, "flowy")
    bloomed(e, p, "trail", 0.4, 0.8)
    return e


def examples(new):
    return [
        sparks_off_the_edges(new),
        edges_shed_into_a_fluid(new),
        stardust(new),
        fireflies(new),
        snow(new),
        noise_currents(new),
    ]
