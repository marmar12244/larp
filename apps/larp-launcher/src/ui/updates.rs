use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Margin, Rect, RichText, Sense, Stroke, Ui, Vec2};
use larp_launcher::cache_ops;
use larp_launcher::updater::{self, GpuFilter, OsFilter, PlatformTarget, ReleaseAsset, UpdateStage};

use crate::theme;
use crate::ui::graphics::{boxed_frame, callout, card, heading_row, paint_row_divider, paint_section_rule, rect_button, rt, rtl, secondary_action_btn, segmented_frame, BTN_FG};
use crate::ui::LauncherApp;

pub fn show(app: &mut LauncherApp, ui: &mut Ui) {
    ui.spacing_mut().item_spacing.y = 14.0;
    show_status_card(app, ui);
    if app.updates_installing || app.updates_last_summary.is_some() || app.updates_install_error.is_some() { show_install_status_card(app, ui); }
    show_releases_section(app, ui);
}

fn filter_row<T: Copy + PartialEq>(ui: &mut Ui, heading: &str, items: &[T], selected: &mut T, label_of: impl Fn(T) -> &'static str, accent: Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(rt(heading, 12.0, theme::TEXT_MUTED).strong());
        segmented_frame(ui, |ui| {
            for &item in items { if theme::segmented_pill(ui, label_of(item), *selected == item, accent).clicked() { *selected = item; } }
        });
    });
}

fn show_status_card(app: &mut LauncherApp, ui: &mut Ui) {
    card(ui, Some(10.0), |ui| {
        heading_row(ui, "Larp Runtime & GitHub Releases", "Checks larpcity/larp releases and installs *-UPDATE.zip packages in-place.", |ui| {
            let busy = app.updates_fetching || app.updates_version_checking;
            if secondary_action_btn(ui, !busy, if app.updates_fetching { "Refreshing..." } else { "Refresh" }).clicked() {
                app.refresh_installed_version();
                app.start_fetch_releases();
            }
        });

        paint_section_rule(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let (ver_text, ver_color) = if app.updates_version_checking { ("Installed: Checking...".to_string(), theme::ACCENT_CYAN) }
                else if let Some(ver) = &app.installed_version { (format!("Installed: {ver}"), theme::STATUS_OK) }
                else { ("Installed: Unknown".to_string(), theme::STATUS_WARN) };
            theme::status_pill(ui, &ver_text, ver_color);
            if let Some(latest) = app.updates_releases.first() {
                ui.label(rt(format!("Latest: {}", latest.tag_name), 12.2, theme::ACCENT_AMBER).strong());
                ui.label(rt("|", 11.5, theme::BORDER));
            }
            let target_col = if app.platform_target == PlatformTarget::Unknown { theme::STATUS_WARN } else { theme::TEXT_MUTED };
            ui.label(rt(format!("Target: {}", app.platform_target.label()), 12.2, target_col));
            ui.label(rt("|", 11.5, theme::BORDER));
            ui.label(rt("Preserves data/, cache/, *.ini", 12.0, theme::TEXT_DIM));
        });

        paint_row_divider(ui);
        filter_row(ui, "Machine / OS:", OsFilter::ALL, &mut app.updates_os_filter, OsFilter::label, theme::ACCENT_CYAN);
        filter_row(ui, "GPU / Device:", GpuFilter::ALL, &mut app.updates_gpu_filter, GpuFilter::label, theme::ACCENT_PINK);

        if app.launch_snapshot.running {
            callout(ui, theme::STATUS_WARN, |ui| {
                ui.horizontal(|ui| {
                    theme::badge_pill(ui, "GAME RUNNING", theme::STATUS_WARN);
                    ui.label(rt("Stop the running game before installing an update so runtime files can be safely replaced.", 12.5, theme::TEXT_PRIMARY));
                });
            });
        }
    });
}

fn show_install_status_card(app: &mut LauncherApp, ui: &mut Ui) {
    if app.updates_installing {
        card(ui, Some(8.0), |ui| {
            let asset_name = app.updates_installing_asset.as_deref().unwrap_or("update package");
            let (stage, color, detail, progress) = match &app.updates_progress {
                Some(p) => match p.stage {
                    UpdateStage::Downloading => {
                        let pct = p.total_bytes.filter(|&t| t > 0).map(|t| (p.downloaded_bytes as f32 / t as f32).clamp(0.0, 1.0));
                        let detail = match p.total_bytes {
                            Some(t) if t > 0 => format!("Downloaded {} / {}", cache_ops::format_bytes(p.downloaded_bytes), cache_ops::format_bytes(t)),
                            _ => format!("Downloaded {}", cache_ops::format_bytes(p.downloaded_bytes)),
                        };
                        ("DOWNLOADING", theme::ACCENT_CYAN, detail, pct)
                    }
                    UpdateStage::Extracting => {
                        let pct = (p.total_files > 0).then(|| (p.files_extracted as f32 / p.total_files as f32).clamp(0.0, 1.0));
                        let detail = if p.current_file.is_empty() { format!("Extracting files ({}/{})", p.files_extracted, p.total_files) }
                            else { format!("Extracting ({}/{}): {}", p.files_extracted, p.total_files, p.current_file) };
                        ("EXTRACTING", theme::ACCENT_PINK, detail, pct)
                    }
                    _ => ("INSTALLING", theme::ACCENT_CYAN, "Preparing update...".into(), None),
                },
                None => ("STARTING", theme::ACCENT_CYAN, "Connecting to GitHub release asset...".into(), None),
            };
            ui.horizontal(|ui| { theme::status_pill(ui, stage, color); ui.label(rt(format!("Installing {asset_name}"), 14.0, theme::TEXT_PRIMARY).strong()); });
            let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 10.0), Sense::hover());
            theme::paint_loading_progress_bar(ui.painter(), bar, progress, ui.ctx().input(|i| i.time));
            ui.label(rt(detail, 12.0, theme::TEXT_MUTED).monospace());
        });
        return;
    }

    if let Some(err) = &app.updates_install_error {
        let locked = err.contains("larp.exe") && (err.contains("running") || err.contains("locked"));
        callout(ui, theme::STATUS_ERR, |ui| {
            ui.horizontal(|ui| {
                theme::badge_pill(ui, if locked { "LARP.EXE RUNNING" } else { "INSTALL FAILED" }, theme::STATUS_ERR);
                ui.add(egui::Label::new(rt(err, 12.5, theme::TEXT_PRIMARY)).wrap());
            });
        });
    }
    if let Some(summary) = &app.updates_last_summary {
        callout(ui, theme::STATUS_OK, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                theme::badge_pill(ui, "UPDATE INSTALLED", theme::STATUS_OK);
                ui.label(rt(format!("Updated {} files ({} protected user files preserved).", summary.files_written, summary.files_skipped_protected), 13.0, theme::TEXT_PRIMARY).strong());
            });
            if summary.self_updated { ui.label(rt("LarpLauncher.exe was also updated — restart the launcher to run the new version.", 12.0, theme::ACCENT_AMBER)); }
        });
    }
}

fn show_releases_section(app: &mut LauncherApp, ui: &mut Ui) {
    if app.updates_fetching && app.updates_releases.is_empty() {
        card(ui, Some(10.0), |ui| {
            ui.vertical_centered(|ui| { ui.add_space(14.0); ui.label(rt("Fetching GitHub releases from larpcity/larp...", 14.0, theme::TEXT_MUTED)); ui.add_space(14.0); });
        });
        return;
    }
    if let Some(err) = app.updates_fetch_error.clone() {
        callout(ui, theme::STATUS_ERR, |ui| {
            ui.horizontal(|ui| {
                theme::badge_pill(ui, "FETCH ERROR", theme::STATUS_ERR);
                ui.label(rt(&err, 12.5, theme::TEXT_PRIMARY));
                rtl(ui, |ui| { if theme::secondary_button(ui, "Retry").clicked() { app.start_fetch_releases(); } });
            });
        });
    }
    if app.updates_releases.is_empty() {
        if app.updates_fetch_error.is_none() { card(ui, Some(10.0), |ui| { ui.label(rt("No releases found. Click Refresh to check GitHub again.", 13.0, theme::TEXT_MUTED)); }); }
        return;
    }

    let mut pending_install: Option<(String, ReleaseAsset)> = None;
    let (game_running, installing, target, installed_ver) = (app.launch_snapshot.running, app.updates_installing, app.platform_target, app.installed_version.clone());

    for release in &app.updates_releases {
        let rec_idx = updater::recommend_asset(&release.assets, target);
        let sel_idx = app.updates_selected_assets.get(&release.tag_name).copied().filter(|&i| i < release.assets.len());
        let is_installed = installed_ver.as_deref().is_some_and(|v| v.contains(&release.tag_name));

        card(ui, Some(10.0), |ui| {
            ui.horizontal(|ui| {
                ui.label(rt(&release.tag_name, 16.5, theme::TEXT_PRIMARY).strong());
                if !release.name.is_empty() && release.name != release.tag_name { ui.label(rt(&release.name, 13.5, theme::TEXT_MUTED)); }
                let (badge, col) = if release.prerelease { ("Pre-release", theme::ACCENT_AMBER) } else { ("Stable", theme::STATUS_OK) };
                theme::badge_pill(ui, badge, col);
                if is_installed { theme::badge_pill(ui, "Installed", theme::ACCENT_CYAN); }
                rtl(ui, |ui| {
                    let date = release.published_at.split_once('T').map_or_else(|| release.published_at.trim(), |(d, _)| d);
                    if !date.is_empty() { ui.label(rt(date, 12.0, theme::TEXT_DIM).monospace()); }
                });
            });

            paint_section_rule(ui);
            let summary = format_changelog_summary(&release.body);
            if !summary.is_empty() { theme::inner_card_frame().show(ui, |ui| { ui.set_width(ui.available_width()); ui.label(rt(summary, 12.2, theme::TEXT_MUTED)); }); }
            if release.assets.is_empty() { ui.label(rt("No downloadable *-UPDATE.zip assets attached to this release.", 12.0, theme::TEXT_DIM)); return; }

            let mut matching: Vec<(usize, &ReleaseAsset)> = release.assets.iter().enumerate()
                .filter(|(_, a)| updater::asset_matches_filters(&a.name, app.updates_os_filter, app.updates_gpu_filter)).collect();
            matching.sort_by_key(|&(idx, _)| usize::from(rec_idx != Some(idx)));

            if matching.is_empty() {
                ui.label(rt("No packages match the selected OS / GPU filter", 12.0, theme::TEXT_DIM));
            } else {
                ui.spacing_mut().item_spacing.y = 5.0;
                for (idx, asset) in matching {
                    if show_asset_row(ui, asset, rec_idx == Some(idx), sel_idx == Some(idx)) { app.updates_selected_assets.insert(release.tag_name.clone(), idx); }
                }
            }

            paint_row_divider(ui);
            ui.horizontal(|ui| {
                let chosen = sel_idx.and_then(|idx| release.assets.get(idx));
                let can_install = !game_running && !installing && chosen.is_some();
                let btn_label = if installing { "Installing..." } else if game_running { "Stop Game to Install" } else if chosen.is_none() { "Select a Package" } else { "Download & Install" };
                let (fill, stroke, fg) = if can_install { (theme::lerp_color(theme::BG_CARD_INNER, theme::ACCENT_PINK, 0.84), theme::ACCENT_PINK, BTN_FG) } else { (theme::BG_HOVER, theme::BORDER, theme::TEXT_DIM) };

                let mut resp = rect_button(ui, can_install, RichText::new(btn_label).strong().color(fg), fill, stroke);
                if can_install { resp = resp.on_hover_cursor(CursorIcon::PointingHand); }
                else if game_running { resp = resp.on_hover_text("Cannot install an update while the game is running."); }
                else if !installing && chosen.is_none() { resp = resp.on_hover_text("Select the *-UPDATE.zip package matching your GPU/platform first."); }
                if resp.clicked() && let Some(asset) = chosen { pending_install = Some((release.tag_name.clone(), asset.clone())); }

                if let Some(asset) = chosen { ui.label(rt(format!("Selected: {}", asset.name), 11.8, theme::TEXT_DIM).monospace()); }
                else { ui.label(rt("Select the matching *-UPDATE.zip package above", 11.8, theme::STATUS_WARN)); }
            });
        });
    }
    if let Some((tag, asset)) = pending_install { app.start_install_update(tag, asset); }
}

fn show_asset_row(ui: &mut Ui, asset: &ReleaseAsset, recommended: bool, selected: bool) -> bool {
    let (border, fill, sw) = if selected { (theme::ACCENT_PINK, theme::lerp_color(theme::BG_CARD_INNER, theme::ACCENT_PINK, 0.12), 1.3_f32) } else { (theme::BORDER_SUBTLE, theme::BG_CARD_INNER, 1.0_f32) };
    boxed_frame(fill, border, sw, 3, Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (sq, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            let box_rect = Rect::from_center_size(sq.center(), Vec2::splat(7.0));
            if selected { ui.painter().rect_filled(box_rect, CornerRadius::same(1), theme::ACCENT_PINK); }
            else { ui.painter().rect_stroke(box_rect, CornerRadius::same(1), Stroke::new(1.0_f32, theme::TEXT_DIM), egui::StrokeKind::Inside); }
            ui.label(rt(&asset.name, 13.0, theme::TEXT_PRIMARY).monospace().strong());
            if recommended { theme::badge_pill(ui, "Recommended", theme::ACCENT_CYAN); }
            rtl(ui, |ui| { if asset.size > 0 { ui.label(rt(cache_ops::format_bytes(asset.size), 12.0, theme::TEXT_MUTED).monospace()); } });
        });
    }).response.interact(Sense::click()).on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn format_changelog_summary(body: &str) -> String {
    let mut non_empty = body.lines().map(str::trim).filter(|l| !l.is_empty());
    let lines: Vec<&str> = non_empty.by_ref().take(6).collect();
    if lines.is_empty() { return String::new(); }
    let mut out = lines.join("\n");
    if non_empty.next().is_some() { out.push_str("\n..."); }
    out
}
