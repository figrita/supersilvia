#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Cross-compile supersilvia's Spout peer (examples/spout_peer.rs) and tests/syphon.rs for
# Windows, in the environment packaging/windows/build.sh builds the app in, and put them in the
# folder it assembled: dist/windows/supersilvia/bin/spout_peer.exe and syphon_test.exe, beside
# GStreamer's DLLs, with any library they import that the folder lacks.
#
#   packaging/windows/build.sh
#   packaging/windows/spout-interop/build-peers.sh
#
# SUPERSILVIA_PROFILE is the Cargo profile, as for build.sh; `dist` by default.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
exec "$here/../build-tests.sh" --example spout_peer --test syphon
