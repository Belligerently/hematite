# Developer guide

Everything you need to work on Hematite's code: setup, building, testing,
debugging, how to add the system functions titles need, and how releases
are made. Before contributing, also read [CONTRIBUTING.md](CONTRIBUTING.md)
for the clean-room policy and how pull requests work.

- [Setup](#setup)
- [Building and running](#building-and-running)
- [Tests](#tests)
- [Project layout](#project-layout)
- [Adding a system function](#adding-a-system-function)
- [Debugging](#debugging)
- [Code style](#code-style)
- [CI](#ci)
- [Versioning and releases](#versioning-and-releases)
- [Platform notes](#platform-notes)

## Setup

You need x86-64 Linux, a recent stable Rust toolchain with rustfmt and
clippy, and mingw-w64 (C and C++), Clang, lld and `zip` for the Windows test
programs. Clang and lld build the Microsoft-ABI test against mingw's import
libraries; no Microsoft SDK is involved.

```sh
# Fedora
sudo dnf install cargo rust rustfmt clippy mingw64-gcc mingw64-gcc-c++ clang lld zip
# Debian / Ubuntu
sudo apt install cargo rustc rustfmt rust-clippy gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 clang lld zip
```

## Building and running

```sh
cargo build                       # debug build of everything
cargo build --release             # optimized

cargo run -p hematite-gui         # the desktop app
cargo run -p hematite-cli -- inspect path/to/title.appx
cargo run -p hematite-cli -- run     path/to/title.appx
```

`hematite inspect` prints headers, sections and every import, with `+`
marking the ones Hematite implements. `hematite run` loads and runs a title
until it exits or calls something missing. Both accept `.appx`/`.msix`
packages, bundles, unpacked package folders and bare `.exe` files.

Where things live at runtime:

| Path | What |
|---|---|
| `~/.config/hematite/settings.toml` | App settings |
| `~/.config/hematite/history.toml` | Play history |
| `~/.config/hematite/titles.toml` | Per-title settings (Run as, Mute, extra environment) |
| `~/.cache/hematite/packages/` | Extracted package files (safe to delete) |
| `~/.local/share/hematite/appdata/<identity>/` | Each title's app data (`LocalState`, `RoamingState`, `TempState`, `LocalCache`): saves and settings, so don't delete it casually |

`XDG_CONFIG_HOME`, `XDG_CACHE_HOME` and `XDG_DATA_HOME` move them, which is
handy for throwaway test setups.

## Tests

```sh
cargo test
```

This runs the unit tests and the end-to-end tests in
`crates/hematite-cli/tests/homebrew.rs`. The end-to-end tests first build the
Windows test programs in `tests/homebrew/` with mingw (via `make`), then run
them through Hematite:

| Program | Covers |
|---|---|
| `hello/hello.exe` | Freestanding loader test importing `kernelx.dll`, at its preferred address and relocated; also packed as `HelloHomebrew.appx` with artwork |
| `hello/trap.exe` | Calling an import that doesn't exist is reported by name |
| `crt/crt.exe`, `crt/crt-msvcrt.exe` | C runtime: printf (mingw and msvcrt paths), heap, files, threads, TLS, locks, events |
| `crt/sys.exe` | Startup-time kernel/CRT: condition variables, InitOnce, SLists, FindFirstFile, file mappings, time, sscanf, strtok, strftime |
| `eh/eh.exe` | C++ exceptions through Windows SEH: unwinding, destructors, rethrow, threads |
| `eh/unhandled.exe` | Unhandled exceptions reach the filter and set the exit code |
| `msvc-eh/msvc-eh.exe` | C++ exceptions through the Microsoft ABI (built with Clang + lld-link): base-class matching, catch by value/reference/pointer, rethrow, throwing from and inside catch blocks, object lifetimes, threads |
| `msvc-eh/stl.exe` | The C++ library runtime as MSVC code calls it: `std::_X*` exceptions caught by base class, `exception_ptr` copies and rethrow, Concurrency chores and context callbacks, the "C" locale and `ctype<char>`, a `streambuf` with an `ostream` (width, fill, `boolalpha`, hex) and an `istream` reading doubles |
| `msvc-eh/cx.exe` | The C++/CX runtime as `/ZW` code calls it: WinRT exceptions raised and caught, HRESULT translation, `Heap::Allocate` with control blocks, activation failures, `Rect` properties |
| `net/system.exe` | `GetAdaptersAddresses` (loopback found, IPv6 filter) and `GetBestInterfaceEx`; SIDs, `GetSecurityInfo`/`SetEntriesInAclW`/`SetSecurityInfo` as RetroArch uses them; the free-threaded marshaler |
| `net/net.exe` | Winsock over loopback: TCP and UDP, non-blocking I/O, `WSAPoll`/`select`, options, name resolution, errors, IPv6 |
| `audio/audio.exe` | XAudio2: engine and voices, buffer callbacks, resampling 44.1 to 48 kHz, voice state (run silently with `HEMATITE_AUDIO=off`) |
| `d3d11/d3d11.exe` | Direct3D 11 on Vulkan (needs a Vulkan 1.3 GPU, otherwise it skips): clears and readback, copies, then real draws through a composition swap chain with shaders compiled from HLSL: a triangle, a dynamic indexed quad, a textured quad with a sampler and constant buffer, geometry-shader sprites; pixels checked |
| `d3d11/window.exe` | A demo for looking at: a textured quad moving in a window for 3 s, presented with vsync |
| `dll/main.exe` | Guest DLLs: imported functions and data, ordinals, forwarders, `DllMain`, thread attach, `LoadLibrary`/`GetProcAddress`, C++ exceptions thrown from a DLL |

Test programs print `ok`/`FAIL` lines and end with `all checks passed`. Run
one by hand with `make -C tests/homebrew/crt` and then
`target/debug/hematite run tests/homebrew/crt/build/sys.exe`.

## Project layout

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how the pieces fit
together and [docs/ROADMAP.md](docs/ROADMAP.md) for what's next.

| Path | What lives there |
|---|---|
| `crates/hematite-pe` | PE32+ parser |
| `crates/hematite-loader` | Mapping, relocation, import linking, module registry, guest threads |
| `crates/hematite-kernel` | Implementations of system DLL exports |
| `crates/hematite-package` | `.appx`/`.msix` packages, manifests, artwork, library scanning |
| `crates/hematite-cli` | `hematite` command and end-to-end tests |
| `crates/hematite-gui` | Desktop app |
| `build-support/version.rs` | Stamps the build version into the binaries |
| `build-support/bundle-vkd3d.sh` | Copies vkd3d's Windows DLLs (from Fedora's MinGW packages, in a container) into a release archive's `dlls/` |
| `tools/` | Maintenance scripts (logo geometry and assets) |
| `tests/homebrew` | Windows test programs built from source with mingw |
| `docs/compatibility` | Per-title findings (e.g. RetroArch) |
| `docs/releases` | Release notes, one file per version |

## Adding a system function

Most work on Hematite is implementing functions titles import. The loop is:

1. **Find what's missing.** Run the title (or a test program) and read the
   report, or inspect it:
   ```sh
   hematite inspect path/to/title.appx      # unmarked imports are missing
   hematite run path/to/title.appx          # stops at the first missing call
   ```
2. **Pick the module.** Implementations live in
   `crates/hematite-kernel/src/`:

   | Area | File |
   |---|---|
   | Console, heap, virtual memory, process exit | `kernel32.rs` |
   | Handles, events, mutexes, semaphores, threads, waits, critical sections, condition variables, InitOnce, SLists, TLS | `sync.rs` |
   | `CreateFile` family, find files, directories, file mappings | `files.rs` |
   | Modules, `VirtualQuery`/`VirtualProtect`, code pages, process info, environment | `process.rs` |
   | Time conversion, version, power and memory status, small odds and ends | `system.rs` |
   | Structured exception handling (`RaiseException`, `RtlUnwindEx`...) | `seh.rs` |
   | WinRT core (`HSTRING`, `RoInitialize`, errors) | `winrt.rs` |
   | C++/CX runtime (`vccorlib140`: `ref new`, `Platform::Exception`, activation) | `cx.rs` |
   | Host COM/WinRT objects and the class registry | `com.rs` |
   | `ApplicationData`, `Package`, `StorageFolder` | `storage.rs` |
   | `AnalyticsInfo` (device family), `GlobalizationPreferences` | `sysinfo.rs` |
   | UWP app model: `CoreApplication`, views, `CoreWindow`, dispatcher, display info | `appmodel.rs` |
   | The host window behind `CoreWindow` (winit) | `window.rs` |
   | `IAsyncAction`, string collections | `asyncop.rs`, `collections.rs` |
   | Keyboard mapping, gamepads (evdev), XInput | `keys.rs`, `gamepad.rs`, `input.rs` |
   | GL ES and EGL on the host (for ANGLE), generated wrappers | `gles.rs`, `gles_gen.rs` (`tools/gen_gles.py`) |
   | DXGI factory (no adapters yet) | `graphics.rs` |
   | Functions MinGW-built DLLs (libretro cores) import: classic `msvcrt.dll` files and paths, waitable timers, volumes, `CryptGenRandom` | `crt/posix.rs`, `compat.rs` |
| Direct3D 11 on Vulkan: device and resources, context and draws, DXGI, DXBC → SPIR-V, HLSL via vkd3d | `d3d11/` (`mod.rs`, `context.rs`, `dxgi.rs`, `dxbc.rs`, `spirv.rs`, `compiler.rs`), `vk.rs`, `unk.rs` (classic COM objects) |
   | XAudio2: voices, mixer thread, PulseAudio/PipeWire output | `audio.rs` |
   | Winsock (`ws2_32`) on Linux sockets | `net.rs` |
   | Network adapters (`iphlpapi`) | `iphlp.rs` |
   | SIDs and ACLs (`advapi32`, `api-ms-win-security-*`) | `security.rs` |
   | MSVC C++ exceptions (`_CxxThrowException`, `__CxxFrameHandler3`) | `cxx.rs` |
   | C++ standard library runtime (`msvcp140`): threads, exceptions and `exception_ptr`, Concurrency (PPL), streams and locales | `stl.rs`, `stlexc.rs`, `ppl.rs`, `iostream.rs` |
   | C runtime (`msvcrt`, `ucrtbase`, `api-ms-win-crt-*`, `vcruntime140*`) | `crt/` |

   DLL names are grouped into families in `hematite-kernel/src/lib.rs`
   (`dll_family`). For example, `kernelx.dll`, `kernel32.dll`,
   `kernelbase.dll`, `ntdll.dll` and `api-ms-win-core-*` share one
   implementation. Add a new family (and module) when a new DLL appears, such
   as `d3d11_x`.
3. **Write it.** Every export is a plain Rust function using the Windows x64
   calling convention:
   ```rust
   /// What it does, and any deliberate deviation from Windows.
   extern "win64" fn GetTickCount64() -> u64 {
       sys::monotonic_ns() / 1_000_000
   }
   ```
   - Use `extern "win64"`, or `unsafe extern "win64"` when it dereferences
     guest pointers.
   - Match Windows types exactly: `BOOL` is `i32`, `DWORD` is `u32`, `long`
     is **32-bit**, and handles and pointers are `usize`.
   - Report failures the Windows way: return the documented failure value and
     call `set_error(ERROR_...)`.
   - Guest pointers are trusted the way Windows trusts them (a bad pointer
     crashes the title, as on hardware). But never let guest input crash
     *Hematite* outside guest-owned memory, for example by indexing host
     tables with guest-controlled values.
   - Variadic C functions (`printf` style) need an entry thunk; see
     `crt/variadic.rs`. Functions that need their caller's register state use
     the capturing thunks in `seh.rs`.
   - Data exports (variables like `_commode`) return the variable's address.
4. **Register it** in the module's `resolve` table (the `table!(...)` list).
5. **Test it.** Add unit tests for pure logic (see `crt/format.rs`,
   `crt/scanf.rs` and `winrt.rs`). For behavior, extend a program in
   `tests/homebrew/` (or add one) and an end-to-end test.

Stubs are fine when a function genuinely doesn't matter yet. Make them return
a plausible success value and leave a comment explaining why.

## Debugging

| Variable | Effect |
|---|---|
| (CLI) `hematite run <title> -- args` | Pass arguments to the title |
| `HEMATITE_FORCE_RELOCATE=1` | Load the image away from its preferred base, to exercise relocation |
| `HEMATITE_TRACE_SEH=1` | Trace exception dispatch and unwinding frame by frame |
| `HEMATITE_TRACE_WINRT=1` | Log WinRT activations, `QueryInterface` calls, `RunAsync` and async completions |
| `HEMATITE_DEVICE_FAMILY=Windows.Desktop` | Tell the title it runs on a Windows PC (default: Xbox); `run --desktop` and the title settings set it |
| `HEMATITE_D3D11=0` | Turn off Direct3D 11 (titles then see a PC without Direct3D) |
| `HEMATITE_D3D11_STATS=1` | Every 120 frames: the frame rate over them, and Vulkan submissions, render passes and other operations per frame |
| `HEMATITE_DUMP_SHADERS=1` | Write each D3D11 shader's DXBC and translated SPIR-V to `hematite-shader-N.{dxbc,spv}` |
| `HEMATITE_DLL_PATH=dir:dir` | More folders to search for guest DLLs (after the title's folder; then the `dlls` folder beside Hematite's binaries, then mingw-w64's runtime folder) |
| `HEMATITE_USB_DRIVE=/path` | The folder titles see as the USB drive `E:\\` (default `~/.local/share/hematite/usb`; the desktop app passes its setting) |
| `HEMATITE_AUDIO=off` | Mix audio silently (no audio server needed); `run --mute` sets it |
| `HEMATITE_AUDIO_TRACE=1` | Once a second: how much audio played from an empty queue (a title that can't keep up, or stalls), queue lengths, buffers submitted and finished |
| `HEMATITE_SCREENSHOT=frame.ppm` | Save a GL title's frame 3 s after its first (`HEMATITE_SCREENSHOT_MS` to change), and print the frame rate |
| `HEMATITE_INPUT="2500:Down,3000:click=600;330"` | Play input after the window opens (ms): key names, `move=x;y`, `click=x;y`, `wheel=n` (DIPs) |
| `HEMATITE_GUI_SCREENSHOT=out.ppm` | Render a GUI page, save a screenshot and exit |
| `HEMATITE_GUI_PAGE=library\|title\|console\|settings` | Page for the screenshot |
| `HEMATITE_GUI_SELECT=<name>` | Select the first title whose name contains this |
| `HEMATITE_GUI_AUTORUN=1` | Run the selected title and wait for it before the screenshot |
| `HEMATITE_GUI_UPDATE=install\|progress\|restart` | With `HEMATITE_UPDATE_URL`: press *Update now*, then shoot when it's installed or partway through the download, or press *Restart now* and let the restarted program shoot |
| `HEMATITE_UPDATE_URL=url` | Check this URL (GitHub release JSON) for updates instead of the latest GitHub release |
| `HEMATITE_RELEASE=1` | Build-time: stamp a plain release version |
| `HEMATITE_PREBUILT=1` | Build-time: a CI build the app may update in place (release builds are too) |

**Guest crashes.** A guest `abort()` prints a backtrace of image-relative
addresses. Turn them into function names (when the title has symbols) with:

```sh
x86_64-w64-mingw32-addr2line -f -C -e title.exe 0x<address>
```

**Missing functions.** The loader reports
`guest called unimplemented import dll!Name` and exits with code 70. The GUI
shows these on the title page and in the console.

**README screenshots** are made with the screenshot variables above, from a
throwaway config whose library holds only the test packages and open-source
homebrew (Hello Homebrew and RetroArch, GPL-3.0); never commercial games or
their artwork. Run them inside gamescope for a fixed window size whatever
your window manager does:

```sh
gamescope -W 1280 -H 800 -w 1280 -h 800 -- env XDG_CONFIG_HOME=/tmp/hm-shots \
  HEMATITE_GUI_SCREENSHOT=shot.ppm HEMATITE_GUI_PAGE=library target/release/hematite-gui
magick shot.ppm -strip docs/images/screenshot-library-dark.png
```

The RetroArch menu shot uses `HEMATITE_SCREENSHOT` (a title's own frame) the
same way, at 1280x720 with `hematite run --desktop`.

**The logo** lives in `docs/images/logo.svg`: a circle split into four pieces
by a perfectly symmetric H, built from circle arcs and smooth curves. It was
generated from the original artwork by `tools/geometric_logo.py <art.png>
<out.svg>`, which fits an exact circle and averages the four mirrored copies of
each gap curve. After changing the SVG, run `tools/logo_assets.sh` to render the
PNGs, the window icon (`crates/hematite-gui/assets/logo-icon.png`) and the
accent-tintable mask the app draws (`assets/logo-mask.png`).

## Code style

- `cargo fmt` (settings in `rustfmt.toml`: 120-column lines).
- Every source file starts with `// SPDX-License-Identifier: GPL-3.0-or-later`.
- Module docs (`//!`) explain *why* the code works the way it does,
  especially anything about Windows or Xbox behavior that isn't obvious.
- No new dependencies in `hematite-pe`, `hematite-loader` or
  `hematite-kernel` without discussion: they run inside the guest process and
  should stay small. The GUI can use well-maintained crates.
- Prefer clear, boring code over clever code.

## CI

`.github/workflows/ci.yml` runs on every push and pull request (Ubuntu 24.04
with mingw-w64):

- `cargo fmt --check`
- `cargo clippy --all-targets` with warnings as errors
- build, the full test suite, and a CLI smoke test

Run the same locally before opening a pull request:

```sh
cargo fmt --all
cargo clippy --all-targets
cargo test
```

## Versioning and releases

Hematite's versions are **release dates**, `YYYY.M.D` in New York time:
`2026.12.3` is the release of December 3rd, 2026. Months and days have no
leading zero, because Cargo versions don't allow one. Releases come at most
once a day, so the date is enough.

- The version lives once, in the workspace `Cargo.toml`
  (`[workspace.package] version`). Every crate inherits it. Between
  releases, `main` carries the next day's date.
- Builds stamp their full version at compile time:

  | Build | Version shown |
  |---|---|
  | Release (HEAD tagged `v<version>`, clean tree, or `HEMATITE_RELEASE=1`) | `2026.12.3` |
  | Any other build | `2026.12.4-dev+45f2ecf` |
  | With uncommitted changes | `2026.12.4-dev+45f2ecf.dirty` |

  `hematite --version`, the app sidebar and the first line of every console
  run show it.

**Daily releases.** `.github/workflows/daily-release.yml` is scheduled for
07:47 New York time every day, including across daylight-saving changes.
Its decisions live in `build-support/daily-release.sh`, which can be tried locally
(`build-support/daily-release.sh plan`; `HEMATITE_TODAY=2026-12-31` pretends
it's another day). It:

1. skips the day if `main` has nothing new since the last `v*` tag (its own
   "Start … development" commits don't count) or CI hasn't passed on `main`'s
   latest commit;
2. sets the version to today's date (`Cargo.toml`, `Cargo.lock`, and the
   notes file if one was started under another date), finishes
   `docs/releases/<version>.md` (drops an "(in progress)" mark, or writes the
   notes from the commit list when there's no file), commits "Release
   <version>" and prepares the next development version ("Start <date>
   development");
3. pushes those commits to a temporary branch and waits for `codecov/patch`
   on the exact commit that will become `main`;
4. advances `main` and creates `v<version>` in one push, then runs the release
   workflow on that tag. If coverage fails or `main` moves during the check,
   the workflow leaves the release tag and `main` alone.

Write `docs/releases/<next date>.md` as you go for notes better than a
commit list; a file under an earlier date is renamed to the release's date.
Run the workflow by hand (with *dry run*, the default) to preview the release
plan. If publishing fails after the tag is created, rerun the failed jobs to
retry publishing that tag.

**The release workflow** (`.github/workflows/release.yml`, also run by
pushing a `v*` tag by hand):
- checks the tag matches `Cargo.toml` and that the notes file exists;
- runs the tests and builds stripped binaries;
- publishes a GitHub release with an x86-64 Linux tarball (including vkd3d's
  DLLs in `dlls/`) and its SHA-256, the notes plus a build table: commit,
  build date, glibc baseline, Rust toolchain and checksum.

The app's updater (`crates/hematite-gui/src/update.rs`) reads this
release from the GitHub API: it shows the notes up to `## Build`, downloads
`hematite-<version>-linux-<arch>.tar.gz`, checks it against the `.sha256`
file and renames the archive's files (`dlls/` included) over the installed
ones. Keep those asset names and the archive layout, or older versions
can't update.

**CI builds.** After lint and tests pass on a push to `main`, CI's `publish`
job builds with `HEMATITE_PREBUILT=1` and replaces the files on the rolling
`ci-latest` pre-release: `hematite-ci-linux-x86_64.tar.gz` and its
`.sha256`. The release title carries the build's version
(`Hematite CI build 2026.12.4-dev+abc1234`) and the notes list recent
commits. The app's *Update from → CI builds* setting installs from there and
treats any other commit as newer, unless it's for an older version than the
running build. `HEMATITE_PREBUILT=1` marks a dev build as one the app may
replace; builds from source are updated with git instead.

## Platform notes

Hematite targets **x86-64 Linux**: guest code runs natively, so other
architectures need an x86-64 translator. ARM64 is planned on top of FEX-Emu
or Box64 (see the
[roadmap](docs/ROADMAP.md#arm64-hosts-planned-via-fex-emu-or-box64)). Keep
every call from a title into Hematite going through the import table or trap
stubs, so that boundary stays translator-friendly.
