# SPDX-License-Identifier: AGPL-3.0-or-later
"""Fluid and a camera: a Fluid pushed by a light held to the lens, stirred by a wave of the hand,
melting the room, carrying a light's ink; and two that need no camera, a Fluid dyed by the bass
of the Main Input and a cork that reads the water's own flow. Listed by `cat_fluid.py`.

Every camera example reads the Main Input, whose picture is chosen in its panel, and mirrors it
first, so a hand moved right moves right on the screen as it does in a mirror. Where a Tap finds
a light the picture is first squeezed from the frame's width to the Tap's unit square (a Tap
measures X and Y from -1 to 1 whatever the frame's shape, and a 16:9 frame is 3.56 units wide),
and its X is multiplied back by the aspect on the way out. The fluids are Detail 512, which the
Intel integrated GPU holds its rate at.
"""

ASPECT = 16.0 / 9.0

CAMERA = "Choose your camera under Main Input (the left panel) before you look."


def camera(e):
    """The mirrored Main Input picture, as (node, output key)."""
    main = e.add("maininput", 0, 0)
    flip = e.add("mirror", 0, 0, options={"mode": "flip_x"})
    e.cable(main, "frame", flip, "input")
    return flip, "output"


def lit(e, src, cut=0.85, smooth=0.1):
    """The bright pixels of `src`: its luminosity run through a Threshold, a field of 0 and 1
    with a soft edge."""
    luma = e.add("luminosity", 0, 0)
    e.cable(src[0], src[1], luma, "input")
    th = e.add("threshold", 0, 0, controls={"threshold": cut, "smooth": smooth})
    e.cable(luma, "output", th, "input")
    return th, "output"


def nothing(e):
    return e.add("color", 0, 0, controls={"color": "#00000000"})


def ink(e, shape, t_from, t_key, scale=0.5):
    """A color walking a Cosine Gradient as `t_from.t_key` grows, laid where `shape` is: the Mix
    of nothing and the color by `shape`, whose alpha is the density."""
    walk = e.add("multiply", 0, 0, controls={"b": scale})
    e.cable(t_from, t_key, walk, "a")
    grad = e.add("cosinegradient", 0, 0)
    e.cable(walk, "output", grad, "t")
    lay = e.add("mix", 0, 0)
    e.cable(nothing(e), "output", lay, "a")
    e.cable(grad, "output", lay, "b")
    e.cable(shape[0], shape[1], lay, "amount")
    return lay, "output"


def straight(e, dye):
    """`dye` as the color it is rather than the amount of it: its channels read straight and
    rebuilt opaque, so a thin dye shows as bright as a thick one."""
    parts = []
    for slug, key in (("red", "r"), ("green", "g"), ("blue", "b")):
        n = e.add(slug, 0, 0)
        e.cable(dye[0], dye[1], n, "input")
        parts.append((n, key))
    rebuilt = e.add("rgba", 0, 0)
    for n, key in parts:
        e.cable(n, "output", rebuilt, key)
    return rebuilt, "output"


def brighter(e, dye, white=0.5):
    """Dye brightened for show: raw dye over black reads dim, so its levels are opened to a
    white at `white`."""
    lv = e.add("levels", 0, 0, controls={"inWhite": white})
    e.cable(dye[0], dye[1], lv, "input")
    return lv, "output"


def vivid(e, dye, gain=4.0):
    """Dye shown in its own color with its density multiplied by `gain`, so a thin dye reads
    solid and keeps its hue."""
    rebuilt = e.add("rgba", 0, 0)
    for slug, key in (("red", "r"), ("green", "g"), ("blue", "b")):
        n = e.add(slug, 0, 0)
        e.cable(dye[0], dye[1], n, "input")
        e.cable(n, "output", rebuilt, key)
    density = e.add("alpha", 0, 0)
    e.cable(dye[0], dye[1], density, "input")
    e.cable(scaled(e, (density, "output"), gain)[0], "output", rebuilt, "a")
    return rebuilt, "output"


def dimmed(e, src, by=0.6):
    """`src` a part of the way to black."""
    black = e.add("color", 0, 0, controls={"color": "#000000"})
    m = e.add("mix", 0, 0, controls={"amount": by})
    e.cable(src[0], src[1], m, "a")
    e.cable(black, "output", m, "b")
    return m, "output"


def over(e, back, front):
    """`front` composited over `back`."""
    blend = e.add("layerblend", 0, 0)
    e.cable(back[0], back[1], blend, "background")
    e.cable(front[0], front[1], blend, "foreground")
    return blend, "output"


def scaled(e, field, by):
    """A number field times a constant."""
    m = e.add("multiply", 0, 0, controls={"b": by})
    e.cable(field[0], field[1], m, "a")
    return m, "output"


def show(e, picture, seconds=6.0):
    e.cable(picture[0], picture[1], e.output(0, 0, resolution="1280x720", duration=seconds), "input")


# ------------------------------------------------------------------------------ the examples


def push_it_with_a_light(new):
    e = new("Push it with a light", "A bright light held to the camera is found by a Tap and pushes a Fluid")
    e.note(
        40,
        40,
        CAMERA + " Hold one bright light to the lens, a phone's torch is plenty, and move it: it "
        "stirs the fluid and lays ink that changes color as it travels, over a dimmed picture "
        "of you. Threshold keeps only the light, the Tap says where it is and whether it is "
        "there at all (its X and Y are the centre of the bright pixels, its Max is zero with "
        "none), and a Stroke turns that point into the push. If it does not find the light, "
        "lower the Threshold's Threshold; if it finds lamps and windows too, raise it. Swirl "
        "keeps the eddies alive.",
        width=440,
    )
    cam = camera(e)
    squeezed = e.add("stretchskew", 0, 0, controls={"stretchX": ASPECT})
    e.cable(cam[0], cam[1], squeezed, "input")
    light = lit(e, (squeezed, "output"), cut=0.9, smooth=0.05)
    tap = e.add("tap", 0, 0, options={"grid": "128"})
    e.cable(squeezed, "output", tap, "input")
    e.cable(light[0], light[1], tap, "number")
    across = e.add("multiply", 0, 0, controls={"b": ASPECT})
    e.cable(tap, "x", across, "a")
    stroke = e.add("stroke", 0, 0, controls={"radius": 0.1, "burst": 0.4})
    e.cable(across, "output", stroke, "x")
    e.cable(tap, "y", stroke, "y")
    e.cable(tap, "max", stroke, "down")
    fluid = e.add("fluid", 0, 0, controls={"dyeFade": 0.35}, options={"detail": "512"})
    e.cable(stroke, "pushx", fluid, "pushx")
    e.cable(stroke, "pushy", fluid, "pushy")
    e.cable(ink(e, (stroke, "shape"), stroke, "travel")[0], "output", fluid, "dyeIn")
    show(e, over(e, dimmed(e, cam), brighter(e, (fluid, "dye"))))
    return e


def wave_to_stir(new):
    e = new("Wave to stir", "Motion finds where the picture moved: that stirs a Fluid and paints it in")
    e.note(
        40,
        40,
        CAMERA + " Wave a hand, or walk across the room: whatever moves stirs the fluid and "
        "paints itself in, and what stands still does nothing. Motion measures how the "
        "brightness moved, not what moved. Its Amount, times the picture, is the Fluid's Dye; "
        "its Flow X and Flow Y, scaled, are the Fluid's Push. Turn Sensitivity up if little "
        "happens, and Threshold up if the grain of the camera paints on its own.",
        width=440,
    )
    cam = camera(e)
    motion = e.add("motion", 0, 0, controls={"cut": 0.04})
    e.cable(cam[0], cam[1], motion, "picture")
    fluid = e.add("fluid", 0, 0, controls={"dyeFade": 0.5}, options={"detail": "512"})
    e.cable(scaled(e, (motion, "flowx"), 8.0)[0], "output", fluid, "pushx")
    e.cable(scaled(e, (motion, "flowy"), 8.0)[0], "output", fluid, "pushy")
    paint = e.add("mix", 0, 0)
    e.cable(nothing(e), "output", paint, "a")
    e.cable(cam[0], cam[1], paint, "b")
    e.cable(scaled(e, (motion, "amount"), 12.0)[0], "output", paint, "amount")
    e.cable(paint, "output", fluid, "dyeIn")
    show(e, over(e, dimmed(e, cam, 0.8), brighter(e, (fluid, "dye"))))
    return e


def the_room_melts(new):
    e = new("The room melts", "The camera is fed into a Fluid that Motion stirs: it smears where you move and heals where you are still")
    e.note(
        40,
        40,
        CAMERA + " Move in front of it: the picture smears along your movement and heals where "
        "you are still. The camera picture is fed into the Fluid's Dye all the time, lightly, so "
        "the dye always tends back to what the room looks like; Motion's flow, scaled, stirs the "
        "dye away from it, and the result is shown through an Offset by the Fluid's own Flow. "
        "Dye Fade is how fast it heals; Offset's Amount is how far the picture is dragged.",
        width=440,
    )
    cam = camera(e)
    motion = e.add("motion", 0, 0, controls={"cut": 0.04})
    e.cable(cam[0], cam[1], motion, "picture")
    fluid = e.add("fluid", 0, 0, controls={"dyeFade": 1.0, "motionFade": 0.6}, options={"detail": "512"})
    e.cable(scaled(e, (motion, "flowx"), 10.0)[0], "output", fluid, "pushx")
    e.cable(scaled(e, (motion, "flowy"), 10.0)[0], "output", fluid, "pushy")
    feed = e.add("mix", 0, 0, controls={"amount": 1.0})
    e.cable(nothing(e), "output", feed, "a")
    e.cable(cam[0], cam[1], feed, "b")
    e.cable(feed, "output", fluid, "dyeIn")
    smear = e.add("offset", 0, 0, controls={"amount": 0.05})
    e.cable(straight(e, (fluid, "dye"))[0], "output", smear, "input")
    e.cable(fluid, "flowx", smear, "x")
    e.cable(fluid, "flowy", smear, "y")
    show(e, (smear, "output"))
    return e


def light_painting(new):
    e = new("Light painting", "Every bright light is ink, and each one drags its own")
    e.note(
        40,
        40,
        CAMERA + " Hold up one light or several, torches or a phone screen, and move them: the "
        "bright pixels themselves are the ink, in a color that walks round a Cosine Gradient "
        "with time, and Motion of the bright picture is what stirs the Fluid, so each light "
        "drags its own trail and nothing needs to find it. Unlike the Tap's version this takes "
        "any number of lights. If the room is too bright, raise the Threshold; Dye Fade is how "
        "long the ink lasts.",
        width=440,
    )
    master = e.master(0, 0, length=12.0)
    cam = camera(e)
    light = lit(e, cam, cut=0.85, smooth=0.1)
    # The bright picture as a gray picture: what Motion watches.
    gray = e.add("rgba", 0, 0)
    for key in "rgb":
        e.cable(light[0], light[1], gray, key)
    motion = e.add("motion", 0, 0, controls={"cut": 0.05})
    e.cable(gray, "output", motion, "picture")
    fluid = e.add("fluid", 0, 0, controls={"dyeFade": 0.15}, options={"detail": "512"})
    e.cable(scaled(e, (motion, "flowx"), 8.0)[0], "output", fluid, "pushx")
    e.cable(scaled(e, (motion, "flowy"), 8.0)[0], "output", fluid, "pushy")
    e.cable(ink(e, light, master, "cycles", scale=1.0)[0], "output", fluid, "dyeIn")
    show(e, over(e, dimmed(e, cam, 0.85), vivid(e, (fluid, "dye"), 3.0)))
    return e


def kick_bursts(new):
    e = new("Kick bursts", "The Main Input's bass sets off a burst from a ring of points and winds up the swirl")
    e.note(
        40,
        40,
        "Needs no camera. The Main Input plays its test track until you choose another source "
        "under Main Input; any music will do, or the system audio. Each bass event opens an "
        "envelope, and while it is up a Stroke is down on a ring of six points, so every kick "
        "bursts outward from the ring in a color that walks on. The bass level also turns the "
        "Fluid's Swirl up and down. Try the Stroke's Burst, and the ring's Radius.",
        width=440,
    )
    master = e.master(0, 0, length=16.0)
    main = e.add("maininput", 0, 0)
    env = e.add("adsr", 0, 0, controls={"attack": 0.005, "decay": 0.35, "sustain": 0.0, "release": 0.01})
    e.cable(main, "bassEvent", env, "gate")
    ring = e.add("circlepoints", 0, 0, controls={"count": 6.0, "radius": 0.55})
    stroke = e.add("stroke", 0, 0, controls={"radius": 0.1, "burst": 10.0})
    e.cable(ring, "x", stroke, "x")
    e.cable(ring, "y", stroke, "y")
    e.cable(env, "value", stroke, "down")
    swirl = e.add("add", 0, 0, controls={"a": 4.0})
    e.cable(scaled(e, (main, "bass"), 30.0)[0], "output", swirl, "b")
    fluid = e.add("fluid", 0, 0, controls={"dyeFade": 0.4}, options={"detail": "512"})
    e.cable(stroke, "pushx", fluid, "pushx")
    e.cable(stroke, "pushy", fluid, "pushy")
    e.cable(swirl, "output", fluid, "swirl")
    e.cable(ink(e, (stroke, "shape"), master, "cycles", scale=2.0)[0], "output", fluid, "dyeIn")
    show(e, vivid(e, (fluid, "dye"), 5.0), seconds=8.0)
    return e


def cork_on_the_water(new):
    e = new("A cork on the water", "Three corks read the Fluid's flow at their own place and drift with it")
    e.note(
        40,
        40,
        "Needs no camera. Three points on a turning circle keep the water moving. Each cork is "
        "a Sample reading a picture of the water's flow at the cork's own place: it says where "
        "the water would carry the cork next, a Slew eases the cork there, and the cork's new "
        "place is the point the Sample reads next, so numbers read back out of the Fluid walk a "
        "dot across it. Lengthen the Slews' rates to make the corks quicker, or give the Fluid "
        "a Rise to make the water climb.",
        width=440,
    )
    master = e.master(0, 0, length=24.0)
    breathe = e.add("oscillator", 0, 0, controls={"amplitude": 0.3, "offset": 0.5, "speed": 0.37})
    ring = e.add("circlepoints", 0, 0, controls={"count": 3.0})
    e.cable(master, "cycles", ring, "start")
    e.cable(breathe, "output", ring, "radius")
    stroke = e.add("stroke", 0, 0, controls={"radius": 0.12})
    e.cable(ring, "x", stroke, "x")
    e.cable(ring, "y", stroke, "y")
    fluid = e.add("fluid", 0, 0, controls={"dyeFade": 0.7, "motionFade": 0.5}, options={"detail": "512"})
    e.cable(stroke, "pushx", fluid, "pushx")
    e.cable(stroke, "pushy", fluid, "pushy")
    e.cable(ink(e, (stroke, "shape"), stroke, "travel")[0], "output", fluid, "dyeIn")
    # A picture whose red and green are where a point would be a moment later: its own place
    # and the flow times that moment.
    here = e.add("worldcoordinates", 0, 0)
    later_x = e.add("add", 0, 0)
    later_y = e.add("add", 0, 0)
    e.cable(here, "x", later_x, "a")
    e.cable(scaled(e, (fluid, "flowx"), 0.5)[0], "output", later_x, "b")
    e.cable(here, "y", later_y, "a")
    e.cable(scaled(e, (fluid, "flowy"), 0.5)[0], "output", later_y, "b")
    back = (fluid, "dye")
    corks = []
    for (x0, y0), color in zip(((-0.9, 0.3), (0.0, -0.4), (0.8, 0.35)), ("#ffffff", "#ffd24a", "#7de8ff")):
        # The cork's place is the Slew's output plus its start, which is where the Slew's
        # first reading from the Sample lands it.
        shifted_x = e.add("add", 0, 0, controls={"b": -x0})
        shifted_y = e.add("add", 0, 0, controls={"b": -y0})
        e.cable(later_x, "output", shifted_x, "a")
        e.cable(later_y, "output", shifted_y, "a")
        picture = e.add("rgba", 0, 0)
        e.cable(shifted_x, "output", picture, "r")
        e.cable(shifted_y, "output", picture, "g")
        sample = e.add("sample", 0, 0)
        e.cable(picture, "output", sample, "input")
        slew_x = e.add("slew", 0, 0, controls={"rise": 2.0, "fall": 2.0}, options={"shape": "ease"})
        slew_y = e.add("slew", 0, 0, controls={"rise": 2.0, "fall": 2.0}, options={"shape": "ease"})
        e.cable(sample, "r", slew_x, "input")
        e.cable(sample, "g", slew_y, "input")
        at_x = e.add("add", 0, 0, controls={"b": x0})
        at_y = e.add("add", 0, 0, controls={"b": y0})
        e.cable(slew_x, "output", at_x, "a")
        e.cable(slew_y, "output", at_y, "a")
        e.cable(at_x, "output", sample, "x")
        e.cable(at_y, "output", sample, "y")
        dot = e.add("circle", 0, 0, controls={"radius": 0.045, "softness": 0.01, "foreground": color, "background": "#00000000"})
        e.cable(at_x, "output", dot, "centerX")
        e.cable(at_y, "output", dot, "centerY")
        corks.append(dot)
    picture = brighter(e, back, 0.8)
    for dot in corks:
        picture = over(e, picture, (dot, "color"))
    show(e, picture, seconds=10.0)
    return e


def examples(new):
    return [
        push_it_with_a_light(new),
        wave_to_stir(new),
        the_room_melts(new),
        light_painting(new),
        kick_bursts(new),
        cork_on_the_water(new),
    ]
