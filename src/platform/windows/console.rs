// SPDX-License-Identifier: AGPL-3.0-or-later

//! The terminal the app was started from, on Windows. The executable is of the *windows*
//! subsystem (`main.rs`), so Explorer opens no console window beside it; the price is that a
//! terminal's own console is not joined either, and what is printed goes nowhere until it is.
//!
//! **A redirected stream is left where it was sent.** `supersilvia --version > v.txt`, a pipe
//! and a CI step that captures its output hand the process a file or a pipe, which it writes
//! to as any program does; joining a console may put the console's handle over it, so what was
//! there is read first and put back. Only a file or a pipe counts: any other handle, `NUL`
//! among them, is taken for a console's leftover.
//!
//! The shell does not wait for a program of this subsystem, so its next prompt comes before
//! what the program prints.

use std::fs::OpenOptions;
use std::os::windows::io::IntoRawHandle as _;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
    STD_OUTPUT_HANDLE, SetStdHandle,
};

/// Print to the terminal the app was started from, where there is one and the stream was not
/// sent elsewhere. Called before anything is printed.
pub fn attach() {
    let streams = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|stream| (stream, redirected(stream)));
    // SAFETY: the call takes no pointer; it fails where the parent has no console or this
    // process already has one, and changes nothing then.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
        return;
    }
    for (stream, sent) in streams {
        let handle = sent.or_else(|| {
            let console = OpenOptions::new().read(true).write(true).open("CONOUT$");
            console.ok().map(|c| HANDLE(c.into_raw_handle()))
        });
        if let Some(handle) = handle {
            // SAFETY: the handle is open and is never closed: it is either the one the process
            // was started with or the console's, given up by the `File` that opened it.
            let _ = unsafe { SetStdHandle(stream, handle) };
        }
    }
}

/// The file or pipe `stream` was sent to by whoever started the process.
fn redirected(stream: STD_HANDLE) -> Option<HANDLE> {
    // SAFETY: the call takes one of the system's own stream names and only reads.
    let handle = unsafe { GetStdHandle(stream) }.ok()?;
    // SAFETY: the call only asks what the handle is, and answers *unknown* for one that is not
    // open.
    let kind = unsafe { GetFileType(handle) };
    (kind == FILE_TYPE_DISK || kind == FILE_TYPE_PIPE).then_some(handle)
}
