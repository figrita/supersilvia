#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Put the GStreamer build.sh built into a prefix beside the app, so the prefix runs from
# anywhere: the AppImage's AppDir, and the folder a Steam depot is. It runs in the build image.
#
#   carry.sh <prefix, with bin/supersilvia in it>
#
# packaging/gstreamer-plugins.txt says which plugins, and the libraries follow from what those
# and the app link. Each is found by its place beside the file that wants it, so nothing has to
# be set in the environment and no program the app starts inherits a library of ours.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
built=${GST_PREFIX:-/opt/supersilvia-gstreamer}
ubuntu=/usr/lib/x86_64-linux-gnu
die() { echo "carry: $*" >&2; exit 1; }
[[ $# -eq 1 && -x $1/bin/supersilvia ]] || die "usage: carry.sh <prefix with bin/supersilvia>"
to=$1
lib=$to/lib plugins=$to/lib/gstreamer-1.0 libexec=$to/libexec/gstreamer-1.0

# What the machine provides, and nothing here may be carried. The C library and compiler's; the
# drivers' side (libdrm, libva, whose driver refuses an older libva than its own); the servers'
# clients (PulseAudio, PipeWire, ALSA, udev); the fonts (fontconfig, freetype, harfbuzz); and four
# those pull in on every desktop, which two copies of in one process would serve nobody.
HOST=(
  libc.so.6 libm.so.6 libdl.so.2 libpthread.so.0 librt.so.1 libgcc_s.so.1 libstdc++.so.6
  ld-linux-x86-64.so.2
  libdrm.so.2 libva.so.2 libva-drm.so.2
  libpulse.so.0 libpipewire-0.3.so.0 libasound.so.2 libudev.so.1
  libfontconfig.so.1 libfreetype.so.6 libharfbuzz.so.0
  libz.so.1 libpng16.so.16 libffi.so.8 libpcre2-8.so.0
)
# The newest glibc anything here may ask for: Ubuntu 22.04's.
GLIBC_FLOOR=2.35

needed() { readelf -d "$1" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p'; }

rm -rf "$plugins" "$libexec"
install -d "$plugins" "$libexec" "$to/share/licenses/supersilvia/libraries"
features=()
while read -r feature plugin machines; do
  [[ -z $feature || $feature == '#'* ]] && continue
  [[ -z ${machines:-} || ,$machines, == *,linux,* ]] || continue
  [[ -f $built/lib/gstreamer-1.0/libgst$plugin.so ]] || die "no plugin $plugin was built, which $feature is in"
  install -m755 "$built/lib/gstreamer-1.0/libgst$plugin.so" "$plugins/"
  features+=("$feature $plugin")
done <"$here/../../gstreamer-plugins.txt"
install -m755 "$built/libexec/gstreamer-1.0/gst-plugin-scanner" "$libexec/"

queue=("$to/bin/supersilvia" "$libexec/gst-plugin-scanner" "$plugins"/*.so)
manifest=$to/share/licenses/supersilvia/libraries/README.txt
: >"$manifest.list"
for ((i = 0; i < ${#queue[@]}; i++)); do
  for name in $(needed "${queue[$i]}"); do
    printf '%s\n' "${HOST[@]}" | grep -qxF "$name" && continue
    [[ -f $lib/$name ]] && continue
    if [[ -f $built/lib/$name ]]; then
      install -m755 "$built/lib/$name" "$lib/$name"
    elif [[ -f $ubuntu/$name ]]; then
      install -m755 "$ubuntu/$name" "$lib/$name"
      package=$(dpkg -S "$(readlink -f "$ubuntu/$name")" "$ubuntu/$name" 2>/dev/null | head -n 1 | cut -d: -f1)
      [[ -n $package ]] || die "no package owns $name"
      printf '  %-22s Ubuntu 22.04 %s %s\n' "$name" "$package" "$(dpkg-query -W -f '${Version}' "$package")" >>"$manifest.list"
      install -m644 "/usr/share/doc/$package/copyright" "$to/share/licenses/supersilvia/libraries/$package.txt"
    else
      die "$(basename "${queue[$i]}") links $name, which was not built and Ubuntu does not have"
    fi
    queue+=("$lib/$name")
  done
done

# An RPATH rather than a RUNPATH, so an LD_LIBRARY_PATH of Steam's or the person's own does not
# put another GStreamer or GLib in place of the one these were built with.
strip --strip-unneeded "$lib"/*.so* "$plugins"/*.so "$libexec/gst-plugin-scanner"
patchelf --force-rpath --set-rpath '$ORIGIN' "$lib"/*.so*
patchelf --force-rpath --set-rpath '$ORIGIN/..' "$plugins"/*.so
patchelf --force-rpath --set-rpath '$ORIGIN/../../lib' "$libexec/gst-plugin-scanner"
patchelf --force-rpath --set-rpath '$ORIGIN/../lib' "$to/bin/supersilvia"

for file in "${queue[@]}"; do
  glibc=$(objdump -T "$file" | sed -n 's/.*GLIBC_\([0-9.]*\).*/\1/p' | sort -Vu | tail -n 1)
  [[ -z $glibc || $(printf '%s\n%s\n' "$glibc" "$GLIBC_FLOOR" | sort -V | tail -n 1) == "$GLIBC_FLOOR" ]] ||
    die "$(basename "$file") needs glibc $glibc, newer than $GLIBC_FLOOR"
done

cp -r "$built/share/licenses/." "$to/share/licenses/supersilvia/libraries/"
{
  echo "The libraries supersilvia carries for Linux, in lib/ and lib/gstreamer-1.0/"
  echo
  echo "GStreamer, GLib, FFmpeg and the others below are free software under the GNU LGPL 2.1 or"
  echo "later, or more permissive licences; each one's text is beside this file. They are"
  echo "ordinary shared libraries, and you may put your own build of one in its place."
  echo
  echo "Built for supersilvia from these sources, by packaging/linux/gstreamer/build.sh, and"
  echo "archived beside the download:"
  grep -v '^#' "$here/sources.txt" | awk 'NF { print "  " $1 "  " $3 }'
  echo
  echo "Taken as Ubuntu builds them:"
  sort -u "$manifest.list"
} >"$manifest"
rm "$manifest.list"

# Every feature that needs no hardware or server loads from here and from nowhere else. A GPU's
# codecs are registered only beside that GPU, and `supersilvia --check` asks after those.
install -m755 "$built/bin/gst-inspect-1.0" "$to/bin/gst-inspect-1.0"
patchelf --force-rpath --set-rpath '$ORIGIN/../lib' "$to/bin/gst-inspect-1.0"
registry=$(mktemp)
for row in "${features[@]}"; do
  read -r feature plugin <<<"$row"
  case $plugin in va | nvcodec) continue ;; esac
  [[ $feature == '*' ]] && feature=$plugin
  found=$(env -u GST_PLUGIN_PATH LD_LIBRARY_PATH="${HOST_PREFIX:-/opt/host-libraries}/lib" LD_BIND_NOW=1 \
    GST_REGISTRY_1_0="$registry" "$to/bin/gst-inspect-1.0" --plugin "$plugin" 2>/dev/null || true)
  grep -qF "$plugins/libgst$plugin.so" <<<"$found" || die "the plugin $plugin does not load from $plugins"
  [[ $feature == "$plugin" ]] || grep -qE "^ +$feature:" <<<"$found" || die "$plugin has no $feature"
done
rm -f "$to/bin/gst-inspect-1.0" "$registry"
echo "carried $(ls "$plugins" | wc -l) plugins and $(ls "$lib" | grep -c '\.so') libraries, $(du -sh "$lib" | cut -f1)"
