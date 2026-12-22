#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Build target/supersilvia-<version>-linux-<arch>.AppImage. An AppDir is a prefix like any other, so
# this is packaging/linux/install.sh pointed at a staging directory, the GStreamer it carries put
# beside the binary, and the three things an AppImage wants at the top level: AppRun, the .desktop
# file, and .DirIcon.
#
#   packaging/appimage/build.sh
#
# The AppDir, target/AppDir, runs from wherever it is put, by its AppRun, and is what a Steam
# depot holds.
#
# The binary is built in a container from Containerfile beside this — Ubuntu 22.04, whose
# glibc 2.35 is the oldest the AppImage runs on — into target/appimage/, apart from the
# development build's target/. The same image holds the GStreamer that is carried, built from
# source, so its first build takes a while; later ones reuse it.
# SUPERSILVIA_APPIMAGE_BINARY names a binary built elsewhere instead; its glibc floor is still
# checked. The container runs under podman or docker, or the host's podman through flatpak-spawn
# from inside a distrobox. appimagetool (https://github.com/AppImage/appimagetool/releases) is
# found on PATH or at APPIMAGETOOL.
#
# The AppImage's binary carries no symbols. They are split off into
# target/supersilvia-<version>-linux-<arch>.debug, with the line tables the container's build
# adds to the `dist` profile, and that file is kept and never shipped: symbolize.sh beside this
# names a tester's backtrace with it.
#
# Beside it goes supersilvia-<version>-linux-libraries-source.tar, the source of the LGPL
# libraries it carries.
#
# The drivers, the C library, the sound and screen servers' clients, the fonts and the windowing
# libraries are deliberately NOT carried: they are the machine's, and
# packaging/linux/gstreamer/carry.sh lists them and stops the build at any other.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
cd "$root"

die() { echo "appimage: $*" >&2; exit 1; }
say() { echo "== $*"; }

IMAGE=localhost/supersilvia-appimage-build:22.04

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
[[ -n $version ]] || die "no version in Cargo.toml"
arch=$(uname -m)
appdir=$root/target/AppDir
out=$root/target/supersilvia-$version-linux-$arch.AppImage
symbols=$root/target/supersilvia-$version-linux-$arch.debug

# ------------------------------------------------------------------------------ the binary

if command -v podman >/dev/null; then runtime=(podman)
elif command -v docker >/dev/null; then runtime=(docker)
elif command -v flatpak-spawn >/dev/null && flatpak-spawn --host podman --version >/dev/null 2>&1; then
  runtime=(flatpak-spawn --host podman)
else
  die "no podman or docker to build in"
fi
say "building the build image $IMAGE with ${runtime[*]}"
"${runtime[@]}" build -q -t "$IMAGE" -f "$here/Containerfile" "$root/packaging/linux/gstreamer" >/dev/null
# Rootless podman maps the container's root to the caller, so what is written is the caller's;
# docker is asked to run as the caller instead. The checkout is mounted without relabelling, so
# its SELinux context stays as it is.
user=()
[[ ${runtime[0]} == docker ]] && user=(--user "$(id -u):$(id -g)")
inside() {
  "${runtime[@]}" run --rm ${user[@]+"${user[@]}"} --security-opt label=disable -v "$root:/src" -w /src \
    -e CARGO_HOME=/src/target/appimage/cargo-home -e CARGO_TARGET_DIR=/src/target/appimage \
    -e CARGO_PROFILE_DIST_DEBUG=line-tables-only -e CARGO_PROFILE_DIST_STRIP=none \
    "$IMAGE" "$@"
}

binary=${SUPERSILVIA_APPIMAGE_BINARY:-}
if [[ -z $binary ]]; then
  say "cargo build --profile dist on Ubuntu 22.04, into target/appimage"
  inside cargo build --locked --profile dist
  binary=$root/target/appimage/dist/supersilvia
fi
[[ -x $binary ]] || die "no binary at $binary"

# The symbols and line tables into a file of their own, compressed, and the binary that ships
# without them or the symbol table.
say "splitting the symbols into $symbols"
mkdir -p "$root/target/appimage"
objcopy --only-keep-debug --compress-debug-sections=zlib "$binary" "$symbols"
objcopy --strip-all "$binary" "$root/target/appimage/supersilvia"
binary=$root/target/appimage/supersilvia
du -h "$symbols"

# ------------------------------------------------------------------------------ the AppDir

say "assembling $appdir"
rm -rf "$appdir"
PREFIX=$appdir/usr SUPERSILVIA_BINARY=$binary "$root/packaging/linux/install.sh"
[[ -x $appdir/usr/bin/supersilvia ]] || die "install.sh laid down no binary"
say "carrying GStreamer"
inside packaging/linux/gstreamer/carry.sh /src/target/AppDir/usr

install -Dm644 "$appdir/usr/share/applications/supersilvia.desktop" "$appdir/supersilvia.desktop"
install -Dm644 "$root/assets/icon/supersilvia-256.png" "$appdir/supersilvia.png"
cp "$appdir/supersilvia.png" "$appdir/.DirIcon"

install -m755 "$root/packaging/linux/launch.sh" "$appdir/AppRun"

# ------------------------------------------------------------------------------ the AppImage

tool=${APPIMAGETOOL:-appimagetool}
command -v "$tool" >/dev/null || die "appimagetool not found: put it on PATH or name it in APPIMAGETOOL"
say "writing $out"
rm -f "$out"
# appimagetool is an AppImage itself, and one run where FUSE is not unpacks itself instead.
# zstd, the one compressor its mksquashfs has and one of the two its runtime reads, at level 19
# rather than 15 and in 1 MB blocks rather than squashfs's 128 KB: the larger block is most of
# what this takes off (packaging/README.md).
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=$arch "$tool" --comp zstd \
  --mksquashfs-opt -Xcompression-level --mksquashfs-opt 19 \
  --mksquashfs-opt -b --mksquashfs-opt 1M \
  "$appdir" "$out"
say "archiving the source of what it carries"
"$root/packaging/linux/gstreamer/sources.sh" "$version" "$root/target"
say "built"
du -h "$out"
