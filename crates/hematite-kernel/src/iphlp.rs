// SPDX-License-Identifier: GPL-3.0-or-later
//! `iphlpapi`: the machine's network adapters, from Linux's interface list
//! (`getifaddrs`).
//!
//! - `GetAdaptersAddresses`: one `IP_ADAPTER_ADDRESSES` per interface, with
//!   its unicast addresses as Windows `sockaddr`s, all inside the caller's
//!   buffer as Windows lays them out.
//! - `GetBestInterfaceEx`: the interface the kernel routes a destination
//!   through (found by connecting a UDP socket, which sends nothing).
//!
//! Adapter names are Linux's (`eth0`, `wlan0`), not GUIDs.

#![allow(clippy::missing_safety_doc)]

use std::collections::HashMap;
use std::ffi::{c_int, c_void, CStr};

use crate::ExportAddr;

mod libc {
    use std::ffi::{c_char, c_int, c_uint, c_void};

    #[repr(C)]
    pub struct IfAddrs {
        pub next: *mut IfAddrs,
        pub name: *const c_char,
        pub flags: c_uint,
        pub addr: *const u8,
        pub netmask: *const u8,
        pub ifu: *const u8,
        pub data: *const c_void,
    }

    extern "C" {
        pub fn getifaddrs(out: *mut *mut IfAddrs) -> c_int;
        pub fn freeifaddrs(p: *mut IfAddrs);
        pub fn if_nametoindex(name: *const c_char) -> c_uint;
        pub fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
        pub fn connect(fd: c_int, addr: *const c_void, len: u32) -> c_int;
        pub fn getsockname(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
        pub fn ioctl(fd: c_int, req: u64, ...) -> c_int;
        pub fn close(fd: c_int) -> c_int;
    }
}

const NO_ERROR: u32 = 0;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
const ERROR_NO_DATA: u32 = 232;
const ERROR_NETWORK_UNREACHABLE: u32 = 1231;

// Families: Linux, Windows.
const AF_INET: u16 = 2;
const AF_INET6_LINUX: u16 = 10;
const AF_INET6_WIN: u16 = 23;
const AF_PACKET: u16 = 17;

const IFF_UP: u32 = 0x1;
const IFF_LOOPBACK: u32 = 0x8;
const IFF_RUNNING: u32 = 0x40;

const GAA_FLAG_SKIP_UNICAST: u32 = 0x1;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "GetAdaptersAddresses" => get_adapters_addresses as *const () as usize,
        "GetBestInterfaceEx" => get_best_interface_ex as *const () as usize,
        _ => return None,
    };
    Some(f)
}

/// One interface and its addresses (Windows-format sockaddrs).
#[derive(Default)]
struct Adapter {
    name: String,
    index: u32,
    flags: u32,
    mac: Vec<u8>,
    /// (sockaddr bytes, prefix length)
    addrs: Vec<(Vec<u8>, u8)>,
}

fn prefix_len(mask: &[u8]) -> u8 {
    mask.iter().map(|b| b.count_ones() as u8).sum()
}

/// The host's interfaces, in `getifaddrs` order, keeping addresses of
/// `family` (0 = both).
fn adapters(family: u16) -> Vec<Adapter> {
    let mut list: Vec<Adapter> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    unsafe {
        let mut head = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 {
            return list;
        }
        let mut p = head;
        while !p.is_null() {
            let ifa = &*p;
            p = ifa.next;
            if ifa.name.is_null() {
                continue;
            }
            let name = CStr::from_ptr(ifa.name).to_string_lossy().into_owned();
            let i = *by_name.entry(name.clone()).or_insert_with(|| {
                list.push(Adapter {
                    index: libc::if_nametoindex(ifa.name),
                    flags: ifa.flags,
                    name,
                    ..Default::default()
                });
                list.len() - 1
            });
            if ifa.addr.is_null() {
                continue;
            }
            let fam = u16::from_ne_bytes([*ifa.addr, *ifa.addr.add(1)]);
            let a = &mut list[i];
            match fam {
                AF_INET if family != AF_INET6_WIN => {
                    let sa = std::slice::from_raw_parts(ifa.addr, 16).to_vec();
                    let mask = if ifa.netmask.is_null() {
                        32
                    } else {
                        prefix_len(std::slice::from_raw_parts(ifa.netmask.add(4), 4))
                    };
                    a.addrs.push((sa, mask));
                }
                AF_INET6_LINUX if family != AF_INET => {
                    let mut sa = std::slice::from_raw_parts(ifa.addr, 28).to_vec();
                    sa[..2].copy_from_slice(&AF_INET6_WIN.to_le_bytes());
                    let mask = if ifa.netmask.is_null() {
                        128
                    } else {
                        prefix_len(std::slice::from_raw_parts(ifa.netmask.add(8), 16))
                    };
                    a.addrs.push((sa, mask));
                }
                AF_PACKET => {
                    // sockaddr_ll: halen at 11, address at 12.
                    let n = (*ifa.addr.add(11)).min(8) as usize;
                    a.mac = std::slice::from_raw_parts(ifa.addr.add(12), n).to_vec();
                }
                _ => {}
            }
        }
        libc::freeifaddrs(head);
    }
    list
}

fn mtu(name: &str) -> u32 {
    // struct ifreq: name[16], then ifr_mtu.
    let mut req = [0u8; 40];
    let n = name.len().min(15);
    req[..n].copy_from_slice(&name.as_bytes()[..n]);
    unsafe {
        let fd = libc::socket(AF_INET as c_int, 2, 0); // SOCK_DGRAM
        if fd < 0 {
            return 1500;
        }
        let ok = libc::ioctl(fd, 0x8921, req.as_mut_ptr()) == 0; // SIOCGIFMTU
        libc::close(fd);
        if ok {
            u32::from_ne_bytes([req[16], req[17], req[18], req[19]])
        } else {
            1500
        }
    }
}

/// A buffer being laid out: bytes plus pointer fields to patch with the
/// final address.
struct Image {
    bytes: Vec<u8>,
    /// (offset of a pointer field, offset it points at)
    fixups: Vec<(usize, usize)>,
}

impl Image {
    fn reserve(&mut self, size: usize, align: usize) -> usize {
        while !self.bytes.len().is_multiple_of(align) {
            self.bytes.push(0);
        }
        let at = self.bytes.len();
        self.bytes.resize(at + size, 0);
        at
    }
    fn put<T: Copy>(&mut self, at: usize, v: T) {
        let n = std::mem::size_of::<T>();
        let src = unsafe { std::slice::from_raw_parts(&v as *const T as *const u8, n) };
        self.bytes[at..at + n].copy_from_slice(src);
    }
    fn data(&mut self, bytes: &[u8], align: usize) -> usize {
        let at = self.reserve(bytes.len(), align);
        self.bytes[at..at + bytes.len()].copy_from_slice(bytes);
        at
    }
    fn wide(&mut self, s: &str) -> usize {
        let b: Vec<u8> = s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.data(&b, 2)
    }
    fn point(&mut self, field: usize, target: usize) {
        self.fixups.push((field, target));
    }
}

/// `IP_ADAPTER_ADDRESSES_LH` (448 bytes) and `IP_ADAPTER_UNICAST_ADDRESS_LH`
/// (64), as the Windows SDK lays them out on x64.
fn layout(list: &[Adapter], flags: u32) -> Image {
    let mut img = Image {
        bytes: Vec::new(),
        fixups: Vec::new(),
    };
    let mut prev_next: Option<usize> = None;
    for a in list {
        let aa = img.reserve(448, 8);
        if let Some(field) = prev_next {
            img.point(field, aa);
        }
        prev_next = Some(aa + 8);
        let loopback = a.flags & IFF_LOOPBACK != 0;
        let if_type: u32 = if loopback {
            24 // IF_TYPE_SOFTWARE_LOOPBACK
        } else if a.name.starts_with("wl") {
            71 // IF_TYPE_IEEE80211
        } else {
            6 // IF_TYPE_ETHERNET_CSMACD
        };
        let up = a.flags & (IFF_UP | IFF_RUNNING) == IFF_UP | IFF_RUNNING;
        let has4 = a.addrs.iter().any(|(s, _)| s[0] == AF_INET as u8);
        let has6 = a.addrs.iter().any(|(s, _)| s[0] == AF_INET6_WIN as u8);
        img.put(aa, 448u32);
        img.put(aa + 4, a.index);
        let mut name = a.name.as_bytes().to_vec();
        name.push(0);
        let at = img.data(&name, 1);
        img.point(aa + 16, at);
        let at = img.wide("");
        img.point(aa + 56, at); // DnsSuffix
        let at = img.wide(&a.name);
        img.point(aa + 64, at); // Description
        let at = img.wide(&a.name);
        img.point(aa + 72, at); // FriendlyName
        let mac = &a.mac[..a.mac.len().min(8)];
        img.bytes[aa + 80..aa + 80 + mac.len()].copy_from_slice(mac);
        img.put(aa + 88, mac.len() as u32);
        let mut aflags = 0u32;
        if has4 {
            aflags |= 0x80; // IP_ADAPTER_IPV4_ENABLED
        }
        if has6 {
            aflags |= 0x100; // IP_ADAPTER_IPV6_ENABLED
        }
        img.put(aa + 92, aflags);
        img.put(aa + 96, mtu(&a.name));
        img.put(aa + 100, if_type);
        img.put(aa + 104, if up { 1u32 } else { 2u32 }); // IfOperStatusUp/Down
        img.put(aa + 108, if has6 { a.index } else { 0 });
        img.put(aa + 224, ((a.index as u64) << 24) | ((if_type as u64) << 48)); // Luid
        img.put(aa + 268, 1u32); // NET_IF_CONNECTION_DEDICATED

        if flags & GAA_FLAG_SKIP_UNICAST == 0 {
            let mut prev = aa + 24; // FirstUnicastAddress
            for (sa, prefix) in &a.addrs {
                let ua = img.reserve(64, 8);
                img.point(prev, ua);
                prev = ua + 8;
                let s = img.data(sa, 8);
                img.put(ua, 64u32);
                img.point(ua + 16, s);
                img.put(ua + 24, sa.len() as i32);
                let origin: u32 = if loopback { 2 } else { 0 }; // WellKnown / Other
                img.put(ua + 32, origin);
                img.put(ua + 36, origin);
                img.put(ua + 40, 4u32); // IpDadStatePreferred
                img.put(ua + 44, u32::MAX);
                img.put(ua + 48, u32::MAX);
                img.put(ua + 52, u32::MAX);
                img.put(ua + 56, *prefix);
            }
        }
    }
    img
}

/// `GetAdaptersAddresses(family, flags, reserved, buffer, &size)`.
unsafe extern "win64" fn get_adapters_addresses(
    family: u32,
    flags: u32,
    _reserved: u64,
    buffer: *mut u8,
    size: *mut u32,
) -> u32 {
    if size.is_null() || !matches!(family as u16, 0 | AF_INET | AF_INET6_WIN) {
        return ERROR_INVALID_PARAMETER;
    }
    let list = adapters(family as u16);
    if list.is_empty() {
        return ERROR_NO_DATA;
    }
    let img = layout(&list, flags);
    if buffer.is_null() || (*size as usize) < img.bytes.len() {
        *size = img.bytes.len() as u32;
        return ERROR_BUFFER_OVERFLOW;
    }
    std::ptr::copy_nonoverlapping(img.bytes.as_ptr(), buffer, img.bytes.len());
    for (field, target) in img.fixups {
        (buffer.add(field) as *mut u64).write_unaligned(buffer as u64 + target as u64);
    }
    NO_ERROR
}

/// `GetBestInterfaceEx(sockaddr*, &index)`: route to the destination and
/// find the interface owning the local address the kernel picks.
unsafe extern "win64" fn get_best_interface_ex(dest: *const u8, index: *mut u32) -> u32 {
    if dest.is_null() || index.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    let fam = u16::from_le_bytes([*dest, *dest.add(1)]);
    let (linux_fam, len) = match fam {
        AF_INET => (AF_INET, 16usize),
        AF_INET6_WIN => (AF_INET6_LINUX, 28),
        _ => return ERROR_INVALID_PARAMETER,
    };
    let mut sa = [0u8; 28];
    std::ptr::copy_nonoverlapping(dest, sa.as_mut_ptr(), len);
    sa[..2].copy_from_slice(&linux_fam.to_ne_bytes());
    if sa[2] == 0 && sa[3] == 0 {
        sa[3] = 9; // any port will do; 0 isn't connectable
    }
    let fd = libc::socket(linux_fam as c_int, 2, 0);
    if fd < 0 {
        return ERROR_NETWORK_UNREACHABLE;
    }
    let mut local = [0u8; 28];
    let mut local_len = local.len() as u32;
    let ok = libc::connect(fd, sa.as_ptr() as *const c_void, len as u32) == 0
        && libc::getsockname(fd, local.as_mut_ptr() as *mut c_void, &mut local_len) == 0;
    libc::close(fd);
    if !ok {
        return ERROR_NETWORK_UNREACHABLE;
    }
    let want: &[u8] = if linux_fam == AF_INET {
        &local[4..8]
    } else {
        &local[8..24]
    };
    let win_fam = if linux_fam == AF_INET { AF_INET } else { AF_INET6_WIN };
    for a in adapters(win_fam) {
        for (s, _) in &a.addrs {
            let have: &[u8] = if win_fam == AF_INET { &s[4..8] } else { &s[8..24] };
            if have == want {
                *index = a.index;
                return NO_ERROR;
            }
        }
    }
    ERROR_NETWORK_UNREACHABLE
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_char;

    #[test]
    fn loopback_is_listed_and_laid_out() {
        unsafe {
            let mut size = 0u32;
            assert_eq!(
                get_adapters_addresses(0, 0, 0, std::ptr::null_mut(), &mut size),
                ERROR_BUFFER_OVERFLOW
            );
            let mut buf = vec![0u64; size as usize / 8 + 1];
            let p = buf.as_mut_ptr() as *mut u8;
            assert_eq!(get_adapters_addresses(0, 0, 0, p, &mut size), NO_ERROR);
            // Walk the list for "lo" with 127.0.0.1.
            let mut a = p as u64;
            let mut found = false;
            while a != 0 {
                let name = CStr::from_ptr(*((a + 16) as *const *const c_char));
                if name.to_bytes() == b"lo" {
                    assert_eq!(*((a + 100) as *const u32), 24);
                    let mut u = *((a + 24) as *const u64);
                    while u != 0 {
                        let sa = *((u + 16) as *const *const u8);
                        if *sa == AF_INET as u8 {
                            assert_eq!(std::slice::from_raw_parts(sa.add(4), 4), [127, 0, 0, 1]);
                            assert_eq!(*((u + 56) as *const u8), 8);
                            found = true;
                        }
                        u = *((u + 8) as *const u64);
                    }
                }
                a = *((a + 8) as *const u64);
            }
            assert!(found);

            let mut dest = [0u8; 16];
            dest[0] = AF_INET as u8;
            dest[4..8].copy_from_slice(&[127, 0, 0, 1]);
            let mut index = 0;
            assert_eq!(get_best_interface_ex(dest.as_ptr(), &mut index), NO_ERROR);
            assert_eq!(index, libc::if_nametoindex(c"lo".as_ptr()));
        }
    }
}
