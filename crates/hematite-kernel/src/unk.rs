// SPDX-License-Identifier: GPL-3.0-or-later
//! Host objects for classic COM interfaces with inheritance (Direct3D,
//! DXGI): one vtable per object, `IUnknown`'s three methods followed by every
//! method of the most-derived interface in order. Asking for any interface in
//! the chain returns the same pointer, as in real COM. Unwritten methods are
//! traps that report `Class.Method` (see `com.rs`).

#![allow(clippy::missing_safety_doc)]

use std::any::Any;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::com::{read_guid, Guid, E_NOINTERFACE, E_POINTER, HRESULT, IID_IUNKNOWN, S_OK};

pub(crate) struct UnkClass {
    name: &'static str,
    /// The interfaces this object answers to (all share its vtable).
    iids: Vec<Guid>,
    vtable: Vec<usize>,
    /// Other interfaces, as separate objects (`this`, iid → new reference).
    extra: Option<unsafe fn(u64, &Guid) -> Option<u64>>,
}

impl UnkClass {
    /// `methods`: everything after `IUnknown`, in vtable order.
    pub(crate) fn new(name: &'static str, iids: Vec<Guid>, methods: Vec<(&'static str, Option<usize>)>) -> UnkClass {
        let mut vtable = vec![
            query_interface as *const () as usize,
            add_ref as *const () as usize,
            release as *const () as usize,
        ];
        for (method, imp) in methods {
            vtable.push(imp.unwrap_or_else(|| crate::com::trap(format!("{name}.{method}"))));
        }
        UnkClass {
            name,
            iids,
            vtable,
            extra: None,
        }
    }

    /// Answer `QueryInterface` for more interfaces through `f`.
    pub(crate) fn with_extra(mut self, f: unsafe fn(u64, &Guid) -> Option<u64>) -> UnkClass {
        self.extra = Some(f);
        self
    }
}

#[repr(C)]
pub(crate) struct Unk {
    vtbl: *const usize,
    refs: AtomicU32,
    class: &'static UnkClass,
    data: Box<dyn Any + Send + Sync>,
}

/// A new object with one reference.
pub(crate) fn create(class: &'static UnkClass, data: impl Any + Send + Sync) -> u64 {
    Box::into_raw(Box::new(Unk {
        vtbl: class.vtable.as_ptr(),
        refs: AtomicU32::new(1),
        class,
        data: Box::new(data),
    })) as u64
}

pub(crate) unsafe fn data<'a, T: 'static>(this: u64) -> &'a T {
    let obj = &*(this as *const Unk);
    obj.data
        .downcast_ref::<T>()
        .unwrap_or_else(|| panic!("{}: unexpected object data", obj.class.name))
}

/// The object's data, if it is a `T`.
pub(crate) unsafe fn try_data<'a, T: 'static>(this: u64) -> Option<&'a T> {
    if this == 0 {
        return None;
    }
    (*(this as *const Unk)).data.downcast_ref::<T>()
}

/// Whether `p` is one of our objects of `class`.
pub(crate) unsafe fn is(p: u64, class: &'static UnkClass) -> bool {
    p != 0 && std::ptr::eq((*(p as *const Unk)).class, class)
}

unsafe extern "win64" fn query_interface(this: u64, iid: *const u8, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let obj = &*(this as *const Unk);
    let g = read_guid(iid);
    if g == IID_IUNKNOWN || obj.class.iids.contains(&g) {
        add_ref(this);
        *out = this;
        S_OK
    } else if let Some(p) = obj.class.extra.and_then(|f| f(this, &g)) {
        *out = p;
        S_OK
    } else {
        crate::com::note_once(format!(
            "{} doesn't implement interface {{{}}} yet",
            obj.class.name,
            crate::com::format_guid(&g)
        ));
        *out = 0;
        E_NOINTERFACE
    }
}

pub(crate) unsafe extern "win64" fn add_ref(this: u64) -> u32 {
    (*(this as *const Unk)).refs.fetch_add(1, Ordering::AcqRel) + 1
}

pub(crate) unsafe extern "win64" fn release(this: u64) -> u32 {
    let obj = this as *mut Unk;
    let n = (*obj).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(obj));
    }
    n
}
