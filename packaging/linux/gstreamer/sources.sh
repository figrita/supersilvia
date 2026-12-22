#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# The source offer that travels beside the Linux download, as one archive: the source of every
# library sources.txt names, the scripts that build them, and SOURCE-OFFER.txt saying so. The
# AppImage carries LGPL libraries, whose source the LGPL has accompany it.
#
#   packaging/linux/gstreamer/sources.sh <supersilvia version> <folder>
#
# packaging/appimage/build.sh calls it. Every file is checked against sources.txt, and kept in
# target/appimage/sources for the next time.
set -euo pipefail
die() { echo "sources: $*" >&2; exit 1; }
[[ $# -eq 2 ]] || die "usage: sources.sh <supersilvia version> <folder>"
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../../.." && pwd)
name=supersilvia-$1-linux-libraries-source
cache=$root/target/appimage/sources
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$cache" "$stage/$name/build" "$2"
while read -r folder sum url; do
  [[ -z $folder || $folder == '#'* ]] && continue
  suffix=${url##*/}
  case $suffix in *.tar.*) suffix=tar.${suffix##*.tar.} ;; *) suffix=${suffix##*.} ;; esac
  file=$cache/$folder.$suffix
  if ! echo "$sum  $file" | sha256sum --check --quiet >/dev/null 2>&1; then
    curl -sSfL --retry 3 -o "$file" "$url"
    echo "$sum  $file" | sha256sum --check --quiet || die "$url does not match its checksum"
  fi
  cp "$file" "$stage/$name/"
done <"$here/sources.txt"
cp "$here"/{build.sh,carry.sh,sources.txt,pipewire-clock.patch} "$root/packaging/appimage/Containerfile" \
  "$root/packaging/gstreamer-plugins.txt" "$stage/$name/build/"
cat >"$stage/$name/SOURCE-OFFER.txt" <<TEXT
Source for the libraries inside supersilvia $1 for Linux
========================================================

The AppImage carries GStreamer and the libraries it uses in usr/lib/. GStreamer, GLib,
FFmpeg and several of the others are under the GNU Lesser General Public License 2.1 or
later. Their sources are the archives beside this file, exactly as their authors published
them; build/sources.txt has where each came from and its SHA-256.

build/ holds the scripts that built them, and pipewire-clock.patch, the one change made: it
is to PipeWire's GStreamer plugin. Containerfile starts from Ubuntu 22.04, whose own builds
of a few permissively licensed codecs are carried as they are;
usr/share/licenses/supersilvia/libraries/README.txt in the AppImage names each.

The app links them all dynamically, so any can be replaced by your own build: unpack the
AppImage with --appimage-extract, put the library in place, and start AppRun.

supersilvia's own source, under the GNU AGPL 3.0 or later, is at
https://github.com/figrita/supersilvia.
TEXT
tar -C "$stage" -cf "$2/$name.tar" "$name"
du -h "$2/$name.tar"
