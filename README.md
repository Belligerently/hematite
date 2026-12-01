# Hematite

A Linux-native, open-source Xbox One runtime, written in Rust.

> Early development. Hematite runs tiny homebrew test programs, not games.

## How it works

Xbox One titles are x86-64 PE executables running on a trimmed-down Windows
kernel. The CPU is ordinary x86-64, so Hematite does **not** emulate a CPU. It:

1. parses the executable (`hematite-pe`),
2. maps it into a Linux process, applies relocations and points its imports at
   native Rust implementations of the Xbox system DLLs (`hematite-loader`,
   `hematite-kernel`),
3. runs it directly on a thread whose GS segment points at a Windows-style TEB.

Graphics (D3D11.X / D3D12.X → Vulkan), audio, input and the rest of the
system APIs come later.

| Crate | Purpose |
|---|---|
| `hematite-pe` | Dependency-free, bounds-checked PE32+ parser |
| `hematite-loader` | Maps, relocates and links images; guest threads and TEB/PEB |
| `hematite-kernel` | HLE of `kernelx` / `kernel32` / `api-ms-win-core-*` exports |
| `hematite-cli` | The `hematite` command |

## Building

```sh
cargo build
```

The homebrew test programs need mingw-w64 (`sudo dnf install mingw64-gcc`):

```sh
make -C tests/homebrew/hello
cargo test
```

## Usage

```sh
hematite inspect path/to/title.exe        # headers, sections, imports (+ = implemented)
hematite run     path/to/title.exe
hematite run     path/to/unpacked-package/ # reads Executable= from AppxManifest.xml
```

`HEMATITE_FORCE_RELOCATE=1` loads the image away from its preferred base.

## Legal

Hematite contains no Microsoft code, SDK headers, keys or firmware, and never
will. It runs software you have the right to run: your own homebrew, or
content you dumped from your own console. Pull requests containing copyrighted
or leaked material will be rejected.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
