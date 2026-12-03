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

## Status (Hematite 2026.12.3-dev, December 2026)

| Milestone | Imports | First stop |
|---|---:|---|
| First inspection | 149 / 463 (32%) | `InitializeSListHead`, during CRT startup |
| After the startup-gap pass | 204 / 463 (44%) | `vccorlib140_app!Platform::Details::InitializeData`: CRT startup completes and RetroArch's own C++/CX entry point runs |
| After HSTRING, WinRT basics and `std::mutex` | 228 / 463 (49%) | `vccorlib140_app!Platform::Details::Heap::Allocate`: the allocator behind C++/CX `ref new` |
| After guest DLL loading | 311 / 463 (67%) | Same. The shipped ANGLE DLLs (`libEGL`, `libGLESv2`) now load, link to the main image and run their `DllMain`. Their own imports are mostly D3D11/DXGI (140 missing in `libGLESv2`), which only matter once they're called. |
| After MSVC C++ exceptions (FH3) | 318 / 463 (69%) | Same; only `__CxxFrameHandler4` is left in vcruntime. |
| After the C++/CX runtime | 349 / 463 (75%) | `VCRUNTIME140_1_APP!__CxxFrameHandler4`. RetroArch now allocates its C++/CX objects and activates its first WinRT class, `Windows.Storage.ApplicationData` (the app's local, roaming and temp folders). That fails because no WinRT classes exist yet, and handling the resulting exception needs MSVC 2019's exception tables. It also calls `GetIBoxArrayVtable`, which still returns null. |
| After `__CxxFrameHandler4` | 350 / 463 (76%) | No missing import is reached any more. The `Platform::Exception` from the failed `ApplicationData` activation is now thrown, matched through RetroArch's FH4 tables and caught by the C++/CX `main` wrapper, which ends the process with a fail-fast (`REGDB_E_CLASSNOTREG`), as on Windows when a class is missing. |
| After the first WinRT classes | 350 / 463 (76%) | `Windows.ApplicationModel.Core.CoreApplication`, the UWP app model. On the way it now gets `ApplicationData.Current` (its LocalState and other folders, created under `~/.local/share/hematite/appdata/<identity>/`), `Package.Current.InstalledLocation`, and `AnalyticsInfo` (device family `Windows.Xbox`). |
| After the UWP app model | 352 / 463 (76%) | `dxgi!CreateDXGIFactory1`: video driver setup. RetroArch runs its view through `CoreApplication::Run` in a real window, handles `Activated`, creates its directory tree in LocalState, reads its resolution from `HdmiDisplayInformation` (through a `RunAsync` round trip), its language from `GlobalizationPreferences`, enters its main loop and polls XInput (no controllers yet). |
| After GL ES passthrough | 355 / 463 (77%) | **Draws its menu.** With `video_driver = "gl"` and the desktop device family (see below), RetroArch renders its Ozone menu through the host's GL ES (it's been seen on an NVIDIA RTX 5070 Ti, GL ES 3.2). It runs without audio and controllers for now. As an Xbox it insists on Direct3D 11, which reports "no adapters" and makes it fall back by restarting. |
| After keyboard and gamepad input | 355 / 463 (77%) | **The menu is usable from the keyboard** (arrows, Enter, Backspace...), checked with scripted presses: Down + Enter opens Load Content. Controllers go through XInput on Linux gamepads (not tried with a real controller yet). Still silent. |
| After XAudio2 | 355 / 463 (77%) | **Audio works.** RetroArch's XAudio2 driver starts ("using 64 ms latency") and its stream shows up in PipeWire as "Hematite: RetroArch". |
| After Winsock | 380 / 463 (82%) | All 25 `WS2_32` imports work (Online Updater, netplay). Left in networking then: `IPHLPAPI` (adapter list, LAN netplay discovery). |
| After mouse input | 380 / 463 (82%) | The menu works with the mouse too: a scripted click on Online Updater opens it, and RetroArch draws its cursor where the pointer is. Checked on X11 (inside gamescope) as well as Wayland. |
| After the C++ library runtime | 452 / 463 (98%) | All 81 `MSVCP140_APP` imports: the library's `std::` exceptions, `exception_ptr`, the Concurrency task scheduler, `char` streams and the "C" locale. Left: `d3d12` and `D3DCompiler_47` (2 each), `IPHLPAPI` (2), and a few WinRT and COM leftovers. |
| After the system leftovers | 459 / 463 (99%) | Network adapters (`IPHLPAPI`, from Linux's interface list), file security (SIDs and ACLs, accepted without changing Linux permissions) and the free-threaded marshaler. Only graphics is left: `d3d12` and `D3DCompiler_47`. |
| After Direct3D 11 | 461 / 463 (99.6%) | **Runs as an Xbox, on its Direct3D 11 renderer** (Ozone menu, 165 fps with vsync on a 165 Hz display, NVIDIA RTX 5070 Ti). Its HLSL is compiled by vkd3d's `libvkd3d-utils-1.dll` (Fedora: `mingw64-vkd3d`) through `D3DCompile`; its sprite geometry shader is translated with the rest. Left: `d3d12` (2). |

| After the cores pass | 461 / 463 (99.6%) | **Loads and runs its cores.** `Load Core` lists the package's 184 cores, and the 2048 core (no content needed) starts and plays through Direct3D 11 with keyboard input. `LoadLibrary` now honors paths (RetroArch passes the core's full path). The cores are MinGW builds, so they import classic `msvcrt.dll` and some older Windows functions; with those added, **125 of the 184** have every import covered (from 3), including Snes9x, bsnes, mGBA, Gambatte, FCEUmm, Nestopia, Genesis Plus GX, PicoDrive, FBNeo, MAME 2003-Plus, Stella and Mednafen PSX. 21 cores use desktop OpenGL (`opengl32.dll`), which Hematite doesn't have. |

| After the second cores pass | 461 / 463 (99.6%) | **First games.** 28 more cores have every import (**153 of 184**): Atari 800, BlastEm, blueMSX, ScummVM, PrBoom, TIC-80, Hatari, PUAE, DeSmuME 2015, Fuse and others. RetroArch's own **Online Updater** works (it failed on a `CreateDirectory` error code): *Update Core Info Files* fills in core names and Contentless Cores, and *Core System Files Downloader* fetches game data. Mr.Boom, Rick Dangerous and Cave Story start and reach their title screens. Left: 21 cores need desktop OpenGL; 10 large ones (the MAME family, Flycast, DOSBox, SwanStation, EasyRPG) are 12–48 functions short. |

Next: games through the cores (content from the USB drive, saves and save states).

## Running it today

Just press Play (or `hematite run RetroArch-msvc2019-UWP_x64.appx`). As an
Xbox, RetroArch uses its Direct3D 11 renderer, which Hematite runs on
Vulkan. It compiles its shaders at run time with vkd3d's HLSL compiler,
which release downloads include (`dlls/`); from source, install it
(Fedora: `sudo dnf install mingw64-vkd3d`).

**Cores:** *Load Core* lists the cores in the package. *Contentless Cores*
(and core names instead of file names) need RetroArch's core info files:
*Online Updater → Update Core Info Files*, as on an Xbox.

**Games:** put them in the USB drive folder (*Settings → USB drive* in the
app) and open them from *Load Content → E:\*. **Menu icons** come from
RetroArch's *Online Updater → Update Assets*, as on an Xbox; until then the
Direct3D renderer leaves their places empty (as an Xbox does), and the GL
renderer draws black squares (as Windows with ANGLE does).

Without a Vulkan 1.3 GPU, run it as a **Windows PC** instead,
where it uses GL ES:

- **Desktop app:** open RetroArch's page and set *Title settings → Run as*
  to *Windows PC*, then press Play.
- **Command line:** `hematite run --desktop RetroArch-msvc2019-UWP_x64.appx`

As a Windows PC, the first launch may exit by itself after RetroArch
switches its config to GL; from the second launch on the menu draws.

## What's missing, by area

| Area | Missing | Notes |
|---|---:|---|
| `MSVCP140_APP` (C++ standard library) | ~~81~~ 0 | Done: the C threading layer (`_Mtx_*`, `_Cnd_*`), `_To_wide`, the `std::_X*` throwers and `_Throw_C_error` (real C++ exceptions, caught by base class), `exception_ptr`, `uncaught_exception`, `_Lockit`, the Concurrency scheduler and context callbacks (PPL), `basic_streambuf`/`basic_ios`/`basic_istream`/`basic_ostream` for `char`, and the "C" locale with its `ctype<char>`. Layouts and behavior follow Microsoft's open-source STL (Apache-2.0 WITH LLVM-exception). `ios::exceptions()` doesn't throw yet. |
| `libGLESv2` / `libEGL` (ANGLE) | ~~83~~ 0 | Shipped inside the package, but not loaded: Hematite answers for both names with the host's EGL and GL ES. |
| `vccorlib140_app` (C++/CX runtime) | ~~34~~ 0 | Done: `Heap` allocation with control blocks, `Platform::Object`/`Delegate`, `Platform::Exception` and all `__abi_WinRTraise*`, `__abi_translateCurrentException`, activation entry points, `GetIidsFn`, `Rect` properties. `GetIBoxArrayVtable` exists but returns null. |
| `WS2_32` (sockets) | ~~25~~ 0 | Done: on Linux sockets, by ordinal and name. |
| `IPHLPAPI` | ~~2~~ 0 | Done: `GetAdaptersAddresses` (Linux interfaces, their addresses, MAC, MTU, up/down) and `GetBestInterfaceEx` (the routed interface). |
| Security (`api-ms-win-security-*`) | ~~4~~ 0 | Done: `ConvertStringSidToSidW`, `GetSecurityInfo`, `SetEntriesInAclW`, `SetSecurityInfo`. Real SIDs and ACLs are built; new ACLs are accepted but not applied, since a title's files already belong to the user. |
| WinRT core (`api-ms-win-core-winrt*`, COM) | ~~15~~ 0 | Done: `HSTRING` functions, `RoInitialize`, error reporting, `CoTaskMem*`, `CoCreateFreeThreadedMarshaler`. |
| Kernel (`api-ms-win-core-*`) | ~~30~~ 0 | Done: SList, condition variables, `InitOnceBegin/Complete`, `Find*File`, the `*FromApp` file functions, file mapping, time conversion, memory status. |
| C runtime (`api-ms-win-crt-*`) | ~~25~~ 0 | Done: `strtok`, `*_s` variants, `strftime`/`mktime`/`localtime`, `sscanf`, `_lseek`, `wcstombs`/`mbstowcs`, `rand`... |
| `VCRUNTIME140(_1)_APP` | ~~8~~ 0 | Done: `_CxxThrowException`, `__CxxFrameHandler4` (and 3), `__std_exception_copy/destroy`, `__current_exception*`, `_purecall`, `__intrinsic_setjmp`. |
| Graphics | ~~6~~ 2 | Done: DXGI and Direct3D 11 on Vulkan; `D3DCompile`/`D3DCompileFromFile` through vkd3d's compiler. Left: `d3d12` (device creation, root signatures). |
| Audio / input | ~~3~~ 0 | XAudio2 is mixed to PipeWire; `XInputUap` reads Linux gamepads. |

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
