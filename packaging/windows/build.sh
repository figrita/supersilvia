#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Build dist/windows/supersilvia, a folder that runs on 64-bit Windows with nothing installed
# but the Visual C++ runtime, which it can carry, and the .zip that carries it. Cross-compiled from Linux against
# Microsoft's own C runtime and SDK, which cargo-xwin downloads, and GStreamer's official
# MSVC release.
#
#   packaging/windows/build.sh
#   packaging/windows/wine.sh [ARGS]       the folder's supersilvia.exe, under Wine
#
# GStreamer's Windows release is an Inno Setup installer and nothing else, so it is downloaded
# once into a cache outside the repository and installed there, into a Wine prefix of its own:
# Wine is needed for that one step, and for wine.sh. The binary is built against that copy,
# and the folder carries the plugins packaging/gstreamer-plugins.txt names for Windows, the
# libraries they and the binary reach and the plugin scanner, in bin/, lib/gstreamer-1.0/ and
# libexec/gstreamer-1.0/: the layout GStreamer's own relocation expects from the folder
# libgstreamer is in, so the app sets nothing at start-up.
#
# Needs: cargo-xwin (`cargo install cargo-xwin`), the x86_64-pc-windows-msvc target, clang-cl,
# lld, llvm-rc and llvm-objdump (Fedora: clang lld llvm), curl, zip, and Wine to install
# GStreamer the first time.
#
# Environment, all optional:
#   SUPERSILVIA_PACKAGING_CACHE where GStreamer is downloaded and installed, the Wine prefix
#                               it is installed in, and cargo-xwin's CRT and SDK with ATL;
#                               ~/.cache/supersilvia-windows by default.
#   SUPERSILVIA_PROFILE         the Cargo profile; `dist` by default. `release` builds in a
#                               fraction of the time, for trying the folder rather than
#                               handing it out.
#   SUPERSILVIA_FEATURES        Cargo features for the binary, e.g. `inspection`, so an
#                               inspection client can drive it when it is started with
#                               EGUI_INSPECTION=1. Never for a build that is handed out.
#   SUPERSILVIA_VC_REDIST       a Visual Studio's VC\Redist\MSVC\<version>\x64\
#                               Microsoft.VC<version>.CRT folder, whose DLLs the folder then
#                               carries. Only its licensed user may hand those out: README.md.
#                               Unset, the folder needs the Visual C++ Redistributable installed.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
cd "$root"

die() { echo "windows/build: $*" >&2; exit 1; }
say() { echo "== $*"; }

# ------------------------------------------------------------------------------ inputs

profile=${SUPERSILVIA_PROFILE:-dist}
features=${SUPERSILVIA_FEATURES:-}
vc_redist=${SUPERSILVIA_VC_REDIST:-}

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
[[ -n $version ]] || die "no version in Cargo.toml"
dist=$root/dist/windows
out=$dist/supersilvia
zip=$dist/supersilvia-$version-windows-x86_64.zip

[[ -z $vc_redist || -d $vc_redist ]] || die "no folder $vc_redist (SUPERSILVIA_VC_REDIST)"

for tool in llvm-objdump zip; do
  command -v "$tool" >/dev/null || die "$tool not found"
done

# GStreamer's release, installed the first time, and the environment the build reads it in:
# GST_VERSION, GST_URL, TARGET, gst and cargo-xwin's and pkg-config's variables.
# shellcheck source=packaging/windows/env.sh
source "$here/env.sh"

# ------------------------------------------------------------------------------ build

say "cargo xwin build --profile $profile, against GStreamer $GST_VERSION"
cargo xwin build --target "$TARGET" --profile "$profile" ${features:+--features "$features"}
exe=$root/target/$TARGET/$profile/supersilvia.exe
[[ -f $exe ]] || die "no $exe"

# ------------------------------------------------------------------------------ assemble

say "assembling $out"
rm -rf "$out" "$zip"
mkdir -p "$out/bin" "$out/lib/gstreamer-1.0" "$out/libexec/gstreamer-1.0" "$out/licenses"
cp "$exe" "$out/bin/"
# Each plugin a row for Windows names, once; a plugin the release lacks stops the build.
plugins=()
while read -r feature plugin machines _; do
  [[ -z $feature || $feature == \#* ]] && continue
  [[ -z $machines || ,$machines, == *,windows,* ]] || continue
  [[ " ${plugins[*]} " == *" $plugin "* ]] && continue
  plugins+=("$plugin")
  [[ -f $gst/lib/gstreamer-1.0/gst$plugin.dll ]] ||
    die "GStreamer $GST_VERSION's release has no plugin $plugin, which $feature is in"
  cp "$gst/lib/gstreamer-1.0/gst$plugin.dll" "$out/lib/gstreamer-1.0/"
done <"$root/packaging/gstreamer-plugins.txt"
cp "$gst/libexec/gstreamer-1.0/gst-plugin-scanner.exe" "$out/libexec/gstreamer-1.0/"
# fontconfig's configuration, which pango reads through it for the Text node's letters.
cp -r "$gst/etc" "$out/"

say "carrying the libraries they link"
# Every DLL any carried file imports that the release has, followed to the end. One the release
# does not have is the Visual C++ runtime's, or Windows' own by system-dlls.txt; anything else
# is a file a tester's machine would not have, and stops the build.
queue=("$out/bin/supersilvia.exe" "$out/libexec/gstreamer-1.0/gst-plugin-scanner.exe" \
       "$out"/lib/gstreamer-1.0/*.dll)
declare -A seen=() windows=()
while read -r dll _; do
  [[ -z $dll || $dll == \#* ]] || windows[$dll]=1
done <"$here/system-dlls.txt"
runtime=() unresolved=()
while ((${#queue[@]})); do
  file=${queue[0]}
  queue=("${queue[@]:1}")
  imports=$(llvm-objdump -p "$file" | sed -n 's/^ *DLL Name: //p')
  [[ -n $imports ]] || die "llvm-objdump read no imports in $file"
  while read -r dll; do
    key=${dll,,}
    [[ -n ${seen[$key]:-} ]] && continue
    seen[$key]=1
    # The release names a library in whatever case its linker wrote; the file is lower case
    # or not, and Windows does not care which.
    found=$(find "$gst/bin" -maxdepth 1 -iname "$dll" -print -quit)
    if [[ -z $found && $key =~ ^(vcruntime|msvcp|concrt|vcomp)[0-9]+(_[a-z0-9_]+)?\.dll$ ]]; then
      runtime+=("$key")
      [[ -n $vc_redist ]] || continue
      found=$(find "$vc_redist" -maxdepth 1 -iname "$dll" -print -quit)
      # A Wine prefix has files of these names that are Wine's own.
      [[ -z $found ]] || ! head -c 96 "$found" | grep -qa "Wine builtin DLL" ||
        die "$found is Wine's, not Microsoft's"
    fi
    if [[ -n $found ]]; then
      cp "$found" "$out/bin/"
      queue+=("$out/bin/$(basename "$found")")
    elif [[ -z ${windows[$key]:-} && $key != api-ms-win-* && $key != ext-ms-* ]]; then
      unresolved+=("$dll, which $(basename "$file") imports")
    fi
  done <<<"$imports"
done
if ((${#unresolved[@]})); then
  printf '  %s\n' "${unresolved[@]}" >&2
  die "neither carried nor Windows' own by packaging/windows/system-dlls.txt"
fi
if [[ -z $vc_redist ]]; then
  say "not carried, so a machine needs the Visual C++ Redistributable: ${runtime[*]}"
fi

say "writing licences"
cp "$root/LICENSE" "$out/licenses/supersilvia-AGPL-3.0.txt"
cp "$root/packaging/macos/LGPL-2.1.txt" "$out/licenses/GStreamer-LGPL-2.1.txt"
mkdir -p "$out/licenses/assets"
cp "$root"/licenses/*.txt "$out/licenses/assets/"
cp "$here/rust-crates.txt" "$out/licenses/rust-crates.txt"
cp "$here/dxc-LICENSE.txt" "$out/licenses/DirectXShaderCompiler-LICENSE.txt"
{
  echo "GStreamer $GST_VERSION, as carried in bin/, lib/gstreamer-1.0/ and libexec/"
  echo
  echo "Every file below is from GStreamer's official Windows release $GST_VERSION"
  echo "($GST_URL/), built by cerbero with MSVC, and is unmodified. GStreamer itself is"
  echo "under the GNU LGPL 2.1 or later (GStreamer-LGPL-2.1.txt); the libraries beside it"
  echo "are each under their own licence, LGPL or more permissive. The source of every one,"
  echo "at the release this is, is named by cerbero's recipes at tag $GST_VERSION:"
  echo "  https://gitlab.freedesktop.org/gstreamer/cerbero/-/tree/$GST_VERSION/recipes"
  echo "and GStreamer's own is at https://gstreamer.freedesktop.org/src/."
  echo "You may replace any of these libraries with your own build of the same version."
  echo
  echo "Plugins (lib/gstreamer-1.0):"
  (cd "$out/lib/gstreamer-1.0" && ls -1 *.dll | sed 's/^/  /')
  echo
  echo "Libraries (bin):"
  (cd "$out/bin" && ls -1 *.dll | grep -vixF "$(printf '%s\n' "${runtime[@]}")" | sed 's/^/  /')
  echo
  echo "The plugin scanner (libexec/gstreamer-1.0/gst-plugin-scanner.exe)."
} >"$out/licenses/GStreamer-libraries.txt"

if [[ -n $vc_redist ]]; then
  {
    echo "The Visual C++ runtime, as carried in bin/:"
    echo
    printf '  %s\n' "${runtime[@]}"
    echo
    echo "These files are Microsoft's, unmodified, from Visual Studio's Distributable Code"
    echo "(https://aka.ms/vs/17/redistribution). They are not under supersilvia's licence: they"
    echo "are licensed to be used with supersilvia, under terms that protect them as Visual"
    echo "Studio's do, and not to be modified, reverse engineered or handed out on their own."
  } >"$out/licenses/Microsoft-Visual-Cpp-runtime.txt"
fi

say "zipping $zip"
(cd "$dist" && zip -qr "$zip" supersilvia)
echo "$(du -sh "$out" | cut -f1) in $out, $(du -h "$zip" | cut -f1) zipped"
