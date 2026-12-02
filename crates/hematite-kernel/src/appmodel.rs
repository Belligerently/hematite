// SPDX-License-Identifier: GPL-3.0-or-later
//! The UWP app model: `CoreApplication`, its view, `CoreWindow` and the
//! `CoreDispatcher`.
//!
//! A UWP title's `main` hands a view source to `CoreApplication::Run`,
//! which drives the view's lifecycle:
//!
//! 1. `IFrameworkViewSource::CreateView`
//! 2. `IFrameworkView::Initialize(CoreApplicationView)`: the title
//!    subscribes to `Activated`, `Suspending`...
//! 3. `SetWindow(CoreWindow)`: the title subscribes to window events and
//!    sets up rendering for the window
//! 4. `Load(entryPoint)`, then the view's `Activated` event fires (the
//!    title calls `CoreWindow::Activate`)
//! 5. `Run()`: the title's own loop, which calls
//!    `CoreDispatcher::ProcessEvents` to receive window events
//! 6. `Uninitialize()`
//!
//! The window is a host window ([`crate::window`]); `ProcessEvents` turns
//! its events into `Closed`, `SizeChanged`, `VisibilityChanged` and
//! `Activated`. Interface layouts come from the Windows metadata (via the
//! `windows` crate's generated bindings).

#![allow(clippy::missing_safety_doc)]

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::com::{self, guid, Class, ClassInfo, Guid, Interface, E_POINTER, HRESULT, S_OK};
use crate::window;

const E_INVALIDARG: HRESULT = 0x8007_0057u32 as i32;

// ------------------------------------------------------------------ interface IDs

const IID_ICOREAPPLICATION: Guid = guid(
    0x0aacf7a4,
    0x5e1d,
    0x49df,
    [0x80, 0x34, 0xfb, 0x6a, 0x68, 0xbc, 0x5e, 0xd1],
);
const IID_ICOREAPPLICATIONEXIT: Guid = guid(
    0xcf86461d,
    0x261e,
    0x4b72,
    [0x9a, 0xcd, 0x44, 0xed, 0x2a, 0xce, 0x6a, 0x29],
);
const IID_ICOREAPPLICATION2: Guid = guid(
    0x998681fb,
    0x1ab6,
    0x4b7f,
    [0xbe, 0x4a, 0x9a, 0x06, 0x45, 0x22, 0x4c, 0x04],
);
const IID_ICOREAPPLICATION3: Guid = guid(
    0xfeec0d39,
    0x598b,
    0x4507,
    [0x8a, 0x67, 0x77, 0x26, 0x32, 0x58, 0x0a, 0x57],
);
const IID_ICOREIMMERSIVEAPPLICATION: Guid = guid(
    0x1ada0e3e,
    0xe4a2,
    0x4123,
    [0xb4, 0x51, 0xdc, 0x96, 0xbf, 0x80, 0x04, 0x19],
);
const IID_ICOREIMMERSIVEAPPLICATION2: Guid = guid(
    0x828e1e36,
    0xe9e3,
    0x4cfc,
    [0x9b, 0x66, 0x48, 0xb7, 0x8e, 0xa9, 0xbb, 0x2c],
);
const IID_ICOREIMMERSIVEAPPLICATION3: Guid = guid(
    0x34a05b2f,
    0xee0d,
    0x41e5,
    [0x83, 0x14, 0xcf, 0x10, 0xc9, 0x1b, 0xf0, 0xaf],
);
const IID_ICOREAPPLICATIONUNHANDLEDERROR: Guid = guid(
    0xf0e24ab0,
    0xdd09,
    0x42e1,
    [0xb0, 0xbc, 0xe0, 0xe1, 0x31, 0xf7, 0x8d, 0x7e],
);
const IID_ICOREAPPLICATIONUSECOUNT: Guid = guid(
    0x518dc408,
    0xc077,
    0x475b,
    [0x80, 0x9e, 0x0b, 0xc0, 0xc5, 0x7e, 0x4b, 0x74],
);
const IID_ICOREAPPLICATIONVIEW: Guid = guid(
    0x638bb2db,
    0x451d,
    0x4661,
    [0xb0, 0x99, 0x41, 0x4f, 0x34, 0xff, 0xb9, 0xf1],
);
const IID_ICOREAPPLICATIONVIEW2: Guid = guid(
    0x68eb7adf,
    0x917f,
    0x48eb,
    [0x9a, 0xeb, 0x7d, 0xe5, 0x3e, 0x08, 0x6a, 0xb1],
);
const IID_ICOREAPPLICATIONVIEW3: Guid = guid(
    0x07ebe1b3,
    0xa4cf,
    0x4550,
    [0xab, 0x70, 0xb0, 0x7e, 0x85, 0x33, 0x0b, 0xc8],
);
const IID_IACTIVATEDEVENTARGS: Guid = guid(
    0xcf651713,
    0xcd08,
    0x4fd8,
    [0xb6, 0x97, 0xa2, 0x81, 0xb6, 0x54, 0x4e, 0x2e],
);
const IID_ILAUNCHACTIVATEDEVENTARGS: Guid = guid(
    0xfbc93e26,
    0xa14a,
    0x4b4f,
    [0x82, 0xb0, 0x33, 0xbe, 0xd9, 0x20, 0xaf, 0x52],
);
const IID_ICOREWINDOW: Guid = guid(
    0x79b9d5f2,
    0x879e,
    0x4b89,
    [0xb7, 0x98, 0x79, 0xe4, 0x75, 0x98, 0x03, 0x0c],
);
const IID_ICOREWINDOW2: Guid = guid(
    0x7c2b1b85,
    0x6917,
    0x4361,
    [0x9c, 0x02, 0x0d, 0x9e, 0x3a, 0x42, 0x0b, 0x95],
);
const IID_ICOREWINDOW3: Guid = guid(
    0x32c20dd8,
    0xfaef,
    0x4375,
    [0xa2, 0xab, 0x32, 0x64, 0x0e, 0x48, 0x15, 0xc7],
);
const IID_ICOREWINDOW4: Guid = guid(
    0x35caf0d0,
    0x47f0,
    0x436c,
    [0xaf, 0x97, 0x0d, 0xd8, 0x8f, 0x6f, 0x5f, 0x02],
);
const IID_ICOREWINDOW5: Guid = guid(
    0x4b4ae1e1,
    0x2e6d,
    0x4eaa,
    [0xbd, 0xa1, 0x1c, 0x5c, 0xc1, 0xbe, 0xe1, 0x41],
);
const IID_ICOREWINDOWSTATIC: Guid = guid(
    0x4d239005,
    0x3c2a,
    0x41b1,
    [0x90, 0x22, 0x53, 0x6b, 0xb9, 0xcf, 0x93, 0xb1],
);
const IID_ICOREDISPATCHER: Guid = guid(
    0x60db2fa8,
    0xb705,
    0x4fde,
    [0xa7, 0xd6, 0xeb, 0xbb, 0x18, 0x91, 0xd3, 0x9e],
);
const IID_IDISPLAYINFORMATIONSTATICS: Guid = guid(
    0xc6a02a6c,
    0xd452,
    0x44dc,
    [0xba, 0x07, 0x96, 0xf3, 0xc6, 0xad, 0xf9, 0xd1],
);
const IID_IDISPLAYINFORMATION: Guid = guid(
    0xbed112ae,
    0xadc3,
    0x4dc9,
    [0xae, 0x65, 0x85, 0x1f, 0x4d, 0x7d, 0x47, 0x99],
);
const IID_IDISPLAYINFORMATION2: Guid = guid(
    0x4dcd0021,
    0xfad1,
    0x4b8e,
    [0x8e, 0xdf, 0x77, 0x58, 0x87, 0xb8, 0xbf, 0x19],
);
const IID_IDISPLAYINFORMATION3: Guid = guid(
    0xdb15011d,
    0x0f09,
    0x4466,
    [0x8f, 0xf3, 0x11, 0xde, 0x9a, 0x3c, 0x92, 0x9a],
);
const IID_IDISPLAYINFORMATION4: Guid = guid(
    0xc972ce2f,
    0x1242,
    0x46be,
    [0xb5, 0x36, 0xe1, 0xaa, 0xfe, 0x9e, 0x7a, 0xcf],
);
const IID_IDISPLAYINFORMATION5: Guid = guid(
    0x3a5442dc,
    0x2cde,
    0x4a8d,
    [0x80, 0xd1, 0x21, 0xdc, 0x5a, 0xdc, 0xc1, 0xaa],
);
const IID_ISYSTEMNAVIGATIONMANAGERSTATICS: Guid = guid(
    0xdc52b5ce,
    0xbee0,
    0x4305,
    [0x8c, 0x54, 0x68, 0x22, 0x8e, 0xd6, 0x83, 0xb5],
);
const IID_ISYSTEMNAVIGATIONMANAGER: Guid = guid(
    0x93023118,
    0xcf50,
    0x42a6,
    [0x97, 0x06, 0x69, 0x10, 0x7f, 0xa1, 0x22, 0xe1],
);
const IID_ISYSTEMNAVIGATIONMANAGER2: Guid = guid(
    0x8c510401,
    0x67be,
    0x49ae,
    [0x95, 0x09, 0x67, 0x1c, 0x1e, 0x54, 0xa3, 0x89],
);
const IID_IPACKAGECATALOGSTATICS: Guid = guid(
    0xa18c9696,
    0xe65b,
    0x4634,
    [0xba, 0x21, 0x5e, 0x63, 0xeb, 0x72, 0x44, 0xa7],
);
const IID_IPACKAGECATALOG: Guid = guid(
    0x230a3751,
    0x9de3,
    0x4445,
    [0xbe, 0x74, 0x91, 0xfb, 0x32, 0x5a, 0xbe, 0xfe],
);
const IID_IPACKAGECATALOG2: Guid = guid(
    0x96a60c36,
    0x8ff7,
    0x4344,
    [0xb6, 0xbf, 0xee, 0x64, 0xc2, 0x20, 0x7e, 0xd2],
);
const IID_IPACKAGECATALOG3: Guid = guid(
    0x96dd5c88,
    0x8837,
    0x43f9,
    [0x90, 0x15, 0x03, 0x34, 0x34, 0xba, 0x14, 0xf3],
);
const IID_IPACKAGECATALOG4: Guid = guid(
    0xc37c399b,
    0x44cc,
    0x4b7b,
    [0x8b, 0xaf, 0x79, 0x6c, 0x04, 0xea, 0xd3, 0xb9],
);
const IID_IHDMIDISPLAYINFORMATIONSTATICS: Guid = guid(
    0x6ce6b260,
    0xf42a,
    0x4a15,
    [0x91, 0x4c, 0x7b, 0x8e, 0x2a, 0x5a, 0x65, 0xdf],
);
const IID_IHDMIDISPLAYINFORMATION: Guid = guid(
    0x130b3c0a,
    0xf565,
    0x476e,
    [0xab, 0xd5, 0xea, 0x05, 0xae, 0xe7, 0x4c, 0x69],
);
const IID_IHDMIDISPLAYMODE: Guid = guid(
    0x0c06d5ad,
    0x1b90,
    0x4f51,
    [0x99, 0x81, 0xef, 0x5a, 0x1c, 0x0d, 0xdf, 0x66],
);
const IID_IHDMIDISPLAYMODE2: Guid = guid(
    0x07cd4e9f,
    0x4b3c,
    0x42b8,
    [0x84, 0xe7, 0x89, 0x53, 0x68, 0x71, 0x8a, 0xf2],
);
const IID_IAPPLICATIONVIEWSTATICS: Guid = guid(
    0x010a6306,
    0xc433,
    0x44e5,
    [0xa9, 0xf2, 0xbd, 0x84, 0xd4, 0x03, 0x0a, 0x95],
);
const IID_IAPPLICATIONVIEWSTATICS2: Guid = guid(
    0xaf338ae5,
    0xcf64,
    0x423c,
    [0x85, 0xe5, 0xf3, 0xe7, 0x24, 0x48, 0xfb, 0x23],
);
const IID_IAPPLICATIONVIEWSTATICS3: Guid = guid(
    0xa28d7594,
    0x8c41,
    0x4e13,
    [0x97, 0x19, 0x51, 0x64, 0x79, 0x6f, 0xe4, 0xc7],
);
const IID_IAPPLICATIONVIEWSTATICS4: Guid = guid(
    0x08fd8d33,
    0x2611,
    0x5336,
    [0xa3, 0x15, 0xd9, 0x8e, 0x63, 0x66, 0xc9, 0xdb],
);
const IID_IAPPLICATIONVIEW: Guid = guid(
    0xd222d519,
    0x4361,
    0x451e,
    [0x96, 0xc4, 0x60, 0xf4, 0xf9, 0x74, 0x2d, 0xb0],
);
const IID_IAPPLICATIONVIEW2: Guid = guid(
    0xe876b196,
    0xa545,
    0x40dc,
    [0xb5, 0x94, 0x45, 0x0c, 0xba, 0x68, 0xcc, 0x00],
);
const IID_IAPPLICATIONVIEW3: Guid = guid(
    0x903c9ce5,
    0x793a,
    0x4fdf,
    [0xa2, 0xb2, 0xaf, 0x1a, 0xc2, 0x1e, 0x31, 0x08],
);
const IID_IAPPLICATIONVIEW4: Guid = guid(
    0x15e5cbec,
    0x9e0f,
    0x46b5,
    [0xbc, 0x3f, 0x9b, 0xf6, 0x53, 0xe7, 0x4b, 0x5e],
);
const IID_IKEYEVENTARGS: Guid = guid(
    0x5ff5e930,
    0x2544,
    0x4a17,
    [0xbd, 0x78, 0x1f, 0x2f, 0xde, 0xbb, 0x10, 0x6b],
);
const IID_IKEYEVENTARGS2: Guid = guid(
    0x583add98,
    0x0790,
    0x4571,
    [0x9b, 0x12, 0x64, 0x5e, 0xf9, 0xd7, 0x9e, 0x42],
);
const IID_IACCELERATORKEYEVENTARGS: Guid = guid(
    0xff1c4c4a,
    0x9287,
    0x470b,
    [0x83, 0x6e, 0x90, 0x86, 0xe3, 0x12, 0x6a, 0xde],
);
const IID_IACCELERATORKEYEVENTARGS2: Guid = guid(
    0xd300a9f6,
    0x2f7e,
    0x4873,
    [0xa5, 0x55, 0x16, 0x6e, 0x59, 0x6e, 0xe1, 0xc5],
);
const IID_ICHARACTERRECEIVEDEVENTARGS: Guid = guid(
    0xc584659f,
    0x99b2,
    0x4bcc,
    [0xbd, 0x33, 0x04, 0xe6, 0x3f, 0x42, 0x90, 0x2e],
);
const IID_IPOINTEREVENTARGS: Guid = guid(
    0x920d9cb1,
    0xa5fc,
    0x4a21,
    [0x8c, 0x09, 0x49, 0xdf, 0xe6, 0xff, 0xe2, 0x5f],
);
const IID_IPOINTERPOINT: Guid = guid(
    0xe995317d,
    0x7296,
    0x42d9,
    [0x82, 0x33, 0xc5, 0xbe, 0x73, 0xb7, 0x4a, 0x4a],
);
const IID_IPOINTERPOINTPROPERTIES: Guid = guid(
    0xc79d8a4b,
    0xc163,
    0x4ee7,
    [0x80, 0x3f, 0x67, 0xce, 0x79, 0xf9, 0x97, 0x2d],
);
const IID_IPOINTERPOINTPROPERTIES2: Guid = guid(
    0x22c3433a,
    0xc83b,
    0x41c0,
    [0xa2, 0x96, 0x5e, 0x23, 0x2d, 0x64, 0xd6, 0xaf],
);
const IID_IPOINTERDEVICE: Guid = guid(
    0x93c9bafc,
    0xebcb,
    0x467e,
    [0x82, 0xc6, 0x27, 0x6f, 0xea, 0xe3, 0x6b, 0x5a],
);
const IID_IPOINTERDEVICE2: Guid = guid(
    0xf8a6d2a0,
    0xc484,
    0x489f,
    [0xae, 0x3e, 0x30, 0xd2, 0xee, 0x1f, 0xfd, 0x3e],
);
const IID_ICORECURSOR: Guid = guid(
    0x96893acf,
    0x111d,
    0x442c,
    [0x8a, 0x77, 0xb8, 0x79, 0x92, 0xf8, 0xe2, 0xd6],
);
const IID_ICORECURSORFACTORY: Guid = guid(
    0xf6359621,
    0xa79d,
    0x4ed3,
    [0x8c, 0x32, 0xa9, 0xef, 0x9d, 0x6b, 0x76, 0xa4],
);
const IID_ICOREACCELERATORKEYS: Guid = guid(
    0x9ffdf7f5,
    0xb8c9,
    0x4ef0,
    [0xb7, 0xd2, 0x1d, 0xe6, 0x26, 0x56, 0x1f, 0xc8],
);
const IID_ICOREDISPATCHER2: Guid = guid(
    0x6f5e63c7,
    0xe3aa,
    0x4eae,
    [0xb0, 0xe0, 0xdc, 0xf3, 0x21, 0xca, 0x4b, 0x2f],
);
const IID_ICOREDISPATCHERWITHTASKPRIORITY: Guid = guid(
    0xbafaecad,
    0x484d,
    0x41be,
    [0xba, 0x80, 0x1d, 0x58, 0xc6, 0x52, 0x63, 0xea],
);
const IID_ICOREWINDOWEVENTARGS: Guid = guid(
    0x272b1ef3,
    0xc633,
    0x4da5,
    [0xa2, 0x6c, 0xc6, 0xd0, 0xf5, 0x6b, 0x29, 0xda],
);
const IID_IWINDOWSIZECHANGEDEVENTARGS: Guid = guid(
    0x5a200ec7,
    0x0426,
    0x47dc,
    [0xb8, 0x6c, 0x6f, 0x47, 0x59, 0x15, 0xe4, 0x51],
);
const IID_IVISIBILITYCHANGEDEVENTARGS: Guid = guid(
    0xbf9918ea,
    0xd801,
    0x4564,
    [0xa4, 0x95, 0xb1, 0xe8, 0x4f, 0x8a, 0xd0, 0x85],
);
const IID_IWINDOWACTIVATEDEVENTARGS: Guid = guid(
    0x179d65e7,
    0x4658,
    0x4cb6,
    [0xaa, 0x13, 0x41, 0xd0, 0x94, 0xea, 0x25, 0x5e],
);

// ------------------------------------------------------------------ method tables

/// Builds an interface's method list in vtable order.
struct Methods(Vec<(&'static str, Option<usize>)>);

impl Methods {
    fn new() -> Methods {
        Methods(Vec::new())
    }
    fn f(mut self, name: &'static str, f: usize) -> Methods {
        self.0.push((name, Some(f)));
        self
    }
    fn trap(mut self, name: &'static str) -> Methods {
        self.0.push((name, None));
        self
    }
    /// An event's add/remove pair.
    fn event<const E: usize>(self, add: &'static str, remove: &'static str) -> Methods {
        self.f(add, add_handler::<E> as *const () as usize)
            .f(remove, remove_handler::<E> as *const () as usize)
    }
}

macro_rules! p {
    ($f:expr) => {
        $f as *const () as usize
    };
}

fn iface(name: &'static str, iid: Guid, methods: Methods) -> Interface {
    Interface {
        name,
        iid,
        methods: methods.0,
    }
}

// ------------------------------------------------------------------ events

/// Event sources (an index into [`HANDLERS`]).
mod ev {
    pub const SUSPENDING: usize = 0;
    pub const RESUMING: usize = 1;
    pub const EXITING: usize = 2;
    pub const BACKGROUND_ACTIVATED: usize = 3;
    pub const LEAVING_BACKGROUND: usize = 4;
    pub const ENTERED_BACKGROUND: usize = 5;
    pub const VIEW_ACTIVATED: usize = 6;
    pub const HOSTED_VIEW_CLOSING: usize = 7;
    pub const WINDOW_ACTIVATED: usize = 8;
    pub const AUTOMATION_PROVIDER_REQUESTED: usize = 9;
    pub const CHARACTER_RECEIVED: usize = 10;
    pub const CLOSED: usize = 11;
    pub const INPUT_ENABLED: usize = 12;
    pub const KEY_DOWN: usize = 13;
    pub const KEY_UP: usize = 14;
    pub const POINTER_CAPTURE_LOST: usize = 15;
    pub const POINTER_ENTERED: usize = 16;
    pub const POINTER_EXITED: usize = 17;
    pub const POINTER_MOVED: usize = 18;
    pub const POINTER_PRESSED: usize = 19;
    pub const POINTER_RELEASED: usize = 20;
    pub const TOUCH_HIT_TESTING: usize = 21;
    pub const POINTER_WHEEL_CHANGED: usize = 22;
    pub const SIZE_CHANGED: usize = 23;
    pub const VISIBILITY_CHANGED: usize = 24;
    pub const CLOSEST_INTERACTIVE_BOUNDS: usize = 25;
    pub const RESIZE_STARTED: usize = 26;
    pub const RESIZE_COMPLETED: usize = 27;
    pub const ACCELERATOR_KEY_ACTIVATED: usize = 28;
    pub const DISPLAY_CONTENTS_INVALIDATED: usize = 29;
    pub const ORIENTATION_CHANGED: usize = 30;
    pub const DPI_CHANGED: usize = 31;
    pub const STEREO_ENABLED_CHANGED: usize = 32;
    pub const COLOR_PROFILE_CHANGED: usize = 33;
    pub const ADVANCED_COLOR_INFO_CHANGED: usize = 34;
    pub const BACK_REQUESTED: usize = 35;
    pub const PACKAGE_STAGING: usize = 36;
    pub const PACKAGE_INSTALLING: usize = 37;
    pub const PACKAGE_UPDATING: usize = 38;
    pub const PACKAGE_UNINSTALLING: usize = 39;
    pub const PACKAGE_STATUS_CHANGED: usize = 40;
    pub const PACKAGE_CONTENT_GROUP_STAGING: usize = 41;
    pub const UNHANDLED_ERROR_DETECTED: usize = 42;
    pub const DISPLAY_MODES_CHANGED: usize = 43;
    pub const VIEW_CONSOLIDATED: usize = 44;
    pub const VISIBLE_BOUNDS_CHANGED: usize = 45;
    pub const COUNT: usize = 46;
}

/// Registered delegates per event: (token, delegate).
static HANDLERS: [Mutex<Vec<(i64, u64)>>; ev::COUNT] = [const { Mutex::new(Vec::new()) }; ev::COUNT];
static NEXT_TOKEN: AtomicI64 = AtomicI64::new(1);

unsafe fn method(p: u64, i: usize) -> usize {
    *(*(p as *const *const usize)).add(i)
}

unsafe fn guest_add_ref(p: u64) {
    let f: unsafe extern "win64" fn(u64) -> u32 = std::mem::transmute(method(p, 1));
    f(p);
}

unsafe fn guest_release(p: u64) {
    let f: unsafe extern "win64" fn(u64) -> u32 = std::mem::transmute(method(p, 2));
    f(p);
}

/// `add_X(handler, &token)`.
unsafe extern "win64" fn add_handler<const E: usize>(_this: u64, handler: u64, token: *mut i64) -> HRESULT {
    if handler == 0 || token.is_null() {
        return E_INVALIDARG;
    }
    guest_add_ref(handler);
    let t = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    HANDLERS[E].lock().unwrap_or_else(|e| e.into_inner()).push((t, handler));
    *token = t;
    S_OK
}

/// `remove_X(token)`.
unsafe extern "win64" fn remove_handler<const E: usize>(_this: u64, token: i64) -> HRESULT {
    let removed = {
        let mut h = HANDLERS[E].lock().unwrap_or_else(|e| e.into_inner());
        h.iter().position(|(t, _)| *t == token).map(|i| h.remove(i).1)
    };
    if let Some(d) = removed {
        guest_release(d);
    }
    S_OK
}

/// Call every delegate registered for `event` with `(sender, args)`.
unsafe fn fire(event: usize, sender: u64, args: u64) {
    let handlers: Vec<u64> = HANDLERS[event]
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(_, d)| *d)
        .collect();
    for d in handlers {
        guest_add_ref(d);
        let invoke: unsafe extern "win64" fn(u64, u64, u64) -> HRESULT = std::mem::transmute(method(d, 3));
        let hr = invoke(d, sender, args);
        if hr < 0 {
            com::note_once(format!("an event handler returned HRESULT {:#010x}", hr as u32));
        }
        guest_release(d);
    }
}

// ------------------------------------------------------------------ shared state

struct WindowState {
    visible: bool,
    input_enabled: bool,
    closed: bool,
    /// `Activate` was called; the next `ProcessEvents` reports activation.
    activation_pending: bool,
    flow_direction: u32,
    size: (f32, f32),
}

static STATE: Mutex<WindowState> = Mutex::new(WindowState {
    visible: false,
    input_enabled: true,
    closed: false,
    activation_pending: false,
    flow_direction: 0,
    size: window::DEFAULT_SIZE,
});

fn state() -> std::sync::MutexGuard<'static, WindowState> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The thread that called `CoreApplication::Run` (the UI thread).
static UI_THREAD: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);

fn on_ui_thread() -> bool {
    *UI_THREAD.lock().unwrap_or_else(|e| e.into_inner()) == Some(std::thread::current().id())
}

unsafe fn bool_out(out: *mut u8, v: bool) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = u8::from(v);
    S_OK
}

unsafe fn u32_out(out: *mut u32, v: u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = v;
    S_OK
}

/// Hand out a new reference to a singleton.
unsafe fn ref_out(out: *mut u64, p: u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    com::add_ref(p);
    *out = p;
    S_OK
}

unsafe extern "win64" fn ok_noop(_this: u64) -> HRESULT {
    S_OK
}

unsafe extern "win64" fn ok_noop1(_this: u64, _a: u64) -> HRESULT {
    S_OK
}

// ------------------------------------------------------------------ CoreApplication

pub(crate) fn core_application_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.ApplicationModel.Core.CoreApplication",
        interfaces: vec![
            iface(
                "IActivationFactory",
                com::IID_IACTIVATIONFACTORY,
                Methods::new().f("ActivateInstance", p!(com::not_activatable)),
            ),
            iface(
                "ICoreApplication",
                IID_ICOREAPPLICATION,
                Methods::new()
                    .f("get_Id", p!(app_id))
                    .event::<{ ev::SUSPENDING }>("add_Suspending", "remove_Suspending")
                    .event::<{ ev::RESUMING }>("add_Resuming", "remove_Resuming")
                    .trap("get_Properties")
                    .f("GetCurrentView", p!(get_current_view))
                    .f("Run", p!(run))
                    .trap("RunWithActivationFactories"),
            ),
            iface(
                "ICoreApplicationExit",
                IID_ICOREAPPLICATIONEXIT,
                Methods::new()
                    .f("Exit", p!(exit))
                    .event::<{ ev::EXITING }>("add_Exiting", "remove_Exiting"),
            ),
            iface(
                "ICoreApplication2",
                IID_ICOREAPPLICATION2,
                Methods::new()
                    .event::<{ ev::BACKGROUND_ACTIVATED }>("add_BackgroundActivated", "remove_BackgroundActivated")
                    .event::<{ ev::LEAVING_BACKGROUND }>("add_LeavingBackground", "remove_LeavingBackground")
                    .event::<{ ev::ENTERED_BACKGROUND }>("add_EnteredBackground", "remove_EnteredBackground")
                    .f("EnablePrelaunch", p!(ok_noop1)),
            ),
            iface(
                "ICoreApplication3",
                IID_ICOREAPPLICATION3,
                Methods::new()
                    .trap("RequestRestartAsync")
                    .trap("RequestRestartForUserAsync"),
            ),
            iface(
                "ICoreImmersiveApplication",
                IID_ICOREIMMERSIVEAPPLICATION,
                Methods::new()
                    .trap("get_Views")
                    .trap("CreateNewView")
                    .f("get_MainView", p!(get_current_view)),
            ),
            iface(
                "ICoreImmersiveApplication2",
                IID_ICOREIMMERSIVEAPPLICATION2,
                Methods::new().trap("CreateNewViewFromMainView"),
            ),
            iface(
                "ICoreImmersiveApplication3",
                IID_ICOREIMMERSIVEAPPLICATION3,
                Methods::new().trap("CreateNewViewWithViewSource"),
            ),
            iface(
                "ICoreApplicationUnhandledError",
                IID_ICOREAPPLICATIONUNHANDLEDERROR,
                Methods::new().event::<{ ev::UNHANDLED_ERROR_DETECTED }>(
                    "add_UnhandledErrorDetected",
                    "remove_UnhandledErrorDetected",
                ),
            ),
            iface(
                "ICoreApplicationUseCount",
                IID_ICOREAPPLICATIONUSECOUNT,
                Methods::new()
                    .f("IncrementApplicationUseCount", p!(ok_noop))
                    .f("DecrementApplicationUseCount", p!(ok_noop)),
            ),
        ],
    });
    com::create(class, ())
}

unsafe extern "win64" fn app_id(_this: u64, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = crate::winrt::new_hstring("App");
    S_OK
}

unsafe extern "win64" fn get_current_view(_this: u64, out: *mut u64) -> HRESULT {
    ref_out(out, application_view())
}

/// `CoreApplication::Exit`: the title asked to quit.
unsafe extern "win64" fn exit(_this: u64) -> HRESULT {
    fire(ev::EXITING, 0, 0);
    crate::crt::stdio::flush_all();
    std::process::exit(0)
}

unsafe fn call0(p: u64, slot: usize, what: &str) -> HRESULT {
    let f: unsafe extern "win64" fn(u64) -> HRESULT = std::mem::transmute(method(p, slot));
    check(f(p), what)
}

unsafe fn call1(p: u64, slot: usize, a: u64, what: &str) -> HRESULT {
    let f: unsafe extern "win64" fn(u64, u64) -> HRESULT = std::mem::transmute(method(p, slot));
    check(f(p, a), what)
}

fn check(hr: HRESULT, what: &str) -> HRESULT {
    if hr < 0 {
        eprintln!("hematite: {what} failed with HRESULT {:#010x}", hr as u32);
    }
    hr
}

/// `CoreApplication::Run(IFrameworkViewSource)`: the whole view lifecycle.
unsafe extern "win64" fn run(_this: u64, source: u64) -> HRESULT {
    if source == 0 {
        return E_INVALIDARG;
    }
    *UI_THREAD.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::thread::current().id());

    let mut view = 0u64;
    let create: unsafe extern "win64" fn(u64, *mut u64) -> HRESULT = std::mem::transmute(method(source, 6));
    let hr = check(create(source, &mut view), "IFrameworkViewSource::CreateView");
    if hr < 0 || view == 0 {
        return hr;
    }

    window::open(&crate::storage::display_name());
    state().size = window::size();
    let app_view = application_view();
    let core_window = core_window();

    // A failing step ends Run with its HRESULT (the view isn't uninitialized),
    // which the title's C++/CX wrapper turns into an exception.
    let mut hr = call1(view, 6, app_view, "IFrameworkView::Initialize");
    if hr >= 0 {
        hr = call1(view, 7, core_window, "IFrameworkView::SetWindow");
    }
    if hr >= 0 {
        hr = call1(view, 8, 0, "IFrameworkView::Load");
    }
    if hr >= 0 {
        let args = launch_args();
        fire(ev::VIEW_ACTIVATED, app_view, args);
        com::release(args);
        hr = call0(view, 9, "IFrameworkView::Run");
        if hr >= 0 {
            hr = call0(view, 10, "IFrameworkView::Uninitialize");
        }
    }
    guest_release(view);
    window::close();
    hr
}

// ------------------------------------------------------------------ CoreApplicationView

fn application_view() -> u64 {
    static VIEW: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    *VIEW.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.ApplicationModel.Core.CoreApplicationView",
            interfaces: vec![
                iface(
                    "ICoreApplicationView",
                    IID_ICOREAPPLICATIONVIEW,
                    Methods::new()
                        .f("get_CoreWindow", p!(view_core_window))
                        .event::<{ ev::VIEW_ACTIVATED }>("add_Activated", "remove_Activated")
                        .f("get_IsMain", p!(view_is_main))
                        .f("get_IsHosted", p!(false_out)),
                ),
                iface(
                    "ICoreApplicationView2",
                    IID_ICOREAPPLICATIONVIEW2,
                    Methods::new().f("get_Dispatcher", p!(get_dispatcher)),
                ),
                iface(
                    "ICoreApplicationView3",
                    IID_ICOREAPPLICATIONVIEW3,
                    Methods::new()
                        .f("get_IsComponent", p!(false_out))
                        .trap("get_TitleBar")
                        .event::<{ ev::HOSTED_VIEW_CLOSING }>("add_HostedViewClosing", "remove_HostedViewClosing"),
                ),
            ],
        });
        com::create(class, ())
    })
}

unsafe extern "win64" fn view_core_window(_this: u64, out: *mut u64) -> HRESULT {
    ref_out(out, core_window())
}

unsafe extern "win64" fn view_is_main(_this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, true)
}

unsafe extern "win64" fn false_out(_this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, false)
}

unsafe extern "win64" fn false_out_with_arg(_this: u64, _arg: u32, out: *mut u8) -> HRESULT {
    bool_out(out, false)
}

unsafe extern "win64" fn get_dispatcher(_this: u64, out: *mut u64) -> HRESULT {
    ref_out(out, dispatcher())
}

// ------------------------------------------------------------------ activation arguments

/// `LaunchActivatedEventArgs` for a normal launch from the tile.
fn launch_args() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.ApplicationModel.Activation.LaunchActivatedEventArgs",
        interfaces: vec![
            iface(
                "IActivatedEventArgs",
                IID_IACTIVATEDEVENTARGS,
                Methods::new()
                    .f("get_Kind", p!(zero_u32)) // ActivationKind.Launch
                    .f("get_PreviousExecutionState", p!(zero_u32)) // NotRunning
                    .trap("get_SplashScreen"),
            ),
            iface(
                "ILaunchActivatedEventArgs",
                IID_ILAUNCHACTIVATEDEVENTARGS,
                Methods::new()
                    .f("get_Arguments", p!(empty_string))
                    .f("get_TileId", p!(app_id)),
            ),
        ],
    });
    com::create(class, ())
}

unsafe extern "win64" fn zero_u32(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, 0)
}

unsafe extern "win64" fn empty_string(_this: u64, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0; // the empty HSTRING
    S_OK
}

// ------------------------------------------------------------------ CoreWindow

pub(crate) fn core_window_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.UI.Core.CoreWindow",
        interfaces: vec![
            iface(
                "IActivationFactory",
                com::IID_IACTIVATIONFACTORY,
                Methods::new().f("ActivateInstance", p!(com::not_activatable)),
            ),
            iface(
                "ICoreWindowStatic",
                IID_ICOREWINDOWSTATIC,
                Methods::new().f("GetForCurrentThread", p!(get_for_current_thread)),
            ),
        ],
    });
    com::create(class, ())
}

/// The window of the calling thread: ours on the UI thread, none elsewhere.
unsafe extern "win64" fn get_for_current_thread(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    if on_ui_thread() {
        ref_out(out, core_window())
    } else {
        *out = 0;
        S_OK
    }
}

fn core_window() -> u64 {
    static WINDOW: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    *WINDOW.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.UI.Core.CoreWindow",
            interfaces: vec![
                iface(
                    "ICoreWindow",
                    IID_ICOREWINDOW,
                    Methods::new()
                        .trap("get_AutomationHostProvider")
                        .f("get_Bounds", p!(window_bounds))
                        .trap("get_CustomProperties")
                        .f("get_Dispatcher", p!(get_dispatcher))
                        .f("get_FlowDirection", p!(get_flow_direction))
                        .f("put_FlowDirection", p!(put_flow_direction))
                        .f("get_IsInputEnabled", p!(get_input_enabled))
                        .f("put_IsInputEnabled", p!(put_input_enabled))
                        .f("get_PointerCursor", p!(get_pointer_cursor))
                        .f("put_PointerCursor", p!(put_pointer_cursor))
                        .f("get_PointerPosition", p!(pointer_position))
                        .f("get_Visible", p!(window_visible))
                        .f("Activate", p!(window_activate))
                        .f("Close", p!(window_close))
                        .f("GetAsyncKeyState", p!(key_state))
                        .f("GetKeyState", p!(key_state))
                        .f("ReleasePointerCapture", p!(ok_noop))
                        .f("SetPointerCapture", p!(ok_noop))
                        .event::<{ ev::WINDOW_ACTIVATED }>("add_Activated", "remove_Activated")
                        .event::<{ ev::AUTOMATION_PROVIDER_REQUESTED }>(
                            "add_AutomationProviderRequested",
                            "remove_AutomationProviderRequested",
                        )
                        .event::<{ ev::CHARACTER_RECEIVED }>("add_CharacterReceived", "remove_CharacterReceived")
                        .event::<{ ev::CLOSED }>("add_Closed", "remove_Closed")
                        .event::<{ ev::INPUT_ENABLED }>("add_InputEnabled", "remove_InputEnabled")
                        .event::<{ ev::KEY_DOWN }>("add_KeyDown", "remove_KeyDown")
                        .event::<{ ev::KEY_UP }>("add_KeyUp", "remove_KeyUp")
                        .event::<{ ev::POINTER_CAPTURE_LOST }>("add_PointerCaptureLost", "remove_PointerCaptureLost")
                        .event::<{ ev::POINTER_ENTERED }>("add_PointerEntered", "remove_PointerEntered")
                        .event::<{ ev::POINTER_EXITED }>("add_PointerExited", "remove_PointerExited")
                        .event::<{ ev::POINTER_MOVED }>("add_PointerMoved", "remove_PointerMoved")
                        .event::<{ ev::POINTER_PRESSED }>("add_PointerPressed", "remove_PointerPressed")
                        .event::<{ ev::POINTER_RELEASED }>("add_PointerReleased", "remove_PointerReleased")
                        .event::<{ ev::TOUCH_HIT_TESTING }>("add_TouchHitTesting", "remove_TouchHitTesting")
                        .event::<{ ev::POINTER_WHEEL_CHANGED }>("add_PointerWheelChanged", "remove_PointerWheelChanged")
                        .event::<{ ev::SIZE_CHANGED }>("add_SizeChanged", "remove_SizeChanged")
                        .event::<{ ev::VISIBILITY_CHANGED }>("add_VisibilityChanged", "remove_VisibilityChanged"),
                ),
                iface(
                    "ICoreWindow2",
                    IID_ICOREWINDOW2,
                    Methods::new().f("put_PointerPosition", p!(ok_noop1)),
                ),
                iface(
                    "ICoreWindow3",
                    IID_ICOREWINDOW3,
                    Methods::new()
                        .event::<{ ev::CLOSEST_INTERACTIVE_BOUNDS }>(
                            "add_ClosestInteractiveBoundsRequested",
                            "remove_ClosestInteractiveBoundsRequested",
                        )
                        .trap("GetCurrentKeyEventDeviceId"),
                ),
                iface(
                    "ICoreWindow4",
                    IID_ICOREWINDOW4,
                    Methods::new()
                        .event::<{ ev::RESIZE_STARTED }>("add_ResizeStarted", "remove_ResizeStarted")
                        .event::<{ ev::RESIZE_COMPLETED }>("add_ResizeCompleted", "remove_ResizeCompleted"),
                ),
                iface(
                    "ICoreWindow5",
                    IID_ICOREWINDOW5,
                    Methods::new()
                        .trap("get_DispatcherQueue")
                        .f("get_ActivationMode", p!(activation_mode)),
                ),
            ],
        });
        com::create(class, ())
    })
}

/// `Rect { X, Y, Width, Height }` in DIPs.
unsafe extern "win64" fn window_bounds(_this: u64, out: *mut [f32; 4]) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let (w, h) = state().size;
    *out = [0.0, 0.0, w, h];
    S_OK
}

unsafe extern "win64" fn get_flow_direction(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, state().flow_direction)
}

unsafe extern "win64" fn put_flow_direction(_this: u64, v: u32) -> HRESULT {
    state().flow_direction = v;
    S_OK
}

unsafe extern "win64" fn get_input_enabled(_this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, state().input_enabled)
}

unsafe extern "win64" fn put_input_enabled(_this: u64, v: u8) -> HRESULT {
    state().input_enabled = v != 0;
    S_OK
}

/// The last pointer position (DIPs; the client area is at the origin).
unsafe extern "win64" fn pointer_position(_this: u64, out: *mut [f32; 2]) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let (x, y) = *POINTER_POS.lock().unwrap_or_else(|e| e.into_inner());
    *out = [x, y];
    S_OK
}

unsafe extern "win64" fn window_visible(_this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, state().visible)
}

unsafe extern "win64" fn window_activate(_this: u64) -> HRESULT {
    let mut s = state();
    if !s.visible {
        s.activation_pending = true;
    }
    S_OK
}

unsafe extern "win64" fn window_close(_this: u64) -> HRESULT {
    state().closed = true;
    window::close();
    S_OK
}

/// Which virtual keys are down (from the window's key events).
static KEYS: [std::sync::atomic::AtomicBool; 256] = [const { std::sync::atomic::AtomicBool::new(false) }; 256];

fn key_down(vk: u8) -> bool {
    KEYS[vk as usize].load(Ordering::Relaxed)
}

/// `GetKeyState`/`GetAsyncKeyState(VirtualKey)`: `CoreVirtualKeyStates.Down`
/// (1) or `None` (0).
unsafe extern "win64" fn key_state(_this: u64, key: u32, out: *mut u32) -> HRESULT {
    let down = key < 256 && key_down(key as u8);
    if down {
        com::trace!("GetKeyState({key:#x}) = down");
    }
    u32_out(out, u32::from(down))
}

// ------------------------------------------------------------------ key events

/// `CorePhysicalKeyStatus`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KeyStatus {
    repeat_count: u32,
    scan_code: u32,
    is_extended_key: u8,
    is_menu_key_down: u8,
    was_key_down: u8,
    is_key_released: u8,
}

const _: () = assert!(std::mem::size_of::<KeyStatus>() == 12);

/// Data of the key event-args objects.
struct KeyArgs {
    handled: AtomicBool,
    vk: u32,
    /// `CoreAcceleratorKeyEventType` (0 = KeyDown, 1 = KeyUp).
    event_type: u32,
    char_code: u32,
    status: KeyStatus,
}

unsafe extern "win64" fn key_get_handled(this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, com::data::<KeyArgs>(this).handled.load(Ordering::Relaxed))
}

unsafe extern "win64" fn key_put_handled(this: u64, v: u8) -> HRESULT {
    com::data::<KeyArgs>(this).handled.store(v != 0, Ordering::Relaxed);
    S_OK
}

unsafe extern "win64" fn key_virtual_key(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, com::data::<KeyArgs>(this).vk)
}

unsafe extern "win64" fn key_status(this: u64, out: *mut KeyStatus) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = com::data::<KeyArgs>(this).status;
    S_OK
}

unsafe extern "win64" fn key_event_type(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, com::data::<KeyArgs>(this).event_type)
}

unsafe extern "win64" fn key_char_code(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, com::data::<KeyArgs>(this).char_code)
}

fn key_handled_iface() -> Interface {
    iface(
        "ICoreWindowEventArgs",
        IID_ICOREWINDOWEVENTARGS,
        Methods::new()
            .f("get_Handled", p!(key_get_handled))
            .f("put_Handled", p!(key_put_handled)),
    )
}

fn key_args_class() -> &'static ClassInfo {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    com::class_info(&CLASS, || Class {
        name: "Windows.UI.Core.KeyEventArgs",
        interfaces: vec![
            iface(
                "IKeyEventArgs",
                IID_IKEYEVENTARGS,
                Methods::new()
                    .f("get_VirtualKey", p!(key_virtual_key))
                    .f("get_KeyStatus", p!(key_status)),
            ),
            iface(
                "IKeyEventArgs2",
                IID_IKEYEVENTARGS2,
                Methods::new().f("get_DeviceId", p!(empty_string)),
            ),
            key_handled_iface(),
        ],
    })
}

fn accelerator_args_class() -> &'static ClassInfo {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    com::class_info(&CLASS, || Class {
        name: "Windows.UI.Core.AcceleratorKeyEventArgs",
        interfaces: vec![
            iface(
                "IAcceleratorKeyEventArgs",
                IID_IACCELERATORKEYEVENTARGS,
                Methods::new()
                    .f("get_EventType", p!(key_event_type))
                    .f("get_VirtualKey", p!(key_virtual_key))
                    .f("get_KeyStatus", p!(key_status)),
            ),
            iface(
                "IAcceleratorKeyEventArgs2",
                IID_IACCELERATORKEYEVENTARGS2,
                Methods::new().f("get_DeviceId", p!(empty_string)),
            ),
            key_handled_iface(),
        ],
    })
}

fn character_args_class() -> &'static ClassInfo {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    com::class_info(&CLASS, || Class {
        name: "Windows.UI.Core.CharacterReceivedEventArgs",
        interfaces: vec![
            iface(
                "ICharacterReceivedEventArgs",
                IID_ICHARACTERRECEIVEDEVENTARGS,
                Methods::new()
                    .f("get_KeyCode", p!(key_char_code))
                    .f("get_KeyStatus", p!(key_status)),
            ),
            key_handled_iface(),
        ],
    })
}

fn new_key_args(class: &'static ClassInfo, vk: u32, event_type: u32, char_code: u32, status: KeyStatus) -> u64 {
    com::create(
        class,
        KeyArgs {
            handled: AtomicBool::new(false),
            vk,
            event_type,
            char_code,
            status,
        },
    )
}

/// A key went down or up: `AcceleratorKeyActivated` on the dispatcher
/// first, then `KeyDown`/`KeyUp` on the window unless it was handled.
unsafe fn deliver_key(key: crate::keys::WinKey, down: bool, repeat: bool) {
    com::trace!("key {:#x} {}", key.vk, if down { "down" } else { "up" });
    let was_down = key_down(key.vk);
    KEYS[key.vk as usize].store(down, Ordering::Relaxed);
    let status = KeyStatus {
        repeat_count: 1,
        scan_code: key.scan as u32,
        is_extended_key: u8::from(key.extended),
        is_menu_key_down: u8::from(key_down(0x12)),
        was_key_down: u8::from(was_down || repeat),
        is_key_released: u8::from(!down),
    };
    let event_type = if down { 0 } else { 1 };
    let accel = new_key_args(accelerator_args_class(), key.vk as u32, event_type, 0, status);
    fire(ev::ACCELERATOR_KEY_ACTIVATED, dispatcher(), accel);
    let handled = com::data::<KeyArgs>(accel).handled.load(Ordering::Relaxed);
    com::release(accel);
    if !handled {
        let args = new_key_args(key_args_class(), key.vk as u32, event_type, 0, status);
        fire(if down { ev::KEY_DOWN } else { ev::KEY_UP }, core_window(), args);
        com::release(args);
    }
}

unsafe fn deliver_char(unit: u32) {
    let status = KeyStatus {
        repeat_count: 1,
        ..KeyStatus::default()
    };
    let args = new_key_args(character_args_class(), 0, 2, unit, status);
    fire(ev::CHARACTER_RECEIVED, core_window(), args);
    com::release(args);
}

/// `CoreWindowActivationMode.ActivatedInForeground`.
unsafe extern "win64" fn activation_mode(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, 3)
}

// ------------------------------------------------------------------ window event arguments

/// Data of every window event-args object.
struct Args {
    handled: AtomicBool,
    size: (f32, f32),
    visible: bool,
    activation: u32,
}

fn args_class(
    cell: &'static OnceLock<ClassInfo>,
    name: &'static str,
    specific: Option<(&'static str, Guid, Methods)>,
) -> &'static ClassInfo {
    com::class_info(cell, || {
        let mut interfaces = Vec::new();
        if let Some((n, iid, m)) = specific {
            interfaces.push(iface(n, iid, m));
        }
        interfaces.push(iface(
            "ICoreWindowEventArgs",
            IID_ICOREWINDOWEVENTARGS,
            Methods::new()
                .f("get_Handled", p!(get_handled))
                .f("put_Handled", p!(put_handled)),
        ));
        Class { name, interfaces }
    })
}

fn new_args(class: &'static ClassInfo, size: (f32, f32), visible: bool, activation: u32) -> u64 {
    com::create(
        class,
        Args {
            handled: AtomicBool::new(false),
            size,
            visible,
            activation,
        },
    )
}

unsafe extern "win64" fn get_handled(this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, com::data::<Args>(this).handled.load(Ordering::Relaxed))
}

unsafe extern "win64" fn put_handled(this: u64, v: u8) -> HRESULT {
    com::data::<Args>(this).handled.store(v != 0, Ordering::Relaxed);
    S_OK
}

unsafe extern "win64" fn args_size(this: u64, out: *mut [f32; 2]) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let (w, h) = com::data::<Args>(this).size;
    *out = [w, h];
    S_OK
}

unsafe extern "win64" fn args_visible(this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, com::data::<Args>(this).visible)
}

unsafe extern "win64" fn args_activation(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, com::data::<Args>(this).activation)
}

unsafe fn fire_window_event(event: usize, args: u64) {
    fire(event, core_window(), args);
    com::release(args);
}

unsafe fn fire_closed() {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = args_class(&CLASS, "Windows.UI.Core.CoreWindowEventArgs", None);
    fire_window_event(ev::CLOSED, new_args(class, (0.0, 0.0), false, 0));
}

unsafe fn fire_size_changed(size: (f32, f32)) {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = args_class(
        &CLASS,
        "Windows.UI.Core.WindowSizeChangedEventArgs",
        Some((
            "IWindowSizeChangedEventArgs",
            IID_IWINDOWSIZECHANGEDEVENTARGS,
            Methods::new().f("get_Size", p!(args_size)),
        )),
    );
    fire_window_event(ev::SIZE_CHANGED, new_args(class, size, false, 0));
}

unsafe fn fire_visibility_changed(visible: bool) {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = args_class(
        &CLASS,
        "Windows.UI.Core.VisibilityChangedEventArgs",
        Some((
            "IVisibilityChangedEventArgs",
            IID_IVISIBILITYCHANGEDEVENTARGS,
            Methods::new().f("get_Visible", p!(args_visible)),
        )),
    );
    fire_window_event(ev::VISIBILITY_CHANGED, new_args(class, (0.0, 0.0), visible, 0));
}

/// `CoreWindowActivationState`: 0 = CodeActivated, 1 = Deactivated.
unsafe fn fire_window_activated(activated: bool) {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = args_class(
        &CLASS,
        "Windows.UI.Core.WindowActivatedEventArgs",
        Some((
            "IWindowActivatedEventArgs",
            IID_IWINDOWACTIVATEDEVENTARGS,
            Methods::new().f("get_WindowActivationState", p!(args_activation)),
        )),
    );
    fire_window_event(
        ev::WINDOW_ACTIVATED,
        new_args(class, (0.0, 0.0), false, if activated { 0 } else { 1 }),
    );
}

// ------------------------------------------------------------------ DisplayInformation

/// What the display reports: a 1080p landscape screen at 100 % scale (an
/// Xbox One at 1080p).
const SCREEN: (u32, u32) = (1920, 1080);
const DPI: f32 = 96.0;
/// `DisplayOrientations.Landscape`.
const LANDSCAPE: u32 = 1;

pub(crate) fn display_information_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.Graphics.Display.DisplayInformation",
        interfaces: vec![
            iface(
                "IActivationFactory",
                com::IID_IACTIVATIONFACTORY,
                Methods::new().f("ActivateInstance", p!(com::not_activatable)),
            ),
            iface(
                "IDisplayInformationStatics",
                IID_IDISPLAYINFORMATIONSTATICS,
                Methods::new()
                    .f("GetForCurrentView", p!(display_for_current_view))
                    .f("get_AutoRotationPreferences", p!(landscape_out))
                    .f("put_AutoRotationPreferences", p!(ok_noop1))
                    .event::<{ ev::DISPLAY_CONTENTS_INVALIDATED }>(
                        "add_DisplayContentsInvalidated",
                        "remove_DisplayContentsInvalidated",
                    ),
            ),
        ],
    });
    com::create(class, ())
}

fn display_information() -> u64 {
    static DISPLAY: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    *DISPLAY.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.Graphics.Display.DisplayInformation",
            interfaces: vec![
                iface(
                    "IDisplayInformation",
                    IID_IDISPLAYINFORMATION,
                    Methods::new()
                        .f("get_CurrentOrientation", p!(landscape_out))
                        .f("get_NativeOrientation", p!(landscape_out))
                        .event::<{ ev::ORIENTATION_CHANGED }>("add_OrientationChanged", "remove_OrientationChanged")
                        .f("get_ResolutionScale", p!(resolution_scale))
                        .f("get_LogicalDpi", p!(dpi_out))
                        .f("get_RawDpiX", p!(dpi_out))
                        .f("get_RawDpiY", p!(dpi_out))
                        .event::<{ ev::DPI_CHANGED }>("add_DpiChanged", "remove_DpiChanged")
                        .f("get_StereoEnabled", p!(false_out))
                        .event::<{ ev::STEREO_ENABLED_CHANGED }>(
                            "add_StereoEnabledChanged",
                            "remove_StereoEnabledChanged",
                        )
                        .trap("GetColorProfileAsync")
                        .event::<{ ev::COLOR_PROFILE_CHANGED }>(
                            "add_ColorProfileChanged",
                            "remove_ColorProfileChanged",
                        ),
                ),
                iface(
                    "IDisplayInformation2",
                    IID_IDISPLAYINFORMATION2,
                    Methods::new().f("get_RawPixelsPerViewPixel", p!(one_f64)),
                ),
                iface(
                    "IDisplayInformation3",
                    IID_IDISPLAYINFORMATION3,
                    Methods::new().f("get_DiagonalSizeInInches", p!(null_out)),
                ),
                iface(
                    "IDisplayInformation4",
                    IID_IDISPLAYINFORMATION4,
                    Methods::new()
                        .f("get_ScreenWidthInRawPixels", p!(screen_width))
                        .f("get_ScreenHeightInRawPixels", p!(screen_height)),
                ),
                iface(
                    "IDisplayInformation5",
                    IID_IDISPLAYINFORMATION5,
                    Methods::new()
                        .trap("GetAdvancedColorInfo")
                        .event::<{ ev::ADVANCED_COLOR_INFO_CHANGED }>(
                            "add_AdvancedColorInfoChanged",
                            "remove_AdvancedColorInfoChanged",
                        ),
                ),
            ],
        });
        com::create(class, ())
    })
}

unsafe extern "win64" fn display_for_current_view(_this: u64, out: *mut u64) -> HRESULT {
    ref_out(out, display_information())
}

unsafe extern "win64" fn landscape_out(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, LANDSCAPE)
}

/// `ResolutionScale.Scale100Percent`.
unsafe extern "win64" fn resolution_scale(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, 100)
}

unsafe extern "win64" fn dpi_out(_this: u64, out: *mut f32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = DPI;
    S_OK
}

unsafe extern "win64" fn one_f64(_this: u64, out: *mut f64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 1.0;
    S_OK
}

/// A null reference (e.g. an unknown `IReference<T>` value).
unsafe extern "win64" fn null_out(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    S_OK
}

unsafe extern "win64" fn screen_width(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, SCREEN.0)
}

unsafe extern "win64" fn screen_height(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, SCREEN.1)
}

// ------------------------------------------------------------------ HdmiDisplayInformation

/// The Xbox's HDMI output mode: 1080p at 60 Hz, 8-bit RGB.
const REFRESH_RATE: f64 = 60.0;

pub(crate) fn hdmi_display_information_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.Graphics.Display.Core.HdmiDisplayInformation",
        interfaces: vec![
            iface(
                "IActivationFactory",
                com::IID_IACTIVATIONFACTORY,
                Methods::new().f("ActivateInstance", p!(com::not_activatable)),
            ),
            iface(
                "IHdmiDisplayInformationStatics",
                IID_IHDMIDISPLAYINFORMATIONSTATICS,
                Methods::new().f("GetForCurrentView", p!(hdmi_for_current_view)),
            ),
        ],
    });
    com::create(class, ())
}

unsafe extern "win64" fn hdmi_for_current_view(_this: u64, out: *mut u64) -> HRESULT {
    static HDMI: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let hdmi = *HDMI.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.Graphics.Display.Core.HdmiDisplayInformation",
            interfaces: vec![iface(
                "IHdmiDisplayInformation",
                IID_IHDMIDISPLAYINFORMATION,
                Methods::new()
                    .trap("GetSupportedDisplayModes")
                    .f("GetCurrentDisplayMode", p!(current_display_mode))
                    .trap("SetDefaultDisplayModeAsync")
                    .trap("RequestSetCurrentDisplayModeAsync")
                    .trap("RequestSetCurrentDisplayModeWithHdrAsync")
                    .trap("RequestSetCurrentDisplayModeWithHdrAndMetadataAsync")
                    .event::<{ ev::DISPLAY_MODES_CHANGED }>("add_DisplayModesChanged", "remove_DisplayModesChanged"),
            )],
        });
        com::create(class, ())
    });
    ref_out(out, hdmi)
}

unsafe extern "win64" fn current_display_mode(_this: u64, out: *mut u64) -> HRESULT {
    static MODE: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let mode = *MODE.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.Graphics.Display.Core.HdmiDisplayMode",
            interfaces: vec![
                iface(
                    "IHdmiDisplayMode",
                    IID_IHDMIDISPLAYMODE,
                    Methods::new()
                        .f("get_ResolutionWidthInRawPixels", p!(screen_width))
                        .f("get_ResolutionHeightInRawPixels", p!(screen_height))
                        .f("get_RefreshRate", p!(refresh_rate))
                        .f("get_StereoEnabled", p!(false_out))
                        .f("get_BitsPerPixel", p!(bits_per_pixel))
                        .f("IsEqual", p!(mode_is_equal))
                        .f("get_ColorSpace", p!(one_u32)) // RgbFull
                        .f("get_PixelEncoding", p!(zero_u32)) // Rgb444
                        .f("get_IsSdrLuminanceSupported", p!(false_out))
                        .f("get_IsSmpte2084Supported", p!(false_out))
                        .f("get_Is2086MetadataSupported", p!(false_out)),
                ),
                iface(
                    "IHdmiDisplayMode2",
                    IID_IHDMIDISPLAYMODE2,
                    Methods::new().f("get_IsDolbyVisionLowLatencySupported", p!(false_out)),
                ),
            ],
        });
        com::create(class, ())
    });
    ref_out(out, mode)
}

unsafe extern "win64" fn refresh_rate(_this: u64, out: *mut f64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = REFRESH_RATE;
    S_OK
}

unsafe extern "win64" fn bits_per_pixel(_this: u64, out: *mut u16) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 24;
    S_OK
}

unsafe extern "win64" fn one_u32(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, 1)
}

/// There's only one mode, so a mode equals another if their sizes match.
unsafe extern "win64" fn mode_is_equal(this: u64, other: u64, out: *mut u8) -> HRESULT {
    if other == 0 {
        return bool_out(out, false);
    }
    let size = |p: u64| {
        let (mut w, mut h) = (0u32, 0u32);
        let gw: unsafe extern "win64" fn(u64, *mut u32) -> HRESULT = std::mem::transmute(method(p, 6));
        let gh: unsafe extern "win64" fn(u64, *mut u32) -> HRESULT = std::mem::transmute(method(p, 7));
        gw(p, &mut w);
        gh(p, &mut h);
        (w, h)
    };
    bool_out(out, size(this) == size(other))
}

// ------------------------------------------------------------------ ApplicationView

/// Settings a title can change on its view. They're remembered and
/// reported back; the host window itself isn't resized or made fullscreen.
mod view {
    use std::sync::atomic::AtomicU32;
    /// `ApplicationViewBoundsMode`: 0 = UseVisible (TV-safe area), 1 = UseCoreWindow.
    pub static BOUNDS_MODE: AtomicU32 = AtomicU32::new(0);
    pub static SCREEN_CAPTURE: AtomicU32 = AtomicU32::new(1);
    pub static SUPPRESS_OVERLAYS: AtomicU32 = AtomicU32::new(0);
    pub static OVERLAY_MODE: AtomicU32 = AtomicU32::new(0);
    pub static TERMINATE_ON_CLOSE: AtomicU32 = AtomicU32::new(1);
    pub static LAUNCH_MODE: AtomicU32 = AtomicU32::new(0);
    /// Preferred launch size as the raw bits of `Size { f32, f32 }`.
    pub static LAUNCH_SIZE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
}

macro_rules! flag_accessors {
    ($get:ident, $put:ident, $flag:path) => {
        unsafe extern "win64" fn $get(_this: u64, out: *mut u8) -> HRESULT {
            bool_out(out, $flag.load(Ordering::Relaxed) != 0)
        }
        unsafe extern "win64" fn $put(_this: u64, v: u8) -> HRESULT {
            $flag.store(u32::from(v != 0), Ordering::Relaxed);
            S_OK
        }
    };
}

macro_rules! u32_accessors {
    ($get:ident, $put:ident, $flag:path) => {
        unsafe extern "win64" fn $get(_this: u64, out: *mut u32) -> HRESULT {
            u32_out(out, $flag.load(Ordering::Relaxed))
        }
        unsafe extern "win64" fn $put(_this: u64, v: u32) -> HRESULT {
            $flag.store(v, Ordering::Relaxed);
            S_OK
        }
    };
}

flag_accessors!(get_screen_capture, put_screen_capture, view::SCREEN_CAPTURE);
flag_accessors!(get_suppress_overlays, put_suppress_overlays, view::SUPPRESS_OVERLAYS);
flag_accessors!(get_terminate_on_close, put_terminate_on_close, view::TERMINATE_ON_CLOSE);
unsafe extern "win64" fn get_bounds_mode(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, view::BOUNDS_MODE.load(Ordering::Relaxed))
}
u32_accessors!(get_overlay_mode, put_overlay_mode, view::OVERLAY_MODE);
u32_accessors!(get_launch_mode, put_launch_mode, view::LAUNCH_MODE);

pub(crate) fn application_view_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.UI.ViewManagement.ApplicationView",
        interfaces: vec![
            iface(
                "IActivationFactory",
                com::IID_IACTIVATIONFACTORY,
                Methods::new().f("ActivateInstance", p!(com::not_activatable)),
            ),
            iface(
                "IApplicationViewStatics",
                IID_IAPPLICATIONVIEWSTATICS,
                Methods::new()
                    .f("get_Value", p!(zero_u32)) // FullScreenLandscape
                    .f("TryUnsnap", p!(true_out)),
            ),
            iface(
                "IApplicationViewStatics2",
                IID_IAPPLICATIONVIEWSTATICS2,
                Methods::new()
                    .f("GetForCurrentView", p!(application_view_for_current_view))
                    .f("get_TerminateAppOnFinalViewClose", p!(get_terminate_on_close))
                    .f("put_TerminateAppOnFinalViewClose", p!(put_terminate_on_close)),
            ),
            iface(
                "IApplicationViewStatics3",
                IID_IAPPLICATIONVIEWSTATICS3,
                Methods::new()
                    .f("get_PreferredLaunchWindowingMode", p!(get_launch_mode))
                    .f("put_PreferredLaunchWindowingMode", p!(put_launch_mode))
                    .f("get_PreferredLaunchViewSize", p!(get_launch_size))
                    .f("put_PreferredLaunchViewSize", p!(put_launch_size)),
            ),
            iface(
                "IApplicationViewStatics4",
                IID_IAPPLICATIONVIEWSTATICS4,
                Methods::new()
                    .f("ClearAllPersistedState", p!(ok_noop))
                    .f("ClearPersistedState", p!(ok_noop1)),
            ),
        ],
    });
    com::create(class, ())
}

unsafe extern "win64" fn true_out(_this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, true)
}

unsafe extern "win64" fn get_launch_size(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = view::LAUNCH_SIZE.load(Ordering::Relaxed);
    S_OK
}

/// `Size` (two floats) arrives packed in one register.
unsafe extern "win64" fn put_launch_size(_this: u64, size: u64) -> HRESULT {
    view::LAUNCH_SIZE.store(size, Ordering::Relaxed);
    S_OK
}

unsafe extern "win64" fn application_view_for_current_view(_this: u64, out: *mut u64) -> HRESULT {
    static VIEW: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let v = *VIEW.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.UI.ViewManagement.ApplicationView",
            interfaces: vec![
                iface(
                    "IApplicationView",
                    IID_IAPPLICATIONVIEW,
                    Methods::new()
                        .f("get_Orientation", p!(zero_u32)) // Landscape
                        .f("get_AdjacentToLeftDisplayEdge", p!(true_out))
                        .f("get_AdjacentToRightDisplayEdge", p!(true_out))
                        .f("get_IsFullScreen", p!(true_out))
                        .f("get_IsOnLockScreen", p!(false_out))
                        .f("get_IsScreenCaptureEnabled", p!(get_screen_capture))
                        .f("put_IsScreenCaptureEnabled", p!(put_screen_capture))
                        .f("put_Title", p!(ok_noop1))
                        .f("get_Title", p!(empty_string))
                        .f("get_Id", p!(one_u32))
                        .event::<{ ev::VIEW_CONSOLIDATED }>("add_Consolidated", "remove_Consolidated"),
                ),
                iface(
                    "IApplicationView2",
                    IID_IAPPLICATIONVIEW2,
                    Methods::new()
                        .f("get_SuppressSystemOverlays", p!(get_suppress_overlays))
                        .f("put_SuppressSystemOverlays", p!(put_suppress_overlays))
                        .f("get_VisibleBounds", p!(window_bounds))
                        .event::<{ ev::VISIBLE_BOUNDS_CHANGED }>(
                            "add_VisibleBoundsChanged",
                            "remove_VisibleBoundsChanged",
                        )
                        .f("SetDesiredBoundsMode", p!(set_desired_bounds_mode))
                        .f("get_DesiredBoundsMode", p!(get_bounds_mode)),
                ),
                iface(
                    "IApplicationView3",
                    IID_IAPPLICATIONVIEW3,
                    Methods::new()
                        .trap("get_TitleBar")
                        .f("get_FullScreenSystemOverlayMode", p!(get_overlay_mode))
                        .f("put_FullScreenSystemOverlayMode", p!(put_overlay_mode))
                        .f("get_IsFullScreenMode", p!(true_out))
                        .f("TryEnterFullScreenMode", p!(true_out))
                        .f("ExitFullScreenMode", p!(ok_noop))
                        .f("ShowStandardSystemOverlays", p!(ok_noop))
                        .f("TryResizeView", p!(try_resize_view))
                        .f("SetPreferredMinSize", p!(ok_noop1)),
                ),
                iface(
                    "IApplicationView4",
                    IID_IAPPLICATIONVIEW4,
                    Methods::new()
                        .f("get_ViewMode", p!(zero_u32)) // Default
                        .f("IsViewModeSupported", p!(false_out_with_arg))
                        .trap("TryEnterViewModeAsync")
                        .trap("TryEnterViewModeWithPreferencesAsync")
                        .trap("TryConsolidateAsync"),
                ),
            ],
        });
        com::create(class, ())
    });
    ref_out(out, v)
}

/// The window keeps its own size; report success like a view that already fits.
unsafe extern "win64" fn try_resize_view(_this: u64, _size: u64, out: *mut u8) -> HRESULT {
    bool_out(out, true)
}

unsafe extern "win64" fn set_desired_bounds_mode(_this: u64, mode: u32, out: *mut u8) -> HRESULT {
    view::BOUNDS_MODE.store(mode, Ordering::Relaxed);
    bool_out(out, true)
}

// ------------------------------------------------------------------ SystemNavigationManager

pub(crate) fn system_navigation_manager_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.UI.Core.SystemNavigationManager",
        interfaces: vec![
            iface(
                "IActivationFactory",
                com::IID_IACTIVATIONFACTORY,
                Methods::new().f("ActivateInstance", p!(com::not_activatable)),
            ),
            iface(
                "ISystemNavigationManagerStatics",
                IID_ISYSTEMNAVIGATIONMANAGERSTATICS,
                Methods::new().f("GetForCurrentView", p!(navigation_for_current_view)),
            ),
        ],
    });
    com::create(class, ())
}

/// The back-button visibility the title asked for (`AppViewBackButtonVisibility`).
static BACK_BUTTON: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

unsafe extern "win64" fn navigation_for_current_view(_this: u64, out: *mut u64) -> HRESULT {
    static NAV: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let nav = *NAV.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.UI.Core.SystemNavigationManager",
            interfaces: vec![
                iface(
                    "ISystemNavigationManager",
                    IID_ISYSTEMNAVIGATIONMANAGER,
                    Methods::new().event::<{ ev::BACK_REQUESTED }>("add_BackRequested", "remove_BackRequested"),
                ),
                iface(
                    "ISystemNavigationManager2",
                    IID_ISYSTEMNAVIGATIONMANAGER2,
                    Methods::new()
                        .f("get_AppViewBackButtonVisibility", p!(get_back_button))
                        .f("put_AppViewBackButtonVisibility", p!(put_back_button)),
                ),
            ],
        });
        com::create(class, ())
    });
    ref_out(out, nav)
}

unsafe extern "win64" fn get_back_button(_this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, BACK_BUTTON.load(Ordering::Relaxed))
}

unsafe extern "win64" fn put_back_button(_this: u64, v: u32) -> HRESULT {
    BACK_BUTTON.store(v, Ordering::Relaxed);
    S_OK
}

// ------------------------------------------------------------------ PackageCatalog

/// `Windows.ApplicationModel.PackageCatalog`: notifications about packages
/// (optional packages, updates) being installed. Nothing is ever installed
/// while a title runs here, so its events never fire.
pub(crate) fn package_catalog_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.ApplicationModel.PackageCatalog",
        interfaces: vec![
            iface(
                "IActivationFactory",
                com::IID_IACTIVATIONFACTORY,
                Methods::new().f("ActivateInstance", p!(com::not_activatable)),
            ),
            iface(
                "IPackageCatalogStatics",
                IID_IPACKAGECATALOGSTATICS,
                Methods::new()
                    .f("OpenForCurrentPackage", p!(open_package_catalog))
                    .f("OpenForCurrentUser", p!(open_package_catalog)),
            ),
        ],
    });
    com::create(class, ())
}

unsafe extern "win64" fn open_package_catalog(_this: u64, out: *mut u64) -> HRESULT {
    static CATALOG: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let catalog = *CATALOG.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.ApplicationModel.PackageCatalog",
            interfaces: vec![
                iface(
                    "IPackageCatalog",
                    IID_IPACKAGECATALOG,
                    Methods::new()
                        .event::<{ ev::PACKAGE_STAGING }>("add_PackageStaging", "remove_PackageStaging")
                        .event::<{ ev::PACKAGE_INSTALLING }>("add_PackageInstalling", "remove_PackageInstalling")
                        .event::<{ ev::PACKAGE_UPDATING }>("add_PackageUpdating", "remove_PackageUpdating")
                        .event::<{ ev::PACKAGE_UNINSTALLING }>("add_PackageUninstalling", "remove_PackageUninstalling")
                        .event::<{ ev::PACKAGE_STATUS_CHANGED }>(
                            "add_PackageStatusChanged",
                            "remove_PackageStatusChanged",
                        ),
                ),
                iface(
                    "IPackageCatalog2",
                    IID_IPACKAGECATALOG2,
                    Methods::new()
                        .event::<{ ev::PACKAGE_CONTENT_GROUP_STAGING }>(
                            "add_PackageContentGroupStaging",
                            "remove_PackageContentGroupStaging",
                        )
                        .trap("AddOptionalPackageAsync"),
                ),
                iface(
                    "IPackageCatalog3",
                    IID_IPACKAGECATALOG3,
                    Methods::new().trap("RemoveOptionalPackagesAsync"),
                ),
                iface(
                    "IPackageCatalog4",
                    IID_IPACKAGECATALOG4,
                    Methods::new()
                        .trap("AddResourcePackageAsync")
                        .trap("RemoveResourcePackagesAsync"),
                ),
            ],
        });
        com::create(class, ())
    });
    ref_out(out, catalog)
}

// ------------------------------------------------------------------ pointers

static POINTER_POS: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));
static POINTER_FRAME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Everything a `PointerPoint` and its properties report.
#[derive(Clone, Copy)]
struct PointData {
    pos: (f32, f32),
    id: u32,
    frame: u32,
    /// Microseconds.
    timestamp: u64,
    in_contact: bool,
    buttons: u8,
    wheel: i32,
    horizontal: bool,
    /// `PointerUpdateKind`.
    update: u32,
    touch: bool,
}

/// `PointerDeviceType`: Touch 0, Pen 1, Mouse 2.
fn pointer_device(touch: bool) -> u64 {
    static DEVICES: OnceLock<(u64, u64)> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let (mouse, touchscreen) = *DEVICES.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.Devices.Input.PointerDevice",
            interfaces: vec![
                iface(
                    "IPointerDevice",
                    IID_IPOINTERDEVICE,
                    Methods::new()
                        .f("get_PointerDeviceType", p!(device_type))
                        .f("get_IsIntegrated", p!(device_is_touch))
                        .f("get_MaxContacts", p!(device_max_contacts))
                        .f("get_PhysicalDeviceRect", p!(window_bounds))
                        .f("get_ScreenRect", p!(window_bounds))
                        .trap("get_SupportedUsages"),
                ),
                iface(
                    "IPointerDevice2",
                    IID_IPOINTERDEVICE2,
                    Methods::new().f("get_MaxPointersWithZDistance", p!(zero_u32)),
                ),
            ],
        });
        (com::create(class, false), com::create(class, true))
    });
    if touch {
        touchscreen
    } else {
        mouse
    }
}

unsafe extern "win64" fn device_type(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, if *com::data::<bool>(this) { 0 } else { 2 })
}

unsafe extern "win64" fn device_is_touch(this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, *com::data::<bool>(this))
}

unsafe extern "win64" fn device_max_contacts(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, if *com::data::<bool>(this) { 10 } else { 1 })
}

fn new_pointer_point(data: PointData) -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.UI.Input.PointerPoint",
        interfaces: vec![iface(
            "IPointerPoint",
            IID_IPOINTERPOINT,
            Methods::new()
                .f("get_PointerDevice", p!(point_device))
                .f("get_Position", p!(point_position))
                .f("get_RawPosition", p!(point_position))
                .f("get_PointerId", p!(point_id))
                .f("get_FrameId", p!(point_frame))
                .f("get_Timestamp", p!(point_timestamp))
                .f("get_IsInContact", p!(point_in_contact))
                .f("get_Properties", p!(point_properties)),
        )],
    });
    com::create(class, data)
}

unsafe fn point<'a>(this: u64) -> &'a PointData {
    com::data::<PointData>(this)
}

unsafe extern "win64" fn point_device(this: u64, out: *mut u64) -> HRESULT {
    ref_out(out, pointer_device(point(this).touch))
}

unsafe extern "win64" fn point_position(this: u64, out: *mut [f32; 2]) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let (x, y) = point(this).pos;
    *out = [x, y];
    S_OK
}

unsafe extern "win64" fn point_id(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, point(this).id)
}

unsafe extern "win64" fn point_frame(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, point(this).frame)
}

unsafe extern "win64" fn point_timestamp(this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = point(this).timestamp;
    S_OK
}

unsafe extern "win64" fn point_in_contact(this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, point(this).in_contact)
}

unsafe extern "win64" fn point_properties(this: u64, out: *mut u64) -> HRESULT {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    if out.is_null() {
        return E_POINTER;
    }
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.UI.Input.PointerPointProperties",
        interfaces: vec![
            iface(
                "IPointerPointProperties",
                IID_IPOINTERPOINTPROPERTIES,
                Methods::new()
                    .f("get_Pressure", p!(prop_pressure))
                    .f("get_IsInverted", p!(false_out))
                    .f("get_IsEraser", p!(false_out))
                    .f("get_Orientation", p!(prop_zero_f32))
                    .f("get_XTilt", p!(prop_zero_f32))
                    .f("get_YTilt", p!(prop_zero_f32))
                    .f("get_Twist", p!(prop_zero_f32))
                    .f("get_ContactRect", p!(prop_contact_rect))
                    .f("get_ContactRectRaw", p!(prop_contact_rect))
                    .f("get_TouchConfidence", p!(true_out))
                    .f("get_IsLeftButtonPressed", p!(prop_left))
                    .f("get_IsRightButtonPressed", p!(prop_right))
                    .f("get_IsMiddleButtonPressed", p!(prop_middle))
                    .f("get_MouseWheelDelta", p!(prop_wheel))
                    .f("get_IsHorizontalMouseWheel", p!(prop_horizontal))
                    .f("get_IsPrimary", p!(true_out))
                    .f("get_IsInRange", p!(true_out))
                    .f("get_IsCanceled", p!(false_out))
                    .f("get_IsBarrelButtonPressed", p!(false_out))
                    .f("get_IsXButton1Pressed", p!(prop_x1))
                    .f("get_IsXButton2Pressed", p!(prop_x2))
                    .f("get_PointerUpdateKind", p!(prop_update_kind))
                    .f("HasUsage", p!(prop_has_usage))
                    .f("GetUsageValue", p!(prop_usage_value)),
            ),
            iface(
                "IPointerPointProperties2",
                IID_IPOINTERPOINTPROPERTIES2,
                Methods::new().f("get_ZDistance", p!(null_out)),
            ),
        ],
    });
    *out = com::create(class, *point(this));
    S_OK
}

unsafe extern "win64" fn prop_pressure(this: u64, out: *mut f32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = if point(this).in_contact { 0.5 } else { 0.0 };
    S_OK
}

unsafe extern "win64" fn prop_zero_f32(_this: u64, out: *mut f32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0.0;
    S_OK
}

unsafe extern "win64" fn prop_contact_rect(this: u64, out: *mut [f32; 4]) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let (x, y) = point(this).pos;
    *out = [x, y, 1.0, 1.0];
    S_OK
}

unsafe fn button(this: u64, bit: u8, out: *mut u8) -> HRESULT {
    bool_out(out, point(this).buttons & bit != 0)
}

unsafe extern "win64" fn prop_left(this: u64, out: *mut u8) -> HRESULT {
    button(this, window::buttons::LEFT, out)
}

unsafe extern "win64" fn prop_right(this: u64, out: *mut u8) -> HRESULT {
    button(this, window::buttons::RIGHT, out)
}

unsafe extern "win64" fn prop_middle(this: u64, out: *mut u8) -> HRESULT {
    button(this, window::buttons::MIDDLE, out)
}

unsafe extern "win64" fn prop_x1(this: u64, out: *mut u8) -> HRESULT {
    button(this, window::buttons::X1, out)
}

unsafe extern "win64" fn prop_x2(this: u64, out: *mut u8) -> HRESULT {
    button(this, window::buttons::X2, out)
}

unsafe extern "win64" fn prop_wheel(this: u64, out: *mut i32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = point(this).wheel;
    S_OK
}

unsafe extern "win64" fn prop_horizontal(this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, point(this).horizontal)
}

unsafe extern "win64" fn prop_update_kind(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, point(this).update)
}

unsafe extern "win64" fn prop_has_usage(_this: u64, _page: u32, _id: u32, out: *mut u8) -> HRESULT {
    bool_out(out, false)
}

unsafe extern "win64" fn prop_usage_value(_this: u64, _page: u32, _id: u32, out: *mut i32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    S_OK
}

/// Data of `PointerEventArgs`: holds a reference to its point.
struct PointerArgs {
    handled: AtomicBool,
    point: u64,
    modifiers: u32,
}

impl Drop for PointerArgs {
    fn drop(&mut self) {
        unsafe { com::release(self.point) };
    }
}

unsafe extern "win64" fn pargs_current_point(this: u64, out: *mut u64) -> HRESULT {
    ref_out(out, com::data::<PointerArgs>(this).point)
}

unsafe extern "win64" fn pargs_modifiers(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, com::data::<PointerArgs>(this).modifiers)
}

unsafe extern "win64" fn pargs_get_handled(this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, com::data::<PointerArgs>(this).handled.load(Ordering::Relaxed))
}

unsafe extern "win64" fn pargs_put_handled(this: u64, v: u8) -> HRESULT {
    com::data::<PointerArgs>(this).handled.store(v != 0, Ordering::Relaxed);
    S_OK
}

/// `VirtualKeyModifiers` from the keys held: Control 1, Menu 2, Shift 4, Windows 8.
fn key_modifiers() -> u32 {
    u32::from(key_down(0x11))
        | u32::from(key_down(0x12)) << 1
        | u32::from(key_down(0x10)) << 2
        | u32::from(key_down(0x5B) || key_down(0x5C)) << 3
}

/// Deliver a mouse or touch event as `PointerPressed`/`Moved`/... on the window.
unsafe fn deliver_pointer(p: window::Pointer) {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let pos = {
        let mut last = POINTER_POS.lock().unwrap_or_else(|e| e.into_inner());
        if p.x >= 0.0 && p.y >= 0.0 {
            *last = (p.x, p.y);
        }
        *last
    };
    use window::{buttons, PointerKind};
    let update = match (p.kind, p.changed) {
        (PointerKind::Pressed, b) | (PointerKind::Released, b) => {
            let base = match b {
                buttons::LEFT => 1,
                buttons::RIGHT => 3,
                buttons::MIDDLE => 5,
                buttons::X1 => 7,
                buttons::X2 => 9,
                _ => 0,
            };
            if base != 0 && p.kind == PointerKind::Released {
                base + 1
            } else {
                base
            }
        }
        _ => 0,
    };
    let data = PointData {
        pos,
        id: p.id,
        frame: POINTER_FRAME.fetch_add(1, Ordering::Relaxed),
        timestamp: START.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64,
        in_contact: p.buttons != 0,
        buttons: p.buttons,
        wheel: p.wheel,
        horizontal: p.horizontal,
        update,
        touch: p.touch,
    };
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.UI.Core.PointerEventArgs",
        interfaces: vec![
            iface(
                "IPointerEventArgs",
                IID_IPOINTEREVENTARGS,
                Methods::new()
                    .f("get_CurrentPoint", p!(pargs_current_point))
                    .f("get_KeyModifiers", p!(pargs_modifiers))
                    .trap("GetIntermediatePoints"),
            ),
            iface(
                "ICoreWindowEventArgs",
                IID_ICOREWINDOWEVENTARGS,
                Methods::new()
                    .f("get_Handled", p!(pargs_get_handled))
                    .f("put_Handled", p!(pargs_put_handled)),
            ),
        ],
    });
    let args = com::create(
        class,
        PointerArgs {
            handled: AtomicBool::new(false),
            point: new_pointer_point(data),
            modifiers: key_modifiers(),
        },
    );
    let event = match p.kind {
        PointerKind::Entered => ev::POINTER_ENTERED,
        PointerKind::Exited => ev::POINTER_EXITED,
        PointerKind::Moved => ev::POINTER_MOVED,
        PointerKind::Pressed => ev::POINTER_PRESSED,
        PointerKind::Released => ev::POINTER_RELEASED,
        PointerKind::Wheel => ev::POINTER_WHEEL_CHANGED,
    };
    fire(event, core_window(), args);
    com::release(args);
}

// ------------------------------------------------------------------ CoreCursor

/// `CoreCursorType` and resource id of a cursor.
#[derive(Clone, Copy, PartialEq)]
struct Cursor {
    kind: u32,
    id: u32,
}

fn new_cursor(c: Cursor) -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.UI.Core.CoreCursor",
        interfaces: vec![iface(
            "ICoreCursor",
            IID_ICORECURSOR,
            Methods::new().f("get_Id", p!(cursor_id)).f("get_Type", p!(cursor_type)),
        )],
    });
    com::create(class, c)
}

unsafe extern "win64" fn cursor_id(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, com::data::<Cursor>(this).id)
}

unsafe extern "win64" fn cursor_type(this: u64, out: *mut u32) -> HRESULT {
    u32_out(out, com::data::<Cursor>(this).kind)
}

pub(crate) fn core_cursor_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.UI.Core.CoreCursor",
        interfaces: vec![
            iface(
                "IActivationFactory",
                com::IID_IACTIVATIONFACTORY,
                Methods::new().f("ActivateInstance", p!(com::not_activatable)),
            ),
            iface(
                "ICoreCursorFactory",
                IID_ICORECURSORFACTORY,
                Methods::new().f("CreateCursor", p!(create_cursor)),
            ),
        ],
    });
    com::create(class, ())
}

unsafe extern "win64" fn create_cursor(_this: u64, kind: u32, id: u32, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = new_cursor(Cursor { kind, id });
    S_OK
}

/// The window's cursor: the arrow (type 1) until the title changes it;
/// `None` means hidden.
static CURSOR: Mutex<Option<Cursor>> = Mutex::new(Some(Cursor { kind: 1, id: 0 }));

unsafe extern "win64" fn get_pointer_cursor(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = CURSOR.lock().unwrap_or_else(|e| e.into_inner()).map_or(0, new_cursor);
    S_OK
}

/// `put_PointerCursor(cursor)`: null hides the cursor. Cursor shapes aren't
/// applied yet; any cursor shows the host's default.
unsafe extern "win64" fn put_pointer_cursor(_this: u64, cursor: u64) -> HRESULT {
    let c = if cursor == 0 {
        None
    } else {
        let mut t = 1u32;
        let mut id = 0u32;
        let get_type: unsafe extern "win64" fn(u64, *mut u32) -> HRESULT = std::mem::transmute(method(cursor, 7));
        let get_id: unsafe extern "win64" fn(u64, *mut u32) -> HRESULT = std::mem::transmute(method(cursor, 6));
        get_type(cursor, &mut t);
        get_id(cursor, &mut id);
        Some(Cursor { kind: t, id })
    };
    *CURSOR.lock().unwrap_or_else(|e| e.into_inner()) = c;
    window::set_cursor_visible(c.is_some());
    S_OK
}

// ------------------------------------------------------------------ CoreDispatcher

fn dispatcher() -> u64 {
    static DISPATCHER: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    *DISPATCHER.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.UI.Core.CoreDispatcher",
            interfaces: vec![
                iface(
                    "ICoreDispatcher",
                    IID_ICOREDISPATCHER,
                    Methods::new()
                        .f("get_HasThreadAccess", p!(has_thread_access))
                        .f("ProcessEvents", p!(process_events))
                        .f("RunAsync", p!(run_async))
                        .trap("RunIdleAsync"),
                ),
                iface(
                    "ICoreAcceleratorKeys",
                    IID_ICOREACCELERATORKEYS,
                    Methods::new().event::<{ ev::ACCELERATOR_KEY_ACTIVATED }>(
                        "add_AcceleratorKeyActivated",
                        "remove_AcceleratorKeyActivated",
                    ),
                ),
                iface(
                    "ICoreDispatcher2",
                    IID_ICOREDISPATCHER2,
                    Methods::new().trap("TryRunAsync").trap("TryRunIdleAsync"),
                ),
                iface(
                    "ICoreDispatcherWithTaskPriority",
                    IID_ICOREDISPATCHERWITHTASKPRIORITY,
                    Methods::new()
                        .f("get_CurrentPriority", p!(zero_u32)) // Normal
                        .f("put_CurrentPriority", p!(ok_noop1))
                        .f("ShouldYield", p!(false_out))
                        .f("ShouldYieldToPriority", p!(false_out_with_arg))
                        .f("StopProcessEvents", p!(ok_noop)),
                ),
            ],
        });
        com::create(class, ())
    })
}

/// Callbacks queued with `RunAsync`, run by the next `ProcessEvents`:
/// (DispatchedHandler, its IAsyncAction).
static QUEUE: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

/// `RunAsync(priority, DispatchedHandler, &IAsyncAction)`.
unsafe extern "win64" fn run_async(_this: u64, _priority: i32, callback: u64, out: *mut u64) -> HRESULT {
    if callback == 0 {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return E_POINTER;
    }
    guest_add_ref(callback);
    let action = crate::asyncop::new_action();
    com::add_ref(action);
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push((callback, action));
    com::trace!("RunAsync queued a callback");
    *out = action;
    S_OK
}

/// Run the queued `RunAsync` callbacks (on the UI thread).
unsafe fn run_queued() {
    let queued = std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()));
    for (callback, action) in queued {
        let invoke: unsafe extern "win64" fn(u64) -> HRESULT = std::mem::transmute(method(callback, 3));
        let hr = invoke(callback);
        guest_release(callback);
        crate::asyncop::complete(action, hr);
        com::release(action);
    }
}

unsafe extern "win64" fn has_thread_access(_this: u64, out: *mut u8) -> HRESULT {
    bool_out(out, on_ui_thread())
}

/// `CoreProcessEventsOption`.
const PROCESS_ONE_AND_ALL_PENDING: u32 = 0;
const PROCESS_UNTIL_QUIT: u32 = 2;

/// `ProcessEvents(option)`: pump the host window and deliver its events.
unsafe extern "win64" fn process_events(_this: u64, option: u32) -> HRESULT {
    loop {
        let activate = {
            let mut s = state();
            std::mem::take(&mut s.activation_pending)
        };
        if activate {
            state().visible = true;
            fire_window_activated(true);
            fire_visibility_changed(true);
        }
        run_queued();
        // Blocking modes wait a frame's worth for input instead of spinning.
        let wait = match option {
            PROCESS_ONE_AND_ALL_PENDING | PROCESS_UNTIL_QUIT => Duration::from_millis(16),
            _ => Duration::ZERO,
        };
        for e in window::pump(wait) {
            match e {
                window::Event::Closed => {
                    state().closed = true;
                    fire_closed();
                }
                window::Event::Resized(w, h) => {
                    let changed = {
                        let mut s = state();
                        let changed = s.size != (w, h);
                        s.size = (w, h);
                        changed
                    };
                    if changed {
                        fire_size_changed((w, h));
                    }
                }
                window::Event::Visible(v) => {
                    let changed = {
                        let mut s = state();
                        let changed = s.visible != v;
                        s.visible = v;
                        changed
                    };
                    if changed {
                        fire_visibility_changed(v);
                    }
                }
                window::Event::Focused(f) => fire_window_activated(f),
                window::Event::Key { key, down, repeat } => deliver_key(key, down, repeat),
                window::Event::Char(unit) => deliver_char(unit),
                window::Event::Pointer(p) => deliver_pointer(p),
            }
        }
        if option != PROCESS_UNTIL_QUIT || state().closed {
            return S_OK;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A guest-style delegate: { vtable, refs, calls }.
    #[repr(C)]
    struct Delegate {
        vtbl: *const usize,
        refs: u32,
        calls: u32,
        last_args: u64,
    }

    unsafe extern "win64" fn d_qi(_t: u64, _i: u64, _o: u64) -> HRESULT {
        E_INVALIDARG
    }
    unsafe extern "win64" fn d_add(t: *mut Delegate) -> u32 {
        (*t).refs += 1;
        (*t).refs
    }
    unsafe extern "win64" fn d_release(t: *mut Delegate) -> u32 {
        (*t).refs -= 1;
        (*t).refs
    }
    unsafe extern "win64" fn d_invoke(t: *mut Delegate, _sender: u64, args: u64) -> HRESULT {
        (*t).calls += 1;
        (*t).last_args = args;
        S_OK
    }

    #[test]
    fn events_add_fire_remove() {
        let vtbl = [p!(d_qi), p!(d_add), p!(d_release), p!(d_invoke)];
        let mut d = Delegate {
            vtbl: vtbl.as_ptr(),
            refs: 1,
            calls: 0,
            last_args: 0,
        };
        let dp = &mut d as *mut Delegate as u64;
        unsafe {
            let mut token = 0i64;
            assert_eq!(add_handler::<{ ev::RESIZE_STARTED }>(0, dp, &mut token), S_OK);
            assert_eq!(d.refs, 2, "registration holds a reference");
            fire(ev::RESIZE_STARTED, 0, 0x1234);
            assert_eq!((d.calls, d.last_args, d.refs), (1, 0x1234, 2));
            assert_eq!(remove_handler::<{ ev::RESIZE_STARTED }>(0, token), S_OK);
            assert_eq!(d.refs, 1);
            fire(ev::RESIZE_STARTED, 0, 0);
            assert_eq!(d.calls, 1, "removed handlers aren't called");
        }
    }

    #[test]
    fn window_bounds_default_to_720p() {
        let mut r = [1.0f32; 4];
        unsafe { window_bounds(0, &mut r) };
        assert_eq!(r, [0.0, 0.0, 1280.0, 720.0]);
    }
}
