pub mod cache; pub mod engine; pub mod graphics; pub mod launch; pub mod logs; pub mod updates;

use std::{collections::HashMap, path::{Path, PathBuf}, sync::mpsc::{self, Receiver}, time::{Duration, Instant}};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Id, Key, Layout, Margin,
    Modifiers, Order, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2,
};
use larp_launcher::{
    cache_ops::{self, CacheStats, ClearReport}, gamepad::{GamepadAction, GamepadPoller},
    launcher::{self, ConsoleProfile, LaunchController, LaunchPhase, LaunchSnapshot},
    options_ini::{MenuStyleIni, OptionsIni}, paths::{self, GameDirStatus, LarpPaths, TitleSettingsFile},
    settings_ini::{SettingSection, SettingsIniDoc},
    updater::{self, GpuFilter, InstallSummary, OsFilter, PlatformTarget, ReleaseAsset, ReleaseInfo, UpdateProgress},
};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavTab { Launch, Graphics, Engine, Cache, Logs, Updates }
impl NavTab {
    pub const ALL: [NavTab; 6] = [Self::Launch, Self::Graphics, Self::Engine, Self::Cache, Self::Logs, Self::Updates];
    pub fn label(self) -> &'static str {
        match self { Self::Launch => "Launch", Self::Graphics => "Graphics & Upscaling", Self::Engine => "Engine & Streaming", Self::Cache => "Shader Cache", Self::Logs => "Logs & Tools", Self::Updates => "Updates" }
    }
    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Launch => "Console profile, game verification, and live launch monitor",
            Self::Graphics => "Pre-launch F10 settings editor (data/*/settings.ini)",
            Self::Engine => "Frame rate cap, streaming memory budget, and startup layer options",
            Self::Cache => "Translated shaders, compiled pipelines, and cache maintenance",
            Self::Logs => "Live play logs, error diagnostics, and silent larp utilities",
            Self::Updates => "GitHub releases, changelogs, and safe in-place runtime updates",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogPane { PlayLog, ErrorLog, ToolOutput }
#[derive(Clone, Debug)]
pub enum FolderPickTarget { GameDir, SettingKey(String) }
pub struct Toast { pub message: String, pub is_error: bool, pub created: Instant }

pub struct LauncherApp {
    pub paths: LarpPaths, pub game_dir: Option<PathBuf>, pub game_dir_status: GameDirStatus,
    pub profile: ConsoleProfile, pub skip_intro: bool,
    pub options_ini: OptionsIni, pub options_dirty: bool, pub stream_budget_draft: u32,
    pub menu_style_ini: MenuStyleIni, pub menu_style_dirty: bool,
    pub settings_files: Vec<TitleSettingsFile>, pub selected_settings_idx: usize,
    pub settings_doc: SettingsIniDoc, saved_settings_values: HashMap<String, String>, pub settings_dirty: bool,
    pub active_tab: NavTab, pub graphics_search: String, pub graphics_modified_only: bool,
    pub cache_stats: Option<CacheStats>, pub cache_scanning: bool, cache_rx: Option<Receiver<CacheStats>>,
    pub cache_op_busy: bool, cache_op_rx: Option<Receiver<anyhow::Result<ClearReport>>>, pub last_cache_report: Option<ClearReport>,
    folder_pick_rx: Option<Receiver<(FolderPickTarget, anyhow::Result<Option<PathBuf>>)>>, pub folder_pick_busy: bool,
    pub tool_busy: Option<String>, tool_rx: Option<Receiver<(String, anyhow::Result<String>)>>,
    pub tool_output_title: String, pub tool_output_text: String,
    pub play_log_text: String, pub err_log_text: String, pub active_log_pane: LogPane, last_log_refresh: Instant,
    pub launch_controller: LaunchController, pub launch_snapshot: LaunchSnapshot,
    pub show_error_modal: bool, shown_error_key: Option<(i32, usize)>,
    pub show_rebuild_modal: bool, pub show_restart_save_modal: bool, pending_relaunch: bool,
    pub installed_version: Option<String>, pub updates_version_checking: bool, updates_version_rx: Option<Receiver<Option<String>>>,
    pub platform_target: PlatformTarget, pub updates_releases: Vec<ReleaseInfo>,
    pub updates_fetching: bool, pub updates_fetch_error: Option<String>, updates_fetch_rx: Option<Receiver<anyhow::Result<Vec<ReleaseInfo>>>>,
    pub updates_selected_assets: HashMap<String, usize>, pub updates_os_filter: OsFilter, pub updates_gpu_filter: GpuFilter,
    pub updates_installing: bool, pub updates_installing_asset: Option<String>, pub updates_progress: Option<UpdateProgress>,
    pub updates_last_summary: Option<InstallSummary>, pub updates_install_error: Option<String>,
    updates_progress_rx: Option<Receiver<UpdateProgress>>, updates_install_rx: Option<Receiver<anyhow::Result<InstallSummary>>>,
    gamepad: GamepadPoller, pub gamepad_connected: bool, gamepad_scroll_y: f32, pub toast: Option<Toast>,
}

impl LauncherApp {
    pub fn new() -> Self {
        let paths = LarpPaths::detect();
        let game_dir = paths.read_game_dir();
        let game_dir_status = paths::validate_game_dir(game_dir.as_deref());
        let options_ini = OptionsIni::load_or_default(&paths.options_ini);
        let stream_budget_draft = options_ini.stream_budget.unwrap_or(4096).clamp(1000, 8192);
        let mut settings_files = paths.discover_settings_files();
        if settings_files.is_empty() { let path = paths.default_settings_path(); settings_files.push(TitleSettingsFile { title_id: "default".into(), exists: path.is_file(), path }); }
        let settings_doc = SettingsIniDoc::load_or_default(&settings_files[0].path);
        let menu_style_ini = MenuStyleIni::load_or_default(&settings_files[0].path.with_file_name("menu_style.ini"));
        let saved_settings_values = snapshot_settings_values(&settings_doc);
        let launch_controller = LaunchController::new();
        launch_controller.start_external_watcher(paths.clone());
        let (launch_snapshot, profile) = (launch_controller.snapshot(), load_profile_pref(&paths.root));
        let mut app = Self {
            paths, game_dir, game_dir_status, profile, skip_intro: false, options_ini, options_dirty: false, stream_budget_draft,
            menu_style_ini, menu_style_dirty: false, settings_files, selected_settings_idx: 0, settings_doc, saved_settings_values, settings_dirty: false,
            active_tab: NavTab::Launch, graphics_search: String::new(), graphics_modified_only: false,
            cache_stats: None, cache_scanning: false, cache_rx: None, cache_op_busy: false, cache_op_rx: None, last_cache_report: None,
            folder_pick_rx: None, folder_pick_busy: false, tool_busy: None, tool_rx: None, tool_output_title: String::new(), tool_output_text: String::new(),
            play_log_text: String::new(), err_log_text: String::new(), active_log_pane: LogPane::PlayLog,
            last_log_refresh: Instant::now() - Duration::from_secs(10), launch_controller, launch_snapshot,
            show_error_modal: false, shown_error_key: None, show_rebuild_modal: false, show_restart_save_modal: false, pending_relaunch: false,
            installed_version: None, updates_version_checking: false, updates_version_rx: None, platform_target: updater::detect_platform_target(),
            updates_releases: Vec::new(), updates_fetching: false, updates_fetch_error: None, updates_fetch_rx: None,
            updates_selected_assets: HashMap::new(), updates_os_filter: OsFilter::All, updates_gpu_filter: GpuFilter::All, updates_installing: false, updates_installing_asset: None,
            updates_progress: None, updates_last_summary: None, updates_install_error: None, updates_progress_rx: None, updates_install_rx: None,
            gamepad: GamepadPoller::new(), gamepad_connected: false, gamepad_scroll_y: 0.0, toast: None,
        };
        app.start_cache_scan(); app.refresh_logs(); app.refresh_installed_version(); app.start_fetch_releases();
        app
    }

    pub fn active_settings_path(&self) -> PathBuf { self.settings_files.get(self.selected_settings_idx).map(|f| f.path.clone()).unwrap_or_else(|| self.paths.default_settings_path()) }
    pub fn active_menu_style_path(&self) -> PathBuf { self.active_settings_path().with_file_name("menu_style.ini") }
    pub fn has_unsaved_changes(&self) -> bool { self.options_dirty || self.settings_dirty || self.menu_style_dirty }
    pub fn has_restart_required_changes(&self) -> bool {
        self.options_dirty || self.menu_style_dirty || (self.settings_dirty && self.settings_doc.settings.iter().any(|s| {
            self.saved_settings_values.get(&s.key).map(String::as_str).unwrap_or("") != s.current_value
                && (s.section == SettingSection::Layer || s.when_note.as_deref().is_some_and(|n| {
                    let lc = n.to_ascii_lowercase(); lc.contains("restart") || lc.contains("next launch") || lc.contains("startup")
                }))
        }))
    }
    pub fn show_toast(&mut self, message: impl Into<String>, is_error: bool) { self.toast = Some(Toast { message: message.into(), is_error, created: Instant::now() }); }
    pub fn select_settings_file(&mut self, idx: usize) {
        if idx >= self.settings_files.len() || idx == self.selected_settings_idx { return; }
        self.selected_settings_idx = idx;
        self.settings_doc = SettingsIniDoc::load_or_default(&self.active_settings_path());
        self.saved_settings_values = snapshot_settings_values(&self.settings_doc);
        self.menu_style_ini = MenuStyleIni::load_or_default(&self.active_menu_style_path());
        self.settings_dirty = false; self.menu_style_dirty = false;
        self.start_cache_scan();
    }
    pub fn save_all_changes(&mut self) -> bool {
        let mut saved = Vec::new();
        if self.options_dirty {
            if let Err(err) = self.options_ini.save(&self.paths.options_ini) { self.show_toast(format!("Failed to save options.ini: {err}"), true); return false; }
            self.options_dirty = false; self.options_ini.source_exists = true; saved.push("options.ini");
        }
        if self.settings_dirty {
            if let Err(err) = self.settings_doc.save(&self.active_settings_path()) { self.show_toast(format!("Failed to save settings.ini: {err}"), true); return false; }
            self.settings_dirty = false; self.settings_doc.source_exists = true; self.saved_settings_values = snapshot_settings_values(&self.settings_doc);
            if let Some(entry) = self.settings_files.get_mut(self.selected_settings_idx) { entry.exists = true; }
            saved.push("settings.ini"); self.start_cache_scan();
        }
        if self.menu_style_dirty {
            if let Err(err) = self.menu_style_ini.save(&self.active_menu_style_path()) { self.show_toast(format!("Failed to save menu_style.ini: {err}"), true); return false; }
            self.menu_style_dirty = false; self.menu_style_ini.source_exists = true; saved.push("menu_style.ini");
        }
        if !saved.is_empty() { self.show_toast(format!("Saved {}", saved.join(" & ")), false); }
        true
    }
    pub fn discard_all_changes(&mut self) {
        if self.options_dirty { self.options_ini = OptionsIni::load_or_default(&self.paths.options_ini); self.stream_budget_draft = self.options_ini.stream_budget.unwrap_or(4096).clamp(1000, 8192); self.options_dirty = false; }
        if self.settings_dirty { self.settings_doc = SettingsIniDoc::load_or_default(&self.active_settings_path()); self.saved_settings_values = snapshot_settings_values(&self.settings_doc); self.settings_dirty = false; }
        if self.menu_style_dirty { self.menu_style_ini = MenuStyleIni::load_or_default(&self.active_menu_style_path()); self.menu_style_dirty = false; }
        self.show_toast("Discarded unsaved changes", false);
    }

    pub fn start_cache_scan(&mut self) {
        self.cache_scanning = false;
        let (cache_dir, custom_dir) = (self.paths.cache_dir.clone(), self.settings_doc.pipeline_cache_dir());
        spawn_bg(&mut self.cache_scanning, &mut self.cache_rx, move || cache_ops::scan_cache_stats(&cache_dir, custom_dir.as_deref()));
    }
    fn start_cache_op(&mut self, op: fn(&Path, &Path, &Path, Option<&Path>) -> anyhow::Result<ClearReport>) {
        let (root, cache_dir, data_dir, custom_dir) = (self.paths.root.clone(), self.paths.cache_dir.clone(), self.paths.data_dir.clone(), self.settings_doc.pipeline_cache_dir());
        spawn_bg(&mut self.cache_op_busy, &mut self.cache_op_rx, move || op(&root, &cache_dir, &data_dir, custom_dir.as_deref()));
    }
    pub fn start_clear_pipeline_history(&mut self) { self.start_cache_op(cache_ops::clear_pipeline_history_only); }
    pub fn start_rebuild_all_shaders(&mut self) { self.start_cache_op(cache_ops::rebuild_all_shaders); }
    pub fn start_folder_pick(&mut self, target: FolderPickTarget, initial: Option<PathBuf>) {
        spawn_bg(&mut self.folder_pick_busy, &mut self.folder_pick_rx, move || (target, launcher::pick_game_folder(initial.as_deref())));
    }
    pub fn start_tool(&mut self, label: impl Into<String>, args: Vec<String>) {
        if self.tool_busy.is_some() { return; }
        let (title, larp_exe, root) = (label.into(), self.paths.larp_exe.clone(), self.paths.root.clone());
        self.tool_busy = Some(title.clone());
        self.tool_rx = Some(spawn_rx(move || { let refs: Vec<&str> = args.iter().map(String::as_str).collect(); (title, launcher::run_larp_tool_silent(&larp_exe, &root, &refs)) }));
    }
    pub fn refresh_logs(&mut self) {
        self.play_log_text = launcher::read_log_tail(&self.paths.logs_dir.join("play.log"), 300);
        self.err_log_text = launcher::read_log_tail(&self.paths.logs_dir.join("play.log.err"), 300);
        self.last_log_refresh = Instant::now();
    }
    pub fn open_folder(&mut self, dir: &Path) { if let Err(err) = launcher::open_in_explorer(dir) { self.show_toast(format!("Could not open folder: {err}"), true); } }
    pub fn set_profile(&mut self, profile: ConsoleProfile) { self.profile = profile; save_profile_pref(&self.paths.root, profile); }
    pub fn refresh_installed_version(&mut self) { let paths = self.paths.clone(); spawn_bg(&mut self.updates_version_checking, &mut self.updates_version_rx, move || updater::detect_installed_version(&paths)); }
    pub fn start_fetch_releases(&mut self) { if self.updates_fetching { return; } self.updates_fetch_error = None; spawn_bg(&mut self.updates_fetching, &mut self.updates_fetch_rx, updater::fetch_releases); }
    pub fn start_install_update(&mut self, release_tag: String, asset: ReleaseAsset) {
        if self.launch_snapshot.running {
            let msg = "Cannot install update while LarpCity (larp.exe) is running or locked. Close the game first.".to_string();
            self.updates_install_error = Some(msg.clone()); self.show_toast(msg, true); return;
        }
        if self.updates_installing { return; }
        let (paths, (prog_tx, prog_rx)) = (self.paths.clone(), mpsc::channel());
        self.updates_installing_asset = Some(asset.name.clone());
        self.updates_progress = None; self.updates_last_summary = None; self.updates_install_error = None; self.updates_progress_rx = Some(prog_rx);
        spawn_bg(&mut self.updates_installing, &mut self.updates_install_rx, move || updater::install_release(&paths, &release_tag, &asset, false, |p| { let _ = prog_tx.send(p); }));
    }
    pub fn trigger_launch(&mut self) {
        if self.launch_snapshot.running { return; }
        if !matches!(self.game_dir_status, GameDirStatus::Valid { .. }) { self.show_toast("Select a valid Game Directory containing game_scarlett_master.exe", true); return; }
        if self.has_unsaved_changes() && !self.save_all_changes() { return; }
        self.launch_controller.clear_error(); self.shown_error_key = None; self.show_error_modal = false;
        match self.launch_controller.start(&self.paths, self.profile, self.skip_intro, self.options_ini.frame_rate, self.options_ini.stream_budget) {
            Ok(()) => { self.launch_snapshot = self.launch_controller.snapshot(); self.show_toast(format!("Launching {}...", self.profile.label()), false); }
            Err(err) => self.show_toast(format!("Launch failed to start: {err}"), true),
        }
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        if let Some(t) = &self.toast && t.created.elapsed() > Duration::from_secs_f32(4.5) { self.toast = None; }
        if let Some(stats) = poll_once(&mut self.cache_rx) { self.cache_stats = Some(stats); self.cache_scanning = false; }
        if let Some(res) = poll_once(&mut self.cache_op_rx) {
            self.cache_op_busy = false;
            match res {
                Ok(report) => { self.show_toast(report.summary.clone(), false); self.last_cache_report = Some(report); self.start_cache_scan(); }
                Err(err) => self.show_toast(format!("Cache action failed: {err}"), true),
            }
        }
        if let Some((target, res)) = poll_once(&mut self.folder_pick_rx) {
            self.folder_pick_busy = false;
            match res {
                Ok(Some(picked)) => match target {
                    FolderPickTarget::GameDir => match self.paths.write_game_dir(&picked) {
                        Ok(()) => {
                            self.game_dir = Some(picked); self.game_dir_status = paths::validate_game_dir(self.game_dir.as_deref());
                            let ok = matches!(self.game_dir_status, GameDirStatus::Valid { .. });
                            self.show_toast(if ok { "Game directory verified & saved" } else { "Saved folder, but game_scarlett_master.exe was not found there" }, !ok);
                        }
                        Err(err) => self.show_toast(format!("Failed to save game_dir.txt: {err}"), true),
                    },
                    FolderPickTarget::SettingKey(key) if self.settings_doc.set_value(&key, &picked.to_string_lossy()) => { self.settings_dirty = true; self.show_toast(format!("Updated {key}"), false); }
                    FolderPickTarget::SettingKey(_) => {}
                },
                Ok(None) => {}
                Err(err) => self.show_toast(format!("Folder picker failed: {err}"), true),
            }
        }
        if let Some((title, res)) = poll_once(&mut self.tool_rx) {
            self.tool_busy = None; self.active_log_pane = LogPane::ToolOutput;
            match res {
                Ok(out) => { self.tool_output_title = title.clone(); self.tool_output_text = if out.trim().is_empty() { "(command completed with no output)".into() } else { out }; self.show_toast(format!("{title} completed"), false); }
                Err(err) => { self.tool_output_title = format!("{title} (Error)"); self.tool_output_text = format!("{err:#}"); self.show_toast(format!("{title} failed: {err}"), true); }
            }
        }

        let prev_running = self.launch_snapshot.running;
        self.launch_snapshot = self.launch_controller.snapshot();
        if let Some(err) = &self.launch_snapshot.last_error {
            let sig = (err.exit_code, err.error_lines.len());
            if self.shown_error_key != Some(sig) { self.shown_error_key = Some(sig); self.show_error_modal = true; self.refresh_logs(); }
        }
        if prev_running && !self.launch_snapshot.running { self.refresh_logs(); self.start_cache_scan(); }
        if self.pending_relaunch && !self.launch_snapshot.running { self.pending_relaunch = false; self.trigger_launch(); }
        if self.active_tab == NavTab::Logs && self.launch_snapshot.running && self.last_log_refresh.elapsed() > Duration::from_secs(2) { self.refresh_logs(); }

        if let Some(ver) = poll_once(&mut self.updates_version_rx) { self.installed_version = ver; self.updates_version_checking = false; }
        if let Some(res) = poll_once(&mut self.updates_fetch_rx) {
            self.updates_fetching = false;
            match res {
                Ok(releases) => {
                    for rel in &releases { if let Some(idx) = updater::recommend_asset(&rel.assets, self.platform_target) { self.updates_selected_assets.entry(rel.tag_name.clone()).or_insert(idx); } }
                    self.updates_releases = releases; self.updates_fetch_error = None;
                }
                Err(err) => { self.updates_fetch_error = Some(format!("{err:#}")); if self.active_tab == NavTab::Updates { self.show_toast(format!("Failed to fetch releases: {err}"), true); } }
            }
        }
        if let Some(rx) = &self.updates_progress_rx { while let Ok(p) = rx.try_recv() { self.updates_progress = Some(p); } }
        if let Some(res) = poll_once(&mut self.updates_install_rx) {
            self.updates_installing = false; self.updates_installing_asset = None; self.updates_progress_rx = None;
            match res {
                Ok(s) => { self.show_toast(format!("Update installed ({} files updated, {} protected)", s.files_written, s.files_skipped_protected), false); self.updates_last_summary = Some(s); self.updates_install_error = None; self.refresh_installed_version(); }
                Err(err) => { let msg = format!("{err:#}"); self.updates_install_error = Some(msg.clone()); self.show_toast(format!("Update failed: {msg}"), true); }
            }
        }

        let active = self.launch_snapshot.running || self.pending_relaunch || self.cache_scanning || self.cache_op_busy
            || self.folder_pick_busy || self.tool_busy.is_some() || self.updates_fetching || self.updates_installing || self.updates_version_checking;
        let delay = if self.gamepad_connected && ctx.input(|i| i.focused) {
            if self.gamepad_scroll_y.abs() > 0.01 { Duration::from_millis(16) } else { Duration::from_millis(33) }
        } else if self.active_tab == NavTab::Launch { Duration::from_millis(50) }
            else if active { Duration::from_millis(90) } else if self.toast.is_some() { Duration::from_millis(250) } else { Duration::from_secs(2) };
        ctx.request_repaint_after(delay);
    }

    fn poll_gamepad_into_raw_input(&mut self, raw_input: &mut egui::RawInput) {
        if !raw_input.focused || self.launch_snapshot.running {
            self.gamepad_scroll_y = 0.0;
            self.gamepad.reset();
            return;
        }
        let frame = self.gamepad.poll(Instant::now());
        self.gamepad_connected = frame.connected;
        if !frame.connected {
            self.gamepad_scroll_y = 0.0;
            return;
        }
        self.gamepad_scroll_y = frame.scroll_y;
        let modal_open = self.show_error_modal || self.show_rebuild_modal || self.show_restart_save_modal;
        for action in frame.actions {
            let key_ev = match action {
                GamepadAction::PrevTab | GamepadAction::NextTab => {
                    let (idx, len) = (NavTab::ALL.iter().position(|&t| t == self.active_tab).unwrap_or(0), NavTab::ALL.len());
                    self.active_tab = NavTab::ALL[if action == GamepadAction::NextTab { (idx + 1) % len } else { (idx + len - 1) % len }];
                    if self.active_tab == NavTab::Logs { self.refresh_logs(); }
                    None
                }
                GamepadAction::Up => Some((Key::Tab, Modifiers::SHIFT)),
                GamepadAction::Down => Some((Key::Tab, Modifiers::NONE)),
                GamepadAction::Left => Some((Key::ArrowLeft, Modifiers::NONE)),
                GamepadAction::Right => Some((Key::ArrowRight, Modifiers::NONE)),
                GamepadAction::Confirm => Some((Key::Enter, Modifiers::NONE)),
                GamepadAction::Back if modal_open => { self.show_error_modal = false; self.show_rebuild_modal = false; self.show_restart_save_modal = false; None }
                GamepadAction::Back => Some((Key::Escape, Modifiers::NONE)),
                GamepadAction::Save if self.has_unsaved_changes() => { self.save_all_changes(); None }
                GamepadAction::Play if !modal_open => { self.trigger_launch(); None }
                GamepadAction::Save | GamepadAction::Play => None,
            };
            if let Some((key, modifiers)) = key_ev {
                raw_input.events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
                raw_input.events.push(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
            }
        }
    }

    fn show_top_header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_header").frame(Frame::new().fill(theme::BG_SIDEBAR)).show(ctx, |ui| {
            sunset_bar(ui);
            let header_resp = Frame::new().fill(theme::BG_SIDEBAR).inner_margin(Margin::symmetric(20, 12)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| { ui.spacing_mut().item_spacing.y = 2.0; ui.label(rt(self.active_tab.label(), 19.0, theme::TEXT_PRIMARY).strong()); ui.label(rt(self.active_tab.subtitle(), 12.0, theme::TEXT_MUTED)); });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.has_unsaved_changes() {
                            if theme::accent_button(ui, "Save Changes", theme::ACCENT_PINK).clicked() {
                                if self.launch_snapshot.running && self.has_restart_required_changes() { self.show_restart_save_modal = true; } else { self.save_all_changes(); }
                            }
                            if theme::secondary_button(ui, "Discard").clicked() { self.discard_all_changes(); }
                            theme::status_pill(ui, "Unsaved changes", theme::STATUS_WARN);
                        } else if let Some(toast) = &self.toast {
                            theme::status_pill(ui, &toast.message, if toast.is_error { theme::STATUS_ERR } else { theme::STATUS_OK });
                        }
                    });
                });
            });
            if self.launch_snapshot.running { self.show_loading_progress_strip(ui, ctx.input(|i| i.time)); }
            else { let r = header_resp.response.rect; theme::paint_deco_rule(ui.painter(), Rect::from_min_max(Pos2::new(r.left(), r.bottom() - 1.0), Pos2::new(r.right(), r.bottom()))); }
        });
    }

    fn show_loading_progress_strip(&self, ui: &mut Ui, time_secs: f64) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
        if !ui.is_rect_visible(rect) { return; }
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::ZERO, theme::BG_CARD);
        p.line_segment([Pos2::new(rect.left(), rect.top()), Pos2::new(rect.right(), rect.top())], stroke(1.0, theme::BORDER_SUBTLE));
        let track = Rect::from_min_max(Pos2::new(rect.left() + 20.0, rect.bottom() - 8.0), Pos2::new(rect.right() - 20.0, rect.bottom() - 3.0));
        let progress = match &self.launch_snapshot.phase { LaunchPhase::LoadingImage => Some(0.35), LaunchPhase::CompilingShaders(s) => parse_shader_progress(s), LaunchPhase::Running => Some(1.0), _ => None };
        theme::paint_loading_progress_bar(p, track, progress, time_secs);
        let (phase_col, phase_lbl) = match &self.launch_snapshot.phase {
            LaunchPhase::Launching => (theme::ACCENT_AMBER, "LAUNCHING TITLE".to_string()),
            LaunchPhase::LoadingImage => (theme::ACCENT_AMBER, "LOADING CONSOLE IMAGE".to_string()),
            LaunchPhase::CompilingShaders(s) if !s.is_empty() => (theme::ACCENT_PINK, format!("COMPILING SHADERS · {s}")),
            LaunchPhase::CompilingShaders(_) => (theme::ACCENT_PINK, "COMPILING SHADERS".to_string()),
            LaunchPhase::Running => (theme::STATUS_OK, "IN GAME · RUNNING".to_string()),
            _ => (theme::ACCENT_AMBER, "ACTIVE".to_string()),
        };
        let y = rect.top() + 12.0;
        p.rect_filled(Rect::from_center_size(Pos2::new(rect.left() + 23.0, y), Vec2::splat(5.0)), CornerRadius::ZERO, phase_col);
        p.text(Pos2::new(rect.left() + 34.0, y), Align2::LEFT_CENTER, phase_lbl, FontId::new(11.0, FontFamily::Proportional), phase_col);
        p.text(Pos2::new(rect.center().x, y), Align2::CENTER_CENTER, truncate_middle(&self.launch_snapshot.status_line, 68), FontId::new(11.2, FontFamily::Monospace), theme::TEXT_MUTED);
        p.text(Pos2::new(rect.right() - 20.0, y), Align2::RIGHT_CENTER, launcher::format_elapsed(self.launch_snapshot.elapsed_secs), FontId::new(11.2, FontFamily::Monospace), theme::ACCENT_AMBER);
        p.line_segment([Pos2::new(rect.left(), rect.bottom()), Pos2::new(rect.right(), rect.bottom())], stroke(1.0, theme::BORDER));
    }

    fn show_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("nav_sidebar").exact_width(220.0).resizable(false)
            .frame(Frame::new().fill(theme::BG_SIDEBAR).inner_margin(Margin::symmetric(14, 16)))
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 4.0; ui.label(rt("LARP", 23.0, theme::ACCENT_PINK).strong().italics()); ui.label(rt("CITY", 23.0, theme::ACCENT_AMBER).strong().italics()); });
                    ui.label(rt(format!("LAUNCHER  v{}", env!("CARGO_PKG_VERSION")), 10.0, theme::TEXT_DIM).strong());
                });
                ui.add_space(8.0); sunset_bar(ui); ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let (ver_text, ver_col) = if self.updates_version_checking { ("Checking...".into(), theme::TEXT_MUTED) } else if let Some(ver) = &self.installed_version { (truncate_middle(ver, 18), theme::TEXT_PRIMARY) } else { ("Unknown".into(), theme::TEXT_DIM) };
                    ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 5.0; ui.label(rt("Release:", 11.5, theme::TEXT_DIM)); ui.add(egui::Label::new(rt(ver_text, 11.5, ver_col).strong()).wrap_mode(egui::TextWrapMode::Extend)); });
                    if let Some(latest) = self.updates_releases.first().map(|r| r.tag_name.as_str()) && !self.installed_version.as_deref().is_some_and(|v| v == latest || v.contains(latest)) {
                        ui.label(rt(format!("Latest: {}", truncate_middle(latest, 20)), 11.0, theme::ACCENT_AMBER));
                    }
                });
                ui.add_space(10.0);
                let (rule, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(rule, CornerRadius::ZERO, theme::BORDER_SUBTLE);
                ui.add_space(10.0);

                let (f10_mod, eng_mod) = (self.settings_doc.modified_count(), usize::from(self.options_ini.frame_rate.is_some()) + usize::from(self.options_ini.stream_budget.is_some()));
                let cache_badge = self.cache_stats.as_ref().map(|s| cache_ops::format_bytes(s.total_bytes));
                let has_err = self.err_log_text.lines().any(|l| { let lc = l.to_ascii_lowercase(); lc.contains(" error ") || lc.starts_with("error ") || lc.contains("panic") || lc.contains("fatal") || lc.contains("0x887a") });
                for tab in NavTab::ALL {
                    let badge = match tab {
                        NavTab::Graphics if f10_mod > 0 => Some((f10_mod.to_string(), theme::ACCENT_PINK)),
                        NavTab::Engine if eng_mod > 0 => Some((eng_mod.to_string(), theme::ACCENT_AMBER)),
                        NavTab::Cache => cache_badge.as_ref().map(|t| (t.clone(), theme::TEXT_DIM)),
                        NavTab::Logs if has_err => Some(("ERR".into(), theme::STATUS_ERR)),
                        NavTab::Updates if self.updates_installing => Some(("...".into(), theme::ACCENT_CYAN)),
                        _ => None,
                    };
                    if self.nav_item(ui, tab, self.active_tab == tab, badge.as_ref()) { self.active_tab = tab; if tab == NavTab::Logs { self.refresh_logs(); } }
                    ui.add_space(2.0);
                }

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    theme::inner_card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width()); ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal(|ui| {
                            ui.label(rt("CACHE", 10.5, theme::TEXT_DIM).strong());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let txt = if self.cache_scanning { "Scanning...".into() } else if let Some(s) = &self.cache_stats { cache_ops::format_bytes(s.total_bytes) } else { "--".into() };
                                ui.label(rt(txt, 11.5, theme::ACCENT_AMBER).strong());
                            });
                        });
                        ui.label(rt(self.cache_stats.as_ref().map(|s| format!("{} files", s.total_files)).unwrap_or_else(|| "Calculating...".into()), 11.0, theme::TEXT_MUTED));
                        let root_str = self.paths.root.to_string_lossy().into_owned();
                        ui.label(rt(truncate_middle(&root_str, 24), 10.5, theme::TEXT_DIM).monospace()).on_hover_text(root_str);
                    });
                });
                let r = ui.max_rect();
                ui.painter().line_segment([Pos2::new(r.right() + 14.0, r.top() - 16.0), Pos2::new(r.right() + 14.0, r.bottom() + 16.0)], stroke(1.0, theme::BORDER));
            });
    }

    fn nav_item(&self, ui: &mut Ui, tab: NavTab, active: bool, badge: Option<&(String, Color32)>) -> bool {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
        let hovered = response.hovered();
        if ui.is_rect_visible(rect) {
            let p = ui.painter();
            if active {
                p.rect_filled(rect, CornerRadius::same(2), theme::BG_CARD);
                p.rect_filled(Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 3.0), Pos2::new(rect.left() + 3.0, rect.bottom() - 3.0)), CornerRadius::ZERO, theme::ACCENT_PINK);
            } else if hovered { p.rect_filled(rect, CornerRadius::same(2), theme::BG_HOVER); }
            if response.has_focus() { p.rect_stroke(rect, CornerRadius::same(2), stroke(2.0, theme::ACCENT_CYAN), egui::StrokeKind::Inside); }
            p.text(Pos2::new(rect.left() + 13.0, rect.center().y), Align2::LEFT_CENTER, tab.label(), FontId::new(if active { 13.5 } else { 13.0 }, FontFamily::Proportional), if active || hovered { theme::TEXT_PRIMARY } else { theme::TEXT_MUTED });
            if let Some((text, c)) = badge { p.text(Pos2::new(rect.right() - 8.0, rect.center().y), Align2::RIGHT_CENTER, text, FontId::new(11.0, FontFamily::Monospace), *c); }
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    }

    fn show_bottom_play_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("bottom_play_bar").exact_height(if self.gamepad_connected { 88.0 } else { 74.0 })
            .frame(Frame::new().fill(theme::BG_SIDEBAR).inner_margin(Margin::symmetric(18, 10)))
            .show(ctx, |ui| {
                let top_y = ui.min_rect().top() - 10.0;
                ui.painter().line_segment([Pos2::new(ui.min_rect().left() - 18.0, top_y), Pos2::new(ui.max_rect().right() + 18.0, top_y)], stroke(1.0, theme::BORDER));
                if self.gamepad_connected { ui.horizontal(|ui| { ui.label(rt("PAD", 10.0, theme::ACCENT_CYAN).strong()); ui.label(rt("LB/RB Tabs · D-Pad/L-Stick Move · R-Stick Scroll · A Select · B Back · Y Save · Start Play", 10.5, theme::TEXT_DIM)); }); }
                ui.horizontal_centered(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal(|ui| {
                            let (pill_text, pill_col) = match self.game_dir_status {
                                GameDirStatus::Valid { has_ttdb_graphics: true } => ("Game Verified", theme::STATUS_OK),
                                GameDirStatus::Valid { has_ttdb_graphics: false } => ("Game Found (Partial)", theme::STATUS_WARN),
                                GameDirStatus::MissingGameExe => ("Missing Game EXE", theme::STATUS_WARN),
                                GameDirStatus::NotFound => ("Folder Not Found", theme::STATUS_ERR),
                                GameDirStatus::Unset => ("Game Dir Unset", theme::STATUS_WARN),
                            };
                            theme::status_pill(ui, pill_text, pill_col);
                            let browse = egui::Button::new(rt(if self.folder_pick_busy { "Browsing..." } else { "Browse" }, 11.5, theme::TEXT_PRIMARY)).fill(theme::BG_CARD_INNER).stroke(stroke(1.0, theme::BORDER)).corner_radius(CornerRadius::same(3));
                            if ui.add_enabled(!self.folder_pick_busy, browse).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { self.start_folder_pick(FolderPickTarget::GameDir, self.game_dir.clone()); }
                        });
                        let full_path = self.game_dir.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "No game folder configured".into());
                        ui.label(rt(truncate_middle(&full_path, 36), 11.5, theme::TEXT_MUTED).monospace()).on_hover_text(full_path);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (valid_dir, running) = (matches!(self.game_dir_status, GameDirStatus::Valid { .. }), self.launch_snapshot.running);
                        let (play_lbl, play_sub) = if running {
                            let lbl = match &self.launch_snapshot.phase { LaunchPhase::Launching => "LAUNCHING", LaunchPhase::LoadingImage => "LOADING", LaunchPhase::CompilingShaders(_) => "COMPILING", LaunchPhase::Running => "RUNNING", _ => "ACTIVE" };
                            (lbl, Some(format!("{} elapsed", launcher::format_elapsed(self.launch_snapshot.elapsed_secs))))
                        } else { ("PLAY", Some(self.profile.label().to_string())) };
                        let play_resp = theme::paint_play_button(ui, play_lbl, play_sub.as_deref(), running, valid_dir && !running, ctx.input(|i| i.time));
                        if play_resp.clicked() { self.trigger_launch(); }
                        if running { ui.add_space(8.0); if theme::danger_button(ui, "Stop").clicked() { self.launch_controller.stop(); } }
                        if !valid_dir { play_resp.on_hover_text("Select your game folder containing game_scarlett_master.exe first."); }
                        ui.add_space(10.0);
                        if theme::segmented_pill(ui, if self.skip_intro { "Skip Intro: ON" } else { "Skip Intro: OFF" }, self.skip_intro, theme::ACCENT_AMBER).on_hover_text("Sets LARP_SKIP_INTRO=1 / -SkipIntro to skip the opening movie").clicked() { self.skip_intro = !self.skip_intro; }
                        ui.add_space(8.0);
                        Frame::new().fill(theme::BG_CARD_INNER).stroke(stroke(1.0, theme::BORDER)).corner_radius(CornerRadius::same(3)).inner_margin(Margin::same(3)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                for (lbl, prof, col) in [("Series X", ConsoleProfile::SeriesX, theme::ACCENT_CYAN), ("Series S", ConsoleProfile::SeriesS, theme::ACCENT_PINK)] {
                                    if theme::segmented_pill(ui, lbl, self.profile == prof, col).clicked() { self.set_profile(prof); }
                                }
                            });
                        });
                    });
                });
            });
    }

    fn show_modals(&mut self, ctx: &egui::Context) {
        if self.show_error_modal { self.show_error_diagnostics_modal(ctx); }
        if self.show_rebuild_modal { self.show_rebuild_confirmation_modal(ctx); }
        if self.show_restart_save_modal { self.show_restart_save_confirmation_modal(ctx); }
    }

    fn show_error_diagnostics_modal(&mut self, ctx: &egui::Context) {
        let Some(err) = self.launch_snapshot.last_error.clone() else { self.show_error_modal = false; return; };
        show_modal_dialog(ctx, "error_diagnostics_modal", 640.0, 20, theme::STATUS_ERR, "LAUNCH FAILED", "Game Exited Unexpectedly", |ui| {
            ui.horizontal(|ui| {
                theme::badge_pill(ui, &format!("Exit Code: {}", err.exit_code), theme::STATUS_ERR);
                theme::badge_pill(ui, &format!("Hex: {}", err.hex_code), theme::ACCENT_AMBER);
                ui.label(rt(err.err_log_path.to_string_lossy().into_owned(), 11.5, theme::TEXT_DIM).monospace());
            });
            if let Some(hint) = &err.hint { callout(ui, theme::ACCENT_AMBER, |ui| { ui.label(rt("Diagnostic Hint", 12.5, theme::ACCENT_AMBER).strong()); ui.label(rt(hint, 13.0, theme::TEXT_PRIMARY)); }); }
            ui.label(rt("Error Output (logs/play.log.err)", 12.5, theme::TEXT_MUTED).strong());
            let mut body = if err.error_lines.is_empty() { "(No lines captured in logs/play.log.err)".into() } else { err.error_lines.join("\n") };
            Frame::new().fill(theme::BG_TERMINAL).stroke(stroke(1.0, theme::BORDER)).corner_radius(CornerRadius::same(3)).inner_margin(Margin::same(10)).show(ui, |ui| {
                ScrollArea::vertical().id_salt("error_modal_scroll").max_height(210.0).show(ui, |ui| { ui.add(TextEdit::multiline(&mut body).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).interactive(true)); });
            });
            ui.horizontal(|ui| {
                if theme::accent_button(ui, "Copy Error", theme::ACCENT_PINK).clicked() {
                    ctx.copy_text(format!("Exit Code: {} ({})\nHint: {}\n\n{}", err.exit_code, err.hex_code, err.hint.as_deref().unwrap_or("None"), err.error_lines.join("\n")));
                    self.show_toast("Error diagnostics copied to clipboard", false);
                }
                if theme::secondary_button(ui, "Open Logs").clicked() { let dir = self.paths.logs_dir.clone(); self.open_folder(&dir); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| { if theme::secondary_button(ui, "Dismiss").clicked() { self.show_error_modal = false; } });
            });
        });
    }

    fn show_rebuild_confirmation_modal(&mut self, ctx: &egui::Context) {
        show_modal_dialog(ctx, "rebuild_shaders_modal", 500.0, 22, theme::ACCENT_AMBER, "CONFIRM REBUILD", "Rebuild All Shaders & Pipelines?", |ui| {
            let (size_str, files_str) = self.cache_stats.as_ref().map(|s| (cache_ops::format_bytes(s.total_bytes), format!("{} cached files", s.total_files))).unwrap_or_else(|| ("unknown size".into(), "all cache files".into()));
            let (targets, warning) = cache_ops::preview_rebuild_targets(&self.paths.root, &self.paths.cache_dir, &self.paths.data_dir, self.settings_doc.pipeline_cache_dir().as_deref());
            ui.label(rt(format!("This will delete {size_str} ({files_str}) from the resolved target directory below. The next launch will re-translate shaders and recompile GPU pipelines."), 13.5, theme::TEXT_MUTED));
            callout(ui, theme::ACCENT_AMBER, |ui| {
                ui.label(rt("Resolved target path(s) to clear:", 12.0, theme::ACCENT_AMBER).strong());
                for t in &targets { ui.label(rt(t.display().to_string(), 12.0, theme::TEXT_PRIMARY).monospace()); }
                if let Some(w) = &warning { ui.label(rt(w, 11.8, theme::STATUS_ERR)); }
            });
            callout(ui, theme::STATUS_OK, |ui| {
                ui.horizontal(|ui| { theme::badge_pill(ui, "PROTECTED", theme::STATUS_OK); ui.label(rt("data/ saves & settings.ini will NOT be touched", 13.0, theme::STATUS_OK).strong()); });
                ui.label(rt("Your game saves, F10 settings.ini, options.ini, and controls.ini are strictly protected and never modified by cache clearing.", 12.0, theme::TEXT_MUTED));
            });
            modal_footer_rtl(ui, |ui| {
                if theme::danger_button(ui, "Wipe & Rebuild").clicked() { self.show_rebuild_modal = false; self.start_rebuild_all_shaders(); }
                if theme::secondary_button(ui, "Cancel").clicked() { self.show_rebuild_modal = false; }
            });
        });
    }

    fn show_restart_save_confirmation_modal(&mut self, ctx: &egui::Context) {
        show_modal_dialog(ctx, "restart_save_modal", 480.0, 22, theme::ACCENT_AMBER, "RESTART REQUIRED", "Restart Game to Apply Changes?", |ui| {
            ui.label(rt("One or more modified settings require a restart. Clicking Save & Restart Game will save your changes and automatically restart the game.", 13.5, theme::TEXT_MUTED));
            modal_footer_rtl(ui, |ui| {
                if theme::accent_button(ui, "Save & Restart Game", theme::ACCENT_PINK).clicked() {
                    self.show_restart_save_modal = false;
                    if self.save_all_changes() { self.pending_relaunch = true; self.launch_controller.stop(); self.show_toast("Restarting game to apply changes...", false); }
                }
                if theme::secondary_button(ui, "Cancel").clicked() { self.show_restart_save_modal = false; }
            });
        });
    }
}

impl eframe::App for LauncherApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        ctx.style_mut(|s| {
            if s.visuals.selection.stroke.width < 2.0 {
                s.visuals.selection.stroke = stroke(2.0, theme::ACCENT_CYAN);
            }
        });
        self.poll_gamepad_into_raw_input(raw_input);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_background(ctx);
        self.show_top_header(ctx); self.show_bottom_play_bar(ctx); self.show_sidebar(ctx);
        egui::CentralPanel::default().frame(Frame::new().fill(theme::BG_CANVAS).inner_margin(Margin::symmetric(20, 16))).show(ctx, |ui| {
            ScrollArea::vertical().id_salt(("main_scroll", self.active_tab as u8)).auto_shrink([false, false]).show(ui, |ui| {
                if self.gamepad_scroll_y.abs() > 0.01 {
                    ui.scroll_with_delta(Vec2::new(0.0, self.gamepad_scroll_y));
                }
                ui.set_width(ui.available_width());
                match self.active_tab {
                    NavTab::Launch => launch::show(self, ui), NavTab::Graphics => graphics::show(self, ui), NavTab::Engine => engine::show(self, ui),
                    NavTab::Cache => cache::show(self, ui), NavTab::Logs => logs::show(self, ui), NavTab::Updates => updates::show(self, ui),
                }
                ui.add_space(12.0);
            });
        });
        self.show_modals(ctx);
    }
}

fn stroke(w: f32, c: Color32) -> Stroke { Stroke::new(w, c) }
fn rt(text: impl Into<String>, size: f32, color: Color32) -> RichText { RichText::new(text).size(size).color(color) }
fn sunset_bar(ui: &mut Ui) { let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover()); theme::paint_sunset_ribbon(ui.painter(), r); }
fn callout(ui: &mut Ui, accent: Color32, body: impl FnOnce(&mut Ui)) { theme::callout_frame(accent).show(ui, |ui| { ui.set_width(ui.available_width()); body(ui); }); }
fn modal_footer_rtl(ui: &mut Ui, body: impl FnOnce(&mut Ui)) { ui.add_space(4.0); ui.horizontal(|ui| { ui.with_layout(Layout::right_to_left(Align::Center), body); }); }
fn spawn_rx<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> { let (tx, rx) = mpsc::channel(); std::thread::spawn(move || { let _ = tx.send(work()); }); rx }
fn spawn_bg<T: Send + 'static>(busy: &mut bool, slot: &mut Option<Receiver<T>>, work: impl FnOnce() -> T + Send + 'static) { if *busy { return; } *busy = true; *slot = Some(spawn_rx(work)); }
fn poll_once<T>(slot: &mut Option<Receiver<T>>) -> Option<T> { let val = slot.as_ref()?.try_recv().ok()?; *slot = None; Some(val) }

#[allow(clippy::too_many_arguments)]
fn show_modal_dialog(ctx: &egui::Context, id: &str, width: f32, margin: i8, accent: Color32, pill: &str, title: &str, body: impl FnOnce(&mut Ui)) {
    let screen = ctx.screen_rect();
    egui::Area::new(Id::new((id, "backdrop"))).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(12, 8, 16, 205));
    });
    egui::Area::new(Id::new(id)).order(Order::Foreground).anchor(Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
        Frame::new().fill(theme::BG_CARD).stroke(stroke(1.5, accent)).corner_radius(CornerRadius::same(4)).inner_margin(Margin::same(margin)).show(ui, |ui| {
            ui.set_width(width); ui.spacing_mut().item_spacing.y = 12.0;
            ui.horizontal(|ui| { theme::status_pill(ui, pill, accent); ui.add_space(6.0); ui.label(rt(title, 18.0, theme::TEXT_PRIMARY).strong()); });
            body(ui);
        });
    });
}

fn parse_shader_progress(progress: &str) -> Option<f32> {
    let trimmed = progress.trim();
    if let Some(pct) = trimmed.strip_suffix('%').and_then(|s| s.trim().parse::<f32>().ok()) { return Some((pct / 100.0).clamp(0.05, 0.99)); }
    let (n, d) = trimmed.split_once('/')?;
    let (num, den): (f32, f32) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
    (den > 0.0).then(|| (num / den).clamp(0.05, 0.99))
}

pub fn truncate_middle(input: &str, max_chars: usize) -> String {
    let count = input.chars().count();
    if count <= max_chars || max_chars < 8 { return input.to_string(); }
    let keep_head = (max_chars - 3) / 2;
    format!("{}...{}", input.chars().take(keep_head).collect::<String>(), input.chars().skip(count - (max_chars - 3 - keep_head)).collect::<String>())
}

fn snapshot_settings_values(doc: &SettingsIniDoc) -> HashMap<String, String> { doc.settings.iter().map(|s| (s.key.clone(), s.current_value.clone())).collect() }
fn load_profile_pref(root: &Path) -> ConsoleProfile {
    let Ok(content) = std::fs::read_to_string(root.join("launcher_prefs.ini")) else { return ConsoleProfile::SeriesX; };
    for line in content.lines() {
        if let Some((k, v)) = line.trim().split_once('=') && k.trim().eq_ignore_ascii_case("profile") {
            return if v.trim().eq_ignore_ascii_case("series-s") { ConsoleProfile::SeriesS } else { ConsoleProfile::SeriesX };
        }
    }
    ConsoleProfile::SeriesX
}
fn save_profile_pref(root: &Path, profile: ConsoleProfile) {
    let _ = std::fs::write(root.join("launcher_prefs.ini"), format!("profile={}\n", match profile { ConsoleProfile::SeriesS => "series-s", ConsoleProfile::SeriesX => "series-x" }));
}
