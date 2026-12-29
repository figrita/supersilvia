# SPDX-License-Identifier: AGPL-3.0-or-later
"""Whole pictures made of solids, for what they look like: a neon landscape under a striped sun, a
cartoon creature, a word in chrome, lamps in the dark and that word over a video. `cat_solids.py` lists them after the pieces."""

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


def chrome(e, master, says, distance=3.1):
    """`says` in chrome letters, a camera swinging before them: the Render 3D."""
    word = e.add("text", 0, 0, options={"size": "300", "font": "Impact", "weight": "heavy"}, values={"words": {"Text": says}})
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
        controls={"reflectivity": 0.75, "distance": distance, "tilt": 0.03, "fog": 0.0},
        options={"reflections": "one", "floor": "none", "steps": "256"},
    )
    e.cable(sky, "output", render, "sky")
    e.cable(oscillate(e, master, 0.07, 0.0), "output", render, "orbit")
    return render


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
    render = chrome(e, master, "FRIDAY")
    e.cable(render, "output", e.output(0, 0, resolution=LARGE), "input")
    return e


def lamps(new):
    e = new("Lamps in the dark", "A lamp in a ring of crystals and columns, its light and their shadows pulsing together")
    e.note(
        40,
        40,
        "One Oscillator goes into two places. In the Paint's Emit it makes the ball shine, and in "
        "Render 3D's Second Light it makes light fall on what is near the ball. That light stands "
        "in the ball's middle: in the Second Light panel of the Light section, Shines is on Point, "
        "and X, Y and Z say where. Mirror Space makes a crystal and two columns into a ring. Try "
        "the light's Color with the Paint's, its Y, or its Shadows. Move the light and the Sphere "
        "together, or the lamp goes one way and its light another.",
        width=420,
    )
    master = e.master(0, 0, length=8.0)
    amber, at = "#ff9a3d", (0.0, -0.15, 0.0)
    ball = e.shape("sphere", 0, 0, x=at[0], y=at[1], z=at[2], radius=0.3, color=amber)
    lit = e.mod("paint", 0, 0, ball, controls={"color": amber})
    pulse = e.add("oscillator", 0, 0, controls={"speed": 2.0, "amplitude": 1.7, "offset": 2.3})
    e.cable(master, "cycles", pulse, "clock")
    e.cable(pulse, "output", lit, "emit")
    # The lamp stands where the mirrors meet and stays one. The crystal makes four of itself, and a column
    # stands on one mirror and makes two.
    pale = "#f4f0ff"
    ring = [
        ("octahedron", dict(x=0.95, y=-0.3, z=0.95, size=0.65, color=pale)),
        ("cylinder", dict(x=1.55, y=-0.2, z=0.0, radius=0.17, height=1.6, color=pale)),
        ("cylinder", dict(x=0.0, y=-0.2, z=1.55, radius=0.17, height=1.6, color=pale)),
    ]
    round_it = e.mod("solidmirror", 0, 0, e.chain(0, 0, ring, onto=lit), options={"axes": "xz"})
    render = e.render(
        0,
        0,
        round_it,
        controls={
            "distance": 4.6,
            "tilt": 0.11,
            "lens": 1.7,
            "targetY": -0.3,
            "floorHeight": -1.0,
            "background": "#07060d",
            "fog": 0.05,
            "reflectivity": 0.15,
            "lightColor": "#3f5bff",
            "lightPower": 0.35,
            "light2Color": amber,
            "light2X": at[0],
            "light2Y": at[1],
            "light2Z": at[2],
        },
        options={
            "floor": "plain",
            "reflections": "one",
            "secondLight": "on",
            "light2Kind": "point",
            # The blue light's are hardly seen, and a seventh of the cost.
            "shadows": "none",
            "light2Shadows": "soft",
        },
    )
    e.cable(pulse, "output", render, "light2Power")
    e.cable(master, "wrapped", render, "orbit")
    haze = e.add("bloom", 0, 0, controls={"threshold": 0.6, "intensity": 1.0, "radius": 0.04})
    e.cable(render, "output", haze, "input")
    e.cable(haze, "color", e.output(0, 0, resolution=HEAVY), "input")
    return e


def word_over_video(new):
    e = new("A chrome word over a video", "A solid laid over a moving picture by its Mask, and the Sky it reflects left out")
    e.note(
        40,
        40,
        "The letters need a Sky to reflect, and with a Sky the whole of Render 3D's picture is "
        "opaque. Its Mask is 1 on the letters and 0 round them, so in the Mix, which goes from A to B "
        "by Amount, the letters are B and everything else is the picture in A. Cable a Video in "
        "place of the Tunnel, or a Camera. Render 3D draws once for both of its outputs. Try the "
        "Floor in its Look section: it is in the Mask too.",
        width=420,
    )
    master = e.master(0, 0, length=6.0)
    board = e.add("checkerboard", 0, 0, controls={"frequency": 6, "color1": "#ff9f1c", "color2": "#2d0a4e"})
    tube = e.add("tunnel3d", 0, 0, controls={"twist": 0.8, "radius": 1.0, "zoom": 1.5}, options={"shading": "heavy", "path": "sine"})
    e.cable(board, "output", tube, "input")
    e.cable(master, "cycles", tube, "clock")
    render = chrome(e, master, "LIVE", distance=2.2)
    keyed = e.add("mix", 0, 0)
    e.cable(tube, "output", keyed, "a")
    e.cable(render, "output", keyed, "b")
    e.cable(render, "mask", keyed, "amount")
    e.cable(keyed, "output", e.output(0, 0, resolution=LARGE), "input")
    return e


def examples(new):
    return [neon_landscape(new), mascot(new), chrome_word(new), lamps(new), word_over_video(new)]
