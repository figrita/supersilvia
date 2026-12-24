# SPDX-License-Identifier: AGPL-3.0-or-later
"""A timeline for the Example Library, written as the app saves one: clips on rows, in seconds
here and in frames there, with numbers that rise in the order the clips are made."""

FPS = 30

# Knobs that are what a new clip has, which a save leaves out.
PLAIN = {"x": 0.0, "y": 0.0, "scale": 1.0, "turn": 0.0, "opacity": 1.0, "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0, "round": 0.0, "feather": 0.0}


def ink(color, alpha=1.0):
    """`#rrggbb` with how opaque it is."""
    return f"{color.lower()}{round(alpha * 255):02x}"


DISPLAY = {"font": "Red Hat Display"}
SHADOW = [26, ink("#000000", 176 / 255)]

# The looks words are in here, as the app's own tiles put them on (`timeline::words::Look`), which
# `tests/examples.rs` holds them to.
LOOKS = {
    "Clean": DISPLAY | {"weight": "heavy", "shadow": SHADOW},
    "Yellow": DISPLAY | {"weight": "heavy", "capitals": True, "ink": "#ffd60aff", "outline": [10, "#000000ff"]},
    "Word color": DISPLAY | {"weight": "heavy", "capitals": True, "outline": [10, "#000000ff"], "lit": "#ffd60aff"},
    "Word box": DISPLAY | {"weight": "heavy", "capitals": True, "shadow": SHADOW, "lit": "#6d3bf5ff", "boxed": True},
    "Dark label": DISPLAY | {"weight": "bold", "ground": "#101014ff", "hugs": True},
    "Poster": {"font": "Noto Sans Condensed Black", "weight": "heavy", "capitals": True, "shadow": SHADOW},
    "Subtitle": DISPLAY | {"weight": "bold", "outline": [8, "#000000ff"], "shadow": [20, "#00000080"]},
}


def style(look="Clean", size=104, align="center"):
    """How words are set: in one of the looks, this large and even on this side."""
    return {"size": size, "align": align, "ink": "#ffffffff"} | LOOKS[look]


def words(text, look="Clean", size=104):
    return {"text": {"text": text, "style": style(look, size)}}


def color(first, to=None, turn=None):
    """One color, or a gradient from it `to` another: down the frame, or `turn` turns
    counter-clockwise from the right."""
    made = {"color": ink(first)}
    if to:
        made["to"] = ink(to)
    if turn is not None:
        made["turn"] = round(turn * 1000)
    return {"color": made}


def patch(output):
    """A patch, live, by its Output."""
    return {"output": output}


class Film:
    def __init__(self, frame=(1920, 1080), looping=True):
        self.frame = list(frame)
        self.looping = looping
        self.rows = []
        self.marks = []
        self.used = 0

    def next(self):
        self.used += 1
        return self.used

    def row(self, kind="picture", name=None, captions=None):
        """A row in front of the ones made before it. `captions` is how all of it is set."""
        made = {"id": self.next(), "kind": kind}
        if name:
            made["name"] = name
        made["clips"] = []
        if captions:
            made["captions"] = captions
        self.rows.insert(0, made)
        return made

    def clip(self, row, source, start, end, fade=(0, 0), comes=None, goes=None, enter=None, blend=None, fit=None, keys=None, **knobs):
        """`source` on `row` from `start` to `end`, in seconds, as are the fades and the keys:
        `keys` is a knob's, each its second, its value and, where it is not smooth, its ease."""
        frames = lambda seconds: round(seconds * FPS)  # noqa: E731
        made = {"id": self.next(), "source": source, "start": frames(start), "length": frames(end) - frames(start)}
        if any(fade):
            made["fade"] = [frames(f) for f in fade]
        for key, value in {"comes": comes, "goes": goes, "enter": enter, "blend": blend, "fit": fit}.items():
            if value:
                made[key] = value
        assert all(k in PLAIN for k in knobs), f"no such number among {sorted(knobs)}"
        set_away = {k: float(v) for k, v in knobs.items() if v != PLAIN[k]}
        if set_away:
            made["knobs"] = set_away
        if keys:
            made["curves"] = {}
            for knob, moments in keys.items():
                assert knob in PLAIN, f"no number {knob}"
                made["curves"][knob] = [
                    {"at": frames(at), "value": float(value)} | ({"ease": ease[0]} if ease else {})
                    for at, value, *ease in moments
                ]
        row["clips"].append(made)
        row["clips"].sort(key=lambda c: c["start"])
        return made

    def mark(self, at, name):
        self.marks.append({"at": round(at * FPS), "name": name})

    def value(self):
        made = {"frame": self.frame, "fps": str(FPS), "rows": self.rows}
        if self.marks:
            made["marks"] = self.marks
        if self.looping:
            made["looping"] = True
        made["used"] = self.used
        return {"clips": {"Timeline": made}}
