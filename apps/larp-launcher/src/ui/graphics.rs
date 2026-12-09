use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, CollapsingHeader, Color32, ComboBox, CornerRadius, CursorIcon, Frame, Layout, Margin, Pos2, Rect, Response, RichText, Sense, Stroke, TextEdit, Ui, Vec2};
use larp_launcher::launcher::ConsoleProfile;
use larp_launcher::settings_ini::{ParsedSetting, SettingCategory, SettingSection, ValueKind};

use crate::theme;
use crate::ui::{FolderPickTarget, LauncherApp};

pub(crate) const BTN_FG: Color32 = Color32::from_rgb(0xFF, 0xFC, 0xF7);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpactLevel { Low, Med, High }

impl ImpactLevel {
    const fn meta(self) -> (&'static str, Color32, usize) {
        match self { Self::Low => ("Low", theme::ACCENT_CYAN, 1), Self::Med => ("Med", theme::ACCENT_AMBER, 2), Self::High => ("High", theme::ACCENT_PINK, 3) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceImpact { pub cpu: ImpactLevel, pub gpu: ImpactLevel, pub ram: ImpactLevel, pub vram: ImpactLevel }
impl ResourceImpact {
    pub(crate) const fn new(cpu: ImpactLevel, gpu: ImpactLevel, ram: ImpactLevel, vram: ImpactLevel) -> Self { Self { cpu, gpu, ram, vram } }
}

pub(crate) fn rt(text: impl Into<String>, size: f32, color: Color32) -> RichText { RichText::new(text).size(size).color(color) }
pub(crate) fn rtl(ui: &mut Ui, body: impl FnOnce(&mut Ui)) { ui.with_layout(Layout::right_to_left(Align::Center), body); }
pub(crate) fn is_layer_setting(s: &ParsedSetting) -> bool { s.section == SettingSection::Layer || s.category == SettingCategory::LayerStartup }

pub(crate) fn boxed_frame(fill: Color32, border: Color32, stroke_w: f32, radius: u8, margin: Margin) -> Frame {
    Frame::new().fill(fill).stroke(Stroke::new(stroke_w, border)).corner_radius(CornerRadius::same(radius)).inner_margin(margin)
}

pub(crate) fn card(ui: &mut Ui, spacing_y: Option<f32>, body: impl FnOnce(&mut Ui)) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if let Some(y) = spacing_y { ui.spacing_mut().item_spacing.y = y; }
        body(ui);
    });
}

pub(crate) fn callout(ui: &mut Ui, color: Color32, body: impl FnOnce(&mut Ui)) {
    theme::callout_frame(color).show(ui, |ui| { ui.set_width(ui.available_width()); body(ui); });
}

pub(crate) fn heading_row(ui: &mut Ui, title: &str, subtitle: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| { ui.spacing_mut().item_spacing.y = 2.0; theme::section_heading(ui, title, subtitle); });
        rtl(ui, right);
    });
}

pub(crate) fn inner_box(ui: &mut Ui, margin: Margin, min_h: Option<f32>, top_accent: Option<Color32>, body: impl FnOnce(&mut Ui)) {
    boxed_frame(theme::BG_CARD_INNER, theme::BORDER, 1.0, 3, margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if let Some(h) = min_h { ui.set_min_height(h); }
        if let Some(accent) = top_accent {
            let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 2.0), Sense::hover());
            ui.painter().rect_filled(bar, CornerRadius::ZERO, accent);
        }
        body(ui);
    });
}

pub(crate) fn rect_button(ui: &mut Ui, enabled: bool, text: RichText, fill: Color32, stroke: Color32) -> Response {
    ui.add_enabled(enabled, egui::Button::new(text).fill(fill).stroke(Stroke::new(1.0_f32, stroke)).corner_radius(CornerRadius::same(3)))
}

pub(crate) fn accent_action_btn(ui: &mut Ui, enabled: bool, label: &str, accent: Color32, fill_t: f32) -> Response {
    rect_button(ui, enabled, RichText::new(label).strong().color(BTN_FG), theme::lerp_color(theme::BG_CARD_INNER, accent, fill_t), accent).on_hover_cursor(CursorIcon::PointingHand)
}

pub(crate) fn secondary_action_btn(ui: &mut Ui, enabled: bool, label: &str) -> Response {
    rect_button(ui, enabled, RichText::new(label).color(theme::TEXT_PRIMARY), theme::BG_CARD_INNER, theme::BORDER).on_hover_cursor(CursorIcon::PointingHand)
}

pub(crate) fn path_badge_row(ui: &mut Ui, path: &Path, exists: bool) {
    ui.horizontal(|ui| {
        ui.label(rt(path.to_string_lossy().to_string(), 11.5, theme::TEXT_DIM).monospace());
        if !exists { theme::badge_pill(ui, "WILL CREATE ON SAVE", theme::ACCENT_CYAN); }
    });
}

pub(crate) fn reset_defaults_btn(ui: &mut Ui, enabled: bool, tip_on: &str, tip_off: &str) -> bool {
    ui.add_enabled_ui(enabled, |ui| theme::secondary_button(ui, "Reset to Safe Defaults")).inner.on_hover_text(if enabled { tip_on } else { tip_off }).clicked()
}

pub(crate) fn segmented_frame(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    boxed_frame(theme::BG_TERMINAL, theme::BORDER, 1.0, 3, Margin::same(2)).show(ui, |ui| {
        ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 2.0; add(ui); });
    });
}

pub(crate) fn option_row_frame(ui: &mut Ui, active: bool, accent: Color32, v_pad: i8, add: impl FnOnce(&mut Ui)) {
    let fill = if active { theme::lerp_color(theme::BG_CARD, accent, 0.06) } else { Color32::TRANSPARENT };
    let resp = Frame::new().fill(fill).stroke(Stroke::NONE).corner_radius(CornerRadius::same(2))
        .inner_margin(Margin { left: 10, right: 4, top: v_pad, bottom: v_pad })
        .show(ui, |ui| { ui.set_width(ui.available_width()); add(ui); }).response;
    if active {
        let r = resp.rect;
        ui.painter().rect_filled(Rect::from_min_max(Pos2::new(r.left(), r.top() + 5.0), Pos2::new(r.left() + 3.0, r.bottom() - 5.0)), CornerRadius::ZERO, accent);
    }
}

pub fn paint_row_divider(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    if ui.is_rect_visible(r) { ui.painter().line_segment([Pos2::new(r.left(), r.center().y), Pos2::new(r.right(), r.center().y)], Stroke::new(1.0_f32, theme::BORDER_SUBTLE)); }
}

pub fn paint_section_rule(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 2.0), Sense::hover());
    if ui.is_rect_visible(r) { theme::paint_deco_rule(ui.painter(), r); }
}

pub fn render_resource_impact_row(ui: &mut Ui, impact: ResourceImpact) {
    let items = [("CPU", impact.cpu), ("GPU", impact.gpu), ("RAM", impact.ram), ("VRAM", impact.vram)];
    let ext = |ui: &mut Ui, text: RichText| ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 3.0);
        for (idx, (metric, level)) in items.iter().enumerate() {
            if idx > 0 {
                let (s, _) = ui.allocate_exact_size(Vec2::new(1.0, 10.0), Sense::hover());
                if ui.is_rect_visible(s) { ui.painter().line_segment([Pos2::new(s.center().x, s.top() + 1.0), Pos2::new(s.center().x, s.bottom() - 1.0)], Stroke::new(1.0_f32, theme::BORDER)); }
            }
            let (label, accent, filled) = level.meta();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ext(ui, rt(*metric, 10.5, theme::TEXT_DIM).strong());
                let (bar_w, bar_h, gap) = (4.0_f32, 7.0_f32, 1.5_f32);
                let (bars_rect, bars_resp) = ui.allocate_exact_size(Vec2::new(bar_w * 3.0 + gap * 2.0, bar_h + 2.0), Sense::hover());
                if ui.is_rect_visible(bars_rect) {
                    let top = bars_rect.center().y - bar_h * 0.5;
                    for b in 0..3 {
                        let seg = Rect::from_min_size(Pos2::new(bars_rect.left() + b as f32 * (bar_w + gap), top), Vec2::new(bar_w, bar_h));
                        ui.painter().rect_filled(seg, CornerRadius::same(1), if b < filled { accent } else { theme::with_alpha(theme::BORDER, 180) });
                    }
                }
                bars_resp.on_hover_text(format!("{metric} impact: {label}"));
                ext(ui, rt(label, 10.5, theme::lerp_color(theme::TEXT_MUTED, accent, 0.55)));
            });
        }
    });
}

const KEY_IMPACTS: &[(&[&str], ResourceImpact)] = {
    use ImpactLevel::{High, Low, Med};
    &[
        (&["keep_graphics_pipelines"], ResourceImpact::new(Med, Low, High, Med)),
        (&["pipeline_cache", "shader"], ResourceImpact::new(Med, Low, Med, Low)),
        (&["ray_trac", "rt_", "rtx", "gi_", "global_illum"], ResourceImpact::new(Med, High, Med, High)),
        (&["shadow"], ResourceImpact::new(Med, High, Low, Med)),
        (&["reflection", "volumetric", "fog", "cloud", "water"], ResourceImpact::new(Low, High, Low, Med)),
        (&["texture", "aniso", "mip"], ResourceImpact::new(Low, Med, Med, High)),
        (&["lod", "distance", "foliage", "grass", "crowd", "density"], ResourceImpact::new(High, High, Med, Med)),
        (&["upscal", "dlss", "fsr", "xess", "resolution", "scale"], ResourceImpact::new(Low, High, Low, Med)),
        (&["frame_gen", "fg_", "reflex", "latency"], ResourceImpact::new(Med, High, Low, Med)),
        (&["hdr", "gamma", "sharp", "bloom", "grain", "vignette", "fov", "vsync"], ResourceImpact::new(Low, Low, Low, Low)),
    ]
};

fn setting_resource_impact(setting: &ParsedSetting) -> ResourceImpact {
    use ImpactLevel::{High, Low, Med};
    let k = setting.key.to_ascii_lowercase();
    if let Some((_, impact)) = KEY_IMPACTS.iter().find(|(needles, _)| needles.iter().any(|n| k.contains(n))) { return *impact; }
    match setting.category {
        SettingCategory::UntestedShadowsRt => ResourceImpact::new(Med, High, Low, High),
        SettingCategory::UntestedTexturesLod => ResourceImpact::new(Med, Med, Med, High),
        SettingCategory::UntestedWaterVolumetrics | SettingCategory::UpscalingSharpening => ResourceImpact::new(Low, High, Low, Med),
        SettingCategory::UntestedWorldQuality => ResourceImpact::new(High, High, Med, Med),
        SettingCategory::FrameGenLatency => ResourceImpact::new(Med, High, Low, Med),
        SettingCategory::DisplayOutput | SettingCategory::CameraHardware | SettingCategory::LayerStartup | SettingCategory::Other => ResourceImpact::new(Low, Low, Low, Low),
    }
}

const PICTURE_CATEGORIES: [SettingCategory; 4] = [SettingCategory::DisplayOutput, SettingCategory::UpscalingSharpening, SettingCategory::FrameGenLatency, SettingCategory::CameraHardware];
const UNTESTED_CATEGORIES: [SettingCategory; 4] = [SettingCategory::UntestedShadowsRt, SettingCategory::UntestedTexturesLod, SettingCategory::UntestedWaterVolumetrics, SettingCategory::UntestedWorldQuality];

pub fn default_value_hint(key: &str, profile: ConsoleProfile) -> String {
    let console = match profile { ConsoleProfile::SeriesS => "Series S", ConsoleProfile::SeriesX => "Series X" };
    if let Some(val) = larp_game::settings::SETTINGS.iter().find(|s| s.key == key).and_then(|s| s.target.layer_default()) {
        return format!("Default ({})", if val == "DLSS where the card has it, else FSR" { "DLSS/FSR" } else { val });
    }
    match key {
        "resolution" => format!("Default ({console}: {})", if profile == ConsoleProfile::SeriesS { "1920x1080" } else { "3840x2160" }),
        "frame_rate" => format!("Default ({console}: 30 fps)"),
        "sync_interval" => format!("Default ({console}: VSync on)"),
        "taa" => format!("Default ({console}: on)"),
        "gamma" => format!("Default ({console}: 1.0)"),
        "pipeline_cache_dir" => "Default (cache/pipelines)".into(),
        "keep_graphics_pipelines" | "darner_mouse" | "antilag2" | "borderless" => "Default (off)".into(),
        _ => format!("Default ({console})"),
    }
}

pub fn show(app: &mut LauncherApp, ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 12.0;
    let (query, modified_only) = (app.graphics_search.trim().to_string(), app.graphics_modified_only);
    let visible: Vec<usize> = app.settings_doc.settings.iter().enumerate()
        .filter(|(_, s)| !is_layer_setting(s) && (!modified_only || s.is_modified()) && (query.is_empty() || s.matches_query(&query)))
        .map(|(i, _)| i).collect();

    show_toolbar(app, ui, visible.len());
    if visible.is_empty() {
        card(ui, None, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(16.0);
                ui.label(rt("No matching settings", 16.0, theme::TEXT_PRIMARY).strong());
                ui.label(rt("Try clearing your search query or turning off the Modified Only filter.", 13.0, theme::TEXT_MUTED));
                ui.add_space(8.0);
                if theme::secondary_button(ui, "Clear Filters").clicked() { app.graphics_search.clear(); app.graphics_modified_only = false; }
                ui.add_space(16.0);
            });
        });
        return;
    }

    let (mut pending_changes, mut pending_browse) = (Vec::new(), None);
    let (settings, profile) = (&app.settings_doc.settings, app.profile);
    let mut render_cat = |ui: &mut Ui, category: SettingCategory, force_open: bool| {
        let cat_indices: Vec<usize> = visible.iter().copied().filter(|&i| settings[i].category == category).collect();
        if !cat_indices.is_empty() {
            let open = force_open || !query.is_empty() || modified_only || cat_indices.iter().any(|&i| settings[i].is_modified());
            render_category_card(ui, category, settings, &cat_indices, open, profile, &mut pending_changes, &mut pending_browse);
        }
    };

    for category in PICTURE_CATEGORIES { render_cat(ui, category, true); }
    if visible.iter().any(|&i| settings[i].category.is_untested()) {
        ui.add_space(4.0);
        callout(ui, theme::ACCENT_AMBER, |ui| {
            ui.horizontal(|ui| { theme::badge_pill(ui, "EXPERIMENTAL", theme::ACCENT_AMBER); ui.label(rt("Extended Graphics Overrides", 14.0, theme::TEXT_PRIMARY).strong()); });
            ui.label(rt("Additional graphics options exposed by the engine. Most apply on restart; leave at default if unsure.", 12.0, theme::TEXT_MUTED));
        });
        for category in UNTESTED_CATEGORIES { render_cat(ui, category, false); }
    }
    render_cat(ui, SettingCategory::Other, true);

    for (key, value) in pending_changes { if app.settings_doc.set_value(&key, &value) { app.settings_dirty = true; } }
    if let Some((key, initial)) = pending_browse { app.start_folder_pick(FolderPickTarget::SettingKey(key), initial); }
}

fn show_toolbar(app: &mut LauncherApp, ui: &mut Ui, shown_count: usize) {
    card(ui, Some(10.0), |ui| {
        let (total_gfx, modified_gfx) = app.settings_doc.settings.iter().filter(|s| !is_layer_setting(s))
            .fold((0usize, 0usize), |(t, m), s| (t + 1, m + usize::from(s.is_modified())));
        let any_modified = app.settings_doc.modified_count() > 0;
        let is_filtering = !app.graphics_search.trim().is_empty() || app.graphics_modified_only;

        ui.horizontal(|ui| {
            let search_w = (ui.available_width() - 370.0 - if app.graphics_search.is_empty() { 0.0 } else { 58.0 }).max(180.0);
            ui.add(TextEdit::singleline(&mut app.graphics_search).desired_width(search_w).hint_text("Search settings by name, description, or value..."));
            if !app.graphics_search.is_empty() && theme::secondary_button(ui, "Clear").on_hover_text("Clear search query").clicked() { app.graphics_search.clear(); }
            if theme::segmented_pill(ui, &format!("Modified Only ({modified_gfx})"), app.graphics_modified_only, theme::ACCENT_PINK)
                .on_hover_text("Show only settings that differ from default").clicked() { app.graphics_modified_only = !app.graphics_modified_only; }
            rtl(ui, |ui| {
                if reset_defaults_btn(ui, any_modified, "Reset all settings in this settings.ini back to default", "All settings are already at safe defaults") {
                    app.settings_doc.reset_to_safe_defaults();
                    app.settings_dirty = true;
                    app.show_toast("Settings reset to safe defaults (click Save to apply)", false);
                }
            });
        });

        ui.horizontal(|ui| {
            if app.settings_files.len() > 1 {
                ui.label(rt("Title Profile:", 12.0, theme::TEXT_MUTED));
                let cur = app.settings_files.get(app.selected_settings_idx).map_or_else(|| "default".to_string(), |f| f.title_id.clone());
                let mut next_idx = app.selected_settings_idx;
                ComboBox::from_id_salt("title_settings_selector").selected_text(cur).show_ui(ui, |ui| {
                    for (idx, file) in app.settings_files.iter().enumerate() {
                        ui.selectable_value(&mut next_idx, idx, if file.exists { file.title_id.clone() } else { format!("{} (new)", file.title_id) });
                    }
                });
                if next_idx != app.selected_settings_idx { app.select_settings_file(next_idx); }
            }
            ui.label(rt(app.active_settings_path().to_string_lossy().to_string(), 11.5, theme::TEXT_DIM).monospace());
            if !app.settings_doc.source_exists { theme::badge_pill(ui, "WILL CREATE ON SAVE", theme::ACCENT_CYAN); }
            rtl(ui, |ui| {
                if is_filtering { theme::badge_pill(ui, &format!("{shown_count} of {total_gfx} shown"), theme::ACCENT_CYAN); }
                ui.label(rt(format!("{total_gfx} settings • {modified_gfx} modified"), 12.0, if modified_gfx > 0 { theme::TEXT_PRIMARY } else { theme::TEXT_MUTED }));
            });
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn render_category_card(
    ui: &mut Ui, category: SettingCategory, settings: &[ParsedSetting], indices: &[usize], default_open: bool,
    profile: ConsoleProfile, pending_changes: &mut Vec<(String, String)>, pending_browse: &mut Option<(String, Option<PathBuf>)>,
) {
    let mod_in_cat = indices.iter().filter(|&&i| settings[i].is_modified()).count();
    let accent = if category.is_untested() { theme::ACCENT_AMBER } else { theme::TEXT_PRIMARY };
    let title = if mod_in_cat > 0 { format!("{}  ·  {} options ({} modified)", category.title(), indices.len(), mod_in_cat) } else { format!("{}  ·  {} options", category.title(), indices.len()) };
    card(ui, None, |ui| {
        CollapsingHeader::new(rt(title, 15.0, accent).strong()).id_salt(("settings_cat", category)).default_open(default_open).show(ui, |ui| {
            ui.add_space(4.0); paint_section_rule(ui); ui.add_space(2.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (pos, &idx) in indices.iter().enumerate() {
                if pos > 0 { paint_row_divider(ui); }
                render_setting_row(ui, &settings[idx], profile, pending_changes, pending_browse);
            }
        });
    });
}

pub fn render_setting_row(
    ui: &mut Ui, setting: &ParsedSetting, profile: ConsoleProfile,
    pending_changes: &mut Vec<(String, String)>, pending_browse: &mut Option<(String, Option<PathBuf>)>,
) {
    let (is_mod, default_hint) = (setting.is_modified(), default_value_hint(&setting.key, profile));
    option_row_frame(ui, is_mod, theme::ACCENT_PINK, 9, |ui| {
        ui.horizontal(|ui| {
            let info_width = (ui.available_width() - 276.0 - 14.0).max(200.0);
            ui.allocate_ui_with_layout(Vec2::new(info_width, 0.0), Layout::top_down(Align::LEFT), |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal_wrapped(|ui| {
                    ui.label(rt(&setting.label, 14.0, theme::TEXT_PRIMARY).strong());
                    if is_mod { theme::badge_pill(ui, "MODIFIED", theme::ACCENT_PINK); }
                    else if matches!(setting.value_kind, ValueKind::Toggle | ValueKind::Path | ValueKind::FreeText) { ui.label(rt(&default_hint, 11.5, theme::TEXT_DIM)); }
                });
                if !setting.description.is_empty() { ui.label(rt(&setting.description, 12.2, theme::TEXT_MUTED)); }
                render_resource_impact_row(ui, setting_resource_impact(setting));
            });

            rtl(ui, |ui| {
                let (fg, border) = if is_mod { (theme::TEXT_PRIMARY, theme::with_alpha(theme::ACCENT_PINK, 160)) } else { (theme::TEXT_DIM, theme::BORDER) };
                if rect_button(ui, is_mod, rt("↺", 14.0, fg), theme::BG_CARD_INNER, border)
                    .on_hover_text(if is_mod { "Reset this setting to default" } else { "Already at default" }).clicked()
                {
                    pending_changes.push((setting.key.clone(), "default".to_string()));
                }
                match &setting.value_kind {
                    ValueKind::Toggle => {
                        let cur = setting.current_value.trim().to_ascii_lowercase();
                        segmented_frame(ui, |ui| {
                            for (label, val, active, accent) in [("On", "on", cur == "on", theme::ACCENT_CYAN), ("Off", "off", cur == "off", theme::ACCENT_AMBER), ("Default", "default", cur == "default" || cur.is_empty(), theme::ACCENT_PINK)] {
                                if theme::segmented_pill(ui, label, active, accent).clicked() { pending_changes.push((setting.key.clone(), val.to_string())); }
                            }
                        });
                    }
                    ValueKind::Choices(choices) => {
                        let (mut selected, prev) = (setting.current_value.clone(), setting.current_value.clone());
                        let sel_label = if selected.is_empty() || selected.eq_ignore_ascii_case("default") { default_hint.clone() } else { selected.clone() };
                        ComboBox::from_id_salt(("setting_combo", &setting.key)).width(196.0).selected_text(sel_label).show_ui(ui, |ui| {
                            if !selected.is_empty() && !choices.iter().any(|c| c.eq_ignore_ascii_case(&selected)) {
                                ui.selectable_value(&mut selected, setting.current_value.clone(), format!("{} (custom)", setting.current_value));
                            }
                            for choice in choices {
                                ui.selectable_value(&mut selected, choice.clone(), if choice.eq_ignore_ascii_case("default") { default_hint.as_str() } else { choice.as_str() });
                            }
                        });
                        if selected != prev { pending_changes.push((setting.key.clone(), selected)); }
                    }
                    ValueKind::Path | ValueKind::FreeText => {
                        let is_path = matches!(setting.value_kind, ValueKind::Path);
                        if is_path && theme::secondary_button(ui, "Browse").on_hover_text("Pick a folder in Windows File Explorer").clicked() {
                            let t = setting.current_value.trim();
                            *pending_browse = Some((setting.key.clone(), (!t.is_empty() && !t.eq_ignore_ascii_case("default")).then(|| PathBuf::from(t))));
                        }
                        let mut buf = setting.current_value.clone();
                        if ui.add(TextEdit::singleline(&mut buf).desired_width(if is_path { 148.0 } else { 196.0 }).hint_text(&default_hint)).changed() {
                            pending_changes.push((setting.key.clone(), buf));
                        }
                    }
                }
            });
        });
    });
}
