# RetroArch (UWP / Xbox Dev Mode)

The first real homebrew target. Open source (GPL-3.0), and the package is
distributed by the libretro project. Hematite never redistributes it.

| | |
|---|---|
| Package | `RetroArch-msvc2019-UWP_x64.appx`, 1.19.1 |
| Source | `buildbot.libretro.com/stable/1.19.1/windows-msvc2019-uwp/x64/` |
| SHA-256 | `75ee6cd25c723fb2f7bc803d128b92f0f4753c92bf6842ac5377edcb7dd58aed` |
| Contents | 319 files: `RetroArch-msvcUWP.exe`, 184 emulator cores (DLLs), ~100 bundled libraries, assets |
| Manifest | `Windows.Universal` 10.0.15063+, depends on `Microsoft.VCLibs.140.00`, capabilities `runFullTrust`, `broadFileSystemAccess` |
| Main image | x64 GUI subsystem, 5,796 relocations, TLS |

## Status (Hematite 2026.12.2-dev, December 2026)

- **Imports:** 149 / 463 implemented (32%).
- **Run:** loads, runs CRT startup, and stops at its first call to a missing
  function, `InitializeSListHead` (`api-ms-win-core-interlocked`).

## What's missing, by area

| Area | Missing | Notes |
|---|---:|---|
| `MSVCP140_APP` (C++ standard library) | 81 | iostreams, `std::` helpers and the Concurrency task runtime (PPL). Microsoft's runtime; Hematite needs its own implementation of these exports. |
| `libGLESv2` / `libEGL` (ANGLE) | 83 | Shipped *inside* the package: ANGLE translates GL ES to Direct3D 11. Two options: load the shipped DLLs (requires D3D11), or implement EGL/GLES natively on the host's GL. The second is a big shortcut for RetroArch's GL drivers. |
| `vccorlib140_app` (C++/CX runtime) | 34 | WinRT object model support for C++/CX code: ref counting, `Platform::String`, activation. |
| `WS2_32` (sockets) | 25 | Maps closely onto Linux sockets (netplay, updater). |
| WinRT core (`api-ms-win-core-winrt*`, COM) | 15 | `HSTRING` functions, `RoInitialize`, error reporting, `CoTaskMem*`. |
| Kernel (`api-ms-win-core-*`) | ~30 | SList, condition variables, `InitOnceBegin/Complete`, `Find*File`, the `*FromApp` file functions, file mapping, time conversion, memory status. |
| C runtime (`api-ms-win-crt-*`) | ~25 | `strtok`, `*_s` variants, `strftime`/`mktime`/`localtime`, `sscanf` (`__stdio_common_vsscanf`), `_lseek`, `wcstombs`/`mbstowcs`, `rand`... |
| `VCRUNTIME140(_1)_APP` | 8 | MSVC C++ exceptions: `_CxxThrowException`, `__CxxFrameHandler4`, `__std_exception_copy/destroy`, `__current_exception*`, `_purecall`, `__intrinsic_setjmp`. |
| Graphics | 6 | `d3d11`, `dxgi`, `d3d12` (device creation), `D3DCompiler_47`. |
| Audio / input | 3 | `XAudio2_9`, `XInputUap`. |

## Bundled Microsoft DLLs

The package also contains `vcruntime140.dll`, `vcruntime140_1.dll` and
`ucrtbased.dll`. Hematite never loads them, because its own C runtime
implementation handles those names. That's both cleaner (no Microsoft code
runs) and simpler.

## Reproduce

```sh
hematite inspect RetroArch-msvc2019-UWP_x64.appx
hematite run     RetroArch-msvc2019-UWP_x64.appx
```

The full extraction (all 184 cores) takes about 1.6 GB in
`~/.cache/hematite/packages/`.
