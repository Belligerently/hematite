// SPDX-License-Identifier: GPL-3.0-or-later
//! End-to-end: build the homebrew test titles with mingw-w64 and run them.
//! Skipped (with a note) when mingw-w64 is not installed.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

fn homebrew_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/hello")
}

fn crt_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/crt")
}

fn eh_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/eh")
}

fn net_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/net")
}

fn dll_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/dll")
}

/// Build once per test binary; parallel `make` runs would race on dlltool's temp files.
fn build_titles() -> Option<PathBuf> {
    static BUILT: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUILT.get_or_init(build_titles_uncached).clone()
}

fn build_titles_uncached() -> Option<PathBuf> {
    let dir = homebrew_dir();
    let make = |d: &PathBuf| {
        Command::new("make")
            .arg("-C")
            .arg(d)
            .arg("all")
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let ok = make(&dir) && make(&crt_dir()) && make(&eh_dir()) && make(&dll_dir()) && make(&net_dir());
    if !ok {
        eprintln!("skipping: could not build homebrew titles (is mingw-w64 installed?)");
        return None;
    }
    Some(dir.join("build"))
}

fn hematite() -> Command {
    Command::new(env!("CARGO_BIN_EXE_hematite"))
}

#[test]
fn hello_runs_at_preferred_and_relocated_base() {
    let Some(build) = build_titles() else { return };
    for force in ["0", "1"] {
        let out = hematite()
            .arg("run")
            .arg(&build)
            .env("HEMATITE_FORCE_RELOCATE", force)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "force={force}\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(stdout.contains("all checks passed"), "force={force}\n{stdout}");
    }
}

#[test]
fn runs_from_appx_package() {
    let Some(build) = build_titles() else { return };
    let appx = build.parent().unwrap().join("build-appx/HelloHomebrew.appx");
    let cache = build.parent().unwrap().join("build-appx/cache");
    let out = hematite()
        .arg("run")
        .arg(&appx)
        .env("XDG_CACHE_HOME", &cache)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("all checks passed"), "{stdout}");

    let out = hematite()
        .arg("inspect")
        .arg(&appx)
        .env("XDG_CACHE_HOME", &cache)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("kernelx.dll"));
}

#[test]
fn unimplemented_import_is_reported_by_name() {
    let Some(build) = build_titles() else { return };
    let out = hematite().arg("run").arg(build.join("trap.exe")).output().unwrap();
    assert_eq!(out.status.code(), Some(70));
    assert!(String::from_utf8_lossy(&out.stderr).contains("hematite_test_missing.dll!DeliberatelyMissing"));
}

#[test]
fn c_runtime_stand_ins_pass() {
    let Some(_) = build_titles() else { return };
    let build = crt_dir().join("build");
    for exe in ["crt.exe", "crt-msvcrt.exe", "sys.exe"] {
        let out = hematite()
            .arg("run")
            .arg(build.join(exe))
            .current_dir(&build)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{exe}\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(stdout.contains("all checks passed"), "{exe}\n{stdout}");
        assert!(!stdout.contains("FAIL"), "{exe}\n{stdout}");
    }
}

#[test]
fn cpp_exceptions_unwind_through_seh() {
    let Some(_) = build_titles() else { return };
    let build = eh_dir().join("build");
    for relocate in ["0", "1"] {
        let out = hematite()
            .arg("run")
            .arg(build.join("eh.exe"))
            .env("HEMATITE_FORCE_RELOCATE", relocate)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "relocate={relocate}\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(stdout.contains("all checks passed"), "relocate={relocate}\n{stdout}");
    }
}

#[test]
fn unhandled_exception_reaches_filter_and_sets_exit_code() {
    let Some(_) = build_titles() else { return };
    let out = hematite()
        .arg("run")
        .arg(eh_dir().join("build/unhandled.exe"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stdout.contains("filter saw e0001234 with 1 parameter(s), first = 1234"),
        "{stdout}\n{stderr}"
    );
    assert!(stderr.contains("unhandled guest exception 0xe0001234"), "{stderr}");
    // Windows uses the exception code as the exit status; Linux keeps its low byte.
    assert_eq!(out.status.code(), Some(0x34));
    assert!(!stdout.contains("should not get here"));
}

#[test]
fn guest_dlls_load_link_and_initialize() {
    let Some(_) = build_titles() else { return };
    run_checks_at_both_bases(&dll_dir().join("build/main.exe"));
}

/// The MSVC-ABI test needs Clang and lld-link on top of mingw (for its import
/// libraries); skipped with a note when they're missing.
fn build_msvc_eh() -> Option<PathBuf> {
    static BUILT: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            build_titles()?;
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/msvc-eh");
            let ok = Command::new("make")
                .arg("-C")
                .arg(&dir)
                .arg("all")
                .output()
                .is_ok_and(|o| o.status.success());
            if !ok {
                eprintln!("skipping: could not build the MSVC-ABI test (are clang and lld installed?)");
                return None;
            }
            Some(dir.join("build/msvc-eh.exe"))
        })
        .clone()
}

#[test]
fn msvc_cpp_exceptions() {
    let Some(exe) = build_msvc_eh() else { return };
    run_checks_at_both_bases(&exe);
}

#[test]
fn cpp_library_runtime() {
    let Some(exe) = build_msvc_eh() else { return };
    run_checks_at_both_bases(&exe.with_file_name("stl.exe"));
}

#[test]
fn cx_runtime_and_winrt_exceptions() {
    let Some(exe) = build_msvc_eh() else { return };
    run_checks_at_both_bases(&exe.with_file_name("cx.exe"));
}

/// Run a test program at its preferred base and relocated; it must print
/// "all checks passed" and exit 0.
fn run_checks_at_both_bases(exe: &std::path::Path) {
    for force in ["0", "1"] {
        let out = hematite()
            .arg("run")
            .arg(exe)
            .env("HEMATITE_FORCE_RELOCATE", force)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("all checks passed"),
            "{} force={force}\n{stdout}\n{}",
            exe.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// The XAudio2 test needs mingw's XAudio2 import library; skipped with a
/// note when it's missing.
fn build_audio() -> Option<PathBuf> {
    static BUILT: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            build_titles()?;
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/audio");
            let ok = Command::new("make")
                .arg("-C")
                .arg(&dir)
                .arg("all")
                .output()
                .is_ok_and(|o| o.status.success());
            if !ok {
                eprintln!("skipping: could not build the XAudio2 test (mingw's libxaudio2_9.a missing?)");
                return None;
            }
            Some(dir.join("build/audio.exe"))
        })
        .clone()
}

#[test]
fn xaudio2_mixes_and_calls_back() {
    let Some(exe) = build_audio() else { return };
    // Silent: the mixer runs on its timer instead of the audio server.
    let out = hematite()
        .arg("run")
        .arg(&exe)
        .env("HEMATITE_AUDIO", "off")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("all checks passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The Direct3D 11 test; it prints a skip when there's no Vulkan GPU.
fn build_d3d11() -> Option<PathBuf> {
    static BUILT: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            build_titles()?;
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/d3d11");
            let ok = Command::new("make")
                .arg("-C")
                .arg(&dir)
                .arg("all")
                .output()
                .is_ok_and(|o| o.status.success());
            if !ok {
                eprintln!("skipping: could not build the Direct3D 11 test (mingw's libd3d11.a missing?)");
                return None;
            }
            Some(dir.join("build/d3d11.exe"))
        })
        .clone()
}

#[test]
fn d3d11_clears_and_reads_back() {
    let Some(exe) = build_d3d11() else { return };
    let out = hematite()
        .arg("run")
        .arg(&exe)
        .env("HEMATITE_D3D11", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("all checks passed") && !stdout.contains("FAIL"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn winsock_over_loopback() {
    let Some(_) = build_titles() else { return };
    run_checks_at_both_bases(&net_dir().join("build/net.exe"));
}

#[test]
fn adapters_security_and_marshaling() {
    let Some(_) = build_titles() else { return };
    run_checks_at_both_bases(&net_dir().join("build/system.exe"));
}
