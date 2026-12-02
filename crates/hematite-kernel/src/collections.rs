// SPDX-License-Identifier: GPL-3.0-or-later
//! WinRT collections handed to titles: read-only string lists
//! (`IVectorView<String>`, iterable with `IIterable`/`IIterator`), and
//! empty lists of any element type.
//!
//! Generic WinRT interfaces have IIDs derived from their type signature
//! (SHA-1 over `pinterface({piid};string)`); the ones below were computed
//! that way and match Windows' well-known values.

#![allow(clippy::missing_safety_doc)]

use std::sync::{Arc, Mutex, OnceLock};

use crate::com::{self, guid, Class, ClassInfo, Guid, Interface, E_POINTER, HRESULT, S_OK};

const IID_IVECTORVIEW_STRING: Guid = guid(
    0x2f13c006,
    0xa03a,
    0x5f69,
    [0xb0, 0x90, 0x75, 0xa4, 0x3e, 0x33, 0x42, 0x3e],
);
const IID_IITERABLE_STRING: Guid = guid(
    0xe2fcc7c1,
    0x3bfc,
    0x5a0b,
    [0xb2, 0xb0, 0x72, 0xe7, 0x69, 0xd1, 0xcb, 0x7e],
);
const IID_IITERATOR_STRING: Guid = guid(
    0x8c304ebb,
    0x6615,
    0x50a4,
    [0x88, 0x29, 0x87, 0x9e, 0xcd, 0x44, 0x32, 0x36],
);

const E_BOUNDS: HRESULT = 0x8000_000Bu32 as i32;

macro_rules! p {
    ($f:expr) => {
        Some($f as *const () as usize)
    };
}

struct Strings(Arc<Vec<String>>);

/// A read-only list of strings (one reference), as `IVectorView<String>`.
pub(crate) fn string_vector(items: Vec<String>) -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.Foundation.Collections.IVectorView`1<String>",
        interfaces: vec![
            Interface {
                name: "IVectorView<String>",
                iid: IID_IVECTORVIEW_STRING,
                methods: vec![
                    ("GetAt", p!(get_at)),
                    ("get_Size", p!(get_size)),
                    ("IndexOf", p!(index_of)),
                    ("GetMany", p!(get_many)),
                ],
            },
            Interface {
                name: "IIterable<String>",
                iid: IID_IITERABLE_STRING,
                methods: vec![("First", p!(first))],
            },
        ],
    });
    com::create(class, Strings(Arc::new(items)))
}

unsafe fn items<'a>(this: u64) -> &'a Arc<Vec<String>> {
    &com::data::<Strings>(this).0
}

unsafe extern "win64" fn get_at(this: u64, index: u32, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    match items(this).get(index as usize) {
        Some(s) => {
            *out = crate::winrt::new_hstring(s);
            S_OK
        }
        None => E_BOUNDS,
    }
}

unsafe extern "win64" fn get_size(this: u64, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = items(this).len() as u32;
    S_OK
}

unsafe extern "win64" fn index_of(this: u64, value: usize, index: *mut u32, found: *mut u8) -> HRESULT {
    if index.is_null() || found.is_null() {
        return E_POINTER;
    }
    let v = crate::winrt::hstring_to_string(value);
    match items(this).iter().position(|s| *s == v) {
        Some(i) => {
            *index = i as u32;
            *found = 1;
        }
        None => {
            *index = 0;
            *found = 0;
        }
    }
    S_OK
}

unsafe fn fill(list: &[String], start: usize, capacity: u32, out: *mut usize, actual: *mut u32) -> HRESULT {
    if actual.is_null() || (capacity > 0 && out.is_null()) {
        return E_POINTER;
    }
    let n = list.len().saturating_sub(start).min(capacity as usize);
    for i in 0..n {
        *out.add(i) = crate::winrt::new_hstring(&list[start + i]);
    }
    *actual = n as u32;
    S_OK
}

unsafe extern "win64" fn get_many(this: u64, start: u32, capacity: u32, out: *mut usize, actual: *mut u32) -> HRESULT {
    fill(items(this), start as usize, capacity, out, actual)
}

// ------------------------------------------------------------------ empty lists

/// The three IIDs of a generic list type: `IVectorView<T>`, `IIterable<T>`,
/// `IIterator<T>`.
pub(crate) struct ListIids {
    pub name: &'static str,
    pub view: Guid,
    pub iterable: Guid,
    pub iterator: Guid,
}

pub(crate) const PACKAGE_LIST: ListIids = ListIids {
    name: "Windows.Foundation.Collections.IVectorView`1<Windows.ApplicationModel.Package>",
    view: guid(
        0x0263c4d4,
        0x195c,
        0x5dc5,
        [0xa7, 0xca, 0x68, 0x06, 0xce, 0xca, 0x42, 0x0b],
    ),
    iterable: guid(
        0x69ad6aa7,
        0x0c49,
        0x5f27,
        [0xa5, 0xeb, 0xef, 0x4d, 0x59, 0x46, 0x7b, 0x6d],
    ),
    iterator: guid(
        0x0217f069,
        0x025c,
        0x5ee6,
        [0xa8, 0x7f, 0xe7, 0x82, 0xe3, 0xb6, 0x23, 0xae],
    ),
};

/// Known list types, so an empty view's iterator can find its IIDs.
const LIST_TYPES: [&ListIids; 1] = [&PACKAGE_LIST];

/// An empty `IVectorView<T>` (one reference). Its data is the view's IID,
/// which `First` uses to build a matching iterator.
pub(crate) fn empty_vector(iids: &'static ListIids) -> u64 {
    static CLASSES: Mutex<Vec<(Guid, &'static ClassInfo)>> = Mutex::new(Vec::new());
    let mut classes = CLASSES.lock().unwrap_or_else(|e| e.into_inner());
    let class = match classes.iter().find(|c| c.0 == iids.view) {
        Some(c) => c.1,
        None => {
            let class: &'static ClassInfo = Box::leak(Box::new(ClassInfo::new(Class {
                name: iids.name,
                interfaces: vec![
                    Interface {
                        name: "IVectorView<T>",
                        iid: iids.view,
                        methods: vec![
                            ("GetAt", p!(empty_get_at)),
                            ("get_Size", p!(empty_size)),
                            ("IndexOf", p!(empty_index_of)),
                            ("GetMany", p!(empty_get_many)),
                        ],
                    },
                    Interface {
                        name: "IIterable<T>",
                        iid: iids.iterable,
                        methods: vec![("First", p!(empty_first))],
                    },
                ],
            })));
            classes.push((iids.view, class));
            class
        }
    };
    com::create(class, iids.view)
}

unsafe extern "win64" fn empty_get_at(_this: u64, _index: u32, out: *mut usize) -> HRESULT {
    if !out.is_null() {
        *out = 0;
    }
    E_BOUNDS
}

unsafe extern "win64" fn empty_size(_this: u64, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    S_OK
}

unsafe extern "win64" fn empty_index_of(_this: u64, _value: usize, index: *mut u32, found: *mut u8) -> HRESULT {
    if index.is_null() || found.is_null() {
        return E_POINTER;
    }
    *index = 0;
    *found = 0;
    S_OK
}

unsafe extern "win64" fn empty_get_many(
    _this: u64,
    _start: u32,
    _capacity: u32,
    _out: usize,
    actual: *mut u32,
) -> HRESULT {
    if actual.is_null() {
        return E_POINTER;
    }
    *actual = 0;
    S_OK
}

/// `First()`: an iterator that's already at the end.
unsafe extern "win64" fn empty_first(this: u64, out: *mut u64) -> HRESULT {
    static CLASSES: Mutex<Vec<(Guid, &'static ClassInfo)>> = Mutex::new(Vec::new());
    if out.is_null() {
        return E_POINTER;
    }
    let view_iid = *com::data::<Guid>(this);
    let iterator = {
        let classes = CLASSES.lock().unwrap_or_else(|e| e.into_inner());
        classes.iter().find(|c| c.0 == view_iid).map(|c| c.1)
    };
    let iterator = match iterator {
        Some(c) => c,
        None => {
            let iids = LIST_TYPES
                .into_iter()
                .find(|l| l.view == view_iid)
                .expect("known list type");
            let class: &'static ClassInfo = Box::leak(Box::new(ClassInfo::new(Class {
                name: iids.name,
                interfaces: vec![Interface {
                    name: "IIterator<T>",
                    iid: iids.iterator,
                    methods: vec![
                        ("get_Current", p!(empty_current)),
                        ("get_HasCurrent", p!(empty_false)),
                        ("MoveNext", p!(empty_false)),
                        ("GetMany", p!(empty_iter_get_many)),
                    ],
                }],
            })));
            CLASSES
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((view_iid, class));
            class
        }
    };
    *out = com::create(iterator, ());
    S_OK
}

unsafe extern "win64" fn empty_current(_this: u64, out: *mut usize) -> HRESULT {
    if !out.is_null() {
        *out = 0;
    }
    E_BOUNDS
}

unsafe extern "win64" fn empty_false(_this: u64, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    S_OK
}

unsafe extern "win64" fn empty_iter_get_many(_this: u64, _capacity: u32, _out: usize, actual: *mut u32) -> HRESULT {
    if actual.is_null() {
        return E_POINTER;
    }
    *actual = 0;
    S_OK
}

// ------------------------------------------------------------------ iterator

struct Cursor {
    list: Arc<Vec<String>>,
    pos: Mutex<usize>,
}

unsafe extern "win64" fn first(this: u64, out: *mut u64) -> HRESULT {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    if out.is_null() {
        return E_POINTER;
    }
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.Foundation.Collections.IIterator`1<String>",
        interfaces: vec![Interface {
            name: "IIterator<String>",
            iid: IID_IITERATOR_STRING,
            methods: vec![
                ("get_Current", p!(current)),
                ("get_HasCurrent", p!(has_current)),
                ("MoveNext", p!(move_next)),
                ("GetMany", p!(iter_get_many)),
            ],
        }],
    });
    *out = com::create(
        class,
        Cursor {
            list: items(this).clone(),
            pos: Mutex::new(0),
        },
    );
    S_OK
}

unsafe fn cursor<'a>(this: u64) -> &'a Cursor {
    com::data::<Cursor>(this)
}

unsafe extern "win64" fn current(this: u64, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let c = cursor(this);
    let pos = *c.pos.lock().unwrap_or_else(|e| e.into_inner());
    match c.list.get(pos) {
        Some(s) => {
            *out = crate::winrt::new_hstring(s);
            S_OK
        }
        None => E_BOUNDS,
    }
}

unsafe extern "win64" fn has_current(this: u64, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let c = cursor(this);
    *out = u8::from(*c.pos.lock().unwrap_or_else(|e| e.into_inner()) < c.list.len());
    S_OK
}

unsafe extern "win64" fn move_next(this: u64, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let c = cursor(this);
    let mut pos = c.pos.lock().unwrap_or_else(|e| e.into_inner());
    if *pos < c.list.len() {
        *pos += 1;
    }
    *out = u8::from(*pos < c.list.len());
    S_OK
}

unsafe extern "win64" fn iter_get_many(this: u64, capacity: u32, out: *mut usize, actual: *mut u32) -> HRESULT {
    let c = cursor(this);
    let mut pos = c.pos.lock().unwrap_or_else(|e| e.into_inner());
    let hr = fill(&c.list, *pos, capacity, out, actual);
    if hr >= 0 {
        *pos += *actual as usize;
    }
    hr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_vector_and_iterator() {
        unsafe {
            let v = string_vector(vec!["en-US".into(), "de-DE".into()]);
            let mut n = 0;
            get_size(v, &mut n);
            assert_eq!(n, 2);
            let mut s = 0usize;
            assert_eq!(get_at(v, 1, &mut s), S_OK);
            assert_eq!(crate::winrt::hstring_to_string(s), "de-DE");
            assert_eq!(get_at(v, 2, &mut s), E_BOUNDS);

            let mut iterable = 0u64;
            assert_eq!(com::query(v, &IID_IITERABLE_STRING, &mut iterable), S_OK);
            let mut it = 0u64;
            first(iterable, &mut it);
            let mut seen = Vec::new();
            let mut more = 0u8;
            has_current(it, &mut more);
            while more != 0 {
                current(it, &mut s);
                seen.push(crate::winrt::hstring_to_string(s));
                move_next(it, &mut more);
            }
            assert_eq!(seen, ["en-US", "de-DE"]);
            let empty = empty_vector(&PACKAGE_LIST);
            let mut n = 9;
            empty_size(empty, &mut n);
            let mut it2 = 0u64;
            let mut iterable2 = 0u64;
            assert_eq!(com::query(empty, &PACKAGE_LIST.iterable, &mut iterable2), S_OK);
            empty_first(iterable2, &mut it2);
            let mut more2 = 1u8;
            empty_false(it2, &mut more2);
            assert_eq!((n, more2), (0, 0));
            com::release(it2);
            com::release(iterable2);
            com::release(empty);
            com::release(it);
            com::release(iterable);
            com::release(v);
        }
    }
}
