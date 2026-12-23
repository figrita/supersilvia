// SPDX-License-Identifier: AGPL-3.0-or-later

//! The services a machine has no use for, under the names the others have them by, so the
//! editor asks every machine the same thing.

/// No drops of its own: on macOS and Windows winit hears a file dropped on the window through
/// the system's drag and drop and hands it to egui as `DroppedFile`.
#[cfg(not(target_os = "linux"))]
pub mod filedrop {
    use crate::platform::filedrop::Drag;

    pub struct FileDrop;

    impl FileDrop {
        pub fn none() -> Self {
            Self
        }

        pub fn for_window(
            _window: &(impl raw_window_handle::HasDisplayHandle + raw_window_handle::HasWindowHandle),
            _wake: impl Fn() + Send + 'static,
        ) -> Self {
            Self
        }

        pub fn take(&self) -> Vec<Drag> {
            Vec::new()
        }

        pub fn stop(&mut self) {}
    }
}

/// No native menu bar: the egui one is Linux's, for the reasons `docs/decisions.md` gives, and
/// a Windows application draws its menus inside its own window. A `Bar` that cannot be made
/// keeps `App`'s one path through the menus free of the target's name — `install` answers
/// `None`, and nothing else can be reached.
#[cfg(not(target_os = "macos"))]
pub mod menu {
    use crate::platform::menu::Menu;

    /// A menu bar the operating system draws. There is none here, so there is no value of it.
    pub enum Bar {}

    impl Bar {
        pub fn install(_wake: impl Fn() + 'static) -> Option<Self> {
            None
        }

        pub fn show(&mut self, _menus: &[Menu]) {
            match *self {}
        }

        pub fn take(&self) -> Vec<usize> {
            match *self {}
        }

        pub fn pasteboard(&self) -> String {
            match *self {}
        }
    }
}

/// No loopback of its own: GStreamer opens every name, the loopback's included.
#[cfg(not(target_os = "macos"))]
pub mod audio {
    /// A loopback read without GStreamer. Never made here: every name, the loopback's included,
    /// is a source GStreamer opens.
    pub enum Tap {}

    impl Tap {
        /// `None`: GStreamer opens every name.
        pub fn open(_name: &str) -> Option<Result<Self, String>> {
            None
        }

        /// Never called.
        pub fn rate(&self) -> u32 {
            match *self {}
        }

        /// Never called.
        pub fn start(
            &mut self,
            _analyze: impl FnMut(&[f32]) + Send + 'static,
        ) -> Result<(), String> {
            match *self {}
        }
    }
}
