# SPDX-License-Identifier: AGPL-3.0-or-later
"""Solids as modelling clay: the examples that carve, melt, mirror, morph and dress a shape,
each built only from the nodes that are always cheap and never clip — the shapes, the Combine
nodes, Place, Mirror Space, Fold Plane, Elongate, Round, Shell, the paint nodes and Render 3D.
`cat_solids.py` lists them after its own."""

from lib import HEAVY

# The size of a picture that marches a floor and a few shapes under soft shadows: the rays
# that skim the floor out to the horizon cost the most, so a floor is drawn smaller.
SMALL = "480x270"


def show(e, x, y, solid, master=None, sway=None, **kw):
    """`Example.show` at `HEAVY`: these examples march a chain of shapes a pixel, and a
    smaller picture is what keeps each of them well inside a frame."""
    kw.setdefault("resolution", HEAVY)
    return e.show(x, y, solid, master, sway, **kw)


def oscillate(e, master, amplitude, offset, waveform=None):
    """An Oscillator once a loop of `master`, for a knob to swing on."""
    options = {"waveform": waveform} if waveform else None
    osc = e.add("oscillator", 0, 0, controls={"amplitude": amplitude, "offset": offset}, options=options)
    e.cable(master, "cycles", osc, "clock")
    return osc


def carving(new):
    e = new("Carving a block", "A rounded die bored through three ways and scooped at a corner, each cutter a color")
    e.note(
        40,
        40,
        "Read the row left to right: a Box, trimmed by a Sphere set to Intersect into a rounded "
        "die, then three Cylinders set to Subtract bore it through along X, Y and Z, and a last "
        "Sphere scoops one corner, melted by its Blend. Each cut face takes its cutter's color. "
        "An Oscillator swells all three bores together. Try a Cylinder's Radius, the scoop's "
        "Blend, or a cutter's Mode set to Union to see it as the cutter.",
        width=420,
    )
    master = e.master(0, 0)
    bore = oscillate(e, master, 0.1, 0.5)
    steps = [
        ("box", dict(width=2.2, height=2.2, depth=2.2, rounding=0.04, color="#efe3c8")),
        ("sphere", dict(radius=1.55, mode="intersect", color="#efe3c8")),
        ("cylinder", dict(radius=0.5, height=3.0, mode="subtract", color="#e8925a")),
        ("cylinder", dict(radius=0.5, height=3.0, mode="subtract", color="#3fb8b0", turn={"roll": 0.25})),
        ("cylinder", dict(radius=0.5, height=3.0, mode="subtract", color="#d67a9e", turn={"pitch": 0.25})),
        ("sphere", dict(x=1.1, y=1.1, z=1.1, radius=0.7, mode="subtract", blend=0.25, color="#5a8fe8")),
    ]
    scene = e.chain(0, 0, steps)
    for n in e.nodes:
        if n["slug"] == "cylinder":
            e.cable(bore, "output", n["id"], "radius")
    show(e, 0, 0, scene, master, "turn", resolution=SMALL, controls={"distance": 4.6, "tilt": 0.09, "fog": 0.02, "floorHeight": -1.4})
    return e


def melting(new):
    e = new("Melting with Blend", "Wax in a puddle: a ball, an orbiting drop and a ring, each melted into the one before")
    e.note(
        40,
        40,
        "Blend on a shape is how far it melts into what is already built: 0 is a hard seam and "
        "a larger number a longer, softer neck. The big ball, the drop and the ring each melt "
        "into the Ground. Two Oscillators, a sine and a cosine from the Master Gear, are the "
        "drop's X and Z, so it circles the ball and each pass pulls a neck out of it. Try the "
        "drop's Blend from 0 up to 1, or the ring's.",
        width=420,
    )
    master = e.master(0, 0)
    sine = oscillate(e, master, 1.5, 0.0)
    cosine = oscillate(e, master, 1.5, 0.0, waveform="cosine")
    scene = e.chain(
        0,
        0,
        [
            ("ground", dict(height=-1.0, color="#39324d")),
            ("sphere", dict(y=0.1, radius=1.0, blend=0.5, color="#e8925a")),
            ("sphere", dict(y=-0.2, radius=0.45, blend=0.7, color="#f2b632")),
            ("torus", dict(y=-0.95, ring=2.3, tube=0.18, blend=0.6, color="#d67a9e")),
        ],
    )
    drop = next(n["id"] for n in e.nodes if n["slug"] == "sphere" and n["controls"].get("radius", {}).get("Float") == 0.45)
    e.cable(sine, "output", drop, "x")
    e.cable(cosine, "output", drop, "z")
    show(e, 0, 0, scene, master, "turn", controls={"distance": 5.2, "tilt": 0.1, "fog": 0.03, "background": "#2a2438", "targetY": -0.3}, options={"floor": "none"})
    return e


def eight(new):
    e = new("One shape, eight copies", "Mirror Space folds a ball and a capsule across all three planes")
    e.note(
        40,
        40,
        "One ball and one capsule sit in the corner where X, Y and Z are all above zero, and "
        "Mirror Space across X, Y and Z draws each one eight times: it keeps that side of every "
        "plane through the center and shows it on the other, so anything left on the far side "
        "is not drawn. The torus after it is not mirrored, since a modifier changes only what "
        "is cabled into it. An Oscillator moves the ball's X, and all eight follow in step. "
        "Try Mirror Space's Across set to X and Z, and move the capsule.",
        width=420,
    )
    master = e.master(0, 0)
    swing = oscillate(e, master, 0.5, 1.5)
    corner = e.chain(
        0,
        0,
        [
            ("sphere", dict(x=1.5, y=0.9, z=0.9, radius=0.55, color="#e8925a")),
            ("capsule", dict(x=0.5, y=0.2, z=1.3, length=0.9, radius=0.28, color="#3fb8b0", turn={"roll": 0.12})),
        ],
    )
    e.cable(swing, "output", next(n["id"] for n in e.nodes if n["slug"] == "sphere"), "x")
    mirrored = e.mod("solidmirror", 0, 0, corner, options={"axes": "xyz"})
    scene = e.shape("torus", 0, 0, onto=mirrored, ring=0.7, tube=0.16, blend=0.2, color="#f2efe6", turn={"pitch": 0.25})
    show(e, 0, 0, scene, master, "turn", controls={"distance": 6.0, "tilt": 0.08, "fog": 0.02}, options={"floor": "none"})
    return e


def mirrors(new):
    e = new("Mirrors make a kaleidoscope of solids", "Two Fold Planes a quarter turn apart make four of a torus, a box and a crystal on the move")
    e.note(
        40,
        40,
        "Fold Plane mirrors space across a plane, so the side its normal points to is drawn on "
        "both. Two of them a quarter turn apart make four of everything: a torus, a box and a "
        "crystal sit in one quarter, and the planes show them in the other three. Oscillators "
        "from the Master Gear slide the box and the crystal about their quarter, and each "
        "reflection moves with them, so the four rearrange as one. Try the second plane's Yaw "
        "at 0.125, or an Offset on either plane.",
        width=420,
    )
    master = e.master(0, 0)
    pair = e.chain(
        0,
        0,
        [
            ("torus", dict(x=1.2, y=0.2, z=1.2, ring=0.6, tube=0.22, color="#e8925a", turn={"pitch": 0.15})),
            ("box", dict(x=1.6, y=-0.4, z=0.6, width=0.7, height=0.7, depth=0.7, rounding=0.12, color="#3fb8b0", turn={"yaw": 0.1})),
            ("octahedron", dict(x=0.9, y=0.7, z=1.6, size=0.6, color="#d67a9e")),
        ],
    )
    box = next(n["id"] for n in e.nodes if n["slug"] == "box")
    gem = next(n["id"] for n in e.nodes if n["slug"] == "octahedron")
    e.cable(oscillate(e, master, 0.5, 1.6), "output", box, "z")
    e.cable(oscillate(e, master, 0.5, 1.5, waveform="cosine"), "output", gem, "x")
    first = e.mod("foldplane", 0, 0, pair, controls={"yaw": 0.0})
    second = e.mod("foldplane", 0, 0, first, controls={"yaw": 0.25})
    show(e, 0, 0, second, master, (0.04, 0.05), controls={"distance": 5.4, "tilt": 0.14, "fog": 0.02, "targetY": 0.3}, options={"floor": "none"})
    return e


def morphing(new):
    e = new("Morphing by a gear", "A torus becomes a dodecahedron and back, one Ping-pong from the Master Gear")
    e.note(
        40,
        40,
        "Morph blends solid A into solid B by Amount, shape and color both. The Master Gear's "
        "Ping-pong runs 0 up to 1 and back over two of its turns, so the torus melts into the "
        "Dodecahedron and returns, and the colors blend with it; a Ratio Gear of 1 : 2 turns "
        "the camera once in that time. The Height Gradient after it paints whatever shape it "
        "is. Try an Oscillator in place of the gear, or another shape for B.",
        width=420,
    )
    master = e.master(0, 0, length=2.0)
    # Ping-pong comes back every two turns of the gear: the loop is four seconds.
    e.ws.loop = 4.0
    slow = e.add("ratiogear", 0, 0, controls={"p": 1.0, "q": 2.0})
    e.cable(master, "cycles", slow, "clock")
    ring = e.add("torus", 0, 0, controls={"ring": 1.0, "tube": 0.4, "color": "#d67a9e"})
    gem = e.add("dodecahedron", 0, 0, controls={"size": 1.3, "color": "#3fb8b0"})
    m = e.pair("morph", 0, 0, ring, gem)
    e.cable(master, "pingpong", m, "amount")
    paint = e.mod("heightgradient", 0, 0, m, controls={"colorBottom": "#3a5ae8", "colorTop": "#f2b632", "bottom": -1.2, "top": 1.2})
    show(e, 0, 0, paint, slow, "turn", controls={"distance": 3.8, "tilt": 0.08, "fog": 0.02})
    return e


def cutaway(new):
    e = new("A shell and a cutaway", "A hollow ball with a corner cut away, its core bobbing inside, the camera turning round")
    e.note(
        40,
        40,
        "Shell hollows a solid into a skin, Thickness thick. A Box set to cut away one top "
        "corner by Subtract opens it, and the camera looks down in through the gap as it turns, "
        "to the Sphere inside whose Radius an Oscillator swells and shrinks. The core and the "
        "ring are chained on after the cut, so they are not cut. Try Shell's Thickness, or "
        "the Tilt on Render 3D.",
        width=420,
    )
    master = e.master(0, 0)
    ball = e.add("sphere", 0, 0, controls={"radius": 1.6, "color": "#e8925a"})
    skin = e.mod("shell", 0, 0, ball, controls={"thickness": 0.14})
    bite = e.add("box", 0, 0, controls={"x": 0.9, "y": 1.1, "z": 0.9, "width": 1.8, "height": 1.8, "depth": 1.8, "rounding": 0.1, "color": "#3a5ae8"})
    cut = e.pair("solidsubtract", 0, 0, skin, bite)
    scene = e.chain(
        0,
        0,
        [
            ("sphere", dict(radius=0.6, color="#f2b632")),
            ("torus", dict(ring=1.1, tube=0.07, color="#f2efe6", turn={"roll": 0.1})),
        ],
        onto=cut,
    )
    core = next(n["id"] for n in e.nodes if n["slug"] == "sphere" and n["controls"].get("radius", {}).get("Float") == 0.6)
    e.cable(oscillate(e, master, 0.12, 0.6), "output", core, "radius")
    show(e, 0, 0, scene, master, "turn", controls={"distance": 4.4, "tilt": 0.2, "fog": 0.02, "floorHeight": -1.8})
    return e


def soft(new):
    e = new("Round and Elongate", "A cube softened by Round, a crystal stretched by Elongate, and a bean whose length swings")
    e.note(
        40,
        40,
        "Round grows a solid outward by its Radius and rounds every edge by as much, so a hard "
        "box becomes a pillow. Elongate pulls a solid apart through its center and fills the "
        "gap, adding its X, Y and Z to the width, height and depth: the octahedron becomes a "
        "long crystal, and an Oscillator swings the sphere's Elongate X into a bean. Each "
        "branch has its own modifier, so a Union meets them. Try Round's Radius, and Elongate "
        "on Y and Z.",
        width=420,
    )
    master = e.master(0, 0)
    cube = e.add("box", 0, 0, controls={"width": 1.1, "height": 1.1, "depth": 1.1, "rounding": 0.0, "color": "#3f7df0"}, options={"transform": "on"})
    cushion = e.mod("inflate", 0, 0, cube, controls={"radius": 0.25})
    left = e.place(0, 0, cushion, x=-2.1, y=0.0, yaw=0.08, pitch=0.06)
    gem = e.add("octahedron", 0, 0, controls={"size": 0.9, "color": "#ff5f8f"})
    long_gem = e.mod("elongate", 0, 0, gem, controls={"y": 0.9})
    middle = e.place(0, 0, long_gem, x=0.0)
    ball = e.add("sphere", 0, 0, controls={"radius": 0.55, "color": "#ffb72e"})
    bean = e.mod("elongate", 0, 0, ball)
    e.cable(oscillate(e, master, 0.5, 0.7), "output", bean, "x")
    right = e.place(0, 0, bean, x=2.2, y=-0.1)
    scene = e.union(0, 0, [left, middle, right])
    show(e, 0, 0, scene, master, (0.04, 0.0), resolution=SMALL, controls={"distance": 4.9, "tilt": 0.06, "fog": 0.0, "background": "#f0e2cf"}, options={"floor": "none"})
    return e


def examples(new):
    return [
        carving(new),
        melting(new),
        eight(new),
        mirrors(new),
        morphing(new),
        cutaway(new),
        soft(new),
    ]
