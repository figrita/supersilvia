# SPDX-License-Identifier: AGPL-3.0-or-later
"""Sound: synths to play from a MIDI keyboard. Each plays a tune of its own until the
first key is struck."""

ORDER = 19
CATEGORY = "Sound"
KIND = "sound"

# As many as a cable of notes has. A chord of the tune has fewer: the rest are LOWEST, which is silent.
VOICES = 16
# A List's numbers are 0 to 1 between its Min and its Max: these make a note of each, exactly.
LOWEST, HIGHEST = 35, 99


def formula(e, text, controls=None, **cables):
    """A Formula, each of `cables` the node and the output its input reads."""
    n = e.add("formula", 0, 0, controls, values={"formula": {"Formula": text}})
    for into, (node, out) in cables.items():
        e.cable(node, out, n, into)
    return n


def played(e, chords, rhythm, bar_seconds):
    """A keyboard and a tune: the Formula whose Output is each voice's note and whose Out 2 is its
    velocity, and what presses the voices, the tune's first, so that it lets go before a key goes down.
    A chord is a note a voice, and comes a bar after the one before; `rhythm` is a bar of sixteen steps, 1 the step it is struck at."""
    assert all(len(chord) <= VOICES and min(chord) > LOWEST for chord in chords)
    chords = [chord + [LOWEST] * (VOICES - len(chord)) for chord in chords]
    keyboard = e.add("notes", 0, 0)
    keys = e.add("notestogates", 0, 0)
    e.cable(keyboard, "notes", keys, "notes")
    hardest = e.add("reduce", 0, 0, options={"mode": "max"})
    e.cable(keys, "velocity", hardest, "list")
    # A leap back, to where no step begins, lets go of the tune at once, ahead of the key that is struck.
    gear = e.master(0, 0, length=bar_seconds)
    bars = formula(e, "// stops as a key is struck\nif(a > 0, -0.49, b)\n", a=(hardest, "value"), b=(gear, "cycles"))
    steps = e.add(
        "stepsequencer",
        0,
        0,
        {"gateLength": 0.9},
        values={"pattern": {"Cells": [rhythm, "x" + "." * 15, "." * 16, "." * 16]}},
    )
    e.cable(bars, "output", steps, "clock")
    bar = e.add("counter", 0, 0, {"step": VOICES, "min": 0, "max": VOICES * len(chords)}, {"ends": "wrap"})
    e.cable(steps, "lane2", bar, "increment")
    # The first bar counts one up, so the first chord is second in the list.
    notes = [note for chord in chords[-1:] + chords[:-1] for note in chord]
    tune = e.add(
        "list",
        0,
        0,
        {"count": len(notes), "min": LOWEST, "max": HIGHEST},
        values={"values": {"Numbers": [(note - LOWEST) / (HIGHEST - LOWEST) for note in notes]}},
    )
    chord = e.add("slice", 0, 0, {"count": VOICES})
    e.cable(tune, "list", chord, "list")
    e.cable(bar, "value", chord, "start")
    which = formula(
        e,
        f"// the tune until a key is struck\nout2 = if(d > 0, c, 0.7 * step({LOWEST}.5, b))\nif(d > 0, a, b)\n",
        a=(keys, "note"),
        b=(chord, "output"),
        c=(keys, "velocity"),
        d=(hardest, "value"),
    )
    return which, [(steps, "lane1"), (keys, "gate")]


def envelope(e, gates, attack, decay, sustain, release):
    n = e.add("envelope", 0, 0, {"attack": attack, "decay": decay, "sustain": sustain, "release": release})
    for node, out in gates:
        e.cable(node, out, n, "gate")
    return n


def analog(new):
    e = new("Analog synth", "Three Tones, a ladder filter and a glide, playing chords")
    e.note(
        0,
        0,
        "A synth, playing a tune. Turn a keyboard on in the MIDI window and strike a key: "
        "the tune stops and the synth is yours.\n"
        "\n"
        "Glide: Rise and Fall of the Slew. Lower is slower, 1000 is none.\n"
        "Tones: Octave and Cents in the Formula before each, and its Level is how much of it there is. "
        "Hiss is the noise.\n"
        "Filter: Cutoff and Key tracking are in one Formula, Sweep, how far the Envelope opens it, in the "
        "next. Resonance is on the Filter.\n"
        "Envelopes: from the left and down, the first opens the Filter and the second is how loud a "
        "note is.\n"
        "Volume: in the last Formula. Length on the Master Gear is how long a bar of the tune is.",
        width=420,
    )
    which, gates = played(
        e,
        [
            [45, 52, 57, 60, 64, 67, 71, 76],
            [41, 53, 57, 60, 64, 67, 72, 76],
            [40, 52, 55, 60, 62, 67, 72, 79],
            [43, 50, 55, 59, 62, 69, 74, 79],
        ],
        "x---------..x-..",
        4.0,
    )
    glide = e.add("slew", 0, 0, {"rise": 12, "fall": 12}, {"shape": "ease"})
    e.cable(which, "output", glide, "input")

    tones = {}
    for number, (key, waveform, octave, cents, level) in enumerate([
        ("a", "saw", 0, -4, 0.3),
        ("b", "saw", 0, 5, 0.3),
        ("c", "square", -1, 0, 0.2),
    ], 1):
        pitch = formula(
            e,
            f"// Tone {number}\noctave = b\ncents = c\nhz(a + 12 * octave + cents / 100)\n",
            {"b": octave, "c": cents},
            a=(glide, "output"),
        )
        tones[key] = (e.add("tone", 0, 0, {"level": level}, {"waveform": waveform}), "sound")
        e.cable(pitch, "output", tones[key][0], "pitch")
    hiss = e.add("hiss", 0, 0, {"level": 0.02}, {"type": "pink"})
    mixer = formula(e, "// three Tones and the Hiss\na + b + c + d\n", **tones, d=(hiss, "sound"))

    sweeps = envelope(e, gates, 0.01, 0.9, 0.25, 0.6)
    base = formula(
        e,
        "cutoff = b\ntracking = c\ncutoff + tracking * (a - 60)\n",
        {"b": 58, "c": 0.5},
        a=(glide, "output"),
    )
    cutoff = formula(
        e,
        "sweep = c\nhz(b + sweep * a * (0.4 + 0.6 * d))\n",
        {"c": 40},
        a=(sweeps, "sound"),
        b=(base, "output"),
        d=(which, "out2"),
    )
    ladder = e.add("filter", 0, 0, {"resonance": 2.5}, {"mode": "ladder"})
    e.cable(mixer, "output", ladder, "input")
    e.cable(cutoff, "output", ladder, "cutoff")

    loud = envelope(e, gates, 0.01, 0.6, 0.75, 0.5)
    amp = formula(
        e,
        "volume = d\na * b * c * volume\n",
        {"d": 1.0},
        a=(ladder, "sound"),
        b=(loud, "sound"),
        c=(which, "out2"),
    )
    end = e.add("soundout", 0, 0, {"level": 0.25})
    e.cable(amp, "output", end, "left")
    return e


def fm(new):
    e = new("FM electric piano", "Four sines that bend each other, brighter the harder a key is struck")
    e.note(
        0,
        0,
        "A synth, playing a tune. Turn a keyboard on in the MIDI window and strike a key: "
        "the tune stops and the synth is yours.\n"
        "\n"
        "There are four Tones, all sines. 1 bends 2 and 3 bends 4, by the Phase, and 2 and 4 are what you "
        "hear. A harder key bends more, so it is brighter.\n"
        "\n"
        "Ratio, in the Formula before a Tone: its pitch, in times that of the key. Try 2, 3 or 7 for "
        "Tone 1, and 3.5 for a bell.\n"
        "Depth: how far 1 and 3 bend, in turns. Level: how loud 2 and 4 are.\n"
        "Envelopes: of Tones 1, 2, 3 and 4, from the left and down. Decay is how long it rings.\n"
        "Feedback: Tone 1 also bends itself. More is rougher.",
        width=420,
    )
    which, gates = played(
        e,
        [
            [38, 50, 57, 60, 64, 65, 69, 76],
            [43, 50, 55, 59, 64, 65, 69, 74],
            [36, 48, 55, 59, 62, 64, 67, 74],
            [45, 52, 55, 61, 64, 67, 70, 77],
        ],
        "x-----x-..x-..x-",
        4.0,
    )
    pitch = formula(e, "hz(a)\n", a=(which, "output"))

    def operator(number, ratio, name, amount, times, onto=None):
        """A sine: its number in the note, its Ratio, how far its Envelope takes it, and what bends it."""
        hertz = formula(e, f"// Tone {number}\nratio = b\na * ratio\n", {"b": ratio}, a=(pitch, "output"))
        shape = envelope(e, gates, *times)
        level = formula(
            e, f"// Tone {number}\n{name} = b\na * c * {name}\n", {"b": amount}, a=(shape, "sound"), c=(which, "out2")
        )
        tone = e.add("tone", 0, 0, options={"waveform": "sine"})
        e.cable(hertz, "output", tone, "pitch")
        e.cable(level, "output", tone, "level")
        if onto is not None:
            e.cable(onto, "sound", tone, "phase")
        return tone

    tine = operator(1, 14, "depth", 0.12, (0.002, 0.35, 0.0, 0.2))
    before = e.add("lastframe", 0, 0)
    e.cable(tine, "sound", before, "input")
    # The Tone is heard at its own Level, so its feedback dies away with it.
    again = formula(e, "// Tone 1 into itself\nfeedback = b\na * feedback\n", {"b": 0.5}, a=(before, "output"))
    e.cable(again, "output", tine, "phase")
    bell = operator(2, 1, "level", 0.35, (0.002, 2.2, 0.0, 0.35), tine)
    body = operator(3, 1, "depth", 0.32, (0.002, 1.6, 0.08, 0.3))
    warm = operator(4, 1, "level", 0.55, (0.002, 3.0, 0.0, 0.35), body)

    mix = formula(e, "volume = c\n(a + b) * volume\n", {"c": 1.0}, a=(bell, "sound"), b=(warm, "sound"))
    end = e.add("soundout", 0, 0, {"level": 0.22})
    e.cable(mix, "output", end, "left")
    return e


def examples(new):
    return [analog(new), fm(new)]
