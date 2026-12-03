// SPDX-License-Identifier: GPL-3.0-or-later
//! `hematite-gui`: desktop front end.

mod app;
mod automation;
mod history;
mod inspect;
mod runner;
mod settings;
mod theme;
mod titles;
mod update;
mod widgets;

use std::process::ExitCode;

/// This program's path, as it was at startup. After an update renames a
/// new binary over it, `current_exe()` reads "... (deleted)", but the path
/// itself then holds the new version, which is what guests and restarts want.
pub fn self_exe() -> std::io::Result<std::path::PathBuf> {
    static EXE: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    EXE.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .map(|p| std::path::PathBuf::from(p.to_string_lossy().trim_end_matches(" (deleted)").to_string()))
    })
    .clone()
    .ok_or_else(|| std::io::Error::other("can't find the running program"))
}

/// Start a helper program (xdg-open) and reap it when it exits.
pub fn spawn_detached(program: &str, arg: impl AsRef<std::ffi::OsStr>) -> std::io::Result<()> {
    let mut child = std::process::Command::new(program).arg(arg).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Full build version, e.g. `2026.12.1` or `2026.12.2-dev+45f2ecf` (see build-support/version.rs).
pub const VERSION: &str = env!("HEMATITE_VERSION");

use eframe::egui;

fn main() -> ExitCode {
    let _ = self_exe(); // remember it before any update can replace the file
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == runner::GUEST_ARG) {
        let Some(path) = args.get(1) else {
            eprintln!("hematite-gui: {} needs a path", runner::GUEST_ARG);
            return ExitCode::from(2);
        };
        return runner::guest_main(path.into());
    }
    if args.first().is_some_and(|a| a == "--version" || a == "-V") {
        println!("hematite-gui {VERSION}");
        return ExitCode::SUCCESS;
    }

    let automation = automation::Automation::from_env();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Hematite")
            .with_app_id("hematite")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([900.0, 560.0])
            .with_icon(widgets::app_icon()),
        // Scripted screenshot runs mustn't change the window size and
        // other UI state the user's own runs remember.
        persist_window: automation.is_none(),
        persistence_path: automation
            .as_ref()
            .map(|_| std::env::temp_dir().join("hematite-gui-automation.ron")),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Hematite",
        options,
        Box::new(move |cc| Ok(Box::new(app::HematiteApp::new(cc, automation)))),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hematite-gui: {e}");
            ExitCode::FAILURE
        }
    }
}
