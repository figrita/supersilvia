# packaging

Everything that puts supersilvia somewhere other than `cargo run`, and everywhere the logo
has to appear on the way. Nothing in here is built by `check.sh` or by any test; it is here
so that the answer to "where does the icon go for X" is a file rather than a search.

## The logo

Two SVGs in [`../assets/icon/`](../assets/icon/) are the artwork:

| | |
| --- | --- |
| `supersilvia.svg` | the mark in white with a black outline, transparent, squared. **The app icon.** |
| `supersilvia-mark.svg` | the mark alone, transparent, for anywhere with its own background |

Everything else is rendered from those two by
[`../scripts/make-icons.py`](../scripts/make-icons.py) — PNGs at 16 through 1024, a Windows
`.ico` and a macOS `.icns`. The script needs nothing installed, no build runs it, and its
output is committed. Edit an SVG, re-run it, commit.

Two more SVGs beside them are window icons rather than app icons:
`supersilvia-popout.svg` and `supersilvia-fullscreen.svg`, the two marks a picture carries,
white on black. They are the geometry of `popout_mark` and `expand_mark` in
`src/ui/node_widget.rs`, copied into a 100-unit square — so the icon of a picture window is
the mark that was clicked to open it. Change a mark, change its SVG.

It reaches the running app in one place: `src/main.rs` bakes `supersilvia-256.png` into the
binary with `include_bytes!` and hands it to `ViewportBuilder::with_icon`. Everywhere else —
the dock, the task switcher, a Wayland titlebar, a file manager — reads it from the installed
`.desktop` file and the hicolor theme instead, matched to the window by the app id
`supersilvia`, which `src/main.rs` and `StartupWMClass` in the desktop entry both have to
say.

**A picture window is not the editor**, and carries one of two app ids of its own —
`supersilvia-popout` or `supersilvia-fullscreen`, in `src/render/picture/thread.rs`. Each has
a `NoDisplay` desktop entry in `linux/` whose only job is to hold an `Icon=` line, so a
pop-out and a fullscreen picture are their own entries in a taskbar with their own marks
instead of hiding behind the editor's. The id is set when the window is made and not changed
after: KWin re-resolves a changed app id badly and drops back to the editor's icon, so a
pop-out that `F` makes fullscreen keeps the pop-out mark. With nothing installed, all three
fall back to the desktop's unknown-window icon — which is what happened before any of this.

## What is here

| | | state |
| --- | --- | --- |
| [`linux/`](linux/) | desktop entries — the app, and one each for the two kinds of picture window — MIME type for `.ssw`, AppStream metadata, the crates' notices, `install.sh` into any prefix, and [the page for testers](linux/TESTERS.md) | `install.sh` works; the page's packages are tried as [below](#the-appimage) |
| [`linux/gstreamer/`](linux/gstreamer/) | the GStreamer the AppImage carries, built from source, and what puts it beside the app | [below](#the-appimage) |
| [`appimage/`](appimage/) | `build.sh`: the binary and its GStreamer built on Ubuntu 22.04 in a container (`Containerfile`), its symbols split off, the AppDir, `AppRun`, `.DirIcon`, appimagetool; `symbolize.sh` names a backtrace from those symbols | built here; `--check`ed in clean containers of nine distribution releases; its window opened and recorded from on Fedora 44 |
| [`flatpak/`](flatpak/) | the Flathub manifest, `io.github.figrita.supersilvia` | skeleton; needs `cargo-sources.json`, a tag and a current runtime |
| [`windows/`](windows/) | `build.sh`: cross-compiled from Linux with cargo-xwin against GStreamer's MSVC release, set up by `env.sh`, the relocatable folder and its `.zip`; `wine.sh` to run it; the icon and version from `build.rs`; [the page for testers](windows/TESTERS.md); `spout-interop/`, Spout between supersilvia and the Spout SDK on GitHub's Windows machines | built here; `--check`ed and opened under Wine 11. A release run starts it on Windows Server 2025, which has no GPU it takes, so only as far as the box that says so. Its editor has not been opened on Windows here |
| [`macos/`](macos/) | `build-app.sh`: the `.app` with GStreamer and Syphon inside, its `.dmg` and `.zip`, signed ad hoc or with a Developer ID, and [the page for testers](macos/TESTERS.md) | built and opened on one Apple Silicon Mac; not tried on a Mac that has never had Homebrew or GStreamer |

## The AppImage

```sh
packaging/appimage/build.sh     # target/supersilvia-<version>-linux-x86_64.AppImage
```

It needs podman or docker — or, inside a distrobox, the host's podman, which it reaches through
`flatpak-spawn` — and [appimagetool](https://github.com/AppImage/appimagetool/releases) on
`PATH` or in `APPIMAGETOOL`. Everything in it is built in a container from
[`appimage/Containerfile`](appimage/Containerfile), Ubuntu 22.04: a binary links the glibc it
was built against as its floor, and 22.04's 2.35 is older than that of Debian 12, Mint 21, the
Steam Runtime and every later release.

**It carries GStreamer**, built from source in that image, since no distribution that old has the
1.24 the `gstreamer` crates' `v1_24` feature needs. [`linux/gstreamer/`](linux/gstreamer/) is all
of it:

| | |
| --- | --- |
| `sources.txt` | every source, its version, checksum and address. GStreamer's are the version and the checksums the `.app` and the Windows folder carry |
| `build.sh` | builds them in the image, one step a layer. FFmpeg is configured LGPL, decoders alone: nothing here encodes video in software |
| `pipewire-clock.patch` | PipeWire's plugin asks its library for the time through a call Ubuntu 22.04's and Debian 12's do not have; it reads the same clock itself |
| `carry.sh` | copies the plugins [`gstreamer-plugins.txt`](gstreamer-plugins.txt) names for Linux beside the binary, and every library those and the binary link, then loads each from there |
| `sources.sh` | the sources in one tar, which goes on the release beside the AppImage, as the LGPL has it |

**What stays the machine's is what has to match the machine**: glibc and libstdc++; the drivers
and the libraries that open them (Vulkan, libva, libdrm); the clients of its servers (PulseAudio,
PipeWire, ALSA, udev, Wayland, X11); and its fonts (fontconfig, freetype, harfbuzz). A libva older
than the driver is refused by it, and the driver follows the kernel and Mesa. `carry.sh`'s `HOST`
is that list, and a library that is neither built, on it nor Ubuntu's stops the build, as does
anything that asks for a glibc past 2.35.

**A folder like any other.** Each library finds the next by its place beside it (an `$ORIGIN`
RPATH) and GStreamer finds its plugins from where `libgstreamer` was loaded, so nothing is put in
the environment and a program the app starts inherits no library of ours.
[`linux/launch.sh`](linux/launch.sh), the AppRun, only keeps the system's GStreamer apart: it
drops the variables that would add plugins built against another one, and gives the list of
plugins a file of its own, `~/.cache/supersilvia/gstreamer.bin`. `target/AppDir` therefore runs
from wherever it is put, by its `AppRun`, and is what a Steam depot would hold.

**An AppImage is mounted at a new path at every launch**, which GStreamer reads as every plugin
having moved, so it lists them all again. That takes about a second here, nearly all of it the VA-API
and NVENC plugins asking the drivers for their codecs, and `video::ndi::start` keeps it off the
thread that opens the window. The unpacked folder does it once.

**`supersilvia --check`** (`src/check.rs`) asks a running machine for everything the app opens
after start-up — every GStreamer element, a hardware codec pair, the GPU `render::adapter` would
pick, the Vulkan loader, the windowing libraries and those the carried plugins take from the
machine, the session, the audio server, the MIDI sequencer and the NDI® runtime — with a PASS, a
WARN or a FAIL for each and an exit code of 1 on a FAIL. [`linux/TESTERS.md`](linux/TESTERS.md)
is what to install on each distribution and what each line means.

**The AppImage's binary carries no symbols; they are kept beside it.** The container builds
`dist` with line tables added (`CARGO_PROFILE_DIST_DEBUG=line-tables-only`, nothing stripped),
and `build.sh` splits the symbol table and the line tables off into
`target/supersilvia-<version>-linux-<arch>.debug`, compressed, before the binary goes into the
AppDir. That file is never shipped. A release run keeps it as the `symbols-linux` artifact for
90 days, and it is worth keeping with the version for as long as anyone runs that version: a
report from a binary whose symbols file is gone can be read only as far as its addresses.

So a panic in the AppImage is written into the log with every frame `<unknown>` and its
address, and a last line, `symbols: backtrace_on_panic at 0x…`, saying where the binary was
loaded (`src/main.rs`). `appimage/symbolize.sh` reads them back:

```sh
packaging/appimage/symbolize.sh previous.log target/supersilvia-<version>-linux-x86_64.debug
```

prints the log with each frame followed by its functions, the inlined ones first, at file and
line. It needs binutils, nothing else. The file has to be the build's own — `readelf -n` prints
the build ID, the same in both — and a frame in glibc or a GStreamer plugin is left as it is. A
core dump from the AppImage is read through the same file: copied to
`/usr/lib/debug/.build-id/<first two digits of the ID>/<the rest>.debug`, gdb and
`coredumpctl gdb` find it by the build ID on their own.

**The AppImage is zstd at level 19 in 1 MB blocks**: appimagetool's own compressor, with its
level raised from 15 and squashfs's block from 128 KB. The block is what counts. It took the
AppImage from 12.5 MB to 11.5 MB, where level 19 over 15 was under 0.1 MB and 22 nothing past
19. xz is not a choice: the runtime appimagetool writes, the static type2 runtime, decompresses
zstd and zlib and nothing else, and the mksquashfs it carries writes zstd alone. The runtime
mounts and unpacks the larger block as it does the smaller, under FUSE and with
`--appimage-extract-and-run`.

**What was tried**, in clean containers with no GStreamer in them, only the Vulkan and VA-API
drivers TESTERS.md names and the client libraries above, no display, and an Intel iGPU handed in
as `/dev/dri`: Ubuntu 22.04, 24.04 and 26.04, Debian 12 and 13, Fedora 43 and 44, Arch and
openSUSE Tumbleweed. On all nine `--check` exits 0, with every GStreamer line, the GPU and the
hardware codec — a few frames encoded — passing, and again with every symbol bound at the start
(`LD_BIND_NOW=1`), which finds one the machine's libraries lack. Fedora's Intel driver is RPM
Fusion's. The session, audio server and MIDI lines warn, as a container has none. In the Steam
Runtime 4 container the same lines pass once a VA-API driver is added, and the GPU does not: Steam
hands the machine's own Vulkan driver in, and a plain container has only the software one.
On a Fedora 44 desktop with that iGPU the window opens, draws and records H.264, and on an NVIDIA
card there `--check` passes, NVENC's encoder and decoder with it. Not tried: Mint, a Steam Deck,
Steam itself, and AMD.

## The GStreamer the downloads carry

The AppImage carries a GStreamer built from source ([above](#the-appimage)); the Windows folder
and the macOS `.app` carry GStreamer's official release. Each takes only the part of it the app
opens: [`gstreamer-plugins.txt`](gstreamer-plugins.txt) is that list, read by all three scripts. It has a
row for every element `src/` makes, by name or inside a pipeline string — the hardware codecs of
`platform::video::CODECS` included — every demuxer, parser and decoder `decodebin` reaches for
the files `nodes::Accepts` lets in, and the device providers a menu lists, each beside the
plugin it is in and the machines it is for. Each script carries the plugin of every row for its
machine, the plugin scanner, and every library those and the binary link, followed until
nothing new appears: with `readelf -d` on Linux, from each DLL's import table on Windows, with
`llvm-objdump -p`, and with `otool -L` on the Mac. On Windows an import that is neither carried nor in
[`windows/system-dlls.txt`](windows/system-dlls.txt), the list of what Windows itself has,
stops the build; the Visual C++ runtime is the one exception
([windows/README.md](windows/README.md)). A plugin no row names is not carried, so neither is
anything only it links. NDI®'s elements are compiled into the binary, and the release's own `ndi` plugin is
never carried.

**The plugin is written down rather than looked up**, because a hardware codec's elements are
registered only on a machine with that hardware, which the machine building the package need
not be: under Wine, which is how the Windows release is installed and inspected here, no
NVENC, Quick Sync, AMF or Direct3D 12 codec registers at all. So `build.sh` checks only that
each plugin's file is in the release, and `build-app.sh` checks every row against the release's
own `gst-inspect-1.0` before it copies anything, and again from inside the bundle. `carry.sh`
checks every row but the VA-API and NVENC plugins', which `--check` answers for on a machine with the GPU.

**When `src/` makes a new element**, or a format `decodebin` has to reach, add its row with the
plugin `gst-inspect-1.0 <element>` names on any machine that has it, and the same element to
`platform::check::GROUPS` for each machine, so `--check` asks for it there. A hardware codec's
is a row of `platform::video::CODECS` instead, which `--check` tries by encoding with it: a group
warns about every element that is missing, and no machine has every vendor's. A plugin the release
lacks stops the build. An element nothing in `src/` names, such as a parser `decodebin` puts in
front of a decoder, shows itself missing in the tests alone: on Linux, run the `video`, `media` and
library tests with `LD_LIBRARY_PATH=target/AppDir/usr/lib` and a `GST_REGISTRY_1_0` of their own.
What only a test uses — `audiotestsrc`, `rawvideoparse`, `multipartdemux` — is not carried, and
those fail there. On Windows, `packaging/windows/wine.sh --check` then says whether each
group of elements loads from the folder; the hardware codec line warns under Wine whatever is
carried.

## Releases

**A tag `v<version>` pushed to GitHub builds all three** —
[`../.github/workflows/release.yml`](../.github/workflows/release.yml) — and nothing else does:

```sh
git tag v0.9.0-alpha.6 && git push origin v0.9.0-alpha.6
```

The tag has to be Cargo.toml's version with a `v` before it, or the run stops at its first job.
Then each download is built on GitHub's machines by the same script as by hand: the AppImage
and the Windows folder on Ubuntu 24.04, the Windows one with Wine there for GStreamer's
installer alone, and the `.app` on an Apple Silicon Mac. Each is started once on its own
operating system — the AppImage on the Ubuntu machine, the Windows `.zip` unpacked on Windows
Server 2025, the `.app` on the Mac — and has to answer `--version`. On Windows the app is then
started twice, to stand at its *cannot start* box, and has to write a log that can be read
while it runs and keep the first run's at the second, and the tests that save, reopen and
recover a project run there ([below](#saving-on-windows)). `--check` runs after it and
is printed, not judged: these machines have no GPU worth the name and no hardware codec pair,
so its FAILs there say nothing about a tester's. When all of that passes, the AppImage, the
Windows `.zip`, the `.dmg`, the Mac `.zip`, `gstreamer-<version>-source.tar` — GStreamer's
source and `SOURCE-OFFER.txt`, which the LGPL has go with the downloads that carry it — and
`supersilvia-<version>-linux-libraries-source.tar`, the same for the AppImage, go on a
**draft** release with `SHA256SUMS.txt`, the SHA-256 of each as `sha256sum` writes it, marked a
pre-release where the version has a `-`, for a person to look over and publish. A run again for the same tag replaces the draft's files.

`check.sh` is not run there. Its GPU tests need a real GPU and its clip tests a hardware codec
pair, so the gate stays on a developer's machine, and a tag is put on a commit that passed it.

### Saving on Windows

[`../.github/workflows/windows-save.yml`](../.github/workflows/windows-save.yml) runs
`tests/project.rs`, `autosave.rs`, `preferences.rs` and `examples.rs` on Windows Server 2025,
since what replaces a file on Linux may be refused on Windows while anything has it open. They
need no GPU and no codec. Each runs twice, its files once in a folder whose name has a space, an
apostrophe and letters outside ASCII. It runs on a push to `main`, `beta` or a `windows-*`
branch, and for a release, which is not drafted unless it passes. The tests are cross-compiled
on Linux by [`windows/build-tests.sh`](windows/build-tests.sh) into the folder `build.sh` made,
so the same `.exe`s can be tried under Wine first.

**The Mac build signs and notarizes with five repository secrets**, set under Settings ▸
Secrets and variables ▸ Actions:

| secret | what it holds |
| --- | --- |
| `MACOS_CERTIFICATE_P12` | the *Developer ID Application* certificate with its private key, exported from Keychain Access as a `.p12`, base64: `base64 -i certificate.p12 \| pbcopy` |
| `MACOS_CERTIFICATE_PASSWORD` | the password the `.p12` was exported with |
| `MACOS_NOTARY_KEY` | an App Store Connect API key's `.p8` file, its text as it is: Users and Access ▸ Integrations ▸ App Store Connect API, a Team key with the Developer role |
| `MACOS_NOTARY_KEY_ID` | that key's Key ID |
| `MACOS_NOTARY_ISSUER` | the Issuer ID above the list of keys |

The run puts the certificate in a keychain of its own, finds the identity in it, stores the key
as a `notarytool` profile there and hands both to `build-app.sh` as
`SUPERSILVIA_SIGN_IDENTITY` and `SUPERSILVIA_NOTARY_PROFILE`; the keychain is deleted when the
job ends. **A run with any of the five missing fails before it builds the `.app`**, and no release
is drafted, because the page for testers says the download is signed and notarized. A build by
hand without them is signed ad hoc. Nothing on Windows or Linux is signed.

## Licences and notices

The binary carries its own: **Help ▸ About supersilvia** and **Help ▸ Licences…** show
LICENSE, every Rust crate compiled in with its licence text, the repository's
[`licenses/`](../licenses/), GStreamer's terms and the NDI® trademark line
([docs/ui.md](../docs/ui.md#about-and-licences)). Every Linux package also lays the same text
down as files, so it can be read without running anything:

| | where |
| --- | --- |
| `install.sh`, and the AppImage, which is `install.sh` into an AppDir | `<prefix>/share/licenses/supersilvia/` |
| the Flatpak | `/app/share/licenses/io.github.figrita.supersilvia/` |
| the `.app` | `Contents/Resources/licenses/`, with `Credits.rtf` for AppKit's About panel |
| the Windows folder | `licenses/` |

Each holds `LICENSE`, `rust-crates.txt` and `assets/` — the `licenses/` folder — and the
`.app` adds Syphon's and GStreamer's, which it carries. The AppImage adds `libraries/`: a README
of what it carries and from where, and each library's licence. The Flatpak and `install.sh` carry
no GStreamer.
The Windows folder adds GStreamer's, and the DirectX Shader Compiler's, which a crate links into
the binary whole; Help ▸ Licences shows the compiler's after the crates, from
[`windows/dxc-LICENSE.txt`](windows/dxc-LICENSE.txt).

**The crates' notices are written by [`../scripts/crate-licenses.py`](../scripts/crate-licenses.py)**
from `cargo metadata --offline`: for Linux into `linux/rust-crates.txt` and for Windows into
`windows/rust-crates.txt`, each committed and compiled in, and for the Mac into the bundle by
`build-app.sh`. When Cargo.lock moves, `tests/notices.rs` fails with the line that writes the
file again:

```sh
scripts/crate-licenses.py --target x86_64-unknown-linux-gnu > packaging/linux/rust-crates.txt
scripts/crate-licenses.py --target x86_64-pc-windows-msvc > packaging/windows/rust-crates.txt
```

## The app id

`supersilvia` is the Wayland app id and the name of the desktop entry.
`io.github.figrita.supersilvia` is the AppStream component id, the Flatpak id and the macOS
bundle id, because those three want reverse-DNS. Flatpak needs the desktop entry and the
icons renamed to the long id, which the manifest does at install time from the same files
`linux/` holds — so there is still one desktop entry in the tree, not two.

## Adding a target

Make a directory next to these, put the recipe in it, and add a row to the table above. If it
needs an image the logo can make, render it in `make-icons.py` rather than exporting one by
hand, so the SVGs stay the only artwork.
