// SPDX-License-Identifier: GPL-3.0-or-later
//! XAudio2 before audio exists.
//!
//! `XAudio2Create` (export ordinal 1 of `xaudio2_9.dll`) fails, which is what
//! Windows reports without a usable audio device; titles then run silently.

use crate::ExportAddr;

const XAUDIO2_E_DEVICE_INVALIDATED: i32 = 0x8896_0004u32 as i32;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    match name {
        "XAudio2Create" => Some(xaudio2_create as *const () as usize),
        _ => None,
    }
}

pub fn resolve_ordinal(ordinal: u16) -> Option<ExportAddr> {
    match ordinal {
        1 => Some(xaudio2_create as *const () as usize),
        _ => None,
    }
}

/// `XAudio2Create(&xaudio2, flags, processor)`.
unsafe extern "win64" fn xaudio2_create(out: *mut usize, _flags: u32, _processor: u32) -> i32 {
    crate::com::note_once("audio isn't available yet; XAudio2Create reports no device".into());
    if !out.is_null() {
        *out = 0;
    }
    XAUDIO2_E_DEVICE_INVALIDATED
}
