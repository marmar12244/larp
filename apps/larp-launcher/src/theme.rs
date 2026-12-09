use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Mesh, Painter, Pos2, Rect,
    Response, RichText, Sense, Shape, Stroke, StrokeKind, TextStyle, Ui, Vec2,
};

const fn rgb(r: u8, g: u8, b: u8) -> Color32 { Color32::from_rgb(r, g, b) }
fn stroke(w: f32, c: Color32) -> Stroke { Stroke::new(w, c) }
fn hline(p: &Painter, x0: f32, x1: f32, y: f32, w: f32, c: Color32) { p.line_segment([Pos2::new(x0, y), Pos2::new(x1, y)], stroke(w, c)); }
fn rect_mm(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect { Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)) }

// 1986 Miami Art Deco / Classic Vice City Palette
pub const BG_CANVAS: Color32 = rgb(0x14, 0x10, 0x19); pub const BG_SIDEBAR: Color32 = rgb(0x10, 0x0C, 0x15); pub const BG_CARD: Color32 = rgb(0x1C, 0x16, 0x24);
pub const BG_CARD_INNER: Color32 = rgb(0x24, 0x1D, 0x2E); pub const BG_TWILIGHT: Color32 = rgb(0x22, 0x18, 0x2C); pub const BG_HOVER: Color32 = rgb(0x2D, 0x24, 0x3A);
pub const BG_TERMINAL: Color32 = rgb(0x0D, 0x0A, 0x12); pub const BORDER: Color32 = rgb(0x34, 0x29, 0x40); pub const BORDER_SUBTLE: Color32 = rgb(0x28, 0x20, 0x33);
pub const ACCENT_PINK: Color32 = rgb(0xE0, 0x5A, 0x8A); pub const ACCENT_CORAL: Color32 = rgb(0xDC, 0x6E, 0x56); pub const ACCENT_AMBER: Color32 = rgb(0xE4, 0x9A, 0x48);
pub const ACCENT_MAGENTA: Color32 = rgb(0x9B, 0x4A, 0x86); pub const ACCENT_CYAN: Color32 = rgb(0x38, 0xA6, 0xA6);
pub const TEXT_PRIMARY: Color32 = rgb(0xF5, 0xEF, 0xE6); pub const TEXT_MUTED: Color32 = rgb(0xB5, 0xA8, 0xBC); pub const TEXT_DIM: Color32 = rgb(0x7F, 0x72, 0x89);
pub const STATUS_OK: Color32 = rgb(0x42, 0xA8, 0x7A); pub const STATUS_WARN: Color32 = rgb(0xE4, 0x9A, 0x48); pub const STATUS_ERR: Color32 = rgb(0xD1, 0x4D, 0x62);
const BRIGHT_WHITE: Color32 = rgb(0xFF, 0xFC, 0xF7); const SUN_GOLD: Color32 = rgb(0xF6, 0xD2, 0x7A);

pub fn with_alpha(c: Color32, a: u8) -> Color32 { Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a) }
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()), ch(a.a(), b.a()))
}
fn shadow(y: i8, blur: u8, a: u8) -> egui::epaint::Shadow { egui::epaint::Shadow { offset: [0, y], blur, spread: 0, color: Color32::from_rgba_unmultiplied(0x09, 0x06, 0x0E, a) } }
fn set_wv(w: &mut egui::style::WidgetVisuals, bg: Color32, weak: Color32, border: Color32) {
    w.bg_fill = bg; w.weak_bg_fill = weak; w.bg_stroke = stroke(1.0, border); w.fg_stroke = stroke(1.0, TEXT_PRIMARY); w.corner_radius = CornerRadius::same(3);
}
fn framed(fill: Color32, border: Color32, cr: u8, mx: i8, my: i8) -> Frame { Frame::new().fill(fill).stroke(stroke(1.0, border)).corner_radius(CornerRadius::same(cr)).inner_margin(Margin::symmetric(mx, my)) }
fn styled_btn(ui: &mut Ui, rt: RichText, fill: Color32, s: Stroke) -> Response { ui.add(egui::Button::new(rt).fill(fill).stroke(s).corner_radius(CornerRadius::same(3))).on_hover_cursor(egui::CursorIcon::PointingHand) }
fn solid_btn(ui: &mut Ui, label: &str, color: Color32, mix: f32) -> Response { styled_btn(ui, RichText::new(label).strong().color(BRIGHT_WHITE), lerp_color(BG_CARD_INNER, color, mix), stroke(1.0, color)) }
fn extend_label(ui: &mut Ui, label: &str, size: f32) { ui.add(egui::Label::new(RichText::new(label).size(size).color(TEXT_PRIMARY)).wrap_mode(egui::TextWrapMode::Extend)); }
fn sunset_band_color(v: f32, t1: f32, t2: f32) -> Color32 {
    if v < t1 { lerp_color(SUN_GOLD, ACCENT_AMBER, v / t1) } else if v < t2 { lerp_color(ACCENT_AMBER, ACCENT_CORAL, (v - t1) / (t2 - t1)) } else { lerp_color(ACCENT_CORAL, ACCENT_PINK, (v - t2) / (1.0 - t2)) }
}
fn paint_sweep_bar(p: &Painter, base: Rect, w: f32, speed: f64, time_secs: f64, c0: Color32, c1: Color32) {
    let travel = (base.width() + w) * (time_secs * speed).fract() as f32;
    let (x0, x1) = ((base.left() - w + travel).max(base.left()), (base.left() + travel).min(base.right()));
    if x1 > x0 + 2.0 { paint_rounded_gradient(p, rect_mm(x0, base.top(), x1, base.bottom()), 1.0, c0, c1); }
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional)), (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)), (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
    ].into();
    let sp = &mut style.spacing;
    sp.item_spacing = Vec2::new(10.0, 8.0); sp.button_padding = Vec2::new(12.0, 6.0); sp.window_margin = Margin::same(14);
    sp.indent = 16.0; sp.slider_width = 210.0; sp.combo_width = 185.0;
    sp.scroll.bar_width = 8.0; sp.scroll.bar_inner_margin = 4.0; sp.scroll.handle_min_length = 28.0; sp.scroll.floating = false;
    style.interaction.tooltip_delay = 0.25;
    let mut v = egui::Visuals::dark();
    v.dark_mode = true; v.override_text_color = Some(TEXT_PRIMARY); v.panel_fill = BG_CANVAS; v.window_fill = BG_CARD;
    v.faint_bg_color = BG_CARD_INNER; v.extreme_bg_color = BG_TERMINAL; v.code_bg_color = BG_TERMINAL;
    v.hyperlink_color = ACCENT_CYAN; v.warn_fg_color = STATUS_WARN; v.error_fg_color = STATUS_ERR;
    v.window_corner_radius = CornerRadius::same(4); v.menu_corner_radius = CornerRadius::same(3);
    v.window_stroke = stroke(1.0, BORDER); v.window_shadow = shadow(4, 14, 185); v.popup_shadow = shadow(3, 10, 170);
    v.selection.bg_fill = with_alpha(ACCENT_PINK, 75); v.selection.stroke = stroke(1.0, ACCENT_PINK);
    v.text_cursor.stroke = stroke(2.0, ACCENT_AMBER);
    set_wv(&mut v.widgets.noninteractive, BG_CARD, BG_CARD_INNER, BORDER_SUBTLE);
    set_wv(&mut v.widgets.inactive, BG_CARD_INNER, BG_CARD_INNER, BORDER);
    set_wv(&mut v.widgets.hovered, BG_HOVER, BG_HOVER, with_alpha(ACCENT_PINK, 185));
    set_wv(&mut v.widgets.active, lerp_color(BG_CARD_INNER, ACCENT_PINK, 0.24), lerp_color(BG_CARD_INNER, ACCENT_PINK, 0.20), ACCENT_PINK);
    set_wv(&mut v.widgets.open, BG_HOVER, BG_HOVER, ACCENT_AMBER);
    style.visuals = v;
    ctx.set_style(style);
}

pub fn card_frame() -> Frame { framed(BG_CARD, BORDER, 4, 16, 14) }
pub fn inner_card_frame() -> Frame { framed(BG_CARD_INNER, BORDER_SUBTLE, 3, 12, 10) }
pub fn callout_frame(accent: Color32) -> Frame { framed(lerp_color(BG_CARD_INNER, accent, 0.12), with_alpha(accent, 145), 3, 12, 9) }

pub fn paint_sunset_ribbon(painter: &Painter, rect: Rect) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 { return; }
    let (x0, w) = (rect.left(), rect.width());
    for (l, r, col) in [(x0, x0 + w * 0.38, ACCENT_PINK), (x0 + w * 0.38, x0 + w * 0.72, ACCENT_AMBER), (x0 + w * 0.72, rect.right(), ACCENT_CYAN)] {
        if r > l { painter.rect_filled(rect_mm(l, rect.top(), r, rect.bottom()), CornerRadius::ZERO, col); }
    }
}

#[allow(dead_code)]
pub fn paint_deco_rule(painter: &Painter, rect: Rect) {
    if rect.width() <= 0.0 { return; }
    let y = rect.center().y;
    hline(painter, rect.left(), rect.right(), y, 1.0, BORDER);
    if rect.width() >= 48.0 {
        let cap_w = (rect.width() * 0.14).clamp(18.0, 44.0);
        let mid = rect.left() + cap_w * 0.55;
        hline(painter, rect.left(), mid, y, 1.5, ACCENT_PINK); hline(painter, mid, rect.left() + cap_w, y, 1.5, ACCENT_AMBER);
    }
}

pub fn paint_rounded_gradient(painter: &Painter, rect: Rect, radius: f32, left_color: Color32, right_color: Color32) {
    if rect.width() <= 1.0 || rect.height() <= 1.0 { return; }
    let (r, mut mesh) = (radius.min(rect.width() * 0.5).min(rect.height() * 0.5).max(0.0), Mesh::default());
    if r <= 0.5 {
        for (pt, col) in [(rect.left_top(), left_color), (rect.right_top(), right_color), (rect.right_bottom(), right_color), (rect.left_bottom(), left_color)] { mesh.colored_vertex(pt, col); }
        mesh.add_triangle(0, 1, 2); mesh.add_triangle(0, 2, 3); painter.add(Shape::mesh(mesh)); return;
    }
    use std::f32::consts::{FRAC_PI_2, PI};
    let sample = |x: f32| lerp_color(left_color, right_color, ((x - rect.left()) / rect.width()).clamp(0.0, 1.0));
    mesh.colored_vertex(rect.center(), sample(rect.center().x));
    for (c, a0, a1) in [
        (Pos2::new(rect.right() - r, rect.top() + r), -FRAC_PI_2, 0.0), (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0, FRAC_PI_2),
        (Pos2::new(rect.left() + r, rect.bottom() - r), FRAC_PI_2, PI), (Pos2::new(rect.left() + r, rect.top() + r), PI, PI * 1.5),
    ] {
        for i in 0..=6 {
            let a = a0 + (a1 - a0) * (i as f32 / 6.0);
            let pt = Pos2::new(c.x + r * a.cos(), c.y + r * a.sin());
            mesh.colored_vertex(pt, sample(pt.x));
        }
    }
    let count = (mesh.vertices.len() - 1) as u32;
    for i in 0..count { mesh.add_triangle(0, 1 + i, 1 + ((i + 1) % count)); }
    painter.add(Shape::mesh(mesh));
}

#[allow(dead_code)]
pub fn paint_coastal_sky_backdrop(painter: &Painter, rect: Rect, radius: f32) { paint_leonida_loading_backdrop(painter, rect, radius, 0.0); }

/// Vice City sunset postcard backdrop: dusk sky, sliced sun disc, ocean shimmer, embers, palms.
pub fn paint_leonida_loading_backdrop(painter: &Painter, rect: Rect, radius: f32, time_secs: f64) {
    if rect.width() <= 4.0 || rect.height() <= 4.0 { return; }
    let (clipped, horizon_y, mut mesh) = (painter.with_clip_rect(rect), rect.top() + rect.height() * 0.72, Mesh::default());
    for (idx, &(t, col)) in [
        (0.00_f32, BG_CANVAS), (0.24, BG_TWILIGHT), (0.46, rgb(0x46, 0x22, 0x42)), (0.62, rgb(0x88, 0x3A, 0x5A)),
        (0.715, rgb(0xC6, 0x6E, 0x4E)), (0.72, rgb(0x16, 0x31, 0x38)), (0.86, rgb(0x11, 0x22, 0x29)), (1.00, rgb(0x0D, 0x15, 0x1C)),
    ].iter().enumerate() {
        let (y, li) = (rect.top() + rect.height() * t, mesh.vertices.len() as u32);
        mesh.colored_vertex(Pos2::new(rect.left(), y), col); mesh.colored_vertex(Pos2::new(rect.right(), y), col);
        if idx > 0 { mesh.add_triangle(li - 2, li - 1, li); mesh.add_triangle(li - 1, li + 1, li); }
    }
    clipped.add(Shape::mesh(mesh));

    let sun_r = (rect.height() * 0.30).clamp(18.0, 46.0);
    let sun_c = Pos2::new(rect.right() - sun_r * 2.55, horizon_y - sun_r * 0.22);
    clipped.circle_filled(sun_c, sun_r * 1.45, with_alpha(ACCENT_CORAL, 24));
    clipped.circle_filled(sun_c, sun_r * 1.15, with_alpha(ACCENT_AMBER, 34));
    let (sun_bottom, step, mut y) = ((sun_c.y + sun_r).min(horizon_y), 1.5_f32, sun_c.y - sun_r);
    while y < sun_bottom {
        let dy = y + step * 0.5 - sun_c.y;
        let v = ((dy + sun_r) / (2.0 * sun_r)).clamp(0.0, 1.0);
        let gap = (v > 0.56 && v < 0.60) || (v > 0.67 && v < 0.72) || (v > 0.79 && v < 0.85) || (v > 0.91 && v < 0.97);
        if !gap && dy.abs() < sun_r {
            let hc = (sun_r * sun_r - dy * dy).max(0.0).sqrt();
            clipped.rect_filled(rect_mm(sun_c.x - hc, y, sun_c.x + hc, (y + step + 0.3).min(horizon_y)), CornerRadius::ZERO, sunset_band_color(v, 0.42, 0.76));
        }
        y += step;
    }

    hline(&clipped, rect.left(), rect.right(), horizon_y, 1.0, with_alpha(ACCENT_AMBER, 130));
    let water_h = (rect.bottom() - horizon_y).max(1.0);
    let refl_count = ((water_h / 5.5) as usize).clamp(3, 10);
    for i in 0..refl_count {
        let (frac, phase) = ((i as f32 + 0.5) / refl_count as f32, time_secs * 1.15 + i as f64 * 0.95);
        let (sway, pulse) = ((phase.sin() as f32) * 4.5, 0.85 + 0.15 * (phase * 1.3).cos() as f32);
        let (hw, alpha) = ((sun_r * (1.05 - frac * 0.72) * pulse).max(6.0), ((1.0 - frac * 0.72) * 120.0 * pulse) as u8);
        let col = if i % 2 == 0 { with_alpha(ACCENT_AMBER, alpha) } else { with_alpha(ACCENT_CORAL, (alpha as f32 * 0.85) as u8) };
        hline(&clipped, sun_c.x - hw + sway, sun_c.x + hw + sway, horizon_y + 3.0 + frac * (water_h - 5.0), 1.5, col);
    }

    for i in 0..10_usize {
        let fi = i as f64;
        let life = (time_secs * (0.055 + (i % 3) as f64 * 0.018) + fi * 0.173).fract() as f32;
        let mx = rect.left() + rect.width() * (0.08 + ((i * 37) % 84) as f32 / 100.0) + ((time_secs * 0.5 + fi * 1.7).sin() as f32) * 6.0;
        let my = horizon_y - 4.0 - life * (horizon_y - rect.top()).max(12.0);
        let fade = (life * std::f32::consts::PI).sin().clamp(0.0, 1.0);
        clipped.circle_filled(Pos2::new(mx, my), 1.2 + (i % 3) as f32 * 0.45, with_alpha(if i % 2 == 0 { SUN_GOLD } else { ACCENT_CORAL }, (fade * 58.0) as u8));
    }

    let (distant, fg) = (rgb(0x23, 0x16, 0x2C), rgb(0x11, 0x0C, 0x16));
    let fronds = [(-26.0, -4.0), (-22.0, 9.0), (-14.0, -14.0), (0.0, -16.0), (13.0, -13.0), (23.0, -3.0), (19.0, 10.0)];
    for (bx, by, h, lean, col) in [
        (rect.right() - 102.0, horizon_y + 4.0, rect.height() * 0.34, 7.0_f32, distant),
        (rect.right() - 52.0, rect.bottom(), rect.height() * 0.68, -14.0, fg),
        (rect.right() - 18.0, rect.bottom(), rect.height() * 0.50, -7.0, fg),
    ] {
        if bx < rect.left() + 48.0 { continue; }
        let pts = [Pos2::new(bx, by), Pos2::new(bx + lean * 0.30, by - h * 0.36), Pos2::new(bx + lean * 0.68, by - h * 0.72), Pos2::new(bx + lean, by - h)];
        for (i, w) in [3.8, 2.8, 2.0].into_iter().enumerate() { clipped.line_segment([pts[i], pts[i + 1]], stroke(w, col)); }
        let (crown, scale) = (pts[3], (h / 72.0).clamp(0.45, 1.05));
        for (fx, fy) in fronds {
            let ctrl = Pos2::new(crown.x + fx * scale * 0.52, crown.y + (fy - 6.0) * scale * 0.52);
            clipped.line_segment([crown, ctrl], stroke(2.2, col));
            clipped.line_segment([ctrl, Pos2::new(crown.x + fx * scale, crown.y + fy * scale)], stroke(1.3, col));
        }
    }
    let frame_r = radius.clamp(0.0, 4.0);
    paint_rounded_gradient(&clipped, rect, frame_r, with_alpha(BG_CANVAS, 222), with_alpha(BG_CANVAS, 30));
    clipped.rect_stroke(rect, CornerRadius::same(frame_r.round() as u8), stroke(1.0, BORDER), StrokeKind::Inside);
}

pub fn paint_loading_progress_bar(painter: &Painter, rect: Rect, progress: Option<f32>, time_secs: f64) {
    if rect.width() <= 4.0 || rect.height() <= 2.0 { return; }
    let cr = CornerRadius::same(2);
    painter.rect_filled(rect, cr, BG_TERMINAL); painter.rect_stroke(rect, cr, stroke(1.0, BORDER), StrokeKind::Inside);
    let inner = rect.shrink(1.5);
    if inner.width() <= 2.0 || inner.height() <= 1.0 { return; }
    match progress {
        Some(p) if p.clamp(0.0, 1.0) > 0.005 => {
            let fill = rect_mm(inner.left(), inner.top(), inner.left() + inner.width() * p.clamp(0.0, 1.0), inner.bottom());
            paint_rounded_gradient(painter, fill, 1.0, ACCENT_PINK, ACCENT_AMBER);
            hline(painter, fill.left() + 1.0, fill.right() - 1.0, fill.top() + 0.5, 1.0, with_alpha(TEXT_PRIMARY, 55));
            paint_sweep_bar(painter, fill, (fill.width() * 0.24).clamp(16.0, 56.0), 0.48, time_secs, with_alpha(SUN_GOLD, 0), with_alpha(SUN_GOLD, 95));
        }
        Some(_) => {}
        None => paint_sweep_bar(painter, inner, (inner.width() * 0.30).max(36.0), 0.42, time_secs, ACCENT_PINK, ACCENT_AMBER),
    }
}

pub fn paint_play_button(ui: &mut Ui, label: &str, sublabel: Option<&str>, running: bool, enabled: bool, time_secs: f64) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(186.0, 44.0), if enabled { Sense::click() } else { Sense::hover() });
    if ui.is_rect_visible(rect) {
        let (p, cr, hovered, pressed) = (ui.painter(), CornerRadius::same(3), enabled && response.hovered(), enabled && response.is_pointer_button_down_on());
        if enabled {
            let (lc, rc, bc) = if running { (rgb(0x28, 0x7A, 0x7A), ACCENT_CYAN, if hovered { TEXT_PRIMARY } else { rgb(0x52, 0xC0, 0xC0) }) }
                else if pressed { (rgb(0xB8, 0x42, 0x6C), rgb(0xBF, 0x7B, 0x34), ACCENT_AMBER) }
                else if hovered { (rgb(0xEC, 0x6A, 0x98), rgb(0xEE, 0xA8, 0x56), TEXT_PRIMARY) }
                else { (ACCENT_PINK, ACCENT_AMBER, with_alpha(TEXT_PRIMARY, 110)) };
            paint_rounded_gradient(p, rect, 3.0, lc, rc);
            hline(p, rect.left() + 2.0, rect.right() - 2.0, rect.top() + 1.0, 1.0, with_alpha(TEXT_PRIMARY, if hovered { 95 } else { 55 }));
            p.rect_stroke(rect, cr, stroke(1.0, bc), StrokeKind::Inside);
        } else { p.rect_filled(rect, cr, BG_CARD_INNER); p.rect_stroke(rect, cr, stroke(1.0, BORDER), StrokeKind::Inside); }
        let (fg, press_y) = (if enabled { BRIGHT_WHITE } else { TEXT_DIM }, if pressed { 1.0 } else { 0.0 });
        let ic = Pos2::new(rect.left() + 25.0, rect.center().y + press_y);
        if running {
            let breath = ((time_secs * 2.2).sin() * 0.5 + 0.5) as f32;
            p.rect_filled(Rect::from_center_size(ic, Vec2::splat(9.0)), CornerRadius::same(1), with_alpha(fg, (180.0 + 75.0 * breath) as u8));
        } else {
            p.add(Shape::convex_polygon(vec![Pos2::new(ic.x - 4.5, ic.y - 6.0), Pos2::new(ic.x + 6.5, ic.y), Pos2::new(ic.x - 4.5, ic.y + 6.0)], fg, Stroke::NONE));
        }
        let text_left = rect.left() + 43.0;
        let (title_y, title_size) = if sublabel.is_some() { (rect.center().y - 7.0 + press_y, 14.5) } else { (rect.center().y + press_y, 15.5) };
        let (title_pos, title_font) = (Pos2::new(text_left, title_y), FontId::new(title_size, FontFamily::Proportional));
        if enabled { p.text(title_pos + Vec2::new(0.0, 1.0), egui::Align2::LEFT_CENTER, label, title_font.clone(), with_alpha(BG_TERMINAL, 150)); }
        p.text(title_pos, egui::Align2::LEFT_CENTER, label, title_font, fg);
        if let Some(sub) = sublabel { p.text(Pos2::new(text_left, rect.center().y + 8.5 + press_y), egui::Align2::LEFT_CENTER, sub, FontId::new(11.0, FontFamily::Proportional), with_alpha(fg, 225)); }
    }
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

pub fn status_pill(ui: &mut Ui, label: &str, color: Color32) {
    framed(lerp_color(BG_CARD_INNER, color, 0.14), with_alpha(color, 150), 3, 8, 3).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
            ui.painter().rect_filled(Rect::from_center_size(dot_rect.center(), Vec2::splat(5.0)), CornerRadius::same(1), color);
            extend_label(ui, label, 12.0);
        });
    });
}
pub fn badge_pill(ui: &mut Ui, label: &str, color: Color32) { framed(lerp_color(BG_CARD_INNER, color, 0.16), with_alpha(color, 145), 3, 7, 2).show(ui, |ui| extend_label(ui, label, 11.5)); }
pub fn accent_button(ui: &mut Ui, label: &str, color: Color32) -> Response { solid_btn(ui, label, color, 0.82) }
pub fn secondary_button(ui: &mut Ui, label: &str) -> Response { styled_btn(ui, RichText::new(label).color(TEXT_PRIMARY), BG_CARD_INNER, stroke(1.0, BORDER)) }
pub fn danger_button(ui: &mut Ui, label: &str) -> Response { solid_btn(ui, label, STATUS_ERR, 0.80) }
pub fn segmented_pill(ui: &mut Ui, label: &str, active: bool, accent: Color32) -> Response {
    let mut rt = RichText::new(label).size(12.5).color(if active { TEXT_PRIMARY } else { TEXT_MUTED });
    if active { rt = rt.strong(); }
    styled_btn(ui, rt, if active { lerp_color(BG_CARD_INNER, accent, 0.22) } else { BG_CARD_INNER }, stroke(if active { 1.4 } else { 1.0 }, if active { accent } else { BORDER }))
}
pub fn section_heading(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(16.0).strong().color(TEXT_PRIMARY));
    if !subtitle.is_empty() { ui.label(RichText::new(subtitle).size(12.5).color(TEXT_MUTED)); }
}

pub fn generate_app_icon() -> egui::IconData {
    const SIZE: u32 = 32;
    let (mut rgba, half, outer_r, ring_inner_r, sun_r) = (vec![0u8; (SIZE * SIZE * 4) as usize], (SIZE as f32 - 1.0) * 0.5, 15.2_f32, 13.5_f32, 10.6_f32);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (dx, dy) = (x as f32 - half, y as f32 - half);
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > outer_r + 0.8 { continue; }
            let (t_x, t_y) = ((x as f32 / (SIZE - 1) as f32).clamp(0.0, 1.0), (y as f32 / (SIZE - 1) as f32).clamp(0.0, 1.0));
            let rim = lerp_color(lerp_color(ACCENT_AMBER, ACCENT_PINK, t_y), ACCENT_CYAN, t_x * 0.65);
            let mut col = lerp_color(lerp_color(BG_TWILIGHT, BG_CANVAS, t_y), rim, ((dist - (ring_inner_r - 0.6)) / 1.2).clamp(0.0, 1.0));
            let (sun_dy, sun_dist) = (dy + 1.0, (dx * dx + (dy + 1.0) * (dy + 1.0)).sqrt());
            if dist < ring_inner_r {
                if sun_dist > sun_r && sun_dist < sun_r + 3.0 {
                    let g = (1.0 - (sun_dist - sun_r) / 3.0).clamp(0.0, 1.0);
                    col = lerp_color(col, ACCENT_CORAL, g * g * 0.28);
                } else if sun_dist <= sun_r && !matches!(y, 19 | 22 | 24) {
                    col = lerp_color(col, sunset_band_color(((sun_dy + sun_r) / (2.0 * sun_r)).clamp(0.0, 1.0), 0.45, 0.78), ((sun_r - sun_dist) / 1.1).clamp(0.0, 1.0));
                }
            }
            if dist < ring_inner_r - 0.8 {
                if y == 25 { col = lerp_color(col, ACCENT_CYAN, 0.85); } else if y == 27 && dx.abs() < 6.0 { col = lerp_color(col, ACCENT_AMBER, 0.55); }
            }
            let (idx, alpha) = (((y * SIZE + x) * 4) as usize, (((outer_r + 0.8 - dist) / 1.2).clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba[idx..idx + 4].copy_from_slice(&[col.r(), col.g(), col.b(), alpha]);
        }
    }
    egui::IconData { rgba, width: SIZE, height: SIZE }
}
