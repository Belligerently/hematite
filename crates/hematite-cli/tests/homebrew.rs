// SPDX-License-Identifier: GPL-3.0-or-later
//! End-to-end: build the homebrew test titles with mingw-w64 and run them.
//! Skipped (with a note) when mingw-w64 is not installed.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

fn homebrew_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/homebrew/hello")
}

/// Build once per test binary; parallel `make` runs would race on dlltool's temp files.
fn build_titles() -> Option<PathBuf> {
    static BUILT: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUILT.get_or_init(build_titles_uncached).clone()
}

fn build_titles_uncached() -> Option<PathBuf> {
    let dir = homebrew_dir();
    let ok = Command::new("make").arg("-C").arg(&dir).arg("all").output().ok()?.status.success();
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
        let out = hematite().arg("run").arg(&build).env("HEMATITE_FORCE_RELOCATE", force).output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "force={force}\n{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains("all checks passed"), "force={force}\n{stdout}");
    }
}

#[test]
fn unimplemented_import_is_reported_by_name() {
    let Some(build) = build_titles() else { return };
    let out = hematite().arg("run").arg(build.join("trap.exe")).output().unwrap();
    assert_eq!(out.status.code(), Some(70));
    assert!(String::from_utf8_lossy(&out.stderr).contains("kernelx.dll!CreateEventW"));
}
