use std::sync::{Arc, Mutex};

use crossbeam_channel::Sender;
use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Response, RichText, Sense, Stroke,
    TextureHandle, Ui, Vec2, ViewportCommand,
};

use crate::app::{App, AuthMode, OverlayData};
use crate::events::{AppEvent, UiAction};
use crate::images::{ImageJob, ImageStore};
use crate::theme;
use crate::ui_main::draw_gear;

impl App {
    pub fn request_close(&mut self, ctx: &egui::Context) {
        if self.settings.close_to_tray && self.tray.is_some() {
            self.hide_to_tray(ctx);
        } else {
            self.begin_exit(ctx);
        }
    }

    pub fn draw_titlebar(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 40.0), Sense::click_and_drag());
        let button_width = 44.0;
        let buttons_rect = Rect::from_min_max(
            Pos2::new(rect.right() - button_width * 3.0, rect.top()),
            rect.max,
        );
        let search_rect = Rect::from_min_max(
            Pos2::new(
                rect.right() - button_width * 3.0 - 264.0,
                rect.center().y - 14.0,
            ),
            Pos2::new(
                rect.right() - button_width * 3.0 - 12.0,
                rect.center().y + 14.0,
            ),
        );
        let show_bar = self.session.authenticated && rect.width() > 760.0;
        let capsule_width = if self.session.is_in_channel { 104.0 } else { 72.0 };
        let capsule = Rect::from_min_size(
            Pos2::new(rect.left() + 132.0, rect.center().y - 14.0),
            Vec2::new(capsule_width, 28.0),
        );
        let avatar_rect = Rect::from_min_size(
            Pos2::new(capsule.right() + 10.0, rect.center().y - 15.0),
            Vec2::splat(30.0),
        );
        let drag_pointer = ctx.pointer_latest_pos().unwrap_or(Pos2::ZERO);
        let over_control = buttons_rect.contains(drag_pointer)
            || (show_bar
                && (search_rect.contains(drag_pointer)
                    || capsule.contains(drag_pointer)
                    || avatar_rect.contains(drag_pointer)));
        if response.drag_started() && !over_control {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if response.double_clicked() && !over_control {
            let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
        let painter = ui.painter_at(rect);
        painter.text(
            Pos2::new(rect.left() + 20.0, rect.center().y),
            Align2::LEFT_CENTER,
            "OVO",
            FontId::proportional(19.0),
            theme::ACCENT,
        );
        painter.text(
            Pos2::new(rect.left() + 66.0, rect.center().y + 1.0),
            Align2::LEFT_CENTER,
            "语音房间",
            FontId::proportional(12.0),
            theme::TEXT_DIM,
        );

        // 标题栏右侧的房间号搜索
        if show_bar {
            let query = self.search.trim().to_string();
            let current = self.session.current_guild_id.clone();
            let matches: Vec<crate::session::GuildItem> = if query.is_empty() {
                Vec::new()
            } else {
                let lower = query.to_lowercase();
                self.session
                    .guilds
                    .iter()
                    .filter(|guild| current.as_deref() != Some(guild.id.as_str()))
                    .filter(|guild| {
                        guild.code.contains(&query) || guild.name.to_lowercase().contains(&lower)
                    })
                    .take(6)
                    .cloned()
                    .collect()
            };
            let textures: Vec<_> = matches
                .iter()
                .map(|guild| self.header_texture(ctx, &guild.id, &guild.header, guild.header_version))
                .collect();
            ui.painter().rect_filled(
                search_rect,
                CornerRadius::same(9),
                Color32::from_rgb(29, 31, 40),
            );
            ui.painter().rect_stroke(
                search_rect,
                CornerRadius::same(9),
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 26)),
                egui::StrokeKind::Inside,
            );
            let input = ui.put(
                search_rect.shrink2(Vec2::new(10.0, 2.0)),
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("输入 6 位房间号")
                    .desired_width(search_rect.width())
                    .vertical_align(egui::Align::Center)
                    .frame(false)
                    .text_color(theme::TEXT),
            );

            let mut chosen: Option<String> = None;
            let mut enter_code: Option<String> = None;
            if input.has_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Some(first) = matches.first() {
                    chosen = Some(first.id.clone());
                } else if query.len() >= 6 {
                    enter_code = Some(query.clone());
                }
            }

            if !matches.is_empty() {
                let anchor = Pos2::new(search_rect.left(), search_rect.bottom() + 6.0);
                egui::Area::new(egui::Id::new("ovo-room-search"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(anchor)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(24, 25, 33, 250))
                            .corner_radius(CornerRadius::same(12))
                            .stroke(Stroke::new(1.0, Color32::from_rgb(54, 56, 70)))
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_width(300.0);
                                for (index, guild) in matches.iter().enumerate() {
                                    let (row, row_response) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), 48.0),
                                        Sense::click(),
                                    );
                                    if row_response.hovered() {
                                        ui.painter().rect_filled(
                                            row,
                                            CornerRadius::same(8),
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                                        );
                                    }
                                    let thumb = Rect::from_min_size(
                                        Pos2::new(row.left() + 8.0, row.top() + 7.0),
                                        Vec2::new(50.0, 34.0),
                                    );
                                    ui.painter().rect_filled(
                                        thumb,
                                        CornerRadius::same(7),
                                        Color32::from_rgb(42, 44, 56),
                                    );
                                    if let Some(texture) = &textures[index] {
                                        egui::Image::new((texture.id(), thumb.size()))
                                            .corner_radius(CornerRadius::same(7))
                                            .fit_to_exact_size(thumb.size())
                                            .paint_at(ui, thumb);
                                    }
                                    ui.painter().text(
                                        Pos2::new(thumb.right() + 10.0, row.top() + 16.0),
                                        Align2::LEFT_CENTER,
                                        &guild.name,
                                        FontId::proportional(13.0),
                                        theme::TEXT,
                                    );
                                    ui.painter().text(
                                        Pos2::new(thumb.right() + 10.0, row.top() + 32.0),
                                        Align2::LEFT_CENTER,
                                        format!("房间号 {}", guild.code),
                                        FontId::proportional(10.0),
                                        theme::TEXT_DIM,
                                    );
                                    if row_response.clicked() {
                                        chosen = Some(guild.id.clone());
                                    }
                                }
                            });
                    });
            }
            if let Some(id) = chosen {
                self.search.clear();
                self.join_guild(&id);
            } else if let Some(code) = enter_code {
                self.search.clear();
                self.join_by_code(&code, None);
            }
        }

        // 标题栏胶囊（麦克风 / 耳机 / 退出频道）与自己的头像
        if show_bar {
            let painter = ui.painter().clone();
            painter.rect_filled(capsule, CornerRadius::same(14), Color32::from_rgb(23, 25, 33));
            painter.rect_stroke(
                capsule,
                CornerRadius::same(14),
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(86, 112, 224, 150)),
                egui::StrokeKind::Inside,
            );
            let mic_rect = Rect::from_center_size(
                Pos2::new(capsule.left() + 18.0, capsule.center().y),
                Vec2::splat(26.0),
            );
            let headset_rect = Rect::from_center_size(
                Pos2::new(capsule.left() + 50.0, capsule.center().y),
                Vec2::splat(26.0),
            );
            let mic_response = ui.interact(mic_rect, Id::new("title-mic"), Sense::click());
            if mic_response.hovered() {
                painter.rect_filled(
                    mic_rect,
                    CornerRadius::same(9),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                );
            }
            mic_icon(
                ui,
                mic_rect,
                self.session.is_muted,
                if self.session.is_muted {
                    theme::DANGER
                } else {
                    theme::TEXT_DIM
                },
            );
            if mic_response.clicked() {
                self.toggle_mute();
            }
            let headset_response =
                ui.interact(headset_rect, Id::new("title-headset"), Sense::click());
            if headset_response.hovered() {
                painter.rect_filled(
                    headset_rect,
                    CornerRadius::same(9),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                );
            }
            headset_icon(
                ui,
                headset_rect,
                self.session.is_receive_muted,
                if self.session.is_receive_muted {
                    theme::DANGER
                } else {
                    theme::TEXT_DIM
                },
            );
            if headset_response.clicked() {
                self.toggle_deafen();
            }
            if self.session.is_in_channel {
                let exit_rect = Rect::from_center_size(
                    Pos2::new(capsule.left() + 82.0, capsule.center().y),
                    Vec2::splat(26.0),
                );
                let exit_response = ui.interact(exit_rect, Id::new("title-leave"), Sense::click());
                if exit_response.hovered() {
                    painter.rect_filled(
                        exit_rect,
                        CornerRadius::same(9),
                        Color32::from_rgba_unmultiplied(235, 92, 112, 40),
                    );
                }
                draw_exit_icon(&painter, exit_rect.center(), theme::DANGER);
                if exit_response.clicked() {
                    self.leave_channel();
                }
            }

            let my_id = self.session.my_id.clone();
            let my_avatar = self.session.my_avatar.clone();
            let my_name = self.session.my_name.clone();
            let texture = self.avatar_texture(ctx, &my_id, &my_avatar);
            draw_avatar_rect(ui, avatar_rect, texture.as_ref(), &my_name, 15, false, false);
            let dot = Pos2::new(avatar_rect.right() - 2.0, avatar_rect.bottom() - 2.0);
            ui.painter().circle_filled(dot, 5.0, Color32::from_rgb(21, 23, 30));
            ui.painter()
                .circle_filled(dot, 3.6, Color32::from_rgb(74, 210, 128));
            let avatar_response = ui.interact(avatar_rect, Id::new("title-avatar"), Sense::click());
            if avatar_response.hovered() {
                ui.painter().circle_stroke(
                    avatar_rect.center(),
                    avatar_rect.width() / 2.0 + 2.0,
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 46)),
                );
            }
            if avatar_response.clicked() {
                self.own_menu_open = !self.own_menu_open;
                self.own_menu_pos =
                    Pos2::new(avatar_rect.right() + 8.0, avatar_rect.bottom() + 4.0);
            }
            if avatar_response.secondary_clicked() {
                self.own_menu_open = true;
                self.own_menu_pos = ui
                    .input(|input| input.pointer.interact_pos())
                    .unwrap_or_else(|| {
                        Pos2::new(avatar_rect.right() + 8.0, avatar_rect.bottom() + 4.0)
                    });
            }
        }

        // 右侧窗口按钮
        let button_rects = [
            Rect::from_min_max(
                Pos2::new(rect.right() - button_width * 3.0, rect.top() + 6.0),
                Pos2::new(rect.right() - button_width * 2.0 - 4.0, rect.bottom() - 6.0),
            ),
            Rect::from_min_max(
                Pos2::new(rect.right() - button_width * 2.0, rect.top() + 6.0),
                Pos2::new(rect.right() - button_width - 4.0, rect.bottom() - 6.0),
            ),
            Rect::from_min_max(
                Pos2::new(rect.right() - button_width, rect.top() + 6.0),
                Pos2::new(rect.right() - 6.0, rect.bottom() - 6.0),
            ),
        ];
        let icons = ["min", "max", "close"];
        for (index, button) in button_rects.iter().enumerate() {
            let id = ui.id().with(("titlebar-btn", index));
            let response = ui.interact(*button, id, Sense::click());
            let hovered = response.hovered();
            if hovered {
                let fill = if index == 2 {
                    Color32::from_rgb(196, 62, 78)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 20)
                };
                ui.painter().rect_filled(*button, CornerRadius::same(7), fill);
            }
            let color = Color32::from_rgb(210, 212, 222);
            let center = button.center();
            match icons[index] {
                "min" => {
                    ui.painter().line_segment(
                        [
                            Pos2::new(center.x - 5.0, center.y + 3.0),
                            Pos2::new(center.x + 5.0, center.y + 3.0),
                        ],
                        Stroke::new(1.4, color),
                    );
                }
                "max" => {
                    ui.painter().rect_stroke(
                        Rect::from_center_size(center, Vec2::splat(9.0)),
                        CornerRadius::same(2),
                        Stroke::new(1.2, color),
                        egui::StrokeKind::Inside,
                    );
                }
                _ => {
                    ui.painter().line_segment(
                        [
                            Pos2::new(center.x - 5.0, center.y - 5.0),
                            Pos2::new(center.x + 5.0, center.y + 5.0),
                        ],
                        Stroke::new(1.4, color),
                    );
                    ui.painter().line_segment(
                        [
                            Pos2::new(center.x + 5.0, center.y - 5.0),
                            Pos2::new(center.x - 5.0, center.y + 5.0),
                        ],
                        Stroke::new(1.4, color),
                    );
                }
            }
            if response.clicked() {
                match index {
                    0 => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                    1 => {
                        let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                    }
                    _ => self.request_close(ctx),
                }
            }
        }
    }

    pub fn draw_login(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let area = ui.available_rect_before_wrap();
        let card_size = Vec2::new(400.0, if self.auth.mode == AuthMode::Register { 680.0 } else { 560.0 });
        let card_rect = Rect::from_center_size(area.center(), card_size);
        ui.painter()
            .rect_filled(card_rect, CornerRadius::same(22), Color32::from_rgba_unmultiplied(24, 25, 32, 242));
        ui.painter().rect_stroke(
            card_rect,
            CornerRadius::same(22),
            Stroke::new(1.0, Color32::from_rgb(50, 52, 64)),
            egui::StrokeKind::Inside,
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(card_rect.shrink(34.0))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let ui = &mut child;

        ui.add_space(4.0);
        ui.vertical_centered(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(58.0), Sense::hover());
            // 顶部品牌图标：复用 assets/ovo-256.png，圆形裁剪，尺寸与原「O」标一致
            let texture = self.auth.brand_logo.get_or_insert_with(|| {
                let image = image::load_from_memory(include_bytes!("../assets/ovo-256.png"))
                    .expect("内嵌品牌图标无效");
                let rgba = image.to_rgba8();
                let (width, height) = rgba.dimensions();
                let color = egui::ColorImage::from_rgba_unmultiplied(
                    [width as usize, height as usize],
                    rgba.as_raw(),
                );
                ctx.load_texture("ovo-brand-logo", color, egui::TextureOptions::LINEAR)
            });
            egui::Image::new((texture.id(), rect.size()))
                .corner_radius(CornerRadius::same(29))
                .fit_to_exact_size(rect.size())
                .paint_at(ui, rect);
            ui.add_space(10.0);
            ui.label(RichText::new("OVO").size(28.0).strong().color(theme::TEXT));
            ui.label(
                RichText::new("登录后开始语音")
                    .size(12.0)
                    .color(theme::TEXT_DIM),
            );
        });
        ui.add_space(18.0);

        // 登录 / 注册切换
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 8.0) / 2.0;
            for (mode, label) in [(AuthMode::Login, "登录"), (AuthMode::Register, "注册")] {
                let selected = self.auth.mode == mode;
                let button = egui::Button::new(
                    RichText::new(label)
                        .color(if selected { Color32::WHITE } else { theme::TEXT_DIM })
                        .size(14.0),
                )
                .corner_radius(CornerRadius::same(10))
                .fill(if selected {
                    theme::ACCENT
                } else {
                    Color32::from_rgb(34, 36, 45)
                })
                .min_size(Vec2::new(width, 34.0));
                if ui.add(button).clicked() {
                    self.auth.mode = mode;
                    self.auth.error.clear();
                }
            }
        });
        ui.add_space(14.0);

        if self.connecting {
            ui.vertical_centered(|ui| {
                ui.add_space(20.0);
                ui.spinner();
                ui.add_space(8.0);
                ui.label(
                    RichText::new(if self.session.authenticated {
                        "正在登录…"
                    } else {
                        "正在连接服务器…"
                    })
                    .color(theme::TEXT_DIM),
                );
                ui.add_space(18.0);
                if ui.add(theme::ghost_button("取消")).clicked() {
                    if let Some(sig) = self.sig.take() {
                        // 主动取消：代次自增，丢弃这条连接的断开事件
                        self.sig_generation += 1;
                        sig.close();
                    }
                    self.connecting = false;
                    self.auth.busy = false;
                    self.stop_media();
                    self.session.connected = false;
                    self.session.authenticated = false;
                    self.session.status = "未连接".to_string();
                }
            });
            return;
        }

        login_field(ui, "账号", &mut self.auth.username, false);
        ui.add_space(8.0);
        login_field(ui, "密码", &mut self.auth.password, true);
        if self.auth.mode == AuthMode::Register {
            ui.add_space(8.0);
            login_field(ui, "昵称（可选）", &mut self.auth.nickname, false);
            ui.add_space(8.0);
            self.register_avatar_row(ui, ctx);
        }
        ui.add_space(12.0);
        if !self.auth.error.is_empty() {
            ui.label(
                RichText::new(&self.auth.error)
                    .color(theme::DANGER)
                    .size(12.0),
            );
        }
        ui.add_space(4.0);
        theme::toggle_row(
            ui,
            "自动登录",
            "启动时使用已保存的登录状态",
            &mut self.settings.auto_login_enabled,
        );
        ui.add_space(10.0);
        let label = if self.auth.mode == AuthMode::Login {
            "登录"
        } else {
            "创建账号"
        };
        if ui
            .add_sized(
                [ui.available_width(), 42.0],
                theme::primary_button(label, true),
            )
            .clicked()
        {
            self.login();
        }
        ui.add_space(10.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(format!("客户端 v{}", env!("CARGO_PKG_VERSION")))
                    .size(11.0)
                    .color(Color32::from_rgb(110, 113, 126)),
            );
        });

        // 右下角设置入口：直接编辑自建服务器地址
        let gear_rect = Rect::from_center_size(
            Pos2::new(card_rect.right() - 30.0, card_rect.bottom() - 30.0),
            Vec2::splat(30.0),
        );
        let gear = ui
            .interact(gear_rect, Id::new("login-server-settings"), Sense::click())
            .on_hover_text("服务器设置");
        let painter = ui.painter().with_clip_rect(card_rect);
        if gear.hovered() {
            painter.rect_filled(
                gear_rect,
                CornerRadius::same(9),
                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
            );
        }
        draw_gear(&painter, gear_rect.center(), theme::TEXT_DIM);
        if gear.clicked() {
            self.server_dialog = Some((self.settings.custom_server_url.clone(), String::new()));
        }
    }

    /// 注册页头像选择行：圆形预览 + 选择/移除按钮
    fn register_avatar_row(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            let (avatar_rect, _) = ui.allocate_exact_size(Vec2::splat(54.0), Sense::hover());
            let texture = self.register_avatar_texture(ctx);
            ui.painter().circle_filled(
                avatar_rect.center(),
                27.0,
                Color32::from_rgb(40, 42, 54),
            );
            if let Some(texture) = texture {
                egui::Image::new((texture.id(), avatar_rect.size()))
                    .corner_radius(CornerRadius::same(27))
                    .fit_to_exact_size(avatar_rect.size())
                    .paint_at(ui, avatar_rect);
            } else {
                ui.painter().text(
                    avatar_rect.center(),
                    Align2::CENTER_CENTER,
                    "头像",
                    FontId::proportional(11.0),
                    theme::TEXT_DIM,
                );
            }
            ui.add_space(10.0);
            ui.vertical(|ui| {
                let label = if self.auth.avatar_path.is_some() {
                    "更换头像"
                } else {
                    "选择头像"
                };
                if ui.add(theme::ghost_button(label)).clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("图片", &["png", "jpg", "jpeg"])
                        .pick_file()
                    {
                        self.auth.avatar_path = Some(path.display().to_string());
                        self.auth.avatar_preview = None;
                    }
                }
                if self.auth.avatar_path.is_some()
                    && ui.add(theme::ghost_button("移除")).clicked()
                {
                    self.auth.avatar_path = None;
                    self.auth.avatar_preview = None;
                }
                ui.label(
                    RichText::new("PNG/JPG，自动压缩为 60×60")
                        .size(10.5)
                        .color(theme::TEXT_DIM),
                );
            });
        });
    }

    /// 本地头像预览纹理（按路径缓存，避免每帧解码）
    fn register_avatar_texture(&mut self, ctx: &egui::Context) -> Option<TextureHandle> {
        let path = self.auth.avatar_path.clone()?;
        if let Some((cached, texture)) = &self.auth.avatar_preview {
            if cached == &path {
                return Some(texture.clone());
            }
        }
        let image = image::open(&path).ok()?;
        let (width, height) = (image.width(), image.height());
        if width == 0 || height == 0 {
            return None;
        }
        let side = width.min(height);
        let cropped = image
            .crop_imm((width - side) / 2, (height - side) / 2, side, side)
            .resize_exact(108, 108, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        let color = egui::ColorImage::from_rgba_unmultiplied([108, 108], cropped.as_raw());
        let texture = ctx.load_texture("register-avatar", color, egui::TextureOptions::LINEAR);
        self.auth.avatar_preview = Some((path, texture.clone()));
        Some(texture)
    }
}

fn login_field(ui: &mut Ui, hint: &str, value: &mut String, password: bool) {
    egui::Frame::new()
        .fill(Color32::from_rgb(32, 34, 43))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.add_sized(
                [ui.available_width(), 22.0],
                egui::TextEdit::singleline(value)
                    .hint_text(hint)
                    .password(password)
                    .frame(false)
                    .desired_width(f32::INFINITY)
                    .text_color(theme::TEXT),
            );
        });
}

pub fn draw_avatar_rect(
    ui: &Ui,
    rect: Rect,
    texture: Option<&TextureHandle>,
    fallback: &str,
    round: u8,
    speaking: bool,
    muted: bool,
) {
    let round = CornerRadius::same(round);
    ui.painter()
        .rect_filled(rect, round, Color32::from_rgb(58, 60, 74));
    if let Some(texture) = texture {
        egui::Image::new((texture.id(), rect.size()))
            .corner_radius(round)
            .fit_to_exact_size(rect.size())
            .paint_at(ui, rect);
    } else if !fallback.is_empty() {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            fallback.chars().next().unwrap_or('?').to_string(),
            FontId::proportional(rect.width() * 0.4),
            Color32::WHITE,
        );
    }
    if speaking {
        ui.painter().circle_stroke(
            rect.center(),
            rect.width() / 2.0 + 4.0,
            Stroke::new(2.0, theme::SPEAKING),
        );
        ui.painter().circle_stroke(
            rect.center(),
            rect.width() / 2.0 + 7.0,
            Stroke::new(3.0, Color32::from_rgba_unmultiplied(94, 214, 168, 40)),
        );
    }
    if muted {
        let painter = ui.painter();
        painter.circle_filled(
            Pos2::new(rect.right() - 4.0, rect.bottom() - 4.0),
            8.0,
            Color32::from_rgb(28, 29, 36),
        );
        painter.line_segment(
            [
                Pos2::new(rect.right() - 8.0, rect.bottom() - 4.0),
                Pos2::new(rect.right() - 1.0, rect.bottom() - 11.0),
            ],
            Stroke::new(1.6, theme::DANGER),
        );
    }
}

pub fn draw_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start: f32,
    end: f32,
    stroke: Stroke,
) {
    let steps = 24;
    let mut previous = Pos2::new(
        center.x + radius * start.cos(),
        center.y + radius * start.sin(),
    );
    for index in 1..=steps {
        let angle = start + (end - start) * index as f32 / steps as f32;
        let point = Pos2::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        );
        painter.line_segment([previous, point], stroke);
        previous = point;
    }
}

pub fn mic_icon(ui: &Ui, rect: Rect, muted: bool, color: Color32) {
    let painter = ui.painter();
    let center = rect.center();
    // 依据控件高度缩放图标，保证在标题栏胶囊内约 16~18px 且留有内边距
    let s = (rect.height() / 26.0).clamp(0.4, 1.0) * 0.72;
    let width = (1.5 * s).max(1.0);
    let body = Rect::from_center_size(
        Pos2::new(center.x, center.y - 2.0 * s),
        Vec2::new(7.0 * s, 11.0 * s),
    );
    painter.rect_stroke(
        body,
        CornerRadius::same((4.0 * s).round().max(1.0) as u8),
        Stroke::new(width, color),
        egui::StrokeKind::Inside,
    );
    draw_arc(
        painter,
        Pos2::new(center.x, center.y + s),
        8.0 * s,
        0.15,
        std::f32::consts::PI - 0.15,
        Stroke::new(width, color),
    );
    painter.line_segment(
        [
            Pos2::new(center.x, center.y + 9.0 * s),
            Pos2::new(center.x, center.y + 12.0 * s),
        ],
        Stroke::new(width, color),
    );
    painter.line_segment(
        [
            Pos2::new(center.x - 5.0 * s, center.y + 12.0 * s),
            Pos2::new(center.x + 5.0 * s, center.y + 12.0 * s),
        ],
        Stroke::new(width, color),
    );
    if muted {
        painter.line_segment(
            [
                Pos2::new(center.x - 9.0 * s, center.y - 10.0 * s),
                Pos2::new(center.x + 9.0 * s, center.y + 10.0 * s),
            ],
            Stroke::new(2.0 * s, theme::DANGER),
        );
    }
}

pub fn headset_icon(ui: &Ui, rect: Rect, muted: bool, color: Color32) {
    let painter = ui.painter();
    let center = rect.center();
    let s = (rect.height() / 26.0).clamp(0.4, 1.0) * 0.72;
    let width = (1.6 * s).max(1.0);
    draw_arc(
        painter,
        Pos2::new(center.x, center.y + 2.0 * s),
        10.0 * s,
        std::f32::consts::PI + 0.25,
        std::f32::consts::TAU - 0.25,
        Stroke::new(width, color),
    );
    let left = Rect::from_center_size(
        Pos2::new(center.x - 10.0 * s, center.y + 4.0 * s),
        Vec2::new(4.0 * s, 9.0 * s),
    );
    let right = Rect::from_center_size(
        Pos2::new(center.x + 10.0 * s, center.y + 4.0 * s),
        Vec2::new(4.0 * s, 9.0 * s),
    );
    painter.rect_filled(left, CornerRadius::same((2.0 * s).round().max(1.0) as u8), color);
    painter.rect_filled(right, CornerRadius::same((2.0 * s).round().max(1.0) as u8), color);
    if muted {
        painter.line_segment(
            [
                Pos2::new(center.x - 9.0 * s, center.y - 10.0 * s),
                Pos2::new(center.x + 9.0 * s, center.y + 10.0 * s),
            ],
            Stroke::new(2.0 * s, theme::DANGER),
        );
    }
}

pub fn draw_overlay(
    ctx: &egui::Context,
    data: &Arc<Mutex<OverlayData>>,
    images: &Arc<Mutex<ImageStore>>,
    jobs: &Sender<ImageJob>,
) {
    theme::ensure_style(ctx);
    theme::ensure_fonts(ctx);
    let data = data.lock().unwrap().clone();
    // 窗口常驻：先把所有成员头像纹理预热好，避免说话时才加载造成黑闪
    let textures: Vec<Option<TextureHandle>> = {
        let mut store = images.lock().unwrap();
        data.members
            .iter()
            .map(|member| store.texture_for(ctx, &member.id, &member.avatar_url, jobs))
            .collect()
    };
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(Color32::TRANSPARENT))
        .show(ctx, |ui| {
            let screen = ui.max_rect();
            // 「仅在说话时显示」开启时只绘制正在说话的人；关闭时常显频道内全部成员。
            let visible = |member: &crate::app::OverlayMember| {
                !data.speaking_only || member.speaking
            };
            let visible_count = data.members.iter().filter(|member| visible(member)).count();
            if visible_count == 0 {
                // 窗口保留在后台，内容完全隐藏；不主动刷新，等主界面数据变化时再来绘制
                return;
            }
            let opacity = data.opacity.clamp(0.35, 1.0);
            // 每行：圆形头像在左、昵称在右；整组纵向排列于屏幕左侧，垂直居中
            let size = 50.0;
            let row_gap = 8.0;
            let row_h = size + row_gap;
            let start_x = screen.left() + 30.0;
            let block_h = visible_count as f32 * row_h - row_gap;
            let top = screen.center().y - block_h / 2.0;
            let mut row = 0usize;
            for (index, member) in data.members.iter().enumerate() {
                if !visible(member) {
                    continue;
                }
                let level = member.level.clamp(0.0, 1.0);
                let active = member.speaking;
                let avatar_rect = Rect::from_min_size(
                    Pos2::new(start_x, top + row as f32 * row_h),
                    Vec2::splat(size),
                );
                row += 1;
                let center = avatar_rect.center();
                if active {
                    let glow = (80.0 * level * opacity) as u8;
                    ui.painter().circle_filled(
                        center,
                        size / 2.0 + 8.0 * level,
                        Color32::from_rgba_unmultiplied(255, 190, 60, glow),
                    );
                }
                let texture = textures.get(index).and_then(|texture| texture.as_ref());
                // 悬浮窗不铺任何底块：纹理未就绪时仅画首字，保持完全透明
                if let Some(texture) = texture {
                    egui::Image::new((texture.id(), avatar_rect.size()))
                        .corner_radius(CornerRadius::same(25))
                        .fit_to_exact_size(avatar_rect.size())
                        .paint_at(ui, avatar_rect);
                } else if !member.name.is_empty() {
                    ui.painter().text(
                        center,
                        Align2::CENTER_CENTER,
                        member.name.chars().next().unwrap_or('?').to_string(),
                        FontId::proportional(20.0),
                        Color32::from_rgba_unmultiplied(235, 236, 245, (200.0 * opacity) as u8),
                    );
                }
                if member.muted {
                    ui.painter().line_segment(
                        [
                            Pos2::new(center.x - 13.0, center.y + 13.0),
                            Pos2::new(center.x + 13.0, center.y - 13.0),
                        ],
                        Stroke::new(2.4, Color32::from_rgba_unmultiplied(255, 96, 96, 220)),
                    );
                }
                if active {
                    // 说话高亮：金色描边，即使服务端只下发 speaking 而本地电平为 0 也保持可见
                    let strength = level.max(0.35);
                    let alpha = (230.0 * strength * opacity) as u8;
                    ui.painter().circle_stroke(
                        center,
                        size / 2.0 + 1.0,
                        Stroke::new(
                            1.5 + 3.0 * strength,
                            Color32::from_rgba_unmultiplied(255, 199, 64, alpha),
                        ),
                    );
                }
                ui.painter().text(
                    Pos2::new(avatar_rect.right() + 10.0, center.y),
                    Align2::LEFT_CENTER,
                    &member.name,
                    FontId::proportional(15.0),
                    Color32::from_rgba_unmultiplied(255, 255, 255, (235.0 * opacity) as u8),
                );
            }
        });
}

pub fn draw_toast_impl(ctx: &egui::Context, message: &str, fade: f32) {
    egui::Area::new(egui::Id::new("ovo-toast"))
        .order(egui::Order::Foreground)
        // 提示气泡显示在软件窗口正中央（水平、垂直都居中）
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(
                    30,
                    32,
                    40,
                    (fade * 240.0) as u8,
                ))
                .corner_radius(CornerRadius::same(12))
                .stroke(Stroke::new(1.0, Color32::from_rgb(60, 62, 76)))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_max_width(290.0);
                    ui.label(
                        RichText::new(message)
                            .size(12.5)
                            .color(Color32::from_rgba_unmultiplied(
                                235,
                                236,
                                244,
                                (fade * 255.0) as u8,
                            )),
                    );
                });
        });
}

pub fn context_menu(
    ctx: &egui::Context,
    id: egui::Id,
    pos: Pos2,
    items: &[(&str, bool)],
) -> Option<usize> {
    let mut clicked = None;
    let mut close = false;
    let frame = ctx.input(|input| input.time);
    let frame_id = id.with("open-frame");
    let opened_frame = ctx
        .data(|data| data.get_temp::<f64>(frame_id))
        .unwrap_or(f64::MIN);
    if opened_frame == f64::MIN {
        ctx.data_mut(|data| data.insert_temp(frame_id, frame));
    }
    let just_opened = opened_frame == frame;
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(22, 23, 30, 250))
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0, Color32::from_rgb(52, 54, 66)))
                .inner_margin(egui::Margin::same(5))
                .show(ui, |ui| {
                    ui.set_width(172.0);
                    for (index, (label, danger)) in items.iter().enumerate() {
                        let (rect, response) =
                            ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
                        if response.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(7),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                            );
                        }
                        ui.painter().text(
                            Pos2::new(rect.left() + 10.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            *label,
                            FontId::proportional(13.0),
                            if *danger { theme::DANGER } else { theme::TEXT },
                        );
                        if response.clicked() {
                            clicked = Some(index);
                            close = true;
                        }
                    }
                });
        });
    let area_rect = area.response.rect;
    let pointer = ctx.pointer_latest_pos().unwrap_or(Pos2::ZERO);
    if !just_opened
        && ctx.input(|input| input.pointer.any_click())
        && !area_rect.contains(pointer)
    {
        close = true;
    }
    if close {
        ctx.data_mut(|data| data.remove_temp::<f64>(frame_id));
        // 由调用方根据 clicked 关闭菜单
        if clicked.is_some() {
            return clicked;
        }
        return Some(usize::MAX);
    }
    clicked
}

pub fn draw_exit_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let left = center.x - 3.0;
    painter.add(egui::Shape::line(
        vec![
            Pos2::new(left - 4.0, center.y - 7.0),
            Pos2::new(left, center.y - 7.0),
            Pos2::new(left, center.y + 7.0),
            Pos2::new(left - 4.0, center.y + 7.0),
        ],
        stroke,
    ));
    painter.line_segment(
        [
            Pos2::new(left, center.y),
            Pos2::new(left + 11.0, center.y),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(left + 7.0, center.y - 4.0),
            Pos2::new(left + 11.0, center.y),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(left + 7.0, center.y + 4.0),
            Pos2::new(left + 11.0, center.y),
        ],
        stroke,
    );
}

pub fn response_button(ui: &mut Ui, rect: Rect, id: egui::Id) -> Response {
    ui.interact(rect, id, Sense::click())
}
