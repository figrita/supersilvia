#!/usr/bin/env python3
"""Regenerate `assets/faces/`: the faces words can be set in on any machine.

- **Red Hat Display** in four weights, whole and as its makers ship it. "Red Hat" is a Reserved
  Font Name of its licence, so a face that was changed in any way could not have the name. It is
  small because it has Latin letters only.
- **Noto Sans Condensed Black** and **Noto Serif**, regular and bold, cut to what a title or a
  caption is written with: Latin with its accents, Vietnamese, Greek, Cyrillic, punctuation and
  currency. Kerning, ligatures and the placing of accents are kept, the hints for small sizes are
  not. Noto reserves no name.

The condensed face is a family by itself here, under the older of its two names. The other files it
under Noto Sans, as one width of that, and no menu of families would have it.

    pip install fonttools && scripts/word-faces.py path/to/noto path/to/redhat
"""

import shutil
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

RANGES = (
    "U+0020-007E,U+00A0-017F,U+0192,U+0218-021B,U+0259,U+02BB-02BC,U+02C6-02DD,"
    "U+0300-0304,U+0306-030C,U+0323,U+0326-0328,U+0384-03CE,U+0400-045F,U+0490-0493,"
    "U+0498-04B3,U+04B8-04BB,U+04C0,U+04CF-04D9,U+04E2-04E9,U+04EE-04F9,U+1E80-1E85,"
    "U+1E9E,U+1EA0-1EF9,U+2009-200A,U+2010-2027,U+2030-203A,U+2044,U+20A0-20BF,U+2116,"
    "U+2122,U+2190-2193,U+2212"
)
FEATURES = ["calt", "ccmp", "clig", "kern", "liga", "locl", "mark", "mkmk", "rlig"]
NOTO = ["NotoSans-CondensedBlack.ttf", "NotoSerif-Regular.ttf", "NotoSerif-Bold.ttf"]
RED_HAT = [f"RedHatDisplay-{weight}.otf" for weight in ("Light", "Regular", "Bold", "Black")]
FACES = Path(__file__).resolve().parent.parent / "assets/faces"


def cut(source: Path) -> TTFont:
    options = subset.Options()
    options.hinting = False
    options.layout_features = FEATURES
    options.notdef_outline = True
    # Its copyright and its licence stay in it, and what it is called.
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14, 16, 17]
    font = TTFont(source, recalcTimestamp=False)
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=subset.parse_unicodes(RANGES))
    subsetter.subset(font)
    return font


if __name__ == "__main__":
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    noto, red_hat = (Path(folder) for folder in sys.argv[1:3])
    FACES.mkdir(exist_ok=True)
    for name in RED_HAT:
        shutil.copyfile(red_hat / name, FACES / name)
    for name in NOTO:
        font = cut(noto / name)
        if name == "NotoSans-CondensedBlack.ttf":
            for newer in (16, 17):
                font["name"].removeNames(newer)
        font.save(FACES / name)
    files = sorted(FACES.iterdir())
    for file in files:
        print(f"{file.name}: {file.stat().st_size} bytes")
    print(f"together: {sum(file.stat().st_size for file in files)} bytes")
