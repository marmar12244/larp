use eframe::egui::{self, Color32, CornerRadius, Margin, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use larp_launcher::cache_ops;

use crate::theme;
use crate::ui::graphics::{accent_action_btn, callout, card, heading_row, inner_box, paint_section_rule, rt, secondary_action_btn};
use crate::ui::LauncherApp;

struct ActionCard<'a> { title: &'a str, badge: &'a str, desc: &'a str, note: &'a str, btn: &'a str, accent: Color32 }

pub fn show(app: &mut LauncherApp, ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 14.0;
    show_cache_overview(app, ui);
    show_cache_actions(app, ui);
    show_explorer_shortcuts(app, ui);
}

fn show_cache_overview(app: &mut LauncherApp, ui: &mut Ui) {
    card(ui, Some(12.0), |ui| {
        heading_row(ui, "Shader & Pipeline Cache Overview", "Live disk usage and file counts scanned asynchronously in the background.", |ui| {
            if secondary_action_btn(ui, !app.cache_scanning, if app.cache_scanning { "Scanning..." } else { "Refresh Stats" }).clicked() { app.start_cache_scan(); }
            if app.cache_scanning { theme::status_pill(ui, "Scanning disk", theme::ACCENT_CYAN); }
        });

        paint_section_rule(ui);
        let metrics: [(&str, String, String, Color32); 4] = match &app.cache_stats {
            Some(s) => [
                ("TOTAL CACHE", cache_ops::format_bytes(s.total_bytes), format!("{} files", s.total_files), theme::ACCENT_AMBER),
                ("TRANSLATED SHADERS", cache_ops::format_bytes(s.shaders_bytes), format!("{} translated blobs", s.shaders_files), theme::ACCENT_CYAN),
                ("PIPELINE BLOBS", cache_ops::format_bytes(s.pipelines_bytes), format!("{} pipeline files", s.pipelines_files), theme::ACCENT_PINK),
                ("DRAWN PIPELINE HISTORY", format!("{} entries", s.drawn_pipelines_count), if s.drawn_pipelines_exists { "drawn-pipelines.txt active" } else { "No history file yet" }.into(), theme::ACCENT_MAGENTA),
            ],
            None => [
                ("TOTAL CACHE", "Scanning...".into(), "Please wait".into(), theme::ACCENT_AMBER),
                ("TRANSLATED SHADERS", "--".into(), "--".into(), theme::ACCENT_CYAN),
                ("PIPELINE BLOBS", "--".into(), "--".into(), theme::ACCENT_PINK),
                ("DRAWN PIPELINE HISTORY", "--".into(), "No history file yet".into(), theme::ACCENT_MAGENTA),
            ],
        };

        ui.columns(4, |cols| {
            for (col, (title, big, detail, accent)) in cols.iter_mut().zip(&metrics) {
                inner_box(col, Margin::symmetric(12, 10), Some(80.0), Some(*accent), |ui| {
                    ui.add_space(6.0); ui.label(rt(*title, 10.5, theme::TEXT_DIM).strong());
                    ui.add_space(3.0); ui.label(rt(big, 19.0, theme::TEXT_PRIMARY).strong());
                    ui.add_space(2.0); ui.label(rt(detail, 11.5, theme::TEXT_MUTED));
                });
            }
        });

        if let Some(s) = &app.cache_stats {
            if s.total_bytes > 0 { paint_storage_breakdown_bar(ui, s.total_bytes, s.shaders_bytes, s.pipelines_bytes, s.other_bytes); }
            if s.other_files > 0 || s.custom_pipeline_dir.is_some() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if s.other_files > 0 { ui.label(rt(format!("Other cache files: {} ({} files)", cache_ops::format_bytes(s.other_bytes), s.other_files), 11.8, theme::TEXT_MUTED)); }
                    if s.other_files > 0 && s.custom_pipeline_dir.is_some() { ui.label(rt("|", 11.5, theme::BORDER)); }
                    if let Some(dir) = &s.custom_pipeline_dir { ui.label(rt(format!("Custom pipeline_cache_dir: {}", dir.display()), 11.8, theme::ACCENT_CYAN).monospace()); }
                });
            }
        }
        if let Some(report) = &app.last_cache_report {
            callout(ui, theme::STATUS_OK, |ui| {
                ui.horizontal_wrapped(|ui| {
                    theme::badge_pill(ui, "LAST ACTION", theme::STATUS_OK);
                    ui.label(rt(format!("{} ({} files removed, {} freed)", report.summary, report.files_removed, cache_ops::format_bytes(report.bytes_freed)), 12.5, theme::TEXT_PRIMARY));
                });
            });
        }
    });
}

fn paint_storage_breakdown_bar(ui: &mut Ui, total: u64, shaders: u64, pipelines: u64, other: u64) {
    let total_f = total.max(1) as f32;
    let s_frac = (shaders as f32 / total_f).clamp(0.0, 1.0);
    let p_frac = (pipelines as f32 / total_f).clamp(0.0, 1.0 - s_frac);
    let o_frac = (other as f32 / total_f).clamp(0.0, (1.0 - s_frac - p_frac).max(0.0));

    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 7.0), Sense::hover());
    if !ui.is_rect_visible(rect) { return; }
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(2), theme::BG_TERMINAL);
    painter.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0_f32, theme::BORDER), egui::StrokeKind::Inside);

    let (inner, mut x) = (rect.shrink(1.0), rect.shrink(1.0).left());
    for (frac, color, clamp_right) in [(s_frac, theme::ACCENT_CYAN, false), (p_frac, theme::ACCENT_PINK, false), (o_frac, theme::TEXT_DIM, true)] {
        if frac <= 0.002 { continue; }
        let seg_w = if clamp_right { (inner.width() * frac).min(inner.right() - x) } else { inner.width() * frac };
        if !clamp_right || seg_w > 0.5 {
            painter.rect_filled(Rect::from_min_max(Pos2::new(x, inner.top()), Pos2::new(x + seg_w, inner.bottom())), CornerRadius::ZERO, color);
            x += seg_w;
        }
    }
}

fn show_action_card(ui: &mut Ui, spec: &ActionCard<'_>, busy: bool) -> bool {
    let mut clicked = false;
    inner_box(ui, Margin::symmetric(14, 12), Some(158.0), Some(spec.accent), |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.horizontal(|ui| { ui.label(rt(spec.title, 15.0, theme::TEXT_PRIMARY).strong()); theme::badge_pill(ui, spec.badge, spec.accent); });
        ui.label(rt(spec.desc, 12.2, theme::TEXT_MUTED));
        ui.label(rt(spec.note, 11.8, theme::STATUS_OK));
        ui.add_space(4.0);
        clicked = accent_action_btn(ui, !busy, spec.btn, spec.accent, 0.80).clicked();
    });
    clicked
}

fn show_cache_actions(app: &mut LauncherApp, ui: &mut Ui) {
    card(ui, Some(11.0), |ui| {
        theme::section_heading(ui, "Cache Maintenance", "Recover from GPU driver updates, stale warm lists, or shader glitches without risking saves.");
        paint_section_rule(ui);

        let busy = app.cache_op_busy || app.launch_snapshot.running;
        let clear_card = ActionCard {
            title: "Clear Pipeline History Only", badge: "FAST", accent: theme::ACCENT_CYAN,
            desc: "Removes only drawn-pipelines.txt, quad-pipelines.txt, created-pipelines.bin, created-shaders.bin, and warm-bad.txt.",
            note: "Preserves translated shaders & PSO blobs.", btn: if app.cache_op_busy { "Working..." } else { "Clear Pipeline History Only" },
        };
        let rebuild_card = ActionCard {
            title: "Rebuild All Shaders", badge: "FULL WIPE", accent: theme::STATUS_ERR,
            desc: "Deletes cache/ (and safe custom pipeline_cache_dir if configured) so every shader and GPU pipeline is rebuilt from scratch on next launch.",
            note: "data/ saves & settings.ini strictly protected.", btn: "Rebuild All Shaders...",
        };
        ui.columns(2, |cols| {
            if show_action_card(&mut cols[0], &clear_card, busy) { app.start_clear_pipeline_history(); }
            if show_action_card(&mut cols[1], &rebuild_card, busy) { app.show_rebuild_modal = true; }
        });
        if app.launch_snapshot.running {
            callout(ui, theme::STATUS_WARN, |ui| { ui.label(rt("Cache maintenance actions are disabled while the game is running.", 12.2, theme::STATUS_WARN)); });
        }
    });
}

fn show_explorer_shortcuts(app: &mut LauncherApp, ui: &mut Ui) {
    card(ui, Some(10.0), |ui| {
        theme::section_heading(ui, "Quick File Explorer Folders", "Open key Larp directories directly in Windows File Explorer.");
        paint_section_rule(ui);
        let dirs = [
            ("Open Cache", "Translated shaders & compiled pipelines", app.paths.cache_dir.clone(), theme::ACCENT_AMBER),
            ("Open Logs", "play.log, play.log.err & bundled log zips", app.paths.logs_dir.clone(), theme::ACCENT_CYAN),
            ("Open Data", "Protected saves & F10 settings.ini", app.paths.data_dir.clone(), theme::STATUS_OK),
        ];
        ui.columns(3, |cols| {
            for (col, (label, desc, path, accent)) in cols.iter_mut().zip(&dirs) {
                let path_str = path.to_string_lossy();
                inner_box(col, Margin::symmetric(12, 10), None, None, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if theme::accent_button(ui, label, *accent).clicked() { app.open_folder(path); }
                    ui.label(rt(*desc, 12.0, theme::TEXT_MUTED));
                    ui.label(rt(crate::ui::truncate_middle(&path_str, 34), 11.0, theme::TEXT_DIM).monospace()).on_hover_text(path_str.as_ref());
                });
            }
        });
    });
}
