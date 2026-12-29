# SPDX-License-Identifier: AGPL-3.0-or-later
"""Solids: shapes in three dimensions, built as a chain and drawn by Render 3D. Each example
is one of `scripts/demo-solids.py`'s workspaces brought down to one idea and to everything it
needs inside itself — the picture a solid wears is made beside it, not on another tab."""

from lib import HEAVY, LARGE, MEDIUM
from sculpt import examples as sculpted
from sculpt_looks import examples as looked
from sculpt_pieces import examples as pieces
from sculpt_repeats import examples as repeats
from sculpt_scenes import examples as scenes
from sculpt_twists import examples as twists

ORDER = 14
CATEGORY = "Solids"
KIND = "solids"


def staged(background, **controls):
    """A Render 3D's settings for shapes shown on a plain color and no floor: `background`, and
    the camera's numbers."""
    return {"controls": {"background": background, "fog": 0.0, **controls}, "options": {"floor": "none"}}


def first_solid(new):
    e = new("A first solid", "A sphere into Render 3D into an Output")
    e.note(
        40,
        40,
        "A solid is a shape in three dimensions, and Render 3D is what makes it a picture: it "
        "shoots a ray from a camera through every pixel and lights what the ray lands on. The "
        "Master Gear turns the camera's Orbit once a loop, so the checker floor and the shadow "
        "swing round the ball. Drag the Sphere's Radius and Color, or unplug the Orbit and drag "
        "Orbit, Tilt and Distance on Render 3D yourself.",
    )
    master = e.master(0, 0)
    ball = e.add("sphere", 0, 0, controls={"radius": 0.9, "color": "#ff6f59"})
    e.show(0, 0, ball, master, "turn", controls={"distance": 3.3, "tilt": 0.05, "background": "#f6cfa6", "fog": 0.07, "floorHeight": -0.9, "lightHeight": 0.14})
    return e


def chain(new):
    e = new("Building with a chain", "Shapes in a row, each landing on the ones before by Union, Subtract or Intersect")
    e.note(
        40,
        40,
        "Read the row left to right: every shape takes what was built so far into its Onto and "
        "lands on it by its Mode. A Sphere set to Intersect trims the Box into a rounded die, a "
        "Cylinder set to Subtract bores a hole through it, a Torus is melted round the middle "
        "by its Blend, and the Ground comes last so the Intersect never cuts it. Try the "
        "Torus's Blend up to 0.6, or the Cylinder's Mode set to Union.",
        width=420,
    )
    master = e.master(0, 0)
    scene = e.chain(
        0,
        0,
        [
            ("box", dict(width=1.8, height=1.8, depth=1.8, rounding=0.04, color="#c9c4d6")),
            ("sphere", dict(mode="intersect", radius=1.22, color="#e8925a")),
            ("cylinder", dict(mode="subtract", radius=0.42, height=3.0, color="#f2b632", turn={"pitch": 0.25})),
            ("torus", dict(ring=1.12, tube=0.16, blend=0.25, color="#5a8fe8")),
            ("cone", dict(y=1.35, bottom=0.45, top=0.0, height=0.9, blend=0.15, color="#8fd17a")),
            ("ground", dict(height=-0.9, color="#4a4652")),
        ],
    )
    e.show(0, 0, scene, master, "turn", resolution=HEAVY, controls={"distance": 4.8, "tilt": 0.07, "targetY": 0.15, "fog": 0.02}, options={"floor": "none"})
    return e


def turning(new):
    e = new("Turning and scaling a shape", "A shape's own Yaw, Pitch, Roll and Scale under its Transform heading")
    e.note(
        40,
        40,
        "Every shape turns and scales about its own center under its Transform heading. The Box "
        "turns by its own Yaw, cabled from the Master Gear; the Torus stands up by its Pitch "
        "and leans by its Roll; an Oscillator breathes the Octahedron's Scale. Drag any of "
        "the Yaw, Pitch, Roll or Scale rows — angles are in turns, so 0.25 is a quarter turn.",
    )
    master = e.master(0, 0)
    scene = e.chain(
        0,
        0,
        [
            ("cylinder", dict(y=-1.2, radius=2.9, height=0.2, color="#e9e2f2")),
            ("box", dict(x=-1.95, width=1.25, height=1.25, depth=1.25, rounding=0.08, color="#3f7df0", turn={"pitch": 0.1})),
            ("torus", dict(ring=0.62, tube=0.24, color="#ff5f8f", turn={"pitch": 0.25, "roll": 0.08})),
            ("octahedron", dict(x=1.95, size=0.95, color="#ffb72e", turn={"yaw": 0.06})),
        ],
    )
    box = next(n["id"] for n in e.nodes if n["slug"] == "box")
    e.cable(master, "wrapped", box, "tYaw")
    breathe = e.sway(0, 0, master, amplitude=0.3, offset=1.0)
    e.cable(breathe, "output", scene, "tScale")
    e.show(0, 0, scene, resolution=LARGE, **staged("#6c5bd0", distance=4.7, tilt=0.055, orbit=0.0, targetY=-0.15))
    return e




def fold(new):
    e = new("Fold", "A box folded like a kaleidoscope into a fractal of its own copies")
    e.note(
        40,
        40,
        "Fold mirrors space onto one wedge of a symmetry, turns it and scales it, Iterations "
        "times, then puts the box in the folded space: a fractal of its copies for the price of "
        "one box. An Oscillator swings Turn X either side of 0, so the fractal twists and folds "
        "back each loop. Try Iterations at 3 or 4 for smaller boxes, Scale between 1.5 and 3, and "
        "the Symmetry on Tetrahedron or Octahedron.",
    )
    master = e.master(0, 0)
    swing = e.sway(0, 0, master, amplitude=0.03, offset=0.0)
    box = e.add("box", 0, 0, controls={"width": 2.0, "height": 2.0, "depth": 2.0, "rounding": 0.1, "color": "#ff9f6b"})
    f = e.mod("fold", 0, 0, box, controls={"scale": 2.4, "tint": 0.35}, options={"symmetry": "cube", "iterations": "2"})
    e.cable(swing, "output", f, "turnX")
    e.show(0, 0, f, master, (0.06, 0.08), resolution=LARGE, **staged("#1c3f5c", distance=3.7, tilt=0.07))
    return e



def seams(new):
    e = new("Seams", "Stairs Union, Columns Union and Exclusive, each joining two solids")
    e.note(
        40,
        40,
        "Three ways to meet two solids other than a plain union. Stairs Union joins a floor and "
        "a wall with a flight of steps; Columns Union fills the seam of a floor and a post with "
        "fluted columns; Exclusive keeps only where exactly one of two balls is, and a Box set "
        "to Subtract cuts the front open so the hollow overlap shows. Try Stairs Union's Steps "
        "and Radius, and Columns Union's Columns.",
    )
    master = e.master(0, 0)
    floor_a = e.add("box", 0, 0, controls={"x": -2.6, "y": -0.9, "width": 2.2, "height": 0.4, "depth": 1.8, "rounding": 0.02, "color": "#f3ecff"})
    wall = e.add("box", 0, 0, controls={"x": -3.45, "y": 0.1, "width": 0.5, "height": 2.4, "depth": 1.8, "rounding": 0.02, "color": "#3f7df0"})
    stairs = e.pair("stairsunion", 0, 0, floor_a, wall, controls={"radius": 1.0, "steps": 5.0})

    floor_b = e.add("box", 0, 0, controls={"y": -0.9, "width": 2.2, "height": 0.4, "depth": 1.8, "rounding": 0.02, "color": "#f3ecff"})
    post = e.add("cylinder", 0, 0, controls={"y": 0.1, "radius": 0.38, "height": 2.4, "color": "#ff7a45"})
    columns = e.pair("columnsunion", 0, 0, floor_b, post, controls={"radius": 0.6, "columns": 4.0})

    one = e.add("sphere", 0, 0, controls={"x": 2.3, "radius": 0.95, "color": "#ff5f8f"})
    two = e.add("sphere", 0, 0, controls={"x": 3.2, "radius": 0.95, "color": "#ffc93d"})
    xor = e.pair("solidxor", 0, 0, one, two)
    opened = e.shape("box", 0, 0, onto=xor, mode="subtract", x=2.75, z=1.0, width=3.0, height=3.0, depth=2.0, color="#ffffff")

    scene = e.union(0, 0, [stairs, columns, opened])
    e.show(0, 0, scene, master, (0.05, 0.02), resolution=HEAVY, **staged("#1f9c93", distance=6.0, tilt=0.08, light=0.06))
    return e


def color_fields(new):
    e = new("Color fields on a solid", "Checker 3D, Facing, Height Gradient and Stripes 3D painting four shapes")
    e.note(
        40,
        40,
        "A color field paints a solid by where its surface is and leaves its shape alone. Left "
        "to right: Checker 3D cuts a ball into cubes of two colors, Facing paints a dodecahedron "
        "by which way each face looks, Height Gradient runs a helix from blue to gold, and "
        "Stripes 3D bands a torus, the gear sliding the bands up through it. Try Checker 3D's "
        "Size, Facing's three colors, and Stripes 3D's Axis.",
    )
    master = e.master(0, 0)
    ball = e.add("sphere", 0, 0, controls={"x": -3.0, "radius": 0.92})
    checks = e.mod("checker3d", 0, 0, ball, controls={"size": 0.4, "colorA": "#fff6e6", "colorB": "#ff5f6d"})

    gem = e.shape("dodecahedron", 0, 0, x=-1.0, size=0.9, turn={"yaw": 0.07, "pitch": 0.04})
    faces = e.mod("facing", 0, 0, gem, controls={"colorUp": "#fff6e6", "colorSide": "#ffa83d", "colorDown": "#8a3ab8"})

    spring = e.add("helix", 0, 0, controls={"x": 1.0, "radius": 0.58, "pitch": 0.45, "tube": 0.15, "height": 2.1})
    heights = e.mod("heightgradient", 0, 0, spring, controls={"bottom": -1.0, "top": 1.1, "colorBottom": "#2f5bff", "colorTop": "#ffd23f"})

    ring = e.shape("torus", 0, 0, x=3.0, ring=0.68, tube=0.32, turn={"pitch": 0.17})
    # Two bands, Width 0.2 each, a loop: the offset climbs 0.4 a loop and comes back the same.
    climb = e.add("multiply", 0, 0, controls={"b": 0.4})
    e.cable(master, "wrapped", climb, "a")
    stripes = e.mod("stripes3d", 0, 0, ring, controls={"width": 0.2, "colorA": "#fff6e6", "colorB": "#1fb5a8"}, options={"axis": "y"})
    e.cable(climb, "output", stripes, "offset")

    scene = e.union(0, 0, [checks, faces, heights, stripes])
    e.show(0, 0, scene, master, (0.04, 0.0), resolution=HEAVY, **staged("#2b2f77", distance=5.6, tilt=0.06))
    return e


def video_chain(e, master):
    """A small video patch for a solid to wear: checkers turned once a loop of `master`,
    folded by a Kaleidoscope and tinted by rings. Its last node is returned."""
    checks = e.add("checkerboard", 0, 0, controls={"frequency": 5.0, "color1": "#fff1b8", "color2": "#4b2aa8"})
    turn = e.add("rotate", 0, 0)
    e.cable(master, "wrapped", turn, "angle")
    kal = e.add("kaleidoscope", 0, 0, controls={"segments": 6.0}, width=240)
    rings = e.add(
        "radialgradient",
        0,
        0,
        controls={"centerColor": "#ff5e7e", "edgeColor": "#2ec4b6", "radius": 0.6},
        options={"loop_mode": "mirror"},
    )
    tint = e.add("layerblend", 0, 0, options={"blend_mode": "multiply"})
    e.cable(checks, "output", turn, "input")
    e.cable(turn, "output", kal, "input")
    e.cable(kal, "output", tint, "background")
    e.cable(rings, "output", tint, "foreground")
    return tint


def video_onto(new):
    e = new("Video onto a solid", "A video patch worn by a box, a cylinder and a ball")
    e.note(
        40,
        40,
        "A picture goes on a solid at its own size, and past its frame it carries on — here a "
        "turning kaleidoscope of checkers built in the same patch. The box takes it straight "
        "into its Color, on every side. A Texture chooses how it goes on: Around rolls it round "
        "the cylinder, and Sphere maps it onto the ball. Try each Texture's Projection and "
        "Scale, or turn the box under its Transform and the picture turns with it.",
    )
    master = e.master(0, 0)
    picture = video_chain(e, master)
    shapes = [
        ("box", {"width": 1.7, "height": 1.7, "depth": 1.7, "rounding": 0.06}, None, 1.0, -2.5, 0.0),
        ("cylinder", {"radius": 0.9, "height": 2.0}, "around", 1.0, 0.0, 0.0),
        ("sphere", {"radius": 1.05}, "sphere", 0.5, 2.5, 0.0),
    ]
    parts = []
    for slug, controls, projection, scale, x, lift in shapes:
        s = e.add(slug, 0, 0, controls=controls)
        if projection is None:
            e.cable(picture, "output", s, "color")
            tex = s
        else:
            tex = e.mod("surfacetexture", 0, 0, s, controls={"scale": scale}, options={"projection": projection})
            e.cable(picture, "output", tex, "picture")
        parts.append(e.place(0, 0, tex, x=x, y=lift))
    scene = e.union(0, 0, parts)
    e.show(0, 0, scene, master, (0.07, 0.0), resolution=MEDIUM, **staged("#f0b34a", distance=5.2, tilt=0.06, light=0.08))
    return e


def into_video(new):
    e = new("A solid into video effects", "A Render 3D picture folded by a Kaleidoscope and shifted in hue, marched once")
    e.note(
        40,
        40,
        "Render 3D's picture is an ordinary picture, so any video node can take it. Here a "
        "ball mirrored into eight and a torus through them is drawn by the first Output, and "
        "that Output's Frame goes on into a Kaleidoscope and a Color Shift and out of the "
        "second. The Frame is the cheap way: the solid is marched once, where cabling the "
        "render straight into an effect marches it again for every tap the effect takes. "
        "Try the Kaleidoscope's Segments and Zoom, or look at the first Output to see what "
        "is being folded.",
        width=420,
    )
    master = e.master(0, 0)
    ball = e.add("sphere", 0, 0, controls={"x": 1.7, "y": 0.5, "z": 1.1, "radius": 0.5, "color": "#5ae8c8"})
    eight = e.mod("solidmirror", 0, 0, ball, options={"axes": "xyz"})
    both = e.shape("torus", 0, 0, onto=eight, ring=1.3, tube=0.3, blend=0.25, color="#e8925a", turn={"pitch": 0.25})
    spin = e.place(0, 0, both)
    e.cable(master, "wrapped", spin, "yaw")
    r = e.render(0, 0, spin, controls={"distance": 6.5, "tilt": 0.1, "fog": 0.0, "background": "#0d0a14"}, options={"floor": "none"})
    first = e.output(0, 0)
    e.cable(r, "output", first, "input")
    kal = e.add("kaleidoscope", 0, 0, controls={"segments": 8.0, "zoom": 1.2}, width=240)
    shift = e.add("colorshift", 0, 0)
    e.cable(master, "wrapped", shift, "hue")
    e.cable(first, "frame", kal, "input")
    e.cable(kal, "output", shift, "input")
    e.cable(shift, "output", e.output(0, 0), "input")
    return e


def extrude_revolve(new):
    e = new("Extrude and revolve", "A word pushed out into letters and a pentagon turned on a lathe")
    e.note(
        40,
        40,
        "Pictures into solids: Extrude pushes out a blurred Text wherever it is brighter than "
        "Threshold, Depth deep, and Revolve spins the right half of a Polygon round the upright "
        "axis like a lathe into a spinning top. The Blur softens the letters' edge so the march "
        "can trust it; take it out and the edges tear. An Output draws the soft word once and Extrude "
        "takes its Frame, since a march reads its picture many times a pixel. Try Extrude's Depth and Bevel, the "
        "Polygon's Sides, and the Text's words.",
        width=420,
    )
    master = e.master(0, 0)
    outline = e.add("polygon", 0, 0, controls={"sides": 5.0, "radius": 0.7, "rotation": 0.1, "softness": 0.06})
    lathe = e.shape("revolve", 0, 0, scale=1.2, steepness=10.0, color="#d6a35a")
    e.cable(outline, "color", lathe, "profile")
    aside = e.place(0, 0, lathe, x=3.3, y=-0.1)

    words = e.add(
        "text",
        0,
        0,
        controls={"textColor": "#e8925a", "backgroundColor": "#000000"},
        options={"size": "420", "font": "Impact", "weight": "bold"},
        values={"words": {"Text": "SOLID"}},
    )
    soft = e.add("blur", 0, 0, controls={"blurX": 5.0, "blurY": 5.0}, options={"size": "7x7"})
    e.cable(words, "output", soft, "input")
    letters = e.shape(
        "extrude",
        0,
        0,
        onto=aside,
        scale=1.2,
        depth=0.5,
        threshold=0.25,
        steepness=8.0,
        bevel=0.03,
        turn={"yaw": 0.04},
        options={"paint": "picture"},
    )
    drawn = e.output(0, 0, resolution=LARGE)
    e.cable(soft, "output", drawn, "input")
    e.cable(drawn, "frame", letters, "profile")
    e.show(
        0,
        0,
        letters,
        master,
        (0.05, 0.02),
        resolution=HEAVY,
        controls={"distance": 5.6, "tilt": 0.06, "targetX": 1.0, "targetY": 0.0, "fog": 0.02},
    )
    return e


def heightfield(new):
    e = new("Heightfield terrain", "Perlin noise raised into a landscape colored by itself, with a lake")
    e.note(
        40,
        40,
        "Heightfield raises a picture into ground: each point stands at Base plus Height times "
        "the picture's brightness, painted by the picture itself. The picture is a Perlin Noise "
        "walking round its loop with the gear, so hills rise and sink, drawn once by an Output of "
        "its own whose Frame the Heightfield reads: cabled straight in, the noise is worked out "
        "again at every step of every ray. A Ground chained on after it is a lake. Try Height and the noise's Scale; too low a Steepness tears the "
        "slopes, too high makes the march crawl.",
    )
    master = e.master(0, 0)
    noise = e.add("perlin", 0, 0, controls={"scale": 7.5, "foreground": "#eadcae", "background": "#1d4f25", "contrast": 2.0}, options={"repeat": "1"})
    e.cable(master, "cycles", noise, "clock")
    land = e.add("heightfield", 0, 0, controls={"scale": 10.0, "base": -1.0, "height": 1.3, "steepness": 10.0}, options={"paint": "picture"})
    ground = e.output(0, 0)
    e.cable(noise, "color", ground, "input")
    e.cable(ground, "frame", land, "picture")
    lake = e.shape("ground", 0, 0, onto=land, height=-0.55, color="#2e5a9a", blend=0.05)
    e.show(
        0,
        0,
        lake,
        master,
        (0.04, 0.08),
        resolution=LARGE,
        controls={"distance": 9.0, "tilt": 0.1, "fog": 0.025, "background": "#9fb4d8"},
        options={"floor": "none"},
    )
    return e


def glow(new):
    e = new("Glow", "Render 3D's Glow: a halo where rays pass near a surface")
    e.note(
        40,
        40,
        "With Render 3D's Glow above zero, every ray that passes close to a surface without "
        "hitting it picks up Glow Color, more the closer and longer it grazes. Thin shapes on a "
        "dark ground show it best: a Box Frame turning round a Helix. Try the Glow port on "
        "Render 3D, and Glow Reach and Glow Color in its Light section.",
    )
    master = e.master(0, 0)
    frame = e.shape("boxframe", 0, 0, width=2.0, height=2.0, depth=2.0, edge=0.05, color="#2a2a3a", turn={"pitch": 0.1})
    spring = e.shape("helix", 0, 0, onto=frame, radius=0.45, pitch=0.35, tube=0.06, height=1.6, color="#f2efe6")
    e.cable(master, "wrapped", frame, "tYaw")
    e.show(
        0,
        0,
        spring,
        controls={"distance": 5.0, "tilt": 0.05, "orbit": 0.08, "fog": 0.0, "background": "#07060c", "glowAmount": 0.5, "glowReach": 0.12, "glowColor": "#59d8ff"},
        options={"floor": "none"},
    )
    return e


def toon(new):
    e = new("Toon shading", "Render 3D's Shading on Toon: flat bands of light and dark outlines")
    e.note(
        40,
        40,
        "Render 3D's Shading on Toon: the light falls in a few flat Bands instead of smoothly, "
        "and an Outline is drawn round every silhouette. Try Bands from 2 to 8 and the Outline "
        "width in its Look section; set Shading to Normals or Depth to see what the render "
        "knows, or Reflections to One under Quality for mirror-like surfaces.",
    )
    master = e.master(0, 0)
    scene = e.chain(
        0,
        0,
        [
            ("sphere", dict(x=-1.6, y=-0.15, radius=0.85, color="#e8925a")),
            ("box", dict(x=0.4, y=-0.35, z=-0.6, width=1.3, height=1.3, depth=1.3, rounding=0.08, color="#5a8fe8", turn={"yaw": 0.08})),
            ("torus", dict(x=1.9, y=-0.2, z=0.7, ring=0.6, tube=0.2, color="#d67a9e", turn={"pitch": 0.2})),
            ("capsule", dict(x=0.0, y=-0.3, z=1.3, length=0.5, radius=0.35, color="#8fd17a", turn={"roll": 0.25})),
        ],
    )
    e.show(
        0,
        0,
        scene,
        master,
        (0.05, 0.05),
        resolution=MEDIUM,
        controls={"distance": 6.5, "tilt": 0.08, "fog": 0.0, "bands": 3.0, "outline": 0.02, "background": "#f2e8c8"},
        options={"shading": "toon"},
    )
    return e


def side_by_side(e, left, right, shift=0.89):
    """`left`'s picture on the left half and `right`'s on the right, each moved over so the
    middle of its picture is the middle of its half."""
    a = e.add("translate", 0, 0, controls={"x": -shift})
    b = e.add("translate", 0, 0, controls={"x": shift})
    e.cable(left, "output", a, "input")
    e.cable(right, "output", b, "input")
    world = e.add("worldcoordinates", 0, 0)
    split = e.add("threshold", 0, 0, controls={"threshold": 0.0, "smooth": 0.004})
    e.cable(world, "x", split, "input")
    both = e.add("mix", 0, 0)
    e.cable(a, "output", both, "a")
    e.cable(b, "output", both, "b")
    e.cable(split, "output", both, "amount")
    return both



def march(new):
    e = new("Seeing the march", "A carved sponge, Lit on the left and in Steps shading on the right, as the camera turns")
    e.note(
        40,
        40,
        "The same carved Menger Sponge through two Render 3Ds: Lit on the left, and on the right "
        "Shading on Steps, which paints how hard the march worked for each pixel, blue for few "
        "steps to red for many. The edges of the holes, where a ray grazes a surface, read "
        "hottest, and a ray that goes straight through reads cool. The Master Gear's Wrapped "
        "turns both cameras. Try the Sphere's Radius, the Sponge's Iterations, or the Steps "
        "under Quality on each render.",
        width=420,
    )
    master = e.master(0, 0)
    scene = e.chain(
        0,
        0,
        [
            ("menger", dict(size=2.0, color="#e8925a")),
            ("sphere", dict(radius=1.25, mode="subtract", color="#5a8fe8")),
            ("cylinder", dict(radius=0.3, height=3.0, mode="union", color="#d67a9e")),
        ],
    )
    camera = {"distance": 4.6, "tilt": 0.1, "fog": 0.0, "lens": 2.0, "background": "#14101f"}
    lit = e.render(0, 0, scene, controls=camera, options={"floor": "none"})
    steps = e.render(0, 0, scene, controls=camera, options={"floor": "none", "shading": "steps"})
    e.cable(master, "wrapped", lit, "orbit")
    e.cable(master, "wrapped", steps, "orbit")
    e.cable(side_by_side(e, lit, steps), "output", e.output(0, 0, resolution=HEAVY), "input")
    return e


def skydome(new):
    e = new("Skydome", "A glowing green grid wrapped round the whole scene through Render 3D's Sky, turning")
    e.note(
        40,
        40,
        "A picture cabled into Render 3D's Sky is wrapped round the whole scene, above and below: "
        "its width goes once round the horizon and its height from pole to pole, so a Grid "
        "becomes lines of latitude and longitude. Bloom makes the lines glow, and a Translate "
        "driven by the Master Gear's Wrapped turns the sphere, since moving the picture along X "
        "turns the sky. The shiny balls show it, and each other, in their reflections. Try Sky Tilt in "
        "Render 3D's Look section to tip the pole, or the Grid's Cells.",
        width=420,
    )
    master = e.master(0, 0, length=8.0)
    grid = e.add(
        "grid",
        0,
        0,
        controls={"foreground": "#3dff6e", "background": "#02120a", "cellsX": 12.0, "cellsY": 12.0, "thickness": 0.05, "smoothing": 0.03},
    )
    glow = e.add("bloom", 0, 0, controls={"threshold": 0.3, "intensity": 1.6, "radius": 0.006}, options={"quality": "high"})
    spin = e.add("translate", 0, 0)
    e.cable(grid, "color", glow, "input")
    e.cable(glow, "color", spin, "input")
    e.cable(master, "wrapped", spin, "x")
    scene = e.chain(
        0,
        0,
        [
            ("sphere", dict(radius=1.05, color="#e8fff0")),
            ("sphere", dict(x=1.55, y=-0.35, z=0.5, radius=0.5, color="#ffb72e")),
            ("sphere", dict(x=-1.45, y=0.45, z=0.3, radius=0.42, color="#ff5f8f")),
        ],
    )
    render = e.show(
        0,
        0,
        scene,
        resolution=LARGE,
        controls={"distance": 4.6, "tilt": 0.04, "orbit": 0.08, "fog": 0.0, "skyTilt": 0.06, "reflectivity": 0.6, "lightHeight": 0.18},
        options={"floor": "none", "reflections": "one"},
    )
    e.cable(spin, "output", render, "sky")
    return e


def examples(new):
    return [
        first_solid(new),
        chain(new),
        turning(new),
        fold(new),
        seams(new),
        color_fields(new),
        video_onto(new),
        into_video(new),
        extrude_revolve(new),
        heightfield(new),
        glow(new),
        toon(new),
        skydome(new),
        *sculpted(new),
        *looked(new),
        *pieces(new),
        *scenes(new),
        *repeats(new),
        *twists(new),
        march(new),
    ]
