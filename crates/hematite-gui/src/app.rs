// SPDX-License-Identifier: GPL-3.0-or-later
//! The main window: a sidebar for navigation and four pages (library grid,
//! title details, console, settings).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Rect, RichText, Sense, Stroke, StrokeKind,
};
use hematite_package::{Title, TitleKind};

use crate::automation::Automation;
use crate::history::{self, History};
use crate::inspect::Inspection;
use crate::runner::{Log, Session, SharedLog, State, Stream};
use crate::settings::{self, Accent, CardSize, LibrarySort, LibraryView, Settings, Theme, UpdateChannel};
use crate::theme::{self, Palette};
use crate::titles::{self, Device, TitleSettings};
use crate::update::{self, NoteLine, Status, Updater};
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
    toast: Option<(String, bool, Instant)>,
    automation: Option<Automation>,

    /// Decoded package artwork per title path (None = title has none).
    art: HashMap<PathBuf, Option<Art>>,
    history: History,
    title_settings: TitleSettings,
    /// The title the current session belongs to, its start time and where its log begins.
    session_meta: Option<(PathBuf, u64, usize)>,
    focus_search: bool,
    updater: Updater,
}

/// (DLL name, delay-loaded, [(function, implemented)]) for the title page.
type DllRow = (String, bool, Vec<(String, bool)>);

/// Package artwork ready to draw.
#[derive(Clone)]
struct Art {
    texture: egui::TextureHandle,
    background: Option<Color32>,
}

/// Something the user asked for from a library card or row.
enum CardAction {
    Open,
    Play,
    ShowFolder,
    CopyPath,
}

impl HematiteApp {
    pub fn new(cc: &eframe::CreationContext<'_>, automation: Option<Automation>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let (settings, settings_error) = Settings::load();
        let log = Arc::new(Mutex::new(Log {
            max_lines: settings.max_log_lines,
            ..Log::default()
        }));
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
            toast: settings_error.map(|e| (format!("Settings file ignored: {e}"), true, Instant::now())),
            automation,
            art: HashMap::new(),
            history: History::load(),
            title_settings: TitleSettings::load(),
            session_meta: None,
            focus_search: false,
            updater: Updater::new(),
        };
        if app.settings.check_updates && (app.automation.is_none() || std::env::var_os("HEMATITE_UPDATE_URL").is_some())
        {
            app.updater.check(&cc.egui_ctx, app.settings.update_channel, false);
        }
        app.rescan();
        if let Some(a) = &app.automation {
            if let Some(want) = &a.select {
                let want = want.to_lowercase();
                app.selected = app
                    .titles
                    .iter()
                    .find(|t| t.name.to_lowercase().contains(&want))
                    .map(|t| t.path.clone());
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
        if self
            .selected
            .as_ref()
            .is_some_and(|s| !self.titles.iter().any(|t| &t.path == s))
        {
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
        self.inspections
            .entry(exe.to_path_buf())
            .or_insert_with(|| Inspection::load(exe))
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
            let path = if file
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("AppxManifest.xml"))
            {
                file.parent().map(Path::to_path_buf).unwrap_or(file)
            } else {
                file
            };
            self.open_title(&path);
        }
    }

    fn run(&mut self, ctx: &egui::Context, path: &Path) {
        let Some(title) = self.titles.iter().find(|t| t.path == path).cloned() else {
            return;
        };
        self.selected = Some(title.path.clone());
        // A title still running is stopped first, and its run recorded.
        if let Some(s) = &mut self.session {
            if s.is_running() {
                s.stop_and_wait();
                let msg = s.status_text();
                self.log.lock().unwrap().push(Stream::Info, msg);
                self.record_session();
            }
        }
        let repaint = ctx.clone();
        let mut env = self.title_settings.get(&title.path).env_vars();
        let usb = self.settings.usb_drive();
        let _ = std::fs::create_dir_all(&usb);
        env.insert(0, ("HEMATITE_USB_DRIVE".to_string(), usb.display().to_string()));
        match Session::start(
            &title.name,
            &title.path,
            self.settings.force_relocate,
            &env,
            &self.log,
            move || repaint.request_repaint(),
        ) {
            Ok(s) => {
                let log_start = self.log.lock().unwrap().total_pushed();
                self.session = Some(s);
                self.session_meta = Some((title.path.clone(), history::now(), log_start));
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
        self.session
            .as_ref()
            .filter(|s| s.is_running())
            .map(|s| s.title.as_str())
    }

    fn toast(&mut self, msg: impl Into<String>, error: bool) {
        self.toast = Some((msg.into(), error, Instant::now()));
    }

    /// Record a finished session in the play history.
    fn record_session(&mut self) {
        let Some((path, started, log_start)) = self.session_meta.take() else {
            return;
        };
        let Some(s) = &self.session else { return };
        let exit = match s.state {
            State::Exited { code, .. } => code,
            State::Running => return,
        };
        let seconds = s.ended.map(|e| e.duration_since(s.started).as_secs()).unwrap_or(0);
        let missing: Vec<String> = {
            let log = self.log.lock().unwrap();
            let skip = log.index_of(log_start);
            let set: BTreeSet<String> = log
                .lines
                .iter()
                .skip(skip)
                .filter_map(|l| l.missing_import().map(str::to_owned))
                .collect();
            set.into_iter().collect()
        };
        self.history.record(&path, started, seconds, exit, missing);
        if let Err(e) = self.history.save() {
            self.toast(format!("Could not save play history: {e}"), true);
        }
    }

    /// Package artwork for a title, decoded and uploaded once.
    fn art_for(&mut self, ctx: &egui::Context, t: &Title) -> Option<Art> {
        if let Some(a) = self.art.get(&t.path) {
            return a.clone();
        }
        let art = hematite_package::icon(t).and_then(|bytes| {
            let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
            let (w, h) = img.dimensions();
            let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
            let texture = ctx.load_texture(format!("art:{}", t.path.display()), color, egui::TextureOptions::LINEAR);
            let background = match &t.kind {
                TitleKind::Package(m) => m.tile_background.as_deref().and_then(parse_css_color),
                TitleKind::LooseExe => None,
            };
            Some(Art { texture, background })
        });
        self.art.insert(t.path.clone(), art.clone());
        art
    }

    fn sorted_titles(&mut self) -> Vec<Title> {
        let q = self.search.to_lowercase();
        let mut shown: Vec<Title> = self
            .titles
            .iter()
            .filter(|t| q.is_empty() || t.name.to_lowercase().contains(&q))
            .cloned()
            .collect();
        match self.settings.library_sort {
            LibrarySort::Name => shown.sort_by_key(|t| t.name.to_lowercase()),
            LibrarySort::Recent => {
                shown.sort_by_key(|t| std::cmp::Reverse(self.history.get(&t.path).and_then(|e| e.last_played)))
            }
            LibrarySort::Compatibility => {
                let mut keyed: Vec<(i64, Title)> = shown
                    .into_iter()
                    .map(|t| (-(self.coverage(&t.executable).unwrap_or(-1.0) * 1000.0) as i64, t))
                    .collect();
                keyed.sort_by(|a, b| {
                    a.0.cmp(&b.0)
                        .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
                });
                shown = keyed.into_iter().map(|(_, t)| t).collect();
            }
        }
        shown
    }

    fn card_action(&mut self, ctx: &egui::Context, path: PathBuf, action: CardAction) {
        match action {
            CardAction::Open => {
                self.selected = Some(path);
                self.page = Page::Title;
            }
            CardAction::Play => self.run(ctx, &path),
            CardAction::ShowFolder => {
                let folder = if path.is_dir() {
                    path.clone()
                } else {
                    path.parent().unwrap_or(&path).to_path_buf()
                };
                if let Err(e) = crate::spawn_detached("xdg-open", &folder) {
                    self.toast(format!("xdg-open: {e}"), true);
                }
            }
            CardAction::CopyPath => {
                ctx.copy_text(path.display().to_string());
                self.toast("Path copied to clipboard", false);
            }
        }
    }

    /// Files dropped on the window: folders become library folders,
    /// packages and executables open directly.
    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for path in dropped {
            if path.is_dir() && !path.join("AppxManifest.xml").is_file() {
                self.add_library_dir(path.clone());
                self.toast(format!("Added {} to the library", path.display()), false);
            } else {
                self.open_title(&path);
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let typing = ctx.memory(|m| m.focused().is_some());
        let (find, rescan, settings, console, escape, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::COMMAND, Key::F),
                i.consume_key(Modifiers::NONE, Key::F5),
                i.consume_key(Modifiers::COMMAND, Key::Comma),
                i.consume_key(Modifiers::COMMAND, Key::L),
                !typing && i.consume_key(Modifiers::NONE, Key::Escape),
                !typing && i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        if find {
            self.page = Page::Library;
            self.focus_search = true;
        }
        if rescan {
            self.rescan();
            self.toast("Library rescanned", false);
        }
        if settings {
            self.page = Page::Settings;
        }
        if console {
            self.page = Page::Console;
        }
        if escape && self.page != Page::Library {
            self.page = Page::Library;
        }
        if enter && self.page == Page::Title && self.running_title().is_none() {
            if let Some(path) = self.selected.clone() {
                self.run(ctx, &path);
            }
        }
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
            let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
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
        if w::nav_item(
            ui,
            Icon::Library,
            "Library",
            matches!(self.page, Page::Library | Page::Title),
            Some(count),
        )
        .clicked()
        {
            self.page = Page::Library;
        }
        let console_badge = match &self.session {
            Some(s) if s.is_running() => Some(("LIVE".to_string(), p.success)),
            Some(Session {
                state: State::Exited { code: Some(c), .. },
                ..
            }) if *c != 0 => Some((format!("EXIT {c}"), p.error)),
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
            let version = ui.add(
                egui::Label::new(RichText::new(crate::VERSION).small().color(p.text_faint))
                    .truncate()
                    .sense(Sense::click()),
            );
            if version
                .on_hover_text(format!("Hematite {} · GPL-3.0-or-later\nClick to copy", crate::VERSION))
                .clicked()
            {
                ui.ctx().copy_text(crate::VERSION.to_string());
            }
            let update_badge = match self.updater.status() {
                Status::Available(r) => Some(match r.channel {
                    UpdateChannel::Releases => format!("Update: {}", r.version),
                    UpdateChannel::Ci => "New CI build".to_string(),
                }),
                Status::Downloading { done, total, .. } if total > 0 => {
                    Some(format!("Updating… {}%", done * 100 / total))
                }
                Status::Downloading { .. } | Status::Installing(_) => Some("Updating…".to_string()),
                Status::Installed(_) => Some("Restart to update".to_string()),
                _ => None,
            };
            if let Some(text) = update_badge {
                if w::chip(ui, &text, p.accent)
                    .on_hover_text("Show the update")
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .interact(Sense::click())
                    .clicked()
                {
                    self.updater.dialog = true;
                }
                ui.add_space(4.0);
            }
            w::chip(ui, "PRE-ALPHA", p.warning)
                .on_hover_text("Hematite runs test programs, not games yet. See the roadmap.");
            ui.add_space(8.0);
            if let Some(name) = self.running_title().map(str::to_owned) {
                let elapsed = self
                    .session
                    .as_ref()
                    .map(|s| s.started.elapsed().as_secs())
                    .unwrap_or(0);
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
                            ui.label(
                                RichText::new("NOW RUNNING")
                                    .font(theme::semibold(10.5))
                                    .color(p.success),
                            );
                        });
                        ui.add(
                            egui::Label::new(RichText::new(&name).font(theme::semibold(14.0)).color(p.text)).truncate(),
                        );
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{}:{:02}", elapsed / 60, elapsed % 60))
                                    .monospace()
                                    .color(p.text_dim),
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
            ui.horizontal(|ui| {
                // Leave room for the sort and view controls on the right (~350px).
                let width = (ui.available_width() - 360.0).clamp(160.0, 360.0);
                let r = w::search_field(ui, &mut self.search, "Search  (Ctrl+F)", width);
                if std::mem::take(&mut self.focus_search) {
                    r.request_focus();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let grid = self.settings.library_view == LibraryView::Grid;
                    let kind = |on: bool| if on { w::Kind::Secondary } else { w::Kind::Ghost };
                    if Button::new(kind(!grid), "")
                        .icon(Icon::List)
                        .show(ui)
                        .on_hover_text("List view")
                        .clicked()
                    {
                        self.settings.library_view = LibraryView::List;
                    }
                    if Button::new(kind(grid), "")
                        .icon(Icon::Library)
                        .show(ui)
                        .on_hover_text("Grid view")
                        .clicked()
                    {
                        self.settings.library_view = LibraryView::Grid;
                    }
                    ui.add_space(8.0);
                    w::segmented(
                        ui,
                        &mut self.settings.library_sort,
                        &[
                            (LibrarySort::Name, "Name"),
                            (LibrarySort::Recent, "Recent"),
                            (LibrarySort::Compatibility, "Compatibility"),
                        ],
                    );
                });
            });
            ui.add_space(14.0);
        }

        if self.titles.is_empty() {
            w::card(ui, |ui| {
                w::empty_state(
                    ui,
                    Icon::Folder,
                    "Your library is empty",
                    "Add a folder with homebrew (.appx, .msix, unpacked packages or .exe files), or drop one onto this window.",
                );
                ui.vertical_centered(|ui| {
                    if Button::primary("Add library folder")
                        .icon(Icon::Plus)
                        .large()
                        .show(ui)
                        .clicked()
                    {
                        self.pick_folder();
                    }
                });
                ui.add_space(16.0);
            });
            return;
        }

        let shown = self.sorted_titles();
        if shown.is_empty() {
            w::empty_state(ui, Icon::Search, "No matches", "Try a different search.");
            return;
        }

        let ctx = ui.ctx().clone();
        let mut action = None;
        let patterns = self.settings.cover_patterns;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| match self.settings.library_view {
                LibraryView::Grid => {
                    let gap = 18.0;
                    let avail = ui.available_width();
                    let min_w = self.settings.card_size.min_width();
                    let cols = (((avail + gap) / (min_w + gap)).floor() as usize).max(1);
                    let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor();
                    for row in shown.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for t in row {
                                let info = CardInfo {
                                    coverage: self.coverage(&t.executable),
                                    running: self.running_title() == Some(t.name.as_str()),
                                    art: self.art_for(&ctx, t),
                                    patterns,
                                    last_played: self.history.get(&t.path).and_then(|e| e.last_played),
                                };
                                if let Some(a) = title_card(ui, p, t, card_w, &info) {
                                    action = Some((t.path.clone(), a));
                                }
                            }
                        });
                        ui.add_space(gap - 8.0);
                    }
                }
                LibraryView::List => {
                    for t in &shown {
                        let info = CardInfo {
                            coverage: self.coverage(&t.executable),
                            running: self.running_title() == Some(t.name.as_str()),
                            art: self.art_for(&ctx, t),
                            patterns,
                            last_played: self.history.get(&t.path).and_then(|e| e.last_played),
                        };
                        if let Some(a) = title_row(ui, p, t, &info) {
                            action = Some((t.path.clone(), a));
                        }
                    }
                }
            });
        if let Some((path, a)) = action {
            self.card_action(&ctx, path, a);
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
            let art = self.art_for(ui.ctx(), &title);
            match art.as_ref().and_then(|a| a.background) {
                Some(bg) => tile_background(ui.painter(), hero, 16.0, bg),
                None => w::paint_cover(
                    ui.painter(),
                    hero,
                    16.0,
                    &title.name,
                    false,
                    self.settings.cover_patterns,
                ),
            }
            w::gradient_rect(
                ui.painter(),
                hero,
                16.0,
                [
                    Color32::TRANSPARENT,
                    Color32::TRANSPARENT,
                    Color32::from_black_alpha(170),
                    Color32::from_black_alpha(120),
                ],
            );
            let art_rect = Rect::from_min_size(pos2(hero.left() + 28.0, hero.bottom() - 132.0), vec2(104.0, 104.0));
            ui.painter().rect_filled(
                art_rect.expand(3.0),
                CornerRadius::same(18),
                Color32::from_white_alpha(30),
            );
            paint_art(
                ui,
                art_rect,
                14.0,
                &title.name,
                art.as_ref(),
                self.settings.cover_patterns,
                0.92,
            );
            let art = art_rect;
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
                    display_version(&m.version)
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
                    if Button::new(w::Kind::Danger, "Stop")
                        .icon(Icon::Stop)
                        .large()
                        .min_width(150.0)
                        .show(ui)
                        .clicked()
                    {
                        self.stop();
                    }
                } else if Button::primary("Play")
                    .icon(Icon::Play)
                    .large()
                    .min_width(150.0)
                    .show(ui)
                    .clicked()
                {
                    let ctx = ui.ctx().clone();
                    self.run(&ctx, &title.path);
                }
                if Button::secondary("Console")
                    .icon(Icon::Console)
                    .large()
                    .show(ui)
                    .clicked()
                {
                    self.page = Page::Console;
                }
                let folder = if title.path.is_dir() {
                    title.path.clone()
                } else {
                    title.path.parent().unwrap_or(&title.path).to_path_buf()
                };
                if Button::secondary("Show folder")
                    .icon(Icon::Folder)
                    .large()
                    .show(ui)
                    .clicked()
                {
                    if let Err(e) = crate::spawn_detached("xdg-open", &folder) {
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
            let sections: Vec<_> = insp
                .sections
                .iter()
                .map(|s| (s.name.clone(), s.rva, s.virtual_size, s.raw_size, s.perms.clone()))
                .collect();
            let dlls: Vec<DllRow> = insp
                .dlls
                .iter()
                .map(|d| {
                    (
                        d.name.clone(),
                        d.delay_loaded,
                        d.imports.iter().map(|i| (i.name.clone(), i.implemented)).collect(),
                    )
                })
                .collect();
            let relocs = headers
                .iter()
                .find(|(k, _)| *k == "Relocations")
                .map(|(_, v)| v.clone())
                .unwrap_or_default();

            // Stat tiles.
            let gap = 14.0;
            let tile_w = ((ui.available_width() - gap * 3.0) / 4.0).floor();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                let verdict = if cov >= 0.999 {
                    "Ready to boot"
                } else if cov >= 0.6 {
                    "Partially supported"
                } else {
                    "Needs work"
                };
                w::stat_tile(
                    ui,
                    tile_w,
                    "Compatibility",
                    &percent(cov),
                    verdict,
                    w::coverage_color(p, cov),
                );
                w::stat_tile(
                    ui,
                    tile_w,
                    "Functions",
                    &format!("{have}/{total}"),
                    "implemented",
                    p.text,
                );
                let entry = self.history.get(&title.path).cloned().unwrap_or_default();
                let (last, last_color, last_caption) = match (entry.last_played, entry.last_exit) {
                    (None, _) => ("Never".to_string(), p.text_dim, "not run yet".to_string()),
                    (Some(t), Some(0)) => ("OK".to_string(), p.success, history::ago(t)),
                    (Some(t), Some(c)) => (format!("Exit {c}"), p.error, history::ago(t)),
                    (Some(t), None) => ("Killed".to_string(), p.warning, history::ago(t)),
                };
                w::stat_tile(ui, tile_w, "Last run", &last, &last_caption, last_color);
                let runs = match entry.runs {
                    1 => "1 run".to_string(),
                    n => format!("{n} runs"),
                };
                w::stat_tile(
                    ui,
                    tile_w,
                    "Play time",
                    &history::duration(entry.play_seconds),
                    &runs,
                    p.text,
                );
            });
            ui.add_space(gap);
            let _ = relocs;

            self.title_settings_card(ui, p, &title.path);
            ui.add_space(gap);

            // Missing functions from the last run, if any.
            if let Some(e) = self
                .history
                .get(&title.path)
                .filter(|e| !e.last_missing.is_empty())
                .cloned()
            {
                egui::Frame::new()
                    .fill(p.error.gamma_multiply(0.10))
                    .stroke(Stroke::new(1.0, p.error.gamma_multiply(0.45)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            w::icon(ui, Icon::Warning, 18.0, p.error);
                            ui.label(
                                RichText::new("Last run stopped at functions Hematite doesn't implement yet")
                                    .font(theme::semibold(14.0))
                                    .color(p.text),
                            );
                        });
                        ui.horizontal_wrapped(|ui| {
                            for m in &e.last_missing {
                                func_pill(ui, p, m, false);
                            }
                        });
                    });
                ui.add_space(gap);
            }

            // System functions.
            w::card(ui, |ui| {
                w::card_title(
                    ui,
                    "System functions",
                    Some("What this title imports, and what Hematite implements so far."),
                );
                w::meter(ui, ui.available_width(), 8.0, cov, w::coverage_color(p, cov));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    w::search_field(
                        ui,
                        &mut self.imports_query,
                        "Filter functions",
                        ui.available_width().min(260.0),
                    );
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
                        w::chip(
                            ui,
                            &format!("{done}/{}", funcs.len()),
                            w::coverage_color(p, done as f32 / funcs.len().max(1) as f32),
                        );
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
                    egui::Grid::new("hdr")
                        .num_columns(2)
                        .spacing([18.0, 8.0])
                        .show(ui, |ui| {
                            for (k, v) in &headers {
                                ui.label(RichText::new(*k).color(p.text_dim));
                                ui.label(RichText::new(v).monospace().color(p.text));
                                ui.end_row();
                            }
                        });
                    ui.add_space(14.0);
                    egui::Grid::new("sections")
                        .num_columns(5)
                        .striped(true)
                        .spacing([18.0, 8.0])
                        .show(ui, |ui| {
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

    /// Per-title options: device family, sound, extra environment.
    fn title_settings_card(&mut self, ui: &mut egui::Ui, p: &Palette, path: &Path) {
        let mut opts = self.title_settings.get(path);
        let before = opts.clone();
        w::card(ui, |ui| {
            w::card_title(ui, "Title settings", Some("Applied the next time you press Play."));
            setting_row(ui, p, "Run as", "Some titles need a PC today.", |ui| {
                w::segmented(
                    ui,
                    &mut opts.device,
                    &[(Device::Xbox, "Xbox One"), (Device::Desktop, "Windows PC")],
                );
            });
            ui.add_space(8.0);
            setting_row(ui, p, "Mute", "Run without sound.", |ui| {
                w::toggle(ui, &mut opts.mute);
            });
            ui.add_space(8.0);
            ui.label(RichText::new("Environment").font(theme::semibold(14.0)).color(p.text));
            ui.label(
                RichText::new("Extra variables for this title, one NAME=value per line (for debugging).")
                    .color(p.text_dim),
            );
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::multiline(&mut opts.environment)
                    .hint_text("HEMATITE_TRACE_WINRT=1")
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(2)
                    .desired_width(ui.available_width())
                    .margin(egui::Margin::symmetric(10, 7)),
            );
            let bad = titles::invalid_environment_lines(&opts.environment);
            if !bad.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    w::icon(ui, Icon::Warning, 14.0, p.warning);
                    ui.label(RichText::new(format!("Ignored (not NAME=value): {}", bad.join(", "))).color(p.warning));
                });
            }
        });
        if opts != before {
            self.title_settings.set(path, opts);
            if let Err(e) = self.title_settings.save() {
                self.toast(format!("Couldn't save title settings: {e}"), true);
            }
        }
    }

    // ------------------------------------------------------------ console

    fn console_page(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            let subtitle = self
                .session
                .as_ref()
                .map(|s| s.status_text())
                .unwrap_or_else(|| "Nothing has run yet".into());
            w::page_header(ui, "Console", &subtitle);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.running_title().is_some() {
                    if Button::new(w::Kind::Danger, "Stop").icon(Icon::Stop).show(ui).clicked() {
                        self.stop();
                    }
                } else if let Some(path) = self
                    .session
                    .as_ref()
                    .map(|s| s.path.clone())
                    .or_else(|| self.selected.clone())
                {
                    if Button::primary("Run again").icon(Icon::Play).show(ui).clicked() {
                        let ctx = ui.ctx().clone();
                        self.run(&ctx, &path);
                    }
                }
            });
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            w::search_field(
                ui,
                &mut self.log_filter,
                "Filter output",
                ui.available_width().min(300.0),
            );
            ui.add_space(8.0);
            w::toggle(ui, &mut self.follow);
            ui.label(RichText::new("Follow output").color(p.text_dim));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::icon_button(ui, Icon::Trash, "Clear").clicked() {
                    self.log.lock().unwrap().clear();
                }
                if w::icon_button(ui, Icon::Save, "Save log to a file").clicked() {
                    let text: Vec<String> = self.log.lock().unwrap().lines.iter().map(|l| l.text.clone()).collect();
                    if let Some(path) = rfd::FileDialog::new().set_file_name("hematite.log").save_file() {
                        match std::fs::write(&path, text.join("\n") + "\n") {
                            Ok(()) => self.toast(format!("Saved {}", path.display()), false),
                            Err(e) => self.toast(format!("{}: {e}", path.display()), true),
                        }
                    }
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
        let missing: BTreeSet<String> = log
            .lines
            .iter()
            .filter_map(|l| l.missing_import().map(str::to_owned))
            .collect();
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
                            ui.label(
                                RichText::new("The title called functions Hematite doesn't implement yet")
                                    .font(theme::semibold(14.0))
                                    .color(p.text),
                            );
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
        let rows: Vec<usize> = (0..log.lines.len())
            .filter(|&i| q.is_empty() || log.lines[i].text.to_lowercase().contains(&q))
            .collect();
        egui::Frame::new()
            .fill(p.terminal)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(ui.available_height());
                if rows.is_empty() {
                    w::empty_state(
                        ui,
                        Icon::Console,
                        "No output",
                        "Run a title and its output will stream here.",
                    );
                    return;
                }
                if log.dropped > 0 {
                    ui.label(
                        RichText::new(format!("… {} older lines dropped", log.dropped))
                            .small()
                            .color(p.text_faint),
                    );
                }
                let row_h = ui.text_style_height(&egui::TextStyle::Monospace) + 6.0;
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .stick_to_bottom(self.follow)
                    .show_rows(ui, row_h, rows.len(), |ui, range| {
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
                            let galley =
                                ui.painter()
                                    .layout_no_wrap(l.text.clone(), egui::FontId::monospace(13.0), text_color);
                            let (r, _) = ui.allocate_exact_size(vec2(galley.size().x + 14.0, row_h), Sense::hover());
                            let bar = Rect::from_min_size(pos2(r.left(), r.top() + 3.0), vec2(3.0, row_h - 6.0));
                            ui.painter().rect_filled(bar, CornerRadius::same(1), tag_color);
                            ui.painter().galley(
                                pos2(r.left() + 12.0, r.center().y - galley.size().y / 2.0),
                                galley,
                                text_color,
                            );
                        }
                    });
            });
    }

    // ------------------------------------------------------------ settings

    fn settings_page(&mut self, ui: &mut egui::Ui, p: &Palette) {
        w::page_header(ui, "Settings", "Changes are saved automatically.");
        ui.add_space(14.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(820.0));
            w::card(ui, |ui| {
                w::card_title(
                    ui,
                    "Library folders",
                    Some("Hematite scans these folders for packages and executables."),
                );
                let mut remove = None;
                if self.settings.library_dirs.is_empty() {
                    ui.label(RichText::new("No folders yet.").color(p.text_faint));
                }
                for (i, d) in self.settings.library_dirs.iter().enumerate() {
                    egui::Frame::new()
                        .fill(p.raised)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                w::icon(ui, Icon::Folder, 16.0, p.text_dim);
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if w::icon_button(ui, Icon::Trash, "Remove folder").clicked() {
                                        remove = Some(i);
                                    }
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(d.display().to_string()).monospace().color(p.text),
                                            )
                                            .truncate(),
                                        );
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
                    if (Button::primary("Add")
                        .icon(Icon::Plus)
                        .enabled(!self.new_dir.trim().is_empty())
                        .show(ui)
                        .clicked()
                        || enter)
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
                setting_row(ui, p, "Search depth", "How many folder levels deep to look.", |ui| {
                    ui.spacing_mut().slider_width = 110.0;
                    ui.add(egui::Slider::new(&mut self.settings.scan_depth, 0..=8));
                });
            });
            ui.add_space(14.0);

            w::card(ui, |ui| {
                w::card_title(
                    ui,
                    "USB drive",
                    Some(
                        "Titles see this folder as a USB drive, E:\\, like one plugged into an Xbox. \
                         Put games here and open them from the title (in RetroArch: Load Content → E:\\).",
                    ),
                );
                let usb = self.settings.usb_drive();
                egui::Frame::new()
                    .fill(p.raised)
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            w::icon(ui, Icon::Folder, 16.0, p.text_dim);
                            ui.add(
                                egui::Label::new(RichText::new(usb.display().to_string()).monospace().color(p.text))
                                    .truncate(),
                            );
                        });
                    });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if Button::primary("Open folder").icon(Icon::Folder).show(ui).clicked() {
                        let _ = std::fs::create_dir_all(&usb);
                        if let Err(e) = crate::spawn_detached("xdg-open", &usb) {
                            self.toast(format!("xdg-open: {e}"), true);
                        }
                    }
                    if Button::secondary("Choose…").show(ui).clicked() {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_title("Choose the USB drive folder")
                            .pick_folder()
                        {
                            self.settings.usb_drive = Some(dir);
                        }
                    }
                    if self.settings.usb_drive.is_some()
                        && Button::ghost("Use default").icon(Icon::Refresh).show(ui).clicked()
                    {
                        self.settings.usb_drive = None;
                    }
                });
            });
            ui.add_space(14.0);

            self.updates_card(ui, p);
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
                    w::segmented(
                        ui,
                        &mut self.settings.theme,
                        &[
                            (Theme::System, "System"),
                            (Theme::Dark, "Dark"),
                            (Theme::Light, "Light"),
                        ],
                    );
                });
                ui.separator();
                ui.label(RichText::new("Accent color").font(theme::semibold(14.0)).color(p.text));
                ui.label(
                    RichText::new(format!(
                        "Buttons, highlights and the logo. Current: {}",
                        self.settings.accent.name()
                    ))
                    .color(p.text_dim),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for a in Accent::PRESETS {
                        let [r, g, b] = a.rgb(self.settings.custom_accent);
                        if w::swatch(
                            ui,
                            Some(Color32::from_rgb(r, g, b)),
                            self.settings.accent == a,
                            a.name(),
                        )
                        .clicked()
                        {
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
                        let editing = ui
                            .memory(|m| m.focused())
                            .is_some_and(|f| f == egui::Id::unique("accent-hex"));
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
                        &[
                            (0.9, "90%"),
                            (1.0, "100%"),
                            (1.1, "110%"),
                            (1.25, "125%"),
                            (1.5, "150%"),
                        ],
                    );
                });
                ui.separator();
                setting_row(
                    ui,
                    p,
                    "Library card size",
                    "How large titles appear in the library grid.",
                    |ui| {
                        w::segmented(
                            ui,
                            &mut self.settings.card_size,
                            &[
                                (CardSize::Small, "Small"),
                                (CardSize::Medium, "Medium"),
                                (CardSize::Large, "Large"),
                            ],
                        );
                    },
                );
                ui.separator();
                setting_row(
                    ui,
                    p,
                    "Cover patterns",
                    "Crystal shards on generated cover art.",
                    |ui| {
                        w::toggle(ui, &mut self.settings.cover_patterns);
                    },
                );
                ui.separator();
                setting_row(
                    ui,
                    p,
                    "Animations",
                    "Hover lifts, toggle slides and other transitions.",
                    |ui| {
                        w::toggle(ui, &mut self.settings.animations);
                    },
                );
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
                setting_row(
                    ui,
                    p,
                    "Console line limit",
                    "Older lines are dropped beyond this.",
                    |ui| {
                        ui.add(
                            egui::DragValue::new(&mut self.settings.max_log_lines)
                                .range(100..=1_000_000)
                                .speed(100),
                        );
                    },
                );
            });
            ui.add_space(14.0);
            let path = settings::config_dir().join("settings.toml");
            ui.label(
                RichText::new(format!("Stored in {}", path.display()))
                    .small()
                    .color(p.text_faint),
            );
        });
    }

    // ------------------------------------------------------------ updates

    fn open_url(&mut self, url: &str) {
        if let Err(e) = crate::spawn_detached("xdg-open", url) {
            self.toast(format!("xdg-open: {e}"), true);
        }
    }

    /// Check results, auto-install and periodic checks.
    fn update_logic(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.updater.take_result() {
            let manual = self.updater.manual;
            match result {
                Status::Available(r) => {
                    let skipped = self.settings.skipped_update.as_deref() == Some(r.version.as_str());
                    let auto = self.settings.auto_install
                        && !manual
                        && !skipped
                        && r.archive.is_some()
                        && update::install_dir().is_ok();
                    if auto {
                        self.updater.auto = true;
                        self.updater.install(ctx, r);
                    } else if manual || (!skipped && self.updater.offered.as_deref() != Some(r.version.as_str())) {
                        self.updater.offered = Some(r.version.clone());
                        self.updater.dialog = true;
                    }
                }
                Status::UpToDate if manual => self.toast(format!("Hematite {} is up to date.", crate::VERSION), false),
                Status::Failed { error, .. } if manual => self.toast(error, true),
                _ => {}
            }
        }
        if let Some(result) = self.updater.take_install_result() {
            if self.updater.auto {
                match result {
                    Status::Installed(r) => self.toast(
                        format!("{} installed. Restart Hematite to use it.", update_name(&r)),
                        false,
                    ),
                    // Show what went wrong, with Try again.
                    _ => self.updater.dialog = true,
                }
            }
        }
        // While open, look again now and then: CI builds land often.
        if self.settings.check_updates && self.automation.is_none() {
            let every = match self.settings.update_channel {
                UpdateChannel::Releases => Duration::from_secs(6 * 3600),
                UpdateChannel::Ci => Duration::from_secs(3600),
            };
            if self.updater.last_check.is_none_or(|t| t.elapsed() >= every) && !self.updater.busy() {
                self.updater.check(ctx, self.settings.update_channel, false);
            }
            ctx.request_repaint_after(Duration::from_secs(600));
        }
    }

    fn updates_card(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        w::card(ui, |ui| {
            w::card_title(
                ui,
                "Updates",
                Some(if self.settings.auto_install && self.settings.check_updates {
                    "Updates come from GitHub and install in the background."
                } else {
                    "Updates come from GitHub. Nothing installs without asking."
                }),
            );
            setting_row(
                ui,
                p,
                "Check at startup",
                "Look for a new release each time Hematite opens.",
                |ui| {
                    w::toggle(ui, &mut self.settings.check_updates);
                },
            );
            // No checks, no automatic installs: switching checks off
            // switches this off too, rather than leaving it on but inert.
            if !self.settings.check_updates {
                self.settings.auto_install = false;
            }
            let before = self.settings.update_channel;
            setting_row(
                ui,
                p,
                "Update from",
                match before {
                    UpdateChannel::Releases => "Tested versions, with release notes.",
                    UpdateChannel::Ci => "Each change that passes CI. Newest, least tested.",
                },
                |ui| {
                    w::segmented(
                        ui,
                        &mut self.settings.update_channel,
                        &[(UpdateChannel::Releases, "Releases"), (UpdateChannel::Ci, "CI builds")],
                    );
                },
            );
            ui.add_enabled_ui(self.settings.check_updates, |ui| {
                setting_row(
                    ui,
                    p,
                    "Install automatically",
                    match self.settings.update_channel {
                        UpdateChannel::Releases => "Get new releases in the background; they apply on restart.",
                        UpdateChannel::Ci => "Get new CI builds in the background; they apply on restart.",
                    },
                    |ui| {
                        w::toggle(ui, &mut self.settings.auto_install);
                    },
                );
            });
            if self.settings.update_channel != before && !self.updater.busy() {
                self.updater.check(&ctx, self.settings.update_channel, true);
            }
            ui.separator();
            let status = self.updater.status();
            ui.horizontal(|ui| {
                let (icon, color, text) = match &status {
                    Status::Idle => (
                        Icon::Refresh,
                        p.text_dim,
                        format!("You have Hematite {}.", crate::VERSION),
                    ),
                    Status::Checking => (Icon::Refresh, p.text_dim, "Checking for updates…".to_string()),
                    Status::UpToDate => (
                        Icon::Check,
                        p.success,
                        format!("Hematite {} is up to date.", crate::VERSION),
                    ),
                    Status::Available(r) => (Icon::Download, p.accent, format!("{} is available.", update_name(r))),
                    Status::Downloading {
                        release, done, total, ..
                    } => (
                        Icon::Download,
                        p.accent,
                        format!(
                            "Downloading {}… {}%",
                            release.version,
                            if *total > 0 { done * 100 / total } else { 0 }
                        ),
                    ),
                    Status::Installing(r) => (Icon::Download, p.accent, format!("Installing {}…", r.version)),
                    Status::Installed(r) => (
                        Icon::Check,
                        p.success,
                        format!("{} is installed. Restart to use it.", update_name(r)),
                    ),
                    Status::Failed { error, .. } => (Icon::Warning, p.error, error.clone()),
                };
                if matches!(status, Status::Checking) {
                    ui.add(egui::Spinner::new().size(16.0).color(p.text_dim));
                } else {
                    w::icon(ui, icon, 16.0, color);
                }
                ui.add(egui::Label::new(RichText::new(text).color(p.text)).wrap());
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let busy = self.updater.busy();
                if Button::primary("Check now")
                    .icon(Icon::Refresh)
                    .enabled(!busy)
                    .show(ui)
                    .clicked()
                {
                    if self.updater.installed() {
                        self.updater.dialog = true;
                    } else {
                        self.updater.check(&ctx, self.settings.update_channel, true);
                    }
                }
                if matches!(
                    status,
                    Status::Available(_)
                        | Status::Downloading { .. }
                        | Status::Installing(_)
                        | Status::Installed(_)
                        | Status::Failed { release: Some(_), .. }
                ) && Button::secondary("Show update").icon(Icon::Download).show(ui).clicked()
                {
                    self.updater.dialog = true;
                }
                if Button::ghost("All releases").show(ui).clicked() {
                    self.open_url(&format!("https://github.com/{}/releases", update::REPO));
                }
            });
            if let Some(v) = self.settings.skipped_update.clone() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Skipped version {v}."))
                            .small()
                            .color(p.text_faint),
                    );
                    if ui.small_button("Undo").clicked() {
                        self.settings.skipped_update = None;
                    }
                });
            }
        });
    }

    fn update_dialog(&mut self, ctx: &egui::Context, p: &Palette) {
        if !self.updater.dialog {
            return;
        }
        let status = self.updater.status();
        if matches!(status, Status::Idle | Status::Checking | Status::UpToDate) {
            self.updater.dialog = false;
            return;
        }
        enum Act {
            Install(update::Release),
            Skip(String),
            Open(String),
            Restart,
            Close,
        }
        let mut act = None;
        let running = self.session.as_ref().is_some_and(crate::runner::Session::is_running);
        let modal = egui::Modal::new(egui::Id::unique("hematite-update"))
            .backdrop_color(Color32::from_black_alpha(140))
            .frame(
                w::card_frame(p)
                    .inner_margin(egui::Margin::same(24))
                    .shadow(egui::Shadow {
                        offset: [0, 12],
                        blur: 40,
                        spread: 0,
                        color: Color32::from_black_alpha(120),
                    }),
            )
            .show(ctx, |ui| {
                ui.set_width(520.0);
                let header = |ui: &mut egui::Ui, icon: Icon, color: Color32, title: &str, sub: &str| {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                        ui.painter()
                            .circle_filled(rect.center(), 22.0, w::mix(p.card, color, 0.18));
                        w::paint_icon(
                            ui.painter(),
                            Rect::from_center_size(rect.center(), vec2(24.0, 24.0)),
                            icon,
                            color,
                        );
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new(title).font(theme::semibold(18.0)).color(p.text));
                            ui.label(RichText::new(sub).color(p.text_dim));
                        });
                    });
                    ui.add_space(14.0);
                };
                let notes = |ui: &mut egui::Ui, r: &update::Release| {
                    if r.notes.trim().is_empty() {
                        return;
                    }
                    egui::Frame::new()
                        .fill(p.raised)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(16, 12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for line in update::note_lines(&r.notes) {
                                    match line {
                                        NoteLine::Heading(t) => {
                                            ui.label(RichText::new(t).font(theme::semibold(15.0)).color(p.text));
                                        }
                                        NoteLine::Bullet(t) => {
                                            ui.horizontal_top(|ui| {
                                                ui.label(RichText::new("•").color(p.accent));
                                                ui.add(egui::Label::new(RichText::new(t).color(p.text_dim)).wrap());
                                            });
                                        }
                                        NoteLine::Text(t) => {
                                            ui.add(egui::Label::new(RichText::new(t).color(p.text_dim)).wrap());
                                        }
                                        NoteLine::Gap => ui.add_space(4.0),
                                    }
                                }
                            });
                        });
                    ui.add_space(16.0);
                };
                let buttons = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| add(ui));
                };
                match &status {
                    Status::Available(r) => {
                        header(
                            ui,
                            Icon::Download,
                            p.accent,
                            &format!("{} is available", update_name(r)),
                            &format!("You have {}.", crate::VERSION),
                        );
                        notes(ui, r);
                        let blocked = match (update::install_dir(), &r.archive) {
                            (Err(why), _) => Some(why),
                            (Ok(_), None) => Some(format!(
                                "This release has no download for linux-{}.",
                                std::env::consts::ARCH
                            )),
                            (Ok(_), Some(_)) => None,
                        };
                        if let Some(why) = &blocked {
                            ui.horizontal(|ui| {
                                w::icon(ui, Icon::Warning, 16.0, p.warning);
                                ui.add(egui::Label::new(RichText::new(why).color(p.text_dim)).wrap());
                            });
                            ui.add_space(12.0);
                        } else if let Some(a) = &r.archive {
                            ui.label(
                                RichText::new(format!("Download size {}", update::size(a.size)))
                                    .small()
                                    .color(p.text_faint),
                            );
                            ui.add_space(8.0);
                        }
                        buttons(ui, &mut |ui| {
                            if blocked.is_none() {
                                if Button::primary("Update now").icon(Icon::Download).show(ui).clicked() {
                                    act = Some(Act::Install(r.clone()));
                                }
                            } else if Button::primary("Open release page").show(ui).clicked() {
                                act = Some(Act::Open(r.page.clone()));
                            }
                            if Button::secondary("Later").show(ui).clicked() {
                                act = Some(Act::Close);
                            }
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                if Button::ghost("Skip this version").show(ui).clicked() {
                                    act = Some(Act::Skip(r.version.clone()));
                                }
                            });
                        });
                    }
                    Status::Downloading {
                        release,
                        done,
                        total,
                        started,
                    } => {
                        header(
                            ui,
                            Icon::Download,
                            p.accent,
                            &format!("Downloading {}", update_name(release)),
                            "You can keep using Hematite while this runs.",
                        );
                        let f = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
                        w::meter(ui, ui.available_width(), 10.0, f, p.accent);
                        ui.add_space(6.0);
                        let secs = started.elapsed().as_secs_f64().max(0.1);
                        let rate = *done as f64 / secs;
                        let mut info = format!("{} of {}", update::size(*done), update::size(*total));
                        if secs > 0.5 && rate > 0.0 {
                            info += &format!(" · {}/s", update::size(rate as u64));
                            if *total > *done {
                                let left = ((*total - *done) as f64 / rate).ceil() as u64;
                                info += &if left >= 60 {
                                    format!(" · {} min {} s left", left / 60, left % 60)
                                } else {
                                    format!(" · {left} s left")
                                };
                            }
                        }
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(info).small().color(p.text_dim));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(percent(f)).font(theme::semibold(13.0)).color(p.text));
                            });
                        });
                        ui.add_space(16.0);
                        buttons(ui, &mut |ui| {
                            if Button::secondary("Hide").show(ui).clicked() {
                                act = Some(Act::Close);
                            }
                        });
                    }
                    Status::Installing(r) => {
                        header(
                            ui,
                            Icon::Download,
                            p.accent,
                            &format!("Installing {}", update_name(r)),
                            "Checking the download and replacing the program files…",
                        );
                        w::meter(ui, ui.available_width(), 10.0, 1.0, p.accent);
                        ui.add_space(16.0);
                    }
                    Status::Installed(r) => {
                        header(
                            ui,
                            Icon::Check,
                            p.success,
                            &format!("{} is installed", update_name(r)),
                            "Restart Hematite to start using it.",
                        );
                        if running {
                            ui.horizontal(|ui| {
                                w::icon(ui, Icon::Warning, 16.0, p.warning);
                                ui.label(RichText::new("Stop the running title before restarting.").color(p.text_dim));
                            });
                            ui.add_space(12.0);
                        }
                        buttons(ui, &mut |ui| {
                            if Button::primary("Restart now")
                                .icon(Icon::Refresh)
                                .enabled(!running)
                                .show(ui)
                                .clicked()
                            {
                                act = Some(Act::Restart);
                            }
                            if Button::secondary("Later").show(ui).clicked() {
                                act = Some(Act::Close);
                            }
                        });
                    }
                    Status::Failed { release, error } => {
                        header(
                            ui,
                            Icon::Warning,
                            p.error,
                            "The update didn't install",
                            "Your current version still works.",
                        );
                        ui.add(egui::Label::new(RichText::new(error).color(p.text_dim)).wrap());
                        ui.add_space(16.0);
                        buttons(ui, &mut |ui| {
                            if let Some(r) = release {
                                if Button::primary("Try again").icon(Icon::Refresh).show(ui).clicked() {
                                    act = Some(Act::Install(r.clone()));
                                }
                                if Button::secondary("Open release page").show(ui).clicked() {
                                    act = Some(Act::Open(r.page.clone()));
                                }
                            }
                            if Button::ghost("Close").show(ui).clicked() {
                                act = Some(Act::Close);
                            }
                        });
                    }
                    Status::Idle | Status::Checking | Status::UpToDate => {}
                }
            });
        if modal.should_close() && act.is_none() {
            act = Some(Act::Close);
        }
        match act {
            Some(Act::Install(r)) => {
                self.updater.auto = false;
                self.updater.install(ctx, r);
            }
            Some(Act::Skip(v)) => {
                self.settings.skipped_update = Some(v);
                self.updater.dialog = false;
            }
            Some(Act::Open(url)) => self.open_url(&url),
            Some(Act::Restart) => match update::restart() {
                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => self.toast(format!("Could not restart: {e}"), true),
            },
            Some(Act::Close) => self.updater.dialog = false,
            None => {}
        }
    }

    fn toast_ui(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some((msg, error, shown_at)) = self.toast.clone() else {
            return;
        };
        // Errors stay longer; everything fades out over the last half second.
        let life = if error { 8.0 } else { 4.0 };
        let age = shown_at.elapsed().as_secs_f32();
        if age > life {
            self.toast = None;
            return;
        }
        let opacity = ((life - age) / 0.5).clamp(0.0, 1.0);
        ctx.request_repaint_after(Duration::from_millis(if opacity < 1.0 { 16 } else { 250 }));
        let mut close = false;
        egui::Area::new(egui::Id::unique("hematite-toast"))
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                egui::Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0, if error { p.error } else { p.border }))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .shadow(egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(90),
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            w::icon(
                                ui,
                                if error { Icon::Warning } else { Icon::Check },
                                16.0,
                                if error { p.error } else { p.success },
                            );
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

/// What a library card/row needs besides the title itself.
struct CardInfo {
    coverage: Option<f32>,
    running: bool,
    art: Option<Art>,
    patterns: bool,
    last_played: Option<u64>,
}

/// "#RRGGBB" / "#RGB" / named "transparent" -> color.
fn parse_css_color(s: &str) -> Option<Color32> {
    let h = s.trim().strip_prefix('#')?;
    if !h.is_ascii() {
        return None;
    }
    let v = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
    match h.len() {
        6 => Some(Color32::from_rgb(v(0, 2)?, v(2, 2)?, v(4, 2)?)),
        3 => Some(Color32::from_rgb(v(0, 1)? * 17, v(1, 1)? * 17, v(2, 1)? * 17)),
        _ => None,
    }
}

/// Tile-colored backdrop: the title's own background, lit from the top-left.
fn tile_background(painter: &egui::Painter, rect: Rect, radius: f32, bg: Color32) {
    let light = w::mix(bg, Color32::WHITE, 0.16);
    let dark = w::mix(bg, Color32::BLACK, 0.35);
    w::gradient_rect(painter, rect, radius, [light, bg, bg, dark]);
}

/// Cover area: package icon on its tile color when the title has artwork,
/// otherwise the generated cover with initials. `icon_scale` is the icon's
/// share of the shorter side.
fn paint_art(ui: &egui::Ui, rect: Rect, radius: f32, name: &str, art: Option<&Art>, patterns: bool, icon_scale: f32) {
    match art {
        Some(a) => {
            match a.background {
                Some(bg) => tile_background(ui.painter(), rect, radius, bg),
                None => w::paint_cover(ui.painter(), rect, radius, name, false, patterns),
            }
            let side = rect.width().min(rect.height()) * icon_scale;
            let r = Rect::from_center_size(rect.center(), vec2(side, side));
            egui::Image::new((a.texture.id(), r.size()))
                .corner_radius(CornerRadius::same((side * 0.16).min(255.0) as u8))
                .paint_at(ui, r);
        }
        None => w::paint_cover(ui.painter(), rect, radius, name, true, patterns),
    }
}

fn card_menu(resp: &egui::Response, running: bool) -> Option<CardAction> {
    let mut action = None;
    resp.context_menu(|ui| {
        ui.set_min_width(170.0);
        if ui.add_enabled(!running, egui::Button::new("Play")).clicked() {
            action = Some(CardAction::Play);
        }
        if ui.button("Details").clicked() {
            action = Some(CardAction::Open);
        }
        ui.separator();
        if ui.button("Show folder").clicked() {
            action = Some(CardAction::ShowFolder);
        }
        if ui.button("Copy path").clicked() {
            action = Some(CardAction::CopyPath);
        }
    });
    action
}

/// A package version as the title itself shows it: packages always have
/// four parts (`1.19.1.0`), and a trailing `.0` revision is dropped
/// (`1.19.1`). At least three parts are kept (`0.1.0.0` → `0.1.0`).
fn display_version(v: &str) -> String {
    let parts: Vec<&str> = v.split('.').collect();
    if parts.len() == 4 && parts[3].trim_start_matches('0').is_empty() {
        parts[..3].join(".")
    } else {
        v.to_string()
    }
}

fn subtitle(t: &Title, last_played: Option<u64>) -> String {
    let kind = match &t.kind {
        TitleKind::Package(m) => format!("v{}", display_version(&m.version)),
        TitleKind::LooseExe => "Executable".to_string(),
    };
    match last_played {
        Some(at) => format!("{kind} · {}", history::ago(at)),
        None => kind,
    }
}

/// One library card.
fn title_card(ui: &mut egui::Ui, p: &Palette, t: &Title, width: f32, info: &CardInfo) -> Option<CardAction> {
    let cover_h = (width * 9.0 / 16.0).round();
    let height = cover_h + 84.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(t.path.display().to_string());
    let hover = ui.ctx().animate_bool_responsive(resp.id, resp.hovered());
    let painter = ui.painter().clone();

    let rect = rect.translate(vec2(0.0, -3.0 * hover));
    if hover > 0.0 {
        painter.rect_filled(
            rect.translate(vec2(0.0, 8.0)).shrink(6.0),
            CornerRadius::same(14),
            Color32::from_black_alpha((60.0 * hover) as u8),
        );
    }
    let border = w::mix(p.border, p.accent, hover);
    painter.rect(
        rect,
        CornerRadius::same(14),
        p.card,
        Stroke::new(1.0 + hover * 0.5, border),
        StrokeKind::Inside,
    );

    let cover = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(width - 12.0, cover_h - 6.0));
    paint_art(ui, cover, 10.0, &t.name, info.art.as_ref(), info.patterns, 0.62);

    // Play button over the cover on hover.
    let mut played = false;
    if hover > 0.01 || info.running {
        let c = cover.center();
        let r = 26.0;
        let btn = Rect::from_center_size(c, vec2(r * 2.0, r * 2.0));
        let pr = ui.interact(btn, resp.id.with("play"), Sense::click());
        let fill = if pr.hovered() { p.accent_hover } else { p.accent };
        painter.circle_filled(c, r + 3.0, Color32::from_black_alpha((70.0 * hover) as u8));
        painter.circle_filled(
            c,
            r,
            fill.gamma_multiply(hover.max(if info.running { 1.0 } else { 0.0 })),
        );
        let icon_rect = Rect::from_center_size(c + vec2(2.0, 0.0), vec2(20.0, 20.0));
        w::paint_icon(
            &painter,
            icon_rect,
            if info.running { Icon::Stop } else { Icon::Play },
            p.on_accent,
        );
        played = pr.clicked() && !info.running;
    }
    if info.running {
        let badge = Rect::from_min_size(cover.min + vec2(10.0, 10.0), vec2(64.0, 22.0));
        painter.rect_filled(badge, CornerRadius::same(11), p.success);
        painter.text(
            badge.center(),
            Align2::CENTER_CENTER,
            "RUNNING",
            theme::semibold(10.5),
            Color32::BLACK,
        );
    }

    // Text.
    let x = rect.left() + 14.0;
    let mut y = cover.bottom() + 12.0;
    let name = painter.layout(t.name.clone(), theme::semibold(15.0), p.text, width - 28.0);
    let name_h = name.rows.first().map(|r| r.height()).unwrap_or(18.0);
    painter
        .with_clip_rect(Rect::from_min_size(pos2(x, y), vec2(width - 28.0, name_h)))
        .galley(pos2(x, y), name, p.text);
    y += name_h + 4.0;
    let sub = painter.layout_no_wrap(
        subtitle(t, info.last_played),
        egui::FontId::proportional(12.5),
        p.text_dim,
    );
    painter
        .with_clip_rect(Rect::from_min_size(pos2(x, y), vec2(width - 28.0, 18.0)))
        .galley(pos2(x, y), sub, p.text_dim);

    // Compatibility meter.
    let my = rect.bottom() - 18.0;
    match info.coverage {
        Some(f) => {
            let color = w::coverage_color(p, f);
            let bar = Rect::from_min_size(pos2(x, my - 3.0), vec2(width - 28.0 - 44.0, 6.0));
            painter.rect_filled(bar, CornerRadius::same(3), p.raised);
            painter.rect_filled(
                Rect::from_min_size(bar.min, vec2((bar.width() * f).max(6.0), 6.0)),
                CornerRadius::same(3),
                color,
            );
            painter.text(
                pos2(rect.right() - 14.0, my),
                Align2::RIGHT_CENTER,
                percent(f),
                theme::semibold(12.0),
                color,
            );
        }
        None => {
            painter.text(
                pos2(x, my),
                Align2::LEFT_CENTER,
                "Unreadable executable",
                egui::FontId::proportional(12.0),
                p.error,
            );
        }
    }

    if played {
        return Some(CardAction::Play);
    }
    if resp.clicked() {
        return Some(CardAction::Open);
    }
    card_menu(&resp, info.running)
}

/// One row in the list view.
fn title_row(ui: &mut egui::Ui, p: &Palette, t: &Title, info: &CardInfo) -> Option<CardAction> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 68.0), Sense::click());
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(t.path.display().to_string());
    let hovered = resp.hovered();
    let painter = ui.painter().clone();
    let fill = if hovered { p.raised } else { p.card };
    painter.rect(
        rect.shrink2(vec2(0.0, 3.0)),
        CornerRadius::same(12),
        fill,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );

    let art = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(48.0, 48.0));
    paint_art(ui, art, 9.0, &t.name, info.art.as_ref(), info.patterns, 0.78);

    let x = art.right() + 14.0;
    let text_w = (rect.width() - 74.0 - 260.0).max(80.0);
    let name = painter.layout_no_wrap(t.name.clone(), theme::semibold(15.0), p.text);
    painter
        .with_clip_rect(Rect::from_min_size(pos2(x, rect.top() + 14.0), vec2(text_w, 22.0)))
        .galley(pos2(x, rect.top() + 14.0), name, p.text);
    let sub = painter.layout_no_wrap(
        subtitle(t, info.last_played),
        egui::FontId::proportional(12.5),
        p.text_dim,
    );
    painter
        .with_clip_rect(Rect::from_min_size(pos2(x, rect.top() + 38.0), vec2(text_w, 18.0)))
        .galley(pos2(x, rect.top() + 38.0), sub, p.text_dim);

    // Right side: compatibility then play.
    let cy = rect.center().y;
    let play_c = pos2(rect.right() - 34.0, cy);
    let play_rect = Rect::from_center_size(play_c, vec2(40.0, 40.0));
    let pr = ui
        .interact(play_rect, resp.id.with("play"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let pfill = if info.running {
        p.success
    } else if pr.hovered() {
        p.accent_hover
    } else if hovered {
        p.accent
    } else {
        p.raised
    };
    painter.circle_filled(play_c, 18.0, pfill);
    let fg = if info.running || hovered || pr.hovered() {
        p.on_accent
    } else {
        p.text_dim
    };
    w::paint_icon(
        &painter,
        Rect::from_center_size(play_c + vec2(1.5, 0.0), vec2(15.0, 15.0)),
        if info.running { Icon::Stop } else { Icon::Play },
        fg,
    );

    if let Some(f) = info.coverage {
        let color = w::coverage_color(p, f);
        let bar = Rect::from_min_size(pos2(play_rect.left() - 190.0, cy - 3.0), vec2(120.0, 6.0));
        painter.rect_filled(bar, CornerRadius::same(3), p.raised);
        painter.rect_filled(
            Rect::from_min_size(bar.min, vec2((bar.width() * f).max(6.0), 6.0)),
            CornerRadius::same(3),
            color,
        );
        painter.text(
            pos2(bar.right() + 12.0, cy),
            Align2::LEFT_CENTER,
            percent(f),
            theme::semibold(12.5),
            color,
        );
    }

    if pr.clicked() && !info.running {
        return Some(CardAction::Play);
    }
    if resp.clicked() {
        return Some(CardAction::Open);
    }
    card_menu(&resp, info.running)
}

/// Dim the window and show a drop target while files are dragged over it.
fn drop_overlay(ctx: &egui::Context, p: &Palette) {
    if ctx.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let screen = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("drop-overlay"),
    ));
    painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(150));
    let target = Rect::from_center_size(screen.center(), vec2(420.0, 180.0));
    painter.rect(
        target,
        CornerRadius::same(18),
        p.card,
        Stroke::new(2.0, p.accent),
        StrokeKind::Inside,
    );
    w::paint_icon(
        &painter,
        Rect::from_center_size(target.center() - vec2(0.0, 30.0), vec2(34.0, 34.0)),
        Icon::Plus,
        p.accent,
    );
    painter.text(
        target.center() + vec2(0.0, 18.0),
        Align2::CENTER_CENTER,
        "Drop to add to Hematite",
        theme::semibold(18.0),
        p.text,
    );
    painter.text(
        target.center() + vec2(0.0, 46.0),
        Align2::CENTER_CENTER,
        "Folders join the library · packages and .exe files open",
        egui::FontId::proportional(13.0),
        p.text_dim,
    );
}

/// Function name pill with ✔ / ✖ coloring.
fn func_pill(ui: &mut egui::Ui, p: &Palette, name: &str, ok: bool) {
    let color = if ok { p.success } else { p.error };
    // Long (mangled C++) names are cut to the row's width; hover for all of it.
    let max_text = (ui.max_rect().width() - 34.0).max(40.0);
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), egui::FontId::monospace(12.5), p.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_text);
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    let size = vec2(galley.size().x + 34.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if cut {
        resp.on_hover_text(name);
    }
    ui.painter().rect(
        rect,
        CornerRadius::same(7),
        color.gamma_multiply(0.10),
        Stroke::new(1.0, color.gamma_multiply(0.35)),
        StrokeKind::Inside,
    );
    let ir = Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(11.0, 11.0));
    w::paint_icon(ui.painter(), ir, if ok { Icon::Check } else { Icon::Cross }, color);
    ui.painter().galley(
        pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0),
        galley,
        p.text,
    );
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
                let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                w::paint_logo(ui.painter(), r, p.accent);
            });
        });
}

/// "Hematite 2026.12.3" or "CI build 2026.12.4-dev+abc1234".
fn update_name(r: &update::Release) -> String {
    match r.channel {
        UpdateChannel::Releases => format!("Hematite {}", r.version),
        UpdateChannel::Ci => format!("CI build {}", r.version),
    }
}

/// Label + description on the left, control on the right. The control is
/// placed first so the text wraps in the space left of it, never under it.
fn setting_row(ui: &mut egui::Ui, p: &Palette, title: &str, desc: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            control(ui);
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(RichText::new(title).font(theme::semibold(14.0)).color(p.text)).wrap());
                ui.add(egui::Label::new(RichText::new(desc).color(p.text_dim)).wrap());
            });
        });
    });
}

/// A coverage fraction as a whole percent, rounded down: 461/463 is 99%,
/// not 100%, which is kept for titles with everything implemented.
fn percent(f: f32) -> String {
    format!("{}%", (f.clamp(0.0, 1.0) * 100.0).floor() as u32)
}

impl eframe::App for HematiteApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_theme(ctx);
        self.update_logic(ctx);
        if let Some(s) = &mut self.session {
            let finished = s.poll();
            if finished {
                let msg = s.status_text();
                self.log.lock().unwrap().push(Stream::Info, msg);
            }
            if s.is_running() {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
            if finished {
                self.record_session();
            }
        }
        // Automation holds the screenshot until the update reaches the
        // state it wants to show.
        let update_mode = self.automation.as_ref().and_then(|a| a.update.clone());
        if let (Some(_), Status::Available(r)) = (&update_mode, self.updater.status()) {
            if !self.updater.busy() {
                self.updater.install(ctx, r);
            }
        }
        // "restart": once installed, press Restart now (the new process,
        // which inherits this environment, takes the screenshot).
        if update_mode.as_deref() == Some("restart") && self.updater.installed() {
            match update::restart() {
                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => eprintln!("hematite-gui: restart failed: {e}"),
            }
            self.automation = None;
            return;
        }
        let update_busy = match (update_mode.as_deref(), self.updater.status()) {
            (Some("progress"), Status::Downloading { done, total, .. }) => total == 0 || done * 100 / total < 40,
            (Some(_), Status::Available(_) | Status::Checking) => true,
            (Some("progress"), _) => false,
            _ => self.updater.busy(),
        };
        if let Some(a) = &mut self.automation {
            let running = self.session.as_ref().is_some_and(Session::is_running);
            if a.should_autorun() {
                let page = a.page;
                if let Some(path) = self.selected.clone() {
                    self.run(ctx, &path);
                }
                self.page = page;
            } else {
                a.tick(ctx, running || update_busy);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let p = theme::palette(ui.ctx());
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);
        self.handle_drops(&ctx);
        egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(232.0)
            .frame(
                egui::Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(egui::Margin::symmetric(14, 0))
                    .stroke(Stroke::new(1.0, p.border)),
            )
            .show(ui, |ui| self.sidebar(ui, &p));
        egui::CentralPanel::default_margins()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin {
                left: 32,
                right: 32,
                top: 26,
                bottom: 20,
            }))
            .show(ui, |ui| match self.page {
                Page::Library => self.library_page(ui, &p),
                Page::Title => self.title_page(ui, &p),
                Page::Console => self.console_page(ui, &p),
                Page::Settings => self.settings_page(ui, &p),
            });
        drop_overlay(&ctx, &p);
        self.update_dialog(&ctx, &p);
        self.toast_ui(&ctx, &p);
        self.persist_settings();
    }
}

#[cfg(test)]
mod tests {
    use super::{display_version, parse_css_color};

    #[test]
    fn css_colors() {
        assert_eq!(
            parse_css_color("#ff0000"),
            Some(eframe::egui::Color32::from_rgb(255, 0, 0))
        );
        assert_eq!(
            parse_css_color("#f00"),
            Some(eframe::egui::Color32::from_rgb(255, 0, 0))
        );
        // Non-ASCII from a package manifest (this panicked).
        assert_eq!(parse_css_color("#€"), None);
        assert_eq!(parse_css_color("transparent"), None);
    }

    #[test]
    fn versions_drop_a_zero_revision() {
        assert_eq!(display_version("1.19.1.0"), "1.19.1");
        assert_eq!(display_version("0.1.0.0"), "0.1.0");
        assert_eq!(display_version("2.0.3.7"), "2.0.3.7");
        assert_eq!(display_version("1.2"), "1.2");
    }
}
