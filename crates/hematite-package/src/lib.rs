// SPDX-License-Identifier: GPL-3.0-or-later
//! Xbox One / UWP app packages.
//!
//! Homebrew and dev-mode apps are distributed as packages whose root holds an
//! `AppxManifest.xml` naming the main executable. This crate reads that
//! manifest and scans folders for runnable titles. Encrypted retail
//! containers (XVC/XVD) will live here too.

use std::path::{Path, PathBuf};

pub mod appx;

/// The fields of `AppxManifest.xml` Hematite cares about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    pub identity_name: String,
    pub version: String,
    pub publisher: String,
    pub display_name: Option<String>,
    pub publisher_display_name: Option<String>,
    /// Store logo (`<Logo>`), relative path.
    pub logo: Option<String>,
    /// Tile artwork from `<uap:VisualElements Square150x150Logo=...>` (or the 44x44 one).
    pub tile_logo: Option<String>,
    /// Tile background color from VisualElements, as written (e.g. `#1E1E1E`).
    pub tile_background: Option<String>,
    pub app_id: Option<String>,
    /// Executable path relative to the package root, with `/` separators.
    pub executable: String,
}

impl Manifest {
    /// Parse the manifest text. This is a deliberately small tag scanner, not
    /// a full XML parser: it only reads the handful of elements we need.
    pub fn parse(xml: &str) -> Result<Manifest, String> {
        let identity = start_tag(xml, "Identity").ok_or("manifest has no <Identity> element")?;
        let app = start_tag(xml, "Application").ok_or("manifest has no <Application> element")?;
        let executable = attr(app, "Executable").ok_or("<Application> has no Executable attribute")?;
        let display = |tag| element_text(xml, tag).filter(|s: &String| !s.starts_with("ms-resource:"));
        Ok(Manifest {
            identity_name: attr(identity, "Name").unwrap_or_default(),
            version: attr(identity, "Version").unwrap_or_default(),
            publisher: attr(identity, "Publisher").unwrap_or_default(),
            display_name: display("DisplayName"),
            publisher_display_name: display("PublisherDisplayName"),
            logo: element_text(xml, "Logo").map(|s| s.replace('\\', "/")),
            tile_logo: start_tag(xml, "VisualElements")
                .and_then(|t| attr(t, "Square150x150Logo").or_else(|| attr(t, "Square44x44Logo")))
                .map(|s| s.replace('\\', "/")),
            tile_background: start_tag(xml, "VisualElements").and_then(|t| attr(t, "BackgroundColor")),
            app_id: attr(app, "Id"),
            executable: executable.replace('\\', "/"),
        })
    }

    pub fn load(package_root: &Path) -> Result<Manifest, String> {
        let path = package_root.join("AppxManifest.xml");
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Manifest::parse(&text)
    }

    pub fn title(&self) -> &str {
        self.display_name.as_deref().unwrap_or(self.identity_name.as_str())
    }
}

/// The text of the first `<tag ...>` start tag (without the brackets), skipping
/// namespaced variants like `<uap:Application>` only when an exact match exists.
fn start_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let mut rest = xml;
    loop {
        let i = rest.find('<')?;
        rest = &rest[i + 1..];
        let end = rest.find('>')?;
        let body = &rest[..end];
        let name = body.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        let local = name.rsplit(':').next().unwrap_or(name);
        if local == tag {
            return Some(body);
        }
        rest = &rest[end..];
    }
}

pub(crate) fn attr(tag_body: &str, name: &str) -> Option<String> {
    let mut rest = tag_body;
    loop {
        let i = rest.find(name)?;
        let before_ok = i == 0 || rest.as_bytes()[i - 1].is_ascii_whitespace();
        let after = rest[i + name.len()..].trim_start();
        if before_ok {
            if let Some(v) = after.strip_prefix('=') {
                let v = v.trim_start();
                let q = v.chars().next()?;
                if q == '"' || q == '\'' {
                    let end = v[1..].find(q)?;
                    return Some(unescape(&v[1..1 + end]));
                }
            }
        }
        rest = &rest[i + name.len()..];
    }
}

fn element_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    let text = unescape(xml[start..end].trim());
    (!text.is_empty()).then_some(text)
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitleKind {
    /// Unpacked package directory with a manifest.
    Package(Box<Manifest>),
    /// A bare executable.
    LooseExe,
}

/// Something the library can show and launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Title {
    pub name: String,
    /// Package root for packages, the file itself for loose executables.
    pub path: PathBuf,
    pub executable: PathBuf,
    pub kind: TitleKind,
}

/// The identity that keys a title's data folders: the manifest's
/// `Identity Name`, or the program name for loose executables.
pub fn identity(title: &Title) -> String {
    match &title.kind {
        TitleKind::Package(m) => m.identity_name.clone(),
        TitleKind::LooseExe => title.name.clone(),
    }
}

/// Resolve a user-supplied path (package dir, package file or exe) to a title.
pub fn open(path: &Path) -> Result<Title, String> {
    if path.is_file() && appx::is_package_file(path) {
        let (m, exe) = appx::open(path)?;
        return Ok(Title {
            name: m.title().to_string(),
            path: path.to_path_buf(),
            executable: exe,
            kind: TitleKind::Package(Box::new(m)),
        });
    }
    if path.is_dir() {
        let m = Manifest::load(path)?;
        Ok(Title {
            name: m.title().to_string(),
            path: path.to_path_buf(),
            executable: path.join(&m.executable),
            kind: TitleKind::Package(Box::new(m)),
        })
    } else {
        Ok(Title {
            name: path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_path_buf(),
            executable: path.to_path_buf(),
            kind: TitleKind::LooseExe,
        })
    }
}

/// The best artwork the title ships: tile logo first, then the store logo.
/// Handles MRT resource qualifiers (`Logo.png` may exist only as
/// `Logo.scale-200.png` or `Logo.targetsize-48.png`), preferring the largest.
pub fn icon(title: &Title) -> Option<Vec<u8>> {
    let TitleKind::Package(m) = &title.kind else {
        return None;
    };
    let wanted: Vec<&str> = [m.tile_logo.as_deref(), m.logo.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    if title.path.is_dir() {
        let names = list_dir_recursive(&title.path, 4);
        for rel in wanted {
            if let Some(best) = best_resource(rel, &names) {
                return std::fs::read(title.path.join(best)).ok();
            }
        }
        None
    } else {
        appx::read_resource(&title.path, &wanted)
    }
}

fn list_dir_recursive(root: &Path, depth: usize) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth > 0 {
                    walk(root, &p, depth - 1, out);
                }
            } else if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, depth, &mut out);
    out
}

/// Pick the file for resource `rel` among `names` (relative, `/`-separated),
/// honouring scale/targetsize qualifiers. Comparison is case-insensitive.
pub(crate) fn best_resource(rel: &str, names: &[String]) -> Option<String> {
    let rel = rel.replace('\\', "/");
    if let Some(exact) = names.iter().find(|n| n.eq_ignore_ascii_case(&rel)) {
        return Some(exact.clone());
    }
    let (dir, file) = rel.rsplit_once('/').map_or(("", rel.as_str()), |(d, f)| (d, f));
    let (stem, ext) = file.rsplit_once('.')?;
    let prefix = if dir.is_empty() {
        format!("{stem}.")
    } else {
        format!("{dir}/{stem}.")
    }
    .to_lowercase();
    let suffix = format!(".{ext}").to_lowercase();
    names
        .iter()
        .filter_map(|n| {
            let l = n.to_lowercase();
            let mid = l.strip_prefix(&prefix)?.strip_suffix(&suffix)?;
            // e.g. "scale-200", "targetsize-48", "targetsize-48_altform-unplated"
            let score = mid
                .split(['_', '.'])
                .filter_map(|q| q.strip_prefix("scale-").or_else(|| q.strip_prefix("targetsize-")))
                .filter_map(|v| v.parse::<u32>().ok())
                .max()
                .unwrap_or(0);
            Some((score, n.clone()))
        })
        .max_by_key(|(s, _)| *s)
        .map(|(_, n)| n)
}

/// Get a title ready to run and return its executable. Package files
/// (`.appx`, `.msix`, bundles) are fully extracted into the cache first so
/// the title can find its DLLs and assets.
pub fn prepare_for_run(title: &Title) -> Result<PathBuf, String> {
    if title.path.is_file() && appx::is_package_file(&title.path) {
        appx::extract_all(&title.path)?;
    }
    Ok(title.executable.clone())
}

/// The folder a title is installed in: the package root (the folder with
/// `AppxManifest.xml`) when the executable is in a package, even in a
/// subfolder of it; otherwise the executable's own folder.
pub fn install_root(exe: &Path) -> PathBuf {
    let dir = exe.parent().unwrap_or(Path::new("."));
    dir.ancestors()
        .find(|d| d.join("AppxManifest.xml").is_file())
        .unwrap_or(dir)
        .to_path_buf()
}

/// Find titles under `root`: package directories (anything with an
/// AppxManifest.xml), package files (.appx/.msix and bundles) and loose
/// `.exe` files outside packages.
pub fn scan(root: &Path, max_depth: usize) -> Vec<Title> {
    let mut out = Vec::new();
    scan_dir(root, max_depth, &mut out);
    out.sort_by_key(|t| t.name.to_lowercase());
    out
}

fn scan_dir(dir: &Path, depth: usize, out: &mut Vec<Title>) {
    if dir.join("AppxManifest.xml").is_file() {
        if let Ok(t) = open(dir) {
            out.push(t);
        }
        return; // don't list a package's own executables separately
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            if depth > 0 {
                scan_dir(&p, depth - 1, out);
            }
        } else if appx::is_package_file(&p) || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            if let Ok(t) = open(&p) {
                out.push(t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10">
  <Identity Name="Example.Game" Publisher="CN=Someone &amp; Co" Version="1.2.3.0" />
  <Properties>
    <DisplayName>Example Game</DisplayName>
    <PublisherDisplayName>ms-resource:Publisher</PublisherDisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>
  <Applications>
    <Application Id="App" Executable="bin\Game.exe" EntryPoint="Game.App">
      <uap:VisualElements DisplayName="Example" Square150x150Logo="Assets\Square150x150Logo.png"
        Square44x44Logo="Assets\Small.png" BackgroundColor="#1E1E1E" Description="x" />
    </Application>
  </Applications>
</Package>"##;

    #[test]
    fn parses_manifest() {
        let m = Manifest::parse(SAMPLE).unwrap();
        assert_eq!(m.identity_name, "Example.Game");
        assert_eq!(m.version, "1.2.3.0");
        assert_eq!(m.publisher, "CN=Someone & Co");
        assert_eq!(m.title(), "Example Game");
        assert_eq!(m.publisher_display_name, None);
        assert_eq!(m.logo.as_deref(), Some("Assets/StoreLogo.png"));
        assert_eq!(m.app_id.as_deref(), Some("App"));
        assert_eq!(m.executable, "bin/Game.exe");
        assert_eq!(m.tile_logo.as_deref(), Some("Assets/Square150x150Logo.png"));
        assert_eq!(m.tile_background.as_deref(), Some("#1E1E1E"));
    }

    #[test]
    fn title_falls_back_to_identity_without_a_display_name() {
        let xml = SAMPLE.replace("<DisplayName>Example Game</DisplayName>", "");
        let manifest = Manifest::parse(&xml).unwrap();
        assert_eq!(manifest.title(), "Example.Game");
    }

    #[test]
    fn picks_largest_qualified_resource() {
        let names: Vec<String> = [
            "Assets/Logo.scale-100.png",
            "Assets/Logo.scale-200.png",
            "Assets/Other.png",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            best_resource("Assets\\Logo.png", &names).as_deref(),
            Some("Assets/Logo.scale-200.png")
        );
        assert_eq!(
            best_resource("Assets/other.png", &names).as_deref(),
            Some("Assets/Other.png")
        );
        assert_eq!(best_resource("Assets/Missing.png", &names), None);
    }

    #[test]
    fn rejects_manifest_without_application() {
        assert!(Manifest::parse("<Package><Identity Name=\"x\"/></Package>").is_err());
    }
}
