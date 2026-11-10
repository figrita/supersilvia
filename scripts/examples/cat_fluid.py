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


def examples(new):
    return (
        [stir_with_the_mouse(new), drift(new)]
        + camera_examples(new)
        + looks(new)
        + particled(new)
    )
