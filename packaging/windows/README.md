# Windows

A folder that runs on 64-bit Windows, and the `.zip` that carries it, cross-compiled from
Linux:

```sh
packaging/windows/build.sh                     # dist/windows/supersilvia/ and its .zip
SUPERSILVIA_PROFILE=release packaging/windows/build.sh   # quicker, for trying it
packaging/windows/wine.sh --check              # the folder's supersilvia.exe, under Wine
```

**The toolchain** is Microsoft's: `cargo-xwin` downloads the MSVC C runtime and the Windows
SDK the first time (accepting their licence for you, `XWIN_ACCEPT_LICENSE`) and builds with
`clang-cl` and `lld-link`. `build.sh` names every tool it needs and stops if one is missing.
The renderer is wgpu on Direct3D 12, whose HLSL is compiled by the DirectX Shader Compiler,
linked into the binary whole by `mach-dxcompiler-rs` (about 22 MB of it), and that library
takes Microsoft's ATL with it, which cargo-xwin leaves out unless asked: so `build.sh` keeps a
CRT and SDK of its own, with ATL, under `~/.cache/supersilvia-windows/xwin`. A `cargo xwin
clippy` links nothing and needs neither.

**GStreamer** is the official MSVC release, at the version the macOS bundle uses. It ships
only as an Inno Setup installer, so `build.sh` installs it once into a Wine prefix of its own
under `~/.cache/supersilvia-windows` and builds against that copy through a link without the
space in `Program Files`. pkg-config is pointed at the release's `.pc` files alone, so the
machine's own GStreamer never reaches the build.

**The folder** is GStreamer's own relocatable layout: `bin/` holds `supersilvia.exe` and the
DLLs it and the plugins import, `lib/gstreamer-1.0/` the plugins and
`libexec/gstreamer-1.0/` the plugin scanner, so GStreamer finds everything from where
`gstreamer-1.0-0.dll` is and the app sets nothing at start-up. Only the plugins
[`../gstreamer-plugins.txt`](../gstreamer-plugins.txt) names for Windows are carried, and only
the DLLs they and the binary import, read from each file's import table with `llvm-objdump -p`
and followed until nothing new appears
([packaging/README.md](../README.md#the-gstreamer-the-windows-folder-and-the-app-carry)).
`licenses/` holds supersilvia's licence, GStreamer's, the shader compiler's, every Rust
crate's and the list of GStreamer files carried.

**Every import is accounted for.** A DLL that a carried file imports is carried too, or is
Windows' own by [`system-dlls.txt`](system-dlls.txt), or stops the build, named with the file
that wants it. A new name goes in that list only when Windows itself installs it.

**The Visual C++ runtime** is the exception the build says aloud. `vcruntime140.dll`,
`vcruntime140_1.dll` and `msvcp140.dll` are imported by the binary and by GStreamer's DLLs, are
not part of Windows, and are not in the folder unless `SUPERSILVIA_VC_REDIST` names a folder to
take them from; without them a clean machine needs Microsoft's *Visual C++ Redistributable*
(x64). Set, the DLLs go into `bin/`, where Windows looks first for the binary and where
GStreamer points the plugin scanner's `PATH`, with a notice in `licenses/`.

**They are not carried by default because of who may hand them out.** Microsoft lets a licensed
Visual Studio user distribute the files under Visual Studio's own `VC\Redist` with a program
([the list](https://learn.microsoft.com/visualstudio/releases/2022/redistribution)); Visual
Studio Community is free for an individual and for open source, and its terms have to be
accepted by whoever makes the release. GStreamer's installer leaves the same three files in the
Wine prefix here, but it installs them under the runtime's own licence, which refuses handing
them on "combined with any of your applications", and cargo-xwin's download holds the headers
and import libraries and no DLL. So neither copy is used.

**No console opens beside the app.** `src/main.rs` makes it a program of the *windows*
subsystem, and `platform::console` joins the terminal it was started from for `--check`,
`--version` and `--help`, and for any run with `RUST_LOG` set, which ends if that terminal is
closed. Output sent to a file or a pipe goes there. A shell does not wait for such a program: its
prompt comes back before the answer, and a script has to wait for the process to read its exit
code (`Start-Process -Wait -PassThru` in PowerShell, `start /wait` in `cmd`). What GStreamer
prints for `GST_DEBUG` reaches a terminal only through a file: `GST_DEBUG_FILE`, or `2> gst.txt`.

**The icon.** `build.rs` writes a resource script naming `assets/icon/supersilvia.ico` and the
version, compiles it with `llvm-rc` (or the SDK's `rc` on Windows), and links the `.res` into
the executable, so Explorer shows the icon and the Details tab the version. The window's own
icon, which the taskbar and Alt-Tab use, is `src/main.rs`'s `ViewportBuilder::with_icon`.

**Under Wine** the app draws on Direct3D 12 through vkd3d, Wine's own, over the machine's
Vulkan driver, so what picks a GPU on Linux picks it there: `SUPERSILVIA_ADAPTER`, and
`VK_DRIVER_FILES` to limit which drivers Vulkan loads. `wine.sh` passes both through. vkd3d
lists adapters only through Wine's own DXGI, so where the system's Wine installs DXVK's in its
place, as Fedora's does, `wine.sh` puts Wine's in the prefix as a native library, prefers it,
and has wined3d under it find the GPU through Vulkan rather than OpenGL. No video is decoded
in Direct3D 12 under Wine: it has no Direct3D 12 video decoder, so `--check` warns of it. And
vkd3d makes a device per call and shares no texture by handle, so GStreamer's textures are
another device's there and a clip's frames reach the renderer as bytes; the import itself is
proven under Wine by `tests/gpu_d3d12.rs` on textures of the renderer's own device.

**Spout.** [`spout-interop/`](spout-interop/) holds the Spout SDK's peer and the scripts that
build supersilvia's into the folder and run the two against each other on Windows, which
`.github/workflows/spout.yml` does on GitHub's machines: [its README](spout-interop/README.md).
`build-tests.sh` puts any test or example in the folder, and
`.github/workflows/windows-save.yml` runs the ones that save a project on Windows
([Saving on Windows](../README.md#saving-on-windows)). Anything else cross-compiled for Windows
builds as `build.sh` does by sourcing `env.sh`, which
installs GStreamer's release the first time and sets the environment cargo xwin reads it in.

**The installer** — MSI, NSIS, or the zip as it is — is not made yet.
