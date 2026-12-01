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
- **Packages:** `.appx`/`.msix`, bundles, unpacked folders, manifest
  metadata and tile artwork.
- **Desktop app:**
  - library with compatibility scores and play history;
  - title pages with an import inspector;
  - live console with missing-function reports;
  - themes and accent colors.
- **Tests:** a freestanding loader test, C-runtime stand-ins (mingw stdio and
  msvcrt printf), packaged-title runs and printf unit tests.

## Next: homebrew that opens a window and draws

The first truly "Xbox" milestone: a UWP homebrew app opens a window, clears
it with Direct3D 11 and reads a controller.

1. **Real target list.** Inspect a real open-source UWP homebrew package
   (for example RetroArch's UWP build) and a Visual Studio "DirectX 11 App
   (UWP)" template build. Their missing imports set the order of the steps
   below.
2. **Structured exception handling.** Implement `RtlUnwindEx`,
   `RtlLookupFunctionEntry` and `__C_specific_handler`, plus C++ exceptions
   (`_CxxThrowException`, `__CxxFrameHandler4`). MSVC-built code relies on
   these, even if only for `std::` containers.
3. **Package DLLs.** Load DLLs shipped inside the package (and the VC++
   runtime pieces they expect) through the same loader, with proper module
   handles and exports.
4. **Virtual file system.** Map the package install folder (read-only),
   local app data, temp and `C:` paths onto host folders.
5. **WinRT core.** `RoInitialize`, `RoGetActivationFactory`, `HSTRING`
   and `IInspectable`/COM basics in Rust, then the classes the app model needs.
6. **UWP app model.** `CoreApplication::Run` with `IFrameworkView`, plus
   `CoreWindow` backed by a real Linux window (winit) and its event loop
   (activation, size, visibility, suspend/resume).
7. **Direct3D 11 to Vulkan.** Device, swap chain and render-target clear
   first, then buffers, textures, shaders (DXBC to SPIR-V) and draw calls.
   DXVK's design (zlib-licensed) is the reference to learn from.
8. **Input.** `Windows.Gaming.Input.Gamepad` mapped to Linux gamepads
   (evdev/SDL), plus keyboard and mouse through CoreWindow events.
9. **Audio.** XAudio2 and/or WASAPI to PipeWire.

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

## Non-goals

- CPU emulation or non-x86-64 hosts.
- Running anything without the user supplying it legally.
- Desktop-Windows features console titles don't use (GDI, the registry beyond
  what titles read, installers).
