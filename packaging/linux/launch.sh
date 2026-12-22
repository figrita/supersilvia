#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Starts supersilvia from the folder this is in, wherever that is: the AppImage's AppRun, and
# what Steam runs in a depot of the same folder. The GStreamer beside the app finds itself
# (packaging/linux/gstreamer/carry.sh); what is set here only keeps the system's apart from it.
here=$(dirname "$(readlink -f "$0")")
export PATH="$here/usr/bin:$PATH"
export XDG_DATA_DIRS="$here/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
# Plugins of the system's or the person's own GStreamer are built against another one.
unset GST_PLUGIN_PATH GST_PLUGIN_PATH_1_0 GST_PLUGIN_SYSTEM_PATH GST_PLUGIN_SYSTEM_PATH_1_0 \
  GST_PLUGIN_SCANNER GST_PLUGIN_SCANNER_1_0 GST_REGISTRY
# And the list GStreamer keeps of its plugins is one file for every GStreamer app otherwise.
export GST_REGISTRY_1_0="${XDG_CACHE_HOME:-$HOME/.cache}/supersilvia/gstreamer.bin"
exec "$here/usr/bin/supersilvia" "$@"
