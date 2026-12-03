// SPDX-License-Identifier: GPL-3.0-or-later
//! Scripted runs for testing the UI without a person at the keyboard.
//!
//! Set `HEMATITE_GUI_SCREENSHOT=/path/shot.ppm` to save a screenshot and quit.
//! Optional: `HEMATITE_GUI_PAGE=library|title|console|settings`,
//! `HEMATITE_GUI_SELECT=<part of a title name>`, `HEMATITE_GUI_AUTORUN=1` (run the selected
//! title and wait for it to exit before the screenshot),
//! `HEMATITE_GUI_UPDATE=install|progress|restart` (with `HEMATITE_UPDATE_URL`:
//! press "Update now" and shoot when it's done, or partway through the
//! download, or press "Restart now" and let the restarted program shoot).

use std::io::Write;
use std::path::PathBuf;

use eframe::egui;

use crate::app::Page;

pub struct Automation {
    pub page: Page,
    pub select: Option<String>,
    /// `HEMATITE_GUI_UPDATE`: "install", "progress" or "restart".
    pub update: Option<String>,
    autorun: bool,
    started_run: bool,
    path: PathBuf,
    frames: u32,
    settled_frames: u32,
    requested: bool,
}

impl Automation {
    pub fn from_env() -> Option<Automation> {
        let path = PathBuf::from(std::env::var_os("HEMATITE_GUI_SCREENSHOT")?);
        let flag = |k: &str| std::env::var(k).is_ok_and(|v| v == "1");
        let page = match std::env::var("HEMATITE_GUI_PAGE").as_deref() {
            Ok("title") => Page::Title,
            Ok("console") => Page::Console,
            Ok("settings") => Page::Settings,
            _ => Page::Library,
        };
        Some(Automation {
            page,
            select: std::env::var("HEMATITE_GUI_SELECT").ok(),
            update: std::env::var("HEMATITE_GUI_UPDATE").ok(),
            autorun: flag("HEMATITE_GUI_AUTORUN"),
            started_run: false,
            path,
            frames: 0,
            settled_frames: 0,
            requested: false,
        })
    }

    /// True exactly once, on the frame the scripted run should start.
    pub fn should_autorun(&mut self) -> bool {
        if self.autorun && !self.started_run && self.frames >= 2 {
            self.started_run = true;
            return true;
        }
        false
    }

    pub fn tick(&mut self, ctx: &egui::Context, running: bool) {
        self.frames += 1;
        ctx.request_repaint();
        let waiting_for_run = (self.autorun && !self.started_run) || running;
        if waiting_for_run {
            self.settled_frames = 0;
            return;
        }
        self.settled_frames += 1;
        if self.requested || self.settled_frames < 10 {
            return;
        }
        self.requested = true;
        let path = self.path.clone();
        let ctx2 = ctx.clone();
        ctx.request_screenshot(move |img| {
            let [w, h] = img.resolution();
            let mut out = Vec::with_capacity(w * h * 3 + 32);
            let _ = write!(out, "P6\n{w} {h}\n255\n");
            for px in img.pixels().iter() {
                out.extend_from_slice(&[px.r(), px.g(), px.b()]);
            }
            if let Err(e) = std::fs::write(&path, out) {
                eprintln!("hematite-gui: writing screenshot {}: {e}", path.display());
            }
            ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx2.request_repaint();
        });
    }
}
