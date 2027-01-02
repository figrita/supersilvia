# supersilvia

supersilvia is a modular video synthesizer for live performance.
You wire nodes together on a canvas, and the result is drawn live as a picture.
It is for VJs, live visuals and anyone who wants to play with video synthesis, and it has a
timeline for making finished videos of them.
It is the native successor to [silvia](https://github.com/figrita/silvia), a browser-based
video synth.

<!-- screenshot -->

## Status

supersilvia is pre-release software. The current version is 0.9.0-alpha.6.

- Things change and break without notice.
- The project file format can still change, and nothing converts old projects. Keep a render
  of anything you care about.
- Builds for Linux, macOS and Windows are on the
  [Releases](https://github.com/figrita/supersilvia/releases) page. You can also build it from
  source.

## What it does

- **A graph compiles to one shader.** Each node is a function, and each cable is a function
  call. A node's output is a field, not a frame, so the graph has no resolution until an
  Output draws it.
- **More than 160 nodes** in eleven families: sources, generators, color, transform, effects,
  conversions, taps, math, control, gears and outputs. The generators include shapes,
  patterns, gradients, fractals, noise, and simulations such as a slime mold, cellular automata
  and a playable brick game.
- **Control signals travel on cables too.** Oscillators, clocks, envelopes, sequencers,
  counters, slews and an XY pad feed any number on any node. A tap measures a picture and
  turns it back into a number.
- **Feedback.** An Output's last frame can be fed back into the graph, for trails and echoes.
- **Time you can play.** Every node that moves runs free at a Speed you turn or cable, or
  locks to a clock. A Master Gear is the show's clock; Ratio Gears turn it into others, 3 : 2
  or 4 : 1, forwards or backwards, locked for good. A seek or a render puts every clock exactly
  where the playhead says.
- **Loops you can count on.** A Master Gear's caption says how many of its cycles bring
  everything it drives back to the start, exactly, or says it can't tell.
- **Live inputs.** Cameras, video files, still images and GIFs, screen capture, a
  microphone with band analysis, MIDI controllers, game controllers and the mouse.
- **OSC in.** Numbers, words and events from TouchOSC, Ableton, Max or anything else that sends
  OSC, on this computer, or from the network once you allow it.
- **NDI®** to receive and send video over the local network, on Linux, macOS and Windows,
  with or without transparency.
- **No internet.** supersilvia never connects to the internet: no update checks, no
  analytics, no accounts. It uses the local network only for NDI, when you send, receive or
  list NDI sources, and to hear OSC, when you have allowed other devices to send it; a show run as an
  installation answers a ping sent that way.
- **Safe to open.** A project somebody sent you opens with its cameras, microphones, screen
  captures and NDI, Syphon and Spout off. It says what it would use, and you turn it on.
- **Syphon** on macOS and **Spout** on Windows, to receive from and send to other apps on the
  same computer.
- **A two-deck mixer** with an A/B crossfade, a Master for the brightness, Blackout and Freeze.
  A project remembers what is on its decks.
- **Picture windows.** Any picture can pop out into its own window or go fullscreen on a
  projector.
- **Workspaces.** A project holds several graphs as tabs, and cables can cross between them.
- **A timeline** for finished videos. Lay videos, pictures, sounds, words, captions and your own
  patches on rows.
  - Cut, trim and cross-fade. Slow down, speed up and freeze.
  - Key out a green screen, crop a picture or mask a part of it, and move anything with keyframes.
    Correct its color, or change only some of its colors.
  - Move any number of a patch by keys, and press any button of one on the beat, each on a row of its own.
  - Take any row, a clip or the whole timeline into a patch with a cable.
  - Loop a timeline of nothing but keys behind a live patch. Run several at once, play them from a
    pad or a beat with a Timeline node, and jump to their marks.
  - Export a video, an upright one, a GIF or a PNG sequence with transparency.
- **Rendering.** An Output can render to a video file through the GPU's hardware encoder, a
  PNG sequence or an animated GIF, a frame at a time so nothing is dropped. Snap saves one
  full-size picture.
- **Live recording.** An Output can record what it shows as you play, to a video file.
- **Installations.** A project can run unattended on a museum's computer: full screen, started with
  the computer and started again if it goes down. [The guide](docs/installation.md) has how.
- **MIDI mapping.** Alt + click a number or a button to bind it to the next MIDI message.

## Platforms

| Platform | Download | State |
| --- | --- | --- |
| Linux, x86_64 | `supersilvia-<version>-linux-x86_64.AppImage` | Main platform. Needs a Vulkan GPU driver. Pop-out and fullscreen windows need a Wayland session. |
| macOS on Apple Silicon | `supersilvia-<version>-macos-arm64.dmg` | Runs on Metal. Needs macOS 14.2 or later. Signed and notarized. Intel Macs are not supported. |
| Windows, 64-bit | `supersilvia-<version>-windows-x86_64.zip` | Runs on Direct3D 12. Needs Microsoft's Visual C++ Redistributable (x64). Newer and less tested than Linux and macOS. Screen capture offers the main monitor only. Spout stands where Syphon does on a Mac. |

[packaging/linux/TESTERS.md](packaging/linux/TESTERS.md),
[packaging/macos/TESTERS.md](packaging/macos/TESTERS.md) and
[packaging/windows/TESTERS.md](packaging/windows/TESTERS.md) walk through installing a download. `SHA256SUMS.txt` on each release has the SHA-256 checksum of
every file in it.

A software renderer such as llvmpipe is refused. supersilvia needs a real GPU.

## Building from source

You need [Rust](https://rustup.rs) (stable; `rust-toolchain.toml` selects it) and
GStreamer 1.24 or newer with its development files.

**Fedora.** These are the build packages from [`distrobox.ini`](distrobox.ini):

```sh
sudo dnf install gcc gcc-c++ make pkgconf-pkg-config clang-devel \
  libxkbcommon-devel libxkbcommon-x11-devel libxcb-devel wayland-devel openssl-devel \
  mesa-dri-drivers mesa-vulkan-drivers vulkan-tools libva-utils \
  gtk3-devel alsa-lib-devel systemd-devel fontconfig-devel freetype-devel libva-devel \
  gstreamer1-devel gstreamer1-plugins-base-devel gstreamer1-plugins-good \
  gstreamer1-plugins-bad-free pipewire-gstreamer
```

Importing a video file needs a hardware H.264, HEVC or AV1 encoder and decoder. Fedora leaves
those codecs out; [RPM Fusion](https://rpmfusion.org/Howto/Multimedia) provides them.

**Other Linux distributions** need the equivalent packages: a C toolchain and clang,
xkbcommon and Wayland headers, ALSA, libudev, fontconfig, the Mesa Vulkan driver, and
GStreamer's development files with the base, good and bad plugins and PipeWire's plugin.

**macOS:**

```sh
xcode-select --install
brew install gstreamer pkgconf
```

Then build and run:

```sh
cargo run --release
```

`cargo run --release -- --kiosk friday/` shows a project as an installation: full screen, with no
menu and no questions, and started again if it goes down. Hold `Escape` for three seconds to leave.
[docs/installation.md](docs/installation.md) is the guide to setting one up.

`cargo run --release -- --loops song.mp3 --save loops` finds the bars of a song that loop, cuts them
out as files and prints what it heard as JSON; `--analyze` prints its beats, bars and chords.

`cargo run --release -- --check` reports what the machine is missing, such as GStreamer
plugins, a hardware codec, the GPU or the NDI runtime, and exits. Preferences ▸ Performance ▸
Use GPU picks a GPU when there is more than one, from the next start; `SUPERSILVIA_ADAPTER` wins
over it, for example `SUPERSILVIA_ADAPTER=integrated`.

NDI needs NDI's free runtime from [ndi.video](https://ndi.video). Nothing proprietary is needed
to build.

[DEVSETUP.md](DEVSETUP.md) has the full development setup, including a container for
immutable Fedora and the macOS details. [packaging/](packaging/) has the recipes for an
AppImage, a Flatpak, a macOS `.app` and the Windows folder. A tag `v<version>` pushed to GitHub
builds the downloads into a draft release.

## Running the tests

```sh
cargo test        # the tests
./check.sh        # the full gate: environment check, rustfmt, clippy, then the tests
```

The tests draw on a real GPU, the integrated one by default. On a machine without one, name
another, for example `SUPERSILVIA_ADAPTER=radeon cargo test`. The video tests need the hardware
codec described above. `check.sh` first runs `scripts/doctor.sh`, which checks the setup that
DEVSETUP.md describes. Shader snapshots are reviewed with [cargo-insta](https://insta.rs), and
UI snapshots are redrawn with `UPDATE_SNAPSHOTS=1 cargo test --test ui`.

[docs/testing.md](docs/testing.md) explains the four test layers.

## Design documents

[docs/](docs/) describes how supersilvia works now and why. Start with
[docs/README.md](docs/README.md) and [docs/architecture.md](docs/architecture.md).
[docs/nodes.md](docs/nodes.md) lists every node, and [docs/ui.md](docs/ui.md) covers the
editor. [proposals/](proposals/) holds plans that are not built yet.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Report bugs on
[GitHub Issues](https://github.com/figrita/supersilvia/issues).

## Licence

supersilvia is licensed under the GNU Affero General Public License, version 3 or later. See
[LICENSE](LICENSE).

LICENSE begins with an additional permission under section 7: you may convey supersilvia
combined with the proprietary NDI® runtime library without including that library's source.

Third-party notices for code, fonts and icons used in supersilvia are in
[licenses/](licenses/). The Rust crates' notices are in
[packaging/linux/rust-crates.txt](packaging/linux/rust-crates.txt). The running app shows all
of them under **Help ▸ Licences…**, and on a Mac in the About window.

NDI® is a registered trademark of Vizrt NDI AB.

## Credits

supersilvia follows [silvia](https://github.com/figrita/silvia), figrita's browser-based
video synthesizer. Many of its nodes and much of its interface come from silvia.

The people who helped make silvia are thanked in [THANKS.md](THANKS.md). Shader code and
assets from others are credited in the source and in [`licenses/`](licenses/).
