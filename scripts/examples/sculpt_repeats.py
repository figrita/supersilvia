# SPDX-License-Identifier: AGPL-3.0-or-later
"""Solids laid many times over: a city, a ring, a corridor and a flower. One solid is modeled and a
repeat makes the rest, with a list saying how the copies differ. `cat_solids.py` lists them after
the scenes."""

from lib import HEAVY, MEDIUM


def varied(e, count, low, high, seed, saturation, lightness, start=0.0, end=1.0):
    """A list of random heights and a list of colors along the hue, `count` long each."""
    heights = e.add("randomlist", 0, 0, controls={"count": count, "min": low, "max": high, "seed": seed})
    hues = e.add("range", 0, 0, controls={"count": count, "from": start, "to": end}, options={"ends": "from"})
    colors = e.add("hsla", 0, 0, controls={"s": saturation, "l": lightness})
    e.cable(hues, "list", colors, "h")
    return heights, colors


def city(new):
    e = new("A city of bars", "One box laid 196 times, each copy with its own height and color from a list")
    e.note(
        40,
        40,
        "One Box and one Repeat make the whole city. The Repeat lays 14 by 14 copies, and its Per "
        "copy rows read a list: a Random List gives each copy its height, and a Range through an "
        "HSLA gives its color. Power keeps most of them low and lets a few stand tall. The Box "
        "stands on the floor, half its height up, so a copy grows upward only. Try the Random "
        "List's Seed, the Power's Exponent, or the Repeat's Spacing.",
        width=420,
    )
    master = e.master(0, 0, length=8.0)
    heights, colors = varied(e, 196.0, 0.1, 1.0, 4.0, 0.85, 0.6, 0.55, 0.95)
    few = e.add("power", 0, 0, controls={"exponent": 2.2})
    e.cable(heights, "list", few, "base")
    tall = e.add("multiply", 0, 0, controls={"b": 4.0})
    e.cable(few, "output", tall, "a")
    bar = e.add("box", 0, 0, controls={"y": 0.5, "width": 0.75, "height": 1.0, "depth": 0.75, "rounding": 0.04, "color": "#ffffff"})
    blocks = e.mod(
        "repeatgrid",
        0,
        0,
        bar,
        controls={"spacingX": 1.0, "spacingZ": 1.0, "countX": 14.0, "countZ": 14.0, "countY": 1.0},
        options={"extent": "counted"},
    )
    e.cable(tall, "output", blocks, "copyScaleY")
    e.cable(colors, "output", blocks, "copyColor")
    render = e.render(
        0,
        0,
        blocks,
        controls={
            "distance": 11.0,
            "tilt": 0.075,
            "fog": 0.05,
            "floorHeight": 0.0,
            "targetY": 0.8,
            "reflectivity": 0.15,
            "background": "#2a0f45",
            "light": 0.3,
        },
        options={"floor": "plain", "reflections": "one"},
    )
    e.cable(master, "wrapped", render, "orbit")
    e.cable(render, "output", e.output(0, 0, resolution=HEAVY), "input")
    return e


def ring(new):
    e = new("A ring of bars", "Repeat Around stands 64 bars in a circle, a random height and a hue for each")
    e.note(
        40,
        40,
        "Repeat Around stands 64 copies of one Box in a circle. A list as long as the ring drives "
        "a Per copy row: a Random List for the heights, and a Range through an HSLA for the hues, "
        "which go once round the wheel so the last meets the first. The floor's shine is Render "
        "3D's Reflectivity. Try the Repeat's Radius, or cable any other list of 64 into its Scale Y.",
        width=420,
    )
    master = e.master(0, 0, length=8.0)
    heights, colors = varied(e, 64.0, 0.05, 1.6, 2.0, 0.9, 0.6)
    bar = e.add("box", 0, 0, controls={"y": 0.5, "width": 0.14, "height": 1.0, "depth": 0.3, "rounding": 0.04, "color": "#ffffff"})
    around = e.mod("repeataround", 0, 0, bar, controls={"copies": 64.0, "radius": 2.2})
    e.cable(heights, "list", around, "copyScaleY")
    e.cable(colors, "output", around, "copyColor")
    render = e.render(
        0,
        0,
        around,
        controls={"distance": 5.6, "tilt": 0.08, "reflectivity": 0.2, "fog": 0.06, "background": "#0a0818", "light": 0.35, "targetY": 0.4, "floorHeight": 0.0},
        options={"floor": "plain", "reflections": "one"},
    )
    e.cable(master, "wrapped", render, "orbit")
    e.cable(render, "output", e.output(0, 0, resolution=MEDIUM), "input")
    return e


def corridor(new):
    e = new("Down a corridor", "One bay of a corridor repeated forever, moved past the camera and slightly twisted")
    e.note(
        40,
        40,
        "A corridor with no end from one bay of it: a frame and a column, which "
        "Mirror Space puts on both sides. The purple between them is only Render 3D's Background "
        "and Glow. The Repeat is set to Forever along Z, 2 apart. "
        "The camera stands still: the Repeat's Offset Z moves every copy by 2 each loop, exactly one bay, so "
        "it comes round without a jump. The Twist after it leans the far end. Try the Twist's "
        "Rate, or Render 3D's Fog.",
        width=420,
    )
    master = e.master(0, 0, length=2.0)
    bay = e.chain(
        0,
        0,
        [
            ("boxframe", dict(width=4.0, height=2.6, depth=0.3, edge=0.12, color="#5ff0ff")),
            ("cylinder", dict(x=2.1, radius=0.18, height=2.8, z=1.0, color="#ff3fa0")),
        ],
    )
    both = e.mod("solidmirror", 0, 0, bay)
    endless = e.mod("repeatgrid", 0, 0, both, controls={"spacingX": 0.0, "spacingY": 0.0, "spacingZ": 2.0}, options={"extent": "forever"})
    step = e.add("multiply", 0, 0, controls={"b": 2.0})
    e.cable(master, "wrapped", step, "a")
    e.cable(step, "output", endless, "copyZ")
    leaning = e.mod("twist", 0, 0, endless, controls={"rate": 0.012})
    render = e.render(
        0,
        0,
        leaning,
        controls={
            "fromX": 0.0,
            "fromY": -0.3,
            "fromZ": 0.0,
            "targetY": -0.2,
            "targetZ": -5.0,
            "fog": 0.09,
            "lens": 0.8,
            "background": "#2a0a6a",
            "glowAmount": 0.5,
            "glowReach": 0.12,
            "glowColor": "#ff4fd0",
            "light": 0.02,
        },
        options={"floor": "none", "camera": "lookat", "shadows": "none"},
    )
    e.cable(render, "output", e.output(0, 0, resolution=MEDIUM), "input")
    return e


def flower(new):
    e = new("A flower", "Two rings of petals, each one Ellipsoid and a Repeat Around")
    e.note(
        40,
        40,
        "Each ring of petals is one flat Ellipsoid, tipped by its Pitch and laid in a circle by a "
        "Repeat Around. The outer ring has 8 petals and the inner has 7, so they never line up "
        "all the way round. A Union with a little Smooth melts the rings together, and a Sphere "
        "fills the middle. Try a Repeat Around's Copies, or an Ellipsoid's Pitch to open and "
        "close the flower.",
        width=420,
    )
    master = e.master(0, 0, length=8.0)
    rings = []
    for color, pitch, scale, copies, radius, y in [
        ("#ff4f9a", 0.03, 1.1, 8.0, 1.05, 0.0),
        ("#ff86bf", -0.05, 0.85, 7.0, 0.7, 0.15),
    ]:
        petal = e.shape("ellipsoid", 0, 0, rx=0.38, ry=0.05, rz=0.8, color=color, turn={"pitch": pitch, "scale": scale})
        rings.append(e.mod("repeataround", 0, 0, petal, controls={"copies": copies, "radius": radius, "copyY": y}))
    whole = e.chain(
        0,
        0,
        [
            ("sphere", dict(radius=0.45, y=0.12, color="#ffcf3d", blend=0.08)),
        ],
        onto=e.union(0, 0, rings, smooth=0.03),
    )
    render = e.render(
        0,
        0,
        whole,
        controls={"distance": 3.3, "tilt": 0.14, "background": "#0d2a33", "lightHeight": 0.17, "fog": 0.0, "targetY": 0.2},
        options={"floor": "none"},
    )
    e.cable(master, "wrapped", render, "orbit")
    e.cable(render, "output", e.output(0, 0, resolution=HEAVY), "input")
    return e


def examples(new):
    return [city(new), ring(new), corridor(new), flower(new)]
