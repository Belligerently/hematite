// SPDX-License-Identifier: GPL-3.0-or-later
//! Host keys in Windows terms: virtual-key codes and set-1 scan codes, as
//! UWP key events carry them.

use winit::keyboard::KeyCode;

/// A key as Windows sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WinKey {
    /// `VirtualKey` / `VK_*`.
    pub vk: u8,
    /// Set-1 scan code.
    pub scan: u8,
    /// Extended key (0xE0 prefix): arrows, the right-hand modifiers...
    pub extended: bool,
}

const fn k(vk: u8, scan: u8) -> Option<WinKey> {
    Some(WinKey {
        vk,
        scan,
        extended: false,
    })
}

const fn e(vk: u8, scan: u8) -> Option<WinKey> {
    Some(WinKey {
        vk,
        scan,
        extended: true,
    })
}

/// Shift, Ctrl and Alt are reported as the generic keys, as UWP does.
pub(crate) fn from_keycode(code: KeyCode) -> Option<WinKey> {
    use KeyCode::*;
    match code {
        KeyA => k(0x41, 0x1E),
        KeyB => k(0x42, 0x30),
        KeyC => k(0x43, 0x2E),
        KeyD => k(0x44, 0x20),
        KeyE => k(0x45, 0x12),
        KeyF => k(0x46, 0x21),
        KeyG => k(0x47, 0x22),
        KeyH => k(0x48, 0x23),
        KeyI => k(0x49, 0x17),
        KeyJ => k(0x4A, 0x24),
        KeyK => k(0x4B, 0x25),
        KeyL => k(0x4C, 0x26),
        KeyM => k(0x4D, 0x32),
        KeyN => k(0x4E, 0x31),
        KeyO => k(0x4F, 0x18),
        KeyP => k(0x50, 0x19),
        KeyQ => k(0x51, 0x10),
        KeyR => k(0x52, 0x13),
        KeyS => k(0x53, 0x1F),
        KeyT => k(0x54, 0x14),
        KeyU => k(0x55, 0x16),
        KeyV => k(0x56, 0x2F),
        KeyW => k(0x57, 0x11),
        KeyX => k(0x58, 0x2D),
        KeyY => k(0x59, 0x15),
        KeyZ => k(0x5A, 0x2C),
        Digit1 => k(0x31, 0x02),
        Digit2 => k(0x32, 0x03),
        Digit3 => k(0x33, 0x04),
        Digit4 => k(0x34, 0x05),
        Digit5 => k(0x35, 0x06),
        Digit6 => k(0x36, 0x07),
        Digit7 => k(0x37, 0x08),
        Digit8 => k(0x38, 0x09),
        Digit9 => k(0x39, 0x0A),
        Digit0 => k(0x30, 0x0B),
        Escape => k(0x1B, 0x01),
        Enter => k(0x0D, 0x1C),
        Backspace => k(0x08, 0x0E),
        Tab => k(0x09, 0x0F),
        Space => k(0x20, 0x39),
        Minus => k(0xBD, 0x0C),
        Equal => k(0xBB, 0x0D),
        BracketLeft => k(0xDB, 0x1A),
        BracketRight => k(0xDD, 0x1B),
        Backslash => k(0xDC, 0x2B),
        Semicolon => k(0xBA, 0x27),
        Quote => k(0xDE, 0x28),
        Backquote => k(0xC0, 0x29),
        Comma => k(0xBC, 0x33),
        Period => k(0xBE, 0x34),
        Slash => k(0xBF, 0x35),
        CapsLock => k(0x14, 0x3A),
        F1 => k(0x70, 0x3B),
        F2 => k(0x71, 0x3C),
        F3 => k(0x72, 0x3D),
        F4 => k(0x73, 0x3E),
        F5 => k(0x74, 0x3F),
        F6 => k(0x75, 0x40),
        F7 => k(0x76, 0x41),
        F8 => k(0x77, 0x42),
        F9 => k(0x78, 0x43),
        F10 => k(0x79, 0x44),
        F11 => k(0x7A, 0x57),
        F12 => k(0x7B, 0x58),
        ShiftLeft => k(0x10, 0x2A),
        ShiftRight => k(0x10, 0x36),
        ControlLeft => k(0x11, 0x1D),
        ControlRight => e(0x11, 0x1D),
        AltLeft => k(0x12, 0x38),
        AltRight => e(0x12, 0x38),
        SuperLeft => e(0x5B, 0x5B),
        SuperRight => e(0x5C, 0x5C),
        ContextMenu => e(0x5D, 0x5D),
        ArrowLeft => e(0x25, 0x4B),
        ArrowUp => e(0x26, 0x48),
        ArrowRight => e(0x27, 0x4D),
        ArrowDown => e(0x28, 0x50),
        Insert => e(0x2D, 0x52),
        Delete => e(0x2E, 0x53),
        Home => e(0x24, 0x47),
        End => e(0x23, 0x4F),
        PageUp => e(0x21, 0x49),
        PageDown => e(0x22, 0x51),
        Numpad0 => k(0x60, 0x52),
        Numpad1 => k(0x61, 0x4F),
        Numpad2 => k(0x62, 0x50),
        Numpad3 => k(0x63, 0x51),
        Numpad4 => k(0x64, 0x4B),
        Numpad5 => k(0x65, 0x4C),
        Numpad6 => k(0x66, 0x4D),
        Numpad7 => k(0x67, 0x47),
        Numpad8 => k(0x68, 0x48),
        Numpad9 => k(0x69, 0x49),
        NumpadMultiply => k(0x6A, 0x37),
        NumpadAdd => k(0x6B, 0x4E),
        NumpadSubtract => k(0x6D, 0x4A),
        NumpadDecimal => k(0x6E, 0x53),
        NumpadDivide => e(0x6F, 0x35),
        NumpadEnter => e(0x0D, 0x1C),
        NumLock => k(0x90, 0x45),
        ScrollLock => k(0x91, 0x46),
        Pause => k(0x13, 0x45),
        PrintScreen => e(0x2C, 0x37),
        _ => None,
    }
}

/// Key names for scripted input (`HEMATITE_INPUT`): letters, digits,
/// `F1`-`F12` and the names below.
pub(crate) fn from_name(name: &str) -> Option<WinKey> {
    use KeyCode::*;
    let code = match name {
        "Up" => ArrowUp,
        "Down" => ArrowDown,
        "Left" => ArrowLeft,
        "Right" => ArrowRight,
        "Enter" => Enter,
        "Escape" | "Esc" => Escape,
        "Backspace" => Backspace,
        "Tab" => Tab,
        "Space" => Space,
        "Shift" => ShiftLeft,
        "Ctrl" => ControlLeft,
        "Alt" => AltLeft,
        "PageUp" => PageUp,
        "PageDown" => PageDown,
        "Home" => Home,
        "End" => End,
        "Delete" => Delete,
        _ => {
            let n = name.to_ascii_uppercase();
            let b = n.as_bytes();
            return match b {
                [c @ b'A'..=b'Z'] => from_keycode(letter(*c)?),
                [c @ b'0'..=b'9'] => {
                    let vk = *c;
                    let scan = if vk == b'0' { 0x0B } else { vk - b'0' + 1 };
                    k(vk, scan)
                }
                [b'F', rest @ ..] => {
                    let f: u8 = std::str::from_utf8(rest).ok()?.parse().ok()?;
                    match f {
                        1..=10 => k(0x6F + f, 0x3A + f),
                        11 => k(0x7A, 0x57),
                        12 => k(0x7B, 0x58),
                        _ => None,
                    }
                }
                _ => None,
            };
        }
    };
    from_keycode(code)
}

fn letter(c: u8) -> Option<KeyCode> {
    use KeyCode::*;
    const LETTERS: [KeyCode; 26] = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ, KeyR,
        KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    LETTERS.get(c.checked_sub(b'A')? as usize).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_to_windows_codes() {
        assert_eq!(from_keycode(KeyCode::KeyA), k(0x41, 0x1E));
        assert_eq!(from_keycode(KeyCode::ArrowDown), e(0x28, 0x50));
        assert_eq!(from_name("Down"), e(0x28, 0x50));
        assert_eq!(from_name("x"), k(0x58, 0x2D));
        assert_eq!(from_name("7"), k(0x37, 0x08));
        assert_eq!(from_name("0"), k(0x30, 0x0B));
        assert_eq!(from_name("F1"), k(0x70, 0x3B));
        assert_eq!(from_name("F12"), k(0x7B, 0x58));
        assert_eq!(from_name("Nope"), None);
    }
}
