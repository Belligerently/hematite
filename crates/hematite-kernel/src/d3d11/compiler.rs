// SPDX-License-Identifier: GPL-3.0-or-later
//! `D3DCompiler_47`: compiling HLSL at run time.
//!
//! Hematite doesn't have an HLSL compiler of its own. When vkd3d's Windows
//! build is installed (Fedora: `mingw64-vkd3d`), its `libvkd3d-utils-1.dll`
//! provides one (`D3DCompile` and the blob and reflection functions), and
//! these exports forward to it, loading it on first use. Without it they
//! fail with `E_FAIL` and an explanation in the error blob, and titles
//! report a shader compilation error.

use std::sync::OnceLock;

use hematite_pe::ImportName;

use crate::ExportAddr;

const E_FAIL: i32 = 0x8000_4005u32 as i32;
const LIBRARY: &str = "libvkd3d-utils-1.dll";

fn library() -> Option<usize> {
    static BASE: OnceLock<Option<usize>> = OnceLock::new();
    *BASE.get_or_init(|| {
        let base = hematite_loader::load_library(LIBRARY);
        match base {
            Some(b) => eprintln!(
                "hematite: compiling HLSL with vkd3d ({})",
                hematite_loader::dll_path(b).map_or(LIBRARY.into(), |p| p.display().to_string())
            ),
            None => crate::com::note_once(format!(
                "D3DCompiler: HLSL needs vkd3d's {LIBRARY}: release downloads ship it in their dlls folder; \
                 from source, install it (Fedora: mingw64-vkd3d) or point HEMATITE_DLL_PATH at it"
            )),
        }
        base
    })
}

fn function(name: &str) -> Option<usize> {
    hematite_loader::dll_export(
        library()?,
        &ImportName::Name {
            hint: 0,
            name: name.to_string(),
        },
    )
}

pub fn resolve(name: &str) -> Option<ExportAddr> {
    let f: usize = match name {
        "D3DCompile" => d3d_compile as *const () as usize,
        "D3DCompile2" => d3d_compile2 as *const () as usize,
        "D3DCompileFromFile" => d3d_compile_from_file as *const () as usize,
        "D3DReflect" => forward4::<0> as *const () as usize,
        "D3DCreateBlob" => forward4::<1> as *const () as usize,
        "D3DStripShader" => forward4::<2> as *const () as usize,
        "D3DGetBlobPart" => forward6::<0> as *const () as usize,
        "D3DDisassemble" => forward6::<1> as *const () as usize,
        "D3DPreprocess" => forward8::<0> as *const () as usize,
        _ => return None,
    };
    Some(f)
}

const NAMES4: [&str; 3] = ["D3DReflect", "D3DCreateBlob", "D3DStripShader"];
const NAMES6: [&str; 2] = ["D3DGetBlobPart", "D3DDisassemble"];
const NAMES8: [&str; 1] = ["D3DPreprocess"];

unsafe extern "win64" fn forward4<const N: usize>(a: u64, b: u64, c: u64, d: u64) -> i32 {
    match function(NAMES4[N]) {
        Some(f) => std::mem::transmute::<usize, unsafe extern "win64" fn(u64, u64, u64, u64) -> i32>(f)(a, b, c, d),
        None => E_FAIL,
    }
}

unsafe extern "win64" fn forward6<const N: usize>(a: u64, b: u64, c: u64, d: u64, e: u64, f_: u64) -> i32 {
    match function(NAMES6[N]) {
        Some(f) => std::mem::transmute::<usize, unsafe extern "win64" fn(u64, u64, u64, u64, u64, u64) -> i32>(f)(
            a, b, c, d, e, f_,
        ),
        None => E_FAIL,
    }
}

unsafe extern "win64" fn forward8<const N: usize>(
    a: u64,
    b: u64,
    c: u64,
    d: u64,
    e: u64,
    f_: u64,
    g: u64,
    h: u64,
) -> i32 {
    match function(NAMES8[N]) {
        Some(f) => {
            std::mem::transmute::<usize, unsafe extern "win64" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> i32>(f)(
                a, b, c, d, e, f_, g, h,
            )
        }
        None => E_FAIL,
    }
}

type Compile = unsafe extern "win64" fn(u64, usize, u64, u64, u64, u64, u64, u32, u32, *mut u64, *mut u64) -> i32;

/// `D3DCompile(src, size, name, defines, include, entry, target, flags1,
/// flags2, &code, &errors)`.
unsafe extern "win64" fn d3d_compile(
    src: u64,
    size: usize,
    name: u64,
    defines: u64,
    include: u64,
    entry: u64,
    target: u64,
    flags1: u32,
    flags2: u32,
    code: *mut u64,
    errors: *mut u64,
) -> i32 {
    if !code.is_null() {
        *code = 0;
    }
    if !errors.is_null() {
        *errors = 0;
    }
    match function("D3DCompile") {
        Some(f) => std::mem::transmute::<usize, Compile>(f)(
            src, size, name, defines, include, entry, target, flags1, flags2, code, errors,
        ),
        None => E_FAIL,
    }
}

/// `D3DCompile2`: the same with secondary data, which we don't pass on.
unsafe extern "win64" fn d3d_compile2(
    src: u64,
    size: usize,
    name: u64,
    defines: u64,
    include: u64,
    entry: u64,
    target: u64,
    flags1: u32,
    flags2: u32,
    _sflags: u32,
    _sdata: u64,
    _ssize: usize,
    code: *mut u64,
    errors: *mut u64,
) -> i32 {
    d3d_compile(
        src, size, name, defines, include, entry, target, flags1, flags2, code, errors,
    )
}

/// `D3DCompileFromFile(path, defines, include, entry, target, flags1,
/// flags2, &code, &errors)`: read the file, then compile it.
unsafe extern "win64" fn d3d_compile_from_file(
    path: *const u16,
    defines: u64,
    include: u64,
    entry: u64,
    target: u64,
    flags1: u32,
    flags2: u32,
    code: *mut u64,
    errors: *mut u64,
) -> i32 {
    if path.is_null() {
        return E_FAIL;
    }
    let mut n = 0;
    while *path.add(n) != 0 {
        n += 1;
    }
    let guest = String::from_utf16_lossy(std::slice::from_raw_parts(path, n));
    let Ok(text) = std::fs::read(crate::crt::stdio::host_path(&guest)) else {
        if !code.is_null() {
            *code = 0;
        }
        return 0x8007_0002u32 as i32; // HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)
    };
    let name = std::ffi::CString::new(guest).unwrap_or_default();
    // D3D_COMPILE_STANDARD_FILE_INCLUDE ((ID3DInclude*)1) isn't a real
    // object for vkd3d; includes aren't resolved yet.
    let include = if include == 1 { 0 } else { include };
    d3d_compile(
        text.as_ptr() as u64,
        text.len(),
        name.as_ptr() as u64,
        defines,
        include,
        entry,
        target,
        flags1,
        flags2,
        code,
        errors,
    )
}
