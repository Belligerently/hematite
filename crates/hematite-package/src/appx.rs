// SPDX-License-Identifier: GPL-3.0-or-later
//! `.appx` / `.msix` packages and `.appxbundle` / `.msixbundle` bundles.
//!
//! Packages are zip archives with `AppxManifest.xml` at the root. Bundles are
//! zip archives of packages, described by `AppxMetadata/AppxBundleManifest.xml`.
//! Sideloaded (dev-mode / homebrew) packages are not encrypted, so they can be
//! read directly. Files are extracted on demand into a per-package cache.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use zip::ZipArchive;

use crate::Manifest;

pub fn is_package_file(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    matches!(ext.as_deref(), Some("appx" | "msix" | "appxbundle" | "msixbundle"))
}

fn is_bundle(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    matches!(ext.as_deref(), Some("appxbundle" | "msixbundle"))
}

/// Where a package's files are extracted. Keyed by name, size and mtime so a
/// replaced package gets a fresh cache.
pub fn cache_dir(package: &Path) -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("hematite")
        .join("packages");
    let meta = std::fs::metadata(package).ok();
    let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stem = package
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    base.join(format!("{stem}-{len:x}-{mtime:x}"))
}

/// Zip entry names in packages are percent-encoded (e.g. `My%20Game.exe`).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Turn an archive entry name into a safe relative path (no `..`, no root).
fn safe_relative(name: &str) -> Option<PathBuf> {
    let decoded = percent_decode(name).replace('\\', "/");
    let mut out = PathBuf::new();
    for c in Path::new(&decoded).components() {
        match c {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

struct Archive {
    zip: ZipArchive<File>,
    /// Decoded, lowercased relative path -> entry index (lookups are case-insensitive like Windows).
    index: HashMap<String, usize>,
}

impl Archive {
    fn open(path: &Path) -> Result<Archive, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let zip = ZipArchive::new(file).map_err(|e| format!("{}: not a valid package ({e})", path.display()))?;
        let mut index = HashMap::new();
        for (i, name) in zip.file_names().enumerate() {
            let Ok(name) = name else { continue };
            if let Some(rel) = safe_relative(&name) {
                index.insert(rel.to_string_lossy().to_lowercase(), i);
            }
        }
        // file_names() yields entries in index order.
        Ok(Archive { zip, index })
    }

    fn find(&self, rel: &str) -> Option<usize> {
        self.index.get(&rel.replace('\\', "/").to_lowercase()).copied()
    }

    fn read(&mut self, rel: &str) -> Result<Vec<u8>, String> {
        let i = self.find(rel).ok_or_else(|| format!("package has no {rel}"))?;
        let mut f = self.zip.by_index(i).map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf)
    }

    /// Extract one entry to `dest/<rel>`, skipping it if already present with the right size.
    fn extract_one(&mut self, i: usize, dest: &Path) -> Result<(), String> {
        let mut f = self.zip.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            return Ok(());
        }
        let Some(rel) = f.name().ok().and_then(|n| safe_relative(&n)) else {
            return Ok(());
        };
        let out = dest.join(rel);
        if std::fs::metadata(&out).is_ok_and(|m| m.len() == f.size()) {
            return Ok(());
        }
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let tmp = out.with_extension("hematite-partial");
        let mut w = File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        io::copy(&mut f, &mut w).map_err(|e| format!("extracting {}: {e}", out.display()))?;
        std::fs::rename(&tmp, &out).map_err(|e| format!("{}: {e}", out.display()))
    }

    fn extract(&mut self, rel: &str, dest: &Path) -> Result<PathBuf, String> {
        let i = self.find(rel).ok_or_else(|| format!("package has no {rel}"))?;
        self.extract_one(i, dest)?;
        Ok(dest.join(rel.replace('\\', "/")))
    }

    fn extract_all(&mut self, dest: &Path) -> Result<(), String> {
        let mut entries: Vec<usize> = self.index.values().copied().collect();
        entries.sort_unstable();
        for i in entries {
            self.extract_one(i, dest)?;
        }
        Ok(())
    }
}

/// For a bundle, extract the x64 application package and return its path.
fn bundle_inner_package(bundle: &Path) -> Result<PathBuf, String> {
    let mut a = Archive::open(bundle)?;
    let xml = a.read("AppxMetadata/AppxBundleManifest.xml")?;
    let xml = String::from_utf8_lossy(&xml);
    let mut best: Option<String> = None;
    let mut rest: &str = &xml;
    while let Some(i) = rest.find("<Package") {
        rest = &rest[i + 8..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        let attr = |k: &str| crate::attr(tag, k);
        let is_app = attr("Type").is_none_or(|t| t.eq_ignore_ascii_case("application"));
        let arch = attr("Architecture").unwrap_or_default().to_ascii_lowercase();
        if let (true, Some(file)) = (is_app, attr("FileName")) {
            if arch == "x64" || (best.is_none() && arch == "neutral") {
                best = Some(file);
            }
        }
    }
    let inner = best.ok_or("bundle contains no x64 application package")?;
    let dest = cache_dir(bundle);
    a.extract(&inner, &dest)
}

/// The concrete `.appx`/`.msix` to read (bundles resolve to their x64 package).
fn resolve(package: &Path) -> Result<PathBuf, String> {
    if is_bundle(package) {
        bundle_inner_package(package)
    } else {
        Ok(package.to_path_buf())
    }
}

/// Read the first of `wanted` resources (with MRT qualifier fallback) from a package file.
pub fn read_resource(package: &Path, wanted: &[&str]) -> Option<Vec<u8>> {
    let inner = resolve(package).ok()?;
    let mut a = Archive::open(&inner).ok()?;
    let mut names: Vec<(usize, String)> = a.index.iter().map(|(k, &i)| (i, k.clone())).collect();
    names.sort();
    let names: Vec<String> = names.into_iter().map(|(_, k)| k).collect();
    for rel in wanted {
        if let Some(best) = crate::best_resource(rel, &names) {
            if let Ok(bytes) = a.read(&best) {
                return Some(bytes);
            }
        }
    }
    None
}

/// Read the manifest and make sure the main executable is extracted.
/// Returns the manifest and the executable's extracted path.
pub fn open(package: &Path) -> Result<(Manifest, PathBuf), String> {
    let inner = resolve(package)?;
    let mut a = Archive::open(&inner)?;
    let xml = a.read("AppxManifest.xml")?;
    let m = Manifest::parse(&String::from_utf8_lossy(&xml))?;
    let exe = a.extract(&m.executable, &cache_dir(&inner))?;
    Ok((m, exe))
}

/// Extract the whole package (assets, DLLs) so the title can run.
/// Returns the directory the package was extracted to.
pub fn extract_all(package: &Path) -> Result<PathBuf, String> {
    let inner = resolve(package)?;
    let dest = cache_dir(&inner);
    Archive::open(&inner)?.extract_all(&dest)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_sanitises_names() {
        assert_eq!(percent_decode("My%20Game.exe"), "My Game.exe");
        assert_eq!(percent_decode("100%"), "100%");
        // A multi-byte character after a percent sign is kept, not split (this panicked).
        assert_eq!(percent_decode("%aé.png"), "%aé.png");
        assert_eq!(safe_relative("Assets/Logo.png"), Some(PathBuf::from("Assets/Logo.png")));
        assert_eq!(safe_relative("bin\\Game.exe"), Some(PathBuf::from("bin/Game.exe")));
        assert_eq!(safe_relative("../evil"), None);
        assert_eq!(safe_relative("/etc/passwd"), None);
        assert_eq!(safe_relative("a/%2E%2E/b"), None);
    }
}
