use eframe::egui::{Color32, ComboBox, DragValue, Slider, Ui};
use larp_launcher::launcher::ConsoleProfile;

use crate::theme;
use crate::ui::graphics::{
    callout, card, default_value_hint, is_layer_setting, option_row_frame, paint_row_divider,
    paint_section_rule, path_badge_row, render_resource_impact_row, render_setting_row,
    reset_defaults_btn, rt, rtl, segmented_frame, ImpactLevel, ResourceImpact,
};
use crate::ui::{FolderPickTarget, LauncherApp};

const FPS_OPTIONS: [(Option<u32>, &str, Color32); 4] = [
    (None, "Default", theme::ACCENT_CYAN), (Some(30), "30 FPS", theme::ACCENT_AMBER),
    (Some(40), "40 FPS", theme::ACCENT_CORAL), (Some(60), "60 FPS", theme::ACCENT_PINK),
];
const VRAM_PRESETS: [(u32, &str); 5] = [
    (2048, "2048 MB (8 GB GPU)"), (3072, "3072 MB (Series S)"), (4096, "4096 MB (12 GB GPU)"),
    (6144, "6144 MB (Series X / 16 GB)"), (8192, "8192 MB (24 GB+)"),
];

struct CtrlRow { key: &'static str, title: &'static str, desc: &'static str, default: &'static str, choices: &'static [(&'static str, &'static str)] }

const CTRL_ROWS: &[CtrlRow] = &[
    CtrlRow { key: "controls", title: "Input Mode", desc: "Switch between automatic detection, mouse & keyboard, or controller input.", default: "auto", choices: &[("Auto", "auto"), ("Mouse & Keyboard", "mnk"), ("Controller", "pad")] },
    CtrlRow { key: "prompts", title: "Button Icons", desc: "Choose which button prompts are displayed on screen.", default: "auto", choices: &[("Auto", "auto"), ("Xbox", "xbox"), ("PlayStation", "playstation"), ("Keyboard", "keys")] },
    CtrlRow { key: "ds_triggers", title: "DualSense Adaptive Triggers", desc: "Enable adaptive trigger resistance on PlayStation DualSense controllers.", default: "auto", choices: &[("Auto", "auto"), ("On", "1"), ("Off", "0")] },
    CtrlRow { key: "ds_trigger_strength", title: "Trigger Strength", desc: "Adjust how strong DualSense adaptive trigger resistance feels.", default: "strong", choices: &[("Strong", "strong"), ("Medium", "medium"), ("Weak", "weak"), ("Off", "off")] },
    CtrlRow { key: "ds_lightbar", title: "DualSense Lightbar", desc: "Set the LED lightbar color on DualSense controllers.", default: "dynamic", choices: &[("Dynamic", "dynamic"), ("Off", "off"), ("Blue", "blue"), ("Red", "red"), ("Amber", "amber"), ("Magenta", "magenta"), ("White", "white")] },
    CtrlRow { key: "ds_haptics", title: "DualSense Haptics", desc: "Enable high-definition haptic feedback on DualSense controllers.", default: "auto", choices: &[("Auto", "auto"), ("On", "1"), ("Off", "0")] },
    CtrlRow { key: "haptics_gain", title: "Haptics Gain", desc: "Boost or soften DualSense haptic vibration intensity.", default: "8", choices: &[("+8 dB", "8"), ("0 dB", "0"), ("+4 dB", "4"), ("+6 dB", "6"), ("+10 dB", "10"), ("+12 dB", "12"), ("+14 dB", "14")] },
];

pub fn show(app: &mut LauncherApp, ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 14.0;
    show_options_ini_card(app, ui);
    show_controller_card(app, ui);
    show_layer_settings_card(app, ui);
}

fn show_controller_card(app: &mut LauncherApp, ui: &mut Ui) {
    card(ui, Some(10.0), |ui| {
        theme::section_heading(ui, "Controller & Button Icons", "Configure input mode, on-screen button prompts, and DualSense features.");
        path_badge_row(ui, &app.active_menu_style_path(), app.menu_style_ini.source_exists);
        paint_section_rule(ui);

        ui.spacing_mut().item_spacing.y = 0.0;
        for (idx, row) in CTRL_ROWS.iter().enumerate() {
            if idx > 0 { paint_row_divider(ui); }
            let cur = app.menu_style_ini.get(row.key).unwrap_or(row.default).trim().to_ascii_lowercase();
            let (is_mod, mut next) = (cur != row.default, None);
            option_row_frame(ui, is_mod, theme::ACCENT_PINK, 8, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 295.0).max(180.0));
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal_wrapped(|ui| {
                            ui.label(rt(row.title, 14.0, theme::TEXT_PRIMARY).strong());
                            if is_mod { theme::badge_pill(ui, "MODIFIED", theme::ACCENT_PINK); }
                        });
                        ui.label(rt(row.desc, 12.2, theme::TEXT_MUTED));
                    });
                    rtl(ui, |ui| {
                        if row.choices.len() <= 4 {
                            segmented_frame(ui, |ui| {
                                for &(label, val) in row.choices {
                                    let accent = if val == row.default { theme::ACCENT_CYAN } else { theme::ACCENT_PINK };
                                    if theme::segmented_pill(ui, label, cur == val, accent).clicked() && cur != val { next = Some(val); }
                                }
                            });
                        } else {
                            let cur_label = row.choices.iter().find(|&&(_, v)| v == cur).map_or(cur.as_str(), |&(l, _)| l);
                            ComboBox::from_id_salt(("menu_style_combo", row.key)).width(160.0).selected_text(cur_label).show_ui(ui, |ui| {
                                for &(label, val) in row.choices { if ui.selectable_label(cur == val, label).clicked() && cur != val { next = Some(val); } }
                            });
                        }
                    });
                });
            });
            if let Some(val) = next { app.menu_style_ini.set(row.key, val); app.menu_style_dirty = true; }
        }
    });
}

fn option_row_header(ui: &mut Ui, max_w: f32, title: &str, badge: (&str, Color32), desc: &str, impact: ResourceImpact) {
    ui.vertical(|ui| {
        ui.set_max_width(max_w);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal_wrapped(|ui| { ui.label(rt(title, 14.5, theme::TEXT_PRIMARY).strong()); theme::badge_pill(ui, badge.0, badge.1); });
        ui.label(rt(desc, 12.2, theme::TEXT_MUTED));
        render_resource_impact_row(ui, impact);
    });
}

fn show_options_ini_card(app: &mut LauncherApp, ui: &mut Ui) {
    use ImpactLevel::{High, Low, Med};
    card(ui, Some(12.0), |ui| {
        let modified = app.options_ini.frame_rate.is_some() || app.options_ini.stream_budget.is_some();
        ui.horizontal(|ui| {
            theme::section_heading(ui, "Engine & Streaming", "Controls launch-time frame rate cap and texture/geometry streaming memory budget.");
            rtl(ui, |ui| {
                if reset_defaults_btn(ui, modified, "Reset frame_rate and stream_budget to profile defaults", "options.ini is already at safe defaults") {
                    app.options_ini.reset_to_safe_defaults();
                    app.stream_budget_draft = 4096;
                    app.options_dirty = true;
                    app.show_toast("options.ini reset to safe defaults (click Save to apply)", false);
                }
            });
        });

        path_badge_row(ui, &app.paths.options_ini, app.options_ini.source_exists);
        paint_section_rule(ui);

        let console = match app.profile { ConsoleProfile::SeriesS => "Series S", ConsoleProfile::SeriesX => "Series X" };
        let cur_fps = app.options_ini.frame_rate;
        let (fps_badge, fps_col) = cur_fps.map_or_else(|| (default_value_hint("frame_rate", app.profile), theme::ACCENT_CYAN), |fps| (format!("{fps} FPS"), theme::ACCENT_AMBER));
        option_row_frame(ui, cur_fps.is_some(), theme::ACCENT_AMBER, 8, |ui| {
            ui.horizontal(|ui| {
                option_row_header(ui, (ui.available_width() - 295.0).max(180.0), "Frame Rate Cap", (&fps_badge, fps_col),
                    "Target frame rate cap. Leave on Default to use your console profile's default frame rate.", ResourceImpact::new(High, High, Low, Low));
                rtl(ui, |ui| {
                    let mut next = cur_fps;
                    segmented_frame(ui, |ui| { for &(val, label, accent) in &FPS_OPTIONS { if theme::segmented_pill(ui, label, cur_fps == val, accent).clicked() { next = val; } } });
                    if next != cur_fps { app.options_ini.apply_changes(next, app.options_ini.stream_budget); app.options_dirty = true; }
                });
            });
        });

        paint_row_divider(ui);

        let cur_budget = app.options_ini.stream_budget;
        let (budget_badge, budget_col) = cur_budget.map_or_else(|| (format!("Default ({console})"), theme::ACCENT_CYAN), |mb| (format!("{mb} MB"), theme::ACCENT_PINK));
        option_row_frame(ui, cur_budget.is_some(), theme::ACCENT_PINK, 8, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.horizontal(|ui| {
                option_row_header(ui, (ui.available_width() - 205.0).max(180.0), "Streaming Memory Budget", (&budget_badge, budget_col),
                    "Caps VRAM/RAM reserved for streamed textures and world geometry (Series S defaults lower for 8-12 GB cards; Series X defaults higher for 16 GB+ cards).",
                    ResourceImpact::new(Med, Low, High, High));
                rtl(ui, |ui| {
                    let is_def = cur_budget.is_none();
                    segmented_frame(ui, |ui| {
                        if theme::segmented_pill(ui, "Default", is_def, theme::ACCENT_CYAN).clicked() && !is_def { app.options_ini.apply_changes(app.options_ini.frame_rate, None); app.options_dirty = true; }
                        if theme::segmented_pill(ui, "Custom MB", !is_def, theme::ACCENT_PINK).clicked() && is_def { app.options_ini.apply_changes(app.options_ini.frame_rate, Some(app.stream_budget_draft.clamp(1000, 8192))); app.options_dirty = true; }
                    });
                });
            });

            if let Some(cur_mb) = app.options_ini.stream_budget {
                let mut val = cur_mb.clamp(1000, 8192);
                ui.horizontal(|ui| {
                    ui.label(rt("Budget:", 12.5, theme::TEXT_MUTED));
                    ui.add(Slider::new(&mut val, 1000..=8192).suffix(" MB").show_value(false));
                    ui.add(DragValue::new(&mut val).range(1000..=8192).speed(64).suffix(" MB"));
                    ui.label(rt(format!("({:.1} GiB)", val as f32 / 1024.0), 11.5, theme::TEXT_DIM).monospace());
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(rt("VRAM Presets:", 12.0, theme::TEXT_DIM));
                    for &(preset, hint) in &VRAM_PRESETS { if theme::segmented_pill(ui, hint, val == preset, theme::ACCENT_AMBER).clicked() { val = preset; } }
                });
                if val != cur_mb { app.stream_budget_draft = val; app.options_ini.apply_changes(app.options_ini.frame_rate, Some(val)); app.options_dirty = true; }
            } else {
                callout(ui, theme::ACCENT_CYAN, |ui| { ui.label(rt("Using Profile Default: automatically sizes the streaming pool for your chosen Series S / Series X console profile.", 12.2, theme::TEXT_MUTED)); });
            }
        });
    });
}

fn show_layer_settings_card(app: &mut LauncherApp, ui: &mut Ui) {
    let layer_indices: Vec<usize> = app.settings_doc.settings.iter().enumerate().filter(|(_, s)| is_layer_setting(s)).map(|(i, _)| i).collect();
    card(ui, Some(10.0), |ui| {
        theme::section_heading(ui, "Startup Layer Settings", "Persistent layer options applied on startup.");
        paint_section_rule(ui);
        callout(ui, theme::STATUS_WARN, |ui| {
            ui.horizontal(|ui| { theme::badge_pill(ui, "64 GB RAM NOTE", theme::STATUS_WARN); ui.label(rt("Keep Graphics Pipelines requires 64 GB+ system RAM", 13.0, theme::STATUS_WARN).strong()); });
            ui.label(rt("Keeping all warmed graphics pipelines resident in system RAM eliminates first-use hitches, but should only be enabled with 64 GB or more of installed RAM and sufficient Windows commit headroom. Leave at default/off on 16-32 GB systems.", 12.0, theme::TEXT_MUTED));
        });

        let (mut pending_changes, mut pending_browse) = (Vec::new(), None);
        if layer_indices.is_empty() {
            ui.label(rt("No startup layer settings found in the loaded configuration.", 12.5, theme::TEXT_DIM));
        } else {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (pos, idx) in layer_indices.into_iter().enumerate() {
                if pos > 0 { paint_row_divider(ui); }
                render_setting_row(ui, &app.settings_doc.settings[idx], app.profile, &mut pending_changes, &mut pending_browse);
            }
        }
        for (key, value) in pending_changes {
            if app.settings_doc.set_value(&key, &value) {
                app.settings_dirty = true;
                if key.eq_ignore_ascii_case("pipeline_cache_dir") { app.start_cache_scan(); }
            }
        }
        if let Some((key, initial)) = pending_browse { app.start_folder_pick(FolderPickTarget::SettingKey(key), initial); }
    });
}
