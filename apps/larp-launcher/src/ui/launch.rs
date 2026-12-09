use eframe::egui::{Color32, CornerRadius, CursorIcon, Frame, Id, Margin, Pos2, Rect, ScrollArea, Sense, Ui, Vec2};
use larp_launcher::cache_ops;
use larp_launcher::launcher::{ConsoleProfile, LaunchPhase};
use larp_launcher::paths::GameDirStatus;

use crate::theme;
use crate::ui::graphics::{accent_action_btn, boxed_frame, card, paint_section_rule, rect_button, rt, rtl};
use crate::ui::{FolderPickTarget, LauncherApp, NavTab};

const STARTUP_TIPS: &[&str] = &[
    "Press F10 in-game at any time to tune upscaling, shadow cascades, and volumetric lighting live.",
    "First launch compiles DXIL shaders for your GPU — subsequent launches reuse the warm pipeline cache.",
    "Xbox Series S targets 8-12 GB VRAM GPUs with a leaner streaming footprint at 1080p.",
    "Xbox Series X unlocks full 4K console fidelity and wider texture streaming headroom.",
    "If you encounter a DXGI device removal, enable DRED diagnostics in Logs before zipping crash logs.",
    "Click any summary block above to jump straight to Frame Rate, Graphics, or Shader Cache.",
];

const PROFILES: [(ConsoleProfile, &str, &str, &str, Color32); 2] = [
    (ConsoleProfile::SeriesS, "Xbox Series S", "1080p  •  8-12 GB VRAM", "Lighter memory and streaming profile suited for 8-12 GB GPUs and fast 1080p play.", theme::ACCENT_PINK),
    (ConsoleProfile::SeriesX, "Xbox Series X", "4K  •  16 GB+ VRAM", "Full console fidelity with higher resolution output and wider texture streaming headroom.", theme::ACCENT_AMBER),
];

pub fn show(app: &mut LauncherApp, ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 14.0;
    show_hero_card(app, ui);
    show_profile_cards(app, ui);
    show_quick_stats(app, ui);
    show_game_dir_card(app, ui);
    show_live_status_card(app, ui);
}

fn paint_cached_backdrop(ui: &Ui, id: Id, default_h: f32, radius: f32, time_secs: f64) {
    let prev_h = ui.ctx().data(|d| d.get_temp::<f32>(id).unwrap_or(default_h));
    let bg_rect = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(ui.available_width(), prev_h));
    if ui.is_rect_visible(bg_rect) { theme::paint_leonida_loading_backdrop(ui.painter(), bg_rect, radius, time_secs); }
}

fn paint_edge_bar(ui: &Ui, r: Rect, color: Color32, top: bool) {
    if !ui.is_rect_visible(r) { return; }
    let bar = if top { Rect::from_min_max(Pos2::new(r.left() + 1.0, r.top() + 1.0), Pos2::new(r.right() - 1.0, r.top() + 4.0)) }
        else { Rect::from_min_max(Pos2::new(r.left() + 1.0, r.top() + 1.0), Pos2::new(r.left() + 4.0, r.bottom() - 1.0)) };
    ui.painter().rect_filled(bar, CornerRadius::ZERO, color);
}

fn show_hero_card(app: &mut LauncherApp, ui: &mut Ui) {
    let (time_secs, hero_id) = (ui.ctx().input(|i| i.time), ui.id().with("hero_vice_postcard"));
    paint_cached_backdrop(ui, hero_id, 148.0, 4.0, time_secs);

    let can_play = matches!(app.game_dir_status, GameDirStatus::Valid { .. }) && !app.launch_snapshot.running;
    let (dir_label, dir_color) = game_dir_hero_status(&app.game_dir_status);
    let (phase_label, phase_color) = phase_badge(&app.launch_snapshot.phase);

    let hero_resp = boxed_frame(Color32::TRANSPARENT, theme::BORDER, 1.0, 4, Margin::same(0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let (top_bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
        theme::paint_sunset_ribbon(ui.painter(), top_bar);
        Frame::new().inner_margin(Margin::symmetric(20, 16)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    ui.label(rt("VICE COAST", 10.5, theme::ACCENT_AMBER).strong());
                    ui.label(rt("•", 10.5, theme::TEXT_DIM));
                    ui.label(rt(app.profile.label().to_ascii_uppercase(), 10.5, theme::TEXT_MUTED).strong());
                });
                ui.label(rt("Welcome to LarpCity", 24.0, theme::TEXT_PRIMARY).strong());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    theme::status_pill(ui, dir_label, dir_color);
                    if !matches!(app.launch_snapshot.phase, LaunchPhase::Idle) { theme::status_pill(ui, &phase_label, phase_color); }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let play_label = if app.launch_snapshot.running { "RUNNING" } else { "PLAY" };
                    let play_sub = Some(if app.launch_snapshot.running { "Game session active" } else if can_play { app.profile.label() } else { "Select game folder" });
                    if theme::paint_play_button(ui, play_label, play_sub, app.launch_snapshot.running, can_play, time_secs).clicked() && can_play { app.trigger_launch(); }
                    if !matches!(app.game_dir_status, GameDirStatus::Valid { .. }) {
                        let label = if app.folder_pick_busy { "Opening..." } else { "Select Game Folder..." };
                        if rect_button(ui, !app.folder_pick_busy, rt(label, 13.0, theme::TEXT_PRIMARY), theme::BG_CARD, theme::BORDER).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            app.start_folder_pick(FolderPickTarget::GameDir, app.game_dir.clone());
                        }
                    }
                });
            });
        });
    }).response;
    ui.ctx().data_mut(|d| d.insert_temp(hero_id, hero_resp.rect.height()));
}

fn game_dir_hero_status(status: &GameDirStatus) -> (&'static str, Color32) {
    match status {
        GameDirStatus::Valid { has_ttdb_graphics: true } => ("Game Folder Verified", theme::STATUS_OK),
        GameDirStatus::Valid { has_ttdb_graphics: false } => ("Game Folder Ready (ttdb_graphics.ttpf missing)", theme::STATUS_WARN),
        GameDirStatus::MissingGameExe => ("Missing game_scarlett_master.exe", theme::STATUS_WARN),
        GameDirStatus::NotFound => ("Game Folder Not Found", theme::STATUS_ERR),
        GameDirStatus::Unset => ("Game Folder Not Configured", theme::STATUS_WARN),
    }
}

fn show_profile_cards(app: &mut LauncherApp, ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.label(rt("CONSOLE PROFILE", 11.0, theme::TEXT_MUTED).strong());
        rtl(ui, |ui| { ui.label(rt("Selection is saved automatically", 11.5, theme::TEXT_DIM)); });
    });
    paint_section_rule(ui);

    let mut selected = app.profile;
    ui.columns(2, |cols| {
        for (col, &(profile, title, spec, desc, accent)) in cols.iter_mut().zip(&PROFILES) {
            let is_sel = selected == profile;
            let card_id = col.id().with(("profile_card", profile.as_arg()));
            let prev_hov = col.ctx().data(|d| d.get_temp::<bool>(card_id).unwrap_or(false));
            let fill = if is_sel { theme::lerp_color(theme::BG_CARD, accent, 0.11) } else if prev_hov { theme::BG_HOVER } else { theme::BG_CARD };
            let border = if is_sel { accent } else if prev_hov { theme::with_alpha(accent, 140) } else { theme::BORDER };

            let resp = boxed_frame(fill, border, if is_sel { 1.5 } else { 1.0 }, 3, Margin { left: 16, right: 16, top: 15, bottom: 14 }).show(col, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(98.0);
                ui.horizontal(|ui| {
                    ui.label(rt(title, 16.5, theme::TEXT_PRIMARY).strong());
                    rtl(ui, |ui| {
                        if is_sel { theme::badge_pill(ui, "SELECTED", accent); }
                        else { ui.label(rt("Select", 11.5, if prev_hov { theme::TEXT_PRIMARY } else { theme::TEXT_DIM })); }
                    });
                });
                ui.add_space(4.0); ui.label(rt(spec, 12.0, if is_sel { accent } else { theme::TEXT_MUTED }).strong());
                ui.add_space(5.0); ui.label(rt(desc, 12.5, theme::TEXT_MUTED));
            }).response;

            if is_sel { paint_edge_bar(col, resp.rect, accent, true); }
            let interact = col.interact(resp.rect, card_id.with("click"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            col.ctx().data_mut(|d| d.insert_temp(card_id, interact.hovered()));
            if interact.clicked() { selected = profile; }
        }
    });
    if selected != app.profile { app.set_profile(selected); }
}

fn show_quick_stats(app: &mut LauncherApp, ui: &mut Ui) {
    let fps_val = app.options_ini.frame_rate.map_or_else(|| "Title Default".into(), |f| format!("{f} FPS"));
    let budget_val = app.options_ini.stream_budget.map_or_else(|| "Profile Default".into(), |mb| format!("{mb} MB"));
    let f10_mod = app.settings_doc.modified_count();
    let f10_val = if f10_mod == 0 { "All Default".into() } else { format!("{f10_mod} Modified") };
    let cache_val = if app.cache_scanning { "Scanning...".into() }
        else if let Some(s) = &app.cache_stats { format!("{} ({} files)", cache_ops::format_bytes(s.total_bytes), s.total_files) }
        else { "Unavailable".into() };

    let cards = [
        ("FRAME RATE", fps_val.as_str(), theme::ACCENT_CYAN, "Open Engine & Streaming", NavTab::Engine),
        ("STREAM BUDGET", budget_val.as_str(), theme::ACCENT_AMBER, "Open Engine & Streaming", NavTab::Engine),
        ("GRAPHICS", f10_val.as_str(), theme::ACCENT_PINK, "Open Graphics & Upscaling", NavTab::Graphics),
        ("SHADER CACHE", cache_val.as_str(), theme::ACCENT_CORAL, "Open Shader Cache", NavTab::Cache),
    ];
    let mut jump_to = None;
    ui.columns(4, |cols| {
        for (col, &(label, val, accent, hint, tab)) in cols.iter_mut().zip(&cards) {
            if stat_mini_card(col, label, val, accent, hint) { jump_to = Some(tab); }
        }
    });
    if let Some(tab) = jump_to { app.active_tab = tab; }
}

fn stat_mini_card(ui: &mut Ui, label: &str, value: &str, accent: Color32, hover_hint: &str) -> bool {
    let card_id = ui.id().with(("stat_mini", label));
    let prev_hov = ui.ctx().data(|d| d.get_temp::<bool>(card_id).unwrap_or(false));
    let resp = boxed_frame(if prev_hov { theme::BG_HOVER } else { theme::BG_CARD }, if prev_hov { theme::with_alpha(accent, 150) } else { theme::BORDER }, 1.0, 3, Margin { left: 14, right: 12, top: 10, bottom: 10 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(rt(label, 10.5, theme::TEXT_DIM).strong());
        ui.add_space(3.0);
        ui.label(rt(value, 14.0, theme::TEXT_PRIMARY).strong());
    }).response;

    paint_edge_bar(ui, resp.rect, accent, false);
    let interact = ui.interact(resp.rect, card_id.with("click"), Sense::click()).on_hover_text(hover_hint).on_hover_cursor(CursorIcon::PointingHand);
    ui.ctx().data_mut(|d| d.insert_temp(card_id, interact.hovered()));
    interact.clicked()
}

fn show_game_dir_card(app: &mut LauncherApp, ui: &mut Ui) {
    card(ui, None, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| { theme::section_heading(ui, "Game Directory", "Verifies game_scarlett_master.exe and ttdb_graphics.ttpf in your title folder."); });
            rtl(ui, |ui| {
                let browse_label = if app.folder_pick_busy { "Opening Dialog..." } else { "Browse Folder..." };
                if accent_action_btn(ui, !app.folder_pick_busy, browse_label, theme::ACCENT_PINK, 0.82).clicked() { app.start_folder_pick(FolderPickTarget::GameDir, app.game_dir.clone()); }
                if let Some(dir) = app.game_dir.clone() && dir.exists() && theme::secondary_button(ui, "Open Folder").clicked() { app.open_folder(&dir); }
            });
        });

        ui.add_space(10.0);
        let status_accent = game_dir_hero_status(&app.game_dir_status).1;
        let inner_resp = boxed_frame(theme::BG_CARD_INNER, theme::BORDER_SUBTLE, 1.0, 3, Margin { left: 16, right: 12, top: 10, bottom: 10 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let path_display = app.game_dir.as_ref().map_or_else(|| "Not configured yet — click Browse Folder to select your game dump.".to_string(), |p| p.to_string_lossy().into_owned());
            ui.label(rt(path_display, 12.5, theme::TEXT_PRIMARY).monospace());
            ui.add_space(7.0);
            ui.horizontal_wrapped(|ui| match app.game_dir_status {
                GameDirStatus::Valid { has_ttdb_graphics } => {
                    theme::status_pill(ui, "game_scarlett_master.exe found", theme::STATUS_OK);
                    let (lbl, col) = if has_ttdb_graphics { ("ttdb_graphics.ttpf found", theme::STATUS_OK) } else { ("ttdb_graphics.ttpf missing (check dump)", theme::STATUS_WARN) };
                    theme::status_pill(ui, lbl, col);
                }
                GameDirStatus::MissingGameExe => theme::status_pill(ui, "Folder exists, but game_scarlett_master.exe is missing", theme::STATUS_WARN),
                GameDirStatus::NotFound => theme::status_pill(ui, "Configured directory does not exist on disk", theme::STATUS_ERR),
                GameDirStatus::Unset => theme::status_pill(ui, "Select a game folder to enable PLAY", theme::STATUS_WARN),
            });
        }).response;
        paint_edge_bar(ui, inner_resp.rect, status_accent, false);
    });
}

fn show_live_status_card(app: &mut LauncherApp, ui: &mut Ui) {
    let time_secs = ui.ctx().input(|i| i.time);
    if app.launch_snapshot.running { ui.ctx().request_repaint(); }

    card(ui, None, |ui| {
        ui.horizontal(|ui| {
            ui.label(rt("Launch & Loading Monitor", 15.5, theme::TEXT_PRIMARY).strong());
            rtl(ui, |ui| {
                if theme::secondary_button(ui, "Full Logs").clicked() { app.active_tab = NavTab::Logs; app.refresh_logs(); }
                if app.launch_snapshot.last_error.is_some() && theme::danger_button(ui, "View Error Diagnostics").clicked() { app.show_error_modal = true; }
            });
        });

        ui.add_space(10.0); show_vice_loading_screen(app, ui, time_secs); ui.add_space(10.0);

        let term_border = if app.launch_snapshot.running { theme::with_alpha(theme::ACCENT_AMBER, 120) } else { theme::BORDER_SUBTLE };
        boxed_frame(theme::BG_TERMINAL, term_border, 1.0, 3, Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().id_salt("launch_live_log_scroll").max_height(148.0).stick_to_bottom(true).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if app.launch_snapshot.recent_lines.is_empty() {
                    ui.label(rt("Idle — click PLAY to start the game silently without a console window.", 12.0, theme::TEXT_DIM).monospace());
                } else {
                    for line in &app.launch_snapshot.recent_lines {
                        let l = line.to_ascii_lowercase();
                        let col = if l.contains("error") || l.contains("panic") { theme::STATUS_ERR } else if l.contains("warn") { theme::STATUS_WARN }
                            else if l.contains("shader") || l.contains("pipeline") { theme::ACCENT_AMBER } else { theme::TEXT_MUTED };
                        ui.label(rt(line, 11.8, col).monospace());
                    }
                }
            });
        });
    });
}

fn show_vice_loading_screen(app: &LauncherApp, ui: &mut Ui, time_secs: f64) {
    let hud_id = ui.id().with("vice_loading_screen");
    paint_cached_backdrop(ui, hud_id, 122.0, 3.0, time_secs);

    let (phase_title, phase_accent) = vice_phase_heading(&app.launch_snapshot.phase);
    let determinate = match &app.launch_snapshot.phase {
        LaunchPhase::CompilingShaders(p) => parse_progress_fraction(p),
        LaunchPhase::Running | LaunchPhase::FinishedOk => Some(1.0),
        LaunchPhase::Idle | LaunchPhase::Failed => Some(0.0),
        LaunchPhase::Launching | LaunchPhase::LoadingImage => None,
    };
    let progress_label = match (&app.launch_snapshot.phase, determinate) {
        (LaunchPhase::CompilingShaders(p), Some(frac)) if !p.is_empty() => format!("{:.0}%  •  {p}", frac * 100.0),
        (_, Some(frac)) if app.launch_snapshot.running => format!("{:.0}%", frac * 100.0),
        _ => String::new(),
    };
    let elapsed_str = larp_launcher::launcher::format_elapsed(app.launch_snapshot.elapsed_secs);
    let tip_text = STARTUP_TIPS[((time_secs / 8.0) as usize) % STARTUP_TIPS.len()];
    let border = if app.launch_snapshot.running { theme::with_alpha(phase_accent, 155) } else { theme::BORDER };

    let resp = boxed_frame(Color32::TRANSPARENT, border, 1.0, 3, Margin::symmetric(16, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;

        ui.horizontal(|ui| {
            ui.label(rt(phase_title, 16.5, theme::TEXT_PRIMARY).strong());
            rtl(ui, |ui| {
                if app.launch_snapshot.running || app.launch_snapshot.elapsed_secs > 0.0 {
                    boxed_frame(theme::with_alpha(theme::BG_TERMINAL, 210), theme::BORDER, 1.0, 2, Margin::symmetric(8, 2)).show(ui, |ui| {
                        ui.label(rt(&elapsed_str, 11.5, theme::TEXT_PRIMARY).monospace().strong());
                    });
                }
                if !progress_label.is_empty() { ui.label(rt(&progress_label, 11.5, phase_accent).strong()); }
            });
        });
        ui.label(rt(&app.launch_snapshot.status_line, 12.2, theme::TEXT_PRIMARY));

        let (track_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 10.0), Sense::hover());
        if ui.is_rect_visible(track_rect) {
            let bar_prog = if app.launch_snapshot.running { determinate } else { Some(if matches!(app.launch_snapshot.phase, LaunchPhase::FinishedOk) { 1.0 } else { 0.0 }) };
            theme::paint_loading_progress_bar(ui.painter(), track_rect, bar_prog, time_secs);
        }

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(rt("TIP", 10.5, theme::ACCENT_AMBER).strong());
            ui.label(rt("•", 10.5, theme::TEXT_DIM));
            ui.label(rt(tip_text, 11.8, theme::TEXT_MUTED));
        });
    }).response;
    ui.ctx().data_mut(|d| d.insert_temp(hud_id, resp.rect.height()));
}

fn vice_phase_heading(phase: &LaunchPhase) -> (&'static str, Color32) {
    match phase {
        LaunchPhase::Idle => ("READY TO LAUNCH", theme::ACCENT_CYAN),
        LaunchPhase::Launching => ("INITIALIZING RUNTIME", theme::ACCENT_AMBER),
        LaunchPhase::LoadingImage => ("LOADING CONSOLE IMAGE", theme::ACCENT_AMBER),
        LaunchPhase::CompilingShaders(_) => ("COMPILING SHADERS", theme::ACCENT_PINK),
        LaunchPhase::Running => ("IN GAME", theme::STATUS_OK),
        LaunchPhase::FinishedOk => ("SESSION COMPLETE", theme::STATUS_OK),
        LaunchPhase::Failed => ("LAUNCH FAILED", theme::STATUS_ERR),
    }
}

fn parse_progress_fraction(text: &str) -> Option<f32> {
    if let Some(pct_idx) = text.find('%') {
        let num = text[..pct_idx].trim().rsplit(|c: char| !c.is_ascii_digit() && c != '.').next()?;
        if let Ok(pct) = num.parse::<f32>() { return Some((pct / 100.0).clamp(0.0, 1.0)); }
    }
    if let Some((a, b)) = text.split_once('/') {
        let cur: f32 = a.trim().rsplit(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        let tot: f32 = b.trim().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        if tot > 0.0 { return Some((cur / tot).clamp(0.0, 1.0)); }
    }
    None
}

fn phase_badge(phase: &LaunchPhase) -> (String, Color32) {
    match phase {
        LaunchPhase::Idle => ("Ready".into(), theme::ACCENT_CYAN),
        LaunchPhase::Launching => ("Launching...".into(), theme::ACCENT_AMBER),
        LaunchPhase::LoadingImage => ("Loading Title Image...".into(), theme::ACCENT_AMBER),
        LaunchPhase::CompilingShaders(p) => (if p.is_empty() { "Compiling Shaders...".into() } else { format!("Compiling Shaders ({p})") }, theme::ACCENT_PINK),
        LaunchPhase::Running => ("In Game".into(), theme::STATUS_OK),
        LaunchPhase::FinishedOk => ("Last Run Exited Cleanly".into(), theme::STATUS_OK),
        LaunchPhase::Failed => ("Last Run Failed".into(), theme::STATUS_ERR),
    }
}
