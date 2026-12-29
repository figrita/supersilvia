# SPDX-License-Identifier: AGPL-3.0-or-later
"""Solids bent and twisted: a Möbius band and a strand of DNA. `cat_solids.py` lists them after the
repeats."""

from math import tau

from lib import HEAVY, MEDIUM
from sculpt import oscillate


def mobius(new):
    e = new("A Möbius band", "A striped bar twisted half a turn, then bent until its ends meet")
    e.note(
        40,
        40,
        "A strip with one side and one edge. A long flat Box is twisted about its length by 0.05 "
        "of a turn a unit, and Bend curls it into a ring: a Curvature of 2π / 10, about 0.628, "
        "makes the ring 10 round, so the bar has turned half over where it meets itself. The bar "
        "is a little longer than that, to hide its ends. The Twist's cube is set to turn about "
        "X, the way the bar lies. The Stripes 3D runs along the bar, and a "
        "Master Gear slides it by one pair of stripes a loop. Try a Rate of 0.1 for a whole turn, "
        "or a lower Curvature to open the ring.",
        width=420,
    )
    master = e.master(0, 0, length=4.0)
    # The turn is 10 round, and the bar a little longer: what is past a whole turn is not drawn, and
    # its rounded ends would leave a crease where they met.
    round_it = 10.0
    curvature = tau / round_it
    bar = e.add("box", 0, 0, controls={"width": round_it + 0.4, "height": 0.16, "depth": 1.6, "rounding": 0.04, "color": "#ffffff"})
    striped = e.mod("stripes3d", 0, 0, bar, controls={"width": 0.5, "colorA": "#fff6e6", "colorB": "#ff6a3d"}, options={"axis": "x"})
    e.cable(master, "wrapped", striped, "offset")
    half = e.mod("twist", 0, 0, striped, controls={"rate": 0.5 / round_it}, axes={"input": "z,y"})
    shut = e.mod("bend", 0, 0, half, controls={"curvature": curvature})
    render = e.render(
        0,
        0,
        shut,
        controls={"distance": 5.6, "tilt": 0.05, "targetY": 1.0 / curvature, "background": "#1d6f78", "fog": 0.0, "lightHeight": 0.14},
        options={"floor": "none"},
    )
    e.cable(oscillate(e, master, 0.06, 0.09), "output", render, "orbit")
    e.cable(render, "output", e.output(0, 0, resolution=MEDIUM), "input")
    return e


def dna(new):
    e = new("A strand of DNA", "Two posts and a ladder of rungs, wound round each other by one Twist")
    e.note(
        40,
        40,
        "Everything before the Twist is straight: two Capsules side by side, and one rung laid 21 "
        "times up between them by a Repeat, its Per copy Color a list, a Range through an HSLA. "
        "The Twist winds the whole ladder by 0.2 of a turn a unit. The camera goes once round it "
        "a loop. Try the Twist's Rate, a negative one winds the other way, or the Repeat's Count "
        "Y.",
        width=420,
    )
    master = e.master(0, 0, length=8.0)
    posts = e.chain(
        0,
        0,
        [
            ("capsule", dict(x=1.0, radius=0.17, length=11.0, color="#ff4f8b")),
            ("capsule", dict(x=-1.0, radius=0.17, length=11.0, color="#3fb8ff")),
        ],
    )
    count = 21.0
    hues = e.add("range", 0, 0, controls={"count": count, "from": 0.08, "to": 0.45})
    colors = e.add("hsla", 0, 0, controls={"s": 0.85, "l": 0.65})
    e.cable(hues, "list", colors, "h")
    rung = e.shape("capsule", 0, 0, radius=0.08, length=1.8, color="#ffffff", turn={"roll": 0.25})
    rungs = e.mod(
        "repeatgrid",
        0,
        0,
        rung,
        controls={"spacingX": 0.0, "spacingY": 0.5, "spacingZ": 0.0, "countX": 1.0, "countY": count, "countZ": 1.0},
        options={"extent": "counted"},
    )
    e.cable(colors, "output", rungs, "copyColor")
    wound = e.mod("twist", 0, 0, e.union(0, 0, [posts, rungs]), controls={"rate": 0.2})
    render = e.render(
        0,
        0,
        wound,
        controls={"distance": 6.0, "tilt": 0.04, "background": "#141a3c", "fog": 0.0, "lightHeight": 0.14},
        options={"floor": "none"},
    )
    e.cable(master, "wrapped", render, "orbit")
    e.cable(render, "output", e.output(0, 0, resolution=HEAVY), "input")
    return e


def examples(new):
    return [mobius(new), dna(new)]
