use std::time::Duration;

use egui::{
    Align2, Color32, CornerRadius, RichText, Stroke, Ui, Vec2,
};

use crate::app::{App, ConfirmKind, UploadKind};
use crate::theme;
use crate::ui_main::ROOM_HEADERS;

impl App {
    pub fn draw_dialogs(&mut self, ctx: &egui::Context) {
        self.dialog_create_room(ctx);
        self.dialog_password(ctx);
        self.dialog_channel(ctx);
        self.dialog_nickname(ctx);
        self.dialog_room_password(ctx);
        self.dialog_server_address(ctx);
        self.dialog_confirm(ctx);
    }

    fn dialog_server_address(&mut self, ctx: &egui::Context) {
        let Some((mut input, error)) = self.server_dialog.take() else {
            return;
        };
        let mut submit = false;
        egui::Window::new("server-unreachable")
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(panel_frame())
            .show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(
                    RichText::new("服务器地址")
                        .size(14.0)
                        .strong()
                        .color(theme::TEXT),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("留空使用内置服务器，或填写你的自建服务器地址。")
                        .size(11.5)
                        .color(theme::TEXT_DIM),
                );
                ui.add_space(10.0);
                let field = ui.add(
                    egui::TextEdit::singleline(&mut input)
                        .hint_text("ws://主机:端口/ws（留空使用内置服务器）")
                        .desired_width(f32::INFINITY),
                );
                if field.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                if !error.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&error).size(11.0).color(theme::DANGER));
                }
                ui.add_space(12.0);
                if ui
                    .add_sized(
                        [ui.available_width(), 36.0],
                        theme::primary_button("确认", true),
                    )
                    .clicked()
                {
                    submit = true;
                }
            });
        if !submit {
            self.server_dialog = Some((input, error));
            return;
        }
        match crate::settings::Settings::normalize_server_input(&input) {
            Ok(value) => {
                self.settings.custom_server_url = value;
                self.settings.apply_server();
                self.save_settings();
                self.restart_connection();
                self.toast(if self.settings.custom_server_url.is_empty() {
                    "已恢复内置服务器"
                } else {
                    "服务器地址已保存"
                });
            }
            Err(err) => {
                self.server_dialog = Some((input, err));
            }
        }
    }

    fn dialog_create_room(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.create_room.take() else {
            return;
        };
        let textures: Vec<_> = ROOM_HEADERS
            .iter()
            .map(|(key, _)| self.header_texture(ctx, "-", key, 0))
            .collect();
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new("create-room")
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(panel_frame())
            .show(ctx, |ui| {
                ui.set_width(420.0);
                dialog_title(ui, "创建房间", &mut cancel);
                ui.add_space(10.0);
                ui.label(RichText::new("房间名称").size(12.0).color(theme::TEXT_DIM));
                ui.add(
                    egui::TextEdit::singleline(&mut form.name)
                        .hint_text("给房间起个名字")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(10.0);
                ui.label(RichText::new("房间头图").size(12.0).color(theme::TEXT_DIM));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for (index, (key, name)) in ROOM_HEADERS.iter().enumerate() {
                        let size = Vec2::new(76.0, 52.0);
                        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(9), Color32::from_rgb(42, 44, 56));
                        if let Some(texture) = &textures[index] {
                            egui::Image::new((texture.id(), rect.size()))
                                .corner_radius(CornerRadius::same(9))
                                .fit_to_exact_size(rect.size())
                                .paint_at(ui, rect);
                        }
                        let selected = form.header == *key;
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(9),
                            Stroke::new(
                                if selected { 2.0 } else { 1.0 },
                                if selected {
                                    theme::ACCENT
                                } else {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 24)
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            egui::Pos2::new(rect.center().x, rect.bottom() - 6.0),
                            Align2::CENTER_BOTTOM,
                            *name,
                            egui::FontId::proportional(9.5),
                            Color32::WHITE,
                        );
                        if response.clicked() {
                            form.header = key.to_string();
                        }
                    }
                    // 自定义
                    let size = Vec2::new(76.0, 52.0);
                    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                    let selected = form.header == "custom";
                    ui.painter().rect_filled(
                        rect,
                        CornerRadius::same(9),
                        if selected {
                            theme::ACCENT_SOFT
                        } else {
                            Color32::from_rgb(42, 44, 56)
                        },
                    );
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(9),
                        Stroke::new(
                            if selected { 2.0 } else { 1.0 },
                            if selected {
                                theme::ACCENT
                            } else {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 24)
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    let label = if form.custom_path.is_some() {
                        "已选择"
                    } else {
                        "自定义"
                    };
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        label,
                        egui::FontId::proportional(11.0),
                        theme::TEXT,
                    );
                    if response.clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("图片", &["png", "jpg", "jpeg", "bmp"])
                            .pick_file()
                        {
                            form.custom_path = Some(path.display().to_string());
                            form.header = "custom".to_string();
                        }
                    }
                });
                if let Some(path) = &form.custom_path {
                    ui.label(
                        RichText::new(format!("自定义图片：{path}"))
                            .size(10.0)
                            .color(theme::TEXT_DIM),
                    );
                }
                ui.add_space(10.0);
                ui.label(
                    RichText::new("进入密码（可选，留空则所有人可进入）")
                        .size(12.0)
                        .color(theme::TEXT_DIM),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut form.password)
                        .hint_text("房间密码")
                        .desired_width(f32::INFINITY)
                        .password(true),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([110.0, 36.0], theme::ghost_button("取消"))
                        .clicked()
                    {
                        cancel = true;
                    }
                    let enabled = !form.name.trim().is_empty();
                    if ui
                        .add_sized(
                            [ui.available_width(), 36.0],
                            theme::primary_button("创建房间", enabled),
                        )
                        .clicked()
                        && enabled
                    {
                        submit = true;
                    }
                });
            });
        if cancel {
            return;
        }
        if submit {
            let header = if form.header == "custom" {
                "aurora".to_string()
            } else {
                form.header.clone()
            };
            let custom = if form.header == "custom" {
                form.custom_path.clone()
            } else {
                None
            };
            self.create_guild(
                form.name.trim(),
                &header,
                &form.password,
                custom,
            );
            return;
        }
        self.create_room = Some(form);
    }

    fn dialog_password(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.password_dialog.take() else {
            return;
        };
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new("join-password")
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(panel_frame())
            .show(ctx, |ui| {
                ui.set_width(360.0);
                dialog_title(ui, "房间需要密码", &mut cancel);
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("房间号 {}", dialog.code))
                        .size(12.0)
                        .color(theme::TEXT_DIM),
                );
                ui.add_space(8.0);
                let input = ui.add(
                    egui::TextEdit::singleline(&mut dialog.input)
                        .hint_text("请输入进入密码")
                        .password(true)
                        .desired_width(f32::INFINITY),
                );
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) && input.has_focus() {
                    submit = true;
                }
                if !dialog.error.is_empty() {
                    ui.label(RichText::new(&dialog.error).size(11.0).color(theme::DANGER));
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([100.0, 36.0], theme::ghost_button("取消"))
                        .clicked()
                    {
                        cancel = true;
                    }
                    if ui
                        .add_sized(
                            [ui.available_width(), 36.0],
                            theme::primary_button("加入", true),
                        )
                        .clicked()
                    {
                        submit = true;
                    }
                });
            });
        if cancel {
            self.session.clear_join_code();
            return;
        }
        if submit {
            if dialog.input.is_empty() {
                dialog.error = "请输入密码".to_string();
                self.password_dialog = Some(dialog);
                return;
            }
            let code = dialog.code.clone();
            let password = dialog.input.clone();
            self.join_by_code(&code, Some(&password));
            return;
        }
        self.password_dialog = Some(dialog);
    }

    fn dialog_channel(&mut self, ctx: &egui::Context) {
        let Some(mut name) = self.channel_dialog.take() else {
            return;
        };
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new("create-channel")
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(panel_frame())
            .show(ctx, |ui| {
                ui.set_width(340.0);
                dialog_title(ui, "新建频道", &mut cancel);
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "当前 {}/{} 个频道",
                        self.session.channels.len(),
                        crate::session::MAX_CHANNELS
                    ))
                    .size(11.0)
                    .color(theme::TEXT_DIM),
                );
                ui.add_space(6.0);
                let input = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .hint_text("频道名称")
                        .desired_width(f32::INFINITY),
                );
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) && input.has_focus() {
                    submit = true;
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([100.0, 36.0], theme::ghost_button("取消"))
                        .clicked()
                    {
                        cancel = true;
                    }
                    if ui
                        .add_sized(
                            [ui.available_width(), 36.0],
                            theme::primary_button("创建", true),
                        )
                        .clicked()
                    {
                        submit = true;
                    }
                });
            });
        if cancel {
            return;
        }
        if submit {
            if name.trim().is_empty() {
                self.channel_dialog = Some(name);
                return;
            }
            self.add_channel(name.trim());
            return;
        }
        self.channel_dialog = Some(name);
    }

    fn dialog_nickname(&mut self, ctx: &egui::Context) {
        let Some(mut name) = self.nickname_dialog.take() else {
            return;
        };
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new("change-nickname")
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(panel_frame())
            .show(ctx, |ui| {
                ui.set_width(340.0);
                dialog_title(ui, "修改昵称", &mut cancel);
                ui.add_space(8.0);
                ui.label(
                    RichText::new("昵称会同步给房间内的成员")
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                );
                ui.add_space(6.0);
                let input = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .hint_text("新的昵称")
                        .desired_width(f32::INFINITY)
                        .char_limit(24),
                );
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) && input.has_focus() {
                    submit = true;
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([100.0, 36.0], theme::ghost_button("取消"))
                        .clicked()
                    {
                        cancel = true;
                    }
                    if ui
                        .add_sized(
                            [ui.available_width(), 36.0],
                            theme::primary_button("保存", true),
                        )
                        .clicked()
                    {
                        submit = true;
                    }
                });
            });
        if cancel {
            return;
        }
        if submit {
            let trimmed = name.trim().to_string();
            if trimmed.is_empty() {
                self.nickname_dialog = Some(name);
                return;
            }
            self.send(serde_json::json!({"type": "hello", "name": trimmed}));
            self.session.my_name = trimmed.clone();
            self.session.account_name = trimmed.clone();
            self.settings.account_name = trimmed;
            self.save_settings();
            self.toast("昵称已更新");
            return;
        }
        self.nickname_dialog = Some(name);
    }

    fn dialog_room_password(&mut self, ctx: &egui::Context) {
        let Some((locked, mut input)) = self.room_password_dialog.take() else {
            return;
        };
        let mut submit = false;
        let mut cancel = false;
        let mut clear = false;
        egui::Window::new("room-password")
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(panel_frame())
            .show(ctx, |ui| {
                ui.set_width(380.0);
                dialog_title(ui, "进入密码", &mut cancel);
                ui.add_space(6.0);
                ui.label(
                    RichText::new(if locked {
                        "当前房间已设置密码，可修改或取消。"
                    } else {
                        "设置密码后，其他成员需要输入密码才能进入。"
                    })
                    .size(11.5)
                    .color(theme::TEXT_DIM),
                );
                ui.add_space(8.0);
                ui.add(
                    egui::TextEdit::singleline(&mut input)
                        .hint_text("新的进入密码")
                        .password(true)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([96.0, 36.0], theme::ghost_button("取消"))
                        .clicked()
                    {
                        cancel = true;
                    }
                    if locked
                        && ui
                            .add_sized([110.0, 36.0], theme::ghost_button("取消密码"))
                            .clicked()
                    {
                        clear = true;
                    }
                    if ui
                        .add_sized(
                            [ui.available_width(), 36.0],
                            theme::primary_button("保存", true),
                        )
                        .clicked()
                    {
                        submit = true;
                    }
                });
            });
        if cancel {
            return;
        }
        if clear {
            self.set_room_password("");
            return;
        }
        if submit {
            let password = input.trim().to_string();
            self.set_room_password(&password);
            return;
        }
        self.room_password_dialog = Some((locked, input));
    }

    fn dialog_confirm(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.confirm.take() else {
            return;
        };
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new("confirm-dialog")
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(panel_frame())
            .show(ctx, |ui| {
                ui.set_width(380.0);
                dialog_title(ui, &dialog.title, &mut cancel);
                ui.add_space(8.0);
                ui.label(
                    RichText::new(&dialog.message)
                        .size(12.5)
                        .color(theme::TEXT),
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([110.0, 36.0], theme::ghost_button("取消"))
                        .clicked()
                    {
                        cancel = true;
                    }
                    let confirm = egui::Button::new(
                        RichText::new("确定").size(13.0).color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(180, 62, 78))
                    .corner_radius(CornerRadius::same(9))
                    .min_size(Vec2::new(ui.available_width(), 36.0));
                    if ui.add(confirm).clicked() {
                        submit = true;
                    }
                });
            });
        if cancel {
            return;
        }
        if submit {
            match dialog.kind {
                ConfirmKind::DissolveGuild => self.dissolve_guild(),
                ConfirmKind::Kick(member_id) => self.kick_member(&member_id),
            }
            return;
        }
        self.confirm = Some(dialog);
    }

    pub fn draw_toast(&mut self, ctx: &egui::Context) {
        let Some((message, started)) = self.toast.clone() else {
            return;
        };
        let elapsed = started.elapsed().as_secs_f32();
        if elapsed > 3.2 {
            self.toast = None;
            return;
        }
        let fade = if elapsed > 2.6 {
            ((3.2 - elapsed) / 0.6).clamp(0.0, 1.0)
        } else {
            1.0
        };
        crate::ui_misc::draw_toast_impl(ctx, &message, fade);
        ctx.request_repaint_after(Duration::from_millis(40));
    }

    /// 上传相关的提示（头像 / 头图）在完成时由事件驱动。
    pub fn upload_progress_text(&self) -> Option<&'static str> {
        if self.uploading {
            match self.upload_kind {
                Some(UploadKind::Avatar) => Some("正在上传头像…"),
                Some(UploadKind::Header(_)) => Some("正在上传头图…"),
                None => Some("正在上传…"),
            }
        } else {
            None
        }
    }
}

fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(24, 25, 33, 252))
        .corner_radius(CornerRadius::same(18))
        .stroke(Stroke::new(1.0, Color32::from_rgb(54, 56, 70)))
        .inner_margin(egui::Margin::same(20))
}

fn dialog_title(ui: &mut Ui, title: &str, cancel: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .size(17.0)
                .strong()
                .color(theme::TEXT),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (rect, response) =
                ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(7),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                );
            }
            let color = if response.hovered() {
                theme::TEXT
            } else {
                theme::TEXT_DIM
            };
            let center = rect.center();
            ui.painter().line_segment(
                [
                    egui::Pos2::new(center.x - 5.0, center.y - 5.0),
                    egui::Pos2::new(center.x + 5.0, center.y + 5.0),
                ],
                Stroke::new(1.5, color),
            );
            ui.painter().line_segment(
                [
                    egui::Pos2::new(center.x + 5.0, center.y - 5.0),
                    egui::Pos2::new(center.x - 5.0, center.y + 5.0),
                ],
                Stroke::new(1.5, color),
            );
            if response.clicked() {
                *cancel = true;
            }
        });
    });
}
