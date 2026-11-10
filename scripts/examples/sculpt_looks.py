# SPDX-License-Identifier: AGPL-3.0-or-later
"""Solids that are dressed, lit and set moving: a moving picture on a skin, a picture into a
shape's own numbers, the two Color nodes that read a second solid, Render 3D's Reflections,
Glow and camera, numbers swung by oscillators, and a render left trailing through its
Output's Frame. `cat_solids.py` lists them after the carving ones in `sculpt.py`."""

import math

from lib import HEAVY
from sculpt import SMALL, oscillate, show


def gear(e, master, p, q=1, reverse=False):
    """A Ratio Gear `p` : `q` of `master`, for a number that turns `p / q` times a loop."""
    g = e.add("ratiogear", 0, 0, controls={"p": float(p), "q": float(q)}, options={"direction": "reverse" if reverse else "forward"})
    e.cable(master, "cycles", g, "clock")
    return g


def planet(new):
    e = new("Wearing a moving picture", "Bands that ripple round a planet, and a moon in checks, both made in the same patch")
    e.note(
        40,
        40,
        "A Texture puts a picture on a solid's skin, and the picture can be any patch beside "
        "it. Stripes bent by a Wave, whose Phase is the Master Gear's Wrapped, ripple round "
        "the planet through a Texture on Sphere mapping; a Checkerboard wraps the moon the "
        "same way. The ring is a plain Torus. Try the Wave's Amplitude and Frequency, the "
        "Stripes' Frequency, or a Texture's Mapping set to Box.",
        width=420,
    )
    master = e.master(0, 0)
    bands = e.add("stripes", 0, 0, controls={"frequency": 7.0, "rotation": 0.25, "color1": "#f2d9a0", "color2": "#b5532a", "smoothing": 0.4})
    ripple = e.add("wave", 0, 0, controls={"amplitude": 0.08, "frequency": 4.0})
    e.cable(bands, "output", ripple, "input")
    e.cable(master, "wrapped", ripple, "phase")
    body = e.add("sphere", 0, 0, controls={"radius": 1.2})
    worn = e.mod("surfacetexture", 0, 0, body, controls={"scale": 1.0}, options={"projection": "sphere"})
    e.cable(ripple, "output", worn, "picture")
    checks = e.add("checkerboard", 0, 0, controls={"frequency": 3.0, "color1": "#f2efe6", "color2": "#3a5ae8"})
    moon = e.add("sphere", 0, 0, controls={"x": 2.3, "y": 0.7, "radius": 0.5})
    moon_worn = e.mod("surfacetexture", 0, 0, moon, controls={"scale": 1.0}, options={"projection": "sphere"})
    e.cable(checks, "output", moon_worn, "picture")
    ring = e.add("torus", 0, 0, controls={"ring": 2.0, "tube": 0.1, "color": "#d9c3a0"}, options={"transform": "on"})
    ring = e.mod("place", 0, 0, ring, controls={"pitch": 0.05, "roll": 0.04})
    scene = e.union(0, 0, [worn, moon_worn, ring])
    show(e, 0, 0, scene, master, (0.05, 0.0), controls={"distance": 4.8, "tilt": 0.09, "fog": 0.02}, options={"floor": "none"})
    return e


def lumpy(new):
    e = new("A field into a Radius", "A wave of numbers cast round a ball sets its Radius, so rings ripple up its sides")
    e.note(
        40,
        40,
        "Every number on a solid takes a field, a number for every point, and Cast is how a "
        "picture's field reaches it: on Sphere mapping it wraps the field round the ball, "
        "pole to pole. World Coordinates' Y runs up the picture, a Sine of it with the Master "
        "Gear's Wrapped as its Phase is a ripple climbing, and an Add of 1 makes it a Radius "
        "that swells and shrinks by 0.1 down the ball. Try the Sine's Frequency and "
        "Amplitude, or Cast's Projection set to Around.",
        width=420,
    )
    master = e.master(0, 0)
    world = e.add("worldcoordinates", 0, 0)
    ripple = e.add("sine", 0, 0, controls={"frequency": 2.0, "amplitude": 0.1})
    e.cable(world, "y", ripple, "input")
    e.cable(master, "wrapped", ripple, "phase")
    radius = e.add("add", 0, 0, controls={"b": 1.0})
    e.cable(ripple, "output", radius, "a")
    wrapped = e.add("cast", 0, 0, controls={"scale": 1.0}, options={"projection": "sphere"})
    e.cable(radius, "output", wrapped, "field")
    ball = e.add("sphere", 0, 0, controls={"color": "#e8925a"})
    e.cable(wrapped, "value", ball, "radius")
    paint = e.mod("heightgradient", 0, 0, ball, controls={"colorBottom": "#5a2a8a", "colorTop": "#ffd27a", "bottom": -1.2, "top": 1.2})
    show(e, 0, 0, paint, master, "turn", controls={"distance": 3.8, "tilt": 0.08, "fog": 0.02}, options={"floor": "none"})
    return e


def contours(new):
    e = new("Contours from a second solid", "A torus ringed in bands by how far it is from a ball that circles it")
    e.note(
        40,
        40,
        "Contours paints solid A in bands of two colors by how far each point is from solid "
        "B, like the lines on a map. B is not drawn by it, so the same Sphere also goes into "
        "a Union to be seen. Two Oscillators, a sine and a cosine from the Master Gear, "
        "carry the ball round the torus, and the bands slide over it. Try Contours' Width and "
        "Offset, or another shape for B.",
        width=420,
    )
    master = e.master(0, 0)
    ring = e.add("torus", 0, 0, controls={"ring": 1.3, "tube": 0.5}, options={"transform": "on"})
    ring = e.mod("place", 0, 0, ring, controls={"pitch": 0.1})
    ball = e.add("sphere", 0, 0, controls={"y": 0.9, "radius": 0.3, "color": "#f2efe6"})
    e.cable(oscillate(e, master, 1.8, 0.0), "output", ball, "x")
    e.cable(oscillate(e, master, 1.8, 0.0, waveform="cosine"), "output", ball, "z")
    banded = e.pair("distancebands", 0, 0, ring, ball, controls={"width": 0.16, "colorA": "#e8e2d6", "colorB": "#d6336c"})
    scene = e.union(0, 0, [banded, ball])
    show(e, 0, 0, scene, master, "turn", controls={"distance": 5.0, "tilt": 0.14, "fog": 0.02, "floorHeight": -1.0})
    return e


def proximity(new):
    e = new("Light where shapes come close", "Pillars that glow where a ball passes near them")
    e.note(
        40,
        40,
        "Proximity paints solid A with a Color wherever it comes within Reach of solid B, "
        "fading out over Falloff beyond. A is a ring of pillars chained one after another; B is "
        "the ball, which the node does not draw, so it goes into a Union as well. A sine and "
        "a cosine Oscillator swing it round the middle, and each pillar lights as it passes. Try Reach and Falloff, or the Color.",
        width=420,
    )
    master = e.master(0, 0)
    heights = [1.6, 2.4, 1.2, 2.8, 1.8, 2.2]
    steps = []
    for i, h in enumerate(heights):
        angle = i / len(heights)
        steps.append(
            (
                "box",
                dict(
                    x=2.0 * math.cos(angle * 2 * math.pi),
                    y=-1.0 + h / 2,
                    z=2.0 * math.sin(angle * 2 * math.pi),
                    width=0.7,
                    height=h,
                    depth=0.7,
                    rounding=0.05,
                    color="#46406a",
                ),
            )
        )
    steps.insert(0, ("cylinder", dict(y=-1.15, radius=3.0, height=0.3, color="#2a2640")))
    pillars = e.chain(0, 0, steps)
    ball = e.add("sphere", 0, 0, controls={"y": 0.2, "radius": 0.4, "color": "#fff3c4"})
    e.cable(oscillate(e, master, 1.2, 0.0), "output", ball, "x")
    e.cable(oscillate(e, master, 1.2, 0.0, waveform="cosine"), "output", ball, "z")
    lit = e.pair("proximity", 0, 0, pillars, ball, controls={"color": "#ffb030", "reach": 0.5, "falloff": 0.9})
    scene = e.union(0, 0, [lit, ball])
    show(e, 0, 0, scene, master, (0.04, 0.0), resolution=SMALL, controls={"distance": 5.6, "tilt": 0.14, "fog": 0.03, "background": "#0b0912", "targetY": 0.2}, options={"floor": "none"})
    return e


def reflections(new):
    e = new("A mirror garden", "Render 3D's One bounce: every surface reflects the ones beside it and the sky")
    e.note(
        40,
        40,
        "With Reflections set to One bounce under Quality, a ray that hits a surface "
        "sends a second ray along its reflection, so the balls and the torus mirror one another "
        "and the floor. Reflectivity is how much of that is mixed in, and a picture cabled "
        "into Sky is what a ray that hits nothing sees. Here the Sky is a gradient, and the "
        "camera turns once a loop. Try Reflectivity from 0 to 1, or the floor set to Plain.",
        width=420,
    )
    master = e.master(0, 0)
    sky = e.add("lineargradient", 0, 0, controls={"startColor": "#ffd9a8", "endColor": "#5a8fe8", "angle": 0.25})
    scene = e.chain(
        0,
        0,
        [
            ("sphere", dict(x=0.0, y=-0.1, radius=0.9, color="#d8d4e8")),
            ("sphere", dict(x=-1.9, y=-0.5, z=0.8, radius=0.5, color="#e8925a")),
            ("sphere", dict(x=1.8, y=-0.55, z=0.6, radius=0.45, color="#3fb8b0")),
            ("torus", dict(x=0.0, y=-0.7, z=-0.2, ring=1.6, tube=0.12, color="#d67a9e")),
            ("capsule", dict(x=0.3, y=-0.6, z=1.9, length=0.7, radius=0.3, color="#f2b632", turn={"roll": 0.25})),
        ],
    )
    render = show(e, 
        0,
        0,
        scene,
        master,
        "turn",
        resolution=SMALL,
        controls={"distance": 4.6, "tilt": 0.07, "fog": 0.06, "reflectivity": 0.75, "skyTilt": 0.0, "targetY": -0.3},
        options={"reflections": "one"},
    )
    e.cable(sky, "output", render, "sky")
    return e


def neon(new):
    e = new("Neon cage", "Three Box Frames and a ring turning against each other, lit by Render 3D's Glow")
    e.note(
        40,
        40,
        "With Glow above zero, every ray that passes close to a surface without hitting it "
        "picks up the glow color, so thin bright shapes on a dark ground burn. Three Box Frames "
        "of different sizes turn by Ratio Gears of 1, 2 and 1 against the loop, the last in "
        "Reverse, and a Torus rides inside them. Try Glow Amount and Glow Reach, or the Glow "
        "Color, in Render 3D's Light section.",
        width=420,
    )
    master = e.master(0, 0)
    colors = ["#35e6ff", "#ff3fd8", "#ffe13a"]
    sizes = [3.2, 2.2, 1.3]
    turns = [gear(e, master, 1), gear(e, master, 2), gear(e, master, 1, reverse=True)]
    scene = None
    frames = []
    for color, size, g in zip(colors, sizes, turns):
        scene = e.shape("boxframe", 0, 0, onto=scene, width=size, height=size, depth=size, edge=0.045, color=color, turn={"pitch": 0.08})
        frames.append((scene, g))
    for node, g in frames:
        e.cable(g, "wrapped", node, "tYaw")
    scene = e.shape("torus", 0, 0, onto=scene, ring=0.5, tube=0.05, color="#ffffff", turn={"pitch": 0.25})
    e.cable(turns[0], "wrapped", scene, "tYaw")
    show(e, 
        0,
        0,
        scene,
        controls={"distance": 5.6, "tilt": 0.09, "orbit": 0.08, "fog": 0.0, "background": "#05040a", "glowAmount": 0.9, "glowReach": 0.18, "glowColor": "#8a7bff"},
        options={"floor": "none"},
    )
    return e


def flight(new):
    e = new("Flying the camera", "A gear sets Orbit, Tilt and Distance, swooping round and into a Menger Sponge")
    e.note(
        40,
        40,
        "Render 3D's Orbit, Tilt and Distance are ports, so a gear flies the camera. The Master "
        "Gear's Wrapped turns Orbit once a loop; a Ratio Gear of 2 : 1 drives an Oscillator "
        "that bobs Tilt twice, and a second Oscillator swings Distance in and out so the "
        "camera dives close to the sponge and backs away. The Facing paints its upward faces "
        "pale and its sides warm. Try the Oscillators' Amplitude, or Render 3D's Lens.",
        width=420,
    )
    master = e.master(0, 0)
    sponge = e.add("menger", 0, 0, controls={"size": 2.0})
    painted = e.mod("facing", 0, 0, sponge, controls={"colorUp": "#f2efe6", "colorSide": "#e8925a", "colorDown": "#3a2a5a"})
    r = e.render(0, 0, painted, controls={"fog": 0.04, "background": "#120f1c"}, options={"floor": "none"})
    e.cable(master, "wrapped", r, "orbit")
    twice = gear(e, master, 2)
    bob = e.add("oscillator", 0, 0, controls={"amplitude": 0.1, "offset": 0.1})
    e.cable(twice, "cycles", bob, "clock")
    e.cable(bob, "output", r, "tilt")
    e.cable(oscillate(e, master, 1.2, 3.6), "output", r, "distance")
    e.cable(r, "output", e.output(0, 0, resolution=HEAVY), "input")
    return e


def breathing(new):
    e = new("Numbers swung by oscillators", "A ball, a ring and a box breathing at one, two and three times a loop")
    e.note(
        40,
        40,
        "Every number on a solid takes a cable from an oscillator, and a Ratio Gear sets how "
        "many times it swings in a loop of the Master Gear: the ball's Radius once, the ring's "
        "Tube twice and the box's Height three times, so the whole shape comes round together. "
        "Pulling the three Oscillators' Amplitudes up turns breathing into writhing. Try "
        "them, or an Offset on one to put it out of step.",
        width=420,
    )
    master = e.master(0, 0)

    def beat(p, amplitude, offset, phase=0.0):
        g = gear(e, master, p)
        o = e.add("oscillator", 0, 0, controls={"amplitude": amplitude, "offset": offset, "phaseOffset": phase})
        e.cable(g, "cycles", o, "clock")
        return o

    ball = e.add("sphere", 0, 0, controls={"y": 0.15, "radius": 0.8, "color": "#e8925a"})
    e.cable(beat(1, 0.25, 0.9), "output", ball, "radius")
    ring = e.shape("torus", 0, 0, onto=ball, y=0.15, ring=1.7, tube=0.2, color="#3fb8b0", turn={"pitch": 0.08})
    e.cable(beat(2, 0.12, 0.2), "output", ring, "tube")
    box = e.shape("box", 0, 0, onto=ring, y=-1.2, width=2.6, depth=2.6, height=0.5, rounding=0.1, color="#d67a9e")
    e.cable(beat(3, 0.2, 0.5), "output", box, "height")
    show(e, 0, 0, box, master, "turn", controls={"distance": 6.2, "tilt": 0.1, "fog": 0.02, "floorHeight": -1.8})
    return e


def trails(new):
    e = new("A solid that leaves trails", "Render 3D drawn once into an Output, whose Frame comes back zoomed and faded under it")
    e.note(
        40,
        40,
        "The Output's Frame is last frame's picture, so cabling it back through a Zoom and a "
        "Color Shift and under the new render with a Layer Blend on Add leaves an echo of every "
        "frame, fading and drifting in hue. Because it is a picture, the solid is marched once "
        "however many echoes show. The pair of capsules turns by the Master Gear. Try the Zoom "
        "above or below 1, or the Color Shift's Value, which sets how long the trail lasts.",
        width=420,
    )
    master = e.master(0, 0)
    pair = e.chain(
        0,
        0,
        [
            ("capsule", dict(x=-0.9, y=0.0, length=1.2, radius=0.2, color="#ff5e9c", turn={"roll": 0.1})),
            ("capsule", dict(x=0.9, y=0.0, length=1.2, radius=0.2, color="#3fe6d0", turn={"roll": -0.1})),
        ],
    )
    spin = e.place(0, 0, pair, pitch=0.1)
    e.cable(master, "wrapped", spin, "yaw")
    r = e.render(0, 0, spin, controls={"distance": 5.0, "tilt": 0.03, "fog": 0.0, "background": "#00000000"}, options={"floor": "none"})
    out = e.output(0, 0, resolution=HEAVY)
    grow = e.add("zoom", 0, 0, controls={"zoom": 1.03})
    e.cable(out, "frame", grow, "input")
    fade = e.add("colorshift", 0, 0, controls={"hue": 0.02, "value": 0.93})
    e.cable(grow, "output", fade, "input")
    layer = e.add("layerblend", 0, 0, options={"blend_mode": "add"})
    e.cable(fade, "output", layer, "background")
    e.cable(r, "output", layer, "foreground")
    e.cable(layer, "output", out, "input")
    return e


def examples(new):
    return [
        planet(new),
        lumpy(new),
        contours(new),
        proximity(new),
        reflections(new),
        neon(new),
        flight(new),
        breathing(new),
        trails(new),
    ]
