// SPDX-License-Identifier: GPL-3.0-or-later
//! System information, time conversion, power and memory status, and
//! small odds and ends (pointer encoding, COM task memory).

#![allow(non_snake_case)]

use crate::kernel32::{set_error, BOOL, FALSE, TRUE};
use crate::ExportAddr;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    macro_rules! table {
        ($($f:ident),* $(,)?) => {
            match name {
                $(stringify!($f) => Some($f as *const () as usize),)*
                _ => None,
            }
        };
    }
    table!(
        GetSystemTime,
        GetLocalTime,
        SystemTimeToFileTime,
        FileTimeToSystemTime,
        FileTimeToLocalFileTime,
        GetVersionExA,
        GetVersionExW,
        GetSystemPowerStatus,
        GlobalMemoryStatusEx,
        EncodePointer,
        DecodePointer,
        DebugBreak,
        SetConsoleTextAttribute,
        CoTaskMemAlloc,
        CoTaskMemRealloc,
        CoTaskMemFree,
    )
}

// ------------------------------------------------------------------ calendar math

/// Days since 1970-01-01 for a proleptic Gregorian date.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// (year, month, day) for days since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

/// FILETIME ticks (100 ns since 1601-01-01) at the Unix epoch.
const EPOCH_TICKS: i64 = 116_444_736_000_000_000;

/// SYSTEMTIME: year, month, day-of-week, day, hour, minute, second, ms.
fn systemtime_from_ticks(ticks: i64) -> [u16; 8] {
    let total_ms = (ticks - EPOCH_TICKS).div_euclid(10_000);
    let days = total_ms.div_euclid(86_400_000);
    let ms_of_day = total_ms.rem_euclid(86_400_000);
    let (y, m, d) = civil_from_days(days);
    let dow = (days + 4).rem_euclid(7); // 1970-01-01 was a Thursday
    [
        y as u16,
        m as u16,
        dow as u16,
        d as u16,
        (ms_of_day / 3_600_000) as u16,
        (ms_of_day / 60_000 % 60) as u16,
        (ms_of_day / 1000 % 60) as u16,
        (ms_of_day % 1000) as u16,
    ]
}

fn ticks_from_systemtime(st: &[u16; 8]) -> Option<i64> {
    let [y, m, _, d, h, mi, s, ms] = *st;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 59 || ms > 999 {
        return None;
    }
    let days = days_from_civil(y as i64, m as u32, d as u32);
    let total_ms = ((days * 24 + h as i64) * 60 + mi as i64) * 60_000 + s as i64 * 1000 + ms as i64;
    Some(total_ms * 10_000 + EPOCH_TICKS)
}

fn now_ticks() -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    EPOCH_TICKS + (now.as_nanos() / 100) as i64
}

/// Seconds east of UTC for the host's local time zone right now.
pub fn local_offset_seconds() -> i64 {
    #[repr(C)]
    struct Tm {
        f: [i32; 9],
        gmtoff: i64,
        zone: *const i8,
    }
    extern "C" {
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut tm = Tm {
        f: [0; 9],
        gmtoff: 0,
        zone: std::ptr::null(),
    };
    unsafe {
        if localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
    }
    tm.gmtoff
}

unsafe extern "win64" fn GetSystemTime(out: *mut [u16; 8]) {
    *out = systemtime_from_ticks(now_ticks());
}

unsafe extern "win64" fn GetLocalTime(out: *mut [u16; 8]) {
    *out = systemtime_from_ticks(now_ticks() + local_offset_seconds() * 10_000_000);
}

unsafe extern "win64" fn SystemTimeToFileTime(st: *const [u16; 8], ft: *mut i64) -> BOOL {
    match ticks_from_systemtime(&*st) {
        Some(t) => {
            *ft = t;
            TRUE
        }
        None => {
            set_error(87);
            FALSE
        }
    }
}

unsafe extern "win64" fn FileTimeToSystemTime(ft: *const i64, st: *mut [u16; 8]) -> BOOL {
    if *ft < 0 {
        set_error(87);
        return FALSE;
    }
    *st = systemtime_from_ticks(*ft);
    TRUE
}

unsafe extern "win64" fn FileTimeToLocalFileTime(ft: *const i64, out: *mut i64) -> BOOL {
    *out = *ft + local_offset_seconds() * 10_000_000;
    TRUE
}

// ------------------------------------------------------------------ versions, power, memory

/// OSVERSIONINFO(EX)A: size, major, minor, build, platform, CSD[128] (+ EX fields).
unsafe extern "win64" fn GetVersionExA(info: *mut u32) -> BOOL {
    let size = *info as usize;
    if size < 148 {
        set_error(122);
        return FALSE;
    }
    std::ptr::write_bytes((info as *mut u8).add(4), 0, size - 4);
    *info.add(1) = 10; // major
    *info.add(2) = 0; // minor
    *info.add(3) = 19041; // build
    *info.add(4) = 2; // VER_PLATFORM_WIN32_NT
    if size >= 156 {
        *(info as *mut u8).add(154) = 1; // wProductType = VER_NT_WORKSTATION
    }
    TRUE
}

/// OSVERSIONINFO(EX)W: the CSD string is 128 WCHARs.
unsafe extern "win64" fn GetVersionExW(info: *mut u32) -> BOOL {
    let size = *info as usize;
    if size < 276 {
        set_error(122);
        return FALSE;
    }
    std::ptr::write_bytes((info as *mut u8).add(4), 0, size - 4);
    *info.add(1) = 10;
    *info.add(2) = 0;
    *info.add(3) = 19041;
    *info.add(4) = 2;
    if size >= 284 {
        *(info as *mut u8).add(282) = 1;
    }
    TRUE
}

/// SYSTEM_POWER_STATUS: report mains power with no battery, like a console.
unsafe extern "win64" fn GetSystemPowerStatus(out: *mut u8) -> BOOL {
    std::ptr::write_bytes(out, 0, 12);
    *out = 1; // ACLineStatus: online
    *out.add(1) = 128; // BatteryFlag: no system battery
    *out.add(2) = 255; // BatteryLifePercent: unknown
    (out.add(4) as *mut u32).write_unaligned(u32::MAX); // BatteryLifeTime
    (out.add(8) as *mut u32).write_unaligned(u32::MAX); // BatteryFullLifeTime
    TRUE
}

fn meminfo() -> (u64, u64) {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let field = |name: &str| {
        text.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .map(|kb| kb * 1024)
            .unwrap_or(0)
    };
    let total = field("MemTotal:");
    let avail = field("MemAvailable:");
    (total.max(1 << 30), avail.min(total.max(1 << 30)))
}

/// MEMORYSTATUSEX: length, load, then seven u64 sizes.
unsafe extern "win64" fn GlobalMemoryStatusEx(out: *mut u8) -> BOOL {
    let (total, avail) = meminfo();
    let f = |i: usize, v: u64| (out.add(8 + i * 8) as *mut u64).write_unaligned(v);
    (out.add(4) as *mut u32).write_unaligned((100 - avail * 100 / total) as u32);
    f(0, total);
    f(1, avail);
    f(2, total);
    f(3, avail);
    f(4, 0x7fff_ffff_0000); // TotalVirtual (128 TB user space)
    f(5, 0x7fff_0000_0000); // AvailVirtual
    f(6, 0);
    TRUE
}

// ------------------------------------------------------------------ odds and ends

/// Windows XORs with a per-process cookie; an identity encoding is enough.
extern "win64" fn EncodePointer(p: usize) -> usize {
    p
}
extern "win64" fn DecodePointer(p: usize) -> usize {
    p
}

/// No debugger is attached; report and carry on rather than crash.
extern "win64" fn DebugBreak() {
    eprintln!("hematite: guest called DebugBreak (ignored)");
}

extern "win64" fn SetConsoleTextAttribute(_h: usize, _attr: u16) -> BOOL {
    TRUE
}

extern "C" {
    fn malloc(n: usize) -> *mut std::ffi::c_void;
    fn realloc(p: *mut std::ffi::c_void, n: usize) -> *mut std::ffi::c_void;
    fn free(p: *mut std::ffi::c_void);
}

extern "win64" fn CoTaskMemAlloc(n: usize) -> usize {
    co_task_mem_alloc(n)
}

/// CoTaskMem memory (what `CoTaskMemFree` releases).
pub(crate) fn co_task_mem_alloc(n: usize) -> usize {
    unsafe { malloc(n.max(1)) as usize }
}
extern "win64" fn CoTaskMemRealloc(p: usize, n: usize) -> usize {
    unsafe { realloc(p as *mut _, n.max(1)) as usize }
}
extern "win64" fn CoTaskMemFree(p: usize) {
    unsafe { free(p as *mut _) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_round_trips() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 1)), (2026, 12, 1));
        assert_eq!(civil_from_days(days_from_civil(2000, 2, 29)), (2000, 2, 29));
        let st = [2026, 12, 2, 1, 13, 45, 30, 250];
        let t = ticks_from_systemtime(&st).unwrap();
        assert_eq!(systemtime_from_ticks(t), st); // 2026-12-01 is a Tuesday (2)
        assert_eq!(systemtime_from_ticks(EPOCH_TICKS)[..4], [1970, 1, 4, 1]);
    }
}
