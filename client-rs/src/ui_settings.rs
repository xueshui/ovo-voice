use egui::{Color32, CornerRadius, Id, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};

use crate::app::{App, SettingsTab};
use crate::theme;

impl App {
    pub fn draw_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let area = ui.max_rect();
        ui.painter().rect_filled(
            area,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(6, 7, 10, 200),
        );
        let panel = Rect::from_center_size(
            area.center(),
            Vec2::new(
                (area.width() - 120.0).min(920.0),
                (area.height() - 84.0).min(620.0),
            ),
        );
        let painter = ui.painter().clone();
        painter.rect_filled(
            panel,
            CornerRadius::same(20),
            Color32::from_rgba_unmultiplied(23, 24, 31, 252),
        );
        painter.rect_stroke(
            panel,
            CornerRadius::same(20),
            Stroke::new(1.0, Color32::from_rgb(52, 54, 68)),
            egui::StrokeKind::Inside,
        );

        painter.text(
            Pos2::new(panel.left() + 28.0, panel.top() + 32.0),
            egui::Align2::LEFT_CENTER,
            "设置",
            egui::FontId::proportional(21.0),
            theme::TEXT,
        );

        // 关闭
        let close_rect = Rect::from_center_size(
            Pos2::new(panel.right() - 30.0, panel.top() + 30.0),
            Vec2::splat(32.0),
        );
        let close = ui.interact(close_rect, Id::new("settings-close"), Sense::click());
        if close.hovered() {
            painter.rect_filled(
                close_rect,
                CornerRadius::same(9),
                Color32::from_rgba_unmultiplied(255, 255, 255, 20),
            );
        }
        painter.line_segment(
            [
                Pos2::new(close_rect.center().x - 6.0, close_rect.center().y - 6.0),
                Pos2::new(close_rect.center().x + 6.0, close_rect.center().y + 6.0),
            ],
            Stroke::new(1.6, theme::TEXT_DIM),
        );
        painter.line_segment(
            [
                Pos2::new(close_rect.center().x + 6.0, close_rect.center().y - 6.0),
                Pos2::new(close_rect.center().x - 6.0, close_rect.center().y + 6.0),
            ],
            Stroke::new(1.6, theme::TEXT_DIM),
        );
        if close.clicked() || ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.settings_open = false;
        }

        // 左侧分类
        let tabs = [
            (SettingsTab::Account, "账号"),
            (SettingsTab::Voice, "语音"),
            (SettingsTab::Interface, "界面"),
            (SettingsTab::Sounds, "提示音"),
            (SettingsTab::Overlay, "屏幕覆盖"),
            (SettingsTab::System, "系统"),
        ];
        let mut y = panel.top() + 76.0;
        for (tab, label) in tabs {
            let row = Rect::from_min_size(
                Pos2::new(panel.left() + 20.0, y),
                Vec2::new(148.0, 42.0),
            );
            let response = ui.interact(row, Id::new(("settings-tab", label)), Sense::click());
            let selected = self.settings_tab == tab;
            if selected {
                painter.rect_filled(row, CornerRadius::same(11), theme::ACCENT_SOFT);
            } else if response.hovered() {
                painter.rect_filled(
                    row,
                    CornerRadius::same(11),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 12),
                );
            }
            painter.text(
                Pos2::new(row.left() + 16.0, row.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(13.5),
                if selected {
                    Color32::WHITE
                } else {
                    theme::TEXT_DIM
                },
            );
            if response.clicked() {
                self.settings_tab = tab;
            }
            y += 48.0;
        }

        painter.line_segment(
            [
                Pos2::new(panel.left() + 182.0, panel.top() + 62.0),
                Pos2::new(panel.left() + 182.0, panel.bottom() - 22.0),
            ],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 14)),
        );

        let content = Rect::from_min_max(
            Pos2::new(panel.left() + 204.0, panel.top() + 66.0),
            Pos2::new(panel.right() - 26.0, panel.bottom() - 24.0),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(content.width() - 12.0);
                    match self.settings_tab {
                        SettingsTab::Account => self.settings_account(ui, ctx),
                        SettingsTab::Voice => self.settings_voice(ui),
                        SettingsTab::Interface => self.settings_interface(ui, ctx),
                        SettingsTab::Sounds => self.settings_sounds(ui),
                        SettingsTab::Overlay => self.settings_overlay(ui),
                        SettingsTab::System => self.settings_system(ui),
                    }
                });
        });
    }

    fn settings_account(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        section_title(ui, "账号");
        // 个人资料：较大头像 + 名称
        let my_id = self.session.my_id.clone();
        let my_avatar = self.session.my_avatar.clone();
        let display_name = if self.session.account_name.is_empty() {
            self.session.my_name.clone()
        } else {
            self.session.account_name.clone()
        };
        let username = self.settings.account_username.clone();
        let texture = self.avatar_texture(ctx, &my_id, &my_avatar);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(76.0), Sense::hover());
            crate::ui_misc::draw_avatar_rect(
                ui,
                rect,
                texture.as_ref(),
                if display_name.is_empty() {
                    &username
                } else {
                    &display_name
                },
                38,
                false,
                false,
            );
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(if display_name.is_empty() {
                        "未命名用户".to_string()
                    } else {
                        display_name.clone()
                    })
                    .size(19.0)
                    .strong()
                    .color(theme::TEXT),
                );
                ui.add_space(3.0);
                ui.label(
                    RichText::new(if username.is_empty() {
                        "未登录".to_string()
                    } else {
                        format!("账号 {username}")
                    })
                    .size(11.5)
                    .color(theme::TEXT_DIM),
                );
            });
        });
        ui.add_space(12.0);
        info_row(
            ui,
            "登录账号",
            if self.settings.account_username.is_empty() {
                "未登录"
            } else {
                &self.settings.account_username
            },
        );
        info_row(
            ui,
            "显示名称",
            if self.session.account_name.is_empty() {
                "—"
            } else {
                &self.session.account_name
            },
        );
        info_row(ui, "连接状态", self.connection_text());
        ui.add_space(8.0);
        let mut auto_login = self.settings.auto_login_enabled;
        if toggle(ui, "自动登录", "启动时使用已保存的登录状态", &mut auto_login) {
            self.settings.auto_login_enabled = auto_login;
            self.save_settings();
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add(theme::ghost_button("修改昵称")).clicked() {
                self.nickname_dialog = Some(
                    if self.session.account_name.is_empty() {
                        self.session.my_name.clone()
                    } else {
                        self.session.account_name.clone()
                    },
                );
            }
            if ui.add(theme::ghost_button("上传头像")).clicked() {
                self.upload_avatar_dialog();
            }
            if ui.add(theme::ghost_button("更换背景")).clicked() {
                self.settings_tab = SettingsTab::Interface;
            }
        });
        ui.add_space(10.0);
        if ui
            .add_sized([140.0, 34.0], danger_button("退出登录"))
            .clicked()
        {
            self.logout(true);
        }
    }

    fn settings_voice(&mut self, ui: &mut Ui) {
        section_title(ui, "设备");
        let mic_devices = self.mic_devices.clone();
        let speaker_devices = self.speaker_devices.clone();
        let mut changed = false;

        ui.horizontal(|ui| {
            ui.label(RichText::new("麦克风").size(13.0).color(theme::TEXT));
            ui.add_space(8.0);
            let selected = if self.settings.mic_device_id.is_empty() {
                "系统默认".to_string()
            } else {
                self.settings.mic_device_id.clone()
            };
            egui::ComboBox::from_id_salt("mic-device")
                .selected_text(selected)
                .width(280.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.settings.mic_device_id.is_empty(), "系统默认")
                        .clicked()
                    {
                        self.settings.mic_device_id.clear();
                        changed = true;
                    }
                    for name in &mic_devices {
                        if ui
                            .selectable_label(&self.settings.mic_device_id == name, name)
                            .clicked()
                        {
                            self.settings.mic_device_id = name.clone();
                            changed = true;
                        }
                    }
                });
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("扬声器").size(13.0).color(theme::TEXT));
            ui.add_space(8.0);
            let selected = if self.settings.speaker_device_id.is_empty() {
                "系统默认".to_string()
            } else {
                self.settings.speaker_device_id.clone()
            };
            egui::ComboBox::from_id_salt("speaker-device")
                .selected_text(selected)
                .width(280.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.settings.speaker_device_id.is_empty(), "系统默认")
                        .clicked()
                    {
                        self.settings.speaker_device_id.clear();
                        changed = true;
                    }
                    for name in &speaker_devices {
                        if ui
                            .selectable_label(&self.settings.speaker_device_id == name, name)
                            .clicked()
                        {
                            self.settings.speaker_device_id = name.clone();
                            changed = true;
                        }
                    }
                });
        });
        ui.add_space(8.0);
        if ui.add(theme::ghost_button("刷新设备列表")).clicked() {
            let (mic, speaker) = crate::audio::io::list_devices();
            self.mic_devices = mic;
            self.speaker_devices = speaker;
        }
        if changed {
            if let Some(media) = &self.media {
                media.set_devices(
                    self.settings.mic_device_id.clone(),
                    self.settings.speaker_device_id.clone(),
                );
            }
            self.save_settings();
        }

        ui.add_space(14.0);
        section_title(ui, "音量");
        let mut volumes_changed = false;
        let mut volume_released = false;
        let mut mic_volume = self.settings.mic_volume;
        ui.horizontal(|ui| {
            ui.label(RichText::new("麦克风音量").size(12.0).color(theme::TEXT_DIM));
            ui.add_space(8.0);
            let response = ui.add(
                egui::Slider::new(&mut mic_volume, 0.0..=2.0)
                    .show_value(true)
                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)),
            );
            if response.changed() {
                self.settings.mic_volume = mic_volume;
                volumes_changed = true;
            }
            if response.drag_stopped() || response.lost_focus() {
                volume_released = true;
            }
        });
        let mut playback_volume = self.settings.playback_volume;
        ui.horizontal(|ui| {
            ui.label(RichText::new("播放音量").size(12.0).color(theme::TEXT_DIM));
            ui.add_space(8.0);
            let response = ui.add(
                egui::Slider::new(&mut playback_volume, 0.0..=2.0)
                    .show_value(true)
                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)),
            );
            if response.changed() {
                self.settings.playback_volume = playback_volume;
                volumes_changed = true;
            }
            if response.drag_stopped() || response.lost_focus() {
                volume_released = true;
            }
        });
        if volumes_changed {
            if let Some(media) = &self.media {
                media.set_volume(self.settings.mic_volume, self.settings.playback_volume);
            }
        }
        if volume_released {
            self.save_settings();
        }

        ui.add_space(14.0);
        section_title(ui, "音频处理");
        let mut noise = self.settings.noise_suppression_enabled;
        if toggle(ui, "降噪", "抑制键盘、风扇等环境底噪", &mut noise) {
            self.settings.noise_suppression_enabled = noise;
            if let Some(media) = &self.media {
                media.set_noise(noise, self.settings.noise_suppression_level);
            }
            self.save_settings();
        }
        if self.settings.noise_suppression_enabled {
            ui.horizontal(|ui| {
                ui.label(RichText::new("降噪强度").size(12.0).color(theme::TEXT_DIM));
                for level in 1..=3u8 {
                    let selected = self.settings.noise_suppression_level == level;
                    if ui
                        .selectable_label(selected, format!("{level} 档"))
                        .clicked()
                    {
                        self.settings.noise_suppression_level = level;
                        if let Some(media) = &self.media {
                            media.set_noise(true, level);
                        }
                        self.save_settings();
                    }
                }
            });
        }
        let mut hifi = self.settings.high_fidelity_enabled;
        if toggle(
            ui,
            "高保真语音",
            "动态使用 96 kbps，弱网自动回落到 32 kbps",
            &mut hifi,
        ) {
            self.settings.high_fidelity_enabled = hifi;
            if let Some(media) = &self.media {
                media.set_high_fidelity(hifi);
            }
            self.save_settings();
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("播放缓冲").size(12.0).color(theme::TEXT_DIM));
            let slider = egui::Slider::new(&mut self.settings.playback_buffer_ms, 40..=200)
                .suffix(" ms");
            if ui.add(slider).changed() {
                self.save_settings();
            }
        });
    }

    fn settings_interface(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        section_title(ui, "背景");
        ui.label(
            RichText::new("选择内置渐变或使用本地图片作为窗口背景")
                .size(11.5)
                .color(theme::TEXT_DIM),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for preset in theme::PRESETS {
                let size = Vec2::new(96.0, 58.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let from = theme::color(preset.top, 255);
                let to = theme::color(preset.bottom, 255);
                theme::gradient_bar(ui, rect, from, to, 10);
                let selected =
                    self.settings.background_key == preset.key && self.settings.background_image_path.is_none();
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(10),
                    Stroke::new(
                        if selected { 2.0 } else { 1.0 },
                        if selected {
                            theme::ACCENT
                        } else {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 26)
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                ui.painter().text(
                    Pos2::new(rect.left() + 8.0, rect.bottom() - 9.0),
                    egui::Align2::LEFT_BOTTOM,
                    preset.name,
                    egui::FontId::proportional(11.0),
                    theme::TEXT,
                );
                if response.clicked() {
                    self.settings.background_key = preset.key.to_string();
                    self.settings.background_image_path = None;
                    self.save_settings();
                    self.load_background(ctx);
                }
            }
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add(theme::ghost_button("选择本地图片")).clicked() {
                self.pick_background_dialog(ctx);
            }
            if self.settings.background_image_path.is_some()
                && ui.add(theme::ghost_button("恢复渐变")).clicked()
            {
                self.settings.background_image_path = None;
                self.save_settings();
                self.load_background(ctx);
            }
        });

        ui.add_space(16.0);
        section_title(ui, "窗口");
        let mut close_to_tray = self.settings.close_to_tray;
        if toggle(ui, "关闭时最小化到托盘", "点击关闭按钮时保留后台运行", &mut close_to_tray) {
            self.settings.close_to_tray = close_to_tray;
            self.save_settings();
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("界面尺寸").size(12.0).color(theme::TEXT_DIM));
            ui.label(
                RichText::new("1180 × 760（可自由缩放）")
                    .size(12.0)
                    .color(theme::TEXT),
            );
        });
    }

    fn settings_sounds(&mut self, ui: &mut Ui) {
        section_title(ui, "提示音");
        let mut changed = false;
        let rows: [(&str, &str, &mut bool); 8] = [
            ("麦克风静音", "关闭麦克风时的提示音", &mut self.settings.sound_mic_mute),
            ("麦克风取消静音", "重新打开麦克风时的提示音", &mut self.settings.sound_mic_unmute),
            ("关闭接收", "停止接收语音时的提示音", &mut self.settings.sound_headset_mute),
            ("恢复接收", "重新接收语音时的提示音", &mut self.settings.sound_headset_unmute),
            ("加入频道", "进入语音频道时的提示音", &mut self.settings.sound_join_channel),
            ("离开频道", "离开语音频道时的提示音", &mut self.settings.sound_leave_channel),
            ("成员进入", "有人加入频道时的提示音", &mut self.settings.sound_user_join),
            ("成员离开", "有人离开频道时的提示音", &mut self.settings.sound_user_leave),
        ];
        for (title, desc, value) in rows {
            if toggle(ui, title, desc, value) {
                changed = true;
            }
        }
        if changed {
            self.save_settings();
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add(theme::ghost_button("试听静音提示")).clicked() {
                crate::platform::beep(crate::sound::SoundKind::MicMute);
            }
            if ui.add(theme::ghost_button("试听加入提示")).clicked() {
                crate::platform::beep(crate::sound::SoundKind::JoinChannel);
            }
        });
    }

    fn settings_overlay(&mut self, ui: &mut Ui) {
        section_title(ui, "桌面悬浮窗");
        ui.label(
            RichText::new("在桌面左侧横向显示成员头像与昵称，说话时高亮")
                .size(11.5)
                .color(theme::TEXT_DIM),
        );
        ui.add_space(8.0);
        let mut enabled = self.settings.overlay_enabled;
        if toggle(ui, "启用悬浮窗", "始终置顶显示在桌面左侧", &mut enabled) {
            self.settings.overlay_enabled = enabled;
            self.overlay_open = enabled;
            self.save_settings();
        }
        let mut speaking_only = self.settings.overlay_speaking_only;
        if toggle(ui, "仅在说话时显示", "只列出正在说话的成员；关闭后常显频道内全部成员", &mut speaking_only) {
            self.settings.overlay_speaking_only = speaking_only;
            self.save_settings();
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("不透明度")
                    .size(12.0)
                    .color(theme::TEXT_DIM),
            );
            let slider = egui::Slider::new(&mut self.settings.overlay_opacity, 0.35..=1.0)
                .fixed_decimals(2);
            if ui.add(slider).changed() {
                self.save_settings();
            }
        });
        ui.add_space(10.0);
        ui.label(
            RichText::new("提示：悬浮窗可拖动到任意位置，耳机/麦克风状态会同步显示。")
                .size(11.0)
                .color(theme::TEXT_DIM),
        );
    }

    fn settings_system(&mut self, ui: &mut Ui) {
        section_title(ui, "系统");
        section_title(ui, "服务器地址");
        ui.label(
            RichText::new("留空使用内置地址；填写自定义地址后保存会立即重连")
                .size(10.5)
                .color(theme::TEXT_DIM),
        );
        ui.add_space(4.0);
        let edit = ui.add(
            egui::TextEdit::singleline(&mut self.settings.custom_server_url)
                .hint_text("ws://主机:端口/ws")
                .desired_width(320.0)
                .text_color(theme::TEXT),
        );
        if edit.changed() {
            self.server_notice.clear();
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .add(theme::primary_button("保存并重连", true))
                .clicked()
            {
                self.save_server_and_reconnect();
            }
            if ui.add(theme::ghost_button("恢复默认")).clicked() {
                self.settings.custom_server_url.clear();
                self.save_server_and_reconnect();
            }
        });
        if !self.server_notice.is_empty() {
            ui.label(
                RichText::new(&self.server_notice)
                    .size(11.0)
                    .color(theme::TEXT_DIM),
            );
        }
        ui.add_space(14.0);
        ui.label(
            RichText::new("服务端运行参数（连接后自动获取，无需手动配置端口）")
                .size(12.0)
                .color(theme::TEXT),
        );
        ui.add_space(4.0);
        match &self.session.runtime {
            Some(runtime) => {
                info_row(ui, "TURN UDP", &format!("{}", runtime.turn.udp_port));
                info_row(ui, "TURN TCP", &format!("{}", runtime.turn.tcp_port));
                info_row(
                    ui,
                    "中继端口",
                    if runtime.turn.relay_port_range.is_empty() {
                        "由系统分配"
                    } else {
                        runtime.turn.relay_port_range.as_str()
                    },
                );
                info_row(
                    ui,
                    "IPv4",
                    if runtime.ipv4.supported {
                        runtime.ipv4.address.as_str()
                    } else {
                        "不支持"
                    },
                );
                info_row(
                    ui,
                    "IPv6",
                    if runtime.ipv6.supported && !runtime.ipv6.address.is_empty() {
                        runtime.ipv6.address.as_str()
                    } else {
                        "不支持"
                    },
                );
            }
            None => {
                ui.label(
                    RichText::new("连接服务器后自动获取")
                        .size(10.5)
                        .color(theme::TEXT_DIM),
                );
            }
        }
        ui.add_space(10.0);
        let mut auto_start = self.settings.auto_start;
        if toggle(ui, "开机自动启动", "登录 Windows 后自动运行 OVO", &mut auto_start) {
            self.settings.auto_start = auto_start;
            crate::platform::set_autostart(auto_start);
            self.save_settings();
        }
        let mut close_to_tray = self.settings.close_to_tray;
        if toggle(ui, "关闭到托盘", "保留托盘图标，可随时唤回窗口", &mut close_to_tray) {
            self.settings.close_to_tray = close_to_tray;
            self.save_settings();
        }

        ui.add_space(14.0);
        if ui.add_sized([140.0, 36.0], danger_button("退出 OVO")).clicked() {
            self.begin_exit(ui.ctx());
        }
    }
}

fn section_title(ui: &mut Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(
        RichText::new(text)
            .size(15.0)
            .strong()
            .color(theme::TEXT),
    );
    ui.add_space(6.0);
}

fn info_row(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [86.0, 20.0],
            egui::Label::new(RichText::new(label).size(12.0).color(theme::TEXT_DIM)),
        );
        ui.label(RichText::new(value).size(12.0).color(theme::TEXT));
    });
    ui.add_space(3.0);
}

fn toggle(ui: &mut Ui, title: &str, desc: &str, value: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(13.0).color(theme::TEXT));
            if !desc.is_empty() {
                ui.label(RichText::new(desc).size(10.5).color(theme::TEXT_DIM));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::switch(ui, value).changed() {
                changed = true;
            }
        });
    });
    ui.add_space(4.0);
    changed
}

fn danger_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(13.0).color(Color32::WHITE))
        .fill(Color32::from_rgb(168, 60, 76))
        .corner_radius(CornerRadius::same(9))
}
