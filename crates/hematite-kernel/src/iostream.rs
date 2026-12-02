// SPDX-License-Identifier: GPL-3.0-or-later
//! `msvcp140`: the parts of iostreams and locales that the library exports
//! for `char` streams, which titles' inline header code calls into.
//!
//! These are C++ classes whose layout the title's own (inlined) code relies
//! on, so the objects are laid out exactly as Microsoft's STL declares them
//! (Apache-2.0 WITH LLVM-exception; `<streambuf>`, `<xiosbase>`, `<ios>`,
//! `<istream>`, `<ostream>`, `<xlocale>`):
//!
//! - `locale` is one pointer to a `_Locimp` (a reference-counted facet with
//!   a facet table). There is one, the classic "C" locale, and it holds a
//!   `ctype<char>` facet.
//! - `basic_streambuf<char>` (104 bytes): six indirect buffer pointers and
//!   counts, and a `locale*`. Virtual calls go through the object's own
//!   vtable, so a title's `basic_stringbuf` overrides work.
//! - `ios_base` (72 bytes) and `basic_ios<char>` (96).
//! - `basic_istream`/`basic_ostream` reach their `basic_ios` through a
//!   virtual base pointer, as MSVC lays out virtual inheritance.
//!
//! Numbers are formatted and parsed like the "C" locale's `num_put` and
//! `num_get`. Exceptions requested with `ios::exceptions()` aren't thrown
//! yet (a note says so).

#![allow(clippy::missing_safety_doc)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::ExportAddr;

const EOF: i32 = -1;

// ios_base flags
const SKIPWS: u32 = 0x1;
const UNITBUF: u32 = 0x2;
const UPPERCASE: u32 = 0x4;
const SHOWBASE: u32 = 0x8;
const SHOWPOS: u32 = 0x20;
const LEFT: u32 = 0x40;
const INTERNAL: u32 = 0x100;
const DEC: u32 = 0x200;
const OCT: u32 = 0x400;
const HEX: u32 = 0x800;
const BOOLALPHA: u32 = 0x4000;
const ADJUSTFIELD: u32 = 0x1c0;
const BASEFIELD: u32 = 0xe00;

// iostate
const EOFBIT: u32 = 0x1;
const FAILBIT: u32 = 0x2;
const BADBIT: u32 = 0x4;
const STATMASK: u32 = 0x17;

// ios_base events
const ERASE_EVENT: i32 = 0;
const IMBUE_EVENT: i32 = 1;

unsafe fn rd<T: Copy>(p: u64, off: u64) -> T {
    ((p + off) as *const T).read_unaligned()
}

unsafe fn wr<T>(p: u64, off: u64, v: T) {
    ((p + off) as *mut T).write_unaligned(v)
}

/// The function in slot `index` of the object's vtable.
unsafe fn slot(this: u64, index: usize) -> u64 {
    *(rd::<u64>(this, 0) as *const u64).add(index)
}

unsafe fn malloc(n: usize) -> u64 {
    crate::crt::libc::malloc(n) as u64
}

unsafe fn free(p: u64) {
    crate::crt::libc::free(p as *mut _)
}

/// A vtable with an empty RTTI locator slot in front; returns the address
/// objects point at.
fn vtable(methods: &[usize]) -> u64 {
    let mut v = vec![0usize];
    v.extend_from_slice(methods);
    let v: &'static [usize] = Box::leak(v.into_boxed_slice());
    &v[1] as *const usize as u64
}

macro_rules! f {
    ($f:expr) => {
        $f as *const () as usize
    };
}

// ------------------------------------------------------------------ exports

const SB: &str = "?$basic_streambuf@DU?$char_traits@D@std@@@std@@";
const IOS: &str = "?$basic_ios@DU?$char_traits@D@std@@@std@@";
const IS: &str = "?$basic_istream@DU?$char_traits@D@std@@@std@@";
const OS: &str = "?$basic_ostream@DU?$char_traits@D@std@@@std@@";
const SBARG: &str = "PEAV?$basic_streambuf@DU?$char_traits@D@std@@@1@_N@Z";

fn exports() -> &'static HashMap<String, usize> {
    static E: OnceLock<HashMap<String, usize>> = OnceLock::new();
    E.get_or_init(|| {
        let list: Vec<(String, usize)> = vec![
            // locale
            ("?classic@locale@std@@SAAEBV12@XZ".into(), f!(locale_classic)),
            (
                "?_Getgloballocale@locale@std@@CAPEAV_Locimp@12@XZ".into(),
                f!(get_global_locale),
            ),
            ("?id@?$ctype@D@std@@2V0locale@2@A".into(), ctype_id() as usize),
            (
                "?_Getcat@?$ctype@D@std@@SA_KPEAPEBVfacet@locale@2@PEBV42@@Z".into(),
                f!(ctype_getcat),
            ),
            ("??Bid@locale@std@@QEAA_KXZ".into(), f!(locale_id_index)),
            ("?getloc@ios_base@std@@QEBA?AVlocale@2@XZ".into(), f!(ios_getloc)),
            ("??0_Lockit@std@@QEAA@H@Z".into(), f!(lockit_ctor)),
            ("??1_Lockit@std@@QEAA@XZ".into(), f!(lockit_dtor)),
            // ios_base
            ("?good@ios_base@std@@QEBA_NXZ".into(), f!(ios_good)),
            ("?fail@ios_base@std@@QEBA_NXZ".into(), f!(ios_fail)),
            ("?bad@ios_base@std@@QEBA_NXZ".into(), f!(ios_bad)),
            ("?eof@ios_base@std@@QEBA_NXZ".into(), f!(ios_eof)),
            ("?rdstate@ios_base@std@@QEBAHXZ".into(), f!(ios_rdstate)),
            ("??Bios_base@std@@QEBA_NXZ".into(), f!(ios_good_bool)),
            ("??7ios_base@std@@QEBA_NXZ".into(), f!(ios_fail)),
            // basic_ios<char>
            (format!("??0{IOS}IEAA@XZ"), f!(basic_ios_ctor)),
            (format!("??1{IOS}UEAA@XZ"), f!(basic_ios_dtor)),
            (format!("?clear@{IOS}QEAAXH_N@Z"), f!(basic_ios_clear)),
            (format!("?setstate@{IOS}QEAAXH_N@Z"), f!(basic_ios_setstate)),
            (format!("?imbue@{IOS}QEAA?AVlocale@2@AEBV32@@Z"), f!(basic_ios_imbue)),
            // basic_streambuf<char>
            (format!("??0{SB}IEAA@XZ"), f!(sb_ctor)),
            (format!("??1{SB}UEAA@XZ"), f!(sb_dtor)),
            (format!("?_Lock@{SB}UEAAXXZ"), f!(sb_nop)),
            (format!("?_Unlock@{SB}UEAAXXZ"), f!(sb_nop)),
            (format!("?imbue@{SB}MEAAXAEBVlocale@2@@Z"), f!(sb_imbue)),
            (format!("?sync@{SB}MEAAHXZ"), f!(sb_zero)),
            (format!("?showmanyc@{SB}MEAA_JXZ"), f!(sb_zero)),
            (format!("?setbuf@{SB}MEAAPEAV12@PEAD_J@Z"), f!(sb_setbuf)),
            (format!("?overflow@{SB}MEAAHH@Z"), f!(sb_eof1)),
            (format!("?pbackfail@{SB}MEAAHH@Z"), f!(sb_eof1)),
            (format!("?underflow@{SB}MEAAHXZ"), f!(sb_eof0)),
            (format!("?uflow@{SB}MEAAHXZ"), f!(sb_uflow)),
            (format!("?xsgetn@{SB}MEAA_JPEAD_J@Z"), f!(sb_xsgetn)),
            (format!("?xsputn@{SB}MEAA_JPEBD_J@Z"), f!(sb_xsputn)),
            (format!("?sputc@{SB}QEAAHD@Z"), f!(sb_sputc)),
            (format!("?sputn@{SB}QEAA_JPEBD_J@Z"), f!(sb_sputn)),
            (format!("?sgetn@{SB}QEAA_JPEAD_J@Z"), f!(sb_sgetn)),
            (format!("?sgetc@{SB}QEAAHXZ"), f!(sb_sgetc)),
            (format!("?sbumpc@{SB}QEAAHXZ"), f!(sb_sbumpc)),
            (format!("?snextc@{SB}QEAAHXZ"), f!(sb_snextc)),
            // basic_istream<char>
            (format!("??0{IS}QEAA@{SBARG}"), f!(istream_ctor)),
            (format!("??1{IS}UEAA@XZ"), f!(istream_dtor)),
            (format!("?_Ipfx@{IS}QEAA_N_N@Z"), f!(istream_ipfx)),
            (format!("??5{IS}QEAAAEAV01@AEAN@Z"), f!(istream_read_double)),
            // basic_ostream<char>
            (format!("??0{OS}QEAA@{SBARG}"), f!(ostream_ctor)),
            (format!("??1{OS}UEAA@XZ"), f!(ostream_dtor)),
            (format!("?flush@{OS}QEAAAEAV12@XZ"), f!(ostream_flush)),
            (format!("?_Osfx@{OS}QEAAXXZ"), f!(ostream_osfx)),
            (format!("??6{OS}QEAAAEAV01@H@Z"), f!(ostream_write_int)),
            (format!("??6{OS}QEAAAEAV01@_N@Z"), f!(ostream_write_bool)),
        ];
        list.into_iter().collect()
    })
}

pub fn resolve(name: &str) -> Option<ExportAddr> {
    exports().get(name).copied()
}

// ------------------------------------------------------------------ _Lockit

/// `_Lockit(kind)`: the library's global recursive locks (locale, stream...).
fn lockit_keys() -> &'static [u64; 8] {
    static K: OnceLock<Box<[u64; 8]>> = OnceLock::new();
    K.get_or_init(|| {
        let k = Box::new([0u64; 8]);
        for i in 0..8 {
            crate::handles::crit_init(&k[i] as *const u64 as usize);
        }
        k
    })
}

unsafe extern "win64" fn lockit_ctor(this: *mut i32, kind: i32) -> *mut i32 {
    let kind = kind.clamp(0, 7);
    *this = kind;
    crate::handles::crit_enter(&lockit_keys()[kind as usize] as *const u64 as usize, false);
    this
}

unsafe extern "win64" fn lockit_dtor(this: *mut i32) {
    let kind = (*this).clamp(0, 7);
    crate::handles::crit_leave(&lockit_keys()[kind as usize] as *const u64 as usize);
}

// ------------------------------------------------------------------ locales and facets

/// `locale::facet`'s layout: vtable (`~_Facet_base`, `_Incref`, `_Decref`)
/// and a 32-bit reference count. Ours start with a count that never drops
/// to zero, so they're never deleted.
const IMMORTAL: u32 = 1 << 30;

unsafe extern "win64" fn facet_dtor(this: u64, _flags: u32) -> u64 {
    this
}

unsafe extern "win64" fn facet_incref(this: u64) {
    (*((this + 8) as *const AtomicU32)).fetch_add(1, Ordering::Relaxed);
}

unsafe extern "win64" fn facet_decref(this: u64) -> u64 {
    if (*((this + 8) as *const AtomicU32)).fetch_sub(1, Ordering::AcqRel) == 1 {
        this
    } else {
        0
    }
}

/// `locale::_Locimp`: facet header, then `_Facetvec`, `_Facetcount`,
/// `_Catmask`, `_Xparent`, `_Name` (`_Yarn<char>`: pointer, nul char).
#[repr(C)]
struct Locimp {
    vtable: u64,
    refs: u32,
    facets: *mut u64,
    count: usize,
    catmask: i32,
    xparent: bool,
    name: *const u8,
    nul: u8,
}

/// `ctype<char>::id`: we give it its index up front.
const CTYPE_INDEX: u64 = 2;
/// The next index `locale::id` hands out.
static NEXT_ID: Mutex<u64> = Mutex::new(16);
const FACETS: usize = 64;

fn classic_locimp() -> u64 {
    static L: OnceLock<u64> = OnceLock::new();
    *L.get_or_init(|| {
        let vt = vtable(&[f!(facet_dtor), f!(facet_incref), f!(facet_decref)]);
        let facets: &'static mut [u64] = Box::leak(vec![0u64; FACETS].into_boxed_slice());
        facets[CTYPE_INDEX as usize] = ctype_facet();
        let imp = Box::leak(Box::new(Locimp {
            vtable: vt,
            refs: IMMORTAL,
            facets: facets.as_mut_ptr(),
            count: FACETS,
            catmask: 0x3f, // all categories
            xparent: false,
            name: c"C".as_ptr().cast(),
            nul: 0,
        }));
        imp as *mut Locimp as u64
    })
}

/// `locale::classic()`: a `const locale&`.
extern "win64" fn locale_classic() -> u64 {
    static C: OnceLock<Box<u64>> = OnceLock::new();
    &**C.get_or_init(|| Box::new(classic_locimp())) as *const u64 as u64
}

extern "win64" fn get_global_locale() -> u64 {
    classic_locimp()
}

fn ctype_id() -> u64 {
    static ID: OnceLock<Box<u64>> = OnceLock::new();
    &**ID.get_or_init(|| Box::new(CTYPE_INDEX)) as *const u64 as u64
}

/// `locale::id::operator size_t()`: the facet's index, assigned on first use.
unsafe extern "win64" fn locale_id_index(this: *mut u64) -> u64 {
    let mut next = NEXT_ID.lock().unwrap();
    if *this == 0 {
        *this = *next;
        *next += 1;
    }
    *this
}

/// `ctype<char>::_Getcat(&facet, locale)`: the facet for a lazy lookup.
unsafe extern "win64" fn ctype_getcat(out: *mut u64, _locale: u64) -> u64 {
    if !out.is_null() && *out == 0 {
        *out = ctype_facet();
    }
    2 // _X_CTYPE
}

unsafe fn locimp_incref(imp: u64) {
    let f: unsafe extern "win64" fn(u64) = std::mem::transmute(slot(imp, 1));
    f(imp);
}

unsafe fn locimp_decref(imp: u64) {
    let f: unsafe extern "win64" fn(u64) -> u64 = std::mem::transmute(slot(imp, 2));
    let dead = f(imp);
    if dead != 0 {
        let dtor: unsafe extern "win64" fn(u64, u32) -> u64 = std::mem::transmute(slot(dead, 0));
        dtor(dead, 1);
    }
}

/// `new locale` (the classic one).
unsafe fn new_locale() -> u64 {
    let loc = malloc(8);
    let imp = classic_locimp();
    locimp_incref(imp);
    wr(loc, 0, imp);
    loc
}

/// `delete locale`.
unsafe fn delete_locale(loc: u64) {
    if loc != 0 {
        let imp: u64 = rd(loc, 0);
        if imp != 0 {
            locimp_decref(imp);
        }
        free(loc);
    }
}

/// `*dst = *src` for locales.
unsafe fn locale_assign(dst: u64, src: u64) {
    let (old, new): (u64, u64) = (rd(dst, 0), rd(src, 0));
    if old != new {
        locimp_incref(new);
        wr(dst, 0, new);
        if old != 0 {
            locimp_decref(old);
        }
    }
}

/// Construct a copy of `*src` at `dst`.
unsafe fn locale_copy_to(dst: u64, src: u64) {
    let imp: u64 = rd(src, 0);
    locimp_incref(imp);
    wr(dst, 0, imp);
}

// ctype<char>

const UP: u16 = 0x1;
const LO: u16 = 0x2;
const DI: u16 = 0x4;
const SP: u16 = 0x8;
const PU: u16 = 0x10;
const CT: u16 = 0x20;
const BL: u16 = 0x40;
const HX: u16 = 0x80;
const AL: u16 = 0x100;
/// `ctype_base::space`.
const SPACE: u16 = SP | BL;

/// The "C" locale's classification table, as the UCRT's.
const fn classic_table() -> [u16; 256] {
    let mut t = [0u16; 256];
    let mut c = 0;
    while c < 128 {
        t[c] = match c as u8 {
            b'\t' => SP | CT | BL,
            b'\n' | 0x0b | 0x0c | b'\r' => SP | CT,
            0..=0x1f | 0x7f => CT,
            b' ' => SP | BL,
            b'0'..=b'9' => DI | HX,
            b'A'..=b'F' => UP | HX | AL,
            b'G'..=b'Z' => UP | AL,
            b'a'..=b'f' => LO | HX | AL,
            b'g'..=b'z' => LO | AL,
            _ => PU,
        };
        c += 1;
    }
    t
}

static CTYPE_TABLE: [u16; 256] = classic_table();

/// `ctype<char>`: facet header, then `_Locinfo::_Ctypevec`
/// (`_Page`, `_Table`, `_Delfl`, `_LocaleName`).
#[repr(C)]
struct CtypeFacet {
    vtable: u64,
    refs: u32,
    page: u32,
    table: *const u16,
    delfl: i32,
    locale_name: u64,
}

fn ctype_facet() -> u64 {
    static F: OnceLock<u64> = OnceLock::new();
    *F.get_or_init(|| {
        // MSVC groups overloaded virtuals and lists each group in reverse
        // declaration order: the range forms come first.
        let vt = vtable(&[
            f!(facet_dtor),
            f!(facet_incref),
            f!(facet_decref),
            f!(ctype_tolower_range),
            f!(ctype_tolower),
            f!(ctype_toupper_range),
            f!(ctype_toupper),
            f!(ctype_widen_range),
            f!(ctype_widen),
            f!(ctype_narrow_range),
            f!(ctype_narrow),
        ]);
        Box::leak(Box::new(CtypeFacet {
            vtable: vt,
            refs: IMMORTAL,
            page: 0,
            table: CTYPE_TABLE.as_ptr(),
            delfl: 0,
            locale_name: 0,
        })) as *mut CtypeFacet as u64
    })
}

extern "win64" fn ctype_tolower(_this: u64, c: u32) -> u8 {
    (c as u8).to_ascii_lowercase()
}

unsafe extern "win64" fn ctype_tolower_range(_this: u64, first: *mut u8, last: *const u8) -> *const u8 {
    let mut p = first;
    while (p as *const u8) < last {
        *p = (*p).to_ascii_lowercase();
        p = p.add(1);
    }
    p
}

extern "win64" fn ctype_toupper(_this: u64, c: u32) -> u8 {
    (c as u8).to_ascii_uppercase()
}

unsafe extern "win64" fn ctype_toupper_range(_this: u64, first: *mut u8, last: *const u8) -> *const u8 {
    let mut p = first;
    while (p as *const u8) < last {
        *p = (*p).to_ascii_uppercase();
        p = p.add(1);
    }
    p
}

extern "win64" fn ctype_widen(_this: u64, c: u32) -> u8 {
    c as u8
}

unsafe extern "win64" fn ctype_widen_range(_this: u64, first: *const u8, last: *const u8, dest: *mut u8) -> *const u8 {
    let n = last.offset_from(first).max(0) as usize;
    std::ptr::copy(first, dest, n);
    last
}

extern "win64" fn ctype_narrow(_this: u64, c: u32, _default: u32) -> u8 {
    c as u8
}

unsafe extern "win64" fn ctype_narrow_range(
    _this: u64,
    first: *const u8,
    last: *const u8,
    _default: u32,
    dest: *mut u8,
) -> *const u8 {
    ctype_widen_range(0, first, last, dest)
}

/// The "C" classification bits of `c` (0 outside 0..=255).
pub(crate) fn classify(c: i32) -> u16 {
    if (0..256).contains(&c) {
        CTYPE_TABLE[c as usize]
    } else {
        0
    }
}

fn is_space(c: i32) -> bool {
    (0..256).contains(&c) && CTYPE_TABLE[c as usize] & SPACE != 0
}

// ------------------------------------------------------------------ basic_streambuf<char>

mod sb {
    pub const GFIRST: u64 = 8;
    pub const PFIRST: u64 = 16;
    pub const IGFIRST: u64 = 24;
    pub const IPFIRST: u64 = 32;
    pub const GNEXT: u64 = 40;
    pub const PNEXT: u64 = 48;
    pub const IGNEXT: u64 = 56;
    pub const IPNEXT: u64 = 64;
    pub const GCOUNT: u64 = 72;
    pub const PCOUNT: u64 = 76;
    pub const IGCOUNT: u64 = 80;
    pub const IPCOUNT: u64 = 88;
    pub const PLOCALE: u64 = 96;

    // vtable slots
    pub const LOCK: usize = 1;
    pub const UNLOCK: usize = 2;
    pub const OVERFLOW: usize = 3;
    pub const UNDERFLOW: usize = 6;
    pub const UFLOW: usize = 7;
    pub const XSGETN: usize = 8;
    pub const XSPUTN: usize = 9;
    pub const SYNC: usize = 13;
    pub const IMBUE: usize = 14;
}

fn streambuf_vtable() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| {
        vtable(&[
            f!(sb_deleting_dtor),
            f!(sb_nop),
            f!(sb_nop),
            f!(sb_eof1),
            f!(sb_eof1),
            f!(sb_zero),
            f!(sb_eof0),
            f!(sb_uflow),
            f!(sb_xsgetn),
            f!(sb_xsputn),
            f!(sb_seekoff),
            f!(sb_seekpos),
            f!(sb_setbuf),
            f!(sb_zero),
            f!(sb_imbue),
        ])
    })
}

// The indirect buffer pointers (derived classes may redirect them).
unsafe fn gnext(s: u64) -> u64 {
    rd(rd::<u64>(s, sb::IGNEXT), 0)
}
unsafe fn set_gnext(s: u64, v: u64) {
    wr(rd::<u64>(s, sb::IGNEXT), 0, v)
}
unsafe fn gcount(s: u64) -> i32 {
    rd(rd::<u64>(s, sb::IGCOUNT), 0)
}
unsafe fn set_gcount(s: u64, v: i32) {
    wr(rd::<u64>(s, sb::IGCOUNT), 0, v)
}
unsafe fn pnext(s: u64) -> u64 {
    rd(rd::<u64>(s, sb::IPNEXT), 0)
}
unsafe fn pcount(s: u64) -> i32 {
    rd(rd::<u64>(s, sb::IPCOUNT), 0)
}

/// Characters left in the read buffer.
unsafe fn gnavail(s: u64) -> i64 {
    if gnext(s) != 0 {
        gcount(s) as i64
    } else {
        0
    }
}

unsafe fn pnavail(s: u64) -> i64 {
    if pnext(s) != 0 {
        pcount(s) as i64
    } else {
        0
    }
}

/// `_Gninc()`: the current read position, then advance.
unsafe fn gninc(s: u64) -> u64 {
    let p = gnext(s);
    set_gcount(s, gcount(s) - 1);
    set_gnext(s, p + 1);
    p
}

unsafe fn gbump(s: u64, n: i32) {
    set_gcount(s, gcount(s) - n);
    set_gnext(s, gnext(s) + n as u64);
}

unsafe fn pbump(s: u64, n: i32) {
    let c = rd::<u64>(s, sb::IPCOUNT);
    wr(c, 0, pcount(s) - n);
    let p = rd::<u64>(s, sb::IPNEXT);
    wr(p, 0, pnext(s) + n as u64);
}

unsafe fn v_int0(s: u64, index: usize) -> i32 {
    let f: unsafe extern "win64" fn(u64) -> i32 = std::mem::transmute(slot(s, index));
    f(s)
}

unsafe fn v_overflow(s: u64, c: i32) -> i32 {
    let f: unsafe extern "win64" fn(u64, i32) -> i32 = std::mem::transmute(slot(s, sb::OVERFLOW));
    f(s, c)
}

unsafe fn v_xsputn(s: u64, p: *const u8, n: i64) -> i64 {
    let f: unsafe extern "win64" fn(u64, *const u8, i64) -> i64 = std::mem::transmute(slot(s, sb::XSPUTN));
    f(s, p, n)
}

unsafe fn v_void(s: u64, index: usize) {
    let f: unsafe extern "win64" fn(u64) = std::mem::transmute(slot(s, index));
    f(s)
}

/// `basic_streambuf()`: no buffers, the global locale.
unsafe extern "win64" fn sb_ctor(this: u64) -> u64 {
    wr(this, 0, streambuf_vtable());
    for off in (8..96).step_by(8) {
        wr(this, off, 0u64);
    }
    wr(this, sb::IGFIRST, this + sb::GFIRST);
    wr(this, sb::IPFIRST, this + sb::PFIRST);
    wr(this, sb::IGNEXT, this + sb::GNEXT);
    wr(this, sb::IPNEXT, this + sb::PNEXT);
    wr(this, sb::IGCOUNT, this + sb::GCOUNT);
    wr(this, sb::IPCOUNT, this + sb::PCOUNT);
    wr(this, sb::PLOCALE, new_locale());
    this
}

unsafe extern "win64" fn sb_dtor(this: u64) {
    wr(this, 0, streambuf_vtable());
    delete_locale(rd(this, sb::PLOCALE));
    wr(this, sb::PLOCALE, 0u64);
}

unsafe extern "win64" fn sb_deleting_dtor(this: u64, flags: u32) -> u64 {
    sb_dtor(this);
    if flags & 1 != 0 {
        free(this);
    }
    this
}

extern "win64" fn sb_nop(_this: u64) {}

extern "win64" fn sb_zero(_this: u64) -> i64 {
    0
}

extern "win64" fn sb_eof0(_this: u64) -> i32 {
    EOF
}

extern "win64" fn sb_eof1(_this: u64, _c: i32) -> i32 {
    EOF
}

extern "win64" fn sb_setbuf(this: u64, _buf: u64, _n: i64) -> u64 {
    this
}

extern "win64" fn sb_imbue(_this: u64, _locale: u64) {}

/// `fpos` of -1 (24 bytes, returned through a hidden pointer).
unsafe extern "win64" fn sb_seekoff(_this: u64, ret: *mut [i64; 3], _off: i64, _way: i32, _mode: i32) -> *mut [i64; 3] {
    *ret = [-1, 0, 0];
    ret
}

unsafe extern "win64" fn sb_seekpos(_this: u64, ret: *mut [i64; 3], _pos: u64, _mode: i32) -> *mut [i64; 3] {
    *ret = [-1, 0, 0];
    ret
}

unsafe extern "win64" fn sb_uflow(this: u64) -> i32 {
    if v_int0(this, sb::UNDERFLOW) == EOF {
        EOF
    } else {
        *(gninc(this) as *const u8) as i32
    }
}

unsafe extern "win64" fn sb_xsgetn(this: u64, mut dst: *mut u8, mut count: i64) -> i64 {
    let start = count;
    while count > 0 {
        let avail = gnavail(this);
        if avail > 0 {
            let n = avail.min(count);
            std::ptr::copy_nonoverlapping(gnext(this) as *const u8, dst, n as usize);
            dst = dst.add(n as usize);
            count -= n;
            gbump(this, n as i32);
        } else {
            let c = v_int0(this, sb::UFLOW);
            if c == EOF {
                break;
            }
            *dst = c as u8;
            dst = dst.add(1);
            count -= 1;
        }
    }
    start - count
}

unsafe extern "win64" fn sb_xsputn(this: u64, mut src: *const u8, mut count: i64) -> i64 {
    let start = count;
    while count > 0 {
        let avail = pnavail(this);
        if avail > 0 {
            let n = avail.min(count);
            std::ptr::copy_nonoverlapping(src, pnext(this) as *mut u8, n as usize);
            src = src.add(n as usize);
            count -= n;
            pbump(this, n as i32);
        } else if v_overflow(this, *src as i32) == EOF {
            break;
        } else {
            src = src.add(1);
            count -= 1;
        }
    }
    start - count
}

unsafe extern "win64" fn sb_sputc(this: u64, c: u32) -> i32 {
    let c = c as u8;
    if pnavail(this) > 0 {
        let p = pnext(this);
        *(p as *mut u8) = c;
        pbump(this, 1);
        c as i32
    } else {
        v_overflow(this, c as i32)
    }
}

unsafe extern "win64" fn sb_sputn(this: u64, src: *const u8, count: i64) -> i64 {
    v_xsputn(this, src, count)
}

unsafe extern "win64" fn sb_sgetn(this: u64, dst: *mut u8, count: i64) -> i64 {
    let f: unsafe extern "win64" fn(u64, *mut u8, i64) -> i64 = std::mem::transmute(slot(this, sb::XSGETN));
    f(this, dst, count)
}

unsafe extern "win64" fn sb_sgetc(this: u64) -> i32 {
    if gnavail(this) > 0 {
        *(gnext(this) as *const u8) as i32
    } else {
        v_int0(this, sb::UNDERFLOW)
    }
}

unsafe extern "win64" fn sb_sbumpc(this: u64) -> i32 {
    if gnavail(this) > 0 {
        *(gninc(this) as *const u8) as i32
    } else {
        v_int0(this, sb::UFLOW)
    }
}

unsafe extern "win64" fn sb_snextc(this: u64) -> i32 {
    if gnavail(this) > 1 {
        set_gcount(this, gcount(this) - 1);
        let p = gnext(this) + 1;
        set_gnext(this, p);
        *(p as *const u8) as i32
    } else if sb_sbumpc(this) == EOF {
        EOF
    } else {
        sb_sgetc(this)
    }
}

/// `pubimbue(locale)`: tell the buffer, then keep a copy.
unsafe fn sb_pubimbue(s: u64, locale: u64) {
    let f: unsafe extern "win64" fn(u64, u64) = std::mem::transmute(slot(s, sb::IMBUE));
    f(s, locale);
    locale_assign(rd(s, sb::PLOCALE), locale);
}

// ------------------------------------------------------------------ ios_base / basic_ios<char>

mod ios {
    pub const STDSTR: u64 = 8;
    pub const STATE: u64 = 16;
    pub const EXCEPT: u64 = 20;
    pub const FMTFL: u64 = 24;
    pub const PREC: u64 = 32;
    pub const WIDE: u64 = 40;
    pub const ARR: u64 = 48;
    pub const CALLS: u64 = 56;
    pub const PLOC: u64 = 64;
    pub const STRBUF: u64 = 72;
    pub const TIESTR: u64 = 80;
    pub const FILLCH: u64 = 88;
    pub const SIZE: u64 = 96;
}

fn basic_ios_vtable() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| vtable(&[f!(basic_ios_deleting_dtor)]))
}

unsafe extern "win64" fn ios_good(this: u64) -> bool {
    rd::<u32>(this, ios::STATE) == 0
}

unsafe extern "win64" fn ios_good_bool(this: u64) -> bool {
    rd::<u32>(this, ios::STATE) & (BADBIT | FAILBIT) == 0
}

unsafe extern "win64" fn ios_fail(this: u64) -> bool {
    rd::<u32>(this, ios::STATE) & (BADBIT | FAILBIT) != 0
}

unsafe extern "win64" fn ios_bad(this: u64) -> bool {
    rd::<u32>(this, ios::STATE) & BADBIT != 0
}

unsafe extern "win64" fn ios_eof(this: u64) -> bool {
    rd::<u32>(this, ios::STATE) & EOFBIT != 0
}

unsafe extern "win64" fn ios_rdstate(this: u64) -> u32 {
    rd(this, ios::STATE)
}

/// `ios_base::getloc()`, returned by value through a hidden pointer.
unsafe extern "win64" fn ios_getloc(this: u64, ret: u64) -> u64 {
    locale_copy_to(ret, rd(this, ios::PLOC));
    ret
}

/// `ios_base::clear(state, reraise)`.
unsafe fn base_clear(this: u64, state: u32) {
    let state = state & STATMASK;
    wr(this, ios::STATE, state);
    if state & rd::<u32>(this, ios::EXCEPT) != 0 {
        crate::com::note_once(
            "iostreams: ios::exceptions() would throw ios_base::failure here; it isn't thrown yet".into(),
        );
    }
}

unsafe extern "win64" fn basic_ios_clear(this: u64, state: u32, _reraise: u32) {
    let bad = if rd::<u64>(this, ios::STRBUF) == 0 { BADBIT } else { 0 };
    base_clear(this, state | bad);
}

unsafe extern "win64" fn basic_ios_setstate(this: u64, state: u32, reraise: u32) {
    basic_ios_clear(this, rd::<u32>(this, ios::STATE) | state, reraise);
}

/// `ios_base::_Callfns(event)`: registered callbacks, `(event, ios_base&, index)`.
unsafe fn call_fns(this: u64, event: i32) {
    // _Fnarray: { next, int index, callback }
    let mut p: u64 = rd(this, ios::CALLS);
    while p != 0 {
        let f: unsafe extern "win64" fn(i32, u64, i32) = std::mem::transmute(rd::<u64>(p, 16));
        f(event, this, rd(p, 8));
        p = rd(p, 0);
    }
}

/// `basic_ios::imbue(locale)`: returns the old locale.
unsafe extern "win64" fn basic_ios_imbue(this: u64, ret: u64, locale: u64) -> u64 {
    let ploc: u64 = rd(this, ios::PLOC);
    locale_copy_to(ret, ploc);
    locale_assign(ploc, locale);
    call_fns(this, IMBUE_EVENT);
    let s: u64 = rd(this, ios::STRBUF);
    if s != 0 {
        sb_pubimbue(s, locale);
    }
    ret
}

/// `basic_ios()` (protected): everything zero; `init` fills it in.
unsafe extern "win64" fn basic_ios_ctor(this: u64) -> u64 {
    std::ptr::write_bytes(this as *mut u8, 0, ios::SIZE as usize);
    wr(this, 0, basic_ios_vtable());
    this
}

/// `~basic_ios()` / `~ios_base()`: callbacks, the iword/pword arrays, the locale.
unsafe extern "win64" fn basic_ios_dtor(this: u64) {
    wr(this, 0, basic_ios_vtable());
    if rd::<u64>(this, ios::STDSTR) != 0 {
        return; // a standard stream: never torn down
    }
    call_fns(this, ERASE_EVENT);
    for list in [ios::ARR, ios::CALLS] {
        let mut p: u64 = rd(this, list);
        while p != 0 {
            let next = rd(p, 0);
            free(p);
            p = next;
        }
        wr(this, list, 0u64);
    }
    delete_locale(rd(this, ios::PLOC));
    wr(this, ios::PLOC, 0u64);
}

unsafe extern "win64" fn basic_ios_deleting_dtor(this: u64, flags: u32) -> u64 {
    basic_ios_dtor(this);
    if flags & 1 != 0 {
        free(this);
    }
    this
}

/// `basic_ios::init(streambuf, isstd)`.
unsafe fn basic_ios_init(this: u64, s: u64) {
    wr(this, ios::STDSTR, 0u64);
    wr(this, ios::EXCEPT, 0u32);
    wr(this, ios::FMTFL, SKIPWS | DEC);
    wr(this, ios::PREC, 6i64);
    wr(this, ios::WIDE, 0i64);
    wr(this, ios::ARR, 0u64);
    wr(this, ios::CALLS, 0u64);
    base_clear(this, 0);
    wr(this, ios::PLOC, new_locale());
    wr(this, ios::STRBUF, s);
    wr(this, ios::TIESTR, 0u64);
    wr(this, ios::FILLCH, b' ');
    if s == 0 {
        basic_ios_setstate(this, BADBIT, 0);
    }
}

// ------------------------------------------------------------------ basic_istream / basic_ostream

/// `basic_istream` and `basic_ostream` inherit `basic_ios` virtually: the
/// object starts with a pointer to a table whose second entry is the
/// offset to the `basic_ios` part.
unsafe fn ios_of(stream: u64) -> u64 {
    let vbtable: u64 = rd(stream, 0);
    stream.wrapping_add(rd::<i32>(vbtable, 4) as i64 as u64)
}

/// Where `basic_ios` sits in a stream we construct as the complete object:
/// after the virtual base pointer, `_Chcount` (istream only) and a
/// vtordisp slot.
const ISTREAM_IOS: i32 = 24;
const OSTREAM_IOS: i32 = 16;

fn vbtable(offset: i32) -> u64 {
    Box::leak(Box::new([0i32, offset])) as *mut [i32; 2] as u64
}

fn istream_vbtable() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| vbtable(ISTREAM_IOS))
}

fn ostream_vbtable() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| vbtable(OSTREAM_IOS))
}

/// The vtable of the `basic_ios` part while the stream is (only) an
/// istream/ostream: its destructor receives the `basic_ios` pointer.
fn istream_vtable() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| vtable(&[f!(istream_deleting_dtor)]))
}

fn ostream_vtable() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| vtable(&[f!(ostream_deleting_dtor)]))
}

/// `basic_istream(streambuf*, isstd)`; the hidden last argument is nonzero
/// when this is the complete object (and so builds the virtual base).
unsafe extern "win64" fn istream_ctor(this: u64, s: u64, _isstd: u32, complete: i32) -> u64 {
    if complete != 0 {
        wr(this, 0, istream_vbtable());
        wr(this, (ISTREAM_IOS - 4) as u64, 0u32);
        basic_ios_ctor(this + ISTREAM_IOS as u64);
    }
    let ios = ios_of(this);
    wr(ios, 0, istream_vtable());
    wr(this, 8, 0i64); // _Chcount
    basic_ios_init(ios, s);
    this
}

unsafe extern "win64" fn istream_dtor(this: u64) {
    wr(ios_of(this), 0, istream_vtable());
}

unsafe extern "win64" fn istream_deleting_dtor(ios: u64, flags: u32) -> u64 {
    let this = ios - ISTREAM_IOS as u64;
    istream_dtor(this);
    basic_ios_dtor(ios);
    if flags & 1 != 0 {
        free(this);
    }
    this
}

unsafe extern "win64" fn ostream_ctor(this: u64, s: u64, _isstd: u32, complete: i32) -> u64 {
    if complete != 0 {
        wr(this, 0, ostream_vbtable());
        wr(this, (OSTREAM_IOS - 4) as u64, 0u32);
        basic_ios_ctor(this + OSTREAM_IOS as u64);
    }
    let ios = ios_of(this);
    wr(ios, 0, ostream_vtable());
    basic_ios_init(ios, s);
    this
}

unsafe extern "win64" fn ostream_dtor(this: u64) {
    wr(ios_of(this), 0, ostream_vtable());
}

unsafe extern "win64" fn ostream_deleting_dtor(ios: u64, flags: u32) -> u64 {
    let this = ios - OSTREAM_IOS as u64;
    ostream_dtor(this);
    basic_ios_dtor(ios);
    if flags & 1 != 0 {
        free(this);
    }
    this
}

// istream

/// `_Ipfx(noskip)`: check the state, flush the tied stream, skip spaces.
unsafe extern "win64" fn istream_ipfx(this: u64, noskip: u32) -> bool {
    let ios = ios_of(this);
    if rd::<u32>(ios, ios::STATE) != 0 {
        basic_ios_setstate(ios, FAILBIT, 0);
        return false;
    }
    let tie: u64 = rd(ios, ios::TIESTR);
    if tie != 0 {
        ostream_flush(tie);
    }
    let s: u64 = rd(ios, ios::STRBUF);
    if noskip & 0xff == 0 && rd::<u32>(ios, ios::FMTFL) & SKIPWS != 0 {
        let mut c = sb_sgetc(s);
        loop {
            if c == EOF {
                basic_ios_setstate(ios, EOFBIT | FAILBIT, 0);
                break;
            }
            if !is_space(c) {
                break;
            }
            c = sb_snextc(s);
        }
    }
    rd::<u32>(ios, ios::STATE) == 0
}

/// `operator>>(double&)`, as `num_get` reads a floating-point field.
unsafe extern "win64" fn istream_read_double(this: u64, out: *mut f64) -> u64 {
    let ios = ios_of(this);
    let s: u64 = rd(ios, ios::STRBUF);
    sb_lock(s);
    let mut state = 0;
    if istream_ipfx(this, 0) {
        let mut text = String::new();
        let mut c = sb_sgetc(s);
        let take = |c: &mut i32, text: &mut String| {
            text.push(*c as u8 as char);
            *c = sb_snextc(s);
        };
        let digits = |c: i32| (b'0' as i32..=b'9' as i32).contains(&c);
        if c == b'+' as i32 || c == b'-' as i32 {
            take(&mut c, &mut text);
        }
        let mut any = false;
        while digits(c) {
            take(&mut c, &mut text);
            any = true;
        }
        if c == b'.' as i32 {
            take(&mut c, &mut text);
            while digits(c) {
                take(&mut c, &mut text);
                any = true;
            }
        }
        if any && (c == b'e' as i32 || c == b'E' as i32) {
            take(&mut c, &mut text);
            if c == b'+' as i32 || c == b'-' as i32 {
                take(&mut c, &mut text);
            }
            let mut exp = false;
            while digits(c) {
                take(&mut c, &mut text);
                exp = true;
            }
            any = exp;
        }
        if c == EOF {
            state |= EOFBIT;
        }
        match text.parse::<f64>() {
            Ok(v) if any && v.is_finite() => *out = v,
            Ok(v) if any => {
                *out = v; // ±HUGE_VAL
                state |= FAILBIT;
            }
            _ => {
                *out = 0.0;
                state |= FAILBIT;
            }
        }
    }
    sb_unlock(s);
    if state != 0 {
        basic_ios_setstate(ios, state, 0);
    }
    this
}

// ostream

unsafe fn sb_lock(s: u64) {
    if s != 0 {
        v_void(s, sb::LOCK);
    }
}

unsafe fn sb_unlock(s: u64) {
    if s != 0 {
        v_void(s, sb::UNLOCK);
    }
}

/// `sentry`: lock the buffer, flush the tied stream; whether output may go
/// ahead.
unsafe fn ostream_sentry(this: u64) -> bool {
    let ios = ios_of(this);
    sb_lock(rd(ios, ios::STRBUF));
    if rd::<u32>(ios, ios::STATE) != 0 {
        return false;
    }
    let tie: u64 = rd(ios, ios::TIESTR);
    if tie != 0 && tie != this {
        ostream_flush(tie);
    }
    rd::<u32>(ios, ios::STATE) == 0
}

/// `~sentry`: `_Osfx` (unless unwinding), then unlock.
unsafe fn ostream_sentry_end(this: u64) {
    if !crate::cxx::uncaught() {
        ostream_osfx(this);
    }
    sb_unlock(rd(ios_of(this), ios::STRBUF));
}

unsafe extern "win64" fn ostream_osfx(this: u64) {
    let ios = ios_of(this);
    if rd::<u32>(ios, ios::STATE) == 0 && rd::<u32>(ios, ios::FMTFL) & UNITBUF != 0 {
        let s: u64 = rd(ios, ios::STRBUF);
        if v_int0(s, sb::SYNC) == -1 {
            basic_ios_setstate(ios, BADBIT, 0);
        }
    }
}

unsafe extern "win64" fn ostream_flush(this: u64) -> u64 {
    let ios = ios_of(this);
    let s: u64 = rd(ios, ios::STRBUF);
    if s != 0 {
        if ostream_sentry(this) && v_int0(s, sb::SYNC) == -1 {
            basic_ios_setstate(ios, BADBIT, 0);
        }
        ostream_sentry_end(this);
    }
    this
}

/// Pad `prefix` + `body` to the stream's width with its fill character, as
/// its adjustment flags say, and write it; the width resets to 0.
unsafe fn put_field(this: u64, prefix: &str, body: &str) {
    let ios = ios_of(this);
    let mut state = 0;
    if ostream_sentry(this) {
        let width = rd::<i64>(ios, ios::WIDE).max(0) as usize;
        let len = prefix.len() + body.len();
        let pad = width.saturating_sub(len);
        let fill = (rd::<u8>(ios, ios::FILLCH) as char).to_string().repeat(pad);
        let text = match rd::<u32>(ios, ios::FMTFL) & ADJUSTFIELD {
            LEFT => format!("{prefix}{body}{fill}"),
            INTERNAL => format!("{prefix}{fill}{body}"),
            _ => format!("{fill}{prefix}{body}"),
        };
        let s: u64 = rd(ios, ios::STRBUF);
        if v_xsputn(s, text.as_ptr(), text.len() as i64) != text.len() as i64 {
            state |= BADBIT;
        }
        wr(ios, ios::WIDE, 0i64);
    }
    ostream_sentry_end(this);
    if state != 0 {
        basic_ios_setstate(ios, state, 0);
    }
}

/// An integer as `num_put` formats it: base, `showbase`, `showpos`,
/// `uppercase`. Octal and hex print the value's unsigned 32-bit form.
fn format_int(value: i32, flags: u32) -> (String, String) {
    match flags & BASEFIELD {
        HEX => {
            let v = value as u32;
            let body = if flags & UPPERCASE != 0 {
                format!("{v:X}")
            } else {
                format!("{v:x}")
            };
            let prefix = match (flags & SHOWBASE != 0, flags & UPPERCASE != 0) {
                (true, true) => "0X",
                (true, false) => "0x",
                _ => "",
            };
            (prefix.into(), body)
        }
        OCT => {
            let v = value as u32;
            let prefix = if flags & SHOWBASE != 0 && v != 0 { "0" } else { "" };
            (prefix.into(), format!("{v:o}"))
        }
        _ => {
            let sign = if value < 0 {
                "-"
            } else if flags & SHOWPOS != 0 {
                "+"
            } else {
                ""
            };
            (sign.into(), value.unsigned_abs().to_string())
        }
    }
}

unsafe extern "win64" fn ostream_write_int(this: u64, value: i32) -> u64 {
    let flags: u32 = rd(ios_of(this), ios::FMTFL);
    let (prefix, body) = format_int(value, flags);
    put_field(this, &prefix, &body);
    this
}

unsafe extern "win64" fn ostream_write_bool(this: u64, value: u32) -> u64 {
    let value = value & 0xff != 0;
    let flags: u32 = rd(ios_of(this), ios::FMTFL);
    if flags & BOOLALPHA != 0 {
        put_field(this, "", if value { "true" } else { "false" });
    } else {
        let (prefix, body) = format_int(value as i32, flags);
        put_field(this, &prefix, &body);
    }
    this
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_format_like_num_put() {
        assert_eq!(format_int(42, DEC), ("".into(), "42".into()));
        assert_eq!(format_int(-7, DEC | SHOWPOS), ("-".into(), "7".into()));
        assert_eq!(format_int(7, DEC | SHOWPOS), ("+".into(), "7".into()));
        assert_eq!(format_int(-1, HEX), ("".into(), "ffffffff".into()));
        assert_eq!(format_int(255, HEX | SHOWBASE | UPPERCASE), ("0X".into(), "FF".into()));
        assert_eq!(format_int(8, OCT | SHOWBASE), ("0".into(), "10".into()));
        assert_eq!(format_int(0, OCT | SHOWBASE), ("".into(), "0".into()));
    }

    #[test]
    fn classic_table_classifies() {
        assert!(is_space(b' ' as i32) && is_space(b'\t' as i32) && is_space(b'\n' as i32));
        assert!(!is_space(b'a' as i32) && !is_space(EOF) && !is_space(0xa0));
        assert_eq!(CTYPE_TABLE[b'A' as usize], UP | HX | AL);
        assert_eq!(CTYPE_TABLE[b'5' as usize], DI | HX);
    }

    #[test]
    fn streambuf_buffers_and_streams() {
        unsafe {
            // A streambuf whose read and write areas point into local arrays.
            let mut obj = [0u64; 13];
            let s = obj.as_mut_ptr() as u64;
            sb_ctor(s);
            let mut input = *b"  3.5e2 rest";
            wr(rd::<u64>(s, sb::IGFIRST), 0, input.as_mut_ptr() as u64);
            set_gnext(s, input.as_mut_ptr() as u64);
            set_gcount(s, input.len() as i32);
            let mut output = [0u8; 32];
            wr(rd::<u64>(s, sb::IPFIRST), 0, output.as_mut_ptr() as u64);
            wr(rd::<u64>(s, sb::IPNEXT), 0, output.as_mut_ptr() as u64);
            wr(rd::<u64>(s, sb::IPCOUNT), 0, output.len() as i32);

            // An istream over it.
            let mut is = [0u64; 15];
            let i = is.as_mut_ptr() as u64;
            istream_ctor(i, s, 0, 1);
            let mut d = 0.0;
            istream_read_double(i, &mut d);
            assert_eq!(d, 350.0);
            assert_eq!(rd::<u32>(ios_of(i), ios::STATE), 0);
            assert_eq!(sb_sgetc(s), b' ' as i32);
            istream_read_double(i, &mut d); // "rest": fails
            assert_eq!((d, rd::<u32>(ios_of(i), ios::STATE)), (0.0, FAILBIT));

            // An ostream: width, fill, adjustment, bools.
            let mut os = [0u64; 14];
            let o = os.as_mut_ptr() as u64;
            ostream_ctor(o, s, 0, 1);
            let oi = ios_of(o);
            wr(oi, ios::WIDE, 5i64);
            wr(oi, ios::FILLCH, b'*');
            ostream_write_int(o, -42);
            wr(oi, ios::FMTFL, rd::<u32>(oi, ios::FMTFL) | BOOLALPHA);
            ostream_write_bool(o, 1);
            sb_sputc(s, b'!' as u32);
            ostream_flush(o);
            assert_eq!(&output[..10], b"**-42true!");
            assert_eq!(rd::<u32>(oi, ios::STATE), 0);

            istream_deleting_dtor(ios_of(i), 0);
            ostream_deleting_dtor(oi, 0);
            sb_dtor(s);
        }
    }
}
