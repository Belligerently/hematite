// SPDX-License-Identifier: GPL-3.0-or-later
//! The main window: a sidebar for navigation and four pages (library grid,
//! title details, console, settings).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Rect, RichText, Sense, Stroke, StrokeKind};
use hematite_package::{Title, TitleKind};

use crate::automation::Automation;
use crate::inspect::Inspection;
use crate::runner::{Log, Session, SharedLog, State, Stream};
use crate::settings::{self, Accent, CardSize, Settings, Theme};
use crate::theme::{self, Palette};
use crate::widgets::{self as w, Button, Icon};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Library,
    Title,
    Console,
    Settings,
}

pub struct HematiteApp {
    settings: Settings,
    saved_settings: Settings,
    applied_theme: Option<(bool, [u8; 3], bool)>,
    applied_scale: Option<f32>,
    accent_hex: String,

    titles: Vec<Title>,
    selected: Option<PathBuf>,
    search: String,
    pub page: Page,

    /// Parsed executables, keyed by executable path.
    inspections: HashMap<PathBuf, Result<Inspection, String>>,
    imports_only_missing: bool,
    imports_query: String,

    log: SharedLog,
    session: Option<Session>,
    follow: bool,
    log_filter: String,

    new_dir: String,
    toast: Option<(String, bool)>,
    automation: Option<Automation>,
}

impl HematiteApp {
    pub fn new(cc: &eframe::CreationContext<'_>, automation: Option<Automation>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let (settings, settings_error) = Settings::load();
        let log = Arc::new(Mutex::new(Log { max_lines: settings.max_log_lines, ..Log::default() }));
        let mut app = HematiteApp {
            saved_settings: settings.clone(),
            settings,
            applied_theme: None,
            applied_scale: None,
            accent_hex: String::new(),
            titles: Vec::new(),
            selected: None,
            search: String::new(),
            page: Page::Library,
            inspections: HashMap::new(),
            imports_only_missing: false,
            imports_query: String::new(),
            log,
            session: None,
            follow: true,
            log_filter: String::new(),
            new_dir: String::new(),
            toast: settings_error.map(|e| (format!("Settings file ignored: {e}"), true)),
            automation,
        };
        app.rescan();
        if let Some(a) = &app.automation {
            if let Some(want) = &a.select {
                let want = want.to_lowercase();
                app.selected =
                    app.titles.iter().find(|t| t.name.to_lowercase().contains(&want)).map(|t| t.path.clone());
            }
            app.page = a.page;
            if app.page == Page::Title && app.selected.is_none() {
                app.page = Page::Library;
            }
        }
        app
    }

    // ------------------------------------------------------------ state & actions

    fn rescan(&mut self) {
        let mut titles = Vec::new();
        for dir in &self.settings.library_dirs {
            titles.extend(hematite_package::scan(dir, self.settings.scan_depth));
        }
        // Titles opened directly stay in the list until restart.
        for t in &self.titles {
            if !titles.iter().any(|x| x.path == t.path) && !self.under_library(&t.path) {
                titles.push(t.clone());
            }
        }
        titles.dedup_by(|a, b| a.path == b.path);
        self.titles = titles;
        self.inspections.clear();
        if self.selected.as_ref().is_some_and(|s| !self.titles.iter().any(|t| &t.path == s)) {
            self.selected = None;
            if self.page == Page::Title {
                self.page = Page::Library;
            }
        }
    }

    fn under_library(&self, p: &Path) -> bool {
        self.settings.library_dirs.iter().any(|d| p.starts_with(d))
    }

    fn selected_title(&self) -> Option<&Title> {
        let sel = self.selected.as_ref()?;
        self.titles.iter().find(|t| &t.path == sel)
    }

    fn inspection(&mut self, exe: &Path) -> &Result<Inspection, String> {
        self.inspections.entry(exe.to_path_buf()).or_insert_with(|| Inspection::load(exe))
    }

    fn coverage(&mut self, exe: &Path) -> Option<f32> {
        self.inspection(exe).as_ref().ok().map(Inspection::coverage)
    }

    fn add_library_dir(&mut self, dir: PathBuf) {
        if !dir.is_dir() {
            self.toast(format!("{} is not a folder", dir.display()), true);
        } else if !self.settings.library_dirs.contains(&dir) {
            self.settings.library_dirs.push(dir);
        }
    }

    fn open_title(&mut self, path: &Path) {
        match hematite_package::open(path) {
            Ok(t) => {
                self.selected = Some(t.path.clone());
                if !self.titles.iter().any(|x| x.path == t.path) {
                    self.titles.push(t);
                }
                self.page = Page::Title;
            }
            Err(e) => self.toast(e, true),
        }
    }

    fn pick_folder(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().set_title("Add library folder").pick_folder() {
            self.add_library_dir(dir);
        }
    }

    fn pick_file(&mut self) {
        if let Some(file) = rfd::FileDialog::new()
            .set_title("Open title")
            .add_filter("Executables / manifests", &["exe", "xml"])
            .pick_file()
        {
            let path = if file.file_name().is_some_and(|n| n.eq_ignore_ascii_case("AppxManifest.xml")) {
                file.parent().map(Path::to_path_buf).unwrap_or(file)
            } else {
                file
            };
            self.open_title(&path);
        }
    }

    fn run(&mut self, ctx: &egui::Context, path: &Path) {
        let Some(title) = self.titles.iter().find(|t| t.path == path).cloned() else { return };
        self.selected = Some(title.path.clone());
        if let Some(s) = &mut self.session {
            s.stop();
        }
        let repaint = ctx.clone();
        match Session::start(&title.name, &title.executable, self.settings.force_relocate, &self.log, move || {
            repaint.request_repaint()
        }) {
            Ok(s) => {
                self.session = Some(s);
                self.page = Page::Console;
            }
            Err(e) => self.toast(e, true),
        }
    }

    fn stop(&mut self) {
        if let Some(s) = &mut self.session {
            s.stop();
        }
    }

    fn running_title(&self) -> Option<&str> {
        self.session.as_ref().filter(|s| s.is_running()).map(|s| s.title.as_str())
    }

    fn toast(&mut self, msg: impl Into<String>, error: bool) {
        self.toast = Some((msg.into(), error));
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        let dark = match self.settings.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => ctx.system_theme().is_none_or(|t| t == egui::Theme::Dark),
        };
        let accent = self.settings.accent.rgb(self.settings.custom_accent);
        let key = (dark, accent, self.settings.animations);
        if self.applied_theme != Some(key) {
            theme::apply(ctx, &theme::build(dark, accent), self.settings.animations);
            self.applied_theme = Some(key);
        }
        let scale = self.settings.ui_scale.clamp(0.5, 3.0);
        if self.applied_scale != Some(scale) {
            ctx.set_zoom_factor(scale);
            self.applied_scale = Some(scale);
        }
    }

    fn persist_settings(&mut self) {
        if self.settings == self.saved_settings {
            return;
        }
        let rescan = self.settings.library_dirs != self.saved_settings.library_dirs
            || self.settings.scan_depth != self.saved_settings.scan_depth;
        self.log.lock().unwrap().max_lines = self.settings.max_log_lines;
        if let Err(e) = self.settings.save() {
            self.toast(format!("Could not save settings: {e}"), true);
        }
        self.saved_settings = self.settings.clone();
        if rescan {
            self.rescan();
        }
    }

    // ------------------------------------------------------------ sidebar

    fn sidebar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let (rect, _) = ui.allocate_exact_size(vec2(30.0, 34.0), Sense::hover());
            w::paint_logo(ui.painter(), rect, p.accent);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new("Hematite").font(theme::display(20.0)).color(p.text));
                ui.label(RichText::new("Xbox One runtime").small().color(p.text_faint));
            });
        });
        ui.add_space(22.0);

        let count = (self.titles.len().to_string(), p.text_dim);
        if w::nav_item(ui, Icon::Library, "Library", matches!(self.page, Page::Library | Page::Title), Some(count))
            .clicked()
        {
            self.page = Page::Library;
        }
        let console_badge = match &self.session {
            Some(s) if s.is_running() => Some(("LIVE".to_string(), p.success)),
            Some(Session { state: State::Exited { code: Some(c), .. }, .. }) if *c != 0 => {
                Some((format!("EXIT {c}"), p.error))
            }
            _ => None,
        };
        if w::nav_item(ui, Icon::Console, "Console", self.page == Page::Console, console_badge).clicked() {
            self.page = Page::Console;
        }
        if w::nav_item(ui, Icon::Settings, "Settings", self.page == Page::Settings, None).clicked() {
            self.page = Page::Settings;
        }

        // Bottom: now-playing card, then version.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.add_space(14.0);
            ui.label(RichText::new(concat!("v", env!("CARGO_PKG_VERSION"), " · GPL-3.0")).small().color(p.text_faint));
            ui.add_space(8.0);
            if let Some(name) = self.running_title().map(str::to_owned) {
                let elapsed = self.session.as_ref().map(|s| s.started.elapsed().as_secs()).unwrap_or(0);
                let mut stop = false;
                egui::Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, p.success);
                            ui.label(RichText::new("NOW RUNNING").font(theme::semibold(10.5)).color(p.success));
                        });
                        ui.add(egui::Label::new(RichText::new(&name).font(theme::semibold(14.0)).color(p.text)).truncate());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{}:{:02}", elapsed / 60, elapsed % 60)).monospace().color(p.text_dim),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if Button::new(w::Kind::Danger, "Stop").icon(Icon::Stop).show(ui).clicked() {
                                    stop = true;
                                }
                            });
                        });
                    });
                if stop {
                    self.stop();
                }
            }
        });
    }

    // ------------------------------------------------------------ library

    fn library_page(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let count = match self.titles.len() {
            1 => "1 title".to_string(),
            n => format!("{n} titles"),
        };
        ui.horizontal(|ui| {
            w::page_header(ui, "Library", &count);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Button::primary("Add folder").icon(Icon::Plus).show(ui).clicked() {
                    self.pick_folder();
                }
                if Button::secondary("Open file").icon(Icon::File).show(ui).clicked() {
                    self.pick_file();
                }
                if w::icon_button(ui, Icon::Refresh, "Rescan library folders").clicked() {
                    self.rescan();
                }
            });
        });
        ui.add_space(14.0);
        if !self.titles.is_empty() {
            w::search_field(ui, &mut self.search, "Search library", ui.available_width().min(360.0));
            ui.add_space(14.0);
        }

        if self.titles.is_empty() {
            w::card(ui, |ui| {
                w::empty_state(
                    ui,
                    Icon::Folder,
                    "Your library is empty",
                    "Add a folder with homebrew packages (AppxManifest.xml) or .exe files.",
                );
                ui.vertical_centered(|ui| {
                    if Button::primary("Add library folder").icon(Icon::Plus).large().show(ui).clicked() {
                        self.pick_folder();
                    }
                });
                ui.add_space(16.0);
            });
            return;
        }

        let q = self.search.to_lowercase();
        let shown: Vec<Title> =
            self.titles.iter().filter(|t| q.is_empty() || t.name.to_lowercase().contains(&q)).cloned().collect();
        if shown.is_empty() {
            w::empty_state(ui, Icon::Search, "No matches", "Try a different search.");
            return;
        }

        let gap = 18.0;
        let avail = ui.available_width();
        let min_w = self.settings.card_size.min_width();
        let cols = (((avail + gap) / (min_w + gap)).floor() as usize).max(1);
        let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        let mut open = None;
        let mut play = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for row in shown.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for t in row {
                        let cov = self.coverage(&t.executable);
                        let running = self.running_title() == Some(t.name.as_str());
                        let patterns = self.settings.cover_patterns;
                        let (clicked, played) = title_card(ui, p, t, card_w, cov, running, patterns);
                        if clicked {
                            open = Some(t.path.clone());
                        }
                        if played {
                            play = Some(t.path.clone());
                        }
                    }
                });
                ui.add_space(gap - 8.0);
            }
        });
        if let Some(path) = play {
            let ctx = ui.ctx().clone();
            self.run(&ctx, &path);
        } else if let Some(path) = open {
            self.selected = Some(path);
            self.page = Page::Title;
        }
    }

    // ------------------------------------------------------------ title page

    fn title_page(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let Some(title) = self.selected_title().cloned() else {
            self.page = Page::Library;
            return;
        };
        if Button::ghost("Library").icon(Icon::Back).show(ui).clicked() {
            self.page = Page::Library;
        }
        ui.add_space(6.0);

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // Hero banner.
            let (hero, _) = ui.allocate_exact_size(vec2(ui.available_width(), 210.0), Sense::hover());
            w::paint_cover(ui.painter(), hero, 16.0, &title.name, false, self.settings.cover_patterns);
            w::gradient_rect(
                ui.painter(),
                hero,
                16.0,
                [Color32::TRANSPARENT, Color32::TRANSPARENT, Color32::from_black_alpha(170), Color32::from_black_alpha(120)],
            );
            let art = Rect::from_min_size(pos2(hero.left() + 28.0, hero.bottom() - 132.0), vec2(104.0, 104.0));
            ui.painter().rect_filled(art.expand(3.0), CornerRadius::same(18), Color32::from_white_alpha(30));
            w::paint_cover(ui.painter(), art, 14.0, &title.name, true, self.settings.cover_patterns);
            ui.painter().text(
                pos2(art.right() + 22.0, art.center().y - 14.0),
                Align2::LEFT_CENTER,
                &title.name,
                theme::display(34.0),
                Color32::WHITE,
            );
            let sub = match &title.kind {
                TitleKind::Package(m) => format!(
                    "{}  ·  v{}",
                    m.publisher_display_name.as_deref().unwrap_or(&m.publisher),
                    m.version
                ),
                TitleKind::LooseExe => "Standalone executable".to_string(),
            };
            ui.painter().text(
                pos2(art.right() + 24.0, art.center().y + 22.0),
                Align2::LEFT_CENTER,
                sub,
                egui::FontId::proportional(15.0),
                Color32::from_white_alpha(200),
            );

            ui.add_space(16.0);
            let running_this = self.running_title() == Some(title.name.as_str());
            ui.horizontal(|ui| {
                if running_this {
                    if Button::new(w::Kind::Danger, "Stop").icon(Icon::Stop).large().min_width(150.0).show(ui).clicked() {
                        self.stop();
                    }
                } else if Button::primary("Play").icon(Icon::Play).large().min_width(150.0).show(ui).clicked() {
                    let ctx = ui.ctx().clone();
                    self.run(&ctx, &title.path);
                }
                if Button::secondary("Console").icon(Icon::Console).large().show(ui).clicked() {
                    self.page = Page::Console;
                }
                let folder = if title.path.is_dir() { title.path.clone() } else { title.path.parent().unwrap_or(&title.path).to_path_buf() };
                if Button::secondary("Show folder").icon(Icon::Folder).large().show(ui).clicked() {
                    if let Err(e) = std::process::Command::new("xdg-open").arg(&folder).spawn() {
                        self.toast(format!("xdg-open: {e}"), true);
                    }
                }
            });
            ui.add_space(18.0);

            let exe = title.executable.clone();
            let insp = match self.inspection(&exe) {
                Ok(i) => i,
                Err(e) => {
                    let e = e.clone();
                    w::card(ui, |ui| {
                        ui.horizontal(|ui| {
                            w::icon(ui, Icon::Warning, 18.0, p.error);
                            ui.label(RichText::new(format!("Cannot read executable: {e}")).color(p.error));
                        });
                    });
                    return;
                }
            };
            let cov = insp.coverage();
            let (have, total) = (insp.implemented_imports(), insp.total_imports());
            let headers = insp.headers.clone();
            let sections: Vec<_> =
                insp.sections.iter().map(|s| (s.name.clone(), s.rva, s.virtual_size, s.raw_size, s.perms.clone())).collect();
            let dlls: Vec<(String, bool, Vec<(String, bool)>)> = insp
                .dlls
                .iter()
                .map(|d| (d.name.clone(), d.delay_loaded, d.imports.iter().map(|i| (i.name.clone(), i.implemented)).collect()))
                .collect();
            let relocs = headers.iter().find(|(k, _)| *k == "Relocations").map(|(_, v)| v.clone()).unwrap_or_default();

            // Stat tiles.
            let gap = 14.0;
            let tile_w = ((ui.available_width() - gap * 3.0) / 4.0).floor();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                let verdict = if cov >= 0.999 { "Ready to boot" } else if cov >= 0.6 { "Partially supported" } else { "Needs work" };
                w::stat_tile(ui, tile_w, "Compatibility", &format!("{:.0}%", cov * 100.0), verdict, w::coverage_color(p, cov));
                w::stat_tile(ui, tile_w, "System functions", &format!("{have}/{total}"), "implemented", p.text);
                w::stat_tile(ui, tile_w, "Libraries", &dlls.len().to_string(), "imported DLLs", p.text);
                w::stat_tile(ui, tile_w, "Sections", &sections.len().to_string(), &format!("{relocs} relocations"), p.text);
            });
            ui.add_space(gap);

            // System functions.
            w::card(ui, |ui| {
                w::card_title(ui, "System functions", Some("What this title imports, and what Hematite implements so far."));
                w::meter(ui, ui.available_width(), 8.0, cov, w::coverage_color(p, cov));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    w::search_field(ui, &mut self.imports_query, "Filter functions", ui.available_width().min(260.0));
                    ui.add_space(10.0);
                    w::toggle(ui, &mut self.imports_only_missing);
                    ui.label(RichText::new("Only missing").color(p.text_dim));
                });
                ui.add_space(12.0);
                let q = self.imports_query.to_lowercase();
                for (dll, delay, funcs) in &dlls {
                    let done = funcs.iter().filter(|f| f.1).count();
                    let shown: Vec<_> = funcs
                        .iter()
                        .filter(|f| !(self.imports_only_missing && f.1))
                        .filter(|f| q.is_empty() || f.0.to_lowercase().contains(&q))
                        .collect();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(dll).font(theme::semibold(14.0)).color(p.text));
                        if *delay {
                            w::chip(ui, "delay-load", p.text_dim);
                        }
                        w::chip(ui, &format!("{done}/{}", funcs.len()), w::coverage_color(p, done as f32 / funcs.len().max(1) as f32));
                    });
                    if shown.is_empty() {
                        ui.label(RichText::new("Nothing matches.").color(p.text_faint));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        for (name, ok) in shown {
                            func_pill(ui, p, name, *ok);
                        }
                    });
                    ui.add_space(10.0);
                }
            });
            ui.add_space(gap);

            // Executable details.
            w::card(ui, |ui| {
                w::card_title(ui, "Executable", Some(&exe.display().to_string()));
                {
                    egui::Grid::new("hdr").num_columns(2).spacing([18.0, 8.0]).show(ui, |ui| {
                        for (k, v) in &headers {
                            ui.label(RichText::new(*k).color(p.text_dim));
                            ui.label(RichText::new(v).monospace().color(p.text));
                            ui.end_row();
                        }
                    });
                    ui.add_space(14.0);
                    egui::Grid::new("sections").num_columns(5).striped(true).spacing([18.0, 8.0]).show(ui, |ui| {
                        for h in ["Section", "RVA", "Virtual", "Raw", "Access"] {
                            ui.label(RichText::new(h).font(theme::semibold(12.0)).color(p.text_faint));
                        }
                        ui.end_row();
                        for (name, rva, vs, rs, perms) in &sections {
                            ui.label(RichText::new(name).monospace().color(p.text));
                            ui.label(RichText::new(format!("{rva:#x}")).monospace().color(p.text_dim));
                            ui.label(RichText::new(format!("{vs:#x}")).monospace().color(p.text_dim));
                            ui.label(RichText::new(format!("{rs:#x}")).monospace().color(p.text_dim));
                            ui.label(RichText::new(perms).monospace().color(p.accent_hover));
                            ui.end_row();
                        }
                    });
                }
            });
            ui.add_space(24.0);
        });
    }

    // ------------------------------------------------------------ console

    fn console_page(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            let subtitle = self.session.as_ref().map(|s| s.status_text()).unwrap_or_else(|| "Nothing has run yet".into());
            w::page_header(ui, "Console", &subtitle);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.running_title().is_some() {
                    if Button::new(w::Kind::Danger, "Stop").icon(Icon::Stop).show(ui).clicked() {
                        self.stop();
                    }
                } else if let Some(path) = self.selected.clone() {
                    if Button::primary("Run again").icon(Icon::Play).show(ui).clicked() {
                        let ctx = ui.ctx().clone();
                        self.run(&ctx, &path);
                    }
                }
            });
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            w::search_field(ui, &mut self.log_filter, "Filter output", ui.available_width().min(300.0));
            ui.add_space(8.0);
            w::toggle(ui, &mut self.follow);
            ui.label(RichText::new("Follow output").color(p.text_dim));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::icon_button(ui, Icon::Trash, "Clear").clicked() {
                    self.log.lock().unwrap().clear();
                }
                if w::icon_button(ui, Icon::Copy, "Copy all").clicked() {
                    let text: Vec<String> = self.log.lock().unwrap().lines.iter().map(|l| l.text.clone()).collect();
                    ui.ctx().copy_text(text.join("\n"));
                    self.toast("Console copied to clipboard", false);
                }
            });
        });
        ui.add_space(12.0);

        let log = self.log.lock().unwrap();
        let missing: BTreeSet<String> = log.lines.iter().filter_map(|l| l.missing_import().map(str::to_owned)).collect();
        if !missing.is_empty() {
            egui::Frame::new()
                .fill(p.error.gamma_multiply(0.12))
                .stroke(Stroke::new(1.0, p.error.gamma_multiply(0.5)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        w::icon(ui, Icon::Warning, 20.0, p.error);
                        ui.vertical(|ui| {
                            ui.label(RichText::new("The title called functions Hematite doesn't implement yet").font(theme::semibold(14.0)).color(p.text));
                            ui.horizontal_wrapped(|ui| {
                                for m in &missing {
                                    func_pill(ui, p, m, false);
                                }
                            });
                        });
                    });
                });
            ui.add_space(12.0);
        }

        let q = self.log_filter.to_lowercase();
        let rows: Vec<usize> =
            (0..log.lines.len()).filter(|&i| q.is_empty() || log.lines[i].text.to_lowercase().contains(&q)).collect();
        egui::Frame::new()
            .fill(p.terminal)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(ui.available_height());
                if rows.is_empty() {
                    w::empty_state(ui, Icon::Console, "No output", "Run a title and its output will stream here.");
                    return;
                }
                if log.dropped > 0 {
                    ui.label(RichText::new(format!("… {} older lines dropped", log.dropped)).small().color(p.text_faint));
                }
                let row_h = ui.text_style_height(&egui::TextStyle::Monospace) + 6.0;
                egui::ScrollArea::both().auto_shrink([false, false]).stick_to_bottom(self.follow).show_rows(
                    ui,
                    row_h,
                    rows.len(),
                    |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for &i in &rows[range] {
                            let l = &log.lines[i];
                            let (tag_color, text_color) = if l.missing_import().is_some() {
                                (p.error, p.error)
                            } else {
                                match l.stream {
                                    Stream::Stdout => (p.text_faint, p.text),
                                    Stream::Stderr => (p.warning, p.warning),
                                    Stream::Info => (p.text_faint, p.text_dim),
                                }
                            };
                            let galley = ui.painter().layout_no_wrap(l.text.clone(), egui::FontId::monospace(13.0), text_color);
                            let (r, _) = ui.allocate_exact_size(vec2(galley.size().x + 14.0, row_h), Sense::hover());
                            let bar = Rect::from_min_size(pos2(r.left(), r.top() + 3.0), vec2(3.0, row_h - 6.0));
                            ui.painter().rect_filled(bar, CornerRadius::same(1), tag_color);
                            ui.painter().galley(pos2(r.left() + 12.0, r.center().y - galley.size().y / 2.0), galley, text_color);
                        }
                    },
                );
            });
    }

    // ------------------------------------------------------------ settings

    fn settings_page(&mut self, ui: &mut egui::Ui, p: &Palette) {
        w::page_header(ui, "Settings", "Changes are saved automatically.");
        ui.add_space(14.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(820.0));
            w::card(ui, |ui| {
                w::card_title(ui, "Library folders", Some("Hematite scans these folders for packages and executables."));
                let mut remove = None;
                if self.settings.library_dirs.is_empty() {
                    ui.label(RichText::new("No folders yet.").color(p.text_faint));
                }
                for (i, d) in self.settings.library_dirs.iter().enumerate() {
                    egui::Frame::new().fill(p.raised).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            w::icon(ui, Icon::Folder, 16.0, p.text_dim);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if w::icon_button(ui, Icon::Trash, "Remove folder").clicked() {
                                    remove = Some(i);
                                }
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    ui.add(egui::Label::new(RichText::new(d.display().to_string()).monospace().color(p.text)).truncate());
                                });
                            });
                        });
                    });
                }
                if let Some(i) = remove {
                    self.settings.library_dirs.remove(i);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if Button::secondary("Browse…").icon(Icon::Folder).show(ui).clicked() {
                        self.pick_folder();
                    }
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.new_dir)
                            .hint_text("or type a path, e.g. ~/Games/Xbox")
                            .desired_width(320.0)
                            .margin(egui::Margin::symmetric(10, 7)),
                    );
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (Button::primary("Add").icon(Icon::Plus).enabled(!self.new_dir.trim().is_empty()).show(ui).clicked() || enter)
                        && !self.new_dir.trim().is_empty()
                    {
                        let raw = self.new_dir.trim();
                        let dir = match (raw.strip_prefix("~/"), std::env::var_os("HOME")) {
                            (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
                            _ => PathBuf::from(raw),
                        };
                        self.add_library_dir(dir);
                        self.new_dir.clear();
                    }
                });
                ui.add_space(8.0);
                setting_row(ui, p, "Search depth", "How many folder levels below each library folder to look in.", |ui| {
                    ui.spacing_mut().slider_width = 110.0;
                    ui.add(egui::Slider::new(&mut self.settings.scan_depth, 0..=8));
                });
            });
            ui.add_space(14.0);

            w::card(ui, |ui| {
                ui.horizontal(|ui| {
                    w::card_title(ui, "Appearance", Some("Make Hematite yours. Changes apply instantly."));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        if Button::ghost("Reset").icon(Icon::Refresh).show(ui).clicked() {
                            let d = Settings::default();
                            self.settings.theme = d.theme;
                            self.settings.accent = d.accent;
                            self.settings.ui_scale = d.ui_scale;
                            self.settings.card_size = d.card_size;
                            self.settings.cover_patterns = d.cover_patterns;
                            self.settings.animations = d.animations;
                        }
                    });
                });
                setting_row(ui, p, "Theme", "Follow the system, or force dark or light.", |ui| {
                    w::segmented(ui, &mut self.settings.theme, &[(Theme::System, "System"), (Theme::Dark, "Dark"), (Theme::Light, "Light")]);
                });
                ui.separator();
                ui.label(RichText::new("Accent color").font(theme::semibold(14.0)).color(p.text));
                ui.label(RichText::new(format!("Buttons, highlights and the logo. Current: {}", self.settings.accent.name())).color(p.text_dim));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for a in Accent::PRESETS {
                        let [r, g, b] = a.rgb(self.settings.custom_accent);
                        if w::swatch(ui, Some(Color32::from_rgb(r, g, b)), self.settings.accent == a, a.name()).clicked() {
                            self.settings.accent = a;
                        }
                    }
                    if w::swatch(ui, None, self.settings.accent == Accent::Custom, "Custom color").clicked() {
                        self.settings.accent = Accent::Custom;
                    }
                });
                if self.settings.accent == Accent::Custom {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Custom").color(p.text_dim));
                        egui::color_picker::color_edit_button_srgb(ui, &mut self.settings.custom_accent);
                        let [r, g, b] = self.settings.custom_accent;
                        let current = format!("#{r:02x}{g:02x}{b:02x}");
                        let editing = ui.memory(|m| m.focused()).is_some_and(|f| f == egui::Id::unique("accent-hex"));
                        if !editing {
                            self.accent_hex = current;
                        }
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.accent_hex)
                                .id(egui::Id::unique("accent-hex"))
                                .desired_width(90.0)
                                .font(egui::TextStyle::Monospace)
                                .margin(egui::Margin::symmetric(8, 6)),
                        );
                        if resp.changed() {
                            if let Some(rgb) = parse_hex(&self.accent_hex) {
                                self.settings.custom_accent = rgb;
                            }
                        }
                    });
                }
                ui.add_space(6.0);
                accent_preview(ui, p);
                ui.separator();
                setting_row(ui, p, "Interface size", "Scale all text and controls.", |ui| {
                    w::segmented(
                        ui,
                        &mut self.settings.ui_scale,
                        &[(0.9, "90%"), (1.0, "100%"), (1.1, "110%"), (1.25, "125%"), (1.5, "150%")],
                    );
                });
                ui.separator();
                setting_row(ui, p, "Library card size", "How large titles appear in the library grid.", |ui| {
                    w::segmented(
                        ui,
                        &mut self.settings.card_size,
                        &[(CardSize::Small, "Small"), (CardSize::Medium, "Medium"), (CardSize::Large, "Large")],
                    );
                });
                ui.separator();
                setting_row(ui, p, "Cover patterns", "Crystal shards on generated cover art.", |ui| {
                    w::toggle(ui, &mut self.settings.cover_patterns);
                });
                ui.separator();
                setting_row(ui, p, "Animations", "Hover lifts, toggle slides and other transitions.", |ui| {
                    w::toggle(ui, &mut self.settings.animations);
                });
            });
            ui.add_space(14.0);

            w::card(ui, |ui| {
                w::card_title(ui, "Debugging", None);
                setting_row(
                    ui,
                    p,
                    "Force relocation",
                    "Load titles away from their preferred address to exercise the relocator.",
                    |ui| {
                        w::toggle(ui, &mut self.settings.force_relocate);
                    },
                );
                ui.separator();
                setting_row(ui, p, "Console line limit", "Older lines are dropped beyond this.", |ui| {
                    ui.add(egui::DragValue::new(&mut self.settings.max_log_lines).range(100..=1_000_000).speed(100));
                });
            });
            ui.add_space(14.0);
            let path = settings::config_dir().join("settings.toml");
            ui.label(RichText::new(format!("Stored in {}", path.display())).small().color(p.text_faint));
        });
    }

    fn toast_ui(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some((msg, error)) = self.toast.clone() else { return };
        let mut close = false;
        egui::Area::new(egui::Id::unique("hematite-toast")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0)).show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.card)
                .stroke(Stroke::new(1.0, if error { p.error } else { p.border }))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .shadow(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(90) })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        w::icon(ui, if error { Icon::Warning } else { Icon::Check }, 16.0, if error { p.error } else { p.success });
                        ui.label(RichText::new(&msg).color(p.text));
                        if w::icon_button(ui, Icon::Cross, "Dismiss").clicked() {
                            close = true;
                        }
                    });
                });
        });
        if close {
            self.toast = None;
        }
    }
}

/// One library card. Returns (card clicked, play clicked).
fn title_card(
    ui: &mut egui::Ui,
    p: &Palette,
    t: &Title,
    width: f32,
    coverage: Option<f32>,
    running: bool,
    patterns: bool,
) -> (bool, bool) {
    let cover_h = (width * 9.0 / 16.0).round();
    let height = cover_h + 84.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(t.path.display().to_string());
    let hover = ui.ctx().animate_bool_responsive(resp.id, resp.hovered());
    let painter = ui.painter();

    let lift = vec2(0.0, -3.0 * hover);
    let rect = rect.translate(lift);
    if hover > 0.0 {
        painter.rect_filled(rect.translate(vec2(0.0, 8.0)).shrink(6.0), CornerRadius::same(14), Color32::from_black_alpha((60.0 * hover) as u8));
    }
    let border = w::mix(p.border, p.accent, hover);
    painter.rect(rect, CornerRadius::same(14), p.card, Stroke::new(1.0 + hover * 0.5, border), StrokeKind::Inside);

    let cover = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(width - 12.0, cover_h - 6.0));
    w::paint_cover(painter, cover, 10.0, &t.name, true, patterns);

    // Play button over the cover on hover.
    let mut played = false;
    if hover > 0.01 || running {
        let c = cover.center();
        let r = 26.0;
        let btn = Rect::from_center_size(c, vec2(r * 2.0, r * 2.0));
        let pr = ui.interact(btn, resp.id.with("play"), Sense::click());
        let fill = if pr.hovered() { p.accent_hover } else { p.accent };
        painter.circle_filled(c, r, fill.gamma_multiply(hover.max(if running { 1.0 } else { 0.0 })));
        let icon_rect = Rect::from_center_size(c + vec2(2.0, 0.0), vec2(20.0, 20.0));
        w::paint_icon(painter, icon_rect, if running { Icon::Stop } else { Icon::Play }, Color32::WHITE);
        played = pr.clicked() && !running;
    }
    if running {
        let badge = Rect::from_min_size(cover.min + vec2(10.0, 10.0), vec2(64.0, 22.0));
        painter.rect_filled(badge, CornerRadius::same(11), p.success);
        painter.text(badge.center(), Align2::CENTER_CENTER, "RUNNING", theme::semibold(10.5), Color32::BLACK);
    }

    // Text.
    let x = rect.left() + 14.0;
    let mut y = cover.bottom() + 12.0;
    let name = painter.layout(t.name.clone(), theme::semibold(15.0), p.text, width - 28.0);
    let name_h = name.rows.first().map(|r| r.height()).unwrap_or(18.0);
    painter.with_clip_rect(Rect::from_min_size(pos2(x, y), vec2(width - 28.0, name_h))).galley(pos2(x, y), name, p.text);
    y += name_h + 4.0;
    let kind = match &t.kind {
        TitleKind::Package(m) => format!("Package · v{}", m.version),
        TitleKind::LooseExe => "Executable".to_string(),
    };
    painter.text(pos2(x, y), Align2::LEFT_TOP, kind, egui::FontId::proportional(12.5), p.text_dim);

    // Compatibility meter.
    let my = rect.bottom() - 18.0;
    if let Some(f) = coverage {
        let color = w::coverage_color(p, f);
        let bar = Rect::from_min_size(pos2(x, my - 3.0), vec2(width - 28.0 - 44.0, 6.0));
        painter.rect_filled(bar, CornerRadius::same(3), p.raised);
        painter.rect_filled(Rect::from_min_size(bar.min, vec2((bar.width() * f).max(6.0), 6.0)), CornerRadius::same(3), color);
        painter.text(pos2(rect.right() - 14.0, my), Align2::RIGHT_CENTER, format!("{:.0}%", f * 100.0), theme::semibold(12.0), color);
    } else {
        painter.text(pos2(x, my), Align2::LEFT_CENTER, "Unreadable executable", egui::FontId::proportional(12.0), p.error);
    }

    (resp.clicked() && !played, played)
}

/// Function name pill with ✔ / ✖ coloring.
fn func_pill(ui: &mut egui::Ui, p: &Palette, name: &str, ok: bool) {
    let color = if ok { p.success } else { p.error };
    let galley = ui.painter().layout_no_wrap(name.to_owned(), egui::FontId::monospace(12.5), p.text);
    let size = vec2(galley.size().x + 34.0, 26.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(7), color.gamma_multiply(0.10), Stroke::new(1.0, color.gamma_multiply(0.35)), StrokeKind::Inside);
    let ir = Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(11.0, 11.0));
    w::paint_icon(ui.painter(), ir, if ok { Icon::Check } else { Icon::Cross }, color);
    ui.painter().galley(pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
}

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// A strip of sample controls in the current accent.
fn accent_preview(ui: &mut egui::Ui, p: &Palette) {
    egui::Frame::new()
        .fill(p.bg)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("PREVIEW").font(theme::semibold(10.5)).color(p.text_faint));
                ui.add_space(6.0);
                Button::primary("Play").icon(Icon::Play).show(ui);
                Button::secondary("Console").icon(Icon::Console).show(ui);
                let mut on = true;
                w::toggle(ui, &mut on);
                w::chip(ui, "LIVE", p.accent_hover);
                w::meter(ui, 120.0, 8.0, 0.66, p.accent);
                let (r, _) = ui.allocate_exact_size(vec2(26.0, 28.0), Sense::hover());
                w::paint_logo(ui.painter(), r, p.accent);
            });
        });
}

/// Label + description on the left, control on the right.
fn setting_row(ui: &mut egui::Ui, p: &Palette, title: &str, desc: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).font(theme::semibold(14.0)).color(p.text));
            ui.label(RichText::new(desc).color(p.text_dim));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
}

impl eframe::App for HematiteApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_theme(ctx);
        if let Some(s) = &mut self.session {
            if s.poll() {
                let msg = s.status_text();
                self.log.lock().unwrap().push(Stream::Info, msg);
            }
            if s.is_running() {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
        if let Some(a) = &mut self.automation {
            let running = self.session.as_ref().is_some_and(Session::is_running);
            if a.should_autorun() {
                let page = a.page;
                if let Some(path) = self.selected.clone() {
                    self.run(ctx, &path);
                }
                self.page = page;
            } else {
                a.tick(ctx, running);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let p = theme::palette(ui.ctx());
        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(232.0)
            .frame(egui::Frame::new().fill(p.sidebar).inner_margin(egui::Margin::symmetric(14, 0)).stroke(Stroke::new(1.0, p.border)))
            .show(ui, |ui| self.sidebar(ui, &p));
        egui::CentralPanel::default_margins()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 32, right: 32, top: 26, bottom: 20 }))
            .show(ui, |ui| match self.page {
                Page::Library => self.library_page(ui, &p),
                Page::Title => self.title_page(ui, &p),
                Page::Console => self.console_page(ui, &p),
                Page::Settings => self.settings_page(ui, &p),
            });
        let ctx = ui.ctx().clone();
        self.toast_ui(&ctx, &p);
        self.persist_settings();
    }
}
