use egui::{Color32, CornerRadius, Frame, Response, Sense, Stroke, Ui, Vec2};

use crate::settings::Settings;

pub const BG: Color32 = Color32::from_rgb(18, 19, 24);
pub const PANEL: Color32 = Color32::from_rgb(26, 27, 34);
pub const PANEL_SOFT: Color32 = Color32::from_rgb(32, 34, 42);
pub const RAIL: Color32 = Color32::from_rgb(15, 16, 20);
pub const TEXT: Color32 = Color32::from_rgb(232, 233, 240);
pub const TEXT_DIM: Color32 = Color32::from_rgb(148, 152, 166);
pub const ACCENT: Color32 = Color32::from_rgb(124, 92, 255);
pub const ACCENT_SOFT: Color32 = Color32::from_rgba_premultiplied(124, 92, 255, 42);
pub const DANGER: Color32 = Color32::from_rgb(235, 92, 112);
pub const OK: Color32 = Color32::from_rgb(86, 200, 148);
pub const SPEAKING: Color32 = Color32::from_rgb(94, 214, 168);

pub struct Preset {
    pub key: &'static str,
    pub name: &'static str,
    pub top: [u8; 3],
    pub bottom: [u8; 3],
    pub glow: [u8; 3],
}

pub const PRESETS: &[Preset] = &[
    Preset { key: "deep", name: "深空", top: [24, 25, 34], bottom: [13, 14, 19], glow: [92, 76, 196] },
    Preset { key: "aurora", name: "极光", top: [22, 46, 51], bottom: [14, 18, 28], glow: [64, 214, 186] },
    Preset { key: "dusk", name: "暮色", top: [49, 30, 48], bottom: [17, 16, 26], glow: [214, 106, 172] },
    Preset { key: "ember", name: "余烬", top: [53, 30, 27], bottom: [18, 15, 18], glow: [240, 138, 92] },
    Preset { key: "ocean", name: "深海", top: [20, 36, 62], bottom: [12, 16, 28], glow: [80, 148, 240] },
    Preset { key: "forest", name: "森林", top: [24, 42, 32], bottom: [13, 19, 18], glow: [104, 200, 130] },
    Preset { key: "mono", name: "石墨", top: [38, 39, 44], bottom: [17, 18, 21], glow: [140, 142, 154] },
];

pub fn preset(key: &str) -> &'static Preset {
    PRESETS
        .iter()
        .find(|preset| preset.key == key)
        .unwrap_or(&PRESETS[0])
}

pub fn color(rgb: [u8; 3], alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], alpha)
}

pub fn install_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals.dark_mode = true;
    style.visuals.panel_fill = Color32::TRANSPARENT;
    style.visuals.window_fill = PANEL;
    style.visuals.window_stroke = Stroke::new(1.0, Color32::from_rgb(48, 50, 62));
    style.visuals.extreme_bg_color = Color32::from_rgb(21, 22, 28);
    style.visuals.faint_bg_color = Color32::from_rgb(32, 34, 42);
    style.visuals.code_bg_color = Color32::from_rgb(24, 25, 32);
    style.visuals.widgets.noninteractive.bg_fill = PANEL_SOFT;
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(43, 45, 56);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 40, 50);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(54, 56, 70);
    style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(48, 50, 62);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    style.visuals.widgets.active.bg_fill = ACCENT;
    style.visuals.widgets.active.weak_bg_fill = ACCENT;
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    style.visuals.selection.bg_fill = ACCENT;
    style.visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    style.visuals.hyperlink_color = ACCENT;
    style.visuals.window_corner_radius = CornerRadius::same(14);
    style.visuals.menu_corner_radius = CornerRadius::same(12);
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 7.0);
    style.spacing.scroll.floating = true;
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.floating_width = 4.0;
    style.spacing.scroll.floating_allocated_width = 3.0;
    style.spacing.scroll.bar_inner_margin = 2.0;
    style.spacing.scroll.bar_outer_margin = 2.0;
    style.spacing.window_margin = egui::Margin::same(14);
    style.text_styles.insert(
        egui::TextStyle::Heading,
        egui::FontId::new(22.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Body,
        egui::FontId::new(14.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        egui::FontId::new(14.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
    );
    ctx.set_style(style);
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        (r"C:\Windows\Fonts\msyh.ttc", 0u32),
        (r"C:\Windows\Fonts\msyhbd.ttc", 0u32),
        (r"C:\Windows\Fonts\simhei.ttf", 0u32),
        (r"C:\Windows\Fonts\Deng.ttf", 0u32),
    ];
    for (path, index) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut data = egui::FontData::from_owned(bytes);
            data.index = index;
            fonts
                .font_data
                .insert("cjk".to_string(), std::sync::Arc::new(data));
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                family.insert(0, "cjk".to_string());
            }
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                family.push("cjk".to_string());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}

/// 每个 viewport 有独立的 Context，字体只需安装一次。
pub fn ensure_fonts(ctx: &egui::Context) {
    let id = egui::Id::new("ovo-fonts-installed");
    if ctx.data(|data| data.get_temp::<bool>(id).unwrap_or(false)) {
        return;
    }
    install_fonts(ctx);
    ctx.data_mut(|data| data.insert_temp(id, true));
}

pub fn ensure_style(ctx: &egui::Context) {
    let id = egui::Id::new("ovo-style-installed");
    if ctx.data(|data| data.get_temp::<bool>(id).unwrap_or(false)) {
        return;
    }
    install_style(ctx);
    ctx.data_mut(|data| data.insert_temp(id, true));
}

pub fn card_frame() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(30, 32, 40, 235))
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0, Color32::from_rgb(45, 47, 58)))
        .inner_margin(egui::Margin::same(16))
}

pub fn soft_frame() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(38, 40, 50, 220))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
}

pub fn paint_window_background(
    ctx: &egui::Context,
    settings: &Settings,
    background: Option<&egui::TextureHandle>,
) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    let preset = preset(&settings.background_key);
    if let Some(texture) = background {
        let size = texture.size_vec2();
        let scale = (screen.width() / size.x).max(screen.height() / size.y);
        let draw = Vec2::new(size.x * scale, size.y * scale);
        let rect = egui::Rect::from_center_size(screen.center(), draw);
        painter.image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::from_white_alpha(230),
        );
        painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(8, 9, 13, 150));
    } else {
        let top = color(preset.top, 255);
        let bottom = color(preset.bottom, 255);
        let mut mesh = egui::Mesh::default();
        let strips = 48;
        for index in 0..=strips {
            let t = index as f32 / strips as f32;
            let y = screen.top() + screen.height() * t;
            let color = top.lerp_to_gamma(bottom, t);
            mesh.colored_vertex(egui::pos2(screen.left(), y), color);
            mesh.colored_vertex(egui::pos2(screen.right(), y), color);
            if index < strips {
                let base = index * 2;
                mesh.add_triangle(base, base + 1, base + 3);
                mesh.add_triangle(base, base + 3, base + 2);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
    }

    // 柔和光晕
    let glow = Color32::from_rgba_unmultiplied(preset.glow[0], preset.glow[1], preset.glow[2], 26);
    painter.circle_filled(
        egui::pos2(screen.left() + screen.width() * 0.22, screen.top() + 120.0),
        260.0,
        glow,
    );
    painter.circle_filled(
        egui::pos2(screen.right() - 90.0, screen.bottom() - 40.0),
        230.0,
        Color32::from_rgba_unmultiplied(preset.glow[0], preset.glow[1], preset.glow[2], 18),
    );
}

pub fn gradient_bar(ui: &mut Ui, rect: egui::Rect, from: Color32, to: Color32, radius: u8) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), from);
    mesh.colored_vertex(rect.right_top(), from);
    mesh.colored_vertex(rect.right_bottom(), to);
    mesh.colored_vertex(rect.left_bottom(), to);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
    let _ = radius;
}

pub fn rounded_image(
    ui: &mut Ui,
    texture: Option<&egui::TextureHandle>,
    size: f32,
    fallback_color: Color32,
    fallback_text: &str,
    round: u8,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(round), fallback_color);
    if let Some(texture) = texture {
        egui::Image::new((texture.id(), Vec2::splat(size)))
            .corner_radius(CornerRadius::same(round))
            .fit_to_exact_size(Vec2::splat(size))
            .paint_at(ui, rect);
    } else if !fallback_text.is_empty() {
        let letter = fallback_text.chars().next().unwrap_or('?').to_string();
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            letter,
            egui::FontId::proportional(size * 0.42),
            Color32::WHITE,
        );
    }
    response
}

pub fn draw_image(ui: &mut Ui, rect: egui::Rect, texture: &egui::TextureHandle, round: u8) {
    ui.painter()
        .rect_filled(rect, CornerRadius::same(round), PANEL_SOFT);
    egui::Image::new((texture.id(), rect.size()))
        .corner_radius(CornerRadius::same(round))
        .fit_to_exact_size(rect.size())
        .paint_at(ui, rect);
}

pub fn switch(ui: &mut Ui, value: &mut bool) -> Response {
    let desired = Vec2::new(42.0, 24.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(response.id, *value);
    let track = if *value {
        ACCENT
    } else {
        Color32::from_rgb(64, 66, 80)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(12), track);
    let radius = 9.0;
    let center_x = rect.left() + 12.0 + (rect.width() - 24.0) * t;
    ui.painter().circle_filled(
        egui::pos2(center_x, rect.center().y),
        radius,
        if *value {
            Color32::WHITE
        } else {
            Color32::from_rgb(190, 193, 205)
        },
    );
    response
}

pub fn toggle_row(ui: &mut Ui, title: &str, desc: &str, value: &mut bool) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(title).color(TEXT).size(14.0));
            if !desc.is_empty() {
                ui.label(egui::RichText::new(desc).color(TEXT_DIM).size(12.0));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            switch(ui, value);
        });
    });
}

pub fn primary_button(text: &str, enabled: bool) -> egui::Button<'_> {
    let mut button = egui::Button::new(
        egui::RichText::new(text)
            .color(if enabled { Color32::WHITE } else { Color32::from_gray(150) })
            .size(14.0),
    )
    .corner_radius(CornerRadius::same(10))
    .min_size(Vec2::new(0.0, 38.0));
    button = if enabled {
        button.fill(ACCENT)
    } else {
        button.fill(Color32::from_rgb(52, 54, 66))
    };
    button
}

pub fn ghost_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(TEXT).size(14.0))
        .corner_radius(CornerRadius::same(10))
        .fill(Color32::from_rgb(44, 46, 58))
        .min_size(Vec2::new(0.0, 34.0))
}

pub fn pill(text: &str, color: Color32) -> egui::RichText {
    egui::RichText::new(text).color(color).size(11.0)
}

