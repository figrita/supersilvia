// SPDX-License-Identifier: AGPL-3.0-or-later

//! The screen kept on, by asking the desktop portal to inhibit idling and suspend. A desktop
//! with no such portal, `cage` among them, is left to its own settings, and the log says so.

use ashpd::desktop::inhibit::{InhibitFlags, InhibitProxy};

/// Keep the screen on and the computer from sleeping until the process ends.
pub fn keep(reason: &'static str) {
    super::portal::runtime().spawn(async move {
        let asked = async {
            let proxy = InhibitProxy::new().await?;
            let flags = InhibitFlags::Idle | InhibitFlags::Suspend;
            let request = proxy.inhibit(None, flags, reason).await?;
            Ok::<_, ashpd::Error>((proxy, request))
        };
        match asked.await {
            // Both are held for good: the desktop lets go of it with the connection.
            Ok(_held) => std::future::pending::<()>().await,
            Err(e) => log::warn!("the desktop was not asked to keep the screen on: {e}"),
        }
    });
}
