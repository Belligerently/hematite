// SPDX-License-Identifier: GPL-3.0-or-later
//! Winsock (`ws2_32.dll`, `wsock32.dll`) on Linux sockets.
//!
//! A `SOCKET` is the Linux file descriptor. The calls map one to one; what
//! needs translating is the vocabulary:
//!
//! - **Constants:** `AF_INET6` is 23 on Windows (10 on Linux), `SOL_SOCKET`
//!   is `0xFFFF`, and most socket options and poll flags have other numbers.
//! - **Structures:** `sockaddr_in6` carries the family number; `ADDRINFOA`
//!   orders its fields differently; `WSADATA` has an x64-specific layout;
//!   `fd_set` is a count plus an array; option timeouts are milliseconds.
//! - **Errors:** errno values become `WSA*` codes (kept per thread, readable
//!   through both `WSAGetLastError` and `GetLastError`). A non-blocking
//!   `connect` reports `WSAEWOULDBLOCK`, as on Windows.
//! - Sends never raise `SIGPIPE` (`MSG_NOSIGNAL`); Windows has no such signal.
//!
//! Classic Winsock functions are exported by name and by their well-known
//! ordinals (titles often import them by ordinal).

#![allow(clippy::missing_safety_doc, clippy::upper_case_acronyms)]

use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void, CStr};

use crate::ExportAddr;

mod libc {
    use std::ffi::{c_char, c_int, c_void};
    extern "C" {
        pub fn socket(domain: c_int, kind: c_int, protocol: c_int) -> c_int;
        pub fn bind(fd: c_int, addr: *const c_void, len: u32) -> c_int;
        pub fn listen(fd: c_int, backlog: c_int) -> c_int;
        pub fn accept4(fd: c_int, addr: *mut c_void, len: *mut u32, flags: c_int) -> c_int;
        pub fn connect(fd: c_int, addr: *const c_void, len: u32) -> c_int;
        pub fn send(fd: c_int, buf: *const c_void, len: usize, flags: c_int) -> isize;
        pub fn recv(fd: c_int, buf: *mut c_void, len: usize, flags: c_int) -> isize;
        pub fn sendto(fd: c_int, buf: *const c_void, len: usize, flags: c_int, to: *const c_void, tolen: u32) -> isize;
        pub fn recvfrom(
            fd: c_int,
            buf: *mut c_void,
            len: usize,
            flags: c_int,
            from: *mut c_void,
            fromlen: *mut u32,
        ) -> isize;
        pub fn setsockopt(fd: c_int, level: c_int, name: c_int, val: *const c_void, len: u32) -> c_int;
        pub fn getsockopt(fd: c_int, level: c_int, name: c_int, val: *mut c_void, len: *mut u32) -> c_int;
        pub fn getsockname(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
        pub fn getpeername(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
        pub fn shutdown(fd: c_int, how: c_int) -> c_int;
        pub fn close(fd: c_int) -> c_int;
        pub fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        pub fn ioctl(fd: c_int, req: u64, ...) -> c_int;
        pub fn poll(fds: *mut PollFd, n: u64, timeout: c_int) -> c_int;
        pub fn getaddrinfo(
            node: *const c_char,
            service: *const c_char,
            hints: *const AddrInfo,
            res: *mut *mut AddrInfo,
        ) -> c_int;
        pub fn freeaddrinfo(res: *mut AddrInfo);
        pub fn getnameinfo(
            addr: *const c_void,
            len: u32,
            host: *mut c_char,
            hostlen: u32,
            serv: *mut c_char,
            servlen: u32,
            flags: c_int,
        ) -> c_int;
        pub fn gethostname(name: *mut c_char, len: usize) -> c_int;
        pub fn __errno_location() -> *mut c_int;
    }

    #[repr(C)]
    pub struct PollFd {
        pub fd: c_int,
        pub events: i16,
        pub revents: i16,
    }

    /// Linux `struct addrinfo`.
    #[repr(C)]
    pub struct AddrInfo {
        pub flags: c_int,
        pub family: c_int,
        pub socktype: c_int,
        pub protocol: c_int,
        pub addrlen: u32,
        pub addr: *mut c_void,
        pub canonname: *mut c_char,
        pub next: *mut AddrInfo,
    }
}

type SOCKET = u64;
const INVALID_SOCKET: SOCKET = !0;
const SOCKET_ERROR: i32 = -1;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "accept" => accept as *const () as usize,
        "bind" => bind as *const () as usize,
        "closesocket" => closesocket as *const () as usize,
        "connect" => connect as *const () as usize,
        "getpeername" => getpeername as *const () as usize,
        "getsockname" => getsockname as *const () as usize,
        "getsockopt" => getsockopt as *const () as usize,
        "htonl" | "ntohl" => htonl as *const () as usize,
        "htons" | "ntohs" => htons as *const () as usize,
        "ioctlsocket" => ioctlsocket as *const () as usize,
        "inet_addr" => inet_addr as *const () as usize,
        "inet_ntoa" => inet_ntoa as *const () as usize,
        "listen" => listen as *const () as usize,
        "recv" => recv as *const () as usize,
        "recvfrom" => recvfrom as *const () as usize,
        "select" => select as *const () as usize,
        "send" => send as *const () as usize,
        "sendto" => sendto as *const () as usize,
        "setsockopt" => setsockopt as *const () as usize,
        "shutdown" => shutdown as *const () as usize,
        "socket" => socket as *const () as usize,
        "gethostname" => gethostname as *const () as usize,
        "WSAGetLastError" => wsa_get_last_error as *const () as usize,
        "WSASetLastError" => wsa_set_last_error as *const () as usize,
        "WSAStartup" => wsa_startup as *const () as usize,
        "WSACleanup" => wsa_cleanup as *const () as usize,
        "__WSAFDIsSet" => wsa_fd_is_set as *const () as usize,
        "WSAPoll" => wsa_poll as *const () as usize,
        "getaddrinfo" => getaddrinfo as *const () as usize,
        "freeaddrinfo" => freeaddrinfo as *const () as usize,
        "getnameinfo" => getnameinfo as *const () as usize,
        _ => return None,
    };
    Some(f)
}

/// Winsock's well-known export ordinals.
pub fn resolve_ordinal(ordinal: u16) -> Option<ExportAddr> {
    let name = match ordinal {
        1 => "accept",
        2 => "bind",
        3 => "closesocket",
        4 => "connect",
        5 => "getpeername",
        6 => "getsockname",
        7 => "getsockopt",
        8 => "htonl",
        9 => "htons",
        10 => "ioctlsocket",
        11 => "inet_addr",
        12 => "inet_ntoa",
        13 => "listen",
        14 => "ntohl",
        15 => "ntohs",
        16 => "recv",
        17 => "recvfrom",
        18 => "select",
        19 => "send",
        20 => "sendto",
        21 => "setsockopt",
        22 => "shutdown",
        23 => "socket",
        57 => "gethostname",
        111 => "WSAGetLastError",
        112 => "WSASetLastError",
        115 => "WSAStartup",
        116 => "WSACleanup",
        151 => "__WSAFDIsSet",
        _ => return None,
    };
    resolve(name)
}

// ------------------------------------------------------------------ errors

thread_local! {
    static LAST_ERROR: Cell<i32> = const { Cell::new(0) };
}

pub(crate) fn set_wsa_error(e: i32) {
    LAST_ERROR.with(|c| c.set(e));
    crate::kernel32::set_error(e as u32);
}

const WSAEINTR: i32 = 10004;
const WSAEBADF: i32 = 10009;
const WSAEACCES: i32 = 10013;
const WSAEFAULT: i32 = 10014;
const WSAEINVAL: i32 = 10022;
const WSAEMFILE: i32 = 10024;
const WSAEWOULDBLOCK: i32 = 10035;
const WSAEALREADY: i32 = 10037;
const WSAENOTSOCK: i32 = 10038;
const WSAEMSGSIZE: i32 = 10040;
const WSAENOPROTOOPT: i32 = 10042;
const WSAEPROTONOSUPPORT: i32 = 10043;
const WSAESOCKTNOSUPPORT: i32 = 10044;
const WSAEOPNOTSUPP: i32 = 10045;
const WSAEAFNOSUPPORT: i32 = 10047;
const WSAEADDRINUSE: i32 = 10048;
const WSAEADDRNOTAVAIL: i32 = 10049;
const WSAENETDOWN: i32 = 10050;
const WSAENETUNREACH: i32 = 10051;
const WSAECONNABORTED: i32 = 10053;
const WSAECONNRESET: i32 = 10054;
const WSAENOBUFS: i32 = 10055;
const WSAEISCONN: i32 = 10056;
const WSAENOTCONN: i32 = 10057;
const WSAETIMEDOUT: i32 = 10060;
const WSAECONNREFUSED: i32 = 10061;
const WSAEHOSTUNREACH: i32 = 10065;
const WSATYPE_NOT_FOUND: i32 = 10109;
const WSAHOST_NOT_FOUND: i32 = 11001;
const WSATRY_AGAIN: i32 = 11002;
const WSANO_RECOVERY: i32 = 11003;
const WSA_NOT_ENOUGH_MEMORY: i32 = 8;

/// A Linux errno as a Winsock error.
fn wsa_from_errno(e: i32) -> i32 {
    match e {
        4 => WSAEINTR,
        9 => WSAEBADF,
        13 => WSAEACCES,
        14 => WSAEFAULT,
        22 => WSAEINVAL,
        24 => WSAEMFILE,
        11 | 115 => WSAEWOULDBLOCK, // EAGAIN; EINPROGRESS (non-blocking connect)
        114 => WSAEALREADY,
        88 => WSAENOTSOCK,
        90 => WSAEMSGSIZE,
        92 => WSAENOPROTOOPT,
        93 => WSAEPROTONOSUPPORT,
        94 => WSAESOCKTNOSUPPORT,
        95 => WSAEOPNOTSUPP,
        97 => WSAEAFNOSUPPORT,
        98 => WSAEADDRINUSE,
        99 => WSAEADDRNOTAVAIL,
        100 => WSAENETDOWN,
        101 => WSAENETUNREACH,
        103 => WSAECONNABORTED,
        104 | 32 => WSAECONNRESET, // ECONNRESET; EPIPE
        105 => WSAENOBUFS,
        106 => WSAEISCONN,
        107 => WSAENOTCONN,
        110 => WSAETIMEDOUT,
        111 => WSAECONNREFUSED,
        113 => WSAEHOSTUNREACH,
        _ => WSAEINVAL,
    }
}

/// Record the current errno as the Winsock error.
fn fail() {
    let e = unsafe { *libc::__errno_location() };
    set_wsa_error(wsa_from_errno(e));
}

fn check(r: c_int) -> i32 {
    if r < 0 {
        fail();
        SOCKET_ERROR
    } else {
        set_wsa_error(0);
        0
    }
}

fn fd(s: SOCKET) -> c_int {
    if s > i32::MAX as u64 {
        -1
    } else {
        s as c_int
    }
}

// ------------------------------------------------------------------ addresses

const WIN_AF_INET6: u16 = 23;
const LINUX_AF_INET6: u16 = 10;

fn family_to_linux(f: i32) -> i32 {
    if f == WIN_AF_INET6 as i32 {
        LINUX_AF_INET6 as i32
    } else {
        f
    }
}

fn family_to_windows(f: i32) -> i32 {
    if f == LINUX_AF_INET6 as i32 {
        WIN_AF_INET6 as i32
    } else {
        f
    }
}

/// A guest `sockaddr` copied into a host one (the family field differs for
/// IPv6; the rest of the layout matches).
unsafe fn addr_in(addr: *const u8, len: i32) -> Option<[u8; 128]> {
    if addr.is_null() || !(2..=128).contains(&len) {
        return None;
    }
    let mut buf = [0u8; 128];
    std::ptr::copy_nonoverlapping(addr, buf.as_mut_ptr(), len as usize);
    let fam = family_to_linux(u16::from_le_bytes([buf[0], buf[1]]) as i32) as u16;
    buf[..2].copy_from_slice(&fam.to_le_bytes());
    Some(buf)
}

/// Copy a host `sockaddr` back to the guest (truncating like Windows).
unsafe fn addr_out(host: &[u8; 128], host_len: u32, addr: *mut u8, len: *mut i32) {
    if addr.is_null() || len.is_null() {
        return;
    }
    let mut copy = *host;
    let fam = family_to_windows(u16::from_le_bytes([copy[0], copy[1]]) as i32) as u16;
    copy[..2].copy_from_slice(&fam.to_le_bytes());
    let n = (host_len as usize).min((*len).max(0) as usize).min(128);
    std::ptr::copy_nonoverlapping(copy.as_ptr(), addr, n);
    *len = host_len as i32;
}

// ------------------------------------------------------------------ sockets

unsafe extern "win64" fn socket(af: i32, kind: i32, protocol: i32) -> SOCKET {
    const SOCK_CLOEXEC: i32 = 0o2_000_000;
    let s = libc::socket(family_to_linux(af), kind | SOCK_CLOEXEC, protocol);
    if s < 0 {
        fail();
        INVALID_SOCKET
    } else {
        set_wsa_error(0);
        s as SOCKET
    }
}

unsafe extern "win64" fn closesocket(s: SOCKET) -> i32 {
    check(libc::close(fd(s)))
}

unsafe extern "win64" fn bind(s: SOCKET, addr: *const u8, len: i32) -> i32 {
    let Some(a) = addr_in(addr, len) else {
        set_wsa_error(WSAEFAULT);
        return SOCKET_ERROR;
    };
    check(libc::bind(fd(s), a.as_ptr().cast(), len as u32))
}

unsafe extern "win64" fn listen(s: SOCKET, backlog: i32) -> i32 {
    // SOMAXCONN is 0x7fffffff on Windows.
    check(libc::listen(fd(s), backlog.clamp(0, 4096)))
}

unsafe extern "win64" fn accept(s: SOCKET, addr: *mut u8, len: *mut i32) -> SOCKET {
    const SOCK_CLOEXEC: i32 = 0o2_000_000;
    let mut host = [0u8; 128];
    let mut host_len = 128u32;
    // On Windows an accepted socket inherits the listener's FIONBIO mode.
    const F_GETFL: i32 = 3;
    const O_NONBLOCK: i32 = 0o4000;
    const SOCK_NONBLOCK: i32 = 0o4000;
    let nonblocking = libc::fcntl(fd(s), F_GETFL) & O_NONBLOCK != 0;
    let flags = SOCK_CLOEXEC | if nonblocking { SOCK_NONBLOCK } else { 0 };
    let r = libc::accept4(fd(s), host.as_mut_ptr().cast(), &mut host_len, flags);
    if r < 0 {
        fail();
        return INVALID_SOCKET;
    }
    addr_out(&host, host_len, addr, len);
    set_wsa_error(0);
    r as SOCKET
}

unsafe extern "win64" fn connect(s: SOCKET, addr: *const u8, len: i32) -> i32 {
    let Some(a) = addr_in(addr, len) else {
        set_wsa_error(WSAEFAULT);
        return SOCKET_ERROR;
    };
    check(libc::connect(fd(s), a.as_ptr().cast(), len as u32))
}

unsafe extern "win64" fn getsockname(s: SOCKET, addr: *mut u8, len: *mut i32) -> i32 {
    let mut host = [0u8; 128];
    let mut host_len = 128u32;
    if libc::getsockname(fd(s), host.as_mut_ptr().cast(), &mut host_len) < 0 {
        fail();
        return SOCKET_ERROR;
    }
    addr_out(&host, host_len, addr, len);
    set_wsa_error(0);
    0
}

unsafe extern "win64" fn getpeername(s: SOCKET, addr: *mut u8, len: *mut i32) -> i32 {
    let mut host = [0u8; 128];
    let mut host_len = 128u32;
    if libc::getpeername(fd(s), host.as_mut_ptr().cast(), &mut host_len) < 0 {
        fail();
        return SOCKET_ERROR;
    }
    addr_out(&host, host_len, addr, len);
    set_wsa_error(0);
    0
}

unsafe extern "win64" fn shutdown(s: SOCKET, how: i32) -> i32 {
    // SD_RECEIVE/SD_SEND/SD_BOTH match SHUT_RD/WR/RDWR.
    check(libc::shutdown(fd(s), how))
}

const MSG_NOSIGNAL: i32 = 0x4000;

/// Windows `MSG_*` flags: OOB, PEEK and DONTROUTE match; WAITALL differs.
fn msg_flags(flags: i32) -> i32 {
    let mut f = flags & 0x7;
    if flags & 0x8 != 0 {
        f |= 0x100; // MSG_WAITALL
    }
    f
}

fn byte_result(r: isize) -> i32 {
    if r < 0 {
        fail();
        SOCKET_ERROR
    } else {
        set_wsa_error(0);
        r.min(i32::MAX as isize) as i32
    }
}

unsafe extern "win64" fn send(s: SOCKET, buf: *const c_void, len: i32, flags: i32) -> i32 {
    byte_result(libc::send(
        fd(s),
        buf,
        len.max(0) as usize,
        msg_flags(flags) | MSG_NOSIGNAL,
    ))
}

unsafe extern "win64" fn recv(s: SOCKET, buf: *mut c_void, len: i32, flags: i32) -> i32 {
    byte_result(libc::recv(fd(s), buf, len.max(0) as usize, msg_flags(flags)))
}

unsafe extern "win64" fn sendto(s: SOCKET, buf: *const c_void, len: i32, flags: i32, to: *const u8, tolen: i32) -> i32 {
    let flags = msg_flags(flags) | MSG_NOSIGNAL;
    if to.is_null() {
        return byte_result(libc::sendto(
            fd(s),
            buf,
            len.max(0) as usize,
            flags,
            std::ptr::null(),
            0,
        ));
    }
    let Some(a) = addr_in(to, tolen) else {
        set_wsa_error(WSAEFAULT);
        return SOCKET_ERROR;
    };
    byte_result(libc::sendto(
        fd(s),
        buf,
        len.max(0) as usize,
        flags,
        a.as_ptr().cast(),
        tolen as u32,
    ))
}

unsafe extern "win64" fn recvfrom(
    s: SOCKET,
    buf: *mut c_void,
    len: i32,
    flags: i32,
    from: *mut u8,
    fromlen: *mut i32,
) -> i32 {
    let mut host = [0u8; 128];
    let mut host_len = 128u32;
    let r = libc::recvfrom(
        fd(s),
        buf,
        len.max(0) as usize,
        msg_flags(flags),
        host.as_mut_ptr().cast(),
        &mut host_len,
    );
    if r >= 0 {
        addr_out(&host, host_len, from, fromlen);
    }
    byte_result(r)
}

// ------------------------------------------------------------------ options

const WIN_SOL_SOCKET: i32 = 0xFFFF;
const LINUX_SOL_SOCKET: i32 = 1;

/// How an option's value is represented on each side.
#[derive(Clone, Copy, PartialEq, Debug)]
enum OptKind {
    /// An int (or a BOOL) on both sides.
    Int,
    /// Windows: milliseconds (DWORD); Linux: `struct timeval`.
    Millis,
    /// Windows: `struct linger` of two u16; Linux: two ints.
    Linger,
}

/// (Linux level, Linux name, kind) for a Windows option.
fn map_option(level: i32, name: i32) -> Option<(i32, i32, OptKind)> {
    use OptKind::*;
    Some(match (level, name) {
        (WIN_SOL_SOCKET, 0x0004) => (LINUX_SOL_SOCKET, 2, Int), // SO_REUSEADDR
        (WIN_SOL_SOCKET, 0x0008) => (LINUX_SOL_SOCKET, 9, Int), // SO_KEEPALIVE
        (WIN_SOL_SOCKET, 0x0020) => (LINUX_SOL_SOCKET, 6, Int), // SO_BROADCAST
        (WIN_SOL_SOCKET, 0x0080) => (LINUX_SOL_SOCKET, 13, Linger), // SO_LINGER
        (WIN_SOL_SOCKET, 0x0100) => (LINUX_SOL_SOCKET, 10, Int), // SO_OOBINLINE
        (WIN_SOL_SOCKET, 0x1001) => (LINUX_SOL_SOCKET, 7, Int), // SO_SNDBUF
        (WIN_SOL_SOCKET, 0x1002) => (LINUX_SOL_SOCKET, 8, Int), // SO_RCVBUF
        (WIN_SOL_SOCKET, 0x1005) => (LINUX_SOL_SOCKET, 21, Millis), // SO_SNDTIMEO
        (WIN_SOL_SOCKET, 0x1006) => (LINUX_SOL_SOCKET, 20, Millis), // SO_RCVTIMEO
        (WIN_SOL_SOCKET, 0x1007) => (LINUX_SOL_SOCKET, 4, Int), // SO_ERROR
        (WIN_SOL_SOCKET, 0x1008) => (LINUX_SOL_SOCKET, 3, Int), // SO_TYPE
        (6, 0x0001) => (6, 1, Int),                             // IPPROTO_TCP, TCP_NODELAY
        (0, 4) => (0, 2, Int),                                  // IPPROTO_IP, IP_TTL
        (41, 27) => (41, 26, Int),                              // IPPROTO_IPV6, IPV6_V6ONLY
        _ => return None,
    })
}

unsafe extern "win64" fn setsockopt(s: SOCKET, level: i32, name: i32, val: *const u8, len: i32) -> i32 {
    let Some((lvl, nm, kind)) = map_option(level, name) else {
        crate::com::note_once(format!(
            "setsockopt level {level:#x} option {name:#x} isn't supported; ignored"
        ));
        set_wsa_error(0);
        return 0;
    };
    if val.is_null() || len < 1 {
        set_wsa_error(WSAEFAULT);
        return SOCKET_ERROR;
    }
    let r = match kind {
        OptKind::Int => {
            // BOOL options may be passed as a single byte.
            let v: i32 = if len >= 4 {
                (val as *const i32).read_unaligned()
            } else {
                *val as i32
            };
            libc::setsockopt(fd(s), lvl, nm, (&v as *const i32).cast(), 4)
        }
        OptKind::Millis => {
            let ms = (val as *const u32).read_unaligned() as i64;
            let tv = [ms / 1000, (ms % 1000) * 1000];
            libc::setsockopt(fd(s), lvl, nm, tv.as_ptr().cast(), 16)
        }
        OptKind::Linger => {
            let l = (val as *const [u16; 2]).read_unaligned();
            let v = [l[0] as i32, l[1] as i32];
            libc::setsockopt(fd(s), lvl, nm, v.as_ptr().cast(), 8)
        }
    };
    check(r)
}

unsafe extern "win64" fn getsockopt(s: SOCKET, level: i32, name: i32, val: *mut u8, len: *mut i32) -> i32 {
    let Some((lvl, nm, kind)) = map_option(level, name) else {
        set_wsa_error(WSAENOPROTOOPT);
        return SOCKET_ERROR;
    };
    if val.is_null() || len.is_null() {
        set_wsa_error(WSAEFAULT);
        return SOCKET_ERROR;
    }
    let mut buf = [0u8; 16];
    let mut n = 16u32;
    if libc::getsockopt(fd(s), lvl, nm, buf.as_mut_ptr().cast(), &mut n) < 0 {
        fail();
        return SOCKET_ERROR;
    }
    let out: Vec<u8> = match kind {
        OptKind::Int => {
            let mut v = i32::from_ne_bytes(buf[..4].try_into().unwrap());
            if (lvl, nm) == (LINUX_SOL_SOCKET, 4) && v != 0 {
                v = wsa_from_errno(v); // SO_ERROR reports a Winsock error
            }
            v.to_le_bytes().to_vec()
        }
        OptKind::Millis => {
            let sec = i64::from_ne_bytes(buf[..8].try_into().unwrap());
            let usec = i64::from_ne_bytes(buf[8..16].try_into().unwrap());
            ((sec * 1000 + usec / 1000) as u32).to_le_bytes().to_vec()
        }
        OptKind::Linger => {
            let on = i32::from_ne_bytes(buf[..4].try_into().unwrap()) as u16;
            let secs = i32::from_ne_bytes(buf[4..8].try_into().unwrap()) as u16;
            [on.to_le_bytes(), secs.to_le_bytes()].concat()
        }
    };
    let n = out.len().min((*len).max(0) as usize);
    std::ptr::copy_nonoverlapping(out.as_ptr(), val, n);
    *len = out.len() as i32;
    set_wsa_error(0);
    0
}

const FIONBIO: u32 = 0x8004_667E;
const FIONREAD: u32 = 0x4004_667F;

unsafe extern "win64" fn ioctlsocket(s: SOCKET, cmd: u32, arg: *mut u32) -> i32 {
    if arg.is_null() {
        set_wsa_error(WSAEFAULT);
        return SOCKET_ERROR;
    }
    match cmd {
        FIONBIO => {
            const F_GETFL: i32 = 3;
            const F_SETFL: i32 = 4;
            const O_NONBLOCK: i32 = 0o4000;
            let flags = libc::fcntl(fd(s), F_GETFL);
            if flags < 0 {
                fail();
                return SOCKET_ERROR;
            }
            let flags = if *arg != 0 {
                flags | O_NONBLOCK
            } else {
                flags & !O_NONBLOCK
            };
            check(libc::fcntl(fd(s), F_SETFL, flags))
        }
        FIONREAD => {
            let mut n: c_int = 0;
            let r = libc::ioctl(fd(s), 0x541B, &mut n as *mut c_int); // FIONREAD
            if r >= 0 {
                *arg = n.max(0) as u32;
            }
            check(r)
        }
        _ => {
            set_wsa_error(WSAEINVAL);
            SOCKET_ERROR
        }
    }
}

// ------------------------------------------------------------------ polling

/// `WSAPOLLFD` (16 bytes on x64).
#[repr(C)]
struct WsaPollFd {
    fd: SOCKET,
    events: i16,
    revents: i16,
}

/// Windows poll bits -> Linux.
fn poll_to_linux(e: i16) -> i16 {
    let e = e as u16;
    let mut l = 0u16;
    if e & 0x0100 != 0 {
        l |= 0x001 | 0x040; // POLLRDNORM
    }
    if e & 0x0200 != 0 {
        l |= 0x080; // POLLRDBAND
    }
    if e & 0x0400 != 0 {
        l |= 0x002; // POLLPRI
    }
    if e & 0x0010 != 0 {
        l |= 0x004 | 0x100; // POLLWRNORM
    }
    if e & 0x0020 != 0 {
        l |= 0x200; // POLLWRBAND
    }
    l as i16
}

/// Linux poll bits -> Windows.
fn poll_to_windows(l: i16) -> i16 {
    let l = l as u16;
    let mut e = 0u16;
    if l & (0x001 | 0x040) != 0 {
        e |= 0x0100;
    }
    if l & 0x080 != 0 {
        e |= 0x0200;
    }
    if l & 0x002 != 0 {
        e |= 0x0400;
    }
    if l & (0x004 | 0x100) != 0 {
        e |= 0x0010;
    }
    if l & 0x200 != 0 {
        e |= 0x0020;
    }
    if l & 0x008 != 0 {
        e |= 0x0001; // POLLERR
    }
    if l & 0x010 != 0 {
        e |= 0x0002; // POLLHUP
    }
    if l & 0x020 != 0 {
        e |= 0x0004; // POLLNVAL
    }
    e as i16
}

unsafe extern "win64" fn wsa_poll(fds: *mut WsaPollFd, count: u32, timeout: i32) -> i32 {
    if fds.is_null() && count > 0 {
        set_wsa_error(WSAEFAULT);
        return SOCKET_ERROR;
    }
    let mut host: Vec<libc::PollFd> = (0..count as usize)
        .map(|i| {
            let f = &*fds.add(i);
            libc::PollFd {
                fd: fd(f.fd),
                events: poll_to_linux(f.events),
                revents: 0,
            }
        })
        .collect();
    let r = libc::poll(host.as_mut_ptr(), count as u64, timeout);
    if r < 0 {
        fail();
        return SOCKET_ERROR;
    }
    for (i, h) in host.iter().enumerate() {
        (*fds.add(i)).revents = poll_to_windows(h.revents);
    }
    set_wsa_error(0);
    r
}

/// Windows `fd_set`: a count, then up to 64 sockets.
#[repr(C)]
struct FdSet {
    count: u32,
    sockets: [SOCKET; 64],
}

/// `select` through `poll`: the sets are rewritten to the ready sockets.
unsafe extern "win64" fn select(
    _nfds: i32,
    read: *mut FdSet,
    write: *mut FdSet,
    except: *mut FdSet,
    timeout: *const [i32; 2],
) -> i32 {
    const POLLIN: i16 = 0x001;
    const POLLPRI: i16 = 0x002;
    const POLLOUT: i16 = 0x004;
    let mut host: Vec<libc::PollFd> = Vec::new();
    let mut add = |set: *mut FdSet, events: i16| {
        if set.is_null() {
            return;
        }
        for i in 0..((*set).count as usize).min(64) {
            let f = fd((*set).sockets[i]);
            match host.iter_mut().find(|p| p.fd == f) {
                Some(p) => p.events |= events,
                None => host.push(libc::PollFd {
                    fd: f,
                    events,
                    revents: 0,
                }),
            }
        }
    };
    add(read, POLLIN);
    add(write, POLLOUT);
    add(except, POLLPRI);
    let ms = if timeout.is_null() {
        -1
    } else {
        let t = *timeout;
        (t[0] as i64 * 1000 + t[1] as i64 / 1000).clamp(0, i32::MAX as i64) as i32
    };
    let r = libc::poll(host.as_mut_ptr(), host.len() as u64, ms);
    if r < 0 {
        fail();
        return SOCKET_ERROR;
    }
    let mut ready = 0;
    // POLLERR 0x008, POLLHUP 0x010. As on Windows: a closed or reset
    // connection is readable; a failed connect is only in the except set,
    // never writable.
    const POLLERR: i16 = 0x008;
    const POLLHUP: i16 = 0x010;
    let mut keep = |set: *mut FdSet, bits: i16, exclude: i16| {
        if set.is_null() {
            return;
        }
        let n = ((*set).count as usize).min(64);
        let mut out = 0;
        for i in 0..n {
            let s = (*set).sockets[i];
            let hit = host
                .iter()
                .any(|p| p.fd == fd(s) && p.revents & bits != 0 && p.revents & exclude == 0);
            if hit {
                (*set).sockets[out] = s;
                out += 1;
            }
        }
        (*set).count = out as u32;
        ready += out as i32;
    };
    keep(read, POLLIN | POLLHUP | POLLERR, 0);
    keep(write, POLLOUT, POLLERR);
    keep(except, POLLPRI | POLLERR, 0);
    set_wsa_error(0);
    ready
}

unsafe extern "win64" fn wsa_fd_is_set(s: SOCKET, set: *const FdSet) -> i32 {
    if set.is_null() {
        return 0;
    }
    let set = &*set;
    let n = (set.count as usize).min(64);
    i32::from(set.sockets[..n].contains(&s))
}

// ------------------------------------------------------------------ names

/// `ADDRINFOA` (Windows field order).
#[repr(C)]
struct WinAddrInfo {
    flags: i32,
    family: i32,
    socktype: i32,
    protocol: i32,
    addrlen: usize,
    canonname: *mut c_char,
    addr: *mut u8,
    next: *mut WinAddrInfo,
}

/// Windows `AI_*` flags -> Linux.
fn ai_flags_to_linux(f: i32) -> i32 {
    let mut l = f & 0x7; // PASSIVE, CANONNAME, NUMERICHOST match
    if f & 0x0008 != 0 {
        l |= 0x0400; // AI_NUMERICSERV
    }
    if f & 0x0100 != 0 {
        l |= 0x0010; // AI_ALL
    }
    if f & 0x0400 != 0 {
        l |= 0x0020; // AI_ADDRCONFIG
    }
    if f & 0x0800 != 0 {
        l |= 0x0008; // AI_V4MAPPED
    }
    l
}

fn eai_to_wsa(e: c_int) -> i32 {
    match e {
        -1 => WSAEINVAL,              // EAI_BADFLAGS
        -2 | -5 => WSAHOST_NOT_FOUND, // EAI_NONAME, EAI_NODATA
        -3 => WSATRY_AGAIN,           // EAI_AGAIN
        -4 => WSANO_RECOVERY,         // EAI_FAIL
        -6 => WSAEAFNOSUPPORT,        // EAI_FAMILY
        -7 => WSAESOCKTNOSUPPORT,     // EAI_SOCKTYPE
        -8 => WSATYPE_NOT_FOUND,      // EAI_SERVICE
        -10 => WSA_NOT_ENOUGH_MEMORY,
        _ => WSANO_RECOVERY,
    }
}

extern "C" {
    fn malloc(n: usize) -> *mut c_void;
    fn free(p: *mut c_void);
}

/// `getaddrinfo(node, service, hints, &result)`: the host resolver, with the
/// result rebuilt in Windows' layout (each entry one allocation with its
/// address and name, freed by our `freeaddrinfo`).
unsafe extern "win64" fn getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const WinAddrInfo,
    out: *mut *mut WinAddrInfo,
) -> i32 {
    if out.is_null() {
        set_wsa_error(WSAEINVAL);
        return WSAEINVAL;
    }
    *out = std::ptr::null_mut();
    let host_hints = (!hints.is_null()).then(|| libc::AddrInfo {
        flags: ai_flags_to_linux((*hints).flags),
        family: family_to_linux((*hints).family),
        socktype: (*hints).socktype,
        protocol: (*hints).protocol,
        addrlen: 0,
        addr: std::ptr::null_mut(),
        canonname: std::ptr::null_mut(),
        next: std::ptr::null_mut(),
    });
    let mut res: *mut libc::AddrInfo = std::ptr::null_mut();
    let r = libc::getaddrinfo(
        node,
        service,
        host_hints.as_ref().map_or(std::ptr::null(), |h| h as *const _),
        &mut res,
    );
    if r != 0 {
        let e = eai_to_wsa(r);
        set_wsa_error(e);
        return e;
    }
    let mut head: *mut WinAddrInfo = std::ptr::null_mut();
    let mut tail: *mut *mut WinAddrInfo = &mut head;
    let mut p = res;
    while !p.is_null() {
        let h = &*p;
        let name = if h.canonname.is_null() {
            &[][..]
        } else {
            CStr::from_ptr(h.canonname).to_bytes_with_nul()
        };
        let size = std::mem::size_of::<WinAddrInfo>() + 128 + name.len();
        let block = malloc(size) as *mut u8;
        if block.is_null() {
            break;
        }
        std::ptr::write_bytes(block, 0, size);
        let entry = block as *mut WinAddrInfo;
        let addr = block.add(std::mem::size_of::<WinAddrInfo>());
        let len = (h.addrlen as usize).min(128);
        if !h.addr.is_null() {
            std::ptr::copy_nonoverlapping(h.addr as *const u8, addr, len);
            let fam = family_to_windows(u16::from_le_bytes([*addr, *addr.add(1)]) as i32) as u16;
            std::ptr::copy_nonoverlapping(fam.to_le_bytes().as_ptr(), addr, 2);
        }
        let canon = if name.is_empty() {
            std::ptr::null_mut()
        } else {
            let c = addr.add(128);
            std::ptr::copy_nonoverlapping(name.as_ptr(), c, name.len());
            c as *mut c_char
        };
        entry.write(WinAddrInfo {
            flags: 0,
            family: family_to_windows(h.family),
            socktype: h.socktype,
            protocol: h.protocol,
            addrlen: len,
            canonname: canon,
            addr,
            next: std::ptr::null_mut(),
        });
        *tail = entry;
        tail = &mut (*entry).next;
        p = h.next;
    }
    libc::freeaddrinfo(res);
    *out = head;
    set_wsa_error(0);
    0
}

unsafe extern "win64" fn freeaddrinfo(mut p: *mut WinAddrInfo) {
    while !p.is_null() {
        let next = (*p).next;
        free(p.cast());
        p = next;
    }
}

/// Windows `NI_*` flags -> Linux.
fn ni_flags_to_linux(f: i32) -> i32 {
    let mut l = 0;
    if f & 0x01 != 0 {
        l |= 0x04; // NI_NOFQDN
    }
    if f & 0x02 != 0 {
        l |= 0x01; // NI_NUMERICHOST
    }
    if f & 0x04 != 0 {
        l |= 0x08; // NI_NAMEREQD
    }
    if f & 0x08 != 0 {
        l |= 0x02; // NI_NUMERICSERV
    }
    if f & 0x10 != 0 {
        l |= 0x10; // NI_DGRAM
    }
    l
}

unsafe extern "win64" fn getnameinfo(
    addr: *const u8,
    len: i32,
    host: *mut c_char,
    hostlen: u32,
    serv: *mut c_char,
    servlen: u32,
    flags: i32,
) -> i32 {
    let Some(a) = addr_in(addr, len) else {
        set_wsa_error(WSAEFAULT);
        return WSAEFAULT;
    };
    let r = libc::getnameinfo(
        a.as_ptr().cast(),
        len as u32,
        host,
        hostlen,
        serv,
        servlen,
        ni_flags_to_linux(flags),
    );
    if r != 0 {
        let e = eai_to_wsa(r);
        set_wsa_error(e);
        return e;
    }
    set_wsa_error(0);
    0
}

unsafe extern "win64" fn gethostname(name: *mut c_char, len: i32) -> i32 {
    check(libc::gethostname(name, len.max(0) as usize))
}

// ------------------------------------------------------------------ the rest

extern "win64" fn htonl(v: u32) -> u32 {
    v.to_be()
}

extern "win64" fn htons(v: u16) -> u16 {
    v.to_be()
}

/// `inet_addr("a.b.c.d")`: the address in network order, or `INADDR_NONE`.
unsafe extern "win64" fn inet_addr(s: *const c_char) -> u32 {
    if s.is_null() {
        return u32::MAX;
    }
    match CStr::from_ptr(s)
        .to_str()
        .ok()
        .and_then(|t| t.trim().parse::<std::net::Ipv4Addr>().ok())
    {
        Some(ip) => u32::from_ne_bytes(ip.octets()),
        None => u32::MAX,
    }
}

thread_local! {
    static NTOA: Cell<[u8; 16]> = const { Cell::new([0; 16]) };
}

/// `inet_ntoa(in_addr)`: a per-thread buffer, as on Windows.
unsafe extern "win64" fn inet_ntoa(addr: u32) -> *const c_char {
    let ip = std::net::Ipv4Addr::from(addr.to_ne_bytes());
    let text = ip.to_string();
    NTOA.with(|c| {
        let mut b = [0u8; 16];
        b[..text.len()].copy_from_slice(text.as_bytes());
        c.set(b);
        c.as_ptr() as *const c_char
    })
}

extern "win64" fn wsa_get_last_error() -> i32 {
    LAST_ERROR.with(|c| c.get())
}

extern "win64" fn wsa_set_last_error(e: i32) {
    set_wsa_error(e);
}

/// `WSADATA` on x64: version fields, then the vendor pointer, then the
/// description and status strings.
#[repr(C)]
struct WsaData {
    version: u16,
    high_version: u16,
    max_sockets: u16,
    max_udp_dg: u16,
    vendor_info: *mut c_char,
    description: [u8; 257],
    system_status: [u8; 129],
}

unsafe extern "win64" fn wsa_startup(requested: u16, data: *mut WsaData) -> i32 {
    if data.is_null() {
        return WSAEFAULT;
    }
    let mut d = WsaData {
        version: requested.min(0x0202),
        high_version: 0x0202,
        max_sockets: 0,
        max_udp_dg: 0,
        vendor_info: std::ptr::null_mut(),
        description: [0; 257],
        system_status: [0; 129],
    };
    d.description[..11].copy_from_slice(b"WinSock 2.0");
    d.system_status[..7].copy_from_slice(b"Running");
    data.write(d);
    0
}

extern "win64" fn wsa_cleanup() -> i32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations() {
        assert_eq!(map_option(0xFFFF, 0x1006), Some((1, 20, OptKind::Millis)));
        assert_eq!(map_option(6, 1), Some((6, 1, OptKind::Int)));
        assert_eq!(map_option(0xFFFF, 0x7777), None);
        assert_eq!(wsa_from_errno(115), WSAEWOULDBLOCK, "non-blocking connect");
        assert_eq!(wsa_from_errno(111), WSAECONNREFUSED);
        // POLLIN on Windows is RDNORM|RDBAND.
        assert_eq!(poll_to_windows(poll_to_linux(0x0300)), 0x0300);
        assert_eq!(poll_to_windows(0x010), 0x0002, "POLLHUP");
        assert_eq!(ai_flags_to_linux(0x0001 | 0x0400), 0x0001 | 0x0020);
        assert_eq!(ni_flags_to_linux(0x0002 | 0x0008), 0x01 | 0x02);
        assert_eq!(std::mem::size_of::<WsaPollFd>(), 16);
        assert_eq!(std::mem::size_of::<WinAddrInfo>(), 48);
        assert_eq!(std::mem::size_of::<WsaData>(), 408);
    }

    #[test]
    fn address_helpers() {
        unsafe {
            let s = c"127.0.0.1";
            assert_eq!(inet_addr(s.as_ptr()), u32::from_ne_bytes([127, 0, 0, 1]));
            assert_eq!(inet_addr(c"nope".as_ptr()), u32::MAX);
            let p = inet_ntoa(u32::from_ne_bytes([10, 1, 2, 3]));
            assert_eq!(CStr::from_ptr(p).to_str().unwrap(), "10.1.2.3");
        }
        assert_eq!(htons(0x1234), 0x3412);
    }
}
