// SPDX-License-Identifier: GPL-3.0-or-later
//! `advapi32` security functions (`api-ms-win-security-*`): SIDs and file
//! access-control lists.
//!
//! UWP titles use these to widen access to files they create (RetroArch
//! grants "ALL APPLICATION PACKAGES" access to its folders). A title's
//! files under Hematite already belong to the user running it, so there is
//! nothing to change on Linux: the functions build and read real Windows
//! structures (SIDs, ACLs, security descriptors, in `LocalAlloc` memory so
//! `LocalFree` releases them), report a DACL that allows everyone, and
//! accept new ones without applying them.

#![allow(clippy::missing_safety_doc)]

use crate::ExportAddr;

const ERROR_SUCCESS: u32 = 0;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NONE_MAPPED: u32 = 1332;
const ERROR_INVALID_SID: u32 = 1337;

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "ConvertStringSidToSidW" => convert_string_sid_to_sid_w as *const () as usize,
        "GetSecurityInfo" => get_security_info as *const () as usize,
        "SetSecurityInfo" => set_security_info as *const () as usize,
        "SetEntriesInAclW" => set_entries_in_acl_w as *const () as usize,
        "IsValidSid" => is_valid_sid as *const () as usize,
        "GetLengthSid" => get_length_sid as *const () as usize,
        "EqualSid" => equal_sid as *const () as usize,
        "GetAce" => get_ace as *const () as usize,
        _ => return None,
    };
    Some(f)
}

/// `LocalAlloc(LMEM_ZEROINIT)` memory.
unsafe fn local_alloc(bytes: &[u8]) -> u64 {
    let p = crate::crt::libc::malloc(bytes.len().max(1)) as *mut u8;
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
    p as u64
}

// ------------------------------------------------------------------ SIDs

/// A binary SID: revision 1, sub-authority count, 48-bit big-endian
/// authority, little-endian 32-bit sub-authorities.
fn sid_bytes(authority: u64, subs: &[u32]) -> Vec<u8> {
    let mut b = vec![1, subs.len() as u8];
    b.extend_from_slice(&authority.to_be_bytes()[2..]);
    for s in subs {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// Parse `S-1-15-2-1` or an SDDL alias (`WD`, `AC`, ...).
fn parse_sid(text: &str) -> Option<Vec<u8>> {
    let alias = match text {
        "WD" => Some((1, vec![0])),       // Everyone
        "AC" => Some((15, vec![2, 1])),   // ALL APPLICATION PACKAGES
        "BA" => Some((5, vec![32, 544])), // Administrators
        "BU" => Some((5, vec![32, 545])), // Users
        "SY" => Some((5, vec![18])),      // Local System
        "AU" => Some((5, vec![11])),      // Authenticated Users
        "CO" => Some((3, vec![0])),       // Creator Owner
        "IU" => Some((5, vec![4])),       // Interactive
        _ => None,
    };
    if let Some((auth, subs)) = alias {
        return Some(sid_bytes(auth, &subs));
    }
    let mut parts = text.strip_prefix("S-").or_else(|| text.strip_prefix("s-"))?.split('-');
    if parts.next()? != "1" {
        return None;
    }
    let auth = parts.next()?;
    let auth = match auth.strip_prefix("0x").or_else(|| auth.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok()?,
        None => auth.parse().ok()?,
    };
    if auth >= 1 << 48 {
        return None;
    }
    let subs: Vec<u32> = parts.map(|p| p.parse().ok()).collect::<Option<_>>()?;
    (subs.len() <= 15).then(|| sid_bytes(auth, &subs))
}

unsafe fn sid_len(sid: *const u8) -> usize {
    8 + 4 * *sid.add(1) as usize
}

/// `ConvertStringSidToSidW(text, &sid)`.
unsafe extern "win64" fn convert_string_sid_to_sid_w(text: *const u16, out: *mut u64) -> i32 {
    if text.is_null() || out.is_null() {
        crate::kernel32::set_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    let mut n = 0;
    while *text.add(n) != 0 {
        n += 1;
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
    match parse_sid(s.trim()) {
        Some(sid) => {
            *out = local_alloc(&sid);
            1
        }
        None => {
            crate::kernel32::set_error(ERROR_INVALID_SID);
            0
        }
    }
}

unsafe extern "win64" fn is_valid_sid(sid: *const u8) -> i32 {
    i32::from(!sid.is_null() && *sid == 1 && *sid.add(1) <= 15)
}

unsafe extern "win64" fn get_length_sid(sid: *const u8) -> u32 {
    if is_valid_sid(sid) == 0 {
        0
    } else {
        sid_len(sid) as u32
    }
}

unsafe extern "win64" fn equal_sid(a: *const u8, b: *const u8) -> i32 {
    if is_valid_sid(a) == 0 || is_valid_sid(b) == 0 {
        crate::kernel32::set_error(ERROR_INVALID_SID);
        return 0;
    }
    let (la, lb) = (sid_len(a), sid_len(b));
    crate::kernel32::set_error(ERROR_SUCCESS);
    i32::from(la == lb && std::slice::from_raw_parts(a, la) == std::slice::from_raw_parts(b, lb))
}

// ------------------------------------------------------------------ ACLs

const ACL_REVISION: u8 = 2;
const ACCESS_ALLOWED: u8 = 0;
const ACCESS_DENIED: u8 = 1;
const FILE_ALL_ACCESS: u32 = 0x1f01ff;

/// An ACL from (type, flags, mask, SID) entries.
fn acl_bytes(aces: &[(u8, u8, u32, Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (kind, flags, mask, sid) in aces {
        let size = (8 + sid.len()) as u16;
        body.extend_from_slice(&[*kind, *flags]);
        body.extend_from_slice(&size.to_le_bytes());
        body.extend_from_slice(&mask.to_le_bytes());
        body.extend_from_slice(sid);
    }
    let mut acl = vec![ACL_REVISION, 0];
    acl.extend_from_slice(&((8 + body.len()) as u16).to_le_bytes());
    acl.extend_from_slice(&(aces.len() as u16).to_le_bytes());
    acl.extend_from_slice(&[0, 0]);
    acl.extend_from_slice(&body);
    acl
}

/// The entries of an existing ACL.
unsafe fn read_acl(acl: *const u8) -> Vec<(u8, u8, u32, Vec<u8>)> {
    let mut out = Vec::new();
    if acl.is_null() {
        return out;
    }
    let count = u16::from_le_bytes([*acl.add(4), *acl.add(5)]);
    let mut p = acl.add(8);
    for _ in 0..count {
        let size = u16::from_le_bytes([*p.add(2), *p.add(3)]) as usize;
        if size < 8 {
            break;
        }
        let mask = (p.add(4) as *const u32).read_unaligned();
        let sid = std::slice::from_raw_parts(p.add(8), size - 8).to_vec();
        out.push((*p, *p.add(1), mask, sid));
        p = p.add(size);
    }
    out
}

/// `GetAce(acl, index, &ace)`: a pointer to the entry inside the ACL.
unsafe extern "win64" fn get_ace(acl: *const u8, index: u32, out: *mut u64) -> i32 {
    if acl.is_null() || out.is_null() || index >= u16::from_le_bytes([*acl.add(4), *acl.add(5)]) as u32 {
        crate::kernel32::set_error(ERROR_INVALID_PARAMETER);
        return 0;
    }
    let mut p = acl.add(8);
    for _ in 0..index {
        p = p.add(u16::from_le_bytes([*p.add(2), *p.add(3)]) as usize);
    }
    *out = p as u64;
    1
}

/// `GetSecurityInfo(handle, type, info, &owner, &group, &dacl, &sacl, &sd)`:
/// a self-relative security descriptor whose DACL allows everyone.
unsafe extern "win64" fn get_security_info(
    _handle: u64,
    _object_type: u32,
    _info: u32,
    owner: *mut u64,
    group: *mut u64,
    dacl: *mut u64,
    sacl: *mut u64,
    descriptor: *mut u64,
) -> u32 {
    let acl = acl_bytes(&[(ACCESS_ALLOWED, 0, FILE_ALL_ACCESS, sid_bytes(1, &[0]))]);
    // SECURITY_DESCRIPTOR_RELATIVE: revision, sbz, control, owner, group,
    // sacl, dacl offsets; then the DACL.
    let mut sd = vec![1u8, 0];
    sd.extend_from_slice(&(0x8000u16 | 0x4).to_le_bytes()); // SE_SELF_RELATIVE | SE_DACL_PRESENT
    for off in [0u32, 0, 0, 20] {
        sd.extend_from_slice(&off.to_le_bytes());
    }
    sd.extend_from_slice(&acl);
    let p = local_alloc(&sd);
    for out in [owner, group, sacl] {
        if !out.is_null() {
            *out = 0;
        }
    }
    if !dacl.is_null() {
        *dacl = p + 20;
    }
    if descriptor.is_null() {
        crate::crt::libc::free(p as *mut _);
        if !dacl.is_null() {
            *dacl = 0;
        }
        return ERROR_INVALID_PARAMETER;
    }
    *descriptor = p;
    ERROR_SUCCESS
}

/// Accepted; Linux file permissions stay as they are.
extern "win64" fn set_security_info(
    _handle: u64,
    _object_type: u32,
    _info: u32,
    _owner: u64,
    _group: u64,
    _dacl: u64,
    _sacl: u64,
) -> u32 {
    ERROR_SUCCESS
}

/// `EXPLICIT_ACCESS_W` (48 bytes): permissions, mode, inheritance, then a
/// `TRUSTEE_W` at 16 (form at +12, name/SID pointer at +24).
unsafe extern "win64" fn set_entries_in_acl_w(count: u32, entries: *const u8, old: *const u8, new: *mut u64) -> u32 {
    if new.is_null() || (count > 0 && entries.is_null()) {
        return ERROR_INVALID_PARAMETER;
    }
    let mut aces = read_acl(old);
    for i in 0..count as usize {
        let e = entries.add(i * 48);
        let mask = (e as *const u32).read_unaligned();
        let mode = (e.add(4) as *const u32).read_unaligned();
        let inherit = (e.add(8) as *const u32).read_unaligned() as u8;
        let form = (e.add(16 + 12) as *const u32).read_unaligned();
        let sid = (e.add(16 + 24) as *const u64).read_unaligned() as *const u8;
        if form != 0 || sid.is_null() {
            // TRUSTEE_IS_NAME and object forms need account lookups.
            return ERROR_NONE_MAPPED;
        }
        let sid = std::slice::from_raw_parts(sid, sid_len(sid)).to_vec();
        match mode {
            // GRANT_ACCESS: add; SET_ACCESS: replace this trustee's allows
            1 => aces.push((ACCESS_ALLOWED, inherit, mask, sid)),
            2 => {
                aces.retain(|a| !(a.0 == ACCESS_ALLOWED && a.3 == sid));
                aces.push((ACCESS_ALLOWED, inherit, mask, sid));
            }
            // DENY_ACCESS goes first, as Windows orders denies
            3 => aces.insert(0, (ACCESS_DENIED, inherit, mask, sid)),
            // REVOKE_ACCESS
            4 => aces.retain(|a| a.3 != sid),
            _ => {}
        }
    }
    *new = local_alloc(&acl_bytes(&aces));
    ERROR_SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    #[test]
    fn sids_parse() {
        assert_eq!(parse_sid("S-1-15-2-1"), parse_sid("AC"));
        assert_eq!(parse_sid("S-1-1-0").unwrap(), vec![1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
        assert!(parse_sid("S-2-1").is_none() && parse_sid("garbage").is_none());
        unsafe {
            let mut sid = 0;
            assert_eq!(convert_string_sid_to_sid_w(w("S-1-15-2-1").as_ptr(), &mut sid), 1);
            assert_eq!(sid_len(sid as *const u8), 16);
            crate::crt::libc::free(sid as *mut _);
            assert_eq!(convert_string_sid_to_sid_w(w("S-x").as_ptr(), &mut sid), 0);
        }
    }

    #[test]
    fn acls_grow() {
        unsafe {
            let (mut dacl, mut sd) = (0u64, 0u64);
            let n = std::ptr::null_mut();
            assert_eq!(get_security_info(0, 1, 4, n, n, &mut dacl, n, &mut sd), 0);
            assert_eq!(read_acl(dacl as *const u8).len(), 1);
            let sid = parse_sid("AC").unwrap();
            let mut entry = [0u8; 48];
            entry[..4].copy_from_slice(&FILE_ALL_ACCESS.to_le_bytes());
            entry[4] = 1; // GRANT_ACCESS
            entry[40..48].copy_from_slice(&(sid.as_ptr() as u64).to_le_bytes());
            let mut new = 0;
            assert_eq!(set_entries_in_acl_w(1, entry.as_ptr(), dacl as *const u8, &mut new), 0);
            let aces = read_acl(new as *const u8);
            assert_eq!(aces.len(), 2);
            assert_eq!(aces[1], (ACCESS_ALLOWED, 0, FILE_ALL_ACCESS, sid));
            crate::crt::libc::free(new as *mut _);
            crate::crt::libc::free(sd as *mut _);
        }
    }
}
