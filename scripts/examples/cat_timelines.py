# SPDX-License-Identifier: AGPL-3.0-or-later
"""Timelines: finished videos, cut from clips. An example names no file, so these are made of
words and colors, and what a timeline can do to those it does to a video. There is no canvas for a
note to stand on: the words on the picture say what to try."""

from cat_generators import fractal_noise, julia, sunflower, tunnel
from film import Film, color, patch, style, words
from sculpt_looks import neon

ORDER = 18
CATEGORY = "Timelines"
KIND = "timeline"

NIGHT, VIOLET = "#141b4d", "#7b2ff7"
CORAL, PINK = "#ff7a45", "#d9246c"
TEAL, DEEP = "#0fb5a6", "#0a3d62"
COAL, PLUM = "#17131f", "#4a2545"
SAND, SUN = "#fff4e0", "#ffb52e"


def moving_words(new):
    e = new("Words and colors", "Words that come and go over plain colors, and what to try on them")
    film = Film()
    back = film.row(name="Colors")
    third, second, front = film.row(), film.row(), film.row(name="Words")
    lines = film.row(name="Captions", captions=style(size=52, outline=(5, "#000000"), lit="#ffd60a"))

    film.clip(back, color(NIGHT, VIOLET, 0.12), 0.0, 3.4)
    film.clip(front, words("A timeline", size=230), 0.3, 3.1, fade=(0.5, 0.3), comes="pop", goes="zoom", y=0.12)
    film.clip(lines, words("Press Space to play and to stop"), 0.4, 3.0, y=-0.76)

    film.clip(back, color(CORAL, PINK, 0.1), 2.9, 6.6, enter="push_left")
    film.clip(third, color("#1c0f1f"), 3.4, 6.3, fade=(0.5, 0.3), comes="slide_right", goes="slide_left", opacity=0.55, top=0.36, bottom=0.36)
    film.clip(front, words("Everything is a clip", size=150), 3.7, 6.3, fade=(0.4, 0.3), comes="slide_left", goes="fade")
    film.clip(lines, words("Drag one, or drag its end"), 3.6, 6.2, y=-0.76)

    film.clip(back, color(TEAL, DEEP, 0.3), 6.1, 9.9, enter="radial_wipe")
    for i, (row, word, x) in enumerate([(third, "In,", -1.32), (second, "over", -0.45), (front, "and out", 0.87)]):
        film.clip(row, words(word, size=190), 6.6 + 0.35 * i, 9.5, fade=(0.45, 0.4), comes="rise", goes="slide_down", x=x)
    film.clip(lines, words("Choose how under In and Out"), 6.6, 9.4, y=-0.76)

    film.clip(back, color(COAL, PLUM, 0.2), 9.4, 13.2, enter="through")
    film.clip(
        front,
        words("Keys", size=260, color=SUN),
        9.9,
        12.9,
        fade=(0.3, 0.3),
        keys={
            "scale": [(0.0, 0.4), (1.0, 1.0), (2.2, 1.0), (3.0, 1.5)],
            "turn": [(0.0, -0.08), (1.0, 0.0), (2.2, 0.0), (3.0, 0.06)],
            "x": [(0.0, -0.9), (1.0, 0.0)],
        },
    )
    film.clip(lines, words("The diamond beside a number moves it"), 9.9, 12.8, y=-0.76)

    film.clip(back, color(SAND), 12.7, 16.0, enter="vertical_wipe")
    film.clip(front, words("Now bring a video", size=170, color="#221a2e"), 13.2, 16.0, fade=(0.4, 0.4), comes="rise", y=0.05)
    film.clip(lines, words("Drop one here from Media"), 13.2, 15.8, y=-0.76)

    film.mark(0.0, "Start")
    film.mark(9.65, "Keys")
    e.add("timeline", 50, 8, values=film.value())
    return e


def video(new):
    """What makes a patch, where `new` makes a timeline."""
    return lambda title, blurb, kind="video": new(title, blurb, kind)


def film_of_patches(new):
    e = new("A film of patches", "Five patches cut together, each drawn live as the film plays")
    noise, flight, melt, seeds = (e.bring(made(video(new))) for made in (fractal_noise, tunnel, julia, sunflower))
    cage = e.bring(neon(lambda title, blurb: new(title, blurb, "solids")))
    film = Film()
    back = film.row(name="Patches")
    over = film.row(name="Over them")
    front = film.row(name="Words")
    lines = film.row(name="Captions", captions=style(size=52, outline=(5, "#000000"), lit="#ffd60a"))

    film.clip(back, patch(noise), 0.0, 4.3, fade=(0.6, 0), opacity=0.8)
    film.clip(front, words("A film of patches", size=170, outline=(14, "#0b0f2a")), 0.8, 3.7, fade=(0.6, 0.4), comes="rise", goes="zoom")
    film.clip(lines, words("No video was used in this film"), 0.9, 3.7, y=-0.76)

    film.clip(back, patch(flight), 3.8, 8.3, enter="through")
    film.clip(lines, words("Every purple clip is a patch, drawn as it plays"), 4.5, 7.9, y=-0.76)

    film.clip(back, patch(melt), 7.8, 12.5, enter="radial_wipe")
    film.clip(lines, words("Double-click one, turn a knob and come back"), 8.5, 12.0, y=-0.76)

    film.clip(back, patch(noise), 12.0, 16.5, enter="push_left", opacity=0.45)
    film.clip(over, patch(cage), 12.6, 16.1, fade=(0.5, 0.4), comes="pop", goes="spin", blend="screen", keys={"scale": [(0.0, 0.8), (3.5, 1.15)]})
    film.clip(lines, words("They go over each other like any picture"), 12.7, 15.9, y=-0.76)

    film.clip(back, patch(seeds), 16.0, 20.0, fade=(0, 0.8), enter="cover_up")
    film.clip(front, words("Yours next", size=200, outline=(14, "#120b24")), 16.9, 19.8, fade=(0.4, 0.6), comes="pop", goes="fade")

    for at, name in [(4.05, "Flight"), (8.05, "Melt"), (12.25, "Cage"), (16.25, "Seeds")]:
        film.mark(at, name)
    e.add("timeline", 50, 8, values=film.value())
    return e


def upright(new):
    e = new("An upright post", "An upright video for a phone, with its words clear of what apps put over it")
    flight, seeds, melt, noise = (e.bring(made(video(new))) for made in (tunnel, sunflower, julia, fractal_noise))
    film = Film(frame=(1080, 1920))
    back, over, front = film.row(name="Patches"), film.row(name="Over them"), film.row(name="Words")
    said = dict(size=88, outline=(8, "#000000"))
    lines = film.row(name="Captions", captions=style(lit="#ffd60a", **said))
    say = lambda text, start, end: film.clip(lines, words(text, **said), start, end, y=-0.16)  # noqa: E731

    film.clip(back, patch(flight), 0.0, 3.3, fit="fill", keys={"scale": [(0.0, 1.0), (3.3, 1.25)]})
    film.clip(front, words("Upright", size=210, outline=(16, "#0b0f2a")), 0.0, 2.9, fade=(0, 0.3), goes="zoom", y=0.42)
    say("Made for a phone", 0.2, 1.5)
    say("and it loops", 1.6, 2.8)

    film.clip(back, patch(seeds), 2.8, 6.3, enter="push_up", fit="blurred")
    say("A wide picture is blurred behind itself", 3.4, 5.8)

    film.clip(back, patch(melt), 5.8, 9.3, enter="through", fit="fill", opacity=0.45)
    film.clip(
        over,
        patch(flight),
        6.2,
        9.0,
        fade=(0.4, 0.3),
        comes="pop",
        goes="zoom",
        y=0.42,
        scale=1.45,
        left=0.21875,
        right=0.21875,
        round=1.0,
    )
    say("Crop one and make it Round", 6.4, 8.8)

    film.clip(back, patch(noise), 8.8, 12.3, enter="radial_wipe", fit="fill")
    film.clip(front, words("Yours next", size=170, outline=(14, "#120b24")), 9.4, 12.0, fade=(0.4, 0.4), comes="rise", goes="fade", y=0.42)
    say("Press Export and choose Upright video", 9.6, 11.9)

    e.add("timeline", 50, 8, values=film.value())
    return e


def examples(new):
    return [moving_words(new), film_of_patches(new), upright(new)]
