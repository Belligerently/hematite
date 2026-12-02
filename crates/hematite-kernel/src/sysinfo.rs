// SPDX-License-Identifier: GPL-3.0-or-later
//! `Windows.System.Profile.AnalyticsInfo` (which kind of device this is) and
//! `Windows.System.UserProfile.GlobalizationPreferences` (the user's
//! languages and region, from the host locale).
//!
//! Titles check the device family to pick their Xbox code paths, so
//! Hematite reports an Xbox One X (`Windows.Xbox`, device form
//! `Xbox One X`) running a Windows 10 based system.
//!
//! `HEMATITE_DEVICE_FAMILY=Windows.Desktop` reports a Windows PC instead,
//! for titles whose Xbox paths need something Hematite lacks (RetroArch
//! insists on Direct3D 11 on Xbox, but runs GL on a PC).

use std::sync::OnceLock;

use crate::com::{self, guid, Class, ClassInfo, Guid, Interface, E_POINTER, HRESULT, S_OK};

const DEVICE_FAMILY: &str = "Windows.Xbox";
const DEVICE_FORM: &str = "Xbox One X";

/// The reported device family and form (see the module docs).
fn device() -> (String, &'static str) {
    match std::env::var("HEMATITE_DEVICE_FAMILY") {
        Ok(f) if !f.is_empty() && f != DEVICE_FAMILY => {
            let form = if f == "Windows.Desktop" { "Desktop" } else { "Unknown" };
            (f, form)
        }
        _ => (DEVICE_FAMILY.to_string(), DEVICE_FORM),
    }
}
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
    string_out(out, device().1)
}

unsafe extern "win64" fn get_device_family(_this: u64, out: *mut usize) -> HRESULT {
    string_out(out, &device().0)
}

unsafe extern "win64" fn get_device_family_version(_this: u64, out: *mut usize) -> HRESULT {
    string_out(out, &version_string())
}

// ------------------------------------------------------------------ GlobalizationPreferences

const IID_IGLOBALIZATIONPREFERENCESSTATICS: Guid = guid(
    0x01bf4326,
    0xed37,
    0x4e96,
    [0xb0, 0xe9, 0xc1, 0x34, 0x0d, 0x1e, 0xa1, 0x58],
);

/// The host locale as a BCP-47 tag (`en_US.UTF-8` -> `en-US`).
fn host_language() -> String {
    let raw = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
        .unwrap_or_else(|| "en_US".into());
    language_tag(&raw)
}

fn language_tag(locale: &str) -> String {
    let base = locale.split(['.', '@']).next().unwrap_or("en_US");
    let tag = base.replace('_', "-");
    if tag.is_empty() {
        "en-US".into()
    } else {
        tag
    }
}

pub(crate) fn globalization_preferences_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.System.UserProfile.GlobalizationPreferences",
        interfaces: vec![
            Interface {
                name: "IActivationFactory",
                iid: com::IID_IACTIVATIONFACTORY,
                methods: vec![("ActivateInstance", f!(com::not_activatable))],
            },
            Interface {
                name: "IGlobalizationPreferencesStatics",
                iid: IID_IGLOBALIZATIONPREFERENCESSTATICS,
                methods: vec![
                    ("get_Calendars", f!(calendars)),
                    ("get_Clocks", f!(clocks)),
                    ("get_Currencies", f!(currencies)),
                    ("get_Languages", f!(languages)),
                    ("get_HomeGeographicRegion", f!(home_region)),
                    ("get_WeekStartsOn", f!(week_starts_on)),
                ],
            },
        ],
    });
    com::create(class, ())
}

unsafe fn list_out(out: *mut u64, items: &[&str]) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = crate::collections::string_vector(items.iter().map(|s| s.to_string()).collect());
    S_OK
}

unsafe extern "win64" fn calendars(_this: u64, out: *mut u64) -> HRESULT {
    list_out(out, &["GregorianCalendar"])
}

unsafe extern "win64" fn clocks(_this: u64, out: *mut u64) -> HRESULT {
    list_out(out, &["24HourClock"])
}

unsafe extern "win64" fn currencies(_this: u64, out: *mut u64) -> HRESULT {
    list_out(out, &["USD"])
}

unsafe extern "win64" fn languages(_this: u64, out: *mut u64) -> HRESULT {
    list_out(out, &[&host_language()])
}

unsafe extern "win64" fn home_region(_this: u64, out: *mut usize) -> HRESULT {
    let lang = host_language();
    string_out(out, lang.rsplit('-').next().filter(|r| r.len() == 2).unwrap_or("US"))
}

/// `DayOfWeek.Monday`.
unsafe extern "win64" fn week_starts_on(_this: u64, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 1;
    S_OK
}

#[cfg(test)]
mod tests {
    #[test]
    fn locale_to_language_tag() {
        assert_eq!(super::language_tag("en_US.UTF-8"), "en-US");
        assert_eq!(super::language_tag("de_DE@euro"), "de-DE");
        assert_eq!(super::language_tag("fr"), "fr");
    }

    #[test]
    fn version_is_packed_like_windows() {
        // 10.0.19041.0 = 0x000A_0000_4A61_0000
        assert_eq!(super::version_string(), 0x000A_0000_4A61_0000u64.to_string());
    }
}
