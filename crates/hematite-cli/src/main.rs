// SPDX-License-Identifier: GPL-3.0-or-later
//! `hematite` command-line front end.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hematite_pe::{ImportName, PeFile};

/// Full build version, e.g. `2026.12.1` or `2026.12.2-dev+45f2ecf` (see build-support/version.rs).
const VERSION: &str = env!("HEMATITE_VERSION");

const USAGE: &str = "\
hematite - Linux-native Xbox One runtime (pre-alpha)

USAGE:
    hematite inspect <exe | dll | .appx/.msix | unpacked package dir>
    hematite run     [--desktop] [--mute] <exe | .appx/.msix | unpacked package dir> [-- args...]
    hematite --version

Packages (.appx, .msix and bundles) and unpacked package directories are
read through AppxManifest.xml to find the main executable. Package files
are extracted to ~/.cache/hematite/packages.

RUN OPTIONS:
    --desktop   tell the title it runs on a Windows PC instead of an Xbox One
    --mute      run without sound";

/// Apply `run`'s options (as the environment the runtime reads, the same
/// variables the desktop app's title settings set) and return the path.
fn run_options(args: &[String]) -> Result<&str, String> {
    let (path, flags) = args.split_last().expect("at least the path");
    for flag in flags {
        match flag.as_str() {
            "--desktop" => std::env::set_var("HEMATITE_DEVICE_FAMILY", "Windows.Desktop"),
            "--mute" => std::env::set_var("HEMATITE_AUDIO", "off"),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if path.starts_with("--") {
        return Err(format!("{path}: expected a path after the options"));
    }
    Ok(path)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd, path] if cmd == "inspect" => inspect(Path::new(path)),
        [cmd, rest @ ..] if cmd == "run" && !rest.is_empty() && rest[0] != "--" => {
            // Arguments after `--` go to the title.
            let (opts, title_args) = match rest.iter().position(|a| a == "--") {
                Some(i) => (&rest[..i], &rest[i + 1..]),
                None => (rest, &[][..]),
            };
            match run_options(opts) {
                Ok(path) => run(Path::new(path), title_args),
                Err(e) => {
                    eprintln!("hematite: {e}\n\n{USAGE}");
                    return ExitCode::from(2);
                }
            }
        }
        [flag] if flag == "--version" || flag == "-V" => {
            println!("hematite {VERSION}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("hematite {VERSION}\n");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("hematite: {e}");
            ExitCode::FAILURE
        }
    }
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Accept either an executable or an unpacked package directory.
fn find_executable(path: &Path) -> Res<PathBuf> {
    Ok(hematite_package::open(path)?.executable)
}

fn resolve(dll: &str, name: &ImportName) -> Option<usize> {
    hematite_kernel::resolve_import(dll, name)
}

fn inspect(path: &Path) -> Res<u8> {
    let exe = find_executable(path)?;
    let data = std::fs::read(&exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    let pe = PeFile::parse(&data)?;
    let o = &pe.optional;

    println!("{}", exe.display());
    println!("  kind        {}", if pe.is_dll() { "DLL" } else { "executable" });
    println!(
        "  subsystem   {} ({})",
        o.subsystem,
        hematite_pe::subsystem_name(o.subsystem)
    );
    println!("  image base  {:#x}", o.image_base);
    println!("  image size  {:#x}", o.size_of_image);
    println!("  entry       {:#x} (rva)", o.entry_point);
    println!(
        "  stack       reserve {:#x}, commit {:#x}",
        o.stack_reserve, o.stack_commit
    );
    println!("  relocs      {}", pe.relocations()?.len());
    println!("  tls         {}", if pe.tls()?.is_some() { "yes" } else { "no" });

    println!("\nsections:");
    for s in &pe.sections {
        println!(
            "  {:<8} rva {:#010x}  vsize {:#010x}  raw {:#010x}  {}",
            s.name,
            s.virtual_address,
            s.virtual_size,
            s.raw_size,
            s.perms_string()
        );
    }

    let imports = pe.imports()?;
    let (mut total, mut have) = (0usize, 0usize);
    println!("\nimports:");
    for dll in &imports {
        let done = dll
            .symbols
            .iter()
            .filter(|s| resolve(&dll.dll, &s.name).is_some())
            .count();
        total += dll.symbols.len();
        have += done;
        println!(
            "  {}{}  [{}/{} implemented]",
            dll.dll,
            if dll.delay_loaded { " (delay-load)" } else { "" },
            done,
            dll.symbols.len()
        );
        for s in &dll.symbols {
            let mark = if resolve(&dll.dll, &s.name).is_some() { '+' } else { ' ' };
            println!("    {mark} {}", s.name);
        }
    }
    println!("\n{have}/{total} imports implemented");

    let exports = pe.exports()?;
    if !exports.is_empty() {
        println!("\nexports:");
        for e in &exports {
            let name = e.name.as_deref().unwrap_or("<ordinal only>");
            match &e.forwarder {
                Some(f) => println!("  {:>5} {name} -> {f}", e.ordinal),
                None => println!("  {:>5} {name} @ {:#x}", e.ordinal, e.rva),
            }
        }
    }
    Ok(0)
}

fn run(path: &Path, title_args: &[String]) -> Res<u8> {
    let title = hematite_package::open(path)?;
    let exe = hematite_package::prepare_for_run(&title)?;
    hematite_kernel::set_package(
        &hematite_package::identity(&title),
        &title.name,
        exe.parent().unwrap_or(std::path::Path::new(".")),
    );
    let data = std::fs::read(&exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    let pe = PeFile::parse(&data)?;
    if pe.is_dll() {
        return Err("cannot run a DLL directly".into());
    }
    let mut argv = vec![guest_path(&exe)];
    argv.extend(title_args.iter().cloned());
    hematite_kernel::set_args(argv);
    hematite_kernel::enable_guest_dlls(&exe);
    let image = hematite_loader::load(&pe, &resolve)?;
    eprintln!(
        "hematite: loaded {} at {:#x}{} ({} unimplemented imports)",
        exe.display(),
        image.base,
        if image.relocated() { " (relocated)" } else { "" },
        image.unresolved.len()
    );
    let code = hematite_loader::run(&image)?;
    eprintln!("hematite: guest returned {code}");
    Ok(code as u8)
}

/// How the guest sees its own path: a Windows-style absolute path.
fn guest_path(exe: &Path) -> String {
    let abs = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    format!("C:{}", abs.display()).replace('/', "\\")
}
