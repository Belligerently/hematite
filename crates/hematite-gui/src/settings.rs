// SPDX-License-Identifier: GPL-3.0-or-later
//! User settings, stored as TOML in `$XDG_CONFIG_HOME/hematite/settings.toml`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

/// Accent color presets. `Custom` uses [`Settings::custom_accent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    Hematite,
    Rose,
    Amber,
    Emerald,
    Teal,
    Cobalt,
    Amethyst,
    Graphite,
    Custom,
}

impl Accent {
    pub const PRESETS: [Accent; 8] = [
        Accent::Hematite,
        Accent::Rose,
        Accent::Amber,
        Accent::Emerald,
        Accent::Teal,
        Accent::Cobalt,
        Accent::Amethyst,
        Accent::Graphite,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Accent::Hematite => "Hematite",
            Accent::Rose => "Rose",
            Accent::Amber => "Amber",
            Accent::Emerald => "Emerald",
            Accent::Teal => "Teal",
            Accent::Cobalt => "Cobalt",
            Accent::Amethyst => "Amethyst",
            Accent::Graphite => "Graphite",
            Accent::Custom => "Custom",
        }
    }

    /// Base RGB for presets (dark-theme tuned; the light theme darkens it).
    pub fn rgb(self, custom: [u8; 3]) -> [u8; 3] {
        match self {
            Accent::Hematite => [0xc8, 0x4b, 0x3c],
            Accent::Rose => [0xd9, 0x4a, 0x7a],
            Accent::Amber => [0xd9, 0x8a, 0x1f],
            Accent::Emerald => [0x2f, 0xa8, 0x6a],
            Accent::Teal => [0x1f, 0x9e, 0xa8],
            Accent::Cobalt => [0x3d, 0x74, 0xe0],
            Accent::Amethyst => [0x8e, 0x5c, 0xd9],
            Accent::Graphite => [0x7d, 0x82, 0x8e],
            Accent::Custom => custom,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CardSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl CardSize {
    /// Minimum card width in the library grid.
    pub fn min_width(self) -> f32 {
        match self {
            CardSize::Small => 170.0,
            CardSize::Medium => 220.0,
            CardSize::Large => 300.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LibraryView {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LibrarySort {
    #[default]
    Name,
    Recent,
    Compatibility,
}

/// Where the app looks for updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    /// Tagged GitHub releases.
    #[default]
    Releases,
    /// Every build of `main` that passes CI.
    Ci,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folders scanned for packages and executables.
    pub library_dirs: Vec<PathBuf>,
    /// How many directory levels below each library folder to search.
    pub scan_depth: usize,
    pub theme: Theme,
    pub accent: Accent,
    /// RGB used when `accent` is `Custom`.
    pub custom_accent: [u8; 3],
    /// Interface zoom factor (1.0 = 100%).
    pub ui_scale: f32,
    pub card_size: CardSize,
    /// Crystal-shard pattern on generated cover art.
    pub cover_patterns: bool,
    /// Hover lifts, toggle slides and other transitions.
    pub animations: bool,
    pub library_view: LibraryView,
    pub library_sort: LibrarySort,
    /// Load titles away from their preferred base (tests the relocator).
    pub force_relocate: bool,
    /// Older log lines are dropped past this many.
    pub max_log_lines: usize,
    /// The folder titles see as a USB drive (`E:\`); `None` uses the
    /// default under `~/.local/share/hematite/usb`.
    pub usb_drive: Option<PathBuf>,
    /// Look for a new Hematite release at startup.
    pub check_updates: bool,
    pub update_channel: UpdateChannel,
    /// Download and install updates from `update_channel` without asking;
    /// they apply at the next start.
    pub auto_install: bool,
    /// A release the user chose to skip; no pop-up for it at startup.
    pub skipped_update: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            library_dirs: Vec::new(),
            scan_depth: 3,
            theme: Theme::System,
            accent: Accent::Hematite,
            custom_accent: [0x4f, 0x8c, 0xc9],
            ui_scale: 1.0,
            card_size: CardSize::Medium,
            cover_patterns: true,
            animations: true,
            library_view: LibraryView::Grid,
            library_sort: LibrarySort::Name,
            force_relocate: false,
            max_log_lines: 20_000,
            usb_drive: None,
            check_updates: true,
            update_channel: UpdateChannel::Releases,
            auto_install: false,
            skipped_update: None,
        }
    }
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("hematite")
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.toml")
}

impl Settings {
    /// The USB drive folder in effect.
    pub fn usb_drive(&self) -> PathBuf {
        self.usb_drive
            .clone()
            .unwrap_or_else(hematite_kernel::default_usb_drive)
    }

    /// Load settings, falling back to defaults if the file is missing or broken.
    /// A broken file is reported in the returned message rather than overwritten silently.
    pub fn load() -> (Settings, Option<String>) {
        let path = settings_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<Settings>(&text) {
                Ok(mut s) => {
                    // Automatic installs need update checks.
                    s.auto_install &= s.check_updates;
                    (s, None)
                }
                Err(e) => (Settings::default(), Some(format!("{}: {e}", path.display()))),
            },
            Err(_) => (Settings::default(), None),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path();
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        // Write then rename so a crash never leaves a half-written file.
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_fills_missing_fields() {
        let mut s = Settings::default();
        s.library_dirs.push("/games".into());
        s.theme = Theme::Dark;
        s.accent = Accent::Custom;
        s.custom_accent = [1, 2, 3];
        s.ui_scale = 1.25;
        let text = toml::to_string_pretty(&s).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), s);

        let partial: Settings = toml::from_str("force_relocate = true").unwrap();
        assert!(partial.force_relocate);
        assert_eq!(partial.scan_depth, 3);
    }
}
