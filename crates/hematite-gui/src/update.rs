// SPDX-License-Identifier: GPL-3.0-or-later
//! Updates from GitHub releases: check for a newer version, then download,
//! verify and install it next to the running binaries.
//!
//! The release workflow publishes `hematite-<version>-linux-<arch>.tar.gz`
//! with a `.sha256` file beside it (see .github/workflows/release.yml). An
//! update downloads both, checks the hash, unpacks the archive into a staging
//! folder beside the binaries and renames each file over the old one. Linux
//! lets a running program's file be replaced this way: the old process keeps
//! its copy until it exits, and the next start runs the new one.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use sha2::{Digest, Sha256};

/// The GitHub repository releases come from.
pub const REPO: &str = "Belligerently/hematite";

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// The rolling pre-release CI publishes each passing build of `main` to.
pub const CI_TAG: &str = "ci-latest";

pub use crate::settings::UpdateChannel as Channel;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub channel: Channel,
    /// Version without the leading `v`, e.g. `2026.12.3`, or a CI build's
    /// `2026.12.4-dev+abc1234`.
    pub version: String,
    /// Release notes (Markdown), without the build table.
    pub notes: String,
    /// The release page on GitHub.
    pub page: String,
    /// The archive for this machine, if the release has one.
    pub archive: Option<Asset>,
    pub checksum: Option<Asset>,
}

#[derive(Clone, Debug)]
pub enum Status {
    Idle,
    Checking,
    /// A check found nothing newer.
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        done: u64,
        total: u64,
        started: Instant,
    },
    Installing(Release),
    /// Installed; the next start runs it.
    Installed(Release),
    Failed {
        release: Option<Release>,
        error: String,
    },
}

/// Runs checks and installs on background threads; the UI polls `status`.
pub struct Updater {
    shared: Arc<Mutex<Status>>,
    /// Whether the update dialog is open.
    pub dialog: bool,
    /// The last check was asked for (so "up to date" and errors are shown).
    pub manual: bool,
    /// A check is running whose result `take_result` hasn't returned yet.
    awaiting: bool,
    /// An install is running whose result `take_install_result` hasn't
    /// returned yet.
    installing: bool,
    /// The running install was started without asking (auto-install).
    pub auto: bool,
    /// When the last check started.
    pub last_check: Option<Instant>,
    /// The last version the dialog popped up for on its own, so periodic
    /// checks don't keep reopening it.
    pub offered: Option<String>,
}

impl Updater {
    pub fn new() -> Self {
        Updater {
            shared: Arc::new(Mutex::new(Status::Idle)),
            dialog: false,
            manual: false,
            awaiting: false,
            installing: false,
            auto: false,
            last_check: None,
            offered: None,
        }
    }

    /// The outcome of the last install, once, when it finishes.
    pub fn take_install_result(&mut self) -> Option<Status> {
        if !self.installing {
            return None;
        }
        let s = self.status();
        if !matches!(s, Status::Installed(_) | Status::Failed { .. }) {
            return None;
        }
        self.installing = false;
        Some(s)
    }

    /// An update is installed and waits for a restart.
    pub fn installed(&self) -> bool {
        matches!(self.status(), Status::Installed(_))
    }

    /// The outcome of the last check, once, when it finishes.
    pub fn take_result(&mut self) -> Option<Status> {
        if !self.awaiting {
            return None;
        }
        let s = self.status();
        if matches!(s, Status::Checking) {
            return None;
        }
        self.awaiting = false;
        Some(s)
    }

    pub fn status(&self) -> Status {
        self.shared.lock().unwrap().clone()
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.status(),
            Status::Checking | Status::Downloading { .. } | Status::Installing(_)
        )
    }

    /// Look for a newer release than this build.
    pub fn check(&mut self, ctx: &egui::Context, channel: Channel, manual: bool) {
        if self.busy() {
            return;
        }
        // Once an update is installed, checking again would offer the same
        // version (this process is still the old one).
        if self.installed() {
            return;
        }
        self.manual = manual;
        self.awaiting = true;
        self.last_check = Some(Instant::now());
        *self.shared.lock().unwrap() = Status::Checking;
        let shared = self.shared.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let status = match latest_release(channel) {
                Ok(r) if is_update(channel, &r.version, crate::VERSION) => Status::Available(r),
                Ok(_) => Status::UpToDate,
                Err(error) => Status::Failed { release: None, error },
            };
            *shared.lock().unwrap() = status;
            ctx.request_repaint();
        });
    }

    /// Download, verify and install `release`.
    pub fn install(&mut self, ctx: &egui::Context, release: Release) {
        if self.busy() {
            return;
        }
        self.installing = true;
        *self.shared.lock().unwrap() = Status::Downloading {
            release: release.clone(),
            done: 0,
            total: release.archive.as_ref().map_or(0, |a| a.size),
            started: Instant::now(),
        };
        let shared = self.shared.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = install(&release, &shared, &ctx);
            *shared.lock().unwrap() = match result {
                Ok(()) => Status::Installed(release),
                Err(error) => Status::Failed {
                    release: Some(release),
                    error,
                },
            };
            ctx.request_repaint();
        });
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        // A connection that goes quiet fails instead of hanging the update.
        .timeout_per_read(Some(Duration::from_secs(60)))
        .user_agent(format!("hematite-gui/{}", crate::VERSION))
        .build()
        .into()
}

/// The newest release on `channel`, from the GitHub API, or from
/// `HEMATITE_UPDATE_URL` (a URL serving the same JSON, for testing).
fn latest_release(channel: Channel) -> Result<Release, String> {
    let url = std::env::var("HEMATITE_UPDATE_URL").unwrap_or_else(|_| match channel {
        Channel::Releases => format!("https://api.github.com/repos/{REPO}/releases/latest"),
        Channel::Ci => format!("https://api.github.com/repos/{REPO}/releases/tags/{CI_TAG}"),
    });
    let mut resp = agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .call()
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    let text = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Could not read the release list: {e}"))?;
    parse_release(&text, std::env::consts::ARCH)
}

/// Pick the fields we need out of a GitHub release JSON object.
fn parse_release(json: &str, arch: &str) -> Result<Release, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("Unexpected reply from GitHub: {e}"))?;
    let tag = v["tag_name"].as_str().ok_or("The release has no tag")?;
    // CI builds share one tag; the build's version is in the release title,
    // "Hematite CI build 2026.12.4-dev+abc1234", and the files are named
    // hematite-ci-linux-<arch>.tar.gz.
    let channel = if tag == CI_TAG { Channel::Ci } else { Channel::Releases };
    let (version, file_version) = match channel {
        Channel::Releases => {
            let v = tag.trim_start_matches('v').to_string();
            (v.clone(), v)
        }
        Channel::Ci => (
            v["name"]
                .as_str()
                .and_then(|n| n.rsplit(' ').next())
                .filter(|n| parse_version(n).is_some())
                .ok_or("The CI build has no version in its title")?
                .to_string(),
            "ci".to_string(),
        ),
    };
    let assets: Vec<Asset> = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|a| {
                    Some(Asset {
                        name: a["name"].as_str()?.to_string(),
                        url: a["browser_download_url"].as_str()?.to_string(),
                        size: a["size"].as_u64().unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let archive_name = format!("hematite-{file_version}-linux-{arch}.tar.gz");
    let find = |name: &str| assets.iter().find(|a| a.name == name).cloned();
    let body = v["body"].as_str().unwrap_or("").replace("\r\n", "\n");
    let notes = match body.find("\n## Build") {
        Some(i) => body[..i].trim_end().to_string(),
        None => body.trim_end().to_string(),
    };
    Ok(Release {
        channel,
        notes,
        page: v["html_url"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("https://github.com/{REPO}/releases/tag/{tag}")),
        archive: find(&archive_name),
        checksum: find(&format!("{archive_name}.sha256")),
        version,
    })
}

/// Split `2026.12.3-dev+abc` into ([2026, 12, 3], is a release).
fn parse_version(v: &str) -> Option<(Vec<u64>, bool)> {
    let v = v.trim().trim_start_matches('v');
    let end = v.find(['-', '+']).unwrap_or(v.len());
    let nums = v[..end]
        .split('.')
        .map(|n| n.parse().ok())
        .collect::<Option<Vec<u64>>>()?;
    Some((nums, !v[end..].starts_with('-')))
}

/// Is release `latest` newer than the running build `current`? A dev build
/// of a version counts as older than that version's release.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (Some((l, l_rel)), Some((c, c_rel))) = (parse_version(latest), parse_version(current)) else {
        return false;
    };
    match l.cmp(&c) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => l_rel && !c_rel,
    }
}

/// The commit a dev build was made from: `abc1234` from `2026.12.4-dev+abc1234.dirty`.
fn commit(v: &str) -> Option<&str> {
    let hash = v.split_once('+')?.1;
    Some(hash.split('.').next().unwrap_or(hash))
}

/// Should the newest build on `channel` replace the running `current`?
pub fn is_update(channel: Channel, latest: &str, current: &str) -> bool {
    match channel {
        Channel::Releases => is_newer(latest, current),
        // CI builds come from main, in order: any other commit is newer
        // unless it's for an older version than this build (a release made
        // after it, or a build from before the version was bumped).
        Channel::Ci => {
            let (Some((l, _)), Some((c, c_rel))) = (parse_version(latest), parse_version(current)) else {
                return false;
            };
            if commit(latest).is_some() && commit(latest) == commit(current) {
                return false;
            }
            match l.cmp(&c) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Less => false,
                std::cmp::Ordering::Equal => !c_rel,
            }
        }
    }
}

/// Built by the project's CI or release workflow (`HEMATITE_PREBUILT=1`),
/// rather than from source on this machine.
const PREBUILT: bool = matches!(env!("HEMATITE_PREBUILT").as_bytes(), b"1");

/// Where an update would be installed, or why it can't be.
pub fn install_dir() -> Result<PathBuf, String> {
    if crate::VERSION.contains("-dev") && !PREBUILT {
        return Err("This is a development build. Update it with git pull and cargo build.".into());
    }
    let exe = std::env::current_exe().map_err(|e| format!("Could not find the running program: {e}"))?;
    let exe = exe.canonicalize().unwrap_or(exe);
    let dir = exe.parent().ok_or("The running program has no folder")?.to_path_buf();
    let probe = dir.join(".hematite-write-test");
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            Ok(dir)
        }
        Err(e) => Err(format!(
            "Hematite can't write to {} ({e}). Update it the way you installed it.",
            dir.display()
        )),
    }
}

fn install(release: &Release, shared: &Arc<Mutex<Status>>, ctx: &egui::Context) -> Result<(), String> {
    install_into(&install_dir()?, release, shared, ctx)
}

fn install_into(dir: &Path, release: &Release, shared: &Arc<Mutex<Status>>, ctx: &egui::Context) -> Result<(), String> {
    let archive = release
        .archive
        .as_ref()
        .ok_or_else(|| format!("This release has no download for linux-{}.", std::env::consts::ARCH))?;
    let agent = agent();

    // The expected hash first: it's tiny, and there's no point downloading
    // the archive if it's missing.
    let expected = match &release.checksum {
        Some(c) => {
            let text = agent
                .get(&c.url)
                .call()
                .map_err(|e| format!("Could not download the checksum: {e}"))?
                .body_mut()
                .read_to_string()
                .map_err(|e| format!("Could not read the checksum: {e}"))?;
            text.split_whitespace()
                .next()
                .ok_or("The checksum file is empty")?
                .to_ascii_lowercase()
        }
        // Releases and CI builds always publish one; without it the download
        // can't be trusted (e.g. a CI build caught mid-publish).
        None => return Err("This release has no checksum yet. Try again in a few minutes.".into()),
    };

    let staging = dir.join(".hematite-update");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    let result = (|| {
        let tarball = staging.join(&archive.name);
        let mut resp = agent
            .get(&archive.url)
            .call()
            .map_err(|e| format!("Could not download {}: {e}", archive.name))?;
        let total = resp.body().content_length().unwrap_or(archive.size);
        let mut reader = resp.body_mut().as_reader();
        let mut file = std::fs::File::create(&tarball).map_err(|e| format!("{}: {e}", tarball.display()))?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        let mut last_paint = Instant::now();
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("Download interrupted: {e}"))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| format!("{}: {e}", tarball.display()))?;
            hasher.update(&buf[..n]);
            done += n as u64;
            if let Status::Downloading { done: d, total: t, .. } = &mut *shared.lock().unwrap() {
                *d = done;
                *t = total;
            }
            if last_paint.elapsed() > Duration::from_millis(50) {
                ctx.request_repaint();
                last_paint = Instant::now();
            }
        }
        drop(file);
        if total > 0 && done != total {
            return Err(format!("Download incomplete: got {done} of {total} bytes."));
        }

        *shared.lock().unwrap() = Status::Installing(release.clone());
        ctx.request_repaint();
        let got = hex(&hasher.finalize());
        {
            let want = expected;
            if got != want {
                return Err(format!(
                    "The download is damaged (SHA-256 {got}, expected {want}). Nothing was changed."
                ));
            }
        }

        let files = unpack(&tarball, &staging.join("files"))?;
        if !files.iter().any(|f| f == "hematite-gui") {
            return Err("The archive has no hematite-gui. Nothing was changed.".into());
        }
        for name in &files {
            let to = dir.join(name);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::rename(staging.join("files").join(name), &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Unpack the regular files under the archive's top folder into `to`,
/// keeping their folders below it (`dlls/...`). Links and paths with `..`
/// or roots are skipped. Returns the paths, relative to `to`.
fn unpack(tarball: &Path, to: &Path) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let file = std::fs::File::open(tarball).map_err(|e| format!("{}: {e}", tarball.display()))?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
    let mut names = Vec::new();
    let bad = |e: std::io::Error| format!("The archive is damaged: {e}");
    for entry in archive.entries().map_err(bad)? {
        let mut entry = entry.map_err(bad)?;
        if entry.header().entry_type() != tar::EntryType::Regular {
            continue;
        }
        let path = entry.path().map_err(bad)?.into_owned();
        let parts: Vec<_> = path.components().collect();
        if parts.len() < 2 || !parts.iter().all(|c| matches!(c, Component::Normal(_))) {
            continue;
        }
        let rel: PathBuf = parts[1..].iter().collect();
        let Some(name) = rel.to_str().map(str::to_string) else {
            continue;
        };
        let out = to.join(&rel);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut f = std::fs::File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        std::io::copy(&mut entry, &mut f).map_err(bad)?;
        let mode = entry.header().mode().unwrap_or(0o644) & 0o777;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode))
            .map_err(|e| format!("{}: {e}", out.display()))?;
        names.push(name);
    }
    Ok(names)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Start the freshly installed GUI with the same arguments.
pub fn restart() -> Result<(), String> {
    let exe = crate::self_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(&exe)
        .args(std::env::args_os().skip(1))
        .spawn()
        .map(drop)
        .map_err(|e| format!("{}: {e}", exe.display()))
}

/// `12.3 MB`, `840 KB`.
pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{:.0} KB", (b / 1e3).max(1.0))
    }
}

/// One line of release notes, ready to draw.
#[derive(Debug, PartialEq)]
pub enum NoteLine {
    Heading(String),
    Bullet(String),
    Text(String),
    Gap,
}

/// A small Markdown reading for release notes: headings, bullets and
/// paragraphs, with links, emphasis and code marks reduced to their text.
pub fn note_lines(md: &str) -> Vec<NoteLine> {
    let mut out = Vec::new();
    for line in md.lines() {
        let t = line.trim();
        let item = if t.is_empty() {
            if matches!(out.last(), None | Some(NoteLine::Gap)) {
                continue;
            }
            NoteLine::Gap
        } else if let Some(h) = t.strip_prefix('#') {
            NoteLine::Heading(plain(h.trim_start_matches('#').trim()))
        } else if let Some(b) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            NoteLine::Bullet(plain(b))
        } else if t.starts_with('|') {
            continue;
        } else {
            // A soft-wrapped line continues the bullet or paragraph above it.
            if let Some(NoteLine::Bullet(prev) | NoteLine::Text(prev)) = out.last_mut() {
                prev.push(' ');
                prev.push_str(&plain(t));
                continue;
            }
            NoteLine::Text(plain(t))
        };
        out.push(item);
    }
    while matches!(out.last(), Some(NoteLine::Gap)) {
        out.pop();
    }
    out
}

fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    // [text](url) → text
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        match after.find("](").and_then(|c| after[c..].find(')').map(|e| (c, c + e))) {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end + 1..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_versions() {
        assert!(is_newer("2026.12.3", "2026.12.2"));
        assert!(is_newer("v2027.1.1", "2026.12.9"));
        assert!(is_newer("2026.12.10", "2026.12.9"));
        assert!(!is_newer("2026.12.2", "2026.12.2"));
        assert!(!is_newer("2026.12.2", "2026.12.3"));
        // A dev build is older than its own release, newer than the last one.
        assert!(is_newer("2026.12.3", "2026.12.3-dev+3f504fb"));
        assert!(!is_newer("2026.12.2", "2026.12.3-dev+3f504fb.dirty"));
        assert!(!is_newer("garbage", "2026.12.2"));
    }

    #[test]
    fn ci_builds() {
        let ci = Channel::Ci;
        // Another commit of the same version, or a later version.
        assert!(is_update(ci, "2026.12.4-dev+bbbbbbb", "2026.12.4-dev+aaaaaaa"));
        assert!(is_update(ci, "2026.12.4-dev+bbbbbbb", "2026.12.3"));
        // The same commit, a CI build older than the release you have, or
        // one from before the version bump.
        assert!(!is_update(ci, "2026.12.4-dev+aaaaaaa", "2026.12.4-dev+aaaaaaa.dirty"));
        assert!(!is_update(ci, "2026.12.3-dev+bbbbbbb", "2026.12.3"));
        assert!(!is_update(ci, "2026.12.3-dev+bbbbbbb", "2026.12.4-dev+aaaaaaa"));
        // Releases ignore CI versions' commits.
        assert!(!is_update(Channel::Releases, "2026.12.3", "2026.12.4-dev+aaaaaaa"));

        let json = r#"{
            "tag_name": "ci-latest",
            "name": "Hematite CI build 2026.12.4-dev+bbbbbbb",
            "html_url": "https://github.com/Belligerently/hematite/releases/tag/ci-latest",
            "body": "Built from main.",
            "assets": [
                {"name": "hematite-ci-linux-x86_64.tar.gz", "browser_download_url": "https://x/c.tar.gz", "size": 5},
                {"name": "hematite-ci-linux-x86_64.tar.gz.sha256", "browser_download_url": "https://x/c.sha256", "size": 9}
            ]
        }"#;
        let r = parse_release(json, "x86_64").unwrap();
        assert_eq!(r.channel, Channel::Ci);
        assert_eq!(r.version, "2026.12.4-dev+bbbbbbb");
        assert_eq!(r.archive.unwrap().url, "https://x/c.tar.gz");
        assert_eq!(r.checksum.unwrap().url, "https://x/c.sha256");
    }

    #[test]
    fn release_json() {
        let json = r#"{
            "tag_name": "v2026.12.3",
            "html_url": "https://github.com/Belligerently/hematite/releases/tag/v2026.12.3",
            "body": "Direct3D 11.\r\n\r\n## Build\r\n\r\n| Commit | x |",
            "assets": [
                {"name": "hematite-2026.12.3-linux-x86_64.tar.gz", "browser_download_url": "https://x/a.tar.gz", "size": 1234},
                {"name": "hematite-2026.12.3-linux-x86_64.tar.gz.sha256", "browser_download_url": "https://x/a.sha256", "size": 99}
            ]
        }"#;
        let r = parse_release(json, "x86_64").unwrap();
        assert_eq!(r.version, "2026.12.3");
        assert_eq!(r.notes, "Direct3D 11.");
        assert_eq!(r.archive.as_ref().unwrap().size, 1234);
        assert_eq!(r.checksum.as_ref().unwrap().url, "https://x/a.sha256");
        // No ARM64 build in this release.
        assert!(parse_release(json, "aarch64").unwrap().archive.is_none());
    }

    #[test]
    fn notes_markdown() {
        let lines = note_lines(
            "# Hematite\n\nRuns **RetroArch** on\n[Direct3D](https://x) 11.\n\n\n- `E:` drive\n* fixes for\n  wrapped lines\n",
        );
        assert_eq!(
            lines,
            vec![
                NoteLine::Heading("Hematite".into()),
                NoteLine::Gap,
                NoteLine::Text("Runs RetroArch on Direct3D 11.".into()),
                NoteLine::Gap,
                NoteLine::Bullet("E: drive".into()),
                NoteLine::Bullet("fixes for wrapped lines".into()),
            ]
        );
    }

    /// A tiny HTTP server answering every request for `path` with `body`.
    fn serve(files: Vec<(String, Vec<u8>)>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut req = [0u8; 4096];
                let n = stream.read(&mut req).unwrap_or(0);
                let line = String::from_utf8_lossy(&req[..n])
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string();
                let path = line.split(' ').nth(1).unwrap_or("");
                match files.iter().find(|(p, _)| p == path) {
                    Some((_, body)) => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(body);
                    }
                    None => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                }
            }
        });
        format!("http://{addr}")
    }

    fn tarball(files: &[(&str, u32, &[u8])]) -> Vec<u8> {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), Default::default()));
        for (path, mode, data) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(*mode);
            h.set_cksum();
            b.append_data(&mut h, path, *data).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    fn release(base: &str, sum: Option<String>) -> Release {
        Release {
            channel: Channel::Releases,
            version: "9999.1.1".into(),
            notes: String::new(),
            page: String::new(),
            archive: Some(Asset {
                name: "hematite-9999.1.1-linux-x86_64.tar.gz".into(),
                url: format!("{base}/a.tar.gz"),
                size: 0,
            }),
            checksum: sum.map(|_| Asset {
                name: "sum".into(),
                url: format!("{base}/a.sha256"),
                size: 0,
            }),
        }
    }

    #[test]
    fn installs_over_old_files_and_rejects_damaged_downloads() {
        let gz = tarball(&[
            ("hematite-9999.1.1-linux-x86_64/hematite-gui", 0o755, b"new gui"),
            ("hematite-9999.1.1-linux-x86_64/hematite", 0o755, b"new cli"),
        ]);
        let good = format!("{}  hematite-9999.1.1-linux-x86_64.tar.gz\n", hex(&Sha256::digest(&gz)));
        let base = serve(vec![
            ("/a.tar.gz".into(), gz.clone()),
            ("/a.sha256".into(), good.clone().into_bytes()),
            ("/bad.sha256".into(), format!("{}  x\n", "0".repeat(64)).into_bytes()),
        ]);
        let dir = std::env::temp_dir().join(format!("hematite-install-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hematite-gui"), b"old gui").unwrap();
        let ctx = egui::Context::default();

        // A wrong checksum changes nothing.
        let mut bad = release(&base, Some(String::new()));
        bad.checksum.as_mut().unwrap().url = format!("{base}/bad.sha256");
        let shared = Arc::new(Mutex::new(Status::Idle));
        let err = install_into(&dir, &bad, &shared, &ctx).unwrap_err();
        assert!(err.contains("damaged"), "{err}");
        assert_eq!(std::fs::read(dir.join("hematite-gui")).unwrap(), b"old gui");
        assert!(!dir.join(".hematite-update").exists());

        // The right one installs both binaries and reports progress.
        let good = release(&base, Some(String::new()));
        let shared = Arc::new(Mutex::new(Status::Downloading {
            release: good.clone(),
            done: 0,
            total: 0,
            started: Instant::now(),
        }));
        install_into(&dir, &good, &shared, &ctx).unwrap();
        assert_eq!(std::fs::read(dir.join("hematite-gui")).unwrap(), b"new gui");
        assert_eq!(std::fs::read(dir.join("hematite")).unwrap(), b"new cli");
        assert!(matches!(*shared.lock().unwrap(), Status::Installing(_)));
        assert!(!dir.join(".hematite-update").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unpack_keeps_files_below_the_top_folder() {
        let dir = std::env::temp_dir().join(format!("hematite-unpack-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tarball = dir.join("t.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(std::fs::File::create(&tarball).unwrap(), Default::default());
            let mut b = tar::Builder::new(gz);
            for (path, mode) in [
                ("hematite-1/hematite-gui", 0o755),
                ("hematite-1/README.md", 0o644),
                ("hematite-1/sub/nested", 0o644),
            ] {
                let mut h = tar::Header::new_gnu();
                h.set_size(3);
                h.set_mode(mode);
                h.set_cksum();
                b.append_data(&mut h, path, &b"abc"[..]).unwrap();
            }
            b.into_inner().unwrap().finish().unwrap();
        }
        let out = dir.join("out");
        let mut names = unpack(&tarball, &out).unwrap();
        names.sort();
        assert_eq!(names, ["README.md", "hematite-gui", "sub/nested"]);
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(out.join("hematite-gui"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
