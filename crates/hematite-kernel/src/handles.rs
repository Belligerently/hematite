// SPDX-License-Identifier: GPL-3.0-or-later
//! Guest HANDLE values.
//!
//! For now only the three standard streams exist. They are encoded so they can
//! never collide with a real pointer or with INVALID_HANDLE_VALUE (-1). A proper
//! handle table (files, events, threads...) replaces this once those exist.

pub type Handle = usize;

pub const INVALID_HANDLE_VALUE: Handle = usize::MAX;
const FD_HANDLE_BASE: Handle = 0x1000;

/// STD_INPUT_HANDLE / STD_OUTPUT_HANDLE / STD_ERROR_HANDLE as passed in a DWORD.
pub fn std_handle(which: u32) -> Option<Handle> {
    let fd = match which as i32 {
        -10 => 0,
        -11 => 1,
        -12 => 2,
        _ => return None,
    };
    Some(FD_HANDLE_BASE + fd * 4)
}

/// The host file descriptor behind a handle, if it is one of ours.
pub fn fd_of(h: Handle) -> Option<i32> {
    if (FD_HANDLE_BASE..FD_HANDLE_BASE + 12).contains(&h) && (h - FD_HANDLE_BASE) % 4 == 0 {
        Some(((h - FD_HANDLE_BASE) / 4) as i32)
    } else {
        None
    }
}
