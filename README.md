# Hematite

A Linux-native, open-source Xbox One runtime, written in Rust.

> Early development. Hematite runs small homebrew test programs (C runtime,
> threads, files), not games yet.

## How it works

Xbox One titles are x86-64 PE executables running on a trimmed-down Windows
kernel. The CPU is ordinary x86-64, so Hematite does **not** emulate a CPU. It:

1. parses the executable (`hematite-pe`),
2. maps it into a Linux process, applies relocations and points its imports at
   native Rust implementations of the Xbox system DLLs (`hematite-loader`,
   `hematite-kernel`),
3. runs it directly on a thread whose GS segment points at a Windows-style TEB.

Implemented so far: the core of `kernelx`/`kernel32` (memory, heaps, threads,
events, mutexes, semaphores, critical sections, TLS, files, modules) and the
C runtime (`msvcrt`, `ucrtbase`, `api-ms-win-crt-*`: startup, stdio,
printf-family formatting, strings, math). Graphics (D3D11.X / D3D12.X →
Vulkan), the UWP app model, audio and input come next.

| Crate | Purpose |
|---|---|
| `hematite-pe` | Dependency-free, bounds-checked PE32+ parser |
| `hematite-loader` | Maps, relocates and links images; guest threads and TEB/PEB |
| `hematite-kernel` | HLE of `kernelx` / `kernel32` / `api-ms-win-core-*` exports |
| `hematite-package` | Opens `.appx`/`.msix` packages and bundles, reads `AppxManifest.xml`, scans folders |
| `hematite-cli` | The `hematite` command |
| `hematite-gui` | Desktop app (egui): library, launcher, log, inspector, settings |

## Building

```sh
cargo build
```

The test programs need mingw-w64 and zip (`sudo dnf install mingw64-gcc zip`).
`cargo test` builds them automatically:

```sh
cargo test
```

## Usage

```sh
hematite inspect path/to/title.exe        # headers, sections, imports (+ = implemented)
hematite run     path/to/title.exe
hematite run     path/to/package.appx      # .appx/.msix/bundles, extracted to ~/.cache/hematite
hematite run     path/to/unpacked-package/ # reads Executable= from AppxManifest.xml
```

`HEMATITE_FORCE_RELOCATE=1` loads the image away from its preferred base.

### Desktop app

```sh
cargo run -p hematite-gui
```

Add a library folder, pick a title and press Run. Each title runs in its own
child process, so a crashing title never takes the app down. The Inspector tab
shows which system functions a title needs and which Hematite already
implements; the Log tab shows output and any missing functions hit at runtime.
Settings and play history live in `~/.config/hematite/`.

Packages show their own tile artwork. Drop a folder onto the window to add it
to the library, or a package/`.exe` to open it. Shortcuts: <kbd>Ctrl</kbd>+<kbd>F</kbd>
search, <kbd>F5</kbd> rescan, <kbd>Enter</kbd> play the open title,
<kbd>Esc</kbd> back to the library, <kbd>Ctrl</kbd>+<kbd>L</kbd> console,
<kbd>Ctrl</kbd>+<kbd>,</kbd> settings. Right-click a title for more actions.

For automated UI checks, `HEMATITE_GUI_SCREENSHOT=out.ppm` (with optional
`HEMATITE_GUI_PAGE`, `HEMATITE_GUI_SELECT`, `HEMATITE_GUI_AUTORUN=1`) saves a
screenshot and exits.

## Legal

Hematite contains no Microsoft code, SDK headers, keys or firmware, and never
will. It runs software you have the right to run: your own homebrew, or
content you dumped from your own console. Pull requests containing copyrighted
or leaked material will be rejected.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

The desktop app bundles the [Inter](https://github.com/rsms/inter) typeface,
licensed under the SIL Open Font License 1.1
([crates/hematite-gui/assets/fonts/Inter-OFL.txt](crates/hematite-gui/assets/fonts/Inter-OFL.txt)).
