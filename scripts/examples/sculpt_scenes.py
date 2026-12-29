# SPDX-License-Identifier: AGPL-3.0-or-later
"""Whole pictures made of solids, for what they look like: a neon landscape under a striped sun, a
cartoon creature, a word in chrome and lamps in the dark. `cat_solids.py` lists them after the pieces."""

from lib import HEAVY, LARGE, MEDIUM, RES
from sculpt import oscillate


def neon_landscape(new):
    e = new("Neon landscape", "Hills of noise under a glowing grid, and a striped sun in the Sky")
    e.note(
        40,
        40,
        "Two pictures make the land: a Perlin's brightness is the Heightfield's height, and a "
        "Grid is its color, so the lines climb the hills. The sun is a third: Stripes over a "
        "Linear Gradient, mixed by a Circle's Mask, goes into Render 3D's Sky. Flat shading keeps "
        "the colors as they are, and Bloom makes the lines glow. The noise comes round once a "
        "loop, drawn once by an Output of its own whose Frame the Heightfield reads. Try the Heightfield's Height, the Perlin's Scale, or the Grid's colors.",
        width=420,
    )
    master = e.master(0, 0, length=4.0)
    land = e.add("perlin", 0, 0, controls={"scale": 4.0, "contrast": 1.6, "background": "#000000"}, options={"repeat": "1"})
    e.cable(master, "cycles", land, "clock")
    lines = e.add("grid", 0, 0, controls={"cellsX": 16.0, "cellsY": 16.0, "thickness": 0.1, "foreground": "#ff3fd0", "background": "#12052b"})
    hills = e.add("heightfield", 0, 0, controls={"height": 1.6, "scale": 10.0, "steepness": 4.0})
    relief = e.output(0, 0)
    e.cable(land, "color", relief, "input")
    e.cable(relief, "frame", hills, "picture")
    e.cable(lines, "color", hills, "color")
    dusk = e.add("lineargradient", 0, 0, controls={"startColor": "#ff7a3d", "endColor": "#1a0540", "frequency": 2.0, "offset": 0.25})
    bars = e.add("stripes", 0, 0, controls={"frequency": 14.0, "rotation": 0.25, "color1": "#ffd23f", "color2": "#c2206a"})
    disc = e.add("circle", 0, 0, controls={"radius": 0.22})
    sun = e.add("mix", 0, 0)
    e.cable(dusk, "output", sun, "a")
    e.cable(bars, "output", sun, "b")
    e.cable(disc, "mask", sun, "amount")
    risen = e.add("translate", 0, 0, controls={"y": 0.2})
    e.cable(sun, "output", risen, "input")
    render = e.render(0, 0, hills, controls={"distance": 7.0, "tilt": 0.02, "fog": 0.03, "orbit": 0.0}, options={"floor": "none", "shading": "flat"})
    e.cable(risen, "output", render, "sky")
    glow = e.add("bloom", 0, 0, controls={"threshold": 0.5, "intensity": 0.8, "radius": 0.02})
    e.cable(render, "output", glow, "input")
    e.cable(glow, "color", e.output(0, 0, resolution=MEDIUM), "input")
    return e


def mascot(new):
    e = new("A mascot", "A cartoon creature melted together from eight shapes, hopping on the spot")
    e.note(
        40,
        40,
        "Blend is what makes a character of a pile of shapes: the ears, arms and feet each melt "
        "into the Superellipsoid before them, and Mirror Space gives the other side. The mouth is "
        "an Ellipsoid set to Subtract, and its color is the inside. Toon shading draws the bands "
        "and the outline. One Oscillator hops it by a Place's Y and another swings the camera. "
        "Try the Blend of an ear, or the Superellipsoid's Exponent from 2 up to 8.",
        width=420,
    )
    master = e.master(0, 0, length=2.0)
    fur = "#ffc53d"
    side = e.chain(
        0,
        0,
        [
            ("superellipsoid", dict(rx=1.0, ry=0.95, rz=0.85, exponent=3.0, color=fur)),
            ("capsule", dict(x=0.7, y=0.95, radius=0.2, length=0.4, blend=0.25, color=fur)),
            ("sphere", dict(x=0.36, y=0.2, z=0.72, radius=0.26, color="#ffffff")),
            ("sphere", dict(x=0.34, y=0.2, z=0.92, radius=0.13, color="#15121c")),
            ("sphere", dict(x=0.62, y=-0.12, z=0.68, radius=0.14, blend=0.05, color="#ff7a8a")),
            ("capsule", dict(x=1.15, y=-0.2, radius=0.14, length=0.45, blend=0.2, color=fur, turn={"roll": 0.1})),
            ("capsule", dict(x=0.42, y=-1.05, radius=0.19, length=0.3, blend=0.1, color="#ff8a2d")),
        ],
    )
    both = e.mod("solidmirror", 0, 0, side, options={"axes": "x"})
    whole = e.shape("ellipsoid", 0, 0, onto=both, mode="subtract", y=-0.3, z=0.9, rx=0.24, ry=0.13, rz=0.3, color="#5a1020")
    hop = e.place(0, 0, whole)
    e.cable(oscillate(e, master, 0.12, 0.0), "output", hop, "y")
    render = e.render(0, 0, hop, controls={"distance": 4.0, "tilt": 0.03, "background": "#5ad1c4", "outline": 0.02}, options={"shading": "toon", "floor": "none"})
    e.cable(oscillate(e, master, 0.07, 0.0, waveform="cosine"), "output", render, "orbit")
    e.cable(render, "output", e.output(0, 0, resolution=HEAVY), "input")
    return e


def chrome_word(new):
    e = new("A chrome word", "Text extruded into letters that reflect a sky made of two gradients")
    e.note(
        40,
        40,
        "Chrome is all in what it reflects. The Sky is dark in front of the camera and pale behind "
        "it, times bands from top to bottom, so the letters' faces are bright, their sides are "
        "dark, and the shine slides as the camera swings. The Text goes through a Blur and an "
        "Output of its own, whose Frame the Extrude reads: a soft edge is what an Extrude needs "
        "to be smooth. Try your own word, the Extrude's Depth and Bevel, or Render 3D's "
        "Reflectivity.",
        width=420,
    )
    master = e.master(0, 0, length=6.0)
    word = e.add("text", 0, 0, options={"size": "300", "font": "Impact", "weight": "heavy"}, values={"words": {"Text": "FRIDAY"}})
    soft = e.add("blur", 0, 0, controls={"blurX": 6.0, "blurY": 6.0}, options={"size": "7x7"})
    e.cable(word, "output", soft, "input")
    page = e.output(0, 0, resolution=RES)
    e.cable(soft, "output", page, "input")
    letters = e.add("extrude", 0, 0, controls={"depth": 0.35, "threshold": 0.4, "steepness": 12.0, "bevel": 0.06, "color": "#f4f6ff", "scale": 1.5})
    e.cable(page, "frame", letters, "profile")
    behind = e.add(
        "lineargradient", 0, 0, controls={"startColor": "#1a0f3c", "endColor": "#fff2fa", "frequency": 0.56, "angle": 0.0}, options={"loop_mode": "mirror"}
    )
    bands = e.add("lineargradient", 0, 0, controls={"startColor": "#ffffff", "endColor": "#7a3fd0", "frequency": 2.4, "offset": 0.1}, options={"loop_mode": "mirror"})
    sky = e.add("layerblend", 0, 0, options={"blend_mode": "multiply"})
    e.cable(behind, "output", sky, "background")
    e.cable(bands, "output", sky, "foreground")
    render = e.render(
        0,
        0,
        letters,
        controls={"reflectivity": 0.75, "distance": 3.1, "tilt": 0.03, "fog": 0.0},
        options={"reflections": "one", "floor": "none", "steps": "256"},
    )
    e.cable(sky, "output", render, "sky")
    e.cable(oscillate(e, master, 0.07, 0.0), "output", render, "orbit")
    e.cable(render, "output", e.output(0, 0, resolution=LARGE), "input")
    return e


def lamps(new):
    e = new("Lamps in the dark", "Floating lamps that glow by turns, and a crystal between two colored lights")
    e.note(
        40,
        40,
        "Two things shine here. Each color of lamp goes through a Paint whose Emit makes it "
        "give off light of its own, and an Oscillator pulses it, so the colors take turns. Mirror "
        "Space makes eight lamps of three. The crystal has no "
        "Emit. It is lit by Render 3D's two lights, a warm one and, from the Second Light panel "
        "of its Light section, a blue one that goes round with the camera. A lamp lights nothing "
        "near it: the shine on the floor is a reflection, and the haze is the Bloom. Try a "
        "Paint's Color, the Oscillators' Amplitude, or the second light's Follows.",
        width=420,
    )
    master = e.master(0, 0, length=8.0)
    # The first makes four of itself in the mirrors, and the other two stand on a mirror each and make
    # two: a ring of eight.
    parts = []
    for color, phase, at in (("#ff9a3d", 0.0, [(1.41, 1.41)]), ("#ff3f8f", 0.5, [(2.0, 0.0), (0.0, 2.0)])):
        lamp = e.chain(0, 0, [("sphere", dict(x=x, y=0.45, z=z, radius=0.27, color=color)) for x, z in at])
        lit = e.mod("paint", 0, 0, lamp, controls={"color": color})
        pulse = e.add("oscillator", 0, 0, controls={"speed": 2.0, "phaseOffset": phase, "amplitude": 0.95, "offset": 1.1})
        e.cable(master, "cycles", pulse, "clock")
        e.cable(pulse, "output", lit, "emit")
        parts.append(lit)
    parts.append(e.shape("octahedron", 0, 0, y=0.35, size=1.3, color="#e4e0f0"))
    render = e.render(
        0,
        0,
        e.mod("solidmirror", 0, 0, e.union(0, 0, parts), options={"axes": "xz"}),
        controls={
            "distance": 5.2,
            "tilt": 0.035,
            "lens": 1.85,
            "targetY": -0.1,
            "floorHeight": -1.0,
            "background": "#07060d",
            "fog": 0.05,
            "reflectivity": 0.35,
            "lightColor": "#ff9a50",
            "lightPower": 1.3,
            "lightHeight": 0.08,
            "light2Color": "#3f6bff",
            "light2Power": 3.0,
        },
        options={"floor": "plain", "reflections": "one", "secondLight": "on"},
    )
    e.cable(master, "wrapped", render, "orbit")
    haze = e.add("bloom", 0, 0, controls={"threshold": 0.6, "intensity": 1.0, "radius": 0.04})
    e.cable(render, "output", haze, "input")
    e.cable(haze, "color", e.output(0, 0, resolution=HEAVY), "input")
    return e


def examples(new):
    return [neon_landscape(new), mascot(new), chrome_word(new), lamps(new)]
