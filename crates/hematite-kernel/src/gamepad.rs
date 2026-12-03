// SPDX-License-Identifier: GPL-3.0-or-later
//! Host gamepads through Linux evdev, as XInput sees them.
//!
//! Devices under `/dev/input/event*` that report gamepad buttons
//! (`BTN_SOUTH`...) are picked up (rescanned every two seconds, so hotplug
//! works) and read without blocking whenever a title polls. Up to four, in
//! device order, become XInput users 0-3. Users get access to gamepads of
//! the active session through systemd's `uaccess`, so no setup is needed.
//!
//! The mapping follows the Xbox layout of the kernel's xpad driver: A/B on
//! `BTN_SOUTH`/`BTN_EAST`, X/Y on `BTN_X`/`BTN_Y`; sticks and triggers are
//! scaled from the device's reported ranges, with Y axes flipped (evdev
//! points down, XInput up); the d-pad comes from either the hat axes or the
//! `BTN_DPAD_*` buttons.

use std::ffi::CString;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::sys::{close, read};

extern "C" {
    fn open(path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    fn ioctl(fd: i32, request: u64, ...) -> i32;
    fn __errno_location() -> *mut i32;
}

const O_RDONLY: i32 = 0;
const O_NONBLOCK: i32 = 0o4000;
const O_CLOEXEC: i32 = 0o2_000_000;
const EAGAIN: i32 = 11;

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;

const BTN_SOUTH: u16 = 0x130;
const BTN_EAST: u16 = 0x131;
const BTN_X: u16 = 0x133;
const BTN_Y: u16 = 0x134;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_TL2: u16 = 0x138;
const BTN_TR2: u16 = 0x139;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_MODE: u16 = 0x13c;
const BTN_THUMBL: u16 = 0x13d;
const BTN_THUMBR: u16 = 0x13e;
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_DOWN: u16 = 0x221;
const BTN_DPAD_LEFT: u16 = 0x222;
const BTN_DPAD_RIGHT: u16 = 0x223;

const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
const ABS_RX: u16 = 0x03;
const ABS_RY: u16 = 0x04;
const ABS_RZ: u16 = 0x05;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

/// XInput button bits.
pub(crate) mod xb {
    pub const DPAD_UP: u16 = 0x0001;
    pub const DPAD_DOWN: u16 = 0x0002;
    pub const DPAD_LEFT: u16 = 0x0004;
    pub const DPAD_RIGHT: u16 = 0x0008;
    pub const START: u16 = 0x0010;
    pub const BACK: u16 = 0x0020;
    pub const LEFT_THUMB: u16 = 0x0040;
    pub const RIGHT_THUMB: u16 = 0x0080;
    pub const LEFT_SHOULDER: u16 = 0x0100;
    pub const RIGHT_SHOULDER: u16 = 0x0200;
    /// Only reported by `XInputGetStateEx`.
    pub const GUIDE: u16 = 0x0400;
    pub const A: u16 = 0x1000;
    pub const B: u16 = 0x2000;
    pub const X: u16 = 0x4000;
    pub const Y: u16 = 0x8000;
}

/// `XINPUT_GAMEPAD`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Gamepad {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
}

const _: () = assert!(std::mem::size_of::<Gamepad>() == 12);

/// An axis's range (`struct input_absinfo`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

/// Position in `[min, max]` mapped onto the full i16 range.
fn scale_stick(v: i32, info: &AbsInfo) -> i16 {
    let span = info.maximum as i64 - info.minimum as i64;
    if span <= 0 {
        return 0;
    }
    let t = (v as i64 - info.minimum as i64).clamp(0, span);
    (t * 65535 / span - 32768) as i16
}

/// Flip a Y axis (evdev: positive is down; XInput: positive is up).
fn flip(v: i16) -> i16 {
    (-(v as i32) - 1).clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

fn scale_trigger(v: i32, info: &AbsInfo) -> u8 {
    let span = info.maximum as i64 - info.minimum as i64;
    if span <= 0 {
        return 0;
    }
    ((v as i64 - info.minimum as i64).clamp(0, span) * 255 / span) as u8
}

/// One controller's state machine (testable without a device).
#[derive(Default)]
struct PadState {
    abs: [AbsInfo; 0x12],
    pad: Gamepad,
    /// D-pad bits from the hat axes and from `BTN_DPAD_*`, kept apart.
    hat: u16,
    dpad_buttons: u16,
    other_buttons: u16,
    packet: u32,
}

impl PadState {
    fn apply(&mut self, kind: u16, code: u16, value: i32) {
        match kind {
            EV_KEY => {
                let (bits, set) = match code {
                    BTN_DPAD_UP => (xb::DPAD_UP, &mut self.dpad_buttons),
                    BTN_DPAD_DOWN => (xb::DPAD_DOWN, &mut self.dpad_buttons),
                    BTN_DPAD_LEFT => (xb::DPAD_LEFT, &mut self.dpad_buttons),
                    BTN_DPAD_RIGHT => (xb::DPAD_RIGHT, &mut self.dpad_buttons),
                    _ => {
                        let bit = match code {
                            BTN_SOUTH => xb::A,
                            BTN_EAST => xb::B,
                            BTN_X => xb::X,
                            BTN_Y => xb::Y,
                            BTN_TL => xb::LEFT_SHOULDER,
                            BTN_TR => xb::RIGHT_SHOULDER,
                            BTN_SELECT => xb::BACK,
                            BTN_START => xb::START,
                            BTN_MODE => xb::GUIDE,
                            BTN_THUMBL => xb::LEFT_THUMB,
                            BTN_THUMBR => xb::RIGHT_THUMB,
                            // Digital triggers (no analog axis).
                            BTN_TL2 => {
                                self.pad.left_trigger = if value != 0 { 255 } else { 0 };
                                self.packet += 1;
                                return;
                            }
                            BTN_TR2 => {
                                self.pad.right_trigger = if value != 0 { 255 } else { 0 };
                                self.packet += 1;
                                return;
                            }
                            _ => return,
                        };
                        (bit, &mut self.other_buttons)
                    }
                };
                if value != 0 {
                    *set |= bits;
                } else {
                    *set &= !bits;
                }
            }
            EV_ABS => {
                let Some(info) = self.abs.get(code as usize).copied() else {
                    return;
                };
                match code {
                    ABS_X => self.pad.thumb_lx = scale_stick(value, &info),
                    ABS_Y => self.pad.thumb_ly = flip(scale_stick(value, &info)),
                    ABS_RX => self.pad.thumb_rx = scale_stick(value, &info),
                    ABS_RY => self.pad.thumb_ry = flip(scale_stick(value, &info)),
                    ABS_Z => self.pad.left_trigger = scale_trigger(value, &info),
                    ABS_RZ => self.pad.right_trigger = scale_trigger(value, &info),
                    ABS_HAT0X => {
                        self.hat &= !(xb::DPAD_LEFT | xb::DPAD_RIGHT);
                        self.hat |= match value.signum() {
                            -1 => xb::DPAD_LEFT,
                            1 => xb::DPAD_RIGHT,
                            _ => 0,
                        };
                    }
                    ABS_HAT0Y => {
                        self.hat &= !(xb::DPAD_UP | xb::DPAD_DOWN);
                        self.hat |= match value.signum() {
                            -1 => xb::DPAD_UP,
                            1 => xb::DPAD_DOWN,
                            _ => 0,
                        };
                    }
                    _ => return,
                }
            }
            _ => return,
        }
        self.pad.buttons = self.hat | self.dpad_buttons | self.other_buttons;
        self.packet = self.packet.wrapping_add(1);
    }
}

struct Device {
    fd: i32,
    path: PathBuf,
    state: PadState,
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe { close(self.fd) };
    }
}

struct Pads {
    devices: Vec<Device>,
    last_scan: Option<Instant>,
    /// Input devices already found not to be gamepads (keyboards, mice,
    /// buttons...), by node path and inode. Closing an input device is slow
    /// (the kernel waits for its readers), so they aren't opened again on
    /// every rescan. A node that disappears or is recreated (another inode)
    /// is checked again; one that couldn't be opened (permissions not set
    /// yet after hotplug) isn't remembered.
    not_pads: Vec<(PathBuf, u64)>,
}

static PADS: Mutex<Pads> = Mutex::new(Pads {
    devices: Vec::new(),
    last_scan: None,
    not_pads: Vec::new(),
});

const fn ioc_read(nr: u64, size: u64) -> u64 {
    (2 << 30) | (size << 16) | ((b'E' as u64) << 8) | nr
}

/// What opening an input device found.
enum Probe {
    Pad(Box<Device>),
    /// Not a gamepad: the inode of the device that was checked (`None` if
    /// it couldn't be read; such a device isn't remembered).
    NotPad(Option<u64>),
    /// Couldn't open it (yet): try again on the next scan.
    Unavailable,
}

/// Open `path` and keep it if it's a gamepad.
fn open_gamepad(path: &std::path::Path) -> Probe {
    let Ok(c) = CString::new(path.as_os_str().as_encoded_bytes()) else {
        return Probe::Unavailable;
    };
    let fd = unsafe { open(c.as_ptr(), O_RDONLY | O_NONBLOCK | O_CLOEXEC) };
    if fd < 0 {
        return Probe::Unavailable;
    }
    let mut keys = [0u8; 96]; // KEY_MAX / 8
                              // A failed query (EINTR, say) isn't an answer: try again next scan
                              // rather than remembering the device as "not a gamepad".
    if unsafe { ioctl(fd, ioc_read(0x20 + EV_KEY as u64, keys.len() as u64), keys.as_mut_ptr()) } < 0 {
        unsafe { close(fd) };
        return Probe::Unavailable;
    }
    let is_pad = keys[(BTN_SOUTH / 8) as usize] & (1 << (BTN_SOUTH % 8)) != 0;
    if !is_pad {
        // Remember the device actually checked, not whatever the path names.
        let ino = {
            use std::os::unix::fs::MetadataExt;
            let f = std::mem::ManuallyDrop::new(unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd) });
            f.metadata().map(|m| m.ino()).ok()
        };
        unsafe { close(fd) };
        return Probe::NotPad(ino);
    }
    let mut state = PadState::default();
    for code in [ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ, ABS_HAT0X, ABS_HAT0Y] {
        let mut info = AbsInfo::default();
        let ok = unsafe {
            ioctl(
                fd,
                ioc_read(0x40 + code as u64, std::mem::size_of::<AbsInfo>() as u64),
                &mut info as *mut AbsInfo,
            )
        } >= 0;
        if ok {
            state.abs[code as usize] = info;
            // Start from the current position (sticks may rest off-centre).
            state.apply(EV_ABS, code, info.value);
        }
    }
    let mut name = [0u8; 128];
    unsafe { ioctl(fd, ioc_read(0x06, name.len() as u64), name.as_mut_ptr()) };
    let name = String::from_utf8_lossy(name.split(|&b| b == 0).next().unwrap_or(&[])).into_owned();
    eprintln!("hematite: gamepad connected: {name} ({})", path.display());
    Probe::Pad(Box::new(Device {
        fd,
        path: path.to_path_buf(),
        state,
    }))
}

fn rescan(pads: &mut Pads) {
    let Ok(dir) = std::fs::read_dir("/dev/input") else {
        return;
    };
    let mut paths: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("event")))
        .collect();
    paths.sort_by_key(|p| {
        p.file_name()
            .and_then(|n| n.to_string_lossy().trim_start_matches("event").parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    });
    use std::os::unix::fs::MetadataExt;
    // A node whose identity can't be read matches nothing in the cache.
    let inode = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.ino()).ok();
    let current: Vec<(PathBuf, Option<u64>)> = paths.iter().map(|p| (p.clone(), inode(p))).collect();
    pads.not_pads
        .retain(|(p, i)| current.iter().any(|(q, j)| q == p && *j == Some(*i)));
    for (p, ino) in current {
        if pads.devices.len() >= 4 {
            break;
        }
        if pads.devices.iter().any(|d| d.path == p) || pads.not_pads.iter().any(|(q, i)| *q == p && Some(*i) == ino) {
            continue;
        }
        match open_gamepad(&p) {
            Probe::Pad(d) => pads.devices.push(*d),
            Probe::NotPad(Some(checked)) => pads.not_pads.push((p, checked)),
            Probe::NotPad(None) => {}
            Probe::Unavailable => {}
        }
    }
}

/// Read pending events; drop devices that went away.
fn drain(pads: &mut Pads) {
    pads.devices.retain_mut(|d| {
        let mut buf = [0u8; 24 * 64]; // struct input_event is 24 bytes
        loop {
            let n = unsafe { read(d.fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n < 0 {
                let errno = unsafe { *__errno_location() };
                if errno == EAGAIN {
                    return true;
                }
                eprintln!("hematite: gamepad disconnected ({})", d.path.display());
                return false;
            }
            if n == 0 {
                return true;
            }
            for ev in buf[..n as usize].as_chunks::<24>().0 {
                let kind = u16::from_ne_bytes([ev[16], ev[17]]);
                let code = u16::from_ne_bytes([ev[18], ev[19]]);
                let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
                d.state.apply(kind, code, value);
            }
        }
    });
}

/// The state of XInput user `user` (0-3): (packet number, gamepad), or
/// `None` when no controller is in that slot.
pub(crate) fn poll(user: u32) -> Option<(u32, Gamepad)> {
    let mut pads = PADS.lock().unwrap_or_else(|e| e.into_inner());
    if pads.last_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
        pads.last_scan = Some(Instant::now());
        rescan(&mut pads);
    }
    drain(&mut pads);
    pads.devices.get(user as usize).map(|d| (d.state.packet, d.state.pad))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad() -> PadState {
        let mut s = PadState::default();
        let stick = AbsInfo {
            minimum: -32768,
            maximum: 32767,
            ..AbsInfo::default()
        };
        let trigger = AbsInfo {
            minimum: 0,
            maximum: 1023,
            ..AbsInfo::default()
        };
        let hat = AbsInfo {
            minimum: -1,
            maximum: 1,
            ..AbsInfo::default()
        };
        for c in [ABS_X, ABS_Y, ABS_RX, ABS_RY] {
            s.abs[c as usize] = stick;
        }
        s.abs[ABS_Z as usize] = trigger;
        s.abs[ABS_RZ as usize] = trigger;
        s.abs[ABS_HAT0X as usize] = hat;
        s.abs[ABS_HAT0Y as usize] = hat;
        s
    }

    #[test]
    fn buttons_and_dpad() {
        let mut s = pad();
        s.apply(EV_KEY, BTN_SOUTH, 1);
        s.apply(EV_KEY, BTN_START, 1);
        s.apply(EV_ABS, ABS_HAT0Y, -1);
        assert_eq!(s.pad.buttons, xb::A | xb::START | xb::DPAD_UP);
        s.apply(EV_ABS, ABS_HAT0Y, 0);
        s.apply(EV_KEY, BTN_DPAD_LEFT, 1);
        s.apply(EV_KEY, BTN_SOUTH, 0);
        assert_eq!(s.pad.buttons, xb::START | xb::DPAD_LEFT);
        let before = s.packet;
        s.apply(EV_KEY, BTN_Y, 1);
        assert!(s.packet > before, "the packet number changes with the state");
    }

    #[test]
    fn sticks_and_triggers_scale() {
        let mut s = pad();
        s.apply(EV_ABS, ABS_X, 32767);
        s.apply(EV_ABS, ABS_Y, -32768); // pushed up
        s.apply(EV_ABS, ABS_Z, 1023);
        s.apply(EV_ABS, ABS_RZ, 0);
        assert_eq!((s.pad.thumb_lx, s.pad.thumb_ly), (32767, 32767));
        assert_eq!((s.pad.left_trigger, s.pad.right_trigger), (255, 0));
        // A 0..255 stick (some HID pads) still centres near zero.
        let info = AbsInfo {
            minimum: 0,
            maximum: 255,
            ..AbsInfo::default()
        };
        assert!(scale_stick(128, &info).abs() < 200);
        assert_eq!(scale_stick(0, &info), -32768);
    }
}
