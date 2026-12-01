// SPDX-License-Identifier: GPL-3.0-or-later
//! Entry thunks for variadic CRT functions (printf, fprintf, sprintf...).
//!
//! Stable Rust cannot define C-variadic functions, but the Windows x64
//! convention makes it unnecessary: the caller always reserves 32 bytes of
//! "home space" for the four register arguments directly above the return
//! address, and passes the remaining arguments right after it. Spilling
//! RCX/RDX/R8/R9 into that home space turns every argument into a
//! contiguous array of 8-byte slots, which we hand to a normal Rust
//! function as a pointer:
//!
//! ```text
//! thunk:  mov [rsp+8],  rcx      ; home space of the caller
//!         mov [rsp+16], rdx
//!         mov [rsp+24], r8
//!         mov [rsp+32], r9
//!         lea rcx, [rsp+8]       ; rcx = &args[0]
//!         sub rsp, 40            ; our own home space, keeps 16-byte alignment
//!         call impl              ; extern "win64" fn(*const u64) -> R
//!         add rsp, 40
//!         ret
//! ```
//! Floating-point varargs are also passed in the integer registers, so this
//! covers doubles too.

macro_rules! variadic {
    ($thunk:ident => $imp:path) => {
        std::arch::global_asm!(
            ".text",
            concat!(".globl ", stringify!($thunk)),
            ".p2align 4",
            concat!(stringify!($thunk), ":"),
            "mov [rsp+8], rcx",
            "mov [rsp+16], rdx",
            "mov [rsp+24], r8",
            "mov [rsp+32], r9",
            "lea rcx, [rsp+8]",
            "sub rsp, 40",
            "call {imp}",
            "add rsp, 40",
            "ret",
            imp = sym $imp,
        );
        extern "C" {
            pub fn $thunk();
        }
    };
}

pub(crate) use variadic;
