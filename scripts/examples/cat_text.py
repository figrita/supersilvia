# SPDX-License-Identifier: AGPL-3.0-or-later
"""Text and drawing: words as a picture, letters as a solid, a canvas to paint on, and the
note that says what a patch is for."""

from ast_common import SUNSET, notes_under
from lib import LARGE

ORDER = 13
CATEGORY = "Text and drawing"


def words(e, text, size, font="Georgia", weight="bold", fit=False, **controls):
    options = {"font": font, "size": str(size), "weight": weight}
    if fit:
        options["fit"] = "on"
    return e.add(
        "text",
        0,
        0,
        controls=controls,
        options=options,
        values={"words": {"Text": text}},
    )


def basics(new):
    e = new("Words as a stencil", "The Text node's Ink as a mask: letters as windows onto moving color")
    e.note(
        40,
        40,
        "Type into the Text node's box; a new line is a new line on screen, and Font, Size and "
        "Align are its menus. Besides its colored picture, Text has Ink: white letters on "
        "black, the shape of the words alone. Here Ink, read as a number, mixes a dim copy of "
        "a drifting palette into a bright one, so the letters are windows. Try another word, "
        "or Ink into a Blur first for soft edges.",
    )
    master = e.master(0, 0, length=8.0)
    noise = e.add("fractal", 0, 0, controls={"scale": 1.6, "contrast": 1.3}, options={"repeat": "1"})
    e.cable(master, "cycles", noise, "clock")
    grad = e.add("cosinegradient", 0, 0, controls=SUNSET)
    e.cable(noise, "value", grad, "t")
    dim = e.add("colorshift", 0, 0, controls={"value": 0.22, "saturation": 0.7})
    e.cable(grad, "output", dim, "input")
    t = words(e, "look\nthrough", 250, font="Impact", weight="normal")
    ink = e.add("luminosity", 0, 0)
    e.cable(t, "ink", ink, "input")
    window = e.add("mix", 0, 0)
    e.cable(dim, "output", window, "a")
    e.cable(grad, "output", window, "b")
    e.cable(ink, "output", window, "amount")
    e.cable(window, "output", e.output(0, 0), "input")
    return e


def trails(new):
    e = new("Words leaving trails", "A turning word, and the Output's last frame zoomed and fading under it")
    e.note(
        40,
        40,
        "The word turns back and forth on an Oscillator through Rotate, over a clear "
        "background. Under it is the Output's own last frame, zoomed in a little and dimmed "
        "with a hue step, so every frame leaves an echo that grows outward and changes color. "
        "Try the Zoom below 1 to pull the echoes inward, or Value nearer 1 for longer trails.",
    )
    master = e.master(0, 0, length=4.0)
    t = words(e, "echo", 230, font="Impact", weight="normal", textColor="#ffffff", backgroundColor="#00000000")
    swing = e.sway(0, 0, master, amplitude=0.06, offset=0.0)
    turn = e.add("rotate", 0, 0)
    e.cable(t, "output", turn, "input")
    e.cable(swing, "output", turn, "angle")
    out = e.output(0, 0)
    grow = e.add("zoom", 0, 0, controls={"zoom": 1.03})
    e.cable(out, "frame", grow, "input")
    fade = e.add("colorshift", 0, 0, controls={"hue": 0.025, "value": 0.93})
    e.cable(grow, "output", fade, "input")
    seed = e.add("colorize", 0, 0, controls={"tint": "#ff6a3d", "amount": 1.0, "preserveLuminance": 0.0})
    e.cable(turn, "output", seed, "input")
    layer = e.add("layerblend", 0, 0, options={"blend_mode": "normal"})
    e.cable(fade, "output", layer, "background")
    e.cable(seed, "output", layer, "foreground")
    e.cable(layer, "output", out, "input")
    return e


def extruded(new):
    e = new("Letters in three dimensions", "A blurred word pushed out into a solid and turned under a light")
    e.note(
        40,
        40,
        "Extrude pushes a picture out into a slab: solid where its brightness is over "
        "Threshold, Depth deep. The Blur softens the letters' edges first, which is what lets a "
        "low Steepness draw them smooth and fast — take it out and the edges tear. An Output draws the soft word "
        "once and Extrude takes its Frame, since it reads its picture many times a pixel. Threshold is "
        "0.25 so the letters come out full. Try Depth and Bevel, or type another word.",
    )
    master = e.master(0, 0, length=8.0)
    t = words(e, "SOLID", 420, font="Impact", weight="normal", textColor="#ffffff", backgroundColor="#000000")
    soft = e.add("blur", 0, 0, controls={"blurX": 5.0, "blurY": 5.0}, options={"size": "7x7"})
    e.cable(t, "output", soft, "input")
    letters = e.shape(
        "extrude",
        0,
        0,
        scale=2.2,
        depth=0.6,
        threshold=0.25,
        steepness=8.0,
        bevel=0.04,
        color="#f0a35e",
    )
    drawn = e.output(0, 0)
    e.cable(soft, "output", drawn, "input")
    e.cable(drawn, "frame", letters, "profile")
    e.show(0, 0, letters, master, (0.06, 0.03), resolution=LARGE, controls={"distance": 6.0, "tilt": 0.06, "light": 0.2})
    return e


def drawing(new):
    e = new("Draw with symmetry", "A drawing canvas that mirrors every stroke six ways, over its guide lines")
    e.note(
        40,
        40,
        "Paint on the Drawing Canvas node with the mouse. Symmetry is on 6-Fold, so every "
        "stroke comes back six times round the middle; the faint spokes behind are where the "
        "copies meet, drawn by Stripes bent round by Polar Coordinates. B, E, L, R, C and F "
        "pick pen, eraser, line, rectangle, circle and fill, and [ ] the size. Try Symmetry "
        "on HV Mirror for a plain four-way mirror, and press Clear to start again.",
    )
    canvas = e.add(
        "drawingcanvas",
        0,
        0,
        controls={"brushSize": 6.0, "brushColor": "#7af7ff", "backgroundColor": "#00000000"},
        options={"symmetry": "r6", "canvas_res": "1024x1024", "wrap": "clamp"},
    )
    lines = e.add(
        "stripes",
        0,
        0,
        controls={"frequency": 3.0, "phase": 0.03, "rotation": 0.0, "color1": "#5a4690", "color2": "#0c0817", "smoothing": 0.01},
    )
    spokes = e.add("polarcoords", 0, 0, options={"mode": "to_polar"})
    e.cable(lines, "output", spokes, "input")
    layer = e.add("layerblend", 0, 0, options={"blend_mode": "normal"})
    e.cable(spokes, "output", layer, "background")
    e.cable(canvas, "output", layer, "foreground")
    glow = e.add("bloom", 0, 0, controls={"threshold": 0.5, "intensity": 0.9, "radius": 0.02})
    e.cable(layer, "output", glow, "input")
    e.cable(glow, "color", e.output(0, 0), "input")
    return e


def lines(new):
    e = new("Words one line at a time", "A counter steps through typed lines, and long ones shrink to fit")
    e.note(
        40,
        40,
        "Type lines into Pick Line; its Index says which one goes to the Text node. Here a "
        "two-second Master Gear steps a Counter, which steps the Index, so the words change on "
        "every turn. Cable a key or a pad into the Counter's Increment to step them by hand. Shrink "
        "to fit is on in the Text node, so the long line is drawn smaller rather than cut off.",
    )
    turn = e.master(0, 0, length=2.0)
    count = e.add("counter", 0, 0, controls={"step": 1.0, "min": 0.0, "max": 4.0}, options={"ends": "wrap"})
    e.cable(turn, "trigger", count, "increment")
    pick = e.add(
        "pickline",
        0,
        0,
        values={"lines": {"Text": "one light\nin the window\nand the whole street leaning in to look\nthen dark"}},
    )
    e.cable(count, "value", pick, "index")
    t = words(e, "", 190, font="Impact", weight="normal", fit=True, textColor="#ffd9a0", backgroundColor="#1b1030")
    e.cable(pick, "text", t, "words")
    e.cable(t, "output", e.output(0, 0, duration=8.0), "input")
    return e


def number(new):
    e = new("A number in words", "Format writes a changing number into a line of text")
    e.note(
        40,
        40,
        "Format's Template is the text, with {a} where its A goes. A colon says how the number is "
        "written: {a:00} is always two digits and {a:0.0} always one decimal, so the words stay put "
        "while it counts. Here A is the gear's own turn from 0 to 1 and B is that turn as a "
        "percentage. To make one, let a number's cable go on a Text node's box and choose Format.",
    )
    master = e.master(0, 0, length=4.0)
    percent = e.add("reframerange", 0, 0, controls={"inMin": 0.0, "inMax": 1.0, "outMin": 0.0, "outMax": 100.0})
    e.cable(master, "wrapped", percent, "input")
    said = e.add("format", 0, 0, values={"template": {"Text": "turn {a:0.00}\n{b:00} percent"}})
    e.cable(master, "wrapped", said, "a")
    e.cable(percent, "output", said, "b")
    t = words(e, "", 130, font="Monospace", weight="bold", textColor="#8ff0c8", backgroundColor="#0c1a24")
    e.cable(said, "text", t, "words")
    e.cable(t, "output", e.output(0, 0), "input")
    return e


def notes(new):
    e = new("Notes explain a patch", "A small patch with a note for every node saying what it does")
    e.note(
        40,
        40,
        "A Note connects to nothing and changes nothing: it is words on the canvas, saved with "
        "the patch, for whoever opens it next — you included. Add one from the library like any "
        "node, type into it, and drag its edge to widen it. Arranging puts notes first, so here "
        "the one for each node follows this one, in the order the picture flows.",
    )
    master = e.master(0, 0, length=8.0)
    noise = e.add("perlin", 0, 0, controls={"scale": 2.5, "contrast": 1.4}, options={"repeat": "1"})
    e.cable(master, "cycles", noise, "clock")
    grad = e.add("cosinegradient", 0, 0, controls=SUNSET)
    e.cable(noise, "value", grad, "t")
    kal = e.add("kaleidoscope", 0, 0, controls={"segments": 8.0})
    e.cable(grad, "output", kal, "input")
    out = e.output(0, 0)
    e.cable(kal, "output", out, "input")
    notes_under(
        e,
        {
            master: "Master Gear: the clock, one turn every eight seconds, so the noise comes back where it started.",
            noise: "Perlin Noise: walks one circle a turn of the gear. Its Value is a number per pixel.",
            grad: "Cosine Gradient: turns that number into a color, one cosine wave per channel.",
            kal: "Kaleidoscope: folds the picture into eight mirrored wedges.",
            out: "Output: draws whatever reaches its Input, and renders it to a file.",
        },
    )
    return e


def examples(new):
    return [
        basics(new),
        lines(new),
        number(new),
        trails(new),
        extruded(new),
        drawing(new),
        notes(new),
    ]
