// SPDX-License-Identifier: GPL-3.0-or-later
//! `Windows.Storage` and `Windows.ApplicationModel.Package`: the app's data
//! folders and its install folder.
//!
//! `ApplicationData.Current` hands out the title's local, roaming, temporary
//! and cache folders. Each title gets its own directory tree on the host:
//!
//! ```text
//! $XDG_DATA_HOME/hematite/appdata/<package identity>/
//!     LocalState/  RoamingState/  TempState/  LocalCache/
//! ```
//!
//! (`~/.local/share/...` without `XDG_DATA_HOME`.) Folders are
//! `StorageFolder` objects whose `Path` is that directory as a guest path
//! (`C:\home\...`), which the file functions accept directly.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::com::{self, guid, Class, ClassInfo, Guid, Interface, E_POINTER, HRESULT, S_OK};

static IDENTITY: Mutex<Option<String>> = Mutex::new(None);
static INSTALL_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static DISPLAY_NAME: Mutex<Option<String>> = Mutex::new(None);

/// Describe the running title: its package identity (manifest `Identity
/// Name`, or the program name for loose executables), which keys its data
/// folders, and the folder it's installed in (the package root).
pub fn set_package(identity: &str, display_name: &str, install_dir: &Path) {
    *IDENTITY.lock().unwrap_or_else(|e| e.into_inner()) = Some(identity.to_string());
    *DISPLAY_NAME.lock().unwrap_or_else(|e| e.into_inner()) = Some(display_name.to_string());
    let dir = std::fs::canonicalize(install_dir).unwrap_or_else(|_| install_dir.to_path_buf());
    *INSTALL_DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
}

/// The title's display name (window title).
pub(crate) fn display_name() -> String {
    DISPLAY_NAME
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(|| "Hematite".into())
}

fn install_dir() -> PathBuf {
    INSTALL_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Keep the identity to characters that are safe in a directory name.
fn identity() -> String {
    let id = IDENTITY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let id = id.unwrap_or_else(|| "unknown-title".into());
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn data_home() -> PathBuf {
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into())).join(".local/share"),
    }
}

/// The host directory for one of the title's data folders, created on demand.
pub(crate) fn app_folder(kind: &str) -> PathBuf {
    let dir = data_home().join("hematite/appdata").join(identity()).join(kind);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// The USB drive titles see as `E:\`, like a USB stick plugged into an
/// Xbox: `HEMATITE_USB_DRIVE`, or `~/.local/share/hematite/usb` (created
/// on first use).
pub fn usb_drive() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = match std::env::var_os("HEMATITE_USB_DRIVE").filter(|v| !v.is_empty()) {
            Some(d) => PathBuf::from(d),
            None => default_usb_drive(),
        };
        let _ = std::fs::create_dir_all(&dir);
        dir
    })
    .clone()
}

/// Where the USB drive lives unless set otherwise.
pub fn default_usb_drive() -> PathBuf {
    data_home().join("hematite/usb")
}

/// A host path as the guest sees it: on the USB drive (`E:`), or under
/// `C:`, which is the host's root.
pub(crate) fn guest_path(host: &Path) -> String {
    if let Ok(rest) = host.strip_prefix(usb_drive()) {
        return format!("E:\\{}", rest.display()).replace('/', "\\");
    }
    format!("C:{}", host.display()).replace('/', "\\")
}

// ------------------------------------------------------------------ interface IDs

const IID_IAPPLICATIONDATASTATICS: Guid = guid(
    0x5612147b,
    0xe843,
    0x45e3,
    [0x94, 0xd8, 0x06, 0x16, 0x9e, 0x3c, 0x8e, 0x17],
);
const IID_IAPPLICATIONDATA: Guid = guid(
    0xc3da6fb7,
    0xb744,
    0x4b45,
    [0xb0, 0xb8, 0x22, 0x3a, 0x09, 0x38, 0xd0, 0xdc],
);
const IID_ISTORAGEFOLDER: Guid = guid(
    0x72d1cb78,
    0xb3ef,
    0x4f75,
    [0xa8, 0x0b, 0x6f, 0xd9, 0xda, 0xe2, 0x94, 0x4b],
);
const IID_ISTORAGEITEM: Guid = guid(
    0x4207a996,
    0xca2f,
    0x42f7,
    [0xbd, 0xe8, 0x8b, 0x10, 0x45, 0x7a, 0x7f, 0x30],
);
const IID_IPACKAGESTATICS: Guid = guid(
    0x4e534bdf,
    0x2960,
    0x4878,
    [0x97, 0xa4, 0x96, 0x24, 0xde, 0xb7, 0x2f, 0x2d],
);
const IID_IPACKAGE: Guid = guid(
    0x163c792f,
    0xbd75,
    0x413c,
    [0xbf, 0x23, 0xb1, 0xfe, 0x7b, 0x95, 0xd8, 0x25],
);

macro_rules! f {
    ($f:expr) => {
        Some($f as *const () as usize)
    };
}

// ------------------------------------------------------------------ ApplicationData

pub(crate) fn application_data_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.Storage.ApplicationData",
        interfaces: vec![
            Interface {
                name: "IActivationFactory",
                iid: com::IID_IACTIVATIONFACTORY,
                methods: vec![("ActivateInstance", f!(com::not_activatable))],
            },
            Interface {
                name: "IApplicationDataStatics",
                iid: IID_IAPPLICATIONDATASTATICS,
                methods: vec![("get_Current", f!(get_current))],
            },
        ],
    });
    com::create(class, ())
}

/// The `ApplicationData` singleton (one reference kept forever).
fn application_data() -> u64 {
    static CURRENT: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    *CURRENT.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.Storage.ApplicationData",
            interfaces: vec![Interface {
                name: "IApplicationData",
                iid: IID_IAPPLICATIONDATA,
                methods: vec![
                    ("get_Version", f!(get_version)),
                    ("SetVersionAsync", None),
                    ("ClearAllAsync", None),
                    ("ClearAsync", None),
                    ("get_LocalSettings", None),
                    ("get_RoamingSettings", None),
                    ("get_LocalFolder", f!(get_local_folder)),
                    ("get_RoamingFolder", f!(get_roaming_folder)),
                    ("get_TemporaryFolder", f!(get_temporary_folder)),
                    ("add_DataChanged", None),
                    ("remove_DataChanged", None),
                    ("SignalDataChanged", None),
                    ("get_RoamingStorageQuota", f!(get_roaming_storage_quota)),
                ],
            }],
        });
        com::create(class, ())
    })
}

unsafe extern "win64" fn get_current(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let p = application_data();
    com::add_ref(p);
    *out = p;
    S_OK
}

unsafe extern "win64" fn get_version(_this: u64, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    S_OK
}

unsafe fn folder_out(kind: &str, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = storage_folder(app_folder(kind));
    S_OK
}

unsafe extern "win64" fn get_local_folder(_this: u64, out: *mut u64) -> HRESULT {
    folder_out("LocalState", out)
}

unsafe extern "win64" fn get_roaming_folder(_this: u64, out: *mut u64) -> HRESULT {
    folder_out("RoamingState", out)
}

unsafe extern "win64" fn get_temporary_folder(_this: u64, out: *mut u64) -> HRESULT {
    folder_out("TempState", out)
}

/// Roaming data never leaves this machine; report Windows' usual 100 KB quota.
unsafe extern "win64" fn get_roaming_storage_quota(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 100 * 1024;
    S_OK
}

// ------------------------------------------------------------------ Package

pub(crate) fn package_factory() -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.ApplicationModel.Package",
        interfaces: vec![
            Interface {
                name: "IActivationFactory",
                iid: com::IID_IACTIVATIONFACTORY,
                methods: vec![("ActivateInstance", f!(com::not_activatable))],
            },
            Interface {
                name: "IPackageStatics",
                iid: IID_IPACKAGESTATICS,
                methods: vec![("get_Current", f!(get_current_package))],
            },
        ],
    });
    com::create(class, ())
}

/// The `Package` singleton for the running title.
fn current_package() -> u64 {
    static CURRENT: OnceLock<u64> = OnceLock::new();
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    *CURRENT.get_or_init(|| {
        let class = com::class_info(&CLASS, || Class {
            name: "Windows.ApplicationModel.Package",
            interfaces: vec![Interface {
                name: "IPackage",
                iid: IID_IPACKAGE,
                methods: vec![
                    ("get_Id", None),
                    ("get_InstalledLocation", f!(get_installed_location)),
                    ("get_IsFramework", f!(get_is_framework)),
                    ("get_Dependencies", f!(get_dependencies)),
                ],
            }],
        });
        com::create(class, ())
    })
}

unsafe extern "win64" fn get_current_package(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let p = current_package();
    com::add_ref(p);
    *out = p;
    S_OK
}

unsafe extern "win64" fn get_installed_location(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = storage_folder(install_dir());
    S_OK
}

/// No framework or optional packages are installed alongside a title.
unsafe extern "win64" fn get_dependencies(_this: u64, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = crate::collections::empty_vector(&crate::collections::PACKAGE_LIST);
    S_OK
}

unsafe extern "win64" fn get_is_framework(_this: u64, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    S_OK
}

// ------------------------------------------------------------------ StorageFolder

struct Folder {
    host: PathBuf,
}

/// A new `StorageFolder` for a host directory (one reference).
pub(crate) fn storage_folder(host: PathBuf) -> u64 {
    static CLASS: OnceLock<ClassInfo> = OnceLock::new();
    let class = com::class_info(&CLASS, || Class {
        name: "Windows.Storage.StorageFolder",
        interfaces: vec![
            Interface {
                name: "IStorageFolder",
                iid: IID_ISTORAGEFOLDER,
                methods: vec![
                    ("CreateFileAsyncOverloadDefaultOptions", None),
                    ("CreateFileAsync", None),
                    ("CreateFolderAsyncOverloadDefaultOptions", None),
                    ("CreateFolderAsync", None),
                    ("GetFileAsync", None),
                    ("GetFolderAsync", None),
                    ("GetItemAsync", None),
                    ("GetFilesAsyncOverloadDefaultOptionsStartAndCount", None),
                    ("GetFoldersAsyncOverloadDefaultOptionsStartAndCount", None),
                    ("GetItemsAsyncOverloadDefaultStartAndCount", None),
                ],
            },
            Interface {
                name: "IStorageItem",
                iid: IID_ISTORAGEITEM,
                methods: vec![
                    ("RenameAsyncOverloadDefaultOptions", None),
                    ("RenameAsync", None),
                    ("DeleteAsyncOverloadDefaultOptions", None),
                    ("DeleteAsync", None),
                    ("GetBasicPropertiesAsync", None),
                    ("get_Name", f!(item_name)),
                    ("get_Path", f!(item_path)),
                    ("get_Attributes", f!(item_attributes)),
                    ("get_DateCreated", None),
                    ("IsOfType", f!(item_is_of_type)),
                ],
            },
        ],
    });
    com::create(class, Folder { host })
}

unsafe extern "win64" fn item_name(this: u64, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let f = com::data::<Folder>(this);
    let name = f
        .host
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    *out = crate::winrt::new_hstring(&name);
    S_OK
}

unsafe extern "win64" fn item_path(this: u64, out: *mut usize) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = crate::winrt::new_hstring(&guest_path(&com::data::<Folder>(this).host));
    S_OK
}

/// `FileAttributes.Directory`.
unsafe extern "win64" fn item_attributes(_this: u64, out: *mut u32) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0x10;
    S_OK
}

/// `StorageItemTypes`: 1 = file, 2 = folder.
unsafe extern "win64" fn item_is_of_type(_this: u64, kind: u32, out: *mut u8) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    *out = u8::from(kind == 2);
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn method(p: u64, i: usize) -> usize {
        *(*(p as *const *const usize)).add(i)
    }

    #[test]
    fn application_data_folders() {
        let dir = std::env::temp_dir().join(format!("hematite-storage-test-{}", std::process::id()));
        std::env::set_var("XDG_DATA_HOME", &dir);
        set_package("Test.Title", "Test Title", &dir);
        unsafe {
            let factory = com::activation_factory("Windows.Storage.ApplicationData").unwrap();
            let mut statics = 0u64;
            assert_eq!(com::query(factory, &IID_IAPPLICATIONDATASTATICS, &mut statics), S_OK);
            let get_current: unsafe extern "win64" fn(u64, *mut u64) -> HRESULT =
                std::mem::transmute(method(statics, 6));
            let mut data = 0u64;
            assert_eq!(get_current(statics, &mut data), S_OK);

            // IApplicationData::get_LocalFolder is method 6 + 6.
            let get_local: unsafe extern "win64" fn(u64, *mut u64) -> HRESULT = std::mem::transmute(method(data, 12));
            let mut folder = 0u64;
            assert_eq!(get_local(data, &mut folder), S_OK);
            let mut item = 0u64;
            assert_eq!(com::query(folder, &IID_ISTORAGEITEM, &mut item), S_OK);
            // IStorageItem::get_Path is method 6 + 6.
            let get_path: unsafe extern "win64" fn(u64, *mut usize) -> HRESULT = std::mem::transmute(method(item, 12));
            let mut path = 0usize;
            assert_eq!(get_path(item, &mut path), S_OK);
            let path = crate::winrt::hstring_to_string(path);
            let want = dir.join("hematite/appdata/Test.Title/LocalState");
            assert_eq!(path, guest_path(&want));
            assert!(want.is_dir(), "the folder is created");

            // Two references to the folder (folder + item); both release cleanly.
            assert_eq!(com::release(item), 1);
            assert_eq!(com::release(folder), 0);
            com::release(statics);
            com::release(factory);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
