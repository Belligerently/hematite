// SPDX-License-Identifier: GPL-3.0-or-later
// Shared build script: stamps HEMATITE_VERSION into the binary.
// Included with `include!` from each binary crate's build.rs.
//
// Versions are release dates, YYYY.M.D (see DEVELOPER.md, "Versioning and releases"):
//   2026.12.1                    a release build (HEAD is tagged v2026.12.1,
//                                no local changes, or HEMATITE_RELEASE=1)
//   2026.12.2-dev+45f2ecf        any other build of the next release
//   2026.12.2-dev+45f2ecf.dirty  ... with uncommitted changes
//   2026.12.2-dev                built outside a git checkout

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("../..");
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(&root)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };

    let release = std::env::var("HEMATITE_RELEASE").is_ok_and(|v| v == "1");
    let full = if release {
        version.clone()
    } else {
        match git(&["rev-parse", "--short=7", "HEAD"]) {
            None => format!("{version}-dev"),
            Some(hash) => {
                let tag = format!("v{version}");
                let tagged = git(&["tag", "--points-at", "HEAD"]).is_some_and(|t| t.lines().any(|l| l == tag));
                let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
                match (tagged, dirty) {
                    (true, false) => version.clone(),
                    (_, true) => format!("{version}-dev+{hash}.dirty"),
                    (false, false) => format!("{version}-dev+{hash}"),
                }
            }
        }
    };
    println!("cargo:rustc-env=HEMATITE_VERSION={full}");
    // Binaries from the CI and release workflows can update themselves; ones
    // built from source are updated with git.
    let prebuilt = release || std::env::var("HEMATITE_PREBUILT").is_ok_and(|v| v == "1");
    println!("cargo:rustc-env=HEMATITE_PREBUILT={}", if prebuilt { "1" } else { "0" });
    println!("cargo:rerun-if-env-changed=HEMATITE_RELEASE");
    println!("cargo:rerun-if-env-changed=HEMATITE_PREBUILT");
    for p in [".git/HEAD", ".git/refs", ".git/packed-refs", ".git/index"] {
        println!("cargo:rerun-if-changed={}", root.join(p).display());
    }
}
