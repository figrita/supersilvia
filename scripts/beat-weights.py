#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Write the beat tracker's weights out of a checkout of aubio-ledfx, and what its network should
hear, for the test that holds ours to it.

    scripts/beat-weights.py <aubio-ledfx checkout>

The checkout is <https://github.com/LedFx/aubio-ledfx> at 6b9c844. Out of its C headers come

    assets/beat/beat.f16      what `src/audio/beat/net.rs` reads, in its order, as little-endian
                              half floats: the downbeat's row of the last layer is left out
    assets/beat/fixture.f32   the chance of a beat in each of 600 hops of aubio's test signal

`licenses/aubio.txt` says whose they are, what they were trained on and on what terms.
"""

import hashlib
import re
import struct
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "assets" / "beat"
WEIGHTS = "6bc227083f70efbd99402904c384ddcfd1f38d61f431276b7d8de40dc9faec01"
HIDDEN = 128


def array(text, name):
    """The numbers of `name[…] = { … };`."""
    body = re.search(rf"\b{name}\[[^=]*=\s*\{{(.*?)\}}", text, re.DOTALL)
    assert body, f"no {name} in the header"
    return [float(n.strip().rstrip("f")) for n in body[1].split(",") if n.strip()]


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    root = Path(sys.argv[1])
    header = (root / "src/tempo/beatnn_weights.h").read_bytes()
    assert hashlib.sha256(header).hexdigest() == WEIGHTS, "another version of the weights"
    header = header.decode()
    names = ["mu", "isd"]
    names += [f"conv{i}_{part}" for i in range(7) for part in "wb"]
    names += ["gru_wih", "gru_whh", "gru_bih", "gru_bhh"]
    weights = [w for name in names for w in array(header, f"beatnn_{name}")]
    weights += array(header, "beatnn_out_w")[:HIDDEN] + array(header, "beatnn_out_b")[:1]
    fixture = array((root / "tests/src/tempo/beatnn-fixture.h").read_text(), "fix_act")[::2]
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "beat.f16").write_bytes(struct.pack(f"<{len(weights)}e", *weights))
    (OUT / "fixture.f32").write_bytes(struct.pack(f"<{len(fixture)}f", *fixture))
    print(f"{len(weights)} weights and {len(fixture)} hops into {OUT}")


if __name__ == "__main__":
    main()
