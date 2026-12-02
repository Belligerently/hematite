# Contributing to Hematite

Thanks for helping. Hematite is a Linux-native Xbox One runtime written in
Rust, licensed GPL-3.0-or-later. This guide covers the rules that keep the
project legally safe, how to build and test, and how to add the system
functions titles need.

## Clean-room policy

Emulators survive by being unambiguously clean. These rules are not optional.

**Never contribute, link to or rely on:**

- Leaked material: the 2015 Xbox One SDK/XDK leak, leaked documentation,
  headers, samples, symbols or source code from any leak.
- Microsoft binaries: DLLs, executables, firmware, system update files,
  `Microsoft.VCLibs` packages or anything extracted from them.
- Keys, certificates or anything that decrypts retail content
  (CIK files, console keys, license blobs).
- Copyrighted game content: retail dumps, game files, screenshots of
  copyrighted assets used as test fixtures.
- Code whose license is incompatible with GPL-3.0-or-later.

**Allowed sources:**

- Microsoft's public documentation (Win32, UWP/WinRT, Direct3D, the PE/COFF
  specification, the x64 calling convention).
- Observing what real titles do: imports, calls, arguments and results. The
  `hematite inspect` output and the missing-function reports exist for this.
- Testing behavior on hardware you own (for example an Xbox One in Dev Mode,
  or a Windows PC).
- Open-source projects with GPL-compatible licenses, credited in the code
  (for example Wine (LGPL-2.1), DXVK and vkd3d-proton (zlib/LGPL), and
  mingw-w64 headers).
- Public talks, papers and articles.

**If you have ever read leaked Xbox SDK material**, do not work on the parts
of Hematite it covers (Xbox-specific kernel functions, Xbox Direct3D,
system services). Plenty of other areas need help.

Every pull request states where its information came from (see the PR
template). "Public Win32 docs" or "observed from title X calling Y" is
enough. When in doubt, ask in an issue before writing code.

### Game content and testing

Hematite runs software you have the right to run: homebrew you built or that
its authors distribute, and content you dumped from your own console.
Never commit game files, packages you didn't build, or dumps. The
`.gitignore` blocks common container and key formats; don't work around it.
Test programs in `tests/` are written for this project and built from source.

## Building and testing

Requirements: a recent stable Rust toolchain, plus mingw-w64 and `zip` for
the test programs.

```sh
# Fedora
sudo dnf install cargo rust rustfmt clippy mingw64-gcc mingw64-gcc-c++ zip
# Debian / Ubuntu
sudo apt install cargo rustc rustfmt rust-clippy gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 zip

cargo build
cargo test          # also builds the Windows test programs with mingw
cargo run -p hematite-gui
```

Hematite targets **x86-64 Linux** today. Guest code runs natively, so other
architectures need an x86-64 translator. ARM64 is planned on top of FEX-Emu or
Box64 (see [the roadmap](docs/ROADMAP.md#arm64-hosts-planned-via-fex-emu-or-box64)).
Keep calls from titles into Hematite going through the import table or trap
stubs, so that boundary stays translator-friendly.

Before opening a pull request:

```sh
cargo fmt --all
cargo clippy --all-targets
cargo test
```

CI (`.github/workflows/ci.yml`) runs the same checks on every push and pull
request, on Ubuntu 24.04 with mingw-w64. Warnings are errors there
(`RUSTFLAGS=-D warnings`), so fix clippy warnings rather than ignoring them.

## Project layout

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how the pieces fit
together and [docs/ROADMAP.md](docs/ROADMAP.md) for what's next.

| Path | What lives there |
|---|---|
| `crates/hematite-pe` | PE32+ parser |
| `crates/hematite-loader` | Mapping, relocation, import linking, guest threads |
| `crates/hematite-kernel` | Implementations of system DLL exports (kernel, CRT) |
| `crates/hematite-package` | `.appx`/`.msix` packages, manifests, library scanning |
| `crates/hematite-cli` | `hematite` command and end-to-end tests |
| `crates/hematite-gui` | Desktop app |
| `tests/homebrew` | Windows test programs built from source with mingw |

## Adding a system function

Most work on Hematite is implementing functions titles import. The loop is:

1. **Find what's missing.** Run the title (or a test program) and read the
   report, or inspect it:
   ```sh
   hematite inspect path/to/title.appx      # unmarked imports are missing
   hematite run path/to/title.appx          # stops at the first missing call
   ```
2. **Pick the module.** Implementations live in `crates/hematite-kernel/src/`:

   | Area | File |
   |---|---|
   | Console, heap, virtual memory, time, process exit | `kernel32.rs` |
   | Handles, events, mutexes, semaphores, threads, waits, critical sections, TLS | `sync.rs` |
   | `CreateFile` family | `files.rs` |
   | Modules, `VirtualQuery`/`VirtualProtect`, code pages, system info, environment | `process.rs` |
   | C runtime (`msvcrt`, `ucrtbase`, `api-ms-win-crt-*`, `vcruntime140*`) | `crt/` |

   DLL names are grouped into families in `hematite-kernel/src/lib.rs`
   (`dll_family`). `kernelx.dll`, `kernel32.dll`, `kernelbase.dll` and
   `api-ms-win-core-*` share one implementation. Add a new family (and
   module) when a new DLL appears, for example `d3d11_x`.
3. **Write it.** Every export is a plain Rust function using the Windows x64
   calling convention:
   ```rust
   /// What it does, and any deliberate deviation from Windows.
   extern "win64" fn GetTickCount64() -> u64 {
       sys::monotonic_ns() / 1_000_000
   }
   ```
   - Use `extern "win64"`, and `unsafe extern "win64"` when it dereferences
     guest pointers.
   - Match Windows types exactly: `BOOL` is `i32`, `DWORD` is `u32`,
     `long` is **32-bit**, handles and pointers are `usize`.
   - Report failures the Windows way: return the documented failure value
     and call `set_error(ERROR_...)`.
   - Guest pointers are trusted like Windows trusts them (bad pointers crash
     the title, as on hardware), but never let guest input crash *Hematite*
     outside guest-owned memory, for example by indexing host tables with
     guest-controlled values.
   - Variadic C functions (`printf` style) need an entry thunk; see
     `crt/variadic.rs`.
   - Data exports (variables like `_commode`) return the variable's address.
4. **Register it** in the module's `resolve` table (the `table!(...)` list).
5. **Test it.** Unit tests for pure logic (see `crt/format.rs`). For
   behavior, extend a test program in `tests/homebrew/` (or add one) and an
   end-to-end test in `crates/hematite-cli/tests/homebrew.rs`. Test programs
   print `ok`/`FAIL` lines and finish with `all checks passed`.

**Debugging guest crashes:** a guest `abort()` prints a backtrace of
image-relative addresses. Turn them into function names with
`x86_64-w64-mingw32-addr2line -f -C -e title.exe 0x<address>` when the
title has symbols. `HEMATITE_TRACE_SEH=1` traces exception dispatch frame by
frame.

Stubs are fine when a function genuinely doesn't matter yet. Make them
return a plausible success value and leave a comment explaining why.

## Code style

- `cargo fmt` (settings in `rustfmt.toml`: 120-column lines).
- Every source file starts with `// SPDX-License-Identifier: GPL-3.0-or-later`.
- Module docs (`//!`) explain *why* the code works the way it does,
  especially anything about Windows or Xbox behavior that isn't obvious.
- No new dependencies in `hematite-pe`, `hematite-loader` or
  `hematite-kernel` without discussion: they run inside the guest process
  and should stay small. The GUI can use well-maintained crates.
- Prefer clear, boring code over clever code.

## Commits and pull requests

- One logical change per pull request; small is better.
- Commit messages: a short summary line (imperative mood, about 70
  characters or fewer), a blank line, then what changed and why.
- Fill in the pull request template, including **sources**.
- `cargo test` must pass. Add tests for new behavior.
- By contributing you agree your contribution is licensed under
  GPL-3.0-or-later.

## Versioning

Hematite uses **date versions**, `YYYY.MM.N`:

- `YYYY.MM` is the year and month of the release. `N` counts releases within
  that month, starting at 1: `2026.12.1`, `2026.12.2`, then `2027.1.1`.
  Months have no leading zero, because Cargo versions don't allow one.
- The version lives once, in the workspace `Cargo.toml`
  (`[workspace.package] version`). Every crate inherits it.
- Builds stamp their full version at compile time (`build-support/version.rs`):

  | Build | Version shown |
  |---|---|
  | Release (HEAD tagged `v<version>`, clean tree, or `HEMATITE_RELEASE=1`) | `2026.12.1` |
  | Any other build | `2026.12.2-dev+45f2ecf` |
  | With uncommitted changes | `2026.12.2-dev+45f2ecf.dirty` |

  `hematite --version`, the app sidebar and the first line of every console
  run show it. Bug and compatibility reports should include it.

**Cutting a release:**

1. Make sure `main` is green and the version in `Cargo.toml` is the one you
   want to release (for example `2026.12.1`). Write the release notes in
   `docs/releases/<version>.md`: what the release can do, what's new, and
   known limits. The release fails without this file.
2. Tag that commit and push the tag:
   ```sh
   git tag -a v2026.12.1 -m "Hematite 2026.12.1"
   git push origin v2026.12.1
   ```
   The release workflow (`.github/workflows/release.yml`) checks the tag
   matches `Cargo.toml`, runs the tests, builds the binaries and publishes a
   GitHub release with an x86-64 Linux tarball and its SHA-256. The notes
   file is published with a build table appended: the exact commit, build
   date, glibc baseline, Rust toolchain and checksum.
3. Bump `Cargo.toml` to the **next** version (`2026.12.2`, or `2027.1.1` in
   a new month) and commit, so later builds read `2026.12.2-dev+…` (on their
   way to the next release) rather than looking older than the release.

The app labels itself pre-alpha until homebrew runs reliably. Releases are
published as normal releases, and their notes say what works.

## Reporting compatibility

Use the **Compatibility report** issue template. The most useful parts are
the `hematite inspect` summary and the missing-function names from the
console. Please don't attach game files.
