<p align="center">
  <img src="docs/images/logo.svg" alt="Hematite logo" width="112">
</p>

<h1 align="center">Hematite</h1>

<p align="center">
  <strong>An open-source Xbox One runtime for Linux, written in Rust.</strong>
</p>

<p align="center">
  <a href="https://github.com/Belligerently/hematite/actions/workflows/ci.yml"><img src="https://github.com/Belligerently/hematite/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/Belligerently/hematite/releases/latest"><img src="https://img.shields.io/github/v/release/Belligerently/hematite?label=release" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/status-pre--alpha-orange" alt="Status: pre-alpha">
</p>

<p align="center">
  <img src="docs/images/screenshot-retroarch-menu.png" alt="RetroArch's Xbox UWP build showing its main menu through its Direct3D 11 renderer, running on Linux under Hematite" width="80%">
  <br>
  <sub>RetroArch's Xbox/UWP build running on Linux: its own window, menu, keyboard, mouse, gamepads and sound, all through Hematite.</sub>
</p>

<p align="center">
  <img src="docs/images/screenshot-games.png" alt="Three games running in RetroArch's cores under Hematite: Mr.Boom's title screen, Anarch's 3D first-person view and a game of 2048" width="100%">
  <br>
  <sub>Games in RetroArch's libretro cores, at full speed with sound: Mr.Boom (MIT), Anarch (CC0) and 2048 (public domain).</sub>
</p>

<p align="center">
  <img src="docs/images/screenshot-library-dark.png" alt="Hematite's library with Hello Homebrew and RetroArch" width="49%">
  <img src="docs/images/screenshot-title-page.png" alt="RetroArch's title page: compatibility, play history and title settings" width="49%">
</p>

---

Hematite runs Xbox One homebrew natively on Linux. The Xbox One's CPU is an
ordinary x86-64 chip, so instead of emulating a CPU, Hematite loads a title
straight into a Linux process and re-implements the system libraries it calls
(the kernel, the C and C++ runtimes, WinRT, the UWP app model, Direct3D 11,
audio, input and networking) in Rust.

It's built Linux-first and open source from day one, with a desktop app that
shows exactly what each title needs and what's still missing.

> [!IMPORTANT]
> **Hematite is pre-alpha.** It runs test programs and real homebrew:
> RetroArch's Xbox build runs its menu and its cores on its own Direct3D 11
> renderer, with sound, keyboard, mouse and gamepads. Playing games through
> those cores is being tested now, and retail games aren't supported.
> See the [roadmap](docs/ROADMAP.md).

## Features

- **Native execution.** No CPU emulation: titles run directly on your
  processor.
- **Homebrew packages as-is.** Open `.appx`/`.msix` packages and bundles,
  unpacked package folders or plain `.exe` files.
- **A real desktop app.**
  - A library with each package's own artwork.
  - Compatibility scores, play history and per-title details.
  - A live console, themes and accent colors.
- **Transparent compatibility.** Every title page lists the system functions
  it imports and which ones Hematite implements, and runs report any missing
  function they hit.
- **Graphics, sound and controllers.** Direct3D 11 on Vulkan, with shaders
  translated to SPIR-V; GL ES for titles that ship ANGLE; XAudio2 through
  PipeWire; XInput on Linux gamepads.
- **Windows behavior where it matters.** Threads and synchronization, files,
  memory-mapped files and structured exception handling (C++ exceptions
  included), plus the C runtime, `HSTRING` and more: over 400 system
  functions so far.
- **Clean-room and GPL.** No Microsoft code, SDKs, keys or firmware, ever.

## Status

| Area | State |
|---|---|
| Loading and running Windows x64 programs | ✅ Working |
| Threads, synchronization, files, memory mapping | ✅ Working |
| C runtime, structured exceptions, GCC and MSVC C++ exceptions (FH3 and FH4) | ✅ Working |
| `.appx` / `.msix` packages, desktop app | ✅ Working |
| WinRT core, C++/CX runtime, WinRT classes (app data, package, device info) | 🚧 In progress |
| UWP app model (`CoreApplication`, windows) | ✅ Working |
| GL ES graphics (titles that ship ANGLE) | ✅ Working |
| Keyboard, mouse and gamepad input, XAudio2 audio, networking (Winsock) | ✅ Working |
| Direct3D 11 → Vulkan (vertex, pixel and geometry shaders; swap chains) | ✅ Working (first version) |
| Loading emulator cores and games | ⏳ Next |
| Retail games | 🔬 Research |

Real-world progress is tracked per title. RetroArch's UWP build runs as an
Xbox on its Direct3D 11 renderer (or on GL ES as a Windows PC), takes
keyboard, mouse and gamepad input and plays audio, with 461 of its 463
imports answered by Hematite; only Direct3D 12 is left. It loads and runs
its libretro cores: 153 of the 184 it ships have every import covered, and
games such as Mr.Boom, Rick Dangerous and Cave Story start (see
[docs/compatibility/retroarch-uwp.md](docs/compatibility/retroarch-uwp.md)).

## Getting Hematite

**Download** the latest x86-64 Linux build from
[Releases](https://github.com/Belligerently/hematite/releases/latest). It
needs glibc 2.39 or newer (Ubuntu 24.04, Fedora 40, Debian 13 or later).
Direct3D titles need a GPU with Vulkan 1.3. The download includes vkd3d's
HLSL compiler (in `dlls/`) for titles that compile shaders while running,
as RetroArch does; builds from source need it installed (Fedora:
`sudo dnf install mingw64-vkd3d`).

```sh
tar xf hematite-*-linux-x86_64.tar.gz
cd hematite-*-linux-x86_64
./hematite-gui
```

From then on the app tells you when a new release is out and can update
itself in place (*Settings → Updates*).

**Or build from source** with a recent Rust toolchain:

```sh
cargo build --release
./target/release/hematite-gui
```

The [developer guide](DEVELOPER.md) has the full setup, including the test
toolchain.

## Quick start

1. Open Hematite and click **Add folder**, or drop a folder, an `.appx` or an
   `.exe` onto the window.
2. Pick a title to see its compatibility and the functions it uses. Its
   **Title settings** let you run it as an Xbox One or a Windows PC, or mute
   it.
3. Press **Play**. Output and any missing functions appear in the **Console**.

<p align="center">
  <img src="docs/images/screenshot-library-light.png" alt="The library in list view with the light theme" width="60%">
</p>

| Shortcut | Action |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Search the library |
| <kbd>F5</kbd> | Rescan library folders |
| <kbd>Enter</kbd> | Play the open title |
| <kbd>Esc</kbd> | Back to the library |
| <kbd>Ctrl</kbd>+<kbd>L</kbd> | Console |
| <kbd>Ctrl</kbd>+<kbd>,</kbd> | Settings |

There's also a command line: `hematite inspect <title>` and
`hematite run <title>`.

## FAQ

**Can it run my games?**
Not yet. Graphics (Direct3D 11 and GL ES), audio and controllers work, and
RetroArch runs its menu and loads its emulator cores, but games through
them are still being tested.
Homebrew comes first; retail games are a later research track.

**Do I need an Xbox?**
No. Homebrew packages are not encrypted, so Hematite reads them directly.

**Is this legal?**
Hematite contains no Microsoft code, keys or firmware, and is developed
clean-room from public documentation and observed behavior. It never uses
leaked SDKs. You supply the software you run: homebrew, or content dumped from
your own console. See the
[clean-room policy](CONTRIBUTING.md#clean-room-policy).

**How is this different from Wine?**
Wine targets desktop Windows broadly. Hematite targets what Xbox One titles
use (the UWP app model, Xbox-specific APIs, a single GPU family) and is
written from scratch in Rust, with a console-style library app.

**Does it run on ARM?**
Not yet. ARM64 is planned on top of FEX-Emu
([roadmap](docs/ROADMAP.md#arm64-hosts-planned-via-fex-emu-or-box64)).

**Is it safe to run anything with it?**
Hematite is **not a sandbox**. Titles run as native code with your user's
permissions, just as programs do under Wine. Only run software you trust.

## Contributing

Contributions are welcome, from compatibility reports to new system
functions.

| Document | What's in it |
|---|---|
| [CONTRIBUTING.md](CONTRIBUTING.md) | Ways to help, the clean-room policy, pull requests |
| [DEVELOPER.md](DEVELOPER.md) | Setup, building, tests, debugging, adding functions, releases |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | How loading, threads, exceptions, the kernel and the CRT work |
| [docs/ROADMAP.md](docs/ROADMAP.md) | What's done and what's next |
| [docs/compatibility/](docs/compatibility/) | Per-title findings |

## License

Hematite is licensed under the [GNU General Public License v3.0 or later](LICENSE).

The desktop app bundles the [Inter](https://github.com/rsms/inter) typeface,
licensed under the SIL Open Font License 1.1
([crates/hematite-gui/assets/fonts/Inter-OFL.txt](crates/hematite-gui/assets/fonts/Inter-OFL.txt)).

Xbox and Xbox One are trademarks of Microsoft. Hematite is not affiliated with
or endorsed by Microsoft.
