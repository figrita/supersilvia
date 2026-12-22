// SPDX-License-Identifier: AGPL-3.0-or-later

//! The third-party notices only Linux can give: which Rust crates this binary is built from,
//! and where its GStreamer comes from.
//!
//! The crates are `packaging/linux/rust-crates.txt`, which `scripts/crate-licenses.py` writes
//! for `x86_64-unknown-linux-gnu` and `tests/notices.rs` holds to Cargo.lock, compiled in so
//! a source build, the AppImage and the Flatpak all show the same text with no file to find.

/// Every Rust crate compiled in, its declared licence, and the licence texts their packages
/// carry.
pub const RUST_CRATES: &str = include_str!("../../../packaging/linux/rust-crates.txt");

/// GStreamer, which the AppImage carries and every other Linux build takes from the system.
pub const GSTREAMER: &str = "\
GStreamer
=========

supersilvia captures, decodes, encodes and plays video through GStreamer, which is free
software under the GNU Lesser General Public License, version 2.1 or later; each of its
plugins is under the LGPL or a more permissive licence.

The AppImage carries GStreamer and the libraries it uses, FFmpeg's decoders and GLib among
them, in usr/lib/. They are ordinary shared libraries, and you may put your own build of one
in its place: --appimage-extract unpacks the AppImage into a folder, which AppRun starts.
Every file carried, its source and its licence are in
usr/share/licenses/supersilvia/libraries/, and the sources themselves are beside the download,
in supersilvia-<version>-linux-libraries-source.tar.

A source build, an install and the Flatpak carry no GStreamer. They link the system's: a
distribution's packages, or the org.freedesktop.Platform runtime's in the Flatpak, under the
licence files installed beside it. Its source is at https://gstreamer.freedesktop.org/src/

Compiled into supersilvia itself are the Rust bindings to GStreamer (gstreamer-rs, MIT or
Apache-2.0) and GStreamer's NDI plugin from gst-plugins-rs (gst-plugin-ndi, MPL-2.0), both
listed with their licences under Rust crates.
";
