// SPDX-License-Identifier: GPL-3.0-or-later
//! XInput (`xinputuap.dll`, `xinput1_4.dll`...): controllers.
//!
//! No host gamepads are wired up yet, so every slot reports "not
//! connected", which titles handle as a normal situation.

use crate::ExportAddr;

const ERROR_DEVICE_NOT_CONNECTED: u32 = 1167;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "XInputGetState" | "XInputGetStateEx" => not_connected2 as *const () as usize,
        "XInputSetState" => not_connected2 as *const () as usize,
        "XInputGetCapabilities" => not_connected3 as *const () as usize,
        "XInputGetBatteryInformation" => not_connected3 as *const () as usize,
        "XInputGetKeystroke" => not_connected3 as *const () as usize,
        "XInputGetAudioDeviceIds" => not_connected5 as *const () as usize,
        "XInputEnable" => enable as *const () as usize,
        _ => return None,
    };
    Some(f)
}

/// `XInputGetState(user, &state)`, `XInputSetState(user, &vibration)`.
extern "win64" fn not_connected2(_user: u32, _p: usize) -> u32 {
    ERROR_DEVICE_NOT_CONNECTED
}

extern "win64" fn not_connected3(_user: u32, _a: usize, _b: usize) -> u32 {
    ERROR_DEVICE_NOT_CONNECTED
}

extern "win64" fn not_connected5(_user: u32, _a: usize, _b: usize, _c: usize, _d: usize) -> u32 {
    ERROR_DEVICE_NOT_CONNECTED
}

extern "win64" fn enable(_enable: i32) {}
