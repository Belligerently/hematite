// SPDX-License-Identifier: GPL-3.0-or-later
//! `Windows.System.Profile.AnalyticsInfo`: which kind of device this is.
//!
//! Titles check the device family to pick their Xbox code paths, so
//! Hematite reports an Xbox One X (`Windows.Xbox`, device form
//! `Xbox One X`) running a Windows 10 based system.

use std::sync::OnceLock;

use crate::com::{self, guid, Class, ClassInfo, Guid, Interface, E_POINTER, HRESULT, S_OK};

const DEVICE_FAMILY: &str = "Windows.Xbox";
const DEVICE_FORM: &str = "Xbox One X";
/// 10.0.19041.0, packed as Windows does: major.minor.build.revision in
/// 16-bit fields, as a decimal string.
const VERSION: (u64, u64, u64, u64) = (10, 0, 19041, 0);

const IID_IANALYTICSINFOSTATICS: Guid = guid(
    0x1d5ee066,
    0x188d,
    0x5ba9,
    [0x43, 0x87, 0xac, 0xae, 0xb0, 0xe7, 0xe3, 0x05],
);
const IID_IANALYTICSVERSIONINFO: Guid = guid(
    0x926130b8,
    0x9955,
    0x4c74,
    [0xbd, 0xc1, 0x7c, 0xd0, 0xde, 0xcf, 0x9b, 0x03],
);

macro_rules! f {
    ($f:expr) => {
        Some($f as *const () as usize)
    };
}

pub(crate) fn analytics_info_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.System.Profile.AnalyticsInfo",
        interfaces: vec![
            Interface {
                name: "IActivationFactory",
                iid: com::IID_IACTIVATIONFACTORY,
                methods: vec![("ActivateInstance", f!(com::not_activatable))],
            },
            Interface {
                name: "IAnalyticsInfoStatics",
                iid: IID_IANALYTICSINFOSTATICS,
                methods: vec![
                    ("get_VersionInfo", f!(get_version_info)),
                    ("get_DeviceForm", f!(get_device_form)),
                ],
            },
        ],
    });
    com::create(class, ())
}

fn version_string() -> String {
    let (a, b, c, d) = VERSION;
    ((a << 48) | (b << 32) | (c << 16) | d).to_string()
}

unsafe extern "win64" fn get_version_info(_this: u64, out: *mut u64) -> HRESULT {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    if out.is_null() {
        return E_POINTER;
    }
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.System.Profile.AnalyticsVersionInfo",
        interfaces: vec![Interface {
            name: "IAnalyticsVersionInfo",
            iid: IID_IANALYTICSVERSIONINFO,
            methods: vec![
                ("get_DeviceFamily", f!(get_device_family)),
                ("get_DeviceFamilyVersion", f!(get_device_family_version)),
            ],
        }],
    });
    *out = com::create(class, ());
    S_OK
}

unsafe fn string_out(out: *mut usize, s: &str) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = crate::winrt::new_hstring(s);
    S_OK
}

unsafe extern "win64" fn get_device_form(_this: u64, out: *mut usize) -> HRESULT {
    string_out(out, DEVICE_FORM)
}

unsafe extern "win64" fn get_device_family(_this: u64, out: *mut usize) -> HRESULT {
    string_out(out, DEVICE_FAMILY)
}

unsafe extern "win64" fn get_device_family_version(_this: u64, out: *mut usize) -> HRESULT {
    string_out(out, &version_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_packed_like_windows() {
        // 10.0.19041.0 = 0x000A_0000_4A61_0000
        assert_eq!(super::version_string(), 0x000A_0000_4A61_0000u64.to_string());
    }
}
