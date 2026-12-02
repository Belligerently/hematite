# Roadmap

Where Hematite is, and the order we plan to tackle the rest. Milestones are
ordered by what unblocks real software soonest.

## Two kinds of Xbox One software

| | Homebrew / Dev Mode apps | Retail games |
|---|---|---|
| Runs in | Shared OS, as a UWP app | Game OS ("ERA") |
| Built with | Public Windows SDK / Visual Studio | Xbox-only SDK |
| Packaging | `.appx` / `.msix` (not encrypted) | XVD/XVC containers (encrypted) |
| APIs | Win32 subset, WinRT/UWP, Direct3D 11/12 | Plus Xbox-only kernel functions, D3D11.X/D3D12.X, title services |
| Legal test content | Plentiful (your own builds, open-source homebrew) | Only dumps of games you own |

Homebrew comes first: it is legal to obtain, unencrypted and mostly built on
public APIs. Supporting it also builds most of what retail games need.

## Done

- **PE loader:** mapping, relocation (including forced relocation for
  testing), import linking, delay-load imports, TLS templates and callbacks,
  section protections.
- **Guest DLLs:** libraries shipped with a title load from its folder, at
  start-up or through `LoadLibrary`, with ordinals, forwarders, `DllMain`,
  per-module TLS and thread attach. System and Microsoft runtime DLL names
  always go to the host.
- **Missing-import traps:** titles run until they call something
  unimplemented, then report it by name.
- **Guest threads:** a TEB per thread through GS, the PEB, and
  `CreateThread` (including suspended).
- **Kernel (`kernelx` / `kernel32` / `api-ms-win-core-*`):**
  - console, heaps, virtual memory, time;
  - events, mutexes, semaphores, waits (including wait-all);
  - critical sections, SRW locks (exclusive), `InitOnce`, TLS/FLS;
  - the `CreateFile` family;
  - modules and `GetProcAddress`, `VirtualQuery`/`VirtualProtect`;
  - code pages, system info, environment variables.
- **C runtime (`msvcrt`, `ucrtbase`, `api-ms-win-crt-*`):** startup and
  exit, stdio streams, Microsoft-compatible printf family (including the
  variadic forms), strings, memory, math, time.
- **Startup gaps from RetroArch:**
  - condition variables, `InitOnceBegin/Complete`, interlocked SLists;
  - `FindFirstFile`/`FindNextFile` with Windows wildcards, the UWP
    `*FromApp` file functions, directories, copy and move, file mappings
    (file-backed and shared memory);
  - time conversion, version, power and memory status;
  - CRT `sscanf` (MS semantics, including the `_s` forms), `strtok`, the
    `*_s` string functions, `strftime`/`mktime`/`localtime`, `rand`, and
    file-descriptor functions.
- **Exceptions:** Windows x64 SEH:
  - `.pdata` lookup, `RtlVirtualUnwind` (all unwind codes, chained info);
  - `RaiseException` with search and unwind phases, `RtlUnwindEx`,
    `RtlCaptureContext`/`RtlRestoreContext`;
  - `__C_specific_handler` scope tables;
  - unhandled-exception and vectored handlers;
  - nested ("collided") unwinds, so GCC C++ exceptions with destructors work;
  - MSVC-ABI C++ exceptions (`_CxxThrowException`, `__CxxFrameHandler3`):
    type matching with base classes, catch by value/reference/pointer,
    rethrow, exceptions thrown from catch blocks, consolidated unwinds;
  - `abort()` prints a guest backtrace.
- **Packages:** `.appx`/`.msix`, bundles, unpacked folders, manifest
  metadata and tile artwork.
- **Desktop app:**
  - library with compatibility scores and play history;
  - title pages with an import inspector;
  - live console with missing-function reports;
  - themes and accent colors.
- **Tests:** a freestanding loader test, C-runtime stand-ins (mingw stdio and
  msvcrt printf), C++ exception and unhandled-exception stand-ins,
  packaged-title runs and printf unit tests.

## Next: homebrew that opens a window and draws

The first truly "Xbox" milestone: a UWP homebrew app opens a window, clears
it with Direct3D 11 and reads a controller.

The order below comes from real targets: RetroArch's UWP build (see
[compatibility/retroarch-uwp.md](compatibility/retroarch-uwp.md), 149/463
imports at first, 461 now; it runs as an Xbox on its Direct3D 11
renderer, or through GL ES passthrough as a desktop device family), plus a Visual Studio "DirectX 11 App (UWP)" template build once one
is available.

1. **WinRT core and the C++/CX runtime.** Done: `HSTRING`, `RoInitialize`,
   error reporting, `CoTaskMem*`, and the C++/CX runtime RetroArch imports
   (`vccorlib140_app`): `Heap::Allocate` with control blocks and weak
   references, `Platform::Object`, `Platform::Exception` and the
   `__abi_WinRTraise*` family thrown as real C++ exceptions, activation
   entry points, and a host COM object helper with traps for unwritten
   methods. Classes so far: `ApplicationData` and `StorageFolder`,
   `Package.Current`, and `AnalyticsInfo` (reports an Xbox). Next: the app
   model (item 5), `StorageFolder`'s async file methods, and `IBoxArray`.
2. **MSVC C++ exceptions.** Done: `_CxxThrowException`,
   `__CxxFrameHandler3` with type matching, and the vcruntime helpers
   (`__std_exception_copy`/`destroy`, `__current_exception`, `type_info`
   comparison, `_purecall`), tested with Clang-built programs, and
   `__CxxFrameHandler4` (MSVC 2019's compressed tables), checked against
   RetroArch.

   Hardware exceptions (access violations, divide by zero) delivered from
   Linux signals into SEH come with it.
3. **C++ standard library exports (`MSVCP140_APP`).** Done for what
   RetroArch uses (all 81): `std::` exceptions, `exception_ptr`, `char`
   streams and the "C" locale, and the Concurrency/PPL task runtime that
   C++/CX async code needs. Other titles will want more of the same classes
   (wide streams, `num_get`/`num_put` facets, `filebuf`).
4. **Package DLLs and a virtual file system.**
   - ~~Load third-party DLLs shipped inside the package (SDL2, zlib, emulator
     cores...) through the same loader, with module handles and exports.~~
     Done: load-time and `LoadLibrary` loading, forwarders, `DllMain`, TLS.
     Microsoft runtime DLLs bundled in packages are never loaded; our own
     implementations answer for those names.
   - Map the package folder (read-only), local app data, temp and `C:` onto
     host folders.
5. **UWP app model.** Done: `CoreApplication::Run` with the full view
   lifecycle, `CoreWindow` on a winit window pumped by `ProcessEvents`,
   `RunAsync`, display information, `ApplicationView`. Left: keyboard and
   pointer events, suspend/resume, applying view settings to the host
   window. Originally planned: `CoreApplication::Run`
   with `IFrameworkView`, plus
   `CoreWindow` backed by a real Linux window (winit) and its event loop
   (activation, size, visibility, suspend/resume).
6. **Graphics.** Two paths, both useful:
   - **GL ES passthrough** (done): titles that ship ANGLE (`libEGL`/
     `libGLESv2`, GL ES on top of D3D11) get the host's EGL and GL ES
     instead. RetroArch draws its menu this way.
   - **Direct3D 11 → Vulkan:** working: swap chains in the window,
     buffers, textures, states, vertex/pixel/geometry shaders translated
     from DXBC to SPIR-V. RetroArch runs on its own Direct3D 11 renderer.
     Next: compute and tessellation shaders, UAVs, queries, deferred
     contexts, and batching for speed.
     DXVK's design (zlib-licensed) is the reference.
7. **Input and audio.** Done: keyboard, mouse and touch through
   `CoreWindow`, XInput on Linux gamepads (evdev), XAudio2 mixed to
   PulseAudio/PipeWire. Left: rumble, cursor shapes, `Windows.Gaming.Input`,
   XAudio2 effects and submix routing, WASAPI. Sockets (`WS2_32`) are done.

Milestone check: a sample that clears the screen to a color in response to
controller buttons runs from its `.appx` on Linux.

## Later: broader homebrew support

- Direct3D 12 to Vulkan (vkd3d-proton as a design reference).
- More WinRT: storage, settings, `Windows.UI.Core` dispatch, networking basics.
- Performance: finer-grained synchronization, real SRW shared locks, a
  faster CRT heap.
- A per-title settings and compatibility database in the GUI.

## Retail games (research track)

This needs content dumped from your own console. It's driven by observing
games, never by leaked SDKs (see [CONTRIBUTING.md](../CONTRIBUTING.md)).

- **XVD/XVC containers:** parse the format and metadata. Decryption needs keys
  that only the console has; Hematite will never ship keys.
- **Xbox-only kernel functions:** title memory management (`XMemAlloc`
  and related), Game OS services and system notifications.
- **D3D11.X/D3D12.X:** the console extensions that talk directly to the AMD
  GCN GPU, shared CPU/GPU memory and ESRAM.
- **Xbox Live / XSAPI:** stubs so titles boot offline.

## ARM64 hosts (planned, via FEX-Emu or Box64)

Hematite runs title code natively, so ARM64 machines need an x86-64
translator. We won't write our own. Instead we build on
[FEX-Emu](https://github.com/FEX-Emu/FEX) or
[Box64](https://github.com/ptitSeb/box64) (both MIT-licensed, so they're
GPL-compatible). ARM support lives in `main` behind build features, not in a
long-lived branch.

**Stage 1: run x86-64 Hematite under a translator** (after the first windowed
homebrew works). No code changes are expected. FEX or Box64 translates
Hematite and the title together; Box64 additionally runs host libraries such as
libc and Vulkan natively. We document results per device and fix anything that
assumes real x86 hardware. Things to check:

- **GS:** `arch_prctl(ARCH_SET_GS)` and GS-relative loads have to be emulated
  faithfully.
- **Page size:** Windows images assume 4 KB pages. On 16 KB-page kernels,
  run inside a 4 KB-page microVM (as Asahi Linux does for x86 games with
  muvm + FEX), or teach the loader to handle sections that don't fill whole
  host pages.
- **Speed:** translating our own Rust code (HLE, graphics translation) costs
  performance.

**Stage 2: native ARM64 Hematite with embedded FEX** (after Direct3D 11 →
Vulkan works, when host-side performance matters). Hematite is built for
aarch64 and hands only *title* code to FEX's core library (FEXCore):

- Calls from the title into the import table leave the translator and run our
  Rust code natively, so graphics, the CRT and the kernel run at full speed.
  It's the same idea as Windows' ARM64EC and Wine's FEX integration.
- Work involved:
  - a calling-convention bridge from the emulated x64 register state to our
    functions and back;
  - translator state per guest thread, with GS set in the emulated context;
  - whatever FEXCore needs to be embeddable this way.
- Planned as `--features arm64-fex`, with x86-64 staying the default build.

**Why FEX rather than Box64 for stage 2:** FEXCore is already a separate
library, and FEX is the translator Asahi Linux and Wine's ARM work build on.
Box64 is designed as a standalone program. It stays a supported way to run the
whole x86-64 build in stage 1, and it's especially fast on low-end devices
like the Pi.

**How we carry FEX (no hard fork):**

- FEX is a **git submodule pinned to an upstream commit** (planned
  `third_party/fex`).
- Our changes live as a **small patch series** (planned `patches/fex/*.patch`),
  applied at build time on top of the pinned commit.
- Patches that make sense upstream are **sent to FEX**, so the series shrinks
  over time.
- The pin is **bumped deliberately**, every few weeks or when we need a fix,
  and only with the test suite passing on ARM.

This gives us a build we control without re-merging FEX's constant upstream
changes. If we ever need something upstream won't accept, the patch series
already is our fork.

**Distribution:** prebuilt releases from GitHub Actions for **x86-64 and
ARM64**. GitHub offers native ARM64 runners for public repositories, so
nothing needs cross-compiling. Packaging: a tarball first, then Flatpak and/or
AppImage. FEX and Box64 are MIT-licensed, so their notices ship alongside
Hematite's GPL license. The ARM64 build must handle 16 KB-page kernels
(Asahi): it either detects them and launches through muvm, or the loader
supports 16 KB pages directly.

**Keeping the door open now:** every call from a title into Hematite goes
through the import table or trap stubs, which is exactly the boundary Stage 2
needs. New features must keep it that way. Titles must never be handed raw
pointers to Rust code by any other route without that route going through the
same mechanism.

**Test devices available to the project:**

| Device | OS | Pages | Notes |
|---|---|---|---|
| Apple M2 | Asahi Linux (Void) | 16 KB | Needs a 4 KB microVM (muvm) or loader support for 16 KB pages |
| Raspberry Pi 500 (Cortex-A76) | Void Linux | 4 KB or 16 KB, depending on the kernel build (check `getconf PAGESIZE`) | Slowest; good for finding performance cliffs |
| Snapdragon X2 Elite laptop | Windows 11 | 4 KB under WSL2 | Easiest first test: ARM64 Linux in WSL2 with FEX; GPU access is limited there |

## Non-goals

- Writing our own CPU emulator or recompiler. ARM64 hosts go through FEX-Emu
  or Box64 (see above); other architectures are out of scope.
- Running anything without the user supplying it legally.
- Desktop-Windows features console titles don't use (GDI, the registry beyond
  what titles read, installers).
