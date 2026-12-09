use eframe::egui::{self, Color32, Margin, ScrollArea, TextEdit, Ui};

use crate::theme;
use crate::ui::graphics::{accent_action_btn, boxed_frame, card, heading_row, inner_box, paint_row_divider, paint_section_rule, rt, rtl};
use crate::ui::{LauncherApp, LogPane};

struct ToolSpec<'a> { title: &'a str, arg: &'a str, desc: &'a str, btn: &'a str, accent: Color32, fill_t: f32, job: &'a str }

const TOOLS: [ToolSpec<'static>; 2] = [
    ToolSpec { title: "Check NVIDIA Shader Heap", arg: "nv-profile", desc: "Inspects the NVIDIA driver shader heap (0x001ABC0F) profile for larp.exe. Read-only check; no Admin rights required.", btn: "Run NVIDIA Heap Check", accent: theme::ACCENT_CYAN, fill_t: 0.80, job: "NVIDIA Shader Heap Check" },
    ToolSpec { title: "Bundle Support Logs", arg: "zip-logs", desc: "Packages play.log, play.log.err, options.ini, controls.ini, crashes.log, and settings.ini into larp-logs-<timestamp>.zip.", btn: "Bundle Support Logs", accent: theme::ACCENT_PINK, fill_t: 0.82, job: "Bundle Logs" },
];

pub fn show(app: &mut LauncherApp, ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 14.0;
    show_tools_card(app, ui);
    show_log_viewer_card(app, ui);
}

fn show_tool_card(ui: &mut Ui, spec: &ToolSpec<'_>, busy: bool) -> bool {
    let mut clicked = false;
    inner_box(ui, Margin::symmetric(14, 12), Some(114.0), Some(spec.accent), |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.horizontal(|ui| { ui.label(rt(spec.title, 14.5, theme::TEXT_PRIMARY).strong()); theme::badge_pill(ui, spec.arg, spec.accent); });
        ui.label(rt(spec.desc, 12.0, theme::TEXT_MUTED));
        ui.add_space(2.0);
        clicked = accent_action_btn(ui, !busy, spec.btn, spec.accent, spec.fill_t).clicked();
    });
    clicked
}

fn show_tools_card(app: &mut LauncherApp, ui: &mut Ui) {
    card(ui, Some(11.0), |ui| {
        heading_row(ui, "Silent Diagnostic Utilities", "Runs larp.exe helper commands silently with zero console popup.", |ui| {
            if let Some(tool) = &app.tool_busy { theme::status_pill(ui, &format!("Running {tool}..."), theme::ACCENT_CYAN); }
        });
        paint_section_rule(ui);
        let busy = app.tool_busy.is_some();
        ui.columns(2, |cols| {
            for (col, spec) in cols.iter_mut().zip(&TOOLS) {
                if show_tool_card(col, spec, busy) { app.start_tool(spec.job, vec![spec.arg.to_string()]); }
            }
        });
    });
}

fn show_log_viewer_card(app: &mut LauncherApp, ui: &mut Ui) {
    card(ui, Some(10.0), |ui| {
        let err_has_content = !app.err_log_text.trim().is_empty();
        let panes = [
            (LogPane::PlayLog, "play.log", theme::ACCENT_CYAN),
            (LogPane::ErrorLog, if err_has_content { "play.log.err (!)" } else { "play.log.err" }, theme::STATUS_ERR),
            (LogPane::ToolOutput, "Tool Output", theme::ACCENT_AMBER),
        ];

        ui.horizontal(|ui| {
            boxed_frame(theme::BG_CARD_INNER, theme::BORDER, 1.0, 3, Margin::same(3)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for (pane, label, accent) in panes { if theme::segmented_pill(ui, label, app.active_log_pane == pane, accent).clicked() { app.active_log_pane = pane; } }
                });
            });
            rtl(ui, |ui| {
                if theme::secondary_button(ui, "Open Logs").clicked() { let logs_dir = app.paths.logs_dir.clone(); app.open_folder(&logs_dir); }
                if theme::secondary_button(ui, "Copy").clicked() { ui.ctx().copy_text(active_log_content(app)); app.show_toast("Copied active log text to clipboard", false); }
                if theme::secondary_button(ui, "Refresh").clicked() { app.refresh_logs(); app.show_toast("Refreshed log files", false); }
            });
        });

        paint_row_divider(ui);
        let raw = active_log_content(app);
        let is_empty = raw.trim().is_empty();
        let line_count = if is_empty { 0 } else { raw.lines().count() };
        let (caption, frame_border) = match app.active_log_pane {
            LogPane::PlayLog => (app.paths.logs_dir.join("play.log").to_string_lossy().into_owned(), theme::BORDER),
            LogPane::ErrorLog => (app.paths.logs_dir.join("play.log.err").to_string_lossy().into_owned(), if err_has_content { theme::STATUS_ERR } else { theme::BORDER }),
            LogPane::ToolOutput => (if app.tool_output_title.is_empty() { "Run a diagnostic utility above to inspect its output here.".into() } else { format!("Output: {}", app.tool_output_title) }, theme::BORDER),
        };

        ui.horizontal(|ui| {
            ui.label(rt(caption, 11.5, theme::TEXT_DIM).monospace());
            rtl(ui, |ui| { if line_count > 0 { ui.label(rt(format!("{line_count} lines"), 11.5, theme::TEXT_MUTED).monospace()); } });
        });

        let mut display_text = if is_empty {
            match app.active_log_pane {
                LogPane::PlayLog => "(logs/play.log is empty or does not exist yet)",
                LogPane::ErrorLog => "(logs/play.log.err is empty — no recent errors)",
                LogPane::ToolOutput => "(No tool output yet — click Run NVIDIA Heap Check or Bundle Support Logs above)",
            }.to_string()
        } else { raw };

        boxed_frame(theme::BG_TERMINAL, frame_border, 1.0, 3, Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical().id_salt(("logs_viewer_scroll", app.active_log_pane as u8)).min_scrolled_height(350.0).max_height(430.0).show(ui, |ui| {
                ui.add(TextEdit::multiline(&mut display_text).frame(false).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).desired_rows(22).interactive(true));
            });
        });
    });
}

fn active_log_content(app: &LauncherApp) -> String {
    match app.active_log_pane { LogPane::PlayLog => app.play_log_text.clone(), LogPane::ErrorLog => app.err_log_text.clone(), LogPane::ToolOutput => app.tool_output_text.clone() }
}
