#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Build the GStreamer the Linux bundle carries, from sources.txt, into one prefix. It runs in
# the container packaging/appimage/Containerfile describes and nowhere else, a step at a time so
# the image keeps the finished ones:
#
#   build.sh <step>
#
# Every option a module has is off but for the plugins packaging/gstreamer-plugins.txt names for
# Linux, so nothing is picked up because the container happens to have it.
#
# What talks to a driver or to the desktop is linked and left to the machine: libva, whose
# driver refuses an older libva than its own; libpipewire and libpulse, which match the server;
# libdrm, udev, fontconfig, freetype and harfbuzz. libva and libpipewire are built here only to
# link against, and the bundle leaves them out.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
prefix=${GST_PREFIX:-/opt/supersilvia-gstreamer}
# Linked against and never carried.
host=${HOST_PREFIX:-/opt/host-libraries}
work=${WORK:-/var/tmp/gstreamer-build}
export PKG_CONFIG_PATH=$prefix/lib/pkgconfig:$host/lib/pkgconfig
export LD_LIBRARY_PATH=$prefix/lib:$host/lib PATH=$prefix/bin:$PATH
export CFLAGS=-O2 CXXFLAGS=-O2

die() { echo "gstreamer: $*" >&2; exit 1; }

# Unpack the source whose folder starts with the name, checked, and stand in it.
enter() { # name
  local row folder sum url file
  row=$(grep -E "^$1-[0-9]" "$here/sources.txt") || die "no row for $1 in sources.txt"
  read -r folder sum url <<<"$row"
  file=$work/$folder.source
  mkdir -p "$work"
  curl -sSfL --retry 3 -o "$file" "$url"
  echo "$sum  $file" | sha256sum --check --quiet || die "$url does not match its checksum"
  tar -C "$work" -xf "$file"
  cd "$work/$folder"
  install -d "$prefix/share/licenses/$folder"
  find . -maxdepth 1 -type f \( -iname 'copying*' -o -iname 'licen[sc]e*' \) \
    -exec install -m644 -t "$prefix/share/licenses/$folder" {} +
}

meson_install() { # prefix options...
  local to=$1
  shift
  meson setup build --prefix="$to" --libdir=lib --buildtype=release --wrap-mode=nofallback "$@"
  ninja -C build
  meson install -C build --no-rebuild >/dev/null
  cd / && rm -rf "$work"
}

# One GStreamer module with every feature off but those named.
gst_module() { # module option=value...
  local module=$1 on=()
  shift
  enter "$module"
  for option in "$@"; do on+=("-D$option"); done
  meson_install "$prefix" --auto-features=disabled -Dpackage-origin=https://github.com/figrita/supersilvia \
    "${on[@]}"
}

case ${1:?usage: build.sh <step>} in
  glib)
    enter glib
    meson_install "$prefix" --auto-features=disabled -Dtests=false -Dintrospection=disabled -Dselinux=disabled \
      -Dlibmount=disabled -Dnls=disabled -Dman-pages=disabled -Dsysprof=disabled -Ddtrace=disabled
    enter libgudev
    meson_install "$prefix" -Dtests=disabled -Dvapi=disabled -Dintrospection=disabled -Dgtk_doc=false
    ;;
  text)
    enter cairo
    meson_install "$prefix" --auto-features=disabled -Dfreetype=enabled -Dfontconfig=enabled -Dpng=enabled \
      -Dzlib=enabled -Dtests=disabled
    enter fribidi
    meson_install "$prefix" -Ddocs=false -Dtests=false -Dbin=false
    enter pango
    meson_install "$prefix" --auto-features=disabled -Dfontconfig=enabled -Dfreetype=enabled -Dcairo=enabled \
      -Dintrospection=disabled -Dgtk_doc=false
    ;;
  codecs)
    enter orc
    meson_install "$prefix" --auto-features=disabled -Dtools=enabled -Dorc-test=enabled
    enter mpg123
    ./configure --prefix="$prefix" --disable-static --disable-components --enable-libmpg123
    make -j"$(nproc)" && make install >/dev/null && cd / && rm -rf "$work"
    enter dav1d
    meson_install "$prefix" -Denable_tools=false -Denable_tests=false
    ;;
  ffmpeg)
    # The LGPL half alone, and in it the decoders, what reads a stream for them and the one encoder a
    # film's sound is made with: no network, no file format, nothing found by looking at the machine.
    enter ffmpeg
    ./configure --prefix="$prefix" --disable-static --enable-shared --disable-autodetect --disable-programs \
      --disable-doc --disable-avdevice --disable-network --disable-encoders --enable-encoder=aac --disable-muxers --disable-demuxers \
      --disable-protocols --disable-devices --disable-filters --disable-hwaccels --disable-debug
    make -j"$(nproc)" && make install >/dev/null && cd / && rm -rf "$work"
    ;;
  host)
    enter libva
    meson_install "$host" -Dwith_x11=no -Dwith_glx=no -Dwith_wayland=no -Ddriverdir=/usr/lib/dri
    ;;
  core)
    gst_module gstreamer gst_parse=true registry=true tools=enabled option-parsing=true
    gst_module gst-plugins-base app=enabled audioconvert=enabled audioresample=enabled playback=enabled \
      typefind=enabled pbtypes=enabled videoconvertscale=enabled videorate=enabled videotestsrc=enabled \
      ogg=enabled opus=enabled vorbis=enabled pango=enabled drm=enabled orc=enabled tools=enabled
    ;;
  plugins)
    gst_module gst-plugins-good audioparsers=enabled avi=enabled deinterlace=enabled flac=enabled flv=enabled id3demux=enabled isomp4=enabled \
      jpeg=enabled matroska=enabled mpg123=enabled png=enabled pulse=enabled videofilter=enabled vpx=enabled \
      wavparse=enabled v4l2=enabled v4l2-gudev=enabled orc=enabled asm=enabled
    gst_module gst-plugins-bad aiff=enabled codecalpha=enabled jpegformat=enabled mpegdemux=enabled mpegtsdemux=enabled videoparsers=enabled drm=enabled udev=enabled \
      va=enabled nvcodec=enabled orc=enabled
    gst_module gst-plugins-ugly asfdemux=enabled orc=enabled
    enter gst-libav
    meson_install "$prefix" --auto-features=disabled
    ;;
  pipewire)
    enter pipewire
    # The plugin alone is carried; the library it links is the machine's.
    patch -p1 <"$here/pipewire-clock.patch"
    meson setup build --prefix="$host" --libdir=lib --buildtype=release --auto-features=disabled \
      -Dgstreamer=enabled -Dgstreamer-device-provider=enabled -Dsession-managers=[] -Dspa-plugins=enabled
    ninja -C build src/gst/libgstpipewire.so
    install -Dm755 build/src/gst/libgstpipewire.so "$prefix/lib/gstreamer-1.0/libgstpipewire.so"
    cd / && rm -rf "$work"
    ;;
  rust)
    # AV1 without a GPU that decodes it, by the plugin the other two bundles have.
    enter gst-plugin-dav1d
    cargo build --release --target-dir "$work/target"
    install -Dm755 "$work/target/release/libgstdav1d.so" "$prefix/lib/gstreamer-1.0/libgstdav1d.so"
    cd / && rm -rf "$work"
    ;;
  *) die "no step called $1" ;;
esac
