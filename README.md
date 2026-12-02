# Hematite

[![CI](https://github.com/Belligerently/hematite/actions/workflows/ci.yml/badge.svg)](https://github.com/Belligerently/hematite/actions/workflows/ci.yml)

A Linux-native, open-source Xbox One runtime, written in Rust.

> **Pre-alpha.** Hematite runs small homebrew test programs (C runtime,
> threads, files), not games yet. Graphics, input and the UWP app model are
> next. See the [roadmap](docs/ROADMAP.md).

## What it is

Xbox One titles are x86-64 Windows executables running on a trimmed-down
Windows. Because the CPU is ordinary x86-64, Hematite doesn't emulate a CPU.
It loads the title into a Linux process, runs its code natively, and
reimplements the system libraries the title calls (kernel, C runtime and,
soon, WinRT and Direct3D) in Rust.

Today that makes Hematite something like a small, console-focused Wine. The
Xbox-specific layers (the UWP app model, Direct3D to Vulkan, controller input,
then Xbox-only APIs) are what the roadmap builds next. How it all fits
together is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Status

| Area | State |
|---|---|
| PE loading, relocation, imports, TLS | ✅ Working |
| Threads, events, mutexes, semaphores, critical sections, waits | ✅ Working |
| Files (`CreateFile`, C stdio), modules, memory, time | ✅ Working |
| C runtime (`msvcrt`, `ucrtbase`, `api-ms-win-crt-*`) | ✅ Core functions |
| `.appx` / `.msix` packages and bundles | ✅ Working |
| Desktop app (library, console, inspector, settings) | ✅ Working |
| Structured exceptions (SEH), GCC C++ exceptions | ✅ Working |
| MSVC C++ exceptions (`__CxxFrameHandler4`) | ⏳ Next |
| WinRT and UWP app model (CoreApplication, CoreWindow) | ⏳ Next |
| Direct3D 11 → Vulkan | ⏳ Next |
| Controller input, audio | ⏳ Planned |
| Direct3D 12, Xbox-only APIs, retail containers | 🔬 Research |

## Getting Hematite

Prebuilt x86-64 Linux binaries are attached to
[GitHub releases](https://github.com/Belligerently/hematite/releases).
Versions are dates (`YYYY.MM.N`, for example `2026.12.1`). Builds from source
between releases report themselves as `…-dev+<commit>`; run
`hematite --version` to see yours.

## Building

Requirements: x86-64 Linux and a recent stable Rust toolchain. The test
programs also need mingw-w64 and `zip`.

```sh
# Fedora
sudo dnf install cargo rust mingw64-gcc mingw64-gcc-c++ zip
# Debian / Ubuntu
sudo apt install cargo rustc gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 zip

cargo build --release
cargo test            # builds the Windows test programs too
```

## Usage

### Desktop app

```sh
cargo run --release -p hematite-gui
```

- **Add titles:** add a library folder, or drop folders, `.appx`/`.msix`
  packages or `.exe` files onto the window. Packages show their own artwork.
- **Run:** press **Play**. Each title runs in its own process, so a crash
  never takes the app down.
- **Title page:** shows compatibility (the share of system functions
  Hematite implements), play history and every function the title imports.
- **Console:** streams output and lists any missing functions a run hits.
  That list is how you find what to implement next.
- **Settings:** theme, accent color, interface size, library layout and debug
  options. Settings and play history live in `~/.config/hematite/`.

| Shortcut | Action |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Search the library |
| <kbd>F5</kbd> | Rescan library folders |
| <kbd>Enter</kbd> | Play the open title |
| <kbd>Esc</kbd> | Back to the library |
| <kbd>Ctrl</kbd>+<kbd>L</kbd> | Console |
| <kbd>Ctrl</kbd>+<kbd>,</kbd> | Settings |

Right-click a title for more actions.

For automated UI checks, `HEMATITE_GUI_SCREENSHOT=out.ppm` (with optional
`HEMATITE_GUI_PAGE`, `HEMATITE_GUI_SELECT` and `HEMATITE_GUI_AUTORUN=1`)
renders a page, saves a screenshot and exits.

### Command line

```sh
hematite inspect path/to/title.appx   # headers, sections, imports (+ = implemented)
hematite run     path/to/title.appx   # .appx/.msix/bundles, unpacked folders or .exe
```

Packages are extracted to `~/.cache/hematite/packages/`.
`HEMATITE_FORCE_RELOCATE=1` loads the image away from its preferred address,
to test relocation.

## Security

Hematite is **not a sandbox**. Titles run as native code with your user's
permissions, just as programs do under Wine. Only run software you trust.

## Legal

Hematite contains no Microsoft code, SDK material, keys or firmware, and never
will. It's developed clean-room from public documentation and from observing
software's behavior. It doesn't use leaked SDKs. It runs software you have the
right to run: homebrew, or content you dumped from your own console. See the
[clean-room policy](CONTRIBUTING.md#clean-room-policy).

Xbox and Xbox One are trademarks of Microsoft. Hematite is not affiliated with
or endorsed by Microsoft.

## Contributing

Contributions are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md),
which covers the clean-room rules, building and testing, and a step-by-step
guide to implementing the system functions titles need. To report how a title
behaves, use the *Compatibility report* issue template.

| Document | What's in it |
|---|---|
| [CONTRIBUTING.md](CONTRIBUTING.md) | Clean-room policy, building, adding functions, code style |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | How loading, threads, the kernel and the CRT work |
| [docs/ROADMAP.md](docs/ROADMAP.md) | What's done and the order of what's next |
| [docs/compatibility/](docs/compatibility/) | Per-title findings, e.g. [RetroArch UWP](docs/compatibility/retroarch-uwp.md) |

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

The desktop app bundles the [Inter](https://github.com/rsms/inter) typeface,
licensed under the SIL Open Font License 1.1
([crates/hematite-gui/assets/fonts/Inter-OFL.txt](crates/hematite-gui/assets/fonts/Inter-OFL.txt)).
