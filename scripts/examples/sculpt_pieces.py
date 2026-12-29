# SPDX-License-Identifier: AGPL-3.0-or-later
"""Showpiece sculptures of nine shapes and more, built from the same cheap nodes as the small
examples: a temple that is half mirrored and half stairs and columns, a robot made of one side
and its reflection, a lattice ball carved by a Gyroid, and a Mandelbulb whose Power breathes.
A chain asks every shape for its distance at every step of the march, so these are drawn at
`PIECE`, smaller than the rest. `cat_solids.py` lists them last."""

from sculpt import SMALL, oscillate, show

PIECE = SMALL


def temple(new):
    e = new("A temple", "Stairs Union and Mirror Space: steps, eight columns, a roof and an altar")
    e.note(
        40,
        40,
        "A showpiece of nine shapes. A wide base and a narrower platform meet in a Stairs "
        "Union, a flight of steps. Two columns stand in one corner and Mirror Space across X and "
        "Z makes eight; the beam, the Pyramid roof, the finial, the Hex Prism altar and its ball "
        "are chained on after the mirror, so each is there once. The camera turns once a "
        "loop. Try Stairs Union's Steps and Radius, or the column Cylinders' Radius.",
        width=420,
    )
    master = e.master(0, 0, length=6.0)
    base = e.add("box", 0, 0, controls={"y": -1.1, "width": 5.6, "height": 0.3, "depth": 4.0, "rounding": 0.03, "color": "#cdc3ad"})
    deck = e.add("box", 0, 0, controls={"y": -0.8, "width": 4.4, "height": 0.3, "depth": 3.0, "rounding": 0.03, "color": "#e3dac4"})
    steps = e.pair("stairsunion", 0, 0, base, deck, controls={"radius": 0.7, "steps": 4.0})
    cols = e.chain(
        0,
        0,
        [
            ("cylinder", dict(x=0.8, y=0.45, z=1.1, radius=0.3, height=2.1, color="#f3ecd9")),
            ("cylinder", dict(x=1.95, y=0.45, z=1.1, radius=0.3, height=2.1, color="#f3ecd9")),
        ],
    )
    both = e.mod("solidmirror", 0, 0, cols, options={"axes": "xz"})
    hall = e.chain(
        0,
        0,
        [
            ("box", dict(y=1.65, width=5.0, height=0.3, depth=2.9, rounding=0.04, color="#d9cfb8")),
            ("pyramid", dict(y=2.2, base=4.4, height=0.8, color="#c9694a")),
            ("sphere", dict(y=2.7, radius=0.2, color="#f2b632")),
            ("hexprism", dict(y=-0.45, radius=0.5, height=0.5, color="#b9b0a0")),
            ("sphere", dict(y=0.0, radius=0.28, color="#f2b632")),
        ],
        onto=both,
    )
    scene = e.union(0, 0, [steps, hall])
    show(
        e,
        0,
        0,
        scene,
        master,
        "turn",
        resolution=PIECE,
        controls={"distance": 8.8, "tilt": 0.09, "fog": 0.0, "targetY": 0.5, "background": "#2d3158"},
        options={"floor": "none"},
    )
    return e


def robot(new):
    e = new("A robot from one side", "Mirror Space across X: half a robot, drawn twice, with a head that looks about")
    e.note(
        40,
        40,
        "A showpiece of ten shapes, five of them drawn once and mirrored. An arm, a leg and a "
        "foot sit on the right, and Mirror Space across X gives the left; an eye is mirrored the "
        "same way into the head. What is there once, such as the body, the head and the lamp on it, "
        "is chained on after its mirror, and a Box set to Subtract cuts the mouth. A Place holds "
        "the whole head, and an Oscillator turns its Yaw to look about. Try the arm's X, which "
        "moves both, or the eye's Radius.",
        width=420,
    )
    master = e.master(0, 0)
    side = e.chain(
        0,
        0,
        [
            ("capsule", dict(x=0.98, y=-0.1, length=0.7, radius=0.2, color="#ff8a4a", turn={"roll": 0.03})),
            ("cylinder", dict(x=0.38, y=-1.25, radius=0.24, height=0.8, color="#ff8a4a")),
            ("box", dict(x=0.42, y=-1.7, z=0.15, width=0.6, height=0.3, depth=0.95, rounding=0.12, color="#2b2f5c")),
        ],
    )
    half = e.mod("solidmirror", 0, 0, side, options={"axes": "x"})
    body = e.chain(
        0,
        0,
        [
            ("cylinder", dict(y=-1.95, radius=1.7, height=0.2, color="#2f8f86")),
            ("box", dict(y=-0.1, width=1.4, height=1.4, depth=1.0, rounding=0.3, color="#4f8cf5")),
        ],
        onto=half,
    )
    eye = e.chain(
        0,
        0,
        [
            ("sphere", dict(x=0.3, y=0.07, z=0.55, radius=0.2, color="#ffffff")),
            ("sphere", dict(x=0.3, y=0.07, z=0.7, radius=0.1, color="#101018")),
        ],
    )
    eyes = e.mod("solidmirror", 0, 0, eye, options={"axes": "x"})
    head = e.chain(
        0,
        0,
        [
            ("box", dict(width=1.5, height=1.0, depth=1.1, rounding=0.3, color="#efeaff")),
            ("sphere", dict(y=0.62, radius=0.2, color="#ff4a5a")),
            ("box", dict(y=-0.27, z=0.55, width=0.5, height=0.1, depth=0.2, rounding=0.02, mode="subtract", color="#101018")),
        ],
        onto=eyes,
    )
    looking = e.place(0, 0, head, y=1.15)
    e.cable(oscillate(e, master, 0.07, 0.0), "output", looking, "yaw")
    show(
        e,
        0,
        0,
        e.union(0, 0, [body, looking]),
        master,
        (0.05, 0.02),
        resolution=PIECE,
        controls={"distance": 5.4, "tilt": 0.045, "fog": 0.0, "targetY": 0.1, "background": "#8fdccf"},
        options={"floor": "none"},
    )
    return e


def lattice(new):
    e = new("A lattice ball", "A sphere cut to a Gyroid lattice by Intersect, in two rings, with a core")
    e.note(
        40,
        40,
        "A Gyroid is a surface that fills space with a wavy lattice, and a Sphere set to be "
        "kept only where the Gyroid is, by Intersect, is a ball of lattice you can see "
        "through. The Gyroid slides up through the ball by a whole period each loop, so the "
        "lattice flows. Two Torus rings and a core sit around and inside it. Try the "
        "Gyroid's Scale and Thickness, or Render 3D's Shading on Toon.",
        width=420,
    )
    master = e.master(0, 0)
    ball = e.add("sphere", 0, 0, controls={"radius": 1.5, "color": "#e8925a"})
    lattice = e.shape("gyroid", 0, 0, onto=ball, mode="intersect", scale=2.4, thickness=0.2, color="#f2b632")
    # The lattice repeats every 2 pi over its Scale, so a whole period of Y a loop closes it.
    slide = e.add("multiply", 0, 0, controls={"b": 2.61799388})
    e.cable(master, "wrapped", slide, "a")
    e.cable(slide, "output", lattice, "y")
    scene = e.chain(
        0,
        0,
        [
            ("sphere", dict(radius=0.45, color="#3fb8b0")),
            ("torus", dict(ring=2.0, tube=0.07, color="#d67a9e", turn={"pitch": 0.12})),
            ("torus", dict(ring=1.8, tube=0.05, color="#f2b632", turn={"roll": 0.2, "yaw": 0.25})),
        ],
        onto=lattice,
    )
    show(
        e,
        0,
        0,
        scene,
        master,
        "turn",
        resolution=PIECE,
        controls={"distance": 5.0, "tilt": 0.1, "fog": 0.0, "background": "#14101f"},
        options={"floor": "none"},
    )
    return e


def bulb(new):
    e = new("A Mandelbulb breathing", "A Mandelbulb whose Power swings, so its lobes grow and fold back once a loop")
    e.note(
        40,
        40,
        "A Mandelbulb is a fractal that is a ball of lobes, as many as its Power says. An "
        "Oscillator from the Master Gear swings the Power from 5 to 9 and back, so the lobes "
        "multiply and the surface rearranges, and a Height Gradient paints it from violet to "
        "gold. Render 3D's Step is a little under 1 here, since a fractal's distance is only an "
        "estimate. Try Power by hand, or Mandelbulb's Iterations.",
        width=420,
    )
    master = e.master(0, 0)
    bulb_node = e.add("mandelbulb", 0, 0, controls={"size": 1.4, "color": "#e8925a"})
    e.cable(oscillate(e, master, 2.0, 7.0), "output", bulb_node, "power")
    paint = e.mod("heightgradient", 0, 0, bulb_node, controls={"colorBottom": "#4a2a9a", "colorTop": "#ffc04a", "bottom": -1.4, "top": 1.4})
    show(
        e,
        0,
        0,
        paint,
        master,
        "turn",
        controls={"distance": 4.2, "tilt": 0.08, "fog": 0.0, "step": 0.7, "background": "#0e0a1c"},
        options={"floor": "none", "steps": "256"},
    )
    return e


def examples(new):
    return [temple(new), robot(new), lattice(new), bulb(new)]
