#!/usr/bin/env python3
"""Regenerate the color icon sheet: `assets/emoji/sheet.png` and `src/ui/emoji/cells.rs`.

Every emoji a node, a category or a conversion wears, from Twemoji's 72-pixel art, on one
picture: one texture, so a canvas of nodes binds it rather than one per icon. Each is there at
three sizes, because egui makes no mipmaps and a 72-pixel picture sampled at 18 crawls.

The icons are read out of `src/nodes`: every string literal there that is one symbol. One that
Twemoji does not draw, `∑` or `▦`, is left out and stays a glyph in the text's own color, and
so is one it draws in its near-black ink alone, `➕` or `➰`, which a dark panel would swallow.

    pip install pillow && scripts/emoji-sheet.py path/to/twemoji/assets/72x72

Twemoji is drawn for a white page: a television's case and a stethoscope's tube are a near-black
that is the editor's own gray. So every color darker than `DARK` is lifted into the band
between `FLOOR` and `DARK`, its hue kept and darker still darker than lighter.

The art is github.com/jdecked/twemoji, release 17.0.3, CC BY 4.0.
"""

import re
import sys
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SIZES = (72, 36, 18)
# The least texture a GPU must hold, and enough columns that the sheet is under it both ways.
MOST = 2048
COLUMNS = 26
# Clear pixels around each, so a sample at an icon's edge never reaches its neighbor.
GAP = 2
# Oklab lightness: the least a color is left at, and where the lifting ends.
FLOOR = 0.5
DARK = 0.62


def icons() -> list[str]:
    """Every one-symbol string literal in `src/nodes`, sorted by code point."""
    found = set()
    for path in (ROOT / "src/nodes").rglob("*.rs"):
        for literal in re.findall(r'"([^\x00-\x7f]|\\u\{[0-9a-fA-F]+\})"', path.read_text()):
            found.add(re.sub(r"\\u\{(\w+)\}", lambda m: chr(int(m[1], 16)), literal))
    return sorted(found)


def is_ink(path: Path) -> bool:
    """Whether the art is all one near-black."""
    art = Image.open(path).convert("RGBA")
    solid = [p[:3] for p in art.get_flattened_data() if p[3] > 200]
    return max(max(p) for p in solid) < 80


def lifted(rgb: tuple[int, int, int]) -> tuple[int, int, int]:
    """`rgb` with its lightness raised out of the panels' grays. `FLOOR` and `DARK` say how."""
    r, g, b = ((v / 255 / 12.92) if v <= 10 else ((v / 255 + 0.055) / 1.055) ** 2.4 for v in rgb)
    l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b) ** (1 / 3)
    m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b) ** (1 / 3)
    s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b) ** (1 / 3)
    light = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s
    if light >= DARK:
        return rgb
    # Oklab's cone responses move together with its lightness, so adding to all three is adding
    # to lightness alone.
    add = FLOOR + (DARK - FLOOR) * light / DARK - light
    l, m, s = ((v + add) ** 3 for v in (l, m, s))
    linear = (
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    )
    encoded = (12.92 * v if v <= 0.0031308 else 1.055 * v ** (1 / 2.4) - 0.055 for v in linear)
    return tuple(round(255 * min(max(v, 0), 1)) for v in encoded)


def art_of(path: Path) -> Image.Image:
    """One icon's picture, its darks lifted."""
    art = Image.open(path).convert("RGBA")
    known = {}
    pixels = [
        (*known.setdefault(p[:3], lifted(p[:3])), p[3]) for p in art.get_flattened_data()
    ]
    art.putdata(pixels)
    return art


def main() -> None:
    folder = Path(sys.argv[1])
    drawn = [(c, folder / f"{ord(c):x}.png") for c in icons()]
    drawn = [(c, path) for c, path in drawn if path.exists() and not is_ink(path)]
    arts = [art_of(path) for _, path in drawn]
    rows = -(-len(drawn) // COLUMNS)
    pitches = [size + 2 * GAP for size in SIZES]
    sheet = Image.new("RGBA", (COLUMNS * pitches[0], rows * sum(pitches)))
    if max(sheet.size) > MOST:
        sys.exit(f"{len(drawn)} icons are {sheet.width}x{sheet.height}, over {MOST}: change COLUMNS or SIZES")
    top = 0
    for size, pitch in zip(SIZES, pitches):
        for n, art in enumerate(arts):
            icon = art.resize((size, size), Image.Resampling.BOX)
            sheet.paste(icon, (n % COLUMNS * pitch + GAP, top + n // COLUMNS * pitch + GAP))
        top += rows * pitch
    (ROOT / "assets/emoji").mkdir(exist_ok=True)
    sheet.save(ROOT / "assets/emoji/sheet.png", optimize=True)

    cells = "".join(f"    '\\u{{{ord(c):x}}}', // {c}\n" for c, _ in drawn)
    (ROOT / "src/ui/emoji/cells.rs").write_text(
        "// SPDX-License-Identifier: AGPL-3.0-or-later\n\n"
        "//! What is on `assets/emoji/sheet.png`, written with it by `scripts/emoji-sheet.py`.\n\n"
        f"pub const SIZES: [u32; {len(SIZES)}] = {list(SIZES)};\n"
        f"pub const COLUMNS: u32 = {COLUMNS};\n"
        f"pub const GAP: u32 = {GAP};\n\n"
        "/// The emoji in the order of their cells, which is code point order.\n"
        f"pub const CELLS: [char; {len(drawn)}] = [\n{cells}];\n"
    )
    print(f"{len(drawn)} icons, {sheet.width}x{sheet.height}")


if __name__ == "__main__":
    main()
