// SPDX-License-Identifier: GPL-3.0-or-later
//! XInput (`xinputuap.dll`, `xinput1_4.dll`...): controllers, backed by the
//! host's gamepads (see `gamepad.rs`).

use crate::gamepad::{self, xb, Gamepad};
use crate::ExportAddr;

const ERROR_SUCCESS: u32 = 0;
const ERROR_DEVICE_NOT_CONNECTED: u32 = 1167;
const ERROR_EMPTY: u32 = 4306;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "XInputGetState" => get_state as *const () as usize,
        "XInputGetStateEx" => get_state_ex as *const () as usize,
        "XInputSetState" => set_state as *const () as usize,
        "XInputGetCapabilities" => get_capabilities as *const () as usize,
        "XInputGetBatteryInformation" => get_battery_information as *const () as usize,
        "XInputGetKeystroke" => get_keystroke as *const () as usize,
        "XInputGetAudioDeviceIds" => get_audio_device_ids as *const () as usize,
        "XInputEnable" => enable as *const () as usize,
        _ => return None,
    };
    Some(f)
}

/// `XINPUT_STATE`.
#[repr(C)]
struct State {
    packet: u32,
    gamepad: Gamepad,
}

unsafe fn fill_state(user: u32, out: *mut State, guide: bool) -> u32 {
    let Some((packet, mut pad)) = gamepad::poll(user) else {
        return ERROR_DEVICE_NOT_CONNECTED;
    };
    if !guide {
        pad.buttons &= !xb::GUIDE;
    }
    if !out.is_null() {
        out.write(State { packet, gamepad: pad });
    }
    ERROR_SUCCESS
}

/// `XInputGetState(user, &state)`.
unsafe extern "win64" fn get_state(user: u32, out: *mut State) -> u32 {
    fill_state(user, out, false)
}

/// `XInputGetStateEx`: also reports the guide button.
unsafe extern "win64" fn get_state_ex(user: u32, out: *mut State) -> u32 {
    fill_state(user, out, true)
}

fn connected(user: u32) -> bool {
    gamepad::poll(user).is_some()
}

/// `XInputSetState(user, &vibration)`: accepted; rumble isn't wired up yet.
extern "win64" fn set_state(user: u32, _vibration: usize) -> u32 {
    if connected(user) {
        ERROR_SUCCESS
    } else {
        ERROR_DEVICE_NOT_CONNECTED
    }
}

/// `XINPUT_CAPABILITIES`.
#[repr(C)]
struct Capabilities {
    kind: u8,
    sub_type: u8,
    flags: u16,
    gamepad: Gamepad,
    vibration: [u16; 2],
}

/// `XInputGetCapabilities(user, flags, &caps)`: a standard gamepad.
unsafe extern "win64" fn get_capabilities(user: u32, _flags: u32, out: *mut Capabilities) -> u32 {
    if !connected(user) {
        return ERROR_DEVICE_NOT_CONNECTED;
    }
    if !out.is_null() {
        out.write(Capabilities {
            kind: 1,     // XINPUT_DEVTYPE_GAMEPAD
            sub_type: 1, // XINPUT_DEVSUBTYPE_GAMEPAD
            flags: 0,
            gamepad: Gamepad {
                buttons: 0xF3FF,
                left_trigger: 255,
                right_trigger: 255,
                thumb_lx: -64,
                thumb_ly: -64,
                thumb_rx: -64,
                thumb_ry: -64,
            },
            vibration: [0, 0],
        });
    }
    ERROR_SUCCESS
}

/// `XInputGetBatteryInformation(user, devType, &info)`: wired, full.
unsafe extern "win64" fn get_battery_information(user: u32, _dev: u8, out: *mut [u8; 2]) -> u32 {
    if !connected(user) {
        return ERROR_DEVICE_NOT_CONNECTED;
    }
    if !out.is_null() {
        *out = [1, 3]; // BATTERY_TYPE_WIRED, BATTERY_LEVEL_FULL
    }
    ERROR_SUCCESS
}

/// `XInputGetKeystroke(user, reserved, &keystroke)`: no keystroke queue yet.
extern "win64" fn get_keystroke(user: u32, _reserved: u32, _out: usize) -> u32 {
    if user == 0xFF || connected(user) {
        ERROR_EMPTY
    } else {
        ERROR_DEVICE_NOT_CONNECTED
    }
}

extern "win64" fn get_audio_device_ids(_user: u32, _a: usize, _b: usize, _c: usize, _d: usize) -> u32 {
    ERROR_DEVICE_NOT_CONNECTED
}

extern "win64" fn enable(_enable: i32) {}
