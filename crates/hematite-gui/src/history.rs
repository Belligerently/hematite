// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-title play history, stored next to the settings in `history.toml`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// Unix seconds of the last launch.
    pub last_played: Option<u64>,
    pub play_seconds: u64,
    pub runs: u32,
    /// Exit code of the last run (None if killed by a signal).
    pub last_exit: Option<i32>,
    /// Missing functions the last run hit.
    pub last_missing: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// Keyed by the title's path.
    titles: BTreeMap<String, Entry>,
}

fn path() -> PathBuf {
    crate::settings::config_dir().join("history.toml")
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl History {
    pub fn load() -> History {
        let p = path();
        let Ok(text) = std::fs::read_to_string(&p) else {
            return Default::default();
        };
        toml::from_str(&text).unwrap_or_else(|e| {
            // Keep the unreadable file rather than overwriting it on the next save.
            let backup = p.with_extension("toml.bad");
            let _ = std::fs::rename(&p, &backup);
            eprintln!(
                "hematite-gui: {} unreadable ({e}); moved to {}",
                p.display(),
                backup.display()
            );
            Default::default()
        })
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("toml.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }

    pub fn get(&self, title: &Path) -> Option<&Entry> {
        self.titles.get(&title.to_string_lossy().into_owned())
    }

    pub fn record(&mut self, title: &Path, started: u64, seconds: u64, exit: Option<i32>, missing: Vec<String>) {
        let e = self.titles.entry(title.to_string_lossy().into_owned()).or_default();
        e.last_played = Some(started);
        e.play_seconds += seconds;
        e.runs += 1;
        e.last_exit = exit;
        e.last_missing = missing;
    }
}

/// "just now", "5 minutes ago", "yesterday", "3 days ago", ...
pub fn ago(unix: u64) -> String {
    let d = now().saturating_sub(unix);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => plural(d / 60, "minute"),
        3600..=86_399 => plural(d / 3600, "hour"),
        86_400..=172_799 => "yesterday".into(),
        _ if d < 86_400 * 30 => plural(d / 86_400, "day"),
        _ if d < 86_400 * 365 => plural(d / (86_400 * 30), "month"),
        _ => plural(d / (86_400 * 365), "year"),
    }
}

fn plural(n: u64, unit: &str) -> String {
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// "42s", "12m", "3h 05m"
pub fn duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        _ => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_round_trips() {
        let mut h = History::default();
        h.record(Path::new("/g/a.appx"), 100, 30, Some(0), vec![]);
        h.record(Path::new("/g/a.appx"), 200, 15, Some(70), vec!["x.dll!F".into()]);
        let e = h.get(Path::new("/g/a.appx")).unwrap();
        assert_eq!(
            (e.runs, e.play_seconds, e.last_played, e.last_exit),
            (2, 45, Some(200), Some(70))
        );
        let text = toml::to_string_pretty(&h).unwrap();
        let back: History = toml::from_str(&text).unwrap();
        assert_eq!(back.get(Path::new("/g/a.appx")), Some(e));
    }

    #[test]
    fn formats_times() {
        assert_eq!(duration(42), "42s");
        assert_eq!(duration(3 * 3600 + 5 * 60), "3h 05m");
        assert_eq!(ago(now() - 120), "2 minutes ago");
        assert_eq!(ago(now() - 3 * 86_400), "3 days ago");
    }
}
