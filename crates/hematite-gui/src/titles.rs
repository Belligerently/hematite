// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-title options, stored next to the settings in `titles.toml`, and
//! applied to the guest process as environment variables when it starts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Which kind of device a title is told it runs on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Device {
    /// An Xbox One X (`Windows.Xbox`), the default.
    #[default]
    Xbox,
    /// A Windows PC (`Windows.Desktop`): for titles whose Xbox code paths
    /// need something Hematite lacks (RetroArch requires Direct3D on Xbox).
    Desktop,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleOptions {
    pub device: Device,
    /// Run without sound.
    pub mute: bool,
    /// Extra environment for the guest process, one `NAME=value` per line
    /// (e.g. `HEMATITE_TRACE_WINRT=1`).
    pub environment: String,
}

impl TitleOptions {
    /// The environment variables these options set.
    pub fn env_vars(&self) -> Vec<(String, String)> {
        let mut vars = Vec::new();
        if self.device == Device::Desktop {
            vars.push(("HEMATITE_DEVICE_FAMILY".into(), "Windows.Desktop".into()));
        }
        if self.mute {
            vars.push(("HEMATITE_AUDIO".into(), "off".into()));
        }
        vars.extend(parse_environment(&self.environment));
        vars
    }
}

/// `NAME=value` lines; blank lines and `#` comments are skipped, and lines
/// without a valid name are ignored.
pub fn parse_environment(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect()
}

/// Lines of `text` that `parse_environment` would ignore.
pub fn invalid_environment_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter(|l| parse_environment(l).is_empty())
        .map(str::to_string)
        .collect()
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleSettings {
    /// Keyed by the title's path. Titles at their defaults aren't stored.
    titles: BTreeMap<String, TitleOptions>,
}

fn path() -> PathBuf {
    crate::settings::config_dir().join("titles.toml")
}

impl TitleSettings {
    pub fn load() -> TitleSettings {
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

    pub fn get(&self, title: &Path) -> TitleOptions {
        self.titles
            .get(&title.to_string_lossy().into_owned())
            .cloned()
            .unwrap_or_default()
    }

    pub fn set(&mut self, title: &Path, options: TitleOptions) {
        let key = title.to_string_lossy().into_owned();
        if options == TitleOptions::default() {
            self.titles.remove(&key);
        } else {
            self.titles.insert(key, options);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_become_environment() {
        let o = TitleOptions {
            device: Device::Desktop,
            mute: true,
            environment: "# tracing\nHEMATITE_TRACE_WINRT = 1\n\nnot a variable\nBAD NAME=x\n".into(),
        };
        assert_eq!(
            o.env_vars(),
            [
                ("HEMATITE_DEVICE_FAMILY".to_string(), "Windows.Desktop".to_string()),
                ("HEMATITE_AUDIO".to_string(), "off".to_string()),
                ("HEMATITE_TRACE_WINRT".to_string(), "1".to_string()),
            ]
        );
        assert_eq!(
            invalid_environment_lines(&o.environment),
            ["not a variable", "BAD NAME=x"]
        );
        assert!(TitleOptions::default().env_vars().is_empty());
    }

    #[test]
    fn defaults_are_not_stored() {
        let mut s = TitleSettings::default();
        let p = Path::new("/games/a.appx");
        s.set(
            p,
            TitleOptions {
                mute: true,
                ..TitleOptions::default()
            },
        );
        assert!(s.get(p).mute);
        s.set(p, TitleOptions::default());
        assert!(s.titles.is_empty());
        let text = toml::to_string_pretty(&s).unwrap();
        assert!(!text.contains("a.appx"));
    }
}
