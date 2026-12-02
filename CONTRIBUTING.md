# Contributing to Hematite

Thanks for helping! Hematite is a Linux-native Xbox One runtime written in
Rust, licensed GPL-3.0-or-later. This page covers the rules that keep the
project legally safe and how contributions work. For the technical side
(setup, building, tests, debugging, adding system functions, releases), see
the [developer guide](DEVELOPER.md).

## Ways to help

- **Test homebrew** and file a *Compatibility report*. The missing-function
  names from the console are the most useful part.
- **Implement system functions.** Most of Hematite is this; the
  [developer guide](DEVELOPER.md#adding-a-system-function) walks through it.
- **Improve the app, docs or tests.**
- **Report bugs** with the *Bug report* template, including the version from
  `hematite --version` or the app sidebar.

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
- Open-source projects with GPL-compatible licenses, credited in the code.
  For example: Wine (LGPL-2.1), DXVK and vkd3d-proton (zlib/LGPL), the
  mingw-w64 headers, and Microsoft's open-source STL (Apache-2.0 WITH
  LLVM-exception).
- Public talks, papers and articles.

**If you have ever read leaked Xbox SDK material**, do not work on the parts
of Hematite it covers (Xbox-specific kernel functions, Xbox Direct3D, system
services). Plenty of other areas need help.

Every pull request states where its information came from (see the PR
template). "Public Win32 docs" or "observed from title X calling Y" is
enough. When in doubt, ask in an issue before writing code.

### Game content and testing

Hematite runs software you have the right to run: homebrew you built or that
its authors distribute, and content you dumped from your own console. Never
commit game files, packages you didn't build, or dumps. The `.gitignore`
blocks common container and key formats, so don't work around it. Test
programs in `tests/` are written for this project and built from source.

## Pull requests

- One logical change per pull request; small is better.
- Commit messages: a short summary line (imperative mood, about 70 characters
  or fewer), a blank line, then what changed and why.
- Fill in the pull request template, including **sources**.
- `cargo fmt`, `cargo clippy` and `cargo test` must pass (CI checks all three
  and treats warnings as errors). Add tests for new behavior.
- By contributing you agree your contribution is licensed under
  GPL-3.0-or-later.

## Reporting compatibility

Use the **Compatibility report** issue template. The most useful parts are the
`hematite inspect` summary and the missing-function names from the console.
Please don't attach game files. Findings for specific titles are collected in
[docs/compatibility/](docs/compatibility/).
