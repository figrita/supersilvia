# SPDX-License-Identifier: AGPL-3.0-or-later
"""Fluid: a Fluid stirred and dyed by a Stroke, the brush that turns moving points into the push
and the shape a fluid takes. The mouse is one point; three points on a turning circle are a
stir that needs no hand."""

from fluid_camera import examples as camera_examples
from fluid_looks import examples as looks
from fluid_particles import examples as particled

ORDER = 17
CATEGORY = "Fluid"


def dye_from(e, stroke):
    """A color for the dye walking a Cosine Gradient as the stroke travels, laid where the
    stroke's shape is: the Mix of nothing and the color by Shape, whose alpha is the density."""
    walk = e.add("multiply", 0, 0, controls={"b": 0.3})
    e.cable(stroke, "travel", walk, "a")
    grad = e.add("cosinegradient", 0, 0)
    e.cable(walk, "output", grad, "t")
    nothing = e.add("color", 0, 0, controls={"color": "#00000000"})
    lay = e.add("mix", 0, 0)
    e.cable(nothing, "output", lay, "a")
    e.cable(grad, "output", lay, "b")
    e.cable(stroke, "shape", lay, "amount")
    return lay


def stirred(e, stroke):
    """The Fluid the stroke pushes and dyes, shown."""
    # A slower fade than the node's own, so the ink a stroke lays builds up over black.
    fluid = e.add("fluid", 0, 0, controls={"dyeFade": 0.2})
    e.cable(stroke, "pushx", fluid, "pushx")
    e.cable(stroke, "pushy", fluid, "pushy")
    e.cable(dye_from(e, stroke), "output", fluid, "dyeIn")
    e.cable(fluid, "dye", e.output(0, 0), "input")
    return fluid


def stir_with_the_mouse(new):
    e = new("Stir with the mouse", "Mouse Input into a Stroke into a Fluid: drag to stir in ink")
    e.note(
        40,
        40,
        "Pop the Output out into a window of its own and drag across it with the left button "
        "held. Mouse Input says where the pointer is over that picture, Stroke turns each "
        "tick's movement into a soft line and a push along it, and the Fluid carries the ink "
        "the line lays. The color walks round a Cosine Gradient as the stroke travels. A press "
        "bursts outward; Swirl keeps the eddies spinning and Dye Fade is how long the ink "
        "stays.",
    )
    mouse = e.add("mouseinput", 0, 0)
    stroke = e.add("stroke", 0, 0)
    e.cable(mouse, "x", stroke, "x")
    e.cable(mouse, "y", stroke, "y")
    e.cable(mouse, "leftButton", stroke, "down")
    stirred(e, stroke)
    return e


def drift(new):
    e = new("Drift", "Three points on a turning circle stir the fluid with no hand on it")
    e.note(
        40,
        40,
        "Circle Points lays three points round a circle; the gear turns the circle once every "
        "six seconds and the oscillator breathes its radius in and out, so the three points "
        "trace loops through the frame. Stroke reads them as three brushes, always down, and "
        "the Fluid is stirred by all three. Try more points, or Rise on the Fluid for smoke.",
    )
    master = e.master(0, 0, length=6.0)
    breathe = e.add("oscillator", 0, 0, controls={"amplitude": 0.3, "offset": 0.5, "speed": 0.37})
    ring = e.add("circlepoints", 0, 0, controls={"count": 3.0})
    e.cable(master, "cycles", ring, "start")
    e.cable(breathe, "output", ring, "radius")
    stroke = e.add("stroke", 0, 0, controls={"radius": 0.16})
    e.cable(ring, "x", stroke, "x")
    e.cable(ring, "y", stroke, "y")
    stirred(e, stroke)
    return e


def scaled(e, src, key, by):
    """`src.key` times `by`."""
    m = e.add("multiply", 0, 0, controls={"b": by})
    e.cable(src, key, m, "a")
    return m


def play_with_a_pad(new):
    e = new("Play it with a pad", "A game controller steers a brush through the fluid")
    e.note(
        40,
        40,
        "Plug in a game controller. The left stick moves the brush around the frame: where the "
        "stick points, the brush goes, and letting go springs it back to the middle with a "
        "splash. With the stick at rest the brush still circles slowly, so the fluid never "
        "stops. The right trigger widens the brush. Squeeze the left trigger all the way to "
        "lift the brush, and let go to burst it back down. The right stick left and right "
        "walks the ink's color, up and down makes the ink rise or sink like smoke. A (Cross) "
        "clears the fluid.",
        width=420,
    )
    master = e.master(0, 0, length=8.0)
    pad = e.add("gamepad", 0, 0)
    # The brush circles a centre the left stick moves: a position, not a speed, so it is
    # where the thumb says and comes home when let go.
    ring = e.add("circlepoints", 0, 0, controls={"count": 1.0, "radius": 0.25})
    e.cable(master, "cycles", ring, "start")
    e.cable(scaled(e, pad, "leftStickX", 1.4), "output", ring, "centerX")
    e.cable(scaled(e, pad, "leftStickY", 0.7), "output", ring, "centerY")
    stroke = e.add("stroke", 0, 0, controls={"burst": 4.0})
    e.cable(ring, "x", stroke, "x")
    e.cable(ring, "y", stroke, "y")
    # Down until the left trigger is all the way in; the burst comes on the release.
    lift = e.add("subtract", 0, 0, controls={"a": 1.0})
    e.cable(pad, "leftTrigger", lift, "b")
    e.cable(lift, "output", stroke, "down")
    wide = e.add("add", 0, 0, controls={"b": 0.1})
    e.cable(scaled(e, pad, "rightTrigger", 0.3), "output", wide, "a")
    e.cable(wide, "output", stroke, "radius")
    # The ink's color walks as the brush travels and as the right stick turns it.
    walk = e.add("add", 0, 0)
    e.cable(scaled(e, stroke, "travel", 0.3), "output", walk, "a")
    e.cable(scaled(e, pad, "rightStickX", 0.5), "output", walk, "b")
    grad = e.add("cosinegradient", 0, 0)
    e.cable(walk, "output", grad, "t")
    nothing = e.add("color", 0, 0, controls={"color": "#00000000"})
    lay = e.add("mix", 0, 0)
    e.cable(nothing, "output", lay, "a")
    e.cable(grad, "output", lay, "b")
    e.cable(stroke, "shape", lay, "amount")
    fluid = e.add("fluid", 0, 0, controls={"dyeFade": 0.3})
    e.cable(stroke, "pushx", fluid, "pushx")
    e.cable(stroke, "pushy", fluid, "pushy")
    e.cable(lay, "output", fluid, "dyeIn")
    e.cable(scaled(e, pad, "rightStickY", 80.0), "output", fluid, "rise")
    e.cable(pad, "buttonA", fluid, "clear")
    e.cable(fluid, "dye", e.output(0, 0), "input")
    return e


def examples(new):
    return (
        [stir_with_the_mouse(new), drift(new), play_with_a_pad(new)]
        + camera_examples(new)
        + looks(new)
        + particled(new)
    )
